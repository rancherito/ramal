//! Cuenta de GitHub, a través de GitHub CLI (`gh`).
//!
//! La contraseña se escribe solo en github.com y el token lo guarda `gh` en el
//! llavero del sistema: Ramal nunca ve ninguno de los dos.

use crate::git::cmd::{self, Cancel};
use crate::git::{GitError, Result, refs};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

const HOST: &str = "github.com";

/// Ruta de `gh`, si está instalado.
pub fn exe() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| {
        let name = if cfg!(windows) { "gh.exe" } else { "gh" };
        std::env::split_paths(&cmd::user_path()).map(|d| d.join(name)).find(|p| p.is_file())
    })
    .as_deref()
}

fn gh(args: &[&str]) -> Result<Command> {
    let exe = exe().ok_or_else(|| GitError::new("Falta GitHub CLI (gh)"))?;
    let mut c = Command::new(exe);
    c.args(args).env("PATH", cmd::user_path()).env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1").stdin(Stdio::null());
    Ok(c)
}

fn text(out: Output) -> Result<String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(GitError::new(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
    }
}

fn run(args: &[&str]) -> Result<String> {
    text(gh(args)?.output().map_err(|e| GitError::new(e.to_string()))?)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accounts {
    /// `gh` no está instalado.
    pub no_cli: bool,
    pub active: Option<String>,
    pub others: Vec<String>,
    /// Organizaciones donde la cuenta activa puede publicar.
    pub orgs: Vec<String>,
}

pub fn accounts() -> Accounts {
    if exe().is_none() {
        return Accounts { no_cli: true, ..Default::default() };
    }
    let json = run(&["auth", "status", "--hostname", HOST, "--json", "hosts"]).unwrap_or_default();
    let mut a = parse_accounts(&json);
    if a.active.is_some() {
        a.orgs = run(&["api", "user/orgs", "--jq", ".[].login"])
            .map(|t| t.lines().map(str::to_owned).collect())
            .unwrap_or_default();
    }
    a
}

fn parse_accounts(json: &str) -> Accounts {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let mut a = Accounts::default();
    for x in v["hosts"][HOST].as_array().into_iter().flatten() {
        let Some(login) = x["login"].as_str() else { continue };
        // Una sesión vencida no cuenta: hay que volver a entrar.
        if x["state"].as_str().is_some_and(|s| s != "success") {
            continue;
        }
        if x["active"].as_bool() == Some(true) {
            a.active = Some(login.to_owned());
        } else {
            a.others.push(login.to_owned());
        }
    }
    a
}

/// Código de un solo uso y página donde se escribe.
#[derive(Clone, Debug, PartialEq)]
pub struct LoginCode {
    pub code: String,
    pub url: String,
}

fn parse_code(out: &str) -> Option<LoginCode> {
    let group = |g: &str| g.len() == 4 && g.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let words = || out.split_whitespace();
    let code = words().find(|w| w.split_once('-').is_some_and(|(a, b)| group(a) && group(b)))?;
    // Solo se abre la página oficial, diga lo que diga la salida.
    let url = words().find(|w| w.starts_with("https://github.com/login/"))?;
    Some(LoginCode { code: code.into(), url: url.into() })
}

/// Inicia sesión. `on` recibe el código que el usuario escribe en GitHub.
pub fn login(cancel: &Cancel, on: impl FnOnce(LoginCode)) -> Result<()> {
    let mut c = gh(&["auth", "login", "--hostname", HOST, "--git-protocol", "https", "--web", "--skip-ssh-key"])?;
    // Ramal muestra el código primero; que `gh` no abra el navegador por su cuenta.
    c.env("BROWSER", if cfg!(windows) { "cmd /c rem" } else { "true" }).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| GitError::new(e.to_string()))?;
    let mut err = child.stderr.take().unwrap();
    cancel.adopt(child);
    let mut on = Some(on);
    let (mut out, mut buf) = (String::new(), [0u8; 1024]);
    while let Ok(n) = err.read(&mut buf) {
        if n == 0 {
            break;
        }
        out.push_str(&String::from_utf8_lossy(&buf[..n]));
        if on.is_some() && let Some(code) = parse_code(&out) {
            on.take().unwrap()(code);
        }
    }
    if cancel.finish()? { Ok(()) } else { Err(GitError::new(format!("No se pudo iniciar sesión.\n{}", out.trim()))) }
}

