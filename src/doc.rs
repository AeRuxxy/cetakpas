//! Buka PDF (mesin bawaan Windows) atau gambar, lalu susun halamannya di atas kertas.
use crate::lang::{tf, tr};
use crate::{
    ipp::Media,
    plan::{Layout, Side},
    raster::px,
};
use image::{imageops, DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage};
use std::{
    io::Cursor,
    mem::ManuallyDrop,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
};

/// Gambar tidak membawa ukuran fisik yang bisa diandalkan; 300 dpi = ukuran cetak foto umum.
const IMAGE_DPI: f32 = 300.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scale {
    Actual,
    Fit,
    Fill,
}

/// Asal halaman yang dicetak.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    /// PDF di memori, dari hasil pindai yang difotokopi
    Scan(Arc<Vec<u8>>),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Source::File(p) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Source::Scan(_) => tr("Scanned pages", "Halaman pindaian").into(),
        }
    }

    pub fn same(&self, o: &Source) -> bool {
        match (self, o) {
            (Source::File(a), Source::File(b)) => a == b,
            (Source::Scan(a), Source::Scan(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn stamp(&self) -> Option<(SystemTime, u64)> {
        let Source::File(p) = self else { return None };
        let m = std::fs::metadata(p).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    fn open(&self) -> Result<Doc, String> {
        match self {
            Source::File(p) => Doc::open(p),
            Source::Scan(b) => Doc::load(b),
        }
    }
}

/// Susunan kertas yang dipilih pengguna.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub media: Media,
    pub margins: [f32; 4],
    /// Hanya dipakai kalau satu halaman per sisi; selain itu halaman dipaskan ke kotaknya
    pub scale: Scale,
    pub layout: Layout,
}

/// Berkas yang sudah dibaca.
struct Opened {
    source: Source,
    /// Kapan diubah dan ukurannya; None = bukan berkas di disk
    stamp: Option<(SystemTime, u64)>,
    doc: Doc,
    sizes: Vec<(f32, f32)>,
}

/// PDF yang terbuka tidak bisa dilepas (lihat `Doc::Pdf`), jadi disimpan di sini dan dipakai lagi.
static OPEN: Mutex<Vec<Arc<Opened>>> = Mutex::new(vec![]);

/// Beberapa berkas yang dicetak berurutan, dengan nomor halaman bersambung.
pub struct Stack {
    docs: Vec<Arc<Opened>>,
}

impl Stack {
    /// `fresh` = baca ulang berkas yang sudah berubah di disk; kalau tidak, isinya sama dengan yang terakhir dilihat.
    pub fn open(sources: &[Source], fresh: bool) -> Result<Stack, String> {
        let lock = || OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let mut docs = vec![];
        for f in sources {
            let stamp = f.stamp();
            let old = lock().iter().rfind(|o| o.source.same(f) && (!fresh || o.stamp == stamp)).cloned();
            docs.push(match old {
                Some(o) => o,
                None => {
                    let o = f.open().and_then(|doc| {
                        let sizes = (0..doc.pages()).map(|i| doc.size(i)).collect::<Result<Vec<_>, _>>()?;
                        if sizes.is_empty() { Err(tr("This file has no pages.", "File ini tidak punya halaman.").into()) } else { Ok(Arc::new(Opened { source: f.clone(), stamp, doc, sizes })) }
                    });
                    let o = o.map_err(|e| if sources.len() > 1 { format!("{}: {e}", f.name()) } else { e })?;
                    lock().push(o.clone());
                    o
                }
            });
        }
        // gambar yang tidak dipakai siapa pun boleh dilepas
        lock().retain(|o| matches!(o.doc, Doc::Pdf(_)) || Arc::strong_count(o) > 1);
        Ok(Stack { docs })
    }

    /// Ukuran halaman tiap berkas (mm) dan apakah berkasnya gambar.
    pub fn files(&self) -> Vec<(Vec<(f32, f32)>, bool)> {
        self.docs.iter().map(|d| (d.sizes.clone(), matches!(d.doc, Doc::Image(_)))).collect()
    }

    fn at(&self, mut page: usize) -> Result<(&Doc, usize, (f32, f32)), String> {
        for d in &self.docs {
            if let Some(s) = d.sizes.get(page) {
                return Ok((&d.doc, page, *s));
            }
            page -= d.sizes.len();
        }
        Err(tr("This page is no longer in the list.", "Halaman ini sudah tidak ada di daftar.").into())
    }

    /// Satu sisi kertas dalam arah baca, yaitu seperti di pratinjau.
    pub fn side(&self, side: &Side, back: bool, look: &Look, dpi: u32) -> Result<RgbImage, String> {
        if let (Layout::One, [Some(p)]) = (look.layout, &side[..]) {
            let (d, i, _) = self.at(*p)?;
            return d.compose(i, &look.media, look.margins, look.scale, dpi);
        }
        let wide = self.docs.first().is_some_and(|d| d.sizes[0].0 > d.sizes[0].1);
        let g = grid(look, wide, back);
        let mut paper = RgbImage::from_pixel(px(g.w, dpi), px(g.h, dpi), Rgb([255; 3]));
        for (slot, c) in side.iter().zip(&g.cells) {
            let Some(p) = slot else { continue };
            let (d, i, size) = self.at(*p)?;
            let l = place(size, (c[2], c[3]), [0.0; 4], Scale::Fit);
            let img = d.draw(i, &l, dpi)?;
            imageops::replace(&mut paper, &img, px(c[0] + l.x, dpi) as i64, px(c[1] + l.y, dpi) as i64);
        }
        Ok(paper)
    }

    /// Satu sisi kertas dalam arah yang diterima printer.
    pub fn compose(&self, side: &Side, back: bool, look: &Look, dpi: u32) -> Result<RgbImage, String> {
        let img = self.side(side, back, look, dpi)?;
        let wide = self.docs.first().is_some_and(|d| d.sizes[0].0 > d.sizes[0].1);
        Ok(match grid(look, wide, back).turn {
            1 => imageops::rotate90(&img),
            3 => imageops::rotate270(&img),
            _ => img,
        })
    }
}

/// Gambar yang sudah ditegakkan: HP menyimpan foto apa adanya dan menulis putarannya di EXIF.
fn photo(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut d = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    // tanpa catatan putaran, atau catatannya rusak: dipakai apa adanya
    let turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(d)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// Pembagian satu sisi kertas dalam arah baca.
#[derive(Debug, PartialEq)]
pub struct Grid {
    pub w: f32,
    pub h: f32,
    /// Putaran searah jarum jam (kelipatan 90 derajat) dari arah baca ke arah kertas di printer
    pub turn: u8,
    /// Tepi tak tercetak dalam arah baca: atas, kanan, bawah, kiri
    pub margins: [f32; 4],
    /// x, y, lebar, tinggi (mm)
    pub cells: Vec<[f32; 4]>,
}

/// `wide` = halaman berkasnya melintang.
pub fn grid(look: &Look, wide: bool, back: bool) -> Grid {
    let (pw, ph) = (look.media.w, look.media.h);
    let [t, r, b, l] = look.margins;
    let (cols, rows, land) = match look.layout {
        Layout::One => (1, 1, pw > ph),
        Layout::Two if wide => (1, 2, false),
        Layout::Two | Layout::Booklet => (2, 1, true),
        Layout::Four => (2, 2, wide),
    };
    let turned = pw != ph && land != (pw > ph);
    // Kertas dibalik ke samping, jadi tepi kiri lembar pindah ke kanan. Supaya sisi belakang tidak
    // terbaca terbalik saat lembar melintang dibuka seperti buku, putarannya berlawanan.
    let turn = match (turned, back) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 3,
    };
    let (w, h) = if turned { (ph, pw) } else { (pw, ph) };
    let margins = match turn {
        1 => [r, b, l, t],
        3 => [l, t, r, b],
        _ => look.margins,
    };
    // tepi disamakan kiri-kanan dan atas-bawah supaya semua halaman sama besar dan lipatan buku tepat di tengah
    let (mx, my) = (margins[1].max(margins[3]), margins[0].max(margins[2]));
    let gap = if look.layout == Layout::Booklet { 0.0 } else { 4.0 };
    let (cw, ch) = ((w - 2.0 * mx - gap * (cols - 1) as f32) / cols as f32, (h - 2.0 * my - gap * (rows - 1) as f32) / rows as f32);
    let cells = (0..cols * rows).map(|i| [mx + (i % cols) as f32 * (cw + gap), my + (i / cols) as f32 * (ch + gap), cw, ch]).collect();
    Grid { w, h, turn, margins, cells }
}

pub enum Doc {
    /// Sengaja tidak pernah dilepas: Windows.Data.Pdf crash saat proses ditutup
    /// kalau dokumen yang sudah dirender dilepas lebih dulu.
    Pdf(ManuallyDrop<PdfDocument>),
    Image(RgbImage),
}

impl Doc {
    pub fn open(path: &Path) -> Result<Doc, String> {
        Doc::load(&std::fs::read(path).map_err(|e| tf!("Couldn't open the file: {e}", "File tidak bisa dibuka: {e}"))?)
    }

    fn load(bytes: &[u8]) -> Result<Doc, String> {
        if !bytes.starts_with(b"%PDF") {
            let img = photo(bytes).map_err(|_| tr("This file isn't a readable PDF, PNG or JPG.", "File ini bukan PDF, PNG, atau JPG yang bisa dibaca."))?;
            // latar transparan dicetak putih, bukan hitam
            let mut rgba = img.to_rgba8();
            rgba.pixels_mut().for_each(|p| {
                let a = p[3] as u32;
                (0..3).for_each(|i| p[i] = ((p[i] as u32 * a + 255 * (255 - a)) / 255) as u8);
            });
            return Ok(Doc::Image(image::DynamicImage::ImageRgba8(rgba).to_rgb8()));
        }
        (|| -> windows::core::Result<Doc> {
            let s = InMemoryRandomAccessStream::new()?;
            let w = DataWriter::CreateDataWriter(&s)?;
            w.WriteBytes(bytes)?;
            w.StoreAsync()?.join()?;
            w.DetachStream()?;
            s.Seek(0)?;
            Ok(Doc::Pdf(ManuallyDrop::new(PdfDocument::LoadFromStreamAsync(&s)?.join()?)))
        })()
        .map_err(|e| {
            if e.code().0 as u32 == 0x8007052B {
                tr("This PDF is password protected. Unlock it first.", "PDF ini dikunci kata sandi. Buka kuncinya dulu.").into()
            } else {
                tf!("Couldn't open the PDF: {}", "PDF tidak bisa dibuka: {}"; e.message())
            }
        })
    }

    pub fn pages(&self) -> usize {
        match self {
            Doc::Pdf(d) => d.PageCount().unwrap_or(0) as usize,
            Doc::Image(_) => 1,
        }
    }

    /// Ukuran halaman dalam mm.
    pub fn size(&self, page: usize) -> Result<(f32, f32), String> {
        match self {
            Doc::Pdf(d) => {
                let s = d.GetPage(page as u32).and_then(|p| p.Size()).map_err(|e| e.message())?;
                Ok((s.Width / 96.0 * 25.4, s.Height / 96.0 * 25.4))
            }
            Doc::Image(i) => Ok((i.width() as f32 / IMAGE_DPI * 25.4, i.height() as f32 / IMAGE_DPI * 25.4)),
        }
    }

    fn render(&self, page: usize, w: u32, h: u32) -> Result<RgbImage, String> {
        // shortcut: halaman dirender utuh, ganti ke render per potongan kalau butuh poster besar
        if w as u64 * h as u64 > 120_000_000 {
            return Err(tr("This page is too large for actual size. Use the Fit scale.", "Halaman ini terlalu besar untuk ukuran asli. Pakai skala Paskan.").into());
        }
        match self {
            Doc::Image(i) => Ok(imageops::resize(i, w, h, imageops::FilterType::Triangle)),
            Doc::Pdf(d) => {
                // satu dokumen bisa diminta pratinjau dan cetakan bersamaan
                static ONE: Mutex<()> = Mutex::new(());
                let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
                let png = (|| -> windows::core::Result<Vec<u8>> {
                    let s = InMemoryRandomAccessStream::new()?;
                    let o = PdfPageRenderOptions::new()?;
                    o.SetDestinationWidth(w)?;
                    o.SetDestinationHeight(h)?;
                    d.GetPage(page as u32)?.RenderWithOptionsToStreamAsync(&s, &o)?.join()?;
                    let n = s.Size()? as u32;
                    let r = DataReader::CreateDataReader(&s.GetInputStreamAt(0)?)?;
                    r.LoadAsync(n)?.join()?;
                    let mut b = vec![0; n as usize];
                    r.ReadBytes(&mut b)?;
                    Ok(b)
                })()
                .map_err(|e| tf!("Couldn't render page {}: {}", "Halaman {} gagal dirender: {}"; page + 1, e.message()))?;
                let mut img = image::load_from_memory(&png).map_err(|e| e.to_string())?.to_rgb8();
                if img.dimensions() != (w, h) {
                    img = imageops::resize(&img, w, h, imageops::FilterType::Triangle);
                }
                // perender Windows meninggalkan garis sambungan bernilai 254 yang bisa jadi titik tinta
                img.pixels_mut().filter(|p| p.0.iter().all(|c| *c > 252)).for_each(|p| p.0 = [255; 3]);
                Ok(img)
            }
        }
    }

    /// Halaman sebesar tempatnya, sudah diputar searah tempat itu.
    fn draw(&self, page: usize, l: &Place, dpi: u32) -> Result<RgbImage, String> {
        let (tw, th) = (px(l.w, dpi).max(1), px(l.h, dpi).max(1));
        let img = self.render(page, if l.turn { th } else { tw }, if l.turn { tw } else { th })?;
        Ok(if l.turn { imageops::rotate90(&img) } else { img })
    }

    /// Gambar satu lembar kertas persis seperti yang akan dicetak.
    pub fn compose(&self, page: usize, media: &Media, margins: [f32; 4], scale: Scale, dpi: u32) -> Result<RgbImage, String> {
        let (pw, ph) = self.size(page)?;
        let l = place((pw, ph), (media.w, media.h), margins, scale);
        let img = self.draw(page, &l, dpi)?;
        let mut paper = RgbImage::from_pixel(px(media.w, dpi), px(media.h, dpi), Rgb([255; 3]));
        let at = |mm: f32| (mm / 25.4 * dpi as f32).round() as i64;
        imageops::replace(&mut paper, &img, at(l.x), at(l.y));
        Ok(paper)
    }
}

#[derive(Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub turn: bool,
}

/// Letak halaman di kertas (mm). Halaman melintang diputar agar searah kertas.
pub fn place(page: (f32, f32), paper: (f32, f32), [t, r, b, l]: [f32; 4], scale: Scale) -> Place {
    let turn = (page.0 > page.1) != (paper.0 > paper.1) && page.0 != page.1 && paper.0 != paper.1;
    let (pw, ph) = if turn { (page.1, page.0) } else { page };
    let (ax, ay, aw, ah) = if scale == Scale::Fit { (l, t, paper.0 - l - r, paper.1 - t - b) } else { (0.0, 0.0, paper.0, paper.1) };
    let k = match scale {
        Scale::Actual => 1.0,
        Scale::Fit => (aw / pw).min(ah / ph),
        Scale::Fill => (aw / pw).max(ah / ph),
    };
    let (w, h) = (pw * k, ph * k);
    Place { x: ax + (aw - w) / 2.0, y: ay + (ah - h) / 2.0, w, h, turn }
}

/// Tepi mana (atas, kanan, bawah, kiri) yang berisi tetapi tidak terjangkau printer?
pub fn clipped(img: &RgbImage, [t, r, b, l]: [f32; 4], dpi: u32) -> [bool; 4] {
    let (w, h) = img.dimensions();
    let (t, r, b, l) = (px(t, dpi), px(r, dpi), px(b, dpi), px(l, dpi));
    let mut hit = [false; 4];
    for (x, y, p) in img.enumerate_pixels() {
        if p.0.iter().any(|c| *c < 235) {
            let at = [y < t, x + r >= w, y + b >= h, x < l];
            (0..4).for_each(|i| hit[i] |= at[i]);
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: [f32; 4] = [3.0, 3.0, 12.7, 3.0];
    const B5: (f32, f32) = (182.0, 257.0);

    #[test]
    fn letak_halaman() {
        let a = place(B5, B5, M, Scale::Actual);
        assert_eq!((a.x, a.y, a.w, a.h, a.turn), (0.0, 0.0, 182.0, 257.0, false));
        let f = place((210.0, 297.0), B5, M, Scale::Fit);
        assert!(f.x >= 2.99 && f.y >= 2.99 && f.y + f.h <= 257.0 - 12.69 && f.x + f.w <= 179.01);
        let g = place((210.0, 297.0), B5, M, Scale::Fill);
        assert!(g.w >= 181.99 && g.h >= 256.99);
        assert!(place((297.0, 210.0), B5, M, Scale::Fit).turn);
    }

    fn look(layout: Layout) -> Look {
        Look { media: Media { key: "iso_a4_210x297mm".into(), w: 210.0, h: 297.0 }, margins: M, scale: Scale::Fit, layout }
    }

    #[test]
    fn pembagian_kertas() {
        let g = grid(&look(Layout::Two), false, false);
        assert_eq!((g.w, g.h, g.turn, g.cells.len()), (297.0, 210.0, 1, 2));
        assert_eq!(g.margins, [3.0, 12.7, 3.0, 3.0]);
        assert!(g.cells[0][0] >= 12.7 && g.cells[1][0] + g.cells[1][2] <= 297.0 - 12.69);
        assert_eq!((g.cells[0][2], g.cells[0][3]), (g.cells[1][2], g.cells[1][3]));
        // halaman melintang ditumpuk di kertas tegak, tanpa diputar
        let g = grid(&look(Layout::Two), true, false);
        assert_eq!((g.w, g.turn, g.cells[0][0]), (210.0, 0, g.cells[1][0]));
        assert_eq!((grid(&look(Layout::Four), false, true).turn, grid(&look(Layout::Four), true, true).turn), (0, 3));
        // lipatan buku tepat di tengah
        let g = grid(&look(Layout::Booklet), false, true);
        assert_eq!(g.turn, 3);
        assert!((g.cells[1][0] - 148.5).abs() < 0.01 && (g.cells[0][0] + g.cells[0][2] - 148.5).abs() < 0.01);
    }

    /// Balik lembar ke samping secara sungguhan: tepi atas kedua sisi harus di ujung kertas yang sama.
    #[test]
    fn belakang_tidak_terbalik() {
        let p = std::env::temp_dir().join(format!("fitprint_balik_{}.png", std::process::id()));
        // bagian atas halaman hitam, sisanya putih
        RgbImage::from_fn(210, 297, |_, y| Rgb([if y < 60 { 0 } else { 255 }; 3])).save(&p).unwrap();
        let s = Stack::open(&[Source::File(p.clone())], true).unwrap();
        for layout in [Layout::Two, Layout::Booklet] {
            let l = look(layout);
            let front = s.compose(&vec![Some(0), Some(0)], false, &l, 25).unwrap();
            let back = s.compose(&vec![Some(0), Some(0)], true, &l, 25).unwrap();
            assert_eq!(front.dimensions(), (px(210.0, 25), px(297.0, 25)));
            let dark = |i: &RgbImage, left: bool| {
                let half = i.width() / 2;
                i.enumerate_pixels().filter(|(x, _, c)| (*x < half) == left && c[0] < 100).count()
            };
            // sisi belakang dilihat setelah dibalik ke samping, jadi kirinya adalah kanan sisi depan
            assert!(dark(&front, false) > 100 && dark(&front, true) == 0, "{layout:?} depan");
            assert!(dark(&back, true) > 100 && dark(&back, false) == 0, "{layout:?} belakang");
        }
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn beberapa_berkas_bersambung() {
        let pdf = Path::new(env!("CARGO_MANIFEST_DIR")).join("aset/uji_b5.pdf");
        let img = std::env::temp_dir().join(format!("fitprint_tumpuk_{}.png", std::process::id()));
        RgbImage::from_pixel(300, 600, Rgb([0; 3])).save(&img).unwrap();
        let (a, b) = (Source::File(pdf), Source::File(img.clone()));
        let old = Stack::open(&[a.clone(), b.clone()], true).unwrap();
        assert_eq!(old.files().iter().map(|f| (f.0.len(), f.1)).collect::<Vec<_>>(), [(1, false), (1, true)]);
        assert!((old.at(1).unwrap().2.0 - 25.4).abs() < 0.1 && old.at(2).is_err());
        let e = Stack::open(&[b.clone(), Source::File("tidak ada.pdf".into())], false).err().unwrap();
        assert!(e.starts_with("tidak ada.pdf: "), "{e}");
        // mencetak memakai yang sudah dilihat walau berkasnya berubah; membukanya lagi membaca yang baru
        RgbImage::from_pixel(900, 600, Rgb([0; 3])).save(&img).unwrap();
        let wide = |fresh| Stack::open(&[b.clone()], fresh).unwrap().files()[0].0[0].0 > 50.0;
        assert_eq!((wide(false), wide(true)), (false, true));
        // PDF yang tidak berubah tidak dibuka dua kali
        let again = Stack::open(&[b, a], true).unwrap();
        assert!(Arc::ptr_eq(&again.docs[1], &old.docs[0]));
        let _ = std::fs::remove_file(img);
    }

    #[test]
    fn foto_ditegakkan() {
        let mut j = Cursor::new(vec![]);
        // atas hitam, bawah putih
        DynamicImage::ImageRgb8(RgbImage::from_fn(80, 120, |_, y| Rgb([if y < 40 { 0 } else { 255 }; 3]))).write_to(&mut j, image::ImageFormat::Jpeg).unwrap();
        let j = j.into_inner();
        let turned = |n: u8| {
            let exif = [&b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0"[..], &[n, 0, 0, 0, 0, 0, 0, 0]].concat();
            let Ok(Doc::Image(i)) = Doc::load(&[&j[..2], &[0xff, 0xe1], &(exif.len() as u16 + 2).to_be_bytes(), &exif, &j[2..]].concat()) else { panic!() };
            i
        };
        assert!(turned(1).get_pixel(40, 5)[0] < 60);
        assert!(turned(3).get_pixel(40, 5)[0] > 200 && turned(3).get_pixel(40, 115)[0] < 60);
        // 6 = putar 90 derajat searah jarum jam: atasnya pindah ke kanan
        let r = turned(6);
        assert_eq!(r.dimensions(), (120, 80));
        assert!(r.get_pixel(115, 40)[0] < 60 && r.get_pixel(5, 40)[0] > 200);
    }

    #[test]
    fn deteksi_terpotong() {
        let mut i = RgbImage::from_pixel(182, 257, Rgb([255; 3]));
        i.put_pixel(90, 100, Rgb([0; 3]));
        assert_eq!(clipped(&i, M, 25), [false; 4]);
        i.put_pixel(90, 250, Rgb([0; 3]));
        assert_eq!(clipped(&i, M, 25), [false, false, true, false]);
    }

    #[test]
    fn pdf_b5() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("aset/uji_b5.pdf");
        let d = Doc::open(&p).unwrap();
        assert_eq!(d.pages(), 1);
        let (w, h) = d.size(0).unwrap();
        assert!((w - 182.0).abs() < 0.5 && (h - 257.0).abs() < 0.5, "{w} x {h}");
        let m = Media { key: "jis_b5_182x257mm".into(), w: 182.0, h: 257.0 };
        let img = d.compose(0, &m, M, Scale::Actual, 100).unwrap();
        assert!(img.pixels().any(|p| p[0] < 50), "halaman kosong");
        assert_eq!(clipped(&img, M, 100), [false; 4]);
    }
}
