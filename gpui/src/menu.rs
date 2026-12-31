//! Menús: una lista de opciones sobre lo demás. El mismo sirve para el clic
//! derecho y para los botones que despliegan acciones.

use crate::Shell;
use crate::style::Colors;
use gpui_kit::{prelude::*, *};
use ramal::ui::Cmd;
use std::rc::Rc;

type Run = Rc<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;

pub enum Item {
    Line,
    Do { text: SharedString, keys: &'static str, on: bool, danger: bool, run: Run },
}

pub fn item(text: impl Into<SharedString>, on: bool, cmd: Cmd) -> Item {
    keyed(text, "", on, cmd)
}

pub fn keyed(text: impl Into<SharedString>, keys: &'static str, on: bool, cmd: Cmd) -> Item {
    let run: Run = Rc::new(move |s, w, cx| s.send(cmd.clone(), w, cx));
    Item::Do { text: text.into(), keys, on, danger: false, run }
}

pub fn danger(text: impl Into<SharedString>, on: bool, cmd: Cmd) -> Item {
    let run: Run = Rc::new(move |s, w, cx| s.send(cmd.clone(), w, cx));
    Item::Do { text: text.into(), keys: "", on, danger: true, run }
}

pub fn call(text: impl Into<SharedString>, on: bool, f: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) -> Item {
    Item::Do { text: text.into(), keys: "", on, danger: false, run: Rc::new(f) }
}

pub struct Menu {
    pub at: Point<Pixels>,
    pub items: Vec<Item>,
}

impl Shell {
    pub fn open_menu(&mut self, at: Point<Pixels>, items: Vec<Item>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { at, items });
        cx.notify();
    }

    pub fn render_menu(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let rows = m.items.iter().enumerate().map(|(i, it)| match it {
            Item::Line => div().h(px(7.)).flex().items_center().child(div().h(px(1.)).w_full().bg(c.line)).into_any_element(),
            Item::Do { text, keys, on, danger, run } => {
                let (on, run) = (*on, run.clone());
                let color = if !on { c.faint } else if *danger { c.del } else { c.text };
                let hover = if *danger { c.del_bg } else { c.hover };
                div()
                    .id(("opción", i))
                    .role(accesskit::Role::MenuItem)
                    .aria_label(text.clone())
                    .h(px(27.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.))
                    .rounded(px(5.))
                    .whitespace_nowrap()
                    .text_color(color)
                    .child(text.clone())
                    .child(div().text_size(px(11.5)).text_color(c.faint).child(*keys))
                    .when(on, |d| {
                        d.hover(move |s| s.bg(hover)).on_click(cx.listener(move |s, _, w, cx| {
                            s.menu = None;
                            run(s, w, cx);
                            cx.notify();
                        }))
                    })
                    .into_any_element()
            }
        });
        let panel = div()
            .id("menú")
            .occlude()
            .min_w(px(190.))
            .p(px(6.))
            .rounded(px(9.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(deferred(anchored().position(m.at).snap_to_window_with_margin(px(8.)).child(panel)).with_priority(3).into_any_element())
    }
}
