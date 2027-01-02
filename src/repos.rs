//! Varios repositorios a la vez: de dónde salen y en qué estado está cada uno.

use crate::config::{Repo, home};
use crate::git::cmd::{self, Cancel};
use crate::git::status::name_of;
use crate::git::{GitError, Result, ops, refs, status};
use crate::leveldb;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Lo que se sabe de un repositorio sin preguntarle a git.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    /// Cuenta u organización del remoto.
    pub owner: Option<String>,
    /// Repositorio que lo contiene, si es un submódulo.
    pub parent: Option<String>,
    pub web: Option<String>,
    /// Dirección del remoto, sin claves.
    pub url: Option<String>,
    /// Ya no existe la carpeta.
    pub gone: bool,
}

impl Meta {
    pub fn of(url: Option<&str>) -> Self {
        let web = url.and_then(refs::web_url);
        let owner = web.as_ref().and_then(|w| w.split('/').nth(3)).map(str::to_owned);
        Self { owner, web, url: url.map(refs::without_password), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: usize,
    pub conflicts: usize,
    /// La carpeta ya no está o dejó de ser un repositorio.
    pub missing: bool,
}

impl Summary {
    pub fn of(st: &status::Status) -> Self {
        Self {
            branch: st.branch.clone(),
            ahead: st.ahead,
            behind: st.behind,
            changes: st.files.len(),
            conflicts: st.conflicts(),
            missing: false,
        }
    }

    pub fn pending(&self) -> bool {
        self.ahead > 0 || self.behind > 0 || self.changes > 0
    }
}

/// Carpeta de git de un repositorio; en un submódulo, `.git` es un archivo que la nombra.
pub fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let dir = root.join(text.trim().strip_prefix("gitdir:")?.trim());
    // Un worktree guarda la configuración en el repositorio principal.
    match std::fs::read_to_string(dir.join("commondir")) {
        Ok(c) => Some(dir.join(c.trim())),
        Err(_) => Some(dir),
    }
}

fn origin(config: &str) -> Option<&str> {
    let mut first = None;
    let mut section = "";
    for l in config.lines().map(str::trim) {
        if l.starts_with('[') {
            section = l;
        } else if section.starts_with("[remote ")
            && let Some((k, v)) = l.split_once('=')
            && k.trim() == "url"
        {
            if section == "[remote \"origin\"]" {
                return Some(v.trim());
            }
            first = first.or(Some(v.trim()));
        }
    }
    first
}

pub fn meta(root: &Path) -> Meta {
    let config = git_dir(root).and_then(|d| std::fs::read_to_string(d.join("config")).ok()).unwrap_or_default();
    Meta { parent: container(root).map(name_of), gone: !root.exists(), ..Meta::of(origin(&config)) }
}

/// El repositorio dentro del que está esta carpeta.
fn container(root: &Path) -> Option<&Path> {
    root.ancestors().skip(1).find(|a| a.join(".git").exists())
}

/// Si es un submódulo, el repositorio que lo contiene y su ruta allí. Aunque su
/// carpeta no exista.
pub fn submodule(root: &Path) -> Option<(PathBuf, String)> {
    let top = container(root)?;
    let rel = root.strip_prefix(top).ok()?.to_str()?.replace('\\', "/");
    let list = std::fs::read_to_string(top.join(".gitmodules")).ok()?;
    let listed = list.lines().filter_map(|l| l.split_once('=')).any(|(k, v)| k.trim() == "path" && v.trim() == rel);
    listed.then(|| (top.to_owned(), rel))
}

pub fn summary(root: &Path) -> Summary {
    let args =
        ["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all", "--ignore-submodules=dirty"];
    match root.join(".git").exists().then(|| cmd::read(root, &args)) {
        Some(Ok(out)) => Summary::of(&status::parse(&out)),
        _ => Summary { missing: true, ..Default::default() },
    }
}

/// Commits por traer. Mucho más barato que `summary`: no mira los archivos.
pub fn behind(root: &Path) -> u32 {
    let n = cmd::read_text(root, &["rev-list", "--count", "HEAD..@{upstream}"]);
    n.ok().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Reparte el trabajo entre unos pocos hilos. `f` se llama una vez por elemento.
pub fn for_each<T: Sync>(items: &[T], threads: usize, f: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                while let Some((i, x)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, items.get(i)?))) {
                    f(i, x);
                }
            });
        }
    });
}

/// Última consulta al remoto que salió bien. Una fallida deja el archivo vacío.
pub fn fetched_at(git_dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(git_dir.join("FETCH_HEAD")).ok().filter(|m| m.len() > 0)?.modified().ok()
}

