//! Historial y lo que está por traer: commits, sus archivos y su mensaje.

use crate::menu::{Item, item};
use crate::sidebar::{badge, filter, is_touched, name_and_dir};
use crate::style::{Btn, Colors, Kind, btn, chip, counts, empty, icon, tip};
use crate::Shell;
use gpui_kit::{prelude::*, *};
use ramal::git::history::{ALL, Commit, CommitFile, Edge as Track, Label};
use ramal::ui::Cmd;
use ramal::ui::icons::Icon;
use ramal::ui::modals::Modal;
use ramal::ui::session::Session;
use ramal::ui::widgets::ago;
use std::ops::Range;

const ROW: f32 = 46.0;
const FILE: f32 = 26.0;
const LANE: f32 = 13.0;
const MAX_LANES: u8 = 9;

impl Shell {
    /// Los commits y, debajo, los archivos del elegido.
    pub fn history_side(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.session() else { return div().into_any_element() };
        let h = &s.history;
        let col = div().flex().flex_col().flex_1().min_h_0();
        let col = if h.incoming { col.when(!h.commits.is_empty(), |d| d.child(notice(c, s))) } else { col.child(filter(c, &self.log_filter)) };
        if h.commits.is_empty() {
            let (t, b) = match (h.incoming, h.applied.is_empty()) {
                (true, _) => ("Nada por traer", "Pulsa «Buscar cambios» para consultar el remoto."),
                (_, true) => ("Aún no hay commits", ""),
                _ => ("Ningún commit coincide", ""),
            };
            return col.when(h.loaded && !h.loading, |d| d.child(empty(c, t, b))).into_any_element();
        }
        let list = uniform_list("lista de commits", h.commits.len(), cx.processor(|s, r: Range<usize>, w, cx| s.commit_rows(r, w, cx)))
            .track_scroll(&self.log_scroll)
            .flex_1()
            .min_h_0()
            .pt(px(6.));
        // Siempre están, también con un solo archivo: así la lista no salta al recorrerla.
        let room = f32::from(window.viewport_size().height) - 130.0;
        let height = self.files_h.unwrap_or(room * 0.4).clamp(90.0, (room - 150.0).max(90.0));
        let files = h.detail.clone().map(|d| {
            let n = d.files.len();
            let text = if n == 1 { "1 archivo".to_owned() } else { format!("{n} archivos") };
            let sum = |f: fn(&CommitFile) -> Option<u32>| Some(d.files.iter().filter_map(f).sum::<u32>());
            let head = div()
                .h(px(34.))
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .px(px(14.))
                .text_size(px(12.))
                .text_color(c.dim)
                .child(text)
                .child(counts(c, sum(|f| f.added), sum(|f| f.deleted)));
            let rows = uniform_list(ElementId::Name(format!("archivos {}", d.sha).into()), n, cx.processor(|s, r: Range<usize>, _, cx| s.commit_file_rows(r, cx)));
            div().h(px(height)).flex().flex_col().flex_none().child(head).child(rows.flex_1().min_h_0())
        });
        col.child(list).child(self.split_line(c, cx)).children(files).into_any_element()
    }

