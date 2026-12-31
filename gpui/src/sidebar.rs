//! Panel lateral: pestañas, archivos cambiados y caja del commit. También lo que
//! va al centro cuando no hay nada que comparar.

use crate::menu::{Item, call, danger, item};
use crate::style::{Btn, Colors, Kind, btn, check, chip, icon, icon_btn, tab, tip};
use crate::{Edge, Shell};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::{prelude::*, *};
use ramal::git::ops::Side;
use ramal::git::status::{FileChange, FileKind};
use ramal::ui::changes::{can_commit, can_write, discard_modal, idle, missing, visible};
use ramal::ui::icons::Icon;
use ramal::ui::modals::Modal;
use ramal::ui::session::{Session, Tab, includable};
use ramal::ui::widgets::Tri;
use ramal::ui::{Cmd, pending_text};
use std::ops::Range;

pub const ROW: f32 = 28.0;

pub fn badge(kind: FileKind, c: &Colors) -> (&'static str, Hsla, &'static str) {
    match kind {
        FileKind::New => ("N", c.add, "nuevo"),
        FileKind::Modified => ("M", c.dim, "modificado"),
        FileKind::Deleted => ("E", c.del, "eliminado"),
        FileKind::Renamed => ("R", c.info, "renombrado"),
        FileKind::Conflicted => ("!", c.del, "en conflicto"),
    }
}

/// Nombre y carpeta de un archivo, en una sola línea que se recorta.
pub fn name_and_dir(c: &Colors, path: &str, tone: Hsla) -> Div {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(7.))
        .child(div().flex_none().max_w(relative(0.85)).truncate().text_color(tone).font_weight(FontWeight(460.)).child(name.to_owned()))
        .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(c.faint).child(dir.to_owned()))
}

/// Filtro de una lista: una fila más de ella, sin caja.
pub fn filter(c: &Colors, input: &Entity<gpui_kit::component::input::InputState>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(38.))
        .pl(px(15.))
        .pr(px(6.))
        .border_b_1()
        .border_color(c.line)
        .child(icon(Icon::Search, 13., c.faint))
        .child(Input::new(input).appearance(false).cleanable(true).text_size(px(13.)).flex_1())
}

