//! Aplicación: estado global, comandos y eventos.

pub mod branches;
pub mod changes;
pub mod diffview;
pub mod history;
pub mod icons;
pub mod logo;
pub mod modals;
pub mod palette;
pub mod platform;
pub mod preview;
pub mod remote;
pub mod repolist;
pub mod session;
pub mod sidebar;
pub mod splash;
pub mod theme;
pub mod toasts;
pub mod topbar;
pub mod widgets;

use crate::ai::{self, Written};
use crate::config::{Config, Damage, Repo, Theme};
use crate::engine::{DiffKey, Engine, Event, LaneId, Outcome, Reply};
use crate::git::cmd::{Cancel, Progress};
use crate::git::diff::{self, Options};
use crate::git::ops::{self, Push, Side};
use crate::git::refs::Refs;
use crate::git::status::{self, FileChange, Pending, RepoInfo};
use crate::git::{GitError, history as log};
use crate::desktop;
use crate::github::{self, Accounts, HostedRepo, LoginCode};
use crate::media;
use crate::repos::{self, Meta, Summary};
use crate::secrets;
use crate::sync::{self};
use crate::watcher::{self, RepoWatcher};
use egui::{CentralPanel, Frame, Key, KeyboardShortcut, Modifiers, Panel, Ui};
use modals::Modal;
use remote::{Failed, FetchAll, Quiet, settle};
use toasts::Toast;
use session::{Draft, Session, Tab, Writing};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use theme::pal;


/// Todo lo que el usuario puede pedir. La interfaz solo encola comandos; se
/// ejecutan al final del cuadro, con acceso a toda la aplicación.
#[derive(Clone, Debug)]
pub enum Cmd {
    Open(PathBuf),
    PickFolder,
    Forget(PathBuf),
    Refresh,
    Tab(Tab),
    SelectFile(String),
    SelectCommit(String),
    SelectCommitFile(String),
    ReloadDiff,
    LoadMoreLog,
    Commit,
    /// Tras el aviso de credenciales, por decisión del usuario.
    CommitAnyway,
    Exclude(Vec<String>),
    /// Pedirle a la IA el mensaje del commit.
    Write,
    /// Lo mismo, aunque reemplace lo que ya estaba escrito.
    WriteAnyway,
    CancelWrite,
    UndoCommit,
    /// Ver lo que guarda un borrador, sin recuperarlo.
    ShowStash(String),
    SetAmend(bool),
    Discard(Vec<FileChange>),
    DiscardLines(String, Vec<bool>),
    Ignore(String),
    Resolve(String, Side),
    Continue,
    Abort,
    Switch { name: String, remote: bool },
    SwitchStashing { name: String, remote: bool },
    CreateBranch { name: String, from: Option<String> },
    RenameBranch { old: String, new: String },
    DeleteBranch(String),
    Merge(String),
    Revert(String, bool),
    CherryPick(String, bool),
    Tag { name: String, sha: String },
    StashPush(String, Vec<FileChange>),
    StashPop(String),
    StashDrop(String),
    Fetch,
    Pull,
    Push { force: bool },
    AddRemote(String),
    Clone { url: String, dest: PathBuf },
    Init(PathBuf),
    /// Vuelve a descargar uno de la lista cuya carpeta se perdió. Un submódulo ya
    /// dice de dónde: no usa `url`.
    Restore { url: String, path: PathBuf },
    /// Su carpeta se movió: pregunta dónde está ahora.
    Locate(PathBuf),
    SetIdentity(String, String),
    LoadHosted,
    CancelOp,
    Show(Box<Modal>),
    Palette(palette::Scope),
    OpenUrl(String),
    OpenEditor(Option<String>),
    Reveal(Option<String>),
    Terminal,
    CopyText(String),
    ToggleSidebar,
    SaveConfig,
    // Varios repositorios
    ImportDesktop,
    ScanFolder,
    AddRepos(Vec<PathBuf>),
    SetAlias(PathBuf, String),
    Pin(PathBuf, bool),
    ReloadRepos,
    /// Clic en el repositorio que ya está abierto.
    Touch,
    FetchAll,
    CancelFetchAll,
    OpenWith(PathBuf, Tool),
    // Cuenta
    Login,
    CancelLogin,
    Logout(String),
    SwitchAccount(String),
    Publish { owner: String, name: String, private: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Editor,
    Folder,
    Terminal,
}

/// Lo que se sabe de cada repositorio de la lista.
#[derive(Default)]
pub struct Known {
    pub meta: Meta,
    pub summary: Option<Summary>,
}

pub struct Login {
    pub code: Option<LoginCode>,
    cancel: Cancel,
}

pub struct Busy {
    pub label: String,
    pub progress: Progress,
    pub cancel: Option<Cancel>,
    /// Habla con el remoto.
    pub remote: bool,
    pub since: Instant,
    /// Rama a la que se intentaba cambiar, por si hay que ofrecer un stash.
    switching: Option<(String, bool)>,
}

impl Busy {
    fn new(label: &str) -> Self {
        Self {
            label: label.into(),
            progress: Progress::default(),
            cancel: None,
            remote: false,
            since: Instant::now(),
            switching: None,
        }
    }

    /// Ofrecer cancelar. Lo local suele durar un instante: el botón solo aparece
    /// si se alarga, para que no parpadee en cada commit.
    pub fn can_stop(&self) -> bool {
        let slow = self.remote || self.since.elapsed() > Duration::from_millis(600);
        slow && self.cancel.as_ref().is_some_and(Cancel::open)
    }
}

/// Git informa cientos de veces por segundo: solo pasan cambios visibles.
fn steps(r: &Reply) -> impl FnMut(Progress) {
    let mut last = Progress::default();
    move |p| {
        let step = |x: &Progress| x.fraction.map(|v| (v * 100.0) as i32);
        if p.text != last.text || step(&p) != step(&last) {
            last = p.clone();
            r.send(Event::Progress(p));
        }
    }
}

pub struct App {
    pub cfg: Config,
    eng: Engine,
    pub session: Option<Session>,
    next_session: u64,
    drafts: HashMap<PathBuf, Draft>,
    pub modal: Option<Modal>,
    pub palette: Option<palette::State>,
    toasts: Vec<Toast>,
    pub busy: Option<Busy>,
    pub cmds: Vec<Cmd>,
    pub hosted: Option<Result<Vec<HostedRepo>, GitError>>,
    pub identity: (String, String),
    pub opts: Options,
    focused: bool,
    pub repos: HashMap<PathBuf, Known>,
    repos_at: Option<Instant>,
    /// Filtro y teclado de la lista desplegada.
    pub picker: palette::Picker,
    /// Dónde están los botones que despliegan los repositorios y las ramas.
    pub repo_at: egui::Rect,
    pub branch_at: egui::Rect,
    pub only_pending: bool,
    pub fetch_all: Option<FetchAll>,
    /// Por carpeta de git: dos worktrees comparten la misma.
    pub quiet: HashMap<PathBuf, Quiet>,
    pub failed: HashMap<PathBuf, Failed>,
    fetched: HashMap<PathBuf, SystemTime>,
    offline: Option<Instant>,
    /// Última vuelta por los repositorios que no están a la vista.
    round: Instant,
    badge: usize,
    /// Al cerrar la ventana se oculta en vez de terminar. Lo activa `main`.
    pub resident: bool,
    menu: Option<bool>,
    /// Si la ventana ya tiene la barra de título alta.
    tall: Option<bool>,
    splash: Option<splash::Splash>,
    /// Hay una instalación de GitHub Desktop de la que importar.
    pub desktop: bool,
    /// `None` mientras se consulta.
    pub accounts: Option<Accounts>,
    pub login: Option<Login>,
}

impl App {
    pub fn new(ctx: &egui::Context, open: Option<PathBuf>) -> Self {
        crate::git::cmd::load_user_path();
        theme::install(ctx);
        let cfg = Config::load();
        apply_theme(ctx, cfg.theme);
        let mut app = Self {
            eng: Engine::new(ctx.clone()),
            session: None,
            next_session: 1,
            drafts: HashMap::new(),
            modal: None,
            palette: None,
            toasts: Vec::new(),
            busy: None,
            cmds: Vec::new(),
            hosted: None,
            identity: Default::default(),
            opts: Options { ignore_space: cfg.ignore_space, ..Default::default() },
            focused: true,
            repos: HashMap::new(),
            repos_at: None,
            picker: Default::default(),
            repo_at: egui::Rect::ZERO,
            branch_at: egui::Rect::ZERO,
            only_pending: false,
            fetch_all: None,
            quiet: HashMap::new(),
            failed: HashMap::new(),
            fetched: HashMap::new(),
            offline: None,
            round: Instant::now(),
            badge: 0,
            resident: false,
            menu: None,
            tall: None,
            splash: None,
            desktop: repos::has_desktop(),
            accounts: None,
            login: None,
            cfg,
        };
        app.warn_damage();
        app.load_repos();
        app.load_accounts();
        if let Some(p) = open.or_else(|| app.cfg.current.clone()) {
            app.open(p);
        }
        app
    }

