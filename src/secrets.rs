//! Aviso de credenciales antes de un commit. Mira solo lo que se agrega, y
//! nunca guarda ni muestra el valor encontrado: solo dónde está.
//!
//! Prefiere callar ante la duda: un aviso que se equivoca seguido se ignora.

use crate::git::diff::{self, Diff, LineKind, Options};
use crate::git::status::{FileChange, FileKind};
use crate::repos;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub path: String,
    /// 0 si el aviso es por el archivo entero.
    pub line: u32,
    pub what: &'static str,
}

/// Lo que va a entrar al commit.
#[derive(Default)]
pub struct Target {
    pub files: Vec<FileChange>,
    /// Archivos que entran en parte: su diff y qué líneas se eligieron.
    pub parts: Vec<(String, Arc<Diff>, Vec<bool>)>,
}

const MAX_FILE: u64 = 2 << 20;
const MAX_LINE: usize = 4000;
const PER_FILE: usize = 5;

/// Prefijos que solo usan los emisores de claves, y cuántos caracteres siguen.
const PREFIXES: [(&str, usize, &str); 20] = [
    ("ghp_", 30, "token de GitHub"),
    ("gho_", 30, "token de GitHub"),
    ("ghu_", 30, "token de GitHub"),
    ("ghs_", 30, "token de GitHub"),
    ("ghr_", 30, "token de GitHub"),
    ("github_pat_", 30, "token de GitHub"),
    ("glpat-", 18, "token de GitLab"),
    ("AKIA", 16, "clave de AWS"),
    ("ASIA", 16, "clave de AWS"),
    ("AIza", 33, "clave de Google"),
    ("sk-ant-", 20, "clave de API"),
    ("sk-proj-", 20, "clave de API"),
    ("sk-", 32, "clave de API"),
    ("xoxb-", 20, "token de Slack"),
    ("xoxp-", 20, "token de Slack"),
    ("sk_live_", 20, "clave de Stripe"),
    ("rk_live_", 20, "clave de Stripe"),
    ("npm_", 34, "token de npm"),
    ("SG.", 40, "clave de SendGrid"),
    ("APP_USR-", 30, "clave de Mercado Pago"),
];

fn is_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn issued_key(s: &str) -> Option<&'static str> {
    for (prefix, min, what) in PREFIXES {
        for (at, _) in s.match_indices(prefix) {
            let inside = s[..at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let rest = &s[at + prefix.len()..];
            let len = rest.chars().take_while(|c| is_token(*c)).count();
            // Las de AWS son siempre mayúsculas y cifras: evita palabras corrientes.
            let upper = what != "clave de AWS"
                || rest.chars().take(min).all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            if !inside && len >= min && upper {
                return Some(what);
            }
        }
    }
    None
}

fn jwt(s: &str) -> bool {
    s.match_indices("eyJ").any(|(at, _)| {
        let t: String = s[at..].chars().take_while(|c| is_token(*c)).collect();
        let parts: Vec<&str> = t.split('.').collect();
        parts.len() == 3 && parts[1].starts_with("eyJ") && parts.iter().all(|p| p.len() >= 16)
    })
}

/// `usuario:clave@servidor` dentro de una dirección.
fn url_with_password(s: &str) -> bool {
    s.match_indices("://").any(|(at, _)| {
        let end = |c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`' | '?' | ')');
        let host = s[at + 3..].split(end).next().unwrap_or("");
        let Some((user, _)) = host.rsplit_once('@') else { return false };
        let Some((_, pass)) = user.split_once(':') else { return false };
        let common = ["pass", "password", "secret", "clave", "contraseña", "pwd"];
        pass.len() >= 3 && !placeholder(pass) && !common.contains(&pass.to_lowercase().as_str())
    })
}

/// Texto de relleno o una variable, no un valor real.
fn placeholder(v: &str) -> bool {
    let l = v.to_lowercase();
    ["${", "{{", "<", "%s", "***", "$(", "xxx", "...", "example", "ejemplo", "changeme", "placeholder", "dummy"]
        .iter()
        .any(|p| l.contains(p))
        || v.starts_with('$')
        // `format!("…:{clave}@…")` y similares.
        || (v.starts_with('{') && v.ends_with('}'))
        || ["your", "tu_", "tu-", "mi_", "env."].iter().any(|p| l.starts_with(p))
}

fn looks_secret(v: &str) -> bool {
    let strong = v.chars().any(|c| c.is_ascii_digit() || "!@#$%^&*+=?".contains(c));
    (6..=200).contains(&v.chars().count())
        && strong
        && !v.contains(char::is_whitespace)
        && !placeholder(v)
        // Rutas y direcciones: `token: '/api/v1/token'`.
        && !v.starts_with(['/', '.'])
        && !v.contains("://")
}

fn secret_name(name: &str) -> bool {
    let n: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let words = [
        "password", "passwd", "pwd", "pass", "secret", "token", "apikey", "accesskey", "privatekey", "secretkey",
        "clave", "contraseña", "contrasena",
    ];
    words.iter().any(|w| n.ends_with(w)) && !["compass", "bypass"].iter().any(|w| n.ends_with(w))
}

fn quoted(s: &str) -> Option<&str> {
    let q = s.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    s[1..].split(q).next()
}

/// `password: '…'`, `DB_PASS=…`, `secret ?? '…'`.
fn assignment(s: &str, bare: bool) -> bool {
    for (at, sep) in s.match_indices([':', '=']) {
        let (before, after) = (&s[..at], &s[at + 1..]);
        // Comparaciones, flechas y `::` no asignan.
        if before.ends_with(['=', '!', '<', '>', ':']) || after.starts_with(['=', '>', ':', '~']) {
            continue;
        }
        let name = before.trim_end().trim_end_matches(['"', '\'', '`', ']', '?']);
        let from = name.char_indices().rev().take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-')).last();
        let Some((from, _)) = from else { continue };
        if !secret_name(&name[from..]) {
            continue;
        }
        let value = after.trim_start();
        let literal = quoted(value).or_else(|| {
            // Valor por defecto de una variable: `process.env.X || '…'`.
            let expr = value.split([',', ';']).next()?;
            let at = expr.find("||").or_else(|| expr.find("??"))?;
            quoted(expr[at + 2..].trim_start())
        });
        let plain = || (bare && sep == "=" || bare).then(|| value.split_whitespace().next()).flatten();
        if literal.or_else(plain).is_some_and(looks_secret) {
            return true;
        }
    }
    false
}

