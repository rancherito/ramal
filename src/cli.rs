//! `ramal <comando>`: control sin interfaz, pensado para agentes.
//!
//! Responde JSON por stdout. Los errores van por stderr, también en JSON: código
//! 1 si falla la operación, 2 si el comando está mal escrito y 3 si es algo
//! difícil de revertir y falta `--yes`. Nunca pregunta.

use crate::bulk::{self, Found, Stop};
use crate::config::{Config, Repo};
use crate::git::cmd::Cancel;
use crate::git::diff::{self, Options};
use crate::git::history::{self, Label};
use crate::git::ops::{self, CommitRequest, Push};
use crate::git::refs::{self, Refs};
use crate::git::status::{self, FileChange, FileKind, RepoInfo, Status};
use crate::git::{GitError, cmd};
use crate::ai::{self, Writer, Written};
use crate::{desktop, github};
use crate::repos;
use crate::secrets::{self, Finding, Target};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const HELP: &str = "\
ramal: cliente Git. Sin comando abre la app; `ramal <carpeta>` abre esa carpeta.

REPO es un alias («web - docs»), un nombre de carpeta o una ruta.
Si se omite -r, se usa la carpeta actual. Todo responde JSON, salvo los parches.
Salida 0: bien. 1: falló. 2: comando mal escrito. 3: falta confirmar con --yes.

Repositorios
  repos [--pending] [--filter TEXTO]     estado de cada uno
  add RUTA [--alias NOMBRE]              agrega uno que ya existe
  clone URL [RUTA] [--alias NOMBRE]      clona y lo agrega; acepta dueño/repo
  init RUTA                              crea uno nuevo y lo agrega
  import                                 trae los de GitHub Desktop
  alias REPO [NOMBRE]                    cambia el alias; sin NOMBRE lo quita
  pin REPO [--off]                       lo fija arriba en la lista
  forget REPO                            lo quita de la lista, no del disco

Consultar
  status   [-r REPO]
  diff     [-r REPO] [ARCHIVO...]        parche de los cambios locales
  log      [-r REPO] [-n 20] [--search TEXTO] [ARCHIVO]
  show     [-r REPO] SHA [ARCHIVO]       un commit; con ARCHIVO, su parche
  blame    [-r REPO] ARCHIVO [--lines 10-20]
  branches [-r REPO]
  stashes  [-r REPO]
  incoming [-r REPO]                     lo que hay por traer, sin integrarlo
  diff --incoming [-r REPO] [ARCHIVO...]
  secrets  [-r REPO]                     busca credenciales en los cambios
  web      [-r REPO]                     dirección del repositorio y del pull request

Commits
  commit   [-r REPO] -m MENSAJE (--all | ARCHIVO... | --patch RUTA) [--allow-secrets]
  commit   [-r REPO] --amend [-m MENSAJE] [--all | ARCHIVO...]
  message  [-r REPO] (--all | ARCHIVO... | --patch RUTA) [--with claude|codex]
                                         lo escribe una IA; no hace el commit
  undo     [-r REPO]                     deshace el último, si no se ha enviado
  revert   [-r REPO] SHA
  pick     [-r REPO] SHA                 lo aplica en la rama actual
  tag      [-r REPO] NOMBRE [SHA]
  discard  [-r REPO] ARCHIVO...          deja una copia en la Papelera
  ignore   [-r REPO] PATRÓN              lo agrega a .gitignore

Ramas y borradores
  switch   [-r REPO] RAMA [--create]
  merge    [-r REPO] RAMA
  rename   [-r REPO] ACTUAL NUEVO
  delete-branch [-r REPO] RAMA --yes
  resolve  [-r REPO] ARCHIVO (--ours | --theirs)
  continue [-r REPO] [-m MENSAJE]        termina la fusión, rebase, etc.
  abort    [-r REPO] --yes
  stash    [-r REPO] [-m MENSAJE] [ARCHIVO...]
  unstash  [-r REPO] [SHA]               sin SHA, el más reciente
  drop     [-r REPO] SHA --yes           elimina un borrador

Remoto
  fetch    [-r REPO | --all]
  pull     [-r REPO | --all]             --all solo adelanta los que están limpios
  push     [-r REPO] [--force --yes]     publica la rama si hace falta
  remote   [-r REPO] [URL]               muestra los remotos o define origin
  publish  [-r REPO] [--owner O] [--name N] [--public --yes]

App y cuenta
  open     [REPO]                        muestra el repositorio en la app
  app      status | show | hide | start | quit
  config   [CLAVE [VALOR]]
  account  [switch USUARIO | login | logout USUARIO --yes]

`commit` incluye exactamente lo indicado, aunque haya otra cosa en el índice.
`--patch -` lee un parche de la entrada: sirve para incluir solo unas líneas.
Si lo agregado parece llevar credenciales, falla y dice dónde; usa
--allow-secrets solo si una persona lo revisó.
`message` envía esos cambios a Anthropic (Claude Code) o a OpenAI (Codex), con tu
cuenta. Sin --with usa el ajuste `ai_writer`. Si llevan credenciales, no envía nada.
Forzar un envío usa --force-with-lease: no pisa commits que no hayas visto.
";

