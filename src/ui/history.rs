//! Pestaña Historial: grafo en el panel lateral; detalle del commit y diff al centro.

use super::changes::{badge, body, header};
use super::icons::{self, Icon};
use super::modals::Modal;
use super::session::Session;
use super::theme::{REGULAR, SEMIBOLD, pal};
use super::widgets::{self, Btn, Kind};
use super::{App, Cmd};
use crate::git::history::{ALL, Commit, CommitFile, Edge, Label};
use egui::{Frame, Id, Key, Margin, Panel, Rect, Role, Sense, Stroke, Ui, pos2, vec2};
use std::time::Instant;

const ROW: f32 = 46.0;
const LANE: f32 = 13.0;
const MAX_LANES: u8 = 9;

pub fn filter_id() -> Id {
    Id::unique("buscar commits")
}

/// En el panel lateral: los commits y, debajo, los archivos del elegido.
pub fn side(app: &mut App, ui: &mut Ui) {
    let busy = app.busy.is_some();
    let Some(s) = &mut app.session else { return };
    if !s.history.commits.is_empty() {
        // Siempre está, también con un solo archivo: si apareciera y se fuera,
        // la lista de commits saltaría al recorrerla.
        let room = ui.available_height();
        Panel::bottom("archivos del commit")
            .resizable(true)
            .default_size(room * 0.4)
            .size_range(90.0..=(room - 150.0).max(90.0))
            .frame(Frame::NONE)
            .show(ui, |ui| {
                ui.expand_to_include_rect(ui.max_rect());
                ui.spacing_mut().item_spacing.y = 0.0;
                // Mientras se lee otro commit sigue el anterior, para no parpadear.
                if let Some(d) = s.history.detail.clone() {
                    files(s, &d, &mut app.cmds, ui);
                }
            });
    }
    list(s, busy, &mut app.cmds, ui);
}

/// Al centro: el mensaje del commit elegido y el diff de un archivo.
pub fn show(app: &mut App, ui: &mut Ui) {
    let p = pal(ui);
    let busy = app.busy.is_some();
    let split = &mut app.cfg.split_diff;
    let Some(s) = &mut app.session else { return };
    let cmds = &mut app.cmds;
    let Some(d) = s.history.detail.clone().filter(|d| s.history.selected.as_deref() == Some(&d.sha)) else {
        return;
    };
    let commit = s.history.commits.iter().find(|c| *c.sha == *d.sha);
    Frame::new().inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 10 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let joint = d.sha == ALL;
        let stash = s.refs.stashes.iter().find(|x| x.sha == d.sha);
        let message = if let Some(t) = stash { t.name() } else if joint { "Todos los cambios juntos" } else { &d.message };
        let (title, rest) = message.split_once('\n').unwrap_or((message, ""));
        let mut job = egui::text::LayoutJob::single_section(title.to_owned(), super::theme::fmt(16.0, SEMIBOLD, p.text));
        job.wrap.max_width = ui.available_width();
        ui.label(job);
        if !rest.trim().is_empty() {
            egui::ScrollArea::vertical().id_salt(("mensaje", &d.sha)).max_height(96.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(rest.trim()).color(p.dim)).selectable(true).wrap());
            });
        }
        if joint {
            let n = s.history.commits.len() - 1;
            let t = if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
            ui.label(egui::RichText::new(format!("{t}, {} archivos", d.files.len())).color(p.dim));
            return;
        }
        if let Some(t) = stash {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("Borrador guardado {}", widgets::ago(t.time))).color(p.dim));
                ui.add_space(6.0);
                if Btn::new("Recuperar cambios").kind(Kind::Primary).height(26.0).enabled(!busy).show(ui).clicked() {
                    cmds.push(Cmd::StashPop(t.sha.clone()));
                }
                if Btn::new("Eliminar…").kind(Kind::Ghost).height(26.0).enabled(!busy).show(ui).clicked() {
                    cmds.push(Cmd::Show(Box::new(Modal::drop_stash(t))));
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            if let Some(c) = commit {
                ui.label(egui::RichText::new(&*c.author).color(p.dim)).on_hover_text(&*c.email);
            }
            ui.label(egui::RichText::new(&d.when).color(p.faint));
            let sha = &d.sha[..d.sha.len().min(8)];
            let r = ui.add(egui::Label::new(egui::RichText::new(sha).monospace().color(p.accent_text)).sense(Sense::click()));
            if r.on_hover_text("Copiar SHA completo").clicked() {
                cmds.push(Cmd::CopyText(d.sha.clone()));
            }
        });
    });
    let line = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, p.line));
    let Some(f) = s.history.file.as_ref().and_then(|p| d.files.iter().find(|f| f.path == *p)) else {
        let r = ui.available_rect_before_wrap();
        widgets::empty(ui, r, "Sin archivos cambiados", "");
        return;
    };
    header(ui, &f.path, f.orig.as_deref(), Some(f.kind), &s.history.pane, split, &mut app.opts, cmds);
    if let Some(diff) = body(ui, &mut s.history.pane) {
        let id = Id::unique(("diff", &d.sha, &f.path));
        s.history.pane.view.show(ui, id, &diff, *split, None, &mut Vec::new());
    }
}

