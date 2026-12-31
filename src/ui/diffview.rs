//! Visor de diffs. Solo mide, colorea y pinta las filas visibles, así que un
//! diff de cien mil líneas cuesta lo mismo que uno de diez.

use super::theme::{Palette, pal};
use super::widgets::{self, mono};
use crate::git::diff::{Diff, LineKind, changed_span};
use crate::highlight::{self, Token};
use egui::text::LayoutJob;
use egui::{Color32, CursorIcon, Pos2, Rect, Role, Sense, Stroke, TextFormat, Ui, pos2, vec2};
use std::ops::Range;

const ROW: f32 = 19.0;
const FONT: f32 = 12.0;
/// Más allá de esto la línea (código minificado) se corta al pintarla.
const MAX_CHARS: usize = 2000;
const BAR: f32 = 18.0;
const SIGN: f32 = 16.0;

#[derive(Default)]
pub struct DiffView {
    /// Líneas marcadas con el mouse para copiar o descartar.
    sel: Option<(usize, usize)>,
    /// Arrastrando sobre los números: incluye (`true`) o excluye.
    painting: Option<(bool, usize)>,
    selecting: bool,
    menu: Range<usize>,
}

pub enum DiffEvent {
    Include(Range<usize>, bool),
    Discard(Range<usize>),
}

#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Bar,
    Numbers,
    Text,
}

struct Layout {
    split: bool,
    clip: Rect,
    origin: Pos2,
    num_w: f32,
    bar: f32,
    half: f32,
}

impl Layout {
    /// Borde izquierdo de un lado (0 u único, 1 derecho).
    fn left(&self, side: usize) -> f32 {
        self.clip.left() + side as f32 * self.half
    }
    fn width(&self) -> f32 {
        if self.split { self.half } else { self.clip.width() }
    }
    fn gutter(&self) -> f32 {
        self.bar + self.num_w * if self.split { 1.0 } else { 2.0 }
    }
    fn hit(&self, d: &Diff, p: Pos2) -> Option<(usize, Zone)> {
        let row = ((p.y - self.origin.y) / ROW).floor();
        if row < 0.0 {
            return None;
        }
        let row = row as usize;
        let side = usize::from(self.split && p.x > self.left(1));
        let line = if self.split {
            let r = d.split.get(row)?;
            (if side == 0 { r.0 } else { r.1 })? as usize
        } else {
            (row < d.lines.len()).then_some(row)?
        };
        let x = p.x - self.left(side);
        let zone = if x < self.bar {
            Zone::Bar
        } else if x < self.gutter() {
            Zone::Numbers
        } else {
            Zone::Text
        };
        Some((line, zone))
    }
}

impl DiffView {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn selection(&self) -> Option<Range<usize>> {
        self.sel.map(|(a, b)| a.min(b)..a.max(b) + 1)
    }

