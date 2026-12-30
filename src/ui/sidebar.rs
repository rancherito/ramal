//! Panel lateral: los cambios o el historial del repositorio abierto. Sin
//! ninguno abierto, la lista para elegir uno.

use super::session::Tab;
use super::{App, Cmd, changes, history, repolist, widgets};
use egui::Ui;

pub fn show(app: &mut App, ui: &mut Ui) {
    // El panel toma el ancho de su contenido: sin esto se encoge en una lista corta.
    ui.expand_to_include_rect(ui.max_rect());
    ui.spacing_mut().item_spacing.y = 0.0;
    let Some(s) = &app.session else { return repolist::show(app, ui) };
    const TABS: [Tab; 3] = [Tab::Changes, Tab::History, Tab::Incoming];
    let items = [("Cambios", Some(s.status.files.len())), ("Historial", None), ("Por traer", Some(s.status.behind as usize))];
    let now = s.tab;
    // «Por traer» aparece solo cuando hay algo que revisar.
    let shown = if s.status.behind > 0 || now == Tab::Incoming { 3 } else { 2 };
    let at = TABS.iter().position(|t| *t == now).unwrap_or(0);
    if let Some(i) = widgets::tabs(ui, "pestañas", at, &items[..shown]) {
        app.cmds.push(Cmd::Tab(TABS[i]));
    }
    match now {
        Tab::Changes => changes::side(app, ui),
        Tab::History | Tab::Incoming => history::side(app, ui),
    }
}
