//! Layar pindai: setelan di kiri, halaman di tengah, tombol di bawah, dan penjaga halaman yang belum disimpan.
use crate::{
    app::{dimensions, modal, row, section, FIELD, INNER},
    lang::{count, pages, tf, tr},
    ocr,
    scan::{Page, Setup},
    style::*,
    worker::{self, Out, Shot, Shown},
};
use eframe::egui::*;
use image::RgbImage;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc,
    },
};

/// Nama dan ukuran kertas di kaca, mm
const PAPERS: [(&str, f32, f32); 3] = [("A4", 210.0, 297.0), ("B5", 182.0, 257.0), ("A5", 148.0, 210.0)];

/// Pilihan ketajaman; scanner yang tidak punya salah satunya memakai yang terdekat
const DPIS: [u32; 6] = [150, 200, 300, 400, 600, 1200];

pub struct Sheet {
    id: u64,
    page: Page,
    /// Versi satunya (apa adanya atau rapi), yang sedang tidak dipakai
    other: Option<Shown>,
    /// Yang dipakai adalah versi rapi
    clean: bool,
    // shortcut: satu pratinjau (sekitar 3 MB) per halaman tetap di memori; simpan ke disk kalau dokumen ratusan halaman
    look: RgbImage,
    /// Dipindai dengan ukuran Otomatis
    auto: bool,
}

pub struct Busy {
    pub cancel: Arc<AtomicBool>,
    /// Halaman yang dipindai ulang; None = halaman baru
    pub replace: Option<usize>,
    /// Jendela sempat diminta ditutup selagi memindai
    pub stay: bool,
    /// Dipindai dengan ukuran Otomatis
    pub auto: bool,
}

pub struct Saving {
    /// Halaman yang sedang dibaca teksnya, dari; (0, 0) = belum mulai atau tidak diminta
    at: (usize, usize),
    /// Tutup jendela setelah tersimpan
    pub close: bool,
}

pub struct ScanView {
    /// Layar ini dipakai untuk fotokopi, bukan menyimpan PDF
    copying: bool,
    /// Halaman baru memakai versi rapinya; mengikuti pilihan terakhir pengguna
    clean: bool,
    /// Teks di PDF bisa dicari; None = Windows ini tidak punya pengenal teks
    text: Option<bool>,
    pub saving: Option<Saving>,
    /// Tombol lanjut ke cetak ditekan
    pub print: bool,
    /// Urutan di PAPERS; None = Otomatis
    paper: Option<usize>,
    gray: bool,
    dpi: u32,
    pages: Vec<Sheet>,
    at: usize,
    next_id: u64,
    /// Pesan tersimpan untuk halaman yang sekarang; None setelah ada perubahan apa pun
    saved: Option<String>,
    removed: Option<(usize, Sheet)>,
    pub busy: Option<Busy>,
    /// Tombol pindai ditekan; isinya halaman yang diganti
    pub ask: Option<Option<usize>>,
    /// Dialog "belum disimpan" sedang tampil
    pub closing: bool,
    tex: Option<(u64, TextureHandle)>,
}

/// Tambahkan .pdf kalau belum ada; true kalau ditambahkan.
fn pdf_name(p: PathBuf) -> (PathBuf, bool) {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return (p, false);
    }
    // bukan set_extension: "catatan v1.2" tidak boleh menjadi "catatan v1.pdf"
    let mut s = p.into_os_string();
    s.push(".pdf");
    (s.into(), true)
}

/// Koordinat tekstur untuk sudut kiri atas, kanan atas, kanan bawah, dan kiri bawah di layar.
/// Pratinjau belum diputar dan belum dipotong, jadi yang diatur koordinatnya.
fn uv(crop: [u32; 4], px: (u32, u32), turn: u8) -> [Pos2; 4] {
    let [x, y, w, h] = crop.map(|v| v as f32);
    let (pw, ph) = (px.0 as f32, px.1 as f32);
    let (a, b) = (pos2(x / pw, y / ph), pos2((x + w) / pw, (y + h) / ph));
    let corners = [a, pos2(b.x, a.y), b, pos2(a.x, b.y)];
    std::array::from_fn(|i| corners[(i + 4 - turn as usize % 4) % 4])
}

