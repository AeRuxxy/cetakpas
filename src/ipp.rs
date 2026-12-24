//! Klien IPP minimal: baca kemampuan printer, buat job, kirim dokumen, pantau, batalkan.
use crate::lang::{tf, tr};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Int(i32),
    Text(String),
    Res(i32),
    Range(i32, i32),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub key: String,
    pub w: f32,
    pub h: f32,
}

const CUSTOM: &str = "custom_fitprint_";

impl Media {
    /// Ukuran dari namanya sendiri, supaya kertas tersimpan benar sebelum printer terhubung.
    pub fn known(key: &str) -> Option<Self> {
        let (w, h) = size_mm(key).filter(|_| !key.starts_with("custom_"))?;
        Some(Media { key: key.into(), w, h })
    }
    pub fn custom(w: f32, h: f32) -> Self {
        Media { key: format!("{CUSTOM}{w}x{h}mm"), w, h }
    }
    pub fn is_custom(&self) -> bool {
        self.key.starts_with(CUSTOM)
    }
    /// Kertas dari config.txt: ukuran baku, atau ukuran khusus buatan aplikasi ini.
    pub fn saved(key: &str) -> Option<Self> {
        let (w, h) = size_mm(key).filter(|(w, h)| [w, h].iter().all(|v| (10.0..=2000.0).contains(*v)))?;
        if key.starts_with(CUSTOM) { Some(Self::custom(w, h)) } else { Self::known(key) }
    }
    pub fn label(&self) -> String {
        let n = match self.key.rsplit_once('_').map_or("", |x| x.0) {
            "iso_a4" => "A4",
            "iso_a5" => "A5",
            "iso_a6" => "A6",
            "iso_b5" => "B5 ISO",
            "jis_b5" => "B5 JIS",
            "iso_dl" => tr("Envelope DL", "Amplop DL"),
            "iso_c6" => tr("Envelope C6", "Amplop C6"),
            "na_number-10" => tr("Envelope No. 10", "Amplop No. 10"),
            "na_letter" => "Letter",
            "na_legal" => "Legal",
            "na_executive" => "Executive",
            "na_govt-letter" => tr("Photo 8 x 10 in", "Foto 8 x 10 in"),
            "na_index-4x6" => tr("Photo 4 x 6 in", "Foto 4 x 6 in"),
            "na_5x7" => tr("Photo 5 x 7 in", "Foto 5 x 7 in"),
            "na_index-5x8" => tr("Card 5 x 8 in", "Kartu 5 x 8 in"),
            "oe_photo-l" => tr("Photo L", "Foto L"),
            "om_small-photo" => tr("Photo 10 x 15 cm", "Foto 10 x 15 cm"),
            "jpn_photo-2l" => tr("Photo 2L", "Foto 2L"),
            "jpn_hagaki" => tr("Card Hagaki", "Kartu pos Hagaki"),
            "jpn_chou3" => tr("Envelope Chou 3", "Amplop Chou 3"),
            "jpn_chou4" => tr("Envelope Chou 4", "Amplop Chou 4"),
            "custom_fitprint" => tr("Custom size", "Ukuran khusus"),
            other => return other.to_string(),
        };
        n.to_string()
    }
}

