//! Pestaña Cambios: archivos y commit en el panel lateral, diff al centro.

use super::diffview::DiffEvent;
use super::icons::{self, Icon};
use super::modals::Modal;
use super::session::{DiffPane, Session, Tab, divisible, includable};
use super::theme::{Palette, REGULAR, SEMIBOLD, pal};
use super::widgets::{self, Btn, Kind, Tri};
use super::{App, Cmd, pending_text};
use crate::ai::Writer;
use crate::git::diff::Options;
use crate::git::ops::Side;
use crate::git::status::{FileChange, FileKind};
use crate::github::Accounts;
use egui::{Color32, Frame, Id, Key, Margin, Panel, Rect, Role, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

const ROW: f32 = 28.0;

pub fn can_commit(s: &Session, busy: bool) -> bool {
    let ready = !busy && s.loaded && s.status.pending.is_none() && s.writing.is_none();
    ready && !s.draft.summary.trim().is_empty() && (s.included() > 0 || (s.draft.amend && s.status.head.is_some()))
}

pub fn filter_id() -> Id {
    Id::unique("filtro de cambios")
}

/// Por qué el botón de commit está apagado.
pub fn missing(s: &Session) -> &'static str {
    if s.writing.is_some() {
        "Espera a que termine de escribirse el mensaje"
    } else if s.included() == 0 && !s.draft.amend {
        "Marca al menos un archivo"
    } else if s.draft.summary.trim().is_empty() {
        "Escribe un resumen"
    } else {
        "Espera a que termine lo que está en curso"
    }
}

pub fn can_write(s: &Session) -> bool {
    s.loaded && s.status.pending.is_none() && s.writing.is_none() && s.included() > 0
}

pub fn badge(kind: FileKind, p: &Palette) -> (&'static str, Color32, &'static str) {
    match kind {
        FileKind::New => ("N", p.add, "nuevo"),
        FileKind::Modified => ("M", p.dim, "modificado"),
        FileKind::Deleted => ("E", p.del, "eliminado"),
        FileKind::Renamed => ("R", p.info, "renombrado"),
        FileKind::Conflicted => ("!", p.del, "en conflicto"),
    }
}

/// Nada que guardar ni nada escrito: sobra la caja del commit.
pub fn idle(s: &Session) -> bool {
    s.loaded && s.status.files.is_empty() && s.status.pending.is_none() && !s.draft.amend && s.draft.is_empty()
}

/// En el panel lateral: los archivos cambiados y la caja del commit.
pub fn side(app: &mut App, ui: &mut Ui) {
    let p = pal(ui);
    let busy = app.busy.is_some();
    let ai = app.cfg.ai_messages.then_some(app.cfg.ai_writer);
    let Some(s) = &mut app.session else { return };
    let cmds = &mut app.cmds;
    if idle(s) {
        ui.add_space(22.0);
        ui.vertical_centered(|ui| ui.label(egui::RichText::new("Sin archivos cambiados").color(p.faint)));
        return;
    }
    // Con poca altura la descripción cede sitio a los archivos.
    let short = ui.available_height() < 440.0;
    if let Some(op) = s.status.pending {
        Panel::top("en curso")
            .frame(Frame::new().fill(p.select).inner_margin(Margin::symmetric(14, 10)))
            .show(ui, |ui| {
                let left = &s.status.unresolved;
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.add(egui::Label::new(egui::RichText::new(pending_text(op, left.len())).color(p.accent_text)).wrap());
                ui.horizontal(|ui| {
                    let ready = !busy && left.is_empty();
                    let done = Btn::new("Terminar").kind(Kind::Primary).height(26.0).enabled(ready).show(ui);
                    let done = if ready { done } else { done.on_hover_text(format!("Falta resolver:\n{}", left.join("\n"))) };
                    if done.clicked() {
                        cmds.push(Cmd::Continue);
                    }
                    if Btn::new("Abortar").kind(Kind::Ghost).height(26.0).enabled(!busy).show(ui).clicked() {
                        cmds.push(Cmd::Show(Box::new(Modal::confirm(
                            &format!("Abortar {}", op.label().to_lowercase()),
                            "El repositorio volverá a como estaba antes de empezar. Se perderá lo que hayas resuelto.",
                            "Abortar",
                            Cmd::Abort,
                        ))));
                    }
                });
            });
    } else {
        Panel::bottom("commit")
            .frame(Frame::new().inner_margin(Margin::same(10)))
            .show(ui, |ui| commit_box(s, busy, ai, short, cmds, ui));
    }
    list(s, busy, cmds, ui);
}

