//! Kerja latar: cari printer, buat pratinjau, dan jalankan cetakan tanpa membekukan jendela.
use crate::lang::{tf, tr};
use crate::{
    doc::{clipped, Doc, Scale},
    ipp::{Caps, Media, Printer, Ticket},
    raster,
    scan::{Page, Scanner, Setup},
};
use image::RgbImage;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError},
        Arc,
    },
    thread,
    time::Duration,
};

pub const PREVIEW_DPI: u32 = 110;
/// Halaman per kiriman, supaya PDF panjang tidak memenuhi memori.
const BATCH: usize = 8;

pub enum Msg {
    Found(Vec<(String, String)>),
    Printer(String, Result<Caps, String>),
    Opened(PathBuf, Result<Vec<(f32, f32)>, String>),
    Preview(u64, Result<(RgbImage, [bool; 4]), String>),
    /// Kabar berkala dari printer yang sudah terhubung
    Pulse(String, Result<Caps, String>),
    /// Putaran, halaman, tepi yang terpotong
    Checked(u64, usize, [bool; 4]),
    Progress(String),
    Trouble(Option<String>),
    /// Lembar ke-, dari, halaman depan, halaman belakang (nomor mulai 1)
    Flip(usize, usize, usize, usize),
    Finished(Result<bool, String>),
    /// Halaman hasil pindai dan pratinjaunya; Ok(None) = dibatalkan
    Scanned(Result<Option<(Page, RgbImage)>, String>),
}

/// Dipanggil setelah pesan dikirim, supaya jendela menggambar ulang.
#[derive(Clone)]
pub struct Out(pub Sender<Msg>, pub eframe::egui::Context);
impl Out {
    fn send(&self, m: Msg) {
        let _ = self.0.send(m);
        self.1.request_repaint();
    }
}

pub fn discover(out: Out) {
    thread::spawn(move || {
        let mut f = known();
        if f.is_empty() {
            f = find().unwrap_or_default();
        }
        out.send(Msg::Found(f));
    });
}

/// Printer jaringan yang sudah dikenal Windows dan sedang menyala. Cepat, dan tetap jalan di Wi-Fi
/// yang tidak meneruskan siaran pencarian (umum di kos atau kampus).
fn known() -> Vec<(String, String)> {
    let mut ips = vec![];
    if let Ok(k) = windows_registry::LOCAL_MACHINE.open("SYSTEM\\CurrentControlSet\\Enum\\SWD\\DAFWSDProvider") {
        for sub in k.keys().into_iter().flatten() {
            let ip = k.open(&sub).and_then(|d| d.get_string("LocationInformation")).ok().and_then(|u| host_of(&u));
            if let Some(ip) = ip.filter(|ip| !ips.contains(ip)) {
                ips.push(ip);
            }
        }
    }
    let ask: Vec<_> = ips.into_iter().map(|host| thread::spawn(move || Some((Printer { host: host.clone() }.caps().ok()?.id, host)))).collect();
    ask.into_iter().filter_map(|t| t.join().ok()?).collect()
}

/// "http://192.168.1.25:3911/" -> "192.168.1.25"
fn host_of(url: &str) -> Option<String> {
    let h = url.split("://").nth(1)?.split([':', '/']).next()?;
    h.parse::<std::net::Ipv4Addr>().ok().map(|x| x.to_string())
}

/// Cari printer IPP lewat layanan perangkat Windows. Dipilih daripada mDNS langsung karena
/// Windows Firewall memblokir balasan mDNS ke aplikasi biasa di jaringan publik.
fn find() -> windows::core::Result<Vec<(String, String)>> {
    use windows::{core::*, Devices::Enumeration::*, Foundation::IPropertyValue};
    let ip = h!("System.Devices.IpAddress");
    let props: Vec<HSTRING> = vec![ip.clone()];
    let props: windows::Foundation::Collections::IIterable<HSTRING> = props.into();
    let list = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        h!("System.Devices.AepService.ProtocolId:={4526e8c1-8aac-4153-9b16-55e86ada0e54} AND System.Devices.Dnssd.Domain:=\"local\" AND System.Devices.Dnssd.ServiceName:=\"_ipp._tcp\""),
        &props,
        DeviceInformationKind::AssociationEndpointService,
    )?
    .join()?;
    let mut found: Vec<(String, String)> = vec![];
    for d in &list {
        let addr = || -> Result<Option<String>> {
            let mut a = Array::<HSTRING>::new();
            d.Properties()?.Lookup(ip)?.cast::<IPropertyValue>()?.GetStringArray(&mut a)?;
            Ok(a.iter().map(|x| x.to_string_lossy()).find(|x| x.parse::<std::net::Ipv4Addr>().is_ok()))
        };
        if let (Ok(name), Ok(Some(a))) = (d.Name(), addr()) {
            if !found.iter().any(|f| f.1 == a) {
                found.push((name.to_string_lossy(), a));
            }
        }
    }
    Ok(found)
}

