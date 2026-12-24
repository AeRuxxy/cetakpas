//! Warna, huruf, dan kontrol. Arah desainnya ada di DESIGN.md.
use crate::lang::tr;
use eframe::egui::*;

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub struct Pal {
    pub stage: Color32,
    /// Latar aplikasi.
    pub panel: Color32,
    /// Kartu, dialog, dan isi kotak isian.
    pub raised: Color32,
    /// Isi tombol sekunder dan jalur pilihan berderet.
    pub control: Color32,
    pub hover: Color32,
    pub active: Color32,
    /// Pilihan yang sedang terpilih.
    pub picked: Color32,
    /// Jalur cekung: pilihan berderet dan kaca di gambar scanner.
    pub track: Color32,
    pub disabled: Color32,
    pub line: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub border_off: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_active: Color32,
    pub accent_subtle: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub warn_ink: Color32,
    pub err: Color32,
    pub err_ink: Color32,
    /// Tinta di batang sisa tinta: sian, magenta, kuning.
    pub cmy: [Color32; 3],
    shadow: u8,
}

/// Juga dipakai untuk semua yang digambar di atas kertas, karena kertas selalu putih.
pub const LIGHT: Pal = Pal {
    stage: c(0xDFE3E9),
    panel: c(0xF1F3F6),
    raised: c(0xFFFFFF),
    control: c(0xE6EAF0),
    hover: c(0xDBE1EA),
    active: c(0xCDD5E1),
    picked: c(0xFFFFFF),
    track: c(0xE6EAF0),
    disabled: c(0xE9ECF1),
    line: c(0xDDE1E8),
    border: c(0x757C87),
    border_strong: c(0x4F5661),
    border_off: c(0xC5CBD4),
    text: c(0x171B21),
    text2: c(0x414853),
    muted: c(0x555D69),
    accent: c(0x1D5BBF),
    accent_hover: c(0x184C9F),
    accent_active: c(0x133D80),
    accent_subtle: c(0xDFE9FA),
    ok: c(0x186A3B),
    warn: c(0xC94B0C),
    warn_bg: c(0xFFF1E0),
    warn_ink: c(0x9E3B00),
    err: c(0xC93B3B),
    err_ink: c(0xA81C1C),
    // kuningnya sengaja tua: kuning terang tidak terlihat di jalur terang
    cmy: [c(0x007C99), c(0xC2187A), c(0x8F6E00)],
    shadow: 50,
};

/// Makin tinggi letaknya makin terang: panggung, latar, kartu, lalu kontrol.
pub const DARK: Pal = Pal {
    stage: c(0x0F1217),
    panel: c(0x14171D),
    raised: c(0x1C212B),
    control: c(0x262C38),
    hover: c(0x303847),
    active: c(0x3B4455),
    picked: c(0x2C3443),
    track: c(0x12151B),
    disabled: c(0x1F242E),
    line: c(0x2A313D),
    border: c(0x717B8B),
    border_strong: c(0xA3ADBB),
    border_off: c(0x3E4756),
    text: c(0xF2F4F8),
    text2: c(0xB8C0CC),
    muted: c(0x9AA4B2),
    accent: c(0x2B6FD6),
    accent_hover: c(0x255FBA),
    accent_active: c(0x1E4F9C),
    accent_subtle: c(0x1A2A47),
    ok: c(0x4EC47B),
    warn: c(0xF08A3E),
    warn_bg: c(0x332414),
    warn_ink: c(0xFFB273),
    err: c(0xF06A6A),
    err_ink: c(0xFF9999),
    cmy: [c(0x22B8D6), c(0xE6609F), c(0xE8C23A)],
    shadow: 110,
};

/// Sudut kontrol dan sudut kartu. Kertas selalu 0.
pub const R: u8 = 6;
pub const CARD_R: u8 = 10;

pub fn pal(ui: &Ui) -> &'static Pal {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn pal_of(ctx: &Context) -> &'static Pal {
    if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT }
}

impl Pal {
    /// Satu-satunya bayangan: kertas, daftar pilihan, dan dialog.
    pub fn shadow(&self) -> Shadow {
        Shadow { offset: [0, 3], blur: 14, spread: 0, color: Color32::from_black_alpha(self.shadow) }
    }
}

pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
pub fn reg(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Angka ukuran dan persen: lebarnya tetap, jadi tidak bergeser saat berubah.
pub fn num(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn install(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let base = f.families[&FontFamily::Proportional].clone();
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut semi_list = vec![];
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-semi", "seguisb.ttf")] {
        if let Ok(b) = std::fs::read(format!("{win}\\Fonts\\{file}")) {
            f.font_data.insert(name.into(), std::sync::Arc::new(FontData::from_owned(b)));
            if name == "segoe" {
                f.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, name.into());
            } else {
                semi_list.push(name.to_string());
            }
        }
    }
    if let Ok(b) = std::fs::read(format!("{win}\\Fonts\\consola.ttf")) {
        // Consolas duduk lebih tinggi daripada Segoe UI di sebelahnya
        let tweak = FontTweak { y_offset_factor: 0.15, ..Default::default() };
        f.font_data.insert("consolas".into(), std::sync::Arc::new(FontData::from_owned(b).tweak(tweak)));
        f.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "consolas".into());
    }
    semi_list.extend(base);
    f.families.insert(FontFamily::Name("semi".into()), semi_list);
    ctx.set_fonts(f);
    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |s| {
            for t in [TextStyle::Body, TextStyle::Button] {
                s.text_styles.insert(t, reg(14.0));
            }
            s.text_styles.insert(TextStyle::Small, reg(12.5));
            s.spacing.item_spacing = vec2(8.0, 8.0);
            s.spacing.interact_size.y = 36.0;
            s.spacing.button_padding = vec2(10.0, 4.0);
            let v = &mut s.visuals;
            // kontrol terkunci tetap harus terbaca
            v.disabled_alpha = 0.9;
            v.override_text_color = Some(p.text);
            v.panel_fill = p.panel;
            v.window_fill = p.raised;
            v.window_corner_radius = CornerRadius::same(CARD_R);
            v.window_stroke = Stroke::new(1.0, p.line);
            v.extreme_bg_color = p.raised;
            v.popup_shadow = p.shadow();
            v.menu_corner_radius = CornerRadius::same(R);
            v.selection.bg_fill = p.accent_subtle;
            v.selection.stroke = Stroke::new(1.5, p.accent);
            let w = &mut v.widgets;
            for (x, fill, line) in [
                (&mut w.noninteractive, p.panel, p.line),
                (&mut w.inactive, p.raised, p.border),
                (&mut w.hovered, p.hover, p.border_strong),
                (&mut w.active, p.raised, p.accent),
                (&mut w.open, p.raised, p.accent),
            ] {
                x.bg_fill = fill;
                x.weak_bg_fill = fill;
                x.bg_stroke = Stroke::new(1.0, line);
                x.fg_stroke = Stroke::new(1.0, p.text);
                x.corner_radius = CornerRadius::same(R);
                x.expansion = 0.0;
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Plain,
    /// Tanpa garis dan isi sampai disentuh; untuk tindakan sekunder.
    Ghost,
    Picked,
}

#[derive(Clone, Copy)]
pub enum Icon {
    Left,
    Right,
    Down,
    Up,
    Minus,
    Plus,
    Cross,
}

pub fn button(ui: &mut Ui, text: &str, w: f32, h: f32, kind: Kind, enabled: bool) -> Response {
    control(ui, text, None, w, h, kind, enabled)
}

/// Tombol 34 x 34 bergambar; `name` dibaca pembaca layar dan muncul sebagai petunjuk.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool) -> Response {
    control(ui, name, Some(icon), 34.0, 34.0, Kind::Ghost, enabled).on_hover_text(name)
}