/// Al centro: el diff del archivo elegido.
pub fn show(app: &mut App, ui: &mut Ui) {
    let busy = app.busy.is_some();
    let split = &mut app.cfg.split_diff;
    let Some(s) = &mut app.session else { return };
    let cmds = &mut app.cmds;
    if idle(s) {
        resting(s, app.accounts.as_ref(), busy, cmds, ui);
    } else if let Some(f) = s.selected_file().cloned() {
        diff_side(s, &f, busy, split, &mut app.opts, cmds, ui);
    }
}

/// Sin cambios locales: qué sigue, en vez de un panel vacío.
fn resting(s: &Session, accounts: Option<&Accounts>, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let st = &s.status;
    let count = |n: u32| if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
    let local = s.known && s.refs.remotes.is_empty();
    let (title, body, next) = if st.behind > 0 {
        let b = format!("Hay {} en el remoto que aún no tienes.", count(st.behind));
        ("Sin cambios locales", b, Some((format!("Ver {} por traer", count(st.behind)), Cmd::Tab(Tab::Incoming))))
    } else if st.ahead > 0 {
        let b = if st.ahead == 1 { "Tienes 1 commit sin enviar.".to_owned() } else { format!("Tienes {} sin enviar.", count(st.ahead)) };
        ("Sin cambios locales", b, Some((format!("Enviar {}", count(st.ahead)), Cmd::Push { force: false })))
    } else if local && st.head.is_some() {
        let publish = Cmd::Show(Box::new(Modal::publish(&s.info.root, accounts)));
        ("Sin cambios locales", "Este repositorio solo está en tu equipo.".to_owned(), Some(("Publicar repositorio".into(), publish)))
    } else {
        ("Todo al día", "No hay cambios sin guardar en un commit.".to_owned(), None)
    };
    let full = ui.max_rect();
    let area = Rect::from_center_size(full.center(), vec2(340.0f32.min(full.width() - 32.0), 290.0f32.min(full.height())));
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let w = ui.available_width();
        ui.label(egui::text::LayoutJob::single_section(title.to_owned(), super::theme::fmt(18.0, SEMIBOLD, p.text)));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(&body).color(p.dim));
        ui.add_space(16.0);
        if let Some((text, cmd)) = next {
            if Btn::new(&text).kind(Kind::Primary).width(w).height(34.0).enabled(!busy).show(ui).clicked() {
                cmds.push(cmd);
            }
            ui.add_space(12.0);
        }
        let rest = [
            (Icon::Clock, "Ver el historial", "⌘2", Cmd::Tab(Tab::History)),
            (Icon::Code, "Abrir en el editor", "⇧⌘E", Cmd::OpenEditor(None)),
            (Icon::Folder, "Mostrar la carpeta", "", Cmd::Reveal(None)),
            (Icon::Edit, "Corregir el último commit", "", Cmd::SetAmend(true)),
        ];
        let top = ui.cursor().min;
        let mut n = 0;
        for (icon, text, keys, cmd) in rest {
            if matches!(cmd, Cmd::SetAmend(_)) && st.head.is_none() {
                continue;
            }
            let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
            widgets::label(&resp, Role::Button, text);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r.shrink(3.0), 7.0, p.hover);
            }
            if n > 0 {
                ui.painter().hline(r.x_range().shrink(12.0), r.top(), Stroke::new(1.0, p.line));
            }
            let y = r.center().y;
            icons::draw(ui.painter(), pos2(r.left() + 22.0, y), 14.0, icon, p.dim);
            widgets::text_at(ui, r.left() + 42.0, y, text, 13.0, 460.0, p.text, w - 100.0);
            let g = widgets::galley(ui, keys, 11.5, REGULAR, p.faint, 60.0);
            ui.painter().galley(pos2(r.right() - 14.0 - g.size().x, y - g.size().y / 2.0), g, p.faint);
            if resp.clicked() {
                cmds.push(cmd);
            }
            n += 1;
        }
        let group = Rect::from_min_size(top, vec2(w, 40.0 * n as f32));
        ui.painter().rect_stroke(group, 10.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    });
}

pub fn visible(s: &Session) -> Vec<usize> {
    let q = s.changes.filter.trim().to_lowercase();
    let files = &s.status.files;
    (0..files.len()).filter(|&i| q.is_empty() || files[i].path.to_lowercase().contains(&q)).collect()
}

