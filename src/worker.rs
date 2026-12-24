//! Kerja latar: cari printer, buat pratinjau, dan jalankan cetakan tanpa membekukan jendela.
use crate::lang::{tf, tr};
use crate::{
    clean,
    doc::{clipped, Look, Source, Stack},
    ipp::{Caps, Printer, Ticket},
    ocr,
    plan::{numbers, Layout, Sheet, Side},
    raster,
    scan::{self, Page, Scanner, Setup},
};
use image::RgbImage;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub const PREVIEW_DPI: u32 = 110;
/// Batas per kiriman, supaya PDF panjang atau penuh foto tidak memenuhi memori: jumlah sisi dan ukuran datanya.
const BATCH: usize = 8;
const BYTES: usize = 64 << 20;
/// Lama menunggu printer membenarkan pembatalan
const CANCEL: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });

pub enum Msg {
    Found(Vec<(String, String)>),
    Printer(String, Result<Caps, String>),
    /// Berkas yang diminta, dan ukuran halaman tiap berkas serta apakah berkasnya gambar
    Opened(Vec<Source>, Result<Vec<(Vec<(f32, f32)>, bool)>, String>),
    Preview(u64, Result<(RgbImage, [bool; 4]), String>),
    /// Kabar berkala dari printer yang sudah terhubung
    Pulse(String, Result<Caps, String>),
    /// Putaran, halaman, tepi yang terpotong
    Checked(u64, usize, [bool; 4]),
    Progress(String),
    Trouble(Option<String>),
    /// Lembar ke-, dari, nomor halaman di depan, nomor halaman di belakang
    Flip(usize, usize, String, String),
    /// Tray dilaporkan kosong sebelum mencetak; sudah berapa kali dicek
    NoPaper(usize),
    Finished(Result<bool, String>),
    /// Ok(None) = dibatalkan
    Scanned(Result<Option<Shot>, String>),
    /// Halaman yang teksnya sedang dibaca, dari
    Saving(usize, usize),
    /// Nama berkas, dan apakah teksnya bisa dicari (None = memang tidak diminta)
    Saved(Result<(String, Option<bool>), String>),
}

/// Satu halaman pindaian dan gambar kecilnya.
pub type Shown = (Page, RgbImage);

/// Hasil pindai apa adanya, dan versi rapinya kalau ada yang bisa dirapikan.
pub struct Shot {
    pub raw: Shown,
    pub clean: Option<Shown>,
}

/// Dipanggil setelah pesan dikirim, supaya jendela menggambar ulang.
#[derive(Clone)]
pub struct Out(pub Sender<Msg>, pub eframe::egui::Context);
impl Out {
    pub fn send(&self, m: Msg) {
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
                // gagal merapikan bukan alasan membuang pindaiannya
                let clean = clean::clean(&p).ok().flatten().and_then(|c| Some((c.preview().ok()?, c))).map(|(l, c)| (c, l));
                Ok(Shot { raw: (p, look), clean })
            })
            .transpose()
        });
        out.send(Msg::Scanned(r));
    });
    cancel
}

