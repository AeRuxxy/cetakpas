use crate::{
    doc::{grid, Grid, Look, Scale, Source},
    ipp::{Caps, Media, Printer},
    lang::{count, indonesian, pages as pages_of, set_indonesian, tf, tr},
    plan::{plan, Layout as Spread, Sheet, Side},
    preset::{self, Preset},
    scan::{self, Page},
    scan_view::{Busy, ScanView},
    style::*,
    worker::{self, named, Check, Msg, Order, Out, Parity, Running, View},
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
    Copy,
}

/// Teks Inggris dan Indonesia; dipilih saat digambar supaya ikut berganti bahasa.
type Text = (&'static str, &'static str);

enum Link {
    Searching,
    Connecting,
    Online(Caps),
    /// Tadinya terhubung, sekarang tidak menjawab; dicoba lagi berkala
    Lost(Caps),
    /// Judul, langkah berikutnya
    Offline(Text, Text),
}

struct Job {
    run: Running,
    text: String,
    trouble: Option<String>,
    stay: bool,
    flip: Option<(usize, usize, String, String)>,
    /// Tray kosong menurut printer; sudah berapa kali dicek
    no_paper: Option<usize>,
}

/// Berkas yang sedang dibuka, berurutan.
struct Open {
    sources: Vec<Source>,
    /// Jumlah halaman tiap berkas
    counts: Vec<usize>,
    /// Ukuran semua halaman, mm
    sizes: Vec<(f32, f32)>,
    /// Kelompok tiap halaman: berkas baru mulai di lembar baru, kecuali foto berurutan
    group: Vec<usize>,
}

impl Open {
    fn new(sources: Vec<Source>, files: Vec<(Vec<(f32, f32)>, bool)>) -> Self {
        let mut group = vec![];
        let mut id = 0;
        for (i, (sizes, image)) in files.iter().enumerate() {
            id += (i > 0 && !(*image && files[i - 1].1)) as usize;
            group.extend(sizes.iter().map(|_| id));
        }
        Open { sources, counts: files.iter().map(|f| f.0.len()).collect(), sizes: files.into_iter().flat_map(|f| f.0).collect(), group }
    }

    fn wide(&self) -> bool {
        self.sizes[0].0 > self.sizes[0].1
    }

    /// PDF dari hasil fotokopi, bukan berkas dari disk
    fn scanned(&self) -> bool {
        self.sources.iter().any(|s| matches!(s, Source::Scan(_)))
    }
}

/// Satu sisi kertas di pratinjau, dan lembar keberapa.
struct Face {
    side: Side,
    back: bool,
    sheet: usize,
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
    file: Option<Open>,
    /// Permintaan buka yang belum dijawab; selama ada, daftar dikunci supaya tidak diubah dari keadaan lama
    opening: usize,
    media: Media,
    custom: bool,
    cw: String,
    ch: String,
    kind: String,
    theme: ThemePreference,
    scale: Scale,
    layout: Spread,
    presets: Vec<Preset>,
    /// Dialog kertas pilihan sedang tampil
    editing: bool,
    range: String,
    parity: Parity,
    copies: usize,
    quality: i32,
    gray: bool,
    duplex: bool,
    /// Halaman yang dilihat, atau sisi kertas kalau satu sisi berisi beberapa halaman
    page: usize,
    want: Option<(Side, bool, Look, bool)>,
    /// Susunan kertas yang sedang diperiksa, halaman yang sudah dimintakan, dan hasil tiap halaman
    setup: Option<Look>,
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
    /// Skala dan warna sebelum fotokopi mengubahnya; dikembalikan saat berkas biasa dibuka
    before_copy: Option<(Scale, bool)>,
    /// Layar pindai untuk fotokopi; halamannya terpisah dari pindaian yang akan disimpan
    copy: ScanView,
}

fn config(folder: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(folder).join("config.txt"))
}

/// Lebar kartu setelan dan isinya.
pub const CARD: f32 = 336.0;
pub const INNER: f32 = CARD - 26.0;
/// Isi baris di samping label.
pub const FIELD: f32 = INNER - 94.0;

/// Tema, nama Indonesianya (juga kunci di config.txt, jangan diubah), dan nama Inggrisnya.
const THEMES: [(ThemePreference, &str, &str); 3] = [(ThemePreference::System, "Ikuti Windows", "Match Windows"), (ThemePreference::Light, "Terang", "Light"), (ThemePreference::Dark, "Gelap", "Dark")];

/// Berkas B5 di kertas B5 dicetak 100% karena marginnya sudah dibuat untuk itu; selain itu dipaskan.
fn paper_scale(m: &Media, page: Option<(f32, f32)>) -> Scale {
    let b5 = page.is_none_or(|(w, h)| (w.min(h) - 182.0).abs() < 1.0 && (w.max(h) - 257.0).abs() < 1.0);
    if m.key == "jis_b5_182x257mm" && b5 { Scale::Actual } else { Scale::Fit }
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
        let more = if bad.len() > 4 { tf!(" and {} more", " dan {} lainnya"; bad.len() - 4) } else { String::new() };
        let word = if bad.len() == 1 { "page" } else { "pages" };
        if indonesian() { format!("halaman {few}{more} terpotong") } else { format!("{word} {few}{more} cut off") }
    } else if done < p.len() {
        tf!("checking {done} of {}", "memeriksa {done} dari {}"; pages_of(p.len()))
    } else {
        tr("all pages fit", "semua halaman muat").into()
    };
    (text, bad)
}

fn theme_name(t: ThemePreference) -> &'static str {
    let t = THEMES.iter().find(|x| x.0 == t).unwrap();
    tr(t.2, t.1)
}

fn theme_key(t: ThemePreference) -> &'static str {
    THEMES.iter().find(|x| x.0 == t).unwrap().1
}

/// Kertas foto yang hanya punya satu sisi cetak.
const GLOSSY: &str = "photographic-glossy";

