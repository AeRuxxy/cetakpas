use crate::{
    doc::Scale,
    ipp::{Caps, Media, Printer},
    scan_view::{Busy, ScanView},
    style::*,
    worker::{self, Check, Msg, Order, Out, Parity, Running, View},
};
use eframe::egui::{self, *};
use std::{
    path::PathBuf,
    sync::{
        atomic::Ordering::Relaxed,
        mpsc::{channel, Receiver, Sender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Menu,
    Print,
    Scan,
}

enum Link {
    Searching,
    Connecting,
    Online(Caps),
    /// Tadinya terhubung, sekarang tidak menjawab; dicoba lagi berkala
    Lost(Caps),
    /// Judul, langkah berikutnya
    Offline(&'static str, &'static str),
}

struct Job {
    run: Running,
    text: String,
    trouble: Option<String>,
    stay: bool,
    flip: Option<(usize, usize, usize, usize)>,
}

pub struct App {
    out: Out,
    rx: Receiver<Msg>,
    viewer: Sender<View>,
    link: Link,
    found: Vec<(String, String)>,
    host: String,
    /// Printer terakhir yang dipakai; kosong = belum pernah
    known: String,
    /// Kapan printer terakhir ditanya, dan apakah jawabannya masih ditunggu
    asked: Instant,
    waiting: bool,
    /// true kalau IP dipilih pengguna sendiri, jadi identitas printer tidak perlu dicocokkan
    chosen: bool,
    show_ip: bool,
    /// Gulir panel setelan ke bawah pada gambar berikutnya
    down: bool,
    ip: String,
    file: Option<(PathBuf, Vec<(f32, f32)>)>,
    media: Media,
    custom: bool,
    cw: String,
    ch: String,
    kind: String,
    theme: ThemePreference,
    scale: Scale,
    range: String,
    parity: Parity,
    copies: usize,
    quality: i32,
    gray: bool,
    duplex: bool,
    page: usize,
    want: Option<(usize, Media, [f32; 4], Scale, bool)>,
    /// Susunan kertas yang sedang diperiksa, halaman yang sudah dimintakan, dan hasil tiap halaman
    setup: Option<(Media, [f32; 4], Scale)>,
    round: u64,
    sent: Vec<usize>,
    checked: Vec<Option<[bool; 4]>>,
    seq: u64,
    tex: Option<TextureHandle>,
    clip: [bool; 4],
    error: Option<String>,
    /// Pesan selesai dan setelan saat itu; hilang begitu setelan berubah
    note: Option<(String, String)>,
    job: Option<Job>,
    mode: Mode,
    scan: ScanView,
}

fn config() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("CetakPas").join("config.txt"))
}

const THEMES: [(ThemePreference, &str); 3] = [(ThemePreference::System, "Ikuti Windows"), (ThemePreference::Light, "Terang"), (ThemePreference::Dark, "Gelap")];

/// Kertas milik pengguna: nama, ukuran, jenis, kualitas.
const PAPERS: [(&str, &str, &str, i32); 3] = [
    ("A4 70 gsm", "iso_a4_210x297mm", "stationery-lightweight", 4),
    ("B5 75 gsm", "jis_b5_182x257mm", "stationery", 4),
    ("A4 glossy", "iso_a4_210x297mm", "photographic-glossy", 5),
];

/// Berkas B5 di kertas B5 dicetak 100% karena marginnya sudah dibuat untuk itu; selain itu dipaskan.
fn paper_scale(i: usize, page: Option<(f32, f32)>) -> Scale {
    let b5 = page.is_none_or(|(w, h)| (w.min(h) - 182.0).abs() < 1.0 && (w.max(h) - 257.0).abs() < 1.0);
    if i == 1 && b5 { Scale::Actual } else { Scale::Fit }
}

/// Ringkasan hasil pemeriksaan untuk halaman yang akan dicetak, dan halaman mana yang terpotong.
fn verdict(pages: &[usize], checked: &[Option<[bool; 4]>]) -> (String, Vec<usize>) {
    let mut p = pages.to_vec();
    p.sort_unstable();
    p.dedup();
    let of = |i: &usize| checked.get(*i).copied().flatten();
    let bad: Vec<usize> = p.iter().copied().filter(|i| of(i).is_some_and(|c| c.contains(&true))).collect();
    let done = p.iter().filter(|i| of(i).is_some()).count();
    let text = if !bad.is_empty() {
        let few = bad.iter().take(4).map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ");
        let more = if bad.len() > 4 { format!(" dan {} lainnya", bad.len() - 4) } else { String::new() };
        format!("halaman {few}{more} terpotong")
    } else if done < p.len() {
        format!("memeriksa {done} dari {} halaman", p.len())
    } else {
        "semua halaman muat".into()
    };
    (text, bad)
}

fn theme_name(t: ThemePreference) -> &'static str {
    THEMES.iter().find(|x| x.0 == t).unwrap().1
}

