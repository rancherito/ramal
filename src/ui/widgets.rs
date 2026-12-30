//! Controles propios, pequeños y compartidos por toda la interfaz.

use super::icons::{self, Icon};
use super::theme::{self, REGULAR, SEMIBOLD, pal};
use egui::text::LayoutJob;
use egui::{Align2, Color32, FontId, Galley, Pos2, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::sync::Arc;

/// Texto de una línea que se recorta con «…» al llegar a `max`.
pub fn galley(ui: &Ui, text: &str, size: f32, weight: f32, color: Color32, max: f32) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), theme::fmt(size, weight, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(max.max(0.0));
    ui.painter().layout_job(job)
}

#[allow(clippy::too_many_arguments)]
/// Pinta texto centrado en vertical sobre `y` y devuelve dónde termina.
pub fn text_at(ui: &Ui, x: f32, y: f32, text: &str, size: f32, weight: f32, color: Color32, max: f32) -> f32 {
    if max < 8.0 || text.is_empty() {
        return x;
    }
    let g = galley(ui, text, size, weight, color, max);
    let w = g.size().x;
    ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, color);
    x + w
}

/// Ruta que, si no cabe, pierde el principio: lo que la distingue está al final.
pub fn path_galley(ui: &Ui, path: &str, size: f32, color: Color32, max: f32) -> Arc<Galley> {
    let whole = |t: &str| galley(ui, t, size, REGULAR, color, f32::INFINITY);
    let g = whole(path);
    if g.size().x <= max {
        return g;
    }
    let cut = path.match_indices('/').skip(1).map(|(i, _)| whole(&format!("…{}", &path[i..])));
    cut.into_iter().find(|g| g.size().x <= max).unwrap_or_else(|| galley(ui, path, size, REGULAR, color, max))
}

/// Título de un grupo que se abre y se cierra. Devuelve dónde quedó.
pub fn group(ui: &mut Ui, title: &str, n: usize, open: bool, height: f32) -> (Rect, Response) {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    label(&resp, Role::DisclosureTriangle, title);
    let y = rect.center().y + 2.0;
    icons::draw(ui.painter(), pos2(rect.left() + 22.0, y + 1.0), 9.0, if open { Icon::Down } else { Icon::Right }, p.faint);
    let c = if resp.hovered() { p.text } else { p.dim };
    let x = text_at(ui, rect.left() + 38.0, y, title, 11.5, SEMIBOLD, c, rect.width() - 90.0);
    text_at(ui, x + 6.0, y, &n.to_string(), 11.5, REGULAR, p.faint, 40.0);
    (rect, resp)
}

pub fn label(resp: &Response, role: Role, text: &str) {
    resp.widget_info(|| WidgetInfo::labeled(role, resp.enabled(), text));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Normal,
    /// Una opción encendida: se nota sin competir con la acción principal.
    On,
    Ghost,
    Danger,
}

pub struct Btn<'a> {
    text: &'a str,
    icon: Option<Icon>,
    kind: Kind,
    enabled: bool,
    width: Option<f32>,
    height: f32,
    progress: Option<f32>,
}