fn files(s: &mut Session, d: &crate::git::history::Detail, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let y = r.center().y;
    let n = d.files.len();
    let text = if n == 1 { "1 archivo".to_owned() } else { format!("{n} archivos") };
    widgets::text_at(ui, r.left() + 14.0, y, &text, 12.0, REGULAR, p.dim, r.width() - 120.0);
    let total = |f: fn(&CommitFile) -> Option<u32>| Some(d.files.iter().filter_map(f).sum::<u32>());
    counts(ui, r.right() - 14.0, y, total(|f| f.added), total(|f| f.deleted));
    egui::ScrollArea::vertical().id_salt(("archivos", &d.sha)).min_scrolled_height(0.0).auto_shrink(false).show_rows(ui, 26.0, d.files.len(), |ui, range| {
        for f in &d.files[range] {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            let on = s.history.file.as_ref() == Some(&f.path);
            let (letter, color, word) = badge(f.kind, p);
            resp.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, on, format!("{}, {word}", f.path)));
            if on || resp.hovered() || resp.context_menu_opened() {
                ui.painter().rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, if on { p.select } else { p.hover });
            }
            let y = rect.center().y;
            ui.painter().text(pos2(rect.left() + 22.0, y), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(11.5), color);
            let mut right = counts(ui, rect.right() - 14.0, y, f.added, f.deleted) - 7.0;
            let warn = if !s.history.incoming {
                None
            } else if s.history.conflicts.as_ref().is_some_and(|c| c.contains(&f.path)) {
                Some(("chocará", p.del))
            } else if touched(s, f) {
                Some(("la tienes modificada", p.accent_text))
            } else {
                None
            };
            if let Some((_, c)) = warn {
                right -= 13.0;
                icons::draw(ui.painter(), pos2(right + 6.5, y), 12.0, Icon::Warn, c);
                right -= 6.0;
            }
            let (dir, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
            let x = rect.left() + 38.0;
            let end = widgets::text_at(ui, x, y, name, 13.0, 460.0, p.text, right - x);
            widgets::text_at(ui, end + 7.0, y, dir, 11.5, REGULAR, p.faint, right - end - 7.0);
            // El panel es angosto: la ruta completa y el aviso se leen al pasar por encima.
            let mut tip = f.orig.as_ref().map_or_else(|| f.path.clone(), |o| format!("{o}\n→ {}", f.path));
            if let Some((t, _)) = warn {
                tip += &format!("\n{}{}", t[..1].to_uppercase(), &t[1..]);
            }
            let resp = resp.on_hover_text(tip);
            if resp.clicked() {
                cmds.push(Cmd::SelectCommitFile(f.path.clone()));
            }
            resp.context_menu(|ui| {
                if !s.history.incoming && widgets::item(ui, "Abrir en el editor", true) {
                    cmds.push(Cmd::OpenEditor(Some(f.path.clone())));
                }
                if widgets::item(ui, "Copiar ruta", true) {
                    cmds.push(Cmd::CopyText(f.path.clone()));
                }
            });
        }
    });
}

