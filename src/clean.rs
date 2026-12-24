//! Bersihkan hasil pindai: luruskan kemiringan kecil dan putihkan latar kertas.
use crate::lang::tf;
use crate::scan::Page;
use image::{codecs::jpeg::JpegEncoder, DynamicImage, ExtendedColorType, ImageFormat};
use std::sync::Arc;

/// Di atas ini gambarnya terlalu besar untuk disalin
const MAX_DPI: u32 = 600;
/// Blok cincin tepi yang harus seragam (persen) dan selisih yang masih dianggap seragam
const UNIFORM: usize = 60;
const SPREAD: u8 = 10;
/// Latar lebih gelap dari ini = kertas berwarna atau foto
const LIGHT: u8 = 190;
/// Selisih antarkanal lebih dari ini = kertas berwarna; memutihkannya menggeser semua warna di halaman
const TINT: u8 = 24;
/// Latar seterang ini sudah putih; mengodekan ulang hanya menurunkan mutu
const WHITE: u8 = 253;
/// Kemiringan diluruskan sampai RANGE, mulai TILT (derajat). Dicari sampai SEARCH supaya halaman
/// yang lebih miring ditolak, bukan dicocokkan ke puncak palsu di dalam jangkauan.
const RANGE: f32 = 7.0;
const SEARCH: f32 = 12.0;
const TILT: f32 = 0.2;
/// Skor puncak dibanding median semua sudut: garis teks belasan kali atau lebih, derau dan foto sampai sekitar 3
const PEAK: f64 = 4.0;
/// Skor puncak dibanding skor 0 derajat supaya layak diputar
const GAIN: f64 = 1.2;
/// Piksel tinta paling sedikit pada ~75 dpi, kira-kira sebaris pendek teks
const INK: usize = 400;

/// Gambar mentah, 1 atau 3 kanal
struct Raw {
    v: Vec<u8>,
    w: usize,
    h: usize,
    n: usize,
}

/// Halaman yang sudah diluruskan dan diputihkan; None = tidak ada yang perlu diubah atau tidak aman diubah.
pub fn clean(p: &Page) -> Result<Option<Page>, String> {
    if !(50..=MAX_DPI).contains(&p.dpi) {
        return Ok(None);
    }
    let mut img = load(p)?;
    let Some(level) = ring(&img, p.dpi) else { return Ok(None) };
    let paper = &level.median[..img.n];
    let tint = paper.iter().max().zip(paper.iter().min()).map_or(0, |(a, b)| a - b);
    let whiten = level.uniform && tint <= TINT && paper.iter().all(|m| *m >= LIGHT) && paper.iter().any(|m| *m < WHITE);
    let angle = skew(&img, p.dpi).filter(|a| a.abs() >= TILT);
    if !whiten && angle.is_none() {
        return Ok(None);
    }
    if whiten {
        // skala lurus, tanpa ambang: warna dan foto di halaman tetap utuh
        let lut: Vec<[u8; 256]> = paper.iter().map(|m| std::array::from_fn(|v| (v * 255 / (*m as usize - 6)).min(255) as u8)).collect();
        img.v.chunks_exact_mut(img.n).for_each(|px| px.iter_mut().zip(&lut).for_each(|(v, l)| *v = l[*v as usize]));
    }
    if let Some(a) = angle {
        img = rotate(&img, a, if whiten { [255; 3] } else { level.median });
    }
    let mut jpeg = vec![];
    let kind = if img.n == 1 { ExtendedColorType::L8 } else { ExtendedColorType::Rgb8 };
    JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode(&img.v, img.w as u32, img.h as u32, kind)
        .map_err(|e| tf!("The scan couldn't be cleaned. Scan this page again. ({e})", "Hasil pindai tidak bisa dibersihkan. Pindai ulang halaman ini. ({e})"))?;
    Ok(Some(Page { jpeg: Arc::new(jpeg), px: (img.w as u32, img.h as u32), edge: None, whole: false, ..p.clone() }))
}

/// Bagian halaman yang dipakai saja
fn load(p: &Page) -> Result<Raw, String> {
    let img: DynamicImage = image::load_from_memory_with_format(&p.jpeg, ImageFormat::Jpeg)
        .map_err(|e| tf!("The scan can't be read. Scan this page again. ({e})", "Hasil pindai tidak bisa dibaca. Pindai ulang halaman ini. ({e})"))?;
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (mut v, n) = if p.gray { (img.into_luma8().into_raw(), 1) } else { (img.into_rgb8().into_raw(), 3) };
    let [x, y, w, h] = p.crop().map(|v| v as usize);
    let (x, y) = (x.min(iw), y.min(ih));
    let (w, h) = (w.min(iw - x), h.min(ih - y));
    // dipadatkan di tempat supaya tidak ada salinan kedua
    for row in 0..h {
        let from = ((y + row) * iw + x) * n;
        v.copy_within(from..from + w * n, row * w * n);
    }
    v.truncate(w * h * n);
    Ok(Raw { v, w, h, n })
}