impl<'a> Btn<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, icon: None, kind: Kind::Normal, enabled: true, width: None, height: 28.0, progress: None }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn kind(mut self, k: Kind) -> Self {
        self.kind = k;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    /// Rellena el botón de izquierda a derecha.
    pub fn progress(mut self, p: Option<f32>) -> Self {
        self.progress = p;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let p = pal(ui);
        let (fill, fg, line) = match self.kind {
            // Apagado no lleva color: un ámbar opaco parece un error, no una espera.
            _ if !self.enabled && self.progress.is_none() => (p.raised, p.dim, p.line),
            Kind::Normal => (p.raised, p.text, p.line),
            Kind::On => (p.select, p.accent_text, p.select),
            Kind::Ghost => (Color32::TRANSPARENT, p.dim, Color32::TRANSPARENT),
            Kind::Danger => (p.del_bg, p.del, p.del_word),
            Kind::Primary => (p.accent, p.on_accent, p.accent),
        };
        let weight = if self.kind == Kind::Primary { SEMIBOLD } else { 500.0 };
        let icon_w = if self.icon.is_some() { 14.0 + if self.text.is_empty() { 0.0 } else { 6.0 } } else { 0.0 };
        let pad = if self.text.is_empty() { 7.0 } else { 11.0 };
        let max = self.width.map_or(400.0, |w| w - 2.0 * pad - icon_w);
        let g = galley(ui, self.text, 13.0, weight, fg, max);
        let w = self.width.unwrap_or(g.size().x + icon_w + 2.0 * pad);
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(w, self.height), sense);
        label(&resp, Role::Button, self.text);
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let mut paint = ui.painter().clone();
        if !self.enabled {
            paint.multiply_opacity(0.7);
        }
        let hot = self.enabled && (resp.hovered() || resp.has_focus());
        let down = self.enabled && resp.is_pointer_button_down_on();
        let fill = match (self.kind, down, hot) {
            (Kind::Ghost, _, true) => p.hover,
            (_, true, _) => fill.lerp_to_gamma(p.text, 0.14),
            (_, _, true) => fill.lerp_to_gamma(p.text, 0.07),
            _ => fill,
        };
        paint.rect(rect, 7.0, fill, Stroke::new(1.0, if resp.has_focus() { p.accent } else { line }), StrokeKind::Inside);
        if let Some(f) = self.progress {
            let mut r = rect.shrink(1.0);
            r.set_width(r.width() * f);
            paint.rect_filled(r, 6.0, p.accent.gamma_multiply(0.35));
        }
        let mut x = rect.center().x - (g.size().x + icon_w) / 2.0;
        if let Some(i) = self.icon {
            icons::draw(&paint, pos2(x + 7.0, rect.center().y), 14.0, i, fg);
            x += icon_w;
        }
        paint.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
        resp
    }
}

/// Botón cuadrado de solo ícono; `tip` es también su nombre accesible.
pub fn icon_btn(ui: &mut Ui, icon: Icon, tip: &str, on: bool) -> Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    label(&resp, Role::Button, tip);
    if on || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 6.0, if on { p.select } else { p.hover });
    }
    let color = if on { p.accent_text } else if resp.hovered() { p.text } else { p.dim };
    icons::draw(ui.painter(), rect.center(), 15.0, icon, color);
    resp.on_hover_text(tip)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tri {
    Off,
    Some,
    On,
}

pub fn paint_check(ui: &Ui, center: Pos2, size: f32, state: Tri, hot: bool) {
    let p = pal(ui);
    let r = Rect::from_center_size(center, vec2(size, size));
    // Una lista entera marcada no debe competir con la acción principal.
    let on = state != Tri::Off;
    let line = if on { p.accent.gamma_multiply(0.6) } else if hot { p.dim } else { p.faint };
    ui.painter().rect(r, 4.0, if on { p.select } else { p.bg }, Stroke::new(1.0, line), StrokeKind::Inside);
    match state {
        Tri::On => icons::draw(ui.painter(), center, size * 0.76, Icon::Check, p.accent_text),
        Tri::Some => icons::draw(ui.painter(), center, size * 0.76, Icon::Dash, p.accent_text),
        Tri::Off => {}
    }
}

/// Casilla con texto.
pub fn check(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let p = pal(ui);
    let g = galley(ui, text, 13.0, REGULAR, p.text, 460.0);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(g.size().x + 24.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let state = *on;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, state, text));
    paint_check(ui, pos2(rect.left() + 8.0, rect.center().y), 15.0, if *on { Tri::On } else { Tri::Off }, resp.hovered());
    ui.painter().galley(pos2(rect.left() + 24.0, rect.center().y - g.size().y / 2.0), g, p.text);
    resp
}

/// Fila señalada con el teclado. No se confunde con la que está abierta.
pub fn cursor(ui: &Ui, r: Rect) {
    let p = pal(ui);
    ui.painter().rect(r, 6.0, Color32::TRANSPARENT, Stroke::new(1.0, p.accent.gamma_multiply(0.7)), StrokeKind::Inside);
}

