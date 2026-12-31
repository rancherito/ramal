//! Colores, íconos y controles pequeños. La paleta es la de la versión egui.

use egui::Color32;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{prelude::*, *};
use ramal::ui::icons::Icon;
use ramal::ui::theme::{DARK, LIGHT, Palette};
use ramal::ui::widgets::Tri;
use std::borrow::Cow;

pub const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};

pub fn color(c: Color32) -> Hsla {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    rgba(u32::from_be_bytes([r, g, b, a])).into()
}

macro_rules! colors {
    ($($name:ident),*) => {
        #[derive(Clone, Copy)]
        pub struct Colors { pub dark: bool, pub lanes: [Hsla; 8], $(pub $name: Hsla),* }
        impl Colors {
            fn from(p: &Palette, dark: bool) -> Self {
                Self { dark, lanes: p.lanes.map(color), $($name: color(p.$name)),* }
            }
        }
    };
}
colors!(
    bg, panel, raised, line, text, dim, faint, accent, on_accent, accent_text, hover, select, add, add_bg, add_word, del,
    del_bg, del_word, info, keyword, string, comment, number, ty, function
);

impl Colors {
    pub fn new(dark: bool) -> Self {
        Self::from(if dark { &DARK } else { &LIGHT }, dark)
    }

    /// Los campos de texto y los menús son de la librería de componentes.
    pub fn apply(&self, cx: &mut App) {
        Theme::change(if self.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        let c = *self;
        Theme::update(cx, |t| {
            t.colors.background = c.panel;
            t.colors.foreground = c.text;
            t.colors.muted_foreground = c.faint;
            t.colors.border = c.line;
            t.colors.input = c.line;
            t.colors.ring = c.accent;
            t.colors.caret = c.accent;
            t.colors.popover = c.panel;
            t.colors.popover_foreground = c.text;
            t.colors.accent = c.hover;
            t.colors.accent_foreground = c.text;
            t.colors.selection = c.accent.opacity(0.35);
        });
    }
}

pub struct Assets;

macro_rules! icons {
    ($($file:literal),*) => {
        fn embedded(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("ramal/", $file, ".svg") => Some(include_bytes!(concat!("../iconos/", $file, ".svg"))),)*
                _ => None,
            }
        }
    };
}
icons!(
    "branch", "check", "clock", "close", "code", "copy", "dash", "down", "edit", "expand", "fetch", "folder", "gear", "more",
    "plus", "publish", "pull", "push", "right", "search", "sidebar", "spark", "split", "stash", "tag", "trash", "unified",
    "up", "user", "warn"
);

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match embedded(path) {
            Some(b) => Ok(Some(Cow::Borrowed(b))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

fn file(i: Icon) -> &'static str {
    match i {
        Icon::Branch => "ramal/branch.svg",
        Icon::Fetch => "ramal/fetch.svg",
        Icon::Pull => "ramal/pull.svg",
        Icon::Push => "ramal/push.svg",
        Icon::Publish => "ramal/publish.svg",
        Icon::Plus => "ramal/plus.svg",
        Icon::Close => "ramal/close.svg",
        Icon::Check => "ramal/check.svg",
        Icon::Dash => "ramal/dash.svg",
        Icon::Search => "ramal/search.svg",
        Icon::Down => "ramal/down.svg",
        Icon::Up => "ramal/up.svg",
        Icon::Right => "ramal/right.svg",
        Icon::Sidebar => "ramal/sidebar.svg",
        Icon::More => "ramal/more.svg",
        Icon::Stash => "ramal/stash.svg",
        Icon::Folder => "ramal/folder.svg",
        Icon::Warn => "ramal/warn.svg",
        Icon::Split => "ramal/split.svg",
        Icon::Unified => "ramal/unified.svg",
        Icon::Expand => "ramal/expand.svg",
        Icon::Copy => "ramal/copy.svg",
        Icon::Tag => "ramal/tag.svg",
        Icon::Gear => "ramal/gear.svg",
        Icon::User => "ramal/user.svg",
        Icon::Trash => "ramal/trash.svg",
        Icon::Spark => "ramal/spark.svg",
        Icon::Clock => "ramal/clock.svg",
        Icon::Code => "ramal/code.svg",
        Icon::Edit => "ramal/edit.svg",
        // La vista previa de audio y video no está en este experimento.
        Icon::Play | Icon::Pause => "ramal/right.svg",
    }
}

pub fn icon(i: Icon, size: f32, color: Hsla) -> Svg {
    svg().path(file(i)).size(px(size)).flex_none().text_color(color)
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Normal,
    On,
    Ghost,
    Danger,
}

pub struct Btn {
    pub text: SharedString,
    pub icon: Option<Icon>,
    pub kind: Kind,
    pub on: bool,
}

/// Botón con texto. Apagado no lleva color: un ámbar opaco parece un error.
pub fn btn(c: &Colors, id: impl Into<ElementId>, b: Btn) -> Stateful<Div> {
    let clear = transparent_black();
    let (fill, fg, line) = match b.kind {
        _ if !b.on => (c.raised, c.dim, c.line),
        Kind::Normal => (c.raised, c.text, c.line),
        Kind::On => (c.select, c.accent_text, c.select),
        Kind::Ghost => (clear, c.dim, clear),
        Kind::Danger => (c.del_bg, c.del, c.del_word),
        Kind::Primary => (c.accent, c.on_accent, c.accent),
    };
    let (hover, text) = (c.hover, c.text);
    let strong = b.kind == Kind::Primary;
    div()
        .id(id)
        .role(accesskit::Role::Button)
        .aria_label(b.text.clone())
        .h(px(28.))
        .px(px(11.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(line)
        .bg(fill)
        .text_color(fg)
        .font_weight(if strong { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .whitespace_nowrap()
        .when(!b.on, |d| d.opacity(0.7))
        .when(b.on, |d| match b.kind {
            Kind::Ghost => d.hover(move |s| s.bg(hover)),
            _ => d.hover(move |s| s.bg(fill.blend(text.opacity(0.07)))),
        })
        .children(b.icon.map(|i| icon(i, 14., fg)))
        .child(b.text)
}

pub fn icon_btn(c: &Colors, id: impl Into<ElementId>, i: Icon, name: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let name = name.into();
    let hover = c.hover;
    div()
        .id(id)
        .role(accesskit::Role::Button)
        .aria_label(name.clone())
        .size(px(26.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .when(on, |d| d.bg(c.select))
        .when(!on, |d| d.hover(move |s| s.bg(hover)))
        .child(icon(i, 15., if on { c.accent_text } else { c.dim }))
        .tooltip(tip(name))
}

pub fn check(c: &Colors, state: Tri) -> Div {
    let on = state != Tri::Off;
    div()
        .size(px(15.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if on { c.accent.opacity(0.6) } else { c.faint })
        .bg(if on { c.select } else { c.bg })
        .when(on, |d| d.child(icon(if state == Tri::On { Icon::Check } else { Icon::Dash }, 11., c.accent_text)))
}

/// Pestañas a todo el ancho, con la elegida subrayada.
pub fn tab(c: &Colors, id: impl Into<ElementId>, text: &'static str, n: Option<usize>, on: bool) -> Stateful<Div> {
    let strong = c.text;
    div()
        .id(id)
        .role(accesskit::Role::Tab)
        .aria_label(text)
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(if on { c.text } else { c.dim })
        .hover(move |s| s.text_color(strong))
        .child(
            div()
                .relative()
                .h_full()
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(text)
                .children(n.filter(|n| *n > 0).map(|n| div().text_size(px(11.5)).text_color(c.faint).child(n.to_string())))
                .when(on, |d| d.child(div().absolute().bottom_0().left_0().right_0().h(px(2.)).rounded(px(1.)).bg(c.accent))),
        )
}

pub fn chip(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_none()
        .max_w(px(130.))
        .truncate()
        .px(px(6.))
        .rounded(px(5.))
        .bg(color.opacity(0.16))
        .text_color(color)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// «+12 −3», en ese orden.
pub fn counts(c: &Colors, added: Option<u32>, deleted: Option<u32>) -> Div {
    let one = |sign: &str, n: Option<u32>, color| n.filter(|n| *n > 0).map(|n| div().text_color(color).child(format!("{sign}{n}")));
    div().flex().flex_none().gap(px(6.)).text_size(px(11.5)).children(one("+", added, c.add)).children(one("−", deleted, c.del))
}

/// Mensaje centrado para una zona sin contenido.
pub fn empty(c: &Colors, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Div {
    let body = body.into();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(20.))
        .child(div().text_size(px(15.)).text_color(c.dim).child(title.into()))
        .when(!body.is_empty(), |d| d.child(div().max_w(px(380.)).text_center().text_size(px(12.5)).text_color(c.faint).child(body)))
}
