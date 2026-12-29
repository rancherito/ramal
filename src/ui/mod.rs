//! Aplicación: estado global, comandos y eventos.

pub mod changes;
pub mod diffview;
pub mod history;
pub mod icons;
pub mod logo;
pub mod modals;
pub mod palette;
pub mod platform;
pub mod preview;
pub mod repolist;
pub mod session;
pub mod sidebar;
pub mod splash;
pub mod theme;
pub mod topbar;
pub mod widgets;

use crate::ai::{self, Written};
use crate::bulk::{self, Found, Stop};
use crate::config::{Config, Damage, Repo, Theme};
use crate::engine::{DiffKey, Engine, Loaded, Event, LaneId, Outcome};
use crate::git::cmd::{Cancel, Progress};
use crate::git::diff::{self, Options};
use crate::git::ops::{self, Push, Side};
use crate::git::refs::Refs;
use crate::git::status::{self, FileChange, Pending, RepoInfo};
use crate::git::{GitError, history as log};
use crate::desktop;
use crate::github::{self, Accounts, HostedRepo, LoginCode};
use crate::markdown;
use crate::media;
use crate::repos::{self, Meta, Summary};
use crate::secrets;
use crate::sync::{self, Next};
use crate::watcher::{self, RepoWatcher};
use egui::{CentralPanel, Frame, Id, Key, KeyboardShortcut, Modifiers, Panel, Ui};
use modals::Modal;
use session::{Draft, Session, Tab, Writing};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    SideRepos(bool),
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

pub struct FetchAll {
    pub done: usize,
    pub total: usize,
    stop: Arc<Stop>,
}

