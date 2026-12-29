//! Markdown para la vista previa: una lista plana de filas, cada una con la
//! marca de si se agregó o se quitó. Dibujar solo lo visible resulta directo.

use crate::git::diff::{Diff, LineKind};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const CODE: u8 = 4;
pub const STRIKE: u8 = 8;
pub const LINK: u8 = 16;
const MAX_ROWS: usize = 20_000;

/// Texto con estilos; los tramos van en bytes, en orden y sin solaparse.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<(Range<usize>, u8)>,
    pub links: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    None,
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Heading(u8, Inline),
    Text(Inline),
    Item { marker: Marker, depth: u8, text: Inline },
    /// `table` es el orden de la tabla en el documento.
    Cells { table: usize, header: bool, cells: Vec<Inline> },
    Code(String),
    Picture { url: String, alt: String },
    Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub quote: u8,
    pub change: Change,
    /// Líneas del archivo de las que sale, desde 0.
    lines: Range<usize>,
}

pub fn is_markdown(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".md") || p.ends_with(".markdown")
}

struct Build<'a> {
    starts: Vec<usize>,
    rows: Vec<Row>,
    text: Inline,
    lines: Option<Range<usize>>,
    style: u8,
    link: Option<(usize, String)>,
    picture: Option<(String, String)>,
    lists: Vec<Option<u64>>,
    marker: Marker,
    in_item: bool,
    quote: u8,
    heading: u8,
    code: bool,
    tables: usize,
    header: bool,
    cells: Option<Vec<Inline>>,
    src: &'a str,
}

impl Build<'_> {
    fn line(&self, byte: usize) -> usize {
        self.starts.partition_point(|s| *s <= byte).saturating_sub(1)
    }

    fn touch(&mut self, r: &Range<usize>) {
        let (a, b) = (self.line(r.start), self.line(r.end.saturating_sub(1).max(r.start)) + 1);
        self.lines = Some(self.lines.as_ref().map_or(a..b, |l| l.start.min(a)..l.end.max(b)));
    }

    fn push(&mut self, kind: Kind, lines: Range<usize>) {
        self.rows.push(Row { kind, quote: self.quote, change: Change::Same, lines });
    }

    fn add(&mut self, s: &str, extra: u8) {
        let from = self.text.text.len();
        self.text.text.push_str(s);
        let style = self.style | extra;
        if style != 0 && !s.is_empty() {
            self.text.spans.push((from..from + s.len(), style));
        }
    }

    fn flush(&mut self) {
        let lines = self.lines.take();
        let text = std::mem::take(&mut self.text);
        if text.text.trim().is_empty() && self.marker == Marker::None {
            return;
        }
        let lines = lines.unwrap_or(0..0);
        let kind = if self.heading > 0 {
            Kind::Heading(self.heading, text)
        } else if self.in_item {
            let marker = std::mem::replace(&mut self.marker, Marker::None);
            Kind::Item { marker, depth: self.lists.len().max(1) as u8, text }
        } else {
            Kind::Text(text)
        };
        self.push(kind, lines);
    }
}

pub fn parse(src: &str) -> Vec<Row> {
    let mut b = Build {
        starts: std::iter::once(0).chain(src.match_indices('\n').map(|x| x.0 + 1)).collect(),
        rows: Vec::new(),
        text: Inline::default(),
        lines: None,
        style: 0,
        link: None,
        picture: None,
        lists: Vec::new(),
        marker: Marker::None,
        in_item: false,
        quote: 0,
        heading: 0,
        code: false,
        tables: 0,
        header: false,
        cells: None,
        src,
    };
    let o = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    for (ev, r) in Parser::new_ext(src, o).into_offset_iter() {
        if b.rows.len() > MAX_ROWS {
            break;
        }
        event(&mut b, ev, r);
    }
    b.flush();
    b.rows
}

fn event(b: &mut Build, ev: Event, r: Range<usize>) {
    match ev {
        Event::Start(t) => start(b, t, &r),
        Event::End(t) => end(b, t),
        Event::Text(t) => {
            if let Some((_, alt)) = &mut b.picture {
                alt.push_str(&t);
            } else if b.code {
                code(b, &t, &r);
            } else {
                b.touch(&r);
                b.add(&t, 0);
            }
        }
        Event::Code(t) => {
            b.touch(&r);
            b.add(&t, CODE);
        }
        Event::SoftBreak => b.add(" ", 0),
        Event::HardBreak => b.add("\n", 0),
        Event::InlineHtml(t) => {
            let t = t.to_ascii_lowercase();
            if t.starts_with("<br") {
                b.add("\n", 0);
            }
        }
        // El HTML no se interpreta: se muestra tal cual, sin ejecutar ni cargar nada.
        Event::Html(t) => code(b, &t, &r),
        Event::Rule => {
            let l = b.line(r.start);
            b.push(Kind::Rule, l..l + 1);
        }
        Event::TaskListMarker(on) => {
            b.touch(&r);
            b.marker = Marker::Task(on);
        }
        _ => {}
    }
}

