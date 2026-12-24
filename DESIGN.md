# Desain CetakPas

Mencatat arah yang sudah dipakai aplikasi. Nilai pastinya ada di `src/style.rs`; kalau berbeda, kode yang benar.

## Tugas layar

Ada tiga layar: menu, cetak, dan pindai.

Menu menunjukkan printer yang dipakai (nama, keadaan, sisa tinta) lalu bertanya mau cetak atau pindai. Keduanya pekerjaan yang sama pentingnya, jadi dua ubinnya sama besar. Berkas yang ditarik ke jendela langsung membuka layar cetak. Ganti printer hanya ada di menu; dari layar lain, status printer yang tidak siap bisa ditekan untuk ke sana.

Layar cetak, satu keputusan: **apakah hasil di kertas ini sudah benar untuk dicetak?** Karena itu pratinjau kertas paling besar, setelan di kiri mengikuti urutan keputusan (berkas, kertas, tata letak, hasil), dan tombol Cetak menyebut jumlah halaman serta kertasnya.

Layar pindai memakai susunan yang sama: setelan di kiri, halaman di tengah, tombol di bawah. Tombol Pindai halaman selalu paling kanan karena ditekan berulang kali, jadi tempatnya tidak boleh pindah saat tombol Simpan muncul. Halaman yang belum disimpan tetap ada saat kembali ke menu, dan menutup jendela bertanya dulu.

Pengguna: mahasiswa yang mencetak bahan kuliah di printer rumahan dengan kertas selain A4. Rasanya seperti aplikasi pendamping printer: lapang, sudut lembut, tidak kaku, dengan wajah sendiri. Intensitas: ENERGY 2, RHYTHM 2, MOTION 1.

## Ciri khas

Kertas digambar seperti gambar teknik: garis ukuran dalam mm, dan arsiran pada tepi yang tidak terjangkau printer. Arsiran berarti "tinta tidak sampai di sini", tidak pernah dipakai sebagai hiasan. Logo memakai bentuk yang sama.

Tanda sudut di kiri atas kertas kosong dan di gambar menu berarti "rapatkan kertas ke sudut ini di kaca scanner". Di layar pindai tidak ada arsiran.

## Warna

- Latar abu-abu dingin sangat muda, kartu putih bergaris rambut: kelompok terbaca tanpa bayangan. Tema gelap memakai padanannya.
- Satu aksen biru (keluarga biru lama, sedikit lebih terang), untuk tombol utama, fokus, sisi kertas yang akan dicetak, dan tanda sudut scanner. Bukan biru merek mana pun.
- Jingga hanya untuk isi terpotong, tinta menipis, dan pindaian yang belum disimpan, merah untuk gangguan, hijau untuk siap atau selesai.
- Batang tinta warna dibagi sian, magenta, dan kuning karena ketiganya satu kartrid: persennya satu. Kuningnya tua di tema terang supaya tetap terlihat di jalurnya. Tinta hampir habis menjadi satu batang jingga.
- Tema terang, gelap, atau mengikuti Windows. Kertas selalu putih di semua tema.
- Kontras teks minimal 4,5:1, garis kontrol dan batang tinta 3:1, dijaga oleh tes `kontras_kedua_tema`.

## Huruf dan bentuk

- Segoe UI: huruf Windows sendiri, terbaca di ukuran kecil dan tidak perlu disertakan.
- Ukuran: isi 14 supaya nyaman dibaca, catatan 12,5, judul kelompok 15, judul layar 20 supaya jelas sedang di mana, nama printer 22 karena itu hal pertama yang dicek.
- Radius 8 untuk kontrol, 14 untuk kartu dan ubin, 12 untuk dialog, 0 untuk kertas: sudut membedakan kontrol, kelompok, dan benda nyata. Bentuk pil hanya di batang tinta yang tipis.
- Tinggi kontrol 36, tombol utama 44, tombol ikon 34: mudah dikenai.
- Tombol sekunder berisi lembut tanpa garis supaya tombol utama menonjol. Kotak isian dan pilihan tetap bergaris jelas. Pilihan berderet yang terpilih berwarna kartu, bergaris, dan tebal, jadi tidak hanya dibedakan warna.
- Setelan dikelompokkan dalam kartu terpisah, satu lapis saja, supaya urutan keputusan terlihat.
- Ubin menu besar karena itu satu-satunya pilihan di sana; tiap ubin satu kontrol.
- Gambar printer dibuat generik (serbaguna dengan kaca datar) supaya kartu printer mudah dikenali tanpa meniru produk mana pun.
- Bayangan hanya untuk benda yang benar-benar di atas: kertas, daftar pilihan, dialog.
- Ikon hanya panah, tambah, dan kurang.

## Gerak

Hanya warna tombol dan ubin yang memudar sekitar 0,12 detik saat disentuh, supaya terasa menanggapi. Tidak ada yang berpindah, jadi setelan kurangi gerakan Windows (yang tidak dibaca egui) tidak perlu dibedakan. Satu-satunya yang berputar adalah tanda sedang bekerja.

## Perilaku

- Status tidak boleh basi. "Siap" berarti printer baru saja menjawab.
- Isi terpotong diperiksa di semua halaman yang akan dicetak, bukan hanya yang terlihat.
- Pratinjau sama dengan cetakan, termasuk mode hitam-putih.
- Kontrol yang terkunci menyebutkan alasannya di dekatnya.
- Pesan gangguan menyebut apa yang terjadi dan langkah berikutnya.
- Bahasa Indonesia sehari-hari, tanpa emoji dan istilah teknis printer.