    pub fn start_splash(&mut self) {
        if self.cfg.splash && !desktop::reduce_motion() {
            self.splash = Some(splash::Splash::default());
        }
    }

    fn warn_damage(&mut self) {
        let n = self.cfg.repos.len();
        let (text, detail) = match &self.cfg.damage {
            None => return,
            Some(Damage::Saved(p)) => (
                format!("Parte de tu configuración no se pudo leer. Recuperé {n} repositorios."),
                format!("El archivo original quedó guardado en:\n{}", p.display()),
            ),
            Some(Damage::Locked) => (
                "No se pudo leer tu configuración. Para no perderla, los cambios de esta sesión no se guardarán.".into(),
                "Revisa los permisos de la carpeta de configuración de Ramal y vuelve a abrir la app.".into(),
            ),
        };
        self.toasts.push(Toast { text, error: Some(GitError::new(detail)), born: Instant::now(), action: None });
    }

    // ------------------------------------------------------------ lectura

    fn open(&mut self, path: PathBuf) {
        self.eng.run(LaneId::Open, 0, move |r| {
            let result = RepoInfo::open(&path);
            r.send(Event::Opened { path, result });
        });
    }

    fn relocated(&mut self, old: &Path, new: PathBuf) {
        self.cfg.relocate(old, &new);
        self.repos.remove(old);
        if let Some(d) = self.drafts.remove(old) {
            self.drafts.insert(new.clone(), d);
        }
        self.load_repos();
        self.open(new);
    }

    /// Un repositorio de la lista cuya carpeta ya no existe: qué se puede hacer.
    fn lost(&mut self, path: PathBuf) {
        let url = self.cfg.repo(&path).and_then(|r| r.url.clone());
        let inside = repos::submodule(&path).map(|s| s.0);
        if url.is_none() && inside.is_none() {
            self.cmds.push(Cmd::LoadHosted);
        }
        self.modal = Some(Modal::Lost { path, url, found: Vec::new(), inside });
    }

