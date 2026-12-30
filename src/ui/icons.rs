//! Íconos dibujados con trazos: no hay fuente de íconos ni imágenes que cargar.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Branch,
    Fetch,
    Pull,
    Push,
    Publish,
    Plus,
    Close,
    Check,
    Dash,
    Search,
    Down,
    Up,
    Right,
    Sidebar,
    More,
    Stash,
    Folder,
    Warn,
    Split,
    Unified,
    Expand,
    Copy,
    Tag,
    Gear,
    User,
    Trash,
    Play,
    Pause,
    Spark,
    Clock,
    Code,
    Edit,
}

/// Dibuja el ícono centrado; el trazo se diseñó en una cuadrícula de 16×16.
pub fn draw(p: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let k = size / 16.0;
    let at = |x: f32, y: f32| pos2(center.x + (x - 8.0) * k, center.y + (y - 8.0) * k);
    let s = Stroke::new(1.5 * k.max(0.85), color);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let ring = |x: f32, y: f32, r: f32| {
        p.circle_stroke(at(x, y), r * k, s);
    };
    let boxed = |a: (f32, f32), b: (f32, f32), r: f32| {
        p.rect_stroke(Rect::from_min_max(at(a.0, a.1), at(b.0, b.1)), r * k, s, StrokeKind::Middle);
    };
    match icon {
        Icon::Branch => {
            // Un desvío de vía: la línea principal y la que se separa.
            line(&[(4.5, 1.8), (4.5, 14.2)]);
            line(&[(4.5, 11.5), (6.2, 9.4), (9.8, 7.6), (11.5, 5.6)]);
            p.circle_filled(at(11.5, 4.0), 2.2 * k, color);
        }
        Icon::Fetch => {
            let arc = |from: f32, to: f32| {
                let n = 14;
                let pts = (0..=n).map(|i| {
                    let a = (from + (to - from) * i as f32 / n as f32).to_radians();
                    at(8.0, 8.0) + vec2(a.cos(), a.sin()) * 5.6 * k
                });
                p.add(Shape::line(pts.collect(), s));
            };
            arc(-160.0, -15.0);
            arc(20.0, 165.0);
            line(&[(13.8, 2.8), (13.4, 6.6), (9.8, 5.8)]);
            line(&[(2.2, 13.2), (2.6, 9.4), (6.2, 10.2)]);
        }
        Icon::Pull => {
            line(&[(8.0, 2.0), (8.0, 11.0)]);
            line(&[(4.2, 7.4), (8.0, 11.2), (11.8, 7.4)]);
            line(&[(3.0, 14.0), (13.0, 14.0)]);
        }
        Icon::Push => {
            line(&[(8.0, 14.0), (8.0, 5.0)]);
            line(&[(4.2, 8.6), (8.0, 4.8), (11.8, 8.6)]);
            line(&[(3.0, 2.0), (13.0, 2.0)]);
        }
        Icon::Publish => {
            line(&[(8.0, 14.0), (8.0, 7.0)]);
            line(&[(5.2, 9.6), (8.0, 6.8), (10.8, 9.6)]);
            line(&[(4.6, 11.4), (2.6, 10.6), (2.0, 8.4), (3.2, 6.4), (5.0, 6.0), (6.2, 3.4), (9.0, 2.4), (11.6, 3.8), (12.2, 6.2), (13.8, 7.4), (14.0, 9.6), (12.4, 11.2), (11.4, 11.4)]);
        }
        Icon::Plus => {
            line(&[(8.0, 3.0), (8.0, 13.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Check => line(&[(3.2, 8.4), (6.6, 11.8), (12.8, 4.6)]),
        Icon::Dash => line(&[(4.0, 8.0), (12.0, 8.0)]),
        Icon::Search => {
            ring(7.0, 7.0, 4.4);
            line(&[(10.4, 10.4), (13.8, 13.8)]);
        }
        Icon::Down => line(&[(4.0, 6.2), (8.0, 10.2), (12.0, 6.2)]),
        Icon::Up => line(&[(4.0, 9.8), (8.0, 5.8), (12.0, 9.8)]),
        Icon::Right => line(&[(6.2, 4.0), (10.2, 8.0), (6.2, 12.0)]),
        Icon::Sidebar => {
            boxed((2.0, 3.0), (14.0, 13.0), 2.5);
            line(&[(6.4, 3.0), (6.4, 13.0)]);
        }
        Icon::More => {
            for x in [3.4, 8.0, 12.6] {
                p.circle_filled(at(x, 8.0), 1.3 * k, color);
            }
        }
        Icon::Stash => {
            line(&[(2.0, 9.0), (4.0, 3.0), (12.0, 3.0), (14.0, 9.0), (14.0, 13.0), (2.0, 13.0), (2.0, 9.0), (5.4, 9.0), (6.4, 10.8), (9.6, 10.8), (10.6, 9.0), (14.0, 9.0)]);
        }
        Icon::Folder => {
            line(&[(2.0, 12.8), (2.0, 3.4), (6.2, 3.4), (7.8, 5.4), (14.0, 5.4), (14.0, 12.8), (2.0, 12.8)]);
        }
        Icon::Warn => {
            line(&[(8.0, 2.2), (14.4, 13.4), (1.6, 13.4), (8.0, 2.2)]);
            line(&[(8.0, 6.4), (8.0, 9.6)]);
            p.circle_filled(at(8.0, 11.5), 0.9 * k, color);
        }
        Icon::Split => {
            boxed((2.0, 3.0), (14.0, 13.0), 2.0);
            line(&[(8.0, 3.0), (8.0, 13.0)]);
        }
        Icon::Unified => {
            boxed((2.0, 3.0), (14.0, 13.0), 2.0);
            line(&[(4.8, 6.4), (11.2, 6.4)]);
            line(&[(4.8, 9.6), (11.2, 9.6)]);
        }
        Icon::Expand => {
            line(&[(5.0, 5.2), (8.0, 2.2), (11.0, 5.2)]);
            line(&[(5.0, 10.8), (8.0, 13.8), (11.0, 10.8)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Copy => {
            boxed((5.4, 5.4), (13.6, 13.6), 1.8);
            line(&[(3.0, 10.4), (2.4, 9.8), (2.4, 3.2), (3.2, 2.4), (9.8, 2.4), (10.4, 3.0)]);
        }
        Icon::Gear => {
            ring(8.0, 8.0, 2.2);
            ring(8.0, 8.0, 4.8);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                let d = vec2(a.cos(), a.sin()) * k;
                p.line_segment([at(8.0, 8.0) + d * 4.8, at(8.0, 8.0) + d * 6.8], s);
            }
        }
        Icon::Play => {
            let pts = vec![at(5.0, 3.0), at(13.0, 8.0), at(5.0, 13.0)];
            p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pause => {
            for x in [4.0, 9.0] {
                p.rect_filled(Rect::from_min_max(at(x, 3.0), at(x + 3.0, 13.0)), 0.5, color);
            }
        }
        Icon::Trash => {
            line(&[(2.8, 4.4), (13.2, 4.4)]);
            line(&[(6.0, 4.2), (6.4, 2.2), (9.6, 2.2), (10.0, 4.2)]);
            line(&[(4.0, 4.6), (4.8, 13.8), (11.2, 13.8), (12.0, 4.6)]);
            line(&[(6.8, 7.0), (7.0, 11.4)]);
            line(&[(9.2, 7.0), (9.0, 11.4)]);
        }
        Icon::Spark => {
            // Un destello de cuatro puntas y otro pequeño.
            let star = |x: f32, y: f32, r: f32| {
                let n = r * 0.28;
                line(&[
                    (x, y - r), (x + n, y - n), (x + r, y), (x + n, y + n), (x, y + r),
                    (x - n, y + n), (x - r, y), (x - n, y - n), (x, y - r),
                ]);
            };
            star(6.8, 9.0, 5.6);
            line(&[(13.0, 1.4), (13.0, 5.0)]);
            line(&[(11.2, 3.2), (14.8, 3.2)]);
        }
        Icon::Clock => {
            ring(8.0, 8.0, 5.8);
            line(&[(8.0, 4.6), (8.0, 8.2), (10.6, 9.6)]);
        }
        Icon::Code => {
            line(&[(5.0, 4.4), (1.6, 8.0), (5.0, 11.6)]);
            line(&[(11.0, 4.4), (14.4, 8.0), (11.0, 11.6)]);
            line(&[(9.2, 3.0), (6.8, 13.0)]);
        }
        Icon::Edit => {
            line(&[(3.0, 13.0), (3.6, 9.8), (10.8, 2.6), (13.4, 5.2), (6.2, 12.4), (3.0, 13.0)]);
            line(&[(9.2, 4.2), (11.8, 6.8)]);
        }
        Icon::User => {
            ring(8.0, 5.4, 2.8);
            line(&[(2.8, 13.6), (3.6, 11.2), (5.6, 9.9), (8.0, 9.6), (10.4, 9.9), (12.4, 11.2), (13.2, 13.6)]);
        }
        Icon::Tag => {
            line(&[(2.4, 2.4), (8.2, 2.4), (13.8, 8.0), (8.0, 13.8), (2.4, 8.2), (2.4, 2.4)]);
            p.circle_filled(at(5.4, 5.4), 1.1 * k, color);
        }
    }
}
