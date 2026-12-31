//! Ejecución de procesos `git`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct GitError {
    /// Salida original de git, sin traducir.
    pub detail: String,
    pub cancelled: bool,
}

pub type Result<T> = std::result::Result<T, GitError>;

impl GitError {
    pub fn new(detail: impl Into<String>) -> Self {
        Self { detail: detail.into(), cancelled: false }
    }

    /// Explicación corta para los fallos más comunes.
    pub fn friendly(&self) -> Option<&'static str> {
        let d = self.detail.to_lowercase();
        let has = |s: &str| d.contains(s);
        Some(if has("would be overwritten by") {
            "Tienes cambios locales que esta acción sobrescribiría. Haz commit o guárdalos en un borrador."
        } else if has("non-fast-forward") || has("fetch first") || has("[rejected]") || has("stale info") {
            "El remoto tiene commits que no tienes. Trae los cambios antes de enviar."
        } else if has("authentication failed") || has("could not read username") || has("permission denied (publickey") {
            "El remoto rechazó tus credenciales. Revisa tu llave SSH o tu sesión de GitHub."
        } else if has("does not appear to be a git repository") || has("could not read from remote repository") {
            "No se pudo leer el remoto. Revisa su dirección y que tengas acceso."
        } else if has("repository not found") {
            "No existe ese repositorio o tu cuenta no tiene acceso."
        } else if has("could not resolve host") || has("connection timed out") || has("network is unreachable") {
            "No hay conexión con el servidor."
        } else if has("please tell me who you are") || has("empty ident name") {
            "Falta tu nombre y correo de Git. Configúralos en Ajustes."
        } else if has("automatic merge failed") || has("fix conflicts") || has("merge conflict in") {
            "Hay conflictos. Resuélvelos en la pestaña Cambios."
        } else if has("index.lock") {
            "Otro proceso de Git está usando este repositorio. Espera a que termine."
        } else if has("nothing to commit") || has("no changes added") {
            "No hay nada para incluir en el commit."
        } else {
            return None;
        })
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.friendly().unwrap_or(&self.detail))
    }
}

impl std::error::Error for GitError {}

/// Ruta real de git. En macOS `/usr/bin/git` es un lanzador que duplica el
/// tiempo de arranque de cada llamada, así que se busca el binario de verdad.
pub fn git_exe() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        if cfg!(target_os = "macos") {
            for p in [
                "/opt/homebrew/bin/git",
                "/usr/local/bin/git",
                "/Library/Developer/CommandLineTools/usr/bin/git",
                "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
            ] {
                if Path::new(p).exists() {
                    return p.into();
                }
            }
        }
        "git".into()
    })
}

static USER_PATH: OnceLock<String> = OnceLock::new();

/// Una app abierta desde el Finder no hereda el PATH de la terminal, y los
/// hooks (node, bun…) y `gh` lo necesitan. Se lee una vez, en segundo plano.
pub fn load_user_path() {
    let own = std::env::var("PATH").unwrap_or_default();
    if cfg!(windows) || std::env::var_os("TERM").is_some() {
        let _ = USER_PATH.set(own);
        return;
    }
    std::thread::spawn(move || {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = Command::new(shell)
            .args(["-ilc", "printf '@@RAMAL@@%s@@RAMAL@@' \"$PATH\""])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let found = out.ok().and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.split("@@RAMAL@@").nth(1).filter(|p| !p.is_empty()).map(str::to_owned)
        });
        let _ = USER_PATH.set(found.unwrap_or(own));
    });
}

/// En la línea de comandos el PATH ya es el del usuario.
pub fn use_own_path() {
    let _ = USER_PATH.set(std::env::var("PATH").unwrap_or_default());
}

