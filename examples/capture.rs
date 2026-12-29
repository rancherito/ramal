//! Conduce la app real con eventos de mouse y teclado y guarda capturas.
//! Uso: cargo run --release --example capture -- <repo> <carpeta> <guion>
//!
//! Guion, un paso por línea: `click Texto`, `right Texto`, `double Texto`, `at x y`,
//! `move x y`, `drag x1 y1 x2 y2`, `type texto`, `key [cmd+][shift+]Tecla`,
//! `wait ms`, `size w h`, `shot nombre`, `sh comando`.

use egui::accesskit::{NodeId, Role, TreeUpdate};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use ramal::ui::App;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Driver {
    app: App,
    steps: Vec<String>,
    at: usize,
    out: PathBuf,
    queue: Vec<Vec<Event>>,
    until: Instant,
    shot: Option<Arc<AtomicBool>>,
    nodes: HashMap<NodeId, (String, Role, Rect)>,
    tries: u32,
}

impl Driver {
    fn learn(&mut self, u: &TreeUpdate) {
        self.nodes.clear();
        for (id, n) in &u.nodes {
            let text = n.label().or_else(|| n.value()).unwrap_or_default().to_owned();
            if let Some(b) = n.bounds() {
                let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                self.nodes.insert(*id, (text, n.role(), r));
            }
        }
    }

    fn find(&self, text: &str) -> Option<Pos2> {
        let hit = |exact: bool| {
            let mut v: Vec<_> = self
                .nodes
                .values()
                .filter(|n| if exact { n.0 == text } else { n.0.contains(text) })
                .filter(|n| n.2.is_positive())
                .collect();
            v.sort_by(|a, b| (a.2.area() as i64).cmp(&(b.2.area() as i64)));
            v.first().map(|n| n.2.center())
        };
        hit(true).or_else(|| hit(false))
    }

