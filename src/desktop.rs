//! Lo que Ramal le pide al escritorio como app residente: ocultarse sin
//! cerrarse, avisar en el Dock y atender al comando `ramal app`.

pub const BUNDLE: &str = "io.github.rancherito.ramal";

/// Estado de la app instalada, visto desde otro proceso.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub pid: i32,
    pub hidden: bool,
}

/// En los demás sistemas la ventana se minimiza en vez de ocultarse.
pub const CAN_HIDE: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(not(target_os = "macos"))]
pub use other::*;

#[cfg(not(target_os = "macos"))]
mod other {
    use super::Running;

    pub fn hide() {}
    pub fn menu(_: bool) {}
    pub fn badge(_: usize) {}
    pub fn tall_title(_: bool) {}
    pub fn reduce_motion() -> bool {
        false
    }
    pub fn running() -> Option<Running> {
        None
    }
    pub fn hide_running() -> bool {
        false
    }
    pub fn quit_running() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{BUNDLE, Running};
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    fn app() -> Retained<AnyObject> {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    /// Como ⌘H: el sistema la vuelve a mostrar con un clic en el Dock.
    pub fn hide() {
        let none: Option<&AnyObject> = None;
        unsafe { msg_send![&*app(), hide: none] }
    }

    /// Menú de la app en español. Si es residente, ⌘Q queda libre para ocultar y
    /// salir pasa a ser ⌥⌘Q; apagar el equipo sigue cerrándola sin preguntar.
    pub fn menu(resident: bool) {
        const OPTION: usize = 1 << 19;
        const COMMAND: usize = 1 << 20;
        unsafe {
            let main: Option<Retained<AnyObject>> = msg_send![&*app(), mainMenu];
            let first: Option<Retained<AnyObject>> = main.and_then(|m| msg_send![&*m, itemAtIndex: 0isize]);
            let sub: Option<Retained<AnyObject>> = first.and_then(|i| msg_send![&*i, submenu]);
            let Some(menu) = sub else { return };
            let count: isize = msg_send![&*menu, numberOfItems];
            for i in 0..count {
                let item: Option<Retained<AnyObject>> = msg_send![&*menu, itemAtIndex: i];
                let Some(item) = item else { continue };
                let action: Option<objc2::runtime::Sel> = msg_send![&*item, action];
                let title = match action.map(|a| a.name().to_string_lossy().into_owned()).as_deref() {
                    Some("terminate:") => {
                        let mask = if resident { OPTION | COMMAND } else { COMMAND };
                        let _: () = msg_send![&*item, setKeyEquivalentModifierMask: mask];
                        "Salir por completo"
                    }
                    Some("hide:") => "Ocultar Ramal",
                    Some("hideOtherApplications:") => "Ocultar las demás",
                    Some("unhideAllApplications:") => "Mostrar todas",
                    Some("orderFrontStandardAboutPanel:") => "Acerca de Ramal",
                    _ => continue,
                };
                let _: () = msg_send![&*item, setTitle: &*NSString::from_str(title)];
            }
        }
    }

    /// Número sobre el ícono del Dock; 0 lo quita.
    pub fn badge(n: usize) {
        unsafe {
            let tile: Option<Retained<AnyObject>> = msg_send![&*app(), dockTile];
            let text = (n > 0).then(|| NSString::from_str(&n.to_string()));
            if let Some(t) = tile {
                let _: () = msg_send![&*t, setBadgeLabel: text.as_deref()];
            }
        }
    }

    /// Barra de título tan alta como la de Ramal, con los botones de la ventana
    /// centrados en ella. macOS solo lo hace si la ventana tiene una barra de
    /// herramientas: se le pone una vacía. A pantalla completa taparía la nuestra.
    pub fn tall_title(on: bool) {
        const UNIFIED: isize = 3;
        const NO_LINE: isize = 1;
        const FULL_CONTENT: usize = 1 << 15;
        unsafe {
            let list: Retained<AnyObject> = msg_send![&*app(), windows];
            let count: usize = msg_send![&*list, count];
            for i in 0..count {
                let w: Retained<AnyObject> = msg_send![&*list, objectAtIndex: i];
                // macOS crea ventanas propias, como la de los menús.
                let mask: usize = msg_send![&*w, styleMask];
                if mask & FULL_CONTENT == 0 {
                    continue;
                }
                let bar: Option<Retained<AnyObject>> = on.then(|| msg_send![class!(NSToolbar), new]);
                let _: () = msg_send![&*w, setToolbar: bar.as_deref()];
                let _: () = msg_send![&*w, setToolbarStyle: UNIFIED];
                let _: () = msg_send![&*w, setTitlebarSeparatorStyle: NO_LINE];
            }
        }
    }

    /// El usuario pidió menos animaciones en Accesibilidad.
    pub fn reduce_motion() -> bool {
        unsafe {
            let ws: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            msg_send![&*ws, accessibilityDisplayShouldReduceMotion]
        }
    }

    fn other() -> Option<Retained<AnyObject>> {
        unsafe {
            let id = NSString::from_str(BUNDLE);
            let list: Retained<AnyObject> =
                msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*id];
            msg_send![&*list, firstObject]
        }
    }

    pub fn running() -> Option<Running> {
        let a = other()?;
        unsafe { Some(Running { pid: msg_send![&*a, processIdentifier], hidden: msg_send![&*a, isHidden] }) }
    }

    pub fn hide_running() -> bool {
        other().is_some_and(|a| unsafe { msg_send![&*a, hide] })
    }

    /// Pide salir, igual que «Salir» en el Dock.
    pub fn quit_running() -> bool {
        other().is_some_and(|a| unsafe { msg_send![&*a, terminate] })
    }
}
