//! Panel lateral: repositorio abierto y, debajo, todos los repositorios o sus ramas.

use super::icons::{self, Icon};
use super::modals::Modal;
use super::palette::{Scope, tilde};
use super::session::{Session, Tab};
use super::theme::{REGULAR, SEMIBOLD, pal};
use super::topbar::drag_area;
use super::{App, Cmd, logo, repolist, widgets};
use egui::{Rect, Role, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

const ROW: f32 = 27.0;

enum Row {
    Section(usize, &'static str, usize),
    Branch(usize),
    Stash(usize),
    Sub(usize),
}

fn rows(s: &Session) -> Vec<Row> {
    let r = &s.refs;
    let mut v = Vec::with_capacity(r.branches.len() + 8);
    let locals: Vec<usize> = (0..r.branches.len()).filter(|&i| !r.branches[i].remote).collect();
    v.push(Row::Section(0, "Ramas", locals.len()));
    if s.open_sections[0] {
        v.extend(locals.into_iter().map(Row::Branch));
    }
    if !r.remote_only.is_empty() {
        v.push(Row::Section(1, "Solo en el remoto", r.remote_only.len()));
        if s.open_sections[1] {
            v.extend(r.remote_only.iter().map(|&i| Row::Branch(i)));
        }
    }
    if !r.stashes.is_empty() {
        v.push(Row::Section(2, "Borradores", r.stashes.len()));
        if s.open_sections[2] {
            v.extend((0..r.stashes.len()).map(Row::Stash));
        }
    }
    if !r.submodules.is_empty() {
        v.push(Row::Section(3, "Submódulos", r.submodules.len()));
        if s.open_sections[3] {
            v.extend((0..r.submodules.len()).map(Row::Sub));
        }
    }
    v
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    drag_area(ui, Rect::from_min_size(full.min, vec2(full.width(), 40.0)), "arrastre lateral");
    let mut top = full.top() + 40.0;
    if app.session.is_some() {
        card(app, Rect::from_min_size(pos2(full.left() + 8.0, top), vec2(full.width() - 16.0, 46.0)), ui);
        top += 54.0;
        let tabs = Rect::from_min_size(pos2(full.left() + 8.0, top), vec2(full.width() - 16.0, 30.0));
        let on = usize::from(!app.cfg.side_repos);
        ui.scope_builder(UiBuilder::new().max_rect(tabs), |ui| {
            let items = [("Repositorios", None), ("Ramas", None)];
            if let Some(i) = widgets::segmented(ui, "vista lateral", on, &items) {
                app.cmds.push(Cmd::SideRepos(i == 0));
            }
        });
        top += 38.0;
    }
    let foot = Rect::from_min_max(pos2(full.left() + 6.0, full.bottom() - 40.0), pos2(full.right() - 8.0, full.bottom() - 6.0));
    let center = egui::Layout::left_to_right(egui::Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(foot).layout(center), |ui| repolist::footer(app, ui));

    let body = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), foot.top() - 4.0));
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        let busy = app.busy.is_some();
        match &mut app.session {
            Some(s) if !app.cfg.side_repos => branches(s, busy, &mut app.cmds, ui),
            _ => repolist::show(app, ui),
        }
    });
}

/// Repositorio abierto. Al hacer clic se busca otro por nombre.
fn card(app: &mut App, r: Rect, ui: &mut Ui) {
    let p = pal(ui);
    let Some(s) = &app.session else { return };
    let cmds = &mut app.cmds;
    let resp = ui.interact(r, ui.scope_id().with("repo"), Sense::click());
    widgets::label(&resp, Role::Button, &format!("Repositorio {}", s.name));
    ui.painter().rect(
        r,
        9.0,
        if resp.hovered() { p.hover } else { p.panel },
        Stroke::new(1.0, if resp.has_focus() { p.accent } else { p.line }),
        egui::StrokeKind::Inside,
    );
    let mark = Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(25.0, 22.0));
    logo::draw(ui.painter(), mark, p.text, p.accent);
    let max = r.width() - 67.0;
    widgets::text_at(ui, r.left() + 41.0, r.top() + 16.0, &s.name, 13.5, SEMIBOLD, p.text, max);
    let parent = s.info.root.parent().map(tilde).unwrap_or_default();
    let g = widgets::path_galley(ui, &parent, 11.0, p.faint, max);
    ui.painter().galley(pos2(r.left() + 41.0, r.top() + 32.0 - g.size().y / 2.0), g, p.faint);
    icons::draw(ui.painter(), pos2(r.right() - 15.0, r.center().y), 11.0, Icon::Down, p.faint);
    if resp.on_hover_text("Cambiar de repositorio (⌘T)").clicked() {
        cmds.push(Cmd::Palette(Scope::Repos));
    }
}