/// Comando, opciones que acepta y cuántos argumentos sueltos admite.
const COMMANDS: &[(&str, &[&str], usize)] = &[
    ("repos", &["--pending", "--filter"], 0),
    ("add", &["--alias"], 1),
    ("clone", &["--alias"], 2),
    ("init", &[], 1),
    ("import", &[], 0),
    ("alias", &[], 2),
    ("pin", &["--off"], 1),
    ("forget", &[], 1),
    ("status", &["-r"], 0),
    ("diff", &["-r", "--incoming"], MANY),
    ("log", &["-r", "-n", "--search"], 1),
    ("show", &["-r"], 2),
    ("blame", &["-r", "--lines"], 1),
    ("branches", &["-r"], 0),
    ("stashes", &["-r"], 0),
    ("incoming", &["-r"], 0),
    ("secrets", &["-r"], 0),
    ("web", &["-r"], 0),
    ("commit", &["-r", "-m", "--all", "--patch", "--amend", "--allow-secrets"], MANY),
    ("message", &["-r", "--all", "--patch", "--with"], MANY),
    ("undo", &["-r"], 0),
    ("revert", &["-r"], 1),
    ("pick", &["-r"], 1),
    ("tag", &["-r"], 2),
    ("discard", &["-r"], MANY),
    ("ignore", &["-r"], 1),
    ("switch", &["-r", "--create"], 1),
    ("merge", &["-r"], 1),
    ("rename", &["-r"], 2),
    ("delete-branch", &["-r", "--yes"], 1),
    ("resolve", &["-r", "--ours", "--theirs"], 1),
    ("continue", &["-r", "-m"], 0),
    ("abort", &["-r", "--yes"], 0),
    ("stash", &["-r", "-m"], MANY),
    ("unstash", &["-r"], 1),
    ("drop", &["-r", "--yes"], 1),
    ("fetch", &["-r", "--all"], 0),
    ("pull", &["-r", "--all"], 0),
    ("push", &["-r", "--force", "--yes"], 0),
    ("remote", &["-r"], 1),
    ("publish", &["-r", "--owner", "--name", "--public", "--yes"], 0),
    ("open", &[], 1),
    ("app", &[], 1),
    ("config", &["--yes"], 2),
    ("account", &["--yes"], 2),
    ("help", &[], 0),
];
const MANY: usize = usize::MAX;

#[derive(Debug)]
enum Fail {
    Usage(String),
    Git(GitError),
    /// Qué no se hizo por ellas, y dónde están.
    Secrets(&'static str, Vec<Finding>),
    /// Es difícil de revertir: hay que repetirlo con `--yes`.
    Confirm(String),
    /// Quedó a medias: el estado dice qué falta resolver.
    Stuck(GitError, Value),
}

impl From<GitError> for Fail {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

type Res<T> = Result<T, Fail>;

fn usage<T>(t: impl Into<String>) -> Res<T> {
    Err(Fail::Usage(t.into()))
}

fn fail<T>(t: impl Into<String>) -> Res<T> {
    Err(Fail::Git(GitError::new(t)))
}

#[derive(Default, Debug)]
struct Args {
    /// Opciones sin valor que se escribieron.
    on: Vec<String>,
    /// Opciones con su valor.
    with: Vec<(String, String)>,
    rest: Vec<String>,
}

impl Args {
    fn has(&self, flag: &str) -> bool {
        self.on.iter().any(|f| f == flag)
    }
    fn get(&self, flag: &str) -> Option<&str> {
        self.with.iter().rev().find(|x| x.0 == flag).map(|x| x.1.as_str())
    }
    fn arg(&self, i: usize, what: &str) -> Res<&str> {
        self.rest.get(i).map(String::as_str).map_or_else(|| usage(format!("falta {what}")), Ok)
    }
    fn confirmed(&self, effect: impl Into<String>) -> Res<()> {
        if self.has("--yes") { Ok(()) } else { Err(Fail::Confirm(effect.into())) }
    }
}

fn parse(cmd: &str, args: &[String]) -> Res<Args> {
    const VALUED: [&str; 11] =
        ["-r", "-m", "-n", "--alias", "--filter", "--search", "--patch", "--lines", "--owner", "--name", "--with"];
    let Some((_, allowed, max)) = COMMANDS.iter().find(|c| c.0 == cmd) else {
        return usage(format!("comando desconocido: {cmd}"));
    };
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        if x == "--" {
            a.rest.extend(it.cloned());
            break;
        }
        // Un guion solo es «la entrada estándar», no una opción.
        if !x.starts_with('-') || x == "-" {
            a.rest.push(x.clone());
            continue;
        }
        let flag = match x.as_str() {
            "--repo" => "-r",
            "--message" => "-m",
            f => f,
        };
        // Cada comando acepta solo lo suyo: una opción mal puesta no se ignora.
        if !allowed.contains(&flag) {
            return usage(format!("`{cmd}` no acepta {x}"));
        }
        if VALUED.contains(&flag) {
            let Some(v) = it.next() else { return usage(format!("falta el valor de {x}")) };
            a.with.push((flag.to_owned(), v.clone()));
        } else {
            a.on.push(flag.to_owned());
        }
    }
    if a.rest.len() > *max {
        return usage(format!("argumento de más: {}", a.rest[*max]));
    }
    Ok(a)
}

/// Busca por alias, luego por nombre de carpeta y al final como ruta.
fn resolve(cfg: &Config, want: Option<&str>) -> Res<PathBuf> {
    let Some(w) = want else { return Ok(PathBuf::from(".")) };
    let low = w.to_lowercase();
    for by_alias in [true, false] {
        let name = |r: &Repo| if by_alias { r.alias.clone() } else { Some(status::name_of(&r.path)) };
        let hits: Vec<&Repo> = cfg.repos.iter().filter(|r| name(r).is_some_and(|n| n.to_lowercase() == low)).collect();
        match hits[..] {
            [] => {}
            [r] => return Ok(r.path.clone()),
            _ => {
                let list: Vec<String> = hits.iter().map(|r| format!("{} ({})", r.label(), r.path.display())).collect();
                return fail(format!("«{w}» coincide con varios: {}. Usa el alias o la ruta.", list.join("; ")));
            }
        }
    }
    let p = Path::new(w);
    if p.is_dir() { Ok(p.to_owned()) } else { fail(format!("No conozco el repositorio «{w}». Mira `ramal repos`.")) }
}

fn kind(k: FileKind) -> &'static str {
    match k {
        FileKind::New => "new",
        FileKind::Modified => "modified",
        FileKind::Deleted => "deleted",
        FileKind::Renamed => "renamed",
        FileKind::Conflicted => "conflicted",
    }
}

