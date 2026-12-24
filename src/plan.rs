//! Susunan halaman ke lembar kertas untuk cetak biasa, banyak per sisi, dan buklet.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    One,
    Two,
    Four,
    Booklet,
}

impl Layout {
    pub fn per_side(self) -> usize {
        match self {
            Self::One => 1,
            Self::Two | Self::Booklet => 2,
            Self::Four => 4,
        }
    }
}

/// Indeks halaman (mulai 0) dalam urutan baca pada satu sisi; `None` = kosong.
/// Panjangnya selalu tepat `layout.per_side()`.
pub type Side = Vec<Option<usize>>;

#[derive(Clone, PartialEq, Debug)]
pub struct Sheet {
    pub front: Side,
    pub back: Option<Side>,
}

pub fn plan(pages: &[usize], group: &[usize], layout: Layout, copies: usize, duplex: bool) -> Vec<Sheet> {
    if pages.is_empty() || copies == 0 {
        return vec![];
    }
    let mut one = vec![];
    if layout == Layout::Booklet {
        // Buklet menggabungkan semua berkas dan selalu bolak-balik agar lipatan menyambung.
        let n = pages.len().next_multiple_of(4);
        let slot = |i: usize| pages.get(i).copied();
        for s in 0..n / 4 {
            one.push(Sheet {
                front: vec![slot(n - 1 - 2 * s), slot(2 * s)],
                // buklet satu halaman tidak perlu dibalik
                back: Some(vec![slot(2 * s + 1), slot(n - 2 - 2 * s)]).filter(|b| b.iter().any(Option::is_some)),
            });
        }
    } else {
        let per = layout.per_side();
        // Tiap kelompok berkas mulai di lembar baru agar dua dokumen tidak menyatu di satu kertas.
        for run in pages.chunk_by(|&a, &b| group[a] == group[b]) {
            let mut sides = run.chunks(per).map(|c| {
                let mut s: Side = c.iter().map(|&p| Some(p)).collect();
                s.resize(per, None);
                s
            });
            while let Some(front) = sides.next() {
                let back = if duplex { sides.next() } else { None };
                one.push(Sheet { front, back });
            }
        }
    }
    (0..copies).flat_map(|_| one.iter().cloned()).collect()
}