    fn commit_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let Some(s) = self.session() else { return Vec::new() };
        let h = &s.history;
        let total = h.commits.len();
        let range = range.start..range.end.min(total);
        if range.end + 60 > total && !h.complete && !h.loading {
            cx.on_next_frame(window, |s, w, cx| s.send(Cmd::LoadMoreLog, w, cx));
        }
        // Ancho del grafo según lo que se ve, para no robar espacio al texto.
        let lanes = h.commits[range.clone()].iter().map(width_of).max().unwrap_or(1).min(MAX_LANES);
        let plain = !h.applied.is_empty();
        range.map(|i| self.commit_row(&c, s, i, lanes, plain, cx)).collect()
    }

    fn commit_row(&self, c: &Colors, s: &Session, i: usize, lanes: u8, plain: bool, cx: &Context<Self>) -> AnyElement {
        let h = &s.history;
        let k = &h.commits[i];
        let on = h.selected.as_deref() == Some(&*k.sha);
        let sha = k.sha.to_string();
        let row = div()
            .id(("commit", i))
            .role(accesskit::Role::ListItem)
            .aria_label(format!("{}, {}", k.subject, k.author))
            .relative()
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus, cx);
                s.send(Cmd::SelectCommit(sha.clone()), w, cx);
            }))
            .child(
                div().absolute().top(px(1.)).bottom(px(1.)).left(px(6.)).right(px(6.)).rounded(px(7.)).when(on, |d| d.bg(c.select)).when(!on, |d| d.hover(|s| s.bg(c.hover))),
            );
        if *k.sha == *ALL {
            return row
                .child(div().relative().pl(px(15.)).flex().items_center().gap(px(9.)).child(icon(Icon::Pull, 13., c.accent_text)).child(div().font_weight(FontWeight::SEMIBOLD).child(k.subject.to_string())))
                .into_any_element();
        }
        let graph = if plain { 6.0 } else { f32::from(lanes) * LANE + 10.0 };
        let tracks = (!plain).then(|| {
            let (g, merge, first, colors) = (k.graph.clone(), k.parents.len() > 1, i == usize::from(h.incoming), *c);
            let hole = if on { c.select } else { c.bg };
            canvas(|_, _, _| (), move |b, _, w, _| draw_graph(w, b, &g, merge, first, &colors, hole)).absolute().top_0().left_0().size_full()
        });
        let recent = ago(k.time);
        let when = if recent.ends_with("días") && now() - k.time > 7 * 86_400 { k.date.to_string() } else { recent };
        let unsent = h.unpushed.contains(&k.sha);
        let local = |n: &str| k.refs.iter().any(|l| matches!(l, Label::Head(b) | Label::Branch(b) if **b == *n));
        let chips = k.refs.iter().filter_map(|l| {
            let (name, color) = match l {
                Label::Head(n) => (n, c.accent_text),
                Label::Branch(n) => (n, c.info),
                // La misma rama aquí y en el remoto se nombra una vez.
                Label::Remote(n) if n.split_once('/').is_some_and(|r| local(r.1)) => return None,
                Label::Remote(n) => (n, c.dim),
                Label::Tag(n) => (n, c.add),
            };
            Some(chip(name.to_string(), color))
        });
        let second = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .overflow_hidden()
            .text_size(px(11.5))
            .text_color(c.faint)
            .child(div().flex_none().child(format!("{} · {when}", k.author)))
            .when(unsent, |d| {
                d.child(div().flex().flex_none().items_center().gap(px(3.)).text_color(c.accent_text).child(icon(Icon::Push, 10., c.accent_text)).child("sin enviar"))
            })
            .children(chips);
        row.children(tracks)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pl(px(15.0 + graph))
                    .pr(px(14.))
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(k.subject.to_string()))
                    .child(second),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    let items = s.commit_menu(i);
                    s.open_menu(e.position, items, cx);
                }),
            )
            .into_any_element()
    }

    fn commit_menu(&self, i: usize) -> Vec<Item> {
        let busy = self.core.app.busy.is_some();
        let Some((s, k)) = self.session().and_then(|s| Some((s, s.history.commits.get(i)?))) else { return Vec::new() };
        let (sha, merge) = (k.sha.to_string(), k.parents.len() > 1);
        let ok = !busy && s.status.pending.is_none();
        let mut v = vec![item("Copiar SHA", true, Cmd::CopyText(sha.clone()))];
        if let Some(w) = s.web.as_ref().filter(|_| !s.history.unpushed.contains(&k.sha)) {
            v.push(item("Ver en la web", true, Cmd::OpenUrl(format!("{w}/commit/{sha}"))));
        }
        v.push(Item::Line);
        v.push(item("Nueva rama desde aquí…", !busy, Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: Some(sha.clone()) }))));
        v.push(item("Crear etiqueta…", !busy, Cmd::Show(Box::new(Modal::Tag { name: String::new(), sha: sha.clone() }))));
        v.push(item("Aplicar en la rama actual", ok, Cmd::CherryPick(sha.clone(), merge)));
        if !s.history.incoming {
            v.push(Item::Line);
            if i == 0 && s.history.applied.is_empty() {
                v.push(item("Deshacer este commit", s.can_undo() && !busy, Cmd::UndoCommit));
            }
            v.push(item("Revertir con un commit nuevo", ok, Cmd::Revert(sha, merge)));
        }
        v
    }

    fn commit_file_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let Some(s) = self.session() else { return Vec::new() };
        let Some(d) = s.history.detail.clone() else { return Vec::new() };
        let mut out = Vec::with_capacity(range.len());
        for i in range.start..range.end.min(d.files.len()) {
            let f = &d.files[i];
            let on = s.history.file.as_ref() == Some(&f.path);
            let (letter, color, word) = badge(f.kind, &c);
            let warn = if !s.history.incoming {
                None
            } else if s.history.conflicts.as_ref().is_some_and(|x| x.contains(&f.path)) {
                Some(("Chocará", c.del))
            } else if is_touched(s, f) {
                Some(("La tienes modificada", c.accent_text))
            } else {
                None
            };
            let mut hint = f.orig.as_ref().map_or_else(|| f.path.clone(), |o| format!("{o}\n→ {}", f.path));
            if let Some((t, _)) = warn {
                hint += &format!("\n{t}");
            }
            let (path, other) = (f.path.clone(), f.path.clone());
            let incoming = s.history.incoming;
            out.push(
                div()
                    .h(px(FILE))
                    .px(px(6.))
                    .py(px(1.))
                    .child(
                        div()
                            .id(("archivo del commit", i))
                            .role(accesskit::Role::ListItem)
                            .aria_label(format!("{}, {word}", f.path))
                            .size_full()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .pl(px(11.))
                            .pr(px(8.))
                            .rounded(px(6.))
                            .when(on, |d| d.bg(c.select))
                            .when(!on, |d| d.hover(|s| s.bg(c.hover)))
                            .child(div().flex_none().w(px(10.)).text_center().text_size(px(11.5)).text_color(color).child(letter))
                            .child(name_and_dir(&c, &f.path, c.text))
                            .children(warn.map(|(_, w)| icon(Icon::Warn, 12., w)))
                            .child(counts(&c, f.added, f.deleted))
                            .tooltip(tip(hint))
                            .on_click(cx.listener(move |s, _, w, cx| s.send(Cmd::SelectCommitFile(path.clone()), w, cx)))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                    let mut items = Vec::new();
                                    if !incoming {
                                        items.push(item("Abrir en el editor", true, Cmd::OpenEditor(Some(other.clone()))));
                                    }
                                    items.push(item("Copiar ruta", true, Cmd::CopyText(other.clone())));
                                    s.open_menu(e.position, items, cx);
                                }),
                            ),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// Al centro: el mensaje del commit elegido y el diff de un archivo.
    pub fn history_center(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.core.app.busy.is_some();
        let Some(s) = self.session() else { return div().into_any_element() };
        let Some(d) = s.history.detail.clone().filter(|d| s.history.selected.as_deref() == Some(&d.sha)) else {
            return div().into_any_element();
        };
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let joint = d.sha == ALL;
        let stash = s.refs.stashes.iter().find(|x| x.sha == d.sha);
        let message = if let Some(t) = stash { t.name() } else if joint { "Todos los cambios juntos" } else { &d.message };
        let (title, rest) = message.split_once('\n').unwrap_or((message, ""));
        let line = div().flex().items_center().gap(px(8.)).text_color(c.dim);
        let line = if joint {
            let n = s.history.commits.len().saturating_sub(1);
            let t = if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
            line.child(format!("{t}, {} archivos", d.files.len()))
        } else if let Some(t) = stash {
            line.child(format!("Borrador guardado {}", ago(t.time)))
                .child(btn(c, "recuperar", Btn { text: "Recuperar cambios".into(), icon: None, kind: Kind::Primary, on: !busy }).when(!busy, |b| b.on_click(act(Cmd::StashPop(t.sha.clone())))))
                .child(btn(c, "eliminar", Btn { text: "Eliminar…".into(), icon: None, kind: Kind::Ghost, on: !busy }).when(!busy, |b| b.on_click(act(Cmd::Show(Box::new(Modal::drop_stash(t)))))))
        } else {
            let author = s.history.commits.iter().find(|k| *k.sha == *d.sha).map(|k| k.author.to_string());
            line.children(author).child(div().text_color(c.faint).child(d.when.clone())).child(
                div()
                    .id("sha")
                    .font_family(crate::style::MONO)
                    .text_size(px(12.))
                    .text_color(c.accent_text)
                    .child(d.sha[..d.sha.len().min(8)].to_owned())
                    .tooltip(tip("Copiar SHA completo"))
                    .on_click(act(Cmd::CopyText(d.sha.clone()))),
            )
        };
        let head = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(5.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(11.))
            .border_b_1()
            .border_color(c.line)
            .child(div().text_size(px(16.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
            .when(!rest.trim().is_empty(), |x| x.child(div().id("mensaje").max_h(px(96.)).overflow_y_scroll().text_color(c.dim).child(rest.trim().to_owned())))
            .child(line);
        let Some(f) = s.history.file.as_ref().and_then(|p| d.files.iter().find(|f| f.path == *p)).cloned() else {
            return div().size_full().flex().flex_col().child(head).child(empty(c, "Sin archivos cambiados", "")).into_any_element();
        };
        let bar = self.diff_header(c, &f.path, f.orig.as_deref(), f.kind, cx);
        let body = self.diff_body(c, false, window, cx);
        div().size_full().flex().flex_col().child(head).child(bar).child(body).into_any_element()
    }
}

/// Deja claro que es una vista previa, y qué pasaría al integrarla.
fn notice(c: &Colors, s: &Session) -> Div {
    let say = |t: String, color| div().text_size(px(12.)).text_color(color).child(t);
    let clash = match &s.history.conflicts {
        Some(x) if x.is_empty() => None,
        Some(x) if x.len() == 1 => Some(say("1 archivo chocará con tus commits al traer.".into(), c.del)),
        Some(x) => Some(say(format!("{} archivos chocarán con tus commits al traer.", x.len()), c.del)),
        None => Some(say("No se pudo comprobar si habrá conflictos.".into(), c.accent_text)),
    };
    let n = s.history.arriving.iter().filter(|f| is_touched(s, f)).count();
    let mine = (n > 0).then(|| {
        let t = if n == 1 { "1 archivo que llega".into() } else { format!("{n} archivos que llegan") };
        say(format!("Tienes cambios sin commit en {t}. Haz commit o guárdalos en borrador antes de traer."), c.accent_text)
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(4.))
        .px(px(14.))
        .pt(px(10.))
        .pb(px(8.))
        .child(say("Vista previa: nada de esto está todavía en tu código.".into(), c.dim))
        .children(clash)
        .children(mine)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn width_of(k: &Commit) -> u8 {
    let far = k.graph.edges.iter().map(|e| match *e {
        Track::Pass { lane, .. } | Track::In { lane, .. } | Track::Out { lane, .. } => lane + 1,
    });
    far.max().unwrap_or(1).max(k.graph.lane + 1)
}

fn draw_graph(w: &mut Window, b: Bounds<Pixels>, g: &ramal::git::history::Row, merge: bool, first: bool, c: &Colors, hole: Hsla) {
    let x = |lane: u8| b.left() + px(22.0 + f32::from(lane.min(MAX_LANES - 1)) * LANE);
    let color = |i: u8| c.lanes[i as usize % c.lanes.len()];
    let dot = point(x(g.lane), b.top() + px(15.));
    let mut line = |from: Point<Pixels>, to: Point<Pixels>, color: Hsla| {
        let mut p = PathBuilder::stroke(px(2.));
        p.move_to(from);
        if from.x == to.x {
            p.line_to(to);
        } else {
            let mid = (from.y + to.y) / 2.;
            p.cubic_bezier_to(to, point(from.x, mid), point(to.x, mid));
        }
        if let Ok(path) = p.build() {
            w.paint_path(path, color);
        }
    };
    for e in &g.edges {
        match *e {
            Track::Pass { lane, color: k } => line(point(x(lane), b.top()), point(x(lane), b.bottom()), color(k)),
            Track::In { lane, color: k } if !first => line(point(x(lane), b.top()), dot, color(k)),
            Track::In { .. } => {}
            Track::Out { lane, color: k } => line(dot, point(x(lane), b.bottom()), color(k)),
        }
    }
    let mut disc = |r: f32, color: Hsla| {
        let r = px(r);
        w.paint_quad(fill(Bounds::new(dot - point(r, r), size(r * 2., r * 2.)), color).corner_radii(r));
    };
    disc(5.5, hole);
    disc(4.5, color(g.color));
    // Una fusión se dibuja hueca, como una estación de transbordo.
    if merge {
        disc(2.5, hole);
    }
}