fn code(b: &mut Build, t: &str, r: &Range<usize>) {
    let first = b.line(r.start);
    for (i, l) in t.strip_suffix('\n').unwrap_or(t).split('\n').enumerate() {
        b.push(Kind::Code(l.trim_end_matches('\r').to_owned()), first + i..first + i + 1);
    }
}

fn start(b: &mut Build, t: Tag, r: &Range<usize>) {
    match t {
        Tag::Heading { level, .. } => {
            b.flush();
            b.heading = level as u8;
        }
        Tag::BlockQuote(_) => {
            b.flush();
            b.quote += 1;
        }
        Tag::CodeBlock(_) | Tag::MetadataBlock(_) => {
            b.flush();
            b.code = true;
            if let Tag::CodeBlock(CodeBlockKind::Fenced(_)) = t {
                debug_assert!(r.end <= b.src.len());
            }
        }
        Tag::List(n) => {
            b.flush();
            b.lists.push(n);
        }
        Tag::Item => {
            b.flush();
            b.in_item = true;
            b.marker = match b.lists.last_mut() {
                Some(Some(n)) => {
                    *n += 1;
                    Marker::Number(*n - 1)
                }
                _ => Marker::Bullet,
            };
            let l = b.line(r.start);
            b.lines = Some(l..l + 1);
        }
        Tag::Table(_) => b.flush(),
        Tag::TableHead | Tag::TableRow => {
            b.header = matches!(t, Tag::TableHead);
            b.cells = Some(Vec::new());
            let l = b.line(r.start);
            b.lines = Some(l..l + 1);
        }
        Tag::Strong => b.style |= BOLD,
        Tag::Emphasis => b.style |= ITALIC,
        Tag::Strikethrough => b.style |= STRIKE,
        Tag::Link { dest_url, .. } => {
            b.style |= LINK;
            b.link = Some((b.text.text.len(), dest_url.to_string()));
        }
        Tag::Image { dest_url, .. } => {
            b.touch(r);
            b.picture = Some((dest_url.to_string(), String::new()));
        }
        _ => {}
    }
}

fn end(b: &mut Build, t: TagEnd) {
    match t {
        TagEnd::Paragraph => b.flush(),
        TagEnd::Heading(_) => {
            b.flush();
            b.heading = 0;
        }
        TagEnd::BlockQuote(_) => {
            b.flush();
            b.quote = b.quote.saturating_sub(1);
        }
        TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => b.code = false,
        TagEnd::Item => b.flush(),
        TagEnd::List(_) => {
            b.lists.pop();
            b.in_item = !b.lists.is_empty();
        }
        TagEnd::TableCell => {
            let c = std::mem::take(&mut b.text);
            if let Some(v) = &mut b.cells {
                v.push(c);
            }
        }
        TagEnd::TableHead | TagEnd::TableRow => {
            if let (Some(cells), Some(l)) = (b.cells.take(), b.lines.take()) {
                let (table, header) = (b.tables, b.header);
                b.push(Kind::Cells { table, header, cells }, l);
            }
        }
        TagEnd::Table => b.tables += 1,
        TagEnd::Strong => b.style &= !BOLD,
        TagEnd::Emphasis => b.style &= !ITALIC,
        TagEnd::Strikethrough => b.style &= !STRIKE,
        TagEnd::Link => {
            b.style &= !LINK;
            if let Some((from, url)) = b.link.take() {
                b.text.links.push((from..b.text.text.len(), url));
            }
        }
        TagEnd::Image => {
            let Some((url, alt)) = b.picture.take() else { return };
            if b.cells.is_some() {
                b.add(&alt, ITALIC);
                return;
            }
            let lines = b.lines.clone().unwrap_or(0..0);
            if b.marker != Marker::None || !b.text.text.trim().is_empty() {
                b.flush();
            }
            b.push(Kind::Picture { url, alt }, lines);
        }
        _ => {}
    }
}

