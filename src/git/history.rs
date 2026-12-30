//! Historial y grafo de commits.

use super::status::FileKind;
use super::{cmd, Result};
use std::path::Path;

pub const PAGE: usize = 1000;
const SEARCH_LIMIT: usize = 500;
const FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ad%x1f%D%x1f%s";
const DATE: &str = "--date=format-local:%d/%m/%Y";

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub sha: Box<str>,
    pub parents: Box<[Box<str>]>,
    pub author: Box<str>,
    pub email: Box<str>,
    pub time: i64,
    /// Fecha local, ya formateada por git.
    pub date: Box<str>,
    pub refs: Box<[Label]>,
    pub subject: Box<str>,
    pub graph: Row,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.sha[..self.sha.len().min(8)]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Label {
    Head(Box<str>),
    Branch(Box<str>),
    Remote(Box<str>),
    Tag(Box<str>),
}

/// Un tramo de línea dentro de la fila de un commit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    /// Pasa de largo por el carril.
    Pass { lane: u8, color: u8 },
    /// Entra desde arriba hacia el punto del commit.
    In { lane: u8, color: u8 },
    /// Sale del punto del commit hacia abajo.
    Out { lane: u8, color: u8 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub lane: u8,
    pub color: u8,
    pub edges: Box<[Edge]>,
}

/// Asigna carriles de forma incremental, así el historial se pagina sin recalcular.
#[derive(Clone, Default)]
pub struct Graph {
    lanes: Vec<Option<(Box<str>, u8)>>,
    next_color: u8,
}

impl Graph {
    fn free_lane(&mut self) -> usize {
        self.lanes.iter().position(Option::is_none).unwrap_or_else(|| {
            self.lanes.push(None);
            self.lanes.len() - 1
        })
    }

    fn color(&mut self) -> u8 {
        let c = self.next_color;
        self.next_color = self.next_color.wrapping_add(1);
        c
    }

    pub fn push(&mut self, sha: &str, parents: &[Box<str>]) -> Row {
        let is = |l: &Option<(Box<str>, u8)>, s: &str| l.as_ref().is_some_and(|x| &*x.0 == s);
        let mut edges = Vec::with_capacity(self.lanes.len() + 2);
        let own = self.lanes.iter().position(|l| is(l, sha));
        let (lane, color) = match own {
            Some(i) => (i, self.lanes[i].as_ref().unwrap().1),
            None => {
                let c = self.color();
                (self.free_lane(), c)
            }
        };
        for (i, slot) in self.lanes.iter_mut().enumerate() {
            let Some((s, c)) = slot else { continue };
            if &**s == sha {
                edges.push(Edge::In { lane: i as u8, color: *c });
                *slot = None;
            } else {
                edges.push(Edge::Pass { lane: i as u8, color: *c });
            }
        }
        for (n, p) in parents.iter().enumerate() {
            if let Some(i) = self.lanes.iter().position(|l| is(l, p)) {
                let c = self.lanes[i].as_ref().unwrap().1;
                edges.push(Edge::Out { lane: i as u8, color: c });
                continue;
            }
            // El primer padre sigue en el mismo carril y con el mismo color.
            let (i, c) = if n == 0 {
                (lane, color)
            } else {
                let c = self.color();
                (self.free_lane(), c)
            };
            self.lanes[i] = Some((p.clone(), c));
            edges.push(Edge::Out { lane: i as u8, color: c });
        }
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        Row { lane: lane as u8, color, edges: edges.into() }
    }
}

fn parse(rec: &[u8]) -> Option<Commit> {
    let text = String::from_utf8_lossy(rec);
    let mut f = text.trim_start_matches('\n').splitn(8, '\x1f');
    let sha = f.next()?;
    if sha.len() < 40 {
        return None;
    }
    let parents = f.next()?.split(' ').filter(|p| !p.is_empty()).map(Into::into).collect();
    let (author, email) = (f.next()?.into(), f.next()?.into());
    let time = f.next()?.parse().ok()?;
    let date = f.next()?.into();
    let refs = f.next()?.split(", ").filter_map(label).collect();
    Some(Commit {
        sha: sha.into(),
        parents,
        author,
        email,
        time,
        date,
        refs,
        subject: f.next()?.into(),
        graph: Row::default(),
    })
}

fn label(s: &str) -> Option<Label> {
    if let Some(b) = s.strip_prefix("HEAD -> refs/heads/") {
        Some(Label::Head(b.into()))
    } else if let Some(b) = s.strip_prefix("refs/heads/") {
        Some(Label::Branch(b.into()))
    } else if let Some(b) = s.strip_prefix("refs/remotes/") {
        (!b.ends_with("/HEAD")).then(|| Label::Remote(b.into()))
    } else {
        s.strip_prefix("tag: refs/tags/").map(|b| Label::Tag(b.into()))
    }
}

pub struct Page {
    pub commits: Vec<Commit>,
    pub graph: Graph,
    pub complete: bool,
}

