//! Diffs: un solo texto más un índice de líneas, para que un diff enorme ocupe
//! poco y la interfaz dibuje solo lo visible.

use super::status::{FileChange, FileKind};
use super::{cmd, Result};
use crate::highlight::{self, Lang};
use std::path::Path;

const MAX_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum LineKind {
    Hunk,
    Context,
    Add,
    Del,
}

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub kind: LineKind,
    start: u32,
    end: u32,
    /// Número de línea en cada lado; 0 si no existe allí.
    pub old: u32,
    pub new: u32,
    /// Sin salto de línea al final del archivo.
    pub no_eol: bool,
    /// Empieza dentro de un comentario de bloque.
    pub in_comment: bool,
    /// Distancia a la línea con la que se compara palabra por palabra; 0 si no hay.
    pair: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Diff {
    text: String,
    pub lines: Vec<Line>,
    /// Cabecera original de git, necesaria para construir parches.
    pub header: String,
    pub binary: bool,
    pub truncated: bool,
    /// El contenido no era UTF-8: se muestra, pero no se puede dividir.
    pub lossy: bool,
    pub added: u32,
    pub deleted: u32,
    pub max_chars: u32,
    pub lang: Lang,
    /// Filas de la vista en dos columnas.
    pub split: Vec<(Option<u32>, Option<u32>)>,
}

impl Diff {
    pub fn text(&self, i: usize) -> &str {
        let l = &self.lines[i];
        &self.text[l.start as usize..l.end as usize]
    }

    pub fn same_content(&self, other: &Diff) -> bool {
        self.text == other.text && self.header == other.header
    }

    /// El diff completo como texto, en el formato de git.
    pub fn patch(&self) -> String {
        let mut s = self.header.clone();
        for (i, l) in self.lines.iter().enumerate() {
            match l.kind {
                LineKind::Hunk => {}
                LineKind::Context => s.push(' '),
                LineKind::Add => s.push('+'),
                LineKind::Del => s.push('-'),
            }
            s.push_str(self.text(i));
            s.push('\n');
            if l.no_eol {
                s.push_str("\\ No newline at end of file\n");
            }
        }
        if self.truncated {
            s.push_str("# diff recortado a 12 MB\n");
        }
        s
    }

    /// Se pueden elegir líneas sueltas para el commit.
    pub fn selectable(&self) -> bool {
        !self.binary && !self.truncated && !self.lossy && self.added + self.deleted > 0
    }

    pub fn is_change(&self, i: usize) -> bool {
        matches!(self.lines[i].kind, LineKind::Add | LineKind::Del)
    }

    /// Bloque contiguo de cambios alrededor de la línea `i`.
    pub fn block(&self, i: usize) -> std::ops::Range<usize> {
        if !self.is_change(i) {
            return i..i;
        }
        let start = (0..i).rev().take_while(|&k| self.is_change(k)).last().unwrap_or(i);
        let end = (i..self.lines.len()).take_while(|&k| self.is_change(k)).last().unwrap_or(i);
        start..end + 1
    }

    /// Líneas del hunk cuya cabecera está en `i`.
    pub fn hunk(&self, i: usize) -> std::ops::Range<usize> {
        let end = self.lines[i + 1..].iter().position(|l| l.kind == LineKind::Hunk);
        i + 1..end.map_or(self.lines.len(), |n| i + 1 + n)
    }

    pub fn parse(raw: Vec<u8>, truncated: bool, path: &str) -> Self {
        let (mut text, lossy) = match String::from_utf8(raw) {
            Ok(t) => (t, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), !truncated),
        };
        if truncated {
            // La última línea quedó a medias.
            let cut = text.rfind('\n').map_or(0, |n| n + 1);
            text.truncate(cut);
        }
        let mut d = Diff { truncated, lossy, lang: Lang::from_path(path), ..Default::default() };
        let (mut old, mut new) = (0u32, 0u32);
        let mut pos = 0usize;
        let mut in_header = true;
        for raw_line in text.split_inclusive('\n') {
            let start = pos;
            pos += raw_line.len();
            let body = raw_line.strip_suffix('\n').unwrap_or(raw_line);
            let first = body.as_bytes().first().copied();
            if in_header && first != Some(b'@') {
                d.binary |= body.starts_with("Binary files ") || body.starts_with("GIT binary patch");
                d.header.push_str(raw_line);
                continue;
            }
            let span = |skip: usize| (start as u32 + skip as u32, (start + body.len()) as u32);
            let mut push = |kind, (start, end), old, new| {
                d.max_chars = d.max_chars.max(end - start);
                d.lines.push(Line { kind, start, end, old, new, no_eol: false, in_comment: false, pair: 0 });
            };
            match first {
                Some(b'@') => {
                    in_header = false;
                    (old, new) = hunk_start(body);
                    push(LineKind::Hunk, span(0), 0, 0);
                }
                Some(b'+') => {
                    push(LineKind::Add, span(1), 0, new);
                    new += 1;
                    d.added += 1;
                }
                Some(b'-') => {
                    push(LineKind::Del, span(1), old, 0);
                    old += 1;
                    d.deleted += 1;
                }
                Some(b'\\') => {
                    if let Some(l) = d.lines.last_mut() {
                        l.no_eol = true;
                    }
                }
                _ => {
                    push(LineKind::Context, span(usize::from(first.is_some())), old, new);
                    old += 1;
                    new += 1;
                }
            }
        }
        d.text = text;
        d.mark_comments();
        d.build_split();
        d
    }

    /// Cada lado del diff es un archivo distinto, así que lleva su propio estado.
    fn mark_comments(&mut self) {
        if !self.lang.has_block_comments() {
            return;
        }
        let (mut old, mut new) = (false, false);
        for i in 0..self.lines.len() {
            let kind = self.lines[i].kind;
            let start = match kind {
                LineKind::Hunk => {
                    (old, new) = (false, false);
                    continue;
                }
                LineKind::Del => old,
                _ => new,
            };
            let end = highlight::ends_in_comment(self.lang, self.text(i), start);
            self.lines[i].in_comment = start;
            match kind {
                LineKind::Del => old = end,
                LineKind::Add => new = end,
                _ => (old, new) = (end, end),
            }
        }
    }

    fn build_split(&mut self) {
        let mut rows = Vec::with_capacity(self.lines.len());
        let mut i = 0;
        while i < self.lines.len() {
            if !self.is_change(i) {
                rows.push((Some(i as u32), Some(i as u32)));
                i += 1;
                continue;
            }
            let run = |from: usize, kind| self.lines[from..].iter().take_while(|l| l.kind == kind).count();
            let dels = run(i, LineKind::Del);
            let adds = run(i + dels, LineKind::Add);
            if dels == adds {
                for k in i..i + dels {
                    self.lines[k].pair = dels as i32;
                    self.lines[k + dels].pair = -(dels as i32);
                }
            }
            for k in 0..dels.max(adds) {
                rows.push((
                    (k < dels).then_some((i + k) as u32),
                    (k < adds).then_some((i + dels + k) as u32),
                ));
            }
            i += dels + adds;
        }
        self.split = rows;
    }

    /// Línea con la que se compara `i` para resaltar qué palabras cambiaron.
    /// Solo existe si el bloque borra y agrega la misma cantidad de líneas.
    pub fn pair(&self, i: usize) -> Option<usize> {
        let d = self.lines[i].pair;
        (d != 0).then(|| i.wrapping_add_signed(d as isize))
    }
}