/// El remoto habitual: `origin`, o el primero.
pub fn remote_name(root: &Path) -> Option<String> {
    let list = cmd::read_text(root, &["remote"]).unwrap_or_default();
    list.lines().find(|r| *r == "origin").or_else(|| list.lines().next()).map(str::to_owned)
}

/// Consulta completa de un solo repositorio, con sus tags. `None` si no tiene remoto.
pub fn fetch(root: &Path, cancel: &Cancel) -> Option<Result<()>> {
    let remote = remote_name(root)?;
    Some(ops::fetch(root, &remote, cancel, |_| {}))
}

// ---------------------------------------------------------------- de dónde salen

fn desktop_dir() -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home().join("Library/Application Support/GitHub Desktop")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("GitHub Desktop")
    } else {
        home().join(".config/GitHub Desktop")
    };
    base.join("IndexedDB/file__0.indexeddb.leveldb")
}

pub fn has_desktop() -> bool {
    desktop_dir().is_dir()
}

/// Lista de repositorios de GitHub Desktop, con sus alias. Solo se leen la ruta
/// y el alias; los que ya no existen en disco se omiten.
pub fn from_desktop() -> Result<Vec<Repo>> {
    desktop_at(&desktop_dir())
}

pub fn desktop_at(dir: &Path) -> Result<Vec<Repo>> {
    let all = leveldb::values(dir).map_err(|e| GitError::new(format!("No se pudo leer GitHub Desktop: {e}")))?;
    let mut v: Vec<Repo> = all
        .iter()
        .filter(|v| leveldb::has(v, "gitHubRepositoryID"))
        .filter_map(|v| {
            let path = PathBuf::from(leveldb::text(v, "path")?);
            let alias = leveldb::text(v, "alias").filter(|a| !a.trim().is_empty());
            path.join(".git").exists().then(|| Repo { alias, ..Repo::new(&path) })
        })
        .collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v.dedup_by(|a, b| a.path == b.path);
    Ok(v)
}

/// Repositorios dentro de una carpeta, incluidos los submódulos.
pub fn scan(dir: &Path) -> Vec<PathBuf> {
    const SKIP: [&str; 7] = ["node_modules", "target", "dist", "build", "vendor", "Library", "Pods"];
    let mut found = Vec::new();
    let mut stack = vec![(dir.to_owned(), 0)];
    while let Some((d, depth)) = stack.pop() {
        if d.join(".git").exists() {
            found.push(d.clone());
        }
        if depth >= 7 {
            continue;
        }
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            // `file_type` no sigue enlaces: así no hay ciclos.
            if e.file_type().is_ok_and(|t| t.is_dir()) && !name.starts_with('.') && !SKIP.contains(&&*name) {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_wins_over_other_remotes() {
        let c = "[core]\n\turl = no\n[remote \"otro\"]\n\turl = git@h.com:x/y\n[remote \"origin\"]\n\turl = git@github.com:Org/a.git\n";
        assert_eq!(origin(c), Some("git@github.com:Org/a.git"));
        assert_eq!(origin("[remote \"otro\"]\nurl=z"), Some("z"));
        assert_eq!(origin("[core]\n"), None);
    }

    #[test]
    fn what_is_known_of_a_folder_that_is_gone() {
        let t = tempfile::tempdir().unwrap();
        let m = meta(&t.path().join("no está"));
        assert!(m.gone && m.url.is_none());
        let m = Meta::of(Some("https://ana:clave@github.com/Org/a.git"));
        assert_eq!((m.owner.as_deref(), m.url.as_deref()), (Some("Org"), Some("https://github.com/Org/a.git")));

        std::fs::create_dir(t.path().join(".git")).unwrap();
        std::fs::write(t.path().join(".gitmodules"), "[submodule \"x\"]\n\tpath = libs/x\n\turl = ../x\n").unwrap();
        assert_eq!(submodule(&t.path().join("libs/x")).map(|s| s.1).as_deref(), Some("libs/x"));
        assert_eq!(submodule(&t.path().join("libs/otro")), None);
    }

    #[test]
    fn every_item_runs_once() {
        let n = AtomicUsize::new(0);
        for_each(&[1usize; 500], 6, |_, x| _ = n.fetch_add(*x, Ordering::Relaxed));
        assert_eq!(n.into_inner(), 500);
        for_each::<u8>(&[], 6, |_, _| unreachable!());
    }
}