fn control(ui: &mut Ui, text: &str, icon: Option<Icon>, w: f32, h: f32, kind: Kind, enabled: bool) -> Response {
    let c = pal(ui);
    let font = match kind {
        Kind::Primary => semi(14.0),
        Kind::Picked if h < 32.0 => semi(13.0),
        Kind::Picked => semi(14.0),
        _ if h < 32.0 => reg(13.0),
        _ => reg(14.0),
    };
    let on = enabled && ui.is_enabled();
    let galley = ui.painter().layout_no_wrap(text.into(), font, Color32::PLACEHOLDER);
    let pad = if kind == Kind::Primary { 20.0 } else { 14.0 };
    let size = vec2(if w > 0.0 { w } else { galley.size().x + pad * 2.0 }, h);
    let (rect, resp) = ui.allocate_exact_size(size, if on { Sense::click() } else { Sense::hover() });
    let down = resp.is_pointer_button_down_on() && on;
    // hanya warna yang memudar; tidak ada yang bergerak
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && on, FADE);
    let pick = |n: Color32, h: Color32, a| if down { a } else { n.lerp_to_gamma(h, t) };
    let none = Color32::TRANSPARENT;
    let (fill, line, ink) = match kind {
        Kind::Ghost if !on => (none, none, c.muted),
        Kind::Picked if !on => (c.disabled, c.border_off, c.muted),
        Kind::Primary if !on => (c.control, none, c.muted),
        _ if !on => (c.disabled, none, c.muted),
        Kind::Primary => (pick(c.accent, c.accent_hover, c.accent_active), none, Color32::WHITE),
        Kind::Plain => (pick(c.control, c.hover, c.active), none, c.text),
        Kind::Ghost => (pick(none, c.hover, c.active), none, c.text),
        Kind::Picked => (c.picked, c.border, c.text),
    };
    let radius = if h < 32.0 { R - 2 } else { R };
    let p = ui.painter();
    p.rect(rect, radius, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    match icon {
        Some(i) => draw(p, i, rect.center(), ink),
        None => {
            p.galley(rect.center() - galley.size() / 2.0, galley, ink);
        }
    }
    if resp.has_focus() {
        focus_ring(ui, rect, radius);
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Button, on, kind == Kind::Picked, text));
    if on { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Lama pudar warna saat disentuh, detik.
pub const FADE: f32 = 0.12;

pub fn focus_ring(ui: &Ui, rect: Rect, radius: u8) {
    let c = pal(ui);
    let color = if ui.visuals().dark_mode { c.text } else { c.accent };
    ui.painter().rect_stroke(rect.expand(1.0), radius + 1, Stroke::new(2.0, color), StrokeKind::Outside);
}

/// Tulisan di tengah dengan panah sebelum dan sesudahnya; `at` berpindah di antara `n` halaman.
pub fn pager(ui: &mut Ui, text: String, at: &mut usize, n: usize, on: bool) {
    let w = ui.painter().layout_no_wrap(text.clone(), reg(14.0), Color32::PLACEHOLDER).size().x + 56.0 + 24.0;
    ui.horizontal(|ui| {
        ui.set_height(36.0);
        ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
        if icon_button(ui, Icon::Left, tr("Previous page", "Halaman sebelumnya"), on && *at > 0).clicked() {
            *at -= 1;
        }
        ui.label(text);
        if icon_button(ui, Icon::Right, tr("Next page", "Halaman berikutnya"), on && *at + 1 < n).clicked() {
            *at += 1;
        }
    });
}

pub fn draw(p: &Painter, icon: Icon, o: Pos2, color: Color32) {
    let s = Stroke::new(1.5, color);
    let lines: &[&[(f32, f32)]] = match icon {
        Icon::Left => &[&[(2.0, -4.5), (-2.5, 0.0), (2.0, 4.5)]],
        Icon::Right => &[&[(-2.0, -4.5), (2.5, 0.0), (-2.0, 4.5)]],
        Icon::Down => &[&[(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]],
        Icon::Up => &[&[(-4.0, 2.0), (0.0, -2.0), (4.0, 2.0)]],
        Icon::Minus => &[&[(-4.5, 0.0), (4.5, 0.0)]],
        Icon::Cross => &[&[(-3.5, -3.5), (3.5, 3.5)], &[(-3.5, 3.5), (3.5, -3.5)]],
        Icon::Plus => &[&[(-4.5, 0.0), (4.5, 0.0)], &[(0.0, -4.5), (0.0, 4.5)]],
    };
    for l in lines {
        p.line(l.iter().map(|q| o + vec2(q.0, q.1)).collect(), s);
    }
}

/// Kotak pilihan dengan panah yang seragam.
pub fn dropdown(id: &str, w: f32, shown: String) -> ComboBox<'static> {
    ComboBox::from_id_salt(id).truncate().width(w).height(340.0).selected_text(shown).icon(|ui, r, _, _| draw(ui.painter(), Icon::Down, r.center(), pal(ui).text2))
}

/// Pilihan berderet selebar `w`, dibagi menurut panjang tulisan; true kalau berubah.
/// `group` ikut dibacakan pembaca layar, misalnya "Kualitas: Normal".
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, group: &str, w: f32, cur: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    let wide: Vec<f32> = items.iter().map(|i| ui.painter().layout_no_wrap(i.1.into(), semi(13.0), Color32::PLACEHOLDER).size().x).collect();
    let spare = (w - 6.0 - wide.iter().sum::<f32>()) / items.len() as f32;
    Frame::new().fill(pal(ui).track).corner_radius(R).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 30.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for ((v, text), x) in items.iter().zip(&wide) {
                let on = *cur == *v;
                let r = button(ui, text, x + spare, 30.0, if on { Kind::Picked } else { Kind::Ghost }, true);
                name(&r, &format!("{group}: {text}"));
                if r.clicked() && !on {
                    *cur = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Nama untuk pembaca layar.
pub fn name(r: &Response, text: &str) {
    r.ctx.accesskit_node_builder(r.id, |b| b.set_label(text));
}

pub fn label(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(text).font(font).color(color)).truncate())
}

/// 182.0 -> "182", 12.7 -> "12.7" atau "12,7"
pub fn mm(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}").replace('.', tr(".", ",")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let f = |v: u8| { let v = v as f32 / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b()) + 0.05
        };
        let (a, b) = (l(a), l(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn kontras_kedua_tema() {
        for (n, p) in [("terang", &LIGHT), ("gelap", &DARK)] {
            for bg in [p.panel, p.stage, p.raised, p.control, p.hover, p.active, p.picked, p.track, p.accent_subtle] {
                assert!(ratio(p.text, bg) >= 4.5 && ratio(p.text2, bg) >= 4.5, "{n} teks di {bg:?}");
            }
            let [cyan, magenta, yellow] = p.cmy;
            for (a, b, min) in [
                (p.muted, p.panel, 4.5), (p.muted, p.raised, 4.5), (p.muted, p.disabled, 4.5), (p.muted, p.control, 4.5),
                (p.ok, p.panel, 4.5), (p.warn_ink, p.panel, 4.5), (p.warn_ink, p.raised, 4.5), (p.warn_ink, p.hover, 4.5), (p.warn_ink, p.control, 4.5), (p.warn_ink, p.warn_bg, 4.5), (p.warn_ink, p.stage, 4.5),
                (p.err_ink, p.panel, 4.5), (p.err_ink, p.raised, 4.5),
                (Color32::WHITE, p.accent, 4.5), (Color32::WHITE, p.accent_hover, 4.5), (Color32::WHITE, p.accent_active, 4.5),
                (p.border, p.panel, 3.0), (p.border, p.raised, 3.0), (p.border, p.control, 3.0), (p.border, p.track, 3.0), (p.muted, p.track, 4.5), (p.border, p.stage, 2.4), (p.border_strong, p.stage, 3.0),
                (p.accent, p.panel, 3.0), (p.accent, p.raised, 3.0),
                (p.warn, p.panel, 3.0), (p.err, p.panel, 3.0), (p.err, p.raised, 3.0), (p.ok, p.raised, 3.0),
                // batang tinta terhadap jalurnya
                (cyan, p.control, 3.0), (magenta, p.control, 3.0), (yellow, p.control, 3.0), (p.text2, p.control, 3.0), (p.warn, p.control, 3.0),
            ] {
                assert!(ratio(a, b) >= min, "{n} {a:?} di {b:?} = {:.2}", ratio(a, b));
            }
        }
    }
}
