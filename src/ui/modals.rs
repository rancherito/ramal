//! Diálogos.

use super::theme::{SEMIBOLD, fmt, pal};
use super::widgets::{self, Btn, Kind};
use super::icons::Icon;
use super::{App, Cmd, palette, platform, repolist};
use crate::ai::Writer;
use crate::config::{Config, Theme};
use crate::git::refs::Stash;
use crate::git::{GitError, ops, refs};
use crate::git::status::FileChange;
use crate::github::{Accounts, HostedRepo};
use crate::secrets::Finding;
use egui::{Id, Key, Margin, Sense, Ui, vec2};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum Modal {
    Confirm { title: String, body: String, action: String, cmd: Box<Cmd> },
    NewBranch { name: String, from: Option<String> },
    RenameBranch { old: String, new: String },
    Tag { name: String, sha: String },
    /// Sin archivos, guarda todo.
    Stash { name: String, files: Vec<FileChange> },
    AddRemote(String),
    Clone { url: String, dir: String, filter: String },
    Init { name: String, dir: String },
    /// La carpeta de un repositorio de la lista ya no existe. `url`: de dónde
    /// descargarlo; `None` mientras se busca en la cuenta. `inside`: el repositorio
    /// del que es submódulo.
    Lost { path: PathBuf, url: Option<String>, found: Vec<String>, inside: Option<PathBuf> },
    SwitchBlocked { name: String, remote: bool },
    NotARepo(PathBuf),
    ErrorDetail(GitError),
    Shortcuts,
    Settings { name: String, email: String, editors: Vec<&'static str> },
    Alias { path: PathBuf, alias: String },
    /// Repositorios encontrados en una carpeta, y si se agregan.
    Found(Vec<(PathBuf, bool)>),
    Account,
    /// `writing`: iban a Claude, no a un commit.
    Secrets { found: Vec<Finding>, writing: bool },
    Publish { name: String, owner: String, owners: Vec<String>, private: bool },
}

impl Modal {
    pub fn confirm(title: &str, body: &str, action: &str, cmd: Cmd) -> Self {
        Self::Confirm { title: title.into(), body: body.into(), action: action.into(), cmd: Box::new(cmd) }
    }
    pub fn drop_stash(s: &Stash) -> Self {
        let body = format!("Se perderán los cambios guardados en «{}».", s.name());
        Self::confirm("Eliminar borrador", &body, "Eliminar borrador", Cmd::StashDrop(s.sha.clone()))
    }
    pub fn clone_new(cfg: &Config) -> Self {
        Self::Clone { url: String::new(), dir: cfg.clone_dir().display().to_string(), filter: String::new() }
    }
    pub fn init_new(cfg: &Config) -> Self {
        Self::Init { name: String::new(), dir: cfg.clone_dir().display().to_string() }
    }
    /// Con sesión iniciada se crea en GitHub; sin ella se pide una dirección.
    pub fn publish(root: &std::path::Path, accounts: Option<&Accounts>) -> Self {
        let Some((me, a)) = accounts.and_then(|a| Some((a.active.clone()?, a))) else {
            return Self::AddRemote(String::new());
        };
        let name: String = crate::git::status::name_of(root)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' })
            .collect();
        let owners = std::iter::once(me.clone()).chain(a.orgs.iter().cloned()).collect();
        Self::Publish { name, owner: me, owners, private: true }
    }
    pub fn settings(app: &App) -> Self {
        Self::Settings { name: app.identity.0.clone(), email: app.identity.1.clone(), editors: platform::editors() }
    }
}

enum Flow {
    Keep,
    Close,
    Run(Cmd),
}

fn title(ui: &mut Ui, text: &str) {
    let p = pal(ui);
    ui.label(egui::text::LayoutJob::single_section(text.to_owned(), fmt(16.0, SEMIBOLD, p.text)));
    ui.add_space(4.0);
}

fn dim(ui: &mut Ui, text: &str) {
    let c = pal(ui).dim;
    ui.add(egui::Label::new(egui::RichText::new(text).color(c)).wrap());
}

fn field(ui: &mut Ui, label: &str, id: &str, value: &mut String, hint: &str) -> egui::Response {
    ui.add_space(4.0);
    let l = ui.label(egui::RichText::new(label).size(12.0).color(pal(ui).dim));
    ui.add(
        egui::TextEdit::singleline(value)
            .id(Id::unique(id))
            .hint_text(hint.to_owned())
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(9, 7)),
    )
    .labelled_by(l.id)
}