/// Ramas, stashes y submódulos del repositorio abierto.
fn branches(s: &mut Session, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let rows = rows(s);
    ui.spacing_mut().item_spacing.y = 0.0;
    // Lista única y virtual: miles de ramas remotas no pesan.
    egui::ScrollArea::vertical().id_salt("ramas").auto_shrink(false).show_rows(ui, ROW, rows.len(), |ui, range| {
        for row in &rows[range] {
            match *row {
                Row::Section(k, name, n) => section(s, k, name, n, busy, cmds, ui),
                Row::Branch(i) => branch(s, i, busy, cmds, ui),
                Row::Stash(i) => stash(s, i, busy, cmds, ui),
                Row::Sub(i) => submodule(s, i, cmds, ui),
            }
        }
    });
}

fn section(s: &mut Session, k: usize, name: &str, n: usize, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let open = s.open_sections[k];
    let (rect, resp) = widgets::group(ui, name, n, open, ROW);
    let y = rect.center().y + 2.0;
    if k == 0 && !busy {
        let r = Rect::from_center_size(pos2(rect.right() - 20.0, y), vec2(22.0, 22.0));
        let plus = ui.interact(r, ui.scope_id().with("nueva rama"), Sense::click());
        widgets::label(&plus, Role::Button, "Nueva rama");
        if plus.hovered() || plus.has_focus() {
            ui.painter().rect_filled(r, 5.0, p.hover);
        }
        icons::draw(ui.painter(), r.center(), 12.0, Icon::Plus, p.dim);
        if plus.on_hover_text("Nueva rama (⇧⌘N)").clicked() {
            cmds.push(Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None })));
            return;
        }
    }
    if resp.clicked() {
        s.open_sections[k] = !open;
    }
}

fn base(ui: &mut Ui, on: bool) -> (Rect, egui::Response) {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let r = rect.shrink2(vec2(8.0, 1.0));
    if on {
        ui.painter().rect_filled(r, 6.0, p.select);
    } else if resp.hovered() || resp.has_focus() || resp.context_menu_opened() {
        ui.painter().rect_filled(r, 6.0, p.hover);
    }
    (r, resp)
}

