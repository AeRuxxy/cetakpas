//! Warna, huruf, dan kontrol. Arah desainnya ada di DESIGN.md.
use eframe::egui::*;

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub struct Pal {
    pub stage: Color32,
    pub panel: Color32,
    /// Isi kotak isian dan pilihan yang sedang terpilih.
    pub raised: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub active: Color32,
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
    shadow: u8,
}

/// Juga dipakai untuk semua yang digambar di atas kertas, karena kertas selalu putih.
pub const LIGHT: Pal = Pal {
    stage: c(0xD9D9D9),
    panel: c(0xF5F5F5),
    raised: c(0xFFFFFF),
    control: c(0xE8E8E8),
    hover: c(0xDEDEDE),
    active: c(0xCFCFCF),
    disabled: c(0xECECEC),
    line: c(0xD4D4D4),
    border: c(0x787878),
    border_strong: c(0x525252),
    border_off: c(0xC4C4C4),
    text: c(0x181818),
    text2: c(0x424242),
    muted: c(0x595959),
    accent: c(0x0D56A6),
    accent_hover: c(0x0A4687),
    accent_active: c(0x073566),
    accent_subtle: c(0xDCE8F7),
    ok: c(0x186A3B),
    warn: c(0xC94B0C),
    warn_bg: c(0xFFF1E0),
    warn_ink: c(0x9E3B00),
    err: c(0xC93B3B),
    err_ink: c(0xA81C1C),
    shadow: 70,
};

/// Panggung lebih terang dari panel supaya kertas putih tidak menyilaukan.
pub const DARK: Pal = Pal {
    stage: c(0x333333),
    panel: c(0x1E1E1E),
    raised: c(0x3A3A3A),
    control: c(0x2B2B2B),
    hover: c(0x383838),
    active: c(0x424242),
    disabled: c(0x262626),
    line: c(0x383838),
    border: c(0x8C8C8C),
    border_strong: c(0xADADAD),
    border_off: c(0x4A4A4A),
    text: c(0xF0F0F0),
    text2: c(0xCCCCCC),
    muted: c(0xA8A8A8),
    accent: c(0x2474D6),
    accent_hover: c(0x1D64BD),
    accent_active: c(0x164E94),
    accent_subtle: c(0x172B42),
    ok: c(0x4EC47B),
    warn: c(0xF08A3E),
    warn_bg: c(0x332414),
    warn_ink: c(0xFFB273),
    err: c(0xF06A6A),
    err_ink: c(0xFF9999),
    shadow: 130,
};

pub fn pal(ui: &Ui) -> &'static Pal {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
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
    semi_list.extend(base);
    f.families.insert(FontFamily::Name("semi".into()), semi_list);
    ctx.set_fonts(f);
    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |s| {
            for t in [TextStyle::Body, TextStyle::Button] {
                s.text_styles.insert(t, reg(13.0));
            }
            s.text_styles.insert(TextStyle::Small, reg(12.0));
            s.spacing.item_spacing = vec2(8.0, 8.0);
            s.spacing.interact_size.y = 28.0;
            s.spacing.button_padding = vec2(8.0, 4.0);
            let v = &mut s.visuals;
            // kontrol terkunci tetap harus terbaca
            v.disabled_alpha = 0.9;
            v.override_text_color = Some(p.text);
            v.panel_fill = p.panel;
            v.window_fill = p.panel;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.extreme_bg_color = p.raised;
            v.popup_shadow = p.shadow();
            v.menu_corner_radius = CornerRadius::same(6);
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
                x.corner_radius = CornerRadius::same(4);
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
    Minus,
    Plus,
}

pub fn button(ui: &mut Ui, text: &str, w: f32, h: f32, kind: Kind, enabled: bool) -> Response {
    control(ui, text, None, w, h, kind, enabled)
}

/// Tombol 28 x 28 bergambar; `name` dibaca pembaca layar dan muncul sebagai petunjuk.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool) -> Response {
    control(ui, name, Some(icon), 28.0, 28.0, Kind::Ghost, enabled).on_hover_text(name)
}