fn list(s: &mut Session, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    if s.loaded && s.status.files.is_empty() {
        return;
    }
    let shown = visible(s);
    // En una fusión entra todo: no hay nada que marcar.
    let merging = s.status.pending.is_some();
    widgets::filter(ui, filter_id(), &mut s.changes.filter, "Filtrar archivos");
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), if merging { Sense::hover() } else { Sense::click() });
    let n = s.status.files.len();
    if merging {
        let text = if n == 1 { "1 archivo".to_owned() } else { format!("{n} archivos") };
        widgets::text_at(ui, r.left() + 14.0, r.center().y, &text, 12.0, REGULAR, p.dim, r.width());
    } else {
        summary(s, &shown, r, &resp, busy, cmds, ui);
    }

    if shown.is_empty() && s.loaded {
        let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 90.0));
        widgets::empty(ui, r, "Ningún archivo coincide", "");
        return;
    }
    let current = s.changes.selected.as_ref().and_then(|p| shown.iter().position(|&i| s.status.files[i].path == *p));
    keys(s, &shown, current, cmds, ui);

    let mut area = egui::ScrollArea::vertical().id_salt(("cambios", s.id)).min_scrolled_height(0.0).auto_shrink(false);
    if std::mem::take(&mut s.changes.reveal) && let Some(row) = current {
        // Solo desplaza si la fila quedó fuera de la vista.
        let h = ui.available_height();
        let off = s.changes.scroll;
        let y = row as f32 * ROW;
        if y < off {
            area = area.vertical_scroll_offset(y);
        } else if y + ROW > off + h {
            area = area.vertical_scroll_offset(y + ROW - h);
        }
    }
    let out = area.show_rows(ui, ROW, shown.len(), |ui, range| {
        for n in range {
            row(s, &shown, n, busy, cmds, ui);
        }
    });
    s.changes.scroll = out.state.unclamped_offset().y;
}

/// Cuántos entran al commit, con la casilla de todos y lo que se hace en bloque.
fn summary(s: &mut Session, shown: &[usize], r: Rect, resp: &egui::Response, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let states: Vec<Tri> = shown.iter().map(|&i| s.state_of(&s.status.files[i])).collect();
    let all = if !states.is_empty() && states.iter().all(|t| *t == Tri::On) {
        Tri::On
    } else if states.iter().all(|t| *t == Tri::Off) {
        Tri::Off
    } else {
        Tri::Some
    };
    widgets::label(resp, Role::CheckBox, "Incluir todos");
    widgets::paint_check(ui, pos2(r.left() + 22.0, r.center().y), 15.0, all, resp.hovered());
    let (n, inc) = (s.status.files.len(), s.included());
    let text = match n {
        1 => format!("{inc} de 1 archivo"),
        _ => format!("{inc} de {n} archivos"),
    };
    widgets::text_at(ui, r.left() + 38.0, r.center().y, &text, 12.0, REGULAR, p.dim, r.width() - 110.0);
    let chosen = s.chosen();
    if !chosen.is_empty() && !busy {
        let n = chosen.len();
        let at = Rect::from_min_max(pos2(r.right() - 66.0, r.top()), pos2(r.right() - 8.0, r.bottom()));
        let row = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(at).layout(row), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tip = if n == 1 { "Descartar el archivo marcado".into() } else { format!("Descartar los {n} archivos marcados") };
            if widgets::icon_btn(ui, Icon::Trash, &tip, false).clicked() {
                cmds.push(Cmd::Show(Box::new(discard_modal(chosen.clone()))));
            }
            let tip = if n == 1 { "Guardar en borrador el archivo marcado".into() } else { format!("Guardar en borrador los {n} archivos marcados") };
            if s.status.head.is_some() && widgets::icon_btn(ui, Icon::Stash, &tip, false).clicked() {
                cmds.push(Cmd::Show(Box::new(Modal::Stash { name: String::new(), files: chosen })));
            }
        });
    }
    if resp.clicked() {
        let paths: Vec<String> = shown.iter().map(|&i| s.status.files[i].path.clone()).collect();
        s.set_included(paths.iter().map(String::as_str), all != Tri::On);
    }
}

