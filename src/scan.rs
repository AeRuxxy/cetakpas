//! Klien eSCL minimal: pindai satu halaman dari kaca scanner, lalu gabungkan halaman menjadi PDF.
use crate::{
    ipp::{http, Reply, Request},
    worker::PREVIEW_DPI,
};
use image::{imageops, ImageFormat, RgbImage};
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
/// Batas menunggu satu halaman
const LIMIT: Duration = Duration::from_secs(180);
const NO_SCANNER: &str = "Printer ini tidak punya scanner yang bisa dipakai CetakPas.";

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
        let img = image::load_from_memory_with_format(&self.jpeg, ImageFormat::Jpeg).map_err(|e| format!("Hasil pindai tidak bisa dibaca. Pindai ulang halaman ini. ({e})"))?.to_rgb8();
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
            200 | 404 => return Err(NO_SCANNER.into()),
            n => return Err(format!("Scanner belum siap (HTTP {n}). Tunggu sebentar lalu coba lagi.")),
        }
        // satuan wilayah eSCL: 1/300 inci
        let region = |mm: f32, tag: &str| {
            let n = (mm / 25.4 * 300.0).round() as u32;
            numbers(&xml, tag).first().map_or(n, |max| n.min(*max))
        };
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
            w = region(s.w, "MaxWidth"),
            h = region(s.h, "MaxHeight"),
            mode = if s.gray { "Grayscale8" } else { "RGB24" },
            dpi = dpi,
        );
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let made = self.send("POST", "/eSCL/ScanJobs", &body)?;
        match made.status {
            201 => {}
            503 => return Err("Scanner sedang sibuk. Tunggu sebentar lalu coba lagi.".into()),
            409 => return Err("Scanner menolak pengaturan pindai ini. Coba resolusi atau ukuran lain.".into()),
            n => return Err(format!("Scanner menolak permintaan (HTTP {n}). Matikan lalu nyalakan printer, kemudian coba lagi.")),
        }
        let job = made.location.as_deref().and_then(job_path).ok_or("Scanner memberi jawaban yang tidak dikenal. Matikan lalu nyalakan printer, kemudian coba lagi.")?;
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
        page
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
            if start.elapsed() > LIMIT {
                return Err("Scanner tidak mengirim halaman. Cek pesan di printer, lalu pindai ulang.".into());
            }
            let r = match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(r) => r.map_err(|e| self.lost(e))?,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err("Pemindaian terhenti. Pindai ulang halaman ini.".into()),
            };
            match r.status {
                503 => {}
                200 => {
                    let (w, h, parts) = sof(&r.body).ok_or("Hasil pindai rusak. Pindai ulang halaman ini.")?;
                    return Ok(Some(Page { jpeg: Arc::new(r.body), px: (w, h), dpi, gray: parts == 1, turn: 0, edge: None, whole: false }));
                }
                404 | 410 => return Err("Scanner membatalkan pemindaian sebelum halaman jadi. Pindai ulang.".into()),
                n => return Err(format!("Scanner gagal memindai (HTTP {n}). Cek pesan di printer, lalu pindai ulang.")),
            }
        }
    }

    fn send(&self, method: &str, path: &str, body: &str) -> Res<Reply> {
        request(&self.host, method, path, body, QUICK).map_err(|e| self.lost(e))
    }

    fn lost(&self, e: io::Error) -> String {
        format!("Printer di {} tidak menjawab. Pastikan menyala dan satu Wi-Fi. ({e})", self.host)
    }
}

fn request(host: &str, method: &str, path: &str, body: &str, limit: Duration) -> io::Result<Reply> {
    // "host:port" hanya dipakai server tiruan di uji
    let (host, port) = host.split_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((host, 80));
    let kind = (!body.is_empty()).then_some("text/xml");
    http(&Request { host, port, method, path, kind, body: body.as_bytes(), max: 64 << 20 }, Some(limit))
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

/// PDF 1.4 sekecil mungkin; byte JPEG ditanam apa adanya.
pub fn pdf(pages: &[Page]) -> Vec<u8> {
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
    for (i, p) in pages.iter().enumerate() {
        let n = 3 + i * 3;
        let pt = |px: u32| px as f64 * 72.0 / p.dpi as f64;
        let (w, h) = (pt(p.px.0), pt(p.px.1));
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.4} {h:.4}] /Rotate {} /Resources << /XObject << /Im0 {} 0 R >> >> /Contents {} 0 R >>",
            (p.turn % 4) as u32 * 90,
            n + 2,
            n + 1,
        );
        object(&mut out, &mut at, &page, None);
        let draw = format!("q {w:.4} 0 0 {h:.4} 0 0 cm /Im0 Do Q");
        object(&mut out, &mut at, &format!("<< /Length {} >>", draw.len()), Some(draw.as_bytes()));
        let image = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
            p.px.0,
            p.px.1,
            if p.gray { "DeviceGray" } else { "DeviceRGB" },
            p.jpeg.len(),
        );
        object(&mut out, &mut at, &image, Some(&p.jpeg));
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
        assert!(e.contains("sedang sibuk"), "{e}");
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
        let page = |w: u32, h: u32, gray: bool, turn: u8| Page { jpeg: Arc::new(jpeg(w, h, gray)), px: (w, h), dpi: 100, gray, turn, edge: None, whole: false };
        let pages = [page(400, 600, true, 0), page(500, 300, false, 1)];
        let path = std::env::temp_dir().join(format!("cetakpas_pindai_{}.pdf", std::process::id()));
        std::fs::write(&path, pdf(&pages)).unwrap();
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

    /// Memindai sungguhan: CETAKPAS_HOST=ip cargo test pindai_asli -- --ignored --nocapture
    #[test]
    #[ignore]
    fn pindai_asli() {
        let s = Scanner { host: std::env::var("CETAKPAS_HOST").expect("isi CETAKPAS_HOST") };
        let start = Instant::now();
        let p = s.page(&Setup { w: 210.0, h: 297.0, gray: true, dpi: 150, auto: false }, &AtomicBool::new(false)).unwrap().unwrap();
        let took = start.elapsed();
        let path = std::env::temp_dir().join("cetakpas_pindai_asli.pdf");
        std::fs::write(&path, pdf(std::slice::from_ref(&p))).unwrap();
        println!("{} | {:?} px, {} dpi, gray {}, {} byte | {took:.1?}", path.display(), p.px, p.dpi, p.gray, p.jpeg.len());
        assert_eq!(Doc::open(&path).unwrap().pages(), 1);
    }
}