fn kind_label(k: &str) -> &str {
    match k {
        "stationery" => "HVS biasa",
        "stationery-lightweight" => "HVS tipis",
        "photographic-glossy" => "Foto glossy",
        "com.hp-photographic-inkjet" => "Foto inkjet HP",
        "com.hp-matte-presentation" => "Presentasi matte HP",
        "com.hp-matte-brochure" => "Brosur matte HP",
        "com.hp-matte-inkjet" => "Inkjet matte HP",
        "com.hp-specialty-glossy" => "Glossy khusus HP",
        "com.hp-specialty-glossy-inkjet" => "Inkjet glossy HP",
        other => other,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        install(&cc.egui_ctx);
        let (tx, rx) = channel();
        let out = Out(tx, cc.egui_ctx.clone());
        let saved = config().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let mut saved = saved.lines().map(str::to_string);
        let mut next = || saved.next().unwrap_or_default();
        let (host, known, key, theme) = (next(), next(), next(), next());
        let theme = THEMES.iter().find(|t| t.1 == theme).map_or(ThemePreference::System, |t| t.0);
        cc.egui_ctx.set_theme(theme);
        let mut a = App {
            viewer: worker::viewer(out.clone()),
            out,
            rx,
            link: Link::Searching,
            found: vec![],
            ip: host.clone(),
            host,
            known,
            asked: Instant::now(),
            waiting: false,
            chosen: false,
            show_ip: false,
            down: false,
            file: None,
            media: Media::known(&key).or(Media::known("iso_a4_210x297mm")).unwrap(),
            custom: false,
            cw: "182".into(),
            ch: "257".into(),
            kind: "stationery".into(),
            theme,
            scale: Scale::Actual,
            range: String::new(),
            parity: Parity::All,
            copies: 1,
            quality: 4,
            gray: false,
            duplex: false,
            page: 0,
            want: None,
            setup: None,
            round: 0,
            sent: vec![],
            checked: vec![],
            seq: 0,
            tex: None,
            clip: [false; 4],
            error: None,
            note: None,
            job: None,
            mode: Mode::Menu,
            scan: ScanView::new(),
        };
        if a.host.is_empty() { a.search() } else { a.connect(a.host.clone(), false) }
        if let Some(p) = std::env::args_os().nth(1) {
            a.open(p.into());
        }
        a
    }

    fn search(&mut self) {
        self.link = Link::Searching;
        worker::discover(self.out.clone());
    }

    fn connect(&mut self, host: String, chosen: bool) {
        self.chosen = chosen;
        self.host = host.clone();
        self.link = Link::Connecting;
        worker::connect(host, self.out.clone());
    }

    /// Tidak sedang mencetak atau memindai
    fn idle(&self) -> bool {
        self.job.is_none() && self.scan.busy.is_none()
    }

    fn go(&mut self, mode: Mode) {
        self.mode = mode;
        self.error = None;
        self.note = None;
        self.retitle();
    }

    /// Nama berkas hanya disebut di layar cetak.
    fn retitle(&self) {
        let file = self.file.as_ref().filter(|_| self.mode == Mode::Print).and_then(|f| f.0.file_name());
        let title = file.map_or("CetakPas".into(), |n| format!("CetakPas - {}", n.to_string_lossy()));
        self.out.1.send_viewport_cmd(ViewportCommand::Title(title));
    }

    fn start_scan(&mut self, replace: Option<usize>) {
        if !self.idle() || !matches!(self.link, Link::Online(_)) {
            return;
        }
        self.error = None;
        let cancel = worker::scan(self.host.clone(), self.scan.setup(), self.out.clone());
        self.scan.busy = Some(Busy { cancel, replace, stay: false });
    }

    fn open(&mut self, p: PathBuf) {
        self.go(Mode::Print);
        let _ = self.viewer.send(View::Open(p));
    }

    fn pick(&mut self) {
        // dialog Windows punya putaran pesannya sendiri, jadi aman dipanggil di sini
        if let Some(p) = rfd::FileDialog::new().set_title("Pilih berkas untuk dicetak").add_filter("Dokumen dan gambar", &["pdf", "png", "jpg", "jpeg"]).pick_file() {
            self.open(p);
        }
    }

    fn caps(&self) -> Option<&Caps> {
        if let Link::Online(c) | Link::Lost(c) = &self.link { Some(c) } else { None }
    }

    /// Tanya kabar printer berkala, supaya "Siap" dan sisa tinta tidak basi.
    fn pulse(&mut self, ctx: &Context) {
        if !self.idle() || self.waiting || !matches!(self.link, Link::Online(_) | Link::Lost(_)) {
            return;
        }
        let every = Duration::from_secs(if ctx.input(|i| i.focused) { 15 } else { 60 });
        match every.checked_sub(self.asked.elapsed()) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            _ => {
                self.waiting = true;
                worker::pulse(self.host.clone(), self.out.clone());
            }
        }
    }

    /// Ganjil atau genap saja berarti satu sisi; bolak-balik akan menaruh halaman 3 di balik halaman 1.
    fn duplex(&self) -> bool {
        self.duplex && self.parity == Parity::All
    }

    fn settings(&self) -> String {
        format!("{:?}", (&self.media, &self.kind, self.scale, &self.range, self.parity, self.copies, self.quality, self.gray, self.duplex()))
    }

    fn margins(&self) -> [f32; 4] {
        self.caps().map_or([3.0, 3.0, 12.7, 3.0], |c| c.margins)
    }

    fn save(&self) {
        if let Some(p) = config() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, format!("{}\n{}\n{}\n{}\n", self.host, self.known, self.media.key, theme_name(self.theme)));
        }
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                // pengguna bisa sudah tersambung lewat IP sebelum pencarian selesai
                Msg::Found(f) if matches!(self.link, Link::Searching) => {
                    self.found = f;
                    let same = self.found.iter().find(|f| !self.known.is_empty() && f.0 == self.known);
                    let only = (self.known.is_empty() && self.found.len() == 1).then(|| &self.found[0]);
                    match same.or(only).cloned() {
                        Some((_, ip)) => self.connect(ip, true),
                        None if self.found.is_empty() => {
                            self.link = Link::Offline("Printer tidak ditemukan", "Pastikan menyala dan satu Wi-Fi dengan laptop, lalu cari lagi");
                            self.show_ip = true;
                        }
                        None => {
                            self.link = Link::Offline("Pilih printer", "Ada lebih dari satu di Wi-Fi ini");
                            self.show_ip = true;
                        }
                    }
                }
                Msg::Found(_) => {}
                Msg::Printer(host, r) if host == self.host => match r {
                    // IP lama bisa saja sudah dipakai printer lain
                    Ok(c) if !self.chosen && !self.known.is_empty() && c.id != self.known => self.search(),
                    Ok(c) => {
                        if !self.custom {
                            let pick = c.media.iter().find(|m| m.key == self.media.key).or(c.media.iter().find(|m| m.key.starts_with("iso_a4"))).unwrap_or(&c.media[0]);
                            self.media = pick.clone();
                        }
                        if !c.types.contains(&self.kind) {
                            self.kind = c.types.first().cloned().unwrap_or_else(|| "stationery".into());
                        }
                        self.gray &= c.gray;
                        self.known = c.id.clone();
                        self.ip = host;
                        self.show_ip = false;
                        self.link = Link::Online(c);
                        self.asked = Instant::now();
                        self.save();
                    }
                    Err(_) if !self.chosen => self.search(),
                    Err(e) => {
                        self.error = Some(e);
                        self.link = Link::Offline("Tidak terhubung", "");
                        self.show_ip = true;
                    }
                },
                Msg::Printer(..) => {}
                Msg::Pulse(host, r) => {
                    self.waiting = false;
                    self.asked = Instant::now();
                    if host == self.host && self.idle() {
                        self.link = match (std::mem::replace(&mut self.link, Link::Searching), r) {
                            // jawaban dari printer lain di IP yang sama tidak dihitung
                            (Link::Online(_) | Link::Lost(_), Ok(c)) if c.id == self.known => Link::Online(c),
                            (Link::Online(c) | Link::Lost(c), _) => Link::Lost(c),
                            (other, _) => other,
                        };
                    }
                }
                Msg::Checked(round, page, c) => {
                    if let (true, Some(x)) = (round == self.round, self.checked.get_mut(page)) {
                        *x = Some(c);
                    }
                }
                Msg::Opened(p, Ok(s)) => {
                    self.file = Some((p, s));
                    self.retitle();
                    self.page = 0;
                    self.range.clear();
                    self.parity = Parity::All;
                    self.want = None;
                    self.setup = None;
                    self.tex = None;
                    self.clip = [false; 4];
                }
                Msg::Opened(_, Err(e)) => {
                    self.file = None;
                    self.tex = None;
                    self.clip = [false; 4];
                    self.error = Some(e);
                }
                Msg::Preview(id, r) if id == self.seq => match r {
                    Ok((img, clip)) => {
                        let size = [img.width() as usize, img.height() as usize];
                        self.tex = Some(ctx.load_texture("halaman", ColorImage::from_rgb(size, img.as_raw()), TextureOptions::LINEAR));
                        self.clip = clip;
                    }
                    Err(e) => {
                        self.tex = None;
                        self.error = Some(e);
                    }
                },
                Msg::Preview(..) => {}
                Msg::Progress(t) => {
                    if let Some(j) = &mut self.job {
                        j.text = t;
                    }
                }
                Msg::Trouble(t) => {
                    if let Some(j) = &mut self.job {
                        j.trouble = t;
                    }
                }
                Msg::Flip(a, b, c, d) => {
                    if let Some(j) = &mut self.job {
                        j.trouble = None;
                        j.flip = Some((a, b, c, d));
                    }
                }
                Msg::Scanned(r) => {
                    self.asked = Instant::now();
                    if let Err(e) = self.scan.finish(r) {
                        self.error = Some(e);
                    }
                }
                Msg::Finished(r) => {
                    self.job = None;
                    self.asked = Instant::now();
                    match r {
                        Ok(true) => self.note = Some(("Selesai mencetak.".into(), self.settings())),
                        Ok(false) => self.note = Some(("Cetakan dibatalkan.".into(), self.settings())),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        }
    }

    /// Minta pratinjau dan pemeriksaan baru hanya kalau ada yang berubah.
    fn refresh(&mut self) {
        let Some(total) = self.file.as_ref().map(|f| f.1.len()) else { return };
        let setup = (self.media.clone(), self.margins(), self.scale);
        if self.setup.as_ref() != Some(&setup) {
            self.round += 1;
            self.checked = vec![None; total];
            self.sent.clear();
            self.setup = Some(setup.clone());
        }
        let (media, margins, scale) = setup;
        let want = (self.page, media.clone(), margins, scale, self.gray);
        if self.want.as_ref() != Some(&want) {
            self.seq += 1;
            let _ = self.viewer.send(View::Show { id: self.seq, page: self.page, media: media.clone(), margins, scale, gray: self.gray });
            self.want = Some(want);
        }
        let pages = self.pages().unwrap_or_default();
        if self.sent != pages {
            let mut todo: Vec<usize> = pages.iter().rev().copied().filter(|p| self.checked[*p].is_none()).collect();
            todo.dedup();
            let _ = self.viewer.send(View::Check(Check { round: self.round, pages: todo, media, margins, scale }));
            self.sent = pages;
        }
    }

    fn custom_media(&self) -> Result<Media, String> {
        let n = |s: &str| s.trim().replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite());
        let (a, b, c, d) = self.caps().and_then(|c| c.custom).ok_or("Printer ini tidak menerima ukuran khusus")?;
        match (n(&self.cw), n(&self.ch)) {
            (Some(w), Some(h)) if (a..=c).contains(&w) && (b..=d).contains(&h) => Ok(Media::custom(w, h)),
            _ => Err(format!("Lebar {} - {} mm, tinggi {} - {} mm", mm(a.ceil()), mm(c.floor()), mm(b.ceil()), mm(d.floor()))),
        }
    }

    fn pages(&self) -> Result<Vec<usize>, String> {
        worker::only(worker::parse_pages(&self.range, self.file.as_ref().map_or(0, |f| f.1.len()))?, self.parity)
    }

    fn paper_name(&self) -> String {
        if self.custom { format!("{} x {} mm", mm(self.media.w), mm(self.media.h)) } else { self.media.label() }
    }

    fn top(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let idle = self.idle();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 48.0), Layout::right_to_left(Align::Center), |ui| {
            ui.set_height(48.0);
            let old = self.theme;
            let box_ = dropdown("tema", 112.0, theme_name(old).into()).show_ui(ui, |ui| {
                for (t, n) in THEMES {
                    ui.selectable_value(&mut self.theme, t, n);
                }
            });
            name(&box_.response.on_hover_text("Tema tampilan"), "Tema");
            if self.theme != old {
                ui.ctx().set_theme(self.theme);
                self.save();
            }
            if button(ui, "Ganti printer", 0.0, 28.0, if self.show_ip { Kind::Picked } else { Kind::Ghost }, idle).clicked() {
                self.show_ip = !self.show_ip;
            }
            ui.add_space(8.0);
            let inks = if let Link::Online(c) = &self.link { c.inks.clone() } else { vec![] };
            // di layar pindai tinta tidak dibutuhkan, dan di jendela sempit tidak muat bersama "Sedang memindai"
            let tight = self.mode == Mode::Scan && ui.ctx().content_rect().width() < 900.0;
            for (n, v) in inks.iter().rev().filter(|_| !tight) {
                ink(ui, n, *v);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if self.mode != Mode::Menu {
                    if button(ui, "Menu", 0.0, 28.0, Kind::Ghost, idle).clicked() {
                        self.go(Mode::Menu);
                    }
                    ui.add_space(8.0);
                }
                let (dot, title, state) = match &self.link {
                    Link::Online(c) if idle => (pl.ok, c.name.clone(), "Siap"),
                    Link::Online(c) => (pl.accent, c.name.clone(), if self.job.is_some() { "Sedang mencetak" } else { "Sedang memindai" }),
                    Link::Lost(c) => (pl.err, c.name.clone(), "Tidak menjawab. Pastikan menyala dan satu Wi-Fi; dicoba lagi otomatis"),
                    Link::Searching => (pl.border, "Mencari printer di Wi-Fi".into(), "Bisa sampai 40 detik"),
                    Link::Connecting => (pl.border, format!("Menghubungi {}", self.host), ""),
                    Link::Offline(t, hint) => (pl.err, t.to_string(), *hint),
                };
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, dot);
                label(ui, title, semi(14.0), pl.text);
                label(ui, state, reg(13.0), pl.text2);
            });
        });
        if self.show_ip {
            ui.horizontal(|ui| {
                ui.set_height(36.0);
                if button(ui, "Cari di Wi-Fi", 0.0, 28.0, Kind::Plain, idle && !matches!(self.link, Link::Searching | Link::Connecting)).clicked() {
                    self.error = None;
                    self.search();
                }
                if self.found.len() > 1 && idle {
                    let mut go = None;
                    let list = dropdown("printer", 180.0, "Pilih printer".into()).show_ui(ui, |ui| {
                        for (n, ip) in &self.found {
                            if ui.selectable_label(*ip == self.host, n).clicked() {
                                go = Some(ip.clone());
                            }
                        }
                    });
                    name(&list.response, "Pilih printer");
                    if let Some(ip) = go {
                        self.error = None;
                        self.connect(ip, true);
                    }
                }
                ui.add_space(8.0);
                let hint = label(ui, "atau alamat IP", reg(13.0), pl.text2);
                let e = ui.add(field(&mut self.ip, "192.168.1.25", 140.0, pl.muted)).labelled_by(hint.id);
                let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let ready = idle && !matches!(self.link, Link::Connecting);
                if (button(ui, "Hubungkan", 0.0, 28.0, Kind::Plain, ready).clicked() || enter) && ready {
                    match self.ip.trim().parse::<std::net::Ipv4Addr>() {
                        Ok(ip) => {
                            self.error = None;
                            self.connect(ip.to_string(), true);
                        }
                        Err(_) => self.error = Some("Alamat IP tidak valid. Tulis empat angka seperti 192.168.1.25".into()),
                    }
                }
                label(ui, "Alamatnya ada di info jaringan printer", reg(12.0), pl.muted);
            });
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let drag = ui.input(|i| !i.raw.hovered_files.is_empty());
        let w = ((ui.available_width() - 16.0) / 2.0).min(340.0);
        ui.add_space(((ui.available_height() - 360.0) / 2.0).max(8.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Mau cetak atau pindai?").font(semi(18.0)));
        });
        ui.add_space(12.0);
        let unsaved = self.scan.unsaved().then(|| self.scan.unsaved_text());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.add_space(((ui.available_width() - 2.0 * w - 16.0) / 2.0).max(0.0));
            if card(ui, w, "Cetak berkas", "PDF, PNG, atau JPG ke semua ukuran kertas printer", pl.text2, print_art).clicked() {
                self.go(Mode::Print);
            }
            let (sub, ink) = unsaved.as_deref().map_or(("Kertas di kaca scanner menjadi satu berkas PDF", pl.text2), |t| (t, pl.warn_ink));
            if card(ui, w, "Pindai ke PDF", sub, ink, scan_art).clicked() {
                self.go(Mode::Scan);
            }
        });
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(if drag { "Lepaskan untuk membuka" } else { "Atau tarik berkas ke jendela ini untuk mencetaknya." }).font(reg(13.0)).color(pl.text));
            if let Some(e) = self.error.clone() {
                ui.add_space(8.0);
                Frame::new().fill(pl.panel).corner_radius(4).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| ui.add(Label::new(RichText::new(e).font(reg(13.0)).color(pl.err_ink)).wrap()));
                if button(ui, "Tutup", 0.0, 28.0, Kind::Plain, true).clicked() {
                    self.error = None;
                }
            }
        });
    }

    fn print_screen(&mut self, ui: &mut Ui, bar: Frame, side: Frame, stage: Frame) {
        let pl = pal(ui);
        egui::Panel::bottom("cetak").exact_size(57.0).frame(bar).show(ui, |ui| self.bottom(ui));
        egui::Panel::left("atur").exact_size(341.0).resizable(false).frame(side).show(ui, |ui| {
            let a = ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.set_max_width(309.0);
                ui.add_enabled_ui(self.job.is_none(), |ui| self.rail(ui));
                if std::mem::take(&mut self.down) {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
            if a.content_size.y - a.state.clamped_offset().y > a.inner_rect.height() + 4.0 {
                let r = Rect::from_min_max(pos2(a.inner_rect.left(), a.inner_rect.bottom() - 24.0), a.inner_rect.max + vec2(0.0, 12.0));
                ui.painter().rect_filled(r, 0.0, pl.panel);
                let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(r.min + vec2(0.0, 4.0), vec2(308.0, 28.0))));
                self.down = button(&mut u, "Setelan lainnya di bawah", 308.0, 28.0, Kind::Plain, true).clicked();
            }
        });
        egui::CentralPanel::default().frame(stage).show(ui, |ui| self.stage(ui));
    }

    fn rail(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        section(ui, "Berkas", true);
        if let Some((p, s)) = &self.file {
            let (name, n) = (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), s.len());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "Ganti", 0.0, 28.0, Kind::Plain, true).clicked() {
                        self.pick();
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{n} hlm")).font(reg(12.0)).color(pl.muted));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, &name, reg(13.0), pl.text).on_hover_text(&name));
                        });
                    });
                });
            });
        } else if button(ui, "Buka PDF, PNG, atau JPG", 308.0, 32.0, Kind::Plain, true).clicked() {
            self.pick();
        }

        section(ui, "Kertas", false);
        let caps = self.caps().cloned();
        let now = PAPERS.iter().position(|p| !self.custom && p.1 == self.media.key && p.2 == self.kind && p.3 == self.quality);
        let mut pick = now;
        let items: Vec<_> = PAPERS.iter().enumerate().map(|(i, p)| (Some(i), p.0)).collect();
        segments(ui, "Kertas", 308.0, &mut pick, &items);
        if let (true, Some(i)) = (pick != now, pick) {
            let (_, size, kind, quality) = PAPERS[i];
            // sebelum printer terhubung, dukungannya belum bisa dicek; receive() mencocokkannya nanti
            let fits = caps.as_ref().is_none_or(|c| c.media.iter().any(|m| m.key == size) && c.types.iter().any(|t| t == kind));
            if let (Some(m), true) = (Media::known(size), fits) {
                self.media = m;
                self.custom = false;
                self.kind = kind.into();
                self.quality = quality;
                self.scale = paper_scale(i, self.file.as_ref().and_then(|f| f.1.first().copied()));
                // kertas foto hanya punya satu sisi cetak
                self.duplex &= kind != "photographic-glossy";
                self.save();
            } else {
                self.error = Some("Printer ini tidak mendukung kertas tersebut.".into());
            }
        }
        row(ui, "Ukuran kertas", |ui, id| {
            let shown = if self.custom { "Ukuran khusus".to_string() } else { media_text(&self.media) };
            dropdown("kertas", 208.0, shown).show_ui(ui, |ui| {
                if caps.is_none() {
                    ui.label("Daftar muncul setelah printer terhubung");
                    return;
                }
                // dokumen dulu, karena daftar dari printer mencampur kertas, foto, dan amplop
                for (g, head) in ["Dokumen", "Foto", "Amplop dan kartu"].into_iter().enumerate() {
                    ui.label(RichText::new(head).font(reg(12.0)).color(pl.muted));
                    for m in caps.iter().flat_map(|c| &c.media).filter(|m| group(m) == g) {
                        if ui.selectable_label(!self.custom && *m == self.media, media_text(m)).clicked() {
                            self.media = m.clone();
                            self.custom = false;
                            self.save();
                        }
                    }
                    if g == 0 && caps.as_ref().is_some_and(|c| c.custom.is_some()) && ui.selectable_label(self.custom, "Ukuran khusus").clicked() {
                        self.custom = true;
                    }
                }
            }).response.labelled_by(id);
        });
        if self.custom {
            let mut e = None;
            row(ui, "", |ui, _id| {
                name(&ui.add(field(&mut self.cw, "Lebar", 68.0, pl.muted)), "Lebar");
                ui.label("x");
                name(&ui.add(field(&mut self.ch, "Tinggi", 68.0, pl.muted)), "Tinggi");
                ui.label("mm");
            });
            match self.custom_media() {
                Ok(m) => self.media = m,
                Err(x) => e = Some(x),
            }
            if let Some(e) = e {
                ui.label(RichText::new(e).font(reg(12.0)).color(pl.err_ink));
            }
        }
        row(ui, "Jenis kertas", |ui, id| {
            dropdown("jenis", 208.0, kind_label(&self.kind).into()).show_ui(ui, |ui| {
                if caps.is_none() {
                    ui.label("Daftar muncul setelah printer terhubung");
                }
                for k in caps.iter().flat_map(|c| &c.types) {
                    if ui.selectable_label(*k == self.kind, kind_label(k)).clicked() {
                        self.kind = k.clone();
                    }
                }
            }).response.labelled_by(id);
        });

        section(ui, "Tata letak", false);
        segments(ui, "Tata letak", 308.0, &mut self.scale, &[(Scale::Actual, "Ukuran asli 100%"), (Scale::Fit, "Paskan"), (Scale::Fill, "Penuhi")]);
        row(ui, "Halaman", |ui, _id| {
            segments(ui, "Halaman", 208.0, &mut self.parity, &[(Parity::All, "Semua"), (Parity::Odd, "Ganjil"), (Parity::Even, "Genap")]);
        });
        row(ui, "Rentang", |ui, id| {
            ui.add(field(&mut self.range, "kosong = semua, mis. 1-3,5", 208.0, pl.muted)).labelled_by(id);
        });
        if self.file.is_some() {
            if let Err(e) = self.pages() {
                ui.label(RichText::new(e).font(reg(12.0)).color(pl.err_ink));
            }
        }
        row(ui, "Salinan", |ui, _id| {
            Frame::new().fill(pl.raised).stroke(Stroke::new(1.0, pl.border)).corner_radius(4).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if icon_button(ui, Icon::Minus, "Kurangi salinan", self.copies > 1).clicked() {
                        self.copies -= 1;
                    }
                    let w = &mut ui.visuals_mut().widgets;
                    for x in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                        (x.bg_stroke, x.weak_bg_fill) = (Stroke::NONE, Color32::TRANSPARENT);
                    }
                    name(&ui.add_sized([44.0, 28.0], DragValue::new(&mut self.copies).range(1..=99).speed(0.1)), "Jumlah salinan");
                    if icon_button(ui, Icon::Plus, "Tambah salinan", self.copies < 99).clicked() {
                        self.copies += 1;
                    }
                });
            });
        });

        section(ui, "Hasil cetak", false);
        row(ui, "Kualitas", |ui, _id| {
            segments(ui, "Kualitas", 208.0, &mut self.quality, &[(3, "Draf"), (4, "Normal"), (5, "Terbaik")]);
        });
        let has = caps.as_ref().is_none_or(|c| c.gray);
        row(ui, "Warna", |ui, _id| {
            ui.add_enabled_ui(has, |ui| segments(ui, "Warna", 208.0, &mut self.gray, &[(false, "Berwarna"), (true, "Hitam-putih")]));
        });
        if !has {
            ui.label(RichText::new("Printer ini tidak punya mode hitam-putih").font(reg(12.0)).color(pl.muted));
        }
        let free = self.parity == Parity::All;
        let mut both = self.duplex();
        row(ui, "Sisi cetak", |ui, _id| {
            ui.add_enabled_ui(free, |ui| segments(ui, "Sisi cetak", 208.0, &mut both, &[(false, "Satu sisi"), (true, "Bolak-balik manual")]));
        });
        if free {
            self.duplex = both;
        } else {
            ui.label(RichText::new("Ganjil dan genap dicetak satu sisi").font(reg(12.0)).color(pl.muted));
        }
    }

    fn stage(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let m = self.margins();
        let warn = self.clip.contains(&true) && self.tex.is_some();
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            let info = format!("{} · {} x {} mm · Area cetak {} x {} mm", if self.custom { "Ukuran khusus".into() } else { self.media.label() }, mm(self.media.w), mm(self.media.h), mm(self.media.w - m[1] - m[3]), mm(self.media.h - m[0] - m[2]));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                label(ui, if warn { "Area terpotong" } else { "Area tak tercetak" }, reg(12.0), if warn { pl.warn_ink } else { pl.text2 });
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 10.0), Sense::hover());
                ui.painter().rect_filled(r, 0.0, Color32::WHITE);
                hatch(ui.painter(), r, warn);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, info, reg(12.0), pl.text2));
            });
        });
        let foot = if self.file.is_some() { 44.0 } else { 0.0 } + if warn { 42.0 } else { 0.0 };
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - foot).max(80.0)), Sense::hover());
        self.paper(ui, area, m);
        if warn {
            self.warning(ui, m);
        }
        if let Some(n) = self.file.as_ref().map(|f| f.1.len()) {
            let mut t = format!("Halaman {} dari {n}", self.page + 1);
            if let (true, Ok(p)) = (self.duplex(), self.pages()) {
                if let Some(i) = p.iter().position(|x| *x == self.page) {
                    t += &format!(" · Lembar {} ({})", i / 2 + 1, if i % 2 == 0 { "depan" } else { "belakang" });
                }
            }
            let w = ui.painter().layout_no_wrap(t.clone(), reg(13.0), pl.text).size().x + 56.0 + 24.0;
            ui.horizontal(|ui| {
                ui.set_height(36.0);
                ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
                if icon_button(ui, Icon::Left, "Halaman sebelumnya", self.page > 0).clicked() {
                    self.page -= 1;
                }
                ui.label(t);
                if icon_button(ui, Icon::Right, "Halaman berikutnya", self.page + 1 < n).clicked() {
                    self.page += 1;
                }
            });
        }
    }

    fn paper(&mut self, ui: &mut Ui, area: Rect, m: [f32; 4]) {
        let safe = Rect::from_min_max(area.min + vec2(56.0, 28.0), area.max - vec2(56.0, 16.0));
        let k = (safe.width() / self.media.w).min(safe.height() / self.media.h).max(0.1);
        let size = (vec2(self.media.w, self.media.h) * k).round();
        let r = Rect::from_min_size((safe.center() - size / 2.0).round(), size);
        let p = ui.painter().clone();
        let drag = ui.input(|i| !i.raw.hovered_files.is_empty());
        let pl = pal(ui);
        p.add(pl.shadow().as_shape(r, 0));
        p.rect_filled(r, 0.0, if drag { LIGHT.accent_subtle } else { Color32::WHITE });
        if let (Some(t), false) = (&self.tex, drag) {
            p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        let inner = Rect::from_min_max(r.min + vec2(m[3], m[0]) * k, r.max - vec2(m[1], m[2]) * k);
        let strips = [
            Rect::from_min_max(r.min, pos2(r.right(), inner.top())),
            Rect::from_min_max(pos2(inner.right(), inner.top()), pos2(r.right(), inner.bottom())),
            Rect::from_min_max(pos2(r.left(), inner.bottom()), r.max),
            Rect::from_min_max(pos2(r.left(), inner.top()), pos2(inner.left(), inner.bottom())),
        ];
        let edges = [[inner.left_top(), inner.right_top()], [inner.right_top(), inner.right_bottom()], [inner.left_bottom(), inner.right_bottom()], [inner.left_top(), inner.left_bottom()]];
        for i in 0..4 {
            hatch(&p, strips[i], self.clip[i]);
            if self.clip[i] {
                p.line_segment(edges[i], Stroke::new(2.0, LIGHT.warn_ink));
            } else {
                p.extend(Shape::dashed_line(&edges[i], Stroke::new(1.0, LIGHT.border), 4.0, 3.0));
            }
        }

        dimensions(&p, r, self.media.w, self.media.h, pl);
        let s = Stroke::new(1.0, pl.border_strong);
        if m[2] >= 10.0 {
            let x = r.right() + 12.0;
            p.line_segment([pos2(x, inner.bottom()), pos2(x, r.bottom())], s);
            let (f, c) = if self.clip[2] { (semi(12.0), pl.warn_ink) } else { (reg(12.0), pl.text2) };
            p.text(pos2(x + 5.0, strips[2].center().y), Align2::LEFT_CENTER, format!("{} mm", mm(m[2])), f, c);
        }

        if self.file.is_none() {
            let c = r.center();
            p.text(c - vec2(0.0, 12.0), Align2::CENTER_CENTER, if drag { "Lepaskan untuk membuka" } else { "Tarik berkas ke sini" }, semi(16.0), LIGHT.text);
            p.text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, "atau buka lewat panel kiri", reg(12.0), LIGHT.muted);
        }
    }

    fn warning(&mut self, ui: &mut Ui, m: [f32; 4]) {
        let pl = pal(ui);
        let names = ["atas", "kanan", "bawah", "kiri"];
        let hit: Vec<usize> = (0..4).filter(|i| self.clip[*i]).collect();
        let text = match hit[..] {
            [i] => format!("Isi melewati batas cetak {} ({} mm) dan akan terpotong.", names[i], mm(m[i])),
            _ => "Isi melewati batas cetak printer dan akan terpotong.".into(),
        };
        let w = ui.available_width().min(560.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - w) / 2.0);
            Frame::new().fill(pl.warn_bg).corner_radius(4).inner_margin(Margin::symmetric(10, 3)).show(ui, |ui| {
                ui.set_width(w - 22.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.scale != Scale::Fit && button(ui, "Paskan", 0.0, 26.0, Kind::Plain, true).clicked() {
                            self.scale = Scale::Fit;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, text, reg(13.0), pl.warn_ink));
                    });
                });
            });
        });
    }

    fn bottom(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let pages = self.pages();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(j) = &mut self.job {
                let stopping = j.run.cancel.load(Relaxed);
                if button(ui, if stopping { "Membatalkan" } else { "Batalkan cetakan" }, 0.0, 36.0, Kind::Plain, !stopping).clicked() {
                    j.run.cancel.store(true, Relaxed);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Spinner::new().size(16.0).color(pl.text2));
                    match j.trouble.as_deref().or(j.stay.then_some("Masih mencetak. Tunggu selesai atau batalkan dulu.")) {
                        Some(t) => label(ui, t, semi(13.0), pl.warn_ink),
                        None => label(ui, &j.text, reg(13.0), pl.text),
                    }
                });
                return;
            }
            let name = self.paper_name();
            let bad_size = self.custom && self.custom_media().is_err();
            let (text, ok) = match (&self.file, &pages) {
                (None, _) => ("Pilih berkas dulu".to_string(), false),
                _ if matches!(self.link, Link::Lost(_)) => ("Printer tidak menjawab".into(), false),
                _ if self.caps().is_none() => ("Printer belum terhubung".into(), false),
                _ if bad_size => ("Ukuran kertas belum benar".into(), false),
                (_, Err(_)) => ("Pilihan halaman belum benar".into(), false),
                (_, Ok(p)) if self.copies > 1 => (format!("Cetak {} halaman ({} salinan) di {name}", p.len(), self.copies), true),
                (_, Ok(p)) => (format!("Cetak {} halaman di {name}", p.len()), true),
            };
            let w = (ui.painter().layout_no_wrap(text.clone(), semi(14.0), pl.text).size().x + 40.0).max(240.0);
            if button(ui, &text, w, 36.0, Kind::Primary, ok).clicked() {
                self.start(ui.ctx().clone(), pages.clone().unwrap_or_default());
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(e) = self.error.clone() {
                    if button(ui, "Tutup", 0.0, 28.0, Kind::Plain, true).clicked() {
                        self.error = None;
                    }
                    ui.add(Label::new(RichText::new(e).font(reg(13.0)).color(pl.err_ink)).wrap());
                } else if let Some((n, _)) = &self.note {
                    label(ui, n, reg(13.0), pl.ok);
                } else if let (Some(_), Ok(p)) = (&self.file, &pages) {
                    let n = worker::sheets(p, self.copies, self.duplex()).len();
                    let head = format!("{n} lembar {name}{}", if self.duplex() { " bolak-balik" } else { "" });
                    let (tail, bad) = verdict(p, &self.checked);
                    // tombol di kanan dulu, supaya tulisan panjang yang mengalah
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let jump = bad.iter().find(|x| **x > self.page).or(bad.first()).copied().filter(|x| *x != self.page);
                        if let Some(x) = jump {
                            if button(ui, &format!("Lihat halaman {}", x + 1), 0.0, 28.0, Kind::Plain, true).clicked() {
                                self.page = x;
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, format!("{head} · {tail}"), reg(13.0), if bad.is_empty() { pl.text2 } else { pl.warn_ink }));
                    });
                } else {
                    label(ui, "Belum ada berkas yang dibuka", reg(13.0), pl.text2);
                }
            });
        });
    }

    fn start(&mut self, ctx: Context, pages: Vec<usize>) {
        let (Some(c), Some((path, _))) = (self.caps(), &self.file) else { return };
        let dpis = c.dpis.iter().copied().filter(|d| *d <= 600);
        let dpi = if self.quality == 3 { dpis.min() } else { dpis.max() }.unwrap_or(c.dpis[0]);
        let o = Order {
            printer: Printer { host: self.host.clone() },
            path: path.clone(),
            pages,
            copies: self.copies,
            duplex: self.duplex(),
            media: self.media.clone(),
            margins: c.margins,
            scale: self.scale,
            kind: (self.kind != "stationery").then(|| self.kind.clone()),
            quality: self.quality,
            dpi,
            gray: self.gray,
        };
        self.error = None;
        self.note = None;
        self.job = Some(Job { run: worker::print(o, Out(self.out.0.clone(), ctx)), text: "Menyiapkan".into(), trouble: None, stay: false, flip: None });
    }

    fn flip(&mut self, ctx: &Context) {
        let Some(j) = &mut self.job else { return };
        let Some((k, n, front, back)) = j.flip else { return };
        if j.run.cancel.load(Relaxed) {
            return;
        }
        let pl = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };
        modal(ctx, "balik").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(format!("Balik kertas: lembar {k} dari {n}")).font(semi(16.0)));
            let (r, _) = ui.allocate_exact_size(vec2(400.0, 152.0), Sense::hover());
            let p = ui.painter();
            let sheet = |x: f32| Rect::from_center_size(pos2(r.left() + x, r.top() + 62.0), vec2(78.0, 110.0));
            let (a, b) = (sheet(80.0), sheet(320.0));
            for s in [a, b] {
                p.rect(s, 0.0, Color32::WHITE, Stroke::new(1.0, pl.border), StrokeKind::Outside);
            }
            p.rect_stroke(b, 0.0, Stroke::new(2.0, pl.accent), StrokeKind::Outside);
            for i in 0..9 {
                let y = a.top() + 14.0 + i as f32 * 10.0;
                p.line_segment([pos2(a.left() + 10.0, y), pos2(a.right() - if i % 4 == 3 { 34.0 } else { 10.0 }, y)], Stroke::new(1.5, LIGHT.border_off));
            }
            p.text(a.center_bottom() + vec2(0.0, 8.0), Align2::CENTER_TOP, format!("Halaman {front}, sudah jadi"), reg(12.0), pl.text2);
            p.text(b.center_bottom() + vec2(0.0, 8.0), Align2::CENTER_TOP, format!("Halaman {back}, masih kosong"), semi(12.0), pl.text);
            let (from, to) = (pos2(a.right() + 20.0, a.center().y), pos2(b.left() - 20.0, a.center().y));
            p.line_segment([from, to], Stroke::new(1.5, pl.text2));
            draw(p, Icon::Right, to - vec2(2.0, 0.0), pl.text2);
            p.text(from.lerp(to, 0.5) - vec2(0.0, 12.0), Align2::CENTER_CENTER, "balik ke samping", reg(12.0), pl.text2);
            ui.label("1. Tunggu tinta kering, lalu kosongkan tray dari kertas lain.");
            ui.label(format!("2. Ambil lembar berisi halaman {front}. Balik ke samping seperti halaman buku, bagian atas tetap searah, lalu masukkan ke tray."));
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(400.0, 36.0), Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &format!("Cetak halaman {back}"), 0.0, 36.0, Kind::Primary, true).clicked() {
                    j.flip = None;
                    let _ = j.run.flipped.send(());
                }
                if button(ui, "Batalkan sisanya", 0.0, 36.0, Kind::Plain, true).clicked() {
                    j.run.cancel.store(true, Relaxed);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        self.pulse(&ctx);
        if self.note.as_ref().is_some_and(|n| n.1 != self.settings()) {
            self.note = None;
        }
        if ctx.input(|i| i.viewport().close_requested()) && (!self.idle() || self.scan.unsaved()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if let Some(j) = &mut self.job {
                j.stay = true;
            } else if let Some(b) = &mut self.scan.busy {
                b.stay = true;
            } else {
                self.scan.closing = true;
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let (Some(p), true) = (dropped, self.idle()) {
            self.open(p);
        }

        let pl = pal(ui);
        let bar = |y| Frame::new().fill(pl.panel).inner_margin(Margin::symmetric(16, y));
        egui::Panel::top("printer").exact_size(if self.show_ip { 100.0 } else { 49.0 }).frame(bar(0)).show(ui, |ui| self.top(ui));
        let stage = Frame::new().fill(pl.stage).inner_margin(Margin::symmetric(16, 4));
        let side = Frame::new().fill(pl.panel).inner_margin(Margin { left: 16, right: 4, top: 12, bottom: 12 });
        match self.mode {
            Mode::Menu => {
                egui::CentralPanel::default().frame(stage).show(ui, |ui| self.menu(ui));
            }
            Mode::Print => self.print_screen(ui, bar(0), side, stage),
            Mode::Scan => {
                let blocked = match self.link {
                    Link::Online(_) => None,
                    Link::Lost(_) => Some("Printer tidak menjawab"),
                    _ => Some("Printer belum terhubung"),
                };
                egui::Panel::bottom("pindai-bawah").exact_size(57.0).frame(bar(0)).show(ui, |ui| self.scan.bottom(ui, blocked, &mut self.error));
                egui::Panel::left("pindai-atur").exact_size(341.0).resizable(false).frame(side).show(ui, |ui| {
                    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        ui.set_max_width(309.0);
                        ui.add_enabled_ui(self.scan.busy.is_none(), |ui| self.scan.rail(ui, blocked.is_none()));
                    });
                });
                egui::CentralPanel::default().frame(stage).show(ui, |ui| self.scan.stage(ui));
            }
        }
        self.scan.guard(&ctx, &mut self.error);
        if let Some(replace) = self.scan.ask.take() {
            self.start_scan(replace);
        }
        if self.mode == Mode::Print {
            self.flip(&ctx);
            self.refresh();
        }
    }
}