pub fn user_path() -> String {
    let start = Instant::now();
    loop {
        if let Some(p) = USER_PATH.get() {
            return p.clone();
        }
        if start.elapsed() > Duration::from_secs(3) {
            let own = std::env::var("PATH").unwrap_or_default();
            return format!("/opt/homebrew/bin:/usr/local/bin:{own}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn base(repo: &Path) -> Command {
    let mut c = Command::new(git_exe());
    c.current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" })
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

/// Rutas con `*` o `[` son nombres de archivo, nunca patrones. Solo donde se
/// pasan rutas: `stash -u` y otros usan patrones por dentro y se romperían.
fn literal_paths(c: &mut Command, args: &[&str]) {
    if args.iter().any(|a| *a == "--" || a.starts_with("--pathspec-from-file")) {
        c.env("GIT_LITERAL_PATHSPECS", "1");
    }
}

/// Lectura: no toma bloqueos opcionales, así nunca estorba a otro git.
fn reader(repo: &Path, args: &[&str]) -> Command {
    let mut c = base(repo);
    literal_paths(&mut c, args);
    c.env("GIT_OPTIONAL_LOCKS", "0").args(args);
    c
}

/// Escritura: con el PATH del usuario, porque puede disparar hooks.
fn writer(repo: &Path) -> Command {
    let mut c = base(repo);
    c.env("PATH", user_path());
    c
}

fn spawn_err(e: std::io::Error) -> GitError {
    GitError::new(format!("No se pudo ejecutar git: {e}"))
}

fn failure(out: &std::process::Output) -> GitError {
    let err = String::from_utf8_lossy(&out.stderr);
    let std = String::from_utf8_lossy(&out.stdout);
    let mut text = err.trim().to_owned();
    // `merge` y `commit` explican el fallo por stdout.
    if !std.trim().is_empty() && std.len() < 20_000 {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(std.trim());
    }
    if text.is_empty() {
        text = format!("git terminó con error ({})", out.status);
    }
    GitError::new(text)
}

pub fn read(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = reader(repo, args).output().map_err(spawn_err)?;
    if out.status.success() { Ok(out.stdout) } else { Err(failure(&out)) }
}

pub fn read_text(repo: &Path, args: &[&str]) -> Result<String> {
    read(repo, args).map(|b| String::from_utf8_lossy(&b).trim_end().to_owned())
}

/// Lee como máximo `max` bytes; si hay más, corta el proceso.
/// Acepta el código 1, que `diff --no-index` usa para "hay diferencias".
pub fn read_capped(repo: &Path, args: &[&str], max: usize) -> Result<(Vec<u8>, bool)> {
    let mut child = reader(repo, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(spawn_err)?;
    let mut err_pipe = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = err_pipe.read_to_end(&mut v);
        v
    });
    let mut buf = Vec::with_capacity(16 * 1024);
    let read = child.stdout.take().unwrap().take(max as u64 + 1).read_to_end(&mut buf);
    let truncated = buf.len() > max;
    if truncated {
        let _ = child.kill();
        buf.truncate(max);
    }
    let status = child.wait().map_err(spawn_err)?;
    let stderr = err_thread.join().unwrap_or_default();
    read.map_err(spawn_err)?;
    // El código 1 también lo usan algunos errores; un aviso no lo es.
    let errors = String::from_utf8_lossy(&stderr).lines().any(|l| l.starts_with("error:") || l.starts_with("fatal:"));
    if truncated || status.success() || status.code() == Some(1) && !errors {
        return Ok((buf, truncated));
    }
    Err(failure(&std::process::Output { status, stdout: Vec::new(), stderr }))
}

/// Recorre la salida separada por NUL sin guardarla entera.
/// `f` devuelve `false` para cortar.
pub fn read_records(repo: &Path, args: &[&str], mut f: impl FnMut(&[u8]) -> bool) -> Result<()> {
    use std::io::BufRead;
    let mut child = reader(repo, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(spawn_err)?;
    let mut rd = std::io::BufReader::with_capacity(64 * 1024, child.stdout.take().unwrap());
    let mut rec = Vec::with_capacity(512);
    let mut stopped = false;
    loop {
        rec.clear();
        if rd.read_until(0, &mut rec).map_err(spawn_err)? == 0 {
            break;
        }
        if rec.last() == Some(&0) {
            rec.pop();
        }
        if !f(&rec) {
            stopped = true;
            let _ = child.kill();
            break;
        }
    }
    let status = child.wait().map_err(spawn_err)?;
    if stopped || status.success() {
        Ok(())
    } else {
        Err(GitError::new(format!("git terminó con error ({status})")))
    }
}

pub fn write(repo: &Path, args: &[&str]) -> Result<String> {
    write_input(repo, args, &[])
}

pub fn write_input(repo: &Path, args: &[&str], input: &[u8]) -> Result<String> {
    let mut c = writer(repo);
    literal_paths(&mut c, args);
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if !input.is_empty() {
        c.stdin(Stdio::piped());
    }
    let mut child = c.spawn().map_err(spawn_err)?;
    // En un hilo aparte: git puede llenar stdout antes de leer toda la entrada.
    let feeder = child.stdin.take().map(|mut stdin| {
        let data = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        })
    });
    let out = child.wait_with_output().map_err(spawn_err)?;
    if let Some(t) = feeder {
        let _ = t.join();
    }
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(failure(&out))
    }
}

/// Como `write_input`, pero se puede cancelar.
pub fn write_stoppable(repo: &Path, args: &[&str], input: &str, cancel: &Cancel) -> Result<()> {
    let mut c = writer(repo);
    literal_paths(&mut c, args);
    c.args(args);
    let o = talk(c, input, Duration::MAX, cancel)?;
    if o.ok { Ok(()) } else { Err(GitError::new(if o.err.is_empty() { "git terminó con error".into() } else { o.err })) }
}

/// Pide terminar en vez de matar: así git borra sus archivos `.lock` y el
/// repositorio no queda bloqueado.
fn stop(c: &mut Child) {
    #[cfg(unix)]
    // SAFETY: es un hijo nuestro que aún no se ha recogido, así que su número sigue siendo suyo.
    unsafe {
        libc::kill(c.id() as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = c.kill();
}

/// Permite cancelar desde la interfaz una operación que tarda.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<CancelState>>, Arc<AtomicBool>);

#[derive(Default)]
struct CancelState {
    child: Option<Child>,
    cancelled: bool,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut s = self.0.lock().unwrap();
        if !self.open() {
            return;
        }
        s.cancelled = true;
        if let Some(c) = &mut s.child {
            stop(c);
        }
    }

    /// Todavía se puede cancelar.
    pub fn open(&self) -> bool {
        !self.1.load(Ordering::Acquire)
    }

    /// Llega la parte que no se puede dejar a medias: desde aquí, `cancel` no hace
    /// nada. Falla si ya se había cancelado.
    pub fn seal(&self) -> Result<()> {
        let s = self.0.lock().unwrap();
        if s.cancelled {
            return Err(stopped());
        }
        self.1.store(true, Ordering::Release);
        Ok(())
    }

    /// Queda a cargo del proceso, para poder detenerlo.
    pub fn adopt(&self, mut child: Child) {
        let mut s = self.0.lock().unwrap();
        if s.cancelled {
            stop(&mut child);
        }
        s.child = Some(child);
    }

    /// Espera al proceso adoptado. Devuelve si terminó bien.
    pub fn finish(&self) -> Result<bool> {
        let mut s = self.0.lock().unwrap();
        let ok = match s.child.take() {
            Some(mut c) => c.wait().map_err(spawn_err)?.success(),
            None => false,
        };
        if s.cancelled { Err(stopped()) } else { Ok(ok) }
    }
}

fn stopped() -> GitError {
    GitError { detail: "Cancelado".into(), cancelled: true }
}

/// Respuesta de un programa que no es git.
pub struct Output {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Ejecuta un programa, con `input` por la entrada, hasta que termine, se
/// cancele o pase `limit`.
pub fn talk(mut c: Command, input: &str, limit: Duration, cancel: &Cancel) -> Result<Output> {
    let broken = |e: std::io::Error| GitError::new(format!("No se pudo ejecutar: {e}"));
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(broken)?;
    let (mut stdin, mut stdout, mut stderr) =
        (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    cancel.adopt(child);
    let text = input.to_owned();
    std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let errors = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stderr.read_to_end(&mut v);
        String::from_utf8_lossy(&v).trim().to_owned()
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = stdout.read_to_end(&mut v);
        let _ = tx.send(String::from_utf8_lossy(&v).into_owned());
    });
    let out = rx.recv_timeout(limit);
    if out.is_err() {
        cancel.cancel();
    }
    let ended = cancel.finish();
    let Ok(out) = out else { return Err(GitError::new("No respondió a tiempo. Vuelve a intentarlo.")) };
    Ok(Output { ok: ended?, out, err: errors.join().unwrap_or_default() })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub text: String,
    /// 0.0 a 1.0, si git informó un porcentaje.
    pub fraction: Option<f32>,
}

pub fn parse_progress(line: &str) -> Progress {
    let line = line.trim().trim_start_matches("remote: ");
    let fraction = line.find('%').and_then(|p| {
        let digits = line[..p].rsplit(|c: char| !c.is_ascii_digit()).next()?;
        digits.parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0))
    });
    let phase = line.split(':').next().unwrap_or(line).trim();
    let text = match phase {
        "Enumerating objects" | "Counting objects" => "Contando objetos",
        "Compressing objects" => "Comprimiendo",
        "Receiving objects" => "Descargando",
        "Writing objects" => "Enviando",
        "Resolving deltas" => "Procesando cambios",
        "Updating files" | "Checking out files" => "Escribiendo archivos",
        _ => line,
    };
    Progress { text: text.to_owned(), fraction }
}