impl Caps {
    /// Ukuran khusus ini diterima printer?
    pub fn takes(&self, w: f32, h: f32) -> bool {
        self.custom.is_some_and(|(a, b, c, d)| (a..=c).contains(&w) && (b..=d).contains(&h))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub name: String,
    /// Nama unik di jaringan, untuk mengenali printer yang sama saat IP-nya berganti
    pub id: String,
    pub media: Vec<Media>,
    /// (lebar min, tinggi min, lebar maks, tinggi maks) dalam mm
    pub custom: Option<(f32, f32, f32, f32)>,
    /// Tepi yang tidak bisa dicetak: atas, kanan, bawah, kiri (mm)
    pub margins: [f32; 4],
    pub types: Vec<String>,
    pub dpis: Vec<u32>,
    pub gray: bool,
    /// (nama, persen)
    pub inks: Vec<(String, i32)>,
}

fn attr(out: &mut Vec<u8>, tag: u8, name: &str, val: &[u8]) {
    out.push(tag);
    out.extend((name.len() as u16).to_be_bytes());
    out.extend(name.as_bytes());
    out.extend((val.len() as u16).to_be_bytes());
    out.extend(val);
}

fn head(op: u16, uri: &str) -> Vec<u8> {
    let mut b = vec![2, 0];
    b.extend(op.to_be_bytes());
    b.extend(1u32.to_be_bytes());
    b.push(1);
    attr(&mut b, 0x47, "attributes-charset", b"utf-8");
    attr(&mut b, 0x48, "attributes-natural-language", b"en");
    attr(&mut b, 0x45, "printer-uri", uri.as_bytes());
    b
}

/// Atribut IPP datar; nama anggota koleksi ikut sebagai Text di bawah nama atribut induknya.
pub fn parse(b: &[u8]) -> Res<(u16, Vec<(String, Val)>)> {
    let bad = || tr("The printer's reply can't be read.", "Jawaban printer tidak bisa dibaca.").to_string();
    let u16_at = |i: usize| b.get(i..i + 2).map(|x| u16::from_be_bytes([x[0], x[1]])).ok_or_else(bad);
    let i32_of = |v: &[u8], o: usize| v.get(o..o + 4).map(|x| i32::from_be_bytes(x.try_into().unwrap()));
    let status = u16_at(2)?;
    let (mut i, mut name, mut out) = (8, String::new(), vec![]);
    while let Some(&tag) = b.get(i) {
        i += 1;
        if tag == 3 {
            return Ok((status, out));
        }
        if tag < 0x10 {
            continue;
        }
        let n = u16_at(i)? as usize;
        let nm = b.get(i + 2..i + 2 + n).ok_or_else(bad)?;
        i += 2 + n;
        let l = u16_at(i)? as usize;
        let v = b.get(i + 2..i + 2 + l).ok_or_else(bad)?;
        i += 2 + l;
        if !nm.is_empty() {
            name = String::from_utf8_lossy(nm).into_owned();
        }
        let val = match tag {
            0x21 | 0x23 => i32_of(v, 0).map(Val::Int),
            0x32 => i32_of(v, 0).map(Val::Res),
            0x33 => i32_of(v, 0).zip(i32_of(v, 4)).map(|(a, b)| Val::Range(a, b)),
            0x41..=0x4a => Some(Val::Text(String::from_utf8_lossy(v).into_owned())),
            _ => Some(Val::Other),
        };
        out.push((name.clone(), val.ok_or_else(bad)?));
    }
    Err(bad())
}

fn size_mm(key: &str) -> Option<(f32, f32)> {
    let dims = key.rsplit_once('_')?.1;
    let (d, k) = match dims.strip_suffix("mm") {
        Some(d) => (d, 1.0),
        None => (dims.strip_suffix("in")?, 25.4),
    };
    let (w, h) = d.split_once('x')?;
    Some((w.parse::<f32>().ok()? * k, h.parse::<f32>().ok()? * k))
}

pub fn caps_from(a: &[(String, Val)]) -> Caps {
    let texts = |k: &str| a.iter().filter(|x| x.0 == k).filter_map(|x| if let Val::Text(t) = &x.1 { Some(t.clone()) } else { None }).collect::<Vec<_>>();
    let ints = |k: &str| a.iter().filter(|x| x.0 == k).filter_map(|x| if let Val::Int(n) = x.1 { Some(n) } else { None }).collect::<Vec<_>>();
    let margin = |s: &str| ints(&format!("media-{s}-margin-supported")).into_iter().max().unwrap_or(500) as f32 / 100.0;
    let mut c = Caps {
        name: texts("printer-make-and-model").first().cloned().unwrap_or_else(|| "Printer".into()),
        id: texts("printer-dns-sd-name").into_iter().next().unwrap_or_default(),
        margins: [margin("top"), margin("right"), margin("bottom"), margin("left")],
        types: texts("media-type-supported"),
        gray: texts("pwg-raster-document-type-supported").iter().any(|t| t == "sgray_8"),
        dpis: a.iter().filter(|x| x.0 == "pwg-raster-document-resolution-supported").filter_map(|x| if let Val::Res(n) = x.1 { Some(n as u32) } else { None }).collect(),
        inks: texts("marker-names").into_iter().zip(ints("marker-levels")).collect(),
        ..Default::default()
    };
    let (mut lo, mut hi) = (None, None);
    for key in texts("media-supported") {
        let Some((w, h)) = size_mm(&key) else { continue };
        if key.starts_with("custom_min") {
            lo = Some((w, h));
        } else if key.starts_with("custom_max") {
            hi = Some((w, h));
        } else {
            c.media.push(Media { key, w, h });
        }
    }
    c.custom = lo.zip(hi).map(|(a, b)| (a.0, a.1, b.0, b.1));
    c
}

/// Jawaban HTTP; isi hanya dibaca untuk status 200.
pub(crate) struct Reply {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

pub(crate) struct Request<'a> {
    pub host: &'a str,
    pub port: u16,
    pub method: &'a str,
    pub path: &'a str,
    /// Content-Type; None = permintaan tanpa isi
    pub kind: Option<&'a str>,
    pub body: &'a [u8],
    /// Dikirim setelah `body`; dipisah supaya data cetak yang besar tidak perlu disalin
    pub tail: &'a [u8],
    /// Batas besar jawaban
    pub max: u64,
}

/// HTTP ditulis sendiri karena printer HP DeskJet 2900 tidak menjawab kalau nama header huruf kecil,
/// sedangkan pustaka HTTP Rust selalu mengirim huruf kecil.
pub(crate) fn http(q: &Request, limit: Option<Duration>) -> io::Result<Reply> {
    let Request { host, port, method, path, kind, body, tail, max } = *q;
    let addr = (host, port).to_socket_addrs()?.next().ok_or(io::ErrorKind::AddrNotAvailable)?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    s.set_read_timeout(limit)?;
    s.set_write_timeout(limit)?;
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\n")?;
    if let Some(kind) = kind {
        write!(s, "Content-Type: {kind}\r\nContent-Length: {}\r\n", body.len() + tail.len())?;
    }
    s.write_all(b"\r\n")?;
    s.write_all(body)?;
    s.write_all(tail)?;
    response(BufReader::new(s), max)
}

fn ok(r: Reply) -> io::Result<Vec<u8>> {
    if r.status != 200 {
        return Err(io::Error::other(format!("HTTP {}", r.status)));
    }
    Ok(r.body)
}

fn response(mut r: impl BufRead, max: u64) -> io::Result<Reply> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, tr("bad HTTP reply", "jawaban HTTP rusak"));
    let line = |r: &mut dyn BufRead| -> io::Result<String> {
        let mut b = vec![];
        r.take(8192).read_until(b'\n', &mut b)?;
        if b.last() != Some(&b'\n') {
            return Err(bad());
        }
        Ok(String::from_utf8_lossy(&b).trim_end().to_string())
    };
    loop {
        let status: u16 = line(&mut r)?.split(' ').nth(1).and_then(|x| x.parse().ok()).ok_or_else(bad)?;
        let (mut len, mut chunked, mut location) = (None, false, None);
        loop {
            let raw = line(&mut r)?;
            let h = raw.to_ascii_lowercase();
            if h.is_empty() {
                break;
            }
            if let Some(v) = h.strip_prefix("content-length:") {
                len = Some(v.trim().parse::<u64>().map_err(|_| bad())?);
            }
            if h.starts_with("location:") {
                location = Some(raw["location:".len()..].trim().to_string());
            }
            chunked |= h.starts_with("transfer-encoding:") && h.contains("chunked");
        }
        if status == 100 {
            continue;
        }
        let mut out = vec![];
        if status != 200 {
            return Ok(Reply { status, location, body: out });
        }
        if !chunked {
            r.take(len.unwrap_or(max).min(max)).read_to_end(&mut out)?;
            return if len.is_none_or(|l| l == out.len() as u64) { Ok(Reply { status, location, body: out }) } else { Err(bad()) };
        }
        loop {
            let n = u64::from_str_radix(line(&mut r)?.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
            if n == 0 {
                return Ok(Reply { status, location, body: out });
            }
            if n > max - out.len() as u64 {
                return Err(bad());
            }
            let before = out.len() as u64;
            r.by_ref().take(n).read_to_end(&mut out)?;
            if out.len() as u64 != before + n || !line(&mut r)?.is_empty() {
                return Err(bad());
            }
        }
    }
}