fn keys(s: &mut Session, shown: &[usize], current: Option<usize>, cmds: &mut Vec<Cmd>, ui: &Ui) {
    let ctx = ui.ctx();
    if ctx.memory(|m| m.focused().is_some()) || ctx.memory(|m| m.top_modal_layer().is_some()) || shown.is_empty() {
        return;
    }
    let (down, up, space) =
        ctx.input(|i| (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::Space)));
    let path = |n: usize| s.status.files[shown[n]].path.clone();
    let next = match (current, down, up) {
        (None, true, _) | (None, _, true) => Some(0),
        (Some(c), true, _) => Some((c + 1).min(shown.len() - 1)),
        (Some(c), _, true) => Some(c.saturating_sub(1)),
        _ => None,
    };
    if let Some(n) = next.filter(|n| Some(*n) != current) {
        cmds.push(Cmd::SelectFile(path(n)));
        s.changes.marked.clear();
    }
    if space && let Some(c) = current {
        let f = s.status.files[shown[c]].clone();
        if includable(&f) && s.status.pending.is_none() {
            let on = s.state_of(&f) != Tri::On;
            s.set_included(std::iter::once(f.path.as_str()), on);
        }
    }
}

fn row(s: &mut Session, shown: &[usize], n: usize, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let f = s.status.files[shown[n]].clone();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let selected = s.changes.selected.as_ref() == Some(&f.path);
    let marked = s.changes.marked.contains(&f.path);
    let (letter, color, word) = badge(f.kind, p);
    resp.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, selected, format!("{}, {word}", f.path)));
    let r = rect.shrink2(vec2(6.0, 1.0));
    if selected || marked {
        ui.painter().rect_filled(r, 6.0, p.select);
    } else if resp.hovered() || resp.context_menu_opened() {
        ui.painter().rect_filled(r, 6.0, p.hover);
    }
    let y = rect.center().y;

    let state = s.state_of(&f);
    let cr = Rect::from_center_size(pos2(rect.left() + 22.0, y), vec2(28.0, ROW));
    let cresp = ui.interact(cr, resp.id.with("incluir"), Sense::click());
    let merging = s.status.pending.is_some();
    if merging {
        let left = s.status.unresolved.contains(&f.path);
        let (icon, c) = if left { (Icon::Warn, p.del) } else { (Icon::Check, p.add) };
        icons::draw(ui.painter(), cr.center(), 13.0, icon, c);
        widgets::label(&cresp, Role::Image, if left { "Falta resolver" } else { "Listo" });
    } else if includable(&f) {
        cresp.widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, true, state != Tri::Off, format!("Incluir {}", f.path)));
        widgets::paint_check(ui, cr.center(), 15.0, state, cresp.hovered());
    } else {
        icons::draw(ui.painter(), cr.center(), 12.0, Icon::Folder, p.faint);
    }

    let (dir, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
    let bx = rect.right() - 20.0;
    // En una fusión, el estado del conflicto ya se ve a la izquierda.
    if !merging || f.kind != FileKind::Conflicted {
        ui.painter().text(pos2(bx, y), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(11.5), color);
    }
    let x = rect.left() + 38.0;
    let max = bx - 12.0 - x;
    let tone = if state == Tri::Off { p.dim } else { p.text };
    let end = widgets::text_at(ui, x, y, name, 13.0, 460.0, tone, max);
    widgets::text_at(ui, end + 7.0, y, dir, 11.5, REGULAR, p.faint, max - (end - x) - 7.0);

    if cresp.clicked() && includable(&f) && !merging {
        // La casilla de un archivo marcado aplica a todos los marcados.
        let group: Vec<String> = if marked { s.changes.marked.iter().cloned().collect() } else { vec![f.path.clone()] };
        s.set_included(group.iter().map(String::as_str), state != Tri::On);
    } else if resp.clicked() {
        let m = ui.input(|i| i.modifiers);
        let anchor = s.changes.selected.clone();
        if m.shift && let Some(a) = anchor.as_ref().and_then(|a| shown.iter().position(|&i| s.status.files[i].path == *a)) {
            let range = a.min(n)..=a.max(n);
            s.changes.marked = shown[range].iter().map(|&i| s.status.files[i].path.clone()).collect();
        } else if m.command {
            if s.changes.marked.is_empty() && let Some(a) = anchor {
                s.changes.marked.insert(a);
            }
            if !s.changes.marked.remove(&f.path) {
                s.changes.marked.insert(f.path.clone());
            }
        } else {
            s.changes.marked.clear();
            ui.ctx().memory_mut(|m| m.focused().map(|id| m.surrender_focus(id)));
            cmds.push(Cmd::SelectFile(f.path.clone()));
        }
    }
    let resp = match &f.orig {
        Some(o) => resp.on_hover_text(format!("{o}\n→ {}", f.path)),
        // Solo si no cabe: el resto del tiempo estorbaría.
        None if resp.hovered() => {
            let wide = |t: &str, size| widgets::galley(ui, t, size, 460.0, tone, f32::INFINITY).size().x;
            if wide(name, 13.0) + 7.0 + wide(dir, 11.5) > max { resp.on_hover_text(&f.path) } else { resp }
        }
        None => resp,
    };
    if resp.double_clicked() {
        cmds.push(Cmd::OpenEditor(Some(f.path.clone())));
    }
    resp.context_menu(|ui| {
        let group: Vec<FileChange> = if marked {
            s.status.files.iter().filter(|x| s.changes.marked.contains(&x.path)).cloned().collect()
        } else {
            vec![f.clone()]
        };
        let many = group.len() > 1;
        if many {
            if widgets::item(ui, "Incluir en el commit", true) {
                s.set_included(group.iter().map(|x| x.path.as_str()), true);
            }
            if widgets::item(ui, "Quitar del commit", true) {
                s.set_included(group.iter().map(|x| x.path.as_str()), false);
            }
        } else {
            if widgets::item(ui, "Abrir en el editor", f.kind != FileKind::Deleted) {
                cmds.push(Cmd::OpenEditor(Some(f.path.clone())));
            }
            if widgets::item(ui, "Mostrar en su carpeta", f.kind != FileKind::Deleted) {
                cmds.push(Cmd::Reveal(Some(f.path.clone())));
            }
            if widgets::item(ui, "Copiar ruta", true) {
                cmds.push(Cmd::CopyText(f.path.clone()));
            }
            if f.untracked {
                widgets::separator(ui);
                if widgets::item(ui, "Ignorar este archivo", !busy) {
                    cmds.push(Cmd::Ignore(format!("/{}", f.path)));
                }
                if let Some((_, ext)) = name.rsplit_once('.').filter(|x| !x.0.is_empty())
                    && widgets::item(ui, &format!("Ignorar todos los .{ext}"), !busy) {
                        cmds.push(Cmd::Ignore(format!("*.{ext}")));
                    }
            }
        }
        widgets::separator(ui);
        let ok = !busy && s.status.pending.is_none() && group.iter().all(|x| !x.submodule && x.kind != FileKind::Conflicted);
        // Cada opción dice sobre qué actúa: la fila elegida y las casillas son cosas distintas.
        let short = match name.char_indices().nth(26) {
            Some((n, _)) => format!("{}…", &name[..n]),
            None => name.to_owned(),
        };
        let what = if many { format!("los {} seleccionados", group.len()) } else { short };
        let chosen = s.chosen();
        let all = format!("los {} marcados", chosen.len());
        let same = chosen.len() == group.len() && group.iter().all(|g| chosen.contains(g));
        let bulk = chosen.len() > 1 && !same && !busy && s.status.pending.is_none();
        let mut sets = vec![(what, group, ok)];
        if bulk {
            sets.push((all, chosen, true));
        }
        for (what, files, ok) in &sets {
            if widgets::item(ui, &format!("Guardar {what} en borrador…"), *ok && s.status.head.is_some()) {
                cmds.push(Cmd::Show(Box::new(Modal::Stash { name: String::new(), files: files.clone() })));
            }
        }
        widgets::separator(ui);
        for (what, files, ok) in sets {
            if widgets::danger_item(ui, &format!("Descartar {what}…"), ok) {
                cmds.push(Cmd::Show(Box::new(discard_modal(files))));
            }
        }
    });
}