pub fn connect(host: String, out: Out) {
    thread::spawn(move || {
        let r = Printer { host: host.clone() }.caps();
        out.send(Msg::Printer(host, r));
    });
}

pub fn pulse(host: String, out: Out) {
    thread::spawn(move || {
        let r = Printer { host: host.clone() }.caps();
        out.send(Msg::Pulse(host, r));
    });
}

/// Pindai satu halaman; yang dikembalikan tanda batalnya.
pub fn scan(host: String, setup: Setup, out: Out) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    thread::spawn(move || {
        let r = Scanner { host }.page(&setup, &c).and_then(|p| {
            p.map(|p| {
                let look = p.preview()?;
                Ok((p, look))
            })
            .transpose()
        });
        out.send(Msg::Scanned(r));
    });
    cancel
}

pub enum View {
    Open(PathBuf),
    Show { id: u64, page: usize, media: Media, margins: [f32; 4], scale: Scale, gray: bool },
    Check(Check),
}

/// Halaman yang perlu diperiksa apakah isinya terpotong; diambil dari belakang.
pub struct Check {
    pub round: u64,
    pub pages: Vec<usize>,
    pub media: Media,
    pub margins: [f32; 4],
    pub scale: Scale,
}

/// Satu utas memegang dokumen; permintaan pratinjau yang sudah basi dilewati.
/// Pemeriksaan halaman lain dikerjakan satu per satu saat tidak ada permintaan.
pub fn viewer(out: Out) -> Sender<View> {
    let (tx, rx) = channel::<View>();
    thread::spawn(move || {
        let mut doc: Option<Doc> = None;
        let mut next = None;
        let mut check: Option<Check> = None;
        loop {
            let v = if let Some(v) = next.take() {
                v
            } else if let (Some(d), Some(c)) = (&doc, &mut check) {
                match rx.try_recv() {
                    Ok(v) => v,
                    Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {
                        match c.pages.pop() {
                            // halaman yang gagal dirender dilaporkan oleh pratinjau dan cetakan
                            Some(p) => out.send(Msg::Checked(c.round, p, d.compose(p, &c.media, c.margins, c.scale, PREVIEW_DPI).map(|i| clipped(&i, c.margins, PREVIEW_DPI)).unwrap_or_default())),
                            None => check = None,
                        }
                        continue;
                    }
                }
            } else {
                match rx.recv() {
                    Ok(v) => v,
                    Err(_) => break,
                }
            };
            if matches!(v, View::Show { .. }) {
                match rx.try_recv() {
                    Ok(View::Check(c)) => check = Some(c),
                    Ok(newer) => {
                        next = Some(newer);
                        continue;
                    }
                    Err(_) => {}
                }
            }
            match v {
                View::Check(c) => check = Some(c),
                View::Open(p) => {
                    (doc, check) = (None, None);
                    let r = Doc::open(&p).and_then(|d| {
                        let s = (0..d.pages()).map(|i| d.size(i)).collect::<Result<Vec<_>, _>>()?;
                        if s.is_empty() {
                            return Err(tr("This file has no pages.", "File ini tidak punya halaman.").into());
                        }
                        doc = Some(d);
                        Ok(s)
                    });
                    out.send(Msg::Opened(p, r));
                }
                View::Show { id, page, media, margins, scale, gray } => {
                    if let Some(d) = &doc {
                        let r = d.compose(page, &media, margins, scale, PREVIEW_DPI).map(|mut i| {
                            let c = clipped(&i, margins, PREVIEW_DPI);
                            if gray {
                                i.pixels_mut().for_each(|p| p.0 = [raster::luma(&p.0); 3]);
                            }
                            (i, c)
                        });
                        out.send(Msg::Preview(id, r));
                    }
                }
            }
        }
    });
    tx
}

