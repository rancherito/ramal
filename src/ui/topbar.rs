//! Barra superior y pantalla de bienvenida.

use super::icons::{self, Icon};
use super::modals::Modal;
use super::palette::Scope;
use super::session::Session;
use super::theme::{REGULAR, SEMIBOLD, pal};
use super::widgets::{self, Btn, Kind};
use super::{App, Cmd, logo, repolist};
use crate::github::Accounts;
use egui::{Align, Layout, Popup, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

/// La altura de una barra de título de macOS con herramientas.
pub const HEIGHT: f32 = 52.0;

/// Espacio de los botones de ventana de macOS, que a pantalla completa no están.
fn traffic(ui: &Ui) -> f32 {
    let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if cfg!(target_os = "macos") && !full { 90.0 } else { 10.0 }
}

/// La barra hace de título: se arrastra y el doble clic maximiza.
pub fn drag_area(ui: &Ui, rect: Rect, id: &str) {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    if r.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if r.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    }
}

/// `side`: hasta dónde llega el panel lateral, para que la barra siga su línea.
pub fn show(app: &mut App, side: Option<f32>, ui: &mut Ui) {
    let p = pal(ui);
    let bar = ui.max_rect();
    drag_area(ui, bar, "arrastre");
    let line = Stroke::new(1.0, p.line);
    let mut x = bar.left() + traffic(ui);
    let at = Rect::from_min_size(pos2(x, bar.center().y - 13.0), vec2(26.0, 26.0));
    ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
        if widgets::icon_btn(ui, Icon::Sidebar, "Panel lateral (⌘B)", false).clicked() {
            app.cmds.push(Cmd::ToggleSidebar);
        }
    });
    x += 34.0;
    let right = actions(app, Rect::from_min_max(pos2(x, bar.top()), pos2(bar.right() - 12.0, bar.bottom())), ui);
    if let Some(edge) = side {
        ui.painter().vline(edge - 0.5, bar.y_range(), line);
    }
    let Some(s) = &app.session else { return };
    let open = app.palette.as_ref().map(|p| p.scope);

    let cell = Cell { what: "Repositorio", name: &s.name, waiting: repolist::waiting(app), busy: app.fetch_all.is_some() };
    // Con el panel a la vista, el repositorio va encima de él y ocupa su ancho.
    let end = side.map_or_else(|| x + cell.width(ui).min(260.0), |e| e - 1.0);
    let r = Rect::from_min_max(pos2(x, bar.top()), pos2(end.min(right - 8.0), bar.bottom()));
    app.repo_at = r;
    let tip = repolist::switch_tip(app);
    if cell.show(ui, r, open == Some(Scope::Repos)).on_hover_text(tip).clicked() {
        app.cmds.push(Cmd::Palette(Scope::Repos));
    }
    if side.is_none() {
        ui.painter().vline(end + 0.5, bar.y_range(), line);
    }

    // La rama, con lo que quede de ancho.
    let name = s.branch_label();
    let cell = Cell { what: "Rama", name: &name, waiting: 0, busy: false };
    let from = end + 1.0;
    let w = cell.width(ui).clamp(170.0, 300.0).min(right - 8.0 - from);
    if w < 80.0 {
        return;
    }
    let r = Rect::from_min_size(pos2(from, bar.top()), vec2(w, bar.height()));
    app.branch_at = r;
    if cell.show(ui, r, open == Some(Scope::Branches)).on_hover_text("Ramas y borradores (⇧⌘B)").clicked() {
        app.cmds.push(Cmd::Palette(Scope::Branches));
    }
    ui.painter().vline(r.right() + 0.5, bar.y_range(), line);
}

/// Tramo de la barra que dice qué está elegido y despliega la lista.
struct Cell<'a> {
    what: &'a str,
    name: &'a str,
    /// Cuántos de los otros piden atención.
    waiting: usize,
    busy: bool,
}

