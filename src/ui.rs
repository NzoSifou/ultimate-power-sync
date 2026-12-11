//! Thème et composants graphiques de l'interface (reproduction du design).

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Galley, Painter, Pos2, Rect, Response,
    Sense, Shape, Stroke, StrokeKind, Ui, epaint::Mesh, pos2, vec2,
};

// ---------------------------------------------------------------------------
// Couleurs (converties depuis les valeurs oklch du design)
// ---------------------------------------------------------------------------
pub mod col {
    use eframe::egui::Color32;
    pub const BG: Color32 = Color32::from_rgb(0x0b, 0x0d, 0x10);
    pub const TEXT: Color32 = Color32::from_rgb(0xee, 0xf0, 0xf3);
    pub const TEXT2: Color32 = Color32::from_rgb(0xc9, 0xce, 0xd6);
    pub const NAV: Color32 = Color32::from_rgb(0xb8, 0xbe, 0xc7);
    pub const MUTED: Color32 = Color32::from_rgb(0xa3, 0xa9, 0xb3);
    pub const DIM: Color32 = Color32::from_rgb(0x7f, 0x86, 0x90);
    pub const LOGTXT: Color32 = Color32::from_rgb(0xd5, 0xd9, 0xdf);
    pub const GREY_DOT: Color32 = Color32::from_rgb(0x5a, 0x60, 0x69);
    pub const ON: Color32 = Color32::from_rgb(104, 224, 153);
    pub const ON_TEXT: Color32 = Color32::from_rgb(134, 234, 171);
    pub const ON_DARK: Color32 = Color32::from_rgb(0x06, 0x14, 0x0c);
    pub const AMBER: Color32 = Color32::from_rgb(249, 182, 79);
    pub const AMBER_HOVER: Color32 = Color32::from_rgb(255, 204, 121);
    pub const AMBER_ICON: Color32 = Color32::from_rgb(255, 192, 90);
    pub const RED: Color32 = Color32::from_rgb(249, 119, 112);
    pub const LED_OFF: Color32 = Color32::from_rgb(189, 97, 91);
    pub const BLUE: Color32 = Color32::from_rgb(120, 208, 255);
    pub const BLUE_HOVER: Color32 = Color32::from_rgb(156, 226, 255);
    pub const CMD_TEXT: Color32 = Color32::from_rgb(168, 242, 193);
    pub const NET_TEXT: Color32 = Color32::from_rgb(177, 230, 255);
    pub const SCR1: Color32 = Color32::from_rgb(9, 89, 125);
    pub const SCR2: Color32 = Color32::from_rgb(22, 38, 68);
    pub const SCR3: Color32 = Color32::from_rgb(10, 17, 31);
    pub const GLOW: Color32 = Color32::from_rgb(27, 138, 189);
    pub const BLOB1: Color32 = Color32::from_rgb(0, 93, 132);
    pub const BLOB2: Color32 = Color32::from_rgb(23, 101, 60);
    pub const BLOB3: Color32 = Color32::from_rgb(64, 66, 114);
    pub const LOGO1: Color32 = Color32::from_rgb(104, 224, 153);
    pub const LOGO2: Color32 = Color32::from_rgb(0, 182, 190);
    pub const CLOSE_RED: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);
}

/// Blanc translucide (équivalent `rgba(255,255,255,a)`).
pub fn white(a: f32) -> Color32 {
    Color32::from_white_alpha((a * 255.0).round() as u8)
}
/// Noir translucide.
pub fn black(a: f32) -> Color32 {
    Color32::from_black_alpha((a * 255.0).round() as u8)
}
/// Couleur avec opacité (équivalent `oklch(... / a)`).
pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
}
pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8)
}