/// Qué clase de credencial parece haber en la línea. `bare` admite valores sin
/// comillas, como en `.env` o YAML.
pub fn check_line(line: &str, bare: bool) -> Option<&'static str> {
    let s = match line.char_indices().nth(MAX_LINE) {
        Some((n, _)) => &line[..n],
        None => line,
    };
    if s.contains("-----BEGIN ") && s.contains("PRIVATE KEY") && s.trim_start_matches(['"', '\'', '`', ' ']).starts_with('-') {
        return Some("clave privada");
    }
    if let Some(k) = issued_key(s) {
        return Some(k);
    }
    if jwt(s) {
        return Some("token de sesión (JWT)");
    }
    if url_with_password(s) {
        return Some("contraseña en una dirección");
    }
    let lower = s.to_ascii_lowercase();
    let by = lower.find("identified by ").and_then(|p| quoted(s[p + 14..].trim_start()));
    if by.is_some_and(looks_secret) || assignment(s, bare) {
        return Some("contraseña o clave");
    }
    None
}

fn base_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase()
}

/// Archivos que existen para guardar claves.
fn key_file(path: &str) -> bool {
    let n = base_name(path);
    let sample = ["example", "sample", "template", "ejemplo"].iter().any(|s| n.contains(s));
    let env = n == ".env" || n.starts_with(".env.");
    let ext = n.rsplit_once('.').is_some_and(|x| ["p12", "pfx", "jks", "keystore", "ppk"].contains(&x.1));
    !sample && (env || ext || ["id_rsa", "id_ed25519", "id_ecdsa", ".pgpass", "credentials.json"].contains(&n.as_str()))
}

/// Su contenido no debe salir del equipo, cambie lo que cambie.
pub fn never_share(path: &str) -> bool {
    key_file(path)
}

/// Escrito por una herramienta: leerlo no dice nada del cambio.
pub fn generated(path: &str) -> bool {
    let n = base_name(path);
    let vendored = path.split('/').any(|d| d == "node_modules" || d == "vendor");
    vendored || n.ends_with(".lock") || n.ends_with(".min.js") || n.ends_with(".map") || n == "package-lock.json" || n == "pnpm-lock.yaml"
}

fn bare(path: &str) -> bool {
    let n = base_name(path);
    n.starts_with(".env") || [".ini", ".properties", ".yml", ".yaml", ".conf", ".cnf"].iter().any(|e| n.ends_with(e))
}

fn check_lines<'a>(path: &str, lines: impl Iterator<Item = (u32, &'a str)>, out: &mut Vec<Finding>) {
    let bare = bare(path);
    let hits = lines.filter_map(|(n, l)| check_line(l, bare).map(|what| (n, what)));
    out.extend(hits.take(PER_FILE).map(|(line, what)| Finding { path: path.to_owned(), line, what }));
}

fn added(d: &Diff, on: impl Fn(usize) -> bool) -> impl Iterator<Item = (u32, &str)> {
    (0..d.lines.len()).filter(move |&i| d.lines[i].kind == LineKind::Add && on(i)).map(|i| (d.lines[i].new, d.text(i)))
}