pub fn numbers(side: &Side) -> String {
    side.iter().flatten().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(front: &[Option<usize>], back: Option<&[Option<usize>]>) -> Sheet {
        Sheet { front: front.to_vec(), back: back.map(|b| b.to_vec()) }
    }

    #[test]
    fn satu_halaman_ganjil() {
        assert_eq!(
            plan(&[0, 1, 2], &[0, 0, 0], Layout::One, 1, false),
            [sheet(&[Some(0)], None), sheet(&[Some(1)], None), sheet(&[Some(2)], None)]
        );
        assert_eq!(
            plan(&[0, 1, 2], &[0, 0, 0], Layout::One, 1, true),
            [sheet(&[Some(0)], Some(&[Some(1)])), sheet(&[Some(2)], None)]
        );
    }

    #[test]
    fn dua_rangkap_berurutan() {
        assert_eq!(
            plan(&[0, 1, 2], &[0, 0, 0], Layout::One, 2, true),
            [
                sheet(&[Some(0)], Some(&[Some(1)])),
                sheet(&[Some(2)], None),
                sheet(&[Some(0)], Some(&[Some(1)])),
                sheet(&[Some(2)], None),
            ]
        );
    }

    #[test]
    fn dua_per_sisi_bolak_balik() {
        assert_eq!(
            plan(&[0, 1, 2, 3, 4], &[0; 5], Layout::Two, 1, true),
            [
                sheet(&[Some(0), Some(1)], Some(&[Some(2), Some(3)])),
                sheet(&[Some(4), None], None),
            ]
        );
    }

    #[test]
    fn empat_per_sisi() {
        assert_eq!(
            plan(&[0, 1, 2, 3, 4], &[0; 5], Layout::Four, 1, false),
            [
                sheet(&[Some(0), Some(1), Some(2), Some(3)], None),
                sheet(&[Some(4), None, None, None], None),
            ]
        );
        assert_eq!(
            plan(&[0, 1, 2, 3, 4], &[0; 5], Layout::Four, 1, true),
            [sheet(&[Some(0), Some(1), Some(2), Some(3)], Some(&[Some(4), None, None, None]))]
        );
    }

    #[test]
    fn ganti_berkas_mulai_lembar_baru() {
        let pages = [0, 1, 2];
        let group = [0, 1, 1];
        assert_eq!(
            plan(&pages, &group, Layout::One, 1, true),
            [sheet(&[Some(0)], None), sheet(&[Some(1)], Some(&[Some(2)]))]
        );
        assert_eq!(
            plan(&pages, &group, Layout::Two, 1, true),
            [sheet(&[Some(0), None], None), sheet(&[Some(1), Some(2)], None)]
        );
        assert_eq!(
            plan(&pages, &group, Layout::Four, 1, true),
            [
                sheet(&[Some(0), None, None, None], None),
                sheet(&[Some(1), Some(2), None, None], None),
            ]
        );
        assert_eq!(
            plan(&pages, &group, Layout::Booklet, 1, false),
            [sheet(&[None, Some(0)], Some(&[Some(1), Some(2)]))]
        );
    }

    #[test]
    fn buklet_contoh() {
        assert_eq!(
            plan(&[0, 1, 2, 3], &[0; 4], Layout::Booklet, 1, false),
            [sheet(&[Some(3), Some(0)], Some(&[Some(1), Some(2)]))]
        );
        assert_eq!(
            plan(&[0, 1, 2, 3, 4], &[0; 5], Layout::Booklet, 1, false),
            [
                sheet(&[None, Some(0)], Some(&[Some(1), None])),
                sheet(&[None, Some(2)], Some(&[Some(3), Some(4)])),
            ]
        );
        assert_eq!(
            plan(&[0, 1, 2, 3, 4, 5, 6, 7], &[0; 8], Layout::Booklet, 1, false),
            [
                sheet(&[Some(7), Some(0)], Some(&[Some(1), Some(6)])),
                sheet(&[Some(5), Some(2)], Some(&[Some(3), Some(4)])),
            ]
        );
        assert_eq!(
            plan(&[0], &[0], Layout::Booklet, 1, false),
            [sheet(&[None, Some(0)], None)]
        );
    }

    #[test]
    fn buklet_semua_halaman_tepat_sekali() {
        for n in 1..=40usize {
            let pages: Vec<usize> = (0..n).collect();
            let group = vec![0; n];
            let sh = plan(&pages, &group, Layout::Booklet, 1, false);
            assert_eq!(sh.len(), n.div_ceil(4));
            let mut seen = vec![];
            for (i, s) in sh.iter().enumerate() {
                assert_eq!(s.front.len(), 2);
                assert!(s.front.iter().any(Option::is_some), "depan lembar {i} kosong pada n={n}");
                assert_eq!(s.back.is_none(), n == 1);
                seen.extend(s.front.iter().flatten().copied());
                if let Some(back) = &s.back {
                    assert!(back.len() == 2 && back.iter().any(Option::is_some), "belakang lembar {i} kosong pada n={n}");
                    seen.extend(back.iter().flatten().copied());
                }
            }
            seen.sort();
            assert_eq!(seen, pages, "n={n}");
        }
    }

    #[test]
    fn masukan_kosong() {
        for layout in [Layout::One, Layout::Two, Layout::Four, Layout::Booklet] {
            for duplex in [false, true] {
                assert!(plan(&[], &[], layout, 1, duplex).is_empty());
            }
        }
        assert!(plan(&[0, 1], &[0, 0], Layout::One, 0, false).is_empty());
    }

    #[test]
    fn nomor_halaman() {
        assert_eq!([Layout::One, Layout::Two, Layout::Four, Layout::Booklet].map(Layout::per_side), [1, 2, 4, 2]);
        assert_eq!(numbers(&vec![Some(7), Some(0)]), "8, 1");
        assert_eq!(numbers(&vec![None, Some(0)]), "1");
        assert_eq!(numbers(&vec![None, None]), "");
        assert_eq!(numbers(&vec![Some(0), Some(1), Some(2), Some(3)]), "1, 2, 3, 4");
    }
}
