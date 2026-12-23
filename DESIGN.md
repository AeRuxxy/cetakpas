# Desain CetakPas

Mencatat arah yang sudah dipakai aplikasi. Nilai pastinya ada di `src/style.rs`; kalau berbeda, kode yang benar.

## Tugas layar

Satu layar, satu keputusan: **apakah hasil di kertas ini sudah benar untuk dicetak?** Karena itu pratinjau kertas paling besar, setelan di kiri mengikuti urutan keputusan (berkas, kertas, tata letak, hasil), dan tombol Cetak menyebut jumlah halaman serta kertasnya.

Pengguna: mahasiswa yang mencetak bahan kuliah di printer rumahan dengan kertas selain A4. Intensitas: ENERGY 1, RHYTHM 1, MOTION 1.

## Ciri khas

Kertas digambar seperti gambar teknik: garis ukuran dalam mm, dan arsiran pada tepi yang tidak terjangkau printer. Arsiran berarti "tinta tidak sampai di sini", tidak pernah dipakai sebagai hiasan. Logo memakai bentuk yang sama.

## Warna

- Netral abu-abu, satu aksen biru. Aksen hanya untuk tombol Cetak, fokus, dan sisi kertas yang akan dicetak.
- Jingga hanya untuk isi terpotong dan tinta menipis, merah untuk gangguan, hijau untuk siap atau selesai.
- Tema terang, gelap, atau mengikuti Windows. Kertas selalu putih di semua tema; di tema gelap panggungnya abu-abu sedang supaya kertas tidak menyilaukan.
- Kontras teks minimal 4,5:1 dan garis kontrol 3:1, dijaga oleh tes `kontras_kedua_tema`.

## Huruf dan bentuk

- Segoe UI: huruf Windows sendiri, terbaca di ukuran kecil dan tidak perlu disertakan. Ukuran 12 sampai 16.
- Radius 4 untuk kontrol, 6 untuk daftar dan dialog, 0 untuk kertas.
- Bayangan hanya untuk benda yang benar-benar di atas: kertas, daftar pilihan, dialog.
- Ikon hanya panah, tambah, dan kurang.

## Perilaku

- Status tidak boleh basi. "Siap" berarti printer baru saja menjawab.
- Isi terpotong diperiksa di semua halaman yang akan dicetak, bukan hanya yang terlihat.
- Pratinjau sama dengan cetakan, termasuk mode hitam-putih.
- Kontrol yang terkunci menyebutkan alasannya di dekatnya.
- Pesan gangguan menyebut apa yang terjadi dan langkah berikutnya.
- Bahasa Indonesia sehari-hari, tanpa emoji dan istilah teknis printer.