// ---------------------------------------------------------------------------
// Icônes (Segoe Fluent Icons, police système de Windows 11)
// ---------------------------------------------------------------------------
pub mod ic {
    pub const POWER: char = '\u{E7E8}';
    pub const REFRESH: char = '\u{E72C}';
    pub const MONITOR: char = '\u{E7F4}';
    pub const HOME: char = '\u{E80F}';
    pub const SETTINGS: char = '\u{E713}';
    pub const DOC: char = '\u{E8A5}';
    pub const SEND: char = '\u{E724}';
    pub const COPY: char = '\u{E8C8}';
    pub const DELETE: char = '\u{E74D}';
    pub const MIN: char = '\u{E921}';
    pub const MAX: char = '\u{E922}';
    pub const RESTORE: char = '\u{E923}';
    pub const CLOSE: char = '\u{E8BB}';
    pub const CHECK_CIRCLE: char = '\u{E930}';
    pub const BOLT: char = '\u{E945}';
    pub const MOON: char = '\u{E708}';
    pub const SHIELD: char = '\u{EA18}';
    pub const PC: char = '\u{E977}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const TUNE: char = '\u{E9E9}';
    pub const OPEN: char = '\u{E8A7}';
    pub const FORWARD: char = '\u{E72A}';
    pub const GRID: char = '\u{F0E2}';
    pub const TREE: char = '\u{E8FD}';
    pub const ROCKET: char = '\u{F3B1}';
    pub const NO_DISPLAY: char = '\u{EA14}';
    pub const LINK: char = '\u{E71B}';
}

// ---------------------------------------------------------------------------
// Polices
// ---------------------------------------------------------------------------
pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn load_font(defs: &mut egui::FontDefinitions, name: &str, files: &[&str]) -> bool {
    for f in files {
        if let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{f}")) {
            defs.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
            return true;
        }
    }
    false
}

pub fn setup(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let has_ui = load_font(&mut defs, "ui", &["segoeui.ttf"]);
    let has_semi = load_font(&mut defs, "ui-semi", &["seguisb.ttf", "segoeuib.ttf"]);
    let has_mono = load_font(&mut defs, "ui-mono", &["CascadiaMono.ttf", "consola.ttf"]);
    let has_icons = load_font(&mut defs, "ui-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let fallback: Vec<String> = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut prop = Vec::new();
    if has_ui {
        prop.push("ui".to_string());
    }
    if has_icons {
        prop.push("ui-icons".to_string());
    }
    prop.extend(fallback.iter().cloned());
    let mut semi = Vec::new();
    if has_semi {
        semi.push("ui-semi".to_string());
    }
    semi.extend(prop.iter().cloned());
    let mut mono_f = Vec::new();
    if has_mono {
        mono_f.push("ui-mono".to_string());
    }
    if has_icons {
        mono_f.push("ui-icons".to_string());
    }
    mono_f.extend(defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
    let mut icons = Vec::new();
    if has_icons {
        icons.push("ui-icons".to_string());
    }
    icons.extend(fallback);

    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(FontFamily::Name("semibold".into()), semi);
    defs.families.insert(FontFamily::Monospace, mono_f);
    defs.families.insert(FontFamily::Name("icons".into()), icons);
    ctx.set_fonts(defs);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = col::BG;
    visuals.window_fill = col::BG;
    visuals.extreme_bg_color = black(0.3);
    visuals.override_text_color = Some(col::TEXT);
    visuals.selection.bg_fill = alpha(col::BLUE, 0.35);
    visuals.selection.stroke = Stroke::new(1.0, col::BLUE);
    visuals.text_cursor.stroke = Stroke::new(1.5, col::BLUE);
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(0.0, 0.0);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
    });
}

// ---------------------------------------------------------------------------
// Dessin
// ---------------------------------------------------------------------------
pub fn galley(p: &Painter, text: impl Into<String>, font: FontId, color: Color32, wrap: f32) -> Arc<Galley> {
    p.layout(text.into(), font, color, wrap)
}

pub fn text(p: &Painter, pos: Pos2, anchor: Align2, text: impl ToString, font: FontId, color: Color32) -> Rect {
    p.text(pos, anchor, text, font, color)
}

pub fn text_width(p: &Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
}

