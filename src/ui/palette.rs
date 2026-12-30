//! Buscador rápido (⌘K): repositorios, ramas y acciones en un solo lugar.

use super::icons::{self, Icon};
use super::modals::Modal;
use super::session::Tab;
use super::theme::{SEMIBOLD, pal};
use super::widgets;
use super::{App, Cmd};
use crate::repos::Summary;
use egui::{Align2, Frame, Id, Key, Margin, Role, Sense, Stroke, pos2, vec2};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    All,
    Repos,
    Branches,
}

struct Entry {
    icon: Icon,
    text: String,
    hint: String,
    /// Otra forma de encontrarlo, que no se muestra: el nombre de la carpeta.
    also: String,
    /// Lo que tiene pendiente un repositorio.
    mark: String,
    cmd: Cmd,
}

pub struct State {
    scope: Scope,
    query: String,
    entries: Vec<Entry>,
    cursor: usize,
    fresh: bool,
}

/// Ruta con `~` en lugar de la carpeta personal.
pub fn tilde(p: &Path) -> String {
    p.strip_prefix(crate::config::home()).map_or_else(|_| p.display().to_string(), |r| format!("~/{}", r.display()))
}

impl State {
    pub fn new(app: &App, scope: Scope) -> Self {
        let show = |m: Modal| Cmd::Show(Box::new(m));
        let entry = |icon, text: String, hint: String, cmd| Entry { icon, text, hint, also: String::new(), mark: String::new(), cmd };
        let act = |icon, text: &str, keys: &str, cmd| entry(icon, text.to_owned(), keys.to_owned(), cmd);

        let mut branches = Vec::new();
        let mut actions = Vec::new();
        if let Some(s) = &app.session {
            for b in s.refs.branches.iter().filter(|b| !b.remote && s.status.branch.as_deref() != Some(&b.name)) {
                let c = Cmd::Switch { name: b.name.clone(), remote: false };
                branches.push(entry(Icon::Branch, b.name.clone(), widgets::ago(b.time), c));
            }
            for b in s.refs.remote_only.iter().map(|&i| &s.refs.branches[i]) {
                let c = Cmd::Switch { name: b.name.clone(), remote: true };
                branches.push(entry(Icon::Branch, b.name.clone(), format!("remota, {}", widgets::ago(b.time)), c));
            }
            branches.push(act(Icon::Plus, "Nueva rama…", "⇧⌘N", show(Modal::NewBranch { name: String::new(), from: None })));
            actions.extend([
                act(Icon::Unified, "Ver cambios", "⌘1", Cmd::Tab(Tab::Changes)),
                act(Icon::Unified, "Ver historial", "⌘2", Cmd::Tab(Tab::History)),
                act(Icon::Pull, "Ver lo que está por traer", "⌘3", Cmd::Tab(Tab::Incoming)),
                act(Icon::Fetch, "Buscar cambios", "⌘R", Cmd::Fetch),
                act(Icon::Pull, "Traer", "⇧⌘L", Cmd::Pull),
                act(Icon::Push, "Enviar", "⇧⌘P", Cmd::Push { force: false }),
                act(Icon::Stash, "Guardar todo en borrador…", "", show(Modal::Stash { name: String::new(), files: Vec::new() })),
                act(Icon::Folder, "Abrir en el editor", "⇧⌘E", Cmd::OpenEditor(None)),
                act(Icon::Folder, "Abrir terminal aquí", "", Cmd::Terminal),
            ]);
        }
        let mut more = vec![
            act(Icon::Folder, "Abrir carpeta…", "⌘O", Cmd::PickFolder),
            act(Icon::Pull, "Clonar repositorio…", "", show(Modal::clone_new(&app.cfg))),
            act(Icon::Plus, "Crear repositorio…", "", show(Modal::init_new(&app.cfg))),
        ];
        actions.push(act(Icon::Fetch, "Buscar cambios en todos los repositorios", "", Cmd::FetchAll));
        actions.push(act(Icon::Folder, "Buscar repositorios en una carpeta…", "", Cmd::ScanFolder));
        if app.desktop {
            actions.push(act(Icon::Folder, "Importar repositorios de GitHub Desktop", "", Cmd::ImportDesktop));
        }
        actions.push(act(Icon::User, "Cuenta de GitHub", "", show(Modal::Account)));
        actions.push(act(Icon::Gear, "Ajustes", "⌘,", show(Modal::settings(app))));
        actions.push(act(Icon::More, "Atajos de teclado", "⌘/", show(Modal::Shortcuts)));

        // Los que se abrieron hace poco, primero: casi siempre se vuelve a uno de ellos.
        let here = app.session.as_ref().map(|s| &s.info.root);
        let when = |p: &PathBuf| app.cfg.recent.iter().position(|r| r == p).unwrap_or(usize::MAX);
        let mut list: Vec<_> = app.cfg.repos.iter().filter(|r| Some(&r.path) != here).collect();
        list.sort_by_key(|r| when(&r.path));
        let recent = list.iter().take_while(|r| when(&r.path) != usize::MAX).count();
        let mut repos: Vec<Entry> = list
            .into_iter()
            .map(|r| Entry {
                also: crate::git::status::name_of(&r.path),
                mark: app.repos.get(&r.path).and_then(|k| k.summary.as_ref()).map(mark).unwrap_or_default(),
                ..entry(Icon::Folder, r.label(), r.path.parent().map(tilde).unwrap_or_default(), Cmd::Open(r.path.clone()))
            })
            .collect();

        let entries = match scope {
            Scope::Branches => branches,
            Scope::Repos => {
                repos.append(&mut more);
                repos
            }
            Scope::All => {
                let old = repos.split_off(recent.min(4));
                repos.into_iter().chain(actions).chain(branches).chain(more).chain(old).collect()
            }
        };
        Self { scope, query: String::new(), entries, cursor: 0, fresh: true }
    }

