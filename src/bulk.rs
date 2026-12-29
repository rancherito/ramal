//! Buscar cambios en muchos repositorios a la vez.
//!
//! Un `git fetch` sin novedades tarda casi un segundo, y todo es ida y vuelta. Por eso
//! primero se le pregunta a GitHub, en una sola consulta para decenas de
//! repositorios, dónde está cada rama; solo se trae lo que cambió. Ante la menor
//! duda (otro servidor, sin acceso, configuración propia) se hace un `fetch`.

use crate::git::cmd::{self, Cancel};
use crate::git::{GitError, Result, ops, refs};
use crate::sync::is_network;
use crate::{github, repos};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// Repositorios por consulta, y consultas a la vez. Medido: GitHub resuelve antes
/// diez consultas pequeñas que una grande, y corta las que pasan de diez segundos.
const BATCH: usize = 15;
const QUERIES: usize = 10;
/// Ramas que se piden de cada uno. Con más, se hace un `fetch`.
const HEADS: usize = 100;
/// Descargas a la vez. Un servidor propio suele aceptar pocas conexiones.
const FROM_GITHUB: usize = 24;
const FROM_OTHERS: usize = 6;
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub enum Found {
    /// Igual que en el remoto: no hizo falta traer nada.
    Same,
    Fetched,
    NoRemote,
    Failed(GitError),
}

/// Detiene todo lo que esté en marcha y lo que falte por empezar.
#[derive(Default)]
pub struct Stop {
    now: AtomicBool,
    running: Mutex<Vec<Cancel>>,
}

impl Stop {
    pub fn cancel(&self) {
        self.now.store(true, Ordering::Release);
        self.running.lock().unwrap().iter().for_each(Cancel::cancel);
    }

    fn token(&self) -> Cancel {
        let c = Cancel::default();
        self.running.lock().unwrap().push(c.clone());
        if self.now.load(Ordering::Acquire) {
            c.cancel();
        }
        c
    }
}

type Heads = BTreeMap<String, String>;

struct Job {
    at: usize,
    remote: String,
    github: bool,
    /// `dueño/nombre` en GitHub y las ramas que ya se conocen, si se puede comparar.
    known: Option<(String, Heads)>,
}

/// Reglas `url.<base>.insteadOf` del usuario: lo que se escribe y por qué se cambia.
fn rewrites() -> Vec<(String, String)> {
    let args = ["config", "--global", "--includes", "--get-regexp", r"^url\..*\.insteadof$"];
    let out = cmd::read_text(&std::env::temp_dir(), &args).unwrap_or_default();
    out.lines()
        .filter_map(|l| {
            let (key, from) = l.split_once(' ')?;
            Some((from.to_owned(), key.strip_prefix("url.")?.strip_suffix(".insteadof")?.to_owned()))
        })
        .collect()
}

/// Dirección que git usará de verdad. Gana la regla más larga, como en git.
fn effective(url: &str, rules: &[(String, String)]) -> String {
    match rules.iter().filter(|r| url.starts_with(&r.0)).max_by_key(|r| r.0.len()) {
        Some((from, to)) => format!("{to}{}", &url[from.len()..]),
        None => url.to_owned(),
    }
}

/// Remoto habitual y, si es de GitHub con la configuración de siempre, su nombre allí.
fn remote(config: &str, rules: &[(String, String)]) -> Option<(String, Option<String>)> {
    let mut all: Vec<(String, Vec<&str>, Vec<&str>)> = Vec::new();
    let mut inside = false;
    // Lo que venga de otro archivo, o cambie direcciones solo aquí, no se ve desde fuera.
    let mut plain = true;
    for l in config.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l.starts_with("[remote \"");
            let low = l.to_ascii_lowercase();
            plain &= !low.starts_with("[include") && !low.starts_with("[url");
            if let Some(name) = l.strip_prefix("[remote \"").and_then(|x| x.strip_suffix("\"]")) {
                all.push((name.to_owned(), Vec::new(), Vec::new()));
            }
        } else if inside && let (Some((k, v)), Some(r)) = (l.split_once('='), all.last_mut()) {
            match k.trim() {
                "url" => r.1.push(v.trim()),
                "fetch" => r.2.push(v.trim()),
                _ => {}
            }
        }
    }
    let i = all.iter().position(|r| r.0 == "origin").unwrap_or(0);
    let (name, urls, specs) = all.into_iter().nth(i)?;
    let usual = format!("+refs/heads/*:refs/remotes/{name}/*");
    let web = urls.first().and_then(|u| refs::web_url(&effective(u, rules))).filter(|_| plain && specs == [usual.as_str()]);
    let slug = web.and_then(|w| Some(w.strip_prefix("https://github.com/")?.to_owned()));
    let safe = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let slug = slug.filter(|s| s.split('/').count() == 2 && s.split('/').all(|p| !p.is_empty() && p.chars().all(safe)));
    Some((name, slug))
}