/// Operación de red con progreso (stderr de git, línea a línea).
pub fn write_progress(
    repo: &Path,
    args: &[&str],
    cancel: &Cancel,
    mut on: impl FnMut(Progress),
) -> Result<()> {
    if cancel.0.lock().unwrap().cancelled {
        return Err(stopped());
    }
    let mut c = writer(repo);
    // Con sesión de GitHub iniciada, sirve para los remotos https. Va después de
    // los asistentes del usuario, que siguen teniendo prioridad.
    if let Some(gh) = crate::github::exe() {
        c.arg("-c").arg(format!("credential.https://github.com.helper=!'{}' auth git-credential", gh.display()));
    }
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(spawn_err)?;
    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    {
        let mut s = cancel.0.lock().unwrap();
        if s.cancelled {
            stop(&mut child);
        }
        s.child = Some(child);
    }
    let out_thread = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out_pipe.read_to_end(&mut v);
        v
    });
    let mut log = String::new();
    let mut line = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(n) = err_pipe.read(&mut chunk) {
        if n == 0 {
            break;
        }
        for &b in &chunk[..n] {
            if b != b'\r' && b != b'\n' {
                line.push(b);
                continue;
            }
            let text = String::from_utf8_lossy(&line).into_owned();
            line.clear();
            if text.trim().is_empty() {
                continue;
            }
            let p = parse_progress(&text);
            if p.fraction.is_none() {
                log.push_str(&text);
                log.push('\n');
            }
            on(p);
        }
    }
    log.push_str(&String::from_utf8_lossy(&line));
    let stdout = out_thread.join().unwrap_or_default();
    let mut s = cancel.0.lock().unwrap();
    let status = s.child.take().unwrap().wait().map_err(spawn_err)?;
    if s.cancelled {
        return Err(stopped());
    }
    if status.success() {
        Ok(())
    } else {
        Err(failure(&std::process::Output { status, stdout, stderr: log.into_bytes() }))
    }
}
