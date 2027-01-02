//! Ramas, stashes, remotos y submódulos.

use super::{cmd, Result};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// `main` o, si es remota, `origin/main`.
    pub name: String,
    pub remote: bool,
    pub upstream: Option<String>,
    pub time: i64,
    /// Otra carpeta (worktree) la tiene en uso.
    pub worktree: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    /// `stash@{0}`
    pub id: String,
    pub sha: String,
    pub message: String,
    pub time: i64,
}

impl Stash {
    /// «On main: mensaje» → «mensaje».
    pub fn name(&self) -> &str {
        self.message.split_once(": ").map_or(self.message.as_str(), |x| x.1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    pub branches: Vec<Branch>,
    pub stashes: Vec<Stash>,
    pub remotes: Vec<Remote>,
    pub submodules: Vec<String>,
    /// Índices de las ramas remotas sin copia local.
    pub remote_only: Vec<usize>,
}

impl Refs {
    pub fn load(root: &Path) -> Result<Self> {
        let branches = branches(root)?;
        Ok(Self {
            remote_only: remote_only(&branches),
            branches,
            stashes: stashes(root),
            remotes: remotes(root),
            submodules: submodules(root),
        })
    }

    pub fn local(&self) -> impl Iterator<Item = &Branch> {
        self.branches.iter().filter(|b| !b.remote)
    }

    /// Remoto con el que se sincroniza una rama.
    pub fn remote_for(&self, upstream: Option<&str>) -> Option<&Remote> {
        upstream
            .and_then(|u| self.remotes.iter().find(|r| u.strip_prefix(&r.name).is_some_and(|x| x.starts_with('/'))))
            .or_else(|| self.remotes.iter().find(|r| r.name == "origin"))
            .or_else(|| self.remotes.first())
    }
}

/// Ramas remotas que no tienen ya una local con el mismo nombre.
fn remote_only(all: &[Branch]) -> Vec<usize> {
    let local = || all.iter().filter(|b| !b.remote);
    let names: std::collections::HashSet<&str> = local().map(|b| b.name.as_str()).collect();
    let tracked: std::collections::HashSet<&str> = local().filter_map(|b| b.upstream.as_deref()).collect();
    let short = |b: &Branch| b.name.split_once('/').map_or(b.name.clone(), |x| x.1.to_owned());
    (0..all.len())
        .filter(|&i| all[i].remote && !tracked.contains(all[i].name.as_str()) && !names.contains(short(&all[i]).as_str()))
        .collect()
}

fn branches(root: &Path) -> Result<Vec<Branch>> {
    let out = cmd::read_text(
        root,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%00%(upstream:short)%00%(committerdate:unix)%00%(worktreepath)%00%(symref)%00%(HEAD)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\0').collect();
            let [name, up, time, wt, symref, head] = f[..] else { return None };
            // `origin/HEAD` solo apunta a otra rama.
            if !symref.is_empty() {
                return None;
            }
            let (name, remote) = match name.strip_prefix("refs/heads/") {
                Some(n) => (n, false),
                None => (name.strip_prefix("refs/remotes/")?, true),
            };
            Some(Branch {
                name: name.into(),
                remote,
                upstream: (!up.is_empty()).then(|| up.into()),
                time: time.parse().unwrap_or(0),
                worktree: (!wt.is_empty() && head != "*").then(|| wt.into()),
            })
        })
        .collect())
}

fn stashes(root: &Path) -> Vec<Stash> {
    let out = cmd::read_text(root, &["stash", "list", "--format=%gd%x00%H%x00%at%x00%gs"]).unwrap_or_default();
    out.lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\0');
            Some(Stash {
                id: f.next()?.into(),
                sha: f.next()?.into(),
                time: f.next()?.parse().ok()?,
                message: f.next()?.into(),
            })
        })
        .collect()
}

pub fn remotes(root: &Path) -> Vec<Remote> {
    let out = cmd::read_text(root, &["remote", "-v"]).unwrap_or_default();
    out.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once('\t')?;
            let url = rest.strip_suffix(" (push)")?;
            Some(Remote { name: name.into(), url: url.into() })
        })
        .collect()
}

/// Rutas de `.gitmodules` que ya están clonadas.
fn submodules(root: &Path) -> Vec<String> {
    if !root.join(".gitmodules").exists() {
        return Vec::new();
    }
    let out = cmd::read_text(root, &["config", "-f", ".gitmodules", "--get-regexp", r"^submodule\..*\.path$"])
        .unwrap_or_default();
    let mut v: Vec<String> = out
        .lines()
        .filter_map(|l| l.split_once(' ').map(|x| x.1.to_owned()))
        .filter(|p| root.join(p).join(".git").exists())
        .collect();
    v.sort();
    v
}

/// Página web de un remoto: acepta `git@host:a/b.git`, `ssh://` y `https://`.
pub fn web_url(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let (host, path) = if let Some(x) = r.strip_prefix("https://").or_else(|| r.strip_prefix("http://")) {
        x.split_once('/')?
    } else if let Some(x) = r.strip_prefix("ssh://") {
        x.split_once('/')?
    } else {
        r.split_once(':')?
    };
    let host = host.rsplit('@').next()?;
    let host = host.split(':').next()?;
    if host.is_empty() || !host.contains('.') || path.is_empty() {
        return None;
    }
    Some(format!("https://{host}/{path}"))
}

/// La dirección sin la clave que pueda llevar, para poder guardarla.
pub fn without_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_owned() };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let Some((user, host)) = host.rsplit_once('@') else { return url.to_owned() };
    // En https el usuario suele ser un token; en ssh hace falta para conectarse.
    match user.split(':').next().filter(|_| !scheme.starts_with("http")) {
        Some(user) => format!("{scheme}://{user}@{host}{path}"),
        None => format!("{scheme}://{host}{path}"),
    }
}

/// Nombre de carpeta sugerido al clonar.
pub fn clone_dir_name(url: &str) -> String {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    u.rsplit(['/', ':']).next().unwrap_or("").to_owned()
}

/// `dueño/repo` se entiende como un repositorio de GitHub.
pub fn expand_clone_url(input: &str) -> String {
    let s = input.trim();
    let simple = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    match s.split_once('/') {
        Some((a, b)) if simple(a) && simple(b) && !a.contains('.') => format!("https://github.com/{a}/{b}.git"),
        _ => s.to_owned(),
    }
}
