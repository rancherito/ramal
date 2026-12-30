//! Lista de repositorios del panel lateral: todos a la vista, con su estado.

use super::icons::Icon;
use super::modals::Modal;
use super::palette::tilde;
use super::theme::{REGULAR, SEMIBOLD, pal};
use super::widgets::{self, Btn, Kind};
use super::{App, Cmd, Tool};
use crate::repos::Summary;
use egui::{Id, Key, Popup, Rect, Role, Sense, Ui, pos2, vec2};
use std::collections::BTreeMap;

const ROW: f32 = 27.0;
const RECENT: usize = 5;

/// Un dueño con más que esto se reparte por el comienzo del nombre.
const MANY: usize = 12;

enum Row {
    /// `pending`: cuántos esperan algo, para verlo también con el grupo cerrado.
    Group { key: String, title: String, n: usize, open: bool, pending: usize },
    /// Posición en la lista de la configuración, y si el grupo ya dice el comienzo del nombre.
    Repo(usize, bool),
}

/// «web - docs» → («web», «docs»).
fn prefix(name: &str) -> Option<(&str, &str)> {
    name.split_once(" - ").map(|(a, b)| (a.trim(), b.trim())).filter(|(a, b)| !a.is_empty() && !b.is_empty())
}

/// Separa por el comienzo del nombre los que comparten uno; el resto queda junto.
fn by_prefix(names: &[(usize, String)]) -> (Vec<(String, Vec<usize>)>, Vec<usize>) {
    let mut found: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, n) in names {
        if let Some((a, _)) = prefix(n) {
            found.entry(a.to_owned()).or_default().push(*i);
        }
    }
    found.retain(|_, v| v.len() > 2);
    let rest = names.iter().filter(|(i, _)| !found.values().any(|v| v.contains(i))).map(|x| x.0).collect();
    (found.into_iter().collect(), rest)
}

fn matches(app: &App, i: usize, q: &str) -> bool {
    let r = &app.cfg.repos[i];
    let name = r.label().to_lowercase();
    let folder = crate::git::status::name_of(&r.path).to_lowercase();
    // Cada palabra puede estar en cualquier orden: «docs web» encuentra «web - docs».
    q.split_whitespace().all(|w| name.contains(w) || folder.contains(w))
}

fn pending(app: &App, i: usize) -> bool {
    let k = app.repos.get(&app.cfg.repos[i].path);
    k.and_then(|k| k.summary.as_ref()).is_some_and(Summary::pending)
}

fn rows(app: &App) -> Vec<Row> {
    let repos = &app.cfg.repos;
    let q = app.repo_filter.trim().to_lowercase();
    if !q.is_empty() || app.only_pending {
        return (0..repos.len())
            .filter(|&i| matches(app, i, &q) && (!app.only_pending || pending(app, i)))
            .map(|i| Row::Repo(i, false))
            .collect();
    }
    let mut v = Vec::with_capacity(repos.len() + 8);
    let mut group = |key: &str, title: &str, items: Vec<usize>, short: bool| {
        if !items.is_empty() {
            let open = !app.cfg.closed_groups.iter().any(|g| g == key);
            let pending = items.iter().filter(|&&i| pending(app, i)).count();
            v.push(Row::Group { key: key.into(), title: title.into(), n: items.len(), open, pending });
            if open {
                v.extend(items.into_iter().map(|i| Row::Repo(i, short)));
            }
        }
    };
    group("*fijados", "Fijados", (0..repos.len()).filter(|&i| repos[i].pinned).collect(), false);
    // Con pocos repositorios todo está a la vista y «Recientes» solo repetiría.
    if repos.len() > MANY {
        let recent = app.cfg.recent.iter().filter_map(|p| repos.iter().position(|r| r.path == *p));
        group("*recientes", "Recientes", recent.filter(|&i| !repos[i].pinned).take(RECENT).collect(), false);
    }
    let mut owners: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
    for (i, r) in repos.iter().enumerate() {
        let owner = app.repos.get(&r.path).and_then(|k| k.meta.owner.clone());
        // `~` ordena al final los que no tienen remoto.
        let key = owner.as_ref().map_or("~".to_owned(), |o| o.to_lowercase());
        owners.entry(key).or_insert_with(|| (owner.unwrap_or("Sin remoto".into()), Vec::new())).1.push(i);
    }
    for (key, (title, items)) in owners {
        if items.len() <= MANY {
            group(&key, &title, items, false);
            continue;
        }
        let names: Vec<(usize, String)> = items.into_iter().map(|i| (i, repos[i].label())).collect();
        let (parts, rest) = by_prefix(&names);
        for (name, items) in parts {
            group(&format!("{key}/{name}"), &name, items, true);
        }
        group(&key, &title, rest, false);
    }
    v
}

