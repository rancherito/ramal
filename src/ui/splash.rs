//! Bienvenida al abrir: el mesh animado de Suite (`mesh-gradient`), portado a
//! OpenGL, y la marca de Ramal apareciendo encima. Mientras, la app ya carga.

use super::logo;
use super::theme::{DARK, SEMIBOLD, fmt};
use eframe::glow::{self, HasContext};
use eframe::{egui_glow, egui_glow::ShaderVersion};
use egui::{Color32, Id, Rect, Sense, Stroke, pos2, vec2};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Segundos que tarda en trazarse la marca, y cuándo empieza a desvanecerse.
const DRAWN: f32 = 0.95;
const LEAVE: f32 = 1.45;
const FADE: f32 = 0.45;

/// Base, luz y dos acentos: grafito, ámbar, brasa y azul.
const COLORS: [[u8; 3]; 4] = [[0x17, 0x1b, 0x26], [0xf5, 0xa5, 0x24], [0xb4, 0x3c, 0x0c], [0x1f, 0x5f, 0xb8]];
/// Luminancia máxima del fondo: el texto claro mantiene un contraste de 4,5.
const MAX_LUMA: f32 = 0.183;

const VERTEX: &str = "
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";

/// Igual que en Suite: se deforma el espacio con ondas encadenadas, dos ondas
/// reparten cuatro colores y se mezclan en OKLab para que no se ensucien.
const FRAGMENT: &str = "
uniform float uTime;
uniform float uAlpha;
uniform vec2 uRes;
uniform vec2 uScale;
uniform vec3 uBase;
uniform vec3 uC1;
uniform vec3 uC2;
uniform vec3 uC3;
uniform float uLuma;
out vec4 outColor;

vec3 oklabToLinear(vec3 c) {
    float l = c.x + 0.3963377774 * c.y + 0.2158037573 * c.z;
    float m = c.x - 0.1055613458 * c.y - 0.0638541728 * c.z;
    float s = c.x - 0.0894841775 * c.y - 1.2914855480 * c.z;
    l = l * l * l; m = m * m * m; s = s * s * s;
    return vec3(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s);
}

// La cuarta componente guarda la saturación que la mezcla directa perdería.
vec4 withChroma(vec3 lab) { return vec4(lab, length(lab.yz)); }

void main() {
    vec2 p = gl_FragCoord.xy / uRes;
    vec2 q = p * uScale;
    float t = uTime;
    for (int i = 1; i < 5; i++) {
        float f = float(i);
        q.x += 0.13 / f * sin(f * 5.0 * q.y + t + f);
        q.y += 0.15 / f * cos(f * 4.0 * q.x - t * 0.8 + f);
    }
    float a = sin(q.y * 5.0 + q.x * 2.0 + sin(t) * 0.8);
    float b = cos(q.x * 5.0 - q.y * 3.0 + t * 0.6);

    vec4 c1 = withChroma(uC1);
    vec4 mixed = mix(withChroma(uBase), withChroma(uC2), smoothstep(-0.9, 0.6, a) * 0.78);
    mixed = mix(mixed, withChroma(uC3), smoothstep(0.1, 1.0, b) * 0.5);
    mixed = mix(mixed, c1, smoothstep(-0.25, 0.95, b * 0.55 + a * 0.65) * 0.5);
    float glow = exp(-length((p - vec2(0.3, 0.9)) * vec2(1.0, 2.0)) * 3.0);
    mixed = mix(mixed, c1, glow * 0.2);

    vec3 lab = mixed.xyz;
    lab.yz *= clamp(mixed.w / max(length(lab.yz), 0.001), 1.0, 2.0);
    vec3 rgb = oklabToLinear(lab);
    for (int i = 0; i < 6; i++) {
        if (min(rgb.r, min(rgb.g, rgb.b)) >= -0.002 && max(rgb.r, max(rgb.g, rgb.b)) <= 1.002) break;
        lab.yz *= 0.92;
        rgb = oklabToLinear(lab);
    }
    vec3 color = pow(clamp(rgb, 0.0, 1.0), vec3(1.0 / 2.2));
    float n = fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453);
    color = clamp(color + (n - 0.5) * 0.05, 0.0, 1.0);

    vec3 lin = pow(color, vec3(2.2));
    float lum = dot(lin, vec3(0.2126, 0.7152, 0.0722));
    if (lum > uLuma) lin *= uLuma / lum;
    outColor = vec4(pow(lin, vec3(1.0 / 2.2)) * uAlpha, uAlpha);
}";

