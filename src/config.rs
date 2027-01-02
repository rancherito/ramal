//! Preferencias guardadas en disco.

use crate::ai::Writer;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Repo {
    pub path: PathBuf,
    /// Nombre propio del usuario para la lista.
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    /// Dirección del remoto, sin claves: si la carpeta se pierde, de dónde volver
    /// a descargarla.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Repo {
    pub fn new(path: &Path) -> Self {
        Self { path: path.to_owned(), alias: None, pinned: false, url: None }
    }

    pub fn label(&self) -> String {
        self.alias.clone().unwrap_or_else(|| crate::git::status::name_of(&self.path))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Damage {
    /// Se rescató lo legible; el original quedó en esta copia.
    Saved(PathBuf),
    /// No se pudo leer ni copiar: no se escribe encima, para no perderlo.
    Locked,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub repos: Vec<Repo>,
    /// Los últimos que se abrieron, el más nuevo primero.
    pub recent: Vec<PathBuf>,
    /// Grupos cerrados de la lista de repositorios.
    pub closed_groups: Vec<String>,
    pub current: Option<PathBuf>,
    pub theme: Theme,
    pub split_diff: bool,
    pub ignore_space: bool,
    pub auto_fetch: bool,
    pub sidebar: bool,
    pub editor: String,
    pub clone_dir: Option<PathBuf>,
    pub window: Option<[f32; 2]>,
    /// Al cerrar la ventana, seguir trabajando oculta.
    pub background: bool,
    /// Animación al abrir.
    pub splash: bool,
    /// Avisar si un commit parece incluir credenciales.
    pub check_secrets: bool,
    /// Ofrecer que una IA escriba el mensaje del commit, y cuál.
    pub ai_messages: bool,
    pub ai_writer: Writer,
    /// El archivo en disco tenía algo ilegible.
    #[serde(skip)]
    pub damage: Option<Damage>,
    /// Fecha del archivo que ya se leyó o escribió.
    #[serde(skip)]
    stamp: Option<std::time::SystemTime>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            recent: Vec::new(),
            closed_groups: Vec::new(),
            current: None,
            theme: Theme::System,
            split_diff: false,
            ignore_space: false,
            auto_fetch: true,
            sidebar: true,
            editor: String::new(),
            clone_dir: None,
            window: None,
            background: true,
            splash: true,
            check_secrets: true,
            ai_messages: true,
            ai_writer: Writer::Claude,
            damage: None,
            stamp: None,
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(|| ".".into(), PathBuf::from)
}

fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("RAMAL_CONFIG_DIR") {
        d.into()
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Ramal")
    } else if let Some(d) = std::env::var_os(if cfg!(windows) { "APPDATA" } else { "XDG_CONFIG_HOME" }) {
        PathBuf::from(d).join("ramal")
    } else {
        home().join(".config/ramal")
    }
}

fn modified() -> Option<std::time::SystemTime> {
    modified_in(&dir())
}

fn modified_in(dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(dir.join("config.json")).and_then(|m| m.modified()).ok()
}

impl Config {
    pub fn load() -> Self {
        Self::load_from(&dir())
    }

    fn load_from(dir: &Path) -> Self {
        let file = dir.join("config.json");
        let stamp = modified_in(dir);
        let data = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => return Self { stamp, damage: Some(Damage::Locked), ..Self::default() },
        };
        // Serde también aceptaría `[]` como una configuración vacía.
        let object = data.trim_ascii_start().starts_with(b"{");
        if object && let Ok(cfg) = serde_json::from_slice::<Self>(&data) {
            return Self { stamp, ..cfg };
        }
        // El nombre sale de la fecha del archivo: leerlo dos veces da una sola copia.
        let secs = stamp.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let copy = dir.join(format!("config-original-{secs}.json"));
        let damage = if std::fs::write(&copy, &data).is_ok() { Damage::Saved(copy) } else { Damage::Locked };
        Self { stamp, damage: Some(damage), ..Self::rescue(&data) }
    }

    /// Toma cada ajuste por separado: uno ilegible no arrastra a los demás.
    fn rescue(data: &[u8]) -> Self {
        let mut good = serde_json::to_value(Self::default()).unwrap_or_default();
        let Ok(serde_json::Value::Object(found)) = serde_json::from_slice(data) else { return Self::default() };
        for (key, mut value) in found {
            if key == "repos" && let Some(list) = value.as_array_mut() {
                list.retain(|r| serde_json::from_value::<Repo>(r.clone()).is_ok());
            }
            let mut next = good.clone();
            next[&key] = value;
            if serde_json::from_value::<Self>(next.clone()).is_ok() {
                good = next;
            }
        }
        serde_json::from_value(good).unwrap_or_default()
    }

    /// Toma lo que otro proceso (`ramal alias`, `ramal config`…) haya cambiado.
    pub fn sync(&mut self) -> bool {
        let now = modified();
        if now.is_none() || now == self.stamp {
            return false;
        }
        let disk = Self::load();
        self.stamp = disk.stamp;
        if disk.damage.is_some() {
            // Lo que hay en memoria está completo: vale más que lo rescatado.
            return false;
        }
        // La app guarda cada cambio al hacerlo, así que lo del disco es lo último.
        *self = Self { window: self.window, ..disk };
        true
    }

    /// Escribe a un temporal y renombra: un cierre a medias no pierde la lista.
    pub fn save(&mut self) {
        if self.damage == Some(Damage::Locked) {
            return;
        }
        let d = dir();
        // Con el número de proceso: la app y el comando pueden guardar a la vez.
        let tmp = d.join(format!("config.json.{}.tmp", std::process::id()));
        let ok = std::fs::create_dir_all(&d).is_ok()
            && serde_json::to_vec_pretty(self).is_ok_and(|b| std::fs::write(&tmp, b).is_ok());
        if ok {
            let _ = std::fs::rename(&tmp, d.join("config.json"));
            self.stamp = modified();
        }
    }

    pub fn repo(&self, path: &Path) -> Option<&Repo> {
        self.repos.iter().find(|r| r.path == path)
    }

    pub fn label(&self, path: &Path) -> String {
        self.repo(path).map_or_else(|| crate::git::status::name_of(path), Repo::label)
    }

    fn sort(&mut self) {
        self.repos.sort_by_cached_key(|r| r.label().to_lowercase());
    }

    /// Agrega los que falten y completa alias vacíos. Devuelve cuántos son nuevos.
    pub fn merge(&mut self, found: Vec<Repo>) -> usize {
        let mut at: std::collections::HashMap<PathBuf, usize> =
            self.repos.iter().enumerate().map(|(i, r)| (r.path.clone(), i)).collect();
        let before = self.repos.len();
        for r in found {
            match at.get(&r.path) {
                Some(&i) => self.repos[i].alias = self.repos[i].alias.take().or(r.alias),
                None => {
                    at.insert(r.path.clone(), self.repos.len());
                    self.repos.push(r);
                }
            }
        }
        let added = self.repos.len() - before;
        self.sort();
        self.save();
        added
    }

    /// Marca un repositorio como abierto; si es nuevo, lo agrega a la lista.
    pub fn opened(&mut self, path: &Path) {
        if self.repo(path).is_none() {
            self.repos.push(Repo::new(path));
            self.sort();
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(12);
        self.current = Some(path.to_owned());
        self.save();
    }

    pub fn update_repo(&mut self, path: &Path, f: impl FnOnce(&mut Repo)) {
        if let Some(r) = self.repos.iter_mut().find(|r| r.path == path) {
            f(r);
            self.sort();
            self.save();
        }
    }

    /// Anota de dónde viene cada uno. Solo guarda si algo cambió.
    pub fn remember<'a>(&mut self, urls: impl Iterator<Item = (&'a Path, &'a str)>) {
        let mut new = false;
        for (path, url) in urls {
            if let Some(r) = self.repos.iter_mut().find(|r| r.path == path && r.url.as_deref() != Some(url)) {
                r.url = Some(url.to_owned());
                new = true;
            }
        }
        if new {
            self.save();
        }
    }

    /// La carpeta está ahora en otro lugar: conserva su nombre y su sitio en la lista.
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        if old == new {
            return;
        }
        self.repos.retain(|r| r.path != new);
        self.recent.retain(|p| p != new);
        let paths = self.repos.iter_mut().map(|r| &mut r.path).chain(&mut self.recent).chain(&mut self.current);
        paths.filter(|p| *p == old).for_each(|p| *p = new.to_owned());
        self.sort();
        self.save();
    }

    pub fn forget(&mut self, path: &Path) {
        self.repos.retain(|r| r.path != path);
        self.recent.retain(|r| r != path);
        if self.current.as_deref() == Some(path) {
            self.current = None;
        }
        self.save();
    }

    pub fn clone_dir(&self) -> PathBuf {
        self.clone_dir
            .clone()
            .or_else(|| self.current.as_ref().and_then(|c| c.parent().map(Path::to_owned)))
            .unwrap_or_else(|| home().join("Documents"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_value_does_not_lose_the_list() {
        let t = tempfile::tempdir().unwrap();
        let put = |s: &str| std::fs::write(t.path().join("config.json"), s).unwrap();
        let good = r#"{"repos":[{"path":"/a","alias":"web - a"},{"path":"/b"}],"theme":"Dark","sidebar":false}"#;
        put(good);
        let c = Config::load_from(t.path());
        assert_eq!((c.repos.len(), c.damage), (2, None));

        let bad = r#"{"repos":[{"path":"/a","alias":"web - a"},{"alias":7},{"path":"/b"}],"theme":"Sepia","sidebar":false,"nuevo":1}"#;
        put(bad);
        let c = Config::load_from(t.path());
        assert_eq!((c.repos.len(), c.repos[0].alias.as_deref(), c.theme, c.sidebar), (2, Some("web - a"), Theme::System, false));
        let Some(Damage::Saved(copy)) = c.damage else { panic!() };
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), bad, "el original queda intacto");

        for broken in ["", "{\"repos\": [", "[]", "null"] {
            put(broken);
            assert!(matches!(Config::load_from(t.path()).damage, Some(Damage::Saved(_))), "{broken}");
        }
        assert_eq!(Config::load_from(&t.path().join("no existe")).damage, None);
    }

    #[test]
    fn a_moved_folder_keeps_its_name_and_its_place() {
        let (a, b, c) = (Path::new("/a"), Path::new("/b"), Path::new("/c"));
        // Bloqueada, para que la prueba no escriba en la configuración de verdad.
        let mut cfg = Config { damage: Some(Damage::Locked), ..Default::default() };
        cfg.repos = vec![Repo { alias: Some("web".into()), pinned: true, ..Repo::new(a) }, Repo::new(b)];
        cfg.recent = vec![b.into(), a.into()];
        cfg.current = Some(a.into());
        cfg.remember([(a, "https://github.com/o/a.git"), (c, "no está en la lista")].into_iter());
        cfg.relocate(a, c);
        let r = cfg.repo(c).unwrap();
        assert_eq!((r.label().as_str(), r.pinned, r.url.as_deref()), ("web", true, Some("https://github.com/o/a.git")));
        assert_eq!((cfg.recent.clone(), cfg.current.as_deref(), cfg.repos.len()), (vec![b.into(), c.into()], Some(c), 2));
        // La nueva carpeta ya estaba en la lista: queda una sola.
        cfg.relocate(c, b);
        assert_eq!((cfg.repos.len(), cfg.recent.len(), cfg.label(b).as_str()), (1, 1, "web"));
    }
}
