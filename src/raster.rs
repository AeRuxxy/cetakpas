//! PWG Raster (PWG 5102.4): format halaman yang diterima printer.
use crate::ipp::Media;
use image::RgbImage;

pub const SYNC: &[u8] = b"RaS2";

pub fn px(mm: f32, dpi: u32) -> u32 {
    (mm / 25.4 * dpi as f32).round() as u32
}

/// Dipakai cetakan dan pratinjau hitam-putih, supaya keduanya sama.
pub fn luma(p: &[u8]) -> u8 {
    ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8
}

/// Letak jumlah halaman di kepala tiap halaman; baru diketahui setelah semuanya disiapkan.
const TOTAL: usize = 452;

/// `starts` = awal tiap halaman di `out`.
pub fn set_total(out: &mut [u8], starts: &[usize]) {
    starts.iter().for_each(|s| out[s + TOTAL..s + TOTAL + 4].copy_from_slice(&(starts.len() as u32).to_be_bytes()));
}

pub fn page(out: &mut Vec<u8>, img: &RgbImage, media: &Media, dpi: u32, gray: bool, quality: i32) {
    let (w, h) = img.dimensions();
    let bpp = if gray { 1 } else { 3 };
    let mut hd = [0u8; 1796];
    hd[..9].copy_from_slice(b"PwgRaster");
    let mut set = |o: usize, v: &[u32]| v.iter().enumerate().for_each(|(i, v)| hd[o + i * 4..o + i * 4 + 4].copy_from_slice(&v.to_be_bytes()));
    set(276, &[dpi, dpi]);
    set(340, &[1]);
    set(352, &[px(media.w, 72), px(media.h, 72)]);
    set(372, &[w, h]);
    set(384, &[8, 8 * bpp, w * bpp]);
    set(400, &[if gray { 18 } else { 19 }]);
    set(420, &[bpp]);
    set(TOTAL, &[0, 1, 1]);
    set(464, &[0, 0, w, h]);
    set(484, &[quality as u32]);
    let key = &media.key.as_bytes()[..media.key.len().min(63)];
    hd[1732..1732 + key.len()].copy_from_slice(key);
    out.extend(hd);

    let line = |y: u32| -> Vec<u8> {
        let s = &img.as_raw()[(y * w * 3) as usize..((y + 1) * w * 3) as usize];
        if gray {
            s.chunks_exact(3).map(luma).collect()
        } else {
            s.to_vec()
        }
    };
    let mut y = 0;
    let mut cur = (h > 0).then(|| line(0));
    while let Some(row) = cur {
        let mut rep = 0u8;
        cur = None;
        for n in y + 1..h {
            let next = line(n);
            if next != row || rep == 255 {
                cur = Some(next);
                break;
            }
            rep += 1;
        }
        y += rep as u32 + 1;
        out.push(rep);
        pack(out, &row, bpp as usize);
    }
}

/// PackBits per piksel: n<128 = ulangi n+1 kali, n>128 = 257-n piksel apa adanya.
fn pack(out: &mut Vec<u8>, row: &[u8], bpp: usize) {
    let p: Vec<&[u8]> = row.chunks_exact(bpp).collect();
    let mut i = 0;
    while i < p.len() {
        let run = p[i..].iter().take(128).take_while(|x| **x == p[i]).count();
        if run > 1 {
            out.push(run as u8 - 1);
            out.extend(p[i]);
            i += run;
            continue;
        }
        let mut n = 1;
        while n < 128 && i + n < p.len() && (i + n + 1 >= p.len() || p[i + n] != p[i + n + 1]) {
            n += 1;
        }
        out.push(if n == 1 { 0 } else { (257 - n) as u8 });
        p[i..i + n].iter().for_each(|x| out.extend(*x));
        i += n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(mut d: &[u8], w: usize, h: usize, bpp: usize) -> Vec<u8> {
        let mut out = vec![];
        while out.len() < w * h * bpp {
            let rep = d[0] as usize + 1;
            d = &d[1..];
            let mut row = vec![];
            while row.len() < w * bpp {
                let c = d[0] as usize;
                let (lit, n) = if c < 128 { (1, c + 1) } else { (257 - c, 1) };
                (0..n).for_each(|_| row.extend(&d[1..1 + lit * bpp]));
                d = &d[1 + lit * bpp..];
            }
            assert_eq!(row.len(), w * bpp);
            (0..rep).for_each(|_| out.extend(&row));
        }
        assert!(d.is_empty());
        out
    }

    #[test]
    fn raster_bolak_balik_persis() {
        let m = Media { key: "jis_b5_182x257mm".into(), w: 182.0, h: 257.0 };
        // campuran putih, garis, dan derau; baris kosong > 256 untuk menguji batas pengulangan
        let mut seed = 7u32;
        let img = RgbImage::from_fn(301, 700, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if y < 600 { image::Rgb([255; 3]) } else if y < 650 { image::Rgb([(x / 40) as u8; 3]) } else { image::Rgb([(seed >> 24) as u8 & 3, 0, 9]) }
        });
        let mut out = vec![];
        page(&mut out, &img, &m, 600, false, 4);
        assert_eq!(&out[1732..1748], b"jis_b5_182x257mm");
        let mut two = out.clone();
        page(&mut two, &img, &m, 600, false, 4);
        set_total(&mut two, &[0, out.len()]);
        assert!([0, out.len()].iter().all(|s| two[s + 452..s + 464] == [0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1]));
        assert_eq!(unpack(&out[1796..], 301, 700, 3), *img.as_raw());
        let mut g = vec![];
        page(&mut g, &img, &m, 600, true, 4);
        assert_eq!(unpack(&g[1796..], 301, 700, 1).len(), 301 * 700);
        assert_eq!((px(182.0, 600), px(257.0, 600)), (4299, 6071));
    }
}
