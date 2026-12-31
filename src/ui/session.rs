//! Estado del repositorio abierto.

use super::diffview::DiffView;
use super::preview::Preview;
use crate::engine::{DiffKey, Loaded, Owed};
use crate::git::GitError;
use crate::git::cmd::Cancel;
use crate::git::diff::{Diff, Options};
use crate::git::history::{Commit, CommitFile, Detail, Graph};
use crate::git::ops::CommitRequest;
use crate::git::patch::{self, Direction};
use crate::git::refs::{Refs, web_url};
use crate::git::status::{FileChange, FileKind, RepoInfo, Status};
use crate::secrets::Target;
use crate::sync;
use crate::watcher::RepoWatcher;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Changes,
    History,
    /// Lo que hay en el remoto y todavía no en la rama.
    Incoming,
}

/// Líneas elegidas de un archivo, junto al diff exacto que vio el usuario.
pub struct Partial {
    pub diff: Arc<Diff>,
    pub lines: Vec<bool>,
}

#[derive(Default)]
pub struct DiffPane {
    pub key: Option<DiffKey>,
    pub diff: Option<Arc<Diff>>,
    pub error: Option<String>,
    pub sizes: (Option<u64>, Option<u64>),
    pub view: DiffView,
    pub preview: Option<Box<Preview>>,
}

impl DiffPane {
    pub fn receive(&mut self, key: DiffKey, result: Result<Diff, GitError>, sizes: (Option<u64>, Option<u64>)) {
        if self.key.as_ref() != Some(&key) {
            self.view.clear();
            self.preview = None;
        }
        self.key = Some(key);
        self.sizes = sizes;
        self.error = None;
        match result {
            // Mismo contenido: se conserva lo que el usuario tenía marcado.
            Ok(d) if self.diff.as_ref().is_some_and(|o| o.same_content(&d)) => {}
            Ok(d) => {
                self.view.clear();
                self.diff = Some(Arc::new(d));
            }
            Err(e) => {
                self.diff = None;
                self.error = Some(e.to_string());
            }
        }
    }

    pub fn hush(&mut self) {
        if let Some(p) = &self.preview {
            p.hush();
        }
    }

    pub fn show_media(&mut self, m: Loaded) {
        match m {
            Loaded::None => self.preview = None,
            Loaded::Same => {}
            // Dos lecturas cruzadas del mismo archivo: reemplazarla cortaría el audio.
            Loaded::New(_, stamp) if self.preview.as_ref().is_some_and(|p| p.stamp == stamp) => {}
            Loaded::New(m, stamp) => self.preview = Some(Box::new(Preview::new(*m, stamp))),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Default)]
pub struct Changes {
    pub filter: String,
    pub selected: Option<String>,
    /// Selección múltiple, para acciones sobre varios archivos.
    pub marked: HashSet<String>,
    pub excluded: HashSet<String>,
    pub partial: HashMap<String, Partial>,
    pub pane: DiffPane,
    /// Desplazar la lista hasta lo seleccionado en el próximo cuadro.
    pub reveal: bool,
    pub scroll: f32,
}

#[derive(Default)]
pub struct History {
    pub incoming: bool,
    pub conflicts: Option<HashSet<String>>,
    /// Todos los archivos que cambian en lo que está por traer.
    pub arriving: Vec<CommitFile>,
    pub commits: Vec<Commit>,
    pub graph: Graph,
    pub complete: bool,
    pub loading: bool,
    pub loaded: bool,
    pub stale: bool,
    pub query: String,
    pub applied: String,
    pub typed_at: Option<Instant>,
    pub unpushed: HashSet<Box<str>>,
    pub selected: Option<String>,
    pub detail: Option<Arc<Detail>>,
    pub file: Option<String>,
    pub pane: DiffPane,
    /// Desplazar la lista hasta lo seleccionado en el próximo cuadro.
    pub reveal: bool,
    pub scroll: f32,
}

#[derive(Clone, Default)]
pub struct Draft {
    pub summary: String,
    pub body: String,
    pub amend: bool,
    /// El mensaje tal como lo escribió la IA, para saber si alguien lo editó.
    pub written: Option<String>,
    /// El mensaje del commit que se está corrigiendo, tal como estaba.
    pub amended: Option<String>,
}

impl Draft {
    pub fn message(&self) -> String {
        let (s, b) = (self.summary.trim(), self.body.trim());
        if b.is_empty() { s.to_owned() } else { format!("{s}\n\n{b}") }
    }

    pub fn set(&mut self, message: &str) {
        let (s, b) = message.trim().split_once('\n').unwrap_or((message.trim(), ""));
        (self.summary, self.body) = (s.to_owned(), b.trim().to_owned());
    }