fn oklab(rgb: [u8; 3]) -> [f32; 3] {
    let lin = rgb.map(|c| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let [r, g, b] = lin;
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_993 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

struct Mesh {
    program: glow::Program,
    vao: glow::VertexArray,
}

impl Mesh {
    /// `None` si el equipo no puede con el shader: queda el fondo liso.
    fn new(gl: &glow::Context) -> Option<Self> {
        let v = ShaderVersion::get(gl);
        if !v.is_new_shader_interface() {
            return None;
        }
        let precision = if v == ShaderVersion::Es300 { "precision highp float;\n" } else { "" };
        // SAFETY: se llama con el contexto activo, desde el pintor de egui.
        unsafe {
            let program = gl.create_program().ok()?;
            for (kind, body) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind).ok()?;
                gl.shader_source(s, &format!("{}{precision}{body}", v.version_declaration()));
                gl.compile_shader(s);
                let ok = gl.get_shader_compile_status(s);
                if ok {
                    gl.attach_shader(program, s);
                }
                gl.delete_shader(s);
                if !ok {
                    gl.delete_program(program);
                    return None;
                }
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                gl.delete_program(program);
                return None;
            }
            let vao = gl.create_vertex_array().ok()?;
            Some(Self { program, vao })
        }
    }

    fn draw(&self, gl: &glow::Context, size: [f32; 2], time: f32, alpha: f32) {
        // SAFETY: igual que en `new`; egui repone su estado al terminar.
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            let at = |name| gl.get_uniform_location(self.program, name);
            gl.uniform_1_f32(at("uTime").as_ref(), time);
            gl.uniform_1_f32(at("uAlpha").as_ref(), alpha);
            gl.uniform_1_f32(at("uLuma").as_ref(), MAX_LUMA);
            gl.uniform_2_f32(at("uRes").as_ref(), size[0], size[1]);
            let k = 0.62;
            gl.uniform_2_f32(at("uScale").as_ref(), k * (size[0] / size[1]).min(4.0), k);
            for (name, c) in ["uBase", "uC1", "uC2", "uC3"].into_iter().zip(COLORS) {
                gl.uniform_3_f32_slice(at(name).as_ref(), &oklab(c));
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    fn free(&self, gl: &glow::Context) {
        // SAFETY: igual que en `new`; no se vuelve a usar.
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
        }
    }
}

enum Gpu {
    Pending,
    Ready(Mesh),
    Plain,
}

pub struct Splash {
    /// Se cuenta desde el primer cuadro visible, no desde que arrancó el proceso.
    start: Option<Instant>,
    /// Adelanto si el usuario no quiso esperar.
    skip: f32,
    gpu: Arc<Mutex<Gpu>>,
}

impl Default for Splash {
    fn default() -> Self {
        Self { start: None, skip: 0.0, gpu: Arc::new(Mutex::new(Gpu::Pending)) }
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Avance de una parte de la animación que va de `a` a `b` segundos.
fn part(t: f32, a: f32, b: f32) -> f32 {
    ease((t - a) / (b - a))
}

impl Splash {
    /// Dibuja encima de todo. Devuelve `false` cuando terminó.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let start = *self.start.get_or_insert_with(Instant::now);
        let mut t = start.elapsed().as_secs_f32() + self.skip;
        let hurry = ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
        if hurry && t < LEAVE {
            self.skip += LEAVE - t;
            t = LEAVE;
        }
        let gone = ((t - LEAVE) / FADE).clamp(0.0, 1.0);
        let alpha = 1.0 - gone * gone * (3.0 - 2.0 * gone);
        let done = gone >= 1.0;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("bienvenida")).order(egui::Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            // Recibe los clics, para que no lleguen a lo que hay debajo.
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            self.background(ui, r, start.elapsed().as_secs_f32(), alpha, done);
            if !done {
                mark(ui, r, t, alpha);
            }
        });
        ctx.request_repaint();
        !done
    }

    fn background(&self, ui: &egui::Ui, r: Rect, time: f32, alpha: f32, done: bool) {
        if matches!(*self.gpu.lock().unwrap(), Gpu::Plain) {
            let [cr, cg, cb] = COLORS[0];
            ui.painter().rect_filled(r, 0.0, Color32::from_rgb(cr, cg, cb).gamma_multiply(alpha));
            return;
        }
        let gpu = self.gpu.clone();
        let f = egui_glow::CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let mut gpu = gpu.lock().unwrap();
            if matches!(*gpu, Gpu::Pending) {
                *gpu = Mesh::new(gl).map_or(Gpu::Plain, Gpu::Ready);
            }
            if let Gpu::Ready(m) = &*gpu {
                let [w, h] = info.screen_size_px;
                m.draw(gl, [w as f32, h as f32], 1.7 + time * 1.15, alpha);
                if done {
                    m.free(gl);
                    *gpu = Gpu::Plain;
                }
            }
        });
        ui.painter().add(egui::PaintCallback { rect: r, callback: Arc::new(f) });
    }
}