/// Una página del historial de `rev`, continuando el grafo de la anterior.
pub fn page(root: &Path, rev: &str, skip: usize, mut graph: Graph) -> Result<Page> {
    let (n, s) = (format!("-n{PAGE}"), format!("--skip={skip}"));
    let mut commits = Vec::with_capacity(PAGE);
    cmd::read_records(root, &["log", "-z", "--decorate=full", DATE, FORMAT, &n, &s, rev, "--"], |r| {
        if let Some(mut c) = parse(r) {
            c.graph = graph.push(&c.sha, &c.parents);
            commits.push(c);
        }
        true
    })?;
    let complete = commits.len() < PAGE;
    Ok(Page { commits, graph, complete })
}

/// Busca en todo el historial por mensaje, autor, correo o SHA.
pub fn search(root: &Path, rev: &str, query: &str) -> Result<Page> {
    let q = query.trim().to_lowercase();
    let mut commits = Vec::new();
    cmd::read_records(root, &["log", "-z", "--decorate=full", DATE, FORMAT, rev, "--"], |r| {
        if let Some(c) = parse(r) {
            let hit = c.subject.to_lowercase().contains(&q)
                || c.author.to_lowercase().contains(&q)
                || c.email.to_lowercase().contains(&q)
                || (q.len() >= 4 && c.sha.starts_with(&q));
            if hit {
                commits.push(c);
            }
        }
        commits.len() < SEARCH_LIMIT
    })?;
    Ok(Page { commits, graph: Graph::default(), complete: true })
}