/// Selector de opciones en una sola pieza.
pub fn segmented(ui: &mut Ui, id: &str, current: usize, items: &[(&str, Option<usize>)]) -> Option<usize> {
    let p = pal(ui);
    let galleys: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, (t, n))| {
            let on = i == current;
            let mut job = LayoutJob::single_section((*t).to_owned(), theme::fmt(13.0, if on { SEMIBOLD } else { 500.0 }, if on { p.text } else { p.dim }));
            if let Some(n) = n.filter(|n| *n > 0) {
                let small = theme::fmt(11.5, SEMIBOLD, if on { p.accent_text } else { p.faint });
                job.append(&n.to_string(), 7.0, egui::TextFormat { valign: egui::Align::Center, ..small });
            }
            ui.painter().layout_job(job)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 24.0).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 4.0, 30.0), Sense::hover());
    ui.painter().rect(rect, 8.0, p.bg, Stroke::new(1.0, p.line), StrokeKind::Inside);
    let mut x = rect.left() + 2.0;
    let mut out = None;
    for (i, g) in galleys.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(widths[i], 26.0));
        x += widths[i];
        let resp = ui.interact(r, ui.scope_id().with((id, i)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, i == current, items[i].0));
        if i == current {
            ui.painter().rect(r, 6.0, p.raised, Stroke::new(1.0, p.line), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 6.0, p.hover);
        }
        ui.painter().galley(r.center() - g.size() / 2.0, g, p.text);
        if resp.clicked() {
            out = Some(i);
        }
    }
    out
}

/// Pestañas a todo el ancho, con la elegida subrayada.
pub fn tabs(ui: &mut Ui, id: &str, current: usize, items: &[(&str, Option<usize>)]) -> Option<usize> {
    let p = pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let w = rect.width() / items.len() as f32;
    let mut out = None;
    for (i, (text, n)) in items.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, rect.height()));
        let resp = ui.interact(r, ui.scope_id().with((id, i)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, i == current, *text));
        let on = i == current;
        let color = if on || resp.hovered() || resp.has_focus() { p.text } else { p.dim };
        let mut job = LayoutJob::single_section((*text).to_owned(), theme::fmt(13.0, if on { SEMIBOLD } else { 460.0 }, color));
        if let Some(n) = n.filter(|n| *n > 0) {
            let small = theme::fmt(11.5, 520.0, p.faint);
            job.append(&n.to_string(), 6.0, egui::TextFormat { valign: egui::Align::Center, ..small });
        }
        let g = ui.painter().layout_job(job);
        let size = g.size();
        ui.painter().galley(r.center() - size / 2.0, g, color);
        if on {
            let half = size.x / 2.0 + 6.0;
            let bar = Rect::from_min_max(pos2(r.center().x - half, r.bottom() - 2.0), pos2(r.center().x + half, r.bottom()));
            ui.painter().rect_filled(bar, 1.0, p.accent);
        }
        if resp.clicked() {
            out = Some(i);
        }
    }
    out
}

pub fn chip(ui: &Ui, x: f32, y: f32, text: &str, color: Color32, max: f32) -> f32 {
    if max < 30.0 {
        return x;
    }
    let g = galley(ui, text, 11.0, 560.0, color, max - 12.0);
    let r = Rect::from_min_size(pos2(x, y - 8.5), vec2(g.size().x + 12.0, 17.0));
    ui.painter().rect_filled(r, 5.0, color.gamma_multiply(0.16));
    ui.painter().galley(pos2(x + 6.0, y - g.size().y / 2.0), g, color);
    r.right() + 5.0
}

/// Nombre accesible de un campo de texto: el texto de ayuda no cuenta como tal.
pub fn name_field(ui: &Ui, r: &Response, name: &str) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name.to_owned()));
}

/// Campo de búsqueda con lupa.
pub fn search(ui: &mut Ui, id: egui::Id, text: &mut String, hint: &str) -> Response {
    let p = pal(ui);
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(hint.to_owned())
            .desired_width(f32::INFINITY)
            .margin(egui::Margin { left: 26, right: 24, top: 5, bottom: 5 }),
    );
    name_field(ui, &r, hint);
    icons::draw(ui.painter(), pos2(r.rect.left() + 13.0, r.rect.center().y), 12.0, Icon::Search, p.faint);
    clearable(ui, r, id, text)
}

