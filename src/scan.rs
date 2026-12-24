//! Klien eSCL minimal: pindai satu halaman dari kaca scanner, lalu gabungkan halaman menjadi PDF.
use crate::lang::{tf, tr};
use crate::{
    ipp::{http, Reply, Request},
    ocr::Word,
    worker::PREVIEW_DPI,
};
use image::{codecs::jpeg::JpegEncoder, imageops, ImageFormat, RgbImage};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{channel, RecvTimeoutError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

type Res<T> = Result<T, String>;

const QUICK: Duration = Duration::from_secs(10);
/// Batas menunggu data berikutnya dari scanner
const LIMIT: Duration = Duration::from_secs(180);

/// Batas menunggu satu halaman utuh. DeskJet 2900 butuh 67 detik untuk 600 dpi dan 265 detik untuk 1200 dpi.
fn page_limit(dpi: u32) -> Duration {
    if dpi > 600 { Duration::from_secs(900) } else { LIMIT }
}
fn no_scanner() -> String {
    tr("This printer has no scanner that FitPrint can use.", "Printer ini tidak punya scanner yang bisa dipakai FitPrint.").into()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Setup {
    /// Ukuran kertas di kaca, mm
    pub w: f32,
    pub h: f32,
    pub gray: bool,
    pub dpi: u32,
    /// Cari tepi kertas sendiri; w dan h diabaikan
    pub auto: bool,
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
    /// Kertas yang ditemukan di gambar: x, y, lebar, tinggi (piksel, sebelum diputar)
    pub edge: Option<[u32; 4]>,
    /// Tampilkan dan simpan seluruh gambar walau tepi kertas ditemukan
    pub whole: bool,
    /// edge adalah kertas yang ditemukan, bukan sekadar kaca tanpa pita ujungnya
    pub found: bool,
}

impl Page {
    /// Bagian gambar yang dipakai: x, y, lebar, tinggi (piksel, sebelum diputar)
    pub fn crop(&self) -> [u32; 4] {
        self.edge.filter(|_| !self.whole).unwrap_or([0, 0, self.px.0, self.px.1])
    }

    /// Ukuran tegak setelah diputar, mm
    pub fn size(&self) -> (f32, f32) {
        let mm = |p: u32| p as f32 / self.dpi as f32 * 25.4;
        let (w, h) = (mm(self.crop()[2]), mm(self.crop()[3]));
        if self.turn % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// Gambar kecil untuk layar, belum diputar
    pub fn preview(&self) -> Res<RgbImage> {
        let img = decode(&self.jpeg)?;
        if self.dpi <= PREVIEW_DPI {
            return Ok(img);
        }
        let small = |p: u32| (p * PREVIEW_DPI / self.dpi).max(1);
        Ok(imageops::thumbnail(&img, small(img.width()), small(img.height())))
    }
}

pub struct Scanner {
    pub host: String,
}

impl Scanner {
    /// Pindai satu halaman. Ok(None) = dibatalkan pengguna.
    pub fn page(&self, s: &Setup, cancel: &AtomicBool) -> Res<Option<Page>> {
        let caps = self.send("GET", "/eSCL/ScannerCapabilities", "")?;
        let xml = String::from_utf8_lossy(&caps.body);
        match caps.status {
            200 if xml.contains("PlatenInputCaps") => {}
            200 | 404 => return Err(no_scanner()),
            n => return Err(tf!("The scanner isn't ready (HTTP {n}). Wait a moment and try again.", "Scanner belum siap (HTTP {n}). Tunggu sebentar lalu coba lagi.")),
        }
        // satuan wilayah eSCL: 1/300 inci; bawaan = kaca A4 penuh
        let max = |tag: &str, a4: u32| numbers(&xml, tag).first().copied().unwrap_or(a4);
        let (max_w, max_h) = (max("MaxWidth", 2550), max("MaxHeight", 3508));
        let region = |mm: f32, max: u32| if s.auto { max } else { ((mm / 25.4 * 300.0).round() as u32).min(max) };
        let (w, h) = (region(s.w, max_w), region(s.h, max_h));
        // wilayah yang sampai 4 mm dari ujung kaca bisa memuat pita gelapnya
        let reach = (w + 47 >= max_w, h + 47 >= max_h);
        let dpi = numbers(&xml, "XResolution").into_iter().filter(|r| *r > 0).min_by_key(|r| r.abs_diff(s.dpi)).unwrap_or(s.dpi);
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                "\n",
                r#"<scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm">"#,
                "<pwg:Version>2.63</pwg:Version><scan:Intent>Document</scan:Intent><pwg:ScanRegions><pwg:ScanRegion>",
                "<pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset>",
                "<pwg:Width>{w}</pwg:Width><pwg:Height>{h}</pwg:Height></pwg:ScanRegion></pwg:ScanRegions><pwg:InputSource>Platen</pwg:InputSource>",
                "<scan:ColorMode>{mode}</scan:ColorMode><scan:XResolution>{dpi}</scan:XResolution><scan:YResolution>{dpi}</scan:YResolution>",
                "<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt></scan:ScanSettings>",
            ),
            w = w,
            h = h,
            // mode abu-abu scanner memutihkan kertas sampai tidak beda dari tutup; cari tepi butuh warna
            mode = if s.gray && !s.auto { "Grayscale8" } else { "RGB24" },
            dpi = dpi,
        );
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let made = self.send("POST", "/eSCL/ScanJobs", &body)?;
        match made.status {
            201 => {}
            503 => return Err(tr("The scanner is busy. Wait a moment and try again.", "Scanner sedang sibuk. Tunggu sebentar lalu coba lagi.").into()),
            409 => return Err(tr("The scanner rejected these settings. Try another resolution or size.", "Scanner menolak pengaturan pindai ini. Coba resolusi atau ukuran lain.").into()),
            n => return Err(tf!("The scanner rejected the request (HTTP {n}). Turn the printer off and on, then try again.", "Scanner menolak permintaan (HTTP {n}). Matikan lalu nyalakan printer, kemudian coba lagi.")),
        }
        let job = made.location.as_deref().and_then(job_path).ok_or(tr("The scanner sent an unknown reply. Turn the printer off and on, then try again.", "Scanner memberi jawaban yang tidak dikenal. Matikan lalu nyalakan printer, kemudian coba lagi."))?;
        let page = self.fetch(&job, dpi, cancel);
        if !matches!(page, Ok(Some(_))) {
            // supaya scanner tidak tertinggal sibuk; job yang sudah selesai menjawab 404
            for _ in 0..5 {
                if self.send("DELETE", &job, "").is_ok_and(|r| r.status != 503) {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        match page? {
            Some(p) => finish(p, s, reach).map(Some),
            None => Ok(None),
        }
    }

    fn fetch(&self, job: &str, dpi: u32, cancel: &AtomicBool) -> Res<Option<Page>> {
        let (tx, rx) = channel();
        let (host, next) = (self.host.clone(), format!("{job}/NextDocument"));
        thread::spawn(move || {
            loop {
                let r = request(&host, "GET", &next, "", LIMIT);
                let busy = matches!(&r, Ok(r) if r.status == 503);
                // kirim gagal = tidak ada lagi yang menunggu, berhenti mencoba
                if tx.send(r).is_err() || !busy {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
        let start = Instant::now();
        loop {
            if cancel.load(Relaxed) {
                return Ok(None);
            }
            if start.elapsed() > page_limit(dpi) {
                return Err(tr("The scanner didn't send the page. Check for a message on the printer, then scan again.", "Scanner tidak mengirim halaman. Cek pesan di printer, lalu pindai ulang.").into());
            }
            let r = match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(r) => r.map_err(|e| self.lost(e))?,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(tr("Scanning stopped. Scan this page again.", "Pemindaian terhenti. Pindai ulang halaman ini.").into()),
            };
            match r.status {
                503 => {}
                200 => {
                    let (w, h, parts) = sof(&r.body).ok_or(tr("The scan is damaged. Scan this page again.", "Hasil pindai rusak. Pindai ulang halaman ini."))?;
                    return Ok(Some(Page { jpeg: Arc::new(r.body), px: (w, h), dpi, gray: parts == 1, turn: 0, edge: None, whole: false, found: false }));
                }
                404 | 410 => return Err(tr("The scanner cancelled before the page was done. Scan again.", "Scanner membatalkan pemindaian sebelum halaman jadi. Pindai ulang.").into()),
                n => return Err(tf!("The scanner failed (HTTP {n}). Check for a message on the printer, then scan again.", "Scanner gagal memindai (HTTP {n}). Cek pesan di printer, lalu pindai ulang.")),
            }
        }
    }

    fn send(&self, method: &str, path: &str, body: &str) -> Res<Reply> {
        request(&self.host, method, path, body, QUICK).map_err(|e| self.lost(e))
    }

    fn lost(&self, e: io::Error) -> String {
        tf!("The printer at {} isn't responding. Check that it is on and on the same Wi-Fi. ({e})", "Printer di {} tidak menjawab. Pastikan menyala dan satu Wi-Fi. ({e})"; self.host)
    }
}

fn request(host: &str, method: &str, path: &str, body: &str, limit: Duration) -> io::Result<Reply> {
    // "host:port" hanya dipakai server tiruan di uji
    let (host, port) = host.split_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((host, 80));
    let kind = (!body.is_empty()).then_some("text/xml");
    http(&Request { host, port, method, path, kind, body: body.as_bytes(), max: 256 << 20 }, Some(limit))
}

/// Semua angka yang menjadi isi elemen bernama `tag`, apa pun awalan namespace-nya.
fn numbers(xml: &str, tag: &str) -> Vec<u32> {
    xml.split(&format!(":{tag}>")).skip(1).filter_map(|x| x.split('<').next()?.trim_end().parse().ok()).collect()
}

/// Hanya path dari Location yang dipakai: sambungan selalu ke host yang dipilih pengguna.
fn job_path(location: &str) -> Option<String> {
    let path = match location.split_once("://") {
        Some((_, rest)) => &rest[rest.find('/')?..],
        None => location,
    };
    let path = path.trim_end_matches('/');
    let id = path.strip_prefix("/eSCL/ScanJobs/")?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_graphic())).then(|| path.to_string())
}

/// (lebar, tinggi, jumlah komponen) dari penanda SOF. None = bukan JPEG utuh yang bisa dipakai.
fn sof(j: &[u8]) -> Option<(u32, u32, u8)> {
    if !j.starts_with(&[0xff, 0xd8]) || !j.ends_with(&[0xff, 0xd9]) {
        return None;
    }
    let u16_at = |b: &[u8], i: usize| b.get(i..i + 2).map(|x| u16::from_be_bytes([x[0], x[1]]));
    let mut i = 2;
    loop {
        if *j.get(i)? != 0xff {
            return None;
        }
        match *j.get(i + 1)? {
            0xff => i += 1,
            0x01 | 0xd0..=0xd7 => i += 2,
            0xd9 | 0xda => return None,
            m => {
                let len = u16_at(j, i + 2)? as usize;
                let seg = j.get(i + 4..i + 2 + len)?;
                if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                    let (h, w, n) = (u16_at(seg, 1)?, u16_at(seg, 3)?, *seg.get(5)?);
                    return (w > 0 && h > 0 && (n == 1 || n == 3)).then_some((w as u32, h as u32, n));
                }
                i += 2 + len;
            }
        }
    }
}

pub(crate) fn decode(jpeg: &[u8]) -> Res<RgbImage> {
    let img = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg);
    Ok(img.map_err(|e| tf!("The scan can't be read. Scan this page again. ({e})", "Hasil pindai tidak bisa dibaca. Pindai ulang halaman ini. ({e})"))?.to_rgb8())
}

/// Cari kertas (mode auto), buang pita ujung kaca, dan jadikan abu-abu bila diminta.
fn finish(mut p: Page, s: &Setup, reach: (bool, bool)) -> Res<Page> {
    if !(s.auto || reach.0 || reach.1) {
        return Ok(p);
    }
    let img = decode(&p.jpeg)?;
    let found = if s.auto { paper(&img, p.dpi) } else { None };
    let (right, bottom) = band(&img, p.dpi);
    let (w, h) = (img.width() - if reach.0 { right } else { 0 }, img.height() - if reach.1 { bottom } else { 0 });
    p.found = found.is_some();
    p.edge = found.or(((w, h) != img.dimensions()).then_some([0, 0, w, h]));
    if s.auto && s.gray {
        let mut gray = imageops::grayscale(&img);
        if let Some([x, y, w, h]) = found {
            let level = median(&mut imageops::crop_imm(&gray, x, y, w, h).to_image().into_raw()) as u32;
            // di bawah 180 itu kertas berwarna atau foto, jangan diputihkan
            if level >= 180 {
                gray.pixels_mut().for_each(|v| v[0] = (v[0] as u32 * 255 / level).min(255) as u8);
            }
        }
        let mut jpeg = vec![];
        JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&gray).map_err(|e| tf!("The scan couldn't be converted to gray. Scan this page again. ({e})", "Hasil pindai tidak bisa dijadikan abu-abu. Pindai ulang halaman ini. ({e})"))?;
        (p.jpeg, p.gray) = (Arc::new(jpeg), true);
    }
    Ok(p)
}

fn median(v: &mut [u8]) -> u8 {
    let mid = v.len() / 2;
    *v.select_nth_unstable(mid).1
}

/// Lebar pita gelap ujung kaca di kanan dan bawah (piksel), paling banyak 4 mm.
fn band(img: &RgbImage, dpi: u32) -> (u32, u32) {
    let (w, h) = img.dimensions();
    let most = dpi * 4 * 10 / 254;
    let dark = |len: u32, at: &dyn Fn(u32) -> (u32, u32)| {
        let mut v: Vec<u8> = (0..64)
            .map(|i| {
                let (x, y) = at(i * len / 64);
                *img.get_pixel(x, y).0.iter().max().unwrap()
            })
            .collect();
        v.sort_unstable();
        v[32] < 120 && v[57] - v[6] <= 90
    };
    let bottom = (0..most.min(h / 4)).take_while(|i| dark(w, &|x| (x, h - 1 - i))).count() as u32;
    // pojok kanan bawah milik pita bawah, jangan ikut menilai pita kanan
    let right = (0..most.min(w / 4)).take_while(|i| dark(h - bottom, &|y| (w - 1 - i, y))).count() as u32;
    (right, bottom)
}

/// Kertas di atas kaca: x, y, lebar, tinggi (piksel). Dibandingkan dengan warna tutup scanner di pojok kanan bawah.
fn paper(img: &RgbImage, dpi: u32) -> Option<[u32; 4]> {
    let mm = dpi as f32 / 25.4;
    let to_px = |v: f32| (v * mm).round() as u32;
    let (right, bottom) = band(img, dpi);
    let (uw, uh) = (img.width() - right, img.height() - bottom);
    // blok 1 mm; blok terluar tidak dinilai karena bayangan tepi kaca
    let b = to_px(1.0).max(1);
    let (nx, ny) = ((uw / b) as usize, (uh / b) as usize);
    if nx < 8 || ny < 8 {
        return None;
    }
    let step = b.div_ceil(6);
    let blocks: Vec<[u8; 3]> = (0..nx * ny)
        .map(|i| {
            let (x0, y0) = ((i % nx) as u32 * b, (i / nx) as u32 * b);
            let (mut v, mut n) = ([[0u8; 36]; 3], 0);
            for y in (y0..y0 + b).step_by(step as usize) {
                for x in (x0..x0 + b).step_by(step as usize) {
                    let p = img.get_pixel(x, y);
                    (0..3).for_each(|c| v[c][n] = p[c]);
                    n += 1;
                }
            }
            v.map(|mut c| median(&mut c[..n]))
        })
        .collect();
    let lid: [u8; 3] = std::array::from_fn(|c| {
        let mut v: Vec<u8> = (ny - 5..ny - 1).flat_map(|y| (nx - 5..nx - 1).map(move |x| y * nx + x)).map(|i| blocks[i][c]).collect();
        median(&mut v)
    });
    let inner = |x: usize, y: usize| x > 0 && y > 0 && x < nx - 1 && y < ny - 1;
    let all: Vec<bool> = (0..nx * ny).map(|i| inner(i % nx, i / nx) && (0..3).any(|c| blocks[i][c].abs_diff(lid[c]) >= 4)).collect();
    let mut mask = all.clone();
    // komponen 4-arah terbesar: (jumlah blok, x0, y0, x1, y1); debu dan bintik terpisah kalah
    let mut best = (0, 0, 0, 0, 0);
    let mut stack = vec![];
    for start in 0..nx * ny {
        if !std::mem::take(&mut mask[start]) {
            continue;
        }
        stack.push(start);
        let mut c = (0, nx, ny, 0, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % nx, i / nx);
            c = (c.0 + 1, c.1.min(x), c.2.min(y), c.3.max(x), c.4.max(y));
            // blok terluar tidak pernah masuk mask, jadi tetangga selalu ada di dalam kisi
            for j in [i - 1, i + 1, i - nx, i + nx] {
                if std::mem::take(&mut mask[j]) {
                    stack.push(j);
                }
            }
        }
        if c.0 > best.0 {
            best = c;
        }
    }
    let (n, x0, y0, x1, y1) = best;
    let area = |n: usize| n as f32 * (b as f32 / mm).powi(2);
    // isi lain di luar kotak: foto di halaman seputih tutup, atau dua kertas; memotong akan membuang sebagian
    let outside = (0..nx * ny).filter(|i| all[*i] && !((x0..=x1).contains(&(i % nx)) && (y0..=y1).contains(&(i / nx)))).count();
    if area(n) < 300.0 || area(outside) > 30.0 || (n as f32) < 0.6 * ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32 {
        return None;
    }
    // menyentuh blok terluar = kertas sampai ke tepi
    let lo = |i: usize| if i <= 1 { 0 } else { i as u32 * b };
    let hi = |i: usize, count: usize, end: u32| if i + 2 >= count { end } else { (i as u32 + 1) * b };
    let (l, t, r, d) = (lo(x0), lo(y0), hi(x1, nx, uw), hi(y1, ny, uh));
    let (w, h) = ((r - l) as f32 / mm, (d - t) as f32 / mm);
    for (a, c) in [(210.0, 297.0), (182.0, 257.0), (148.0, 210.0)] {
        for (pw, ph) in [(a, c), (c, a)] {
            // lebih besar dari ukuran baku berarti miring; memaksakan ukurannya memotong sudut kertas
            if (-3.0..=1.5).contains(&(w - pw)) && (-3.0..=1.5).contains(&(h - ph)) {
                return Some([l, t, to_px(pw).min(uw - l), to_px(ph).min(uh - t)]);
            }
        }
    }
    // buang bayangan tepi kertas
    let trim = to_px(0.3).min((b - 1) / 2);
    let (l, t) = (if l > 0 { l + trim } else { 0 }, if t > 0 { t + trim } else { 0 });
    let (r, d) = (if r < uw { r - trim } else { r }, if d < uh { d - trim } else { d });
    Some([l, t, r - l, d - t])
}

/// Lebar maju Helvetica (per 1000) untuk kode WinAnsi 32..=255, dari berkas AFM Core 14 Adobe (Helvetica.afm); 0 = kode tak terpakai.
#[rustfmt::skip]
const WIDTHS: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 0,
    556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0,
    0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667,
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,
    400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];

