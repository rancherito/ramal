//! Avisa cuando cambian los archivos del repositorio.

use crate::engine::{Event, Reply};
use crate::git::cmd;
use crate::git::status::RepoInfo;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

pub struct RepoWatcher {
    _inner: RecommendedWatcher,
    pending: Arc<AtomicU8>,
}

/// Cambió algo en la carpeta de trabajo.
pub const FILES: u8 = 1;
/// Cambió algo dentro de `.git`: ramas, índice, HEAD…
pub const GIT: u8 = 2;

/// Carpetas que suelen ser generadas y cambian sin parar. Solo se pasan por
/// alto si en este repositorio git de verdad las ignora.
const NOISE: [&str; 6] = ["node_modules", "target", "dist", ".angular", ".next", "__pycache__"];

pub fn relevant(info: &RepoInfo, path: &Path, ignored: &mut dyn FnMut(&Path) -> bool) -> u8 {
    for dir in [&info.git_dir, &info.common_dir] {
        if let Ok(rel) = path.strip_prefix(dir) {
            if rel.extension().is_some_and(|e| e == "lock") {
                return 0;
            }
            let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
            let hit = matches!(
                first.as_deref(),
                Some("HEAD" | "index" | "refs" | "packed-refs" | "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD")
                    | Some("rebase-merge" | "rebase-apply" | "config")
            );
            return if hit { GIT } else { 0 };
        }
    }
    let Ok(rel) = path.strip_prefix(&info.root) else { return 0 };
    let mut dir = info.root.clone();
    for c in rel.components() {
        let Component::Normal(n) = c else { continue };
        if n == ".git" {
            return 0;
        }
        dir.push(n);
        if n.to_str().is_some_and(|n| NOISE.contains(&n)) && ignored(&dir) {
            return 0;
        }
    }
    FILES
}

/// Git ignora la carpeta y no sigue ningún archivo dentro de ella.
fn is_ignored(root: &Path, dir: &Path) -> bool {
    // Es una ruta absoluta: no se confunde con una opción. `check-ignore` no
    // admite el modo de rutas literales que activa `--`.
    let d = dir.to_string_lossy();
    let tracked = cmd::read(root, &["ls-files", "-z", "--", &d]);
    tracked.is_ok_and(|t| t.is_empty()) && cmd::read(root, &["check-ignore", "-q", &d]).is_ok()
}

impl RepoWatcher {
    pub fn new(info: &RepoInfo, reply: Reply) -> Option<Self> {
        let pending = Arc::new(AtomicU8::new(0));
        let (flags, repo) = (pending.clone(), info.clone());
        // Un proceso por carpeta la primera vez; luego la respuesta se recuerda.
        let mut known: HashMap<PathBuf, bool> = HashMap::new();
        let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            // Un aviso pendiente basta: el resto se descarta sin despertar la interfaz.
            let seen = flags.load(Ordering::Acquire);
            if seen == FILES | GIT {
                return;
            }
            let hit = match ev {
                Ok(e) if e.kind.is_access() => 0,
                Ok(e) if !e.paths.is_empty() => e.paths.iter().fold(0, |a, p| {
                    if p.file_name().is_some_and(|n| n == ".gitignore") {
                        known.clear();
                    }
                    let mut ignored =
                        |d: &Path| *known.entry(d.to_owned()).or_insert_with(|| is_ignored(&repo.root, d));
                    a | relevant(&repo, p, &mut ignored)
                }),
                // El sistema perdió eventos: hay que mirar todo.
                _ => FILES | GIT,
            };
            if hit & !flags.fetch_or(hit, Ordering::AcqRel) != 0 {
                reply.send(Event::FilesChanged);
            }
        })
        .ok()?;
        w.watch(&info.root, RecursiveMode::Recursive).ok()?;
        // En submódulos y worktrees la carpeta de git está en otro lugar.
        for d in [&info.git_dir, &info.common_dir] {
            if !d.starts_with(&info.root) {
                let _ = w.watch(d, RecursiveMode::Recursive);
            }
        }
        Some(Self { _inner: w, pending })
    }

    /// Qué cambió desde la última vez. Se llama justo antes de leer el estado.
    pub fn take(&self) -> u8 {
        self.pending.swap(0, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_noise_and_git_internals() {
        let i = RepoInfo { root: "/r".into(), git_dir: "/r/.git".into(), common_dir: "/r/.git".into() };
        for (p, want) in [
            ("/r/src/a.rs", FILES),
            ("/r/node_modules/x/y.js", 0),
            // Este repositorio guarda su `dist` en git.
            ("/r/web/dist/a.js", FILES),
            ("/r/.git/HEAD", GIT),
            ("/r/.git/refs/heads/main", GIT),
            ("/r/.git/index.lock", 0),
            ("/r/.git/objects/ab/cd", 0),
            ("/r/.git/modules/sub/index", 0),
            ("/otro/a", 0),
        ] {
            let mut ignored = |d: &Path| d.ends_with("node_modules");
            assert_eq!(relevant(&i, Path::new(p), &mut ignored), want, "{p}");
        }
    }

    #[test]
    fn asks_git_what_is_ignored() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        cmd::write(&root, &["init", "-q"]).unwrap();
        for d in ["target", "dist", "lib/dist"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("a"), "a").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "target\n/lib/dist\n").unwrap();
        cmd::write(&root, &["add", "-f", "lib/dist/a"]).unwrap();
        let is = |d: &str| is_ignored(&root, &root.join(d));
        assert_eq!((is("target"), is("dist"), is("lib/dist")), (true, false, false));
    }
}