/// Consulta de fondo en curso.
pub struct Quiet {
    pub root: PathBuf,
    cancel: Cancel,
    done: Arc<AtomicBool>,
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
fn settle(list: &[Arc<AtomicBool>]) {
    let start = Instant::now();
    while list.iter().any(|d| !d.load(Ordering::Acquire)) && start.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub struct Login {
    pub code: Option<LoginCode>,
    cancel: Cancel,
}

pub struct Busy {
    pub label: String,
    pub progress: Progress,
    pub cancel: Option<Cancel>,
    /// Rama a la que se intentaba cambiar, por si hay que ofrecer un stash.
    switching: Option<(String, bool)>,
}

pub struct Toast {
    text: String,
    error: Option<GitError>,
    born: Instant,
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
    pub repo_filter: String,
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
            repo_filter: String::new(),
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
        self.toasts.push(Toast { text, error: Some(GitError::new(detail)), born: Instant::now() });
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), error: None, born: Instant::now() });
    }

    fn fail(&mut self, e: GitError) {
        if !e.cancelled {
            self.toasts.retain(|t| t.error.is_none());
            self.toasts.push(Toast { text: e.to_string(), error: Some(e), born: Instant::now() });
        }
    }

    // ------------------------------------------------------------ lectura

    fn open(&mut self, path: PathBuf) {
        self.eng.run(LaneId::Open, 0, move |r| {
            let result = RepoInfo::open(&path);
            r.send(Event::Opened { path, result });
        });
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
        let refs = refs || seen & watcher::GIT != 0;
        s.dirty = false;
        s.last_refresh = Instant::now();
        let info = s.info.clone();
        self.eng.run(LaneId::Status, s.id, move |r| {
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
                let shown = shown(&s.changes.pane, &DiffKey::Worktree { path: f.path.clone() });
                self.eng.run(LaneId::Diff, s.id, move |r| {
                    let result = diff::worktree(&root, &f, unborn, opts);
                    let binary = result.as_ref().is_ok_and(|d| d.binary);
                    let sizes = if binary { diff::sizes(&root, &f) } else { (None, None) };
                    let media = load_media(&f.path, opts, shown, || {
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
                let shown = shown(&s.history.pane, &DiffKey::Commit { sha: d.sha.clone(), path: path.clone() });
                self.eng.run(LaneId::Diff, s.id, move |r| {
                    let orig = d.files.iter().find(|f| f.path == path).and_then(|f| f.orig.as_deref());
                    let result = diff::commit(&root, d.parent.as_deref(), &d.rev, &path, orig, opts);
                    let media = load_media(&path, opts, shown, || d.rev.clone(), |o| {
                        diff::commit(&root, d.parent.as_deref(), &d.rev, &path, orig, o)
                    }, |rel, old| {
                        let (rev, rel) = if old { (d.parent.as_deref()?, orig.unwrap_or(rel)) } else { (d.rev.as_str(), rel) };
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
        self.eng.run(LaneId::Detail, s.id, move |r| {
            r.send(Event::Detail(if sha == log::ALL { log::incoming_detail(&root) } else { log::detail(&root, &sha) }));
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
                for (p, meta) in m {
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
            Event::Refs(Err(_)) => {}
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
                        let keep = h.selected.as_ref().is_some_and(|x| h.commits.iter().any(|c| *c.sha == **x));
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
        if result.is_ok() && busy.as_ref().is_some_and(|b| b.cancel.is_some()) {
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
                if let Some(s) = self.session.as_mut().filter(|_| current) {
                    s.draft = Draft::default();
                    s.changes.partial.clear();
                }
                self.toast("Commit creado");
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
        self.repo_filter.clear();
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
        self.cfg.side_repos = true;
        self.cfg.sidebar = true;
        if let Some(s) = &mut self.session {
            s.name = self.cfg.label(&s.info.root);
        }
        self.load_repos();
    }

    fn fetched_all(&mut self, failed: Vec<(PathBuf, GitError)>) {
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
            self.toasts.push(Toast { text, error: Some(GitError::new(list.join("\n"))), born: Instant::now() });
        }
        self.refresh(true);
    }

    // ----------------------------------------------------------- comandos

    /// Lanza una operación que modifica el repositorio. Solo una a la vez.
    fn op(&mut self, label: &str, f: impl FnOnce(&RepoInfo) -> Result<Outcome, GitError> + Send + 'static) {
        let Some(s) = &self.session else { return };
        if self.busy.is_some() {
            return;
        }
        let (id, info) = (s.id, s.info.clone());
        self.busy = Some(Busy { label: label.into(), progress: Progress::default(), cancel: None, switching: None });
        self.eng.run(LaneId::Ops, id, move |r| r.send(Event::Done { result: f(&info) }));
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
        self.busy =
            Some(Busy { label: label.into(), progress: Progress::default(), cancel: Some(cancel.clone()), switching: None });
        self.eng.run(LaneId::Ops, id, move |r| {
            settle(&wait);
            let mut last = Progress::default();
            let result = f(&cancel, &mut |p| {
                // Git informa cientos de veces por segundo: solo pasan cambios visibles.
                let step = |x: &Progress| x.fraction.map(|v| (v * 100.0) as i32);
                if p.text != last.text || step(&p) != step(&last) {
                    last = p.clone();
                    r.send(Event::Progress(p));
                }
            });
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

    fn start_fetch_all(&mut self) {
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
                self.op("Creando commit", move |i| {
                    let found = if check { secrets::scan(&i.root, unborn, &target) } else { Vec::new() };
                    if !found.is_empty() {
                        return Ok(Outcome::Secrets(found));
                    }
                    ops::commit(i, &req).map(|()| Outcome::Committed)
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
            Cmd::Palette(scope) => self.palette = Some(palette::State::new(self, scope)),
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
            Cmd::SideRepos(on) => {
                self.cfg.side_repos = on;
                self.cfg.save();
            }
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

    /// Consulta el remoto sin que lo pidan, si vale la pena (ver `sync`).
    fn auto_fetch(&mut self, ctx: &egui::Context) {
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
    fn fetch_others(&mut self, ctx: &egui::Context) {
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

    fn start_quiet(&mut self, root: PathBuf, key: PathBuf, remote: Option<String>) {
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
    fn update_badge(&mut self) {
        let n = self.repos.values().filter(|k| k.summary.as_ref().is_some_and(|s| s.behind > 0)).count();
        if self.resident && n != self.badge {
            self.badge = n;
            desktop::badge(n);
        }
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

    fn quiet_done(&mut self, key: PathBuf, result: Result<(), GitError>, summary: Option<Summary>) {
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
        if blocked {
            return;
        }
        if hit(C, Key::O) {
            self.cmds.push(Cmd::PickFolder);
        }
        if hit(C, Key::Comma) {
            self.modal = Some(Modal::settings(self));
        }
        if hit(C, Key::T) {
            self.cmds.push(Cmd::Palette(palette::Scope::Repos));
        }
        if !open {
            return;
        }
        for (m, k, c) in [
            (CS, Key::B, Cmd::Palette(palette::Scope::Branches)),
            (CS, Key::N, Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None }))),
            (CS, Key::P, Cmd::Push { force: false }),
            (CS, Key::L, Cmd::Pull),
            (CS, Key::E, Cmd::OpenEditor(None)),
            (C, Key::Num1, Cmd::Tab(Tab::Changes)),
            (C, Key::Num2, Cmd::Tab(Tab::History)),
            (C, Key::Num3, Cmd::Tab(Tab::Incoming)),
            (C, Key::R, Cmd::Refresh),
            (C, Key::B, Cmd::ToggleSidebar),
        ] {
            if hit(m, k) {
                self.cmds.push(c);
            }
        }
        if hit(C, Key::Enter) && changes::can_commit(self.session.as_ref().unwrap(), self.busy.is_some()) {
            self.cmds.push(Cmd::Commit);
        }
    }

    // ------------------------------------------------------------- pintado

    pub fn draw(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let empty = self.session.is_none();
        if self.cfg.sidebar && !(empty && self.cfg.repos.is_empty()) {
            Panel::left("lateral")
                .resizable(true)
                .default_size(272.0)
                .size_range(200.0..=440.0)
                .frame(Frame::new().fill(p.bg))
                .show(ui, |ui| sidebar::show(self, ui));
        }
        if empty {
            let fill = if self.cfg.repos.is_empty() { p.bg } else { p.panel };
            CentralPanel::default().frame(Frame::new().fill(fill)).show(ui, |ui| topbar::welcome(self, ui));
        } else {
            Panel::top("barra")
                .exact_size(48.0)
                .frame(Frame::new().fill(p.panel))
                .show(ui, |ui| topbar::show(self, ui));
            CentralPanel::default().frame(Frame::new().fill(p.panel)).show(ui, |ui| {
                match self.session.as_ref().map(|s| s.tab) {
                    Some(Tab::Changes) => changes::show(self, ui),
                    Some(Tab::History | Tab::Incoming) => history::show(self, ui),
                    None => {}
                }
            });
        }
        let ctx = ui.ctx().clone();
        palette::show(self, &ctx);
        modals::show(self, &ctx);
        self.draw_toasts(&ctx);
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        if self.splash.is_some() {
            // Esperan a que se vaya la bienvenida, con su tiempo completo.
            self.toasts.iter_mut().for_each(|t| t.born = Instant::now());
            return;
        }
        let life = |t: &Toast| Duration::from_secs(if t.error.is_some() { 20 } else { 3 });
        self.toasts.retain(|t| t.born.elapsed() < life(t));
        if self.toasts.is_empty() {
            return;
        }
        if let Some(next) = self.toasts.iter().map(|t| life(t).saturating_sub(t.born.elapsed())).min() {
            ctx.request_repaint_after(next);
        }
        let mut close = None;
        let mut detail = None;
        egui::Area::new(Id::unique("avisos"))
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                let p = pal(ui);
                for (i, t) in self.toasts.iter().enumerate() {
                    let edge = if t.error.is_some() { p.del } else { p.line };
                    let frame = Frame::popup(ui.style()).fill(p.raised).stroke(egui::Stroke::new(1.0, edge));
                    frame.inner_margin(12.0).show(ui, |ui| {
                        ui.set_max_width(400.0);
                        ui.label(&t.text);
                        if let Some(e) = &t.error {
                            ui.horizontal(|ui| {
                                if t.text != e.detail && widgets::Btn::new("Ver detalle").height(24.0).show(ui).clicked() {
                                    detail = Some((i, e.clone()));
                                }
                                if widgets::Btn::new("Cerrar").kind(widgets::Kind::Ghost).height(24.0).show(ui).clicked() {
                                    close = Some(i);
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if let Some((i, e)) = detail {
            self.modal = Some(Modal::ErrorDetail(e));
            close = Some(i);
        }
        if let Some(i) = close {
            self.toasts.remove(i);
        }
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

/// Lo que ya está en pantalla para ese archivo, si lo hay.
fn shown(pane: &session::DiffPane, key: &DiffKey) -> Option<u64> {
    pane.preview.as_ref().filter(|_| pane.key.as_ref() == Some(key)).map(|p| p.stamp)
}

/// Prepara la vista previa fuera de la interfaz. `source` recibe la ruta y
/// si se pide la versión anterior.
fn load_media(
    path: &str,
    opts: Options,
    shown: Option<u64>,
    version: impl Fn() -> String,
    diff: impl Fn(Options) -> crate::git::Result<diff::Diff>,
    source: impl Fn(&str, bool) -> Option<media::Source>,
) -> Loaded {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    let made = if media::is_image(path) || opts.preview && media::is_svg(path) {
        version().hash(&mut h);
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let get = |old| source(path, old).and_then(|s| media::image(s, 1600));
        let (old, new) = (get(true), get(false));
        preview::Media::Images { old, new }
    } else if media::is_video(path) || media::is_audio(path) {
        version().hash(&mut h);
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let get = |old| source(path, old).and_then(media::clip);
        preview::Media::Clips { video: media::is_video(path), old: get(true), new: get(false) }
    } else if opts.preview && markdown::is_markdown(path) {
        let Ok(d) = diff(Options { whole_file: true, ..Default::default() }) else { return Loaded::None };
        if d.binary || d.truncated {
            return Loaded::None;
        }
        (0..d.lines.len()).for_each(|i| (d.lines[i].kind, d.text(i)).hash(&mut h));
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let rows = markdown::compare(&d);
        let mut pictures = HashMap::new();
        for r in &rows {
            // Un tope, para que un catálogo de capturas no llene la memoria.
            if let markdown::Kind::Picture { url, .. } = &r.kind
                && pictures.len() < 24
                && let Some(rel) = markdown::local_path(path, url).filter(|p| media::is_image(p) || media::is_svg(p))
            {
                pictures.entry(url.clone()).or_insert_with(|| source(&rel, false).and_then(|s| media::image(s, 900)));
            }
        }
        preview::Media::Markdown(preview::Doc { rows, pictures })
    } else {
        return Loaded::None;
    };
    Loaded::New(Box::new(made), h.finish())
}

pub fn pending_text(op: Pending, conflicts: usize) -> String {
    match conflicts {
        0 => format!("{} en curso, sin conflictos", op.label()),
        1 => format!("{} en curso, 1 conflicto", op.label()),
        n => format!("{} en curso, {n} conflictos", op.label()),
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
