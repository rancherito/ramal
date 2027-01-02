//! Operaciones que modifican el repositorio.

use super::cmd::{self, Cancel, Progress};
use super::patch::{self, Direction};
use super::status::{FileChange, FileKind, Pending, RepoInfo};
use super::{diff::Diff, GitError, Result};
use std::path::{Path, PathBuf};

const FROM_STDIN: [&str; 2] = ["--pathspec-from-file=-", "--pathspec-file-nul"];

fn nul_list<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<u8> {
    let mut v = Vec::new();
    for p in paths {
        v.extend_from_slice(p.as_bytes());
        v.push(0);
    }
    v
}

fn with_stdin_paths<'a>(root: &Path, args: &[&str], paths: impl Iterator<Item = &'a str>) -> Result<()> {
    let list = nul_list(paths);
    if list.is_empty() {
        return Ok(());
    }
    let mut a = args.to_vec();
    a.extend(FROM_STDIN);
    cmd::write_input(root, &a, &list).map(drop)
}

fn both_paths(f: &FileChange) -> impl Iterator<Item = &str> {
    std::iter::once(f.path.as_str()).chain(f.orig.as_deref())
}

fn is_unborn(root: &Path) -> bool {
    cmd::read(root, &["rev-parse", "--verify", "-q", "HEAD"]).is_err()
}

// ---------------------------------------------------------------- commit

pub struct CommitRequest {
    /// Archivos que entran completos.
    pub files: Vec<FileChange>,
    /// Parches de los archivos que entran en parte.
    pub patches: Vec<Vec<u8>>,
    pub message: String,
    pub amend: bool,
}

pub fn commit(repo: &RepoInfo, req: &CommitRequest) -> Result<()> {
    commit_with(repo, req, &Cancel::default(), |_| {})
}

/// Deja el índice como en HEAD, sin tocar los archivos.
fn unstage(root: &Path) -> Result<()> {
    if is_unborn(root) {
        cmd::write(root, &["rm", "-r", "-q", "--cached", "--ignore-unmatch", "--", "."]).map(drop)
    } else {
        cmd::write(root, &["reset", "-q", "--", "."]).map(drop)
    }
}

/// Archivos y bytes que se preparan de una vez. Git compara cada archivo con toda
/// la lista que recibe: por partes tarda menos, y se sabe cuánto falta.
const BATCH: (usize, u64) = (500, 32 << 20);

fn stage(root: &Path, files: &[FileChange], cancel: &Cancel, on: &mut impl FnMut(Progress)) -> Result<()> {
    // Leer un archivo cuesta algo aunque esté vacío.
    let weigh = |f: &FileChange| 4096 + root.join(&f.path).symlink_metadata().map_or(0, |m| m.len());
    let mut all: Vec<(&FileChange, u64)> = files.iter().map(|f| (f, weigh(f))).collect();
    // Lo que desaparece va antes: su carpeta puede ser ahora un archivo, y al
    // agregarlo git quitaría del índice las rutas que faltan por preparar.
    all.sort_by_key(|(f, _)| match f.kind {
        FileKind::Deleted => 0,
        FileKind::Renamed => 1,
        _ => 2,
    });
    let total: u64 = all.iter().map(|x| x.1).sum();
    let (mut rest, mut done) = (&all[..], 0);
    while !rest.is_empty() {
        let (mut n, mut size) = (0, 0);
        while n < rest.len().min(BATCH.0) && size < BATCH.1 {
            size += rest[n].1;
            n += 1;
        }
        let (now, later) = rest.split_at(n);
        if n < all.len() {
            on(Progress { text: "Preparando archivos".into(), fraction: Some(done as f32 / total as f32) });
        }
        let list: String = now.iter().flat_map(|(f, _)| both_paths(f)).flat_map(|p| [p, "\0"]).collect();
        let mut a = vec!["add", "-A"];
        a.extend(FROM_STDIN);
        cmd::write_stoppable(root, &a, &list, cancel)?;
        done += size;
        rest = later;
    }
    Ok(())
}

