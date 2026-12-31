//! Trabajo en segundo plano. La interfaz nunca espera a git.
//!
//! Cada carril es un hilo. Los de lectura conservan solo el último pedido: al
//! recorrer una lista rápido no se acumulan diffs que ya nadie va a mirar.

use crate::ai::Written;
use crate::git::cmd::Progress;
use crate::git::diff::Diff;
use crate::git::history::{CommitFile, Detail, Page};
use crate::git::refs::Refs;
use crate::git::status::{RepoInfo, Status};
use crate::git::{GitError, Result};
use crate::github::{Accounts, HostedRepo, LoginCode};
use crate::config::Repo;
use crate::repos::{Meta, Summary};
use crate::secrets::Finding;
use crate::ui::preview::Media;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

struct Lane {
    shared: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    latest_only: bool,
}

impl Lane {
    fn new(name: &str, latest_only: bool) -> Self {
        let shared = Arc::new((Mutex::new(VecDeque::<Job>::new()), Condvar::new()));
        let s = shared.clone();
        std::thread::Builder::new()
            .name(name.into())
            .stack_size(512 * 1024)
            .spawn(move || {
                loop {
                    let mut q = s.0.lock().unwrap();
                    let job = loop {
                        match q.pop_front() {
                            Some(j) => break j,
                            None => q = s.1.wait(q).unwrap(),
                        }
                    };
                    drop(q);
                    job();
                }
            })
            .expect("no se pudo crear el hilo");
        Self { shared, latest_only }
    }

    fn submit(&self, job: Job) {
        let mut q = self.shared.0.lock().unwrap();
        if self.latest_only {
            q.clear();
        }
        q.push_back(job);
        self.shared.1.notify_one();
    }
}

/// Algo que hay que releer junto con el próximo pedido. Los carriles de lectura
/// descartan un pedido cuando llega otro más nuevo; así, lo que el descartado iba
/// a leer lo hereda el siguiente en vez de perderse.
#[derive(Clone, Default)]
pub struct Owed(Arc<AtomicBool>);