/// Garis ukuran gambar teknik di atas dan kiri kertas.
pub fn dimensions(p: &Painter, r: Rect, w: f32, h: f32, pl: &Pal) {
    let s = Stroke::new(1.0, pl.border_strong);
    let (y, x) = (r.top() - 12.0, r.left() - 12.0);
    for q in [r.left(), r.right()] {
        p.line_segment([pos2(q, r.top() - 4.0), pos2(q, r.top() - 18.0)], s);
    }
    for q in [r.top(), r.bottom()] {
        p.line_segment([pos2(r.left() - 4.0, q), pos2(r.left() - 18.0, q)], s);
    }
    let t = p.text(pos2(r.center().x, y), Align2::CENTER_CENTER, format!("{} mm", mm(w)), reg(12.0), pl.text2);
    p.line_segment([pos2(r.left(), y), pos2(t.left() - 6.0, y)], s);
    p.line_segment([pos2(t.right() + 6.0, y), pos2(r.right(), y)], s);
    let t = p.text(pos2(r.left() - 6.0, r.center().y), Align2::RIGHT_CENTER, format!("{} mm", mm(h)), reg(12.0), pl.text2);
    p.line_segment([pos2(x, r.top()), pos2(x, t.top() - 4.0)], s);
    p.line_segment([pos2(x, t.bottom() + 4.0), pos2(x, r.bottom())], s);
}