fn hunk_start(h: &str) -> (u32, u32) {
    let num = |sign: char| {
        h.split(' ')
            .find_map(|p| p.strip_prefix(sign))
            .and_then(|p| p.split(',').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    (num('-'), num('+'))
}

/// Rango de bytes que cambió entre dos versiones de una línea.
pub fn changed_span(a: &str, b: &str) -> Option<std::ops::Range<usize>> {
    let prefix: usize = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|(c, _)| c.len_utf8()).sum();
    let (ra, rb) = (&a[prefix..], &b[prefix..]);
    let suffix: usize =
        ra.chars().rev().zip(rb.chars().rev()).take_while(|(x, y)| x == y).map(|(c, _)| c.len_utf8()).sum();
    let end = a.len() - suffix;
    // Si casi todo cambió, resaltar la línea entera no aporta.
    let same = prefix + suffix;
    (end > prefix && same * 4 >= a.len().max(1)).then_some(prefix..end)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Options {
    pub ignore_space: bool,
    pub whole_file: bool,
    /// Mostrar el documento con formato. No afecta al diff.
    pub preview: bool,
}

impl Options {
    fn args(self, v: &mut Vec<&'static str>) {
        v.extend(["--no-color", "--no-ext-diff", "--no-textconv", "--src-prefix=a/", "--dst-prefix=b/", "--patch"]);
        v.push(if self.whole_file { "-U1000000" } else { "-U3" });
        if self.ignore_space {
            v.push("-w");
        }
    }
}

const CONFIG: [&str; 4] = ["-c", "core.quotepath=false", "-c", "diff.interHunkContext=0"];

fn run(root: &Path, args: &[&str], path: &str) -> Result<Diff> {
    let (raw, truncated) = cmd::read_capped(root, args, MAX_BYTES)?;
    Ok(Diff::parse(raw, truncated, path))
}

/// Cambios locales de un archivo respecto a HEAD, estén o no en el índice.
pub fn worktree(root: &Path, f: &FileChange, unborn: bool, o: Options) -> Result<Diff> {
    let mut args: Vec<&str> = CONFIG.to_vec();
    args.push("diff");
    let mut opts = Vec::new();
    o.args(&mut opts);
    args.extend(opts);
    if f.untracked || unborn {
        args.extend(["--no-index", "--", "/dev/null", &f.path]);
    } else {
        args.extend(["-M", "HEAD", "--", &f.path]);
        args.extend(f.orig.as_deref());
    }
    run(root, &args, &f.path)
}

/// Cambios de un archivo entre un commit y su padre.
pub fn commit(root: &Path, parent: Option<&str>, sha: &str, path: &str, orig: Option<&str>, o: Options) -> Result<Diff> {
    let mut args: Vec<&str> = CONFIG.to_vec();
    args.extend(["diff-tree", "-r", "-M"]);
    let mut opts = Vec::new();
    o.args(&mut opts);
    args.extend(opts);
    match parent {
        Some(p) => args.extend([p, sha]),
        None => args.extend(["--root", "--no-commit-id", sha]),
    }
    args.extend(["--", path]);
    args.extend(orig);
    run(root, &args, path)
}

/// Un archivo binario no tiene diff: se informa cuánto pesaba y cuánto pesa.
pub fn sizes(root: &Path, f: &FileChange) -> (Option<u64>, Option<u64>) {
    let old = (f.kind != FileKind::New)
        .then(|| cmd::read_text(root, &["cat-file", "-s", &format!("HEAD:{}", f.orig.as_ref().unwrap_or(&f.path))]))
        .and_then(|r| r.ok()?.parse().ok());
    let new = std::fs::metadata(root.join(&f.path)).ok().map(|m| m.len());
    (old, new)
}
