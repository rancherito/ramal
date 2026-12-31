//! La lógica de Ramal, tal cual, sin su interfaz. `ramal::ui::App` atiende los
//! comandos y los avisos de los hilos; aquí solo se le da cuerda. egui no dibuja:
//! hace de reloj y de buzón, porque la lógica todavía le pide repintar.

use egui::{Context, OutputCommand, RawInput, ViewportId};
use futures::channel::mpsc::UnboundedSender;
use ramal::ui::App;
use std::path::PathBuf;
use std::time::Duration;

pub struct Core {
    pub app: App,
    ctx: Context,
}

/// Lo que la lógica le pide al sistema.
pub enum Ask {
    Copy(String),
    Open(String),
}

impl Core {
    /// `wake`: en cuánto tiempo hay que volver a llamar a `tick`.
    pub fn new(open: Option<PathBuf>, wake: UnboundedSender<Duration>) -> Self {
        let ctx = Context::default();
        ctx.set_request_repaint_callback(move |i| {
            let _ = wake.unbounded_send(i.delay);
        });
        let mut app = App::new(&ctx, open);
        // La barra de título alta la pone gpui.
        app.tall = Some(true);
        Self { app, ctx }
    }

    /// Atiende lo que haya llegado y ejecuta los comandos pendientes.
    pub fn tick(&mut self, focused: bool) -> Vec<Ask> {
        let mut raw = RawInput { focused, ..Default::default() };
        raw.viewports.entry(ViewportId::ROOT).or_default().focused = Some(focused);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.work(&ui.ctx().clone()));
        out.textures_delta.clear();
        let ask = |c| match c {
            OutputCommand::CopyText(t) => Some(Ask::Copy(t)),
            OutputCommand::OpenUrl(u) => Some(Ask::Open(u.url)),
            _ => None,
        };
        out.platform_output.commands.into_iter().filter_map(ask).collect()
    }
}