/// Enfoca un campo solo al abrir el diálogo.
fn focus_once(ui: &Ui, r: &egui::Response) {
    let key = Id::unique("modal enfocado");
    let done = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if !done {
        r.request_focus();
        ui.data_mut(|d| d.insert_temp(key, true));
    }
}

/// Botones del pie. Enter confirma si `ok`, salvo en lo que no tiene vuelta fácil.
fn buttons(ui: &mut Ui, action: &str, kind: Kind, ok: bool) -> Option<bool> {
    ui.add_space(12.0);
    let mut out = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        if Btn::new(action).kind(kind).height(30.0).enabled(ok).show(ui).clicked() {
            out = Some(true);
        }
        if Btn::new("Cancelar").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
            out = Some(false);
        }
    });
    if ok && kind != Kind::Danger && ui.input(|i| i.key_pressed(Key::Enter)) {
        out = Some(true);
    }
    out
}

fn decide(b: Option<bool>, cmd: impl FnOnce() -> Cmd) -> Flow {
    match b {
        Some(true) => Flow::Run(cmd()),
        Some(false) => Flow::Close,
        None => Flow::Keep,
    }
}

/// Los espacios no valen en una rama; se convierten al escribir.
fn branch_field(ui: &mut Ui, label: &str, name: &mut String) -> bool {
    let r = field(ui, label, "nombre de rama", name, "mi-rama");
    focus_once(ui, &r);
    if r.changed() {
        *name = name.replace(' ', "-");
    }
    ops::valid_branch_name(name)
}

fn dir_field(ui: &mut Ui, dir: &mut String) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Carpeta").size(12.0).color(pal(ui).dim));
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if Btn::new("Elegir…").show(ui).clicked()
                && let Some(p) = rfd::FileDialog::new().set_directory(&*dir).pick_folder()
            {
                *dir = p.display().to_string();
            }
            ui.add(egui::TextEdit::singleline(dir).id(Id::unique("carpeta")).desired_width(f32::INFINITY).margin(Margin::symmetric(9, 7)));
        });
    });
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut m) = app.modal.take() else {
        ctx.data_mut(|d| d.remove::<bool>(Id::unique("modal enfocado")));
        return;
    };
    let width = match m {
        Modal::Clone { .. } | Modal::ErrorDetail(_) | Modal::Found(_) | Modal::Secrets { .. } => 560.0,
        Modal::Settings { .. } => 460.0,
        Modal::Lost { .. } => 520.0,
        _ => 420.0,
    };
    let r = egui::Modal::new(Id::unique("diálogo")).frame(palette::frame(ctx, 20)).show(ctx, |ui| {
        ui.set_width(f32::min(width, ui.ctx().content_rect().width() - 60.0));
        content(app, &mut m, ui)
    });
    match r.inner {
        Flow::Run(c) => {
            app.cmds.push(c);
            ctx.data_mut(|d| d.remove::<bool>(Id::unique("modal enfocado")));
        }
        Flow::Close => {}
        // Si algo ya abrió otro diálogo, ese manda.
        Flow::Keep if !r.should_close() && app.modal.is_none() => app.modal = Some(m),
        Flow::Keep => {}
    }
}

