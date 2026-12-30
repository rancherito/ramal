//! Estado del árbol de trabajo (`status --porcelain=v2`).

use super::{cmd, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct RepoInfo {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

impl RepoInfo {
    pub fn open(path: &Path) -> Result<Self> {
        let out = cmd::read_text(
            path,
            &["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-dir", "--git-common-dir"],
        )?;
        let mut it = out.lines().map(PathBuf::from);
        match (it.next(), it.next(), it.next()) {
            (Some(root), Some(git_dir), Some(common_dir)) => Ok(Self { root, git_dir, common_dir }),
            _ => Err(cmd::GitError::new("Esta carpeta no es un repositorio Git")),
        }
    }

    pub fn name(&self) -> String {
        name_of(&self.root)
    }
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    New,
    Modified,
    Deleted,
    Renamed,
    Conflicted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileChange {
    pub path: String,
    pub orig: Option<String>,
    pub kind: FileKind,
    pub untracked: bool,
    /// Submódulo o repositorio anidado.
    pub submodule: bool,
}

/// Operación de git a medias.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pending {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Pending {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Fusión",
            Self::Rebase => "Rebase",
            Self::CherryPick => "Cherry-pick",
            Self::Revert => "Reversión",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// `None` si la rama aún no tiene commits.
    pub head: Option<String>,
    /// `None` si HEAD está separado de toda rama.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    /// La rama remota configurada ya no existe.
    pub upstream_gone: bool,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileChange>,
    pub pending: Option<Pending>,
    /// Archivos en conflicto que aún tienen las marcas de git.
    pub unresolved: Vec<String>,
}

impl Status {
    pub fn conflicts(&self) -> usize {
        self.files.iter().filter(|f| f.kind == FileKind::Conflicted).count()
    }

    pub fn published(&self) -> bool {
        self.upstream.is_some() && !self.upstream_gone
    }
}

pub fn load(repo: &RepoInfo) -> Result<Status> {
    // `ignore-submodules=dirty` evita recorrer cada submódulo: en repos con
    // muchos baja de ~1 s a ~12 ms. Un submódulo con commit nuevo sí aparece.
    let out = cmd::read(
        &repo.root,
        &["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all", "--ignore-submodules=dirty"],
    )?;
    let mut st = parse(&out);
    st.pending = pending(&repo.git_dir);
    let clash = st.files.iter().filter(|f| f.kind == FileKind::Conflicted);
    st.unresolved = clash.filter(|f| super::ops::has_markers(&repo.root, &f.path)).map(|f| f.path.clone()).collect();
    Ok(st)
}

fn pending(git_dir: &Path) -> Option<Pending> {
    let has = |n: &str| git_dir.join(n).exists();
    if has("rebase-merge") || has("rebase-apply") {
        Some(Pending::Rebase)
    } else if has("MERGE_HEAD") {
        Some(Pending::Merge)
    } else if has("CHERRY_PICK_HEAD") {
        Some(Pending::CherryPick)
    } else if has("REVERT_HEAD") {
        Some(Pending::Revert)
    } else {
        None
    }
}

pub fn parse(out: &[u8]) -> Status {
    let mut st = Status::default();
    let mut has_ab = false;
    let text = String::from_utf8_lossy(out);
    let mut records = text.split('\0');
    while let Some(rec) = records.next() {
        let Some((tag, rest)) = rec.split_once(' ') else { continue };
        match tag {
            "#" => match rest.split_once(' ') {
                Some(("branch.oid", v)) if v != "(initial)" => st.head = Some(v.into()),
                Some(("branch.head", v)) if v != "(detached)" => st.branch = Some(v.into()),
                Some(("branch.upstream", v)) => st.upstream = Some(v.into()),
                Some(("branch.ab", v)) => {
                    has_ab = true;
                    let mut n = v.split(' ').map(|x| x[1..].parse().unwrap_or(0));
                    st.ahead = n.next().unwrap_or(0);
                    st.behind = n.next().unwrap_or(0);
                }
                _ => {}
            },
            "1" | "2" | "u" => {
                let orig = if tag == "2" { records.next().map(str::to_owned) } else { None };
                let skip = match tag {
                    "1" => 7,
                    "2" => 8,
                    _ => 9,
                };
                if let Some(f) = tracked(tag, rest, skip, orig) {
                    st.files.push(f);
                }
            }
            "?" => st.files.push(FileChange {
                path: rest.trim_end_matches('/').into(),
                orig: None,
                kind: FileKind::New,
                untracked: true,
                // `-uall` solo deja una barra final en repositorios anidados.
                submodule: rest.ends_with('/'),
            }),
            _ => {}
        }
    }
    st.upstream_gone = st.upstream.is_some() && !has_ab && st.head.is_some();
    st.files.sort_by(|a, b| a.path.cmp(&b.path));
    // Borrado en el índice y vuelto a crear en disco: para el usuario es una edición.
    st.files.dedup_by(|b, a| {
        let same = a.path == b.path;
        if same {
            a.kind = FileKind::Modified;
            a.untracked = false;
        }
        same
    });
    st
}

fn tracked(tag: &str, rest: &str, skip: usize, orig: Option<String>) -> Option<FileChange> {
    let mut parts = rest.splitn(skip + 1, ' ');
    let xy = parts.next()?;
    let sub = parts.next()?;
    let path = parts.last()?.to_owned();
    let (x, y) = (xy.as_bytes().first()?, xy.as_bytes().get(1)?);
    let (kind, path, orig) = match (tag, x, y) {
        ("u", ..) => (FileKind::Conflicted, path, None),
        // Agregado y luego borrado: no queda ningún cambio respecto a HEAD.
        (_, b'A', b'D') => return None,
        ("2", b'R', b'D') => (FileKind::Deleted, orig?, None),
        ("2", b'R', _) => (FileKind::Renamed, path, orig),
        (_, b'A' | b'C', _) | (_, _, b'A') => (FileKind::New, path, None),
        (_, _, b'D') | (_, b'D', _) => (FileKind::Deleted, path, None),
        _ => (FileKind::Modified, path, None),
    };
    Some(FileChange { path, orig, kind, untracked: false, submodule: sub.starts_with('S') })
}
