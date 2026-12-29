//! `ramal <comando>`: control sin interfaz, pensado para agentes.
//!
//! Responde JSON por stdout. Los errores van por stderr, también en JSON: código
//! 1 si falla la operación y 2 si el comando está mal escrito. Nunca pregunta.

use crate::config::{Config, Repo};
use crate::git::cmd::Cancel;
use crate::git::diff::{self, Diff, LineKind, Options};
use crate::git::history::{self, Label};
use crate::git::ops::{self, CommitRequest, Push};
use crate::git::refs::Refs;
use crate::git::status::{self, FileChange, FileKind, RepoInfo, Status};
use crate::git::{GitError, cmd};
use crate::repos;
use crate::secrets::{self, Finding, Target};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const HELP: &str = "\
ramal: cliente Git. Sin comando abre la app; `ramal <carpeta>` abre esa carpeta.

REPO es un alias («web - docs»), un nombre de carpeta o una ruta.
Si se omite -r, se usa la carpeta actual. Todo responde JSON, salvo `diff`.

Lista de repositorios
  repos [--pending] [--filter TEXTO]   estado de cada uno
  add RUTA [--alias NOMBRE]            agrega un repositorio
  alias REPO [NOMBRE]                  cambia el alias; sin NOMBRE lo quita
  forget REPO                          lo quita de la lista, no del disco
  import                               trae los de GitHub Desktop

Consultar
  status   [-r REPO]
  diff     [-r REPO] [ARCHIVO...]      texto en formato patch
  log      [-r REPO] [-n 20] [--search TEXTO]
  branches [-r REPO]
  incoming [-r REPO]                   lo que hay por traer, sin integrarlo
  diff --incoming [-r REPO] [ARCHIVO...]

Modificar
  commit   [-r REPO] -m MENSAJE (--all | ARCHIVO...) [--allow-secrets]
  switch   [-r REPO] RAMA [--create]
  fetch    [-r REPO | --all]
  pull     [-r REPO]
  push     [-r REPO]                   rama actual; la publica si hace falta
  stash    [-r REPO] [-m MENSAJE]
  unstash  [-r REPO]                   recupera el stash más reciente
  discard  [-r REPO] ARCHIVO...        deja una copia en la Papelera

App
  open     [REPO]                      muestra el repositorio en la app

`commit` incluye exactamente los archivos indicados, aunque haya otros en el
índice. Si lo agregado parece llevar credenciales, falla y dice dónde; usa
--allow-secrets solo si una persona lo revisó. No hay forma de forzar un envío ni de borrar ramas desde aquí.
";

const COMMANDS: [&str; 20] = [
    "repos", "add", "alias", "forget", "import", "status", "diff", "log", "branches", "incoming", "commit", "switch", "fetch",
    "pull", "push", "stash", "unstash", "discard", "open", "help",
];

#[derive(Debug)]
enum Fail {
    Usage(String),
    Git(GitError),
    Secrets(Vec<Finding>),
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
    repo: Option<String>,
    message: Option<String>,
    alias: Option<String>,
    filter: Option<String>,
    search: Option<String>,
    count: Option<usize>,
    all: bool,
    pending: bool,
    create: bool,
    incoming: bool,
    allow_secrets: bool,
    rest: Vec<String>,
}