pub fn modal(ctx: &Context, id: &str) -> Modal {
    let pl = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };
    let look = Frame::new().fill(pl.panel).stroke(Stroke::new(1.0, pl.line)).shadow(pl.shadow()).corner_radius(6).inner_margin(24);
    Modal::new(Id::unique(id)).backdrop_color(Color32::from_black_alpha(120)).frame(look)
}

fn media_text(m: &Media) -> String {
    format!("{} ({} x {} mm)", m.label(), mm(m.w), mm(m.h))
}

/// Kelompok di daftar ukuran: 0 dokumen, 1 foto, 2 amplop dan kartu.
fn group(m: &Media) -> usize {
    let l = m.label();
    if l.starts_with("Foto") { 1 } else if l.starts_with("Amplop") || l.starts_with("Kartu") { 2 } else { 0 }
}

fn field<'a>(s: &'a mut String, hint: &str, w: f32, ink: Color32) -> TextEdit<'a> {
    TextEdit::singleline(s).hint_text(RichText::new(hint).color(ink)).desired_width(w).margin(Margin::symmetric(8, 5))
}

pub fn section(ui: &mut Ui, name: &str, first: bool) {
    if !first {
        ui.add_space(14.0);
    }
    ui.label(RichText::new(name).font(semi(13.0)));
}

