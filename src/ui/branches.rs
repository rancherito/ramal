//! Ramas, borradores y submódulos del repositorio abierto, en el panel que se
//! abre desde la barra.

use super::icons::{self, Icon};
use super::modals::Modal;
use super::session::{Session, Tab};
use super::theme::{REGULAR, SEMIBOLD, pal};
use super::widgets::{self, Btn, Kind};
use super::{App, Cmd};
use egui::{Id, Rect, Role, Sense, Ui, pos2, vec2};

const ROW: f32 = 29.0;

pub enum Row {
    Section(usize, &'static str, usize),
    Branch(usize),
    Stash(usize),
    Sub(usize),
}

pub fn filter_id() -> Id {
    Id::unique("filtro de ramas")
}

/// Con algo escrito solo queda lo que coincide, aunque su grupo esté cerrado.
pub fn rows(s: &Session, query: &str) -> Vec<Row> {
    let r = &s.refs;
    let q = query.trim().to_lowercase();
    let hit = |name: &str| q.is_empty() || name.to_lowercase().contains(&q);
    let branch = |i: &usize| hit(&r.branches[*i].name);
    let locals: Vec<usize> = (0..r.branches.len()).filter(|&i| !r.branches[i].remote).filter(branch).collect();
    let remote: Vec<usize> = r.remote_only.iter().copied().filter(branch).collect();
    let stashes: Vec<usize> = (0..r.stashes.len()).filter(|&i| hit(r.stashes[i].name())).collect();
    let subs: Vec<usize> = (0..r.submodules.len()).filter(|&i| hit(&r.submodules[i])).collect();
    let mut v = Vec::with_capacity(r.branches.len() + 8);
    let mut part = |k: usize, title: &'static str, items: Vec<usize>, row: fn(usize) -> Row| {
        if !items.is_empty() {
            v.push(Row::Section(k, title, items.len()));
            if s.open_sections[k] || !q.is_empty() {
                v.extend(items.into_iter().map(row));
            }
        }
    };
    part(0, "Ramas", locals, Row::Branch);
    part(1, "Solo en el remoto", remote, Row::Branch);
    part(2, "Borradores", stashes, Row::Stash);
    part(3, "Submódulos", subs, Row::Sub);
    v
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let busy = app.busy.is_some();
    let Some(s) = &mut app.session else { return };
    let (pick, cmds) = (&mut app.picker, &mut app.cmds);
    let p = pal(ui);
    let keys = pick.keys(ui.ctx(), filter_id());
    ui.spacing_mut().item_spacing.y = 0.0;
    if widgets::filter(ui, filter_id(), &mut pick.query, "Filtrar ramas y borradores").changed() {
        pick.restart();
    }
    let rows = rows(s, &pick.query);
    // El teclado recorre las ramas a las que se puede cambiar.
    let other = |i: usize| s.refs.branches[i].remote || s.status.branch.as_deref() != Some(&s.refs.branches[i].name);
    let stops: Vec<usize> = (0..rows.len()).filter(|&n| matches!(rows[n], Row::Branch(i) if other(i))).collect();
    let (at, go) = pick.walk(keys, &stops, |_| true);
    if go && !busy && let Some(Row::Branch(i)) = at.map(|n| &rows[n]) {
        let b = &s.refs.branches[*i];
        cmds.push(Cmd::Switch { name: b.name.clone(), remote: b.remote });
    }

    egui::Panel::bottom("pie de ramas").frame(widgets::foot()).show(ui, |ui| {
        let new = Btn::new("Nueva rama").icon(Icon::Plus).kind(Kind::Ghost).enabled(!busy);
        if new.show(ui).on_hover_text("⇧⌘N").clicked() {
            cmds.push(Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None })));
        }
    });
    if rows.is_empty() {
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            let t = if pick.query.is_empty() { "Aún no hay ramas" } else { "Ninguna rama coincide" };
            ui.label(egui::RichText::new(t).color(p.faint))
        });
        return;
    }
    ui.add_space(6.0);
    // Lista única y virtual: miles de ramas remotas no pesan.
    let area = egui::ScrollArea::vertical().id_salt("ramas").auto_shrink(false);
    pick.scroll(area, at, ROW).show_rows(ui, ROW, rows.len(), |ui, range| {
        for n in range {
            match rows[n] {
                Row::Section(k, name, count) => section(s, k, name, count, ui),
                Row::Branch(i) => branch(s, i, at == Some(n), busy, cmds, ui),
                Row::Stash(i) => stash(s, i, busy, cmds, ui),
                Row::Sub(i) => submodule(s, i, cmds, ui),
            }
        }
    });
}

fn section(s: &mut Session, k: usize, name: &str, n: usize, ui: &mut Ui) {
    let open = s.open_sections[k];
    if widgets::group(ui, name, n, open, ROW).1.clicked() {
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

fn branch(s: &Session, i: usize, on: bool, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let p = pal(ui);
    let b = &s.refs.branches[i];
    let current = !b.remote && s.status.branch.as_deref() == Some(&b.name);
    let (r, resp) = base(ui, current);
    if on {
        widgets::cursor(ui, r);
    }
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
    let color = if current { p.text } else { p.dim };
    let x = r.left() + 30.0;
    widgets::text_at(ui, x, y, &b.name, 13.0, if current { SEMIBOLD } else { REGULAR }, color, right - x);
    let tip = match &b.worktree {
        Some(w) => format!("{}\nEn uso en {w}", b.name),
        None => format!("{}\nÚltimo commit {}", b.name, widgets::ago(b.time)),
    };
    let resp = resp.on_hover_text(tip);
    let switch = || Cmd::Switch { name: b.name.clone(), remote: b.remote };
    if resp.clicked() && !current && !busy {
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
    widgets::text_at(ui, r.left() + 30.0, y, name, 13.0, REGULAR, p.dim, r.width() - 38.0);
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
    let x = widgets::text_at(ui, r.left() + 30.0, y, name, 13.0, REGULAR, p.dim, r.width() - 38.0);
    widgets::text_at(ui, x + 6.0, y, dir, 11.0, REGULAR, p.faint, r.right() - x - 12.0);
    if resp.on_hover_text(format!("Abrir {path}")).clicked() {
        cmds.push(Cmd::Open(s.info.root.join(path)));
    }
}