    /// `include` dice qué líneas entran al commit; `None` si es de solo lectura.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: egui::Id,
        d: &Diff,
        split: bool,
        include: Option<&dyn Fn(usize) -> bool>,
        out: &mut Vec<DiffEvent>,
    ) {
        let font = mono(FONT);
        let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let last = d.lines.iter().rev().take(4000).map(|l| l.old.max(l.new)).max().unwrap_or(1).max(1);
        let num_w = (last.ilog10() + 1).max(3) as f32 * cw + 12.0;
        let rows = if split { d.split.len() } else { d.lines.len() };
        let text_w = (d.max_chars as usize).min(MAX_CHARS) as f32 * cw + 40.0;
        let bar = if include.is_some() { BAR } else { 4.0 };

        egui::ScrollArea::both().id_salt(id).auto_shrink(false).show_viewport(ui, |ui, view| {
            let clip = ui.clip_rect();
            let half = (view.width() / 2.0).floor();
            let mut lay = Layout { split, clip, origin: ui.max_rect().min, num_w, bar, half };
            lay.clip.set_width(view.width());
            let gutter = lay.gutter();
            let content_w = if split { view.width() + (gutter + SIGN + text_w - half).max(0.0) } else { gutter + SIGN + text_w };
            ui.set_min_size(vec2(content_w.max(view.width()), rows as f32 * ROW + 24.0));

            // El borde izquierdo queda libre para arrastrar el ancho del panel lateral.
            let hands = Rect::from_min_max(clip.min + vec2(5.0, 0.0), clip.max);
            let resp = ui.interact(hands, id.with("lineas"), Sense::click_and_drag());
            widgets::label(&resp, Role::Document, "Diferencias");
            self.input(ui, &resp, d, &lay, include, out);

            let first = (view.top() / ROW).floor().max(0.0) as usize;
            let end = ((view.bottom() / ROW).ceil() as usize).min(rows);
            let hover = resp.hover_pos().and_then(|p| lay.hit(d, p));
            let hover_block = match hover {
                Some((l, Zone::Bar)) if include.is_some() => target(d, l),
                Some((l, Zone::Numbers)) if include.is_some() && d.is_change(l) => l..l + 1,
                _ => 0..0,
            };
            if !hover_block.is_empty() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let sel = self.selection().unwrap_or(0..0);
            let scroll_x = view.left();
            for row in first..end {
                let y = lay.origin.y + row as f32 * ROW;
                let sides: [(usize, Option<usize>); 2] = if split {
                    let (a, b) = d.split[row];
                    [(0, a.map(|x| x as usize)), (1, b.map(|x| x as usize))]
                } else {
                    [(0, Some(row)), (9, None)]
                };
                for (side, line) in sides {
                    if side == 9 {
                        continue;
                    }
                    let area = Rect::from_min_size(pos2(lay.left(side), y), vec2(lay.width(), ROW));
                    let mark = Marks {
                        included: line.and_then(|l| include.map(|f| f(l))),
                        hover: line.is_some_and(|l| hover_block.contains(&l)),
                        selected: line.is_some_and(|l| sel.contains(&l)),
                    };
                    paint(ui, d, line, area, &lay, side, scroll_x, &mark, include.is_some());
                }
            }
            if split {
                ui.painter().vline(lay.left(1), clip.y_range(), Stroke::new(1.0, pal(ui).line));
            }
        });
    }

    fn input(
        &mut self,
        ui: &Ui,
        resp: &egui::Response,
        d: &Diff,
        lay: &Layout,
        include: Option<&dyn Fn(usize) -> bool>,
        out: &mut Vec<DiffEvent>,
    ) {
        let at = resp.interact_pointer_pos().and_then(|p| lay.hit(d, p));
        let pressed = ui.input(|i| i.pointer.primary_pressed()) && resp.is_pointer_button_down_on();
        if pressed && let Some((line, zone)) = at {
            match (zone, include) {
                (Zone::Bar, Some(inc)) => {
                    let r = target(d, line);
                    let all = r.clone().filter(|&i| d.is_change(i)).all(inc);
                    if !r.is_empty() {
                        out.push(DiffEvent::Include(r, !all));
                    }
                }
                (Zone::Numbers, Some(inc)) if d.is_change(line) => {
                    let on = !inc(line);
                    self.painting = Some((on, line));
                    out.push(DiffEvent::Include(line..line + 1, on));
                }
                _ => {
                    let extend = ui.input(|i| i.modifiers.shift);
                    self.sel = match self.sel {
                        Some((a, _)) if extend => Some((a, line)),
                        _ => Some((line, line)),
                    };
                    self.selecting = true;
                }
            }
        } else if resp.dragged()
            && let Some((line, _)) = at
        {
            if let Some((on, last)) = self.painting {
                if line != last {
                    out.push(DiffEvent::Include(last.min(line)..last.max(line) + 1, on));
                    self.painting = Some((on, line));
                }
            } else if self.selecting && let Some((_, b)) = &mut self.sel {
                *b = line;
            }
        }
        if ui.input(|i| i.pointer.primary_released()) {
            (self.painting, self.selecting) = (None, false);
        }
        if resp.secondary_clicked()
            && let Some((line, _)) = resp.interact_pointer_pos().and_then(|p| lay.hit(d, p))
        {
            self.menu = match self.selection() {
                Some(s) if s.contains(&line) => s,
                _ => target(d, line),
            };
            if self.menu.is_empty() {
                self.menu = line..line + 1;
            }
            self.sel = Some((self.menu.start, self.menu.end - 1));
        }
        let r = self.menu.clone();
        if r.end <= d.lines.len() {
            resp.context_menu(|ui| {
                let changes = r.clone().filter(|&i| d.is_change(i)).count();
                if widgets::row_item(ui, "Copiar líneas", "⌘C", !r.is_empty(), false) {
                    ui.ctx().copy_text(copy(d, r.clone()));
                }
                if let Some(inc) = include {
                    let all = changes > 0 && r.clone().filter(|&i| d.is_change(i)).all(inc);
                    let verb = if all { "Quitar del commit" } else { "Incluir en el commit" };
                    if widgets::item(ui, verb, changes > 0) {
                        out.push(DiffEvent::Include(r.clone(), !all));
                    }
                    widgets::separator(ui);
                    let text = if changes == 1 { "Descartar línea…".into() } else { format!("Descartar {changes} líneas…") };
                    if widgets::danger_item(ui, &text, changes > 0) {
                        out.push(DiffEvent::Discard(r.clone()));
                    }
                }
            });
        }
        // El sistema entrega ⌘C como evento de copia, no como tecla.
        let typing = ui.ctx().memory(|m| m.focused()).is_some_and(|f| f != resp.id);
        if !typing
            && let Some(s) = self.selection()
            && s.end <= d.lines.len()
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
        {
            ui.ctx().copy_text(copy(d, s));
        }
    }
}