struct Level {
    median: [u8; 3],
    uniform: bool,
}

fn median(v: &mut [u8]) -> u8 {
    let mid = v.len() / 2;
    *v.select_nth_unstable(mid).1
}

/// Warna latar dari cincin 3 sampai 8 mm di dalam tepi, blok 2 mm. None = halaman terlalu kecil.
fn ring(img: &Raw, dpi: u32) -> Option<Level> {
    let mm = |v: f32| (v * dpi as f32 / 25.4).round() as usize;
    let (from, to, b) = (mm(3.0), mm(8.0), mm(2.0).max(2));
    if img.w < mm(30.0) || img.h < mm(30.0) {
        return None;
    }
    let mut blocks: Vec<[u8; 3]> = vec![];
    let mut v = vec![];
    for y in (from..=img.h - from - b).step_by(b) {
        for x in (from..=img.w - from - b).step_by(b) {
            if x >= to && y >= to && x + b <= img.w - to && y + b <= img.h - to {
                continue;
            }
            blocks.push(std::array::from_fn(|c| {
                v.clear();
                v.extend((y..y + b).flat_map(|j| (x..x + b).map(move |i| img.v[(j * img.w + i) * img.n + c.min(img.n - 1)])));
                median(&mut v)
            }));
        }
    }
    let level: [u8; 3] = std::array::from_fn(|c| median(&mut blocks.iter().map(|k| k[c]).collect::<Vec<_>>()));
    let near = blocks.iter().filter(|k| (0..3).all(|c| k[c].abs_diff(level[c]) <= SPREAD)).count();
    Some(Level { median: level, uniform: near * 100 >= blocks.len() * UNIFORM })
}

/// Titik tinta pada ~75 dpi, tanpa tepi halaman dan tanpa bidang pekat (foto, blok warna).
fn ink(img: &Raw, dpi: u32) -> Vec<(f32, f32)> {
    let k = ((dpi + 37) / 75).max(1) as usize;
    let (w, h) = (img.w / k, img.h / k);
    let mut small = vec![0u8; w * h];
    let mut sum = vec![0u32; w];
    for y in 0..h {
        sum.fill(0);
        for row in img.v[y * k * img.w * img.n..(y + 1) * k * img.w * img.n].chunks_exact(img.w * img.n) {
            for (s, cell) in sum.iter_mut().zip(row.chunks_exact(k * img.n)) {
                // hijau mewakili terang warna
                *s += cell.chunks_exact(img.n).map(|p| p[img.n / 2] as u32).sum::<u32>();
            }
        }
        small[y * w..(y + 1) * w].iter_mut().zip(&sum).for_each(|(d, s)| *d = (s / (k * k) as u32) as u8);
    }
    if small.is_empty() {
        return vec![];
    }
    let dark = median(&mut small.clone()).saturating_sub(50);
    // petak 16 piksel (5 mm) yang lebih dari separuhnya gelap bukan teks; tetangganya ikut dibuang agar tepinya tidak terhitung
    const T: usize = 16;
    let (nx, ny) = (w.div_ceil(T), h.div_ceil(T));
    let mut count = vec![0usize; nx * ny];
    for (i, v) in small.iter().enumerate() {
        count[i / w / T * nx + i % w / T] += (*v < dark) as usize;
    }
    let solid = |tx: usize, ty: usize| {
        (ty.saturating_sub(1)..(ty + 2).min(ny)).any(|j| (tx.saturating_sub(1)..(tx + 2).min(nx)).any(|i| count[j * nx + i] > T * T / 2))
    };
    let skip: Vec<bool> = (0..nx * ny).map(|i| solid(i % nx, i / nx)).collect();
    // 3 mm terluar: bayangan tepi kaca
    let m = 9;
    let mut points = vec![];
    for y in m..h.saturating_sub(m) {
        for x in m..w.saturating_sub(m) {
            if small[y * w + x] < dark && !skip[y / T * nx + x / T] {
                points.push((x as f32, y as f32));
            }
        }
    }
    points
}

