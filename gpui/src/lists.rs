//! Listas desplegables (repositorios, ramas y el buscador ⌘K) y los avisos.

use crate::menu::{Item, danger, item, keyed};
use crate::sidebar::filter;
use crate::style::{Btn, Colors, Kind, btn, icon, icon_btn, tab, tip};
use crate::topbar::HEIGHT;
use crate::Shell;
use gpui_kit::component::Sizable;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::{prelude::*, *};
use ramal::ui::icons::Icon;
use ramal::ui::modals::Modal;
use ramal::ui::palette::{Nav, Scope, stays, tilde};
use ramal::ui::repolist::{self, describe, prefix};
use ramal::ui::widgets::ago;
use ramal::ui::{Cmd, Tool, branches};
use std::ops::Range;
use std::time::Duration;

const ROW: f32 = 29.0;

impl Shell {
    /// Lo que se escribió en el filtro de la lista abierta.
    pub fn typed(&mut self, text: String) {
        let app = &mut self.core.app;
        if let Some(p) = app.palette.as_mut().filter(|p| p.scope == Scope::All) {
            p.query = text;
            p.cursor = 0;
        } else if app.picker.query != text {
            app.picker.query = text;
            app.picker.restart();
        }
    }

    /// Ejecuta algo desde una lista y la cierra, salvo que sea para seguir en ella.
    fn pick_from(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if !stays(&cmd) {
            self.core.app.palette = None;
        }
        self.send(cmd, window, cx);
    }

