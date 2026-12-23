# CetakPas

Aplikasi Windows untuk mencetak PDF dan gambar di semua ukuran kertas yang didukung printer Anda, termasuk B5 JIS dan ukuran khusus. Dibuat karena aplikasi bawaan printer sering hanya menawarkan A4 dan Letter.

![Jendela CetakPas dengan pratinjau halaman di kertas B5](aset/tampilan.png)

## Fitur

- **Ukuran kertas dari printernya langsung.** Daftarnya dibaca dari printer lewat Wi-Fi, ditambah ukuran khusus dalam mm.
- **Pratinjau sesuai cetakan.** Area yang tidak terjangkau printer diarsir, dan semua halaman yang akan dicetak diperiksa apakah isinya terpotong.
- **Tiga skala:** ukuran asli 100%, Paskan, dan Penuhi.
- **Pilihan halaman:** rentang seperti `1-3,5`, ganjil saja, atau genap saja.
- **Bolak-balik manual** yang dipandu lembar demi lembar.
- **Setelan cepat** untuk A4 70 gsm, B5 75 gsm, dan A4 glossy.
- Kualitas cetak, mode hitam-putih, jumlah salinan, sisa tinta, serta tema terang dan gelap.

## Yang dibutuhkan

- Windows 10 atau 11.
- Printer jaringan yang mendukung IPP dan PWG Raster, di Wi-Fi yang sama. Printer bersertifikat Mopria umumnya mendukungnya.

Sejauh ini baru dicoba dengan HP DeskJet seri 2900. Printer lain mungkin bisa, tetapi belum diuji. Printer yang hanya tersambung lewat USB tidak didukung.

## Unduh

Ambil `CetakPas.exe` dari halaman [Releases](https://github.com/AeRuxxy/cetakpas/releases/latest), lalu jalankan. Tidak perlu dipasang.

File ini belum ditandatangani secara digital, jadi Windows SmartScreen mungkin menampilkan peringatan saat pertama dibuka. Kalau ragu, bangun sendiri dari kode dengan cara di bawah.

## Membangun dari kode

Butuh [Rust](https://rustup.rs) 1.95 atau lebih baru. Proyek ini dibangun dan diuji dengan toolchain `x86_64-pc-windows-gnu` dan GCC dari [MSYS2](https://www.msys2.org).

```powershell
git clone https://github.com/AeRuxxy/cetakpas.git
cd cetakpas
cargo build --release
```

Hasilnya ada di `target\release\cetakpas.exe`. Ikon aplikasi ditanam memakai `windres` dari MSYS2. Tanpa `windres`, aplikasi tetap jadi, tetapi file exe-nya tidak berikon.

## Memakai

1. Buka CetakPas. Printer di Wi-Fi dicari otomatis. Kalau tidak ketemu, pilih **Ganti printer** lalu isi alamat IP-nya.
2. Tarik berkas PDF, PNG, atau JPG ke jendela.
3. Pilih kertas yang ada di tray, lalu periksa pratinjaunya.
4. Tekan **Cetak**.

Kalau ada isi yang terpotong, pilih **Paskan** agar halaman diperkecil sampai masuk area cetak.

## Tes

```powershell
cargo test
```

Dua tes butuh printer sungguhan dan dilewati secara bawaan. Keduanya hanya bertanya ke printer, tanpa memakai kertas:

```powershell
$env:CETAKPAS_HOST = "192.168.1.25"; cargo test -- --ignored
```

## Susunan kode

| Berkas | Isi |
|---|---|
| `src/app.rs` | Jendela, setelan, dan pratinjau |
| `src/style.rs` | Warna, huruf, dan kontrol |
| `src/worker.rs` | Kerja latar: cari printer, pratinjau, dan cetak |
| `src/ipp.rs` | Komunikasi dengan printer (IPP) |
| `src/raster.rs` | Penyusunan data cetak (PWG Raster) |
| `src/doc.rs` | Membuka berkas dan menata halaman di kertas |

Arah desain tampilan dicatat di [DESIGN.md](DESIGN.md).

## Privasi

Berkas hanya dikirim ke printer di jaringan Anda. CetakPas menyimpan alamat printer, nama printer, ukuran kertas, dan tema di `%APPDATA%\CetakPas\config.txt`.

## Lisensi

[MIT](LICENSE). Proyek ini tidak berafiliasi dengan HP atau produsen printer lain.