fn status_json(cfg: &Config, r: &RepoInfo, st: &Status) -> Value {
    let files: Vec<Value> = st
        .files
        .iter()
        .map(|f| json!({"path": f.path, "from": f.orig, "state": kind(f.kind), "submodule": f.submodule}))
        .collect();
    json!({
        "repo": cfg.label(&r.root), "path": r.root, "branch": st.branch, "head": st.head,
        "upstream": st.upstream, "published": st.published(), "ahead": st.ahead, "behind": st.behind,
        "in_progress": st.pending.map(|p| p.command()), "files": files,
    })
}

/// Archivos pedidos, tal como los ve `status`. Uno que no cambió es un error.
fn pick(st: &Status, r: &RepoInfo, names: &[String]) -> Res<Vec<FileChange>> {
    let mut v: Vec<FileChange> = Vec::new();
    for n in names {
        let abs = Path::new(n);
        let rel = abs.strip_prefix(&r.root).unwrap_or(abs);
        let rel = rel.strip_prefix(".").unwrap_or(rel);
        let Some(f) = st.files.iter().find(|f| Path::new(&f.path) == rel) else {
            return fail(format!("{n} no tiene cambios. Las rutas parten de la raíz del repositorio."));
        };
        if !v.contains(f) {
            v.push(f.clone());
        }
    }
    Ok(v)
}

fn idle(st: &Status) -> Res<()> {
    match st.pending {
        Some(p) => fail(format!("Hay un {} a medias. Termínalo o abórtalo en la app.", p.command())),
        None => Ok(()),
    }
}

/// Comandos que no actúan sobre un repositorio concreto.
fn general(cmd: &str, a: &Args, cfg: &mut Config) -> Option<Res<Value>> {
    Some((|| match cmd {
        "repos" => Ok(list(cfg, a)),
        "import" => {
            let n = cfg.merge(repos::from_desktop()?);
            Ok(json!({"added": n, "total": cfg.repos.len()}))
        }
        "add" => {
            let r = RepoInfo::open(Path::new(a.arg(0, "la ruta")?))?;
            Ok(register(cfg, &r.root, a.get("--alias")))
        }
        "clone" => {
            let url = refs::expand_clone_url(a.arg(0, "la dirección")?);
            let name = refs::clone_dir_name(&url);
            let dest = a.rest.get(1).map_or_else(|| cfg.clone_dir().join(&name), PathBuf::from);
            let dest = std::path::absolute(&dest).unwrap_or(dest);
            if name.is_empty() || dest.exists() {
                return fail(format!("No se puede clonar en {}: ya existe o no es válida", dest.display()));
            }
            ops::clone(&url, &dest, &Cancel::default(), |_| {})?;
            // Clonar puede tardar: se relee por si la lista cambió mientras tanto.
            *cfg = Config::load();
            Ok(register(cfg, &dest.canonicalize().unwrap_or(dest), a.get("--alias")))
        }
        "init" => {
            let dest = PathBuf::from(a.arg(0, "la ruta")?);
            if dest.join(".git").exists() {
                return fail(format!("{} ya es un repositorio", dest.display()));
            }
            ops::init(&dest)?;
            Ok(register(cfg, &RepoInfo::open(&dest)?.root, None))
        }
        "alias" | "forget" | "pin" => {
            let p = known(cfg, a.arg(0, "el repositorio")?)?;
            match cmd {
                "forget" => {
                    cfg.forget(&p);
                    return Ok(json!({"removed": p}));
                }
                "pin" => cfg.update_repo(&p, |r| r.pinned = !a.has("--off")),
                _ => {
                    let n = a.rest.get(1).filter(|n| !n.trim().is_empty()).cloned();
                    cfg.update_repo(&p, |r| r.alias = n);
                }
            }
            Ok(json!({"repo": cfg.label(&p), "path": p, "pinned": cfg.repo(&p).is_some_and(|r| r.pinned)}))
        }
        "fetch" if a.has("--all") => all_repos(a).map(|()| fetch_all(cfg)),
        "pull" if a.has("--all") => all_repos(a).map(|()| pull_all(cfg)),
        "app" => app(a.arg(0, "la acción: status, show, hide, start o quit")?),
        "config" => settings(a, cfg),
        "account" => account(a),
        // No es de estos: lo atiende `run`.
        _ => Err(Fail::Usage(String::new())),
    })())
    .filter(|r| !matches!(r, Err(Fail::Usage(t)) if t.is_empty()))
}

fn all_repos(a: &Args) -> Res<()> {
    if a.get("-r").is_some() { usage("usa -r o --all, no ambos") } else { Ok(()) }
}

fn register(cfg: &mut Config, root: &Path, alias: Option<&str>) -> Value {
    cfg.merge(vec![Repo::new(root)]);
    if let Some(n) = alias {
        cfg.update_repo(root, |x| x.alias = Some(n.to_owned()));
    }
    json!({"repo": cfg.label(root), "path": root})
}

/// Ruta de un repositorio que está en la lista.
fn known(cfg: &Config, want: &str) -> Res<PathBuf> {
    let mut p = resolve(cfg, Some(want))?;
    if cfg.repo(&p).is_none() {
        p = RepoInfo::open(&p)?.root;
    }
    if cfg.repo(&p).is_some() { Ok(p) } else { fail(format!("{} no está en la lista", p.display())) }
}

fn app(action: &str) -> Res<Value> {
    if !desktop::CAN_HIDE {
        return fail("`ramal app` solo funciona en macOS");
    }
    let state = || match desktop::running() {
        Some(r) => json!({"running": true, "hidden": r.hidden, "pid": r.pid}),
        None => json!({"running": false}),
    };
    let wait = |done: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    match action {
        "status" => {}
        "show" => {
            launch(&[])?;
            wait(&|| desktop::running().is_some_and(|r| !r.hidden));
        }
        // Arranca oculta, sin quitarle el foco a nadie.
        "start" if desktop::running().is_none() => {
            launch(&["-g", "-j"])?;
            wait(&|| desktop::running().is_some());
        }
        "start" => {}
        "hide" => {
            desktop::hide_running();
            wait(&|| desktop::running().is_none_or(|r| r.hidden));
        }
        "quit" => {
            desktop::quit_running();
            wait(&|| desktop::running().is_none());
        }
        other => return usage(format!("acción desconocida: {other}")),
    }
    Ok(state())
}

