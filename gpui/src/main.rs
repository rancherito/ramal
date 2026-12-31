//! Experimento: la interfaz de Ramal hecha con gpui. Toda la lógica es la de
//! siempre (`core`); aquí solo se dibuja el estado y se envían comandos.

mod core;
mod dialogs;
mod diff;
mod history;
mod lists;
mod menu;
mod sidebar;
mod style;
mod topbar;

use crate::core::{Ask, Core};
use futures::StreamExt;
use futures::future::{Either, select};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{prelude::*, *};
use ramal::config::Theme;
use ramal::ui::modals::Modal;
use ramal::ui::palette::Scope;
use ramal::ui::session::{Session, Tab};
use ramal::ui::Cmd;
use std::path::PathBuf;
use std::pin::pin;
use std::time::{Duration, Instant};
use style::{Btn, Colors, Kind};

gpui_kit::actions!(
    ramal,
    [
        Search, Repos, Branches, SeeChanges, SeeHistory, SeeIncoming, ToggleSide, FetchNow, PullNow, PushNow, NewBranch, Editor,
        OpenFolder, CommitNow, Filter, Settings, Shortcuts, Cancel, Quit
    ]
);

/// Lo que se está arrastrando para cambiar de tamaño.
#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    Side,
    Files,
}

pub struct Shell {
    pub core: Core,
    pub colors: Colors,
    pub focus: FocusHandle,
    pub side_w: f32,
    /// Alto de la lista de archivos de un commit; `None` es la proporción inicial.
    pub files_h: Option<f32>,
    pub edge: Option<Edge>,
    pub files_filter: Entity<InputState>,
    pub log_filter: Entity<InputState>,
    pub pick: Entity<InputState>,
    pub summary: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub files_scroll: UniformListScrollHandle,
    pub log_scroll: UniformListScrollHandle,
    pub pick_scroll: UniformListScrollHandle,
    pub diff: diff::View,
    pub menu: Option<menu::Menu>,
    pub form: Option<dialogs::Form>,
    /// Repositorio que se estaba mostrando, para saber cuándo cambió.
    shown: u64,
    /// Lista desplegada en el cuadro anterior.
    list: Option<Scope>,
    _subs: Vec<Subscription>,
}

impl Shell {
    fn new(open: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Duration>();
        let core = Core::new(open, tx);
        cx.spawn_in(window, async move |this, cx| {
            let mut due = Some(Instant::now());
            loop {
                let now = Instant::now();
                if due.is_some_and(|d| d <= now) {
                    due = None;
                    if this.update_in(cx, |s, w, cx| s.pump(w, cx)).is_err() {
                        return;
                    }
                }
                let wait = due.map(|d| d.saturating_duration_since(Instant::now()));
                let timer = match wait {
                    Some(w) => Either::Left(cx.background_executor().timer(w)),
                    None => Either::Right(futures::future::pending::<()>()),
                };
                if let Either::Left((msg, _)) = select(pin!(rx.next()), pin!(timer)).await {
                    let Some(delay) = msg else { return };
                    let at = Instant::now().checked_add(delay);
                    due = [due, at].into_iter().flatten().min();
                }
            }
        })
        .detach();

        let mut field = |hint: &'static str, window: &mut Window| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let files_filter = field("Filtrar archivos", window);
        let log_filter = field("Buscar por mensaje, autor o SHA", window);
        let pick = field("Filtrar", window);
        let summary = field("Resumen del commit", window);
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("Descripción (opcional)").auto_grow(3, 6));