/// El índice se rearma con lo elegido en la interfaz, y luego se hace commit.
/// Lo que tarda es preparar los archivos: solo eso informa su avance y se puede
/// cancelar.
pub fn commit_with(repo: &RepoInfo, req: &CommitRequest, cancel: &Cancel, mut on: impl FnMut(Progress)) -> Result<()> {
    let root = &repo.root;
    if cfg!(not(unix)) {
        // Ahí parar a git es matarlo, y dejaría el índice bloqueado.
        cancel.seal()?;
    }
    unstage(root)?;
    let ready = stage(root, &req.files, cancel, &mut on).and_then(|()| cancel.seal());
    ready.inspect_err(|_| _ = unstage(root))?;
    on(Progress::default());
    for p in &req.patches {
        cmd::write_input(root, &["apply", "--cached", "--whitespace=nowarn", "-"], p)?;
    }
    let mut args = vec!["commit", "-F", "-"];
    if req.amend {
        args.push("--amend");
    }
    cmd::write_input(root, &args, req.message.as_bytes()).map(drop)
}

/// Deshace el último commit dejando sus cambios en el árbol. Devuelve el mensaje.
pub fn undo_commit(root: &Path) -> Result<String> {
    let msg = cmd::read_text(root, &["show", "-s", "--format=%B", "HEAD"])?;
    if cmd::read(root, &["rev-parse", "--verify", "-q", "HEAD~1"]).is_ok() {
        cmd::write(root, &["reset", "-q", "--soft", "HEAD~1"])?;
    } else {
        cmd::write(root, &["update-ref", "-d", "HEAD"])?;
    }
    Ok(msg)
}

pub fn last_message(root: &Path) -> Result<String> {
    cmd::read_text(root, &["show", "-s", "--format=%B", "HEAD"])
}

// --------------------------------------------------------------- descartar

/// Deja una copia en la Papelera antes de tocar el archivo.
fn trash_copy(root: &Path, rel: &str) -> Result<()> {
    let src = root.join(rel);
    if !src.is_file() {
        return Ok(());
    }
    let dir = std::env::temp_dir().join(format!("ramal-{}", std::process::id()));
    let err = |e: std::io::Error| GitError::new(format!("No se pudo respaldar {rel}: {e}"));
    std::fs::create_dir_all(&dir).map_err(err)?;
    let tmp = dir.join(src.file_name().unwrap_or_default());
    std::fs::copy(&src, &tmp).map_err(err)?;
    to_trash(&tmp)
}

/// Carpeta que sustituye a la Papelera del sistema (la usan las pruebas).
pub static TRASH_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn to_trash(path: &Path) -> Result<()> {
    if let Some(dir) = TRASH_DIR.get() {
        let dest = dir.join(path.file_name().unwrap_or_default());
        return std::fs::rename(path, dest).map_err(|e| GitError::new(e.to_string()));
    }
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        // El método por defecto controla el Finder y pide permiso al usuario.
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(|e| GitError::new(format!("No se pudo mover a la Papelera: {e}")))
}

/// Devuelve los archivos a como están en HEAD. Lo descartado va a la Papelera.
pub fn discard(repo: &RepoInfo, files: &[FileChange]) -> Result<()> {
    let root = &repo.root;
    let files: Vec<&FileChange> = files.iter().filter(|f| !f.submodule).collect();
    let unborn = is_unborn(root);
    let tracked = || files.iter().filter(|f| !f.untracked);
    for f in tracked().filter(|f| f.kind != FileKind::New && f.kind != FileKind::Renamed) {
        trash_copy(root, &f.path)?;
    }
    if unborn {
        with_stdin_paths(root, &["rm", "-q", "--cached", "--ignore-unmatch"], tracked().flat_map(|f| both_paths(f)))?;
    } else {
        with_stdin_paths(root, &["reset", "-q"], tracked().flat_map(|f| both_paths(f)))?;
    }
    for f in files.iter().filter(|f| matches!(f.kind, FileKind::New | FileKind::Renamed)) {
        let p = root.join(&f.path);
        if p.symlink_metadata().is_ok() {
            to_trash(&p)?;
        }
    }
    with_stdin_paths(
        root,
        &["checkout", "-q", "HEAD"],
        tracked().filter(|f| f.kind != FileKind::New).map(|f| f.orig.as_deref().unwrap_or(&f.path)),
    )
}