/// Filtro de una lista: una fila más de ella, sin caja.
pub fn filter(ui: &mut Ui, id: egui::Id, text: &mut String, hint: &str) -> Response {
    let p = pal(ui);
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(hint.to_owned())
            .desired_width(f32::INFINITY)
            .frame(egui::Frame::new().inner_margin(egui::Margin { left: 38, right: 34, top: 11, bottom: 11 })),
    );
    name_field(ui, &r, hint);
    let color = if r.has_focus() { p.accent_text } else { p.faint };
    icons::draw(ui.painter(), pos2(r.rect.left() + 22.0, r.rect.center().y), 13.0, Icon::Search, color);
    ui.painter().hline(r.rect.x_range(), r.rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    clearable(ui, r, id, text)
}

/// Márgenes de la barra de acciones al pie de una lista.
pub fn foot() -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin { left: 9, right: 9, top: 8, bottom: 8 })
}

/// Agrega a un campo el botón de borrar lo escrito.
fn clearable(ui: &Ui, r: Response, id: egui::Id, text: &mut String) -> Response {
    let p = pal(ui);
    if text.is_empty() {
        return r;
    }
    let at = Rect::from_center_size(pos2(r.rect.right() - 13.0, r.rect.center().y), vec2(20.0, 20.0));
    let clear = ui.interact(at, id.with("borrar"), Sense::click());
    label(&clear, Role::Button, "Borrar el filtro");
    icons::draw(ui.painter(), at.center(), 11.0, Icon::Close, if clear.hovered() { p.text } else { p.faint });
    // Escape suelta el campo; con algo escrito, además lo borra.
    let esc = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
    if clear.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || esc {
        text.clear();
        let mut r = r;
        r.mark_changed();
        return r;
    }
    r
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Mensaje centrado para una zona sin contenido.
pub fn empty(ui: &Ui, rect: Rect, title: &str, body: &str) {
    let p = pal(ui);
    let c = rect.center();
    ui.painter().text(c - vec2(0.0, 10.0), Align2::CENTER_CENTER, title, FontId::proportional(15.0), p.dim);
    if !body.is_empty() {
        let mut job = LayoutJob::simple(body.to_owned(), FontId::proportional(12.5), p.faint, (rect.width() - 40.0).clamp(60.0, 380.0));
        job.halign = egui::Align::Center;
        let g = ui.painter().layout_job(job);
        ui.painter().galley(c + vec2(0.0, 6.0), g, p.faint);
    }
}

/// Opción de menú. Cierra el menú al elegirla.
pub fn item(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    row_item(ui, text, "", enabled, false)
}

pub fn danger_item(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    row_item(ui, text, "", enabled, true)
}

pub fn row_item(ui: &mut Ui, text: &str, keys: &str, enabled: bool, danger: bool) -> bool {
    let p = pal(ui);
    ui.spacing_mut().item_spacing.y = 1.0;
    let color = if !enabled { p.faint } else if danger { p.del } else { p.text };
    let g = galley(ui, text, 13.0, REGULAR, color, 340.0);
    let k = galley(ui, keys, 11.5, REGULAR, p.faint, 100.0);
    let kw = if keys.is_empty() { 0.0 } else { k.size().x + 24.0 };
    let w = ui.available_width().max(g.size().x + kw + 20.0).max(190.0);
    let w = if ui.is_sizing_pass() { g.size().x + kw + 20.0 } else { w };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    label(&resp, Role::MenuItem, text);
    if enabled && (resp.hovered() || resp.has_focus()) {
        ui.painter().rect_filled(rect, 5.0, if danger { p.del_bg } else { p.hover });
    }
    ui.painter().galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, color);
    if !keys.is_empty() {
        ui.painter().galley(pos2(rect.right() - 10.0 - k.size().x, rect.center().y - k.size().y / 2.0), k, p.faint);
    }
    let hit = resp.clicked();
    if hit {
        ui.close();
    }
    hit
}

pub fn separator(ui: &mut Ui) {
    // Al medir el menú no pide ancho: lo definen las opciones.
    let w = if ui.is_sizing_pass() { 0.0 } else { ui.available_width() };
    let (r, _) = ui.allocate_exact_size(vec2(w, 7.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, pal(ui).line));
}

pub fn ago(secs: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match now - secs {
        i64::MIN..60 => "ahora".into(),
        d @ 60..3600 => format!("hace {} min", d / 60),
        d @ 3600..86_400 => format!("hace {} h", d / 3600),
        d @ 86_400..172_800 => format!("hace {} día", d / 86_400),
        d => format!("hace {} días", d / 86_400),
    }
}

pub fn bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}