fn parse(cmd: &str, args: &[String]) -> Res<Args> {
    // Cada comando acepta solo lo suyo: una opción mal puesta no se ignora.
    let allowed: &[&str] = match cmd {
        "repos" => &["--pending", "--filter"],
        "add" => &["--alias"],
        "diff" => &["-r", "--incoming"],
        "log" => &["-r", "-n", "--search"],
        "commit" => &["-r", "-m", "--all", "--allow-secrets"],
        "switch" => &["-r", "--create"],
        "fetch" => &["-r", "--all"],
        "stash" => &["-r", "-m"],
        "status" | "incoming" | "branches" | "pull" | "push" | "unstash" | "discard" => &["-r"],
        _ => &[],
    };
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        if x == "--" {
            a.rest.extend(it.cloned());
            break;
        }
        if !x.starts_with('-') {
            a.rest.push(x.clone());
            continue;
        }
        let flag = match x.as_str() {
            "--repo" => "-r",
            "--message" => "-m",
            f => f,
        };
        if !allowed.contains(&flag) {
            return usage(format!("`{cmd}` no acepta {x}"));
        }
        match flag {
            "--all" => a.all = true,
            "--pending" => a.pending = true,
            "--create" => a.create = true,
            "--incoming" => a.incoming = true,
            "--allow-secrets" => a.allow_secrets = true,
            _ => {
                let Some(v) = it.next().cloned() else { return usage(format!("falta el valor de {x}")) };
                match flag {
                    "-r" => a.repo = Some(v),
                    "-m" => a.message = Some(v),
                    "--alias" => a.alias = Some(v),
                    "--filter" => a.filter = Some(v),
                    "--search" => a.search = Some(v),
                    _ => match v.parse() {
                        Ok(n) => a.count = Some(n),
                        Err(_) => return usage("-n espera un número"),
                    },
                }
            }
        }
    }
    let max = match cmd {
        "add" | "forget" | "open" | "switch" => 1,
        "alias" => 2,
        "diff" | "commit" | "discard" => usize::MAX,
        _ => 0,
    };
    if a.rest.len() > max {
        return usage(format!("argumento de más: {}", a.rest[max]));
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

fn patch(d: &Diff) -> String {
    let mut s = d.header.clone();
    for (i, l) in d.lines.iter().enumerate() {
        match l.kind {
            LineKind::Hunk => {}
            LineKind::Context => s.push(' '),
            LineKind::Add => s.push('+'),
            LineKind::Del => s.push('-'),
        }
        s.push_str(d.text(i));
        s.push('\n');
        if l.no_eol {
            s.push_str("\\ No newline at end of file\n");
        }
    }
    if d.truncated {
        s.push_str("# diff recortado a 12 MB\n");
    }
    s
}

fn idle(st: &Status) -> Res<()> {
    match st.pending {
        Some(p) => fail(format!("Hay un {} a medias. Termínalo o abórtalo en la app.", p.command())),
        None => Ok(()),
    }
}

fn run(cmd: &str, a: &Args) -> Res<Value> {
    let mut cfg = Config::load();
    let first = a.rest.first();
    match cmd {
        "repos" => return Ok(list(&cfg, a)),
        "import" => {
            let n = cfg.merge(repos::from_desktop()?);
            return Ok(json!({"added": n, "total": cfg.repos.len()}));
        }
        "add" => {
            let Some(p) = first else { return usage("falta la ruta") };
            let r = RepoInfo::open(Path::new(p))?;
            cfg.merge(vec![Repo::new(&r.root)]);
            if let Some(n) = &a.alias {
                cfg.update_repo(&r.root, |x| x.alias = Some(n.clone()));
            }
            return Ok(json!({"repo": cfg.label(&r.root), "path": r.root}));
        }
        "alias" | "forget" => {
            let Some(w) = first else { return usage("falta el repositorio") };
            let mut p = resolve(&cfg, Some(w))?;
            if cfg.repo(&p).is_none() {
                p = RepoInfo::open(&p)?.root;
            }
            if cfg.repo(&p).is_none() {
                return fail(format!("{} no está en la lista", p.display()));
            }
            if cmd == "forget" {
                cfg.forget(&p);
                return Ok(json!({"removed": p}));
            }
            let n = a.rest.get(1).filter(|n| !n.trim().is_empty()).cloned();
            cfg.update_repo(&p, |r| r.alias = n);
            return Ok(json!({"repo": cfg.label(&p), "path": p}));
        }
        "fetch" if a.all => {
            if a.repo.is_some() {
                return usage("usa -r o --all, no ambos");
            }
            return Ok(fetch_all(&cfg));
        }
        _ => {}
    }

    let want = if cmd == "open" { first } else { a.repo.as_ref() };
    let r = RepoInfo::open(&resolve(&cfg, want.map(String::as_str))?)?;
    let root = &r.root;
    let st = status::load(&r)?;
    let quiet = |_| {};
    match cmd {
        "status" => {}
        "incoming" => {
            let commits: Vec<Value> = history::incoming(root)?
                .commits
                .iter()
                .map(|c| json!({"sha": &*c.sha, "author": &*c.author, "date": &*c.date, "subject": &*c.subject}))
                .collect();
            if commits.is_empty() {
                return Ok(json!({"behind": 0, "commits": [], "files": []}));
            }
            let clash = history::incoming_conflicts(root).ok();
            let files: Vec<Value> = history::incoming_detail(root)?
                .files
                .iter()
                .map(|f| {
                    json!({"path": f.path, "from": f.orig, "state": kind(f.kind), "added": f.added, "deleted": f.deleted,
                           "conflict": clash.as_ref().map(|c| c.contains(&f.path)),
                           "locally_modified": st.files.iter().any(|l| l.path == f.path)})
                })
                .collect();
            return Ok(json!({"behind": st.behind, "commits": commits, "files": files}));
        }
        "diff" if a.incoming => {
            if history::incoming(root)?.commits.is_empty() {
                return Ok(Value::String(String::new()));
            }
            let d = history::incoming_detail(root)?;
            if let Some(n) = a.rest.iter().find(|n| !d.files.iter().any(|f| f.path == **n)) {
                return fail(format!("{n} no cambia en lo que está por traer"));
            }
            let mut out = String::new();
            for f in d.files.iter().filter(|f| a.rest.is_empty() || a.rest.contains(&f.path)) {
                let o = Options::default();
                out.push_str(&patch(&diff::commit(root, d.parent.as_deref(), &d.rev, &f.path, f.orig.as_deref(), o)?));
            }
            return Ok(Value::String(out));
        }
        "diff" => {
            let files = if a.rest.is_empty() { st.files.clone() } else { pick(&st, &r, &a.rest)? };
            let mut out = String::new();
            for f in files.iter().filter(|f| !(f.untracked && f.submodule)) {
                out.push_str(&patch(&diff::worktree(root, f, st.head.is_none(), Options::default())?));
            }
            return Ok(Value::String(out));
        }
        "log" => {
            let p = match (&st.head, &a.search) {
                (None, _) => return Ok(json!([])),
                (_, Some(q)) => history::search(root, "HEAD", q)?,
                _ => history::page(root, "HEAD", 0, Default::default())?,
            };
            let name = |l: &Label| match l {
                Label::Head(n) | Label::Branch(n) | Label::Remote(n) | Label::Tag(n) => n.to_string(),
            };
            return Ok(p
                .commits
                .iter()
                .take(a.count.unwrap_or(20))
                .map(|c| {
                    json!({"sha": &*c.sha, "author": &*c.author, "date": &*c.date, "subject": &*c.subject,
                           "refs": c.refs.iter().map(name).collect::<Vec<_>>()})
                })
                .collect());
        }
        "branches" => {
            let refs = Refs::load(root)?;
            return Ok(refs
                .branches
                .iter()
                .map(|b| {
                    json!({"name": b.name, "remote": b.remote, "upstream": b.upstream,
                           "current": !b.remote && st.branch.as_deref() == Some(&b.name)})
                })
                .collect());
        }
        "commit" => {
            let Some(m) = a.message.as_ref().filter(|m| !m.trim().is_empty()) else { return usage("falta -m MENSAJE") };
            idle(&st)?;
            let files = match (a.all, a.rest.is_empty()) {
                (true, true) => st.files.iter().filter(|f| !(f.untracked && f.submodule)).cloned().collect(),
                (false, false) => pick(&st, &r, &a.rest)?,
                _ => return usage("indica los archivos, o --all"),
            };
            if files.is_empty() {
                return fail("No hay cambios para incluir");
            }
            let target = Target { files: files.clone(), parts: Vec::new() };
            let found = if a.allow_secrets { Vec::new() } else { secrets::scan(root, st.head.is_none(), &target) };
            if !found.is_empty() {
                return Err(Fail::Secrets(found));
            }
            ops::commit(&r, &CommitRequest { files, patches: vec![], message: m.clone(), amend: false })?;
        }
        "switch" => {
            let Some(b) = first else { return usage("falta la rama") };
            if a.create {
                if !ops::valid_branch_name(b) {
                    return fail(format!("«{b}» no es un nombre de rama válido"));
                }
                ops::create_branch(root, b, None)?;
            } else {
                let refs = Refs::load(root)?;
                let remote = !refs.local().any(|l| l.name == *b) && refs.branches.iter().any(|x| x.remote && x.name == *b);
                ops::switch(root, b, remote)?;
            }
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
            let upstream = st.upstream.as_deref().filter(|_| st.published());
            let p = Push { remote: &remote.name, branch, upstream, force: false };
            ops::push(root, &p, &Cancel::default(), quiet)?;
        }
        "stash" => {
            if st.files.is_empty() {
                return fail("No hay cambios que guardar");
            }
            ops::stash_push(root, a.message.as_deref().unwrap_or_default())?;
        }
        "unstash" => ops::stash_pop_last(root)?,
        "discard" => {
            if a.rest.is_empty() {
                return usage("indica los archivos a descartar");
            }
            let files = pick(&st, &r, &a.rest)?;
            if let Some(f) = files.iter().find(|f| f.submodule || f.kind == FileKind::Conflicted) {
                return fail(format!("{} es un submódulo o tiene conflictos: resuélvelo en la app", f.path));
            }
            ops::discard(&r, &files)?;
        }
        "open" => {
            // La app abierta relee la configuración y cambia a este repositorio.
            cfg.opened(root);
            show_app(root)?;
        }
        _ => return usage(format!("comando desconocido: {cmd}")),
    }
    Ok(status_json(&cfg, &r, &status::load(&r)?))
}

fn list(cfg: &Config, a: &Args) -> Value {
    let q = a.filter.as_deref().unwrap_or_default().to_lowercase();
    let hit = |r: &&Repo| {
        let t = format!("{} {}", r.label(), r.path.display()).to_lowercase();
        q.split_whitespace().all(|w| t.contains(w))
    };
    let found: Vec<&Repo> = cfg.repos.iter().filter(hit).collect();
    let out = Mutex::new(vec![Value::Null; found.len()]);
    repos::for_each(&found, 6, |i, r| {
        let s = repos::summary(&r.path);
        if !a.pending || s.pending() {
            out.lock().unwrap()[i] = json!({
                "repo": r.label(), "path": r.path, "branch": s.branch, "ahead": s.ahead, "behind": s.behind,
                "changes": s.changes, "conflicts": s.conflicts, "missing": s.missing,
            });
        }
    });
    out.into_inner().unwrap().into_iter().filter(|v| !v.is_null()).collect()
}

fn fetch_all(cfg: &Config) -> Value {
    let out = Mutex::new((Vec::new(), Vec::new()));
    repos::for_each(&cfg.repos, 6, |_, r| {
        if !r.path.is_dir() {
            return;
        }
        match repos::fetch(&r.path, &Cancel::default()) {
            Some(Err(e)) => out.lock().unwrap().1.push(json!({"repo": r.label(), "error": e.detail})),
            _ => {
                let s = repos::summary(&r.path);
                if s.behind > 0 {
                    out.lock().unwrap().0.push(json!({"repo": r.label(), "behind": s.behind}));
                }
            }
        }
    });
    let (behind, failed) = out.into_inner().unwrap();
    json!({"behind": behind, "failed": failed})
}

fn show_app(root: &Path) -> Res<()> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).unwrap_or_default();
    let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    let mut c = match bundle {
        Some(app) => {
            let mut c = std::process::Command::new("open");
            c.arg(app);
            c
        }
        None => {
            let mut c = std::process::Command::new(exe);
            c.arg(root);
            c
        }
    };
    let null = std::process::Stdio::null;
    match c.stdin(null()).stdout(null()).stderr(null()).spawn() {
        Ok(_) => Ok(()),
        Err(e) => fail(format!("No se pudo abrir la app: {e}")),
    }
}

/// Atiende la línea de comandos. `None` si lo que se pide es abrir la app.
pub fn main(args: &[String]) -> Option<i32> {
    use std::io::Write;
    let cmd = args.first()?.as_str();
    let help = |a: &String| a == "--help" || a == "-h";
    if help(&args[0]) || cmd == "help" || COMMANDS.contains(&cmd) && args[1..].iter().take_while(|a| *a != "--").any(help) {
        let _ = std::io::stdout().write_all(HELP.as_bytes());
        return Some(0);
    }
    if cmd == "--version" {
        println!("ramal {}", env!("CARGO_PKG_VERSION"));
        return Some(0);
    }
    if !COMMANDS.contains(&cmd) {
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
        Err(Fail::Secrets(v)) => {
            let list: Vec<Value> = v.iter().map(|f| json!({"path": f.path, "line": f.line, "kind": f.what})).collect();
            let error = "No se hizo el commit: parece incluir credenciales. Que una persona lo revise.";
            eprintln!("{}", json!({"error": error, "secrets": list}));
            Some(1)
        }
        Err(Fail::Git(e)) => {
            eprintln!("{}", json!({"error": e.to_string(), "detail": e.detail}));
            Some(1)
        }
    }
}
