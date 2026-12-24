//! Buka PDF (mesin bawaan Windows) atau gambar, lalu susun halamannya di atas kertas.
use crate::lang::{tf, tr};
use crate::{ipp::Media, raster::px};
use image::{imageops, Rgb, RgbImage};
use std::{mem::ManuallyDrop, path::Path};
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

pub enum Doc {
    /// Sengaja tidak pernah dilepas: Windows.Data.Pdf crash saat proses ditutup
    /// kalau dokumen yang sudah dirender dilepas lebih dulu.
    Pdf(ManuallyDrop<PdfDocument>),
    Image(RgbImage),
}

impl Doc {
    pub fn open(path: &Path) -> Result<Doc, String> {
        let bytes = std::fs::read(path).map_err(|e| tf!("Couldn't open the file: {e}", "File tidak bisa dibuka: {e}"))?;
        if !bytes.starts_with(b"%PDF") {
            let img = image::load_from_memory(&bytes).map_err(|_| tr("This file isn't a readable PDF, PNG or JPG.", "File ini bukan PDF, PNG, atau JPG yang bisa dibaca."))?;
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
            w.WriteBytes(&bytes)?;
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

    /// Gambar satu lembar kertas persis seperti yang akan dicetak.
    pub fn compose(&self, page: usize, media: &Media, margins: [f32; 4], scale: Scale, dpi: u32) -> Result<RgbImage, String> {
        let (pw, ph) = self.size(page)?;
        let l = place((pw, ph), (media.w, media.h), margins, scale);
        let (tw, th) = (px(l.w, dpi).max(1), px(l.h, dpi).max(1));
        let mut img = self.render(page, if l.turn { th } else { tw }, if l.turn { tw } else { th })?;
        if l.turn {
            img = imageops::rotate90(&img);
        }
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