const SETTINGS: [&str; 12] = [
    "theme", "background", "splash", "auto_fetch", "check_secrets", "ai_messages", "ai_writer", "split_diff",
    "ignore_space", "sidebar", "editor", "clone_dir",
];

fn settings(a: &Args, cfg: &mut Config) -> Res<Value> {
    let mut all = serde_json::to_value(&*cfg).unwrap_or_default();
    let Some(key) = a.rest.first().map(String::as_str) else {
        return Ok(SETTINGS.iter().map(|k| ((*k).to_owned(), all[*k].clone())).collect::<serde_json::Map<_, _>>().into());
    };
    if !SETTINGS.contains(&key) {
        return usage(format!("no existe el ajuste {key}. Hay: {}", SETTINGS.join(", ")));
    }
    if let Some(v) = a.rest.get(1) {
        // `true` es un valor; `Zed` es un texto.
        let value = serde_json::from_str(v).ok().filter(|x: &Value| !x.is_number()).unwrap_or(Value::String(v.clone()));
        if key == "check_secrets" && value == json!(false) {
            a.confirmed("Los commits dejarán de avisar si llevan credenciales")?;
        }
        all[key] = value;
        match serde_json::from_value::<Config>(all.clone()) {
            Ok(mut next) => {
                next.save();
                *cfg = next;
            }
            Err(_) => return usage(format!("{v} no es un valor válido para {key}")),
        }
    }
    Ok(json!({key: serde_json::to_value(&*cfg).unwrap_or_default()[key]}))
}

fn account(a: &Args) -> Res<Value> {
    match (a.rest.first().map(String::as_str), a.rest.get(1)) {
        (None, _) => {}
        (Some("switch"), Some(u)) => github::switch(u)?,
        (Some("logout"), Some(u)) => {
            a.confirmed(format!("{u} saldrá de Ramal y de GitHub CLI"))?;
            github::logout(u)?;
        }
        (Some("login"), None) => github::login(&Cancel::default(), |c| {
            // Una persona escribe el código en la página; el comando espera.
            use std::io::Write;
            println!("{}", json!({"code": c.code, "url": c.url}));
            let _ = std::io::stdout().flush();
        })?,
        _ => return usage("usa: account [switch USUARIO | login | logout USUARIO --yes]"),
    }
    let v = github::accounts();
    Ok(json!({"gh_installed": !v.no_cli, "active": v.active, "others": v.others, "organizations": v.orgs}))
}

fn commits(v: &[history::Commit]) -> Value {
    let name = |l: &Label| match l {
        Label::Head(n) | Label::Branch(n) | Label::Remote(n) | Label::Tag(n) => n.to_string(),
    };
    v.iter()
        .map(|c| {
            json!({"sha": &*c.sha, "author": &*c.author, "date": &*c.date, "subject": &*c.subject,
                   "refs": c.refs.iter().map(name).collect::<Vec<_>>()})
        })
        .collect()
}

fn findings(v: &[Finding]) -> Value {
    v.iter().map(|f| json!({"path": f.path, "line": f.line, "kind": f.what})).collect()
}

/// `10-20` o `10`.
fn line_range(s: &str) -> Res<(u32, u32)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    match (a.trim().parse(), b.trim().parse()) {
        (Ok(a), Ok(b)) if a > 0 && a <= b => Ok((a, b)),
        _ => usage("--lines espera un rango como 10-20"),
    }
}

/// Ruta dentro del repositorio, venga absoluta o relativa a su raíz.
fn inside<'a>(root: &Path, p: &'a str) -> &'a str {
    Path::new(p).strip_prefix(root).ok().and_then(Path::to_str).unwrap_or(p).trim_start_matches("./")
}