#[derive(Clone)]
pub struct Printer {
    pub host: String,
}

pub struct Ticket<'a> {
    pub name: &'a str,
    pub media: &'a Media,
    pub kind: Option<&'a str>,
    pub quality: i32,
    pub gray: bool,
}

impl Printer {
    fn uri(&self) -> String {
        format!("ipp://{}/ipp/print", self.host)
    }

    fn send(&self, body: &[u8], limit: Option<Duration>) -> Res<Vec<(String, Val)>> {
        self.send_with(body, &[], limit)
    }

    fn send_with(&self, body: &[u8], tail: &[u8], limit: Option<Duration>) -> Res<Vec<(String, Val)>> {
        let q = Request { host: &self.host, port: 631, method: "POST", path: "/ipp/print", kind: Some("application/ipp"), body, tail, max: 8 << 20 };
        let raw = http(&q, limit).and_then(ok).map_err(|e| tf!("The printer at {} isn't responding. Check that it is on and on the same Wi-Fi. ({e})", "Printer di {} tidak menjawab. Pastikan menyala dan satu Wi-Fi. ({e})"; self.host))?;
        let (st, a) = parse(&raw)?;
        match st {
            0..=0xff => Ok(a),
            0x040b => Err(tr("The printer rejected these settings. Try another paper size or type.", "Printer menolak pengaturan ini. Coba ukuran atau jenis kertas lain.").into()),
            0x0507 => Err(tr("The printer is busy. Wait a moment and try again.", "Printer sedang sibuk. Tunggu sebentar lalu coba lagi.").into()),
            _ => Err(tf!("The printer rejected the request (code {st:#06x}).", "Printer menolak permintaan (kode {st:#06x}).")),
        }
    }