fn content(app: &mut App, m: &mut Modal, ui: &mut Ui) -> Flow {
    match m {
        Modal::Confirm { title: t, body, action, cmd } => {
            title(ui, t);
            dim(ui, body);
            let kind = if matches!(**cmd, Cmd::CopyText(_)) { Kind::Primary } else { Kind::Danger };
            decide(buttons(ui, action, kind, true), || (**cmd).clone())
        }
        Modal::NewBranch { name, from } => {
            title(ui, "Nueva rama");
            let current = app.session.as_ref().map(|s| s.branch_label()).unwrap_or_default();
            let base = from.as_deref().map_or(current.as_str(), |f| if f.len() >= 40 { &f[..8] } else { f });
            dim(ui, &format!("Parte de {base}. Tus cambios sin commit vienen contigo."));
            let valid = branch_field(ui, "Nombre", name);
            let taken = app.session.as_ref().is_some_and(|s| s.refs.local().any(|b| b.name == *name));
            if taken {
                ui.colored_label(pal(ui).del, "Ya existe una rama con ese nombre");
            }
            decide(buttons(ui, "Crear rama", Kind::Primary, valid && !taken), || Cmd::CreateBranch {
                name: name.clone(),
                from: from.clone(),
            })
        }
        Modal::RenameBranch { old, new } => {
            title(ui, "Renombrar rama");
            let valid = branch_field(ui, "Nombre nuevo", new);
            decide(buttons(ui, "Renombrar", Kind::Primary, valid && new != old), || Cmd::RenameBranch {
                old: old.clone(),
                new: new.clone(),
            })
        }
        Modal::Tag { name, sha } => {
            title(ui, "Crear etiqueta");
            dim(ui, &format!("Sobre el commit {}.", &sha[..sha.len().min(8)]));
            let valid = branch_field(ui, "Nombre", name);
            decide(buttons(ui, "Crear etiqueta", Kind::Primary, valid), || Cmd::Tag { name: name.clone(), sha: sha.clone() })
        }
        Modal::Stash { name, files } => {
            title(ui, "Guardar en borrador");
            let what = match files.len() {
                0 => "Todos tus cambios".to_owned(),
                1 => format!("{} se guarda aparte", files[0].path),
                n => format!("{n} archivos se guardan aparte"),
            };
            let tail = if files.is_empty() { " se guardan aparte y la carpeta queda limpia." } else { "; el resto sigue en tu carpeta." };
            dim(ui, &format!("{what}{tail} Los recuperas desde Ramas, en Borradores."));
            let r = field(ui, "Nombre (opcional)", "stash", name, "");
            focus_once(ui, &r);
            decide(buttons(ui, "Guardar", Kind::Primary, true), || Cmd::StashPush(name.trim().to_owned(), files.clone()))
        }
        Modal::AddRemote(url) => {
            title(ui, "Conectar con un remoto");
            dim(ui, "Crea un repositorio vacío en GitHub, GitLab u otro servidor, y pega aquí su dirección.");
            let r = field(ui, "Dirección", "remoto", url, "git@github.com:cuenta/repositorio.git");
            focus_once(ui, &r);
            decide(buttons(ui, "Conectar", Kind::Primary, !url.trim().is_empty()), || {
                Cmd::AddRemote(refs::expand_clone_url(url))
            })
        }
        Modal::Clone { url, dir, filter } => clone(app, url, dir, filter, ui),
        Modal::Init { name, dir } => {
            title(ui, "Crear repositorio");
            let r = field(ui, "Nombre", "repo nuevo", name, "mi-proyecto");
            focus_once(ui, &r);
            dir_field(ui, dir);
            let dest = PathBuf::from(&*dir).join(name.trim());
            let ok = !name.trim().is_empty() && !dest.join(".git").exists();
            decide(buttons(ui, "Crear repositorio", Kind::Primary, ok), || Cmd::Init(dest))
        }
        Modal::Lost { path, url, found, inside } => lost(app, path, url, found, inside.as_deref(), ui),
        Modal::SwitchBlocked { name, remote } => {
            title(ui, "Tienes cambios que chocan");
            dim(ui, &format!("Archivos que editaste son distintos en {name}. Puedo guardarlos en un borrador y cambiar de rama; luego los recuperas desde el panel lateral."));
            decide(buttons(ui, "Guardar y cambiar", Kind::Primary, true), || Cmd::SwitchStashing {
                name: name.clone(),
                remote: *remote,
            })
        }
        Modal::NotARepo(path) => {
            title(ui, "Aquí no hay un repositorio");
            dim(ui, &format!("{} no usa Git todavía. Puedes empezar a usarlo ahora: tus archivos no se modifican.", palette::tilde(path)));
            decide(buttons(ui, "Crear repositorio aquí", Kind::Primary, true), || Cmd::Init(path.clone()))
        }
        Modal::ErrorDetail(e) => {
            title(ui, "Detalle");
            if let Some(f) = e.friendly() {
                dim(ui, f);
                ui.add_space(6.0);
            }
            egui::ScrollArea::both().max_height(320.0).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&e.detail).monospace()).selectable(true).extend());
            });
            ui.add_space(12.0);
            let mut flow = Flow::Keep;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if Btn::new("Cerrar").height(30.0).show(ui).clicked() {
                    flow = Flow::Close;
                }
                if Btn::new("Copiar").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
                    ui.ctx().copy_text(e.detail.clone());
                }
            });
            flow
        }
        Modal::Settings { name, email, editors } => settings(app, name, email, editors, ui),
        Modal::Alias { path, alias } => {
            title(ui, "Nombre en la lista");
            dim(ui, "Solo cambia cómo lo ves en Ramal. Déjalo vacío para usar el nombre de la carpeta.");
            let r = field(ui, "Nombre", "alias", alias, &crate::git::status::name_of(path));
            focus_once(ui, &r);
            decide(buttons(ui, "Guardar", Kind::Primary, true), || Cmd::SetAlias(path.clone(), alias.clone()))
        }
        Modal::Found(items) => found(items, ui),
        Modal::Account => account(app, ui),
        Modal::Shortcuts => shortcuts(ui),
        Modal::Secrets { found, writing } => secrets(found, *writing, ui),
        Modal::Publish { name, owner, owners, private } => {
            title(ui, "Publicar en GitHub");
            dim(ui, "Se creará el repositorio y se enviará tu rama actual.");
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Cuenta").size(12.0).color(pal(ui).dim));
            egui::ComboBox::from_id_salt("dueño").selected_text(owner.as_str()).width(240.0).show_ui(ui, |ui| {
                for o in owners.iter() {
                    if widgets::item(ui, o, true) {
                        *owner = o.clone();
                    }
                }
            });
            let r = field(ui, "Nombre", "repo publicado", name, "mi-proyecto");
            focus_once(ui, &r);
            if r.changed() {
                *name = name.replace(' ', "-");
            }
            ui.add_space(4.0);
            widgets::check(ui, private, "Privado");
            if !*private {
                ui.colored_label(pal(ui).accent_text, "Cualquiera en internet podrá ver el código y su historial.");
            }
            if Btn::new("Usar otra dirección").kind(Kind::Ghost).height(26.0).show(ui).clicked() {
                return Flow::Run(Cmd::Show(Box::new(Modal::AddRemote(String::new()))));
            }
            let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
            decide(buttons(ui, "Publicar", Kind::Primary, ok), || Cmd::Publish {
                owner: owner.clone(),
                name: name.clone(),
                private: *private,
            })
        }
    }
}