pub fn discard_modal(files: Vec<FileChange>) -> Modal {
    let body = match &files[..] {
        [f] => format!("{} volverá a como estaba en el último commit. Lo descartado queda en la Papelera.", f.path),
        _ => {
            // Se nombran algunos: que se note si se coló uno que no tocaba.
            let mut names: Vec<&str> = files.iter().take(6).map(|f| f.path.as_str()).collect();
            let more = format!("y {} más", files.len() - names.len());
            if files.len() > names.len() {
                names.push(&more);
            }
            let new = files.iter().filter(|f| f.kind == FileKind::New).count();
            let gone = match new {
                0 => String::new(),
                1 => " 1 es nuevo y desaparecerá de la carpeta.".into(),
                _ => format!(" {new} son nuevos y desaparecerán de la carpeta."),
            };
            let n = files.len();
            format!("{n} archivos completos volverán al último commit.{gone} Quedan en la Papelera.\n\n{}", names.join("\n"))
        }
    };
    Modal::confirm("Descartar cambios", &body, "Descartar", Cmd::Discard(files))
}

fn commit_box(s: &mut Session, busy: bool, ai: Option<Writer>, short: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    ui.spacing_mut().item_spacing.y = 8.0;
    let writing = s.writing.is_some();
    let (title, text) = (Id::unique("resumen"), Id::unique("descripción"));
    let on = ui.memory(|m| m.focused()).is_some_and(|f| f == title || f == text);
    let edge = if on { p.accent.gamma_multiply(0.7) } else { p.line };
    // Resumen y descripción son un solo mensaje: van en una sola caja.
    Frame::new().fill(p.panel).stroke(Stroke::new(1.0, edge)).corner_radius(9.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        summary_field(s, title, ai, cmds, ui);
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range().shrink(10.0), y, Stroke::new(1.0, p.line));
        egui::ScrollArea::vertical().id_salt("cuerpo").max_height(if short { 60.0 } else { 120.0 }).show(ui, |ui| {
            let body = ui.add_enabled(
                !writing,
                egui::TextEdit::multiline(&mut s.draft.body)
                    .id(text)
                    .hint_text("Descripción (opcional)")
                    .desired_rows(if short { 1 } else { 3 })
                    .desired_width(f32::INFINITY)
                    .frame(Frame::new().inner_margin(Margin::symmetric(11, 8))),
            );
            widgets::name_field(ui, &body, "Descripción");
        });
    });
    if s.status.head.is_some() {
        let mut amend = s.draft.amend;
        let check = ui.add_enabled_ui(!writing, |ui| widgets::check(ui, &mut amend, "Corregir el último commit")).inner;
        if check.changed() {
            cmds.push(Cmd::SetAmend(amend));
        }
        if amend && s.status.published() && s.status.ahead == 0 {
            let t = "Ese commit ya está en el remoto: después tendrás que forzar el envío.";
            ui.label(egui::RichText::new(t).size(11.5).color(p.accent_text));
        }
    }
    let n = s.included();
    let what = match (s.draft.amend, n) {
        (true, _) => "Corregir último commit".to_owned(),
        (_, 0) => "Nada incluido".to_owned(),
        (_, 1) => "Commit de 1 archivo".to_owned(),
        _ => format!("Commit de {n} archivos"),
    };
    let text = match &s.status.branch {
        Some(b) if n > 0 && !s.draft.amend => format!("{what} en {b}"),
        _ => what,
    };
    let ready = can_commit(s, busy);
    let btn = Btn::new(&text).kind(Kind::Primary).width(ui.available_width()).height(34.0).enabled(ready);
    if btn.show(ui).on_hover_text(if ready { "⌘ Intro" } else { missing(s) }).clicked() {
        cmds.push(Cmd::Commit);
    }
}

