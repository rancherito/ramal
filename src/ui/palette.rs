//! Buscador rápido (⌘K): repositorios, ramas y acciones en un solo lugar.

use super::icons::{self, Icon};
use super::modals::Modal;
use super::session::Tab;
use super::theme::{REGULAR, pal};
use super::widgets;
use super::{App, Cmd};
use egui::{Align2, Frame, Id, Key, Margin, Role, Sense, Stroke, pos2, vec2};
use std::path::Path;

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
        let mut e = Vec::new();
        let mut add = |icon, text: String, hint: String, cmd| e.push(Entry { icon, text, hint, cmd });
        let show = |m: Modal| Cmd::Show(Box::new(m));
        if let Some(s) = app.session.as_ref().filter(|_| scope != Scope::Repos) {
            for b in s.refs.branches.iter().filter(|b| !b.remote) {
                if s.status.branch.as_deref() != Some(&b.name) {
                    let c = Cmd::Switch { name: b.name.clone(), remote: false };
                    add(Icon::Branch, b.name.clone(), widgets::ago(b.time), c);
                }
            }
            for b in s.refs.remote_only.iter().map(|&i| &s.refs.branches[i]) {
                let c = Cmd::Switch { name: b.name.clone(), remote: true };
                add(Icon::Branch, b.name.clone(), format!("remota, {}", widgets::ago(b.time)), c);
            }
            add(Icon::Plus, "Nueva rama…".into(), "⇧⌘N".into(), show(Modal::NewBranch { name: String::new(), from: None }));
        }
        if scope != Scope::Branches {
            for r in &app.cfg.repos {
                if app.session.as_ref().is_none_or(|s| s.info.root != r.path) {
                    let hint = r.path.parent().map(tilde).unwrap_or_default();
                    add(Icon::Folder, r.label(), hint, Cmd::Open(r.path.clone()));
                }
            }
            add(Icon::Folder, "Abrir carpeta…".into(), "⌘O".into(), Cmd::PickFolder);
            add(Icon::Pull, "Clonar repositorio…".into(), String::new(), show(Modal::clone_new(&app.cfg)));
            add(Icon::Plus, "Crear repositorio…".into(), String::new(), show(Modal::init_new(&app.cfg)));
        }
        if scope == Scope::All {
            add(Icon::Fetch, "Buscar cambios en todos los repositorios".into(), String::new(), Cmd::FetchAll);
            if app.desktop {
                add(Icon::Folder, "Importar repositorios de GitHub Desktop".into(), String::new(), Cmd::ImportDesktop);
            }
            add(Icon::Folder, "Buscar repositorios en una carpeta…".into(), String::new(), Cmd::ScanFolder);
            add(Icon::User, "Cuenta de GitHub".into(), String::new(), show(Modal::Account));
            if app.session.is_some() {
                add(Icon::Unified, "Ver cambios".into(), "⌘1".into(), Cmd::Tab(Tab::Changes));
                add(Icon::Unified, "Ver historial".into(), "⌘2".into(), Cmd::Tab(Tab::History));
                add(Icon::Pull, "Ver lo que está por traer".into(), "⌘3".into(), Cmd::Tab(Tab::Incoming));
                add(Icon::Fetch, "Buscar cambios".into(), String::new(), Cmd::Fetch);
                add(Icon::Pull, "Traer".into(), "⇧⌘L".into(), Cmd::Pull);
                add(Icon::Push, "Enviar".into(), "⇧⌘P".into(), Cmd::Push { force: false });
                add(Icon::Stash, "Guardar todo en borrador…".into(), String::new(), show(Modal::Stash { name: String::new(), files: Vec::new() }));
                add(Icon::Folder, "Abrir en el editor".into(), "⇧⌘E".into(), Cmd::OpenEditor(None));
                add(Icon::Folder, "Abrir terminal aquí".into(), String::new(), Cmd::Terminal);
            }
            add(Icon::More, "Ajustes".into(), "⌘,".into(), show(Modal::settings(app)));
        }
        Self { scope, query: String::new(), entries: e, cursor: 0, fresh: true }
    }

    fn matches(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        let mut v: Vec<(i32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| score(&q, &e.text.to_lowercase()).map(|s| (-s, i)))
            .collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }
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
                let end = widgets::text_at(ui, x, y, &e.text, 13.0, 460.0, p.text, rect.width() - 60.0);
                let g = widgets::galley(ui, &e.hint, 11.5, REGULAR, p.faint, rect.right() - end - 24.0);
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