impl Cell<'_> {
    fn width(&self, ui: &Ui) -> f32 {
        let extra = if self.waiting > 0 || self.busy { 26.0 } else { 0.0 };
        widgets::galley(ui, self.name, 13.0, SEMIBOLD, pal(ui).text, f32::INFINITY).size().x + 52.0 + extra
    }

    fn show(&self, ui: &mut Ui, r: Rect, open: bool) -> egui::Response {
        let p = pal(ui);
        let resp = ui.interact(r, ui.scope_id().with(self.what), Sense::click());
        widgets::label(&resp, egui::Role::Button, &format!("{} {}", self.what, self.name));
        if open {
            // Mismo fondo que la lista que cuelga de él: se leen como una sola pieza.
            ui.painter().rect_filled(r, 0.0, p.panel);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r.with_max_y(r.bottom() - 1.0), 0.0, p.hover);
        }
        let y = r.center().y;
        let mut right = r.right() - 18.0;
        icons::draw(ui.painter(), pos2(right, y), 10.0, if open { Icon::Up } else { Icon::Down }, p.faint);
        right -= 14.0;
        if self.busy {
            right -= 12.0;
            egui::Spinner::new().color(p.dim).paint_at(ui, Rect::from_min_size(pos2(right, y - 6.0), vec2(12.0, 12.0)));
        } else if self.waiting > 0 {
            let g = widgets::galley(ui, &self.waiting.to_string(), 11.0, SEMIBOLD, p.info, 40.0);
            right -= g.size().x + 9.0;
            ui.painter().circle_filled(pos2(right + 2.5, y), 2.5, p.info);
            ui.painter().galley(pos2(right + 9.0, y - g.size().y / 2.0), g, p.info);
        }
        let x = r.left() + 14.0;
        let max = right - x - 6.0;
        widgets::text_at(ui, x, y - 9.0, self.what, 10.5, REGULAR, p.faint, max);
        widgets::text_at(ui, x, y + 7.0, self.name, 13.0, SEMIBOLD, p.text, max);
        resp
    }
}

/// A la derecha: el paso que sigue con el remoto y, después, lo que no cambia de
/// lugar. Devuelve dónde empieza.
fn actions(app: &mut App, r: Rect, ui: &mut Ui) -> f32 {
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let me = me(app, ui);
        Popup::menu(&me).show(|ui| app_menu(app, ui));
        if widgets::icon_btn(ui, Icon::Search, "Buscar o hacer (⌘K)", false).clicked() {
            app.cmds.push(Cmd::Palette(Scope::All));
        }
        if let Some(s) = &app.session {
            let cmds = &mut app.cmds;
            let more = widgets::icon_btn(ui, Icon::More, "Más acciones", false);
            Popup::menu(&more).show(|ui| menu(s, app.busy.is_some(), cmds, ui));
            ui.add_space(6.0);
            let state = Remote { searching: app.quiet.contains_key(&s.info.common_dir), failed: app.failed.get(&s.info.common_dir) };
            sync(s, app.busy.as_ref(), app.accounts.as_ref(), &state, cmds, ui);
        }
        ui.min_rect().left()
    })
    .inner
}

/// La cuenta, que abre lo que es de la app y no del repositorio.
fn me(app: &App, ui: &mut Ui) -> egui::Response {
    let Some(who) = app.accounts.as_ref().and_then(|a| a.active.as_ref()) else {
        return widgets::icon_btn(ui, Icon::User, "Cuenta y ajustes", false);
    };
    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    widgets::label(&resp, egui::Role::Button, "Cuenta y ajustes");
    if resp.hovered() || resp.has_focus() {
        ui.painter().circle_filled(r.center(), 14.0, pal(ui).hover);
    }
    repolist::avatar(ui, r.center(), 11.0, who);
    resp.on_hover_text(format!("{who}\nCuenta y ajustes"))
}

fn app_menu(app: &mut App, ui: &mut Ui) {
    let who = app.accounts.as_ref().and_then(|a| a.active.clone());
    let out = app.accounts.is_some() && who.is_none();
    if widgets::row_item(ui, if out { "Iniciar sesión…" } else { "Cuenta de GitHub" }, who.as_deref().unwrap_or(""), true, false) {
        app.cmds.push(Cmd::Show(Box::new(Modal::Account)));
    }
    widgets::separator(ui);
    if widgets::row_item(ui, "Ajustes…", "⌘,", true, false) {
        app.cmds.push(Cmd::Show(Box::new(Modal::settings(app))));
    }
    if widgets::row_item(ui, "Atajos de teclado", "⌘/", true, false) {
        app.cmds.push(Cmd::Show(Box::new(Modal::Shortcuts)));
    }
}

/// Cómo va la consulta de fondo del repositorio abierto.
struct Remote<'a> {
    searching: bool,
    failed: Option<&'a super::remote::Failed>,
}