/// Dice dónde está cada una, nunca su valor.
fn secrets(found: &[Finding], writing: bool, ui: &mut Ui) -> Flow {
    let p = pal(ui);
    let mut paths: Vec<String> = found.iter().map(|f| f.path.clone()).collect();
    paths.dedup();
    if writing {
        title(ui, "Estos cambios parecen incluir credenciales");
        dim(ui, "No se envió nada. Quita esos archivos del commit o escribe tú el mensaje.");
    } else {
        title(ui, "Este commit parece incluir credenciales");
        dim(ui, "Una vez enviadas quedan en el historial, aunque luego borres el archivo. Revisa antes de seguir.");
    }
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().max_height(234.0).auto_shrink([false, true]).show_rows(ui, 26.0, found.len(), |ui, range| {
        for f in &found[range] {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let place = if f.line > 0 { format!("línea {}, {}", f.line, f.what) } else { f.what.to_owned() };
            widgets::label(&resp, egui::Role::ListItem, &format!("{}, {place}", f.path));
            let y = r.center().y;
            let name = f.path.rsplit('/').next().unwrap_or(&f.path);
            let x = widgets::text_at(ui, r.left() + 4.0, y, name, 13.0, 460.0, p.text, r.width() * 0.55);
            widgets::text_at(ui, x + 10.0, y, &place, 12.5, 400.0, p.accent_text, r.right() - x - 14.0);
            resp.on_hover_text(&f.path);
        }
    });
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.add_space(12.0);
    let mut flow = Flow::Keep;
    let text = if paths.len() == 1 { "Quitar ese archivo".to_owned() } else { format!("Quitar esos {} archivos", paths.len()) };
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        let quit = Btn::new(&text).kind(Kind::Primary).height(30.0).show(ui);
        if quit.on_hover_text("Los desmarca de este commit; siguen en tu carpeta").clicked() {
            flow = Flow::Run(Cmd::Exclude(paths));
        }
        if !writing && Btn::new("Incluir de todos modos").kind(Kind::Danger).height(30.0).show(ui).clicked() {
            flow = Flow::Run(Cmd::CommitAnyway);
        }
        if Btn::new("Cancelar").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
            flow = Flow::Close;
        }
    });
    flow
}

