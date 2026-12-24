//! Kertas pilihan pengguna: nama, ukuran, jenis, dan kualitas. Disimpan satu baris per kertas di config.txt.
use crate::ipp::Media;

pub const MAX: usize = 4;
/// Nama lebih panjang tidak muat di tombolnya.
pub const NAME: usize = 12;

#[derive(Clone, PartialEq, Debug)]
pub struct Preset {
    pub name: String,
    pub media: Media,
    pub kind: String,
    pub quality: i32,
}

pub fn defaults() -> Vec<Preset> {
    [("A4 70 gsm", "iso_a4_210x297mm", "stationery-lightweight", 4), ("B5 75 gsm", "jis_b5_182x257mm", "stationery", 4), ("A4 glossy", "iso_a4_210x297mm", "photographic-glossy", 5)]
        .into_iter()
        .map(|(name, key, kind, quality)| Preset { name: name.into(), media: Media::known(key).unwrap(), kind: kind.into(), quality })
        .collect()
}

impl Preset {
    pub fn custom(&self) -> bool {
        self.media.key.starts_with("custom_")
    }

    fn line(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        format!("preset\t{}\t{}\t{}\t{}\t{}\t{}\n", clean(&self.name), self.media.key, self.media.w, self.media.h, clean(&self.kind), self.quality)
    }

    fn parse(line: &str) -> Option<Preset> {
        let v: Vec<&str> = line.split('\t').collect();
        let ["preset", name, key, w, h, kind, quality] = v[..] else { return None };
        let mm = |s: &str| s.parse::<f32>().ok().filter(|v| (10.0..=2000.0).contains(v));
        let media = if key.starts_with("custom_") { Media::custom(mm(w)?, mm(h)?) } else { Media::known(key)? };
        let quality = quality.parse().ok().filter(|q| (3..=5).contains(q))?;
        Some(Preset { name: name.chars().take(NAME).collect(), media, kind: kind.into(), quality })
    }
}

/// Belum pernah disimpan = kertas bawaan; baris "preset" saja = semua sudah dihapus pengguna.
pub fn load(config: &str) -> Vec<Preset> {
    let mut lines = config.lines().filter(|l| l.split('\t').next() == Some("preset")).peekable();
    if lines.peek().is_none() {
        return defaults();
    }
    lines.filter_map(Preset::parse).take(MAX).collect()
}

pub fn save(all: &[Preset]) -> String {
    if all.is_empty() { "preset\n".into() } else { all.iter().map(Preset::line).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simpan_lalu_baca() {
        let mut all = defaults();
        all.push(Preset { name: "Kartu\tnama".into(), media: Media::custom(90.0, 55.5), kind: "stationery".into(), quality: 5 });
        let back = load(&format!("192.168.1.2\nHP\niso_a4_210x297mm\nGelap\nen\n{}", save(&all)));
        assert_eq!(back[..3], all[..3]);
        assert_eq!((back[3].name.as_str(), &back[3].media, back[3].custom()), ("Kartu nama", &all[3].media, true));
        assert_eq!(load("192.168.1.2\nHP\n"), defaults());
        assert!(load(&save(&[])).is_empty());
        // baris rusak dilewati, bukan membuat aplikasi gagal dibuka
        assert!(load("preset\tX\tcustom_a\tNaN\t5\tstationery\t4\npreset\tY\n").is_empty());
    }
}