fn kind_label(k: &str) -> &str {
    match k {
        "stationery" => tr("Plain paper", "HVS biasa"),
        "stationery-lightweight" => tr("Thin plain paper", "HVS tipis"),
        GLOSSY => tr("Glossy photo", "Foto glossy"),
        "com.hp-photographic-inkjet" => tr("HP inkjet photo", "Foto inkjet HP"),
        "com.hp-matte-presentation" => tr("HP matte presentation", "Presentasi matte HP"),
        "com.hp-matte-brochure" => tr("HP matte brochure", "Brosur matte HP"),
        "com.hp-matte-inkjet" => tr("HP matte inkjet", "Inkjet matte HP"),
        "com.hp-specialty-glossy" => tr("HP specialty glossy", "Glossy khusus HP"),
        "com.hp-specialty-glossy-inkjet" => tr("HP glossy inkjet", "Inkjet glossy HP"),
        other => other,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        // sampai 0.3.0 aplikasi ini bernama CetakPas; setelan lamanya tetap dibaca
        let saved = ["FitPrint", "CetakPas"].into_iter().find_map(|f| std::fs::read_to_string(config(f)?).ok()).unwrap_or_default();
        let mut a = Self::build(&cc.egui_ctx, &saved);
        if a.host.is_empty() { a.search() } else { a.connect(a.host.clone(), false) }
        let files: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
        if !files.is_empty() {
            a.open(files);
        }
        a
    }

    /// `saved` = isi config.txt
    fn build(ctx: &Context, saved: &str) -> Self {
        install(ctx);
        let (tx, rx) = channel();
        let out = Out(tx, ctx.clone());
        let presets = preset::load(saved);
        let mut saved = saved.lines().map(str::to_string);
        let mut next = || saved.next().unwrap_or_default();
        let (host, known, key, theme) = (next(), next(), next(), next());
        set_indonesian(next() == "id");
        let theme = THEMES.iter().find(|t| t.1 == theme).map_or(ThemePreference::Dark, |t| t.0);
        ctx.set_theme(theme);
        let media = Media::saved(&key).or(Media::known("iso_a4_210x297mm")).unwrap();
        let custom = media.is_custom();
        App {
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
            opening: 0,
            cw: if custom { mm(media.w) } else { "182".into() },
            ch: if custom { mm(media.h) } else { "257".into() },
            media,
            custom,
            kind: "stationery".into(),
            theme,
            scale: Scale::Actual,
            layout: Spread::One,
            presets,
            editing: false,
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
            before_copy: None,
            scan: ScanView::new(false),
            copy: ScanView::new(true),
        }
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
        self.job.is_none() && !self.scan.working() && self.copy.busy.is_none()
    }

    fn go(&mut self, mode: Mode) {
        self.mode = mode;
        self.error = None;
        self.note = None;
        self.retitle();
    }

    /// Nama berkas hanya disebut di layar cetak.
    fn retitle(&self) {
        let file = self.file.as_ref().filter(|_| self.mode == Mode::Print).map(|f| f.sources[0].name());
        let title = file.map_or("FitPrint".into(), |n| format!("FitPrint - {n}"));
        self.out.1.send_viewport_cmd(ViewportCommand::Title(title));
    }

    fn start_scan(&mut self, replace: Option<usize>) {
        if !self.idle() || !matches!(self.link, Link::Online(_)) {
            return;
        }
        self.error = None;
        let v = if self.mode == Mode::Copy { &mut self.copy } else { &mut self.scan };
        let cancel = worker::scan(self.host.clone(), v.setup(), self.out.clone());
        v.busy = Some(Busy { cancel, replace, stay: false, auto: v.setup().auto });
    }

    /// Ganti isi daftar dengan berkas-berkas ini.
    fn open(&mut self, files: Vec<PathBuf>) {
        self.go(Mode::Print);
        self.load(files.into_iter().map(Source::File).collect(), false);
    }

    fn load(&mut self, sources: Vec<Source>, keep: bool) {
        self.error = None;
        self.note = None;
        self.opening += 1;
        let _ = self.viewer.send(View::Open(sources, keep));
    }

    /// Halaman yang difotokopi dibawa ke layar cetak; mencetaknya tetap menunggu tombol Cetak.
    fn copy_pages(&mut self) {
        let pages: Vec<Page> = self.copy.sheets().cloned().collect();
        let Some(first) = pages.first() else { return };
        let (w, h) = first.size();
        let same = (w.min(h) - self.media.w.min(self.media.h)).abs() <= 3.0 && (w.max(h) - self.media.w.max(self.media.h)).abs() <= 3.0;
        self.before_copy.get_or_insert((self.scale, self.gray));
        self.scale = if same { Scale::Actual } else { Scale::Fit };
        self.gray = pages.iter().all(|p| p.gray) && self.caps().is_none_or(|c| c.gray);
        self.go(Mode::Print);
        self.load(vec![Source::Scan(std::sync::Arc::new(scan::pdf(&pages, &[])))], false);
    }

    /// `add` = tambahkan ke daftar, bukan mengganti isinya
    fn pick(&mut self, add: bool) {
        // dialog Windows punya putaran pesannya sendiri, jadi aman dipanggil di sini
        if let Some(p) = rfd::FileDialog::new().set_title(tr("Choose files to print", "Pilih berkas untuk dicetak")).add_filter(tr("Documents and images", "Dokumen dan gambar"), &["pdf", "png", "jpg", "jpeg"]).pick_files() {
            match &self.file {
                Some(f) if add => {
                    let all = f.sources.iter().cloned().chain(p.into_iter().map(Source::File)).collect();
                    self.load(all, true);
                }
                _ => self.open(p),
            }
        }
    }

    fn caps(&self) -> Option<&Caps> {
        if let Link::Online(c) | Link::Lost(c) = &self.link { Some(c) } else { None }
    }

    /// Tanya kabar printer berkala, supaya tr("Ready", "Siap") dan sisa tinta tidak basi.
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
        self.layout == Spread::Booklet || self.duplex && self.parity == Parity::All && self.kind != GLOSSY
    }

    fn look(&self) -> Look {
        Look { media: self.media.clone(), margins: self.margins(), scale: self.scale, layout: self.layout }
    }

    fn sheets(&self, copies: usize) -> Vec<Sheet> {
        let (Some(f), Ok(p)) = (&self.file, self.pages()) else { return vec![] };
        plan(&p, &f.group, self.layout, copies, self.duplex())
    }

    /// Yang bisa dilihat di pratinjau: semua halaman berkas, atau sisi-sisi kertas kalau satu sisi berisi beberapa halaman.
    fn faces(&self) -> Vec<Face> {
        if self.layout == Spread::One {
            let n = self.file.as_ref().map_or(0, |f| f.sizes.len());
            return (0..n).map(|i| Face { side: vec![Some(i)], back: false, sheet: 0 }).collect();
        }
        let face = |(i, s): (usize, Sheet)| [Some(Face { side: s.front, back: false, sheet: i }), s.back.map(|side| Face { side, back: true, sheet: i })];
        self.sheets(1).into_iter().enumerate().flat_map(face).flatten().collect()
    }

    fn settings(&self) -> String {
        format!("{:?}", (&self.media, &self.kind, self.scale, self.layout, &self.range, self.parity, self.copies, self.quality, self.gray, self.duplex()))
    }

    fn margins(&self) -> [f32; 4] {
        self.caps().map_or([3.0, 3.0, 12.7, 3.0], |c| c.margins)
    }

    fn save(&self) {
        if let Some(p) = config("FitPrint") {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, format!("{}\n{}\n{}\n{}\n{}\n", self.host, self.known, self.media.key, theme_key(self.theme), tr("en", "id")) + &preset::save(&self.presets));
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
                            self.link = Link::Offline(("No printer found", "Printer tidak ditemukan"), ("Check that it is on and on the same Wi-Fi as this laptop, then search again", "Pastikan menyala dan satu Wi-Fi dengan laptop, lalu cari lagi"));
                            self.show_ip = true;
                        }
                        None => {
                            self.link = Link::Offline(("Choose a printer", "Pilih printer"), ("There is more than one on this Wi-Fi", "Ada lebih dari satu di Wi-Fi ini"));
                            self.show_ip = true;
                        }
                    }
                }
                Msg::Found(_) => {}
                Msg::Printer(host, r) if host == self.host => match r {
                    // IP lama bisa saja sudah dipakai printer lain
                    Ok(c) if !self.chosen && !self.known.is_empty() && c.id != self.known => self.search(),
                    Ok(c) => {
                        self.custom &= c.takes(self.media.w, self.media.h);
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
                        self.link = Link::Offline(("Not connected", "Tidak terhubung"), ("", ""));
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
                Msg::Opened(sources, Ok(files)) => {
                    self.opening = self.opening.saturating_sub(1);
                    // rentang dan ganjil-genap milik daftar yang lama
                    let f = Open::new(sources, files);
                    if let Some(old) = self.before_copy.take_if(|_| !f.scanned()) {
                        (self.scale, self.gray) = old;
                    }
                    self.file = Some(f);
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
                    // daftar yang lama masih terbuka; pratinjaunya bisa ikut terlewat, jadi diminta lagi
                    self.want = None;
                    self.opening = self.opening.saturating_sub(1);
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
                Msg::NoPaper(n) => {
                    if let Some(j) = &mut self.job {
                        j.no_paper = Some(n);
                    }
                }
                Msg::Scanned(r) => {
                    self.asked = Instant::now();
                    let v = if self.copy.busy.is_some() { &mut self.copy } else { &mut self.scan };
                    if let Err(e) = v.finish(r) {
                        self.error = Some(e);
                    }
                }
                Msg::Saving(done, all) => self.scan.progress(done, all),
                Msg::Saved(r) => {
                    let close = self.scan.saved(r, &mut self.error);
                    if close {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                Msg::Finished(r) => {
                    self.job = None;
                    self.asked = Instant::now();
                    // yang sudah difotokopi tidak ikut tercetak lagi bersama halaman berikutnya
                    if r == Ok(true) && self.file.as_ref().is_some_and(Open::scanned) {
                        self.copy.clear();
                    }
                    match r {
                        Ok(true) => self.note = Some((tr("Finished printing.", "Selesai mencetak.").into(), self.settings())),
                        Ok(false) => self.note = Some((tr("Printing cancelled.", "Cetakan dibatalkan.").into(), self.settings())),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        }
    }

    /// Minta pratinjau dan pemeriksaan baru hanya kalau ada yang berubah.
    fn refresh(&mut self) {
        let Some(total) = self.file.as_ref().filter(|_| self.opening == 0).map(|f| f.sizes.len()) else { return };
        let look = self.look();
        if self.setup.as_ref() != Some(&look) {
            self.round += 1;
            self.checked = vec![None; total];
            self.sent.clear();
            if self.setup.as_ref().is_some_and(|s| s.layout != look.layout) {
                self.page = 0;
                // gambar lama berbentuk lain; lebih baik kosong sebentar daripada tertarik
                (self.tex, self.clip) = (None, [false; 4]);
            }
            self.setup = Some(look.clone());
        }
        let faces = self.faces();
        self.page = self.page.min(faces.len().saturating_sub(1));
        if faces.is_empty() {
            (self.want, self.tex, self.clip) = (None, None, [false; 4]);
        }
        if let Some(f) = faces.into_iter().nth(self.page) {
            let want = (f.side, f.back, look.clone(), self.gray);
            if self.want.as_ref() != Some(&want) {
                self.seq += 1;
                let _ = self.viewer.send(View::Show { id: self.seq, side: want.0.clone(), back: want.1, look: look.clone(), gray: self.gray });
                self.want = Some(want);
            }
        }
        let pages = self.pages().unwrap_or_default();
        // beberapa halaman per sisi selalu dipaskan ke kotaknya, jadi tidak ada yang bisa terpotong
        if self.layout == Spread::One && self.sent != pages {
            let mut todo: Vec<usize> = pages.iter().rev().copied().filter(|p| self.checked[*p].is_none()).collect();
            todo.dedup();
            let _ = self.viewer.send(View::Check(Check { round: self.round, pages: todo, look }));
            self.sent = pages;
        }
    }

    fn custom_media(&self) -> Result<Media, String> {
        let n = |s: &str| s.trim().replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite());
        // sebelum printer terhubung, batasnya belum diketahui
        let (a, b, c, d) = match self.caps() {
            None => (10.0, 10.0, 2000.0, 2000.0),
            Some(c) => c.custom.ok_or(tr("This printer doesn't accept custom sizes", "Printer ini tidak menerima ukuran khusus"))?,
        };
        match (n(&self.cw), n(&self.ch)) {
            (Some(w), Some(h)) if (a..=c).contains(&w) && (b..=d).contains(&h) => Ok(Media::custom(w, h)),
            _ => Err(tf!("Width {} - {} mm, height {} - {} mm", "Lebar {} - {} mm, tinggi {} - {} mm"; mm(a.ceil()), mm(c.floor()), mm(b.ceil()), mm(d.floor()))),
        }
    }

    fn pages(&self) -> Result<Vec<usize>, String> {
        worker::only(worker::parse_pages(&self.range, self.file.as_ref().map_or(0, |f| f.sizes.len()))?, self.parity)
    }

    fn paper_name(&self) -> String {
        if self.custom { format!("{} x {} mm", mm(self.media.w), mm(self.media.h)) } else { self.media.label() }
    }

    /// Titik, nama, keadaan singkat, dan keadaan lengkap dengan petunjuknya.
    fn status(&self, pl: &Pal) -> (Color32, String, &'static str, &'static str) {
        let busy = if self.job.is_some() { tr("Printing", "Sedang mencetak") } else { tr("Scanning", "Sedang memindai") };
        match &self.link {
            Link::Online(c) if self.idle() => (pl.ok, c.name.clone(), tr("Ready", "Siap"), tr("Ready", "Siap")),
            Link::Online(c) => (pl.accent, c.name.clone(), busy, busy),
            Link::Lost(c) => (pl.err, c.name.clone(), tr("Not responding", "Tidak menjawab"), tr("Not responding. Check that it is on and on the same Wi-Fi; retrying automatically", "Tidak menjawab. Pastikan menyala dan satu Wi-Fi; dicoba lagi otomatis")),
            Link::Searching => (pl.border, tr("Looking for printers on Wi-Fi", "Mencari printer di Wi-Fi").into(), "", tr("This can take up to 40 seconds", "Bisa sampai 40 detik")),
            Link::Connecting => (pl.border, tf!("Connecting to {}", "Menghubungi {}"; self.host), "", ""),
            Link::Offline(t, hint) => (pl.err, tr(t.0, t.1).to_string(), "", tr(hint.0, hint.1)),
        }
    }

    fn inks(&self) -> Vec<(String, i32)> {
        if let Link::Online(c) = &self.link { c.inks.clone() } else { vec![] }
    }

    fn header(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), HEADER), Layout::left_to_right(Align::Center), |ui| {
            ui.set_height(HEADER);
            if self.mode == Mode::Menu {
                let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                logo(ui.painter(), r);
                ui.add_space(2.0);
                label(ui, "FitPrint", semi(20.0), pl.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.themes(ui);
                    self.languages(ui);
                });
                return;
            }
            if back(ui, self.idle()).clicked() {
                self.go(Mode::Menu);
            }
            ui.add_space(8.0);
            let title = match self.mode {
                Mode::Copy => tr("Photocopy", "Fotokopi"),
                Mode::Scan => tr("Scan to PDF", "Pindai ke PDF"),
                _ => tr("Print a file", "Cetak berkas"),
            };
            label(ui, title, semi(20.0), pl.text);
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.compact_status(ui);
                // di layar pindai tinta tidak dibutuhkan; di jendela sempit mengalah ke nama printer
                if self.mode == Mode::Print && ui.available_width() >= 260.0 {
                    ui.add_space(8.0);
                    for (n, v) in self.inks().iter().rev() {
                        ink_small(ui, n, *v);
                    }
                }
            });
        });
    }

    fn languages(&mut self, ui: &mut Ui) {
        const NAMES: [&str; 2] = ["English", "Bahasa Indonesia"];
        let old = indonesian();
        let mut id = old;
        let box_ = dropdown("bahasa", 148.0, NAMES[old as usize].into()).show_ui(ui, |ui| {
            for on in [false, true] {
                ui.selectable_value(&mut id, on, NAMES[on as usize]);
            }
        });
        name(&box_.response.on_hover_text("Language / Bahasa"), "Language / Bahasa");
        if id != old {
            set_indonesian(id);
            // pesan yang sudah tersusun masih dalam bahasa lama
            self.error = None;
            self.note = None;
            self.save();
        }
    }

    fn themes(&mut self, ui: &mut Ui) {
        let old = self.theme;
        // tidak bergaris: ini setelan kecil, bukan pilihan utama di menu
        let w = &mut ui.visuals_mut().widgets;
        (w.inactive.bg_stroke, w.inactive.weak_bg_fill) = (Stroke::NONE, Color32::TRANSPARENT);
        let box_ = dropdown("tema", 132.0, theme_name(old).into()).show_ui(ui, |ui| {
            for (t, ..) in THEMES {
                ui.selectable_value(&mut self.theme, t, theme_name(t));
            }
        });
        name(&box_.response.on_hover_text(tr("App theme", "Tema tampilan")), tr("Theme", "Tema"));
        if self.theme != old {
            ui.ctx().set_theme(self.theme);
            self.save();
        }
    }

    /// Status ringkas di layar cetak dan pindai. Kalau printer tidak siap, menekannya membuka pengganti printer di menu.
    fn compact_status(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let (dot, title, state, hint) = self.status(pl);
        let online = matches!(self.link, Link::Online(_));
        let text = if state.is_empty() { title } else { format!("{title} · {state}") };
        let mut job = egui::text::LayoutJob::simple_singleline(text.clone(), reg(14.0), pl.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width((ui.available_width() - 40.0).max(80.0));
        let g = ui.painter().layout_job(job);
        let on = !online && self.idle();
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 36.0, 36.0), if on { Sense::click() } else { Sense::hover() });
        let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && on, FADE);
        if !online {
            let fill = if resp.is_pointer_button_down_on() { pl.active } else { pl.control.lerp_to_gamma(pl.hover, t) };
            ui.painter().rect_filled(r, R, fill);
        }
        ui.painter().circle_filled(pos2(r.left() + 16.0, r.center().y), 4.0, dot);
        ui.painter().galley(pos2(r.left() + 26.0, r.center().y - g.size().y / 2.0), g, pl.text);
        if resp.has_focus() {
            focus_ring(ui, r, R);
        }
        if online {
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
            return;
        }
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, tf!("Change printer. {text}", "Ganti printer. {text}")));
        let tip = if hint.is_empty() { tr("Change printer", "Ganti printer").into() } else { tf!("{hint}. Change printer", "{hint}. Ganti printer") };
        let resp = resp.on_hover_text(tip);
        if on && resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.go(Mode::Menu);
            self.show_ip = true;
        }
    }

    fn printer_card(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let idle = self.idle();
        card_frame(pl).show(ui, |ui| {
            let inks = self.inks();
            let tail = 124.0 + if inks.is_empty() { 0.0 } else { INK + 20.0 };
            let mid = ui.available_width() - 56.0 - 16.0 - 20.0 - tail;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (r, _) = ui.allocate_exact_size(vec2(56.0, 48.0), Sense::hover());
                printer_art(ui.painter(), r, pl);
                ui.vertical(|ui| {
                    ui.set_width(mid);
                    ui.spacing_mut().item_spacing = vec2(8.0, 2.0);
                    let (dot, title, _, state) = self.status(pl);
                    ui.add(Label::new(RichText::new(title).font(semi(18.0)).color(pl.text)).wrap());
                    if !state.is_empty() {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 20.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, dot);
                            ui.add(Label::new(RichText::new(state).font(reg(14.0)).color(pl.text2)).wrap());
                        });
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 20.0;
                    if button(ui, tr("Change printer", "Ganti printer"), 124.0, 36.0, if self.show_ip { Kind::Picked } else { Kind::Plain }, idle).clicked() {
                        self.show_ip = !self.show_ip;
                    }
                    if !inks.is_empty() {
                        ui.allocate_ui_with_layout(vec2(INK, 22.0 * inks.len() as f32), Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (n, v) in &inks {
                                ink_large(ui, n, *v);
                            }
                        });
                    }
                });
            });
            if self.show_ip {
                ui.add_space(4.0);
                self.change_printer(ui);
            }
        });
    }

    fn change_printer(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let idle = self.idle();
        ui.horizontal_wrapped(|ui| {
            if button(ui, tr("Search Wi-Fi", "Cari di Wi-Fi"), 0.0, 36.0, Kind::Plain, idle && !matches!(self.link, Link::Searching | Link::Connecting)).clicked() {
                self.error = None;
                self.search();
            }
            if self.found.len() > 1 && idle {
                let mut go = None;
                let list = dropdown("printer", 180.0, tr("Choose a printer", "Pilih printer").into()).show_ui(ui, |ui| {
                    for (n, ip) in &self.found {
                        if ui.selectable_label(*ip == self.host, n).clicked() {
                            go = Some(ip.clone());
                        }
                    }
                });
                name(&list.response, tr("Choose a printer", "Pilih printer"));
                if let Some(ip) = go {
                    self.error = None;
                    self.connect(ip, true);
                }
            }
            ui.add_space(8.0);
            let hint = label(ui, tr("or IP address", "atau alamat IP"), reg(14.0), pl.text2);
            let e = ui.add(field(&mut self.ip, "192.168.1.25", 140.0, pl.muted)).labelled_by(hint.id);
            let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let ready = idle && !matches!(self.link, Link::Connecting);
            if (button(ui, tr("Connect", "Hubungkan"), 0.0, 36.0, Kind::Plain, ready).clicked() || enter) && ready {
                match self.ip.trim().parse::<std::net::Ipv4Addr>() {
                    Ok(ip) => {
                        self.error = None;
                        self.connect(ip.to_string(), true);
                    }
                    Err(_) => self.error = Some(tr("That IP address isn't valid. Enter four numbers, like 192.168.1.25", "Alamat IP tidak valid. Tulis empat angka seperti 192.168.1.25").into()),
                }
            }
        });
        label(ui, tr("You can find the address in the printer's network info", "Alamatnya ada di info jaringan printer"), reg(12.5), pl.muted);
    }

    fn menu(&mut self, ui: &mut Ui) {
        let id = Id::unique("tinggi-menu");
        let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(380.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let space = ((ui.available_height() - last) / 2.0).max(0.0);
            let w = ui.available_width().min(860.0);
            ui.add_space(space);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - w) / 2.0);
                let h = ui.vertical(|ui| {
                    ui.set_width(w);
                    self.home(ui, w);
                })
                .response
                .rect
                .height();
                if (h - last).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(id, h));
                    ui.ctx().request_repaint();
                }
            });
        });
    }

    fn home(&mut self, ui: &mut Ui, w: f32) {
        let pl = pal(ui);
        let drag = ui.input(|i| !i.raw.hovered_files.is_empty());
        self.printer_card(ui);
        ui.add_space(4.0);
        let unsaved = self.scan.unsaved().then(|| self.scan.unsaved_text());
        // ubin ikut membesar di jendela tinggi
        let high = (ui.ctx().content_rect().height() * 0.32).clamp(176.0, 240.0);
        let half = (w - 12.0) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if tile(ui, vec2(half, high), tr("Print a file", "Cetak berkas"), tr("PDF, PNG or JPG on any paper size your printer supports", "PDF, PNG, atau JPG ke semua ukuran kertas printer"), pl.text2, print_art).clicked() {
                self.go(Mode::Print);
            }
            let (sub, ink) = unsaved.as_deref().map_or((tr("Turn paper on the scanner glass into one PDF", "Kertas di kaca scanner menjadi satu berkas PDF"), pl.text2), |t| (t, pl.warn_ink));
            if tile(ui, vec2(half, high), tr("Scan to PDF", "Pindai ke PDF"), sub, ink, scan_art).clicked() {
                self.go(Mode::Scan);
            }
        });
        ui.add_space(4.0);
        if copy_tile(ui, w).clicked() {
            self.copy.clear();
            self.go(Mode::Copy);
        }
        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(if drag { tr("Drop to open", "Lepaskan untuk membuka") } else { tr("Or drag a file into this window to print it.", "Atau tarik berkas ke jendela ini untuk mencetaknya.") }).font(reg(14.0)).color(pl.text2));
            if let Some(e) = self.error.clone() {
                ui.add(Label::new(RichText::new(e).font(reg(14.0)).color(pl.err_ink)).wrap());
                if button(ui, tr("Close", "Tutup"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    self.error = None;
                }
            }
        });
    }

    fn print_screen(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        bottom_panel("cetak", pl).show(ui, |ui| self.bottom(ui));
        side_panel("atur", pl).show(ui, |ui| {
            let a = ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.set_max_width(CARD);
                ui.add_enabled_ui(self.job.is_none(), |ui| self.rail(ui));
                if std::mem::take(&mut self.down) {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
            if a.content_size.y - a.state.clamped_offset().y > a.inner_rect.height() + 4.0 {
                let r = Rect::from_min_max(pos2(a.inner_rect.left(), a.inner_rect.bottom() - 40.0), pos2(a.inner_rect.left() + CARD, a.inner_rect.bottom() + 8.0));
                ui.painter().rect_filled(r, 0.0, pl.panel);
                let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(r.min + vec2(0.0, 4.0), vec2(CARD, 36.0))));
                self.down = button(&mut u, tr("More settings below", "Setelan lainnya di bawah"), CARD, 36.0, Kind::Plain, true).clicked();
            }
        });
        egui::CentralPanel::default().frame(stage_frame(pl)).show(ui, |ui| self.stage(ui));
    }

    fn rail(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        self.files(ui);
        self.papers(ui);
        section(ui, tr("Layout", "Tata letak"), |ui| {
            row(ui, tr("Per side", "Per sisi"), |ui, _id| {
                let items = [(Spread::One, "1"), (Spread::Two, "2"), (Spread::Four, "4"), (Spread::Booklet, tr("Booklet", "Buklet"))];
                segments(ui, tr("Pages per side", "Halaman per sisi"), FIELD, &mut self.layout, &items);
            });
            if self.layout == Spread::Booklet {
                ui.label(RichText::new(tr("Prints on both sides. Fold the stack in half after printing.", "Dicetak di kedua sisi. Lipat dua tumpukannya setelah selesai.")).font(reg(12.5)).color(pl.muted));
            }
            // buklet butuh semua halaman berurutan
            if self.layout == Spread::Booklet {
                self.parity = Parity::All;
                if self.kind == GLOSSY {
                    ui.label(RichText::new(tr("Glossy photo paper only takes ink on one side. Choose another paper type.", "Kertas foto glossy hanya bisa dicetak di satu sisi. Pilih jenis kertas lain.")).font(reg(12.5)).color(pl.warn_ink));
                }
            }
            if self.layout == Spread::One {
                segments(ui, tr("Size on paper", "Ukuran di kertas"), INNER, &mut self.scale, &[(Scale::Actual, tr("Actual size 100%", "Ukuran asli 100%")), (Scale::Fit, tr("Fit", "Paskan")), (Scale::Fill, tr("Fill", "Penuhi"))]);
            }
            row(ui, tr("Pages", "Halaman"), |ui, _id| {
                ui.add_enabled_ui(self.layout != Spread::Booklet, |ui| segments(ui, tr("Pages", "Halaman"), FIELD, &mut self.parity, &[(Parity::All, tr("All", "Semua")), (Parity::Odd, tr("Odd", "Ganjil")), (Parity::Even, tr("Even", "Genap"))]));
            });
            row(ui, tr("Range", "Rentang"), |ui, id| {
                ui.add(field(&mut self.range, tr("all, e.g. 1-3,5", "semua, mis. 1-3,5"), FIELD, pl.muted)).labelled_by(id);
            });
            if self.file.as_ref().is_some_and(|f| f.counts.len() > 1) && !self.range.is_empty() {
                ui.label(RichText::new(tr("Page numbers count through all files", "Nomor halaman bersambung ke semua berkas")).font(reg(12.5)).color(pl.muted));
            }
            if self.file.is_some() {
                if let Err(e) = self.pages() {
                    ui.label(RichText::new(e).font(reg(12.5)).color(pl.err_ink));
                }
            }
            row(ui, tr("Copies", "Salinan"), |ui, _id| {
                Frame::new().fill(pl.raised).stroke(Stroke::new(1.0, pl.border)).corner_radius(R).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if icon_button(ui, Icon::Minus, tr("Fewer copies", "Kurangi salinan"), self.copies > 1).clicked() {
                            self.copies -= 1;
                        }
                        let w = &mut ui.visuals_mut().widgets;
                        for x in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                            (x.bg_stroke, x.weak_bg_fill) = (Stroke::NONE, Color32::TRANSPARENT);
                        }
                        name(&ui.add_sized([48.0, 34.0], DragValue::new(&mut self.copies).range(1..=99).speed(0.1)), tr("Number of copies", "Jumlah salinan"));
                        if icon_button(ui, Icon::Plus, tr("More copies", "Tambah salinan"), self.copies < 99).clicked() {
                            self.copies += 1;
                        }
                    });
                });
            });
        });
        section(ui, tr("Output", "Hasil cetak"), |ui| {
            row(ui, tr("Quality", "Kualitas"), |ui, _id| {
                segments(ui, tr("Quality", "Kualitas"), FIELD, &mut self.quality, &[(3, tr("Draft", "Draf")), (4, "Normal"), (5, tr("Best", "Terbaik"))]);
            });
            let has = self.caps().is_none_or(|c| c.gray);
            row(ui, tr("Color", "Warna"), |ui, _id| {
                ui.add_enabled_ui(has, |ui| segments(ui, tr("Color", "Warna"), FIELD, &mut self.gray, &[(false, tr("Color", "Berwarna")), (true, tr("Black and white", "Hitam-putih"))]));
            });
            if !has {
                ui.label(RichText::new(tr("This printer has no black and white mode", "Printer ini tidak punya mode hitam-putih")).font(reg(12.5)).color(pl.muted));
            }
            let booklet = self.layout == Spread::Booklet;
            let glossy = self.kind == GLOSSY;
            let free = self.parity == Parity::All && !booklet && !glossy;
            let mut both = self.duplex();
            row(ui, tr("Sides", "Sisi cetak"), |ui, _id| {
                ui.add_enabled_ui(free, |ui| segments(ui, tr("Sides", "Sisi cetak"), FIELD, &mut both, &[(false, tr("One-sided", "Satu sisi")), (true, tr("Two-sided by hand", "Bolak-balik manual"))]));
            });
            if free {
                self.duplex = both;
            } else if booklet {
                ui.label(RichText::new(tr("Booklets always use both sides", "Buklet selalu memakai kedua sisi")).font(reg(12.5)).color(pl.muted));
            } else if glossy {
                ui.label(RichText::new(tr("Glossy photo paper prints on one side only", "Kertas foto glossy hanya dicetak satu sisi")).font(reg(12.5)).color(pl.muted));
            } else {
                ui.label(RichText::new(tr("Odd and even pages print one-sided", "Ganjil dan genap dicetak satu sisi")).font(reg(12.5)).color(pl.muted));
            }
        });
    }

    /// Kartu berkas: satu baris per berkas.
    fn files(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let Some(f) = &self.file else {
            section(ui, tr("File", "Berkas"), |ui| {
                if button(ui, tr("Open PDF, PNG or JPG", "Buka PDF, PNG, atau JPG"), INNER, 36.0, Kind::Plain, self.opening == 0).clicked() {
                    self.pick(false);
                }
            });
            return;
        };
        let (names, counts, scanned) = (f.sources.iter().map(Source::name).collect::<Vec<_>>(), f.counts.clone(), f.scanned());
        let (many, on) = (names.len() > 1, self.opening == 0);
        // urutan baru daftar berkas, sebagai nomor lama
        let mut order: Option<Vec<usize>> = None;
        let (mut add, mut change, mut again) = (false, false, false);
        let head = if many { tf!("{} files", "{} berkas"; names.len()) } else { tr("File", "Berkas").into() };
        let actions = |ui: &mut Ui| {
            change = button(ui, tr("Change", "Ganti"), 0.0, 28.0, Kind::Ghost, on).clicked();
            if scanned {
                again = button(ui, tr("Scan another page", "Pindai halaman lain"), 0.0, 28.0, Kind::Plain, on).clicked();
            } else {
                add = button(ui, tr("Add files", "Tambah"), 0.0, 28.0, Kind::Plain, on).clicked();
            }
        };
        section_with(ui, &head, actions, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt("berkas").max_height(ROW * 3.5).show(ui, |ui| {
                for (i, (name, n)) in names.iter().zip(&counts).enumerate() {
                    ui.allocate_ui_with_layout(vec2(INNER, ROW), Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if many {
                            if icon_button(ui, Icon::Cross, &tf!("Remove {name}", "Keluarkan {name}"), on).clicked() {
                                order = Some((0..names.len()).filter(|x| *x != i).collect());
                            }
                            if icon_button(ui, Icon::Up, &tf!("Move {name} up", "Naikkan {name}"), on && i > 0).clicked() {
                                let mut o: Vec<usize> = (0..names.len()).collect();
                                o.swap(i, i - 1);
                                order = Some(o);
                            }
                            ui.add_space(4.0);
                        }
                        ui.label(RichText::new(count(*n, "page", "pages", "hlm")).font(reg(12.5)).color(pl.muted));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, name, reg(14.0), pl.text).on_hover_text(name));
                    });
                }
            });
            if many && self.layout != Spread::Booklet {
                ui.label(RichText::new(tr("Each document starts on a new sheet", "Tiap dokumen mulai di lembar baru")).font(reg(12.5)).color(pl.muted));
            }
        });
        if let (Some(o), Some(f)) = (order, &self.file) {
            self.load(o.into_iter().map(|i| f.sources[i].clone()).collect(), true);
        }
        if add || change {
            self.pick(add);
        }
        if again {
            self.go(Mode::Copy);
        }
    }

    fn papers(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let caps = self.caps().cloned();
        let mut edit = false;
        let head = |ui: &mut Ui| edit = button(ui, tr("Edit presets", "Atur pilihan"), 0.0, 28.0, Kind::Ghost, true).clicked();
        section_with(ui, tr("Paper", "Kertas"), head, |ui| {
            let now = self.presets.iter().position(|p| self.is_preset(p));
            let mut pick = now;
            let names: Vec<_> = self.presets.iter().map(|p| p.name.clone()).collect();
            let items: Vec<_> = names.iter().enumerate().map(|(i, n)| (Some(i), n.as_str())).collect();
            // empat nama tidak muat sebaris
            for part in items.chunks(if items.len() == 4 { 2 } else { 3 }) {
                segments(ui, tr("Paper", "Kertas"), INNER, &mut pick, part);
            }
            if let (true, Some(i)) = (pick != now, pick) {
                let p = self.presets[i].clone();
                // sebelum printer terhubung, dukungannya belum bisa dicek; receive() mencocokkannya nanti
                let size = |c: &Caps| if p.media.is_custom() { c.takes(p.media.w, p.media.h) } else { c.media.iter().any(|m| m.key == p.media.key) };
                if caps.as_ref().is_none_or(|c| size(c) && c.types.contains(&p.kind)) {
                    self.scale = paper_scale(&p.media, self.file.as_ref().map(|f| f.sizes[0]));
                    self.custom = p.media.is_custom();
                    if self.custom {
                        (self.cw, self.ch) = (mm(p.media.w), mm(p.media.h));
                    }
                    (self.media, self.kind, self.quality) = (p.media, p.kind, p.quality);
                    self.save();
                } else {
                    self.error = Some(tr("This printer doesn't support that paper.", "Printer ini tidak mendukung kertas tersebut.").into());
                }
            }
            row(ui, tr("Paper size", "Ukuran kertas"), |ui, id| {
                let shown = if self.custom { tr("Custom size", "Ukuran khusus").to_string() } else { media_text(&self.media) };
                dropdown("kertas", FIELD, shown).show_ui(ui, |ui| {
                    if caps.is_none() {
                        ui.label(tr("The list appears once the printer is connected", "Daftar muncul setelah printer terhubung"));
                        return;
                    }
                    // dokumen dulu, karena daftar dari printer mencampur kertas, foto, dan amplop
                    for (g, head) in [tr("Documents", "Dokumen"), tr("Photo", "Foto"), tr("Envelopes and cards", "Amplop dan kartu")].into_iter().enumerate() {
                        ui.label(RichText::new(head).font(reg(12.5)).color(pl.muted));
                        for m in caps.iter().flat_map(|c| &c.media).filter(|m| group(m) == g) {
                            if ui.selectable_label(!self.custom && *m == self.media, media_text(m)).clicked() {
                                self.media = m.clone();
                                self.custom = false;
                                self.save();
                            }
                        }
                        if g == 0 && caps.as_ref().is_some_and(|c| c.custom.is_some()) && ui.selectable_label(self.custom, tr("Custom size", "Ukuran khusus")).clicked() {
                            self.custom = true;
                        }
                    }
                }).response.labelled_by(id);
            });
            if self.custom {
                let mut e = None;
                row(ui, "", |ui, _id| {
                    name(&ui.add(field(&mut self.cw, tr("Width", "Lebar"), 68.0, pl.muted)), tr("Width", "Lebar"));
                    ui.label("x");
                    name(&ui.add(field(&mut self.ch, tr("Height", "Tinggi"), 68.0, pl.muted)), tr("Height", "Tinggi"));
                    ui.label("mm");
                });
                match self.custom_media() {
                    // ditulis kalau ukurannya sudah pas, supaya masih ada setelah aplikasi ditutup
                    Ok(m) if m != self.media => {
                        self.media = m;
                        self.save();
                    }
                    Ok(_) => {}
                    Err(x) => e = Some(x),
                }
                if let Some(e) = e {
                    ui.label(RichText::new(e).font(reg(12.5)).color(pl.err_ink));
                }
            }
            row(ui, tr("Paper type", "Jenis kertas"), |ui, id| {
                dropdown("jenis", FIELD, kind_label(&self.kind).into()).show_ui(ui, |ui| {
                    if caps.is_none() {
                        ui.label(tr("The list appears once the printer is connected", "Daftar muncul setelah printer terhubung"));
                    }
                    for k in caps.iter().flat_map(|c| &c.types) {
                        if ui.selectable_label(*k == self.kind, kind_label(k)).clicked() {
                            self.kind = k.clone();
                        }
                    }
                }).response.labelled_by(id);
            });
        });
        self.editing |= edit;
    }

    fn is_preset(&self, p: &Preset) -> bool {
        p.media == self.media && p.media.is_custom() == self.custom && p.kind == self.kind && p.quality == self.quality
    }

    /// Dialog kertas pilihan. Perubahan langsung berlaku dan disimpan saat ditutup.
    fn edit_presets(&mut self, ctx: &Context) {
        if !self.editing {
            return;
        }
        const W: f32 = 440.0;
        let pl = pal_of(ctx);
        let mut done = false;
        let m = modal(ctx, "pilihan").show(ctx, |ui| {
            ui.set_width(W);
            ui.label(RichText::new(tr("Paper presets", "Kertas pilihan")).font(semi(18.0)));
            ui.label(RichText::new(tr("One press sets the size, paper type and quality.", "Sekali tekan mengatur ukuran, jenis kertas, dan kualitas.")).font(reg(14.0)).color(pl.text2));
            ui.add_space(4.0);
            let mut gone = None;
            for (i, p) in self.presets.iter_mut().enumerate() {
                ui.allocate_ui_with_layout(vec2(W, 40.0), Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, Icon::Cross, &tf!("Remove {}", "Hapus {}"; p.name), true).clicked() {
                        gone = Some(i);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        name(&ui.add(field(&mut p.name, tr("Name", "Nama"), 132.0, pl.muted).char_limit(preset::NAME)), &tf!("Name of preset {}", "Nama pilihan {}"; i + 1));
                        ui.add_space(4.0);
                        let size = if p.media.is_custom() { format!("{} x {} mm", mm(p.media.w), mm(p.media.h)) } else { p.media.label() };
                        label(ui, format!("{size} · {} · {}", kind_label(&p.kind), quality_label(p.quality)), reg(12.5), pl.text2);
                    });
                });
            }
            if let Some(i) = gone {
                self.presets.remove(i);
            }
            if self.presets.is_empty() {
                ui.label(RichText::new(tr("No presets yet.", "Belum ada pilihan.")).font(reg(14.0)).color(pl.text2));
            }
            ui.add_space(4.0);
            let note = if self.presets.len() >= preset::MAX {
                Some(tr("Remove one to add another. The limit is 4.", "Hapus satu untuk menambah yang lain. Paling banyak 4."))
            } else if self.presets.iter().any(|p| self.is_preset(p)) {
                Some(tr("The current paper is already in the list.", "Kertas yang sekarang sudah ada di daftar."))
            } else if self.custom && self.custom_media().is_err() {
                Some(tr("Fix the custom size before saving it.", "Betulkan ukuran khususnya sebelum disimpan."))
            } else {
                None
            };
            if button(ui, tr("Save the current paper", "Simpan kertas yang sekarang"), 0.0, 36.0, Kind::Plain, note.is_none()).clicked() {
                let name: String = if self.custom { format!("{}x{}", mm(self.media.w), mm(self.media.h)) } else { self.media.label() };
                self.presets.push(Preset { name: name.chars().take(preset::NAME).collect(), media: self.media.clone(), kind: self.kind.clone(), quality: self.quality });
            }
            if let Some(n) = note {
                ui.label(RichText::new(n).font(reg(12.5)).color(pl.muted));
            }
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(W, 44.0), Layout::right_to_left(Align::Center), |ui| {
                done = button(ui, tr("Done", "Selesai"), 0.0, 44.0, Kind::Primary, true).clicked();
            });
        });
        if done || m.should_close() {
            self.editing = false;
            // tombol tanpa nama tidak bisa dikenali
            self.presets.iter_mut().filter(|p| p.name.trim().is_empty()).for_each(|p| p.name = p.media.label().chars().take(preset::NAME).collect());
            self.save();
        }
    }

    fn stage(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let m = self.margins();
        let warn = self.clip.contains(&true) && self.tex.is_some();
        ui.horizontal(|ui| {
            ui.set_height(24.0);
            let info = tf!("{} · {} x {} mm · Printable area {} x {} mm", "{} · {} x {} mm · Area cetak {} x {} mm"; if self.custom { tr("Custom size", "Ukuran khusus").into() } else { self.media.label() }, mm(self.media.w), mm(self.media.h), mm(self.media.w - m[1] - m[3]), mm(self.media.h - m[0] - m[2]));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                label(ui, if warn { tr("Cut-off area", "Area terpotong") } else { tr("Unprintable area", "Area tak tercetak") }, reg(12.5), if warn { pl.warn_ink } else { pl.text2 });
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 10.0), Sense::hover());
                ui.painter().rect_filled(r, 0.0, Color32::WHITE);
                hatch(ui.painter(), r, warn);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, info, reg(12.5), pl.text2));
            });
        });
        let foot = if self.file.is_some() { 44.0 } else { 0.0 } + if warn { 42.0 } else { 0.0 };
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - foot).max(80.0)), Sense::hover());
        self.paper(ui, area);
        if warn {
            self.warning(ui, m);
        }
        if self.file.is_some() {
            let faces = self.faces();
            let n = faces.len();
            let (sheets, both) = (self.sheets(1), self.duplex());
            let where_ = |i: usize, back: bool| {
                let side = if back { tr("back", "belakang") } else { tr("front", "depan") };
                if both { tf!("Sheet {} of {}, {side}", "Lembar {} dari {}, {side}"; i + 1, sheets.len()) } else { tf!("Sheet {} of {}", "Lembar {} dari {}"; i + 1, sheets.len()) }
            };
            let t = match faces.get(self.page) {
                None => tr("No pages selected", "Tidak ada halaman terpilih").to_string(),
                Some(f) if self.layout != Spread::One => format!("{} · {}", where_(f.sheet, f.back), named(&f.side)),
                Some(f) => {
                    let mut t = tf!("Page {} of {n}", "Halaman {} dari {n}"; self.page + 1);
                    if both {
                        let at = sheets.iter().enumerate().find_map(|(i, s)| if s.front == f.side { Some((i, false)) } else if s.back.as_ref() == Some(&f.side) { Some((i, true)) } else { None });
                        t += &at.map_or(String::new(), |(i, back)| format!(" · {}", where_(i, back)));
                    }
                    t
                }
            };
            pager(ui, t, &mut self.page, n, true);
        }
    }

    fn paper(&mut self, ui: &mut Ui, area: Rect) {
        let back = self.want.as_ref().is_some_and(|w| w.1);
        let Grid { w, h, margins: m, cells, .. } = grid(&self.look(), self.file.as_ref().is_some_and(Open::wide), back);
        let safe = Rect::from_min_max(area.min + vec2(56.0, 28.0), area.max - vec2(56.0, 16.0));
        let k = (safe.width() / w).min(safe.height() / h).max(0.1);
        let size = (vec2(w, h) * k).round();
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

        if self.layout == Spread::Booklet {
            // garis lipat gambar teknik: panjang, pendek, panjang
            let x = r.center().x.round();
            p.extend(Shape::dashed_line_with_offset(&[pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.0, LIGHT.accent), &[14.0, 3.0], &[4.0, 4.0], 0.0));
        } else if self.file.is_none() && self.layout != Spread::One {
            for c in &cells {
                p.rect_stroke(Rect::from_min_size(r.min + vec2(c[0], c[1]) * k, vec2(c[2], c[3]) * k), 0, Stroke::new(1.0, LIGHT.border_off), StrokeKind::Inside);
            }
        }
        dimensions(&p, r, w, h, pl);
        let s = Stroke::new(1.0, pl.border_strong);
        if m[2] >= 10.0 {
            let x = r.right() + 12.0;
            p.line_segment([pos2(x, inner.bottom()), pos2(x, r.bottom())], s);
            let c = if self.clip[2] { pl.warn_ink } else { pl.text2 };
            p.text(pos2(x + 5.0, strips[2].center().y), Align2::LEFT_CENTER, format!("{} mm", mm(m[2])), num(12.5), c);
        }

        if self.file.is_none() {
            let c = r.center();
            if self.layout != Spread::One {
                p.rect_filled(Rect::from_center_size(c, vec2(200.0, 60.0)), 0, Color32::WHITE);
            }
            p.text(c - vec2(0.0, 12.0), Align2::CENTER_CENTER, if drag { tr("Drop to open", "Lepaskan untuk membuka") } else { tr("Drag a file here", "Tarik berkas ke sini") }, semi(16.0), LIGHT.text);
            p.text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, tr("or open one from the left panel", "atau buka lewat panel kiri"), reg(12.5), LIGHT.muted);
        }
    }

    fn warning(&mut self, ui: &mut Ui, m: [f32; 4]) {
        let pl = pal(ui);
        let names = [tr("top", "atas"), tr("right", "kanan"), tr("bottom", "bawah"), tr("left", "kiri")];
        let hit: Vec<usize> = (0..4).filter(|i| self.clip[*i]).collect();
        let text = match hit[..] {
            [i] => tf!("Content crosses the {} print margin ({} mm) and will be cut off.", "Isi melewati batas cetak {} ({} mm) dan akan terpotong."; names[i], mm(m[i])),
            _ => tr("Content crosses the printer's margins and will be cut off.", "Isi melewati batas cetak printer dan akan terpotong.").into(),
        };
        let w = ui.available_width().min(560.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - w) / 2.0);
            Frame::new().fill(pl.warn_bg).corner_radius(R).inner_margin(Margin::symmetric(10, 3)).show(ui, |ui| {
                ui.set_width(w - 22.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.scale != Scale::Fit && button(ui, tr("Fit", "Paskan"), 0.0, 30.0, Kind::Plain, true).clicked() {
                            self.scale = Scale::Fit;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, text, reg(14.0), pl.warn_ink));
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
                if button(ui, if stopping { tr("Cancelling", "Membatalkan") } else { tr("Cancel printing", "Batalkan cetakan") }, 0.0, 44.0, Kind::Plain, !stopping).clicked() {
                    j.run.cancel.store(true, Relaxed);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Spinner::new().size(16.0).color(pl.text2));
                    match j.trouble.as_deref().or(j.stay.then_some(tr("Still printing. Wait for it to finish, or cancel it first.", "Masih mencetak. Tunggu selesai atau batalkan dulu."))) {
                        Some(t) => label(ui, t, semi(14.0), pl.warn_ink),
                        None => label(ui, &j.text, reg(14.0), pl.text),
                    }
                });
                return;
            }
            let name = self.paper_name();
            let bad_size = self.custom && self.custom_media().is_err();
            let (text, ok) = match (&self.file, &pages) {
                _ if self.opening > 0 => (tr("Opening files", "Membuka berkas").to_string(), false),
                (None, _) => (tr("Choose a file first", "Pilih berkas dulu").to_string(), false),
                _ if matches!(self.link, Link::Lost(_)) => (tr("Printer not responding", "Printer tidak menjawab").into(), false),
                _ if self.caps().is_none() => (tr("Printer not connected", "Printer belum terhubung").into(), false),
                _ if bad_size => (tr("Check the paper size", "Ukuran kertas belum benar").into(), false),
                (_, Err(_)) => (tr("Check the page range", "Pilihan halaman belum benar").into(), false),
                (_, Ok(p)) if self.copies > 1 => (tf!("Print {} ({}) on {name}", "Cetak {} ({}) di {name}"; pages_of(p.len()), count(self.copies, "copy", "copies", "salinan")), true),
                (_, Ok(p)) => (tf!("Print {} on {name}", "Cetak {} di {name}"; pages_of(p.len())), true),
            };
            let w = (ui.painter().layout_no_wrap(text.clone(), semi(14.0), pl.text).size().x + 40.0).max(240.0);
            if button(ui, &text, w, 44.0, Kind::Primary, ok).clicked() {
                self.start(ui.ctx().clone());
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(e) = self.error.clone() {
                    if button(ui, tr("Close", "Tutup"), 0.0, 36.0, Kind::Plain, true).clicked() {
                        self.error = None;
                    }
                    ui.add(Label::new(RichText::new(e).font(reg(14.0)).color(pl.err_ink)).wrap());
                } else if let Some((n, _)) = &self.note {
                    label(ui, n, reg(14.0), pl.ok);
                } else if let (Some(_), Ok(p)) = (&self.file, &pages) {
                    let n = self.sheets(self.copies).len();
                    let head = format!("{} {name}{}", count(n, "sheet of", "sheets of", "lembar"), if self.duplex() { tr(", two-sided", " bolak-balik") } else { "" });
                    let (tail, bad) = if self.layout == Spread::One { verdict(p, &self.checked) } else { (tr("all pages fit", "semua halaman muat").into(), vec![]) };
                    // tombol di kanan dulu, supaya tulisan panjang yang mengalah
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let jump = bad.iter().find(|x| **x > self.page).or(bad.first()).copied().filter(|x| *x != self.page);
                        if let Some(x) = jump {
                            if button(ui, &tf!("Go to page {}", "Lihat halaman {}"; x + 1), 0.0, 36.0, Kind::Plain, true).clicked() {
                                self.page = x;
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, format!("{head} · {tail}"), reg(14.0), if bad.is_empty() { pl.text2 } else { pl.warn_ink }));
                    });
                } else {
                    label(ui, tr("No file open", "Belum ada berkas yang dibuka"), reg(14.0), pl.text2);
                }
            });
        });
    }

    fn start(&mut self, ctx: Context) {
        let sheets = self.sheets(self.copies);
        let (Some(c), Some(f), false) = (self.caps(), &self.file, sheets.is_empty()) else { return };
        let dpis = c.dpis.iter().copied().filter(|d| *d <= 600);
        let dpi = if self.quality == 3 { dpis.min() } else { dpis.max() }.unwrap_or(c.dpis[0]);
        let o = Order {
            printer: Printer { host: self.host.clone() },
            sources: f.sources.clone(),
            sheets,
            look: self.look(),
            kind: (self.kind != "stationery").then(|| self.kind.clone()),
            quality: self.quality,
            dpi,
            gray: self.gray,
        };
        self.error = None;
        self.note = None;
        self.job = Some(Job { run: worker::print(o, Out(self.out.0.clone(), ctx)), text: tr("Preparing", "Menyiapkan").into(), trouble: None, stay: false, flip: None, no_paper: None });
    }

    /// Peringatan, bukan penolakan: laporan printer bisa terlambat setelah traynya diisi.
    fn no_paper(&mut self, ctx: &Context) {
        let Some(j) = &mut self.job else { return };
        let Some(n) = j.no_paper else { return };
        if j.run.cancel.load(Relaxed) {
            return;
        }
        const W: f32 = 420.0;
        let pl = pal_of(ctx);
        modal(ctx, "kosong").show(ctx, |ui| {
            ui.set_width(W);
            let title = if n > 1 { tr("The tray still looks empty", "Tray masih terlihat kosong") } else { tr("Out of paper", "Kertas habis") };
            ui.label(RichText::new(title).font(semi(18.0)));
            let text = if n > 1 {
                tr("Push the paper all the way in, then check again. If it is already in place, print anyway.", "Dorong kertasnya sampai mentok, lalu cek lagi. Kalau sudah pas, tetap cetak saja.")
            } else {
                tr("The printer reports an empty tray. Add paper, then check again.", "Printer melaporkan traynya kosong. Isi kertas, lalu cek lagi.")
            };
            ui.label(RichText::new(text).font(reg(14.0)).color(pl.text2));
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(vec2(W, 44.0), Layout::right_to_left(Align::Center), |ui| {
                let again = button(ui, tr("Check again", "Cek lagi"), 0.0, 44.0, Kind::Primary, true).clicked();
                let force = button(ui, tr("Print anyway", "Tetap cetak"), 0.0, 36.0, Kind::Plain, true).clicked();
                if again || force {
                    j.no_paper = None;
                    let _ = j.run.answer.send(force);
                }
                if button(ui, tr("Cancel", "Batalkan"), 0.0, 36.0, Kind::Ghost, true).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    j.run.cancel.store(true, Relaxed);
                }
            });
        });
    }

    fn flip(&mut self, ctx: &Context) {
        let (look, wide) = (self.look(), self.file.as_ref().is_some_and(Open::wide));
        let Some(j) = &mut self.job else { return };
        let Some((k, n, front, back)) = j.flip.clone() else { return };
        let turned = grid(&look, wide, false).turn != 0;
        if j.run.cancel.load(Relaxed) {
            return;
        }
        let pl = pal_of(ctx);
        modal(ctx, "balik").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(tf!("Flip the paper: sheet {k} of {n}", "Balik kertas: lembar {k} dari {n}")).font(semi(16.0)));
            let (r, _) = ui.allocate_exact_size(vec2(400.0, 152.0), Sense::hover());
            let p = ui.painter();
            let sheet = |x: f32| Rect::from_center_size(pos2(r.left() + x, r.top() + 62.0), vec2(78.0, 110.0));
            let (a, b) = (sheet(80.0), sheet(320.0));
            for s in [a, b] {
                p.rect(s, 0.0, Color32::WHITE, Stroke::new(1.0, pl.border), StrokeKind::Outside);
            }
            p.rect_stroke(b, 0.0, Stroke::new(2.0, pl.accent), StrokeKind::Outside);
            for i in 0..if turned { 0 } else { 9 } {
                let y = a.top() + 14.0 + i as f32 * 10.0;
                p.line_segment([pos2(a.left() + 10.0, y), pos2(a.right() - if i % 4 == 3 { 34.0 } else { 10.0 }, y)], Stroke::new(1.5, LIGHT.border_off));
            }
            // halaman rebah: barisnya tegak, bagian atasnya di kanan
            for i in 0..if turned { 5 } else { 0 } {
                let x = a.right() - 14.0 - i as f32 * 12.0;
                for (top, end) in [(a.top() + 10.0, a.center().y - 6.0), (a.center().y + 6.0, a.bottom() - 10.0)] {
                    p.line_segment([pos2(x, top), pos2(x, if i == 4 { end - 16.0 } else { end })], Stroke::new(if i == 0 { 3.0 } else { 1.5 }, LIGHT.border_off));
                }
            }
            p.text(a.center_bottom() + vec2(0.0, 8.0), Align2::CENTER_TOP, tf!("{}, done", "{}, sudah jadi"; capital(&front)), reg(12.5), pl.text2);
            p.text(b.center_bottom() + vec2(0.0, 8.0), Align2::CENTER_TOP, tf!("{}, still blank", "{}, masih kosong"; capital(&back)), semi(12.0), pl.text);
            let (from, to) = (pos2(a.right() + 20.0, a.center().y), pos2(b.left() - 20.0, a.center().y));
            p.line_segment([from, to], Stroke::new(1.5, pl.text2));
            draw(p, Icon::Right, to - vec2(2.0, 0.0), pl.text2);
            p.text(from.lerp(to, 0.5) - vec2(0.0, 12.0), Align2::CENTER_CENTER, tr("flip sideways", "balik ke samping"), reg(12.5), pl.text2);
            ui.label(tr("1. Let the ink dry, then remove any other paper from the tray.", "1. Tunggu tinta kering, lalu kosongkan tray dari kertas lain."));
            let hold = if turned { tr("Hold it tall, with the tops of the pages pointing right. ", "Pegang tegak, dengan bagian atas halaman menghadap ke kanan. ") } else { "" };
            ui.label(tf!("2. Take the sheet with {front}. {hold}Flip it sideways like a book page, keeping the top edge at the top, then put it in the tray.", "2. Ambil lembar berisi {front}. {hold}Balik ke samping seperti halaman buku, tepi atas tetap di atas, lalu masukkan ke tray."));
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(400.0, 44.0), Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &tf!("Print {back}", "Cetak {back}"), 0.0, 44.0, Kind::Primary, true).clicked() {
                    j.flip = None;
                    let _ = j.run.answer.send(true);
                }
                if button(ui, tr("Cancel the rest", "Batalkan sisanya"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    j.run.cancel.store(true, Relaxed);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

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
            } else if let Some(b) = self.scan.busy.as_mut().or(self.copy.busy.as_mut()) {
                b.stay = true;
            } else if let Some(s) = &mut self.scan.saving {
                s.close = true;
            } else {
                self.scan.closing = true;
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && self.idle() {
            self.open(dropped);
        }

        let pl = pal(ui);
        egui::Panel::top("kepala").exact_size(HEADER).frame(Frame::new().fill(pl.panel).inner_margin(Margin::symmetric(16, 0))).show_separator_line(self.mode != Mode::Menu).show(ui, |ui| self.header(ui));
        match self.mode {
            Mode::Menu => {
                let frame = Frame::new().fill(pl.panel).inner_margin(Margin::symmetric(16, 4));
                egui::CentralPanel::default().frame(frame).show(ui, |ui| self.menu(ui));
            }
            Mode::Print => self.print_screen(ui),
            Mode::Scan | Mode::Copy => {
                let v = if self.mode == Mode::Copy { &mut self.copy } else { &mut self.scan };
                let blocked = match self.link {
                    Link::Online(_) => None,
                    Link::Lost(_) => Some(tr("Printer not responding", "Printer tidak menjawab")),
                    _ => Some(tr("Printer not connected", "Printer belum terhubung")),
                };
                bottom_panel("pindai-bawah", pl).show(ui, |ui| v.bottom(ui, blocked, &mut self.error, &self.out));
                side_panel("pindai-atur", pl).show(ui, |ui| {
                    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        ui.set_max_width(CARD);
                        ui.add_enabled_ui(!v.working(), |ui| v.rail(ui, blocked.is_none()));
                    });
                });
                egui::CentralPanel::default().frame(stage_frame(pl)).show(ui, |ui| v.stage(ui));
            }
        }
        self.scan.guard(&ctx, &mut self.error, &self.out);
        // menyimpan sambil menutup: kemajuannya harus terlihat, dan jangan sampai cetakan dimulai di tengahnya
        if self.scan.saving.is_some() && self.mode != Mode::Scan {
            self.go(Mode::Scan);
        }
        if let Some(replace) = self.scan.ask.take().or(self.copy.ask.take()) {
            self.start_scan(replace);
        }
        if std::mem::take(&mut self.copy.print) {
            self.copy_pages();
        }
        if self.mode == Mode::Print {
            self.flip(&ctx);
            self.no_paper(&ctx);
            self.edit_presets(&ctx);
            self.refresh();
        }
    }
}

