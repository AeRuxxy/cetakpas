# Desain FitPrint (dulu CetakPas)

Mencatat arah yang sudah dipakai aplikasi. Nilai pastinya ada di `src/style.rs`; kalau berbeda, kode yang benar.

## Tugas layar

Ada tiga layar: menu, cetak, dan pindai. Fotokopi memakai layar pindai lalu layar cetak, tanpa layar baru.

Menu menunjukkan printer yang dipakai (nama, keadaan, sisa tinta) lalu bertanya mau cetak atau pindai. Keduanya pekerjaan yang sama pentingnya, jadi dua ubinnya sama besar. Fotokopi satu baris yang lebih rendah di bawahnya, karena gabungan keduanya, bukan pekerjaan baru. Berkas yang ditarik ke jendela langsung membuka layar cetak. Ganti printer hanya ada di menu; dari layar lain, status printer yang tidak siap bisa ditekan untuk ke sana.

Layar cetak, satu keputusan: **apakah hasil di kertas ini sudah benar untuk dicetak?** Karena itu pratinjau kertas paling besar, setelan di kiri mengikuti urutan keputusan (berkas, kertas, tata letak, hasil), dan tombol Cetak menyebut jumlah halaman serta kertasnya.

Kalau satu sisi berisi beberapa halaman, pratinjau menampilkan satu sisi kertas dalam arah baca, dan panahnya berpindah antar sisi. Yang dikirim ke printer diputar sendiri.

Fotokopi tidak pernah langsung mencetak: pindaiannya diperiksa dulu, lalu pratinjaunya, baru tombol Cetak.

Layar pindai memakai susunan yang sama: setelan di kiri, halaman di tengah, tombol di bawah. Tombol Pindai halaman selalu paling kanan karena ditekan berulang kali, jadi tempatnya tidak boleh pindah saat tombol Simpan muncul. Halaman yang belum disimpan tetap ada saat kembali ke menu, dan menutup jendela bertanya dulu.

Pengguna: mahasiswa yang mencetak bahan kuliah di printer rumahan dengan kertas selain A4. Rasanya seperti meja gambar yang rapi: tenang, teliti, dan mudah dibaca, dengan wajah sendiri. Intensitas: ENERGY 2, RHYTHM 2, MOTION 1.

## Ciri khas

Kertas digambar seperti gambar teknik: garis ukuran dalam mm dengan garis miring di ujungnya, dan arsiran pada tepi yang tidak terjangkau printer. Arsiran berarti "tinta tidak sampai di sini", tidak pernah dipakai sebagai hiasan. Logo di menu sama dengan ikon aplikasi: lembar di antara empat sudut.

Tanda sudut di kiri atas kertas kosong dan di gambar menu berarti "rapatkan kertas ke sudut ini di kaca scanner". Di layar pindai tidak ada arsiran. Garis lipat buklet memakai garis panjang-pendek seperti gambar teknik, warna aksen.

## Warna

- Latar abu-abu dingin sangat muda, kartu putih bergaris rambut: kelompok terbaca tanpa bayangan. Di tema gelap, makin tinggi letaknya makin terang: panggung, latar, kartu, lalu kontrol.
- Satu aksen biru (keluarga biru lama, sedikit lebih terang), untuk tombol utama, fokus, sisi kertas yang akan dicetak, dan tanda sudut scanner. Bukan biru merek mana pun.
- Jingga hanya untuk isi terpotong, tinta menipis, dan pindaian yang belum disimpan, merah untuk gangguan, hijau untuk siap atau selesai.
- Batang tinta warna dibagi sian, magenta, dan kuning karena ketiganya satu kartrid: persennya satu. Kuningnya tua di tema terang supaya tetap terlihat di jalurnya. Tinta hampir habis menjadi satu batang jingga.
- Tema gelap adalah bawaan untuk pemakai baru; terang dan mengikuti Windows bisa dipilih, dan pilihan yang tersimpan tidak diubah. Kertas selalu putih di semua tema.
- Kontras teks minimal 4,5:1, garis kontrol dan batang tinta 3:1, dijaga oleh tes `kontras_kedua_tema`.

## Huruf dan bentuk

- Segoe UI: huruf Windows sendiri, terbaca di ukuran kecil dan tidak perlu disertakan.
- Consolas untuk angka ukuran (mm) dan persen tinta di menu: lebarnya tetap dan terasa seperti gambar teknik.
- Ukuran: isi 14 supaya nyaman dibaca, catatan 12,5, judul kelompok 15, judul layar 20 supaya jelas sedang di mana, nama printer dan judul ubin 18 karena itu yang pertama dicari di menu.
- Radius 6 untuk kontrol, 10 untuk kartu, ubin, dan dialog, 0 untuk kertas: sudut membedakan kontrol, kelompok, dan benda nyata. Bentuk pil hanya di batang tinta yang tipis.
- Tinggi kontrol 36, tombol utama 44, tombol ikon 34: mudah dikenai.
- Tombol sekunder berisi lembut tanpa garis supaya tombol utama menonjol. Kotak isian dan pilihan tetap bergaris jelas. Pilihan berderet duduk di jalur cekung; yang terpilih terangkat, bergaris, dan tebal, jadi tidak hanya dibedakan warna.
- Setelan dikelompokkan dalam kartu terpisah, satu lapis saja, supaya urutan keputusan terlihat.
- Ubin menu besar karena itu satu-satunya pilihan di sana; tiap ubin satu kontrol.
- Kartu printer satu baris saja, supaya dua ubin di bawahnya yang menonjol. Gambar printernya garis tipis dan generik, tidak meniru produk mana pun.
- Panggung menempel ke tepi jendela dan dipisah garis rambut dari panel, tanpa sudut membulat.
- Bayangan hanya untuk benda yang benar-benar di atas: kertas, daftar pilihan, dialog.
- Ikon hanya panah, tambah, kurang, dan silang untuk mengeluarkan dari daftar.

## Gerak

Hanya warna tombol dan ubin yang memudar sekitar 0,12 detik saat disentuh, supaya terasa menanggapi. Tidak ada yang berpindah, jadi setelan kurangi gerakan Windows (yang tidak dibaca egui) tidak perlu dibedakan. Satu-satunya yang berputar adalah tanda sedang bekerja.

## Perilaku

- Status tidak boleh basi. "Siap" berarti printer baru saja menjawab.
- Isi terpotong diperiksa di semua halaman yang akan dicetak, bukan hanya yang terlihat.
- Pratinjau sama dengan cetakan, termasuk mode hitam-putih.
- Rapikan mengubah hasil pindai, jadi aslinya selalu disimpan dan bisa dikembalikan per halaman.
- Tray kosong diperingatkan sebelum mencetak, bukan ditolak: laporan printer bisa terlambat, jadi selalu ada "Tetap cetak".
- Kontrol yang terkunci menyebutkan alasannya di dekatnya.
- Pesan gangguan menyebut apa yang terjadi dan langkah berikutnya.
- Dua bahasa: Inggris bawaannya, Indonesia bisa dipilih di menu. Keduanya bahasa sehari-hari, tanpa emoji dan istilah teknis printer. Kedua teks ditulis berdampingan lewat `tr` dan `tf!` di `src/lang.rs`.