/// «+12 −3» hasta `right`. Devuelve dónde empieza.
fn counts(ui: &Ui, mut right: f32, y: f32, added: Option<u32>, deleted: Option<u32>) -> f32 {
    let p = pal(ui);
    for (n, sign, c) in [(deleted, "−", p.del), (added, "+", p.add)] {
        if let Some(n) = n.filter(|n| *n > 0) {
            let g = widgets::galley(ui, &format!("{sign}{n}"), 11.5, REGULAR, c, 70.0);
            right -= g.size().x;
            ui.painter().galley(pos2(right, y - g.size().y / 2.0), g, c);
            right -= 7.0;
        }
    }
    right
}

/// El usuario tiene sin commit un archivo que también cambia en el remoto.
pub fn touched(s: &Session, f: &CommitFile) -> bool {
    s.status.files.iter().any(|l| l.path == f.path || f.orig.as_ref() == Some(&l.path))
}

/// Deja claro que es una vista previa, y qué pasaría al integrarla.
fn notice(s: &Session, ui: &mut Ui) {
    let p = pal(ui);
    Frame::new().inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 8 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut say = |t: String, c| ui.add(egui::Label::new(egui::RichText::new(t).size(12.0).color(c)).wrap());
        say("Vista previa: nada de esto está todavía en tu código.".into(), p.dim);
        match &s.history.conflicts {
            Some(c) if c.is_empty() => {}
            Some(c) if c.len() == 1 => _ = say("1 archivo chocará con tus commits al traer.".into(), p.del),
            Some(c) => _ = say(format!("{} archivos chocarán con tus commits al traer.", c.len()), p.del),
            None => _ = say("No se pudo comprobar si habrá conflictos.".into(), p.accent_text),
        }
        let n = s.history.arriving.iter().filter(|f| touched(s, f)).count();
        if n > 0 {
            let t = if n == 1 { "1 archivo que llega".into() } else { format!("{n} archivos que llegan") };
            say(format!("Tienes cambios sin commit en {t}. Haz commit o guárdalos en borrador antes de traer."), p.accent_text);
        }
    });
}

fn list(s: &mut Session, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let incoming = s.history.incoming;
    if incoming && !s.history.commits.is_empty() {
        notice(s, ui);
    }
    if !incoming {
        search_box(s, ui);
    }
    let h = &s.history;
    if h.commits.is_empty() {
        let r = ui.available_rect_before_wrap();
        if h.loaded && !h.loading {
            let (t, b) = match (incoming, h.applied.is_empty()) {
                (true, _) => ("Nada por traer", "Pulsa «Buscar cambios» para consultar el remoto."),
                (_, true) => ("Aún no hay commits", ""),
                _ => ("Ningún commit coincide", ""),
            };
            widgets::empty(ui, r, t, b);
        }
        return;
    }
    commits(s, busy, cmds, ui);
}

fn search_box(s: &mut Session, ui: &mut Ui) {
    if widgets::filter(ui, filter_id(), &mut s.history.query, "Buscar por mensaje, autor o SHA").changed() {
        s.history.typed_at = Some(Instant::now());
    }
    ui.add_space(6.0);
}