fn found(items: &mut [(PathBuf, bool)], ui: &mut Ui) -> Flow {
    let p = pal(ui);
    let n = items.iter().filter(|i| i.1).count();
    title(ui, &format!("{} repositorios nuevos", items.len()));
    let mut all = n == items.len();
    if widgets::check(ui, &mut all, "Todos").changed() {
        items.iter_mut().for_each(|i| i.1 = all);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show_rows(ui, 26.0, items.len(), |ui, range| {
        for (path, on) in &mut items[range] {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            let name = crate::git::status::name_of(path);
            let state = *on;
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, state, &name));
            if resp.hovered() {
                ui.painter().rect_filled(rect, 6.0, p.hover);
            }
            let y = rect.center().y;
            let tri = if *on { widgets::Tri::On } else { widgets::Tri::Off };
            widgets::paint_check(ui, egui::pos2(rect.left() + 8.0, y), 15.0, tri, resp.hovered());
            let x = widgets::text_at(ui, rect.left() + 26.0, y, &name, 13.0, 460.0, p.text, 260.0);
            let dir = path.parent().map(palette::tilde).unwrap_or_default();
            widgets::text_at(ui, x + 8.0, y, &dir, 11.5, 400.0, p.faint, rect.right() - x - 16.0);
            if resp.clicked() {
                *on = !*on;
            }
        }
    });
    ui.spacing_mut().item_spacing.y = 6.0;
    let text = if n == 1 { "Agregar 1".to_owned() } else { format!("Agregar {n}") };
    decide(buttons(ui, &text, Kind::Primary, n > 0), || {
        Cmd::AddRepos(items.iter().filter(|i| i.1).map(|i| i.0.clone()).collect())
    })
}

fn account(app: &mut App, ui: &mut Ui) -> Flow {
    let p = pal(ui);
    title(ui, "Cuenta de GitHub");
    let mut flow = Flow::Keep;
    if let Some(l) = &app.login {
        match &l.code {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    dim(ui, "Pidiendo un código a GitHub");
                });
            }
            Some(c) => {
                dim(ui, "Escribe este código en la página de GitHub y autoriza el acceso. Tu contraseña solo la ve GitHub.");
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(&c.code).monospace().size(30.0).color(p.accent_text));
                });
                ui.add_space(8.0);
                let b = Btn::new("Copiar código y abrir GitHub").kind(Kind::Primary).height(32.0);
                if b.width(ui.available_width()).show(ui).clicked() {
                    ui.ctx().copy_text(c.code.clone());
                    app.cmds.push(Cmd::OpenUrl(c.url.clone()));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    dim(ui, "Esperando tu autorización");
                });
            }
        }
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if Btn::new("Cancelar").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
                app.cmds.push(Cmd::CancelLogin);
            }
        });
        return flow;
    }
    match &app.accounts {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                dim(ui, "Consultando tu sesión");
            });
        }
        Some(a) if a.no_cli => {
            dim(ui, "Ramal usa GitHub CLI para tu cuenta. Instálalo con este comando y vuelve a abrir Ramal:");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("brew install gh").monospace().color(p.accent_text));
                if widgets::icon_btn(ui, Icon::Copy, "Copiar comando", false).clicked() {
                    app.cmds.push(Cmd::CopyText("brew install gh".into()));
                }
            });
        }
        Some(a) => {
            let list = a.active.iter().map(|l| (l, true)).chain(a.others.iter().map(|l| (l, false)));
            for (login, active) in list {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                ui.painter().rect_filled(r, 8.0, if active { p.select } else { p.raised });
                let y = r.center().y;
                repolist::avatar(ui, egui::pos2(r.left() + 22.0, y), 12.0, login);
                let x = widgets::text_at(ui, r.left() + 42.0, y, login, 13.5, SEMIBOLD, p.text, r.width() - 220.0);
                if active {
                    widgets::text_at(ui, x + 8.0, y, "en uso", 11.5, 400.0, p.accent_text, 60.0);
                }
                let at = egui::Rect::from_min_max(r.min, r.max - vec2(8.0, 0.0));
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(layout), |ui| {
                    if Btn::new("Cerrar sesión").kind(Kind::Ghost).height(26.0).show(ui).clicked() {
                        let body = format!("{login} saldrá de Ramal y también de GitHub CLI en tu terminal. Tus repositorios no se tocan.");
                        let m = Modal::confirm("Cerrar sesión", &body, "Cerrar sesión", Cmd::Logout(login.clone()));
                        flow = Flow::Run(Cmd::Show(Box::new(m)));
                    }
                    if !active && Btn::new("Usar esta").height(26.0).show(ui).clicked() {
                        app.cmds.push(Cmd::SwitchAccount(login.clone()));
                    }
                });
            }
            let none = a.active.is_none();
            if none {
                dim(ui, "Con tu cuenta puedes clonar tus repositorios privados y publicar los nuevos.");
            }
            ui.add_space(6.0);
            let b = if none {
                Btn::new("Iniciar sesión con GitHub").kind(Kind::Primary)
            } else {
                Btn::new("Agregar otra cuenta").icon(Icon::Plus)
            };
            if b.height(32.0).show(ui).clicked() {
                app.cmds.push(Cmd::Login);
            }
        }
    }
    ui.add_space(12.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        if Btn::new("Listo").height(30.0).show(ui).clicked() {
            flow = Flow::Close;
        }
    });
    flow
}