/// Consultas: no cambian nada.
fn query(cmd: &str, a: &Args, r: &RepoInfo, st: &Status) -> Option<Res<Value>> {
    let root = &r.root;
    Some((|| match cmd {
        "diff" if a.has("--incoming") => {
            if history::incoming(root)?.commits.is_empty() {
                return Ok(Value::String(String::new()));
            }
            let d = history::incoming_detail(root)?;
            patches(root, &d, &a.rest)
        }
        "diff" => {
            let files = if a.rest.is_empty() { st.files.clone() } else { pick(st, r, &a.rest)? };
            let mut out = String::new();
            for f in files.iter().filter(|f| !(f.untracked && f.submodule)) {
                out.push_str(&diff::worktree(root, f, st.head.is_none(), Options::default())?.patch());
            }
            Ok(Value::String(out))
        }
        "log" => {
            let n = match a.get("-n").map(str::parse) {
                None => 20,
                Some(Ok(n)) => n,
                Some(Err(_)) => return usage("-n espera un número"),
            };
            if st.head.is_none() {
                return Ok(json!([]));
            }
            let mut v = match (a.rest.first(), a.get("--search")) {
                (Some(_), Some(_)) => return usage("usa un archivo o --search, no ambos"),
                (Some(f), _) => history::of_file(root, inside(root, f), n)?,
                (_, Some(q)) => history::search(root, "HEAD", q)?.commits,
                _ => history::page(root, "HEAD", 0, Default::default())?.commits,
            };
            v.truncate(n);
            Ok(commits(&v))
        }
        "show" => {
            let d = history::detail(root, &sha(root, a.arg(0, "el commit")?)?)?;
            if a.rest.len() > 1 {
                return patches(root, &d, &a.rest[1..]);
            }
            let files: Vec<Value> = d.files.iter().map(changed).collect();
            Ok(json!({"sha": d.sha, "parent": d.parent, "date": d.when, "message": d.message, "files": files}))
        }
        "blame" => {
            let lines = a.get("--lines").map(line_range).transpose()?;
            let v = history::blame(root, inside(root, a.arg(0, "el archivo")?), lines)?;
            // Todo ceros: la línea todavía no está en ningún commit.
            let done = |s: &str| !s.bytes().all(|b| b == b'0');
            Ok(v.iter()
                .map(|b| {
                    json!({"line": b.line, "sha": done(&b.sha).then_some(&b.sha), "author": done(&b.sha).then_some(&b.author),
                           "time": b.time, "text": b.text})
                })
                .collect())
        }
        "branches" => {
            let refs = Refs::load(root)?;
            Ok(refs
                .branches
                .iter()
                .map(|b| {
                    json!({"name": b.name, "remote": b.remote, "upstream": b.upstream,
                           "current": !b.remote && st.branch.as_deref() == Some(&b.name)})
                })
                .collect())
        }
        "stashes" => {
            let refs = Refs::load(root)?;
            Ok(refs.stashes.iter().map(|s| json!({"sha": s.sha, "message": s.message, "time": s.time})).collect())
        }
        "incoming" => {
            let v = history::incoming(root)?.commits;
            if v.is_empty() {
                return Ok(json!({"behind": 0, "commits": [], "files": []}));
            }
            let clash = history::incoming_conflicts(root).ok();
            let files: Vec<Value> = history::incoming_detail(root)?
                .files
                .iter()
                .map(|f| {
                    let mut j = changed(f);
                    j["conflict"] = json!(clash.as_ref().map(|c| c.contains(&f.path)));
                    j["locally_modified"] = json!(st.files.iter().any(|l| l.path == f.path));
                    j
                })
                .collect();
            Ok(json!({"behind": st.behind, "commits": commits(&v), "files": files}))
        }
        "secrets" => {
            let target = Target { files: st.files.clone(), parts: Vec::new() };
            Ok(findings(&secrets::scan(root, st.head.is_none(), &target)))
        }
        "web" => {
            let refs = Refs::load(root)?;
            let Some(url) = refs.remote_for(st.upstream.as_deref()).and_then(|r| refs::web_url(&r.url)) else {
                return fail("El remoto no tiene una página web conocida");
            };
            let pr = st.branch.as_ref().filter(|_| url.starts_with("https://github.com/") && st.published());
            let pr = pr.map(|b| format!("{url}/compare/{}?expand=1", crate::ui::topbar::encode(b)));
            Ok(json!({"repo": url, "pull_request": pr}))
        }
        "remote" if a.rest.is_empty() => {
            Ok(Refs::load(root)?.remotes.iter().map(|r| json!({"name": r.name, "url": r.url})).collect())
        }
        _ => Err(Fail::Usage(String::new())),
    })())
    .filter(|r| !matches!(r, Err(Fail::Usage(t)) if t.is_empty()))
}

fn changed(f: &history::CommitFile) -> Value {
    json!({"path": f.path, "from": f.orig, "state": kind(f.kind), "added": f.added, "deleted": f.deleted})
}

/// Parche de algunos archivos de un commit (o de lo que está por llegar).
fn patches(root: &Path, d: &history::Detail, only: &[String]) -> Res<Value> {
    let only: Vec<&str> = only.iter().map(|p| inside(root, p)).collect();
    if let Some(n) = only.iter().find(|n| !d.files.iter().any(|f| f.path == **n)) {
        return fail(format!("{n} no cambia ahí"));
    }
    let mut out = String::new();
    for f in d.files.iter().filter(|f| only.is_empty() || only.contains(&f.path.as_str())) {
        let o = Options::default();
        out.push_str(&diff::commit(root, d.parent.as_deref(), &d.rev, &f.path, f.orig.as_deref(), o)?.patch());
    }
    Ok(Value::String(out))
}

/// Completa un SHA corto, o resuelve un nombre, y comprueba que exista.
fn sha(root: &Path, want: &str) -> Res<String> {
    let spec = format!("{want}^{{commit}}");
    match cmd::read_text(root, &["rev-parse", "--verify", "-q", "--end-of-options", &spec]) {
        Ok(s) => Ok(s),
        Err(_) => fail(format!("No existe el commit {want}")),
    }
}

fn commit(a: &Args, r: &RepoInfo, st: &Status) -> Res<()> {
    let root = &r.root;
    let amend = a.has("--amend");
    let message = match a.get("-m").filter(|m| !m.trim().is_empty()) {
        Some(m) => m.to_owned(),
        None if amend => ops::last_message(root)?,
        None => return usage("falta -m MENSAJE"),
    };
    idle(st)?;
    let (files, patches) = chosen(a, r, st, amend)?;
    if !a.has("--allow-secrets") {
        let target = Target { files: files.clone(), parts: Vec::new() };
        let mut found = secrets::scan(root, st.head.is_none(), &target);
        found.extend(patches.iter().flat_map(|p| secrets::scan_patch(&String::from_utf8_lossy(p))));
        if !found.is_empty() {
            return Err(Fail::Secrets("No se hizo el commit", found));
        }
    }
    Ok(ops::commit(r, &CommitRequest { files, patches, message, amend })?)
}

type Chosen = (Vec<FileChange>, Vec<Vec<u8>>);

/// Lo que se pidió incluir: todo, unos archivos o un parche.
fn chosen(a: &Args, r: &RepoInfo, st: &Status, none_is_fine: bool) -> Res<Chosen> {
    let (mut files, mut patches) = (Vec::new(), Vec::new());
    match (a.has("--all"), a.rest.is_empty(), a.get("--patch")) {
        (true, true, None) => {
            files = st.files.iter().filter(|f| !(f.untracked && f.submodule)).cloned().collect();
        }
        (false, false, None) => files = pick(st, r, &a.rest)?,
        (false, true, Some(p)) => patches.push(read_patch(p)?),
        (false, true, None) if none_is_fine => {}
        _ => return usage("indica los archivos, --all o --patch"),
    }
    if files.is_empty() && patches.is_empty() && !none_is_fine {
        return fail("No hay cambios para incluir");
    }
    Ok((files, patches))
}