    /// Lee en paralelo el estado de todos los repositorios de la lista.
    fn load_repos(&mut self) {
        self.repos_at = Some(Instant::now());
        let paths: Vec<PathBuf> = self.cfg.repos.iter().map(|r| r.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        self.eng.run(LaneId::Repos, 0, move |r| {
            r.send(Event::Metas(paths.iter().map(|p| (p.clone(), repos::meta(p))).collect()));
            repos::for_each(&paths, 6, |_, p| r.send(Event::Summary(p.clone(), repos::summary(p))));
        });
    }

    fn load_accounts(&mut self) {
        self.eng.run(LaneId::Background, 0, |r| r.send(Event::Accounts(github::accounts())));
    }

    fn opened(&mut self, info: RepoInfo) {
        let mut tab = Tab::Changes;
        if self.palette.as_ref().is_some_and(|p| p.scope != palette::Scope::All) {
            self.palette = None;
        }
        if let Some(s) = self.session.take() {
            tab = s.tab;
            self.drafts.insert(s.info.root.clone(), s.draft);
        }
        let id = self.next_session;
        self.next_session += 1;
        let known = self.cfg.repo(&info.root).is_some();
        self.cfg.opened(&info.root);
        if !known {
            self.show_new();
        }
        let mut s = Session::new(id, info);
        s.name = self.cfg.label(&s.info.root);
        s.last_fetch = self.fetched.get(&s.info.common_dir).copied();
        s.show_tab(tab);
        s.draft = self.drafts.get(&s.info.root).cloned().unwrap_or_default();
        s.watcher = RepoWatcher::new(&s.info, self.eng.reply(id));
        let root = s.info.root.clone();
        self.session = Some(s);
        self.refresh(true);
        self.eng.run(LaneId::Detail, id, move |r| {
            let (n, e) = ops::identity(&root);
            r.send(Event::Identity(n, e));
        });
    }

    /// Relee el estado; `refs` incluye ramas, stashes y remotos.
    fn refresh(&mut self, refs: bool) {
        let Some(s) = &mut self.session else { return };
        let seen = s.watcher.as_ref().map_or(0, RepoWatcher::take);
        if refs || seen & watcher::GIT != 0 {
            s.refs_owed.ask();
        }
        let owed = s.refs_owed.clone();
        s.dirty = false;
        s.last_refresh = Instant::now();
        let info = s.info.clone();
        self.eng.run(LaneId::Status, s.id, move |r| {
            let refs = owed.take();
            let t = Instant::now();
            let result = status::load(&info);
            r.send(Event::Status { result, took: t.elapsed() });
            if refs {
                r.send(Event::Refs(Refs::load(&info.root)));
            }
        });
    }

    fn load_diff(&mut self) {
        let opts = self.opts;
        let Some(s) = &self.session else { return };
        let root = s.info.root.clone();
        match s.tab {
            Tab::Changes => {
                let Some(f) = s.selected_file().cloned() else { return };
                let unborn = s.status.head.is_none();
                let shown = preview::shown(&s.changes.pane, &DiffKey::Worktree { path: f.path.clone() });
                self.eng.run(LaneId::Diff, s.id, move |r| {
                    let result = diff::worktree(&root, &f, unborn, opts);
                    let binary = result.as_ref().is_ok_and(|d| d.binary);
                    let sizes = if binary { diff::sizes(&root, &f) } else { (None, None) };
                    let media = preview::load(&f.path, opts, shown, || {
                        // Tamaño y fecha bastan para saber si cambió en disco.
                        let m = std::fs::metadata(root.join(&f.path)).ok();
                        format!("{:?}", m.map(|m| (m.len(), m.modified().ok())))
                    }, |o| diff::worktree(&root, &f, unborn, o), |rel, old| {
                        if old {
                            let from = f.orig.as_deref().unwrap_or(rel);
                            (f.kind != status::FileKind::New).then(|| media::Source::Git(root.clone(), format!("HEAD:{from}")))
                        } else {
                            Some(media::Source::Disk(root.clone(), rel.to_owned()))
                        }
                    });
                    r.send(Event::Diff { key: DiffKey::Worktree { path: f.path }, result, sizes, media });
                });
            }
            Tab::History | Tab::Incoming => {
                let (Some(d), Some(path)) = (s.history.detail.clone(), s.history.file.clone()) else { return };
                let shown = preview::shown(&s.history.pane, &DiffKey::Commit { sha: d.sha.clone(), path: path.clone() });
                self.eng.run(LaneId::Diff, s.id, move |r| {
                    let orig = d.files.iter().find(|f| f.path == path).and_then(|f| f.orig.as_deref());
                    let (from, to) = d.between(&path);
                    let result = diff::commit(&root, from, &to, &path, orig, opts);
                    let media = preview::load(&path, opts, shown, || to.clone(), |o| {
                        diff::commit(&root, from, &to, &path, orig, o)
                    }, |rel, old| {
                        let (rev, rel) = if old { (from?, orig.unwrap_or(rel)) } else { (to.as_str(), rel) };
                        Some(media::Source::Git(root.clone(), format!("{rev}:{rel}")))
                    });
                    r.send(Event::Diff { key: DiffKey::Commit { sha: d.sha.clone(), path }, result, sizes: (None, None), media });
                });
            }
        }
    }

    fn load_log(&mut self, more: bool) {
        let Some(s) = &mut self.session else { return };
        if s.status.head.is_none() {
            s.history = session::History { incoming: s.history.incoming, loaded: true, ..Default::default() };
            return;
        }
        let h = &mut s.history;
        if h.incoming {
            (h.loading, h.stale) = (true, false);
            let root = s.info.root.clone();
            self.eng.run(LaneId::Log, s.id, move |r| {
                let result = log::incoming(&root);
                let any = result.as_ref().is_ok_and(|p| !p.commits.is_empty());
                let conflicts = if any { log::incoming_conflicts(&root).ok() } else { Some(Vec::new()) };
                let files = if any { log::incoming_detail(&root).map(|d| d.files).unwrap_or_default() } else { Vec::new() };
                r.send(Event::Incoming { result, files, conflicts });
            });
            return;
        }
        if more && (h.complete || h.loading) {
            return;
        }
        h.loading = true;
        h.stale = false;
        let (skip, graph) = if more { (h.commits.len(), h.graph.clone()) } else { (0, Default::default()) };
        let query = h.query.trim().to_owned();
        h.applied = query.clone();
        let root = s.info.root.clone();
        self.eng.run(LaneId::Log, s.id, move |r| {
            let result =
                if query.is_empty() { log::page(&root, "HEAD", skip, graph) } else { log::search(&root, "HEAD", &query) };
            let unpushed = if skip == 0 { log::unpushed(&root) } else { Vec::new() };
            r.send(Event::Log { query, skip, result, unpushed });
        });
    }

    fn load_detail(&mut self, sha: String) {
        let Some(s) = &self.session else { return };
        let root = s.info.root.clone();
        let stash = s.refs.stashes.iter().any(|x| x.sha == sha);
        self.eng.run(LaneId::Detail, s.id, move |r| {
            r.send(Event::Detail(match &*sha {
                log::ALL => log::incoming_detail(&root),
                _ if stash => log::stash_detail(&root, &sha),
                _ => log::detail(&root, &sha),
            }));
        });
    }

    // ------------------------------------------------------------ eventos

    fn pump(&mut self) {
        while let Ok((sid, ev)) = self.eng.rx.try_recv() {
            self.event(sid, ev);
        }
    }

    fn event(&mut self, sid: u64, ev: Event) {
        // Lo que no depende del repositorio abierto.
        let ev = match ev {
            Event::Opened { path, result } => {
                match result {
                    Ok(info) => self.opened(info),
                    Err(_) if !path.exists() && self.cfg.repo(&path).is_some() => self.lost(path),
                    Err(_) if !path.exists() => {
                        self.fail(GitError::new(format!("Ya no existe la carpeta {}", path.display())));
                    }
                    Err(e) if e.detail.contains("not a git repository") => self.modal = Some(Modal::NotARepo(path)),
                    Err(e) => self.fail(e),
                }
                return;
            }
            Event::Hosted(r) => {
                self.hosted = Some(r);
                return;
            }
            Event::Progress(p) => {
                if let Some(b) = &mut self.busy {
                    b.progress = p;
                }
                return;
            }
            Event::Done { result } => {
                self.done(sid, result);
                return;
            }
            Event::Identity(n, e) => {
                self.identity = (n, e);
                return;
            }
            Event::Metas(m) => {
                self.cfg.remember(m.iter().filter_map(|(p, x)| Some((p.as_path(), x.url.as_deref()?))));
                for (p, mut meta) in m {
                    if meta.gone {
                        // Sin carpeta que leer: lo último que se supo.
                        let url = self.cfg.repo(&p).and_then(|r| r.url.as_deref());
                        meta = Meta { gone: true, parent: meta.parent, ..Meta::of(url) };
                    }
                    self.repos.entry(p).or_default().meta = meta;
                }
                return;
            }
            Event::Summary(p, s) => {
                self.repos.entry(p).or_default().summary = Some(s);
                return;
            }
            Event::BackgroundFetch { key, result, summary } => {
                self.quiet_done(key, result, summary);
                return;
            }
            Event::FetchStep => {
                if let Some(f) = &mut self.fetch_all {
                    f.done += 1;
                }
                return;
            }
            Event::FetchDone(failed) => {
                self.fetch_all = None;
                self.fetched_all(failed);
                // Los que no cambiaron en el remoto pueden haber cambiado aquí.
                self.load_repos();
                return;
            }
            Event::Imported(r) => {
                match r {
                    Ok(v) => self.add_repos(v),
                    Err(e) => self.fail(e),
                }
                return;
            }
            Event::Scanned(dir, found) => {
                let new: Vec<_> = found.into_iter().filter(|p| self.cfg.repo(p).is_none()).map(|p| (p, true)).collect();
                if new.is_empty() {
                    self.toast(format!("No hay repositorios nuevos en {}", palette::tilde(&dir)));
                } else {
                    self.modal = Some(Modal::Found(new));
                }
                return;
            }
            Event::Accounts(a) => {
                self.accounts = Some(a);
                return;
            }
            Event::Login(code) => {
                if let Some(l) = &mut self.login {
                    l.code = Some(code);
                }
                return;
            }
            Event::LoginDone(r) => {
                self.login = None;
                match r {
                    Ok(()) => self.toast("Sesión iniciada"),
                    Err(e) => self.fail(e),
                }
                self.hosted = None;
                self.load_accounts();
                return;
            }
            other => other,
        };
        let Some(s) = self.session.as_mut().filter(|s| s.id == sid) else { return };
        match ev {
            Event::Status { result: Ok(st), took } => {
                s.cost = took;
                self.repos.entry(s.info.root.clone()).or_default().summary = Some(Summary::of(&st));
                let moved = s.set_status(st);
                if moved {
                    s.outdated();
                }
                if s.tab == Tab::Changes {
                    self.load_diff();
                }
                self.sync_log();
            }
            Event::Status { result: Err(e), .. } => {
                s.loaded = true;
                self.fail(e);
            }
            Event::Refs(Ok(r)) => {
                if *s.refs != r {
                    s.outdated();
                }
                s.set_refs(r);
                self.sync_log();
            }
            // Se intenta de nuevo con la próxima lectura.
            Event::Refs(Err(_)) => s.refs_owed.ask(),
            Event::Log { query, skip, result, unpushed } => {
                let h = &mut s.history;
                if h.incoming || query != h.applied {
                    return;
                }
                h.loading = false;
                h.loaded = true;
                match result {
                    Ok(p) => {
                        if skip == 0 {
                            h.commits.clear();
                            h.unpushed = unpushed.into_iter().collect();
                        }
                        h.commits.truncate(skip);
                        h.commits.extend(p.commits);
                        (h.graph, h.complete) = (p.graph, p.complete);
                        let stashes = &s.refs.stashes;
                        let known = |x: &String| h.commits.iter().any(|c| *c.sha == **x) || stashes.iter().any(|t| t.sha == *x);
                        let keep = h.selected.as_ref().is_some_and(known);
                        if !keep && let Some(first) = h.commits.first().map(|c| c.sha.to_string()) {
                            self.cmds.push(Cmd::SelectCommit(first));
                        }
                    }
                    Err(e) => self.fail(e),
                }
            }
            Event::Incoming { result, files, conflicts } => {
                let h = &mut s.history;
                if !h.incoming {
                    return;
                }
                (h.loading, h.loaded, h.complete) = (false, true, true);
                h.arriving = files;
                h.conflicts = conflicts.map(|c| c.into_iter().collect());
                match result {
                    Ok(p) if p.commits.is_empty() => {
                        h.commits.clear();
                        (h.selected, h.detail, h.file) = (None, None, None);
                        h.pane.reset();
                    }
                    Ok(p) => {
                        let all = log::Commit {
                            sha: log::ALL.into(),
                            parents: Box::default(),
                            author: Box::default(),
                            email: Box::default(),
                            time: 0,
                            date: Box::default(),
                            refs: Box::default(),
                            subject: "Todos los cambios juntos".into(),
                            graph: Default::default(),
                        };
                        h.commits = std::iter::once(all).chain(p.commits).collect();
                        // El resumen también cambia cuando llegan más commits: se relee siempre.
                        let keep = h.selected.take().filter(|x| h.commits.iter().any(|c| *c.sha == **x));
                        self.cmds.push(Cmd::SelectCommit(keep.unwrap_or(log::ALL.into())));
                    }
                    Err(e) => self.fail(e),
                }
            }
            Event::Detail(Ok(d)) => {
                let h = &mut s.history;
                if h.selected.as_deref() != Some(&d.sha) {
                    return;
                }
                let keep = h.file.as_ref().is_some_and(|p| d.files.iter().any(|f| f.path == *p));
                if !keep {
                    h.file = d.files.first().map(|f| f.path.clone());
                }
                if h.file.is_none() {
                    h.pane.reset();
                }
                h.detail = Some(Arc::new(d));
                self.load_diff();
            }
            Event::Detail(Err(e)) => self.fail(e),
            Event::Diff { key, result, sizes, media } => match &key {
                DiffKey::Worktree { path } => {
                    if s.changes.selected.as_deref() == Some(path) {
                        s.receive_worktree_diff(path.clone(), result, sizes, self.opts);
                        s.changes.pane.show_media(media);
                    }
                }
                DiffKey::Commit { sha, path } => {
                    let h = &mut s.history;
                    if h.selected.as_deref() == Some(sha) && h.file.as_deref() == Some(path) {
                        h.pane.receive(key, result, sizes);
                        h.pane.show_media(media);
                    }
                }
            },
            Event::FilesChanged => s.dirty = true,
            Event::Written(result) => self.written(result),
            _ => {}
        }
    }

    /// Recarga el historial solo si se está viendo y quedó viejo.
    fn sync_log(&mut self) {
        let Some(s) = &self.session else { return };
        if s.loaded && s.tab != Tab::Changes && (s.history.stale || !s.history.loaded) && !s.history.loading {
            self.load_log(false);
        }
    }

    fn written(&mut self, result: Result<Written, GitError>) {
        // Lo cancelado llega tarde: puede haber ya otro pedido en camino.
        let cancelled = result.as_ref().is_err_and(|e| e.cancelled);
        let Some(s) = self.session.as_mut().filter(|s| s.writing.is_some() && !cancelled) else { return };
        s.writing = None;
        match result {
            Ok(Written::Message(m)) => {
                s.draft.set(&m);
                s.draft.written = Some(s.draft.message());
                self.toasts.retain(|t| t.error.is_none());
            }
            Ok(Written::Secrets(found)) => self.modal = Some(Modal::Secrets { found, writing: true }),
            Ok(Written::SignIn(cmd)) => {
                self.modal = Some(Modal::confirm(
                    &format!("Falta iniciar sesión en {}", self.cfg.ai_writer.name()),
                    &format!("Ejecuta esto en la terminal y vuelve a intentarlo:\n{cmd}"),
                    "Copiar comando",
                    Cmd::CopyText(cmd),
                ));
            }
            Err(e) => self.fail(e),
        }
    }

    fn done(&mut self, sid: u64, result: Result<Outcome, GitError>) {
        let busy = self.busy.take();
        let current = self.session.as_ref().is_some_and(|s| s.id == sid);
        if result.is_ok() && busy.as_ref().is_some_and(|b| b.remote) {
            // Hubo conexión: lo que falló antes ya no cuenta.
            self.offline = None;
            if let Some(s) = self.session.as_ref().filter(|_| current) {
                self.failed.remove(&s.info.common_dir);
            }
        }
        if result.is_ok() {
            // Si algo salió bien después, el error anterior ya no viene al caso.
            self.toasts.retain(|t| t.error.is_none());
        }
        match result {
            Ok(Outcome::Quiet) => {}
            Ok(Outcome::Toast(t)) => self.toast(t),
            Ok(Outcome::Fetched(t)) => self.toast(t),
            Ok(Outcome::Cloned(p)) => {
                self.toast("Repositorio clonado");
                // A la lista antes de abrirlo: que quede aunque algo falle después.
                let p = p.canonicalize().unwrap_or(p);
                self.cfg.merge(vec![Repo::new(&p)]);
                self.show_new();
                self.open(p);
            }
            Ok(Outcome::Committed) => {
                let amended = self.session.as_ref().is_some_and(|s| current && s.draft.amend);
                if let Some(s) = self.session.as_mut().filter(|_| current) {
                    s.draft = Draft::default();
                    s.changes.partial.clear();
                }
                // Deshacer una corrección quitaría también el commit de antes.
                if current && !amended {
                    self.offer("Commit creado", "Deshacer", Cmd::UndoCommit);
                } else {
                    self.toast(if amended { "Commit corregido" } else { "Commit creado" });
                }
            }
            Ok(Outcome::Secrets(found)) => {
                if current {
                    self.modal = Some(Modal::Secrets { found, writing: false });
                }
            }
            Ok(Outcome::Uncommitted(m)) => {
                if let Some(s) = self.session.as_mut().filter(|_| current)
                    && s.draft.is_empty()
                {
                    s.draft.set(&m);
                }
                self.toast("Commit deshecho. Sus cambios siguen aquí.");
            }
            Ok(Outcome::Message(m)) => {
                if let Some(s) = self.session.as_mut().filter(|_| current) {
                    s.draft.set(&m);
                    s.draft.amended = Some(s.draft.message());
                }
            }
            Err(e) => match busy.and_then(|b| b.switching) {
                Some((name, remote)) if current && e.detail.contains("would be overwritten by") => {
                    self.modal = Some(Modal::SwitchBlocked { name, remote });
                }
                _ => self.fail(e),
            },
        }
        if current {
            self.refresh(true);
        }
    }

    /// Un filtro puesto escondería el repositorio recién agregado.
    fn show_new(&mut self) {
        self.picker.query.clear();
        self.only_pending = false;
        self.load_repos();
    }

    fn add_repos(&mut self, found: Vec<Repo>) {
        let n = self.cfg.merge(found);
        self.toast(match n {
            0 => "Tu lista ya estaba al día".into(),
            1 => "1 repositorio agregado".into(),
            _ => format!("{n} repositorios agregados"),
        });
        // Lo recién agregado queda a la vista.
        if n > 0 && self.session.is_some() {
            self.picker = palette::Picker::default();
            self.palette = Some(palette::State::list(palette::Scope::Repos));
        }
        if let Some(s) = &mut self.session {
            s.name = self.cfg.label(&s.info.root);
        }
        self.load_repos();
    }

    // ----------------------------------------------------------- comandos

    /// Lanza una operación que modifica el repositorio. Solo una a la vez.
    fn op(&mut self, label: &str, f: impl FnOnce(&RepoInfo) -> Result<Outcome, GitError> + Send + 'static) {
        let Some(s) = &self.session else { return };
        if self.busy.is_some() {
            return;
        }
        let (id, info) = (s.id, s.info.clone());
        self.busy = Some(Busy::new(label));
        self.eng.run(LaneId::Ops, id, move |r| r.send(Event::Done { result: f(&info) }));
    }

    /// Como `op`, para lo que puede tardar: informa su avance y se puede cancelar.
    fn long_op(
        &mut self,
        label: &str,
        f: impl FnOnce(&RepoInfo, &Cancel, &mut dyn FnMut(Progress)) -> Result<Outcome, GitError> + Send + 'static,
    ) {
        let Some(s) = self.session.as_ref().filter(|_| self.busy.is_none()) else { return };
        let (id, info, cancel) = (s.id, s.info.clone(), Cancel::default());
        self.busy = Some(Busy { cancel: Some(cancel.clone()), ..Busy::new(label) });
        self.eng.run(LaneId::Ops, id, move |r| {
            let result = f(&info, &cancel, &mut steps(r));
            r.send(Event::Done { result });
        });
    }

    fn net(
        &mut self,
        label: &str,
        f: impl FnOnce(&Cancel, &mut dyn FnMut(Progress)) -> Result<Outcome, GitError> + Send + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        let id = self.session.as_ref().map_or(0, |s| s.id);
        let quiet = self.session.as_ref().and_then(|s| self.quiet.get(&s.info.common_dir));
        let wait: Vec<_> = quiet.map(|q| (q.cancel.cancel(), q.done.clone()).1).into_iter().collect();
        let cancel = Cancel::default();
        self.busy = Some(Busy { cancel: Some(cancel.clone()), remote: true, ..Busy::new(label) });
        self.eng.run(LaneId::Ops, id, move |r| {
            settle(&wait);
            let result = f(&cancel, &mut steps(r));
            r.send(Event::Done { result });
        });
    }

    fn account(&mut self, f: impl FnOnce() -> Result<(), GitError> + Send + 'static) {
        self.accounts = None;
        self.hosted = None;
        self.eng.run(LaneId::Background, 0, move |r| {
            if let Err(e) = f() {
                r.send(Event::LoginDone(Err(e)));
            }
            r.send(Event::Accounts(github::accounts()));
        });
    }

    fn root(&self) -> PathBuf {
        self.session.as_ref().map(|s| s.info.root.clone()).unwrap_or_default()
    }

    fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        let quiet = |r: crate::git::Result<()>| r.map(|()| Outcome::Quiet);
        match cmd {
            Cmd::Open(p) => self.open(p),
            Cmd::PickFolder => {
                if let Some(p) = rfd::FileDialog::new().set_title("Elige la carpeta del repositorio").pick_folder() {
                    self.open(p);
                }
            }
            Cmd::Forget(p) => {
                self.cfg.forget(&p);
                self.repos.remove(&p);
                if self.session.as_ref().is_some_and(|s| s.info.root == p) {
                    self.session = None;
                }
            }
            Cmd::Refresh => {
                if let Some(s) = &mut self.session {
                    s.outdated();
                }
                self.refresh(true);
            }
            Cmd::Tab(t) => {
                // La lista vive en el panel lateral.
                if !self.cfg.sidebar {
                    self.run(ctx, Cmd::ToggleSidebar);
                }
                if let Some(s) = &mut self.session {
                    // Lo que sonaba deja de estar a la vista.
                    s.changes.pane.hush();
                    s.history.pane.hush();
                    s.show_tab(t);
                }
                self.sync_log();
                self.load_diff();
            }
            Cmd::SelectFile(p) => {
                if let Some(s) = &mut self.session {
                    s.changes.selected = Some(p);
                    s.changes.reveal = true;
                }
                self.load_diff();
            }
            Cmd::SelectCommit(sha) => {
                if let Some(s) = &mut self.session {
                    s.history.selected = Some(sha.clone());
                    s.history.reveal = true;
                }
                self.load_detail(sha);
            }
            Cmd::ShowStash(sha) => {
                self.run(ctx, Cmd::Tab(Tab::History));
                self.run(ctx, Cmd::SelectCommit(sha));
            }
            Cmd::SelectCommitFile(p) => {
                if let Some(s) = &mut self.session {
                    s.history.file = Some(p);
                }
                self.load_diff();
            }
            Cmd::ReloadDiff => {
                self.cfg.ignore_space = self.opts.ignore_space;
                self.cfg.save();
                self.load_diff();
            }
            Cmd::LoadMoreLog => self.load_log(true),
            Cmd::Exclude(paths) => {
                if let Some(s) = &mut self.session {
                    s.set_included(paths.iter().map(String::as_str), false);
                }
            }
            Cmd::Commit | Cmd::CommitAnyway => {
                let check = self.cfg.check_secrets && matches!(cmd, Cmd::Commit);
                let Some(s) = &self.session else { return };
                if self.identity.0.is_empty() || self.identity.1.is_empty() {
                    self.modal = Some(Modal::settings(self));
                    self.toast("Antes del primer commit, escribe tu nombre y correo.");
                    return;
                }
                let req = s.commit_request();
                let (target, unborn) = (s.commit_target(), s.status.head.is_none());
                self.long_op("Creando commit", move |i, cancel, on| {
                    let found = if check { secrets::scan(&i.root, unborn, &target) } else { Vec::new() };
                    if !found.is_empty() {
                        return Ok(Outcome::Secrets(found));
                    }
                    ops::commit_with(i, &req, cancel, on).map(|()| Outcome::Committed)
                });
            }
            Cmd::Write if self.session.as_ref().is_some_and(|s| s.draft.is_own()) => {
                self.modal = Some(Modal::confirm(
                    "Reemplazar tu mensaje",
                    &format!("{} escribirá otro y se perderá lo que tienes escrito.", self.cfg.ai_writer.name()),
                    "Reemplazar",
                    Cmd::WriteAnyway,
                ));
            }
            Cmd::Write | Cmd::WriteAnyway => {
                let Some(s) = self.session.as_mut().filter(|s| changes::can_write(s)) else { return };
                let (target, unborn, amend) = (s.commit_target(), s.status.head.is_none(), s.draft.amend);
                let (id, root, cancel, by) = (s.id, s.info.root.clone(), Cancel::default(), self.cfg.ai_writer);
                s.writing = Some(Writing(cancel.clone()));
                self.eng.run(LaneId::Write, id, move |r| {
                    let amends = amend.then(|| ops::last_message(&root).ok()).flatten();
                    let input = ai::Input { target, patches: Vec::new(), unborn, amends };
                    r.send(Event::Written(ai::write(&root, &input, by, &cancel)));
                });
            }
            Cmd::CancelWrite => {
                if let Some(s) = &mut self.session {
                    s.writing = None;
                }
            }
            Cmd::UndoCommit => {
                self.op("Deshaciendo commit", |i| ops::undo_commit(&i.root).map(Outcome::Uncommitted));
            }
            Cmd::SetAmend(on) => {
                let Some(s) = &mut self.session else { return };
                s.draft.amend = on;
                // Al arrepentirse, el mensaje prestado se devuelve si nadie lo tocó.
                if !on && s.draft.amended.take().is_some_and(|m| m == s.draft.message()) {
                    s.draft.set("");
                }
                if on && s.draft.is_empty() {
                    self.op("Leyendo mensaje", |i| ops::last_message(&i.root).map(Outcome::Message));
                }
            }
            Cmd::Discard(files) => {
                let text = match files.len() {
                    1 => "Cambios descartados. Hay una copia en la Papelera.".into(),
                    n => format!("Cambios de {n} archivos descartados. Hay copias en la Papelera."),
                };
                self.op("Descartando", move |i| ops::discard(i, &files).map(|()| Outcome::Toast(text)));
            }
            Cmd::DiscardLines(path, lines) => {
                let Some(d) = self.session.as_ref().and_then(|s| s.changes.pane.diff.clone()) else { return };
                self.op("Descartando líneas", move |i| quiet(ops::discard_lines(i, &path, &d, &lines)));
            }
            Cmd::Ignore(p) => self.op("Actualizando .gitignore", move |i| quiet(ops::ignore(&i.root, &p))),
            Cmd::Resolve(p, side) => self.op("Resolviendo conflicto", move |i| quiet(ops::resolve(&i.root, &p, side))),
            Cmd::Continue => {
                let Some(s) = &self.session else { return };
                let Some(op) = s.status.pending else { return };
                let (st, msg) = (s.status.clone(), s.draft.message());
                self.op("Continuando", move |i| {
                    ops::continue_pending(i, op, &st.files, &msg)
                        .map(|()| Outcome::Toast(format!("{} terminada", op.label())))
                });
            }
            Cmd::Abort => {
                let Some(op) = self.session.as_ref().and_then(|s| s.status.pending) else { return };
                self.op("Abortando", move |i| quiet(ops::abort_pending(&i.root, op)));
            }
            Cmd::Switch { name, remote } => {
                let target = (name.clone(), remote);
                let label = format!("Cambiando a {name}");
                self.op(&label, move |i| quiet(ops::switch(&i.root, &name, remote)));
                if let Some(b) = &mut self.busy {
                    b.switching = Some(target);
                }
            }
            Cmd::SwitchStashing { name, remote } => {
                let from = self.session.as_ref().map(Session::branch_label).unwrap_or_default();
                self.op("Guardando y cambiando de rama", move |i| {
                    ops::switch_stashing(&i.root, &from, &name, remote)
                        .map(|()| Outcome::Toast(format!("Tus cambios de {from} quedaron en un borrador")))
                });
            }
            Cmd::CreateBranch { name, from } => {
                self.op("Creando rama", move |i| quiet(ops::create_branch(&i.root, &name, from.as_deref())));
            }
            Cmd::RenameBranch { old, new } => {
                self.op("Renombrando rama", move |i| quiet(ops::rename_branch(&i.root, &old, &new)));
            }
            Cmd::DeleteBranch(n) => self.op("Eliminando rama", move |i| {
                ops::delete_branch(&i.root, &n).map(|()| Outcome::Toast(format!("Rama {n} eliminada")))
            }),
            Cmd::Merge(n) => self.op("Fusionando", move |i| {
                ops::merge(&i.root, &n).map(|()| Outcome::Toast(format!("{n} fusionada")))
            }),
            Cmd::Revert(sha, m) => self.op("Revirtiendo commit", move |i| {
                ops::revert(&i.root, &sha, m).map(|()| Outcome::Toast("Commit revertido".into()))
            }),
            Cmd::CherryPick(sha, m) => self.op("Aplicando commit", move |i| {
                ops::cherry_pick(&i.root, &sha, m).map(|()| Outcome::Toast("Commit aplicado".into()))
            }),
            Cmd::Tag { name, sha } => self.op("Creando etiqueta", move |i| {
                ops::tag(&i.root, &name, &sha).map(|()| Outcome::Toast(format!("Etiqueta {name} creada")))
            }),
            Cmd::StashPush(m, files) => self.op("Guardando en borrador", move |i| {
                let done = if files.is_empty() { ops::stash_push(&i.root, &m) } else { ops::stash_files(&i.root, &files, &m) };
                done.map(|()| Outcome::Toast("Guardado en Borradores".into()))
            }),
            Cmd::StashPop(id) => self.op("Recuperando cambios", move |i| {
                ops::stash_pop(&i.root, &id).map(|()| Outcome::Toast("Borrador recuperado".into()))
            }),
            Cmd::StashDrop(id) => self.op("Eliminando stash", move |i| quiet(ops::stash_drop(&i.root, &id))),
            Cmd::Fetch => {
                let Some(s) = &self.session else { return };
                let Some(r) = s.refs.remote_for(s.status.upstream.as_deref()).map(|r| r.name.clone()) else { return };
                let root = self.root();
                self.net("Buscando cambios", move |c, on| {
                    ops::fetch(&root, &r, c, on).map(|()| Outcome::Fetched("Al día con el remoto".into()))
                });
            }
            Cmd::Pull => {
                let root = self.root();
                self.net("Trayendo cambios", move |c, on| {
                    ops::pull(&root, c, on).map(|()| Outcome::Toast("Cambios traídos".into()))
                });
            }
            Cmd::Push { force } => {
                let Some(s) = &self.session else { return };
                let Some(r) = s.refs.remote_for(s.status.upstream.as_deref()).map(|r| r.name.clone()) else {
                    self.modal = Some(Modal::AddRemote(String::new()));
                    return;
                };
                let Some(branch) = s.status.branch.clone() else { return };
                let up = s.status.published().then(|| s.status.upstream.clone()).flatten();
                let (root, remote) = (self.root(), r);
                self.net("Enviando", move |c, on| {
                    let p = Push { remote: &remote, branch: &branch, upstream: up.as_deref(), force };
                    ops::push(&root, &p, c, on).map(|()| Outcome::Toast(format!("{branch} enviada a {remote}")))
                });
            }
            Cmd::AddRemote(url) => self.op("Agregando remoto", move |i| {
                ops::set_origin(&i.root, url.trim())
                    .map(|()| Outcome::Toast("Remoto agregado. Ya puedes publicar la rama.".into()))
            }),
            Cmd::Clone { url, dest } => {
                self.cfg.clone_dir = dest.parent().map(Into::into);
                self.cfg.save();
                self.net("Clonando", move |c, on| ops::clone(&url, &dest, c, on).map(|()| Outcome::Cloned(dest)));
            }
            // En su misma carpeta: conserva el nombre y el sitio en la lista.
            Cmd::Restore { url, path } => {
                self.net("Descargando", move |c, on| {
                    match repos::submodule(&path) {
                        Some((top, rel)) => ops::submodule(&top, &rel, c, on)?,
                        None => ops::clone(&url, &path, c, on)?,
                    }
                    Ok(Outcome::Cloned(path))
                });
            }
            Cmd::Locate(old) => {
                let Some(p) = rfd::FileDialog::new().set_title("Elige dónde está ahora").pick_folder() else {
                    self.lost(old);
                    return;
                };
                match RepoInfo::open(&p) {
                    Ok(i) => self.relocated(&old, i.root),
                    Err(_) => self.fail(GitError::new(format!("{} no es un repositorio de Git", palette::tilde(&p)))),
                }
            }
            Cmd::Init(p) => match ops::init(&p) {
                Ok(()) => self.open(p),
                Err(e) => self.fail(e),
            },
            Cmd::SetIdentity(n, e) => {
                let dir = self.session.as_ref().map_or_else(crate::config::home, |s| s.info.root.clone());
                match ops::set_identity(&dir, &n, &e) {
                    Ok(()) => self.identity = (n, e),
                    Err(e) => self.fail(e),
                }
            }
            Cmd::LoadHosted => {
                if !matches!(self.hosted, Some(Ok(_))) {
                    self.hosted = None;
                    self.eng.run(LaneId::Background, 0, |r| r.send(Event::Hosted(github::repos())));
                }
            }
            Cmd::CancelOp => {
                if let Some(c) = self.busy.as_ref().and_then(|b| b.cancel.as_ref()) {
                    c.cancel();
                }
            }
            Cmd::Show(m) => {
                if matches!(*m, Modal::Clone { .. }) {
                    self.cmds.push(Cmd::LoadHosted);
                }
                self.modal = Some(*m);
            }
            // Repetir el atajo la cierra.
            Cmd::Palette(scope) if self.palette.as_ref().is_some_and(|p| p.scope == scope) => self.palette = None,
            Cmd::Palette(palette::Scope::All) => self.palette = Some(palette::State::all(self)),
            Cmd::Palette(scope) => {
                self.picker = palette::Picker::open();
                self.palette = Some(palette::State::list(scope));
            }
            Cmd::OpenUrl(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
            Cmd::OpenEditor(rel) => {
                let p = rel.map_or_else(|| self.root(), |r| self.root().join(r));
                if let Err(e) = platform::open_editor(&self.cfg.editor, &self.root(), &p) {
                    self.fail(GitError::new(e));
                }
            }
            Cmd::Reveal(rel) => platform::reveal(&rel.map_or_else(|| self.root(), |r| self.root().join(r))),
            Cmd::Terminal => platform::terminal(&self.root()),
            Cmd::CopyText(t) => {
                ctx.copy_text(t);
                self.toast("Copiado");
            }
            Cmd::ToggleSidebar => {
                self.cfg.sidebar = !self.cfg.sidebar;
                self.cfg.save();
            }
            Cmd::SaveConfig => {
                apply_theme(ctx, self.cfg.theme);
                self.cfg.save();
            }
            Cmd::ImportDesktop => self.eng.run(LaneId::Background, 0, |r| r.send(Event::Imported(repos::from_desktop()))),
            Cmd::ScanFolder => {
                if let Some(p) = rfd::FileDialog::new().set_title("Elige dónde buscar repositorios").pick_folder() {
                    self.toast("Buscando repositorios");
                    self.eng.run(LaneId::Background, 0, move |r| {
                        let found = repos::scan(&p);
                        r.send(Event::Scanned(p, found));
                    });
                }
            }
            Cmd::AddRepos(v) => self.add_repos(v.iter().map(|p| Repo::new(p)).collect()),
            Cmd::SetAlias(p, a) => {
                let a = a.trim().to_owned();
                self.cfg.update_repo(&p, |r| r.alias = (!a.is_empty()).then_some(a));
                if let Some(s) = self.session.as_mut().filter(|s| s.info.root == p) {
                    s.name = self.cfg.label(&p);
                }
            }
            Cmd::Pin(p, on) => self.cfg.update_repo(&p, |r| r.pinned = on),
            Cmd::ReloadRepos => self.load_repos(),
            Cmd::Touch => {
                if let Some(s) = &mut self.session {
                    s.fresh_for = sync::ON_CLICK;
                    self.failed.remove(&s.info.common_dir);
                    self.offline = None;
                }
                self.refresh(true);
            }
            Cmd::FetchAll => self.start_fetch_all(),
            Cmd::CancelFetchAll => {
                if let Some(f) = &self.fetch_all {
                    f.stop.cancel();
                }
            }
            Cmd::OpenWith(p, t) => match t {
                Tool::Folder => platform::reveal(&p),
                Tool::Terminal => platform::terminal(&p),
                Tool::Editor => {
                    if let Err(e) = platform::open_editor(&self.cfg.editor, &p, &p) {
                        self.fail(GitError::new(e));
                    }
                }
            },
            Cmd::Login => {
                if self.login.is_none() {
                    let cancel = Cancel::default();
                    self.login = Some(Login { code: None, cancel: cancel.clone() });
                    let r = self.eng.reply(0);
                    // Hilo propio: puede quedar minutos esperando al usuario.
                    std::thread::spawn(move || {
                        let result = github::login(&cancel, |c| r.send(Event::Login(c)));
                        r.send(Event::LoginDone(result));
                    });
                }
            }
            Cmd::CancelLogin => {
                if let Some(l) = &self.login {
                    l.cancel.cancel();
                }
            }
            Cmd::Logout(who) => self.account(move || github::logout(&who)),
            Cmd::SwitchAccount(who) => self.account(move || github::switch(&who)),
            Cmd::Publish { owner, name, private } => self.op("Publicando en GitHub", move |i| {
                github::publish(&i.root, &owner, &name, private)
                    .map(|()| Outcome::Toast(format!("Publicado en github.com/{owner}/{name}")))
            }),
        }
    }

    // ------------------------------------------------------------- tiempo

    /// Refresco por cambios en disco y fetch periódico.
    fn tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let gained = focused && !self.focused;
        self.focused = focused;
        let idle = self.busy.is_none();
        if ctx.input(|i| i.viewport().visible()) == Some(false) {
            // Oculta no relee nada en disco; solo sigue al tanto de los remotos.
            self.auto_fetch(ctx);
            return;
        }
        // Al volver a la ventana, los demás repositorios también pueden haber cambiado.
        if gained && self.repos_at.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
            self.load_repos();
        }
        let Some(s) = &mut self.session else { return };
        if gained {
            s.dirty = true;
            s.fresh_for = s.fresh_for.min(sync::ON_FOCUS);
        }
        if s.dirty && idle {
            // Se adapta a lo que cuesta leer este repositorio, y va más lento de fondo.
            let gap = if focused { Duration::from_millis(250) } else { Duration::from_secs(2) }.max(s.cost * 6);
            let since = s.last_refresh.elapsed();
            if since >= gap || gained {
                self.refresh(false);
            } else {
                ctx.request_repaint_after(gap - since);
            }
        }
        let Some(s) = &mut self.session else { return };
        if let Some(t) = s.history.typed_at {
            let wait = Duration::from_millis(180);
            if t.elapsed() >= wait {
                s.history.typed_at = None;
                self.load_log(false);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        self.auto_fetch(ctx);
    }

    /// Se aparta sin cerrarse.
    fn hide(&mut self, ctx: &egui::Context) {
        if let Some(s) = &mut self.session {
            s.changes.pane.hush();
            s.history.pane.hush();
        }
        self.cfg.save();
        if desktop::CAN_HIDE {
            desktop::hide();
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Todo lo que no es pintar. También corre con la ventana oculta.
    pub fn work(&mut self, ctx: &egui::Context) {
        let stay = self.resident && self.cfg.background;
        if self.resident && self.menu != Some(stay) {
            self.menu = Some(stay);
            desktop::menu(stay);
        }
        let tall = !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if self.tall != Some(tall) {
            self.tall = Some(tall);
            desktop::tall_title(tall);
        }
        if stay && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide(ctx);
        }
        self.sync_config(ctx);
        self.pump();
        self.tick(ctx);
        self.update_badge();
        self.drain(ctx);
    }

    /// Un comando puede encolar otro: se vacía hasta que no quede ninguno.
    fn drain(&mut self, ctx: &egui::Context) {
        while !self.cmds.is_empty() {
            for c in std::mem::take(&mut self.cmds) {
                self.run(ctx, c);
            }
            ctx.request_repaint();
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        const C: Modifiers = Modifiers::COMMAND;
        const CS: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if self.resident && self.cfg.background && (hit(C, Key::W) || hit(C, Key::Q)) {
            self.hide(ctx);
            return;
        }
        let open = self.session.is_some();
        let blocked = self.modal.is_some() || self.palette.is_some();
        if hit(C, Key::K) {
            self.cmds.push(Cmd::Palette(palette::Scope::All));
        }
        if open && self.modal.is_none() {
            for (m, k, scope) in [(C, Key::T, palette::Scope::Repos), (CS, Key::B, palette::Scope::Branches)] {
                if hit(m, k) {
                    self.cmds.push(Cmd::Palette(scope));
                }
            }
        }
        if blocked {
            return;
        }
        if hit(C, Key::O) {
            self.cmds.push(Cmd::PickFolder);
        }
        if hit(C, Key::Comma) {
            self.modal = Some(Modal::settings(self));
        }
        if hit(C, Key::Slash) {
            self.modal = Some(Modal::Shortcuts);
        }
        if hit(C, Key::F) || !open && hit(C, Key::T) {
            self.cfg.sidebar = true;
            let id = match self.session.as_ref().map(|s| s.tab) {
                Some(Tab::Changes) => Some(changes::filter_id()),
                Some(Tab::History) => Some(history::filter_id()),
                Some(Tab::Incoming) => None,
                None => Some(repolist::filter_id()),
            };
            if let Some(id) = id {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        if !open {
            return;
        }
        for (m, k, c) in [
            (CS, Key::N, Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None }))),
            (CS, Key::P, Cmd::Push { force: false }),
            (CS, Key::L, Cmd::Pull),
            (CS, Key::E, Cmd::OpenEditor(None)),
            (C, Key::Num1, Cmd::Tab(Tab::Changes)),
            (C, Key::Num2, Cmd::Tab(Tab::History)),
            (C, Key::Num3, Cmd::Tab(Tab::Incoming)),
            (C, Key::B, Cmd::ToggleSidebar),
        ] {
            if hit(m, k) {
                self.cmds.push(c);
            }
        }
        if hit(C, Key::R) {
            let remote = self.session.as_ref().is_some_and(|s| !s.refs.remotes.is_empty());
            self.cmds.push(if remote && self.busy.is_none() { Cmd::Fetch } else { Cmd::Refresh });
        }
        if hit(C, Key::Enter) && changes::can_commit(self.session.as_ref().unwrap(), self.busy.is_some()) {
            self.cmds.push(Cmd::Commit);
        }
    }

    // ------------------------------------------------------------- pintado

    pub fn draw(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let empty = self.session.is_none();
        // Recién instalado no hay nada que elegir: solo la bienvenida.
        let fresh = empty && self.cfg.repos.is_empty();
        let frame = Frame::new().fill(p.bg);
        let bar = (!fresh).then(|| Panel::top("barra").exact_size(topbar::HEIGHT).frame(frame).show(ui, |_| {}).response.rect);
        let side = (self.cfg.sidebar && !fresh).then(|| {
            let panel = Panel::left("lateral").resizable(true).default_size(330.0).size_range(290.0..=600.0).frame(frame);
            panel.show(ui, |ui| sidebar::show(self, ui)).response.rect.right()
        });
        let fill = if fresh { p.bg } else { p.panel };
        CentralPanel::default().frame(Frame::new().fill(fill)).show(ui, |ui| match self.session.as_ref().map(|s| s.tab) {
            Some(Tab::Changes) => changes::show(self, ui),
            Some(Tab::History | Tab::Incoming) => history::show(self, ui),
            None => topbar::welcome(self, ui),
        });
        // Al final, cuando ya se sabe hasta dónde llega el panel lateral.
        if let Some(bar) = bar {
            ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| topbar::show(self, side, ui));
        }
        let ctx = ui.ctx().clone();
        palette::show(self, &ctx);
        modals::show(self, &ctx);
        self.draw_toasts(&ctx);
    }

    /// Refleja lo que se cambió desde la línea de comandos.
    fn sync_config(&mut self, ctx: &egui::Context) {
        let before = self.cfg.current.clone();
        if !self.cfg.sync() {
            return;
        }
        apply_theme(ctx, self.cfg.theme);
        self.opts.ignore_space = self.cfg.ignore_space;
        if let Some(s) = &mut self.session {
            s.name = self.cfg.label(&s.info.root);
        }
        self.load_repos();
        if self.cfg.current != before && let Some(p) = self.cfg.current.clone() {
            self.open(p);
        }
    }

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            self.open(f.path().to_owned());
        }
        self.draw(ui);
        if let Some(sp) = &mut self.splash
            && !sp.show(&ctx)
        {
            self.splash = None;
        }
        self.drain(&ctx);
    }
}

/// `left`: archivos que todavía tienen marcas de conflicto.
pub fn pending_text(op: Pending, left: usize) -> String {
    match left {
        0 => format!("{} en curso. Todo listo para terminar.", op.label()),
        1 => format!("{} en curso. Falta resolver 1 archivo.", op.label()),
        n => format!("{} en curso. Falta resolver {n} archivos.", op.label()),
    }
}

fn apply_theme(ctx: &egui::Context, t: Theme) {
    ctx.set_theme(match t {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.work(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
        if let Some(r) = ui.ctx().input(|i| i.viewport().inner_rect) {
            self.cfg.window = Some([r.width(), r.height()]);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.cfg.sync();
        self.cfg.save();
        self.session = None;
        media::clean();
    }
}
