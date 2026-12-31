//! Barra superior: repositorio, rama y lo que sigue con el remoto.

use crate::menu::{Item, call, item, keyed};
use crate::style::{Btn, Colors, Kind, btn, icon, icon_btn, tip};
use crate::Shell;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::Sizable;
use gpui_kit::{prelude::*, *};
use ramal::ui::{Cmd, repolist};
use ramal::ui::icons::Icon;
use ramal::ui::modals::Modal;
use ramal::ui::palette::Scope;
use ramal::ui::topbar::encode;

pub const HEIGHT: f32 = 52.0;

impl Shell {
    pub fn toolbar(&mut self, c: &Colors, side: Option<f32>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let lights = if cfg!(target_os = "macos") && !window.is_fullscreen() { 90. } else { 10. };
        let open = app.palette.as_ref().map(|p| p.scope);
        let (waiting, hint) = (repolist::waiting(app), repolist::switch_tip(app));
        let toggle = icon_btn(c, "panel", Icon::Sidebar, "Panel lateral (⌘B)", false).on_click(cx.listener(|s, _, w, cx| s.send(Cmd::ToggleSidebar, w, cx)));
        let head = div().flex().h_full().flex_none().items_center().pl(px(lights)).gap(px(8.)).child(toggle);
        let bar = div()
            .id("barra")
            .h(px(HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .bg(c.bg)
            .border_b_1()
            .border_color(c.line)
            .window_control_area(WindowControlArea::Drag)
            .on_click(|e, window, _| {
                if e.click_count() == 2 {
                    window.titlebar_double_click();
                }
            });
        let right = self.actions(c, cx);
        let Some(s) = self.session() else {
            return bar.child(head).child(div().flex_1()).child(right).into_any_element();
        };
        let busy = self.core.app.fetch_all.is_some();
        let note = if busy {
            Some(Spinner::new().small().color(c.dim).into_any_element())
        } else {
            (waiting > 0).then(|| crate::lists::dotted(waiting, c.info).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).into_any_element())
        };
        let repo = cell(c, "Repositorio", s.name.clone(), note, open == Some(Scope::Repos))
            .tooltip(tip(hint))
            .on_click(cx.listener(|s, _, w, cx| s.send(Cmd::Palette(Scope::Repos), w, cx)));
        let branch = cell(c, "Rama", s.branch_label(), None, open == Some(Scope::Branches))
            // En una ventana angosta cede sitio a los botones.
            .min_w(px(if window.viewport_size().width < px(900.) { 90. } else { 170. }))
            .max_w(px(300.))
            .border_r_1()
            .border_color(c.line)
            .tooltip(tip("Ramas y borradores (⇧⌘B)"))
            .on_click(cx.listener(|s, _, w, cx| s.send(Cmd::Palette(Scope::Branches), w, cx)));
        let left = div().flex().h_full().flex_none().border_r_1().border_color(c.line).child(head);
        // Con el panel a la vista, el repositorio va encima de él y ocupa su ancho.
        let left = match side {
            Some(w) => left.w(px(w)).child(repo.flex_1().min_w_0().ml(px(8.))),
            None => left.child(repo.max_w(px(260.)).ml(px(8.))),
        };
        bar.child(left).child(branch).child(div().flex_1()).child(right).into_any_element()
    }

    /// El paso que sigue con el remoto y, después, lo que no cambia de lugar.
    fn actions(&mut self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let app = &self.core.app;
        let who = app.accounts.as_ref().and_then(|a| a.active.clone());
        let me = match &who {
            Some(w) => avatar(c, w, 22.).id("cuenta").aria_label("Cuenta y ajustes").tooltip(tip(format!("{w}\nCuenta y ajustes"))),
            None => icon_btn(c, "cuenta", Icon::User, "Cuenta y ajustes", false),
        };
        let me = me.role(accesskit::Role::Button).on_click(cx.listener(|s, e: &ClickEvent, _, cx| {
            let items = vec![
                item("Cuenta de GitHub", true, Cmd::Show(Box::new(Modal::Account))),
                Item::Line,
                keyed("Ajustes…", "⌘,", true, Cmd::Show(Box::new(Modal::settings(&s.core.app)))),
                keyed("Atajos de teclado", "⌘/", true, Cmd::Show(Box::new(Modal::Shortcuts))),
            ];
            s.open_menu(e.position(), items, cx);
        }));
        let find = icon_btn(c, "buscador", Icon::Search, "Buscar o hacer (⌘K)", false)
            .on_click(cx.listener(|s, _, w, cx| s.send(Cmd::Palette(Scope::All), w, cx)));
        let more = app.session.is_some().then(|| {
            icon_btn(c, "más", Icon::More, "Más acciones", false)
                .on_click(cx.listener(|s, e: &ClickEvent, _, cx| {
                    let items = s.more();
                    s.open_menu(e.position(), items, cx);
                }))
        });
        let sync = self.sync_buttons(c, cx);
        div().flex().flex_none().items_center().gap(px(4.)).pr(px(12.)).children(sync).child(div().w(px(6.))).children(more).child(find).child(me)
    }

    /// Un solo botón que siempre propone el siguiente paso con el remoto.
    fn sync_buttons(&self, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let app = &self.core.app;
        let Some(s) = &app.session else { return Vec::new() };
        let make = |id: &'static str, text: String, icon, kind, on| btn(c, id, Btn { text: text.into(), icon: Some(icon), kind, on });
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        if let Some(b) = &app.busy {
            let text = match (b.progress.text.is_empty(), b.progress.fraction) {
                (false, Some(f)) => format!("{} {:.0} %", b.progress.text, f * 100.0),
                _ => b.label.clone(),
            };
            let stop = b.cancel.is_some().then(|| icon_btn(c, "cancelar", Icon::Close, "Cancelar", false).on_click(act(Cmd::CancelOp)).into_any_element());
            let label = div().text_color(c.dim).child(text).into_any_element();
            return [Some(Spinner::new().small().color(c.dim).into_any_element()), Some(label), stop].into_iter().flatten().collect();
        }
        let st = &s.status;
        if !s.loaded || !s.known || st.head.is_none() || st.branch.is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let key = &s.info.common_dir;
        if app.quiet.contains_key(key) {
            out.push(Spinner::new().small().color(c.dim).into_any_element());
        } else if let Some(f) = app.failed.get(key) {
            let t = format!("No se pudo consultar el remoto: {}\nClic para reintentar", f.why);
            out.push(icon_btn(c, "falló", Icon::Warn, t, false).on_click(act(Cmd::Fetch)).into_any_element());
        }
        let push = Cmd::Push { force: false };
        if s.refs.remotes.is_empty() {
            let m = Cmd::Show(Box::new(Modal::publish(&s.info.root, app.accounts.as_ref())));
            out.push(make("publicar", "Publicar repositorio".into(), Icon::Publish, Kind::Primary, true).on_click(act(m)).into_any_element());
        } else if !st.published() {
            out.push(make("publicar", "Publicar rama".into(), Icon::Publish, Kind::Primary, true).on_click(act(push)).into_any_element());
        } else if st.behind > 0 {
            if st.ahead > 0 {
                let b = make("enviar", format!("Enviar {}", st.ahead), Icon::Push, Kind::Normal, false);
                out.push(b.tooltip(tip("Primero trae los cambios del remoto")).into_any_element());
            }
            out.push(make("traer", format!("Traer {}", st.behind), Icon::Pull, Kind::Primary, true).on_click(act(Cmd::Pull)).into_any_element());
        } else if st.ahead > 0 {
            out.push(icon_btn(c, "buscar", Icon::Fetch, "Buscar cambios (⌘R)", false).on_click(act(Cmd::Fetch)).into_any_element());
            out.push(make("enviar", format!("Enviar {}", st.ahead), Icon::Push, Kind::Primary, true).on_click(act(push)).into_any_element());
        } else {
            out.push(make("buscar", "Buscar cambios".into(), Icon::Fetch, Kind::Normal, true).on_click(act(Cmd::Fetch)).into_any_element());
        }
        out
    }

    fn more(&self) -> Vec<Item> {
        let app = &self.core.app;
        let Some(s) = &app.session else { return Vec::new() };
        let (st, busy) = (&s.status, app.busy.is_some());
        let remote = !s.refs.remotes.is_empty();
        let force = Modal::confirm(
            "Forzar envío",
            &format!(
                "Se reescribirá {} en el remoto con tus commits. Si alguien envió algo desde tu última búsqueda, git lo impedirá.",
                s.branch_label()
            ),
            "Forzar envío",
            Cmd::Push { force: true },
        );
        let mut v = vec![
            keyed("Buscar cambios", "⌘R", remote && !busy, Cmd::Fetch),
            keyed("Traer", "⇧⌘L", st.published() && !busy, Cmd::Pull),
            keyed("Enviar", "⇧⌘P", remote && st.branch.is_some() && !busy, Cmd::Push { force: false }),
            item("Forzar envío…", st.published() && st.ahead > 0 && !busy, Cmd::Show(Box::new(force))),
            Item::Line,
            keyed("Nueva rama…", "⇧⌘N", !busy, Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None }))),
            item(
                "Guardar todo en borrador…",
                !st.files.is_empty() && st.head.is_some() && !busy,
                Cmd::Show(Box::new(Modal::Stash { name: String::new(), files: Vec::new() })),
            ),
            item("Deshacer último commit", s.can_undo() && !busy, Cmd::UndoCommit),
            Item::Line,
        ];
        if let Some(w) = &s.web {
            v.push(item("Ver en la web", true, Cmd::OpenUrl(w.clone())));
            if w.starts_with("https://github.com/") && st.published() {
                let b = st.branch.clone().unwrap_or_default();
                v.push(item("Crear pull request", true, Cmd::OpenUrl(format!("{w}/compare/{}?expand=1", encode(&b)))));
            }
        }
        v.extend([
            keyed("Abrir en el editor", "⇧⌘E", true, Cmd::OpenEditor(None)),
            item("Mostrar carpeta", true, Cmd::Reveal(None)),
            item("Abrir terminal aquí", true, Cmd::Terminal),
            Item::Line,
            call("Releer el repositorio", true, |s, w, cx| s.send(Cmd::Refresh, w, cx)),
        ]);
        v
    }
}

/// Tramo de la barra que dice qué está elegido y despliega la lista.
fn cell(c: &Colors, what: &'static str, name: String, note: Option<AnyElement>, open: bool) -> Stateful<Div> {
    let hover = c.hover;
    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(div().text_size(px(10.5)).line_height(px(14.)).text_color(c.faint).child(what))
        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.clone()));
    div()
        .id(what)
        .role(accesskit::Role::Button)
        .aria_label(format!("{what} {name}"))
        .h_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(14.))
        .when(open, |d| d.bg(c.panel))
        .when(!open, |d| d.hover(move |s| s.bg(hover)))
        .child(text)
        .children(note)
        .child(icon(if open { Icon::Up } else { Icon::Down }, 10., c.faint))
}

/// Inicial sobre un color propio de cada cuenta.
pub fn avatar(c: &Colors, login: &str, size: f32) -> Div {
    let n = login.bytes().fold(7usize, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let color = c.lanes[n % c.lanes.len()];
    let first = login.chars().next().unwrap_or('?').to_uppercase().to_string();
    div()
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color.opacity(0.28))
        .text_color(color)
        .text_size(px(size * 0.55))
        .child(first)
}