/// Ramas del remoto según la última vez que se trajeron.
fn local_heads(root: &Path, remote: &str) -> Option<Heads> {
    let prefix = format!("refs/remotes/{remote}/");
    let out = cmd::read_text(root, &["for-each-ref", "--format=%(objectname) %(refname) %(symref)", &prefix]).ok()?;
    let mut v = Heads::new();
    for l in out.lines() {
        let mut w = l.split(' ');
        let (oid, name, link) = (w.next()?, w.next()?, w.next().unwrap_or(""));
        // `origin/HEAD` solo apunta a otra rama.
        if link.is_empty() {
            v.insert(name.strip_prefix(&prefix)?.to_owned(), oid.to_owned());
        }
    }
    Some(v)
}

fn query(slugs: &[&str]) -> String {
    let mut q = String::from("query {");
    for (i, s) in slugs.iter().enumerate() {
        let (owner, name) = s.split_once('/').unwrap_or((s, ""));
        let _ = write!(q, " r{i}: repository(owner: \"{owner}\", name: \"{name}\") {{ ...h }}");
    }
    let _ = write!(
        q,
        " }} fragment h on Repository {{ refs(refPrefix: \"refs/heads/\", first: {HEADS}) {{ totalCount nodes {{ name target {{ oid }} }} }} }}"
    );
    q
}

/// Ramas de cada uno; falta el que no existe, no se puede ver o tiene demasiadas.
fn answer(slugs: &[&str], v: &serde_json::Value) -> HashMap<String, Heads> {
    let mut all = HashMap::new();
    for (i, s) in slugs.iter().enumerate() {
        let r = &v["data"][format!("r{i}")]["refs"];
        let Some(nodes) = r["nodes"].as_array().filter(|n| r["totalCount"].as_u64() == Some(n.len() as u64)) else {
            continue;
        };
        let heads: Option<Heads> = nodes
            .iter()
            .map(|n| Some((n["name"].as_str()?.to_owned(), n["target"]["oid"].as_str()?.to_owned())))
            .collect();
        all.extend(heads.map(|h| ((*s).to_owned(), h)));
    }
    all
}

