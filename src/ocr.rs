//! Pengenalan teks halaman pindaian dengan mesin bawaan Windows, tanpa internet.
use crate::lang::tf;
use crate::scan::{decode, Page};
use image::{imageops, GrayImage};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

/// Satu kata: teks dan kotaknya dalam piksel halaman tegak yang sudah dipotong dan diputar (x, y, lebar, tinggi; y ke bawah).
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

// hasil null dari WinRT sudah menjadi Err di windows-rs
fn engine() -> windows::core::Result<OcrEngine> {
    OcrEngine::TryCreateFromUserProfileLanguages().or_else(|_| OcrEngine::TryCreateFromLanguage(&OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?))
}

/// Ada bahasa pengenal teks yang terpasang di Windows ini?
pub fn available() -> bool {
    engine().is_ok()
}

/// Halaman tegak: dipotong, diputar, abu-abu.
fn upright(p: &Page) -> Result<GrayImage, String> {
    let [x, y, w, h] = p.crop();
    // abu-abu dulu, dan yang utuh dilepas sebelum diputar: halaman 1200 dpi berwarna 400 MB
    let full = image::DynamicImage::ImageRgb8(decode(&p.jpeg)?).into_luma8();
    let gray = if (x, y, w, h) == (0, 0, full.width(), full.height()) { full } else { imageops::crop_imm(&full, x, y, w, h).to_image() };
    Ok(match p.turn % 4 {
        1 => imageops::rotate90(&gray),
        2 => imageops::rotate180(&gray),
        3 => imageops::rotate270(&gray),
        _ => gray,
    })
}