pub fn filter_id() -> Id {
    Id::unique("filtro de repositorios")
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = pal(ui);
    let id = filter_id();
    egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 0, bottom: 4 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let plus = widgets::icon_btn(ui, Icon::Plus, "Agregar repositorios", false);
                Popup::menu(&plus).show(|ui| add_menu(app, ui));
                let r = widgets::search(ui, id, &mut app.repo_filter, "Filtrar repositorios");
                if r.lost_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter))
                    && let Some(i) = rows(app).iter().find_map(|r| if let Row::Repo(i, _) = r { Some(*i) } else { None })
                {
                    app.cmds.push(Cmd::Open(app.cfg.repos[i].path.clone()));
                }
            });
        });
        ui.horizontal(|ui| {
            let n = (0..app.cfg.repos.len()).filter(|&i| pending(app, i)).count();
            let items = [("Todos", None), ("Pendientes", Some(n))];
            if let Some(i) = widgets::segmented(ui, "alcance", usize::from(app.only_pending), &items) {
                app.only_pending = i == 1;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let Some(f) = &app.fetch_all else {
                    if widgets::icon_btn(ui, Icon::Fetch, "Buscar cambios en todos", false).clicked() {
                        app.cmds.push(Cmd::FetchAll);
                    }
                    return;
                };
                if widgets::icon_btn(ui, Icon::Close, "Cancelar", false).clicked() {
                    app.cmds.push(Cmd::CancelFetchAll);
                }
                ui.label(egui::RichText::new(format!("{}/{}", f.done, f.total)).size(11.5).color(p.dim));
            });
        });
    });

    let rows = rows(app);
    if rows.is_empty() {
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            let t = if app.only_pending && app.repo_filter.is_empty() {
                "Nada pendiente en ningún repositorio"
            } else {
                "Ningún repositorio coincide"
            };
            ui.label(egui::RichText::new(t).color(p.faint));
        });
        return;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("repositorios").auto_shrink(false).show_rows(ui, ROW, rows.len(), |ui, range| {
        for (n, row) in rows[range.clone()].iter().enumerate() {
            // Un repositorio puede salir en Recientes y en su grupo: el id lleva la fila.
            ui.push_id(range.start + n, |ui| match row {
                Row::Group { key, title, n, open, pending } => group(app, key, title, *n, *open, *pending, ui),
                Row::Repo(i, short) => repo(app, *i, *short, ui),
            });
        }
    });
}

pub fn add_menu(app: &mut App, ui: &mut Ui) {
    if app.desktop && widgets::item(ui, "Importar de GitHub Desktop", true) {
        app.cmds.push(Cmd::ImportDesktop);
    }
    if widgets::item(ui, "Buscar en una carpeta…", true) {
        app.cmds.push(Cmd::ScanFolder);
    }
    widgets::separator(ui);
    if widgets::row_item(ui, "Abrir carpeta…", "⌘O", true, false) {
        app.cmds.push(Cmd::PickFolder);
    }
    if widgets::item(ui, "Clonar…", true) {
        app.cmds.push(Cmd::Show(Box::new(Modal::clone_new(&app.cfg))));
    }
    if widgets::item(ui, "Crear nuevo…", true) {
        app.cmds.push(Cmd::Show(Box::new(Modal::init_new(&app.cfg))));
    }
}

fn group(app: &mut App, key: &str, title: &str, n: usize, open: bool, pending: usize, ui: &mut Ui) {
    let (rect, resp) = widgets::group(ui, title, n, open, ROW);
    if !open && pending > 0 {
        let p = pal(ui);
        let g = widgets::galley(ui, &pending.to_string(), 11.0, SEMIBOLD, p.info, 40.0);
        let at = pos2(rect.right() - 17.0 - g.size().x, rect.center().y + 2.0);
        ui.painter().circle_filled(at - vec2(6.0, 0.0), 2.5, p.info);
        ui.painter().galley(at - vec2(0.0, g.size().y / 2.0), g, p.info);
    }
    if resp.clicked() {
        if open {
            app.cfg.closed_groups.push(key.to_owned());
        } else {
            app.cfg.closed_groups.retain(|g| g != key);
        }
        app.cmds.push(Cmd::SaveConfig);
    }
}

