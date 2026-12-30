//! Vista previa de imágenes y Markdown.

use super::icons::{self, Icon};
use super::session::DiffPane;
use super::theme::{Palette, REGULAR, SEMIBOLD, fmt, pal};
use super::widgets::{self, mono};
use crate::engine::{DiffKey, Loaded};
use crate::git::diff::{self, Options};
use crate::markdown::{self, Change, Inline, Kind, Marker, Row};
use crate::av::{self, Player};
use crate::media::{self, Clip, ClipSide, Picture, Side};
use egui::text::LayoutJob;
use egui::{
    Align2, Color32, ColorImage, CursorIcon, FontId, Galley, Id, Pos2, Rect, Sense, Stroke, TextFormat, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Doc {
    pub rows: Vec<Row>,
    /// Imágenes citadas, por su dirección en el texto.
    pub pictures: HashMap<String, Side>,
}

pub enum Media {
    Images { old: Side, new: Side },
    Clips { video: bool, old: ClipSide, new: ClipSide },
    Markdown(Doc),
}

/// Lo que hay en pantalla. Las texturas se liberan al cambiar de archivo.
pub struct Preview {
    pub media: Media,
    /// Identifica el contenido: si no cambia, no se vuelve a decodificar.
    pub stamp: u64,
    textures: HashMap<String, TextureHandle>,
    slide: Option<f32>,
    /// Qué versión suena, y su reproductor.
    player: Option<(&'static str, Player)>,
    /// Dónde empieza cada fila del documento, para el ancho indicado.
    tops: Vec<f32>,
    columns: HashMap<usize, Vec<f32>>,
    width: f32,
}

impl Preview {
    pub fn new(media: Media, stamp: u64) -> Self {
        Self { media, stamp, textures: HashMap::new(), slide: None, player: None, tops: Vec::new(), columns: HashMap::new(), width: 0.0 }
    }

    pub fn show(&mut self, ui: &mut Ui, id: Id) {
        match &self.media {
            Media::Images { old, new } => images(ui, id, old, new, &mut self.textures, &mut self.slide),
            Media::Clips { video: true, old, new } => videos(ui, id, old, new, &mut self.textures),
            Media::Clips { old, new, .. } => audios(ui, id, old, new, &mut self.player),
            Media::Markdown(_) => self.document(ui, id),
        }
    }

    pub fn hush(&self) {
        if let Some((_, p)) = &self.player {
            p.pause();
        }
    }

    fn document(&mut self, ui: &mut Ui, id: Id) {
        let Media::Markdown(doc) = &self.media else { return };
        if doc.rows.is_empty() {
            let r = ui.available_rect_before_wrap();
            widgets::empty(ui, r, "El documento está vacío", "");
            return;
        }
        // Renglones de más de ~100 letras cansan la vista.
        let width = (ui.available_width() - 56.0).clamp(120.0, 820.0);
        if (width - self.width).abs() > 0.5 {
            self.width = width;
            self.columns = columns(ui, &doc.rows, width);
            let mut y = 14.0;
            self.tops = Vec::with_capacity(doc.rows.len() + 1);
            for (i, r) in doc.rows.iter().enumerate() {
                y += gap(i.checked_sub(1).map(|p| &doc.rows[p]), r);
                self.tops.push(y);
                y += row(ui, doc, r, pos2(0.0, y), width, &self.columns, None);
            }
            self.tops.push(y);
        }
        egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).show_viewport(ui, |ui, view| {
            let origin = ui.max_rect().min + vec2(28.0, 0.0);
            let total = self.tops[doc.rows.len()] + 24.0;
            ui.set_min_size(vec2(view.width(), total));
            let first = self.tops.partition_point(|t| *t < view.top()).saturating_sub(1);
            for i in first..doc.rows.len() {
                if self.tops[i] > view.bottom() {
                    break;
                }
                row(ui, doc, &doc.rows[i], origin + vec2(0.0, self.tops[i]), width, &self.columns, Some(&mut self.textures));
            }
        });
    }
}

// ------------------------------------------------------------------- imágenes

fn texture<'a>(ui: &Ui, map: &'a mut HashMap<String, TextureHandle>, key: &str, p: &Picture) -> &'a TextureHandle {
    map.entry(key.to_owned()).or_insert_with(|| {
        let img = ColorImage::from_rgba_unmultiplied(p.size, &p.rgba);
        ui.ctx().load_texture(key, img, TextureOptions::LINEAR)
    })
}