    const QUICK: Option<Duration> = Some(Duration::from_secs(10));

    pub fn caps(&self) -> Res<Caps> {
        let mut b = head(0x0b, &self.uri());
        attr(&mut b, 0x44, "requested-attributes", b"all");
        b.push(3);
        let c = caps_from(&self.send(&b, Self::QUICK)?);
        if c.media.is_empty() || c.dpis.is_empty() {
            return Err(tr("This printer doesn't support the print format FitPrint uses (PWG Raster).", "Printer ini tidak mendukung format cetak yang dipakai FitPrint (PWG Raster).").into());
        }
        Ok(c)
    }

    fn ticket(&self, op: u16, t: &Ticket) -> Vec<u8> {
        let mut b = head(op, &self.uri());
        attr(&mut b, 0x42, "requesting-user-name", b"FitPrint");
        // batas nama IPP 255 byte
        let name: String = t.name.chars().take(60).collect();
        attr(&mut b, 0x42, "job-name", name.as_bytes());
        // tanpa ini printer boleh diam-diam mengganti ukuran kertas
        attr(&mut b, 0x22, "ipp-attribute-fidelity", &[1]);
        if op == 4 {
            attr(&mut b, 0x49, "document-format", b"image/pwg-raster");
        }
        b.push(2);
        match t.kind {
            None => attr(&mut b, 0x44, "media", t.media.key.as_bytes()),
            Some(kind) => {
                attr(&mut b, 0x34, "media-col", b"");
                attr(&mut b, 0x4a, "", b"media-size");
                attr(&mut b, 0x34, "", b"");
                for (k, v) in [("x-dimension", t.media.w), ("y-dimension", t.media.h)] {
                    attr(&mut b, 0x4a, "", k.as_bytes());
                    attr(&mut b, 0x21, "", &((v * 100.0).round() as i32).to_be_bytes());
                }
                attr(&mut b, 0x37, "", b"");
                attr(&mut b, 0x4a, "", b"media-type");
                attr(&mut b, 0x44, "", kind.as_bytes());
                attr(&mut b, 0x37, "", b"");
            }
        }
        attr(&mut b, 0x44, "sides", b"one-sided");
        attr(&mut b, 0x23, "print-quality", &t.quality.to_be_bytes());
        attr(&mut b, 0x44, "print-color-mode", if t.gray { b"monochrome" } else { b"color" });
        b.push(3);
        b
    }

    #[cfg(test)]
    pub fn validate(&self, t: &Ticket) -> Res<()> {
        self.send(&self.ticket(4, t), Self::QUICK).map(|_| ())
    }

    pub fn create(&self, t: &Ticket) -> Res<i32> {
        int(&self.send(&self.ticket(5, t), Self::QUICK)?, "job-id").ok_or_else(|| tr("The printer didn't return a job number.", "Printer tidak memberi nomor cetakan.").into())
    }

    fn job(&self, op: u16, id: i32) -> Vec<u8> {
        let mut b = head(op, &self.uri());
        attr(&mut b, 0x21, "job-id", &id.to_be_bytes());
        attr(&mut b, 0x42, "requesting-user-name", b"FitPrint");
        b
    }