/// Descarta solo algunas líneas del archivo en disco.
pub fn discard_lines(repo: &RepoInfo, path: &str, d: &Diff, selected: &[bool]) -> Result<()> {
    let Some(p) = patch::build(d, selected, Direction::Discard) else { return Ok(()) };
    trash_copy(&repo.root, path)?;
    cmd::write_input(&repo.root, &["apply", "-R", "--whitespace=nowarn", "-"], &p).map(drop)
}

/// Agrega patrones al `.gitignore` de la raíz.
pub fn ignore(root: &Path, pattern: &str) -> Result<()> {
    let file = root.join(".gitignore");
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(pattern);
    text.push('\n');
    std::fs::write(&file, text).map_err(|e| GitError::new(format!("No se pudo escribir .gitignore: {e}")))
}

// --------------------------------------------------------------- conflictos

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Ours,
    Theirs,
}

pub fn has_markers(root: &Path, path: &str) -> bool {
    let Ok(b) = std::fs::read(root.join(path)) else { return false };
    let mut lines = b.split(|c| *c == b'\n');
    lines.any(|l| l.starts_with(b"<<<<<<< ")) && lines.any(|l| l.starts_with(b">>>>>>> "))
}

pub fn resolve(root: &Path, path: &str, side: Side) -> Result<()> {
    let flag = if side == Side::Ours { "--ours" } else { "--theirs" };
    match cmd::write(root, &["checkout", flag, "--", path]) {
        Ok(_) => cmd::write(root, &["add", "--", path]).map(drop),
        // Ese lado borró el archivo: quedarse con él es borrarlo.
        Err(e) if e.detail.contains("does not have") => {
            cmd::write(root, &["rm", "-q", "--cached", "--", path])?;
            let p = root.join(path);
            if p.exists() { to_trash(&p) } else { Ok(()) }
        }
        Err(e) => Err(e),
    }
}

/// Termina una fusión, rebase, etc. cuando ya no quedan marcas de conflicto.
pub fn continue_pending(repo: &RepoInfo, op: Pending, files: &[FileChange], message: &str) -> Result<()> {
    let root = &repo.root;
    if let Some(f) = files.iter().find(|f| f.kind == FileKind::Conflicted && has_markers(root, &f.path)) {
        return Err(GitError::new(format!("{} todavía tiene marcas de conflicto", f.path)));
    }
    // `add` falla con un archivo que ya no está ni en disco ni en el índice.
    let gone = |f: &&FileChange| f.kind == FileKind::Deleted;
    let tracked = || files.iter().filter(|f| !f.untracked);
    with_stdin_paths(root, &["add", "-A"], tracked().filter(|f| !gone(f)).flat_map(both_paths))?;
    with_stdin_paths(root, &["rm", "-q", "--cached", "--ignore-unmatch"], tracked().filter(gone).map(|f| f.path.as_str()))?;
    if op == Pending::Merge {
        let msg = if message.trim().is_empty() {
            std::fs::read_to_string(repo.git_dir.join("MERGE_MSG")).unwrap_or_default()
        } else {
            message.to_owned()
        };
        return cmd::write_input(root, &["commit", "--cleanup=strip", "-F", "-"], msg.as_bytes()).map(drop);
    }
    cmd::write(root, &["-c", "core.editor=true", op.command(), "--continue"]).map(drop)
}

pub fn abort_pending(root: &Path, op: Pending) -> Result<()> {
    cmd::write(root, &[op.command(), "--abort"]).map(drop)
}

// ------------------------------------------------------------------- ramas

/// Cambia de rama. Una remota sin copia local crea la local que la sigue.
pub fn switch(root: &Path, name: &str, remote: bool) -> Result<()> {
    if remote {
        let local = name.split_once('/').map_or(name, |x| x.1);
        cmd::write(root, &["switch", "-q", "-c", local, "--track", name]).map(drop)
    } else {
        cmd::write(root, &["switch", "-q", name]).map(drop)
    }
}

/// Guarda los cambios, cambia de rama y los deja en el stash.
pub fn switch_stashing(root: &Path, from: &str, name: &str, remote: bool) -> Result<()> {
    stash_push(root, &format!("Cambios de {from}"))?;
    let saved = cmd::read_text(root, &["rev-parse", "--verify", "-q", "refs/stash"]);
    switch(root, name, remote).inspect_err(|_| {
        let _ = saved.and_then(|sha| stash_pop(root, &sha));
    })
}

