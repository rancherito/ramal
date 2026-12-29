//! Preferencias guardadas en disco.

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
}

impl Repo {
    pub fn new(path: &Path) -> Self {
        Self { path: path.to_owned(), alias: None, pinned: false }
    }

    pub fn label(&self) -> String {
        self.alias.clone().unwrap_or_else(|| crate::git::status::name_of(&self.path))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub repos: Vec<Repo>,
    /// Los últimos que se abrieron, el más nuevo primero.
    pub recent: Vec<PathBuf>,
    /// El panel lateral muestra repositorios en vez de ramas.
    pub side_repos: bool,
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
    /// Fecha del archivo que ya se leyó o escribió.
    #[serde(skip)]
    stamp: Option<std::time::SystemTime>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            recent: Vec::new(),
            side_repos: true,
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
    std::fs::metadata(dir().join("config.json")).and_then(|m| m.modified()).ok()
}

impl Config {
    pub fn load() -> Self {
        let stamp = modified();
        let read = std::fs::read(dir().join("config.json")).ok();
        let cfg: Self = read.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { stamp, ..cfg }
    }

    /// Toma la lista de repositorios si otro proceso (`ramal alias`, …) la cambió.
    pub fn sync(&mut self) -> bool {
        let now = modified();
        if now.is_none() || now == self.stamp {
            return false;
        }
        let disk = Self::load();
        self.stamp = disk.stamp;
        (self.repos, self.recent, self.current) = (disk.repos, disk.recent, disk.current);
        true
    }

    /// Escribe a un temporal y renombra: un cierre a medias no pierde la lista.
    pub fn save(&mut self) {
        let d = dir();
        let tmp = d.join("config.json.tmp");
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