fn clone(app: &mut App, url: &mut String, dir: &mut String, filter: &mut String, ui: &mut Ui) -> Flow {
    let p = pal(ui);
    title(ui, "Clonar repositorio");
    let r = field(ui, "Dirección o dueño/repositorio", "url", url, "cuenta/repositorio");
    focus_once(ui, &r);
    ui.add_space(8.0);
    match &app.hosted {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                dim(ui, "Cargando tus repositorios de GitHub");
            });
        }
        Some(Err(e)) => {
            if app.accounts.as_ref().is_some_and(|a| a.active.is_some()) {
                dim(ui, &e.detail);
            } else {
                dim(ui, "Con tu cuenta verás aquí tus repositorios, también los privados.");
                if Btn::new("Iniciar sesión").icon(Icon::User).show(ui).clicked() {
                    return Flow::Run(Cmd::Show(Box::new(Modal::Account)));
                }
            }
        }
        Some(Ok(list)) => {
            widgets::search(ui, Id::unique("filtrar github"), filter, "Filtrar tus repositorios de GitHub");
            let q = filter.trim().to_lowercase();
            let found: Vec<_> = list.iter().filter(|r| r.name.to_lowercase().contains(&q)).collect();
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().max_height(208.0).auto_shrink([false, true]).show_rows(ui, 26.0, found.len(), |ui, range| {
                for r in &found[range] {
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                    widgets::label(&resp, egui::Role::ListItem, &r.name);
                    let on = *url == r.url;
                    if on || resp.hovered() {
                        ui.painter().rect_filled(rect, 6.0, if on { p.select } else { p.hover });
                    }
                    let y = rect.center().y;
                    let x = widgets::text_at(ui, rect.left() + 10.0, y, &r.name, 13.0, 440.0, p.text, rect.width() - 80.0);
                    if r.private {
                        widgets::text_at(ui, x + 8.0, y, "privado", 11.5, 400.0, p.faint, 60.0);
                    }
                    if resp.clicked() {
                        *url = r.url.clone();
                    }
                }
            });
            ui.spacing_mut().item_spacing.y = 6.0;
        }
    }
    dir_field(ui, dir);
    let full = refs::expand_clone_url(url);
    let name = refs::clone_dir_name(&full);
    let dest = PathBuf::from(&*dir).join(&name);
    let exists = !name.is_empty() && dest.exists();
    if exists {
        ui.colored_label(p.del, format!("Ya existe {}", palette::tilde(&dest)));
    } else if !name.is_empty() {
        dim(ui, &format!("Se clonará en {}", palette::tilde(&dest)));
    }
    let ok = !name.is_empty() && !exists && app.busy.is_none();
    decide(buttons(ui, "Clonar", Kind::Primary, ok), || Cmd::Clone { url: full, dest })
}

/// La dirección como se lee: sin `https://` ni `.git`.
fn short_url(url: &str) -> String {
    refs::web_url(url).map_or_else(|| url.to_owned(), |w| w.trim_start_matches("https://").to_owned())
}