/// Garis ukuran gambar teknik di atas dan kiri kertas: ujungnya ditandai garis miring, angka tegaknya sejajar garis.
pub fn dimensions(p: &Painter, r: Rect, w: f32, h: f32, pl: &Pal) {
    let s = Stroke::new(1.0, pl.border);
    let (y, x) = (r.top() - 12.0, r.left() - 12.0);
    let tick = |q: Pos2| p.line_segment([q + vec2(-3.5, 3.5), q + vec2(3.5, -3.5)], Stroke::new(1.5, pl.border_strong));
    for q in [r.left(), r.right()] {
        p.line_segment([pos2(q, r.top() - 4.0), pos2(q, r.top() - 18.0)], s);
        tick(pos2(q, y));
    }
    for q in [r.top(), r.bottom()] {
        p.line_segment([pos2(r.left() - 4.0, q), pos2(r.left() - 18.0, q)], s);
        tick(pos2(x, q));
    }
    let text = |v: f32| p.layout_no_wrap(format!("{} mm", mm(v)), num(12.5), pl.text2);
    let g = text(w);
    let (half, c) = (g.size() / 2.0, r.center());
    p.line_segment([pos2(r.left(), y), pos2(c.x - half.x - 6.0, y)], s);
    p.line_segment([pos2(c.x + half.x + 6.0, y), pos2(r.right(), y)], s);
    p.galley((pos2(c.x, y) - half).round(), g, pl.text2);
    let g = text(h);
    let half = g.size() / 2.0;
    p.line_segment([pos2(x, r.top()), pos2(x, c.y - half.x - 6.0)], s);
    p.line_segment([pos2(x, c.y + half.x + 6.0), pos2(x, r.bottom())], s);
    p.add(epaint::TextShape::new(pos2(x - half.y, c.y + half.x).round(), g, pl.text2).with_angle(-std::f32::consts::FRAC_PI_2));
}