/// Kenali teks satu halaman. Koordinat memakai resolusi asli halaman.
pub fn read(p: &Page) -> Result<Vec<Word>, String> {
    let fail = |e: windows::core::Error| tf!("Couldn't read the text on this page: {}", "Teks halaman ini tidak bisa dikenali: {}"; e.message());
    let engine = engine().map_err(|_| {
        crate::lang::tr("Windows has no text recognition language installed.", "Windows ini belum punya bahasa pengenal teks.").to_string()
    })?;
    let full = upright(p)?;
    let (fw, fh) = full.dimensions();
    let max = OcrEngine::MaxImageDimension().map_err(fail)?;
    // di atas 300 dpi hanya memperlambat
    let k = (300.0 / p.dpi as f32).min(max as f32 / fw.max(fh) as f32).min(1.0);
    let small = if k < 1.0 {
        let to = |v: u32| ((v as f32 * k) as u32).max(1);
        imageops::resize(&full, to(fw), to(fh), imageops::FilterType::Triangle)
    } else {
        full
    };
    let (w, h) = small.dimensions();
    let (kx, ky) = (fw as f32 / w as f32, fh as f32 / h as f32);
    (|| -> windows::core::Result<Vec<Word>> {
        let data = DataWriter::new()?;
        data.WriteBytes(small.as_raw())?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&data.DetachBuffer()?, BitmapPixelFormat::Gray8, w as i32, h as i32)?;
        let result = engine.RecognizeAsync(&bitmap)?.join()?;
        // Kotak kata mengacu ke gambar yang sudah diluruskan; putar titik tengahnya searah jarum jam
        // sebesar TextAngle mengelilingi pusat gambar untuk kembali ke gambar asli. Null = lurus.
        let (sin, cos) = (result.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0) as f32).to_radians().sin_cos();
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut words = vec![];
        for line in result.Lines()? {
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                let (dx, dy) = (r.X + r.Width / 2.0 - cx, r.Y + r.Height / 2.0 - cy);
                // shortcut: kotak tetap mendatar; cukup untuk kertas yang miring beberapa derajat
                let (mx, my) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
                words.push(Word {
                    text: word.Text()?.to_string_lossy(),
                    x: (mx - r.Width / 2.0) * kx,
                    y: (my - r.Height / 2.0) * ky,
                    w: r.Width * kx,
                    h: r.Height * ky,
                });
            }
        }
        Ok(words)
    })()
    .map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        doc::{Doc, Scale},
        ipp::Media,
    };
    use image::{codecs::jpeg::JpegEncoder, Luma};
    use std::{sync::Arc, time::Instant};

    const PT: f32 = 300.0 / 72.0;
    /// Halaman 432 x 216 pt; baris pertama berbasis di y = 150, kedua di y = 90.
    const LINES: [(f32, &str); 2] = [(150.0, "Rapat hari Senin pukul 09.00"), (90.0, "The quick brown fox jumps over the lazy dog")];

    /// Render teks Helvetica lewat mesin PDF Windows pada 300 dpi.
    fn picture(lines: &[(f32, &str)], name: &str) -> GrayImage {
        let size = |t: &str| if t.len() > 45 { 12 } else { 18 };
        let text: String = lines.iter().map(|(y, t)| format!("BT /F0 {} Tf 40 {y} Td ({t}) Tj ET\n", size(t))).collect();
        let objects = [
            "<</Type/Catalog/Pages 2 0 R>>".into(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 432 216]/Resources<</Font<</F0 5 0 R>>>>/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{text}\nendstream", text.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_string(),
        ];
        let (mut pdf, mut xref) = ("%PDF-1.4\n".to_string(), "xref\n0 6\n0000000000 65535 f\r\n".to_string());
        for (i, o) in objects.iter().enumerate() {
            xref += &format!("{:010} 00000 n\r\n", pdf.len());
            pdf += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let at = pdf.len();
        pdf += &format!("{xref}trailer\n<</Size 6/Root 1 0 R>>\nstartxref\n{at}\n%%EOF\n");
        let path = std::env::temp_dir().join(format!("fitprint_ocr_{name}_{}.pdf", std::process::id()));
        std::fs::write(&path, pdf).unwrap();
        let d = Doc::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let (w, h) = d.size(0).unwrap();
        imageops::grayscale(&d.compose(0, &Media::custom(w, h), [0.0; 4], Scale::Actual, 300).unwrap())
    }

    /// Simpan gambar tegak seperti hasil pindai yang perlu diputar `turn` kali.
    fn page(upright: &GrayImage, turn: u8, dpi: u32) -> Page {
        let stored = match turn {
            1 => imageops::rotate270(upright),
            2 => imageops::rotate180(upright),
            3 => imageops::rotate90(upright),
            _ => upright.clone(),
        };
        let mut jpeg = vec![];
        JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&stored).unwrap();
        Page { jpeg: Arc::new(jpeg), px: stored.dimensions(), dpi, gray: true, turn, edge: None, whole: false, found: false }
    }

    fn find<'a>(words: &'a [Word], text: &str) -> &'a Word {
        words.iter().find(|w| w.text == text).unwrap_or_else(|| panic!("\"{text}\" tidak ditemukan"))
    }

    /// Kata pertama tiap baris mulai di x = 40 pt dan duduk di garis dasarnya.
    fn check_place(words: &[Word], tolerance: f32) {
        for (word, base) in [("Rapat", 150.0), ("The", 90.0)] {
            let w = find(words, word);
            let (left, top, bottom) = (40.0 * PT, (216.0 - base - 13.0) * PT, (216.0 - base) * PT);
            // huruf turun (p) menambah sekitar 4 pt di bawah garis dasar
            let ok = (w.x - left).abs() < tolerance && (w.y - top).abs() < tolerance && (bottom - tolerance..bottom + 4.0 * PT + tolerance).contains(&(w.y + w.h));
            assert!(ok, "{word}: ({}, {}, {}, {}), harusnya x {left}, y {top}, bawah {bottom}", w.x, w.y, w.w, w.h);
        }
    }

    #[test]
    fn teks_dikenali_di_keempat_putaran_dari_thread_lain() {
        // tanpa COM yang disiapkan lebih dulu, seperti thread latar belakang
        std::thread::spawn(|| {
            if !available() {
                println!("tidak ada bahasa pengenal teks, uji dilewati");
                return;
            }
            let picture = picture(&LINES, "putar");
            for turn in 0..4 {
                let p = page(&picture, turn, 300);
                let start = Instant::now();
                let words = read(&p).unwrap();
                let text: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
                println!("putaran {turn}: {} | {:.0?}", text.join(" "), start.elapsed());
                for want in LINES.iter().flat_map(|l| l.1.split(' ')) {
                    find(&words, want);
                }
                check_place(&words, 3.0 * PT);
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn halaman_miring_dan_resolusi_tinggi() {
        if !available() {
            println!("tidak ada bahasa pengenal teks, uji dilewati");
            return;
        }
        let straight = picture(&LINES, "miring");
        let (w, h) = straight.dimensions();
        // diputar 3 derajat searah jarum jam mengelilingi pusat
        let (sin, cos) = 3f32.to_radians().sin_cos();
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let skew = GrayImage::from_fn(w, h, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let (sx, sy) = (cx + dx * cos + dy * sin, cy - dx * sin + dy * cos);
            let inside = sx >= 0.0 && sy >= 0.0 && sx < w as f32 && sy < h as f32;
            if inside { *straight.get_pixel(sx as u32, sy as u32) } else { Luma([255]) }
        });
        let words = read(&page(&skew, 0, 300)).unwrap();
        for text in ["Rapat", "09.00", "dog"] {
            let got = find(&words, text);
            let want = read(&page(&straight, 0, 300)).unwrap();
            let want = find(&want, text);
            let (dx, dy) = (want.x + want.w / 2.0 - cx, want.y + want.h / 2.0 - cy);
            let (x, y) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
            let (gx, gy) = (got.x + got.w / 2.0, got.y + got.h / 2.0);
            assert!((gx - x).abs() < 3.0 * PT && (gy - y).abs() < 3.0 * PT, "{text}: ({gx}, {gy}), harusnya ({x}, {y})");
        }
        // 600 dpi: gambar diperkecil, koordinat tetap memakai piksel asli
        let big = imageops::resize(&straight, w * 2, h * 2, imageops::FilterType::Triangle);
        let mut words = read(&page(&big, 0, 600)).unwrap();
        words.iter_mut().for_each(|v| (v.x, v.y, v.w, v.h) = (v.x / 2.0, v.y / 2.0, v.w / 2.0, v.h / 2.0));
        check_place(&words, 3.0 * PT);
    }

    /// Contoh pengenalan bahasa Indonesia: cargo test contoh_indonesia -- --ignored --nocapture
    #[test]
    #[ignore]
    fn contoh_indonesia() {
        let lines = [
            (190.0, "Surat Keterangan Domisili Nomor 470/123/XII/2026"),
            (165.0, "Yang bertanda tangan di bawah ini menerangkan bahwa"),
            (140.0, "Nama: Budi Santoso, Jl. Merdeka No. 45 RT 03/RW 07"),
            (115.0, "Biaya pendaftaran Rp1.250.000,- dibayar paling lambat"),
            (90.0, "Mengetahui, Kepala Desa Sukamaju, Kecamatan Cibeureum"),
            (65.0, "Pengeluaran perlengkapan sehari-hari dipertanggungjawabkan"),
        ];
        let p = page(&picture(&lines, "indonesia"), 0, 300);
        let start = Instant::now();
        let words = read(&p).unwrap();
        println!("{:.0?}", start.elapsed());
        for (y, want) in lines {
            let base = (216.0 - y) * PT;
            let got: Vec<&str> = words.iter().filter(|w| (w.y + w.h / 2.0 - (base - 5.0 * PT)).abs() < 9.0 * PT).map(|w| w.text.as_str()).collect();
            println!("asli  : {want}\nhasil : {}", got.join(" "));
        }
        // satu halaman A4 penuh 300 dpi
        let tile = picture(&LINES, "a4");
        let mut a4 = GrayImage::from_pixel(2480, 3508, Luma([255]));
        (0..3).for_each(|i| imageops::replace(&mut a4, &tile, 200, 200 + i * 1000));
        let p = page(&a4, 0, 300);
        let start = Instant::now();
        println!("A4 300 dpi: {} kata, {:.0?}", read(&p).unwrap().len(), start.elapsed());
    }
}