fn lost(
    app: &App,
    path: &Path,
    url: &mut Option<String>,
    found: &mut Vec<String>,
    inside: Option<&Path>,
    ui: &mut Ui,
) -> Flow {
    let p = pal(ui);
    title(ui, &format!("{} no está en tu equipo", app.cfg.label(path)));
    dim(ui, &format!("Su carpeta era {}. Se movió, se borró o está en un disco sin conectar.", palette::tilde(path)));
    ui.add_space(6.0);
    if let Some(top) = inside {
        let top = app.cfg.label(top);
        dim(ui, &format!("Es un submódulo de {top}. Puedes descargarlo otra vez, en el commit que {top} tiene anotado."));
    } else if url.is_none() {
        // Ramal no llegó a ver su remoto: en la cuenta suele llamarse como la carpeta.
        match &app.hosted {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    dim(ui, "Buscándolo en tu cuenta de GitHub");
                });
            }
            Some(list) => {
                let name = crate::git::status::name_of(path);
                let same = |r: &&HostedRepo| r.name.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(&name));
                *found = list.iter().flatten().filter(same).map(|r| r.url.clone()).collect();
                *url = Some(found.first().cloned().unwrap_or_default());
            }
        }
    }
    if let Some(url) = url.as_mut().filter(|_| inside.is_none()) {
        match &found[..] {
            [] if app.cfg.repo(path).is_some_and(|r| r.url.as_ref() == Some(url)) => {
                dim(ui, &format!("Puedes descargarlo otra vez de {}, en la misma carpeta.", short_url(url)));
            }
            [] => {
                dim(ui, "No sé de dónde descargarlo. Si lo sabes, escribe su dirección.");
                let r = field(ui, "Dirección o dueño/repositorio", "url perdida", url, "cuenta/repositorio");
                focus_once(ui, &r);
            }
            [one] => dim(ui, &format!("En tu GitHub hay uno con el mismo nombre: {}. Puedes descargarlo en la misma carpeta.", short_url(one))),
            many => {
                dim(ui, "En tu GitHub hay varios con el mismo nombre. Elige cuál descargar:");
                egui::ScrollArea::vertical().max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                    for u in many {
                        if widgets::row_item(ui, &short_url(u), if u == url { "✓" } else { "" }, true, false) {
                            *url = u.clone();
                        }
                    }
                });
            }
        }
    }
    let known = inside.is_some() || url.as_ref().is_some_and(|u| !u.trim().is_empty());
    if known {
        ui.colored_label(p.faint, "Lo que no habías enviado no vuelve con la descarga.");
    }
    ui.add_space(12.0);
    let ready = known && app.busy.is_none();
    let mut flow = Flow::Keep;
    ui.horizontal(|ui| {
        if Btn::new("Buscar la carpeta…").height(30.0).show(ui).on_hover_text("Si la moviste, indica dónde está ahora").clicked() {
            flow = Flow::Run(Cmd::Locate(path.to_owned()));
        }
        if Btn::new("Quitar de la lista").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
            flow = Flow::Run(Cmd::Forget(path.to_owned()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let b = Btn::new("Volver a descargar").kind(Kind::Primary).height(30.0).enabled(ready).show(ui);
            if b.clicked() || ready && ui.input(|i| i.key_pressed(Key::Enter)) {
                let url = refs::expand_clone_url(url.as_deref().unwrap_or_default());
                flow = Flow::Run(Cmd::Restore { url, path: path.to_owned() });
            }
            if Btn::new("Cancelar").kind(Kind::Ghost).height(30.0).show(ui).clicked() {
                flow = Flow::Close;
            }
        });
    });
    flow
}

/// Pie de un diálogo que no tiene nada que confirmar.
fn done(ui: &mut Ui) -> Flow {
    ui.add_space(12.0);
    let enter = ui.input(|i| i.key_pressed(Key::Enter)) && ui.ctx().memory(|m| m.focused().is_none());
    let row = egui::Layout::right_to_left(egui::Align::Min);
    let hit = ui.with_layout(row, |ui| Btn::new("Listo").height(30.0).show(ui).clicked()).inner;
    if hit || enter { Flow::Close } else { Flow::Keep }
}

fn shortcuts(ui: &mut Ui) -> Flow {
    const LIST: [(&str, &[(&str, &str)]); 3] = [
        ("Ir a", &[
            ("Buscar repositorio, rama o acción", "⌘K"),
            ("Cambiar de repositorio", "⌘T"),
            ("Cambiar de rama", "⇧⌘B"),
            ("Cambios, Historial, Por traer", "⌘1 ⌘2 ⌘3"),
            ("Filtrar la lista a la vista", "⌘F"),
            ("Mostrar u ocultar el panel lateral", "⌘B"),
        ]),
        ("Hacer", &[
            ("Commit", "⌘ Intro"),
            ("Buscar cambios", "⌘R"),
            ("Traer", "⇧⌘L"),
            ("Enviar", "⇧⌘P"),
            ("Nueva rama", "⇧⌘N"),
            ("Abrir en el editor", "⇧⌘E"),
            ("Abrir una carpeta", "⌘O"),
        ]),
        ("En la lista de cambios", &[
            ("Archivo anterior o siguiente", "↑ ↓"),
            ("Incluir o quitar del commit", "Espacio"),
            ("Elegir varios", "⇧ clic, ⌘ clic"),
        ]),
    ];
    let p = pal(ui);
    title(ui, "Atajos de teclado");
    let room = (ui.ctx().content_rect().height() - 170.0).max(160.0);
    egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (name, keys) in LIST {
            ui.add_space(8.0);
            ui.label(egui::text::LayoutJob::single_section(name.to_owned(), fmt(13.0, SEMIBOLD, p.text)));
            ui.add_space(3.0);
            for (what, key) in keys {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
                widgets::text_at(ui, r.left(), r.center().y, what, 13.0, 400.0, p.dim, r.width() - 110.0);
                let g = widgets::galley(ui, key, 12.5, 500.0, p.text, 110.0);
                ui.painter().galley(egui::pos2(r.right() - 6.0 - g.size().x, r.center().y - g.size().y / 2.0), g, p.text);
            }
        }
    });
    done(ui)
}