/// Une las dos versiones de un archivo a partir de su diff completo: el
/// documento nuevo, con lo quitado intercalado donde estaba.
pub fn compare(d: &Diff) -> Vec<Row> {
    let (mut old, mut new) = (String::new(), String::new());
    let (mut old_at, mut new_at) = (Vec::new(), Vec::new());
    for (i, l) in d.lines.iter().enumerate() {
        if matches!(l.kind, LineKind::Context | LineKind::Del) {
            old.push_str(d.text(i));
            old.push('\n');
            old_at.push(i);
        }
        if matches!(l.kind, LineKind::Context | LineKind::Add) {
            new.push_str(d.text(i));
            new.push('\n');
            new_at.push(i);
        }
    }
    // Un archivo nuevo o borrado entero se lee mejor sin marcar cada fila.
    let mark = !old_at.is_empty() && !new_at.is_empty();
    let mut v: Vec<(usize, Row)> = Vec::new();
    for (src, at, change) in [(&old, &old_at, Change::Removed), (&new, &new_at, Change::Added)] {
        for mut r in parse(src) {
            let touched = r.lines.clone().filter_map(|l| at.get(l)).any(|&i| d.is_change(i));
            if touched && mark {
                r.change = change;
            } else if change == Change::Removed && mark {
                continue;
            }
            v.push((at.get(r.lines.start).copied().unwrap_or(usize::MAX), r));
        }
    }
    // Estable: ante un empate, lo quitado va antes que lo agregado.
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// Ruta dentro del repositorio de una imagen citada en `doc`; `None` si es externa.
pub fn local_path(doc: &str, url: &str) -> Option<String> {
    if url.contains(':') || url.starts_with("//") {
        return None;
    }
    let url = url.split(['#', '?']).next()?;
    let mut parts: Vec<&str> = if url.starts_with('/') { Vec::new() } else { doc.split('/').collect() };
    parts.pop();
    for p in url.split('/') {
        match p {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            p => parts.push(p),
        }
    }
    Some(parts.join("/").replace("%20", " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(r: &Row) -> String {
        match &r.kind {
            Kind::Heading(n, t) => format!("h{n} {}", t.text),
            Kind::Text(t) => t.text.clone(),
            Kind::Item { marker, depth, text } => format!("{depth} {marker:?} {}", text.text),
            Kind::Cells { cells, header, .. } => {
                format!("{header} {}", cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("|"))
            }
            Kind::Code(c) => format!("`{c}`"),
            Kind::Picture { url, alt } => format!("[{alt}]({url})"),
            Kind::Rule => "---".into(),
        }
    }

    #[test]
    fn covers_common_blocks() {
        let src = "# Tí **tulo**\n\nHola `x`\nsigue\n\n1. uno\n   - [x] sub\n2. dos\n\n> cita\n\n```rs\nfn a() {}\n\nb\n```\n\n| A | B |\n|---|---|\n| 1 | *2* |\n\n![logo](a.png)\n\n---\n<div>html</div>\n";
        let got: Vec<_> = parse(src).iter().map(plain).collect();
        assert_eq!(
            got,
            [
                "h1 Tí tulo", "Hola x sigue", "1 Number(1) uno", "2 Task(true) sub", "1 Number(2) dos", "cita",
                "`fn a() {}`", "``", "`b`", "true A|B", "false 1|2", "[logo](a.png)", "---", "`<div>html</div>`"
            ]
        );
    }

    #[test]
    fn marks_only_the_changed_table_row() {
        let raw = "--- a/x\n+++ b/x\n@@ -1,4 +1,4 @@\n | A |\n |---|\n | 1 |\n-| 2 |\n+| 3 |\n";
        let d = Diff::parse(raw.as_bytes().to_vec(), false, "x.md");
        let got: Vec<_> = compare(&d).iter().map(|r| (plain(r), r.change)).collect();
        assert_eq!(
            got,
            [
                ("true A".into(), Change::Same),
                ("false 1".into(), Change::Same),
                ("false 2".into(), Change::Removed),
                ("false 3".into(), Change::Added)
            ]
        );
    }

    #[test]
    fn links_and_paths() {
        let r = parse("ver [aquí](https://x.y) ya");
        let Kind::Text(t) = &r[0].kind else { panic!() };
        assert_eq!((&t.text[t.links[0].0.clone()], t.links[0].1.as_str()), ("aquí", "https://x.y"));
        assert_eq!(local_path("docs/a.md", "../img/b%20c.png").as_deref(), Some("img/b c.png"));
        assert_eq!(local_path("a.md", "/img/b.png?x=1").as_deref(), Some("img/b.png"));
        assert_eq!(local_path("a.md", "../../etc/x.png"), None);
        assert_eq!(local_path("a.md", "https://x/y.png"), None);
    }

    #[test]
    fn odd_input_never_fails() {
        let src = "- \n\n-\n  > a\n  >\n  > | x\n![](\n[a](b\n~~~\n\r\n| a |\n|-|\n| ![i](é.png) |\n***\n1. ";
        for (i, _) in src.char_indices() {
            parse(&src[..i]);
        }
    }
}