fn commits(s: &mut Session, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let h = &s.history;
    let current = h.selected.as_ref().and_then(|x| h.commits.iter().position(|c| *c.sha == **x));
    let free = ui.ctx().memory(|m| m.focused().is_none() && m.top_modal_layer().is_none());
    if free && let Some(c) = current {
        let (down, up) = ui.input(|i| (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp)));
        let next = if down { (c + 1).min(h.commits.len() - 1) } else if up { c.saturating_sub(1) } else { c };
        if next != c {
            cmds.push(Cmd::SelectCommit(h.commits[next].sha.to_string()));
        }
    }
    let salt = ("historial", s.id, s.history.incoming);
    let mut area = egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false);
    if std::mem::take(&mut s.history.reveal) && let Some(row) = current {
        let off = s.history.scroll;
        let (y, view) = (row as f32 * ROW, ui.available_height());
        if y < off {
            area = area.vertical_scroll_offset(y);
        } else if y + ROW > off + view {
            area = area.vertical_scroll_offset(y + ROW - view);
        }
    }
    let total = s.history.commits.len();
    let out = area.show_rows(ui, ROW, total, |ui, range| {
        // Ancho del grafo según lo que se ve, para no robar espacio al texto.
        let lanes = s.history.commits[range.clone()].iter().map(width_of).max().unwrap_or(1).min(MAX_LANES);
        let graph = if s.history.applied.is_empty() { f32::from(lanes) * LANE + 10.0 } else { 6.0 };
        if range.end + 60 > total && !s.history.complete && !s.history.loading {
            cmds.push(Cmd::LoadMoreLog);
        }
        for i in range {
            row(s, i, graph, busy, cmds, ui);
        }
    });
    s.history.scroll = out.state.unclamped_offset().y;
}

fn width_of(c: &Commit) -> u8 {
    c.graph
        .edges
        .iter()
        .map(|e| match *e {
            Edge::Pass { lane, .. } | Edge::In { lane, .. } | Edge::Out { lane, .. } => lane + 1,
        })
        .max()
        .unwrap_or(1)
        .max(c.graph.lane + 1)
}

