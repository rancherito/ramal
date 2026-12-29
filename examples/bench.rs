//! Mide el motor y el visor sobre un repositorio: `bench <repo> <archivo>`,
//! o la lista de repositorios: `bench lista <carpeta>`.
use egui::{RawInput, Rect, pos2, vec2};
use ramal::git::diff::{self, Options};
use ramal::git::status::{self, RepoInfo};
use ramal::git::{history, refs::Refs};
use ramal::ui::diffview::DiffView;
use std::path::Path;
use std::time::Instant;

fn time<T>(name: &str, mut f: impl FnMut() -> T) -> T {
    let mut best = Vec::new();
    let mut out = None;
    for _ in 0..5 {
        let t = Instant::now();
        out = Some(f());
        best.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    best.sort_by(f64::total_cmp);
    println!("{name:<34} {:>8.2} ms", best[2]);
    out.unwrap()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "lista" {
        let list = time("importar de GitHub Desktop", || ramal::repos::from_desktop().unwrap());
        let paths: Vec<_> = list.into_iter().map(|r| r.path).collect();
        time("dueños y submódulos", || paths.iter().map(|p| ramal::repos::meta(p)).collect::<Vec<_>>());
        time("estado de todos", || ramal::repos::for_each(&paths, 6, |_, p| _ = ramal::repos::summary(p)));
        println!("  {} repositorios", paths.len());
        let dir = std::path::PathBuf::from(&a[2]);
        println!("  {} encontrados en la carpeta", time("buscar en una carpeta", || ramal::repos::scan(&dir)).len());
        return;
    }
    let repo = time("abrir", || RepoInfo::open(Path::new(&a[1])).unwrap());
    let st = time("estado", || status::load(&repo).unwrap());
    time("ramas y stashes", || Refs::load(&repo.root).unwrap());
    let p = time("historial (primera página)", || history::page(&repo.root, "HEAD", 0, Default::default()).unwrap());
    time("detalle de un commit", || history::detail(&repo.root, &p.commits[0].sha).unwrap());
    time("buscar en todo el historial", || history::search(&repo.root, "HEAD", "no existe").unwrap());
    let f = st.files.iter().find(|f| f.path == a[2]).expect("archivo sin cambios");
    let d = time("diff del archivo", || diff::worktree(&repo.root, f, false, Options::default()).unwrap());
    println!("  {} líneas", d.lines.len());

    let ctx = egui::Context::default();
    ramal::ui::theme::install(&ctx);
    let mut view = DiffView::default();
    let mut frame = 0u32;
    let mut draw = || {
        frame += 1;
        // Cada cuadro desplaza el diff, para que nada salga de una caché.
        let events = vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Default::default(),
        }, egui::Event::PointerMoved(pos2(600.0, 400.0))];
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
            time: Some(f64::from(frame) / 60.0),
            events,
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| {
            view.show(ui, egui::Id::unique("bench"), &d, false, Some(&|_| true), &mut Vec::new());
        });
        ctx.tessellate(out.shapes, out.pixels_per_point).len()
    };
    draw();
    time("pintar un cuadro desplazando", || (0..60).map(|_| draw()).sum::<usize>());
    println!("  (son 60 cuadros)");
}
