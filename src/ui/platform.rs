//! Integración con el escritorio: editor, carpeta y terminal.

use std::path::Path;
use std::process::{Command, Stdio};

/// Editores que se ofrecen si están instalados.
pub const EDITORS: [&str; 9] = [
    "Visual Studio Code",
    "Cursor",
    "Zed",
    "Windsurf",
    "WebStorm",
    "IntelliJ IDEA",
    "Sublime Text",
    "Nova",
    "Xcode",
];

pub fn editors() -> Vec<&'static str> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let apps = crate::config::home().join("Applications");
    EDITORS
        .into_iter()
        .filter(|e| {
            let app = format!("{e}.app");
            Path::new("/Applications").join(&app).exists() || apps.join(&app).exists()
        })
        .collect()
}

fn spawn(cmd: &mut Command) -> Result<(), String> {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut child = child.map_err(|e| format!("No se pudo abrir: {e}"))?;
    // Recoge el proceso al terminar, para no dejar zombis.
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn open_editor(editor: &str, root: &Path, path: &Path) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let app = if editor.is_empty() { editors().first().copied().unwrap_or("") } else { editor };
        if app.is_empty() {
            return Err("No encontré un editor. Elige uno en Ajustes.".into());
        }
        let mut c = Command::new("open");
        c.args(["-a", app]).arg(root);
        if path != root {
            c.arg(path);
        }
        spawn(&mut c)
    } else {
        spawn(Command::new(if editor.is_empty() { "code" } else { editor }).arg(root).arg(path))
    }
}

/// Abre un archivo en su aplicación predeterminada.
pub fn open_default(path: &Path) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = spawn(Command::new(program).arg(path));
}

pub fn reveal(path: &Path) {
    let _ = if cfg!(target_os = "macos") {
        spawn(Command::new("open").arg("-R").arg(path))
    } else if cfg!(windows) {
        spawn(Command::new("explorer").arg(format!("/select,{}", path.display())))
    } else {
        spawn(Command::new("xdg-open").arg(path.parent().unwrap_or(path)))
    };
}

pub fn terminal(root: &Path) {
    let _ = if cfg!(target_os = "macos") {
        spawn(Command::new("open").args(["-a", "Terminal"]).arg(root))
    } else if cfg!(windows) {
        spawn(Command::new("cmd").args(["/c", "start", "cmd"]).current_dir(root))
    } else {
        spawn(Command::new("x-terminal-emulator").current_dir(root))
    };
}
