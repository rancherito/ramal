//! Visor de diffs. Solo se arman las filas visibles.

use crate::menu::{Item, call};
use crate::sidebar::kind_chip;
use crate::style::{Btn, Colors, Kind, MONO, btn, counts, empty, icon_btn, tip};
use crate::Shell;
use gpui_kit::{prelude::*, *};
use ramal::git::diff::{Diff, LineKind, changed_span};
use ramal::git::status::FileKind;
use ramal::highlight::{self, Token};
use ramal::ui::Cmd;
use ramal::ui::diffview::{copy, target};
use ramal::ui::icons::Icon;
use ramal::ui::modals::Modal;
use ramal::ui::session::{DiffPane, Tab, divisible};
use std::ops::Range;
use std::sync::Arc;

const ROW: f32 = 19.0;
const FONT: f32 = 12.0;
/// Ancho de un carácter de la fuente fija a ese tamaño.
const CHAR: f32 = 7.23;
/// Más allá de esto la línea (código minificado) se corta al pintarla.
const MAX_CHARS: usize = 2000;
const BAR: f32 = 18.0;
const SIGN: f32 = 16.0;

#[derive(Default)]
pub struct View {
    scroll: Option<(usize, UniformListScrollHandle)>,
    /// Líneas marcadas con el mouse para copiar o descartar.
    sel: Option<(usize, usize)>,
    /// Arrastrando sobre los números: incluye (`true`) o excluye.
    painting: Option<(bool, usize)>,
    selecting: bool,
    /// Cuánto se desplazó el código hacia la derecha.
    x: f32,
}

impl View {
    pub fn release(&mut self) {
        (self.painting, self.selecting) = (None, false);
    }

    fn selection(&self) -> Option<Range<usize>> {
        self.sel.map(|(a, b)| a.min(b)..a.max(b) + 1)
    }

    /// Otro diff empieza arriba y sin nada marcado.
    fn handle(&mut self, d: &Arc<Diff>) -> UniformListScrollHandle {
        let id = Arc::as_ptr(d) as usize;
        if self.scroll.as_ref().is_none_or(|s| s.0 != id) {
            *self = Self { scroll: Some((id, UniformListScrollHandle::new())), ..Self::default() };
        }
        self.scroll.as_ref().unwrap().1.clone()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Bar,
    Numbers,
    Text,
}

impl Shell {
    fn pane(&self) -> Option<&DiffPane> {
        self.session().map(|s| if s.tab == Tab::Changes { &s.changes.pane } else { &s.history.pane })
    }