/// Teks ke byte WinAnsi; karakter yang tidak ada di sana dibuang.
fn win_ansi(text: &str) -> Vec<u8> {
    // kode 0x80..=0x9F; '\0' = tak terpakai
    const HIGH: &str = "€\0‚ƒ„…†‡ˆ‰Š‹Œ\0Ž\0\0‘’“”•–—˜™š›œ\0žŸ";
    text.chars()
        .filter_map(|c| match c {
            ' '..='~' | '\u{a0}'..='\u{ff}' => Some(c as u8),
            '\0' => None,
            _ => HIGH.chars().position(|h| h == c).map(|i| 0x80 + i as u8),
        })
        .collect()
}

/// Lebar teks WinAnsi dalam satuan per 1000 ukuran huruf.
fn width(text: &[u8]) -> u32 {
    text.iter().map(|&b| WIDTHS[b as usize - 32] as u32).sum()
}

/// Blok teks tak terlihat di atas gambar. `w`, `h` = halaman sebelum diputar (poin); kata memakai bingkai tegak.
fn text_layer(words: &[Word], turn: u8, dpi: u32, w: f64, h: f64) -> Vec<u8> {
    // dari bingkai tegak (y ke atas) ke halaman sebelum /Rotate
    let (matrix, height) = match turn % 4 {
        1 => (format!("0 1 -1 0 {w:.4} 0"), w),
        2 => (format!("-1 0 0 -1 {w:.4} {h:.4}"), h),
        3 => (format!("0 -1 1 0 0 {h:.4}"), w),
        _ => ("1 0 0 1 0 0".into(), h),
    };
    let pt = |px: f32| px as f64 * 72.0 / dpi as f64;
    let mut out = format!("\nq {matrix} cm BT 3 Tr\n").into_bytes();
    for word in words {
        let text = win_ansi(&word.text);
        let wide = width(&text);
        if wide == 0 || word.w <= 0.0 || word.h <= 0.0 {
            continue;
        }
        // kotak OCR pas di tinta: tinggi huruf bergantung ada tidaknya huruf naik dan turun
        let up = if word.text.chars().all(|c| "acegmnopqrsuvwxyz.,:;-".contains(c)) { 0.523 } else { 0.718 };
        let down = if word.text.chars().any(|c| "gjpqy()".contains(c)) { 0.207 } else { 0.0 };
        let size = pt(word.h) / (up + down);
        let base = height - pt(word.y + word.h) + down * size;
        let stretch = pt(word.w) / (wide as f64 / 1000.0 * size) * 100.0;
        out.extend(format!("/F0 {size:.2} Tf {stretch:.2} Tz 1 0 0 1 {:.2} {base:.2} Tm (", pt(word.x)).bytes());
        for b in text {
            if matches!(b, b'(' | b')' | b'\\') {
                out.push(b'\\');
            }
            out.push(b);
        }
        // spasi di akhir supaya salinan satu baris tetap terpisah per kata
        out.extend(b" ) Tj\n");
    }
    out.extend(b"ET Q");
    out
}