    fn click(&mut self, p: Pos2, button: PointerButton, times: u32) {
        let ev = |pressed| Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE };
        self.queue.push(vec![Event::PointerMoved(p)]);
        for _ in 0..times {
            self.queue.push(vec![ev(true)]);
            self.queue.push(vec![ev(false)]);
        }
    }

    fn step(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.shot {
            if !s.load(Ordering::Acquire) {
                return;
            }
            self.shot = None;
        }
        if !self.queue.is_empty() || Instant::now() < self.until {
            return;
        }
        let Some(line) = self.steps.get(self.at).cloned() else {
            self.app.resident = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let (op, arg) = line.split_once(' ').unwrap_or((&line, ""));
        let nums: Vec<f32> = arg.split(' ').filter_map(|x| x.parse().ok()).collect();
        self.until = Instant::now() + Duration::from_millis(120);
        match op {
            "click" | "right" | "double" => match self.find(arg) {
                Some(p) => {
                    let b = if op == "right" { PointerButton::Secondary } else { PointerButton::Primary };
                    self.click(p, b, if op == "double" { 2 } else { 1 });
                }
                None if self.tries < 25 => {
                    self.tries += 1;
                    return;
                }
                None => {
                    println!("NO ENCONTRADO: {arg}");
                    let mut v: Vec<_> = self.nodes.values().map(|n| n.0.as_str()).filter(|t| !t.is_empty()).collect();
                    v.sort();
                    println!("  visible: {v:?}");
                }
            },
            "at" => self.click(pos2(nums[0], nums[1]), PointerButton::Primary, 1),
            "rightat" => self.click(pos2(nums[0], nums[1]), PointerButton::Secondary, 1),
            "move" => self.queue.push(vec![Event::PointerMoved(pos2(nums[0], nums[1]))]),
            "drag" => {
                let (a, b) = (pos2(nums[0], nums[1]), pos2(nums[2], nums[3]));
                let ev = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                self.queue.push(vec![Event::PointerMoved(a)]);
                self.queue.push(vec![ev(a, true)]);
                for i in 1..=6 {
                    self.queue.push(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 6.0))]);
                }
                self.queue.push(vec![ev(b, false)]);
            }
            "scroll" => {
                for _ in 0..6 {
                    self.queue.push(vec![Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(nums[0], nums[1]) / 6.0,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: Modifiers::NONE,
                    }]);
                }
            }
            "type" => self.queue.push(vec![Event::Text(arg.to_owned())]),
            "key" => {
                let mut m = Modifiers::NONE;
                let mut key = Key::Enter;
                for part in arg.split('+') {
                    match part {
                        "cmd" => m = m | Modifiers::COMMAND | Modifiers::MAC_CMD,
                        "shift" => m = m | Modifiers::SHIFT,
                        k => key = Key::from_name(k).expect("tecla"),
                    }
                }
                let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m };
                self.queue.push(vec![ev(true)]);
                self.queue.push(vec![ev(false), Event::ModifiersChanged(Modifiers::NONE)]);
            }
            // Como el botón rojo de la ventana.
            "close" => {
                self.app.resident = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            "wait" => self.until = Instant::now() + Duration::from_millis(nums[0] as u64),
            "size" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(nums[0], nums[1]))),
            "sh" => {
                let ok = std::process::Command::new("sh").args(["-c", arg]).status();
                println!("sh {arg}: {ok:?}");
            }
            "nodes" => {
                let mut v: Vec<_> = self.nodes.values().filter(|n| n.0.contains(arg)).collect();
                v.sort_by_key(|n| (n.2.top() as i32, n.2.left() as i32));
                v.iter().for_each(|n| println!("{:?} {:?} {:?}", n.1, n.0, n.2));
            }
            "shot" => {
                let path = self.out.join(format!("{arg}.png"));
                let done = Arc::new(AtomicBool::new(false));
                self.shot = Some(done.clone());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                    let f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
                    let mut e = png::Encoder::new(f, img.resolution()[0] as u32, img.resolution()[1] as u32);
                    e.set_color(png::ColorType::Rgba);
                    let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    e.write_header().unwrap().write_image_data(&bytes).unwrap();
                    done.store(true, Ordering::Release);
                })));
            }
            other => println!("paso desconocido: {other}"),
        }
        self.tries = 0;
        self.at += 1;
    }
}

impl eframe::App for Driver {
    fn logic(&mut self, ctx: &egui::Context, f: &mut eframe::Frame) {
        eframe::App::logic(&mut self.app, ctx, f);
    }

    fn ui(&mut self, ui: &mut egui::Ui, f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        eframe::App::ui(&mut self.app, ui, f);
        self.step(&ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
    }

    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        // El mouse real no debe interferir con el guion.
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { .. } | Event::MouseWheel { .. }));
        if !self.queue.is_empty() {
            let ev = self.queue.remove(0);
            if let Some(m) = ev.iter().find_map(|e| match e {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            }) {
                raw.events.push(Event::ModifiersChanged(m));
            }
            raw.events.extend(ev);
        }
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        if let Some(u) = &out.platform_output.accesskit_update {
            self.learn(u);
        }
    }
}

fn main() -> eframe::Result {
    ramal::media::serve();
    let a: Vec<String> = std::env::args().collect();
    let repo = (a[1] != "-").then(|| PathBuf::from(&a[1]));
    let steps = std::fs::read_to_string(&a[3]).unwrap();
    let steps = steps.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
    let out = PathBuf::from(&a[2]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_active(false)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    eframe::run_native(
        "Ramal (prueba)",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.enable_accesskit();
            let mut app = App::new(&cc.egui_ctx, repo);
            if std::env::var_os("RAMAL_SPLASH").is_some() {
                app.start_splash();
            }
            Ok(Box::new(Driver { app, steps, at: 0, out, queue: vec![], until: Instant::now(), shot: None, nodes: HashMap::new(), tries: 0 }))
        }),
    )
}