/// La rama entra como un corte y la hoja brota al final.
fn mark(ui: &egui::Ui, r: Rect, t: f32, alpha: f32) {
    let p = ui.painter();
    let size = vec2(196.0, 196.0 / logo::ASPECT);
    let area = Rect::from_center_size(r.center() - vec2(0.0, 34.0), size);
    let white = DARK.text.gamma_multiply(alpha);
    let amber = Color32::from_rgb(0xff, 0xb7, 0x3d).gamma_multiply(alpha);
    let cut = part(t, 0.08, 0.48);
    let sprout = ((t - 0.5) / 0.38).clamp(0.0, 1.0);
    // Se pasa un poco de largo y vuelve, como un brote con resorte.
    let spring = ease(sprout) * (1.0 + 0.22 * (sprout * std::f32::consts::PI).sin());
    // Mientras corta, se desliza hacia su sitio.
    let area = area.translate(vec2(-26.0 * (1.0 - cut), 5.0 * (1.0 - cut)));
    logo::reveal(p, area, white, amber, &logo::Reveal { frame: cut, leaf: spring });
    if cut > 0.0 && cut < 1.0 {
        // Un destello en el filo que avanza.
        let x = area.left() + area.width() * cut;
        let glow = white.gamma_multiply((1.0 - cut) * 0.9);
        p.line_segment([pos2(x + 7.0, area.top() + 30.0), pos2(x - 9.0, area.bottom() + 6.0)], Stroke::new(2.5, glow));
    }
    let name = part(t, 0.5, DRAWN);
    if name > 0.0 {
        let c = white.gamma_multiply(name);
        let g = p.layout_job(egui::text::LayoutJob::single_section("Ramal".into(), fmt(34.0, SEMIBOLD, c)));
        let y = r.center().y + 34.0 + size.y / 2.0 - 4.0 + 10.0 * (1.0 - name);
        p.galley(pos2(r.center().x - g.size().x / 2.0, y), g, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_match_the_original_conversion() {
        // Blanco y negro son los extremos exactos de OKLab.
        let [l, a, b] = oklab([255, 255, 255]);
        assert!((l - 1.0).abs() < 1e-3 && a.abs() < 1e-3 && b.abs() < 1e-3);
        assert!(oklab([0, 0, 0]).iter().all(|x| x.abs() < 1e-6));
    }

    #[test]
    fn parts_stay_in_range() {
        for i in 0..40 {
            let v = part(i as f32 / 10.0, 0.3, 0.8);
            assert!((0.0..=1.0).contains(&v));
        }
    }
}