/// Commits que tocaron un archivo, siguiendo sus cambios de nombre.
pub fn of_file(root: &Path, path: &str, max: usize) -> Result<Vec<Commit>> {
    let n = format!("-n{max}");
    let mut v = Vec::new();
    cmd::read_records(root, &["log", "-z", "--follow", "--decorate=full", DATE, FORMAT, &n, "HEAD", "--", path], |r| {
        v.extend(parse(r));
        true
    })?;
    Ok(v)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blame {
    pub line: u32,
    pub sha: String,
    pub author: String,
    pub time: i64,
    pub text: String,
}

/// Quién cambió por última vez cada línea, con lo que hay en disco.
pub fn blame(root: &Path, path: &str, lines: Option<(u32, u32)>) -> Result<Vec<Blame>> {
    let range = lines.map(|(a, b)| format!("-L{a},{b}"));
    let mut args = vec!["blame", "--line-porcelain"];
    args.extend(range.as_deref());
    args.extend(["--", path]);
    let out = cmd::read(root, &args)?;
    let text = String::from_utf8_lossy(&out);
    let mut v: Vec<Blame> = Vec::new();
    let (mut sha, mut line, mut author, mut time) = (String::new(), 0, String::new(), 0);
    for l in text.lines() {
        if let Some(code) = l.strip_prefix('\t') {
            let (sha, author) = (std::mem::take(&mut sha), std::mem::take(&mut author));
            v.push(Blame { line, sha, author, time, text: code.to_owned() });
        } else if let Some(a) = l.strip_prefix("author ") {
            author = a.to_owned();
        } else if let Some(t) = l.strip_prefix("author-time ") {
            time = t.parse().unwrap_or(0);
        } else if sha.is_empty() {
            // Primera línea de cada bloque: SHA, línea de origen y línea actual.
            let mut f = l.split(' ');
            sha = f.next().unwrap_or("").to_owned();
            line = f.nth(1).and_then(|n| n.parse().ok()).unwrap_or(0);
        }
    }
    Ok(v)
}

/// Commits que aún no están en el remoto.
pub fn unpushed(root: &Path) -> Vec<Box<str>> {
    cmd::read_text(root, &["rev-list", "-n1000", "@{upstream}..HEAD", "--"])
        .map(|t| t.lines().map(Into::into).collect())
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommitFile {
    pub path: String,
    pub orig: Option<String>,
    pub kind: FileKind,
    /// `None` si es binario.
    pub added: Option<u32>,
    pub deleted: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub sha: String,
    /// Lo que se compara con `parent`: el propio commit, salvo en el resumen de lo que llega.
    pub rev: String,
    pub parent: Option<String>,
    pub message: String,
    pub when: String,
    pub files: Vec<CommitFile>,
    /// En un borrador, los archivos nuevos: git los guarda en un commit aparte.
    pub untracked: Vec<String>,
}

impl Detail {
    /// Entre qué dos versiones está el cambio de un archivo.
    pub fn between(&self, path: &str) -> (Option<&str>, String) {
        if self.untracked.iter().any(|p| p == path) {
            (None, format!("{}^3", self.rev))
        } else {
            (self.parent.as_deref(), self.rev.clone())
        }
    }
}

/// Mensaje y archivos de un commit, comparado con su primer padre.
pub fn detail(root: &Path, sha: &str) -> Result<Detail> {
    let head = cmd::read_text(root, &["show", "-s", "--date=format-local:%d/%m/%Y %H:%M", "--format=%P%x00%ad%x00%B", sha, "--"])?;
    let mut f = head.splitn(3, '\0');
    let (parents, when, message) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
    let parent = parents.split(' ').next().filter(|p| !p.is_empty()).map(str::to_owned);
    let files = changed(root, parent.as_deref(), sha)?;
    Ok(Detail { sha: sha.into(), rev: sha.into(), parent, message: message.trim().into(), when: when.into(), files, untracked: Vec::new() })
}

/// Lo que guarda un borrador, con sus archivos nuevos.
pub fn stash_detail(root: &Path, sha: &str) -> Result<Detail> {
    let mut d = detail(root, sha)?;
    let extra = format!("{sha}^3");
    if cmd::read(root, &["rev-parse", "--verify", "-q", &extra]).is_ok() {
        let new = changed(root, None, &extra)?;
        d.untracked = new.iter().map(|f| f.path.clone()).collect();
        d.files.extend(new);
    }
    Ok(d)
}

fn changed(root: &Path, parent: Option<&str>, rev: &str) -> Result<Vec<CommitFile>> {
    let mut args = vec!["diff-tree", "-r", "-z", "-M", "--raw", "--numstat", "--no-ext-diff"];
    match parent {
        Some(p) => args.extend([p, rev]),
        None => args.extend(["--root", "--no-commit-id", rev]),
    }
    Ok(parse_files(&cmd::read(root, &args)?))
}

/// Identifica el resumen de todo lo que llega, que no es un commit real.
pub const ALL: &str = "*";
const UPSTREAM: &str = "@{upstream}";

/// Commits del remoto que aún no están en la rama. Se leen de lo ya descargado
/// por `fetch`: ni la rama ni los archivos cambian.
pub fn incoming(root: &Path) -> Result<Page> {
    if cmd::read(root, &["rev-parse", "--verify", "-q", UPSTREAM]).is_err() {
        return Ok(Page { commits: Vec::new(), graph: Graph::default(), complete: true });
    }
    page(root, "HEAD..@{upstream}", 0, Graph::default())
}

/// Todo lo que llega, junto: lo que cambió el remoto desde que se separaron.
pub fn incoming_detail(root: &Path) -> Result<Detail> {
    let rev = cmd::read_text(root, &["rev-parse", "--verify", UPSTREAM])?;
    let base = cmd::read_text(root, &["merge-base", "HEAD", &rev]).or_else(|_| cmd::read_text(root, &["rev-parse", "HEAD"]))?;
    let files = changed(root, Some(&base), &rev)?;
    Ok(Detail { sha: ALL.into(), rev, parent: Some(base), message: String::new(), when: String::new(), files, untracked: Vec::new() })
}

/// Archivos que chocarían al integrar. Ensaya la fusión en memoria, sin tocar
/// la rama. Falla con un git anterior a 2.38.
pub fn incoming_conflicts(root: &Path) -> Result<Vec<String>> {
    let args = ["merge-tree", "--write-tree", "-z", "--name-only", "--no-messages", "HEAD", UPSTREAM];
    let (out, _) = cmd::read_capped(root, &args, 4 << 20)?;
    let text = String::from_utf8_lossy(&out);
    let mut v: Vec<String> = text.split('\0').skip(1).filter(|f| !f.is_empty()).map(str::to_owned).collect();
    v.dedup();
    Ok(v)
}

/// Salida combinada de `--raw --numstat -z`: primero los `:`, luego los conteos.
pub fn parse_files(out: &[u8]) -> Vec<CommitFile> {
    let text = String::from_utf8_lossy(out);
    let mut it = text.split('\0');
    let mut files: Vec<CommitFile> = Vec::new();
    let mut index = std::collections::HashMap::new();
    while let Some(rec) = it.next() {
        if let Some(raw) = rec.strip_prefix(':') {
            let st = raw.rsplit(' ').next().unwrap_or("M").as_bytes().first().copied().unwrap_or(b'M');
            let Some(first) = it.next() else { break };
            let (path, orig) = if matches!(st, b'R' | b'C') {
                (it.next().unwrap_or(first).to_owned(), Some(first.to_owned()))
            } else {
                (first.to_owned(), None)
            };
            let kind = match st {
                b'A' | b'C' => FileKind::New,
                b'D' => FileKind::Deleted,
                b'R' => FileKind::Renamed,
                _ => FileKind::Modified,
            };
            index.insert(path.clone(), files.len());
            files.push(CommitFile { path, orig, kind, added: None, deleted: None });
        } else {
            let mut f = rec.splitn(3, '\t');
            let (Some(a), Some(d), Some(p)) = (f.next(), f.next(), f.next()) else { continue };
            // En renombres la ruta viene vacía y siguen origen y destino.
            let path = if p.is_empty() {
                it.next();
                it.next().unwrap_or("")
            } else {
                p
            };
            if let Some(&i) = index.get(path) {
                files[i].added = a.parse().ok();
                files[i].deleted = d.parse().ok();
            }
        }
    }
    files
}