pub fn modal(ctx: &Context, id: &str) -> Modal {
    let pl = pal_of(ctx);
    let look = Frame::new().fill(pl.raised).stroke(Stroke::new(1.0, pl.line)).shadow(pl.shadow()).corner_radius(CARD_R).inner_margin(24);
    Modal::new(Id::unique(id)).backdrop_color(Color32::from_black_alpha(120)).frame(look)
}

fn media_text(m: &Media) -> String {
    format!("{} ({} x {} mm)", m.label(), mm(m.w), mm(m.h))
}

/// Kelompok di daftar ukuran: 0 dokumen, 1 foto, 2 amplop dan kartu.
fn group(m: &Media) -> usize {
    let l = m.label();
    if l.starts_with(tr("Photo", "Foto")) { 1 } else if l.starts_with(tr("Envelope", "Amplop")) || l.starts_with(tr("Card", "Kartu")) { 2 } else { 0 }
}

fn field<'a>(s: &'a mut String, hint: &str, w: f32, ink: Color32) -> TextEdit<'a> {
    TextEdit::singleline(s).hint_text(RichText::new(hint).color(ink)).desired_width(w).margin(Margin::symmetric(10, 8))
}

const HEADER: f32 = 60.0;
/// Tinggi satu baris daftar berkas.
const ROW: f32 = 34.0;

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn quality_label(q: i32) -> &'static str {
    match q {
        3 => tr("Draft", "Draf"),
        5 => tr("Best", "Terbaik"),
        _ => "Normal",
    }
}