/// Rectangle arrondi avec fond et bordure (bordure intérieure de 1 px).
pub fn rounded(p: &Painter, rect: Rect, r: f32, fill: Color32, border: Color32) {
    p.rect(rect, CornerRadius::same(r as u8), fill, Stroke::new(1.0, border), StrokeKind::Inside);
}

/// Carte « verre » du design.
pub fn card(p: &Painter, rect: Rect) {
    rounded(p, rect, 18.0, white(0.035), white(0.08));
}
/// Carte sombre (aperçu de requête, journal).
pub fn dark_card(p: &Painter, rect: Rect) {
    rounded(p, rect, 18.0, black(0.28), white(0.08));
}

pub fn hline(p: &Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.line_segment([pos2(x0, y + 0.5), pos2(x1, y + 0.5)], Stroke::new(1.0, color));
}

pub fn dot(p: &Painter, center: Pos2, color: Color32, glow: bool) {
    if glow {
        for (r, a) in [(7.0, 0.10), (5.5, 0.18), (4.5, 0.28)] {
            p.circle_filled(center, r, alpha(color, a));
        }
    }
    p.circle_filled(center, 3.5, color);
}

/// Bordure en pointillés (approximation sans coins arrondis).
pub fn dashed_rect(p: &Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(0.5);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(Shape::dashed_line(&pts, Stroke::new(1.0, color), 3.0, 3.0));
}

pub fn spinner(p: &Painter, center: Pos2, radius: f32, time: f64) {
    p.circle_stroke(center, radius, Stroke::new(2.0, white(0.25)));
    let start = (time * std::f64::consts::TAU / 0.7) as f32;
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let a = start + i as f32 / 16.0 * std::f32::consts::FRAC_PI_2;
            center + vec2(a.cos(), a.sin()) * radius
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(2.0, Color32::WHITE)));
}

fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    y.copysign(x)
}