/// "B5 · " kalau ukurannya cocok dengan kertas yang dikenal, tegak atau mendatar.
fn paper_prefix(w: f32, h: f32) -> String {
    PAPERS.iter().find(|p| (w.min(h) - p.1).abs() <= 2.5 && (w.max(h) - p.2).abs() <= 2.5).map_or(String::new(), |p| format!("{} · ", p.0))
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl ScanView {
    pub fn new(copying: bool) -> Self {
        let text = (!copying && ocr::available()).then_some(true);
        ScanView { copying, clean: true, text, saving: None, print: false, paper: None, gray: false, dpi: 300, pages: vec![], at: 0, next_id: 0, saved: None, removed: None, busy: None, ask: None, closing: false, tex: None }
    }

    pub fn setup(&self) -> Setup {
        // Otomatis: ukuran A4 hanya untuk menggambar lembar kosong
        let (_, w, h) = PAPERS[self.paper.unwrap_or(0)];
        Setup { w, h, gray: self.gray, dpi: self.dpi, auto: self.paper.is_none() }
    }

    pub fn unsaved(&self) -> bool {
        !self.copying && !self.pages.is_empty() && self.saved.is_none()
    }

    /// Sedang memindai atau menyimpan
    pub fn working(&self) -> bool {
        self.busy.is_some() || self.saving.is_some()
    }

    pub fn sheets(&self) -> impl Iterator<Item = &Page> {
        self.pages.iter().map(|s| &s.page)
    }

    /// "3 halaman belum disimpan"
    pub fn unsaved_text(&self) -> String {
        tf!("{} not saved yet", "{} belum disimpan"; pages(self.pages.len()))
    }

    fn changed(&mut self) {
        self.saved = None;
        self.removed = None;
    }

    fn sheet(&mut self, shot: Shot, auto: bool) -> Sheet {
        self.next_id += 1;
        let id = self.next_id;
        match shot.clean {
            Some((page, look)) if self.clean => Sheet { id, page, look, other: Some(shot.raw), clean: true, auto },
            other => Sheet { id, page: shot.raw.0, look: shot.raw.1, other, clean: false, auto },
        }
    }

    /// Tukar halaman ini antara versi rapi dan apa adanya; halaman berikutnya ikut pilihan ini.
    fn set_clean(&mut self, on: bool) {
        self.next_id += 1;
        let id = self.next_id;
        if let Some(s) = self.pages.get_mut(self.at).filter(|s| s.clean != on) {
            let Some((page, look)) = &mut s.other else { return };
            page.turn = s.page.turn;
            std::mem::swap(page, &mut s.page);
            std::mem::swap(look, &mut s.look);
            (s.clean, s.id) = (on, id);
            self.clean = on;
            self.changed();
        }
    }

    /// Terima hasil pindai. Kalau gagal atau dibatalkan, halaman yang ada tidak disentuh.
    pub fn finish(&mut self, r: Result<Option<Shot>, String>) -> Result<(), String> {
        let Some(b) = self.busy.take() else { return Ok(()) };
        if b.cancel.load(Relaxed) {
            return Ok(());
        }
        if let Some(shot) = r? {
            let s = self.sheet(shot, b.auto);
            match b.replace.filter(|i| *i < self.pages.len()) {
                Some(i) => {
                    self.pages[i] = s;
                    self.at = i;
                }
                None => {
                    self.pages.push(s);
                    self.at = self.pages.len() - 1;
                }
            }
            self.changed();
        }
        Ok(())
    }

    fn rotate(&mut self) {
        if let Some(s) = self.pages.get_mut(self.at) {
            s.page.turn = (s.page.turn + 1) % 4;
            self.changed();
        }
    }

    fn set_whole(&mut self, whole: bool) {
        if let Some(s) = self.pages.get_mut(self.at).filter(|s| s.page.whole != whole) {
            s.page.whole = whole;
            self.changed();
        }
    }

    fn delete(&mut self) {
        if self.at < self.pages.len() {
            let s = self.pages.remove(self.at);
            self.changed();
            self.removed = Some((self.at, s));
            self.at = self.at.min(self.pages.len().saturating_sub(1));
        }
    }

    fn undo(&mut self) {
        if let Some((i, s)) = self.removed.take() {
            self.pages.insert(i, s);
            self.at = i;
            self.saved = None;
        }
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.at = 0;
        self.tex = None;
        self.changed();
    }

    /// Pilih nama lalu simpan di latar; true kalau penyimpanan dimulai.
    fn save(&mut self, error: &mut Option<String>, out: &Out, close: bool) -> bool {
        *error = None;
        let dialog = rfd::FileDialog::new().set_title(tr("Save scan", "Simpan hasil pindai")).add_filter("PDF", &["pdf"]).set_file_name(tr("Scan.pdf", "Pindaian.pdf"));
        let Some(p) = dialog.save_file() else { return false };
        let (path, added) = pdf_name(p);
        let name = file_name(&path);
        // dialog Windows hanya menanyakan timpa untuk nama yang diketik, bukan nama yang sudah ditambah .pdf
        if added && path.exists() {
            *error = Some(tf!("{name} already exists, so it wasn't overwritten. Save again with another name.", "{name} sudah ada, jadi belum ditimpa. Simpan lagi dengan nama lain."));
            return false;
        }
        self.saving = Some(Saving { at: (0, 0), close });
        worker::save(path, name, self.sheets().cloned().collect(), self.text == Some(true), out.clone());
        true
    }

    pub fn progress(&mut self, done: usize, all: usize) {
        if let Some(s) = &mut self.saving {
            s.at = (done, all);
        }
    }

    /// Penyimpanan selesai; true kalau jendela diminta ditutup sesudahnya.
    pub fn saved(&mut self, r: Result<(String, Option<bool>), String>, error: &mut Option<String>) -> bool {
        let close = self.saving.take().is_some_and(|s| s.close);
        match r {
            Ok((name, found)) => {
                self.saved = Some(if found == Some(false) { tf!("Saved as {name}, but some text can't be searched", "Tersimpan sebagai {name}, tetapi sebagian teksnya tidak bisa dicari") } else { tf!("Saved as {name}", "Tersimpan sebagai {name}") });
                self.removed = None;
                close
            }
            Err(e) => {
                *error = Some(e);
                false
            }
        }
    }

    pub fn rail(&mut self, ui: &mut Ui, ready: bool) {
        let pl = pal(ui);
        section(ui, tr("Paper on the glass", "Kertas di kaca"), |ui| {
            let mut items = vec![(None, tr("Auto", "Otomatis"))];
            items.extend(PAPERS.iter().enumerate().map(|(i, p)| (Some(i), p.0)));
            segments(ui, tr("Paper on the glass", "Kertas di kaca"), INNER, &mut self.paper, &items);
            if self.paper.is_none() {
                ui.label(RichText::new(tr("Finds the paper edges and crops the rest", "Tepi kertas dicari sendiri, sisanya dipotong")).font(reg(12.5)).color(pl.muted));
            }
        });

        section(ui, tr("Scan output", "Hasil pindai"), |ui| {
            row(ui, tr("Color", "Warna"), |ui, _| {
                segments(ui, tr("Color", "Warna"), FIELD, &mut self.gray, &[(false, tr("Color", "Berwarna")), (true, tr("Black and white", "Hitam-putih"))]);
            });
            row(ui, tr("Resolution", "Ketajaman"), |ui, id| {
                dropdown("dpi", FIELD, format!("{} dpi", self.dpi)).show_ui(ui, |ui| {
                    for d in DPIS {
                        ui.selectable_value(&mut self.dpi, d, format!("{d} dpi"));
                    }
                }).response.labelled_by(id);
            });
            let why = match self.dpi {
                ..=200 => tr("Small file, fine for reading on screen", "Berkas kecil, cukup untuk dibaca di layar"),
                ..=400 => tr("Good for notes and reprinting", "Pas untuk catatan dan dicetak lagi"),
                ..=600 => tr("For photos or tiny text, can take 1 minute", "Untuk foto atau tulisan sangat kecil, bisa 1 menit"),
                _ => tr("For enlarging small photos, about 5 minutes", "Untuk memperbesar foto kecil, sekitar 5 menit"),
            };
            ui.label(RichText::new(why).font(reg(12.5)).color(pl.muted));
            if let Some(on) = &mut self.text {
                row(ui, tr("Text search", "Cari teks"), |ui, _| {
                    segments(ui, tr("Text search", "Cari teks"), FIELD, on, &[(true, tr("On", "Aktif")), (false, tr("Off", "Mati"))]);
                });
                ui.label(RichText::new(tr("Lets you find and copy printed words in the PDF", "Tulisan cetak di PDF bisa dicari dan disalin")).font(reg(12.5)).color(pl.muted));
            }
        });

        if self.pages.is_empty() {
            return;
        }
        section(ui, tr("This page", "Halaman ini"), |ui| {
            let Some(s) = self.pages.get(self.at) else { return };
            let (edge, mut whole, lost) = (s.page.edge.is_some(), s.page.whole, s.auto && !s.page.found);
            if s.other.is_some() {
                let mut on = s.clean;
                row(ui, tr("Clean up", "Rapikan"), |ui, _| {
                    if segments(ui, tr("Clean up", "Rapikan"), FIELD, &mut on, &[(true, tr("On", "Aktif")), (false, tr("Off", "Mati"))]) {
                        self.set_clean(on);
                    }
                });
                ui.label(RichText::new(tr("Straightens the page and whitens the paper", "Meluruskan halaman dan memutihkan kertasnya")).font(reg(12.5)).color(pl.muted));
            }
            if edge {
                row(ui, tr("Edges", "Tepi"), |ui, _| {
                    if segments(ui, tr("Edges", "Tepi"), FIELD, &mut whole, &[(false, tr("Cropped", "Dipotong")), (true, tr("Full", "Utuh"))]) {
                        self.set_whole(whole);
                    }
                });
            }
            if lost {
                ui.label(RichText::new(tr("Couldn't see the paper edges, so the size wasn't adjusted. Choose the paper size and rescan if needed.", "Tepi kertas tidak terlihat, jadi ukurannya tidak disesuaikan. Pilih ukuran kertasnya lalu pindai ulang kalau perlu.")).font(reg(12.5)).color(pl.muted));
            }
            ui.horizontal(|ui| {
                if button(ui, tr("Rotate", "Putar"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    self.rotate();
                }
                if button(ui, tr("Rescan", "Pindai ulang"), 0.0, 36.0, Kind::Plain, ready).clicked() {
                    self.ask = Some(Some(self.at));
                }
                if button(ui, tr("Delete", "Hapus"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    self.delete();
                }
            });
        });
    }

    pub fn stage(&mut self, ui: &mut Ui) {
        let pl = pal(ui);
        let n = self.pages.len();
        let new = self.busy.as_ref().is_some_and(|b| b.replace.is_none());
        let shown = self.pages.get(self.at).filter(|_| !new);
        let (w, h, dpi) = shown.map_or_else(
            || {
                let s = self.setup();
                (s.w, s.h, s.dpi)
            },
            |s| {
                let (w, h) = s.page.size();
                (w, h, s.page.dpi)
            },
        );
        // ukuran halaman yang belum dipindai belum diketahui kalau Otomatis
        let unknown = shown.is_none() && self.paper.is_none();
        // hasil potong jarang bulat; sepersepuluh mm tidak berguna di sini
        let (lw, lh) = (w.round(), h.round());
        ui.horizontal(|ui| {
            ui.set_height(24.0);
            let size = if unknown { tr("Size follows the paper", "Ukuran mengikuti kertas").into() } else { format!("{}{} x {} mm", paper_prefix(w, h), mm(lw), mm(lh)) };
            label(ui, format!("{size} · {dpi} dpi"), reg(12.5), pl.text2);
        });
        let foot = if n > 0 { 44.0 } else { 0.0 };
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - foot).max(80.0)), Sense::hover());

        let safe = Rect::from_min_max(area.min + vec2(56.0, 28.0), area.max - vec2(56.0, 16.0));
        let k = (safe.width() / w).min(safe.height() / h).max(0.1);
        let size = (vec2(w, h) * k).round();
        let r = Rect::from_min_size((safe.center() - size / 2.0).round(), size);
        let p = ui.painter().clone();
        p.add(pl.shadow().as_shape(r, 0));
        p.rect_filled(r, 0.0, Color32::WHITE);
        if !unknown {
            dimensions(&p, r, lw, lh, pl);
        }

        let scanning = self.busy.as_ref().is_some_and(|b| b.replace.is_none_or(|i| i == self.at));
        if let (Some(s), false) = (self.pages.get(self.at), scanning) {
            if self.tex.as_ref().is_none_or(|t| t.0 != s.id) {
                let size = [s.look.width() as usize, s.look.height() as usize];
                self.tex = Some((s.id, ui.ctx().load_texture("pindaian", ColorImage::from_rgb(size, s.look.as_raw()), TextureOptions::LINEAR)));
            }
            let uv = uv(s.page.crop(), s.page.px, s.page.turn);
            let mut mesh = Mesh::with_texture(self.tex.as_ref().unwrap().1.id());
            for (q, uv) in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].into_iter().zip(uv) {
                mesh.vertices.push(epaint::Vertex { pos: q, uv, color: Color32::WHITE });
            }
            mesh.indices.extend([0, 1, 2, 0, 2, 3]);
            p.add(mesh);
        } else if scanning {
            let c = r.center();
            // digambar langsung: ui.put akan menarik baris nomor halaman ke tengah kertas
            Spinner::new().color(LIGHT.text2).paint_at(ui, Rect::from_center_size(c - vec2(0.0, 16.0), vec2(24.0, 24.0)));
            let t = match self.busy.as_ref().and_then(|b| b.replace) {
                Some(i) => tf!("Rescanning page {}", "Memindai ulang halaman {}"; i + 1),
                None => tf!("Scanning page {}", "Memindai halaman {}"; n + 1),
            };
            centered(&p, pos2(c.x, c.y + 8.0), r.width() - 16.0, t, semi(14.0), LIGHT.text);
        } else {
            let o = r.left_top() + vec2(8.0, 8.0);
            p.line(vec![o + vec2(0.0, 20.0), o, o + vec2(20.0, 0.0)], Stroke::new(2.5, LIGHT.accent));
            let w = r.width() - 16.0;
            let used = centered(&p, r.center() - vec2(0.0, 20.0), w, tr("Place the paper face down on the glass", "Taruh kertas menghadap ke kaca").into(), semi(16.0), LIGHT.text);
            centered(&p, r.center() + vec2(0.0, used - 14.0), w, tr("Line it up with the marked corner of the scanner", "Rapatkan ke sudut yang bertanda di scanner").into(), reg(12.5), LIGHT.muted);
        }

        if n > 0 {
            let idle = self.busy.is_none();
            let t = tf!("Page {} of {n}", "Halaman {} dari {n}"; self.at + 1);
            let w = ui.painter().layout_no_wrap(t.clone(), reg(14.0), pl.text).size().x + 56.0 + 24.0;
            ui.horizontal(|ui| {
                ui.set_height(36.0);
                ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
                if icon_button(ui, Icon::Left, tr("Previous page", "Halaman sebelumnya"), idle && self.at > 0).clicked() {
                    self.at -= 1;
                }
                ui.label(t);
                if icon_button(ui, Icon::Right, tr("Next page", "Halaman berikutnya"), idle && self.at + 1 < n).clicked() {
                    self.at += 1;
                }
            });
        }
    }

    /// `blocked` = alasan pindai belum bisa dipakai.
    pub fn bottom(&mut self, ui: &mut Ui, blocked: Option<&str>, error: &mut Option<String>, out: &Out) {
        let pl = pal(ui);
        let n = self.pages.len();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(b) = &self.busy {
                let stopping = b.cancel.load(Relaxed);
                if button(ui, if stopping { tr("Cancelling", "Membatalkan") } else { tr("Cancel", "Batalkan") }, 0.0, 44.0, Kind::Plain, !stopping).clicked() {
                    b.cancel.store(true, Relaxed);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Spinner::new().size(16.0).color(pl.text2));
                    if b.stay {
                        label(ui, tr("Still scanning. Wait for it to finish, or cancel it first.", "Masih memindai. Tunggu selesai atau batalkan dulu."), semi(14.0), pl.warn_ink);
                    } else {
                        label(ui, if stopping { tr("Cancelling", "Membatalkan") } else { tr("Scanning", "Memindai") }, reg(14.0), pl.text);
                    }
                });
                return;
            }
            if let Some(s) = &self.saving {
                let t = match s.at {
                    (0, _) => tr("Saving", "Menyimpan").to_string(),
                    (i, all) => tf!("Reading text, page {i} of {all}", "Membaca teks, halaman {i} dari {all}"),
                };
                button(ui, tr("Saving", "Menyimpan"), 240.0, 44.0, Kind::Primary, false);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Spinner::new().size(16.0).color(pl.text2));
                    label(ui, t, reg(14.0), pl.text);
                });
                return;
            }
            let next = tf!("Scan page {}", "Pindai halaman {}"; n + 1);
            // saat fotokopi, setelah ada halaman langkah berikutnya biasanya mencetak
            let lead = if self.copying && n > 0 && blocked.is_none() { Kind::Plain } else { Kind::Primary };
            if button(ui, blocked.unwrap_or(&next), if self.copying { 180.0 } else { 240.0 }, 44.0, lead, blocked.is_none()).clicked() {
                self.ask = Some(None);
            }
            if self.copying && n > 0 && button(ui, &tf!("Continue to print {}", "Lanjut cetak {}"; pages(n)), 0.0, 44.0, Kind::Primary, true).clicked() {
                self.print = true;
            }
            if !self.copying && n > 0 && button(ui, &tf!("Save {} to PDF", "Simpan {} ke PDF"; pages(n)), 0.0, 36.0, Kind::Plain, true).clicked() {
                self.save(error, out, false);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(e) = error.clone() {
                    if button(ui, tr("Close", "Tutup"), 0.0, 36.0, Kind::Plain, true).clicked() {
                        *error = None;
                    }
                    ui.add(Label::new(RichText::new(e).font(reg(14.0)).color(pl.err_ink)).wrap());
                } else if let Some(i) = self.removed.as_ref().map(|r| r.0) {
                    // tombol dulu, supaya tulisan yang mengalah
                    if button(ui, tr("Undo", "Urungkan"), 0.0, 36.0, Kind::Plain, true).clicked() {
                        self.undo();
                    }
                    label(ui, tf!("Page {} deleted", "Halaman {} dihapus"; i + 1), reg(14.0), pl.text);
                } else if let Some(f) = self.saved.clone().filter(|_| n > 0) {
                    if button(ui, tr("Start a new document", "Mulai dokumen baru"), 0.0, 36.0, Kind::Plain, true).clicked() {
                        self.clear();
                    }
                    label(ui, &f, reg(14.0), pl.ok).on_hover_text(&f);
                } else if self.copying && n > 0 {
                    label(ui, tr("Check the page, then continue", "Periksa halamannya, lalu lanjutkan"), reg(14.0), pl.text2);
                } else if n > 0 {
                    label(ui, tf!("{}, not saved yet", "{}, belum disimpan"; pages(n)), reg(14.0), pl.text2);
                } else {
                    label(ui, tr("No pages yet", "Belum ada halaman"), reg(14.0), pl.text2);
                }
            });
        });
    }

    /// Dialog saat jendela ditutup dengan halaman yang belum disimpan.
    pub fn guard(&mut self, ctx: &Context, error: &mut Option<String>, out: &Out) {
        if !self.closing {
            return;
        }
        let m = modal(ctx, "tutup").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(tf!("{} not saved yet", "{} pindaian belum disimpan"; count(self.pages.len(), "scanned page", "scanned pages", "halaman"))).font(semi(16.0)));
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(400.0, 44.0), Layout::right_to_left(Align::Center), |ui| {
                if button(ui, tr("Save to PDF", "Simpan ke PDF"), 0.0, 44.0, Kind::Primary, true).clicked() {
                    // gagal menyimpan: dialog ditutup supaya pesannya terlihat; batal memilih berkas: tetap di sini
                    if self.save(error, out, true) {
                        self.closing = false;
                    } else if error.is_some() {
                        self.closing = false;
                    }
                }
                if button(ui, tr("Close without saving", "Tutup tanpa menyimpan"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    self.clear();
                    self.closing = false;
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                if button(ui, tr("Go back", "Kembali"), 0.0, 36.0, Kind::Plain, true).clicked() {
                    self.closing = false;
                }
            });
        });
        if m.should_close() {
            self.closing = false;
        }
    }
}