fn settings(app: &mut App, name: &mut String, email: &mut String, editors: &[&'static str], ui: &mut Ui) -> Flow {
    title(ui, "Ajustes");
    // El título y los botones quedan fijos: en una ventana baja se desplaza el resto.
    let room = (ui.ctx().content_rect().height() - 170.0).max(160.0);
    egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
        let head = |ui: &mut Ui, t: &str| {
            ui.add_space(8.0);
            let c = pal(ui).text;
            ui.label(egui::text::LayoutJob::single_section(t.to_owned(), fmt(13.0, SEMIBOLD, c)));
        };
        head(ui, "Apariencia");
        let cur = match app.cfg.theme {
            Theme::System => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        };
        if let Some(i) = widgets::segmented(ui, "tema", cur, &[("Sistema", None), ("Claro", None), ("Oscuro", None)]) {
            app.cfg.theme = [Theme::System, Theme::Light, Theme::Dark][i];
            app.cmds.push(Cmd::SaveConfig);
        }
        let mut splash = app.cfg.splash;
        if widgets::check(ui, &mut splash, "Animación al abrir").changed() {
            app.cfg.splash = splash;
            app.cmds.push(Cmd::SaveConfig);
        }
        head(ui, "Al cerrar la ventana");
        if widgets::check(ui, &mut app.cfg.background, "Seguir trabajando en segundo plano").changed() {
            app.cmds.push(Cmd::SaveConfig);
        }
        if app.cfg.background && cfg!(target_os = "macos") {
            dim(ui, "Vuelve con un clic en el Dock. Para salir por completo, ⌥⌘Q.");
        }
        head(ui, "Tus commits");
        dim(ui, "Se guardan en la configuración global de Git, para todos tus repositorios.");
        field(ui, "Nombre", "identidad", name, "Tu nombre");
        field(ui, "Correo", "correo", email, "tu@correo.com");
        ui.add_space(4.0);
        if widgets::check(ui, &mut app.cfg.check_secrets, "Avisar si un commit parece incluir credenciales").changed() {
            app.cmds.push(Cmd::SaveConfig);
        }
        if widgets::check(ui, &mut app.cfg.ai_messages, "Ofrecer que una IA escriba el mensaje").changed() {
            app.cmds.push(Cmd::SaveConfig);
        }
        if app.cfg.ai_messages {
            let both = [Writer::Claude, Writer::Codex];
            let cur = both.iter().position(|w| *w == app.cfg.ai_writer).unwrap_or(0);
            if let Some(i) = widgets::segmented(ui, "redactor", cur, &both.map(|w| (w.name(), None))) {
                app.cfg.ai_writer = both[i];
                app.cmds.push(Cmd::SaveConfig);
            }
            dim(ui, &format!("Solo al pulsar el botón, {}", app.cfg.ai_writer.terms()));
        }
        if !editors.is_empty() {
            head(ui, "Editor");
            let shown = if app.cfg.editor.is_empty() { editors[0] } else { &app.cfg.editor };
            egui::ComboBox::from_id_salt("editor").selected_text(shown.to_owned()).width(240.0).show_ui(ui, |ui| {
                for e in editors {
                    if widgets::item(ui, e, true) {
                        app.cfg.editor = (*e).to_owned();
                        app.cmds.push(Cmd::SaveConfig);
                    }
                }
            });
        }
        head(ui, "Sincronización");
        if widgets::check(ui, &mut app.cfg.auto_fetch, "Buscar cambios al abrir un repositorio y cada 10 minutos").changed() {
            app.cmds.push(Cmd::SaveConfig);
        }
    });
    let changed = (&*name, &*email) != (&app.identity.0, &app.identity.1);
    // Lo demás se guarda al tocarlo: solo la identidad se confirma o se cancela.
    if !changed {
        return done(ui);
    }
    let ok = !name.trim().is_empty() && email.contains('@');
    decide(buttons(ui, "Guardar", Kind::Primary, ok), || Cmd::SetIdentity(name.trim().into(), email.trim().into()))
}