    fn list_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.app.modal.is_some() || self.menu.is_some() {
            return;
        }
        let nav = match e.keystroke.key.as_str() {
            "up" => Nav::Up,
            "down" => Nav::Down,
            "enter" => Nav::Go,
            _ => return,
        };
        cx.stop_propagation();
        let scope = self.core.app.palette.as_ref().map(|p| p.scope);
        if scope == Some(Scope::All) {
            let Some(p) = &mut self.core.app.palette else { return };
            let found = p.matches();
            let Some(last) = found.len().checked_sub(1) else { return };
            match nav {
                Nav::Up => p.cursor = if p.cursor == 0 { last } else { p.cursor - 1 },
                Nav::Down => p.cursor = if p.cursor >= last { 0 } else { p.cursor + 1 },
                Nav::Go => {
                    let cmd = p.entries[found[p.cursor.min(last)]].cmd.clone();
                    return self.pick_from(cmd, window, cx);
                }
            }
            self.pick_scroll.scroll_to_item(p.cursor, ScrollStrategy::Nearest);
            return cx.notify();
        }
        let (at, cmd) = if scope == Some(Scope::Branches) { self.walk_branches(Some(nav)) } else { self.walk_repos(Some(nav)) };
        if let Some(n) = at {
            self.pick_scroll.scroll_to_item(n, ScrollStrategy::Nearest);
        }
        if let Some(cmd) = cmd {
            return self.pick_from(cmd, window, cx);
        }
        cx.notify();
    }

    /// Fila señalada con el teclado y, con Intro, lo que hace.
    fn walk_repos(&mut self, nav: Option<Nav>) -> (Option<usize>, Option<Cmd>) {
        let rows = repolist::rows(&self.core.app);
        let app = &mut self.core.app;
        let path = |n: usize| match rows[n] {
            repolist::Row::Repo(i, _) => Some(app.cfg.repos[i].path.clone()),
            repolist::Row::Group { .. } => None,
        };
        let paths: Vec<_> = (0..rows.len()).map(path).collect();
        let stops: Vec<usize> = (0..rows.len()).filter(|&n| paths[n].is_some()).collect();
        let here = app.session.as_ref().map(|s| s.info.root.clone());
        let last = app.cfg.recent.iter().find(|p| Some(*p) != here.as_ref()).cloned();
        let (at, go) = app.picker.walk(nav, &stops, |n| last.is_some() && paths[n] == last);
        let cmd = at.filter(|_| go).and_then(|n| paths[n].clone()).map(|p| if Some(&p) == here.as_ref() { Cmd::Touch } else { Cmd::Open(p) });
        (at, cmd)
    }

    fn walk_branches(&mut self, nav: Option<Nav>) -> (Option<usize>, Option<Cmd>) {
        let app = &mut self.core.app;
        let Some(s) = &app.session else { return (None, None) };
        let rows = branches::rows(s, &app.picker.query);
        let other = |i: usize| s.refs.branches[i].remote || s.status.branch.as_deref() != Some(&s.refs.branches[i].name);
        let stops: Vec<usize> = (0..rows.len()).filter(|&n| matches!(rows[n], branches::Row::Branch(i) if other(i))).collect();
        let (at, go) = app.picker.walk(nav, &stops, |_| true);
        let cmd = at.filter(|_| go && app.busy.is_none()).and_then(|n| match rows[n] {
            branches::Row::Branch(i) => Some(Cmd::Switch { name: s.refs.branches[i].name.clone(), remote: s.refs.branches[i].remote }),
            _ => None,
        });
        (at, cmd)
    }

    /// La lista de repositorios: en su panel, o en el lateral si no hay ninguno abierto.
    pub fn repo_list(&mut self, c: &Colors, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let n = (0..app.cfg.repos.len()).filter(|&i| repolist::pending(app, i)).count();
        let only = app.only_pending;
        let go = |on: bool| {
            cx.listener(move |s: &mut Self, _: &ClickEvent, _, cx| {
                s.core.app.only_pending = on;
                s.core.app.picker.restart();
                cx.notify();
            })
        };
        let tabs = div()
            .flex()
            .flex_none()
            .h(px(40.))
            .border_b_1()
            .border_color(c.line)
            .child(tab(c, "todos los repositorios", "Todos", None, !only).on_click(go(false)))
            .child(tab(c, "pendientes", "Pendientes", Some(n), only).on_click(go(true)));
        let rows = repolist::rows(app).len();
        let list = if rows == 0 {
            let t = if only && app.picker.query.is_empty() { "Nada pendiente en ningún repositorio" } else { "Ningún repositorio coincide" };
            div().flex_1().pt(px(22.)).text_center().text_color(c.faint).child(t).into_any_element()
        } else {
            uniform_list("repositorios", rows, cx.processor(|s, r: Range<usize>, _, cx| s.repo_rows(r, cx)))
                .track_scroll(&self.pick_scroll)
                .flex_1()
                .min_h_0()
                .pt(px(6.))
                .into_any_element()
        };
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let all = match &app.fetch_all {
            None => btn(c, "buscar en todos", Btn { text: "Buscar en todos".into(), icon: Some(Icon::Fetch), kind: Kind::Ghost, on: true })
                .on_click(act(Cmd::FetchAll))
                .into_any_element(),
            Some(f) => div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(c.dim)
                .child(format!("Buscando {} de {}", f.done, f.total))
                .child(icon_btn(c, "parar", Icon::Close, "Cancelar", false).on_click(act(Cmd::CancelFetchAll)))
                .into_any_element(),
        };
        let add = btn(c, "agregar", Btn { text: "Agregar".into(), icon: Some(Icon::Plus), kind: Kind::Ghost, on: true }).on_click(cx.listener(|s, e: &ClickEvent, _, cx| {
            let app = &s.core.app;
            let mut v = Vec::new();
            if app.desktop {
                v.push(item("Importar de GitHub Desktop", true, Cmd::ImportDesktop));
            }
            v.extend([
                item("Buscar en una carpeta…", true, Cmd::ScanFolder),
                Item::Line,
                keyed("Abrir carpeta…", "⌘O", true, Cmd::PickFolder),
                item("Clonar…", true, Cmd::Show(Box::new(Modal::clone_new(&app.cfg)))),
                item("Crear nuevo…", true, Cmd::Show(Box::new(Modal::init_new(&app.cfg)))),
            ]);
            s.open_menu(e.position(), v, cx);
        }));
        column(c)
            .w_full()
            .child(tabs)
            .child(filter(c, &self.pick))
            .child(list)
            .child(foot(c).child(add).child(all))
            .capture_key_down(cx.listener(Self::list_key))
            .into_any_element()
    }

    fn repo_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let (at, _) = self.walk_repos(None);
        let app = &self.core.app;
        let rows = repolist::rows(app);
        let mut out = Vec::with_capacity(range.len());
        for (n, row) in rows.iter().enumerate().take(range.end).skip(range.start) {
            let row = match row {
                repolist::Row::Group { key, title, n: count, open, pending } => {
                    let key = key.clone();
                    let open = *open;
                    let dot = (!open && *pending > 0).then(|| dotted(*pending, c.info).text_size(px(11.)));
                    group(&c, n, title, *count, open)
                        .children(dot)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let closed = &mut s.core.app.cfg.closed_groups;
                            if open { closed.push(key.clone()) } else { closed.retain(|g| *g != key) }
                            s.send(Cmd::SaveConfig, w, cx);
                        }))
                        .into_any_element()
                }
                repolist::Row::Repo(i, short) => {
                    let r = &app.cfg.repos[*i];
                    let known = app.repos.get(&r.path);
                    let sum = known.and_then(|k| k.summary.as_ref());
                    let current = app.session.as_ref().is_some_and(|s| s.info.root == r.path);
                    let missing = sum.is_some_and(|s| s.missing);
                    let name = r.label();
                    let shown = prefix(&name).filter(|_| *short).map_or(name.as_str(), |x| x.1).to_owned();
                    let status = sum.map_or_else(String::new, describe);
                    let mark = |text: String, color| div().text_color(color).child(text);
                    let marks = sum.filter(|s| !s.missing).map(|s| {
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(7.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(s.changes > 0, |d| d.child(dotted(s.changes, if s.conflicts > 0 { c.del } else { c.info })))
                            .when(s.behind > 0, |d| d.child(mark(format!("↓{}", s.behind), c.accent_text)))
                            .when(s.ahead > 0, |d| d.child(mark(format!("↑{}", s.ahead), c.accent_text)))
                    });
                    let busy = app.quiet.values().any(|q| q.root == r.path);
                    let ic = if missing { icon(Icon::Warn, 12., c.del) } else { icon(Icon::Folder, 12., if current { c.accent_text } else { c.faint }) };
                    let (path, i) = (r.path.clone(), *i);
                    entry(&c, n, current, at == Some(n), format!("{name}. {status}"))
                        .child(ic)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(if missing { c.faint } else if current { c.text } else { c.dim })
                                .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .child(shown),
                        )
                        .children(marks)
                        .when(busy, |d| d.child(Spinner::new().small().color(c.dim)))
                        .tooltip(tip(format!("{}\n{status}", tilde(&r.path))))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !missing {
                                s.pick_from(if current { Cmd::Touch } else { Cmd::Open(path.clone()) }, w, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                let items = s.repo_menu(i, missing);
                                s.open_menu(e.position, items, cx);
                            }),
                        )
                        .into_any_element()
                }
            };
            out.push(div().w_full().h(px(ROW)).py(px(1.)).child(row).into_any_element());
        }
        out
    }

    fn repo_menu(&self, i: usize, missing: bool) -> Vec<Item> {
        let app = &self.core.app;
        let Some(r) = app.cfg.repos.get(i) else { return Vec::new() };
        let path = r.path.clone();
        let alias = Modal::Alias { path: path.clone(), alias: r.alias.clone().unwrap_or_default() };
        let mut v = vec![
            item(if r.pinned { "Quitar de Fijados" } else { "Fijar arriba" }, true, Cmd::Pin(path.clone(), !r.pinned)),
            item("Cambiar nombre en la lista…", true, Cmd::Show(Box::new(alias))),
            Item::Line,
        ];
        for (t, tool) in [("Abrir en el editor", Tool::Editor), ("Mostrar carpeta", Tool::Folder), ("Abrir terminal aquí", Tool::Terminal)] {
            v.push(item(t, !missing, Cmd::OpenWith(path.clone(), tool)));
        }
        if let Some(w) = app.repos.get(&path).and_then(|k| k.meta.web.clone()) {
            v.push(item("Ver en la web", true, Cmd::OpenUrl(w)));
        }
        v.extend([item("Copiar ruta", true, Cmd::CopyText(path.display().to_string())), Item::Line, item("Quitar de la lista", true, Cmd::Forget(path))]);
        v
    }

    fn branch_list(&mut self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.core.app;
        let busy = app.busy.is_some();
        let n = app.session.as_ref().map_or(0, |s| branches::rows(s, &app.picker.query).len());
        let list = if n == 0 {
            let t = if app.picker.query.is_empty() { "Aún no hay ramas" } else { "Ninguna rama coincide" };
            div().flex_1().pt(px(22.)).text_center().text_color(c.faint).child(t).into_any_element()
        } else {
            uniform_list("ramas", n, cx.processor(|s, r: Range<usize>, _, cx| s.branch_rows(r, cx)))
                .track_scroll(&self.pick_scroll)
                .flex_1()
                .min_h_0()
                .pt(px(6.))
                .into_any_element()
        };
        let new = Cmd::Show(Box::new(Modal::NewBranch { name: String::new(), from: None }));
        let add = btn(c, "nueva rama", Btn { text: "Nueva rama".into(), icon: Some(Icon::Plus), kind: Kind::Ghost, on: !busy })
            .when(!busy, |d| d.on_click(cx.listener(move |s, _, w, cx| s.pick_from(new.clone(), w, cx))));
        column(c)
            .w_full()
            .child(filter(c, &self.pick))
            .child(list)
            .child(foot(c).child(add))
            .capture_key_down(cx.listener(Self::list_key))
            .into_any_element()
    }

    fn branch_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let (at, _) = self.walk_branches(None);
        let app = &self.core.app;
        let busy = app.busy.is_some();
        let Some(s) = &app.session else { return Vec::new() };
        let rows = branches::rows(s, &app.picker.query);
        let mut out = Vec::with_capacity(range.len());
        for (n, row) in rows.iter().enumerate().take(range.end).skip(range.start) {
            let label = |text: String, on: bool| {
                div().flex_1().min_w_0().truncate().text_color(if on { c.text } else { c.dim }).when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).child(text)
            };
            let row = match *row {
                branches::Row::Section(k, title, count) => {
                    let open = s.open_sections[k];
                    group(&c, n, title, count, open)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.with_session(|x| x.open_sections[k] = !open);
                            cx.notify();
                        }))
                        .into_any_element()
                }
                branches::Row::Branch(i) => {
                    let b = &s.refs.branches[i];
                    let current = !b.remote && s.status.branch.as_deref() == Some(&b.name);
                    let hint = match &b.worktree {
                        Some(w) => format!("{}\nEn uso en {w}", b.name),
                        None => format!("{}\nÚltimo commit {}", b.name, ago(b.time)),
                    };
                    let go = Cmd::Switch { name: b.name.clone(), remote: b.remote };
                    let far = [(s.status.behind, "↓"), (s.status.ahead, "↑")].into_iter().filter(|x| x.0 > 0).map(|(n, t)| format!("{t}{n}")).collect::<Vec<_>>().join(" ");
                    entry(&c, n, current, at == Some(n), format!("Rama {}", b.name))
                        .child(icon(Icon::Branch, 12., if current { c.accent_text } else { c.faint }))
                        .child(label(b.name.clone(), current))
                        .when(current && !far.is_empty(), |d| d.child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(c.accent_text).child(far)))
                        .tooltip(tip(hint))
                        .when(!current && !busy, |d| d.on_click(cx.listener(move |s, _, w, cx| s.pick_from(go.clone(), w, cx))))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                let items = s.branch_menu(i);
                                s.open_menu(e.position, items, cx);
                            }),
                        )
                        .into_any_element()
                }
                branches::Row::Stash(i) => {
                    let t = s.refs.stashes[i].clone();
                    let sha = t.sha.clone();
                    entry(&c, n, s.history.selected.as_ref() == Some(&t.sha), false, format!("Borrador {}", t.name()))
                        .child(icon(Icon::Stash, 12., c.faint))
                        .child(label(t.name().to_owned(), false))
                        .tooltip(tip(format!("{}\nGuardado {}", t.message, ago(t.time))))
                        .on_click(cx.listener(move |s, _, w, cx| s.pick_from(Cmd::ShowStash(sha.clone()), w, cx)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                let items = vec![
                                    item("Recuperar cambios", !busy, Cmd::StashPop(t.sha.clone())),
                                    danger("Eliminar…", !busy, Cmd::Show(Box::new(Modal::drop_stash(&t)))),
                                ];
                                s.open_menu(e.position, items, cx);
                            }),
                        )
                        .into_any_element()
                }
                branches::Row::Sub(i) => {
                    let path = s.refs.submodules[i].clone();
                    let full = s.info.root.join(&path);
                    entry(&c, n, false, false, format!("Submódulo {path}"))
                        .child(icon(Icon::Folder, 12., c.faint))
                        .child(label(path, false))
                        .on_click(cx.listener(move |s, _, w, cx| s.pick_from(Cmd::Open(full.clone()), w, cx)))
                        .into_any_element()
                }
            };
            out.push(div().w_full().h(px(ROW)).py(px(1.)).child(row).into_any_element());
        }
        out
    }

    fn branch_menu(&self, i: usize) -> Vec<Item> {
        let busy = self.core.app.busy.is_some();
        let Some((s, b)) = self.session().and_then(|s| Some((s, s.refs.branches.get(i)?))) else { return Vec::new() };
        let current = !b.remote && s.status.branch.as_deref() == Some(&b.name);
        let show = |m: Modal| Cmd::Show(Box::new(m));
        let mut v = vec![item("Cambiar a esta rama", !current && !busy, Cmd::Switch { name: b.name.clone(), remote: b.remote })];
        if !current && s.status.branch.is_some() {
            v.push(item(format!("Fusionar en {}", s.branch_label()), !busy && s.status.pending.is_none(), Cmd::Merge(b.name.clone())));
        }
        v.push(item("Nueva rama desde aquí…", !busy, show(Modal::NewBranch { name: String::new(), from: Some(b.name.clone()) })));
        v.push(item("Copiar nombre", true, Cmd::CopyText(b.name.clone())));
        if !b.remote {
            let body = format!("Se eliminará {} de este equipo. Los commits que solo estén en ella se perderán.", b.name);
            v.push(Item::Line);
            v.push(item("Renombrar…", !busy, show(Modal::RenameBranch { old: b.name.clone(), new: b.name.clone() })));
            v.push(danger("Eliminar…", !current && !busy, show(Modal::confirm("Eliminar rama", &body, "Eliminar rama", Cmd::DeleteBranch(b.name.clone())))));
        }
        v
    }

    /// Lista que cuelga de la barra: la de repositorios cubre justo el panel lateral.
    pub fn drawer(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scope = self.core.app.palette.as_ref()?.scope;
        self.core.app.session.as_ref()?;
        let side = self.core.app.cfg.sidebar;
        let edge = if side { self.side_w } else { 300.0 };
        let (left, width, list) = match scope {
            Scope::All => return None,
            Scope::Repos => (if side { 0.0 } else { 132.0 }, if side { self.side_w } else { 320.0 }, self.repo_list(c, window, cx)),
            Scope::Branches => (edge, 330.0, self.branch_list(c, cx)),
        };
        let veil = div().absolute().inset_0().bg(hsla(0., 0., 0., if c.dark { 0.4 } else { 0.18 }));
        let panel = div()
            .id("lista desplegada")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(left))
            .w(px(width))
            .bg(c.panel)
            .border_r_1()
            .when(left > 0.0, |d| d.border_l_1())
            .border_color(c.line)
            .child(list);
        Some(
            div()
                .id("velo")
                .occlude()
                .absolute()
                .top(px(HEIGHT))
                .left_0()
                .right_0()
                .bottom_0()
                .child(veil)
                .on_click(cx.listener(|s, _, w, cx| s.close_list(w, cx)))
                .child(panel)
                .into_any_element(),
        )
    }

    fn close_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.core.app.palette = None;
        self.pump(window, cx);
    }

    /// Buscador rápido (⌘K).
    pub fn palette(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.core.app.palette.as_ref().filter(|p| p.scope == Scope::All)?;
        let n = p.matches().len();
        let list = uniform_list("resultados", n, cx.processor(|s, r: Range<usize>, _, cx| s.palette_rows(r, cx))).track_scroll(&self.pick_scroll).h(px(30. * n.min(11) as f32));
        let width = (f32::from(window.viewport_size().width) - 40.0).min(536.0);
        let panel = div()
            .id("paleta")
            .occlude()
            .w(px(width))
            .p(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            .shadow_lg()
            .child(filter(c, &self.pick))
            .child(list)
            .when(n == 0, |d| d.child(div().p(px(8.)).text_color(c.dim).child("Nada coincide con la búsqueda")))
            .capture_key_down(cx.listener(Self::list_key));
        Some(overlay(c, "velo de paleta", 84.0).on_click(cx.listener(|s, _, w, cx| s.close_list(w, cx))).child(panel).into_any_element())
    }

    fn palette_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.colors;
        let Some(p) = &self.core.app.palette else { return Vec::new() };
        let found = p.matches();
        (range.start..range.end.min(found.len()))
            .map(|k| {
                let e = &p.entries[found[k]];
                let cmd = e.cmd.clone();
                div()
                    .id(("resultado", k))
                    .role(accesskit::Role::ListItem)
                    .aria_label(e.text.clone())
                    .h(px(30.))
                    .w_full()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(6.))
                    .when(k == p.cursor, |d| d.bg(c.select))
                    .when(k != p.cursor, |d| d.hover(|s| s.bg(c.hover)))
                    .child(icon(e.icon, 13., c.dim))
                    .child(div().flex_none().max_w(px(300.)).truncate().child(e.text.clone()))
                    .child(div().flex_none().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(c.info).child(e.mark.clone()))
                    .child(div().flex_1())
                    .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(c.faint).child(e.hint.clone()))
                    .on_click(cx.listener(move |s, _, w, cx| s.pick_from(cmd.clone(), w, cx)))
                    .into_any_element()
            })
            .collect()
    }

    pub fn toasts(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        // La duración la decide aquí: en egui la llevaba el dibujo.
        let life = |t: &ramal::ui::Toast| Duration::from_secs(if t.error.is_some() { 20 } else if t.action.is_some() { 7 } else { 3 });
        let list = &mut self.core.app.toasts;
        list.retain(|t| t.born.elapsed() < life(t));
        let next = list.iter().map(|t| life(t).saturating_sub(t.born.elapsed())).min()?;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(next + Duration::from_millis(20)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        let drop = |i: usize| {
            move |s: &mut Self, cx: &mut Context<Self>| {
                if i < s.core.app.toasts.len() {
                    s.core.app.toasts.remove(i);
                }
                cx.notify();
            }
        };
        let cards: Vec<_> = self.core.app.toasts.iter().enumerate().map(|(i, t)| {
            let small = |id: &'static str, text: String, kind| btn(c, (id, i), Btn { text: text.into(), icon: None, kind, on: true }).h(px(24.));
            let mut row = div().flex().gap(px(6.));
            if let Some((label, cmd)) = &t.action {
                let cmd = cmd.clone();
                row = row.child(small("acción", (*label).to_owned(), Kind::Normal).on_click(cx.listener(move |s, _, w, cx| {
                    drop(i)(s, cx);
                    s.send(cmd.clone(), w, cx);
                })));
            }
            if let Some(e) = &t.error {
                if t.text != e.detail {
                    let m = Modal::ErrorDetail(e.clone());
                    row = row.child(small("detalle", "Ver detalle".into(), Kind::Normal).on_click(cx.listener(move |s, _, w, cx| {
                        drop(i)(s, cx);
                        s.send(Cmd::Show(Box::new(m.clone())), w, cx);
                    })));
                }
                row = row.child(small("cerrar aviso", "Cerrar".into(), Kind::Ghost).on_click(cx.listener(move |s, _, _, cx| drop(i)(s, cx))));
            }
            let buttons = t.action.is_some() || t.error.is_some();
            div()
                .id(("aviso", i))
                .occlude()
                .role(accesskit::Role::Status)
                .aria_label(t.text.clone())
                .max_w(px(420.))
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(if t.error.is_some() { c.del } else { c.line })
                .bg(c.raised)
                .shadow_lg()
                .child(t.text.clone())
                .when(buttons, |d| d.child(row))
        }).collect();
        Some(deferred(div().absolute().right(px(16.)).bottom(px(16.)).flex().flex_col().items_end().gap(px(6.)).children(cards)).with_priority(4).into_any_element())
    }
}