/// Un solo botón que siempre propone el siguiente paso con el remoto.
fn sync(s: &Session, busy: Option<&super::Busy>, accounts: Option<&Accounts>, remote: &Remote, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    if let Some(b) = busy {
        let text = match (b.progress.text.is_empty(), b.progress.fraction) {
            (false, Some(f)) => format!("{} {:.0} %", b.progress.text, f * 100.0),
            _ => b.label.clone(),
        };
        if b.cancel.is_some() && widgets::icon_btn(ui, Icon::Close, "Cancelar", false).clicked() {
            cmds.push(Cmd::CancelOp);
        }
        Btn::new(&text).enabled(false).progress(b.progress.fraction).show(ui);
        ui.add(egui::Spinner::new().size(14.0));
        return;
    }
    let st = &s.status;
    if !s.loaded || !s.known || st.head.is_none() || st.branch.is_none() {
        return;
    }
    let ago = s
        .last_fetch
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or("Sin sincronizar aún".into(), |d| format!("Última búsqueda {}", widgets::ago(d.as_secs() as i64)));
    if s.refs.remotes.is_empty() {
        if Btn::new("Publicar repositorio").icon(Icon::Publish).kind(Kind::Primary).show(ui).clicked() {
            cmds.push(Cmd::Show(Box::new(Modal::publish(&s.info.root, accounts))));
        }
    } else if !st.published() {
        if Btn::new("Publicar rama").icon(Icon::Publish).kind(Kind::Primary).show(ui).clicked() {
            cmds.push(Cmd::Push { force: false });
        }
    } else if st.behind > 0 {
        let text = format!("Traer {}", st.behind);
        if Btn::new(&text).icon(Icon::Pull).kind(Kind::Primary).show(ui).on_hover_text(ago).clicked() {
            cmds.push(Cmd::Pull);
        }
        if st.ahead > 0 {
            let text = format!("Enviar {}", st.ahead);
            Btn::new(&text)
                .icon(Icon::Push)
                .enabled(false)
                .show(ui)
                .on_hover_text("Primero trae los cambios del remoto");
        }
    } else if st.ahead > 0 {
        let text = format!("Enviar {}", st.ahead);
        if Btn::new(&text).icon(Icon::Push).kind(Kind::Primary).show(ui).on_hover_text(ago).clicked() {
            cmds.push(Cmd::Push { force: false });
        }
        if widgets::icon_btn(ui, Icon::Fetch, "Buscar cambios (⌘R)", false).clicked() {
            cmds.push(Cmd::Fetch);
        }
    } else if Btn::new("Buscar cambios").icon(Icon::Fetch).show(ui).on_hover_text(ago).clicked() {
        cmds.push(Cmd::Fetch);
    }
    if remote.searching {
        let r = ui.add(egui::Spinner::new().size(13.0).color(pal(ui).dim));
        widgets::label(&r, egui::Role::Status, "Buscando cambios en el remoto");
        r.on_hover_text("Buscando cambios en el remoto");
    } else if let Some(f) = remote.failed {
        let min = f.at.elapsed().as_secs() / 60;
        let when = if min == 0 { "ahora".to_owned() } else { format!("hace {min} min") };
        let tip = format!("No se pudo consultar el remoto ({when}): {}\nClic para reintentar", f.why);
        if widgets::icon_btn(ui, Icon::Warn, &tip, false).clicked() {
            cmds.push(Cmd::Fetch);
        }
    }
}