/// Lo que abarca un clic en la barra: el bloque, o el hunk si es su cabecera.
pub fn target(d: &Diff, line: usize) -> Range<usize> {
    if d.lines[line].kind == LineKind::Hunk { d.hunk(line) } else { d.block(line) }
}

pub fn copy(d: &Diff, r: Range<usize>) -> String {
    let lines: Vec<&str> = r.filter(|&i| d.lines[i].kind != LineKind::Hunk).map(|i| d.text(i)).collect();
    lines.join("\n")
}

struct Marks {
    included: Option<bool>,
    hover: bool,
    selected: bool,
}

#[allow(clippy::too_many_arguments)]
fn paint(ui: &Ui, d: &Diff, line: Option<usize>, area: Rect, lay: &Layout, side: usize, scroll_x: f32, m: &Marks, selectable: bool) {
    let p = pal(ui);
    let paint = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let Some(i) = line else {
        paint.rect_filled(area, 0.0, p.bg);
        return;
    };
    let l = d.lines[i];
    let mid = area.center().y;
    if l.kind == LineKind::Hunk {
        paint.rect_filled(area, 0.0, p.raised);
        if m.hover {
            paint.rect_filled(area, 0.0, p.hover);
        }
        if side == 0 {
            let text = d.text(i);
            let place = text.splitn(3, "@@").nth(2).unwrap_or("").trim();
            let from = d.lines.get(i + 1).map_or(0, |n| n.new.max(n.old));
            let x = area.left() + lay.gutter() + SIGN;
            let shown = if place.is_empty() { format!("Línea {from}") } else { format!("Línea {from}   {place}") };
            let g = paint.layout_no_wrap(shown, mono(11.0), p.faint);
            paint.galley(pos2(x, mid - g.size().y / 2.0), g, p.faint);
        }
        return;
    }
    let (bg, word, sign, tint) = match l.kind {
        LineKind::Add => (p.add_bg, p.add_word, "+", p.add),
        LineKind::Del => (p.del_bg, p.del_word, "−", p.del),
        _ => (Color32::TRANSPARENT, Color32::TRANSPARENT, "", p.faint),
    };
    let off = m.included == Some(false) && d.is_change(i);
    let bg = if off { bg.gamma_multiply(0.45) } else { bg };
    paint.rect_filled(area, 0.0, bg);
    if m.selected {
        paint.rect_filled(area, 0.0, p.accent.gamma_multiply(0.18));
    }

    // Barra de inclusión: llena si la línea entra al commit.
    if selectable && d.is_change(i) {
        let r = Rect::from_center_size(pos2(area.left() + BAR / 2.0, mid), vec2(if m.hover { 8.0 } else { 5.0 }, ROW - 3.0));
        if off {
            paint.rect_stroke(r, 2.0, Stroke::new(1.0, if m.hover { p.accent } else { p.faint }), egui::StrokeKind::Inside);
        } else {
            paint.rect_filled(r, 2.0, p.accent);
        }
    }
    let number = |n: u32, right: f32| {
        if n > 0 {
            let c = if m.hover { p.text } else if d.is_change(i) { tint } else { p.faint };
            paint.text(pos2(right - 6.0, mid), egui::Align2::RIGHT_CENTER, n, mono(11.0), c);
        }
    };
    let x0 = area.left() + lay.bar;
    if lay.split {
        number(if side == 0 { l.old } else { l.new }, x0 + lay.num_w);
    } else {
        number(l.old, x0 + lay.num_w);
        number(l.new, x0 + 2.0 * lay.num_w);
    }

    let text_x = area.left() + lay.gutter();
    let clip = Rect::from_min_max(pos2(text_x, area.top()), area.max).intersect(ui.clip_rect());
    let paint = ui.painter().with_clip_rect(clip);
    if !sign.is_empty() {
        paint.text(pos2(text_x + 4.0 - scroll_x, mid), egui::Align2::LEFT_CENTER, sign, mono(FONT), tint);
    }
    let full = d.text(i);
    let changed = d.pair(i).and_then(|o| changed_span(full, d.text(o)));
    let job = code_job(d, i, p, changed.map(|r| (r, word)), off);
    let g = paint.layout_job(job);
    let end = text_x + SIGN - scroll_x + g.size().x;
    paint.galley(pos2(text_x + SIGN - scroll_x, mid - g.size().y / 2.0), g, p.text);
    if l.no_eol {
        paint.text(pos2(end + 8.0, mid), egui::Align2::LEFT_CENTER, "sin salto final", mono(10.0), p.faint);
    }
}