/// (sudut terbaik, keunggulan atas median, keunggulan atas 0 derajat) dari profil proyeksi baris.
fn profile(points: &[(f32, f32)]) -> (f32, f64, f64) {
    let reach = points.iter().fold(0f32, |m, p| m.max(p.0).max(p.1));
    let shift = reach * SEARCH.to_radians().tan() + 2.0;
    let mut bins = vec![0u32; (reach + 2.0 * shift) as usize + 2];
    let mut score = |deg: f32| {
        bins.fill(0);
        let t = deg.to_radians().tan();
        for &(x, y) in points {
            // geseran acak tetap: tanpa ini 0 derajat selalu tampak paling tajam karena y bulat
            let jitter = ((x as u32).wrapping_mul(2654435761) ^ (y as u32).wrapping_mul(2246822519)) >> 24;
            bins[(y + jitter as f32 / 256.0 - x * t + shift) as usize] += 1;
        }
        bins.windows(2).map(|b| (b[1] as f64 - b[0] as f64).powi(2)).sum::<f64>()
    };
    let coarse: Vec<(f32, f64)> = (-60..=60).map(|i| i as f32 * 0.2).map(|a| (a, score(a))).collect();
    let mut best = coarse.iter().copied().fold((0.0, 0.0), |b, c| if c.1 > b.1 { c } else { b });
    let around = best.0;
    for i in -10..=10 {
        let a = (around + i as f32 * 0.02).clamp(-SEARCH, SEARCH);
        let s = score(a);
        if s > best.1 {
            best = (a, s);
        }
    }
    let mut all: Vec<f64> = coarse.iter().map(|c| c.1).collect();
    all.sort_by(f64::total_cmp);
    (best.0, best.1 / all[all.len() / 2].max(1.0), best.1 / score(0.0).max(1.0))
}

/// Kemiringan garis teks dalam derajat (positif = searah jarum jam). None = tidak yakin.
fn skew(img: &Raw, dpi: u32) -> Option<f32> {
    let mut points = ink(img, dpi);
    if points.len() < INK {
        return None;
    }
    let flat = profile(&points);
    // baris dan kolom dibandingkan: hasil pindai menyamping dan formulir bergaris tegak; arah miringnya terbalik
    points.iter_mut().for_each(|p| *p = (p.1, p.0));
    let side = profile(&points);
    let (angle, peak, gain) = if side.1 > flat.1 { (-side.0, side.1, side.2) } else { flat };
    (peak >= PEAK && angle.abs() <= RANGE && (angle.abs() < TILT || gain >= GAIN)).then_some(angle)
}

