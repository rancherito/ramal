//! Avisos breves en la esquina.

use super::modals::Modal;
use super::theme::pal;
use super::{App, Cmd, widgets};
use crate::git::GitError;
use egui::{Frame, Id};
use std::time::{Duration, Instant};
pub struct Toast {
    pub(super) text: String,
    pub(super) error: Option<GitError>,
    pub(super) born: Instant,
    /// Lo que se puede hacer al respecto, sin buscarlo en un menú.
    pub(super) action: Option<(&'static str, Cmd)>,
}

impl App {
    pub(super) fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), error: None, born: Instant::now(), action: None });
    }

    pub(super) fn fail(&mut self, e: GitError) {
        if !e.cancelled {
            self.toasts.retain(|t| t.error.is_none());
            self.toasts.push(Toast { text: e.to_string(), error: Some(e), born: Instant::now(), action: None });
        }
    }

    /// Aviso con botón. Dura algo más, para alcanzar a pulsarlo.
    pub(super) fn offer(&mut self, text: &str, label: &'static str, cmd: Cmd) {
        self.toasts.push(Toast { text: text.into(), error: None, born: Instant::now(), action: Some((label, cmd)) });
    }

    pub(super) fn draw_toasts(&mut self, ctx: &egui::Context) {
        if self.splash.is_some() {
            // Esperan a que se vaya la bienvenida, con su tiempo completo.
            self.toasts.iter_mut().for_each(|t| t.born = Instant::now());
            return;
        }
        let life = |t: &Toast| Duration::from_secs(match (&t.error, &t.action) {
            (Some(_), _) => 20,
            (_, Some(_)) => 7,
            _ => 3,
        });
        self.toasts.retain(|t| t.born.elapsed() < life(t));
        if self.toasts.is_empty() {
            return;
        }
        if let Some(next) = self.toasts.iter().map(|t| life(t).saturating_sub(t.born.elapsed())).min() {
            ctx.request_repaint_after(next);
        }
        let mut close = None;
        let mut detail = None;
        let mut run = None;
        egui::Area::new(Id::unique("avisos"))
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                let p = pal(ui);
                for (i, t) in self.toasts.iter().enumerate() {
                    let edge = if t.error.is_some() { p.del } else { p.line };
                    let frame = Frame::popup(ui.style()).fill(p.raised).stroke(egui::Stroke::new(1.0, edge));
                    frame.inner_margin(12.0).show(ui, |ui| {
                        ui.set_max_width(400.0);
                        if let Some((label, cmd)) = &t.action {
                            ui.horizontal(|ui| {
                                ui.label(&t.text);
                                ui.add_space(4.0);
                                if widgets::Btn::new(label).height(24.0).show(ui).clicked() {
                                    run = Some(cmd.clone());
                                    close = Some(i);
                                }
                            });
                            return;
                        }
                        ui.label(&t.text);
                        if let Some(e) = &t.error {
                            ui.horizontal(|ui| {
                                if t.text != e.detail && widgets::Btn::new("Ver detalle").height(24.0).show(ui).clicked() {
                                    detail = Some((i, e.clone()));
                                }
                                if widgets::Btn::new("Cerrar").kind(widgets::Kind::Ghost).height(24.0).show(ui).clicked() {
                                    close = Some(i);
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        if let Some((i, e)) = detail {
            self.modal = Some(Modal::ErrorDetail(e));
            close = Some(i);
        }
        self.cmds.extend(run);
        if let Some(i) = close {
            self.toasts.remove(i);
        }
    }
}