impl Shell {
    pub fn sidebar(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.session() else { return div().into_any_element() };
        let now = s.tab;
        let go = |t: Tab| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(Cmd::Tab(t), w, cx));
        let tabs = div()
            .flex()
            .flex_none()
            .h(px(40.))
            .border_b_1()
            .border_color(c.line)
            .child(tab(c, "cambios", "Cambios", Some(s.status.files.len()), now == Tab::Changes).on_click(go(Tab::Changes)))
            .child(tab(c, "historial", "Historial", None, now == Tab::History).on_click(go(Tab::History)))
            // «Por traer» aparece solo cuando hay algo que revisar.
            .when(s.status.behind > 0 || now == Tab::Incoming, |d| {
                d.child(tab(c, "traer", "Por traer", Some(s.status.behind as usize), now == Tab::Incoming).on_click(go(Tab::Incoming)))
            });
        let body = if now == Tab::Changes { self.changes_side(c, cx) } else { self.history_side(c, window, cx) };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.side_w))
            .h_full()
            .bg(c.bg)
            .border_r_1()
            .border_color(c.line)
            .child(tabs)
            .child(body)
            .into_any_element()
    }

    fn changes_side(&mut self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.core.app.busy.is_some();
        let Some(s) = self.session() else { return div().into_any_element() };
        if idle(s) {
            return div().flex_1().pt(px(22.)).text_center().text_color(c.faint).child("Sin archivos cambiados").into_any_element();
        }
        let shown = visible(s);
        let (n, merging) = (s.status.files.len(), s.status.pending);
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let notice = merging.map(|op| {
            let left = s.status.unresolved.len();
            let abort = Modal::confirm(
                &format!("Abortar {}", op.label().to_lowercase()),
                "El repositorio volverá a como estaba antes de empezar. Se perderá lo que hayas resuelto.",
                "Abortar",
                Cmd::Abort,
            );
            let ready = !busy && left == 0;
            let done = btn(c, "terminar", Btn { text: "Terminar".into(), icon: None, kind: Kind::Primary, on: ready });
            let quit = btn(c, "abortar", Btn { text: "Abortar".into(), icon: None, kind: Kind::Ghost, on: !busy });
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.))
                .px(px(14.))
                .py(px(10.))
                .bg(c.select)
                .child(div().text_color(c.accent_text).child(pending_text(op, left)))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(done.when(ready, |d| d.on_click(act(Cmd::Continue))))
                        .child(quit.when(!busy, |d| d.on_click(act(Cmd::Show(Box::new(abort)))))),
                )
        });
        let summary = if merging.is_some() {
            let text = if n == 1 { "1 archivo".to_owned() } else { format!("{n} archivos") };
            div().h(px(36.)).flex_none().flex().items_center().px(px(14.)).text_size(px(12.)).text_color(c.dim).child(text).into_any_element()
        } else {
            self.summary_row(c, &shown, busy, cx)
        };
        let list = if shown.is_empty() {
            let t = if n == 0 { "" } else { "Ningún archivo coincide" };
            div().flex_1().pt(px(22.)).text_center().text_color(c.faint).child(t).into_any_element()
        } else {
            uniform_list("lista de cambios", shown.len(), cx.processor(|s, r: Range<usize>, _, cx| s.file_rows(r, cx)))
                .track_scroll(&self.files_scroll)
                .flex_1()
                .min_h_0()
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(notice)
            .child(filter(c, &self.files_filter))
            .child(summary)
            .child(list)
            .when(merging.is_none(), |d| d.child(self.commit_box(c, busy, cx)))
            .into_any_element()
    }

    /// Cuántos entran al commit, con la casilla de todos y lo que se hace en bloque.
    fn summary_row(&self, c: &Colors, shown: &[usize], busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.session() else { return div().into_any_element() };
        let states: Vec<Tri> = shown.iter().map(|&i| s.state_of(&s.status.files[i])).collect();
        let all = if !states.is_empty() && states.iter().all(|t| *t == Tri::On) {
            Tri::On
        } else if states.iter().all(|t| *t == Tri::Off) {
            Tri::Off
        } else {
            Tri::Some
        };
        let (n, inc) = (s.status.files.len(), s.included());
        let text = if n == 1 { format!("{inc} de 1 archivo") } else { format!("{inc} de {n} archivos") };
        let paths: Vec<String> = shown.iter().map(|&i| s.status.files[i].path.clone()).collect();
        let chosen = s.chosen();
        let bulk = !chosen.is_empty() && !busy;
        let k = chosen.len();
        let (discard, stash) = (discard_modal(chosen.clone()), Modal::Stash { name: String::new(), files: chosen });
        let act = |m: Modal| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(Cmd::Show(Box::new(m.clone())), w, cx));
        div()
            .h(px(36.))
            .flex()
            .flex_none()
            .items_center()
            .pl(px(14.))
            .pr(px(8.))
            .child(
                div()
                    .id("todos")
                    .role(accesskit::Role::CheckBox)
                    .aria_label("Incluir todos")
                    .flex()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .gap(px(9.))
                    .child(check(c, all))
                    .child(div().text_size(px(12.)).text_color(c.dim).child(text))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.with_session(|x| x.set_included(paths.iter().map(String::as_str), all != Tri::On));
                        cx.notify();
                    })),
            )
            .when(bulk && s.status.head.is_some(), |d| {
                d.child(icon_btn(c, "guardar marcados", Icon::Stash, format!("Guardar en borrador los {k} archivos marcados"), false).on_click(act(stash)))
            })
            .when(bulk, |d| {
                d.child(icon_btn(c, "descartar marcados", Icon::Trash, format!("Descartar los {k} archivos marcados"), false).on_click(act(discard)))
            })
            .into_any_element()
    }

    fn file_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let Some(s) = self.session() else { return Vec::new() };
        let shown = visible(s);
        let merging = s.status.pending.is_some();
        let mut out = Vec::with_capacity(range.len());
        for n in range.start..range.end.min(shown.len()) {
            let f = &s.status.files[shown[n]];
            let marked = s.changes.marked.contains(&f.path);
            let on = s.changes.selected.as_ref() == Some(&f.path) || marked;
            let (letter, color, word) = badge(f.kind, &c);
            let state = s.state_of(f);
            let mark = if merging {
                let left = s.status.unresolved.contains(&f.path);
                icon(if left { Icon::Warn } else { Icon::Check }, 13., if left { c.del } else { c.add }).into_any_element()
            } else if includable(f) {
                check(&c, state).into_any_element()
            } else {
                icon(Icon::Folder, 12., c.faint).into_any_element()
            };
            let (g, h, k) = (f.clone(), f.clone(), f.clone());
            let boxed = div()
                .id(("casilla", n))
                .role(accesskit::Role::CheckBox)
                .aria_label(format!("Incluir {}", f.path))
                .w(px(24.))
                .h_full()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(mark)
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.toggle_file(&g, cx);
                }));
            out.push(
                div()
                    .h(px(ROW))
                    .px(px(6.))
                    .py(px(1.))
                    .child(
                        div()
                            .id(("archivo", n))
                            .role(accesskit::Role::ListItem)
                            .aria_label(format!("{}, {word}", f.path))
                            .size_full()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .pl(px(4.))
                            .pr(px(9.))
                            .rounded(px(6.))
                            .when(on, |d| d.bg(c.select))
                            .when(!on, |d| d.hover(|s| s.bg(c.hover)))
                            .child(boxed)
                            .child(name_and_dir(&c, &f.path, if state == Tri::Off && !merging { c.dim } else { c.text }))
                            .child(div().flex_none().w(px(10.)).text_center().text_size(px(11.5)).text_color(color).child(if merging && f.kind == FileKind::Conflicted { "" } else { letter }))
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| s.pick_file(&h, n, e, w, cx)))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                    let items = s.file_menu(&k);
                                    s.open_menu(e.position, items, cx);
                                }),
                            ),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// La casilla de un archivo marcado aplica a todos los marcados.
    pub fn toggle_file(&mut self, f: &FileChange, cx: &mut Context<Self>) {
        self.with_session(|s| {
            if !includable(f) || s.status.pending.is_some() {
                return;
            }
            let on = s.state_of(f) != Tri::On;
            let group: Vec<String> =
                if s.changes.marked.contains(&f.path) { s.changes.marked.iter().cloned().collect() } else { vec![f.path.clone()] };
            s.set_included(group.iter().map(String::as_str), on);
        });
        cx.notify();
    }

    fn pick_file(&mut self, f: &FileChange, n: usize, e: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if e.click_count() == 2 {
            return self.send(Cmd::OpenEditor(Some(f.path.clone())), window, cx);
        }
        let m = e.modifiers();
        let several = m.secondary(cx);
        let mut plain = false;
        self.with_session(|s| {
            let shown = visible(s);
            let anchor = s.changes.selected.clone();
            if m.shift && let Some(a) = shown.iter().position(|&i| Some(&s.status.files[i].path) == anchor.as_ref()) {
                s.changes.marked = shown[a.min(n)..=a.max(n)].iter().map(|&i| s.status.files[i].path.clone()).collect();
            } else if several {
                if s.changes.marked.is_empty() {
                    s.changes.marked.extend(anchor);
                }
                if !s.changes.marked.remove(&f.path) {
                    s.changes.marked.insert(f.path.clone());
                }
            } else {
                s.changes.marked.clear();
                plain = true;
            }
        });
        if plain {
            self.send(Cmd::SelectFile(f.path.clone()), window, cx);
        }
        cx.notify();
    }

    fn file_menu(&self, f: &FileChange) -> Vec<Item> {
        let busy = self.core.app.busy.is_some();
        let Some(s) = self.session() else { return Vec::new() };
        let marked = s.changes.marked.contains(&f.path);
        let group: Vec<FileChange> =
            if marked { s.status.files.iter().filter(|x| s.changes.marked.contains(&x.path)).cloned().collect() } else { vec![f.clone()] };
        let many = group.len() > 1;
        let name = f.path.rsplit('/').next().unwrap_or(&f.path);
        let mut v = Vec::new();
        if many {
            for (text, on) in [("Incluir en el commit", true), ("Quitar del commit", false)] {
                let paths: Vec<String> = group.iter().map(|x| x.path.clone()).collect();
                v.push(call(text, true, move |s, _, _| s.with_session(|x| x.set_included(paths.iter().map(String::as_str), on))));
            }
        } else {
            let there = f.kind != FileKind::Deleted;
            v.push(item("Abrir en el editor", there, Cmd::OpenEditor(Some(f.path.clone()))));
            v.push(item("Mostrar en su carpeta", there, Cmd::Reveal(Some(f.path.clone()))));
            v.push(item("Copiar ruta", true, Cmd::CopyText(f.path.clone())));
            if f.untracked {
                v.push(Item::Line);
                v.push(item("Ignorar este archivo", !busy, Cmd::Ignore(format!("/{}", f.path))));
                if let Some((_, ext)) = name.rsplit_once('.').filter(|x| !x.0.is_empty()) {
                    v.push(item(format!("Ignorar todos los .{ext}"), !busy, Cmd::Ignore(format!("*.{ext}"))));
                }
            }
        }
        v.push(Item::Line);
        let ok = !busy && s.status.pending.is_none() && group.iter().all(|x| !x.submodule && x.kind != FileKind::Conflicted);
        let what = if many { format!("los {} seleccionados", group.len()) } else { name.to_owned() };
        let chosen = s.chosen();
        let same = chosen.len() == group.len() && group.iter().all(|g| chosen.contains(g));
        let mut sets = vec![(what, group, ok)];
        if chosen.len() > 1 && !same && !busy && s.status.pending.is_none() {
            sets.push((format!("los {} marcados", chosen.len()), chosen, true));
        }
        for (what, files, ok) in &sets {
            let m = Modal::Stash { name: String::new(), files: files.clone() };
            v.push(item(format!("Guardar {what} en borrador…"), *ok && s.status.head.is_some(), Cmd::Show(Box::new(m))));
        }
        v.push(Item::Line);
        for (what, files, ok) in sets {
            v.push(danger(format!("Descartar {what}…"), ok, Cmd::Show(Box::new(discard_modal(files)))));
        }
        v
    }

    fn commit_box(&self, c: &Colors, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let Some(s) = &app.session else { return div().into_any_element() };
        let ai = app.cfg.ai_messages.then_some(app.cfg.ai_writer);
        let writing = s.writing.is_some();
        let len = s.draft.summary.chars().count();
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let magic = if writing {
            Some(icon_btn(c, "dejar", Icon::Close, "Dejar de escribir", false).on_click(act(Cmd::CancelWrite)))
        } else {
            ai.map(|by| {
                let can = can_write(s);
                let t = if can { format!("Generar mensaje: {} {}", by.name(), by.terms()) } else { "Marca algún archivo para generar el mensaje".into() };
                icon_btn(c, "generar", Icon::Spark, t, false).when(!can, |d| d.opacity(0.5)).when(can, |d| d.on_click(act(Cmd::Write)))
            })
        };
        let note = writing.then(|| div().px(px(11.)).pt(px(6.)).text_size(px(11.5)).text_color(c.accent_text).child(format!("{} está escribiendo…", ai.unwrap_or_default().name())));
        let message = div()
            .flex()
            .flex_col()
            .rounded(px(9.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            .children(note)
            .child(
                div()
                    .flex()
                    .items_center()
                    .pr(px(5.))
                    .child(Input::new(&self.summary).appearance(false).disabled(writing).text_size(px(13.)).flex_1())
                    // Pasado de 72 la mayoría de herramientas corta el título.
                    .when(len > 50, |d| d.child(div().px(px(4.)).text_size(px(11.)).text_color(if len > 72 { c.del } else { c.faint }).child(len.to_string())))
                    .children(magic),
            )
            .child(div().h(px(1.)).mx(px(10.)).bg(c.line))
            .child(Textarea::new(&self.body).appearance(false).disabled(writing).text_size(px(13.)));
        let amend = s.draft.amend;
        let fix = s.status.head.is_some().then(|| {
            div()
                .id("corregir")
                .role(accesskit::Role::CheckBox)
                .aria_label("Corregir el último commit")
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(24.))
                .child(check(c, if amend { Tri::On } else { Tri::Off }))
                .child("Corregir el último commit")
                .on_click(act(Cmd::SetAmend(!amend)))
        });
        let warn = (amend && s.status.published() && s.status.ahead == 0).then(|| {
            div().text_size(px(11.5)).text_color(c.accent_text).child("Ese commit ya está en el remoto: después tendrás que forzar el envío.")
        });
        let n = s.included();
        let what = match (amend, n) {
            (true, _) => "Corregir último commit".to_owned(),
            (_, 0) => "Nada incluido".to_owned(),
            (_, 1) => "Commit de 1 archivo".to_owned(),
            _ => format!("Commit de {n} archivos"),
        };
        let text = match &s.status.branch {
            Some(b) if n > 0 && !amend => format!("{what} en {b}"),
            _ => what,
        };
        let ready = can_commit(s, busy);
        let go = btn(c, "commit", Btn { text: text.into(), icon: None, kind: Kind::Primary, on: ready })
            .w_full()
            .h(px(34.))
            .tooltip(tip(if ready { "⌘ Intro" } else { missing(s) }))
            .when(ready, |d| d.on_click(act(Cmd::Commit)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .p(px(10.))
            .border_t_1()
            .border_color(c.line)
            .child(message)
            .children(fix)
            .children(warn)
            .child(go)
            .into_any_element()
    }

    pub fn changes_center(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.core.app.busy.is_some();
        let Some(s) = self.session() else { return div().into_any_element() };
        if idle(s) {
            return self.resting(c, busy, cx);
        }
        let Some(f) = s.selected_file().cloned() else { return div().into_any_element() };
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let conflict = (f.kind == FileKind::Conflicted).then(|| {
            let left = s.status.unresolved.contains(&f.path);
            let options = [
                ("Usar mi versión", Cmd::Resolve(f.path.clone(), Side::Ours)),
                ("Usar la otra", Cmd::Resolve(f.path.clone(), Side::Theirs)),
                ("Editar a mano", Cmd::OpenEditor(Some(f.path.clone()))),
            ];
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(8.))
                .bg(c.select)
                .child(if left { "Las dos ramas cambiaron este archivo." } else { "Resuelto: quedará como se ve aquí." })
                .children(options.map(|(t, cmd)| {
                    btn(c, t, Btn { text: t.into(), icon: None, kind: Kind::Normal, on: !busy }).when(!busy, |d| d.on_click(act(cmd)))
                }))
        });
        let head = self.diff_header(c, &f.path, f.orig.as_deref(), f.kind, cx);
        let body = if f.submodule {
            let t = if f.untracked {
                "Es otro repositorio Git dentro de este. No se incluye en el commit."
            } else {
                "El submódulo apunta a otro commit. Inclúyelo para guardar esa referencia."
            };
            crate::style::empty(c, "Submódulo", t).into_any_element()
        } else {
            self.diff_body(c, true, window, cx)
        };
        div().size_full().flex().flex_col().child(head).children(conflict).child(body).into_any_element()
    }

    /// Sin cambios locales: qué sigue, en vez de un panel vacío.
    fn resting(&self, c: &Colors, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let Some(s) = &app.session else { return div().into_any_element() };
        let st = &s.status;
        let count = |n: u32| if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
        let (title, body, next) = if st.behind > 0 {
            let b = format!("Hay {} en el remoto que aún no tienes.", count(st.behind));
            ("Sin cambios locales", b, Some((format!("Ver {} por traer", count(st.behind)), Cmd::Tab(Tab::Incoming))))
        } else if st.ahead > 0 {
            let b = if st.ahead == 1 { "Tienes 1 commit sin enviar.".to_owned() } else { format!("Tienes {} sin enviar.", count(st.ahead)) };
            ("Sin cambios locales", b, Some((format!("Enviar {}", count(st.ahead)), Cmd::Push { force: false })))
        } else if s.known && s.refs.remotes.is_empty() && st.head.is_some() {
            let publish = Cmd::Show(Box::new(Modal::publish(&s.info.root, app.accounts.as_ref())));
            ("Sin cambios locales", "Este repositorio solo está en tu equipo.".to_owned(), Some(("Publicar repositorio".into(), publish)))
        } else {
            ("Todo al día", "No hay cambios sin guardar en un commit.".to_owned(), None)
        };
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let rest = [
            (Icon::Clock, "Ver el historial", "⌘2", Cmd::Tab(Tab::History)),
            (Icon::Code, "Abrir en el editor", "⇧⌘E", Cmd::OpenEditor(None)),
            (Icon::Folder, "Mostrar la carpeta", "", Cmd::Reveal(None)),
            (Icon::Edit, "Corregir el último commit", "", Cmd::SetAmend(true)),
        ];
        let rows = rest.into_iter().filter(|r| st.head.is_some() || !matches!(r.3, Cmd::SetAmend(_))).enumerate().map(|(i, (ic, text, keys, cmd))| {
            div()
                .id(text)
                .role(accesskit::Role::Button)
                .aria_label(text)
                .h(px(40.))
                .px(px(15.))
                .flex()
                .items_center()
                .gap(px(13.))
                .when(i > 0, |d| d.border_t_1().border_color(c.line))
                .hover(|s| s.bg(c.hover))
                .child(icon(ic, 14., c.dim))
                .child(div().flex_1().child(text))
                .child(div().text_size(px(11.5)).text_color(c.faint).child(keys))
                .on_click(act(cmd))
        });
        let block = div()
            .w(px(340.))
            .flex()
            .flex_col()
            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_color(c.dim).pb(px(16.)).child(body))
            .children(next.map(|(text, cmd)| {
                btn(c, "siguiente", Btn { text: text.into(), icon: None, kind: Kind::Primary, on: !busy }).h(px(34.)).mb(px(12.)).when(!busy, |d| d.on_click(act(cmd)))
            }))
            .child(div().rounded(px(10.)).border_1().border_color(c.line).overflow_hidden().children(rows));
        div().size_full().flex().items_center().justify_center().child(block).into_any_element()
    }

    /// Línea que se arrastra para repartir el alto del panel.
    pub fn split_line(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("reparto")
            .flex_none()
            .h(px(7.))
            .mt(px(-3.))
            .mb(px(-3.))
            .flex()
            .items_center()
            .cursor_row_resize()
            .child(div().h(px(1.)).w_full().bg(c.line))
            .on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, _| s.edge = Some(Edge::Files)))
    }
}

/// Etiqueta de estado en el encabezado del diff.
pub fn kind_chip(c: &Colors, kind: FileKind) -> Option<Div> {
    let (_, color, word) = badge(kind, c);
    (kind != FileKind::Modified).then(|| chip(word, color))
}

/// Para los avisos de lo que está por traer.
pub fn is_touched(s: &Session, f: &ramal::git::history::CommitFile) -> bool {
    ramal::ui::history::touched(s, f)
}
