# CetakPas

Aplikasi Windows untuk mencetak PDF dan gambar di semua ukuran kertas yang didukung printer Anda, termasuk B5 JIS dan ukuran khusus, serta memindai kertas menjadi PDF. Dibuat karena aplikasi bawaan printer sering hanya menawarkan A4 dan Letter.

![Menu CetakPas dalam tema gelap: keadaan printer, sisa tinta, dan pilihan cetak atau pindai](aset/tampilan.png)

![Layar cetak: pratinjau kertas B5 dengan garis ukuran dan arsiran di tepi yang tidak tercetak](aset/cetak.png)

## Fitur

- **Ukuran kertas dari printernya langsung.** Daftarnya dibaca dari printer lewat Wi-Fi, ditambah ukuran khusus dalam mm.
- **Pratinjau sesuai cetakan.** Area yang tidak terjangkau printer diarsir, dan semua halaman yang akan dicetak diperiksa apakah isinya terpotong.
- **Tiga skala:** ukuran asli 100%, Paskan, dan Penuhi.
- **Pilihan halaman:** rentang seperti `1-3,5`, ganjil saja, atau genap saja.
- **Bolak-balik manual** yang dipandu lembar demi lembar.
- **Setelan cepat** untuk A4 70 gsm, B5 75 gsm, dan A4 glossy.
- **Pindai ke PDF** dari kaca scanner: beberapa halaman menjadi satu berkas, bisa diputar, dipindai ulang, atau dihapus sebelum disimpan.
- **Potong otomatis:** tepi kertas di kaca dicari sendiri dan sisanya dipotong. Tiap halaman bisa dikembalikan utuh.
- Kualitas cetak, mode hitam-putih, jumlah salinan, sisa tinta, serta tema gelap (bawaan), terang, atau mengikuti Windows.

## Yang dibutuhkan

- Windows 10 atau 11.
- Printer jaringan yang mendukung IPP dan PWG Raster, di Wi-Fi yang sama. Printer bersertifikat Mopria umumnya mendukungnya.

Sejauh ini baru dicoba dengan HP DeskJet seri 2900. Printer lain mungkin bisa, tetapi belum diuji. Printer yang hanya tersambung lewat USB tidak didukung.

Untuk memindai, printernya harus punya scanner yang mendukung eSCL dan tersambung lewat Wi-Fi.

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

1. Buka CetakPas, lalu pilih **Cetak berkas**. Printer di Wi-Fi dicari otomatis. Kalau tidak ketemu, pilih **Ganti printer** lalu isi alamat IP-nya.
2. Tarik berkas PDF, PNG, atau JPG ke jendela.
3. Pilih kertas yang ada di tray, lalu periksa pratinjaunya.
4. Tekan **Cetak**.

Kalau ada isi yang terpotong, pilih **Paskan** agar halaman diperkecil sampai masuk area cetak.

## Memindai

1. Di menu, pilih **Pindai ke PDF**.
2. Taruh kertas menghadap ke kaca, rapatkan ke sudut yang bertanda di scanner.
3. Biarkan **Kertas di kaca** di **Otomatis**, atau pilih A4, B5, atau A5. Pilih warna dan ketajaman (150 sampai 1200 dpi), lalu tekan **Pindai halaman 1**. Ulangi untuk halaman berikutnya.
4. Kalau potongannya kurang pas, pilih **Utuh** di bagian **Tepi**. Potongan hanya menyembunyikan bagian luar kertas; gambar lengkapnya masih ada di dalam PDF.
5. Tekan **Simpan halaman ke PDF**, lalu pilih nama dan foldernya.

Makin tajam makin lama. Di HP DeskJet seri 2900, satu halaman berwarna butuh sekitar 15 detik di 300 dpi, 1 menit di 600 dpi, dan 5 menit di 1200 dpi.

## Tes

```powershell
cargo test
```

Tiga tes butuh printer sungguhan dan dilewati secara bawaan. Tidak ada yang memakai kertas, tetapi `pindai_asli` memindai isi kaca scanner dan menyimpannya di folder sementara:

```powershell
$env:CETAKPAS_HOST = "192.168.1.25"; cargo test -- --ignored
```

## Susunan kode

| Berkas | Isi |
|---|---|
| `src/app.rs` | Jendela, menu, setelan cetak, dan pratinjau |
| `src/scan_view.rs` | Layar pindai |
| `src/scan.rs` | Pindai lewat eSCL dan penyusunan PDF |
| `src/style.rs` | Warna, huruf, dan kontrol |
| `src/worker.rs` | Kerja latar: cari printer, pratinjau, cetak, dan pindai |
| `src/ipp.rs` | Komunikasi dengan printer (IPP) |
| `src/raster.rs` | Penyusunan data cetak (PWG Raster) |
| `src/doc.rs` | Membuka berkas dan menata halaman di kertas |

Arah desain tampilan dicatat di [DESIGN.md](DESIGN.md).

## Privasi

Berkas hanya dikirim ke printer di jaringan Anda. CetakPas menyimpan alamat printer, nama printer, ukuran kertas, dan tema di `%APPDATA%\CetakPas\config.txt`.

## Lisensi

[MIT](LICENSE). Proyek ini tidak berafiliasi dengan HP atau produsen printer lain.