pub fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui, Id)) {
    let pl = pal(ui);
    ui.horizontal(|ui| {
        let id = ui.allocate_ui_with_layout(vec2(92.0, 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(92.0);
            label(ui, name, reg(13.0), pl.text2).id
        });
        add(ui, id.inner);
    });
}

fn ink(ui: &mut Ui, name: &str, pct: i32) {
    let color = name.contains("color") || name.contains("colour");
    let low = (0..15).contains(&pct);
    let txt = if (0..=100).contains(&pct) { format!("{} {pct}%", if color { "Warna" } else { "Hitam" }) } else { "Tinta --".into() };
    let pl = pal(ui);
    ui.label(RichText::new(txt).font(if low { semi(12.0) } else { reg(12.0) }).color(if low { pl.warn_ink } else { pl.text2 }));
    let (r, _) = ui.allocate_exact_size(vec2(40.0, 6.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, pl.active);
    let full = Rect::from_min_size(r.min, vec2(r.width() * pct.clamp(0, 100) as f32 / 100.0, r.height()));
    ui.painter().rect_filled(full, 0.0, if low { pl.warn } else { pl.text2 });
    ui.add_space(8.0);
}

fn hatch(p: &Painter, r: Rect, warn: bool) {
    let (wash, line, step) = if warn {
        (Color32::from_rgba_unmultiplied(255, 241, 224, 175), Stroke::new(1.5, LIGHT.warn), 6.0)
    } else {
        (Color32::from_rgba_unmultiplied(244, 244, 244, 200), Stroke::new(1.0, Color32::from_gray(176)), 7.0)
    };
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, 0.0, wash);
    let mut x = r.left() - r.height();
    while x < r.right() {
        p.line_segment([pos2(x, r.bottom()), pos2(x + r.height(), r.top())], line);
        x += step;
    }
}