/// Propone el mensaje; el commit lo hace quien lo pidió.
fn message(a: &Args, cfg: &Config, r: &RepoInfo, st: &Status) -> Res<Value> {
    if !cfg.ai_messages {
        return fail("Está desactivado. Se activa con `ramal config ai_messages true`.");
    }
    let by = match a.get("--with") {
        None => cfg.ai_writer,
        Some("claude") => Writer::Claude,
        Some("codex") => Writer::Codex,
        Some(_) => return usage("--with acepta claude o codex"),
    };
    let (files, patches) = chosen(a, r, st, false)?;
    let input = ai::Input { target: Target { files, parts: Vec::new() }, patches, unborn: st.head.is_none(), amends: None };
    match ai::write(&r.root, &input, by, &Cancel::default())? {
        Written::Message(m) => {
            let (summary, body) = m.split_once('\n').unwrap_or((&m, ""));
            Ok(json!({"message": m, "summary": summary, "body": body.trim()}))
        }
        Written::Secrets(found) => Err(Fail::Secrets("No se envió nada", found)),
        Written::SignIn(cmd) => fail(format!("Falta iniciar sesión en {}. Ejecuta en la terminal: {cmd}", by.name())),
    }
}

fn read_patch(from: &str) -> Res<Vec<u8>> {
    use std::io::Read;
    let mut v = Vec::new();
    let read = if from == "-" {
        std::io::stdin().read_to_end(&mut v).map(drop)
    } else {
        std::fs::read(from).map(|b| v = b)
    };
    match read {
        Err(e) => fail(format!("No se pudo leer el parche: {e}")),
        Ok(()) if v.trim_ascii().is_empty() => fail("El parche está vacío"),
        Ok(()) => Ok(v),
    }
}

/// Acciones sobre un repositorio. Al terminar se responde con su estado.
fn act(cmd: &str, a: &Args, cfg: &mut Config, r: &RepoInfo, st: &Status) -> Res<()> {
    let root = &r.root;
    let quiet = |_| {};
    match cmd {
        "status" => {}
        "commit" => commit(a, r, st)?,
        "undo" => {
            idle(st)?;
            if st.published() && st.ahead == 0 {
                return fail("El último commit ya está en el remoto. Usa `ramal revert`.");
            }
            ops::undo_commit(root)?;
        }
        "revert" | "pick" => {
            idle(st)?;
            let s = sha(root, a.arg(0, "el commit")?)?;
            let merge = ops::is_merge(root, &s)?;
            if cmd == "pick" { ops::cherry_pick(root, &s, merge)? } else { ops::revert(root, &s, merge)? }
        }
        "tag" => {
            let name = a.arg(0, "el nombre")?;
            if !ops::valid_branch_name(name) {
                return fail(format!("«{name}» no es un nombre válido"));
            }
            ops::tag(root, name, &sha(root, a.rest.get(1).map_or("HEAD", String::as_str))?)?;
        }
        "discard" => {
            if a.rest.is_empty() {
                return usage("indica los archivos a descartar");
            }
            let files = pick(st, r, &a.rest)?;
            if let Some(f) = files.iter().find(|f| f.submodule || f.kind == FileKind::Conflicted) {
                return fail(format!("{} es un submódulo o tiene conflictos: usa `resolve` o la app", f.path));
            }
            ops::discard(r, &files)?;
        }
        "ignore" => ops::ignore(root, a.arg(0, "el patrón")?)?,
        "switch" => {
            let b = a.arg(0, "la rama")?;
            if a.has("--create") {
                if !ops::valid_branch_name(b) {
                    return fail(format!("«{b}» no es un nombre de rama válido"));
                }
                ops::create_branch(root, b, None)?;
            } else {
                let refs = Refs::load(root)?;
                let local = refs.local().any(|l| l.name == *b);
                ops::switch(root, b, !local && refs.branches.iter().any(|x| x.remote && x.name == *b))?;
            }
        }
        "merge" => {
            idle(st)?;
            ops::merge(root, branch(root, a.arg(0, "la rama")?)?)?;
        }
        "rename" => {
            let (old, new) = (a.arg(0, "la rama")?, a.arg(1, "el nombre nuevo")?);
            if !ops::valid_branch_name(new) {
                return fail(format!("«{new}» no es un nombre de rama válido"));
            }
            ops::rename_branch(root, branch(root, old)?, new)?;
        }
        "delete-branch" => {
            let b = branch(root, a.arg(0, "la rama")?)?;
            if st.branch.as_deref() == Some(b) {
                return fail("Estás en esa rama. Cambia a otra antes de eliminarla.");
            }
            a.confirmed(format!("Se eliminará {b} de este equipo, con los commits que solo estén en ella"))?;
            ops::delete_branch(root, b)?;
        }
        "resolve" => {
            let side = match (a.has("--ours"), a.has("--theirs")) {
                (true, false) => ops::Side::Ours,
                (false, true) => ops::Side::Theirs,
                _ => return usage("indica --ours o --theirs"),
            };
            let f = pick(st, r, &a.rest[..])?;
            match f.first() {
                Some(f) if f.kind == FileKind::Conflicted => ops::resolve(root, &f.path, side)?,
                Some(f) => return fail(format!("{} no tiene conflictos", f.path)),
                None => return usage("falta el archivo"),
            }
        }
        "continue" | "abort" => {
            let Some(p) = st.pending else { return fail("No hay nada a medias") };
            if cmd == "continue" {
                ops::continue_pending(r, p, &st.files, a.get("-m").unwrap_or_default())?;
            } else {
                a.confirmed(format!("Se abortará: {}. Se pierde lo que se haya resuelto", p.command()))?;
                ops::abort_pending(root, p)?;
            }
        }
        "stash" => {
            idle(st)?;
            let m = a.get("-m").unwrap_or_default();
            if st.files.is_empty() {
                return fail("No hay cambios que guardar");
            }
            if a.rest.is_empty() { ops::stash_push(root, m)? } else { ops::stash_files(root, &pick(st, r, &a.rest)?, m)? }
        }
        "unstash" => match a.rest.first() {
            Some(s) => ops::stash_pop(root, &draft(root, s)?)?,
            None => ops::stash_pop_last(root)?,
        },
        "drop" => {
            let s = draft(root, a.arg(0, "el SHA del borrador")?)?;
            a.confirmed("Se perderán los cambios guardados en ese borrador")?;
            ops::stash_drop(root, &s)?;
        }
        "fetch" => {
            if let Some(res) = repos::fetch(root, &Cancel::default()) {
                res?;
            }
        }
        "pull" => ops::pull(root, &Cancel::default(), quiet)?,
        "push" => {
            let Some(branch) = &st.branch else { return fail("No estás en ninguna rama") };
            let refs = Refs::load(root)?;
            let Some(remote) = refs.remote_for(st.upstream.as_deref()) else { return fail("No hay un remoto configurado") };
            let force = a.has("--force");
            if force {
                a.confirmed(format!("Se reescribirá {branch} en {}", remote.name))?;
            }
            let upstream = st.upstream.as_deref().filter(|_| st.published());
            ops::push(root, &Push { remote: &remote.name, branch, upstream, force }, &Cancel::default(), quiet)?;
        }
        "remote" => ops::set_origin(root, &refs::expand_clone_url(a.arg(0, "la dirección")?))?,
        "publish" => {
            if !Refs::load(root)?.remotes.is_empty() {
                return fail("Ya tiene un remoto. Usa `ramal push`.");
            }
            let owner = match a.get("--owner") {
                Some(o) => o.to_owned(),
                None => match github::accounts().active {
                    Some(u) => u,
                    None => return fail("No hay sesión de GitHub. Usa `ramal account login`."),
                },
            };
            let name = a.get("--name").map_or_else(|| status::name_of(root), str::to_owned);
            if a.has("--public") {
                a.confirmed(format!("Cualquiera podrá ver el código y el historial en github.com/{owner}/{name}"))?;
            }
            github::publish(root, &owner, &name, !a.has("--public"))?;
        }
        "open" => {
            // La app abierta relee la configuración y cambia a este repositorio.
            cfg.opened(root);
            launch(&[]).or_else(|_| show_window(root))?;
        }
        _ => return usage(format!("comando desconocido: {cmd}")),
    }
    Ok(())
}