    /// Tanpa batas waktu: printer menahan kiriman selama ia mencetak atau kehabisan kertas.
    pub fn document(&self, id: i32, data: &[u8]) -> Res<()> {
        let mut b = self.job(6, id);
        attr(&mut b, 0x49, "document-format", b"image/pwg-raster");
        attr(&mut b, 0x22, "last-document", &[1]);
        b.push(3);
        self.send_with(&b, data, None).map(|_| ())
    }

    pub fn cancel(&self, id: i32) -> Res<()> {
        let mut b = self.job(8, id);
        b.push(3);
        self.send(&b, Self::QUICK).map(|_| ())
    }

    pub fn job_state(&self, id: i32) -> Res<i32> {
        let mut b = self.job(9, id);
        b.push(3);
        int(&self.send(&b, Self::QUICK)?, "job-state").ok_or_else(|| tr("Couldn't read the print status.", "Status cetakan tidak terbaca.").into())
    }

    /// Masalah yang perlu tindakan pengguna, misalnya kertas habis.
    pub fn trouble(&self) -> Option<String> {
        self.reasons()?.iter().find_map(|r| explain(r))
    }

    /// Tray kosong? Printer yang tidak menjawab dianggap punya kertas, supaya cetakan tidak terhalang.
    pub fn no_paper(&self) -> bool {
        self.reasons().is_some_and(|r| r.iter().any(|r| paper_out(r)))
    }

    fn reasons(&self) -> Option<Vec<String>> {
        let mut b = head(0x0b, &self.uri());
        attr(&mut b, 0x44, "requested-attributes", b"printer-state-reasons");
        b.push(3);
        let a = self.send(&b, Self::QUICK).ok()?;
        Some(a.into_iter().filter(|x| x.0 == "printer-state-reasons").filter_map(|x| if let Val::Text(t) = x.1 { Some(t) } else { None }).collect())
    }
}

fn int(a: &[(String, Val)], k: &str) -> Option<i32> {
    a.iter().find(|x| x.0 == k).and_then(|x| if let Val::Int(n) = x.1 { Some(n) } else { None })
}

fn paper_out(r: &str) -> bool {
    r.starts_with("media-empty") || r.starts_with("media-needed")
}