/// Tamaño que cabe en `max` sin perder nitidez.
fn fit(p: &Picture, max: egui::Vec2) -> egui::Vec2 {
    let full = vec2(p.full.0 as f32, p.full.1 as f32);
    // Un vectorial llega dibujado más grande que sus medidas, y se puede ampliar.
    let grow = (p.size[0] as f32 / full.x).max(1.0);
    let k = (max.x / full.x).min(max.y / full.y).min(grow);
    (full * k).max(vec2(1.0, 1.0))
}

fn paint(ui: &Ui, tex: &TextureHandle, r: Rect, clip: Rect) {
    let p = pal(ui);
    let paint = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    // Cuadros detrás: así se distingue lo transparente de lo blanco.
    paint.rect_filled(r, 0.0, p.raised);
    let (n, cell) = ((r.size() / 10.0).ceil(), 10.0);
    if n.x * n.y < 20_000.0 {
        for y in 0..n.y as usize {
            for x in (y % 2..n.x as usize).step_by(2) {
                let c = Rect::from_min_size(r.min + vec2(x as f32, y as f32) * cell, vec2(cell, cell));
                paint.rect_filled(c.intersect(r), 0.0, p.line);
            }
        }
    }
    paint.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

fn facts(p: &Picture) -> String {
    format!("{} × {}, {}", p.full.0, p.full.1, widgets::bytes(p.bytes))
}

fn images(ui: &mut Ui, id: Id, old: &Side, new: &Side, tex: &mut HashMap<String, TextureHandle>, slide: &mut Option<f32>) {
    let p = pal(ui);
    let both = matches!((old, new), (Some(Ok(_)), Some(Ok(_))));
    if both {
        egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 10, bottom: 0 }).show(ui, |ui| {
            let on = usize::from(slide.is_some());
            if let Some(i) = widgets::segmented(ui, "modo de imagen", on, &[("Lado a lado", None), ("Deslizar", None)]) {
                *slide = (i == 1).then_some(0.5);
            }
        });
    }
    let area = ui.available_rect_before_wrap().shrink(14.0);
    if let (Some(k), Some(Ok(a)), Some(Ok(b))) = (slide.as_mut(), old, new) {
        let room = area.size() - vec2(0.0, 30.0);
        let size = fit(a, room).max(fit(b, room));
        let r = Rect::from_center_size(area.center() - vec2(0.0, 15.0), size);
        let resp = ui.interact(r, id.with("deslizar"), Sense::click_and_drag());
        if let Some(q) = resp.interact_pointer_pos() {
            *k = ((q.x - r.left()) / r.width()).clamp(0.0, 1.0);
        }
        let x = r.left() + r.width() * *k;
        let ta = texture(ui, tex, "antes", a).clone();
        paint(ui, &ta, Rect::from_center_size(r.center(), fit(a, room)), r.with_max_x(x));
        let tb = texture(ui, tex, "después", b).clone();
        paint(ui, &tb, Rect::from_center_size(r.center(), fit(b, room)), r.with_min_x(x));
        ui.painter().vline(x, r.y_range(), Stroke::new(2.0, p.accent));
        ui.painter().circle_filled(pos2(x, r.center().y), 7.0, p.accent);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        let y = r.bottom() + 18.0;
        ui.painter().text(pos2(r.left(), y), Align2::LEFT_CENTER, "Antes", FontId::proportional(12.0), p.del);
        ui.painter().text(pos2(r.right(), y), Align2::RIGHT_CENTER, "Después", FontId::proportional(12.0), p.add);
        return;
    }
    let sides: Vec<_> = [("Antes", "antes", old, p.del), ("Después", "después", new, p.add)]
        .into_iter()
        .filter_map(|(t, k, s, c)| Some((t, k, s.as_ref()?, c)))
        .collect();
    let n = sides.len().max(1) as f32;
    let w = (area.width() - 14.0 * (n - 1.0)) / n;
    for (i, (title, key, side, color)) in sides.iter().enumerate() {
        let r = Rect::from_min_size(area.min + vec2(i as f32 * (w + 14.0), 0.0), vec2(w, area.height()));
        // Con una sola versión el encabezado ya dice si es nueva o eliminada.
        let x = if n > 1.0 { widgets::text_at(ui, r.left(), r.top() + 8.0, title, 12.5, SEMIBOLD, *color, w) + 8.0 } else { r.left() };
        let body = r.with_min_y(r.top() + 24.0);
        match side {
            Ok(pic) => {
                widgets::text_at(ui, x, r.top() + 8.0, &facts(pic), 12.0, REGULAR, p.dim, r.right() - x);
                let at = Rect::from_center_size(body.center(), fit(pic, body.size()));
                let t = texture(ui, tex, key, pic).clone();
                paint(ui, &t, at, body);
            }
            Err(e) => widgets::empty(ui, body, "Sin vista previa", e),
        }
    }
}