/// Putar `deg` derajat berlawanan jarum jam di sekitar tengah, bilinear, ukuran tetap.
fn rotate(src: &Raw, deg: f32, fill: [u8; 3]) -> Raw {
    let (w, h, n) = (src.w, src.h, src.n);
    let (sin, cos) = deg.to_radians().sin_cos();
    let (cx, cy) = ((w - 1) as f32 / 2.0, (h - 1) as f32 / 2.0);
    let mut v = vec![0; src.v.len()];
    for (y, row) in v.chunks_exact_mut(w * n).enumerate() {
        let dy = y as f32 - cy;
        for (x, out) in row.chunks_exact_mut(n).enumerate() {
            let dx = x as f32 - cx;
            let (sx, sy) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (((sx - x0) * 256.0) as u32, ((sy - y0) * 256.0) as u32);
            let (x0, y0) = (x0 as isize, y0 as isize);
            let at = |i: isize, j: isize, c: usize| {
                let inside = i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h;
                if inside { src.v[(j as usize * w + i as usize) * n + c] as u32 } else { fill[c] as u32 }
            };
            for (c, out) in out.iter_mut().enumerate() {
                let top = at(x0, y0, c) * (256 - fx) + at(x0 + 1, y0, c) * fx;
                let bottom = at(x0, y0 + 1, c) * (256 - fx) + at(x0 + 1, y0 + 1, c) * fx;
                *out = ((top * (256 - fy) + bottom * fy + 32768) >> 16) as u8;
            }
        }
    }
    Raw { v, w, h, n }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sudut_di_ujung_pencarian_tidak_panik() {
        // garis miring 12 derajat sampai pojok: puncaknya persis di batas
        for deg in [-12.0f32, 12.0] {
            let t = deg.to_radians().tan();
            let mut p: Vec<(f32, f32)> = (0..9).flat_map(|k| (9..926).map(move |x| (x as f32, (x as f32 * t + k as f32 * 100.0).rem_euclid(926.0).floor()))).collect();
            p.extend([(925.0, 925.0); 300]);
            assert!(profile(&p).0.abs() <= SEARCH);
        }
    }
    use image::{Rgb, RgbImage, imageops};

    fn page(img: RgbImage, dpi: u32, gray: bool) -> Page {
        let px = img.dimensions();
        let mut jpeg = vec![];
        let mut e = JpegEncoder::new_with_quality(&mut jpeg, 95);
        if gray { e.encode_image(&imageops::grayscale(&img)).unwrap() } else { e.encode_image(&img).unwrap() }
        Page { jpeg: Arc::new(jpeg), px, dpi, gray, turn: 0, edge: None, whole: false, found: false }
    }

    /// Lembar w x h mm, miring `deg` searah jarum jam. `ink(u, v)` = tinta di titik (mm) pada kertas.
    fn sheet(w: f32, h: f32, dpi: u32, deg: f32, paper: [u8; 3], ink: impl Fn(f32, f32) -> Option<[u8; 3]>) -> RgbImage {
        let mm = dpi as f32 / 25.4;
        let (sin, cos) = deg.to_radians().sin_cos();
        RgbImage::from_fn((w * mm) as u32, (h * mm) as u32, |x, y| {
            let (dx, dy) = (x as f32 / mm - w / 2.0, y as f32 / mm - h / 2.0);
            let (u, v) = (dx * cos + dy * sin + w / 2.0, dy * cos - dx * sin + h / 2.0);
            let noise = ((x * 7 + y * 13) % 3) as u8;
            Rgb(ink(u, v).unwrap_or(paper.map(|c| (c - 1).saturating_add(noise))))
        })
    }

    /// Baris "kata" selebar 3 sampai 14 mm, sebanyak `lines`
    fn text(w: f32, lines: u32) -> impl Fn(f32, f32) -> Option<[u8; 3]> {
        move |u, v| {
            let line = ((v - 25.0) / 8.0).floor();
            let on = line >= 0.0 && line < lines as f32 && (v - 25.0) % 8.0 < 2.2 && u > 20.0 && u < w - 20.0;
            // huruf: garis tegak 0,6 mm; kata diselingi spasi
            (on && (u + line * 7.3) % 17.0 < 14.0 && (u % 1.3) < 0.8).then_some([25; 3])
        }
    }

    fn out(p: &Page) -> Raw {
        load(p).unwrap()
    }

    fn level_of(p: &Page) -> f32 {
        skew(&out(p), p.dpi).expect("kemiringan tidak terbaca")
    }

    #[test]
    fn miring_diluruskan_dan_latar_putih() {
        for (w, h, dpi, degs) in [(210.0, 297.0, 150, [2.5, -1.3]), (297.0, 210.0, 100, [0.4, -6.5])] {
            for deg in degs {
                for gray in [false, true] {
                    let p = page(sheet(w, h, dpi, deg, [243; 3], text(w, 18)), dpi, gray);
                    assert!((level_of(&p) - deg).abs() < 0.15, "{deg}: {}", level_of(&p));
                    let q = clean(&p).unwrap().unwrap();
                    assert!(level_of(&q).abs() < 0.15, "{deg}: sisa {}", level_of(&q));
                    let i = out(&q);
                    assert_eq!((q.px, q.gray, i.n), (p.px, gray, if gray { 1 } else { 3 }));
                    let white = i.v.iter().filter(|v| **v == 255).count();
                    assert!(white * 10 > i.v.len() * 7, "{white}");
                    assert!(i.v[..(i.w * 20) * i.n].iter().all(|v| *v >= 253), "pojok atas harus putih");
                    assert!(i.v.iter().any(|v| *v < 40));
                    assert!(clean(&q).unwrap().is_none(), "dibersihkan dua kali");
                }
            }
        }
    }

    #[test]
    fn halaman_yang_dibiarkan() {
        let lurus = |img| page(img, 150, false);
        assert!(clean(&lurus(sheet(210.0, 297.0, 150, 0.0, [255; 3], text(210.0, 25)))).unwrap().is_none());
        for deg in [0.0, 3.0] {
            assert!(clean(&lurus(sheet(210.0, 297.0, 150, deg, [255; 3], |_, _| None))).unwrap().is_none(), "kosong");
        }
        // foto penuh: gradasi dan derau
        let noise = |x: u32, y: u32| (x.wrapping_mul(2654435761) ^ y.wrapping_mul(2246822519).rotate_left(13)).wrapping_mul(668265263) >> 24;
        let grad = RgbImage::from_fn(1240, 1754, |x, y| Rgb([(x / 5) as u8, (y / 7) as u8, ((x + y) / 12) as u8]));
        assert!(clean(&lurus(grad)).unwrap().is_none());
        let random = RgbImage::from_fn(1240, 1754, |x, y| Rgb([noise(x, y) as u8; 3]));
        assert!(clean(&lurus(random)).unwrap().is_none());
        // foto gelap miring di halaman putih tanpa teks
        let photo = sheet(210.0, 297.0, 150, 3.0, [255; 3], |u, v| ((40.0..170.0).contains(&u) && (60.0..200.0).contains(&v)).then_some([60, 90, 40]));
        assert!(clean(&lurus(photo)).unwrap().is_none());
        // di luar jangkauan
        for deg in [8.0, 10.0] {
            assert!(skew(&out(&lurus(sheet(210.0, 297.0, 150, deg, [243; 3], text(210.0, 25)))), 150).is_none(), "{deg}");
        }
        let p = page(sheet(210.0, 297.0, 150, 2.0, [243; 3], text(210.0, 25)), 150, false);
        assert!(clean(&Page { dpi: 1200, ..p.clone() }).unwrap().is_none());
        assert!(clean(&Page { edge: Some([0, 0, 100, 100]), ..p }).unwrap().is_none(), "potongan terlalu kecil");
    }

    #[test]
    fn kertas_berwarna_tidak_diputihkan() {
        let color = [250, 220, 120];
        assert!(clean(&page(sheet(210.0, 297.0, 150, 0.0, color, text(210.0, 25)), 150, false)).unwrap().is_none());
        let q = clean(&page(sheet(210.0, 297.0, 150, 2.0, color, text(210.0, 25)), 150, false)).unwrap().unwrap();
        assert!(level_of(&q).abs() < 0.15);
        // termasuk pojok yang terbuka karena diputar
        for at in [0, q.px.0 as usize * 40 + 40] {
            let i = out(&q);
            assert!((0..3).all(|c| i.v[at * 3 + c].abs_diff(color[c]) < 8), "{:?}", &i.v[at * 3..at * 3 + 3]);
        }
    }

    #[test]
    fn foto_di_tengah_tetap_berwarna() {
        let words = text(210.0, 6);
        let img = sheet(210.0, 297.0, 150, 1.5, [243; 3], |u, v| {
            if (50.0..160.0).contains(&u) && (120.0..220.0).contains(&v) { Some([40, 120, 200]) } else { words(u, v) }
        });
        let q = clean(&page(img, 150, false)).unwrap().unwrap();
        assert!(level_of(&q).abs() < 0.15);
        let i = out(&q);
        let c = &i.v[(i.h * 170 / 297 * i.w + i.w / 2) * 3..][..3];
        assert!(c[0] < 60 && (110..140).contains(&c[1]) && c[2] > 190, "{c:?}");
    }

    #[test]
    fn garis_tabel_dan_sedikit_teks() {
        let tegak = |u: f32, v: f32| (u % 25.0 < 0.5 && (20.0..190.0).contains(&u) && (30.0..260.0).contains(&v)).then_some([30; 3]);
        let table = |u: f32, v: f32| {
            let inside = (20.0..190.0).contains(&u) && (30.0..260.0).contains(&v);
            (inside && ((u - 20.0) % 34.0 < 0.4 || (v - 30.0) % 10.0 < 0.4)).then_some([30; 3])
        };
        for deg in [1.8, -0.7] {
            for img in [
                sheet(210.0, 297.0, 150, deg, [243; 3], tegak),
                sheet(210.0, 297.0, 150, deg, [243; 3], table),
                sheet(210.0, 297.0, 150, deg, [243; 3], text(210.0, 3)),
                // dipindai menyamping
                imageops::rotate90(&sheet(210.0, 297.0, 150, deg, [243; 3], text(210.0, 25))),
            ] {
                let q = clean(&page(img, 150, false)).unwrap().unwrap();
                let left = level_of(&q);
                assert!(left.abs() < 0.15, "{deg}: sisa {left}");
            }
        }
    }

    #[test]
    fn potongan_tepi_dipakai() {
        let mut img = RgbImage::from_pixel(1400, 1900, Rgb([60; 3]));
        imageops::replace(&mut img, &sheet(210.0, 297.0, 150, 2.0, [243; 3], text(210.0, 25)), 100, 80);
        let p = Page { edge: Some([100, 80, 1240, 1753]), found: true, turn: 1, ..page(img, 150, false) };
        let q = clean(&p).unwrap().unwrap();
        assert_eq!((q.px, q.edge, q.whole, q.found, q.turn, q.dpi), ((1240, 1753), None, false, true, 1, 150));
        assert!(level_of(&q).abs() < 0.15);
        assert!(out(&q).v[..1240 * 3].iter().all(|v| *v == 255));
    }
}