fn menu(s: &Session, busy: bool, cmds: &mut Vec<Cmd>, ui: &mut Ui) {
    let st = &s.status;
    let has_remote = !s.refs.remotes.is_empty();
    let mut row = |ui: &mut Ui, t: &str, k: &str, on: bool, c: Cmd| {
        if widgets::row_item(ui, t, k, on, false) {
            cmds.push(c);
        }
    };
    row(ui, "Buscar cambios", "⌘R", has_remote && !busy, Cmd::Fetch);
    row(ui, "Traer", "⇧⌘L", st.published() && !busy, Cmd::Pull);
    row(ui, "Enviar", "⇧⌘P", has_remote && st.branch.is_some() && !busy, Cmd::Push { force: false });
    let force = Modal::confirm(
        "Forzar envío",
        &format!(
            "Se reescribirá {} en el remoto con tus commits. Si alguien envió algo desde tu última búsqueda, git lo impedirá.",
            s.branch_label()
        ),
        "Forzar envío",
        Cmd::Push { force: true },
    );
    row(ui, "Forzar envío…", "", st.published() && st.ahead > 0 && !busy, Cmd::Show(Box::new(force)));
    widgets::separator(ui);
    row(ui, "Nueva rama…", "⇧⌘N", !busy, Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None })));
    row(ui, "Guardar todo en borrador…", "", !st.files.is_empty() && st.head.is_some() && !busy, Cmd::Show(Box::new(Modal::Stash { name: String::new(), files: Vec::new() })));
    row(ui, "Deshacer último commit", "", s.can_undo() && !busy, Cmd::UndoCommit);
    widgets::separator(ui);
    if let Some(w) = &s.web {
        row(ui, "Ver en la web", "", true, Cmd::OpenUrl(w.clone()));
        if w.starts_with("https://github.com/") && st.published() {
            let b = st.branch.clone().unwrap_or_default();
            row(ui, "Crear pull request", "", true, Cmd::OpenUrl(format!("{w}/compare/{}?expand=1", encode(&b))));
        }
    }
    row(ui, "Abrir en el editor", "⇧⌘E", true, Cmd::OpenEditor(None));
    row(ui, "Mostrar carpeta", "", true, Cmd::Reveal(None));
    row(ui, "Abrir terminal aquí", "", true, Cmd::Terminal);
}

/// Escapa un nombre de rama para usarlo en una URL.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn welcome(app: &mut App, ui: &mut Ui) {
    let p = pal(ui);
    let rect = ui.max_rect();
    drag_area(ui, Rect::from_min_size(rect.min, vec2(rect.width(), 40.0)), "arrastre");
    let w = 430.0f32.min(rect.width() - 40.0);
    let area = Rect::from_center_size(rect.center(), vec2(w, 250.0f32.min(rect.height() - 60.0)));
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(60.0, 46.0), Sense::hover());
            logo::draw(ui.painter(), r, p.text, p.accent);
            ui.add_space(4.0);
            let g = widgets::galley(ui, "Ramal", 30.0, SEMIBOLD, p.text, 300.0);
            let (r, _) = ui.allocate_exact_size(vec2(g.size().x, 44.0), Sense::hover());
            ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, p.text);
        });
        ui.add_space(14.0);
        let fresh = app.cfg.repos.is_empty();
        let text = match (fresh, app.desktop) {
            (false, _) => "Elige un repositorio de la lista, o arrastra una carpeta a esta ventana.",
            (_, true) => "Trae la lista que ya tienes en GitHub Desktop, con tus nombres. Allí no cambia nada.",
            _ => "Agrega tus repositorios, o arrastra una carpeta a esta ventana.",
        };
        ui.label(egui::RichText::new(text).color(p.dim));
        ui.add_space(12.0);
        let import = fresh && app.desktop;
        if import {
            let b = Btn::new("Importar de GitHub Desktop").icon(Icon::Pull).kind(Kind::Primary).height(34.0);
            if b.show(ui).clicked() {
                app.cmds.push(Cmd::ImportDesktop);
            }
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            let scan = Btn::new("Buscar en una carpeta").icon(Icon::Search).height(32.0);
            let scan = if fresh && !import { scan.kind(Kind::Primary) } else { scan };
            if scan.show(ui).clicked() {
                app.cmds.push(Cmd::ScanFolder);
            }
            if Btn::new("Clonar").icon(Icon::Pull).height(32.0).show(ui).clicked() {
                let m = Modal::clone_new(&app.cfg);
                app.cmds.push(Cmd::Show(Box::new(m)));
            }
            if Btn::new("Crear nuevo").icon(Icon::Plus).height(32.0).show(ui).clicked() {
                let m = Modal::init_new(&app.cfg);
                app.cmds.push(Cmd::Show(Box::new(m)));
            }
        });
        if app.accounts.as_ref().is_some_and(|a| a.active.is_none())
            && Btn::new("Iniciar sesión con GitHub").icon(Icon::User).kind(Kind::Ghost).height(32.0).show(ui).clicked()
        {
            app.cmds.push(Cmd::Show(Box::new(Modal::Account)));
        }
        if let Some(b) = &app.busy {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spinner();
                let pct = b.progress.fraction.map_or(String::new(), |f| format!(" {:.0} %", f * 100.0));
                ui.label(format!("{}… {}{pct}", b.label, b.progress.text));
                if Btn::new("Cancelar").kind(Kind::Ghost).show(ui).clicked() {
                    app.cmds.push(Cmd::CancelOp);
                }
            });
        }
    });
}