    /// Hay algo escrito por una persona.
    pub fn is_own(&self) -> bool {
        !self.is_empty() && self.written.as_ref() != Some(&self.message())
    }

    pub fn is_empty(&self) -> bool {
        self.summary.trim().is_empty() && self.body.trim().is_empty()
    }
}

/// Un mensaje en camino. Si se cierra el repositorio, se deja de esperar.
pub struct Writing(pub Cancel);

impl Drop for Writing {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub struct Session {
    pub id: u64,
    pub info: RepoInfo,
    pub name: String,
    pub status: Arc<Status>,
    pub loaded: bool,
    pub refs: Arc<Refs>,
    /// Ya se leyeron las ramas y los remotos: antes de eso, que no haya remoto no
    /// significa nada.
    pub known: bool,
    pub refs_owed: Owed,
    pub web: Option<String>,
    pub tab: Tab,
    pub changes: Changes,
    /// La lista en pantalla: el historial o lo que está por traer.
    pub history: History,
    /// La otra de las dos, para volver a ella como estaba.
    pub other: History,
    pub draft: Draft,
    pub writing: Option<Writing>,
    pub open_sections: [bool; 4],
    pub watcher: Option<RepoWatcher>,
    pub dirty: bool,
    pub last_refresh: Instant,
    pub cost: Duration,
    pub last_fetch: Option<SystemTime>,
    pub opened_at: Instant,
    /// Cuán vieja puede ser la última consulta antes de repetirla.
    pub fresh_for: Duration,
}

/// Se puede incluir en un commit (un repositorio anidado, no).
pub fn includable(f: &FileChange) -> bool {
    !(f.untracked && f.submodule)
}

/// Admite elegir líneas sueltas.
pub fn divisible(f: &FileChange) -> bool {
    !f.submodule && !matches!(f.kind, FileKind::Renamed | FileKind::Conflicted)
}

impl Session {
    pub fn new(id: u64, info: RepoInfo) -> Self {
        Self {
            id,
            name: info.name(),
            info,
            status: Arc::default(),
            loaded: false,
            refs: Arc::default(),
            known: false,
            refs_owed: Owed::default(),
            web: None,
            tab: Tab::Changes,
            changes: Changes::default(),
            history: History::default(),
            other: History { incoming: true, ..Default::default() },
            draft: Draft::default(),
            writing: None,
            open_sections: [true, false, true, true],
            watcher: None,
            dirty: false,
            last_refresh: Instant::now(),
            cost: Duration::ZERO,
            last_fetch: None,
            opened_at: Instant::now(),
            fresh_for: sync::ON_OPEN,
        }
    }

    pub fn set_refs(&mut self, refs: Refs) {
        self.web = refs.remote_for(self.status.upstream.as_deref()).and_then(|r| web_url(&r.url));
        self.refs = Arc::new(refs);
        self.known = true;
        self.last_fetch = crate::repos::fetched_at(&self.info.common_dir).max(self.last_fetch);
    }

    /// Adopta un estado nuevo. Devuelve si cambió HEAD.
    pub fn set_status(&mut self, st: Status) -> bool {
        let moved = self.loaded && (st.head != self.status.head || st.branch != self.status.branch);
        let c = &mut self.changes;
        if moved {
            // Los parches parciales se armaron contra el HEAD anterior.
            c.partial.clear();
        }
        let alive: HashSet<&str> = st.files.iter().map(|f| f.path.as_str()).collect();
        c.excluded.retain(|p| alive.contains(p.as_str()));
        c.partial.retain(|p, _| alive.contains(p.as_str()));
        c.marked.retain(|p| alive.contains(p.as_str()));
        if c.selected.as_ref().is_none_or(|p| !alive.contains(p.as_str())) {
            // Se queda en la misma posición de la lista.
            let old = c.selected.as_ref().and_then(|p| self.status.files.iter().position(|f| f.path == *p)).unwrap_or(0);
            c.selected = st.files.get(old.min(st.files.len().saturating_sub(1))).map(|f| f.path.clone());
            if c.selected.is_none() {
                c.pane.reset();
            }
        }
        self.status = Arc::new(st);
        self.loaded = true;
        moved
    }

    pub fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        if tab != Tab::Changes && self.history.incoming != (tab == Tab::Incoming) {
            std::mem::swap(&mut self.history, &mut self.other);
            // Una lectura a medias ya no encontrará su lista: se repite al volver.
            if std::mem::take(&mut self.other.loading) {
                self.other.stale = true;
            }
        }
    }

    pub fn outdated(&mut self) {
        (self.history.stale, self.other.stale) = (true, true);
    }

    pub fn file(&self, path: &str) -> Option<&FileChange> {
        self.status.files.iter().find(|f| f.path == path)
    }

    pub fn selected_file(&self) -> Option<&FileChange> {
        self.file(self.changes.selected.as_deref()?)
    }

