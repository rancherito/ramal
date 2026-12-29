//! La marca: una rama que hace de montura de unas gafas, y su hoja. Son las
//! mismas formas del ícono (`scripts/icon.py`), sin archivos de imagen.

use egui::{Color32, ColorImage, Context, Id, Painter, Pos2, Rect, TextureFilter, TextureHandle, TextureOptions, pos2, vec2};

/// Ancho por alto del conjunto.
pub const ASPECT: f32 = 1.355;

/// La montura, en una sola pieza (trazo original de 407 × 170). A la izquierda la
/// rama sigue en punta; a la derecha termina en el mismo corte que el lente.
const FRAME: [(f32, f32); 8] = [
    (0.14, 72.63),
    (406.14, 0.63),
    (374.64, 115.63),
    (294.64, 154.63),
    (216.64, 101.13),
    (152.14, 168.63),
    (79.14, 142.63),
    (44.64, 85.63),
];
const LEAF: [[(f32, f32); 4]; 2] =
    [[(0.0, 0.0), (-46.0, -84.0), (10.0, -176.0), (138.0, -222.0)], [(138.0, -222.0), (162.0, -108.0), (128.0, -30.0), (66.0, 0.0)]];
/// En qué punto de la rama brota, de 0 a 1.
const LEAF_AT: f32 = 0.685;
const LEAF_SCALE: f32 = 0.565;
/// Hendidura entre la hoja y la rama: separa las dos cuando van en una tinta.
const GAP: f32 = 17.0;

type Shape = Vec<(f32, f32)>;

/// Punto donde la hoja se apoya, e inclinación de la rama.
fn stem() -> ((f32, f32), f32) {
    let ((x0, y0), (x1, y1)) = (FRAME[0], FRAME[1]);
    let a = (y1 - y0).atan2(x1 - x0);
    let (s, c) = a.sin_cos();
    let far = LEAF_AT * (x1 - x0).hypot(y1 - y0);
    ((x0 + far * c + GAP * s, y0 + far * s - GAP * c), a)
}

fn shapes() -> (Shape, Shape) {
    let ((ox, oy), a) = stem();
    let (s, c) = a.sin_cos();
    let mut leaf = Vec::new();
    for q in LEAF {
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let u = 1.0 - t;
            let f = |g: fn((f32, f32)) -> f32| {
                u * u * u * g(q[0]) + 3.0 * u * u * t * g(q[1]) + 3.0 * u * t * t * g(q[2]) + t * t * t * g(q[3])
            };
            let (x, y) = (f(|p| p.0) * LEAF_SCALE, f(|p| p.1) * LEAF_SCALE);
            leaf.push((ox + x * c - y * s, oy + x * s + y * c));
        }
    }
    (FRAME.to_vec(), leaf)
}

/// Rectángulo que ocupan ambas formas en el lienzo del diseño.
fn bounds(a: &Shape, b: &Shape) -> Rect {
    a.iter().chain(b).fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(pos2(p.0, p.1), pos2(p.0, p.1))))
}

fn inside(p: &Shape, x: f32, y: f32) -> bool {
    let mut hit = false;
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            hit = !hit;
        }
    }
    hit
}

/// Máscara blanca con bordes suaves: al pintarla se tiñe del color que haga falta.
fn mask(shape: &Shape, area: Rect, w: usize) -> ColorImage {
    const SUB: usize = 4;
    let h = (w as f32 / (area.width() / area.height())).round() as usize;
    let step = area.width() / w as f32;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for py in 0..h {
        for px in 0..w {
            let at = |i: usize, o: f32, p: usize| o + (p as f32 + (i as f32 + 0.5) / SUB as f32) * step;
            let n = (0..SUB * SUB)
                .filter(|i| inside(shape, at(i % SUB, area.left(), px), at(i / SUB, area.top(), py)))
                .count();
            rgba.extend([255, 255, 255, (n * 255 / (SUB * SUB)) as u8]);
        }
    }
    ColorImage::from_rgba_unmultiplied([w, h], &rgba)
}

#[derive(Clone)]
struct Masks {
    frame: TextureHandle,
    leaf: TextureHandle,
}

fn masks(ctx: &Context) -> Masks {
    let id = Id::unique("logo");
    if let Some(m) = ctx.data(|d| d.get_temp::<Masks>(id)) {
        return m;
    }
    let (frame, leaf) = shapes();
    let area = bounds(&frame, &leaf);
    // Con mipmaps se ve limpio también a 24 px en el panel lateral.
    let opts = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
    let m = Masks {
        frame: ctx.load_texture("logo gafas", mask(&frame, area, 512), opts),
        leaf: ctx.load_texture("logo hoja", mask(&leaf, area, 512), opts),
    };
    ctx.data_mut(|d| d.insert_temp(id, m.clone()));
    m
}

/// Cuánto se ha dibujado de cada parte, de 0 a 1.
pub struct Reveal {
    pub frame: f32,
    pub leaf: f32,
}

/// Centra la marca en `r` sin deformarla.
pub fn draw(p: &Painter, r: Rect, frame: Color32, leaf: Color32) {
    reveal(p, r, frame, leaf, &Reveal { frame: 1.0, leaf: 1.0 });
}

pub fn reveal(p: &Painter, r: Rect, frame: Color32, leaf: Color32, how: &Reveal) {
    let m = masks(p.ctx());
    let w = r.width().min(r.height() * ASPECT);
    let at = Rect::from_center_size(r.center(), vec2(w, w / ASPECT));
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if how.frame > 0.0 {
        // Entra como un corte, de la punta hacia el otro extremo.
        let k = how.frame.min(1.0);
        let part = |r: Rect| r.with_max_x(r.left() + r.width() * k);
        p.image(m.frame.id(), part(at), part(all), frame);
    }
    if how.leaf > 0.0 {
        // Crece desde el punto en que toca la rama.
        let root = root();
        let from = at.min + vec2(root.x * at.width(), root.y * at.height());
        let grow = |q: Pos2| from + (q - from) * how.leaf;
        p.image(m.leaf.id(), Rect::from_min_max(grow(at.min), grow(at.max)), all, leaf);
    }
}

/// Base de la hoja, en proporción al conjunto.
fn root() -> Pos2 {
    let (frame, leaf) = shapes();
    let area = bounds(&frame, &leaf);
    let ((x, y), a) = stem();
    let half = 33.0 * LEAF_SCALE;
    let (x, y) = (x + half * a.cos(), y + half * a.sin());
    pos2((x - area.left()) / area.width(), (y - area.top()) / area.height())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leaf_never_touches_the_branch() {
        let (frame, leaf) = shapes();
        let area = bounds(&frame, &leaf);
        assert!((area.width() / area.height() - ASPECT).abs() < 0.02, "{}", area.width() / area.height());
        assert!(leaf.iter().all(|p| !inside(&frame, p.0, p.1)));
        // Tampoco al rasterizar: ningún píxel tiene de las dos.
        let (a, b) = (mask(&frame, area, 256), mask(&leaf, area, 256));
        assert!(a.pixels().iter().zip(b.pixels()).all(|(x, y)| x.a() == 0 || y.a() == 0));
        assert!(root().x > 0.5 && (0.0..1.0).contains(&root().y));
    }
}