    pub fn diff_header(&self, c: &Colors, path: &str, orig: Option<&str>, kind: FileKind, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let sub = orig.map_or_else(|| dir.to_owned(), |o| format!("antes {o}"));
        let pane = self.pane();
        let lines = pane.is_some_and(|p| p.preview.is_none() && p.diff.as_ref().is_none_or(|d| !d.binary));
        let total = pane.and_then(|p| p.diff.as_ref()).map(|d| counts(c, Some(d.added), Some(d.deleted)));
        let (split, whole, spaces) = (app.cfg.split_diff, app.opts.whole_file, app.opts.ignore_space);
        let (ic, text) = if split { (Icon::Unified, "Ver en una columna") } else { (Icon::Split, "Ver en dos columnas") };
        let tools = lines.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .child(
                    btn(c, "espacios", Btn { text: "Ignorar espacios".into(), icon: None, kind: if spaces { Kind::On } else { Kind::Ghost }, on: true })
                        .h(px(24.))
                        .tooltip(tip(if spaces { "Volver a mostrar los cambios de espacios" } else { "Ocultar cambios que solo son de espacios" }))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.core.app.opts.ignore_space ^= true;
                            s.send(Cmd::ReloadDiff, w, cx);
                        })),
                )
                .child(icon_btn(c, "entero", Icon::Expand, "Mostrar el archivo entero", whole).on_click(cx.listener(|s, _, w, cx| {
                    s.core.app.opts.whole_file ^= true;
                    s.send(Cmd::ReloadDiff, w, cx);
                })))
                .child(icon_btn(c, "columnas", ic, text, false).on_click(cx.listener(|s, _, w, cx| {
                    s.core.app.cfg.split_diff ^= true;
                    s.send(Cmd::SaveConfig, w, cx);
                })))
        });
        div()
            .h(px(40.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .border_b_1()
            .border_color(c.line)
            .child(div().flex_none().max_w(relative(0.5)).truncate().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()))
            .children(kind_chip(c, kind))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(c.faint).child(sub))
            .children(total)
            .children(tools)
            .into_any_element()
    }

    pub fn diff_body(&mut self, c: &Colors, editable: bool, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let wrap = |e: Div| div().flex_1().min_h_0().child(e).into_any_element();
        let Some(pane) = self.pane() else { return div().into_any_element() };
        if let Some(e) = &pane.error {
            return wrap(empty(c, "No se pudo leer el diff", e.clone()));
        }
        if pane.preview.is_some() {
            return wrap(empty(c, "Vista previa", "Las imágenes, el audio y los videos no están en este experimento."));
        }
        let Some(d) = pane.diff.clone() else { return div().into_any_element() };
        if d.binary {
            return wrap(empty(c, "Archivo binario", ""));
        }
        if d.lines.is_empty() {
            let t = if d.header.contains("old mode") {
                "Solo cambiaron los permisos del archivo."
            } else if d.header.contains("rename from") {
                "Se movió sin cambiar su contenido."
            } else {
                "El archivo está vacío o sus cambios son solo de espacios."
            };
            return wrap(empty(c, "Sin líneas cambiadas", t));
        }
        let split = self.core.app.cfg.split_diff;
        let choose = editable
            && !self.core.app.opts.ignore_space
            && d.selectable()
            && self.session().and_then(|s| s.selected_file()).is_some_and(divisible);
        let handle = self.diff.handle(&d);
        let rows = if split { d.split.len() } else { d.lines.len() };
        let far = (d.max_chars as usize).min(MAX_CHARS) as f32 * CHAR;
        let e = d.clone();
        let list = uniform_list("diff", rows, cx.processor(move |s, r: Range<usize>, _, cx| s.diff_rows(&e, r, split, choose, cx)))
            .track_scroll(&handle)
            .size_full();
        div()
            .id("zona del diff")
            .role(accesskit::Role::Document)
            .aria_label("Diferencias")
            .flex_1()
            .min_h_0()
            .relative()
            .font_family(MONO)
            .text_size(px(FONT))
            .line_height(px(ROW))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                let by = e.delta.pixel_delta(px(ROW));
                if by.x.abs() > by.y.abs() {
                    s.diff.x = (s.diff.x - f32::from(by.x)).clamp(0.0, (far - 200.0).max(0.0));
                    cx.notify();
                }
            }))
            .child(list)
            // La raya que separa las columnas también donde ya no hay texto.
            .when(split, |x| x.child(div().absolute().top_0().bottom_0().left(relative(0.5)).w(px(1.)).bg(c.line)))
            .into_any_element()
    }

    fn diff_rows(&mut self, d: &Arc<Diff>, range: Range<usize>, split: bool, choose: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let last = d.lines.iter().rev().take(4000).map(|l| l.old.max(l.new)).max().unwrap_or(1).max(1);
        let nums = (last.ilog10() + 1).max(3) as f32 * 6.7 + 12.0;
        let sel = self.diff.selection().unwrap_or(0..0);
        let path = self.session().and_then(|s| s.changes.selected.clone()).unwrap_or_default();
        let one = |line: Option<u32>, side: usize, row: usize| {
            let Some(i) = line.map(|x| x as usize) else {
                return div().flex_1().min_w_0().h_full().bg(c.bg).into_any_element();
            };
            let included = !choose || self.session().is_some_and(|s| s.line_included(&path, i));
            self.diff_cell(&c, d, i, side, row, split, choose, included, sel.contains(&i), nums, cx)
        };
        range
            .map(|row| {
                let line = div().h(px(ROW)).w_full().flex();
                if split {
                    let Some(&(a, b)) = d.split.get(row) else { return line.into_any_element() };
                    line.child(one(a, 0, row)).child(one(b, 1, row)).into_any_element()
                } else {
                    line.child(one(Some(row as u32), 0, row)).into_any_element()
                }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn diff_cell(
        &self,
        c: &Colors,
        d: &Arc<Diff>,
        i: usize,
        side: usize,
        row: usize,
        split: bool,
        choose: bool,
        included: bool,
        selected: bool,
        nums: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = d.lines[i];
        let bar = if choose { BAR } else { 4.0 };
        let press = |zone: Zone| {
            let d = d.clone();
            cx.listener(move |s: &mut Self, e: &MouseDownEvent, w, cx| s.press(&d, i, zone, choose, e.modifiers.shift, w, cx))
        };
        let base = div()
            .id(("línea", row * 2 + side))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .overflow_hidden()
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) && s.edge.is_none() {
                    s.sweep(i, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, {
                let d = d.clone();
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    let items = s.line_menu(&d, i, choose);
                    s.open_menu(e.position, items, cx);
                })
            });
        if l.kind == LineKind::Hunk {
            let text = d.text(i);
            let place = text.splitn(3, "@@").nth(2).unwrap_or("").trim();
            let from = d.lines.get(i + 1).map_or(0, |n| n.new.max(n.old));
            let shown = if place.is_empty() { format!("Línea {from}") } else { format!("Línea {from}   {place}") };
            let gutter = bar + nums * if split { 1.0 } else { 2.0 } + SIGN;
            return base
                .bg(c.raised)
                .text_color(c.faint)
                .text_size(px(11.))
                .when(choose, |x| x.hover(|s| s.bg(c.hover)).on_mouse_down(MouseButton::Left, press(Zone::Bar)))
                .when(side == 0, |x| x.pl(px(gutter)).child(div().truncate().child(shown)))
                .into_any_element();
        }
        let change = d.is_change(i);
        let off = change && !included;
        let (bg, word, sign, tint) = match l.kind {
            LineKind::Add => (c.add_bg, c.add_word, "+", c.add),
            LineKind::Del => (c.del_bg, c.del_word, "−", c.del),
            _ => (transparent_black(), transparent_black(), "", c.faint),
        };
        let number = |n: u32| {
            div().w(px(nums)).flex_none().pr(px(6.)).text_right().text_size(px(11.)).text_color(if change { tint } else { c.faint }).child(if n > 0 { n.to_string() } else { String::new() })
        };
        let numbers = div()
            .id(("números", row * 2 + side))
            .flex()
            .flex_none()
            .on_mouse_down(MouseButton::Left, press(Zone::Numbers))
            .when(split, |x| x.child(number(if side == 0 { l.old } else { l.new })))
            .when(!split, |x| x.child(number(l.old)).child(number(l.new)));
        // Barra de inclusión: llena si la línea entra al commit.
        let mark = div().id(("barra", row * 2 + side)).w(px(bar)).h_full().flex().flex_none().items_center().justify_center().when(choose && change, |x| {
            x.cursor_pointer().on_mouse_down(MouseButton::Left, press(Zone::Bar)).child(
                div().w(px(5.)).h(px(ROW - 3.)).rounded(px(2.)).when(off, |y| y.border_1().border_color(c.faint)).when(!off, |y| y.bg(c.accent)),
            )
        });
        let full = d.text(i);
        let changed = d.pair(i).and_then(|o| changed_span(full, d.text(o)));
        let code = code(d, i, c, changed.map(|r| (r, word)), off);
        base.when(change, |x| x.bg(if off { bg.opacity(0.45) } else { bg }))
            .when(selected, |x| x.bg(c.accent.opacity(0.18)))
            .child(mark)
            .child(numbers)
            .child(div().w(px(SIGN)).flex_none().pl(px(4.)).text_color(tint).child(sign))
            .child(
                div()
                    .id(("código", row * 2 + side))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, press(Zone::Text))
                    .child(div().relative().left(px(-self.diff.x)).flex().gap(px(8.)).whitespace_nowrap().child(code).when(l.no_eol, |x| {
                        x.child(div().text_size(px(10.)).text_color(c.faint).child("sin salto final"))
                    })),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn press(&mut self, d: &Arc<Diff>, line: usize, zone: Zone, choose: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let path = self.session().and_then(|s| s.changes.selected.clone()).unwrap_or_default();
        match zone {
            Zone::Bar if choose => {
                let r = target(d, line);
                self.with_session(|s| {
                    let all = r.clone().filter(|&i| d.is_change(i)).all(|i| s.line_included(&path, i));
                    if !r.is_empty() {
                        s.include_lines(&path, r, !all);
                    }
                });
            }
            Zone::Numbers if choose && d.is_change(line) => {
                let on = !self.session().is_some_and(|s| s.line_included(&path, line));
                self.diff.painting = Some((on, line));
                self.with_session(|s| s.include_lines(&path, line..line + 1, on));
            }
            _ => {
                self.diff.sel = match self.diff.sel {
                    Some((a, _)) if shift => Some((a, line)),
                    _ => Some((line, line)),
                };
                self.diff.selecting = true;
            }
        }
        cx.notify();
    }

    /// El mouse pasó a otra línea con el botón pulsado.
    fn sweep(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some((on, last)) = self.diff.painting {
            if line == last {
                return;
            }
            let path = self.session().and_then(|s| s.changes.selected.clone()).unwrap_or_default();
            self.with_session(|s| s.include_lines(&path, last.min(line)..last.max(line) + 1, on));
            self.diff.painting = Some((on, line));
        } else if self.diff.selecting && let Some((_, b)) = &mut self.diff.sel {
            if *b == line {
                return;
            }
            *b = line;
        } else {
            return;
        }
        cx.notify();
    }

    fn line_menu(&mut self, d: &Arc<Diff>, line: usize, choose: bool) -> Vec<Item> {
        let mut r = match self.diff.selection() {
            Some(s) if s.contains(&line) => s,
            _ => target(d, line),
        };
        if r.is_empty() {
            r = line..line + 1;
        }
        self.diff.sel = Some((r.start, r.end - 1));
        let text = copy(d, r.clone());
        let mut v = vec![call("Copiar líneas", true, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))];
        if !choose {
            return v;
        }
        let path = self.session().and_then(|s| s.changes.selected.clone()).unwrap_or_default();
        let lines: Vec<usize> = r.clone().filter(|&i| d.is_change(i)).collect();
        let n = lines.len();
        let all = n > 0 && self.session().is_some_and(|s| lines.iter().all(|&i| s.line_included(&path, i)));
        let (span, at) = (r.clone(), path.clone());
        v.push(call(if all { "Quitar del commit" } else { "Incluir en el commit" }, n > 0, move |s, _, _| {
            s.with_session(|x| x.include_lines(&at, span.clone(), !all));
        }));
        v.push(Item::Line);
        let body = if n == 1 {
            format!("Se quitará esa línea de {path}. Queda una copia del archivo en la Papelera.")
        } else {
            format!("Se quitarán esas {n} líneas de {path}. Queda una copia del archivo en la Papelera.")
        };
        let flags: Vec<bool> = (0..d.lines.len()).map(|i| r.contains(&i) && d.is_change(i)).collect();
        let m = Modal::confirm("Descartar líneas", &body, "Descartar", Cmd::DiscardLines(path, flags));
        let t = if n == 1 { "Descartar línea…".to_owned() } else { format!("Descartar {n} líneas…") };
        v.push(crate::menu::danger(t, n > 0, Cmd::Show(Box::new(m))));
        v
    }
}

