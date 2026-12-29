//! Cuándo consultar el remoto sin que lo pidan. Solo la decisión, sin efectos:
//! así se puede probar cada caso.

use std::time::Duration;

/// Con la app a la vista, cada cuánto se consulta el repositorio abierto.
pub const PERIOD: Duration = Duration::from_secs(10 * 60);
/// Al abrir un repositorio, una consulta más reciente que esto vale.
pub const ON_OPEN: Duration = Duration::from_secs(60);
/// Recientes y fijados: se consultan sin prisa, unos pocos por minuto.
pub const OTHERS: Duration = Duration::from_secs(15 * 60);
pub const ROUND: Duration = Duration::from_secs(60);
/// Al volver a la ventana.
pub const ON_FOCUS: Duration = Duration::from_secs(3 * 60);
/// Clic en el repositorio que ya está abierto: se pide a propósito.
pub const ON_CLICK: Duration = Duration::from_secs(10);
/// Quien recorre la lista a clics no quiere consultar cada uno.
pub const SETTLE: Duration = Duration::from_millis(500);
/// Más que esto y se abandona.
pub const PATIENCE: Duration = Duration::from_secs(45);
/// Consultas de fondo a la vez.
pub const SLOTS: usize = 3;
const OFFLINE: Duration = Duration::from_secs(30);

pub struct Facts {
    /// Está activado, hay remoto y nada en curso.
    pub allowed: bool,
    /// Tiempo desde que se abrió el repositorio.
    pub here: Duration,
    /// Tiempo desde la última consulta que salió bien.
    pub age: Option<Duration>,
    pub fresh_for: Duration,
    /// Tiempo desde el último fallo, y cuántos van seguidos.
    pub failed: Option<(Duration, u32)>,
    /// Tiempo desde que un repositorio cualquiera no encontró la red.
    pub offline: Option<Duration>,
}

#[derive(Debug, PartialEq)]
pub enum Next {
    Fetch,
    /// Volver a preguntar después.
    Wait(Duration),
    /// Lo que hay es reciente; basta con la consulta periódica.
    Fresh(Duration),
    No,
}

/// Dos minutos, cuatro, ocho… hasta media hora.
pub fn retry_after(count: u32) -> Duration {
    Duration::from_secs((120u64 << count.saturating_sub(1).min(4)).min(30 * 60))
}

pub fn decide(f: &Facts) -> Next {
    if !f.allowed {
        return Next::No;
    }
    if let Some(left) = SETTLE.checked_sub(f.here).filter(|d| !d.is_zero()) {
        return Next::Wait(left);
    }
    if let Some(age) = f.age.filter(|a| *a < f.fresh_for) {
        return Next::Fresh(PERIOD.saturating_sub(age));
    }
    let failed = f.failed.and_then(|(t, n)| retry_after(n).checked_sub(t));
    let offline = f.offline.and_then(|t| OFFLINE.checked_sub(t));
    match failed.max(offline).filter(|d| !d.is_zero()) {
        Some(left) => Next::Wait(left),
        None => Next::Fetch,
    }
}

/// El fallo es de la conexión, no de este repositorio.
pub fn is_network(detail: &str) -> bool {
    let d = detail.to_lowercase();
    let signs = [
        "could not resolve host", "could not resolve proxy", "timed out", "network is unreachable", "no route to host",
        "could not connect", "network is down",
        // Así lo dice `gh`.
        "dial tcp", "error connecting to",
    ];
    signs.iter().any(|p| d.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn base() -> Facts {
        Facts { allowed: true, here: S(5), age: Some(S(300)), fresh_for: ON_OPEN, failed: None, offline: None }
    }

    #[test]
    fn opening_a_repository() {
        assert_eq!(decide(&base()), Next::Fetch);
        assert_eq!(decide(&Facts { age: None, ..base() }), Next::Fetch, "nunca consultado");
        assert_eq!(decide(&Facts { age: Some(S(20)), ..base() }), Next::Fresh(S(580)));
        assert_eq!(decide(&Facts { allowed: false, ..base() }), Next::No);
    }

    #[test]
    fn passing_by_does_not_fetch() {
        let quick = Facts { here: Duration::from_millis(100), ..base() };
        assert_eq!(decide(&quick), Next::Wait(Duration::from_millis(400)));
    }

    #[test]
    fn periodic_and_insisted() {
        let f = |age, fresh_for| decide(&Facts { age: Some(S(age)), fresh_for, ..base() });
        assert_eq!((f(599, PERIOD), f(600, PERIOD)), (Next::Fresh(S(1)), Next::Fetch));
        assert_eq!((f(9, ON_CLICK), f(11, ON_CLICK)), (Next::Fresh(S(591)), Next::Fetch));
    }

    #[test]
    fn failures_back_off() {
        let f = |t, n| decide(&Facts { failed: Some((S(t), n)), ..base() });
        assert_eq!((f(30, 1), f(120, 1)), (Next::Wait(S(90)), Next::Fetch));
        assert_eq!((f(120, 3), f(3600, 9)), (Next::Wait(S(360)), Next::Fetch));
        assert_eq!((retry_after(0), retry_after(5), retry_after(u32::MAX)), (S(120), S(1800), S(1800)));
        assert_eq!(decide(&Facts { offline: Some(S(10)), ..base() }), Next::Wait(S(20)), "sin red no se insiste en otros");
    }

    #[test]
    fn tells_network_from_repository() {
        assert!(is_network("ssh: Could not resolve hostname github.com"));
        assert!(is_network("error connecting to api.github.com\ncheck your internet connection"));
        assert!(is_network("Post \"https://api.github.com/graphql\": dial tcp: lookup api.github.com: no such host"));
        assert!(!is_network("ERROR: Repository not found."));
        assert!(!is_network("Could not resolve to a Repository with the name 'a/b'."));
    }
}
