//! Menanam ikon ke dalam exe supaya tampil di Explorer, Start, dan taskbar.
use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=aset");
    let obj = Path::new(&env::var("OUT_DIR").unwrap()).join("ikon.o");
    // shortcut: butuh windres dari MSYS2 di PATH, ganti ke crate winresource kalau pindah ke MSVC
    match Command::new("windres").args(["aset/ikon.rc", "-O", "coff", "-o"]).arg(&obj).status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", obj.display()),
        r => println!("cargo:warning=ikon tidak tertanam, windres gagal: {r:?}"),
    }
}