/// Kartu besar di menu: satu kontrol, digambar sendiri.
fn card(ui: &mut Ui, w: f32, title: &str, sub: &str, ink: Color32, art: fn(&Painter, Pos2, &Pal)) -> Response {
    let pl = pal(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 240.0), Sense::click());
    let (fill, line) = if resp.is_pointer_button_down_on() {
        (pl.control, pl.border_strong)
    } else if resp.hovered() {
        (pl.hover, pl.border_strong)
    } else {
        (pl.panel, pl.border)
    };
    let p = ui.painter();
    p.rect(r, 6.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    art(p, pos2(r.center().x, r.top() + 84.0), pl);
    p.text(pos2(r.center().x, r.top() + 176.0), Align2::CENTER_CENTER, title, semi(16.0), pl.text);
    let mut job = egui::text::LayoutJob::simple(sub.into(), reg(13.0), ink, w - 24.0);
    job.halign = Align::Center;
    p.galley(pos2(r.center().x, r.top() + 192.0), p.layout_job(job), ink);
    if resp.has_focus() {
        p.rect_stroke(r.expand(1.0), 7.0, Stroke::new(2.0, if ui.visuals().dark_mode { pl.text } else { pl.accent }), StrokeKind::Outside);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {sub}")));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Lembar kecil berisi baris teks, dengan tepi tak tercetak diarsir.
fn print_art(p: &Painter, c: Pos2, pl: &Pal) {
    let r = Rect::from_center_size(c, vec2(84.0, 118.0));
    p.rect(r, 0.0, Color32::WHITE, Stroke::new(1.0, pl.border), StrokeKind::Outside);
    let inner = Rect::from_min_max(r.min + vec2(7.0, 7.0), r.max - vec2(7.0, 18.0));
    for s in [
        Rect::from_min_max(r.min, pos2(r.right(), inner.top())),
        Rect::from_min_max(pos2(r.left(), inner.bottom()), r.max),
        Rect::from_min_max(pos2(r.left(), inner.top()), pos2(inner.left(), inner.bottom())),
        Rect::from_min_max(pos2(inner.right(), inner.top()), pos2(r.right(), inner.bottom())),
    ] {
        hatch(p, s, false);
    }
    for i in 0..8 {
        let y = inner.top() + 9.0 + i as f32 * 10.0;
        p.line_segment([pos2(inner.left() + 7.0, y), pos2(inner.right() - if i % 4 == 3 { 30.0 } else { 7.0 }, y)], Stroke::new(1.5, LIGHT.border));
    }
}

/// Kaca scanner dengan lembar didorong ke sudut kiri atas yang bertanda.
fn scan_art(p: &Painter, c: Pos2, pl: &Pal) {
    let glass = Rect::from_center_size(c, vec2(112.0, 136.0));
    p.rect_stroke(glass, 2.0, Stroke::new(1.5, pl.border_strong), StrokeKind::Inside);
    let sheet = Rect::from_min_size(glass.min + vec2(2.0, 2.0), vec2(78.0, 108.0));
    p.rect(sheet, 0.0, Color32::WHITE, Stroke::new(1.0, pl.border), StrokeKind::Inside);
    let o = glass.min - vec2(5.0, 5.0);
    p.line(vec![o + vec2(0.0, 18.0), o, o + vec2(18.0, 0.0)], Stroke::new(2.5, pl.text));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ringkasan_pemeriksaan() {
        let (ok, cut) = (Some([false; 4]), Some([false, false, true, false]));
        assert_eq!(verdict(&[0, 1], &[ok, None]), ("memeriksa 1 dari 2 halaman".into(), vec![]));
        assert_eq!(verdict(&[0, 1], &[ok, ok, cut]), ("semua halaman muat".into(), vec![]));
        assert_eq!(verdict(&[2, 0, 2], &[ok, None, cut]), ("halaman 3 terpotong".into(), vec![2]));
        assert_eq!(verdict(&[0, 1, 2, 3, 4, 5], &[cut; 6]).0, "halaman 1, 2, 3, 4 dan 2 lainnya terpotong");
    }

    #[test]
    fn skala_setelan_kertas() {
        assert!(paper_scale(1, Some((182.0, 257.0))) == Scale::Actual);
        assert!(paper_scale(1, Some((257.2, 181.9))) == Scale::Actual);
        assert!(paper_scale(1, Some((210.0, 297.0))) == Scale::Fit);
        assert!(paper_scale(0, Some((182.0, 257.0))) == Scale::Fit && paper_scale(2, None) == Scale::Fit);
    }
}
