//! Diálogos. Los mismos de la versión egui, con sus textos y sus comandos.

use crate::Shell;
use crate::lists::overlay;
use crate::style::{Btn, Colors, Kind, MONO, btn, check};
use crate::topbar::avatar;
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::{prelude::*, *};
use ramal::ai::Writer;
use ramal::config::Theme;
use ramal::git::{ops, refs};
use ramal::ui::modals::Modal;
use ramal::ui::palette::tilde;
use ramal::ui::widgets::Tri;
use ramal::ui::{App as Logic, Cmd};
use std::path::PathBuf;

/// Campos de texto del diálogo abierto.
pub struct Form {
    kind: std::mem::Discriminant<Modal>,
    fields: Vec<(&'static str, Entity<InputState>)>,
    _subs: Vec<Subscription>,
}

/// Etiqueta, ayuda y valor de cada campo.
fn fields(m: &Modal) -> Vec<(&'static str, String, String)> {
    let f = |l, h: &str, v: &str| (l, h.to_owned(), v.to_owned());
    match m {
        Modal::NewBranch { name, .. } => vec![f("Nombre", "mi-rama", name)],
        Modal::RenameBranch { new, .. } => vec![f("Nombre nuevo", "mi-rama", new)],
        Modal::Tag { name, .. } => vec![f("Nombre", "v1.0", name)],
        Modal::Stash { name, .. } => vec![f("Nombre (opcional)", "", name)],
        Modal::AddRemote(url) => vec![f("Dirección", "git@github.com:cuenta/repositorio.git", url)],
        Modal::Clone { url, dir, .. } => vec![f("Dirección o dueño/repositorio", "cuenta/repositorio", url), f("Carpeta", "", dir)],
        Modal::Init { name, dir } => vec![f("Nombre", "mi-proyecto", name), f("Carpeta", "", dir)],
        Modal::Alias { path, alias } => vec![f("Nombre", &ramal::git::status::name_of(path), alias)],
        Modal::Settings { name, email, .. } => vec![f("Nombre", "Tu nombre", name), f("Correo", "tu@correo.com", email)],
        Modal::Publish { name, .. } => vec![f("Nombre", "mi-proyecto", name)],
        _ => Vec::new(),
    }
}

fn write(m: &mut Modal, i: usize, text: String) {
    // Los espacios no valen en una rama ni en GitHub; se convierten al escribir.
    let dashed = || text.replace(' ', "-");
    match (m, i) {
        (Modal::NewBranch { name, .. } | Modal::Tag { name, .. } | Modal::Publish { name, .. }, _) => *name = dashed(),
        (Modal::RenameBranch { new, .. }, _) => *new = dashed(),
        (Modal::Stash { name, .. }, _) | (Modal::Init { name, .. } | Modal::Settings { name, .. }, 0) => *name = text,
        (Modal::AddRemote(url), _) | (Modal::Clone { url, .. }, 0) => *url = text,
        (Modal::Clone { dir, .. } | Modal::Init { dir, .. }, _) => *dir = text,
        (Modal::Settings { email, .. }, _) => *email = text,
        (Modal::Alias { alias, .. }, _) => *alias = text,
        _ => {}
    }
}

/// Botón principal: texto, estilo, si se puede, y qué hace.
fn action(app: &Logic, m: &Modal) -> Option<(String, Kind, bool, Cmd)> {
    let ok = |text: &str, on: bool, cmd: Cmd| Some((text.to_owned(), Kind::Primary, on, cmd));
    match m {
        Modal::Confirm { action, cmd, .. } => {
            let kind = if matches!(**cmd, Cmd::CopyText(_)) { Kind::Primary } else { Kind::Danger };
            Some((action.clone(), kind, true, (**cmd).clone()))
        }
        Modal::NewBranch { name, from } => {
            let taken = app.session.as_ref().is_some_and(|s| s.refs.local().any(|b| b.name == *name));
            ok("Crear rama", ops::valid_branch_name(name) && !taken, Cmd::CreateBranch { name: name.clone(), from: from.clone() })
        }
        Modal::RenameBranch { old, new } => {
            ok("Renombrar", ops::valid_branch_name(new) && new != old, Cmd::RenameBranch { old: old.clone(), new: new.clone() })
        }
        Modal::Tag { name, sha } => ok("Crear etiqueta", ops::valid_branch_name(name), Cmd::Tag { name: name.clone(), sha: sha.clone() }),
        Modal::Stash { name, files } => ok("Guardar", true, Cmd::StashPush(name.trim().to_owned(), files.clone())),
        Modal::AddRemote(url) => ok("Conectar", !url.trim().is_empty(), Cmd::AddRemote(refs::expand_clone_url(url))),
        Modal::Clone { url, dir, .. } => {
            let full = refs::expand_clone_url(url);
            let name = refs::clone_dir_name(&full);
            let dest = PathBuf::from(dir).join(&name);
            ok("Clonar", !name.is_empty() && !dest.exists() && app.busy.is_none(), Cmd::Clone { url: full, dest })
        }
        Modal::Init { name, dir } => {
            let dest = PathBuf::from(dir).join(name.trim());
            ok("Crear repositorio", !name.trim().is_empty() && !dest.join(".git").exists(), Cmd::Init(dest))
        }
        Modal::SwitchBlocked { name, remote } => ok("Guardar y cambiar", true, Cmd::SwitchStashing { name: name.clone(), remote: *remote }),
        Modal::NotARepo(path) => ok("Crear repositorio aquí", true, Cmd::Init(path.clone())),
        Modal::Alias { path, alias } => ok("Guardar", true, Cmd::SetAlias(path.clone(), alias.clone())),
        Modal::Found(items) => {
            let on: Vec<PathBuf> = items.iter().filter(|i| i.1).map(|i| i.0.clone()).collect();
            ok(&format!("Agregar {}", on.len()), !on.is_empty(), Cmd::AddRepos(on))
        }
        Modal::Secrets { found, .. } => {
            let mut paths: Vec<String> = found.iter().map(|f| f.path.clone()).collect();
            paths.dedup();
            let text = if paths.len() == 1 { "Quitar ese archivo".to_owned() } else { format!("Quitar esos {} archivos", paths.len()) };
            ok(&text, true, Cmd::Exclude(paths))
        }
        Modal::Publish { name, owner, private, .. } => {
            let valid = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
            ok("Publicar", valid, Cmd::Publish { owner: owner.clone(), name: name.clone(), private: *private })
        }
        Modal::Settings { name, email, .. } => {
            let changed = (name, email) != (&app.identity.0, &app.identity.1);
            let set = Cmd::SetIdentity(name.trim().into(), email.trim().into());
            changed.then(|| ("Guardar".to_owned(), Kind::Primary, !name.trim().is_empty() && email.contains('@'), set))
        }
        Modal::ErrorDetail(e) => Some(("Copiar".into(), Kind::Normal, true, Cmd::CopyText(e.detail.clone()))),
        Modal::Account | Modal::Shortcuts => None,
    }
}

fn heading(app: &Logic, m: &Modal) -> (String, String) {
    let t = |a: &str, b: String| (a.to_owned(), b);
    match m {
        Modal::Confirm { title, body, .. } => (title.clone(), body.clone()),
        Modal::NewBranch { from, .. } => {
            let here = app.session.as_ref().map(|s| s.branch_label()).unwrap_or_default();
            let base = from.as_deref().map_or(here.as_str(), |f| if f.len() >= 40 { &f[..8] } else { f });
            t("Nueva rama", format!("Parte de {base}. Tus cambios sin commit vienen contigo."))
        }
        Modal::RenameBranch { .. } => t("Renombrar rama", String::new()),
        Modal::Tag { sha, .. } => t("Crear etiqueta", format!("Sobre el commit {}.", &sha[..sha.len().min(8)])),
        Modal::Stash { files, .. } => {
            let what = match files.len() {
                0 => "Todos tus cambios se guardan aparte y la carpeta queda limpia.".to_owned(),
                1 => format!("{} se guarda aparte; el resto sigue en tu carpeta.", files[0].path),
                n => format!("{n} archivos se guardan aparte; el resto sigue en tu carpeta."),
            };
            t("Guardar en borrador", format!("{what} Los recuperas desde Ramas, en Borradores."))
        }
        Modal::AddRemote(_) => t("Conectar con un remoto", "Crea un repositorio vacío en GitHub, GitLab u otro servidor, y pega aquí su dirección.".into()),
        Modal::Clone { url, dir, .. } => {
            let name = refs::clone_dir_name(&refs::expand_clone_url(url));
            let dest = PathBuf::from(dir).join(&name);
            let body = match (name.is_empty(), dest.exists()) {
                (true, _) => String::new(),
                (_, true) => format!("Ya existe {}", tilde(&dest)),
                _ => format!("Se clonará en {}", tilde(&dest)),
            };
            t("Clonar repositorio", body)
        }
        Modal::Init { .. } => t("Crear repositorio", String::new()),
        Modal::SwitchBlocked { name, .. } => t(
            "Tienes cambios que chocan",
            format!("Archivos que editaste son distintos en {name}. Puedo guardarlos en un borrador y cambiar de rama; luego los recuperas desde Ramas."),
        ),
        Modal::NotARepo(p) => {
            t("Aquí no hay un repositorio", format!("{} no usa Git todavía. Puedes empezar a usarlo ahora: tus archivos no se modifican.", tilde(p)))
        }
        Modal::ErrorDetail(e) => t("Detalle", e.friendly().unwrap_or_default().to_owned()),
        Modal::Alias { .. } => t("Nombre en la lista", "Solo cambia cómo lo ves en Ramal. Déjalo vacío para usar el nombre de la carpeta.".into()),
        Modal::Found(items) => (format!("{} repositorios nuevos", items.len()), String::new()),
        Modal::Account => t("Cuenta de GitHub", String::new()),
        Modal::Shortcuts => t("Atajos de teclado", String::new()),
        Modal::Settings { .. } => t("Ajustes", String::new()),
        Modal::Secrets { writing: true, .. } => {
            t("Estos cambios parecen incluir credenciales", "No se envió nada. Quita esos archivos del commit o escribe tú el mensaje.".into())
        }
        Modal::Secrets { .. } => t(
            "Este commit parece incluir credenciales",
            "Una vez enviadas quedan en el historial, aunque luego borres el archivo. Revisa antes de seguir.".into(),
        ),
        Modal::Publish { .. } => t("Publicar en GitHub", "Se creará el repositorio y se enviará tu rama actual.".into()),
    }
}

impl Shell {
    /// Crea los campos al abrir un diálogo y los suelta al cerrarlo.
    pub fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.core.app.modal else {
            if self.form.take().is_some() && self.core.app.palette.is_none() {
                window.focus(&self.focus, cx);
            }
            return;
        };
        let kind = std::mem::discriminant(m);
        if self.form.as_ref().is_some_and(|f| f.kind == kind) {
            return;
        }
        let (mut list, mut subs) = (Vec::new(), Vec::new());
        for (i, (label, hint, value)) in fields(m).into_iter().enumerate() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value));
            subs.push(cx.subscribe_in(&input, window, move |s, e, ev: &InputEvent, w, cx| match ev {
                InputEvent::Change => {
                    let text = e.read(cx).value().to_string();
                    if let Some(m) = &mut s.core.app.modal {
                        write(m, i, text);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => s.confirm(w, cx),
                _ => {}
            }));
            list.push((label, input));
        }
        match list.first() {
            Some((_, first)) => first.clone().update(cx, |i, cx| i.focus(window, cx)),
            None => window.focus(&self.focus, cx),
        }
        self.form = Some(Form { kind, fields: list, _subs: subs });
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.core.app.modal = None;
        self.pump(window, cx);
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let app = &self.core.app;
        let Some((_, kind, on, cmd)) = app.modal.as_ref().and_then(|m| action(app, m)) else { return };
        // Lo que no tiene vuelta fácil no se confirma con Intro.
        if on && kind != Kind::Danger {
            self.core.app.modal = None;
            self.send(cmd, window, cx);
        }
    }

    pub fn dialog(&mut self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let app = &self.core.app;
        let m = app.modal.as_ref()?;
        let (title, body) = heading(app, m);
        let wide = matches!(m, Modal::Clone { .. } | Modal::ErrorDetail(_) | Modal::Found(_) | Modal::Secrets { .. });
        let inputs = self.form.iter().flat_map(|f| &f.fields).map(|(label, input)| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().text_size(px(12.)).text_color(c.dim).child(*label))
                .child(Input::new(input).aria_label(*label).text_size(px(13.)))
        });
        let extra = self.dialog_extra(c, m, cx);
        let main = action(app, m).map(|(text, kind, on, cmd)| {
            btn(c, "aceptar", Btn { text: text.into(), icon: None, kind, on }).h(px(30.)).when(on, |d| {
                d.on_click(cx.listener(move |s, _, w, cx| {
                    s.core.app.modal = None;
                    s.send(cmd.clone(), w, cx);
                }))
            })
        });
        let anyway = matches!(m, Modal::Secrets { writing: false, .. }).then(|| {
            btn(c, "incluir", Btn { text: "Incluir de todos modos".into(), icon: None, kind: Kind::Danger, on: true }).h(px(30.)).on_click(cx.listener(|s, _, w, cx| {
                s.core.app.modal = None;
                s.send(Cmd::CommitAnyway, w, cx);
            }))
        });
        let done = main.is_none() || matches!(m, Modal::ErrorDetail(_));
        let close = btn(c, "cerrar", Btn { text: if done { "Listo" } else { "Cancelar" }.into(), icon: None, kind: if done { Kind::Normal } else { Kind::Ghost }, on: true })
            .h(px(30.))
            .on_click(cx.listener(|s, _, w, cx| s.close_dialog(w, cx)));
        let room = f32::from(window.viewport_size().height) - 170.0;
        let panel = div()
            .id("diálogo")
            .occlude()
            .role(accesskit::Role::Dialog)
            .aria_label(title.clone())
            .w(px(if wide { 560. } else { 460. }))
            .max_w(relative(0.92))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            .shadow_lg()
            .child(div().text_size(px(16.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when(!body.is_empty(), |d| d.child(div().text_color(c.dim).child(body)))
            .child(div().id("contenido").max_h(px(room)).overflow_y_scroll().flex().flex_col().gap(px(10.)).children(inputs).children(extra))
            .child(div().flex().justify_end().gap(px(8.)).child(close).children(anyway).children(main));
        let veil = overlay(c, "velo del diálogo", 0.0).justify_center().on_click(cx.listener(|s, _, w, cx| s.close_dialog(w, cx)));
        Some(deferred(veil.child(panel)).with_priority(2).into_any_element())
    }

    /// Lo propio de cada diálogo, además de sus campos.
    fn dialog_extra(&self, c: &Colors, m: &Modal, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let app = &self.core.app;
        let tick = |id: &'static str, text: &'static str, on: bool, f: fn(&mut Shell)| {
            div()
                .id(id)
                .role(accesskit::Role::CheckBox)
                .aria_label(text)
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(24.))
                .child(check(c, if on { Tri::On } else { Tri::Off }))
                .child(text)
                .on_click(cx.listener(move |s, _, w, cx| {
                    f(s);
                    s.pump(w, cx);
                }))
                .into_any_element()
        };
        let head = |t: &'static str| div().pt(px(6.)).font_weight(FontWeight::SEMIBOLD).child(t).into_any_element();
        let dim = |t: String| div().text_color(c.dim).child(t).into_any_element();
        match m {
            Modal::Publish { private, owner, owners, .. } => {
                let mut v = Vec::new();
                if owners.len() > 1 {
                    v.push(div().flex().flex_wrap().gap(px(6.)).children(owners.iter().enumerate().map(|(i, o)| {
                        let (on, name) = (o == owner, o.clone());
                        btn(c, ("dueño", i), Btn { text: o.clone().into(), icon: None, kind: if on { Kind::On } else { Kind::Ghost }, on: true }).on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(Modal::Publish { owner, .. }) = &mut s.core.app.modal {
                                *owner = name.clone();
                            }
                            cx.notify();
                        }))
                    })).into_any_element());
                }
                v.push(tick("privado", "Privado", *private, |s| {
                    if let Some(Modal::Publish { private, .. }) = &mut s.core.app.modal {
                        *private ^= true;
                    }
                }));
                if !private {
                    v.push(div().text_color(c.accent_text).child("Cualquiera en internet podrá ver el código y su historial.").into_any_element());
                }
                v
            }
            Modal::ErrorDetail(e) => {
                vec![div().font_family(MONO).text_size(px(12.)).text_color(c.dim).child(e.detail.clone()).into_any_element()]
            }
            Modal::Secrets { found, .. } => found
                .iter()
                .map(|f| {
                    let place = if f.line > 0 { format!("línea {}, {}", f.line, f.what) } else { f.what.to_owned() };
                    div().flex().gap(px(10.)).child(f.path.clone()).child(div().text_color(c.accent_text).child(place)).into_any_element()
                })
                .collect(),
            Modal::Found(items) => items
                .iter()
                .enumerate()
                .map(|(i, (path, on))| {
                    div()
                        .id(("encontrado", i))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .h(px(26.))
                        .child(check(c, if *on { Tri::On } else { Tri::Off }))
                        .child(ramal::git::status::name_of(path))
                        .child(div().truncate().text_size(px(11.5)).text_color(c.faint).child(path.parent().map(tilde).unwrap_or_default()))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(Modal::Found(items)) = &mut s.core.app.modal {
                                items[i].1 ^= true;
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect(),
            Modal::Clone { url, .. } => match &app.hosted {
                None => vec![div().flex().items_center().gap(px(8.)).text_color(c.dim).child(Spinner::new().small()).child("Cargando tus repositorios de GitHub").into_any_element()],
                Some(Err(e)) => vec![dim(e.detail.clone())],
                Some(Ok(list)) => {
                    let q = url.trim().to_lowercase();
                    let hit = list.iter().filter(|r| q.is_empty() || r.url.to_lowercase() == q || r.name.to_lowercase().contains(&q));
                    hit.take(8)
                        .enumerate()
                        .map(|(i, r)| {
                            let to = r.url.clone();
                            div()
                                .id(("alojado", i))
                                .h(px(26.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .rounded(px(6.))
                                .hover(|s| s.bg(c.hover))
                                .child(r.name.clone())
                                .when(r.private, |d| d.child(div().text_size(px(11.5)).text_color(c.faint).child("privado")))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some((_, input)) = s.form.as_ref().and_then(|f| f.fields.first()).cloned() {
                                        input.update(cx, |i, cx| i.set_value(to.clone(), w, cx));
                                    }
                                    if let Some(m) = &mut s.core.app.modal {
                                        write(m, 0, to.clone());
                                    }
                                    cx.notify();
                                }))
                                .into_any_element()
                        })
                        .collect()
                }
            },
            Modal::Settings { .. } => {
                let cfg = &app.cfg;
                let pick = |id: &'static str, text: &'static str, on: bool, f: fn(&mut Shell)| {
                    btn(c, id, Btn { text: text.into(), icon: None, kind: if on { Kind::On } else { Kind::Ghost }, on: true }).on_click(cx.listener(move |s, _, w, cx| {
                        f(s);
                        s.send(Cmd::SaveConfig, w, cx);
                    }))
                };
                let mut v = vec![
                    dim("Se guardan en la configuración global de Git, para todos tus repositorios.".into()),
                    head("Apariencia"),
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(pick("sistema", "Sistema", cfg.theme == Theme::System, |s| s.core.app.cfg.theme = Theme::System))
                        .child(pick("claro", "Claro", cfg.theme == Theme::Light, |s| s.core.app.cfg.theme = Theme::Light))
                        .child(pick("oscuro", "Oscuro", cfg.theme == Theme::Dark, |s| s.core.app.cfg.theme = Theme::Dark))
                        .into_any_element(),
                    head("Commits"),
                    tick("credenciales", "Avisar si un commit parece incluir credenciales", cfg.check_secrets, |s| {
                        s.core.app.cfg.check_secrets ^= true;
                        s.core.app.cmds.push(Cmd::SaveConfig);
                    }),
                    tick("ia", "Ofrecer que una IA escriba el mensaje", cfg.ai_messages, |s| {
                        s.core.app.cfg.ai_messages ^= true;
                        s.core.app.cmds.push(Cmd::SaveConfig);
                    }),
                ];
                if cfg.ai_messages {
                    v.push(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(pick("claude", "Claude", cfg.ai_writer == Writer::Claude, |s| s.core.app.cfg.ai_writer = Writer::Claude))
                            .child(pick("codex", "Codex", cfg.ai_writer == Writer::Codex, |s| s.core.app.cfg.ai_writer = Writer::Codex))
                            .into_any_element(),
                    );
                    v.push(dim(format!("Solo al pulsar el botón, {}", cfg.ai_writer.terms())));
                }
                v.push(head("Sincronización"));
                v.push(tick("solo", "Buscar cambios al abrir un repositorio y cada 10 minutos", cfg.auto_fetch, |s| {
                    s.core.app.cfg.auto_fetch ^= true;
                    s.core.app.cmds.push(Cmd::SaveConfig);
                }));
                v
            }
            Modal::Account => self.account(c, cx),
            Modal::Shortcuts => {
                const LIST: [(&str, &str); 16] = [
                    ("Buscar repositorio, rama o acción", "⌘K"),
                    ("Cambiar de repositorio", "⌘T"),
                    ("Cambiar de rama", "⇧⌘B"),
                    ("Cambios, Historial, Por traer", "⌘1 ⌘2 ⌘3"),
                    ("Filtrar la lista a la vista", "⌘F"),
                    ("Mostrar u ocultar el panel lateral", "⌘B"),
                    ("Commit", "⌘ Intro"),
                    ("Buscar cambios", "⌘R"),
                    ("Traer", "⇧⌘L"),
                    ("Enviar", "⇧⌘P"),
                    ("Nueva rama", "⇧⌘N"),
                    ("Abrir en el editor", "⇧⌘E"),
                    ("Abrir una carpeta", "⌘O"),
                    ("Archivo anterior o siguiente", "↑ ↓"),
                    ("Incluir o quitar del commit", "Espacio"),
                    ("Elegir varios", "⇧ clic, ⌘ clic"),
                ];
                LIST.iter().map(|(t, k)| div().flex().justify_between().child(*t).child(div().text_color(c.faint).child(*k)).into_any_element()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn account(&self, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let app = &self.core.app;
        let act = |cmd: Cmd| cx.listener(move |s: &mut Self, _: &ClickEvent, w, cx| s.send(cmd.clone(), w, cx));
        let wait = |t: &'static str| div().flex().items_center().gap(px(8.)).text_color(c.dim).child(Spinner::new().small()).child(t).into_any_element();
        let plain = |id: ElementId, text: &'static str, kind, cmd| btn(c, id, Btn { text: text.into(), icon: None, kind, on: true }).on_click(act(cmd));
        if let Some(l) = &app.login {
            let stop = plain("cancelar sesión".into(), "Cancelar inicio de sesión", Kind::Ghost, Cmd::CancelLogin).into_any_element();
            let Some(code) = &l.code else { return vec![wait("Pidiendo un código a GitHub"), stop] };
            let (text, url) = (code.code.clone(), code.url.clone());
            let go = btn(c, "abrir github", Btn { text: "Copiar código y abrir GitHub".into(), icon: None, kind: Kind::Primary, on: true }).on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    cx.open_url(&url);
                },
            ));
            return vec![
                div().text_color(c.dim).child("Escribe este código en la página de GitHub y autoriza el acceso. Tu contraseña solo la ve GitHub.").into_any_element(),
                div().text_center().font_family(MONO).text_size(px(28.)).line_height(px(40.)).text_color(c.accent_text).child(code.code.clone()).into_any_element(),
                go.into_any_element(),
                wait("Esperando tu autorización"),
                stop,
            ];
        }
        let Some(a) = &app.accounts else { return vec![wait("Consultando tu sesión")] };
        if a.no_cli {
            return vec![
                div().text_color(c.dim).child("Ramal usa GitHub CLI para tu cuenta. Instálalo con este comando y vuelve a abrir Ramal:").into_any_element(),
                div().font_family(MONO).text_color(c.accent_text).child("brew install gh").into_any_element(),
            ];
        }
        let list = a.active.iter().map(|l| (l, true)).chain(a.others.iter().map(|l| (l, false)));
        let mut v: Vec<AnyElement> = list
            .enumerate()
            .map(|(i, (login, active))| {
                let body = format!("{login} saldrá de Ramal y también de GitHub CLI en tu terminal. Tus repositorios no se tocan.");
                let out = Modal::confirm("Cerrar sesión", &body, "Cerrar sesión", Cmd::Logout(login.clone()));
                div()
                    .h(px(40.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(8.))
                    .bg(if active { c.select } else { c.raised })
                    .child(avatar(c, login, 24.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(login.clone()))
                    .child(div().flex_1().text_size(px(11.5)).text_color(c.accent_text).child(if active { "en uso" } else { "" }))
                    .when(!active, |d| d.child(plain(("usar", i).into(), "Usar esta", Kind::Normal, Cmd::SwitchAccount(login.clone()))))
                    .child(plain(("salir", i).into(), "Cerrar sesión", Kind::Ghost, Cmd::Show(Box::new(out))))
                    .into_any_element()
            })
            .collect();
        let none = a.active.is_none();
        if none {
            v.push(div().text_color(c.dim).child("Con tu cuenta puedes clonar tus repositorios privados y publicar los nuevos.").into_any_element());
        }
        let (text, kind) = if none { ("Iniciar sesión con GitHub", Kind::Primary) } else { ("Agregar otra cuenta", Kind::Normal) };
        v.push(div().flex().child(plain("entrar".into(), text, kind, Cmd::Login)).into_any_element());
        v
    }
}