    fn matches(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let mut v: Vec<(i32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| score(&q, &e.text.to_lowercase()).max(score(&q, &e.also.to_lowercase())).map(|s| (-s, i)))
            .collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }
}

/// «● 7 ↓1 ↑2»: cambios, por traer y por enviar.
fn mark(s: &Summary) -> String {
    let part = |sign: &str, n: usize| if n > 0 { format!("{sign}{n} ") } else { String::new() };
    let t = part("● ", s.changes) + &part("↓", s.behind as usize) + &part("↑", s.ahead as usize);
    t.trim_end().to_owned()
}

/// Coincidencia por letras en orden; premia inicio, palabra y letras seguidas.
fn score(q: &str, text: &str) -> Option<i32> {
    let mut total = 0;
    let mut chars = text.chars().enumerate().peekable();
    let (mut prev, mut last) = (' ', None);
    for want in q.chars().filter(|c| !c.is_whitespace()) {
        loop {
            let (i, c) = chars.next()?;
            let before = std::mem::replace(&mut prev, c);
            if c == want {
                total += 1;
                total += if i == 0 { 8 } else if !before.is_alphanumeric() { 5 } else { 0 };
                total += if last == Some(i.wrapping_sub(1)) { 4 } else { 0 };
                last = Some(i);
                break;
            }
        }
    }
    Some(total * 8 - (text.len() as i32).min(64) / 8)
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut st) = app.palette.take() else { return };
    let found = st.matches();
    let (up, down, enter, esc) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, Key::Enter),
            i.consume_key(egui::Modifiers::NONE, Key::Escape),
        )
    });
    let n = found.len();
    if n > 0 {
        st.cursor = st.cursor.min(n - 1);
        if down {
            st.cursor = (st.cursor + 1) % n;
        }
        if up {
            st.cursor = (st.cursor + n - 1) % n;
        }
    }
    let mut run = enter.then(|| found.get(st.cursor).copied()).flatten();
    let area = egui::Modal::default_area(Id::unique("paleta")).anchor(Align2::CENTER_TOP, vec2(0.0, 84.0));
    let modal = egui::Modal::new(Id::unique("paleta")).area(area).frame(frame(ctx, 8)).show(ctx, |ui| {
        let p = pal(ui);
        ui.set_width(520.0f32.min(ui.ctx().content_rect().width() - 40.0));
        let hint = match st.scope {
            Scope::All => "Rama, repositorio o acción",
            Scope::Repos => "Cambiar de repositorio",
            Scope::Branches => "Cambiar de rama",
        };
        let r = widgets::search(ui, Id::unique("consulta de paleta"), &mut st.query, hint);
        if std::mem::take(&mut st.fresh) {
            r.request_focus();
        }
        if r.changed() {
            st.cursor = 0;
        }
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let row_h = 30.0;
        let mut area = egui::ScrollArea::vertical().max_height(row_h * 11.0).auto_shrink([false, true]);
        if up || down {
            area = area.vertical_scroll_offset(((st.cursor as f32 - 5.0) * row_h).max(0.0));
        }
        area.show_rows(ui, row_h, n, |ui, range| {
            for k in range {
                let e = &st.entries[found[k]];
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, k == st.cursor, &e.text));
                if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    st.cursor = k;
                }
                if k == st.cursor {
                    ui.painter().rect_filled(rect, 6.0, p.select);
                }
                let y = rect.center().y;
                icons::draw(ui.painter(), pos2(rect.left() + 16.0, y), 13.0, e.icon, p.dim);
                let x = rect.left() + 32.0;
                let mut end = widgets::text_at(ui, x, y, &e.text, 13.0, 460.0, p.text, rect.width() - 60.0);
                if !e.mark.is_empty() {
                    end = widgets::text_at(ui, end + 10.0, y, &e.mark, 11.0, SEMIBOLD, p.info, 120.0);
                }
                let g = widgets::path_galley(ui, &e.hint, 11.5, p.faint, rect.right() - end - 24.0);
                ui.painter().galley(pos2(rect.right() - 10.0 - g.size().x, y - g.size().y / 2.0), g, p.faint);
                if resp.clicked() {
                    run = Some(found[k]);
                }
            }
        });
        if n == 0 {
            ui.label(egui::RichText::new("Nada coincide con la búsqueda").color(p.dim));
        }
    });
    if let Some(i) = run {
        app.cmds.push(st.entries.swap_remove(i).cmd);
        return;
    }
    if !esc && !modal.backdrop_response.clicked() {
        app.palette = Some(st);
    }
}

pub fn frame(ctx: &egui::Context, margin: i8) -> Frame {
    let style = ctx.global_style();
    let p = if style.visuals.dark_mode { &super::theme::DARK } else { &super::theme::LIGHT };
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(12.0)
        .shadow(style.visuals.window_shadow)
        .inner_margin(Margin::same(margin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_prefix_and_words_first() {
        let best = |q: &str, v: &[&str]| {
            let mut s: Vec<_> = v.iter().filter_map(|t| score(q, t).map(|n| (n, t.to_string()))).collect();
            s.sort_by(|a, b| b.cmp(a));
            s.into_iter().next().map(|x| x.1)
        };
        assert_eq!(best("ma", &["origin/tema", "main", "camaleon"]).as_deref(), Some("main"));
        assert_eq!(best("fv", &["fix/ventas", "favor"]).as_deref(), Some("fix/ventas"));
        assert_eq!(best("zz", &["main"]), None);
        assert!(score("", "x").is_some());
    }
}