/// Rama local o remota que existe; así un nombre nunca se toma por una opción.
fn branch<'a>(root: &Path, name: &'a str) -> Res<&'a str> {
    let known = Refs::load(root)?.branches.iter().any(|b| b.name == name);
    if known { Ok(name) } else { fail(format!("No existe la rama {name}")) }
}

/// SHA completo de un borrador a partir de su comienzo.
fn draft(root: &Path, want: &str) -> Res<String> {
    let refs = Refs::load(root)?;
    let mut hits = refs.stashes.iter().filter(|s| want.len() >= 4 && s.sha.starts_with(want));
    match (hits.next(), hits.next()) {
        (Some(s), None) => Ok(s.sha.clone()),
        _ => fail(format!("No existe el borrador {want}. Mira `ramal stashes`.")),
    }
}

fn run(cmd: &str, a: &Args) -> Res<Value> {
    let mut cfg = Config::load();
    if let Some(r) = general(cmd, a, &mut cfg) {
        return r;
    }
    let want = if cmd == "open" { a.rest.first().map(String::as_str) } else { a.get("-r") };
    let r = RepoInfo::open(&resolve(&cfg, want)?)?;
    let st = status::load(&r)?;
    if cmd == "message" {
        return message(a, &cfg, &r, &st);
    }
    if let Some(v) = query(cmd, a, &r, &st) {
        return v;
    }
    match act(cmd, a, &mut cfg, &r, &st) {
        Ok(()) => Ok(status_json(&cfg, &r, &status::load(&r)?)),
        // Un conflicto no es un fallo cualquiera: el repositorio cambió y espera una decisión.
        Err(Fail::Git(e)) => match status::load(&r) {
            Ok(now) if now.conflicts() > 0 && st.conflicts() == 0 => Err(Fail::Stuck(e, status_json(&cfg, &r, &now))),
            _ => Err(Fail::Git(e)),
        },
        Err(e) => Err(e),
    }
}

fn list(cfg: &Config, a: &Args) -> Value {
    let q = a.get("--filter").unwrap_or_default().to_lowercase();
    let hit = |r: &&Repo| {
        let t = format!("{} {}", r.label(), r.path.display()).to_lowercase();
        q.split_whitespace().all(|w| t.contains(w))
    };
    let found: Vec<&Repo> = cfg.repos.iter().filter(hit).collect();
    let out = Mutex::new(vec![Value::Null; found.len()]);
    repos::for_each(&found, 6, |i, r| {
        let s = repos::summary(&r.path);
        if !a.has("--pending") || s.pending() {
            out.lock().unwrap()[i] = json!({
                "repo": r.label(), "path": r.path, "pinned": r.pinned, "branch": s.branch, "ahead": s.ahead, "behind": s.behind,
                "changes": s.changes, "conflicts": s.conflicts, "missing": s.missing,
            });
        }
    });
    out.into_inner().unwrap().into_iter().filter(|v| !v.is_null()).collect()
}