/// Tulis lengkap di sebelahnya dulu, baru ganti: berkas lama tetap utuh kalau disk penuh atau tercabut.
fn replace(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Tulis PDF; `text` = kenali teksnya dulu supaya bisa dicari.
pub fn save(path: PathBuf, name: String, pages: Vec<Page>, text: bool, out: Out) {
    thread::spawn(move || {
        let mut words = vec![];
        let mut found = text;
        for (i, p) in pages.iter().enumerate().filter(|_| text) {
            out.send(Msg::Saving(i + 1, pages.len()));
            // satu halaman yang gagal dibaca tidak boleh menggagalkan penyimpanan
            words.push(ocr::read(p).unwrap_or_else(|_| {
                found = false;
                vec![]
            }));
        }
        let r = replace(&path, &scan::pdf(&pages, &words)).map_err(|e| tf!("Couldn't save {name}. Try another folder, or close the file if it's open. ({e})", "Gagal menyimpan {name}. Coba folder lain, atau tutup berkas itu kalau sedang dibuka. ({e})"));
        out.send(Msg::Saved(r.map(|()| (name, text.then_some(found)))));
    });
}

pub enum View {
    /// true = berkas yang sudah terbuka dipakai lagi (urutannya diubah), false = baca semuanya dari disk
    Open(Vec<Source>, bool),
    Show { id: u64, side: Side, back: bool, look: Look, gray: bool },
    Check(Check),
}

/// Halaman yang perlu diperiksa apakah isinya terpotong; diambil dari belakang.
pub struct Check {
    pub round: u64,
    pub pages: Vec<usize>,
    pub look: Look,
}

/// Satu utas memegang dokumen; permintaan pratinjau yang sudah basi dilewati.
/// Pemeriksaan halaman lain dikerjakan satu per satu saat tidak ada permintaan.
pub fn viewer(out: Out) -> Sender<View> {
    let (tx, rx) = channel::<View>();
    thread::spawn(move || {
        let mut doc: Option<Stack> = None;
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
                            Some(p) => out.send(Msg::Checked(c.round, p, d.side(&vec![Some(p)], false, &c.look, PREVIEW_DPI).map(|i| clipped(&i, c.look.margins, PREVIEW_DPI)).unwrap_or_default())),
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
                View::Open(files, keep) => {
                    // yang lama tetap dipakai kalau ada berkas yang gagal dibuka
                    let r = Stack::open(&files, !keep).map(|s| {
                        check = None;
                        let f = s.files();
                        doc = Some(s);
                        f
                    });
                    out.send(Msg::Opened(files, r));
                }
                View::Show { id, side, back, look, gray } => {
                    if let Some(d) = &doc {
                        let r = d.side(&side, back, &look, PREVIEW_DPI).map(|mut i| {
                            // halaman yang dipaskan ke kotaknya tidak mungkin terpotong
                            let c = if look.layout == Layout::One { clipped(&i, look.margins, PREVIEW_DPI) } else { [false; 4] };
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
    pub sources: Vec<Source>,
    pub sheets: Vec<Sheet>,
    pub look: Look,
    pub kind: Option<String>,
    pub quality: i32,
    pub dpi: u32,
    pub gray: bool,
}

pub struct Running {
    pub cancel: Arc<AtomicBool>,
    /// Jawaban dialog: lembar sudah dibalik, atau soal kertas kosong (true = tetap cetak, false = cek lagi)
    pub answer: Sender<bool>,
}

pub fn print(o: Order, out: Out) -> Running {
    let cancel = Arc::new(AtomicBool::new(false));
    let (answer, rx) = channel();
    let c = cancel.clone();
    thread::spawn(move || {
        let r = run(&o, &out, &c, &rx);
        out.send(Msg::Finished(r));
    });
    Running { cancel, answer }
}

/// "page 3", "pages 8, 1"
pub fn named(side: &Side) -> String {
    let many = side.iter().flatten().count() > 1;
    format!("{} {}", if many { tr("pages", "halaman") } else { tr("page", "halaman") }, numbers(side))
}

/// Ok(false) = dibatalkan pengguna.
fn run(o: &Order, out: &Out, cancel: &AtomicBool, answer: &Receiver<bool>) -> Result<bool, String> {
    if !paper(&o.printer, out, cancel, answer) {
        return Ok(false);
    }
    // yang dicetak harus sama dengan yang dilihat di pratinjau
    let doc = Stack::open(&o.sources, false)?;
    let fronts: Vec<&Side> = o.sheets.iter().map(|s| &s.front).collect();
    let mut done = 0;
    while done < fronts.len() {
        match job(o, &doc, &fronts[done..], false, (done, fronts.len()), out, cancel)? {
            Some(n) => done += n,
            None => return Ok(false),
        }
    }
    // Satu lembar per giliran: urutan tumpukan keluar berbeda tiap printer, jadi tidak ditebak.
    let backs: Vec<(&Side, &Side)> = o.sheets.iter().filter_map(|s| s.back.as_ref().map(|b| (&s.front, b))).collect();
    for (i, (f, b)) in backs.iter().enumerate() {
        out.send(Msg::Flip(i + 1, backs.len(), named(f), named(b)));
        // lembarnya baru dimasukkan lagi, jadi traynya dicek lagi
        if wait(cancel, answer).is_none() || !paper(&o.printer, out, cancel, answer) {
            return Ok(false);
        }
        if job(o, &doc, &[*b], true, (i, backs.len()), out, cancel)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Jawaban pengguna; None = dibatalkan.
fn wait(cancel: &AtomicBool, answer: &Receiver<bool>) -> Option<bool> {
    loop {
        if cancel.load(Relaxed) {
            return None;
        }
        match answer.recv_timeout(Duration::from_millis(200)) {
            Ok(a) => return Some(a),
            Err(RecvTimeoutError::Timeout) => {}
            Err(_) => return None,
        }
    }
}

/// Tunggu sampai ada kertas atau pengguna memilih tetap mencetak; false = dibatalkan.
/// Ditanyakan di awal karena DeskJet 2900 yang kehabisan kertas di tengah cetakan berhenti menjawab sama sekali.
fn paper(p: &Printer, out: &Out, cancel: &AtomicBool, answer: &Receiver<bool>) -> bool {
    for n in 1.. {
        out.send(Msg::Progress(tr("Checking the paper", "Mengecek kertas").into()));
        if !p.no_paper() {
            break;
        }
        out.send(Msg::NoPaper(n));
        match wait(cancel, answer) {
            None => return false,
            Some(true) => break,
            Some(false) => {}
        }
    }
    !cancel.load(Relaxed)
}

/// Kirim sisi-sisi pertama yang muat dalam satu kiriman; hasilnya berapa sisi, None = dibatalkan.
fn job(o: &Order, doc: &Stack, sides: &[&Side], back: bool, (done, all): (usize, usize), out: &Out, cancel: &AtomicBool) -> Result<Option<usize>, String> {
    let mut data = raster::SYNC.to_vec();
    let mut starts = vec![];
    for (i, s) in sides.iter().enumerate().take(BATCH) {
        if cancel.load(Relaxed) {
            return Ok(None);
        }
        let at = data.len();
        // salinan berikutnya dari sisi yang sama tidak digambar ulang
        if let Some(k) = sides[..i].iter().position(|x| x == s) {
            let end = starts.get(k + 1).copied().unwrap_or(at);
            data.extend_from_within(starts[k]..end);
        } else {
            out.send(Msg::Progress(tf!("Preparing {} ({} of {all})", "Menyiapkan {} ({} dari {all})"; named(s), done + i + 1)));
            raster::page(&mut data, &doc.compose(s, back, &o.look, o.dpi)?, &o.look.media, o.dpi, o.gray, o.quality);
        }
        starts.push(at);
        if data.len() > BYTES {
            break;
        }
    }
    raster::set_total(&mut data, &starts);
    let sides = &sides[..starts.len()];
    let name = o.sources.first().map(Source::name).unwrap_or_default();
    let t = Ticket { name: &name, media: &o.look.media, kind: o.kind.as_deref(), quality: o.quality, gray: o.gray };
    if cancel.load(Relaxed) {
        return Ok(None);
    }
    let id = o.printer.create(&t)?;
    let (tx, sent) = channel();
    let p = o.printer.clone();
    thread::spawn(move || {
        let _ = tx.send(p.document(id, &data));
    });
    let all: Side = sides.iter().flat_map(|s| s.iter().copied()).collect();
    out.send(Msg::Progress(tf!("Printing {}", "Mencetak {}"; named(&all))));
    let mut fails = 0;
    // kapan printer menerima pembatalan
    let mut asked: Option<Instant> = None;
    loop {
        if cancel.load(Relaxed) && asked.is_none() {
            out.send(Msg::Progress(tr("Cancelling", "Membatalkan").into()));
            // printer yang sibuk bisa menolak, jadi diulang sampai diterima atau cetakan selesai
            asked = o.printer.cancel(id).is_ok().then(Instant::now);
        }
        if let Ok(Err(e)) = sent.try_recv() {
            if asked.is_some() {
                return Ok(None);
            }
            let _ = o.printer.cancel(id);
            return Err(e);
        }
        match o.printer.job_state(id) {
            Ok(9) => return Ok(asked.is_none().then_some(sides.len())),
            Ok(7) if asked.is_some() => return Ok(None),
            Ok(7) => return Err(tr("The print was cancelled at the printer.", "Cetakan dibatalkan dari printer.").into()),
            Ok(8) => return Err(tr("The printer stopped the print. Check the paper and any message on the printer, then try again.", "Printer menghentikan cetakan. Cek kertas dan pesan di printer, lalu coba lagi.").into()),
            Ok(_) if asked.is_some_and(|t| t.elapsed() > CANCEL) => {
                return Err(tr("The printer hasn't stopped the print yet. Check the printer before printing again.", "Printer belum menghentikan cetakannya. Cek printernya sebelum mencetak lagi.").into())
            }
            Ok(_) => fails = 0,
            Err(e) => {
                fails += 1;
                // DeskJet 2900 diam total saat kertasnya habis, jadi beri waktu mengisi tray (tiap percobaan sekitar 11 detik)
                if fails > if cancel.load(Relaxed) { 5 } else { 30 } {
                    return Err(tf!("Lost the connection to the printer. Check which pages came out before printing again. ({e})", "Sambungan ke printer terputus. Cek kertas yang sudah keluar sebelum mencetak ulang. ({e})"));
                }
            }
        }
        let quiet = || tr("The printer stopped answering. Check that it has paper and no error light.", "Printer berhenti menjawab. Cek kertasnya dan lampu peringatannya.").to_string();
        out.send(Msg::Trouble(if fails > 0 { Some(quiet()) } else { o.printer.trouble() }));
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
    use crate::{doc::Scale, ipp::Media};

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
        let look = Look { media: Media::known("jis_b5_182x257mm").unwrap(), margins: [3.0, 3.0, 12.7, 3.0], scale: Scale::Actual, layout: Layout::One };
        v.send(View::Open(vec![Source::File(p.clone())], false)).unwrap();
        // Check tepat di belakang Show tidak boleh membuang salah satunya
        v.send(View::Show { id: 7, side: vec![Some(0)], back: false, look: look.clone(), gray: true }).unwrap();
        v.send(View::Check(Check { round: 3, pages: vec![0], look })).unwrap();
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

    /// Printer tiruan: tray kosong pada dua pertanyaan pertama.
    #[test]
    fn kertas_dicek_sebelum_mencetak() {
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.46:631").unwrap();
        thread::spawn(move || {
            for (i, s) in l.incoming().enumerate() {
                let mut s = s.unwrap();
                let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
                let _ = s.read_to_end(&mut vec![]);
                let (k, v) = (b"printer-state-reasons", if i < 2 { &b"media-empty-report"[..] } else { b"none" });
                let body = [&[2, 0, 0, 0, 0, 0, 0, 1, 4, 0x44, 0, k.len() as u8][..], k, &[0, v.len() as u8], v, &[3]].concat();
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        let (tx, rx) = channel();
        let out = Out(tx, Default::default());
        let empty = || rx.try_iter().filter_map(|m| if let Msg::NoPaper(n) = m { Some(n) } else { None }).collect::<Vec<_>>();
        let (go, answer) = channel();
        let on = AtomicBool::new(false);
        let p = Printer { host: "127.0.0.46".into() };
        // cek lagi dua kali: yang ketiga sudah ada kertas
        go.send(false).unwrap();
        go.send(false).unwrap();
        assert!(paper(&p, &out, &on, &answer));
        assert_eq!(empty(), [1, 2]);
        // printer yang tidak menjawab tidak menghalangi
        assert!(paper(&Printer { host: "127.0.0.45".into() }, &out, &on, &answer) && empty().is_empty());
        // batal tidak pernah lanjut mencetak
        assert!(!paper(&p, &out, &AtomicBool::new(true), &answer));
        assert_eq!(wait(&AtomicBool::new(true), &answer), None);
    }

    #[test]
    fn simpan_pdf_di_latar() {
        let mut jpeg = vec![];
        let img = RgbImage::from_pixel(200, 300, image::Rgb([255; 3]));
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&img).unwrap();
        let page = Page { jpeg: Arc::new(jpeg), px: (200, 300), dpi: 100, gray: false, turn: 0, edge: None, whole: false, found: false };
        let path = std::env::temp_dir().join(format!("fitprint_simpan_{}.pdf", std::process::id()));
        let (tx, rx) = channel();
        let out = Out(tx, Default::default());
        save(path.clone(), "a.pdf".into(), vec![page.clone(), page.clone()], ocr::available(), out.clone());
        let wait = |rx: &Receiver<Msg>| loop {
            if let Msg::Saved(r) = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                break r;
            }
        };
        assert_eq!(wait(&rx), Ok(("a.pdf".into(), ocr::available().then_some(true))));
        assert_eq!(Stack::open(&[Source::File(path.clone())], true).unwrap().files()[0].0.len(), 2);
        let _ = std::fs::remove_file(&path);
        // folder yang tidak ada: pesannya sampai, bukan diam
        save(path.join("x.pdf"), "x.pdf".into(), vec![page], false, out);
        assert!(wait(&rx).is_err());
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

    /// Printer tiruan: cetakannya dibatalkan begitu dibuat. `busy` = berapa kali pembatalan ditolak,
    /// `after` = keadaan cetakan setelah pembatalan diterima. Hasilnya jawaban job() dan berapa kali dibatalkan.
    fn cancelled(host: &str, busy: usize, after: i32) -> (Result<Option<usize>, String>, usize) {
        use std::{io::Read, sync::atomic::AtomicUsize};
        let l = std::net::TcpListener::bind((host, 631)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let tries = Arc::new(AtomicUsize::new(0));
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
                        8 if t.fetch_add(1, Relaxed) < busy => status = 0x0507,
                        9 => attrs = int(0x23, "job-state", if t.load(Relaxed) > busy { after } else { 5 }),
                        _ => {}
                    }
                    let r = [&[2, 0][..], &status.to_be_bytes(), &[0, 0, 0, 1], &attrs, &[3]].concat();
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", r.len());
                    let _ = s.write_all(&r);
                });
            }
        });
        let o = Order {
            printer: Printer { host: host.into() },
            sources: vec![],
            sheets: vec![],
            look: Look { media: Media::known("jis_b5_182x257mm").unwrap(), margins: [3.0; 4], scale: Scale::Fit, layout: Layout::One },
            kind: None,
            quality: 4,
            dpi: 72,
            gray: true,
        };
        let (tx, _rx) = channel();
        let p = std::env::temp_dir().join(format!("fitprint_batal_{host}_{}.png", std::process::id()));
        RgbImage::from_pixel(50, 70, image::Rgb([255; 3])).save(&p).unwrap();
        let doc = Stack::open(&[Source::File(p.clone())], true).unwrap();
        let _ = std::fs::remove_file(p);
        let side = vec![Some(0)];
        (job(&o, &doc, &[&side, &side], false, (0, 2), &Out(tx, Default::default()), &cancel), tries.load(Relaxed))
    }

    #[test]
    fn batal_diulang_saat_printer_sibuk() {
        assert_eq!(cancelled("127.0.0.47", 1, 7), (Ok(None), 2));
    }

    /// Printer menerima pembatalan tetapi terus melapor sedang memproses.
    #[test]
    fn batal_tidak_ditunggu_selamanya() {
        let (r, tries) = cancelled("127.0.0.44", 0, 5);
        assert!(r.unwrap_err().contains("hasn't stopped") && tries == 1);
    }

    #[test]
    fn berkas_lama_utuh_kalau_gagal_menimpa() {
        let dir = std::env::temp_dir().join(format!("fitprint_timpa_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.pdf");
        std::fs::write(&p, "lama").unwrap();
        let files = || std::fs::read_dir(&dir).unwrap().count();
        // sedang dibuka aplikasi lain yang tidak mengizinkan berkasnya diganti
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&p).unwrap();
        assert!(replace(&p, b"baru").is_err());
        assert_eq!((std::fs::read(&p).unwrap(), files()), (b"lama".to_vec(), 1));
        drop(held);
        replace(&p, b"baru").unwrap();
        assert_eq!((std::fs::read(&p).unwrap(), files()), (b"baru".to_vec(), 1));
        let _ = std::fs::remove_dir_all(dir);
    }
}