// -------------------------------------------------------------- audio y video

fn clock(s: f64) -> String {
    let s = s.round() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn clip_facts(c: &Clip) -> String {
    let size = c.frame.as_ref().map(|f| format!("{} × {}", f.full.0, f.full.1));
    let parts = [size, c.seconds.map(clock), Some(widgets::bytes(c.bytes))];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

type Shown<'a> = (&'static str, &'static str, &'a Result<Clip, String>, Color32);

fn versions<'a>(old: &'a ClipSide, new: &'a ClipSide, p: &Palette) -> Vec<Shown<'a>> {
    let all = [("Antes", "antes", old, p.del), ("Después", "después", new, p.add)];
    all.into_iter().filter_map(|(t, k, s, c)| Some((t, k, s.as_ref()?, c))).collect()
}

/// Un fotograma por versión; el video completo lo abre el reproductor del usuario.
fn videos(ui: &mut Ui, id: Id, old: &ClipSide, new: &ClipSide, tex: &mut HashMap<String, TextureHandle>) {
    let p = pal(ui);
    let area = ui.available_rect_before_wrap().shrink(14.0);
    let sides = versions(old, new, p);
    let n = sides.len().max(1) as f32;
    let w = (area.width() - 14.0 * (n - 1.0)) / n;
    for (i, (title, key, side, color)) in sides.into_iter().enumerate() {
        let r = Rect::from_min_size(area.min + vec2(i as f32 * (w + 14.0), 0.0), vec2(w, area.height()));
        let mut x = r.left();
        if n > 1.0 {
            x = widgets::text_at(ui, x, r.top() + 8.0, title, 12.5, SEMIBOLD, color, w) + 8.0;
        }
        let body = r.with_min_y(r.top() + 24.0);
        let c = match side {
            Ok(c) => c,
            Err(e) => {
                widgets::empty(ui, body, "Sin vista previa", e);
                continue;
            }
        };
        widgets::text_at(ui, x, r.top() + 8.0, &clip_facts(c), 12.0, REGULAR, p.dim, r.right() - x);
        let size = c.frame.as_ref().map_or(vec2(w.min(420.0), w.min(420.0) * 0.56), |f| fit(f, body.size()));
        let at = Rect::from_center_size(body.center(), size.min(body.size()));
        match &c.frame {
            Some(f) => {
                let t = texture(ui, tex, key, f).clone();
                ui.painter().image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => _ = ui.painter().rect_filled(at, 8.0, p.raised),
        }
        let resp = ui.interact(at, id.with(key), Sense::click());
        widgets::label(&resp, egui::Role::Button, &format!("Reproducir {}", title.to_lowercase()));
        let hot = resp.hovered() || resp.has_focus();
        ui.painter().circle_filled(at.center(), 26.0, if hot { p.accent } else { Color32::from_black_alpha(170) });
        let ink = if hot { p.on_accent } else { Color32::WHITE };
        icons::draw(ui.painter(), at.center() + vec2(1.5, 0.0), 22.0, Icon::Play, ink);
        if resp.on_hover_text("Abrir en tu reproductor").clicked() {
            super::platform::open_default(&media::keep(c));
        }
    }
}

fn audios(ui: &mut Ui, id: Id, old: &ClipSide, new: &ClipSide, player: &mut Option<(&'static str, Player)>) {
    let p = pal(ui);
    let area = ui.available_rect_before_wrap().shrink(14.0);
    let sides = versions(old, new, p);
    let w = area.width().min(620.0);
    for (i, (title, key, side, color)) in sides.iter().enumerate() {
        let r = Rect::from_min_size(area.min + vec2(0.0, i as f32 * 92.0), vec2(w, 80.0));
        ui.painter().rect(r, 10.0, p.bg, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        let c = match side {
            Ok(c) => c,
            Err(e) => {
                widgets::text_at(ui, r.left() + 16.0, r.center().y, &format!("{title}: {e}"), 13.0, REGULAR, p.dim, w - 32.0);
                continue;
            }
        };
        let live = player.as_ref().filter(|x| x.0 == *key).map(|x| &x.1);
        let on = live.is_some_and(Player::playing);
        let btn = Rect::from_center_size(pos2(r.left() + 38.0, r.center().y), vec2(44.0, 44.0));
        let resp = ui.interact(btn, id.with(key), Sense::click());
        let verb = if on { "Pausar" } else { "Reproducir" };
        widgets::label(&resp, egui::Role::Button, &format!("{verb} {}", title.to_lowercase()));
        let fill = if resp.hovered() || resp.has_focus() { p.accent_text } else { p.accent };
        ui.painter().circle_filled(btn.center(), 22.0, fill);
        icons::draw(ui.painter(), btn.center(), 18.0, if on { Icon::Pause } else { Icon::Play }, p.on_accent);

        let x = r.left() + 74.0;
        let mut tx = x;
        if sides.len() > 1 {
            tx = widgets::text_at(ui, x, r.top() + 24.0, title, 13.0, SEMIBOLD, *color, 100.0) + 8.0;
        }
        widgets::text_at(ui, tx, r.top() + 24.0, &clip_facts(c), 12.5, REGULAR, p.dim, r.right() - tx - 16.0);
        let total = live.map(Player::seconds).or(c.seconds).unwrap_or(0.0);
        if av::PLAYS && total > 0.0 {
            let now = live.map_or(0.0, Player::time);
            let bar = Rect::from_min_max(pos2(x, r.top() + 50.0), pos2(r.right() - 64.0, r.top() + 54.0));
            let drag = ui.interact(bar.expand2(vec2(0.0, 9.0)), id.with((key, "barra")), Sense::click_and_drag());
            widgets::label(&drag, egui::Role::Slider, "Posición");
            ui.painter().rect_filled(bar, 2.0, p.line);
            let at = bar.left() + bar.width() * (now / total).clamp(0.0, 1.0) as f32;
            ui.painter().rect_filled(bar.with_max_x(at), 2.0, p.accent);
            ui.painter().circle_filled(pos2(at, bar.center().y), 5.0, p.accent);
            widgets::text_at(ui, bar.right() + 10.0, bar.center().y, &clock(now), 12.0, REGULAR, p.dim, 50.0);
            if let (Some(l), Some(q)) = (live, drag.interact_pointer_pos()) {
                l.seek(total * f64::from(((q.x - bar.left()) / bar.width()).clamp(0.0, 0.999)));
            }
        }
        if on {
            // Solo mientras suena: en pausa la app vuelve a quedar quieta.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !resp.clicked() {
            continue;
        }
        match live {
            Some(l) if on => l.pause(),
            Some(l) => l.play(),
            None => match Player::open(&c.path) {
                Some(l) => {
                    l.play();
                    *player = Some((*key, l));
                }
                // Formato que el sistema no reproduce aquí.
                None => super::platform::open_default(&media::keep(c)),
            },
        }
        ui.ctx().request_repaint();
    }
}

// ------------------------------------------------------------------- markdown

fn job(t: &Inline, size: f32, weight: f32, p: &Palette, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut put = |s: &str, st: u8| {
        if s.is_empty() {
            return;
        }
        let w = if st & markdown::BOLD != 0 { SEMIBOLD } else { weight };
        let mut f: TextFormat = fmt(size, w, color);
        if st & markdown::CODE != 0 {
            f.font_id = mono(size * 0.92);
            f.background = p.raised;
        }
        f.italics = st & markdown::ITALIC != 0;
        if st & markdown::STRIKE != 0 {
            f.strikethrough = Stroke::new(1.0, color);
        }
        if st & markdown::LINK != 0 {
            f.color = p.info;
        }
        job.append(s, 0.0, f);
    };
    let mut at = 0;
    for (r, st) in &t.spans {
        put(&t.text[at..r.start], 0);
        put(&t.text[r.clone()], *st);
        at = r.end;
    }
    put(&t.text[at..], 0);
    job
}

fn lay(ui: &Ui, t: &Inline, size: f32, weight: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut j = job(t, size, weight, pal(ui), color);
    j.wrap.max_width = width;
    ui.painter().layout_job(j)
}

/// Reparte el ancho según el contenido; si no alcanza, encoge lo más ancho.
fn columns(ui: &Ui, rows: &[Row], width: f32) -> HashMap<usize, Vec<f32>> {
    let mut m: HashMap<usize, Vec<f32>> = HashMap::new();
    for r in rows {
        let Kind::Cells { table, cells, .. } = &r.kind else { continue };
        let v = m.entry(*table).or_default();
        v.resize(v.len().max(cells.len()), 30.0);
        for (i, c) in cells.iter().enumerate() {
            v[i] = v[i].max(lay(ui, c, 13.0, SEMIBOLD, Color32::WHITE, f32::INFINITY).size().x + 20.0);
        }
    }
    for v in m.values_mut() {
        while v.iter().sum::<f32>() > width {
            let over = v.iter().sum::<f32>() - width;
            let big = v.iter().copied().fold(0.0, f32::max);
            let next = v.iter().copied().filter(|x| *x < big - 0.5).fold(40.0, f32::max);
            let same = v.iter().filter(|x| **x >= big - 0.5).count() as f32;
            if big <= 41.0 {
                break;
            }
            let to = (big - over / same).max(next.min(big - 1.0));
            v.iter_mut().filter(|x| **x >= big - 0.5).for_each(|x| *x = to);
        }
    }
    m
}

fn gap(prev: Option<&Row>, r: &Row) -> f32 {
    let Some(prev) = prev else { return 0.0 };
    match (&prev.kind, &r.kind) {
        (Kind::Code(_), Kind::Code(_)) => 0.0,
        (Kind::Cells { table: a, .. }, Kind::Cells { table: b, .. }) if a == b => 0.0,
        (Kind::Item { .. }, Kind::Item { .. }) => 4.0,
        (_, Kind::Heading(n, _)) => if *n <= 2 { 22.0 } else { 16.0 },
        _ => 10.0,
    }
}

/// Mide una fila y, si recibe las texturas, también la pinta. Devuelve su alto.
fn row(
    ui: &Ui,
    doc: &Doc,
    r: &Row,
    at: Pos2,
    width: f32,
    cols: &HashMap<usize, Vec<f32>>,
    tex: Option<&mut HashMap<String, TextureHandle>>,
) -> f32 {
    let p = pal(ui);
    let draw = tex.is_some();
    let indent = f32::from(r.quote) * 16.0;
    let (x, w) = (at.x + indent, (width - indent).max(60.0));
    let removed = r.change == Change::Removed;
    let color = if removed || r.quote > 0 { p.dim } else { p.text };
    // El fondo va antes que el texto, pero su alto se sabe después.
    let back = draw.then(|| ui.painter().add(egui::Shape::Noop));
    let text = |t: &Inline, x: f32, w: f32, size: f32, weight: f32, dy: f32| {
        let g = lay(ui, t, size, weight, color, w);
        let h = g.size().y;
        if draw {
            links(ui, t, &g, pos2(x, at.y + dy));
            ui.painter().galley(pos2(x, at.y + dy), g, color);
        }
        h
    };
    let mut fill = Color32::TRANSPARENT;
    let mut wide = w;
    let h = match &r.kind {
        Kind::Heading(n, t) => {
            let size = [24.0, 19.0, 16.0, 14.5, 13.5, 13.0][usize::from(n.saturating_sub(1)).min(5)];
            text(t, x, w, size, SEMIBOLD, 0.0)
        }
        Kind::Text(t) => text(t, x, w, 14.0, REGULAR, 0.0),
        Kind::Item { marker, depth, text: t } => {
            let pad = f32::from(*depth) * 22.0;
            let h = text(t, x + pad, (w - pad).max(60.0), 14.0, REGULAR, 0.0).max(17.0);
            if draw {
                let c = pos2(x + pad - 11.0, at.y + 9.0);
                match marker {
                    Marker::None => {}
                    Marker::Bullet => _ = ui.painter().circle_filled(c, 2.3, p.faint),
                    Marker::Number(n) => {
                        let at = c + vec2(5.0, 0.0);
                        ui.painter().text(at, Align2::RIGHT_CENTER, format!("{n}."), FontId::proportional(13.0), p.dim);
                    }
                    Marker::Task(on) => {
                        let s = if *on { widgets::Tri::On } else { widgets::Tri::Off };
                        widgets::paint_check(ui, c, 13.0, s, false);
                    }
                }
            }
            h
        }
        Kind::Cells { table, header, cells } => {
            let none = Vec::new();
            let v = cols.get(table).unwrap_or(&none);
            let mut h = 18.0f32;
            let mut cx = x;
            for (c, cw) in cells.iter().zip(v) {
                h = h.max(text(c, cx + 10.0, cw - 20.0, 13.0, if *header { SEMIBOLD } else { REGULAR }, 6.0));
                cx += cw;
            }
            if draw {
                ui.painter().hline(x..=x + v.iter().sum::<f32>(), at.y + h + 11.5, Stroke::new(1.0, p.line));
            }
            if *header {
                wide = v.iter().sum();
                fill = p.raised;
            }
            h + 12.0
        }
        Kind::Code(t) => {
            fill = p.raised;
            let t = Inline { text: t.clone(), spans: vec![(0..t.len(), markdown::CODE)], links: Vec::new() };
            text(&t, x + 12.0, w - 24.0, 13.0, REGULAR, 1.0).max(17.0) + 2.0
        }
        Kind::Rule => {
            if draw {
                ui.painter().hline(x..=x + w, at.y + 6.0, Stroke::new(1.0, p.line));
            }
            12.0
        }
        Kind::Picture { url, alt } => match (doc.pictures.get(url), tex) {
            (Some(Some(Ok(pic))), tex) => {
                let size = fit(pic, vec2(w.min(pic.full.0 as f32), 520.0));
                if let Some(tex) = tex {
                    let r = Rect::from_min_size(pos2(x, at.y), size);
                    let t = texture(ui, tex, url, pic).clone();
                    paint(ui, &t, r, r);
                }
                size.y
            }
            (side, tex) => {
                if tex.is_some() {
                    let why = match side {
                        Some(Some(Err(e))) => e.as_str(),
                        Some(None) => "no se encontró en el repositorio",
                        _ => "está en internet y no se descarga",
                    };
                    let name = if alt.is_empty() { url } else { alt };
                    widgets::text_at(ui, x, at.y + 9.0, &format!("Imagen «{name}»: {why}"), 12.5, REGULAR, p.faint, w);
                }
                18.0
            }
        },
    };
    let Some(back) = back else { return h };
    let mut shapes = Vec::new();
    let area = Rect::from_min_size(pos2(x, at.y), vec2(w, h));
    let tint = match r.change {
        Change::Same => None,
        Change::Added => Some((p.add_bg, p.add)),
        Change::Removed => Some((p.del_bg, p.del)),
    };
    if let Some((bg, bar)) = tint {
        shapes.push(egui::Shape::rect_filled(area.expand2(vec2(6.0, 2.0)), 3.0, bg));
        let b = Rect::from_min_size(pos2(at.x - 16.0, at.y - 2.0), vec2(3.0, h + 4.0));
        shapes.push(egui::Shape::rect_filled(b, 1.5, bar));
    } else if fill != Color32::TRANSPARENT {
        shapes.push(egui::Shape::rect_filled(area.with_max_x(x + wide), 0.0, fill));
    }
    for q in 0..r.quote {
        let b = Rect::from_min_size(pos2(at.x + f32::from(q) * 16.0, at.y - 5.0), vec2(3.0, h + 10.0));
        shapes.push(egui::Shape::rect_filled(b, 1.5, p.line));
    }
    ui.painter().set(back, egui::Shape::Vec(shapes));
    h
}

/// Enlaces web: se abren al hacer clic y muestran antes a dónde llevan.
fn links(ui: &Ui, t: &Inline, g: &Galley, at: Pos2) {
    if t.links.is_empty() {
        return;
    }
    let r = Rect::from_min_size(at, g.size());
    let Some(q) = ui.input(|i| i.pointer.hover_pos()).filter(|q| r.contains(*q) && ui.clip_rect().contains(*q)) else {
        return;
    };
    let n: usize = g.cursor_from_pos(q - at).index.0;
    let byte = t.text.char_indices().nth(n).map_or(t.text.len(), |x| x.0);
    let Some((_, url)) = t.links.iter().find(|l| l.0.contains(&byte)) else { return };
    let web = url.starts_with("https://") || url.starts_with("http://");
    let resp = ui.interact(r, Id::unique(("enlace", at.y as i32, at.x as i32)), Sense::click());
    if web {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        if resp.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
    resp.on_hover_text(url);
}

/// Lo que ya está en pantalla para ese archivo, si lo hay.
pub fn shown(pane: &DiffPane, key: &DiffKey) -> Option<u64> {
    pane.preview.as_ref().filter(|_| pane.key.as_ref() == Some(key)).map(|p| p.stamp)
}

/// Prepara la vista previa fuera de la interfaz. `source` recibe la ruta y
/// si se pide la versión anterior.
pub fn load(
    path: &str,
    opts: Options,
    shown: Option<u64>,
    version: impl Fn() -> String,
    diff: impl Fn(Options) -> crate::git::Result<diff::Diff>,
    source: impl Fn(&str, bool) -> Option<media::Source>,
) -> Loaded {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    let made = if media::is_image(path) || opts.preview && media::is_svg(path) {
        version().hash(&mut h);
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let get = |old| source(path, old).and_then(|s| media::image(s, 1600));
        let (old, new) = (get(true), get(false));
        Media::Images { old, new }
    } else if media::is_video(path) || media::is_audio(path) {
        version().hash(&mut h);
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let get = |old| source(path, old).and_then(media::clip);
        Media::Clips { video: media::is_video(path), old: get(true), new: get(false) }
    } else if opts.preview && markdown::is_markdown(path) {
        let Ok(d) = diff(Options { whole_file: true, ..Default::default() }) else { return Loaded::None };
        if d.binary || d.truncated {
            return Loaded::None;
        }
        (0..d.lines.len()).for_each(|i| (d.lines[i].kind, d.text(i)).hash(&mut h));
        if shown == Some(h.finish()) {
            return Loaded::Same;
        }
        let rows = markdown::compare(&d);
        let mut pictures = HashMap::new();
        for r in &rows {
            // Un tope, para que un catálogo de capturas no llene la memoria.
            if let markdown::Kind::Picture { url, .. } = &r.kind
                && pictures.len() < 24
                && let Some(rel) = markdown::local_path(path, url).filter(|p| media::is_image(p) || media::is_svg(p))
            {
                pictures.entry(url.clone()).or_insert_with(|| source(&rel, false).and_then(|s| media::image(s, 900)));
            }
        }
        Media::Markdown(Doc { rows, pictures })
    } else {
        return Loaded::None;
    };
    Loaded::New(Box::new(made), h.finish())
}