/// Revisa lo que agrega un parche, que puede abarcar varios archivos.
pub fn scan_patch(patch: &str) -> Vec<Finding> {
    let (mut path, mut line, mut v) = (String::new(), 0u32, Vec::new());
    for l in patch.lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            path = p.trim_matches('"').trim_start_matches("b/").to_owned();
        } else if l.starts_with("@@") {
            let start = l.split(' ').find_map(|p| p.strip_prefix('+')).and_then(|p| p.split(',').next());
            line = start.and_then(|n| n.parse().ok()).unwrap_or(1);
        } else if let Some(t) = l.strip_prefix('+') {
            if let Some(what) = check_line(t, bare(&path)) {
                v.push(Finding { path: path.clone(), line, what });
            }
            line += 1;
        } else if l.starts_with(' ') {
            line += 1;
        }
    }
    v
}

pub fn scan(root: &Path, unborn: bool, t: &Target) -> Vec<Finding> {
    let all = Mutex::new(Vec::new());
    repos::for_each(&t.files, 6, |_, f| {
        if f.submodule || f.kind == FileKind::Deleted {
            return;
        }
        let mut out = Vec::new();
        if f.kind == FileKind::New && key_file(&f.path) {
            out.push(Finding { path: f.path.clone(), line: 0, what: "archivo que suele guardar claves" });
        } else if !generated(&f.path) {
            let path = root.join(&f.path);
            if f.untracked || unborn {
                // Leerlo del disco evita lanzar un git por cada archivo nuevo.
                let small = path.metadata().is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
                let data = if small { std::fs::read(&path).unwrap_or_default() } else { Vec::new() };
                if !data[..data.len().min(8000)].contains(&0) {
                    let text = String::from_utf8_lossy(&data);
                    check_lines(&f.path, (1..).zip(text.lines()), &mut out);
                }
            } else if let Ok(d) = diff::worktree(root, f, false, Options::default()) {
                check_lines(&f.path, added(&d, |_| true), &mut out);
            }
        }
        all.lock().unwrap().extend(out);
    });
    let mut v = all.into_inner().unwrap();
    for (path, d, lines) in &t.parts {
        check_lines(path, added(d, |i| lines.get(i).copied().unwrap_or(false)), &mut v);
    }
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    // Los valores se arman por partes para que ninguna herramienta los tome por reales.
    #[test]
    fn finds_credentials() {
        let pw = format!("Clav3{}", "Segura");
        let long = "a1B2".repeat(12);
        for (line, bare) in [
            (format!("const c = await mysql.createConnection({{ host: 'x', user: 'root', password: '{pw}' }});"), false),
            (format!("  \"dbPassword\": \"{pw}\","), false),
            (format!("DB_PASS={pw}"), true),
            (format!("jwt_secret: {pw}"), true),
            (format!("const s = {{ secret: process.env.S || '{pw}' }};"), false),
            (format!("contraseña = \"{pw}\""), false),
            (format!("CREATE USER a IDENTIFIED BY '{pw}'"), false),
            (format!("postgres://admin:{pw}@10.0.0.1:5432/db"), false),
            (format!("git clone https://x:{pw}@h.com/a.git"), false),
            (format!("t = '{}{long}'", "ghp_"), false),
            (format!("{}{}", "AKIA", "ABCDEFGH12345678"), false),
            (format!("Bearer {}{long}.{}{long}.{long}", "eyJ", "eyJ"), false),
            (format!("{}RSA PRIVATE KEY-----", "-----BEGIN "), false),
        ] {
            assert!(check_line(&line, bare).is_some(), "{line}");
        }
    }

    #[test]
    fn stays_quiet_with_ordinary_code() {
        for (line, bare) in [
            ("password: process.env.DB_PASS,", false),
            ("<input type=\"password\" placeholder=\"Contraseña\">", false),
            ("password: 'Contraseña'", false),
            ("password: string;", false),
            ("token: '/api/v1/token'", false),
            ("if (password === 'abc123') return;", false),
            ("DB_PASS=${DB_PASS_2}", true),
            ("DB_PASS=changeme123", true),
            ("DB_PASS=", true),
            ("compass: 'norte12'", false),
            ("const url = 'https://example.com/a:b@c';", false),
            ("postgres://user:password@localhost/db", false),
            ("mongodb://${USER}:${PASS}@host", false),
            ("format!(\"postgres://admin:{pw}@10.0.0.1/db\")", false),
            ("import { sk } from './sk-components-library-v2';", false),
            ("AKIAlgo normal en una frase larga", false),
            ("token = getToken(user1);", false),
            ("passwordInput: 'campo-1'", false),
            ("ñ: 'é1'", false),
            ("", true),
        ] {
            assert_eq!(check_line(line, bare), None, "{line}");
        }
        // Nunca corta un carácter por la mitad.
        for l in ["contraseña='ñ", "clave:`é", "://ñ:é@", "password=\"", "=:=:", "eyJñ"] {
            check_line(l, true);
            check_line(&l.repeat(2000), false);
        }
    }

    #[test]
    fn key_files() {
        for (p, want) in [("a/.env", true), (".env.production", true), (".env.example", false), ("id_rsa", true), ("x.jks", true), ("env.ts", false)] {
            assert_eq!(key_file(p), want, "{p}");
        }
    }
}