fn token_color(p: &Palette, t: Token) -> Color32 {
    match t {
        Token::Keyword | Token::Tag => p.keyword,
        Token::String => p.string,
        Token::Comment => p.comment,
        Token::Number => p.number,
        Token::Type => p.ty,
        Token::Function => p.function,
    }
}

/// Junta los colores de sintaxis con el fondo de las palabras cambiadas.
fn code_job(d: &Diff, i: usize, p: &Palette, changed: Option<(Range<usize>, Color32)>, off: bool) -> LayoutJob {
    let full = d.text(i).trim_end_matches('\r');
    let text = match full.char_indices().nth(MAX_CHARS) {
        Some((n, _)) => &full[..n],
        None => full,
    };
    let mut job = LayoutJob { break_on_newline: false, ..Default::default() };
    job.wrap.max_width = f32::INFINITY;
    let base = if off { p.dim } else { p.text };
    let mut push = |r: Range<usize>, color: Color32| {
        let r = r.start.min(text.len())..r.end.min(text.len());
        if r.is_empty() {
            return;
        }
        let mut section = |r: Range<usize>, bg: Color32| {
            if !r.is_empty() {
                job.append(&text[r], 0.0, TextFormat { font_id: mono(FONT), color, background: bg, ..Default::default() });
            }
        };
        match &changed {
            Some((c, bg)) if c.start < r.end && r.start < c.end => {
                let (a, b) = (c.start.max(r.start), c.end.min(r.end));
                section(r.start..a, Color32::TRANSPARENT);
                section(a..b, *bg);
                section(b..r.end, Color32::TRANSPARENT);
            }
            _ => section(r, Color32::TRANSPARENT),
        }
    };
    let mut at = 0;
    highlight::scan(d.lang, text, d.lines[i].in_comment, |r, t| {
        push(at..r.start, base);
        push(r.clone(), if off { p.dim } else { token_color(p, t) });
        at = r.end;
    });
    push(at..text.len(), base);
    job
}