        let on = |f: fn(&mut Shell, String)| {
            move |s: &mut Shell, input: Entity<InputState>, e: &InputEvent, _: &mut Window, cx: &mut Context<Shell>| {
                if matches!(e, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    f(s, text);
                    cx.notify();
                }
            }
        };
        let _subs = vec![
            cx.subscribe_in(&files_filter, window, {
                let f = on(|s, t| s.with_session(|x| x.changes.filter = t));
                move |s, e, ev, w, cx| f(s, e.clone(), ev, w, cx)
            }),
            cx.subscribe_in(&log_filter, window, move |s, e, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = e.read(cx).value().to_string();
                    s.with_session(|x| {
                        if x.history.query != text {
                            x.history.query = text;
                            x.history.typed_at = Some(Instant::now());
                        }
                    });
                    s.pump(w, cx);
                }
            }),
            cx.subscribe_in(&pick, window, |s, e, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = e.read(cx).value().to_string();
                    s.typed(text);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&summary, window, {
                let f = on(|s, t| s.with_session(|x| x.draft.summary = t));
                move |s, e, ev, w, cx| f(s, e.clone(), ev, w, cx)
            }),
            cx.subscribe_in(&body, window, |s, e, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = e.read(cx).value().to_string();
                    s.with_session(|x| x.draft.body = text);
                    cx.notify();
                }
            }),
            cx.observe_window_activation(window, |s, w, cx| s.pump(w, cx)),
            cx.observe_window_appearance(window, |s, w, cx| s.pump(w, cx)),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let colors = Colors::new(true);
        colors.apply(cx);
        Self {
            core,
            colors,
            focus,
            side_w: 330.0,
            files_h: None,
            edge: None,
            files_filter,
            log_filter,
            pick,
            summary,
            body,
            files_scroll: UniformListScrollHandle::new(),
            log_scroll: UniformListScrollHandle::new(),
            pick_scroll: UniformListScrollHandle::new(),
            diff: diff::View::default(),
            menu: None,
            form: None,
            shown: 0,
            list: None,
            _subs,
        }
    }

    pub fn session(&self) -> Option<&Session> {
        self.core.app.session.as_ref()
    }

    pub fn with_session(&mut self, f: impl FnOnce(&mut Session)) {
        if let Some(s) = &mut self.core.app.session {
            f(s);
        }
    }

    /// Envía un comando a la lógica. Los que abren un diálogo del sistema se
    /// atienden aquí: gpui no admite esperar dentro de un evento.
    pub fn send(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let scan = match cmd {
            Cmd::PickFolder => false,
            Cmd::ScanFolder => true,
            cmd => {
                self.core.app.cmds.push(cmd);
                return self.pump(window, cx);
            }
        };
        let ask = PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Elegir".into()) };
        let answer = cx.prompt_for_paths(ask);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            if !scan {
                let _ = this.update_in(cx, |s, w, cx| s.send(Cmd::Open(path), w, cx));
                return;
            }
            let found = cx.background_executor().spawn(async move { ramal::repos::scan(&path) }).await;
            let _ = this.update_in(cx, |s, w, cx| {
                let new = found.into_iter().filter(|p| s.core.app.cfg.repo(p).is_none()).map(|p| (p, true)).collect();
                s.send(Cmd::Show(Box::new(Modal::Found(new))), w, cx);
            });
        })
        .detach();
    }

    /// Da cuerda a la lógica y copia lo que cambió a los campos de texto.
    pub fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for ask in self.core.tick(window.is_window_active()) {
            match ask {
                Ask::Copy(t) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                Ask::Open(u) => cx.open_url(&u),
            }
        }
        self.sync(window, cx);
        cx.notify();
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = match self.core.app.cfg.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
        };
        if dark != self.colors.dark {
            self.colors = Colors::new(dark);
            self.colors.apply(cx);
        }
        let id = self.session().map_or(0, |s| s.id);
        if id != self.shown {
            self.shown = id;
            self.diff = diff::View::default();
            self.files_scroll = UniformListScrollHandle::new();
            self.log_scroll = UniformListScrollHandle::new();
        }
        let (summary, body, files, log) = self.session().map_or_else(Default::default, |s| {
            (s.draft.summary.clone(), s.draft.body.clone(), s.changes.filter.clone(), s.history.query.clone())
        });
        let mut put = |e: &Entity<InputState>, text: String| {
            if *e.read(cx).value() != *text {
                e.update(cx, |i, cx| i.set_value(text, window, cx));
            }
        };
        put(&self.summary, summary);
        put(&self.files_filter, files);
        put(&self.log_filter, log);
        if *self.body.read(cx).value() != *body {
            self.body.update(cx, |i, cx| i.set_value(body, window, cx));
        }
        let list = self.core.app.palette.as_ref().map(|p| p.scope);
        if list != self.list {
            self.list = list;
            let hint = match list {
                Some(Scope::Repos) | None => "Filtrar repositorios",
                Some(Scope::Branches) => "Filtrar ramas y borradores",
                Some(Scope::All) => "Rama, repositorio o acción",
            };
            self.pick_scroll = UniformListScrollHandle::new();
            self.pick.update(cx, |i, cx| {
                i.set_value("", window, cx);
                i.set_placeholder(hint, window, cx);
                if list.is_some() {
                    i.focus(window, cx);
                }
            });
            if list.is_none() {
                window.focus(&self.focus, cx);
            }
        }
        self.sync_form(window, cx);
        self.keep_focus(window, cx);
        self.reveal();
    }

    /// Un campo que dejó de dibujarse se quedaría con el teclado, y los atajos no
    /// llegarían a nadie: por ejemplo, el del mensaje al terminar un commit.
    fn keep_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let app = &self.core.app;
        let side = app.cfg.sidebar;
        let tab = self.session().map(|s| s.tab);
        let writing = side && tab == Some(Tab::Changes) && self.session().is_some_and(|s| !ramal::ui::changes::idle(s));
        let boxed = writing && self.session().is_some_and(|s| s.status.pending.is_none());
        let gone = [
            (self.files_filter.read(cx).focus_handle(cx), writing),
            (self.log_filter.read(cx).focus_handle(cx), side && tab == Some(Tab::History)),
            (self.pick.read(cx).focus_handle(cx), app.palette.is_some() || side && tab.is_none()),
            (self.summary.read(cx).focus_handle(cx), boxed),
            (self.body.read(cx).focus_handle(cx), boxed),
        ];
        if window.focused(cx).is_none() || gone.iter().any(|(f, there)| !there && f.is_focused(window)) {
            window.focus(&self.focus, cx);
        }
    }

    /// Lleva las listas hasta lo que se eligió con el teclado.
    fn reveal(&mut self) {
        let Some(s) = &mut self.core.app.session else { return };
        if std::mem::take(&mut s.changes.reveal) {
            let shown = ramal::ui::changes::visible(s);
            if let Some(n) = shown.iter().position(|&i| Some(&s.status.files[i].path) == s.changes.selected.as_ref()) {
                self.files_scroll.scroll_to_item(n, ScrollStrategy::Nearest);
            }
        }
        if std::mem::take(&mut s.history.reveal)
            && let Some(n) = s.history.commits.iter().position(|c| Some(&*c.sha) == s.history.selected.as_deref())
        {
            self.log_scroll.scroll_to_item(n, ScrollStrategy::Nearest);
        }
    }

    /// Flechas y espacio cuando no se está escribiendo.
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.core.app.modal.is_some() || self.core.app.palette.is_some() {
            return;
        }
        let Some(s) = self.session() else { return };
        let step = match e.keystroke.key.as_str() {
            "down" => 1i32,
            "up" => -1,
            "space" => 0,
            _ => return,
        };
        let next = |now: Option<usize>, n: usize| {
            let last = n.checked_sub(1)?;
            Some(now.map_or(0, |c| c.saturating_add_signed(step as isize).min(last)))
        };
        if s.tab != Tab::Changes {
            let h = &s.history;
            let now = h.commits.iter().position(|c| Some(&*c.sha) == h.selected.as_deref());
            if step != 0
                && let Some(n) = next(now, h.commits.len()).filter(|n| Some(*n) != now)
            {
                let sha = h.commits[n].sha.to_string();
                self.send(Cmd::SelectCommit(sha), window, cx);
            }
            return;
        }
        let shown = ramal::ui::changes::visible(s);
        let now = shown.iter().position(|&i| Some(&s.status.files[i].path) == s.changes.selected.as_ref());
        if step == 0 {
            if let Some(f) = now.map(|n| s.status.files[shown[n]].clone()) {
                self.toggle_file(&f, cx);
            }
        } else if let Some(n) = next(now, shown.len()).filter(|n| Some(*n) != now) {
            let path = s.status.files[shown[n]].path.clone();
            self.with_session(|s| s.changes.marked.clear());
            self.send(Cmd::SelectFile(path), window, cx);
        }
    }

    fn drag(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edge) = self.edge else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.edge = None;
            return;
        }
        match edge {
            Edge::Side => self.side_w = f32::from(e.position.x).clamp(290.0, 600.0),
            Edge::Files => {
                let full = f32::from(window.viewport_size().height);
                self.files_h = Some((full - f32::from(e.position.y)).clamp(90.0, (full - 250.0).max(90.0)));
            }
        }
        cx.notify();
    }

    fn drop_all(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.edge = None;
        self.diff.release();
    }

    /// Escape cierra lo que esté más arriba.
    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        let app = &mut self.core.app;
        if self.menu.take().is_some() {
        } else if app.modal.take().is_some() || app.palette.take().is_some() {
            self.sync(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn filter(&mut self, _: &Filter, window: &mut Window, cx: &mut Context<Self>) {
        self.core.app.cfg.sidebar = true;
        let field = match self.session().map(|s| s.tab) {
            Some(Tab::Changes) => &self.files_filter,
            Some(Tab::History) => &self.log_filter,
            Some(Tab::Incoming) => return,
            None => &self.pick,
        };
        field.clone().update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    fn center(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.session().map(|s| s.tab) {
            Some(Tab::Changes) => self.changes_center(c, window, cx),
            Some(Tab::History | Tab::Incoming) => self.history_center(c, window, cx),
            None => self.welcome(c, cx),
        }
    }

    fn welcome(&mut self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let text = match (app.cfg.repos.is_empty(), app.desktop) {
            (false, _) => "Elige un repositorio de la lista.",
            (_, true) => "Trae la lista que ya tienes en GitHub Desktop, con tus nombres. Allí no cambia nada.",
            _ => "Agrega tus repositorios.",
        };
        let b = |id, text: &'static str, icon, kind| style::btn(c, id, Btn { text: text.into(), icon: Some(icon), kind, on: true });
        use ramal::ui::icons::Icon;
        let import = app.cfg.repos.is_empty() && app.desktop;
        let buttons = div()
            .flex()
            .gap(px(8.))
            .when(import, |d| {
                d.child(b("importar", "Importar de GitHub Desktop", Icon::Pull, Kind::Primary).on_click(cx.listener(|s, _, w, cx| s.send(Cmd::ImportDesktop, w, cx))))
            })
            .child(b("buscar", "Buscar en una carpeta", Icon::Search, Kind::Normal).on_click(cx.listener(|s, _, w, cx| s.send(Cmd::ScanFolder, w, cx))))
            .child(b("clonar", "Clonar", Icon::Pull, Kind::Normal).on_click(cx.listener(|s, _, w, cx| {
                let m = Modal::clone_new(&s.core.app.cfg);
                s.send(Cmd::Show(Box::new(m)), w, cx)
            })));
        let title = div().text_size(px(30.)).font_weight(FontWeight::SEMIBOLD).child("Ramal");
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(title)
            .child(div().text_color(c.dim).child(text))
            .child(buttons)
            .into_any_element()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let app = &self.core.app;
        let fresh = app.session.is_none() && app.cfg.repos.is_empty();
        let side = app.cfg.sidebar && !fresh;
        // El diff conserva un mínimo aunque la ventana se achique después.
        let room = f32::from(window.viewport_size().width) - 430.0;
        self.side_w = self.side_w.min(room.max(290.0));
        let w = side.then_some(self.side_w);
        let bar = (!fresh).then(|| self.toolbar(&c, w, window, cx));
        let left = side.then(|| match self.session() {
            Some(_) => self.sidebar(&c, window, cx),
            None => div()
                .w(px(self.side_w))
                .h_full()
                .flex_none()
                .border_r_1()
                .border_color(c.line)
                .child(self.repo_list(&c, window, cx))
                .into_any_element(),
        });
        let center = self.center(&c, window, cx);
        let handle = side.then(|| {
            div()
                .id("ancho")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(self.side_w - 3.))
                .w(px(6.))
                .cursor_col_resize()
                .on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, _| s.edge = Some(Edge::Side)))
        });
        macro_rules! act {
            ($ty:ty, $cmd:expr) => {
                cx.listener(|s: &mut Self, _: &$ty, w, cx| {
                    if s.core.app.modal.is_none() {
                        s.send($cmd, w, cx)
                    }
                })
            };
        }
        let new_branch = || Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None }));
        div()
            .id("ramal")
            .key_context("Ramal")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(c.bg)
            .text_color(c.text)
            .text_size(px(13.))
            .line_height(px(17.))
            .on_action(act!(Search, Cmd::Palette(Scope::All)))
            .on_action(act!(Repos, Cmd::Palette(Scope::Repos)))
            .on_action(act!(Branches, Cmd::Palette(Scope::Branches)))
            .on_action(act!(SeeChanges, Cmd::Tab(Tab::Changes)))
            .on_action(act!(SeeHistory, Cmd::Tab(Tab::History)))
            .on_action(act!(SeeIncoming, Cmd::Tab(Tab::Incoming)))
            .on_action(act!(ToggleSide, Cmd::ToggleSidebar))
            .on_action(act!(FetchNow, Cmd::Fetch))
            .on_action(act!(PullNow, Cmd::Pull))
            .on_action(act!(PushNow, Cmd::Push { force: false }))
            .on_action(act!(Editor, Cmd::OpenEditor(None)))
            .on_action(act!(OpenFolder, Cmd::PickFolder))
            .on_action(act!(Shortcuts, Cmd::Show(Box::new(Modal::Shortcuts))))
            .on_action(cx.listener(move |s, _: &NewBranch, w, cx| s.send(new_branch(), w, cx)))
            .on_action(cx.listener(|s, _: &Settings, w, cx| {
                let m = Modal::settings(&s.core.app);
                s.send(Cmd::Show(Box::new(m)), w, cx)
            }))
            .on_action(cx.listener(|s, _: &CommitNow, w, cx| {
                let busy = s.core.app.busy.is_some();
                if s.core.app.modal.is_none() && s.session().is_some_and(|x| ramal::ui::changes::can_commit(x, busy)) {
                    s.send(Cmd::Commit, w, cx)
                }
            }))
            .on_action(cx.listener(Self::filter))
            .on_action(cx.listener(Self::cancel))
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|s, dropped: &ExternalPaths, w, cx| {
                for path in dropped.paths() {
                    s.send(Cmd::Open(path.clone()), w, cx);
                }
            }))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drop_all))
            .children(bar)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(left)
                    .child(div().flex_1().min_w_0().h_full().bg(if fresh { c.bg } else { c.panel }).child(center))
                    .children(handle),
            )
            .children(self.drawer(&c, window, cx))
            .children(self.palette(&c, window, cx))
            .children(self.dialog(&c, window, cx))
            .children(self.toasts(&c, cx))
            .children(self.render_menu(&c, cx))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open = args.first().filter(|a| !a.starts_with('-')).and_then(|a| PathBuf::from(a).canonicalize().ok());
    gpui_kit::application().with_assets(style::Assets).run(move |cx| {
        gpui_kit::init(cx);
        macro_rules! bind {
            ($keys:literal, $action:expr) => {
                KeyBinding::new(if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }, $action, None)
            };
        }
        cx.bind_keys([
            bind!("k", Search),
            bind!("t", Repos),
            bind!("shift-b", Branches),
            bind!("1", SeeChanges),
            bind!("2", SeeHistory),
            bind!("3", SeeIncoming),
            bind!("b", ToggleSide),
            bind!("r", FetchNow),
            bind!("shift-l", PullNow),
            bind!("shift-p", PushNow),
            bind!("shift-n", NewBranch),
            bind!("shift-e", Editor),
            bind!("o", OpenFolder),
            bind!("enter", CommitNow),
            bind!("f", Filter),
            bind!(",", Settings),
            bind!("/", Shortcuts),
            KeyBinding::new("escape", Cancel, None),
            bind!("q", Quit),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let area = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(area)),
            window_min_size: Some(size(px(760.), px(460.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Ramal (gpui)".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(19.), px(19.))),
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Shell::new(open, window, cx))).detach_and_log_err(cx);
    });
}