pub fn describe(s: &Summary) -> String {
    if s.missing {
        return "La carpeta ya no existe".into();
    }
    let mut v = Vec::new();
    let mut add = |n: usize, one: &str, many: &str| match n {
        0 => {}
        1 => v.push(format!("1 {one}")),
        _ => v.push(format!("{n} {many}")),
    };
    add(s.conflicts, "conflicto", "conflictos");
    add(s.changes, "archivo cambiado", "archivos cambiados");
    add(s.behind as usize, "commit por traer", "commits por traer");
    add(s.ahead as usize, "commit por enviar", "commits por enviar");
    if v.is_empty() { "Sin pendientes".into() } else { v.join(", ") }
}

fn repo(app: &mut App, i: usize, short: bool, ui: &mut Ui) {
    let p = pal(ui);
    let r = &app.cfg.repos[i];
    let known = app.repos.get(&r.path);
    let sum = known.and_then(|k| k.summary.as_ref());
    let current = app.session.as_ref().is_some_and(|s| s.info.root == r.path);
    let missing = sum.is_some_and(|s| s.missing);
    let name = r.label();
    let status = sum.map_or_else(String::new, describe);

    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, current, format!("{name}. {status}")));
    let r2 = rect.shrink2(vec2(8.0, 1.0));
    if current {
        ui.painter().rect_filled(r2, 6.0, p.select);
        // Marca lateral: se distingue también sin depender del color de fondo.
        let bar = Rect::from_min_size(pos2(r2.left(), r2.top() + 6.0), vec2(3.0, r2.height() - 12.0));
        ui.painter().rect_filled(bar, 1.5, p.accent);
    } else if resp.hovered() || resp.has_focus() || resp.context_menu_opened() {
        ui.painter().rect_filled(r2, 6.0, p.hover);
    }
    let y = rect.center().y;
    let mut right = r2.right() - 9.0;
    if app.quiet.values().any(|q| q.root == r.path) {
        let c = Rect::from_center_size(pos2(right - 5.0, y), vec2(11.0, 11.0));
        egui::Spinner::new().color(p.dim).paint_at(ui, c);
        right -= 18.0;
    }
    if let Some(s) = sum.filter(|s| !s.missing) {
        let mut mark = |text: String, color| {
            let g = widgets::galley(ui, &text, 11.0, SEMIBOLD, color, 60.0);
            right -= g.size().x;
            ui.painter().galley(pos2(right, y - g.size().y / 2.0), g, color);
            right -= 7.0;
        };
        if s.ahead > 0 {
            mark(format!("↑{}", s.ahead), p.accent_text);
        }
        if s.behind > 0 {
            mark(format!("↓{}", s.behind), p.accent_text);
        }
        if s.changes > 0 {
            let color = if s.conflicts > 0 { p.del } else { p.info };
            mark(s.changes.to_string(), color);
            ui.painter().circle_filled(pos2(right + 1.0, y), 2.5, color);
            right -= 6.0;
        }
    }
    let color = if missing { p.faint } else if current { p.text } else { p.dim };
    let x = r2.left() + 19.0;
    let shown = prefix(&name).filter(|_| short).map_or(name.as_str(), |x| x.1);
    let end = widgets::text_at(ui, x, y, shown, 13.0, if current { SEMIBOLD } else { REGULAR }, color, right - x);
    // Un submódulo sin alias puede llamarse igual que otro: se dice de quién es.
    let note = match (missing, &r.alias, known.and_then(|k| k.meta.parent.as_deref())) {
        (true, ..) => Some("no está"),
        (_, None, Some(parent)) => Some(parent),
        _ => None,
    };
    if let Some(n) = note {
        widgets::text_at(ui, end + 7.0, y, n, 11.0, REGULAR, p.faint, right - end - 10.0);
    }

    let branch = sum.and_then(|s| s.branch.as_deref()).map(|b| format!("\nRama {b}")).unwrap_or_default();
    let resp = resp.on_hover_text(format!("{}{branch}\n{status}", tilde(&r.path)));
    let (path, pinned, alias) = (r.path.clone(), r.pinned, r.alias.clone().unwrap_or_default());
    let web = known.and_then(|k| k.meta.web.clone());
    let cmds = &mut app.cmds;
    if resp.clicked() && !missing {
        cmds.push(if current { Cmd::Touch } else { Cmd::Open(path.clone()) });
    }
    resp.context_menu(|ui| {
        if widgets::item(ui, if pinned { "Quitar de Fijados" } else { "Fijar arriba" }, true) {
            cmds.push(Cmd::Pin(path.clone(), !pinned));
        }
        if widgets::item(ui, "Cambiar nombre en la lista…", true) {
            cmds.push(Cmd::Show(Box::new(Modal::Alias { path: path.clone(), alias })));
        }
        widgets::separator(ui);
        for (t, tool) in
            [("Abrir en el editor", Tool::Editor), ("Mostrar carpeta", Tool::Folder), ("Abrir terminal aquí", Tool::Terminal)]
        {
            if widgets::item(ui, t, !missing) {
                cmds.push(Cmd::OpenWith(path.clone(), tool));
            }
        }
        if let Some(w) = web && widgets::item(ui, "Ver en la web", true) {
            cmds.push(Cmd::OpenUrl(w));
        }
        if widgets::item(ui, "Copiar ruta", true) {
            cmds.push(Cmd::CopyText(path.display().to_string()));
        }
        widgets::separator(ui);
        if widgets::item(ui, "Quitar de la lista", true) {
            cmds.push(Cmd::Forget(path.clone()));
        }
    });
}

