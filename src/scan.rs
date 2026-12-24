//! Klien eSCL minimal: pindai satu halaman dari kaca scanner, lalu gabungkan halaman menjadi PDF.
use image::RgbImage;
use std::sync::{atomic::AtomicBool, Arc};

type Res<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Setup {
    /// Ukuran kertas di kaca, mm
    pub w: f32,
    pub h: f32,
    pub gray: bool,
    pub dpi: u32,
}

/// Satu halaman hasil pindai, disimpan sebagai JPEG asli dari printer.
#[derive(Clone)]
pub struct Page {
    pub jpeg: Arc<Vec<u8>>,
    pub px: (u32, u32),
    pub dpi: u32,
    pub gray: bool,
    /// Putaran searah jarum jam, kelipatan 90 derajat (0 sampai 3)
    pub turn: u8,
}

impl Page {
    /// Ukuran tegak setelah diputar, mm
    pub fn size(&self) -> (f32, f32) {
        todo!()
    }

    /// Gambar kecil untuk layar, belum diputar
    pub fn preview(&self) -> Res<RgbImage> {
        todo!()
    }
}

pub struct Scanner {
    pub host: String,
}

impl Scanner {
    /// Pindai satu halaman. Ok(None) = dibatalkan pengguna.
    pub fn page(&self, s: &Setup, cancel: &AtomicBool) -> Res<Option<Page>> {
        let _ = (&self.host, s, cancel);
        todo!()
    }
}

pub fn pdf(pages: &[Page]) -> Vec<u8> {
    let _ = pages;
    todo!()
}