fn card_frame(pl: &Pal) -> Frame {
    Frame::new().fill(pl.raised).stroke(Stroke::new(1.0, pl.line)).corner_radius(CARD_R).inner_margin(12)
}

pub fn side_panel(id: &'static str, pl: &Pal) -> egui::Panel {
    let frame = Frame::new().fill(pl.panel).inner_margin(Margin { left: 16, right: 12, top: 12, bottom: 8 });
    egui::Panel::left(id).exact_size(CARD + 28.0).resizable(false).frame(frame)
}

pub fn bottom_panel(id: &'static str, pl: &Pal) -> egui::Panel {
    let frame = Frame::new().fill(pl.panel).inner_margin(Margin::symmetric(16, 0));
    egui::Panel::bottom(id).exact_size(68.0).frame(frame)
}

pub fn stage_frame(pl: &Pal) -> Frame {
    Frame::new().fill(pl.stage).inner_margin(Margin::symmetric(16, 8))
}

/// Satu kelompok setelan dalam kartunya sendiri.
pub fn section(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let pl = pal(ui);
    card_frame(pl).show(ui, |ui| {
        ui.set_width(INNER);
        ui.label(RichText::new(name).font(semi(15.0)));
        add(ui);
    });
    ui.add_space(4.0);
}

/// Seperti `section`, dengan tombol kecil di kanan judulnya (ditulis dari kanan).
fn section_with(ui: &mut Ui, name: &str, actions: impl FnOnce(&mut Ui), add: impl FnOnce(&mut Ui)) {
    let pl = pal(ui);
    card_frame(pl).show(ui, |ui| {
        ui.set_width(INNER);
        ui.allocate_ui_with_layout(vec2(INNER, 28.0), Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            actions(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| label(ui, name, semi(15.0), pl.text));
        });
        add(ui);
    });
    ui.add_space(4.0);
}