/// Fondo oscurecido que centra lo que se le ponga encima.
pub fn overlay(c: &Colors, id: &'static str, top: f32) -> Stateful<Div> {
    div().id(id).occlude().absolute().inset_0().flex().flex_col().items_center().pt(px(top)).bg(hsla(0., 0., 0., if c.dark { 0.45 } else { 0.25 }))
}

/// Punto y número: lo que hay pendiente.
pub fn dotted(n: usize, color: Hsla) -> Div {
    div().flex().flex_none().items_center().gap(px(4.)).text_color(color).child(div().size(px(5.)).rounded_full().bg(color)).child(n.to_string())
}

fn column(c: &Colors) -> Div {
    div().h_full().flex().flex_col().flex_none().text_color(c.text)
}

fn foot(c: &Colors) -> Div {
    div().h(px(45.)).flex().flex_none().items_center().justify_between().px(px(9.)).border_t_1().border_color(c.line)
}

fn group(c: &Colors, n: usize, title: &str, count: usize, open: bool) -> Stateful<Div> {
    let strong = c.text;
    div()
        .id(("grupo", n))
        .role(accesskit::Role::DisclosureTriangle)
        .aria_label(title.to_owned())
        .h_full()
        .pl(px(17.))
        .pr(px(17.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.5))
        .text_color(c.dim)
        .hover(move |s| s.text_color(strong))
        .child(div().w(px(15.)).flex_none().child(icon(if open { Icon::Down } else { Icon::Right }, 9., c.faint)))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
        .child(div().flex_1().text_color(c.faint).child(count.to_string()))
}

/// Fila de una lista. `cursor`: señalada con el teclado.
fn entry(c: &Colors, n: usize, on: bool, cursor: bool, name: String) -> Stateful<Div> {
    let hover = c.hover;
    div()
        .id(("fila", n))
        .role(accesskit::Role::ListItem)
        .aria_label(name)
        .h_full()
        .mx(px(8.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(if cursor { c.accent.opacity(0.7) } else { transparent_black() })
        .when(on, |d| d.bg(c.select))
        .when(!on, |d| d.hover(move |s| s.bg(hover)))
}