/// Se comprobó ahora aunque no se trajera nada: es la fecha que se muestra.
fn mark(root: &Path) {
    let file = repos::git_dir(root).map(|d| d.join("FETCH_HEAD"));
    // Vacío significa que el último intento falló.
    let file = file.filter(|f| f.metadata().is_ok_and(|m| m.len() > 0));
    if let Some(f) = file.and_then(|f| std::fs::File::options().append(true).open(f).ok()) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Busca cambios en todos. `on` se llama una vez por cada uno, desde varios hilos.
pub fn fetch(paths: &[PathBuf], stop: &Stop, on: impl Fn(usize, Found) + Sync) {
    let ask = github::signed_in();
    let rules = rewrites();
    let jobs = Mutex::new(Vec::new());
    repos::for_each(paths, 8, |at, p| {
        let dir = repos::git_dir(p).unwrap_or_default();
        let config = std::fs::read_to_string(dir.join("config")).unwrap_or_default();
        let Some((name, slug)) = remote(&config, &rules) else { return on(at, Found::NoRemote) };
        let github = slug.is_some();
        // Sin una consulta anterior que haya salido bien, no hay fecha que actualizar.
        let slug = slug.filter(|_| ask && repos::fetched_at(&dir).is_some());
        let known = slug.and_then(|s| Some((s, local_heads(p, &name)?)));
        jobs.lock().unwrap().push(Job { at, remote: name, github, known });
    });
    let jobs = jobs.into_inner().unwrap();

    let mut slugs: Vec<&str> = jobs.iter().filter_map(|j| Some(j.known.as_ref()?.0.as_str())).collect();
    slugs.sort_unstable();
    slugs.dedup();
    let batches: Vec<&[&str]> = slugs.chunks(BATCH).collect();
    let seen = Mutex::new((HashMap::new(), None));
    repos::for_each(&batches, QUERIES, |_, b| {
        // Si una consulta falla, sus repositorios se traen como siempre.
        match github::graphql(&query(b), PATIENCE, &stop.token()) {
            Ok(v) => seen.lock().unwrap().0.extend(answer(b, &v)),
            Err(e) => seen.lock().unwrap().1 = Some(e),
        }
    });
    let (heads, trouble) = seen.into_inner().unwrap();
    // Sin conexión, insistir con cada uno solo alarga la espera.
    let offline = trouble.filter(|e| heads.is_empty() && is_network(&e.detail));

    let mut rest: [Vec<&Job>; 2] = Default::default();
    for j in &jobs {
        match (&j.known, &offline) {
            (Some((s, mine)), _) if heads.get(s) == Some(mine) => {
                mark(&paths[j.at]);
                on(j.at, Found::Same);
            }
            (_, Some(e)) if j.github => on(j.at, Found::Failed(e.clone())),
            _ => rest[usize::from(!j.github)].push(j),
        }
    }
    for (list, threads) in rest.iter().zip([FROM_GITHUB, FROM_OTHERS]) {
        repos::for_each(list, threads, |_, j| {
            let r = ops::fetch_quiet(&paths[j.at], &j.remote, &stop.token());
            on(j.at, r.map_or_else(Found::Failed, |()| Found::Fetched));
        });
    }
}

/// Lo mismo, cuando importa qué falló y no qué cambió.
pub fn result(f: Found) -> Option<Result<()>> {
    match f {
        Found::Same | Found::Fetched => Some(Ok(())),
        Found::NoRemote => None,
        Found::Failed(e) => Some(Err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "fetch = +refs/heads/*:refs/remotes/origin/*";

    #[test]
    fn only_ordinary_github_remotes_are_compared() {
        let r = |url: &str, spec: &str| remote(&format!("[remote \"origin\"]\n\turl = {url}\n\t{spec}\n"), &[]);
        let some = |s: Option<&str>| Some(("origin".to_owned(), s.map(str::to_owned)));
        assert_eq!(r("https://github.com/a/b.git", SPEC), some(Some("a/b")));
        assert_eq!(r("git@github.com:a/b.c.git", SPEC), some(Some("a/b.c")));
        assert_eq!(r("https://gitlab.com/a/b.git", SPEC), some(None));
        assert_eq!(r("git@trabajo:a/b.git", SPEC), some(None), "alias de SSH: no se sabe a dónde va");
        assert_eq!(r("https://github.com/a/b", "fetch = +refs/heads/main:refs/remotes/origin/main"), some(None));
        assert_eq!(r("https://github.com/a/b", ""), some(None));
        assert_eq!(r("https://github.com/a/\"b", SPEC), some(None), "nada que altere la consulta");
        assert_eq!(remote("[core]\n\turl = x\n", &[]), None);
        let two = "[remote \"otro\"]\n\turl = https://github.com/x/y\n[branch \"m\"]\n\tremote = origin\n[remote \"origin\"]\n\turl = https://github.com/a/b\n";
        assert_eq!(remote(&format!("{two}\t{SPEC}\n"), &[]), some(Some("a/b")));
        assert_eq!(remote(&format!("{two}\t{SPEC}\n[include]\n\tpath = x\n"), &[]), some(None));
    }

    #[test]
    fn rewritten_addresses_go_where_git_goes() {
        let rule = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let c = format!("[remote \"origin\"]\n\turl = git@github.com:a/b.git\n\t{SPEC}\n");
        let slug = |rules: &[(String, String)]| remote(&c, rules).unwrap().1;
        assert_eq!(slug(&[rule("git@github.com:", "https://github.com/")]).as_deref(), Some("a/b"));
        assert_eq!(slug(&[rule("git@github.com:", "https://espejo.example/")]), None);
        let both = [rule("git@", "https://github.com/x"), rule("git@github.com:", "https://espejo.example/")];
        assert_eq!(slug(&both), None, "gana la más larga");
    }

    #[test]
    fn an_unclear_answer_is_left_out() {
        let slugs = ["a/ok", "a/oculto", "a/enorme", "a/vacio"];
        let v = serde_json::json!({"data": {
            "r0": {"refs": {"totalCount": 1, "nodes": [{"name": "main", "target": {"oid": "1f"}}]}},
            "r1": null,
            "r2": {"refs": {"totalCount": 140, "nodes": [{"name": "main", "target": {"oid": "2f"}}]}},
            "r3": {"refs": {"totalCount": 0, "nodes": []}},
        }, "errors": [{"type": "NOT_FOUND"}]});
        let all = answer(&slugs, &v);
        assert_eq!(all["a/ok"], Heads::from([("main".into(), "1f".into())]));
        assert!(all["a/vacio"].is_empty() && all.len() == 2);
        assert!(query(&slugs).contains("r1: repository(owner: \"a\", name: \"oculto\")"));
    }

    #[test]
    fn stopping_reaches_what_has_not_started() {
        let s = Stop::default();
        s.cancel();
        assert!(s.token().finish().is_err());
    }
}
