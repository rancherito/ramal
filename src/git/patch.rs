//! Parches parciales: incluir en el commit, o descartar, solo algunas líneas.

use super::diff::{Diff, LineKind};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    /// Se aplica sobre HEAD: lo no elegido queda como en HEAD.
    Stage,
    /// Se aplica al revés sobre el archivo en disco: lo no elegido queda como está.
    Discard,
}

/// Parche con solo las líneas elegidas, o `None` si no queda ningún cambio.
pub fn build(d: &Diff, selected: &[bool], dir: Direction) -> Option<Vec<u8>> {
    let on = |i: usize| selected.get(i).copied().unwrap_or(false);
    let mut body = String::new();
    let mut delta = 0i64;
    let mut i = 0;
    while i < d.lines.len() {
        let range = d.hunk(i);
        let (old_start, new_start) = (
            d.lines[range.clone()].iter().find(|l| l.old > 0).map_or(0, |l| l.old),
            d.lines[range.clone()].iter().find(|l| l.new > 0).map_or(0, |l| l.new),
        );
        i = range.end;
        let any = range.clone().any(|k| d.is_change(k) && on(k));
        if !any {
            continue;
        }
        let (mut old, mut new) = (0u32, 0u32);
        let mut hunk = String::new();
        let mut put = |sign: char, k: usize, eol: bool| {
            hunk.push(sign);
            hunk.push_str(d.text(k));
            hunk.push('\n');
            if !eol {
                hunk.push_str("\\ No newline at end of file\n");
            }
            old += u32::from(sign != '+');
            new += u32::from(sign != '-');
        };
        for k in range.clone() {
            let l = &d.lines[k];
            let eol = !l.no_eol;
            match (l.kind, on(k)) {
                (LineKind::Add, true) => put('+', k, eol),
                // Al restaurarla con líneas que se quedan detrás, necesita su salto.
                (LineKind::Del, true) => {
                    let followed = dir == Direction::Discard
                        && (k + 1..range.end).any(|x| d.lines[x].kind == LineKind::Add && !on(x));
                    put('-', k, eol || followed);
                }
                (LineKind::Context, _) => put(' ', k, eol),
                // La línea que no se toca pasa a ser contexto en el lado donde existe.
                (LineKind::Del, false) if dir == Direction::Stage => {
                    // Sin salto final y con líneas agregadas detrás: hay que
                    // dárselo, o la siguiente quedaría pegada a esta.
                    if l.no_eol && (k + 1..range.end).any(|x| d.lines[x].kind == LineKind::Add && on(x)) {
                        put('-', k, false);
                        put('+', k, true);
                    } else {
                        put(' ', k, eol);
                    }
                }
                (LineKind::Add, false) if dir == Direction::Discard => put(' ', k, eol),
                _ => {}
            }
        }
        let start = |s: u32, n: u32| if n == 0 { i64::from(s).saturating_sub(1).max(0) } else { i64::from(s.max(1)) };
        let (o, n) = match dir {
            Direction::Stage => {
                let o = start(old_start.max(1), old);
                (o, if new == 0 { 0 } else { (o + delta).max(1) })
            }
            Direction::Discard => {
                let n = start(new_start.max(1), new);
                (if old == 0 { 0 } else { (n - delta).max(1) }, n)
            }
        };
        delta += i64::from(new) - i64::from(old);
        let _ = writeln!(body, "@@ -{o},{old} +{n},{new} @@");
        body.push_str(&hunk);
    }
    (!body.is_empty()).then(|| {
        let full = (0..d.lines.len()).all(|k| !d.is_change(k) || on(k));
        let mut out = if full { d.header.clone() } else { partial_header(&d.header, dir) };
        out.push_str(&body);
        out.into_bytes()
    })
}

/// Si solo se toma una parte, el archivo ni nace ni desaparece del todo.
fn partial_header(header: &str, dir: Direction) -> String {
    let deleted = header.contains("\ndeleted file mode ");
    let added = header.contains("\nnew file mode ");
    let line = |p: &str| header.lines().find(|l| l.starts_with(p));
    let swap = |l: &str, from: &str, to: &str, a: &str, b: &str| {
        let rest = l[from.len()..].trim_start();
        let rest = rest.replacen(a, b, 1);
        format!("{to} {rest}")
    };
    let mut out = String::new();
    for l in header.lines() {
        let keep = if deleted && dir == Direction::Stage {
            if l.starts_with("deleted file mode ") {
                continue;
            }
            if l.starts_with("+++ ") {
                line("--- ").map(|m| swap(m, "---", "+++", "a/", "b/"))
            } else {
                None
            }
        } else if added && dir == Direction::Discard {
            if l.starts_with("new file mode ") {
                continue;
            }
            if l.starts_with("--- ") {
                line("+++ ").map(|m| swap(m, "+++", "---", "b/", "a/"))
            } else {
                None
            }
        } else {
            None
        };
        // Sin el hash del índice, git compara contenido y no exige el blob exacto.
        if l.starts_with("index ") {
            continue;
        }
        out.push_str(keep.as_deref().unwrap_or(l));
        out.push('\n');
    }
    out
}

/// Traslada la selección cuando el archivo cambia en disco. Las líneas que no
/// existían antes quedan fuera: nunca se incluye algo que el usuario no vio.
pub fn remap(old: &Diff, selected: &[bool], new: &Diff) -> Vec<bool> {
    let mut known: HashMap<(LineKind, &str), VecDeque<bool>> = HashMap::new();
    for i in (0..old.lines.len()).filter(|&i| old.is_change(i)) {
        known.entry((old.lines[i].kind, old.text(i))).or_default().push_back(selected.get(i).copied().unwrap_or(false));
    }
    (0..new.lines.len())
        .map(|i| {
            new.is_change(i)
                && known.get_mut(&(new.lines[i].kind, new.text(i))).and_then(VecDeque::pop_front).unwrap_or(false)
        })
        .collect()
}