/// El título del commit, con el botón que lo escribe por ti.
fn summary_field(s: &mut Session, id: Id, ai: Option<Writer>, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let len = s.draft.summary.chars().count();
    let writing = s.writing.is_some();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let room = if ai.is_some() || writing { 33.0 } else { 0.0 };
        let waiting = format!("{} está escribiendo…", ai.unwrap_or_default().name());
        let sum = ui.add_enabled(
            !writing,
            egui::TextEdit::singleline(&mut s.draft.summary)
                .id(id)
                .hint_text(if writing { waiting.as_str() } else { "Resumen del commit" })
                .desired_width(ui.available_width() - room)
                .frame(Frame::new().inner_margin(Margin { left: 11, right: if len > 50 { 32 } else { 6 }, top: 9, bottom: 9 })),
        );
        widgets::name_field(ui, &sum, "Resumen del commit");
        if len > 50 {
            // Pasado de 72 la mayoría de herramientas corta el título.
            let c = if len > 72 { p.del } else { p.faint };
            let at = sum.rect.right_center() - vec2(6.0, 0.0);
            ui.painter().text(at, egui::Align2::RIGHT_CENTER, len, egui::FontId::proportional(11.0), c);
        }
        if writing {
            if widgets::icon_btn(ui, Icon::Close, "Dejar de escribir", false).clicked() {
                cmds.push(Cmd::CancelWrite);
            }
        } else if let Some(by) = ai {
            let can = can_write(s);
            let b = ui.add_enabled_ui(can, |ui| widgets::icon_btn(ui, Icon::Spark, "Generar mensaje", false)).inner;
            if b.on_hover_text(format!("{} {}", by.name(), by.terms())).on_disabled_hover_text("Marca algún archivo para generar el mensaje").clicked() {
                cmds.push(Cmd::Write);
            }
        }
    });
}