#[derive(Clone)]
pub struct Order {
    pub printer: Printer,
    pub path: PathBuf,
    pub pages: Vec<usize>,
    pub copies: usize,
    pub duplex: bool,
    pub media: Media,
    pub margins: [f32; 4],
    pub scale: Scale,
    pub kind: Option<String>,
    pub quality: i32,
    pub dpi: u32,
    pub gray: bool,
}

pub struct Running {
    pub cancel: Arc<AtomicBool>,
    pub flipped: Sender<()>,
}

pub fn print(o: Order, out: Out) -> Running {
    let cancel = Arc::new(AtomicBool::new(false));
    let (flipped, rx) = channel();
    let c = cancel.clone();
    thread::spawn(move || {
        let r = run(&o, &out, &c, &rx);
        out.send(Msg::Finished(r));
    });
    Running { cancel, flipped }
}

/// Lembar kertas berurutan: (depan, belakang).
pub fn sheets(pages: &[usize], copies: usize, duplex: bool) -> Vec<(usize, Option<usize>)> {
    let one: Vec<_> = pages.chunks(if duplex { 2 } else { 1 }).map(|c| (c[0], c.get(1).copied())).collect();
    one.iter().copied().cycle().take(one.len() * copies).collect()
}

/// Ok(false) = dibatalkan pengguna.
fn run(o: &Order, out: &Out, cancel: &AtomicBool, flipped: &Receiver<()>) -> Result<bool, String> {
    let doc = Doc::open(&o.path)?;
    let sh = sheets(&o.pages, o.copies, o.duplex);
    let fronts: Vec<usize> = sh.iter().map(|s| s.0).collect();
    let mut done = 0;
    for part in fronts.chunks(BATCH) {
        if !job(o, &doc, part, (done, fronts.len()), out, cancel)? {
            return Ok(false);
        }
        done += part.len();
    }
    // Satu lembar per giliran: urutan tumpukan keluar berbeda tiap printer, jadi tidak ditebak.
    let backs: Vec<(usize, usize)> = sh.iter().filter_map(|s| s.1.map(|b| (s.0, b))).collect();
    for (i, (f, b)) in backs.iter().enumerate() {
        out.send(Msg::Flip(i + 1, backs.len(), f + 1, b + 1));
        loop {
            if cancel.load(Relaxed) {
                return Ok(false);
            }
            match flipped.recv_timeout(Duration::from_millis(200)) {
                Ok(()) => break,
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return Ok(false),
            }
        }
        if !job(o, &doc, &[*b], (i, backs.len()), out, cancel)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn job(o: &Order, doc: &Doc, pages: &[usize], (done, all): (usize, usize), out: &Out, cancel: &AtomicBool) -> Result<bool, String> {
    let mut data = raster::SYNC.to_vec();
    for (i, p) in pages.iter().enumerate() {
        if cancel.load(Relaxed) {
            return Ok(false);
        }
        out.send(Msg::Progress(tf!("Preparing page {} ({} of {all})", "Menyiapkan halaman {} ({} dari {all})"; p + 1, done + i + 1)));
        let img = doc.compose(*p, &o.media, o.margins, o.scale, o.dpi)?;
        raster::page(&mut data, &img, &o.media, o.dpi, o.gray, o.quality, pages.len() as u32);
    }
    let name = o.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let t = Ticket { name: &name, media: &o.media, kind: o.kind.as_deref(), quality: o.quality, gray: o.gray };
    if cancel.load(Relaxed) {
        return Ok(false);
    }
    let id = o.printer.create(&t)?;
    let (tx, sent) = channel();
    let p = o.printer.clone();
    thread::spawn(move || {
        let _ = tx.send(p.document(id, &data));
    });
    let nums = pages.iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
    out.send(Msg::Progress(tf!("Printing page {nums}", "Mencetak halaman {nums}")));
    let (mut fails, mut asked) = (0, false);
    loop {
        if cancel.load(Relaxed) && !asked {
            out.send(Msg::Progress(tr("Cancelling", "Membatalkan").into()));
            // printer yang sibuk bisa menolak, jadi diulang sampai diterima atau cetakan selesai
            asked = o.printer.cancel(id).is_ok();
        }
        if let Ok(Err(e)) = sent.try_recv() {
            if asked {
                return Ok(false);
            }
            let _ = o.printer.cancel(id);
            return Err(e);
        }
        match o.printer.job_state(id) {
            Ok(9) => return Ok(!asked),
            Ok(7) if asked => return Ok(false),
            Ok(7) => return Err(tr("The print was cancelled at the printer.", "Cetakan dibatalkan dari printer.").into()),
            Ok(8) => return Err(tr("The printer stopped the print. Check the paper and any message on the printer, then try again.", "Printer menghentikan cetakan. Cek kertas dan pesan di printer, lalu coba lagi.").into()),
            Ok(_) => fails = 0,
            Err(e) => {
                fails += 1;
                if fails > 5 {
                    return Err(tf!("Lost the connection to the printer. Check which pages came out before printing again. ({e})", "Sambungan ke printer terputus. Cek kertas yang sudah keluar sebelum mencetak ulang. ({e})"));
                }
            }
        }
        out.send(Msg::Trouble(o.printer.trouble()));
        thread::sleep(Duration::from_millis(1000));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Parity {
    All,
    Odd,
    Even,
}

/// Saring indeks halaman (mulai 0) menurut nomor halamannya (mulai 1).
pub fn only(mut v: Vec<usize>, p: Parity) -> Result<Vec<usize>, String> {
    v.retain(|i| p == Parity::All || (i % 2 == 0) == (p == Parity::Odd));
    match p {
        Parity::Odd if v.is_empty() => Err(tr("There are no odd pages in this selection", "Tidak ada halaman ganjil di pilihan ini").into()),
        Parity::Even if v.is_empty() => Err(tr("There are no even pages in this selection", "Tidak ada halaman genap di pilihan ini").into()),
        _ => Ok(v),
    }
}

/// "1-3,5" menjadi indeks halaman mulai 0. Kosong = semua.
pub fn parse_pages(s: &str, total: usize) -> Result<Vec<usize>, String> {
    if s.trim().is_empty() {
        return Ok((0..total).collect());
    }
    let mut v = vec![];
    for part in s.split(',') {
        let num = |x: &str| x.trim().parse::<usize>().map_err(|_| tr("Enter page numbers like 1-3,5", "Tulis nomor halaman seperti 1-3,5").to_string());
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => (num(part)?, num(part)?),
        };
        if a == 0 || a > b || b > total {
            return Err(tf!("Available pages: 1 to {total}", "Halaman yang ada: 1 sampai {total}"));
        }
        v.extend(a - 1..b);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn cari_printer_asli() {
        let f = known();
        println!("{f:?}");
        assert!(!f.is_empty());
    }

    #[test]
    fn alamat_dari_windows() {
        assert_eq!(host_of("http://192.168.1.25:3911/").as_deref(), Some("192.168.1.25"));
        assert_eq!(host_of("http://[fe80::1]:3911/"), None);
        assert_eq!(host_of("USB"), None);
    }

    #[test]
    fn pratinjau_dan_pemeriksaan() {
        let p = std::env::temp_dir().join(format!("fitprint_uji_{}.png", std::process::id()));
        // 182 x 257 mm pada 300 dpi, merah di tepi bawah
        let mut img = RgbImage::from_pixel(2150, 3035, image::Rgb([255; 3]));
        for y in 3000..3035 {
            (0..2150).for_each(|x| img.put_pixel(x, y, image::Rgb([255, 0, 0])));
        }
        img.save(&p).unwrap();
        let (tx, rx) = channel();
        let v = viewer(Out(tx, Default::default()));
        let media = Media::known("jis_b5_182x257mm").unwrap();
        let margins = [3.0, 3.0, 12.7, 3.0];
        v.send(View::Open(p.clone())).unwrap();
        // Check tepat di belakang Show tidak boleh membuang salah satunya
        v.send(View::Show { id: 7, page: 0, media: media.clone(), margins, scale: Scale::Actual, gray: true }).unwrap();
        v.send(View::Check(Check { round: 3, pages: vec![0], media, margins, scale: Scale::Actual })).unwrap();
        let (mut shown, mut checked) = (false, false);
        while !(shown && checked) {
            match rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Msg::Preview(7, r) => {
                    let (i, c) = r.unwrap();
                    assert!(c[2] && i.pixels().all(|p| p[0] == p[1] && p[1] == p[2]), "pratinjau harus abu-abu");
                    shown = true;
                }
                Msg::Checked(3, 0, c) => {
                    assert!(c[2]);
                    checked = true;
                }
                _ => {}
            }
        }
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn ganjil_genap() {
        let v = parse_pages("2-6", 9).unwrap();
        assert_eq!(only(v.clone(), Parity::All).unwrap(), [1, 2, 3, 4, 5]);
        assert_eq!(only(v.clone(), Parity::Odd).unwrap(), [2, 4]);
        assert_eq!(only(v, Parity::Even).unwrap(), [1, 3, 5]);
        assert!(only(vec![0], Parity::Even).is_err() && only(vec![1], Parity::Odd).is_err());
    }

    #[test]
    fn rentang_halaman() {
        assert_eq!(parse_pages("", 3).unwrap(), [0, 1, 2]);
        assert_eq!(parse_pages(" 1-3, 5", 5).unwrap(), [0, 1, 2, 4]);
        for s in ["0", "4-2", "6", "a", "1,,2", "1-99999999999999999999"] {
            assert!(parse_pages(s, 5).is_err(), "{s}");
        }
    }

    /// Printer tiruan: sibuk saat pertama kali diminta membatalkan.
    #[test]
    fn batal_diulang_saat_printer_sibuk() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.47:631").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (c, t) = (cancel.clone(), tries.clone());
        thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, c, t) = (s.unwrap(), c.clone(), t.clone());
                thread::spawn(move || {
                    let (mut b, mut buf) = (vec![], [0; 65536]);
                    let body = loop {
                        let n = s.read(&mut buf).unwrap();
                        b.extend(&buf[..n]);
                        let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let len: usize = String::from_utf8_lossy(&b[..i]).split("Content-Length: ").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
                        if b.len() >= i + 4 + len {
                            break b[i + 4..].to_vec();
                        }
                    };
                    let int = |tag: u8, name: &str, v: i32| [&[2, tag, 0, name.len() as u8], name.as_bytes(), &[0, 4], &v.to_be_bytes()].concat();
                    let (mut status, mut attrs) = (0u16, vec![]);
                    match body[3] {
                        5 => {
                            attrs = int(0x21, "job-id", 1);
                            c.store(true, Relaxed);
                        }
                        8 if t.fetch_add(1, Relaxed) == 0 => status = 0x0507,
                        9 => attrs = int(0x23, "job-state", if t.load(Relaxed) > 1 { 7 } else { 5 }),
                        _ => {}
                    }
                    let r = [&[2, 0][..], &status.to_be_bytes(), &[0, 0, 0, 1], &attrs, &[3]].concat();
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", r.len());
                    let _ = s.write_all(&r);
                });
            }
        });
        let o = Order {
            printer: Printer { host: "127.0.0.47".into() },
            path: "uji.png".into(),
            pages: vec![0],
            copies: 1,
            duplex: false,
            media: Media::known("jis_b5_182x257mm").unwrap(),
            margins: [3.0; 4],
            scale: Scale::Fit,
            kind: None,
            quality: 4,
            dpi: 72,
            gray: true,
        };
        let (tx, _rx) = channel();
        let doc = Doc::Image(RgbImage::from_pixel(50, 70, image::Rgb([255; 3])));
        assert_eq!(job(&o, &doc, &[0], (0, 1), &Out(tx, Default::default()), &cancel), Ok(false));
        assert_eq!(tries.load(Relaxed), 2);
    }

    #[test]
    fn urutan_lembar() {
        assert_eq!(sheets(&[0, 1, 2], 2, true), [(0, Some(1)), (2, None), (0, Some(1)), (2, None)]);
        assert_eq!(sheets(&[0, 1], 1, false), [(0, None), (1, None)]);
    }
}