fn row(s: &Session, i: usize, graph: f32, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let c = &s.history.commits[i];
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let on = s.history.selected.as_deref() == Some(&*c.sha);
    resp.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, on, format!("{}, {}", c.subject, c.author)));
    if on || resp.hovered() || resp.context_menu_opened() {
        let r = rect.shrink2(vec2(6.0, 1.0));
        ui.painter().rect_filled(r, 7.0, if on { p.select } else { p.hover });
    }
    if *c.sha == *ALL {
        let y = rect.center().y;
        icons::draw(ui.painter(), pos2(rect.left() + 22.0, y), 13.0, Icon::Pull, p.accent_text);
        widgets::text_at(ui, rect.left() + 38.0, y, &c.subject, 13.0, SEMIBOLD, p.text, rect.width() - 50.0);
        if resp.clicked() {
            cmds.push(Cmd::SelectCommit(ALL.into()));
        }
        return;
    }
    let incoming = s.history.incoming;
    if s.history.applied.is_empty() {
        draw_graph(ui, rect, c, i == usize::from(incoming));
    }
    let x = rect.left() + 15.0 + graph;
    let right = rect.right() - 14.0;
    let (y1, y2) = (rect.top() + 15.0, rect.top() + 32.0);
    // El título manda: las ramas y etiquetas van en la segunda línea.
    widgets::text_at(ui, x, y1, &c.subject, 13.0, 480.0, p.text, right - x);
    let recent = widgets::ago(c.time);
    let old = super::widgets::ago(c.time).ends_with("días") && now() - c.time > 7 * 86_400;
    let when = if old { &*c.date } else { recent.as_str() };
    let mut tx = widgets::text_at(ui, x, y2, &format!("{} · {when}", c.author), 11.5, REGULAR, p.faint, right - x);
    if s.history.unpushed.contains(&c.sha) {
        tx += 9.0;
        icons::draw(ui.painter(), pos2(tx + 3.0, y2), 10.0, Icon::Push, p.accent_text);
        tx = widgets::text_at(ui, tx + 11.0, y2, "sin enviar", 11.5, REGULAR, p.accent_text, right - tx - 11.0);
    }
    let local = |n: &str| c.refs.iter().any(|l| matches!(l, Label::Head(b) | Label::Branch(b) if **b == *n));
    tx += 9.0;
    for l in &c.refs {
        let (name, color) = match l {
            Label::Head(n) => (n, p.accent_text),
            Label::Branch(n) => (n, p.info),
            // La misma rama aquí y en el remoto se nombra una vez.
            Label::Remote(n) if n.split_once('/').is_some_and(|r| local(r.1)) => continue,
            Label::Remote(n) => (n, p.dim),
            Label::Tag(n) => (n, p.add),
        };
        tx = widgets::chip(ui, tx, y2, name, color, (right - tx).min(130.0));
    }
    if resp.clicked() {
        ui.ctx().memory_mut(|m| m.focused().map(|id| m.surrender_focus(id)));
        cmds.push(Cmd::SelectCommit(c.sha.to_string()));
    }
    let merge = c.parents.len() > 1;
    let ok = !busy && s.status.pending.is_none();
    let sha = || c.sha.to_string();
    resp.context_menu(|ui| {
        if widgets::item(ui, "Copiar SHA", true) {
            cmds.push(Cmd::CopyText(sha()));
        }
        if let Some(w) = s.web.as_ref().filter(|_| !s.history.unpushed.contains(&c.sha))
            && widgets::item(ui, "Ver en la web", true) {
                cmds.push(Cmd::OpenUrl(format!("{w}/commit/{}", c.sha)));
            }
        widgets::separator(ui);
        if widgets::item(ui, "Nueva rama desde aquí…", !busy) {
            cmds.push(Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: Some(sha()) })));
        }
        if widgets::item(ui, "Crear etiqueta…", !busy) {
            cmds.push(Cmd::Show(Box::new(Modal::Tag { name: String::new(), sha: sha() })));
        }
        if widgets::item(ui, "Aplicar en la rama actual", ok) {
            cmds.push(Cmd::CherryPick(sha(), merge));
        }
        if incoming {
            return;
        }
        widgets::separator(ui);
        if i == 0 && s.history.applied.is_empty() && widgets::item(ui, "Deshacer este commit", s.can_undo() && !busy) {
            cmds.push(Cmd::UndoCommit);
        }
        if widgets::item(ui, "Revertir con un commit nuevo", ok) {
            cmds.push(Cmd::Revert(sha(), merge));
        }
    });
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn draw_graph(ui: &Ui, rect: Rect, c: &Commit, first: bool) {
    let p = pal(ui);
    let paint = ui.painter();
    let x = |lane: u8| rect.left() + 22.0 + f32::from(lane.min(MAX_LANES - 1)) * LANE;
    let col = |i: u8| p.lanes[i as usize % p.lanes.len()];
    let dot = pos2(x(c.graph.lane), rect.top() + 15.0);
    let curve = |a: egui::Pos2, b: egui::Pos2, color| {
        if (a.x - b.x).abs() < 0.5 {
            paint.line_segment([a, b], Stroke::new(2.0, color));
        } else {
            let m = (a.y + b.y) / 2.0;
            let pts = [a, pos2(a.x, m), pos2(b.x, m), b];
            paint.add(egui::epaint::CubicBezierShape::from_points_stroke(pts, false, egui::Color32::TRANSPARENT, Stroke::new(2.0, color)));
        }
    };
    for e in &c.graph.edges {
        match *e {
            Edge::Pass { lane, color } => {
                paint.line_segment([pos2(x(lane), rect.top()), pos2(x(lane), rect.bottom())], Stroke::new(2.0, col(color)));
            }
            Edge::In { lane, color } if !first => curve(pos2(x(lane), rect.top()), dot, col(color)),
            Edge::In { .. } => {}
            Edge::Out { lane, color } => curve(dot, pos2(x(lane), rect.bottom()), col(color)),
        }
    }
    // Una fusión se dibuja hueca, como una estación de transbordo.
    if c.parents.len() > 1 {
        paint.circle(dot, 4.5, p.panel, Stroke::new(2.0, col(c.graph.color)));
    } else {
        paint.circle(dot, 4.5, col(c.graph.color), Stroke::new(1.5, p.panel));
    }
}