pub fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui, Id)) {
    let pl = pal(ui);
    ui.horizontal(|ui| {
        let id = ui.allocate_ui_with_layout(vec2(86.0, 36.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(86.0);
            label(ui, name, reg(14.0), pl.text2).id
        });
        add(ui, id.inner);
    });
}

/// Tombol kembali: panah kiri dan tulisan "Menu".
fn back(ui: &mut Ui, on: bool) -> Response {
    let pl = pal(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(84.0, 36.0), if on { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && on, FADE);
    let fill = if resp.is_pointer_button_down_on() && on { pl.active } else { pl.control.lerp_to_gamma(pl.hover, t) };
    let ink = if on { pl.text } else { pl.muted };
    let p = ui.painter();
    p.rect_filled(r, R, if on { fill } else { pl.disabled });
    draw(p, Icon::Left, pos2(r.left() + 18.0, r.center().y), ink);
    p.text(pos2(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, "Menu", reg(14.0), ink);
    if resp.has_focus() {
        focus_ring(ui, r, R);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, "Menu"));
    if on { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Nama tinta, persennya, dan apakah hampir habis. Persen di luar 0..=100 berarti tidak diketahui.
fn ink_text(name: &str, pct: i32) -> (bool, &'static str, String, bool) {
    let color = name.contains("color") || name.contains("colour");
    let known = (0..=100).contains(&pct);
    let title = if !known { tr("Ink", "Tinta") } else if color { tr("Color", "Warna") } else { tr("Black", "Hitam") };
    (color, title, if known { format!("{pct}%") } else { "--".into() }, (0..15).contains(&pct))
}

/// Kartrid warna berisi tiga tinta dalam satu wadah, jadi isinya dibagi sian, magenta, dan kuning.
fn ink_bar(p: &Painter, r: Rect, color: bool, low: bool, pct: i32, pl: &Pal) {
    let round = (r.height() / 2.0) as u8;
    p.rect_filled(r, round, pl.control);
    let w = r.width() * pct.clamp(0, 100) as f32 / 100.0;
    if w <= 0.0 {
        return;
    }
    let full = Rect::from_min_size(r.min, vec2(w, r.height()));
    if low || !color {
        p.rect_filled(full, round, if low { pl.warn } else { pl.text2 });
        return;
    }
    for (i, ink) in pl.cmy.into_iter().enumerate() {
        let part = Rect::from_min_size(r.min + vec2(w / 3.0 * i as f32, 0.0), vec2(w / 3.0, r.height()));
        let c = CornerRadius { nw: if i == 0 { round } else { 0 }, sw: if i == 0 { round } else { 0 }, ne: if i == 2 { round } else { 0 }, se: if i == 2 { round } else { 0 } };
        p.rect_filled(part, c, ink);
    }
}

fn ink_small(ui: &mut Ui, name: &str, pct: i32) {
    let pl = pal(ui);
    let (color, title, value, low) = ink_text(name, pct);
    let (r, _) = ui.allocate_exact_size(vec2(36.0, 6.0), Sense::hover());
    ink_bar(ui.painter(), r, color, low, pct, pl);
    let font = if low { semi(12.5) } else { reg(12.5) };
    ui.label(RichText::new(format!("{title} {value}")).font(font).color(if low { pl.warn_ink } else { pl.text2 }));
    ui.add_space(8.0);
}

/// Lebar baris tinta di kartu printer.
const INK: f32 = 216.0;

fn ink_large(ui: &mut Ui, name: &str, pct: i32) {
    let pl = pal(ui);
    let (color, title, value, low) = ink_text(name, pct);
    let (ink, font) = if low { (pl.warn_ink, semi(14.0)) } else { (pl.text2, reg(14.0)) };
    let (r, resp) = ui.allocate_exact_size(vec2(INK, 22.0), Sense::hover());
    let p = ui.painter();
    p.text(r.left_center(), Align2::LEFT_CENTER, title, font, ink);
    p.text(r.right_center(), Align2::RIGHT_CENTER, &value, num(13.0), ink);
    ink_bar(p, Rect::from_center_size(r.center() + vec2(8.0, 0.0), vec2(112.0, 6.0)), color, low, pct, pl);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{title} {value}")));
}

/// Logo yang sama dengan aset/ikon.png: lembar di antara empat sudut.
fn logo(p: &Painter, r: Rect) {
    p.rect_filled(r, R, LIGHT.accent);
    let s = Stroke::new(1.5, Color32::WHITE);
    let c = r.shrink(4.5);
    for (o, x, y) in [(c.left_top(), 4.0, 4.0), (c.right_top(), -4.0, 4.0), (c.left_bottom(), 4.0, -4.0), (c.right_bottom(), -4.0, -4.0)] {
        p.line(vec![o + vec2(x, 0.0), o, o + vec2(0.0, y)], s);
    }
    p.rect_filled(Rect::from_center_size(r.center(), vec2(10.0, 14.0)), 0.0, Color32::WHITE);
}

/// Printer serbaguna rumahan yang umum, digambar garis saja.
fn printer_art(p: &Painter, r: Rect, pl: &Pal) {
    let at = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(r.min + vec2(x0, y0), r.min + vec2(x1, y1));
    let s = Stroke::new(1.5, pl.text2);
    p.rect_stroke(at(14.0, 2.0, 42.0, 16.0), 0, s, StrokeKind::Inside);
    p.rect(at(3.0, 14.0, 53.0, 36.0), 4, pl.raised, s, StrokeKind::Inside);
    p.circle_filled(r.min + vec2(46.0, 20.5), 1.5, pl.text2);
    p.rect(at(12.0, 27.0, 44.0, 46.0), 0, pl.raised, s, StrokeKind::Inside);
    for (y, x) in [(34.0, 38.0), (39.0, 31.0)] {
        p.line_segment([r.min + vec2(18.0, y), r.min + vec2(x, y)], s);
    }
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

/// Ubin besar di menu: satu kontrol, digambar sendiri.
fn tile(ui: &mut Ui, size: Vec2, title: &str, sub: &str, ink: Color32, art: fn(&Painter, Rect, &Pal)) -> Response {
    let pl = pal(ui);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
    let fill = if resp.is_pointer_button_down_on() { pl.control } else { pl.raised.lerp_to_gamma(pl.hover, t) };
    let p = ui.painter();
    p.rect(r, CARD_R, fill, Stroke::new(1.0, pl.line.lerp_to_gamma(pl.border, t)), StrokeKind::Inside);
    let pic = Rect::from_min_size(r.min + vec2(16.0, 16.0), vec2(size.y * 0.68, size.y - 32.0));
    art(p, pic, pl);
    let x = pic.right() + 20.0;
    let wrap = |t: &str, f, c| p.layout(t.into(), f, c, r.right() - 16.0 - x);
    let (head, body) = (wrap(title, semi(18.0), pl.text), wrap(sub, reg(14.0), ink));
    let y = r.center().y - (head.size().y + 6.0 + body.size().y) / 2.0;
    let below = y + head.size().y + 6.0;
    p.galley(pos2(x, y), head, pl.text);
    p.galley(pos2(x, below), body, ink);
    if resp.has_focus() {
        focus_ring(ui, r, CARD_R);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {sub}")));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Pilihan ketiga di menu. Lebih rendah dari dua ubin di atasnya karena gabungan keduanya, bukan pekerjaan baru.
fn copy_tile(ui: &mut Ui, w: f32) -> Response {
    let pl = pal(ui);
    let (title, sub) = (tr("Photocopy", "Fotokopi"), tr("Scan paper, check the preview, then print copies", "Pindai kertas, periksa pratinjaunya, lalu cetak salinannya"));
    let (r, resp) = ui.allocate_exact_size(vec2(w, 72.0), Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), FADE);
    let fill = if resp.is_pointer_button_down_on() { pl.control } else { pl.raised.lerp_to_gamma(pl.hover, t) };
    let p = ui.painter();
    p.rect(r, CARD_R, fill, Stroke::new(1.0, pl.line.lerp_to_gamma(pl.border, t)), StrokeKind::Inside);
    // dua lembar yang sama: asli dengan sudut bertanda, dan salinannya
    let sheet = |x: f32| Rect::from_min_size(pos2(r.left() + x, r.center().y - 21.0).round(), vec2(30.0, 42.0));
    for s in [sheet(20.0), sheet(74.0)] {
        p.rect(s, 0, Color32::WHITE, Stroke::new(1.0, pl.border), StrokeKind::Outside);
        for (i, e) in [22.0, 22.0, 14.0, 22.0, 18.0].into_iter().enumerate() {
            let y = s.top() + 9.0 + i as f32 * 6.0;
            p.line_segment([pos2(s.left() + 5.0, y), pos2(s.left() + 5.0 + e - 2.0, y)], Stroke::new(1.5, LIGHT.border));
        }
    }
    let o = sheet(20.0).min - vec2(4.0, 4.0);
    p.line(vec![o + vec2(0.0, 11.0), o, o + vec2(11.0, 0.0)], Stroke::new(2.0, pl.accent));
    draw(p, Icon::Right, pos2(r.left() + 62.0, r.center().y), pl.text2);
    let x = r.left() + 128.0;
    let head = p.layout_no_wrap(title.into(), semi(18.0), pl.text);
    let wide = head.size().x;
    p.galley(pos2(x, r.center().y - head.size().y / 2.0), head, pl.text);
    let mut job = egui::text::LayoutJob::simple(sub.into(), reg(14.0), pl.text2, r.right() - 16.0 - x - wide - 20.0);
    job.wrap.max_rows = 2;
    let body = p.layout_job(job);
    p.galley(pos2(x + wide + 20.0, r.center().y - body.size().y / 2.0 + 1.0), body, pl.text2);
    if resp.has_focus() {
        focus_ring(ui, r, CARD_R);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {sub}")));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Lembar B5 kecil dengan garis ukuran, dan tepi tak tercetak diarsir.
fn print_art(p: &Painter, panel: Rect, pl: &Pal) {
    let h = panel.height() - 20.0;
    let r = Rect::from_min_size((panel.min + vec2(20.0, 20.0)).round(), vec2(h * 182.0 / 257.0, h).round());
    dimensions(p, r, 182.0, 257.0, pl);
    p.add(pl.shadow().as_shape(r, 0));
    p.rect_filled(r, 0.0, Color32::WHITE);
    let inner = Rect::from_min_max(r.min + vec2(7.0, 7.0), r.max - vec2(7.0, 18.0));
    for s in [
        Rect::from_min_max(r.min, pos2(r.right(), inner.top())),
        Rect::from_min_max(pos2(r.left(), inner.bottom()), r.max),
        Rect::from_min_max(pos2(r.left(), inner.top()), pos2(inner.left(), inner.bottom())),
        Rect::from_min_max(pos2(inner.right(), inner.top()), pos2(r.right(), inner.bottom())),
    ] {
        hatch(p, s, false);
    }
    let body = inner.shrink(7.0);
    p.line_segment([body.left_top() + vec2(0.0, 3.0), body.left_top() + vec2(body.width() * 0.6, 3.0)], Stroke::new(3.0, LIGHT.text2));
    let mut y = body.top() + 14.0;
    let mut i = 0;
    while y < body.bottom() - 30.0 {
        let end = if i % 4 == 3 { body.left() + body.width() * 0.55 } else { body.right() };
        p.line_segment([pos2(body.left(), y), pos2(end, y)], Stroke::new(1.5, LIGHT.border));
        y += 8.0;
        i += 1;
    }
    p.rect_filled(Rect::from_min_max(pos2(body.left(), body.bottom() - 24.0), body.max), 2, LIGHT.accent_subtle);
}

/// Kaca scanner dengan lembar didorong ke sudut kiri atas yang bertanda.
fn scan_art(p: &Painter, panel: Rect, pl: &Pal) {
    let h = panel.height();
    let body = Rect::from_center_size(panel.center(), vec2(h * 0.78, h).round());
    p.rect(body, R, pl.control, Stroke::new(1.0, pl.border), StrokeKind::Inside);
    let glass = body.shrink(12.0);
    p.rect(glass, 0, pl.track, Stroke::new(1.0, pl.border), StrokeKind::Inside);
    let sheet = Rect::from_min_size(glass.min + vec2(2.0, 2.0), (glass.size() * 0.76).round());
    p.rect_filled(sheet, 0.0, Color32::WHITE);
    for i in 0..5 {
        let y = sheet.top() + 14.0 + i as f32 * 9.0;
        p.line_segment([pos2(sheet.left() + 9.0, y), pos2(sheet.right() - if i == 4 { 28.0 } else { 9.0 }, y)], Stroke::new(1.5, LIGHT.border_off));
    }
    let o = glass.min - vec2(5.0, 5.0);
    p.line(vec![o + vec2(0.0, 20.0), o, o + vec2(20.0, 0.0)], Stroke::new(2.5, pl.accent));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ringkasan_pemeriksaan() {
        let (ok, cut) = (Some([false; 4]), Some([false, false, true, false]));
        assert_eq!(verdict(&[0, 1], &[ok, None]), ("checking 1 of 2 pages".into(), vec![]));
        assert_eq!(verdict(&[0, 1], &[ok, ok, cut]), ("all pages fit".into(), vec![]));
        assert_eq!(verdict(&[2, 0, 2], &[ok, None, cut]), ("page 3 cut off".into(), vec![2]));
        assert_eq!(verdict(&[0, 1, 2, 3, 4, 5], &[cut; 6]).0, "pages 1, 2, 3, 4 and 2 more cut off");
    }

    #[test]
    fn skala_setelan_kertas() {
        let (a4, b5) = (Media::known("iso_a4_210x297mm").unwrap(), Media::known("jis_b5_182x257mm").unwrap());
        assert!(paper_scale(&b5, Some((182.0, 257.0))) == Scale::Actual);
        assert!(paper_scale(&b5, Some((257.2, 181.9))) == Scale::Actual);
        assert!(paper_scale(&b5, Some((210.0, 297.0))) == Scale::Fit);
        assert!(paper_scale(&a4, Some((182.0, 257.0))) == Scale::Fit && paper_scale(&a4, None) == Scale::Fit);
    }

    fn buka(a: &mut App, s: Source, pages: usize) {
        a.opening = 1;
        a.out.0.send(Msg::Opened(vec![s], Ok(vec![(vec![(210.0, 297.0); pages], false)]))).unwrap();
        a.receive(&a.out.1.clone());
    }

    fn pindaian(gray: bool) -> crate::worker::Shot {
        let page = Page { jpeg: Default::default(), px: (2480, 3508), dpi: 300, gray, turn: 0, edge: None, whole: false, found: false };
        crate::worker::Shot { raw: (page, image::RgbImage::new(1, 1)), clean: None }
    }

    #[test]
    fn fotokopi_tidak_membekas() {
        let ctx = Context::default();
        let mut a = App::build(&ctx, "\n\ncustom_fitprint_100.5x150mm\nTerang\nen\n");
        assert_eq!((a.custom, a.media.w, a.cw.as_str(), a.ch.as_str()), (true, 100.5, "100.5", "150"));
        let file = || Source::File("a.pdf".into());
        buka(&mut a, file(), 2);
        (a.scale, a.gray) = (Scale::Actual, false);
        for round in 0..2 {
            a.copy.busy = Some(Busy { cancel: Default::default(), replace: None, stay: false, auto: true });
            a.out.0.send(Msg::Scanned(Ok(Some(pindaian(true))))).unwrap();
            a.receive(&ctx);
            a.copy_pages();
            assert_eq!((a.copy.sheets().count(), a.gray, a.scale), (1, true, Scale::Fit), "putaran {round}");
            buka(&mut a, Source::Scan(Default::default()), 1);
            // gagal mencetak: halamannya masih ada; berhasil: tidak ikut tercetak lagi
            a.out.0.send(Msg::Finished(Ok(false))).unwrap();
            a.receive(&ctx);
            assert_eq!((a.copy.sheets().count(), a.gray), (1, true));
            a.out.0.send(Msg::Finished(Ok(true))).unwrap();
            a.receive(&ctx);
            assert_eq!(a.copy.sheets().count(), 0);
        }
        buka(&mut a, file(), 2);
        assert_eq!((a.scale, a.gray, a.before_copy), (Scale::Actual, false, None));
        // setelan yang dipilih sesudahnya tidak diutak-atik lagi
        a.gray = true;
        buka(&mut a, file(), 2);
        assert!(a.gray);
    }

    #[test]
    fn setelan_cetak() {
        let ctx = Context::default();
        let mut a = App::build(&ctx, "");
        buka(&mut a, Source::File("a.pdf".into()), 4);
        a.duplex = true;
        assert!(a.duplex());
        a.kind = GLOSSY.into();
        assert!(!a.duplex() && a.sheets(1).len() == 4);
        // rentang di luar isi berkas tidak menyisakan gambar lama
        (a.kind, a.layout) = ("stationery".into(), Spread::Two);
        a.refresh();
        a.tex = Some(ctx.load_texture("x", ColorImage::example(), Default::default()));
        a.range = "99".into();
        a.refresh();
        assert!(a.tex.is_none() && a.want.is_none());
        a.range.clear();
        a.refresh();
        assert!(a.want.is_some());
    }

    #[test]
    fn kelompok_berkas() {
        let a4 = (210.0, 297.0);
        let f = vec![(vec![a4, a4], false), (vec![a4], false), (vec![a4], true), (vec![a4], true), (vec![a4], false)];
        // foto berurutan boleh satu lembar, dokumen tidak
        assert_eq!(Open::new(vec![], f).group, [0, 0, 1, 2, 2, 3]);
    }
}