/// PDF 1.4 sekecil mungkin; byte JPEG ditanam apa adanya.
/// `text` kosong = tanpa lapisan teks, selain itu satu isian per halaman.
pub fn pdf(pages: &[Page], text: &[Vec<Word>]) -> Vec<u8> {
    fn object(out: &mut Vec<u8>, at: &mut Vec<usize>, dict: &str, stream: Option<&[u8]>) {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n{dict}\n", at.len()).bytes());
        if let Some(s) = stream {
            out.extend(b"stream\n");
            out.extend(s);
            out.extend(b"\nendstream\n");
        }
        out.extend(b"endobj\n");
    }
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut at = vec![];
    object(&mut out, &mut at, "<< /Type /Catalog /Pages 2 0 R >>", None);
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 3)).collect();
    object(&mut out, &mut at, &format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()), None);
    // satu huruf untuk semua halaman, ditaruh setelah objek halaman terakhir
    let font = 3 + pages.len() * 3;
    let fonts = if text.is_empty() { String::new() } else { format!(" /Font << /F0 {font} 0 R >>") };
    for (i, p) in pages.iter().enumerate() {
        let n = 3 + i * 3;
        let pt = |px: u32| px as f64 * 72.0 / p.dpi as f64;
        let [x, y, cw, ch] = p.crop();
        let (w, h) = (pt(cw), pt(ch));
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.4} {h:.4}] /Rotate {} /Resources << /XObject << /Im0 {} 0 R >>{fonts} >> /Contents {} 0 R >>",
            (p.turn % 4) as u32 * 90,
            n + 2,
            n + 1,
        );
        object(&mut out, &mut at, &page, None);
        // gambar tetap utuh; digeser dan dijepit ke halaman. y PDF naik, y potongan turun
        let mut draw = format!("q 0 0 {w:.4} {h:.4} re W n {:.4} 0 0 {:.4} {:.4} {:.4} cm /Im0 Do Q", pt(p.px.0), pt(p.px.1), -pt(x), -pt(p.px.1 - y - ch))
        .into_bytes();
        if let Some(words) = text.get(i) {
            draw.extend(text_layer(words, p.turn, p.dpi, w, h));
        }
        object(&mut out, &mut at, &format!("<< /Length {} >>", draw.len()), Some(&draw));
        let image = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
            p.px.0,
            p.px.1,
            if p.gray { "DeviceGray" } else { "DeviceRGB" },
            p.jpeg.len(),
        );
        object(&mut out, &mut at, &image, Some(&p.jpeg));
    }
    if !text.is_empty() {
        object(&mut out, &mut at, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>", None);
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f\r\n", at.len() + 1).bytes());
    at.iter().for_each(|o| out.extend(format!("{o:010} 00000 n\r\n").bytes()));
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", at.len() + 1).bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        doc::{Doc, Scale},
        ipp::Media,
    };
    use image::{DynamicImage, GrayImage, Luma, Rgb};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::Mutex,
    };

    const SETUP: Setup = Setup { w: 210.0, h: 297.0, gray: true, dpi: 140, auto: false };

    /// Putih dengan kotak hitam di pojok kiri atas.
    fn jpeg(w: u32, h: u32, gray: bool) -> Vec<u8> {
        let ink = |x: u32, y: u32| if x < w / 4 && y < h / 4 { 0u8 } else { 255 };
        let img = if gray {
            DynamicImage::ImageLuma8(GrayImage::from_fn(w, h, |x, y| Luma([ink(x, y)])))
        } else {
            DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| Rgb([ink(x, y); 3])))
        };
        let mut b = io::Cursor::new(vec![]);
        img.write_to(&mut b, ImageFormat::Jpeg).unwrap();
        b.into_inner()
    }

    /// Scanner tiruan. `post` = status untuk job baru; `stuck` = NextDocument tidak pernah menjawab.
    fn fake(post: u16, stuck: bool) -> (Scanner, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.48:0").unwrap();
        let scanner = Scanner { host: l.local_addr().unwrap().to_string() };
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = log.clone();
        thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, seen) = (s.unwrap(), seen.clone());
                thread::spawn(move || {
                    let (mut b, mut buf) = (vec![], [0; 4096]);
                    let req = loop {
                        let n = s.read(&mut buf).unwrap();
                        assert!(n > 0, "permintaan terputus");
                        b.extend(&buf[..n]);
                        let text = String::from_utf8_lossy(&b).into_owned();
                        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                        let len = head.split("Content-Length: ").nth(1).map_or(0, |x| x.lines().next().unwrap().parse().unwrap());
                        if body.len() >= len {
                            break text;
                        }
                    };
                    let asked = {
                        let mut seen = seen.lock().unwrap();
                        seen.push(req.clone());
                        // permintaan pertama untuk halaman dan untuk batal selalu dijawab sibuk
                        let start = if req.starts_with("DELETE ") { "DELETE " } else { "GET /eSCL/ScanJobs/" };
                        seen.iter().filter(|x| x.starts_with(start)).count()
                    };
                    let empty = |status: u16| format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n").into_bytes();
                    let reply = if req.starts_with("GET /eSCL/ScannerCapabilities ") {
                        let xml = "<scan:PlatenInputCaps><scan:MaxWidth>2000</scan:MaxWidth><scan:MaxHeight>3508</scan:MaxHeight>\
                                   <scan:XResolution>75</scan:XResolution><scan:XResolution>150</scan:XResolution></scan:PlatenInputCaps>";
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{xml}", xml.len()).into_bytes()
                    } else if req.starts_with("POST ") {
                        format!("HTTP/1.1 {post} X\r\nLocation: http://192.0.2.1:80/eSCL/ScanJobs/ab-12\r\nContent-Length: 0\r\n\r\n").into_bytes()
                    } else if req.starts_with("DELETE ") {
                        empty(if asked == 1 { 503 } else { 200 })
                    } else if stuck {
                        thread::sleep(Duration::from_secs(30));
                        empty(404)
                    } else if asked == 1 {
                        empty(503)
                    } else {
                        let j = jpeg(40, 60, true);
                        let mut r = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n", j.len()).into_bytes();
                        r.extend(j);
                        r.extend(b"\r\n0\r\n\r\n");
                        r
                    };
                    let _ = s.write_all(&reply);
                });
            }
        });
        (scanner, log)
    }

    #[test]
    fn pindai_setelah_scanner_sempat_sibuk() {
        let (s, log) = fake(201, false);
        let p = s.page(&SETUP, &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!((p.px, p.dpi, p.gray, p.turn), ((40, 60), 150, true, 0));
        let log = log.lock().unwrap();
        assert!(log[1].contains("<pwg:Width>2000</pwg:Width><pwg:Height>3508</pwg:Height>") && log[1].contains("Content-Type: text/xml\r\n"));
        assert_eq!(log.iter().filter(|x| x.starts_with("GET /eSCL/ScanJobs/ab-12/NextDocument ")).count(), 2);
        assert!(!log.iter().any(|x| x.starts_with("DELETE")));
    }

    #[test]
    fn scanner_sibuk_diberitahukan() {
        let (s, _) = fake(503, false);
        let e = s.page(&SETUP, &AtomicBool::new(false)).err().unwrap();
        assert!(e.contains("busy"), "{e}");
    }

    #[test]
    fn batal_saat_menunggu_halaman() {
        let (s, log) = fake(201, true);
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(600));
            c.store(true, Relaxed);
        });
        let start = Instant::now();
        assert!(matches!(s.page(&SETUP, &cancel), Ok(None)));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(log.lock().unwrap().iter().filter(|x| x.starts_with("DELETE /eSCL/ScanJobs/ab-12 ")).count(), 2);
    }

    #[test]
    fn location_hanya_diambil_pathnya() {
        assert_eq!(job_path("http://10.0.0.9:80/eSCL/ScanJobs/a-1").as_deref(), Some("/eSCL/ScanJobs/a-1"));
        assert_eq!(job_path("/eSCL/ScanJobs/a-1/").as_deref(), Some("/eSCL/ScanJobs/a-1"));
        for s in ["", "http://x", "/eSCL/ScanJobs/", "/lain/a", "/eSCL/ScanJobs/a b"] {
            assert!(job_path(s).is_none(), "{s}");
        }
    }

    #[test]
    fn jpeg_terpotong_ditolak() {
        let j = jpeg(30, 20, false);
        assert_eq!(sof(&j), Some((30, 20, 3)));
        for n in 0..j.len() {
            assert!(sof(&j[..n]).is_none(), "{n}");
            // potongan yang kebetulan diberi penutup tidak boleh panik
            let _ = sof(&[&j[..n], &[0xff, 0xd9]].concat());
        }
        assert!(sof(b"bukan jpeg").is_none());
    }

    #[test]
    fn pdf_bisa_dibuka_lagi() {
        let page = |w: u32, h: u32, gray: bool, turn: u8| Page { jpeg: Arc::new(jpeg(w, h, gray)), px: (w, h), dpi: 100, gray, turn, edge: None, whole: false, found: false };
        let pages = [page(400, 600, true, 0), page(500, 300, false, 1)];
        let path = std::env::temp_dir().join(format!("fitprint_pindai_{}.pdf", std::process::id()));
        std::fs::write(&path, pdf(&pages, &[])).unwrap();
        let d = Doc::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(d.pages(), 2);
        // kotak hitam ada di kiri atas; diputar searah jarum jam menjadi kanan atas
        for (i, (p, dark_right)) in pages.iter().zip([false, true]).enumerate() {
            let (w, h) = d.size(i).unwrap();
            let want = p.size();
            assert!((w - want.0).abs() < 0.5 && (h - want.1).abs() < 0.5, "{w} x {h}, harusnya {want:?}");
            let img = d.compose(i, &Media::custom(want.0, want.1), [0.0; 4], Scale::Actual, 100).unwrap();
            let (x, y) = (img.width() / 10, img.height() / 10);
            let (dark, light) = if dark_right { (img.width() - x, x) } else { (x, img.width() - x) };
            assert!(img.get_pixel(dark, y)[0] < 60 && img.get_pixel(light, y)[0] > 200, "halaman {i}");
        }
        assert_eq!(pages[0].preview().unwrap().dimensions(), (400, 600));
        assert_eq!(Page { dpi: 220, ..pages[0].clone() }.preview().unwrap().dimensions(), (200, 300));
    }

    /// Kaca tiruan 150 dpi: tutup 250 berbintik, pita gelap di bawah, kertas bertulisan.
    /// `sheet` = x, y, lebar, tinggi (mm), miring (derajat).
    fn glass(paper_level: u8, sheet: Option<[f32; 5]>) -> RgbImage {
        let mm = 150.0 / 25.4;
        RgbImage::from_fn(1275, 1754, |x, y| {
            let noise = ((x * 7 + y * 13) % 3) as u8;
            if y >= 1743 {
                return Rgb([40 + (y - 1743) as u8 * 3 + noise; 3]);
            }
            // debu
            if x % 191 < 3 && y % 233 < 3 {
                return Rgb([90; 3]);
            }
            if let Some([sx, sy, w, h, deg]) = sheet {
                let (sin, cos) = deg.to_radians().sin_cos();
                let (dx, dy) = (x as f32 / mm - sx, y as f32 / mm - sy);
                let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
                if (0.0..w).contains(&u) && (0.0..h).contains(&v) {
                    let ink = v % 8.0 < 0.7 && u > 10.0 && u < w - 10.0;
                    return Rgb([if ink { 30 } else { paper_level - 1 + noise }; 3]);
                }
            }
            Rgb([249 + noise; 3])
        })
    }

    fn mm_box(b: [u32; 4]) -> [f32; 4] {
        b.map(|v| v as f32 * 25.4 / 150.0)
    }

    #[test]
    fn kertas_ditemukan_di_kaca() {
        for level in [243, 254, 200] {
            // 254 = lebih terang dari tutup
            let got = paper(&glass(level, Some([0.0, 0.0, 182.0, 257.0, 0.0])), 150).unwrap();
            assert_eq!(got, [0, 0, 1075, 1518], "B5 tepat, kertas {level}");
        }
        let got = mm_box(paper(&glass(243, Some([40.0, 70.0, 60.0, 100.0, 0.0])), 150).unwrap());
        let [x, y, w, h] = got;
        // tiap tepi meleset paling banyak 1,5 mm
        assert!([x, y, x + w, y + h].iter().zip([40.0, 70.0, 100.0, 170.0]).all(|(a, b)| (a - b).abs() <= 1.5), "{got:?}");
        let [_, _, w, h] = mm_box(paper(&glass(243, Some([20.0, 10.0, 100.0, 140.0, 3.0])), 150).unwrap());
        assert!((w - 107.2).abs() < 3.0 && (h - 145.0).abs() < 3.0, "miring {w} x {h}");
        let [_, _, w, h] = mm_box(paper(&glass(243, Some([2.0, 0.0, 182.0, 257.0, 0.8])), 150).unwrap());
        assert!(w > 183.0 && h > 257.0, "B5 miring jangan dipotong ke ukuran baku: {w} x {h}");
        assert_eq!(band(&glass(243, None), 150), (0, 11));
        assert_eq!(band(&RgbImage::new(20, 20), 150), (5, 5));
        assert!(paper(&glass(243, None), 150).is_none());
        assert!(paper(&RgbImage::from_pixel(1275, 1754, Rgb([243; 3])), 150).is_none());
        // kertas seputih tutup dengan satu foto kecil 12 x 15 mm (di bawah 3 cm2)
        assert!(paper(&glass(250, None), 150).is_none());
        let mut photo = glass(250, None);
        imageops::replace(&mut photo, &RgbImage::from_pixel(71, 89, Rgb([80; 3])), 300, 300);
        assert!(paper(&photo, 150).is_none());
        // dua struk: jangan pilih salah satu
        let mut two = glass(243, Some([10.0, 10.0, 60.0, 100.0, 0.0]));
        imageops::replace(&mut two, &RgbImage::from_pixel(300, 300, Rgb([243; 3])), 700, 200);
        assert!(paper(&two, 150).is_none());
    }

    #[test]
    fn abu_abu_memutihkan_kertas() {
        let img = glass(243, Some([0.0, 0.0, 182.0, 257.0, 0.0]));
        let mut jpeg = vec![];
        JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(&img).unwrap();
        let page = Page { jpeg: Arc::new(jpeg), px: img.dimensions(), dpi: 150, gray: false, turn: 0, edge: None, whole: false, found: false };
        let p = finish(page.clone(), &Setup { auto: true, ..SETUP }, (true, true)).unwrap();
        assert_eq!((sof(&p.jpeg), p.gray, p.px, p.found), (Some((1275, 1754, 1)), true, (1275, 1754), true));
        assert!(decode(&p.jpeg).unwrap().get_pixel(30, 30)[0] >= 253);
        // pindai biasa: hanya pita yang dibuang, byte JPEG dibiarkan
        let p = finish(page.clone(), &Setup { gray: false, ..SETUP }, (true, true)).unwrap();
        assert_eq!((p.edge, p.found), (Some([0, 0, 1275, 1743]), false));
        assert!(Arc::ptr_eq(&p.jpeg, &page.jpeg));
        assert_eq!(finish(page, &SETUP, (false, false)).unwrap().edge, None);
    }

    #[test]
    fn auto_abu_abu_meminta_warna_seluruh_kaca() {
        let (s, log) = fake(201, false);
        let p = s.page(&Setup { w: 100.0, h: 100.0, auto: true, ..SETUP }, &AtomicBool::new(false)).unwrap().unwrap();
        assert!(p.gray && !p.found);
        let log = log.lock().unwrap();
        assert!(log[1].contains("<scan:ColorMode>RGB24</scan:ColorMode>"));
        assert!(log[1].contains("<pwg:Width>2000</pwg:Width><pwg:Height>3508</pwg:Height>"));
    }

    #[test]
    fn pdf_potong_dan_putar() {
        // 100 dpi; potongan 200 x 300 mulai (100, 150), tanda 20 x 20 di keempat pojoknya
        let [x, y, w, h] = [100u32, 150, 200, 300];
        let marks = [(x, y, 0u8), (x + w - 20, y, 60), (x, y + h - 20, 120), (x + w - 20, y + h - 20, 180)];
        let img = RgbImage::from_fn(500, 600, |px, py| {
            // tanda hitam di luar potongan, menempel di keempat sisinya
            let outside = !(x..x + w).contains(&px) || !(y..y + h).contains(&py);
            if outside && px + 30 >= x && px < x + w + 30 && py + 30 >= y && py < y + h + 30 {
                return Rgb([0; 3]);
            }
            let mark = marks.iter().find(|m| (m.0..m.0 + 20).contains(&px) && (m.1..m.1 + 20).contains(&py));
            Rgb([mark.map_or(255, |m| m.2); 3])
        });
        let mut jpeg = vec![];
        JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(&img).unwrap();
        let page = Page { jpeg: Arc::new(jpeg), px: img.dimensions(), dpi: 100, gray: false, turn: 1, edge: Some([x, y, w, h]), whole: false, found: true };
        let path = std::env::temp_dir().join(format!("fitprint_potong_{}.pdf", std::process::id()));
        std::fs::write(&path, pdf(std::slice::from_ref(&page), &[])).unwrap();
        let d = Doc::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let (got, want) = (d.size(0).unwrap(), page.size());
        assert!((got.0 - want.0).abs() < 0.5 && (got.1 - want.1).abs() < 0.5, "{got:?}, harusnya {want:?}");
        let out = d.compose(0, &Media::custom(want.0, want.1), [0.0; 4], Scale::Actual, 100).unwrap();
        let (ow, oh) = out.dimensions();
        assert!(ow.abs_diff(h) <= 1 && oh.abs_diff(w) <= 1);
        // diputar searah jarum jam: kiri atas jadi kanan atas, dan seterusnya
        for ((cx, cy), v) in [(ow - 10, 10), (ow - 10, oh - 10), (10, 10), (10, oh - 10)].into_iter().zip([0u8, 60, 120, 180]) {
            assert!(out.get_pixel(cx, cy)[0].abs_diff(v) < 20, "pojok ({cx}, {cy})");
        }
        // selain keempat tanda, halaman putih: hitam di luar potongan tidak terlihat
        let black = out.enumerate_pixels().filter(|(px, py, p)| p[0] < 30 && !(*px + 23 >= ow && *py < 23)).count();
        assert_eq!(black, 0);
    }

    fn word(text: &str, x: f32, y: f32, w: f32, h: f32) -> Word {
        Word { text: text.into(), x, y, w, h }
    }

    #[test]
    fn tanpa_teks_byte_tidak_berubah() {
        let p = |turn, edge, gray| Page { jpeg: Arc::new(b"abc".to_vec()), px: (400, 600), dpi: 100, gray, turn, edge, whole: false, found: false };
        let b = pdf(&[p(0, None, true), p(1, Some([10, 20, 300, 400]), false)], &[]);
        // panjang dan sidik FNV-1a keluaran sebelum ada lapisan teks
        let hash = b.iter().fold(0xcbf29ce484222325u64, |h, &c| (h ^ c as u64).wrapping_mul(0x100000001b3));
        assert_eq!((b.len(), hash), (1274, 0x463669cff9337af8));
    }

    #[test]
    fn teks_disandikan_dan_di_escape() {
        assert_eq!(win_ansi("a(é)\\€’\u{4e2d}\n\0"), b"a(\xe9)\\\x80\x92");
        let layer = text_layer(&[word("(a\\b)", 0.0, 0.0, 10.0, 10.0), word("\u{4e2d}", 0.0, 0.0, 10.0, 10.0)], 0, 72, 100.0, 100.0);
        let layer = String::from_utf8(layer).unwrap();
        assert!(layer.contains(r"(\(a\\b\) ) Tj") && layer.matches("Tj").count() == 1, "{layer}");
    }

    #[test]
    fn lebar_kata_sama_dengan_kotaknya() {
        assert_eq!((WIDTHS.len(), width(b"Hello"), width(b" "), width(&win_ansi("é—"))), (224, 722 + 556 + 222 + 222 + 556, 278, 556 + 1000));
        // 144 px pada 144 dpi = 72 pt; kata berhuruf naik tanpa huruf turun
        let layer = String::from_utf8(text_layer(&[word("Hello", 20.0, 40.0, 144.0, 28.72)], 0, 144, 200.0, 100.0)).unwrap();
        let size = 14.36 / 0.718;
        let stretch = 72.0 / (2.278 * size) * 100.0;
        assert!(layer.contains(&format!("/F0 {size:.2} Tf {stretch:.2} Tz 1 0 0 1 10.00 65.64 Tm (Hello ) Tj")), "{layer}");
    }

    #[test]
    fn pdf_berteks_tetap_sama_gambarnya() {
        let page = |turn| Page { jpeg: Arc::new(jpeg(400, 600, true)), px: (400, 600), dpi: 100, gray: true, turn, edge: None, whole: false, found: false };
        let pages = [page(0), page(1), page(2), page(3)];
        let text: Vec<Vec<Word>> = (0..4).map(|_| vec![word("tak (terlihat) \\", 100.0, 100.0, 200.0, 40.0)]).collect();
        let open = |name: &str, bytes: Vec<u8>| {
            let path = std::env::temp_dir().join(format!("fitprint_{name}_{}.pdf", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let d = Doc::open(&path).unwrap();
            let _ = std::fs::remove_file(&path);
            d
        };
        let bytes = pdf(&pages, &text);
        // tiap isian xref menunjuk awal objeknya
        let all = String::from_utf8_lossy(&bytes).into_owned();
        assert!(all.contains("/Size 16 ") && all.matches("/Font << /F0 15 0 R >>").count() == 4);
        let at = bytes.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
        let table = String::from_utf8_lossy(&bytes[at..]).into_owned();
        for (i, line) in table.lines().skip(3).take(15).enumerate() {
            let offset: usize = line[..10].parse().unwrap();
            assert!(bytes[offset..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "objek {}", i + 1);
        }
        let (with, without) = (open("berteks", bytes), open("polos", pdf(&pages, &[])));
        for (i, p) in pages.iter().enumerate() {
            let m = Media::custom(p.size().0, p.size().1);
            let shot = |d: &Doc| d.compose(i, &m, [0.0; 4], Scale::Actual, 100).unwrap();
            assert!(shot(&with) == shot(&without), "halaman {i}");
        }
    }

    /// Cek gambar pindaian asli: FITPRINT_GAMBAR="a.jpg;150;b.jpg;300" cargo test cek_gambar -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cek_gambar() {
        let list = std::env::var("FITPRINT_GAMBAR").expect("isi FITPRINT_GAMBAR");
        for c in list.split(';').collect::<Vec<_>>().chunks(2) {
            let (img, dpi) = (decode(&std::fs::read(c[0]).unwrap()).unwrap(), c[1].parse().unwrap());
            let start = Instant::now();
            let got = paper(&img, dpi);
            let mm = got.map(|b| b.map(|v| v as f32 * 25.4 / dpi as f32));
            println!("{:?} {dpi} dpi: pita {:?}, kertas {got:?} px = {mm:?} mm | {:.1?}", img.dimensions(), band(&img, dpi), start.elapsed());
            let big = imageops::resize(&img, img.width() * 600 / dpi, img.height() * 600 / dpi, imageops::FilterType::Nearest);
            let start = Instant::now();
            let got = paper(&big, 600);
            println!("  diperbesar ke 600 dpi {:?}: {got:?} | {:.1?}", big.dimensions(), start.elapsed());
            for i in 0..14 {
                let y = img.height() - 1 - i * dpi / 100;
                let mut v: Vec<u8> = (0..64).map(|x| img.get_pixel(x * img.width() / 64, y)[0]).collect();
                v.sort_unstable();
                println!("  baris -{}: {} {} {}", img.height() - y, v[6], v[32], v[57]);
            }
        }
    }

    /// Memindai sungguhan: FITPRINT_HOST=ip cargo test pindai_asli -- --ignored --nocapture
    #[test]
    #[ignore]
    fn pindai_asli() {
        let s = Scanner { host: std::env::var("FITPRINT_HOST").expect("isi FITPRINT_HOST") };
        let start = Instant::now();
        let dpi = std::env::var("FITPRINT_DPI").map_or(150, |d| d.parse().unwrap());
        let p = s.page(&Setup { w: 210.0, h: 297.0, gray: true, dpi, auto: true }, &AtomicBool::new(false)).unwrap().unwrap();
        let took = start.elapsed();
        let path = std::env::temp_dir().join("fitprint_pindai_asli.pdf");
        std::fs::write(&path, pdf(std::slice::from_ref(&p), &[])).unwrap();
        println!("{} | {:?} px, {} dpi, gray {}, {} byte | {took:.1?}", path.display(), p.px, p.dpi, p.gray, p.jpeg.len());
        println!("kertas ditemukan {}: {:?} px = {:?} mm", p.found, p.edge, p.size());
        assert_eq!(Doc::open(&path).unwrap().pages(), 1);
    }
}