/// Junta los colores de sintaxis con el fondo de las palabras cambiadas.
fn code(d: &Diff, i: usize, c: &Colors, changed: Option<(Range<usize>, Hsla)>, off: bool) -> StyledText {
    let full = d.text(i).trim_end_matches('\r');
    let text = full.char_indices().nth(MAX_CHARS).map_or(full, |(n, _)| &full[..n]);
    let base = if off { c.dim } else { c.text };
    let mut out = String::with_capacity(text.len());
    let mut runs: Vec<TextRun> = Vec::new();
    let mut push = |r: Range<usize>, color: Hsla| {
        let r = r.start.min(text.len())..r.end.min(text.len());
        let mut part = |r: Range<usize>, bg: Option<Hsla>| {
            if r.is_empty() {
                return;
            }
            let start = out.len();
            for ch in text[r].chars() {
                if ch == '\t' { out.push_str("    ") } else { out.push(ch) }
            }
            runs.push(TextRun { len: out.len() - start, font: font(MONO), color, background_color: bg, underline: None, strikethrough: None });
        };
        match &changed {
            Some((k, bg)) if k.start < r.end && r.start < k.end => {
                let (a, b) = (k.start.max(r.start), k.end.min(r.end));
                part(r.start..a, None);
                part(a..b, Some(*bg));
                part(b..r.end, None);
            }
            _ => part(r, None),
        }
    };
    let mut at = 0;
    highlight::scan(d.lang, text, d.lines[i].in_comment, |r, t| {
        push(at..r.start, base);
        let color = match t {
            _ if off => c.dim,
            Token::Keyword | Token::Tag => c.keyword,
            Token::String => c.string,
            Token::Comment => c.comment,
            Token::Number => c.number,
            Token::Type => c.ty,
            Token::Function => c.function,
        };
        push(r.clone(), color);
        at = r.end;
    });
    push(at..text.len(), base);
    StyledText::new(out).with_runs(runs)
}