fn explain(r: &str) -> Option<String> {
    let s = if paper_out(r) {
        tr("Out of paper. Fill the tray, then press the resume button on the printer.", "Kertas habis. Isi tray, lalu tekan tombol lanjut di printer.")
    } else if r.starts_with("media-jam") {
        tr("Paper jam. Remove the paper, then press the resume button on the printer.", "Kertas macet. Keluarkan kertasnya, lalu tekan tombol lanjut di printer.")
    } else if r.starts_with("cover-open") || r.starts_with("door-open") || r.starts_with("interlock-open") {
        tr("A printer cover is open. Close it first.", "Penutup printer terbuka. Tutup dulu.")
    } else if r.starts_with("marker-supply-empty") {
        tr("Out of ink.", "Tinta habis.")
    } else if r.ends_with("-error") {
        return Some(tf!("The printer reports a problem: {r}. Check the printer.", "Printer melaporkan masalah: {r}. Cek printernya."));
    } else {
        return None;
    };
    Some(s.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Semua nilai berbeda, supaya tepi atau tinta yang tertukar ketahuan.
    #[test]
    fn kemampuan_printer() {
        let (int, text) = (|v| Val::Int(v), |s: &str| Val::Text(s.into()));
        let a: Vec<(String, Val)> = [
            ("printer-make-and-model", text("HP DeskJet")), ("printer-dns-sd-name", text("HP [A1]")),
            ("media-supported", text("iso_a4_210x297mm")), ("media-supported", text("custom_min_76x127mm")), ("media-supported", text("custom_max_216x356mm")), ("media-supported", text("aneh")),
            ("media-type-supported", text("stationery")), ("media-type-supported", text("photographic-glossy")),
            ("media-top-margin-supported", int(100)), ("media-right-margin-supported", int(200)), ("media-bottom-margin-supported", int(300)), ("media-bottom-margin-supported", int(1270)), ("media-left-margin-supported", int(400)),
            ("pwg-raster-document-type-supported", text("srgb_8")), ("pwg-raster-document-resolution-supported", Val::Res(300)), ("pwg-raster-document-resolution-supported", Val::Res(600)),
            ("marker-names", text("color")), ("marker-names", text("black")), ("marker-levels", int(80)), ("marker-levels", int(90)),
        ].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let c = caps_from(&a);
        assert_eq!((c.name.as_str(), c.id.as_str(), c.gray), ("HP DeskJet", "HP [A1]", false));
        assert_eq!(c.margins, [1.0, 2.0, 12.7, 4.0]);
        assert_eq!((c.media.len(), c.media[0].w, c.custom), (1, 210.0, Some((76.0, 127.0, 216.0, 356.0))));
        assert_eq!((c.types.len(), c.dpis.clone(), c.inks.clone()), (2, vec![300, 600], vec![("color".into(), 80), ("black".into(), 90)]));
        assert!(c.takes(100.0, 200.0) && !c.takes(200.0, 100.0) && !Caps::default().takes(100.0, 200.0));
    }

    #[test]
    fn ukuran_dari_nama_media() {
        assert_eq!(size_mm("jis_b5_182x257mm"), Some((182.0, 257.0)));
        assert_eq!(size_mm("na_letter_8.5x11in").map(|x| x.0.round()), Some(216.0));
        assert_eq!(size_mm("aneh"), None);
        assert_eq!(Media::known("jis_b5_182x257mm").map(|m| (m.w, m.h)), Some((182.0, 257.0)));
        assert!(Media::known("").is_none() && Media::known(&Media::custom(100.5, 200.0).key).is_none());
        let m = Media::custom(100.5, 200.0);
        assert_eq!((Media::saved(&m.key), m.is_custom()), (Some(m.clone()), true));
        assert_eq!(Media::saved("iso_a4_210x297mm"), Media::known("iso_a4_210x297mm"));
        assert!(Media::saved("custom_fitprint_NaNx5mm").is_none() && Media::saved("custom_fitprint_0x5mm").is_none());
    }

    #[test]
    fn jawaban_rusak_tidak_panik() {
        let mut b = head(0x0b, "ipp://x/ipp/print");
        b.push(3);
        assert_eq!(parse(&b).unwrap().1.len(), 3);
        for n in 0..b.len() {
            assert!(parse(&b[..n]).is_err());
        }
    }

    #[test]
    fn jawaban_http() {
        let baca = |b: &[u8]| response(b, 8 << 20).and_then(ok);
        let utuh = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n";
        assert_eq!(baca(&utuh[..]).unwrap(), b"abcde");
        assert_eq!(baca(&b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"[..]).unwrap(), b"hi");
        for s in ["", "HTTP/1.1 404 X\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhi", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffff\r\n"] {
            assert!(baca(s.as_bytes()).is_err(), "{s}");
        }
        let r = response(&b"HTTP/1.1 201 Created\r\nLocation: http://x/eSCL/ScanJobs/Ab\r\nContent-Length: 0\r\n\r\n"[..], 8).unwrap();
        assert_eq!((r.status, r.location.as_deref()), (201, Some("http://x/eSCL/ScanJobs/Ab")));
    }

    /// Bertanya ke printer sungguhan tanpa memakai kertas: FITPRINT_HOST=ip cargo test -- --ignored
    #[test]
    #[ignore]
    fn printer_asli_menerima_semua_ukuran() {
        let p = Printer { host: std::env::var("FITPRINT_HOST").expect("isi FITPRINT_HOST") };
        let c = p.caps().unwrap();
        println!("{c:?}");
        let mut all = c.media.clone();
        all.push(Media::custom(120.0, 200.0));
        let mut gagal = vec![];
        for media in &all {
            for kind in [None, Some("stationery")] {
                let t = Ticket { name: "uji", media, kind, quality: 4, gray: false };
                if let Err(e) = p.validate(&t) {
                    gagal.push(format!("{} {kind:?}: {e}", media.key));
                }
            }
        }
        for k in &c.types {
            for (quality, gray) in [(3, true), (4, false), (5, false)] {
                if let Err(e) = p.validate(&Ticket { name: "uji", media: &c.media[0], kind: Some(k), quality, gray }) {
                    gagal.push(format!("{k} q{quality}: {e}"));
                }
            }
        }
        let raksasa = Media::custom(900.0, 900.0);
        println!("ukuran mustahil -> {:?}", p.validate(&Ticket { name: "uji", media: &raksasa, kind: None, quality: 4, gray: false }));
        assert!(gagal.is_empty(), "{gagal:#?}");
    }
}