fn diff_side(
    s: &mut Session,
    f: &FileChange,
    busy: bool,
    split: &mut bool,
    opts: &mut Options,
    cmds: &mut Vec<Cmd>,
    ui: &mut Ui,
) {
    let p = pal(ui);
    header(ui, &f.path, f.orig.as_deref(), Some(f.kind), &s.changes.pane, split, opts, cmds);
    if f.kind == FileKind::Conflicted {
        let left = s.status.unresolved.contains(&f.path);
        let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
        Frame::new().fill(p.select).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(if left { "Las dos ramas cambiaron este archivo." } else { "Resuelto: quedará como se ve aquí." });
                for (t, c) in [
                    ("Usar mi versión", Cmd::Resolve(f.path.clone(), Side::Ours)),
                    ("Usar la otra", Cmd::Resolve(f.path.clone(), Side::Theirs)),
                    ("Editar a mano", Cmd::OpenEditor(Some(f.path.clone()))),
                ] {
                    if Btn::new(t).height(26.0).enabled(!busy).show(ui).clicked() {
                        cmds.push(c);
                    }
                }
            });
        });
        ui.spacing_mut().item_spacing.y = gap;
    }
    if f.submodule {
        let r = ui.available_rect_before_wrap();
        let c = r.center();
        let b = if f.untracked {
            "Es otro repositorio Git dentro de este. No se incluye en el commit."
        } else {
            "El submódulo apunta a otro commit. Inclúyelo para guardar esa referencia."
        };
        widgets::empty(ui, r, "Submódulo", b);
        let at = Rect::from_center_size(c + vec2(0.0, 64.0), vec2(160.0, 30.0));
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
            if Btn::new("Abrir repositorio").icon(Icon::Folder).width(160.0).show(ui).clicked() {
                cmds.push(Cmd::Open(s.info.root.join(&f.path)));
            }
        });
        return;
    }
    let mut events = Vec::new();
    if let Some(d) = body(ui, &mut s.changes.pane) {
        let selectable = divisible(f) && d.selectable() && !opts.ignore_space;
        let mut view = std::mem::take(&mut s.changes.pane.view);
        {
            let inc = |i: usize| s.line_included(&f.path, i);
            let id = Id::unique(("diff", s.id, &f.path));
            view.show(ui, id, &d, *split, selectable.then_some(&inc as &dyn Fn(usize) -> bool), &mut events);
        }
        s.changes.pane.view = view;
        for e in events {
            match e {
                DiffEvent::Include(r, on) => s.include_lines(&f.path, r, on),
                DiffEvent::Discard(r) => {
                    let lines: Vec<bool> = (0..d.lines.len()).map(|i| r.contains(&i) && d.is_change(i)).collect();
                    let n = lines.iter().filter(|x| **x).count();
                    let body = if n == 1 {
                        format!("Se quitará esa línea de {}. Queda una copia del archivo en la Papelera.", f.path)
                    } else {
                        format!("Se quitarán esas {n} líneas de {}. Queda una copia del archivo en la Papelera.", f.path)
                    };
                    let c = Cmd::DiscardLines(f.path.clone(), lines);
                    cmds.push(Cmd::Show(Box::new(Modal::confirm("Descartar líneas", &body, "Descartar", c))));
                }
            }
        }
    }
}