/// Busca cambios en todos los que siguen en disco. Devuelve sus fallos y cuántos trajeron algo.
fn check_all(cfg: &Config) -> (Vec<&Repo>, Vec<Value>, usize) {
    let all: Vec<&Repo> = cfg.repos.iter().filter(|r| r.path.is_dir()).collect();
    let paths: Vec<PathBuf> = all.iter().map(|r| r.path.clone()).collect();
    let state = Mutex::new((vec![false; all.len()], Vec::new(), 0));
    bulk::fetch(&paths, &Stop::default(), |i, found| {
        let mut s = state.lock().unwrap();
        s.2 += usize::from(matches!(found, Found::Fetched));
        match bulk::result(found) {
            Some(Err(e)) => s.1.push(json!({"repo": all[i].label(), "error": e.detail})),
            Some(Ok(())) => s.0[i] = true,
            None => {}
        }
    });
    let (ok, failed, fetched) = state.into_inner().unwrap();
    (all.into_iter().zip(ok).filter(|x| x.1).map(|x| x.0).collect(), failed, fetched)
}

fn fetch_all(cfg: &Config) -> Value {
    let (ok, failed, fetched) = check_all(cfg);
    let behind = Mutex::new(vec![Value::Null; ok.len()]);
    repos::for_each(&ok, 8, |i, r| {
        let n = repos::behind(&r.path);
        if n > 0 {
            behind.lock().unwrap()[i] = json!({"repo": r.label(), "behind": n});
        }
    });
    let behind: Vec<Value> = behind.into_inner().unwrap().into_iter().filter(|v| !v.is_null()).collect();
    json!({"checked": ok.len(), "fetched": fetched, "behind": behind, "failed": failed})
}

/// Adelanta los repositorios atrasados que no tienen nada propio pendiente.
fn pull_all(cfg: &Config) -> Value {
    let (ok, failed, _) = check_all(cfg);
    let out = Mutex::new((Vec::new(), Vec::new(), failed));
    repos::for_each(&ok, 6, |_, r| {
        if repos::behind(&r.path) == 0 {
            return;
        }
        let s = repos::summary(&r.path);
        let why = match (s.changes, s.ahead) {
            (0, 0) => None,
            (0, _) => Some("tiene commits sin enviar"),
            _ => Some("tiene cambios sin commit"),
        };
        match why.map_or_else(|| ops::fast_forward(&r.path).map(|()| None), |w| Ok(Some(w))) {
            Ok(None) => out.lock().unwrap().0.push(json!({"repo": r.label(), "commits": s.behind})),
            Ok(Some(w)) => out.lock().unwrap().1.push(json!({"repo": r.label(), "behind": s.behind, "reason": w})),
            Err(e) => out.lock().unwrap().2.push(json!({"repo": r.label(), "error": e.detail})),
        }
    });
    let (updated, skipped, failed) = out.into_inner().unwrap();
    json!({"updated": updated, "skipped": skipped, "failed": failed})
}

fn spawn(c: &mut std::process::Command) -> Res<()> {
    let null = std::process::Stdio::null;
    match c.stdin(null()).stdout(null()).stderr(null()).spawn() {
        Ok(_) => Ok(()),
        Err(e) => fail(format!("No se pudo abrir la app: {e}")),
    }
}

/// Abre la app instalada o trae al frente la que ya corre.
fn launch(flags: &[&str]) -> Res<()> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).unwrap_or_default();
    let own = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_owned);
    let installed = Path::new("/Applications/Ramal.app");
    match own.or_else(|| installed.exists().then(|| installed.to_owned())) {
        Some(app) => spawn(std::process::Command::new("open").args(flags).arg(app)),
        None => fail("No encontré Ramal.app"),
    }
}

/// Sin paquete instalado (Windows, Linux o desarrollo): una ventana nueva.
fn show_window(root: &Path) -> Res<()> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).unwrap_or_default();
    spawn(std::process::Command::new(exe).arg(root))
}

/// Atiende la línea de comandos. `None` si lo que se pide es abrir la app.
pub fn main(args: &[String]) -> Option<i32> {
    use std::io::Write;
    let cmd = args.first()?.as_str();
    let help = |a: &String| a == "--help" || a == "-h";
    let is_cmd = COMMANDS.iter().any(|c| c.0 == cmd);
    if help(&args[0]) || cmd == "help" || is_cmd && args[1..].iter().take_while(|a| *a != "--").any(help) {
        let _ = std::io::stdout().write_all(HELP.as_bytes());
        return Some(0);
    }
    if cmd == "--version" {
        println!("ramal {}", env!("CARGO_PKG_VERSION"));
        return Some(0);
    }
    if !is_cmd {
        // macOS puede pasar opciones propias (`-psn_…`) al abrir la app.
        if cmd.starts_with('-') || Path::new(cmd).exists() {
            return None;
        }
        eprintln!("{}", json!({"error": format!("«{cmd}» no es un comando ni una carpeta. Mira `ramal help`.")}));
        return Some(2);
    }
    cmd::use_own_path();
    match parse(cmd, &args[1..]).and_then(|a| run(cmd, &a)) {
        Ok(v) => {
            let text = match v {
                Value::String(s) => s,
                v => format!("{v}\n"),
            };
            // Quien lee puede cerrar antes (`| head`): no es un fallo.
            let _ = std::io::stdout().write_all(text.as_bytes());
            Some(0)
        }
        Err(Fail::Usage(t)) => {
            eprintln!("{}", json!({"error": t, "help": "ramal help"}));
            Some(2)
        }
        Err(Fail::Secrets(what, v)) => {
            let error = format!("{what}: los cambios parecen incluir credenciales. Que una persona lo revise.");
            eprintln!("{}", json!({"error": error, "secrets": findings(&v)}));
            Some(1)
        }
        Err(Fail::Confirm(effect)) => {
            eprintln!("{}", json!({"error": "Repite el comando con --yes para confirmar", "effect": effect}));
            Some(3)
        }
        Err(Fail::Stuck(e, status)) => {
            eprintln!("{}", json!({"error": e.to_string(), "detail": e.detail, "status": status}));
            Some(1)
        }
        Err(Fail::Git(e)) => {
            eprintln!("{}", json!({"error": e.to_string(), "detail": e.detail}));
            Some(1)
        }
    }
}
