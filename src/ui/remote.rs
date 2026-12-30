//! Consultas al remoto: la de todos los repositorios y las que nadie pide.

use super::toasts::Toast;
use super::App;
use crate::bulk::{self, Found, Stop};
use crate::engine::{Event, LaneId};
use crate::git::cmd::Cancel;
use crate::git::{GitError, ops};
use crate::repos::{self, Summary};
use crate::sync::{self, Next};
use crate::desktop;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
pub struct FetchAll {
    pub done: usize,
    pub total: usize,
    pub(super) stop: Arc<Stop>,
}

/// Consulta de fondo en curso.
pub struct Quiet {
    pub root: PathBuf,
    pub(super) cancel: Cancel,
    pub(super) done: Arc<AtomicBool>,
    since: Instant,
    expired: bool,
}

/// Último fallo de una consulta de fondo.
pub struct Failed {
    pub at: Instant,
    pub why: String,
    count: u32,
}

/// Espera a que terminen las consultas de fondo ya canceladas: dos `fetch` a la
/// vez en el mismo repositorio chocan.
pub(super) fn settle(list: &[Arc<AtomicBool>]) {
    let start = Instant::now();
    while list.iter().any(|d| !d.load(Ordering::Acquire)) && start.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl App {
    pub(super) fn start_fetch_all(&mut self) {
        if self.fetch_all.is_some() {
            return;
        }
        let gone = |p: &PathBuf| self.repos.get(p).and_then(|k| k.summary.as_ref()).is_some_and(|s| s.missing);
        let paths: Vec<PathBuf> = self.cfg.repos.iter().map(|r| r.path.clone()).filter(|p| !gone(p)).collect();
        if paths.is_empty() {
            return;
        }
        let stop = Arc::new(Stop::default());
        self.fetch_all = Some(FetchAll { done: 0, total: paths.len(), stop: stop.clone() });
        let wait: Vec<_> = self.quiet.values().map(|q| (q.cancel.cancel(), q.done.clone()).1).collect();
        self.eng.run(LaneId::Sync, 0, move |r| {
            settle(&wait);
            let failed = std::sync::Mutex::new(Vec::new());
            bulk::fetch(&paths, &stop, |i, found| {
                match found {
                    Found::Failed(e) => failed.lock().unwrap().push((paths[i].clone(), e)),
                    Found::Fetched => r.send(Event::Summary(paths[i].clone(), repos::summary(&paths[i]))),
                    Found::Same | Found::NoRemote => {}
                }
                r.send(Event::FetchStep);
            });
            r.send(Event::FetchDone(failed.into_inner().unwrap()));
        });
    }

    pub(super) fn fetched_all(&mut self, failed: Vec<(PathBuf, GitError)>) {
        if failed.iter().any(|f| f.1.cancelled) {
            self.toast("Búsqueda cancelada");
        } else if failed.is_empty() {
            let n = self.repos.values().filter(|k| k.summary.as_ref().is_some_and(|s| s.behind > 0)).count();
            self.toast(match n {
                0 => "Todos al día con el remoto".into(),
                1 => "Hay cambios por traer en 1 repositorio".into(),
                _ => format!("Hay cambios por traer en {n} repositorios"),
            });
        } else {
            let list: Vec<String> =
                failed.iter().map(|(p, e)| format!("{}\n{}\n", self.cfg.label(p), e.detail)).collect();
            let text = format!("No se pudo consultar {} de tus repositorios", failed.len());
            self.toasts.push(Toast { text, error: Some(GitError::new(list.join("\n"))), born: Instant::now(), action: None });
        }
        self.refresh(true);
    }

    /// Consulta el remoto sin que lo pidan, si vale la pena (ver `sync`).
    pub(super) fn auto_fetch(&mut self, ctx: &egui::Context) {
        for q in self.quiet.values_mut().filter(|q| !q.expired) {
            match sync::PATIENCE.checked_sub(q.since.elapsed()) {
                Some(left) => ctx.request_repaint_after(left),
                None => {
                    q.expired = true;
                    q.cancel.cancel();
                }
            }
        }
        if !self.cfg.auto_fetch || self.busy.is_some() || self.fetch_all.is_some() {
            return;
        }
        self.fetch_others(ctx);
        let Some(s) = &mut self.session else { return };
        let key = s.info.common_dir.clone();
        let free = self.quiet.len() < sync::SLOTS && !self.quiet.contains_key(&key);
        let ready = s.loaded && s.status.pending.is_none() && !s.refs.remotes.is_empty();
        let next = sync::decide(&sync::Facts {
            allowed: free && ready,
            here: s.opened_at.elapsed(),
            // Una fecha futura (reloj cambiado) cuenta como desconocida.
            age: s.last_fetch.and_then(|t| t.elapsed().ok()),
            fresh_for: s.fresh_for,
            failed: self.failed.get(&key).map(|f| (f.at.elapsed(), f.count)),
            offline: self.offline.map(|t| t.elapsed()),
        });
        match next {
            Next::No => {}
            Next::Wait(d) => ctx.request_repaint_after(d),
            Next::Fresh(d) => {
                s.fresh_for = sync::PERIOD;
                ctx.request_repaint_after(d);
            }
            Next::Fetch => {
                let remote = s.refs.remote_for(s.status.upstream.as_deref()).map(|r| r.name.clone());
                let root = s.info.root.clone();
                self.start_quiet(root, key, remote);
            }
        }
    }

    /// Mantiene al día los recientes y fijados, de a poco.
    pub(super) fn fetch_others(&mut self, ctx: &egui::Context) {
        if let Some(left) = sync::ROUND.checked_sub(self.round.elapsed()) {
            ctx.request_repaint_after(left);
            return;
        }
        self.round = Instant::now();
        ctx.request_repaint_after(sync::ROUND);
        let here = self.session.as_ref().map(|s| s.info.common_dir.clone());
        let pinned = self.cfg.repos.iter().filter(|r| r.pinned).map(|r| r.path.clone());
        let list: Vec<PathBuf> = pinned.chain(self.cfg.recent.iter().cloned()).collect();
        for root in list {
            let Some(key) = repos::git_dir(&root).filter(|k| Some(k) != here.as_ref()) else { continue };
            let free = self.quiet.len() < sync::SLOTS && !self.quiet.contains_key(&key);
            let next = sync::decide(&sync::Facts {
                allowed: free,
                here: sync::PERIOD,
                age: repos::fetched_at(&key).and_then(|t| t.elapsed().ok()),
                fresh_for: sync::OTHERS,
                failed: self.failed.get(&key).map(|f| (f.at.elapsed(), f.count)),
                offline: self.offline.map(|t| t.elapsed()),
            });
            if next == Next::Fetch {
                self.start_quiet(root, key, None);
            }
        }
    }

    pub(super) fn start_quiet(&mut self, root: PathBuf, key: PathBuf, remote: Option<String>) {
        let (cancel, done) = (Cancel::default(), Arc::new(AtomicBool::new(false)));
        let q = Quiet { root: root.clone(), cancel: cancel.clone(), done: done.clone(), since: Instant::now(), expired: false };
        self.quiet.insert(key.clone(), q);
        let r = self.eng.reply(0);
        // Hilo propio: un remoto lento no hace esperar a los demás.
        std::thread::spawn(move || {
            let result = match remote.or_else(|| repos::remote_name(&root)) {
                Some(remote) => ops::fetch_quiet(&root, &remote, &cancel),
                None => Err(GitError::new("Sin remoto")),
            };
            done.store(true, Ordering::Release);
            let summary = result.is_ok().then(|| repos::summary(&root));
            r.send(Event::BackgroundFetch { key, result, summary });
        });
    }

    /// Cuántos repositorios tienen commits por traer, sobre el ícono del Dock.
    pub(super) fn update_badge(&mut self) {
        let n = self.repos.values().filter(|k| k.summary.as_ref().is_some_and(|s| s.behind > 0)).count();
        if self.resident && n != self.badge {
            self.badge = n;
            desktop::badge(n);
        }
    }

    pub(super) fn quiet_done(&mut self, key: PathBuf, result: Result<(), GitError>, summary: Option<Summary>) {
        let Some(q) = self.quiet.remove(&key) else { return };
        let current = self.session.as_ref().is_some_and(|s| s.info.common_dir == key);
        if let Err(e) = result {
            // Se apartó para dejar paso a una operación del usuario: no es un fallo.
            if e.cancelled && !q.expired {
                return;
            }
            let why = if q.expired { "El remoto tardó demasiado en responder".to_owned() } else { e.to_string() };
            if q.expired || sync::is_network(&e.detail) {
                self.offline = Some(Instant::now());
            }
            let count = self.failed.get(&key).map_or(0, |f| f.count) + 1;
            self.failed.insert(key, Failed { at: Instant::now(), why, count });
            return;
        }
        self.failed.remove(&key);
        self.offline = None;
        self.fetched.insert(key, SystemTime::now());
        let Some(new) = summary else { return };
        let old = self.repos.entry(q.root).or_default().summary.replace(new.clone()).unwrap_or_default();
        let Some(s) = self.session.as_mut().filter(|_| current) else { return };
        s.last_fetch = Some(SystemTime::now());
        s.fresh_for = sync::PERIOD;
        // Sin novedades no hay nada que releer. Las ramas remotas nuevas las avisa el vigilante.
        if (new.ahead, new.behind) == (s.status.ahead, s.status.behind) {
            return;
        }
        if self.busy.is_none() {
            self.refresh(true);
        }
        if new.behind > old.behind {
            self.toast(match new.behind {
                1 => "Hay 1 commit nuevo. Revísalo en «Por traer».".to_owned(),
                n => format!("Hay {n} commits por traer. Revísalos en «Por traer»."),
            });
        }
    }
}
