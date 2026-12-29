//! Motor Git. Todo pasa por el `git` del sistema: así se respetan hooks,
//! credenciales, firma de commits, LFS y la configuración del usuario.

pub mod cmd;
pub mod diff;
pub mod history;
pub mod ops;
pub mod patch;
pub mod refs;
pub mod status;

pub use cmd::{GitError, Result};