/// Encabezado del diff, común a Cambios e Historial.
#[allow(clippy::too_many_arguments)]
pub fn header(
    ui: &mut Ui,
    path: &str,
    orig: Option<&str>,
    kind: Option<FileKind>,
    pane: &DiffPane,
    split: &mut bool,
    opts: &mut Options,
    cmds: &mut Vec<Cmd>,
) {
    let p = pal(ui);
    // El diff empieza justo debajo de la línea.
    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let inner = rect.shrink2(vec2(14.0, 0.0));
    let mut left = 0.0;
    ui.scope_builder(UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        // En una imagen, un video o un binario no hay líneas que acomodar.
        let lines = pane.preview.is_none() && pane.diff.as_ref().is_none_or(|d| !d.binary);
        let (icon, tip) =
            if *split { (Icon::Unified, "Ver en una columna") } else { (Icon::Split, "Ver en dos columnas") };
        if lines && widgets::icon_btn(ui, icon, tip, false).clicked() {
            *split = !*split;
            cmds.push(Cmd::SaveConfig);
        }
        if lines && widgets::icon_btn(ui, Icon::Expand, "Mostrar el archivo entero", opts.whole_file).clicked() {
            opts.whole_file = !opts.whole_file;
            cmds.push(Cmd::ReloadDiff);
        }
        let g = Btn::new("Ignorar espacios").kind(if opts.ignore_space { Kind::On } else { Kind::Ghost }).height(24.0);
        let tip = if opts.ignore_space {
            "Volver a mostrar los cambios de espacios. Mientras tanto no se pueden elegir líneas."
        } else {
            "Ocultar cambios que solo son de espacios"
        };
        if lines && g.show(ui).on_hover_text(tip).clicked() {
            opts.ignore_space = !opts.ignore_space;
            cmds.push(Cmd::ReloadDiff);
        }
        if crate::markdown::is_markdown(path) || crate::media::is_svg(path) {
            let b = Btn::new("Vista previa").kind(if opts.preview { Kind::On } else { Kind::Ghost }).height(24.0);
            let tip = if opts.preview { "Volver al código" } else { "Ver el resultado" };
            if b.show(ui).on_hover_text(tip).clicked() {
                opts.preview = !opts.preview;
                cmds.push(Cmd::ReloadDiff);
            }
        }
        if let Some(d) = &pane.diff {
            ui.add_space(6.0);
            for (sign, n, c) in [("−", d.deleted, p.del), ("+", d.added, p.add)] {
                if n > 0 {
                    ui.label(egui::RichText::new(format!("{sign}{n}")).size(12.0).color(c));
                }
            }
        }
        left = ui.min_rect().left();
    });
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let y = rect.center().y;
    let max = left - inner.left() - 12.0;
    let mut x = widgets::text_at(ui, inner.left(), y, name, 13.0, SEMIBOLD, p.text, max);
    if let Some(k) = kind.filter(|k| *k != FileKind::Modified) {
        let (_, c, word) = badge(k, p);
        x = widgets::chip(ui, x + 8.0, y, word, c, max - (x - inner.left()) - 8.0) - 5.0;
    }
    let sub = orig.map_or_else(|| dir.to_owned(), |o| format!("antes {o}"));
    widgets::text_at(ui, x + 8.0, y, &sub, 12.0, REGULAR, p.faint, max - (x - inner.left()) - 8.0);
    ui.spacing_mut().item_spacing.y = gap;
}

/// Resuelve los casos sin texto que mostrar; si hay diff, lo devuelve.
pub fn body(ui: &mut Ui, pane: &mut DiffPane) -> Option<std::sync::Arc<crate::git::diff::Diff>> {
    let r = ui.available_rect_before_wrap();
    if let Some(e) = &pane.error {
        widgets::empty(ui, r, "No se pudo leer el diff", e);
        return None;
    }
    if let Some(p) = &mut pane.preview {
        p.show(ui, egui::Id::unique(("vista previa", format!("{:?}", pane.key))));
        return None;
    }
    let d = pane.diff.clone()?;
    if d.binary {
        let t = match pane.sizes {
            (Some(a), Some(b)) => format!("Pasó de {} a {}.", widgets::bytes(a), widgets::bytes(b)),
            (None, Some(b)) => format!("Pesa {}.", widgets::bytes(b)),
            (Some(a), None) => format!("Pesaba {}.", widgets::bytes(a)),
            _ => String::new(),
        };
        widgets::empty(ui, r, "Archivo binario", &t);
        return None;
    }
    if d.lines.is_empty() {
        let mode = d.header.contains("old mode");
        let t = if mode {
            "Solo cambiaron los permisos del archivo."
        } else if d.header.contains("rename from") {
            "Se movió sin cambiar su contenido."
        } else {
            "El archivo está vacío o sus cambios son solo de espacios."
        };
        widgets::empty(ui, r, "Sin líneas cambiadas", t);
        return None;
    }
    if d.truncated {
        ui.add_space(6.0);
        let t = "Este diff es enorme: se muestran los primeros 12 MB. El archivo solo puede incluirse completo.";
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(egui::RichText::new(t).size(12.0).color(pal(ui).accent_text));
        });
    }
    Some(d)
}