/// Halo coloré flou (disque flouté), pour le fond « verre ».
pub fn blob(p: &Painter, center: Pos2, radius: f32, blur: f32, color: Color32, opacity: f32) {
    let rings = 28;
    let segs = 64;
    let max_r = radius + blur * 1.6;
    let mut mesh = Mesh::default();
    let a_at = |d: f32| opacity * 0.5 * (1.0 - erf((d - radius) / (blur * 0.75)));
    mesh.colored_vertex(center, alpha(color, a_at(0.0)));
    for ri in 1..=rings {
        let d = max_r * ri as f32 / rings as f32;
        let c = alpha(color, a_at(d));
        for si in 0..segs {
            let a = si as f32 / segs as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + vec2(a.cos(), a.sin()) * d, c);
        }
    }
    for si in 0..segs as u32 {
        let n = (si + 1) % segs as u32;
        mesh.add_triangle(0, 1 + si, 1 + n);
    }
    for ri in 0..(rings - 1) as u32 {
        let base = 1 + ri * segs as u32;
        let next = base + segs as u32;
        for si in 0..segs as u32 {
            let n = (si + 1) % segs as u32;
            mesh.add_triangle(base + si, base + n, next + si);
            mesh.add_triangle(base + n, next + n, next + si);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Contour d'un rectangle arrondi, avec des points intermédiaires sur les côtés
/// (pour que les dégradés soient interpolés correctement).
fn rounded_path(rect: Rect, r: f32) -> Vec<Pos2> {
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let seg = 6;
    let edge = 8;
    let corners = [
        (pos2(rect.left() + r, rect.top() + r), 180.0f32),
        (pos2(rect.right() - r, rect.top() + r), 270.0),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    let mut pts = Vec::new();
    for (i, (c, a0)) in corners.iter().enumerate() {
        for k in 0..=seg {
            let a = (a0 + 90.0 * k as f32 / seg as f32).to_radians();
            pts.push(*c + vec2(a.cos(), a.sin()) * r);
        }
        // Côté jusqu'au coin suivant
        let (nc, na) = corners[(i + 1) % 4];
        let from = *c + vec2((a0 + 90.0).to_radians().cos(), (a0 + 90.0).to_radians().sin()) * r;
        let to = nc + vec2(na.to_radians().cos(), na.to_radians().sin()) * r;
        for k in 1..edge {
            pts.push(from + (to - from) * (k as f32 / edge as f32));
        }
    }
    pts
}

/// Rectangle arrondi rempli avec une couleur calculée en chaque point (dégradés).
pub fn shaded_rounded(p: &Painter, rect: Rect, r: f32, color_at: impl Fn(Pos2) -> Color32) {
    let path = rounded_path(rect, r);
    let c = rect.center();
    let rings = 6;
    let n = path.len() as u32;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, color_at(c));
    for ri in 1..=rings {
        let t = ri as f32 / rings as f32;
        for pt in &path {
            let q = c + (*pt - c) * t;
            mesh.colored_vertex(q, color_at(q));
        }
    }
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    for ri in 0..(rings - 1) as u32 {
        let a = 1 + ri * n;
        let b = a + n;
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.add_triangle(a + i, a + j, b + i);
            mesh.add_triangle(a + j, b + j, b + i);
        }
    }
    p.add(Shape::mesh(mesh));
}

// ---------------------------------------------------------------------------
// Composants interactifs
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
pub struct BtnStyle {
    pub fill: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub radius: f32,
    pub font: f32,
    pub icon: f32,
    pub semibold: bool,
}

impl BtnStyle {
    /// Bouton secondaire : `rgba(255,255,255,.06)` + bordure `.08`.
    pub fn secondary() -> Self {
        Self { fill: white(0.06), hover: white(0.10), border: white(0.08), text: col::TEXT, radius: 10.0, font: 13.0, icon: 16.0, semibold: false }
    }
    pub fn ghost(text: Color32) -> Self {
        Self { fill: Color32::TRANSPARENT, hover: white(0.07), border: Color32::TRANSPARENT, text, radius: 9.0, font: 13.0, icon: 16.0, semibold: false }
    }
    pub fn solid(fill: Color32, hover: Color32, text: Color32) -> Self {
        Self { fill, hover, border: Color32::TRANSPARENT, text, radius: 10.0, font: 13.0, icon: 16.0, semibold: true }
    }
    pub fn r(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    pub fn size(mut self, font: f32, icon: f32) -> Self {
        self.font = font;
        self.icon = icon;
        self
    }
}

pub fn content_width(p: &Painter, icon_c: Option<char>, label: &str, st: &BtnStyle, trailing: Option<char>) -> f32 {
    let f = if st.semibold { semibold(st.font) } else { regular(st.font) };
    let mut w = text_width(p, label, f);
    if icon_c.is_some() {
        w += st.icon + 6.0;
    }
    if trailing.is_some() {
        w += st.icon + 6.0;
    }
    w
}

/// Bouton dessiné dans `rect` : icône facultative + libellé, centrés.
pub fn button(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, icon_c: Option<char>, label: &str, st: BtnStyle, enabled: bool) -> Response {
    button_ex(ui, rect, id, icon_c, label, st, enabled, None)
}

#[allow(clippy::too_many_arguments)]
pub fn button_ex(
    ui: &mut Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon_c: Option<char>,
    label: &str,
    st: BtnStyle,
    enabled: bool,
    trailing: Option<char>,
) -> Response {
    let resp = ui.interact(rect, egui::Id::unique(id), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter().clone();
    let mut p = p.with_clip_rect(rect.expand(2.0));
    if !enabled {
        p.multiply_opacity(0.4);
    }
    let fill = if enabled && resp.hovered() { st.hover } else { st.fill };
    rounded(&p, rect, st.radius, fill, st.border);
    let w = content_width(&p, icon_c, label, &st, trailing);
    let mut x = rect.center().x - w / 2.0;
    let cy = rect.center().y;
    if let Some(c) = icon_c {
        text(&p, pos2(x, cy), Align2::LEFT_CENTER, c, icon(st.icon), st.text);
        x += st.icon + 6.0;
    }
    let f = if st.semibold { semibold(st.font) } else { regular(st.font) };
    let r = text(&p, pos2(x, cy), Align2::LEFT_CENTER, label, f, st.text);
    if let Some(c) = trailing {
        text(&p, pos2(r.right() + 6.0, cy), Align2::LEFT_CENTER, c, icon(st.icon * 0.85), st.text);
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Interrupteur 38×22 du design (animé).
pub fn toggle(ui: &Ui, track: Rect, on: bool, id: egui::Id) {
    let t = ui.ctx().animate_bool_with_time(id, on, 0.2);
    let p = ui.painter();
    let bg = lerp_color(white(0.12), col::ON, t);
    p.rect_filled(track, CornerRadius::same(11), bg);
    let x = egui::lerp(track.left() + 11.0..=track.right() - 11.0, t);
    let knob = lerp_color(col::TEXT2, col::ON_DARK, t);
    p.circle_filled(pos2(x, track.center().y), 8.0, knob);
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Stepper « – valeur + ». Retourne -1, 0 ou +1.
pub fn stepper(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug + Copy, value: &str) -> i32 {
    let p = ui.painter().clone();
    rounded(&p, rect, 9.0, black(0.25), white(0.07));
    let minus = Rect::from_min_size(rect.min, vec2(28.0, rect.height()));
    let plus = Rect::from_min_size(pos2(rect.right() - 28.0, rect.top()), vec2(28.0, rect.height()));
    let rm = ui.interact(minus, egui::Id::unique((id, "dec")), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let rp = ui.interact(plus, egui::Id::unique((id, "inc")), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let c = |r: &Response| if r.hovered() { Color32::WHITE } else { col::TEXT2 };
    // Traits dessinés (le « – » et le « + » de la police d'icônes sont trop fins).
    let s = |r: &Response| Stroke::new(1.4, c(r));
    let mc = minus.center();
    p.line_segment([mc - vec2(4.5, 0.0), mc + vec2(4.5, 0.0)], s(&rm));
    let pc = plus.center();
    p.line_segment([pc - vec2(4.5, 0.0), pc + vec2(4.5, 0.0)], s(&rp));
    p.line_segment([pc - vec2(0.0, 4.5), pc + vec2(0.0, 4.5)], s(&rp));
    text(&p, rect.center(), Align2::CENTER_CENTER, value, mono(12.5), col::TEXT);
    if rm.clicked() {
        -1
    } else if rp.clicked() {
        1
    } else {
        0
    }
}

/// Onglets segmentés (fond `.05`, onglet actif `.12`). Retourne l'index cliqué.
pub fn segmented(ui: &mut Ui, right_top: Pos2, id: &str, labels: &[&str], active: usize, font: FontId, h: f32, pad: f32) -> (Rect, Option<usize>) {
    let p = ui.painter().clone();
    let widths: Vec<f32> = labels.iter().map(|l| text_width(&p, l, font.clone()) + pad * 2.0).collect();
    let total = widths.iter().sum::<f32>() + 3.0 * (labels.len() as f32 + 1.0);
    let outer = Rect::from_min_size(pos2(right_top.x - total, right_top.y), vec2(total, h + 6.0));
    rounded(&p, outer, 12.0, white(0.05), white(0.08));
    let mut x = outer.left() + 3.0;
    let mut clicked = None;
    for (i, (l, w)) in labels.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + 3.0), vec2(*w, h));
        let resp = ui.interact(r, egui::Id::unique((id, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if i == active {
            p.rect_filled(r, CornerRadius::same(9), white(0.12));
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(9), white(0.05));
        }
        text(&p, r.center(), Align2::CENTER_CENTER, l, font.clone(), if i == active { Color32::WHITE } else { col::MUTED });
        if resp.clicked() {
            clicked = Some(i);
        }
        x += w + 3.0;
    }
    (outer, clicked)
}