/// Las reglas de `git check-ref-format --branch`, sin lanzar un proceso: se
/// consulta en cada pulsación.
pub fn valid_branch_name(name: &str) -> bool {
    let bad = |c: char| c.is_ascii_control() || " ~^:?*[\\".contains(c);
    !name.is_empty()
        && name != "HEAD"
        && name != "@"
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains(bad)
        && name.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock"))
}

pub fn create_branch(root: &Path, name: &str, from: Option<&str>) -> Result<()> {
    let mut a = vec!["switch", "-q", "--no-track", "-c", name];
    a.extend(from);
    cmd::write(root, &a).map(drop)
}

pub fn rename_branch(root: &Path, old: &str, new: &str) -> Result<()> {
    cmd::write(root, &["branch", "-m", old, new]).map(drop)
}

pub fn delete_branch(root: &Path, name: &str) -> Result<()> {
    cmd::write(root, &["branch", "-D", name]).map(drop)
}

/// Adelanta la rama hasta su remoto solo si no hay nada propio que mezclar.
pub fn fast_forward(root: &Path) -> Result<()> {
    cmd::write(root, &["merge", "--ff-only", "-q", "@{upstream}"]).map(drop)
}

/// Un commit con más de un padre.
pub fn is_merge(root: &Path, sha: &str) -> Result<bool> {
    let line = cmd::read_text(root, &["rev-list", "--parents", "-n1", sha, "--"])?;
    Ok(line.split(' ').count() > 2)
}

/// Define la dirección de `origin`, exista o no.
pub fn set_origin(root: &Path, url: &str) -> Result<()> {
    let known = cmd::read_text(root, &["remote"])?.lines().any(|r| r == "origin");
    let action = if known { "set-url" } else { "add" };
    cmd::write(root, &["remote", action, "origin", "--", url]).map(drop)
}

pub fn merge(root: &Path, name: &str) -> Result<()> {
    cmd::write(root, &["merge", "--no-edit", name]).map(drop)
}

pub fn revert(root: &Path, sha: &str, is_merge: bool) -> Result<()> {
    let mut a = vec!["revert", "--no-edit"];
    if is_merge {
        a.extend(["-m", "1"]);
    }
    a.push(sha);
    cmd::write(root, &a).map(drop)
}

pub fn cherry_pick(root: &Path, sha: &str, is_merge: bool) -> Result<()> {
    let mut a = vec!["cherry-pick"];
    if is_merge {
        a.extend(["-m", "1"]);
    }
    a.push(sha);
    cmd::write(root, &a).map(drop)
}

pub fn tag(root: &Path, name: &str, sha: &str) -> Result<()> {
    cmd::write(root, &["tag", name, sha]).map(drop)
}

// ------------------------------------------------------------------- stash

pub fn stash_push(root: &Path, message: &str) -> Result<()> {
    let mut a = vec!["stash", "push", "-q", "--include-untracked"];
    if !message.is_empty() {
        a.extend(["-m", message]);
    }
    cmd::write(root, &a).map(drop)
}

/// Guarda solo algunos archivos; el resto de cambios sigue en la carpeta.
pub fn stash_files(root: &Path, files: &[FileChange], message: &str) -> Result<()> {
    let mut a = vec!["stash", "push", "-q", "--include-untracked"];
    if !message.is_empty() {
        a.extend(["-m", message]);
    }
    with_stdin_paths(root, &a, files.iter().flat_map(both_paths))
}

/// Posición actual de un borrador. Git los numera, y el número cambia cada vez
/// que alguien guarda otro: por eso se piden por su SHA.
fn stash_at(root: &Path, sha: &str) -> Result<String> {
    let list = cmd::read_text(root, &["stash", "list", "--format=%H %gd"])?;
    let hit = list.lines().filter_map(|l| l.split_once(' ')).find(|x| x.0 == sha);
    hit.map(|x| x.1.to_owned()).ok_or_else(|| GitError::new("Ese borrador ya no existe"))
}

pub fn stash_pop(root: &Path, sha: &str) -> Result<()> {
    cmd::write(root, &["stash", "pop", "-q", &stash_at(root, sha)?]).map(drop)
}

/// Recupera el más reciente.
pub fn stash_pop_last(root: &Path) -> Result<()> {
    cmd::write(root, &["stash", "pop", "-q"]).map(drop)
}