impl Owed {
    pub fn ask(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Lo llama el pedido que sí se ejecuta, justo antes de leer.
    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

/// Qué diff se está mostrando.
#[derive(Clone, PartialEq, Debug)]
pub enum DiffKey {
    Worktree { path: String },
    Commit { sha: String, path: String },
}

pub enum Event {
    Opened { path: PathBuf, result: Result<RepoInfo> },
    Status { result: Result<Status>, took: Duration },
    Refs(Result<Refs>),
    Log { query: String, skip: usize, result: Result<Page>, unpushed: Vec<Box<str>> },
    /// Commits por traer y archivos que chocarían (`None` si no se pudo comprobar).
    Incoming { result: Result<Page>, files: Vec<CommitFile>, conflicts: Option<Vec<String>> },
    Detail(Result<Detail>),
    Diff { key: DiffKey, result: Result<Diff>, sizes: (Option<u64>, Option<u64>), media: Loaded },
    Progress(Progress),
    Done { result: Result<Outcome> },
    /// Se terminó de escribir el mensaje del commit.
    Written(Result<Written>),
    /// Terminó una consulta de fondo; `key` es la carpeta de git.
    BackgroundFetch { key: PathBuf, result: Result<()>, summary: Option<Summary> },
    FilesChanged,
    Hosted(Result<Vec<HostedRepo>>),
    Identity(String, String),
    /// Dueño y repositorio padre de cada uno; llega antes que los estados.
    Metas(HashMap<PathBuf, Meta>),
    Summary(PathBuf, Summary),
    /// Terminó de buscar cambios en uno de los repositorios.
    FetchStep,
    FetchDone(Vec<(PathBuf, GitError)>),
    Imported(Result<Vec<Repo>>),
    Scanned(PathBuf, Vec<PathBuf>),
    Accounts(Accounts),
    Login(LoginCode),
    LoginDone(Result<()>),
}

/// Vista previa que acompaña a un diff.
pub enum Loaded {
    None,
    /// El contenido es el mismo que ya está en pantalla.
    Same,
    /// Contenido y su huella. Es solo datos: la vista se arma en la interfaz.
    New(Box<Media>, u64),
}

/// Qué hacer en la interfaz cuando una operación termina bien.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Quiet,
    Toast(String),
    Committed,
    /// No se hizo el commit: parece llevar credenciales.
    Secrets(Vec<Finding>),
    /// Se deshizo un commit: su mensaje vuelve al borrador.
    Uncommitted(String),
    Message(String),
    Cloned(PathBuf),
    Fetched(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LaneId {
    Status,
    Log,
    Diff,
    Detail,
    Ops,
    Background,
    Repos,
    Sync,
    /// Aparte de `Status`: releer el repositorio actual no debe cancelar la
    /// apertura de otro.
    Open,
    /// Tarda varios segundos: no debe frenar a los demás.
    Write,
}

pub struct Engine {
    lanes: [Lane; 10],
    tx: Sender<(u64, Event)>,
    pub rx: Receiver<(u64, Event)>,
    ctx: egui::Context,
}

/// Envía eventos a la interfaz y la despierta. `session` identifica el
/// repositorio abierto, para ignorar respuestas de uno anterior.
#[derive(Clone)]
pub struct Reply {
    tx: Sender<(u64, Event)>,
    ctx: egui::Context,
    session: u64,
}

impl Reply {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send((self.session, e));
        self.ctx.request_repaint();
    }
}

impl Engine {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let lanes = [
            Lane::new("status", true),
            Lane::new("log", true),
            Lane::new("diff", true),
            Lane::new("detail", true),
            Lane::new("ops", false),
            Lane::new("background", false),
            Lane::new("repos", true),
            Lane::new("sync", false),
            Lane::new("open", true),
            Lane::new("write", false),
        ];
        Self { lanes, tx, rx, ctx }
    }

    pub fn reply(&self, session: u64) -> Reply {
        Reply { tx: self.tx.clone(), ctx: self.ctx.clone(), session }
    }

    pub fn run(&self, lane: LaneId, session: u64, job: impl FnOnce(&Reply) + Send + 'static) {
        let r = self.reply(session);
        self.lanes[lane as usize].submit(Box::new(move || job(&r)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_replaced_read_owed_is_read_by_the_next_one() {
        let e = Engine::new(egui::Context::default());
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let (g, started) = (gate.clone(), channel());
        e.run(LaneId::Status, 1, move |_| {
            started.0.send(()).unwrap();
            drop(g.lock());
        });
        started.1.recv_timeout(Duration::from_secs(5)).unwrap();
        // Al abrir se piden los remotos; enseguida, la ventana recibe el foco y
        // otro pedido más liviano reemplaza al primero.
        let owed = Owed::default();
        let (tx, rx) = channel();
        owed.ask();
        for name in ["abrir", "foco", "después"] {
            let (o, tx) = (owed.clone(), tx.clone());
            if name == "después" {
                assert_eq!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
                break;
            }
            e.run(LaneId::Status, 1, move |_| tx.send((name, o.take())).unwrap());
        }
        drop(held);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(("foco", true)), "hereda lo que faltaba leer");
        assert!(!owed.take(), "y no se repite después");
    }

    #[test]
    fn a_refresh_does_not_cancel_opening_a_repository() {
        let e = Engine::new(egui::Context::default());
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        // Una lectura en curso, la apertura, y otra lectura pedida justo después.
        let g = gate.clone();
        e.run(LaneId::Status, 1, move |_| drop(g.lock()));
        e.run(LaneId::Open, 0, |r| r.send(Event::FetchStep));
        e.run(LaneId::Status, 1, |r| r.send(Event::FilesChanged));
        drop(held);
        let got: Vec<u64> = (0..2).map(|_| e.rx.recv_timeout(Duration::from_secs(5)).unwrap().0).collect();
        assert!(got.contains(&0) && got.contains(&1));
    }
}