/// Pie del panel: la cuenta, el buscador y los ajustes.
pub fn footer(app: &mut App, ui: &mut Ui) {
    let p = pal(ui);
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::icon_btn(ui, Icon::Gear, "Ajustes (⌘,)", false).clicked() {
            app.cmds.push(Cmd::Show(Box::new(Modal::settings(app))));
        }
        if widgets::icon_btn(ui, Icon::Search, "Buscar o hacer (⌘K)", false).clicked() {
            app.cmds.push(Cmd::Palette(super::palette::Scope::All));
        }
        let w = ui.available_width() - 4.0;
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let who = app.accounts.as_ref().and_then(|a| a.active.clone());
            let Some(who) = who else {
                let loading = app.accounts.is_none();
                let b = Btn::new(if loading { "Cuenta" } else { "Iniciar sesión" }).icon(Icon::User).kind(Kind::Ghost);
                if b.show(ui).clicked() {
                    app.cmds.push(Cmd::Show(Box::new(Modal::Account)));
                }
                return;
            };
            let g = widgets::galley(ui, &who, 13.0, 500.0, p.text, w - 44.0);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 42.0, 30.0), Sense::click());
            widgets::label(&resp, Role::Button, &format!("Cuenta {who}"));
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, 7.0, p.hover);
            }
            avatar(ui, pos2(r.left() + 16.0, r.center().y), 10.0, &who);
            ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, p.text);
            if resp.on_hover_text("Tu cuenta de GitHub").clicked() {
                app.cmds.push(Cmd::Show(Box::new(Modal::Account)));
            }
        });
    });
}

/// Inicial sobre un color propio de cada cuenta.
pub fn avatar(ui: &Ui, c: egui::Pos2, radius: f32, login: &str) {
    let p = pal(ui);
    let n = login.bytes().fold(7usize, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let color = p.lanes[n % p.lanes.len()];
    ui.painter().circle_filled(c, radius, color.gamma_multiply(0.28));
    let t = login.chars().next().unwrap_or('?').to_uppercase().to_string();
    ui.painter().text(c, egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(radius * 1.15), color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_the_start_of_the_name() {
        let names = ["web - a", "app", "web - b", "api - x", "web - c", " - z", "web -d"];
        let names: Vec<_> = names.iter().enumerate().map(|(i, n)| (i, n.to_string())).collect();
        let (parts, rest) = by_prefix(&names);
        assert_eq!(parts, [("web".to_owned(), vec![0, 2, 4])]);
        assert_eq!(rest, [1, 3, 5, 6], "con uno o dos no vale la pena un grupo");
        assert_eq!(prefix("web - docs - api"), Some(("web", "docs - api")));
    }
}