pub fn stash_drop(root: &Path, sha: &str) -> Result<()> {
    cmd::write(root, &["stash", "drop", "-q", &stash_at(root, sha)?]).map(drop)
}

// --------------------------------------------------------------------- red

pub fn fetch(root: &Path, remote: &str, cancel: &Cancel, on: impl FnMut(Progress)) -> Result<()> {
    cmd::write_progress(root, &["fetch", "--progress", "--prune", remote], cancel, on)
}

/// Consulta de fondo: nadie la pidió, así que solo trae las referencias. Ni
/// recorre submódulos ni aprovecha para compactar el repositorio.
pub fn fetch_quiet(root: &Path, remote: &str, cancel: &Cancel) -> Result<()> {
    let slow = ["-c", "http.lowSpeedLimit=500", "-c", "http.lowSpeedTime=20"];
    let mut a = slow.to_vec();
    a.extend(["fetch", "--quiet", "--prune", "--no-recurse-submodules", "--no-auto-maintenance", remote]);
    cmd::write_progress(root, &a, cancel, |_| {})
}

pub fn pull(root: &Path, cancel: &Cancel, on: impl FnMut(Progress)) -> Result<()> {
    let mut a = Vec::new();
    // Sin preferencia del usuario, git moderno se niega a traer ramas que divergen.
    if cmd::read(root, &["config", "--get-regexp", r"^(pull\.(rebase|ff)|branch\..*\.rebase)$"]).is_err() {
        a.extend(["-c", "pull.rebase=false"]);
    }
    a.extend(["pull", "--progress", "--no-edit"]);
    cmd::write_progress(root, &a, cancel, on)
}

pub struct Push<'a> {
    pub remote: &'a str,
    pub branch: &'a str,
    /// Nombre en el remoto si ya está publicada.
    pub upstream: Option<&'a str>,
    pub force: bool,
}

pub fn push(root: &Path, p: &Push, cancel: &Cancel, on: impl FnMut(Progress)) -> Result<()> {
    let target = p.upstream.and_then(|u| u.strip_prefix(p.remote)?.strip_prefix('/')).unwrap_or(p.branch);
    let spec = format!("refs/heads/{}:refs/heads/{target}", p.branch);
    let mut a = vec!["push", "--progress"];
    if p.upstream.is_none() {
        a.push("--set-upstream");
    }
    if p.force {
        // Solo pisa el remoto si sigue como lo vimos en el último fetch.
        a.extend(["--force-with-lease", "--force-if-includes"]);
    }
    a.extend([p.remote, &spec]);
    cmd::write_progress(root, &a, cancel, on)
}

pub fn clone(url: &str, dest: &Path, cancel: &Cancel, on: impl FnMut(Progress)) -> Result<()> {
    let parent = dest.parent().ok_or_else(|| GitError::new("Carpeta de destino no válida"))?;
    std::fs::create_dir_all(parent).map_err(|e| GitError::new(format!("No se pudo crear la carpeta: {e}")))?;
    let d = dest.to_string_lossy();
    cmd::write_progress(parent, &["clone", "--progress", "--recurse-submodules", "--", url, &d], cancel, on)
}

/// Descarga un submódulo en el commit que su repositorio tiene anotado.
pub fn submodule(top: &Path, rel: &str, cancel: &Cancel, on: impl FnMut(Progress)) -> Result<()> {
    cmd::write_progress(top, &["submodule", "update", "--init", "--recursive", "--progress", "--", rel], cancel, on)
}

pub fn init(dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest).map_err(|e| GitError::new(format!("No se pudo crear la carpeta: {e}")))?;
    cmd::write(dest, &["-c", "init.defaultBranch=main", "init", "-q"]).map(drop)
}

// ---------------------------------------------------------------- identidad

pub fn identity(root: &Path) -> (String, String) {
    let get = |k: &str| cmd::read_text(root, &["config", "--get", k]).unwrap_or_default();
    (get("user.name"), get("user.email"))
}

pub fn set_identity(root: &Path, name: &str, email: &str) -> Result<()> {
    cmd::write(root, &["config", "--global", "user.name", name])?;
    cmd::write(root, &["config", "--global", "user.email", email]).map(drop)
}