/// Teks rata tengah yang dibungkus selebar `w`; mengembalikan tingginya.
fn centered(p: &Painter, top: Pos2, w: f32, text: String, font: FontId, color: Color32) -> f32 {
    let mut job = text::LayoutJob::simple(text, font, color, w);
    job.halign = Align::Center;
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(top, g, color);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pindai(v: &mut ScanView, dpi: u32, replace: Option<usize>) {
        v.busy = Some(Busy { cancel: Default::default(), replace, stay: false, auto: true });
        let page = Page { jpeg: Default::default(), px: (1, 1), dpi, gray: false, turn: 0, edge: None, whole: false, found: false };
        v.finish(Ok(Some(Shot { raw: (page, RgbImage::new(1, 1)), clean: None }))).unwrap();
    }

    fn urutan(v: &ScanView) -> Vec<u32> {
        v.pages.iter().map(|s| s.page.dpi).collect()
    }

    #[test]
    fn tambah_ganti_dan_gagal() {
        let mut v = ScanView::new(false);
        assert!(!v.unsaved());
        pindai(&mut v, 1, None);
        pindai(&mut v, 2, None);
        assert!(v.unsaved() && v.at == 1);
        v.saved = Some("a.pdf".into());
        v.busy = Some(Busy { cancel: Default::default(), replace: Some(0), stay: false, auto: false });
        assert!(v.finish(Err("gagal".into())).is_err());
        v.busy = Some(Busy { cancel: Arc::new(AtomicBool::new(true)), replace: None, stay: false, auto: false });
        assert!(v.finish(Err("gagal".into())).is_ok());
        assert_eq!((urutan(&v), v.unsaved()), (vec![1, 2], false));
        pindai(&mut v, 3, Some(0));
        assert_eq!((urutan(&v), v.at, v.unsaved()), (vec![3, 2], 0, true));
    }

    #[test]
    fn hapus_lalu_urungkan_menjaga_urutan() {
        let mut v = ScanView::new(false);
        (1..=3).for_each(|i| pindai(&mut v, i, None));
        v.at = 1;
        v.saved = Some("a.pdf".into());
        v.delete();
        assert_eq!((urutan(&v), v.at, v.unsaved()), (vec![1, 3], 1, true));
        v.undo();
        assert_eq!((urutan(&v), v.at), (vec![1, 2, 3], 1));
        v.at = 2;
        v.delete();
        assert_eq!(v.at, 1);
        v.delete();
        v.delete();
        assert_eq!((v.at, v.unsaved()), (0, false));
        v.delete();
        v.undo();
        assert_eq!((urutan(&v), v.at, v.unsaved()), (vec![1], 0, true));
    }

    #[test]
    fn putaran_kembali_ke_nol() {
        let mut v = ScanView::new(false);
        pindai(&mut v, 1, None);
        v.saved = Some("a.pdf".into());
        v.rotate();
        assert!(v.unsaved() && v.pages[0].page.turn == 1);
        (0..3).for_each(|_| v.rotate());
        assert_eq!(v.pages[0].page.turn, 0);
    }

    #[test]
    fn potongan_ikut_berputar() {
        // potongan 100x200 mulai di (50, 100) dari gambar 200x400
        let (a, b, c, d) = (pos2(0.25, 0.25), pos2(0.75, 0.25), pos2(0.75, 0.75), pos2(0.25, 0.75));
        for (turn, want) in [(0, [a, b, c, d]), (1, [d, a, b, c]), (2, [c, d, a, b]), (3, [b, c, d, a])] {
            assert_eq!(uv([50, 100, 100, 200], (200, 400), turn), want, "putaran {turn}");
        }
    }

    #[test]
    fn utuh_menandai_belum_disimpan() {
        let mut v = ScanView::new(false);
        pindai(&mut v, 1, None);
        pindai(&mut v, 2, None);
        v.delete();
        v.saved = Some("a.pdf".into());
        v.set_whole(false);
        assert!(!v.unsaved() && v.removed.is_some());
        v.set_whole(true);
        assert!(v.unsaved() && v.removed.is_none() && v.pages[0].page.whole);
    }

    #[test]
    fn rapikan_menukar_versi() {
        let mut v = ScanView::new(false);
        let page = |dpi| Page { jpeg: Default::default(), px: (1, 1), dpi, gray: false, turn: 0, edge: None, whole: false, found: false };
        v.busy = Some(Busy { cancel: Default::default(), replace: None, stay: false, auto: true });
        v.finish(Ok(Some(Shot { raw: (page(1), RgbImage::new(1, 1)), clean: Some((page(2), RgbImage::new(2, 2))) }))).unwrap();
        assert!(v.pages[0].clean && v.pages[0].page.dpi == 2);
        v.rotate();
        v.saved = Some("a".into());
        let id = v.pages[0].id;
        v.set_clean(false);
        let s = &v.pages[0];
        // putaran ikut, gambar di layar dimuat ulang, dan PDF yang lama tidak lagi sama
        assert_eq!((s.page.dpi, s.page.turn, s.look.width(), v.unsaved()), (1, 1, 1, true));
        assert!(s.id != id);
        // halaman berikutnya ikut pilihan terakhir
        v.busy = Some(Busy { cancel: Default::default(), replace: None, stay: false, auto: true });
        v.finish(Ok(Some(Shot { raw: (page(3), RgbImage::new(1, 1)), clean: Some((page(4), RgbImage::new(2, 2))) }))).unwrap();
        assert_eq!(v.pages[1].page.dpi, 3);
    }

    #[test]
    fn bawaannya_otomatis() {
        assert!(ScanView::new(false).setup().auto);
        assert_eq!(paper_prefix(180.0, 259.0), "B5 · ");
        assert_eq!(paper_prefix(297.0, 210.0), "A4 · ");
        assert_eq!(paper_prefix(170.0, 250.0), "");
    }

    #[test]
    fn nama_berkas_selalu_pdf() {
        assert_eq!(pdf_name("a.PDF".into()), (PathBuf::from("a.PDF"), false));
        assert_eq!(pdf_name("a".into()), (PathBuf::from("a.pdf"), true));
        assert_eq!(pdf_name("catatan v1.2".into()), (PathBuf::from("catatan v1.2.pdf"), true));
    }
}
