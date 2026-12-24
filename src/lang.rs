//! Bahasa tampilan. Inggris bawaannya; kedua teks ditulis berdampingan di tempat pemakaiannya.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static INDONESIAN: AtomicBool = AtomicBool::new(false);

pub fn indonesian() -> bool {
    INDONESIAN.load(Relaxed)
}
pub fn set_indonesian(on: bool) {
    INDONESIAN.store(on, Relaxed);
}

pub fn tr(en: &'static str, id: &'static str) -> &'static str {
    if indonesian() { id } else { en }
}

/// `format!` dua bahasa: tf!("en {}", "id {}"; isi)
macro_rules! tf {
    ($en:literal, $id:literal $(; $($arg:tt)*)?) => {
        if $crate::lang::indonesian() { format!($id $(, $($arg)*)?) } else { format!($en $(, $($arg)*)?) }
    };
}
pub(crate) use tf;

/// "1 page", "3 pages", "3 halaman"
pub fn count(n: usize, one: &str, many: &str, id: &str) -> String {
    format!("{n} {}", if indonesian() { id } else if n == 1 { one } else { many })
}
pub fn pages(n: usize) -> String {
    count(n, "page", "pages", "halaman")
}

#[cfg(test)]
mod tests {
    use super::*;

    // bahasa tidak diganti di sini: tes lain berjalan bersamaan dan memakai bawaannya
    #[test]
    fn bawaannya_inggris() {
        assert_eq!(tr("Print", "Cetak"), "Print");
        assert_eq!((pages(1), pages(3)), ("1 page".into(), "3 pages".into()));
        assert_eq!(tf!("{} of {}", "{} dari {}"; 1, 2), "1 of 2");
    }
}