fn branch(s: &Session, i: usize, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let b = &s.refs.branches[i];
    let current = !b.remote && s.status.branch.as_deref() == Some(&b.name);
    let (r, resp) = base(ui, current);
    widgets::label(&resp, Role::Button, &format!("Rama {}", b.name));
    let y = r.center().y;
    icons::draw(ui.painter(), pos2(r.left() + 14.0, y), 12.0, Icon::Branch, if current { p.accent_text } else { p.faint });
    let mut right = r.right() - 8.0;
    if current && (s.status.ahead > 0 || s.status.behind > 0) {
        let mut t = String::new();
        if s.status.behind > 0 {
            t += &format!("↓{} ", s.status.behind);
        }
        if s.status.ahead > 0 {
            t += &format!("↑{}", s.status.ahead);
        }
        let g = widgets::galley(ui, t.trim(), 11.0, SEMIBOLD, p.accent_text, 80.0);
        right -= g.size().x;
        ui.painter().galley(pos2(right, y - g.size().y / 2.0), g, p.accent_text);
        right -= 6.0;
    }
    let over = !current && !busy && ui.rect_contains_pointer(r) && !ui.ctx().memory(|m| m.top_modal_layer().is_some());
    let mut go = false;
    if over {
        let at = Rect::from_center_size(pos2(r.right() - 34.0, y), vec2(60.0, 20.0));
        let b = ui.interact(at, resp.id.with("cambiar"), Sense::click());
        widgets::label(&b, Role::Button, "Cambiar a esta rama");
        ui.painter().rect_filled(at, 5.0, if b.hovered() { p.select } else { p.raised });
        let c = if b.hovered() { p.accent_text } else { p.text };
        ui.painter().text(at.center(), egui::Align2::CENTER_CENTER, "Cambiar", egui::FontId::proportional(11.5), c);
        right = at.left() - 4.0;
        go = b.clicked();
    }
    let color = if current { p.text } else { p.dim };
    let x = r.left() + 27.0;
    widgets::text_at(ui, x, y, &b.name, 13.0, if current { SEMIBOLD } else { REGULAR }, color, right - x);
    let tip = match &b.worktree {
        Some(w) => format!("{}\nEn uso en {w}", b.name),
        None => format!("{}\nÚltimo commit {}", b.name, widgets::ago(b.time)),
    };
    let resp = resp.on_hover_text(tip);
    let switch = || Cmd::Switch { name: b.name.clone(), remote: b.remote };
    if go || resp.double_clicked() && !current && !busy {
        cmds.push(switch());
    }
    resp.context_menu(|ui| {
        if widgets::item(ui, "Cambiar a esta rama", !current && !busy) {
            cmds.push(switch());
        }
        if !current && s.status.branch.is_some() {
            let t = format!("Fusionar en {}", s.branch_label());
            if widgets::item(ui, &t, !busy && s.status.pending.is_none()) {
                cmds.push(Cmd::Merge(b.name.clone()));
            }
        }
        if widgets::item(ui, "Nueva rama desde aquí…", !busy) {
            cmds.push(Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: Some(b.name.clone()) })));
        }
        if widgets::item(ui, "Copiar nombre", true) {
            cmds.push(Cmd::CopyText(b.name.clone()));
        }
        if !b.remote {
            widgets::separator(ui);
            if widgets::item(ui, "Renombrar…", !busy) {
                cmds.push(Cmd::Show(Box::new(Modal::RenameBranch { old: b.name.clone(), new: b.name.clone() })));
            }
            if widgets::danger_item(ui, "Eliminar…", !current && !busy) {
                cmds.push(Cmd::Show(Box::new(Modal::confirm(
                    "Eliminar rama",
                    &format!("Se eliminará {} de este equipo. Los commits que solo estén en ella se perderán.", b.name),
                    "Eliminar rama",
                    Cmd::DeleteBranch(b.name.clone()),
                ))));
            }
        }
    });
}

fn stash(s: &Session, i: usize, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let st = &s.refs.stashes[i];
    let (r, resp) = base(ui, s.history.selected.as_ref() == Some(&st.sha) && s.tab == Tab::History);
    let name = st.name();
    widgets::label(&resp, Role::Button, &format!("Borrador {name}"));
    let y = r.center().y;
    icons::draw(ui.painter(), pos2(r.left() + 14.0, y), 12.0, Icon::Stash, p.faint);
    widgets::text_at(ui, r.left() + 27.0, y, name, 13.0, REGULAR, p.dim, r.width() - 34.0);
    let resp = resp.on_hover_text(format!("{}\nGuardado {}", st.message, widgets::ago(st.time)));
    resp.context_menu(|ui| {
        if widgets::item(ui, "Recuperar cambios", !busy) {
            cmds.push(Cmd::StashPop(st.sha.clone()));
        }
        if widgets::danger_item(ui, "Eliminar…", !busy) {
            cmds.push(Cmd::Show(Box::new(Modal::drop_stash(st))));
        }
    });
    if resp.clicked() {
        cmds.push(Cmd::ShowStash(st.sha.clone()));
    }
}

fn submodule(s: &Session, i: usize, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let path = &s.refs.submodules[i];
    let (r, resp) = base(ui, false);
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    widgets::label(&resp, Role::Button, &format!("Submódulo {path}"));
    let y = r.center().y;
    icons::draw(ui.painter(), pos2(r.left() + 14.0, y), 12.0, Icon::Folder, p.faint);
    let x = widgets::text_at(ui, r.left() + 27.0, y, name, 13.0, REGULAR, p.dim, r.width() - 34.0);
    widgets::text_at(ui, x + 6.0, y, dir, 11.0, REGULAR, p.faint, r.right() - x - 12.0);
    if resp.on_hover_text(format!("Abrir {path}")).clicked() {
        cmds.push(Cmd::Open(s.info.root.join(path)));
    }
}