    pub fn state_of(&self, f: &FileChange) -> super::widgets::Tri {
        use super::widgets::Tri;
        if !includable(f) || self.changes.excluded.contains(&f.path) {
            Tri::Off
        } else if self.changes.partial.contains_key(&f.path) {
            Tri::Some
        } else {
            Tri::On
        }
    }

    pub fn included(&self) -> usize {
        self.status.files.iter().filter(|f| includable(f) && !self.changes.excluded.contains(&f.path)).count()
    }

    /// Archivos marcados sobre los que se puede actuar en bloque.
    pub fn chosen(&self) -> Vec<FileChange> {
        let ok = |f: &&FileChange| !f.submodule && f.kind != FileKind::Conflicted && !self.changes.excluded.contains(&f.path);
        self.status.files.iter().filter(ok).cloned().collect()
    }

    pub fn set_included<'a>(&mut self, paths: impl Iterator<Item = &'a str>, on: bool) {
        for p in paths {
            self.changes.partial.remove(p);
            if on {
                self.changes.excluded.remove(p);
            } else {
                self.changes.excluded.insert(p.to_owned());
            }
        }
    }

    pub fn line_included(&self, path: &str, i: usize) -> bool {
        match self.changes.partial.get(path) {
            Some(p) => p.lines.get(i).copied().unwrap_or(false),
            None => !self.changes.excluded.contains(path),
        }
    }

    /// Incluye o excluye líneas del archivo que se está mirando.
    pub fn include_lines(&mut self, path: &str, range: Range<usize>, on: bool) {
        let Some(diff) = self.changes.pane.diff.clone() else { return };
        let mut lines: Vec<bool> =
            (0..diff.lines.len()).map(|i| diff.is_change(i) && self.line_included(path, i)).collect();
        for i in range.filter(|&i| i < diff.lines.len() && diff.is_change(i)) {
            lines[i] = on;
        }
        self.set_lines(path, diff, lines);
    }

    fn set_lines(&mut self, path: &str, diff: Arc<Diff>, lines: Vec<bool>) {
        let c = &mut self.changes;
        let on = lines.iter().filter(|x| **x).count();
        c.partial.remove(path);
        c.excluded.remove(path);
        if on == 0 {
            c.excluded.insert(path.to_owned());
        } else if on < (diff.added + diff.deleted) as usize {
            c.partial.insert(path.to_owned(), Partial { diff, lines });
        }
    }

    pub fn receive_worktree_diff(
        &mut self,
        path: String,
        result: Result<Diff, GitError>,
        sizes: (Option<u64>, Option<u64>),
        opts: Options,
    ) {
        self.changes.pane.receive(DiffKey::Worktree { path: path.clone() }, result, sizes);
        // El archivo cambió con líneas ya elegidas: se traslada la elección.
        let Some(new) = self.changes.pane.diff.clone().filter(|_| !opts.ignore_space) else { return };
        let remapped = self
            .changes
            .partial
            .get(&path)
            .filter(|p| !p.diff.same_content(&new))
            .map(|p| patch::remap(&p.diff, &p.lines, &new));
        if let Some(lines) = remapped {
            self.set_lines(&path, new, lines);
        }
    }

    pub fn commit_request(&self) -> CommitRequest {
        let mut files = Vec::new();
        let mut patches = Vec::new();
        for f in self.status.files.iter().filter(|f| includable(f) && !self.changes.excluded.contains(&f.path)) {
            match self.changes.partial.get(&f.path) {
                Some(p) => patches.extend(patch::build(&p.diff, &p.lines, Direction::Stage)),
                None => files.push(f.clone()),
            }
        }
        CommitRequest { files, patches, message: self.draft.message(), amend: self.draft.amend }
    }

    /// Lo mismo que `commit_request`, en la forma en que se revisa.
    pub fn commit_target(&self) -> Target {
        let mut t = Target::default();
        for f in self.status.files.iter().filter(|f| includable(f) && !self.changes.excluded.contains(&f.path)) {
            match self.changes.partial.get(&f.path) {
                Some(p) => t.parts.push((f.path.clone(), p.diff.clone(), p.lines.clone())),
                None => t.files.push(f.clone()),
            }
        }
        t
    }

    pub fn branch_label(&self) -> String {
        match (&self.status.branch, &self.status.head) {
            (Some(b), _) => b.clone(),
            (None, Some(h)) => format!("HEAD en {}", &h[..h.len().min(8)]),
            _ => String::new(),
        }
    }

    /// El último commit solo existe aquí, así que se puede deshacer sin riesgo.
    pub fn can_undo(&self) -> bool {
        self.status.head.is_some() && self.status.pending.is_none() && (self.status.ahead > 0 || !self.status.published())
    }
}
