# Desain CetakPas

Mencatat arah yang sudah dipakai aplikasi. Nilai pastinya ada di `src/style.rs`; kalau berbeda, kode yang benar.

## Tugas layar

Ada tiga layar: menu, cetak, dan pindai.

Menu hanya bertanya mau cetak atau pindai. Keduanya pekerjaan yang sama pentingnya, jadi dua kartunya sama besar. Berkas yang ditarik ke jendela langsung membuka layar cetak.

Layar cetak, satu keputusan: **apakah hasil di kertas ini sudah benar untuk dicetak?** Karena itu pratinjau kertas paling besar, setelan di kiri mengikuti urutan keputusan (berkas, kertas, tata letak, hasil), dan tombol Cetak menyebut jumlah halaman serta kertasnya.

Layar pindai memakai susunan yang sama: setelan di kiri, halaman di tengah, tombol di bawah. Tombol Pindai halaman selalu paling kanan karena ditekan berulang kali, jadi tempatnya tidak boleh pindah saat tombol Simpan muncul. Halaman yang belum disimpan tetap ada saat kembali ke menu, dan menutup jendela bertanya dulu.

Pengguna: mahasiswa yang mencetak bahan kuliah di printer rumahan dengan kertas selain A4. Intensitas: ENERGY 1, RHYTHM 1, MOTION 1.

## Ciri khas

Kertas digambar seperti gambar teknik: garis ukuran dalam mm, dan arsiran pada tepi yang tidak terjangkau printer. Arsiran berarti "tinta tidak sampai di sini", tidak pernah dipakai sebagai hiasan. Logo memakai bentuk yang sama.

Tanda sudut di kiri atas kertas kosong dan di gambar menu berarti "rapatkan kertas ke sudut ini di kaca scanner". Di layar pindai tidak ada arsiran.

## Warna

- Netral abu-abu, satu aksen biru. Aksen hanya untuk tombol Cetak dan Pindai, fokus, dan sisi kertas yang akan dicetak.
- Jingga hanya untuk isi terpotong, tinta menipis, dan pindaian yang belum disimpan, merah untuk gangguan, hijau untuk siap atau selesai.
- Tema terang, gelap, atau mengikuti Windows. Kertas selalu putih di semua tema; di tema gelap panggungnya abu-abu sedang supaya kertas tidak menyilaukan.
- Kontras teks minimal 4,5:1 dan garis kontrol 3:1, dijaga oleh tes `kontras_kedua_tema`.

## Huruf dan bentuk

- Segoe UI: huruf Windows sendiri, terbaca di ukuran kecil dan tidak perlu disertakan. Ukuran 12 sampai 16, dan 18 untuk pertanyaan di menu.
- Radius 4 untuk kontrol, 6 untuk daftar dan dialog, 0 untuk kertas.
- Bayangan hanya untuk benda yang benar-benar di atas: kertas, daftar pilihan, dialog. Kartu menu tanpa bayangan.
- Ikon hanya panah, tambah, dan kurang.

## Perilaku

- Status tidak boleh basi. "Siap" berarti printer baru saja menjawab.
- Isi terpotong diperiksa di semua halaman yang akan dicetak, bukan hanya yang terlihat.
- Pratinjau sama dengan cetakan, termasuk mode hitam-putih.
- Kontrol yang terkunci menyebutkan alasannya di dekatnya.
- Pesan gangguan menyebut apa yang terjadi dan langkah berikutnya.
- Bahasa Indonesia sehari-hari, tanpa emoji dan istilah teknis printer.