fn control(ui: &mut Ui, text: &str, icon: Option<Icon>, w: f32, h: f32, kind: Kind, enabled: bool) -> Response {
    let c = pal(ui);
    let font = match kind {
        Kind::Primary if h >= 36.0 => semi(14.0),
        Kind::Plain | Kind::Ghost => reg(13.0),
        _ => semi(13.0),
    };
    let on = enabled && ui.is_enabled();
    let galley = ui.painter().layout_no_wrap(text.into(), font, Color32::PLACEHOLDER);
    let pad = if kind == Kind::Primary { 20.0 } else { 12.0 };
    let size = vec2(if w > 0.0 { w } else { galley.size().x + pad * 2.0 }, h);
    let (rect, resp) = ui.allocate_exact_size(size, if on { Sense::click() } else { Sense::hover() });
    let (hover, down) = (resp.hovered() && on, resp.is_pointer_button_down_on() && on);
    let pick = |n, h, a| if down { a } else if hover { h } else { n };
    let none = Color32::TRANSPARENT;
    let (fill, line, ink) = match kind {
        Kind::Ghost if !on => (none, none, c.muted),
        _ if !on => (c.disabled, c.border_off, c.muted),
        Kind::Primary => (pick(c.accent, c.accent_hover, c.accent_active), none, Color32::WHITE),
        Kind::Plain => (pick(c.raised, c.hover, c.active), pick(c.border, c.border_strong, c.border_strong), c.text),
        Kind::Ghost => (pick(none, c.hover, c.active), none, c.text),
        Kind::Picked => (c.raised, c.border, c.text),
    };
    let p = ui.painter();
    p.rect(rect, 4.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    match icon {
        Some(i) => draw(p, i, rect.center(), ink),
        None => {
            p.galley(rect.center() - galley.size() / 2.0, galley, ink);
        }
    }
    if resp.has_focus() {
        p.rect_stroke(rect.expand(1.0), 5.0, Stroke::new(2.0, if ui.visuals().dark_mode { c.text } else { c.accent }), StrokeKind::Outside);
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Button, on, kind == Kind::Picked, text));
    if on { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

pub fn draw(p: &Painter, icon: Icon, o: Pos2, color: Color32) {
    let s = Stroke::new(1.5, color);
    let lines: &[&[(f32, f32)]] = match icon {
        Icon::Left => &[&[(2.0, -4.5), (-2.5, 0.0), (2.0, 4.5)]],
        Icon::Right => &[&[(-2.0, -4.5), (2.5, 0.0), (-2.0, 4.5)]],
        Icon::Down => &[&[(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]],
        Icon::Minus => &[&[(-4.5, 0.0), (4.5, 0.0)]],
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
    let spare = (w - 4.0 - wide.iter().sum::<f32>()) / items.len() as f32;
    Frame::new().fill(pal(ui).control).corner_radius(5).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 24.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for ((v, text), x) in items.iter().zip(&wide) {
                let on = *cur == *v;
                let r = button(ui, text, x + spare, 24.0, if on { Kind::Picked } else { Kind::Ghost }, true);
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

/// 182.0 -> "182", 12.7 -> "12,7"
pub fn mm(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}").replace('.', ",") }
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
            for bg in [p.panel, p.stage, p.raised, p.control, p.hover, p.accent_subtle] {
                assert!(ratio(p.text, bg) >= 4.5 && ratio(p.text2, bg) >= 4.5, "{n} teks di {bg:?}");
            }
            for (a, b, min) in [
                (p.muted, p.panel, 4.5), (p.muted, p.raised, 4.5), (p.muted, p.disabled, 4.5),
                (p.ok, p.panel, 4.5), (p.warn_ink, p.panel, 4.5), (p.warn_ink, p.hover, 4.5), (p.warn_ink, p.control, 4.5), (p.warn_ink, p.warn_bg, 4.5), (p.warn_ink, p.stage, 4.5), (p.err_ink, p.panel, 4.5),
                (Color32::WHITE, p.accent, 4.5), (Color32::WHITE, p.accent_hover, 4.5),
                (p.border, p.panel, 3.0), (p.border, p.raised, 3.0), (p.border, p.control, 3.0), (p.border, p.stage, 2.4), (p.accent, p.panel, 3.0),
                (p.warn, p.panel, 3.0), (p.err, p.panel, 3.0), (p.border_strong, p.stage, 3.0),
            ] {
                assert!(ratio(a, b) >= min, "{n} {a:?} di {b:?} = {:.2}", ratio(a, b));
            }
        }
    }
}
