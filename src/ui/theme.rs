//! Paleta y tipografía. La identidad parte de una señal ferroviaria: ámbar
//! sobre grafito, y las ramas como líneas de un plano de vías.

use egui::epaint::text::VariationCoords;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, Style, TextFormat, Theme};
use std::sync::Arc;

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// Ámbar legible como texto sobre el fondo.
    pub accent_text: Color32,
    pub hover: Color32,
    pub select: Color32,
    pub add: Color32,
    pub add_bg: Color32,
    pub add_word: Color32,
    pub del: Color32,
    pub del_bg: Color32,
    pub del_word: Color32,
    pub info: Color32,
    pub lanes: [Color32; 8],
    pub keyword: Color32,
    pub string: Color32,
    pub comment: Color32,
    pub number: Color32,
    pub ty: Color32,
    pub function: Color32,
}

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub static DARK: Palette = Palette {
    bg: c(0x141617),
    panel: c(0x191c1d),
    raised: c(0x24292a),
    line: c(0x2b3031),
    text: c(0xe3e7e6),
    dim: c(0x9aa3a2),
    faint: c(0x717a79),
    accent: c(0xf5a524),
    on_accent: c(0x1f1400),
    accent_text: c(0xf7b955),
    hover: c(0x212627),
    select: c(0x33301f),
    add: c(0x5cc98a),
    add_bg: c(0x172a20),
    add_word: c(0x245a3c),
    del: c(0xf0776d),
    del_bg: c(0x311d1c),
    del_word: c(0x6b2f2b),
    info: c(0x6bb0e8),
    lanes: [
        c(0xf5a524),
        c(0x5aa9e6),
        c(0x5cc98a),
        c(0xe57fb1),
        c(0xa78bfa),
        c(0x4cc9c0),
        c(0xf0776d),
        c(0xb9c14f),
    ],
    keyword: c(0xe08fbd),
    string: c(0x9ccc7c),
    comment: c(0x74807e),
    number: c(0xe5b567),
    ty: c(0x6cc7c1),
    function: c(0x7fb4ee),
};

pub static LIGHT: Palette = Palette {
    bg: c(0xedf0f0),
    panel: c(0xffffff),
    raised: c(0xf0f3f3),
    line: c(0xd8dedd),
    text: c(0x1b2120),
    dim: c(0x56605f),
    faint: c(0x79827f),
    accent: c(0xf2a322),
    on_accent: c(0x261900),
    accent_text: c(0x8f5400),
    hover: c(0xe6ebea),
    select: c(0xfbeccb),
    add: c(0x17784a),
    add_bg: c(0xe4f6ea),
    add_word: c(0xaee3c1),
    del: c(0xb93a30),
    del_bg: c(0xfdecea),
    del_word: c(0xf7bcb6),
    info: c(0x1f6fb5),
    lanes: [
        c(0xd98500),
        c(0x2b7fc4),
        c(0x1f8f57),
        c(0xc4518a),
        c(0x7a5bd6),
        c(0x14918a),
        c(0xc9483d),
        c(0x85891a),
    ],
    keyword: c(0xa8347a),
    string: c(0x3c7a1e),
    comment: c(0x74807e),
    number: c(0x9c5d00),
    ty: c(0x0f7b75),
    function: c(0x2563b0),
};

pub fn pal(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub const REGULAR: f32 = 400.0;
pub const SEMIBOLD: f32 = 620.0;

/// Formato de texto con peso. Si la fuente no es variable, el peso se ignora.
pub fn fmt(size: f32, weight: f32, color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(size),
        color,
        coords: if weight == REGULAR { VariationCoords::default() } else { VariationCoords::new([(b"wght", weight)]) },
        ..Default::default()
    }
}

/// Fuentes del sistema, mapeadas en memoria: no se copian ni inflan el binario.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let mut add = |name: &str, family: FontFamily, paths: &[&str]| {
        let map = paths.iter().find_map(|p| {
            let f = std::fs::File::open(p).ok()?;
            // Las fuentes del sistema son de solo lectura: el mapeo no cambia.
            unsafe { memmap2::Mmap::map(&f) }.ok()
        });
        if let Some(m) = map {
            defs.font_data.insert(name.into(), Arc::new(FontData::from_blob(Arc::new(m), 0)));
            defs.families.entry(family).or_default().insert(0, name.into());
        }
    };
    add(
        "ui",
        FontFamily::Proportional,
        &["/System/Library/Fonts/SFNS.ttf", "C:\\Windows\\Fonts\\segoeui.ttf"],
    );
    add(
        "code",
        FontFamily::Monospace,
        &["/System/Library/Fonts/SFNSMono.ttf", "C:\\Windows\\Fonts\\consola.ttf"],
    );
    ctx.set_fonts(defs);
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.style_mut_of(Theme::Dark, |s| apply(s, &DARK));
    ctx.style_mut_of(Theme::Light, |s| apply(s, &LIGHT));
}

fn apply(s: &mut Style, p: &Palette) {
    use egui::TextStyle::*;
    s.text_styles = [
        (Small, FontId::proportional(11.5)),
        (Body, FontId::proportional(13.0)),
        (Button, FontId::proportional(13.0)),
        (Heading, FontId::proportional(17.0)),
        (Monospace, FontId::monospace(12.0)),
    ]
    .into();
    s.animation_time = 0.09;
    s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    s.spacing.button_padding = egui::vec2(10.0, 5.0);
    s.spacing.interact_size.y = 26.0;
    s.spacing.menu_width = 250.0;
    s.spacing.menu_margin = Margin::same(6);
    s.spacing.scroll.floating = true;
    s.spacing.scroll.bar_width = 9.0;
    s.interaction.selectable_labels = false;
    s.interaction.tooltip_delay = 0.4;

    let v = &mut s.visuals;
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(9);
    v.extreme_bg_color = p.bg;
    v.text_edit_bg_color = Some(p.bg);
    v.faint_bg_color = p.raised;
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.accent_text;
    v.error_fg_color = p.del;
    v.weak_text_color = Some(p.faint);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.interact_cursor = None;
    let shadow = Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if v.dark_mode { 110 } else { 38 }) };
    v.popup_shadow = shadow;
    v.window_shadow = shadow;
    let r = CornerRadius::same(7);
    let w = &mut v.widgets;
    for (st, bg, line, fg) in [
        (&mut w.noninteractive, p.panel, p.line, p.text),
        (&mut w.inactive, p.raised, p.line, p.text),
        (&mut w.hovered, p.hover, p.faint, p.text),
        (&mut w.active, p.select, p.accent, p.text),
        (&mut w.open, p.hover, p.line, p.text),
    ] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.bg_stroke = Stroke::new(1.0, line);
        st.fg_stroke = Stroke::new(1.0, fg);
        st.corner_radius = r;
        st.expansion = 0.0;
    }
}