pub fn switch(login: &str) -> Result<()> {
    run(&["auth", "switch", "--hostname", HOST, "--user", login]).map(drop)
}

pub fn logout(login: &str) -> Result<()> {
    run(&["auth", "logout", "--hostname", HOST, "--user", login]).map(drop)
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostedRepo {
    pub name: String,
    pub url: String,
    pub private: bool,
}

/// Hay `gh` y una sesión que sirve para consultar la API.
pub fn signed_in() -> bool {
    exe().is_some() && gh(&["auth", "token", "--hostname", HOST]).is_ok_and(|mut c| {
        // Solo importa si hay token: su valor no se lee.
        c.stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    })
}

/// Consulta GraphQL. Con respuestas parciales `gh` termina en error, pero trae
/// los datos que sí obtuvo.
pub fn graphql(query: &str, limit: Duration, cancel: &Cancel) -> Result<serde_json::Value> {
    let body = serde_json::json!({ "query": query }).to_string();
    let o = cmd::talk(gh(&["api", "graphql", "--hostname", HOST, "--input", "-"])?, &body, limit, cancel)?;
    match serde_json::from_str::<serde_json::Value>(&o.out) {
        Ok(v) if v["data"].is_object() => Ok(v),
        _ => Err(GitError::new(if o.err.is_empty() { o.out } else { o.err })),
    }
}

/// Repositorios que la cuenta activa puede ver, los más recientes primero.
pub fn repos() -> Result<Vec<HostedRepo>> {
    let jq = ".[] | [.full_name, (.private|tostring), .clone_url] | @tsv";
    let out = run(&["api", "--paginate", "user/repos?per_page=100&sort=pushed", "--jq", jq])?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (name, private, url) = (f.next()?, f.next()?, f.next()?);
            Some(HostedRepo { name: name.into(), url: url.into(), private: private == "true" })
        })
        .collect())
}

/// Crea el repositorio en GitHub, lo conecta como `origin` y envía la rama.
pub fn publish(root: &Path, owner: &str, name: &str, private: bool) -> Result<()> {
    // `gh` crea el repositorio antes de conectarlo: si ya hubiera un remoto,
    // fallaría dejando otro vacío en GitHub.
    if let Some(r) = refs::remotes(root).first() {
        let at = refs::web_url(&r.url).unwrap_or_else(|| r.name.clone());
        return Err(GitError::new(format!("Este repositorio ya está conectado a {at}. No se creó nada en GitHub.")));
    }
    let full = format!("{owner}/{name}");
    let vis = if private { "--private" } else { "--public" };
    let mut c = gh(&["repo", "create", &full, vis, "--source", ".", "--remote", "origin", "--push"])?;
    text(c.current_dir(root).output().map_err(|e| GitError::new(e.to_string()))?).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_code_and_only_the_official_page() {
        let out = "! First copy your one-time code: AB12-9XYZ\nOpen this URL to continue in your web browser: https://github.com/login/device\n";
        assert_eq!(parse_code(out), Some(LoginCode { code: "AB12-9XYZ".into(), url: "https://github.com/login/device".into() }));
        assert_eq!(parse_code("one-time code: AB12-9XYZ\n"), None, "aún no llega la página");
        assert_eq!(parse_code("AB12-9XYZ https://github.com.malo.io/login/device"), None);
    }

    #[test]
    fn never_publishes_twice() {
        let t = tempfile::tempdir().unwrap();
        cmd::write(t.path(), &["init", "-q"]).unwrap();
        cmd::write(t.path(), &["remote", "add", "origin", "https://ana:clave@github.com/ana/uno.git"]).unwrap();
        let e = publish(t.path(), "ana", "otro", true).unwrap_err().to_string();
        assert!(e.contains("github.com/ana/uno") && e.contains("No se creó nada"), "{e}");
        assert!(!e.contains("clave"), "nunca muestra la clave de la dirección");
    }

    #[test]
    fn accounts_from_json() {
        let j = r#"{"hosts":{"github.com":[
            {"state":"success","active":true,"login":"ana"},
            {"state":"success","active":false,"login":"trabajo"},
            {"state":"error","active":false,"login":"vencida"}]}}"#;
        let a = parse_accounts(j);
        assert_eq!((a.active.as_deref(), a.others), (Some("ana"), vec!["trabajo".to_owned()]));
        assert_eq!(parse_accounts("").active, None);
    }
}
