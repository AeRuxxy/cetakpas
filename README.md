# FitPrint

A Windows app that prints PDFs and images on every paper size your printer supports, including B5 JIS and custom sizes, and scans paper to PDF. I made it because the apps that come with printers often only offer A4 and Letter.

FitPrint was called CetakPas up to version 0.3.0. Your saved settings carry over.

![FitPrint menu in the dark theme, showing printer status, ink levels, and the choice to print or scan](aset/tampilan.png)

![Print screen: a B5 page preview with dimension lines and hatching over the edges that won't print](aset/cetak.png)

## Features

- **Paper sizes straight from the printer.** The list is read from your printer over Wi-Fi, and you can add custom sizes in mm.
- **A preview that matches the print.** Areas the printer can't reach are hatched, and every page you are about to print is checked for cut-off content.
- **Three scales:** actual size 100%, Fit, and Fill.
- **Page selection:** ranges like `1-3,5`, odd pages only, or even pages only.
- **Two-sided printing by hand,** guided sheet by sheet.
- **Quick settings** for A4 70 gsm, B5 75 gsm, and A4 glossy.
- **Scan to PDF** from the scanner glass: combine several pages into one file, and rotate, rescan or delete pages before saving.
- **Auto crop:** finds the paper edges on the glass and crops the rest. You can restore the full scan for any page.
- Print quality, black and white mode, number of copies, and ink levels.
- **English or Indonesian,** with a dark (default) or light theme, or one that matches Windows.

## Requirements

- 64-bit Windows 10 or 11.
- A network printer that supports IPP and PWG Raster, on the same Wi-Fi. Mopria-certified printers usually do.

So far it has only been tested with the HP DeskJet 2900 series. Other printers may work but are untested. Printers connected only by USB are not supported.

To scan, the printer needs a scanner that supports eSCL and is connected over Wi-Fi.

## Download

Get `FitPrint.exe` from the [Releases](https://github.com/AeRuxxy/fitprint/releases/latest) page and run it. There is nothing to install.

The file isn't digitally signed yet, so Windows SmartScreen may show a warning the first time you open it. If you'd rather not trust it, build it from source as described below.

## Build from source

You need [Rust](https://rustup.rs) 1.95 or newer. The project is built and tested with the `x86_64-pc-windows-gnu` toolchain and GCC from [MSYS2](https://www.msys2.org).

```powershell
git clone https://github.com/AeRuxxy/fitprint.git
cd fitprint
cargo build --release
```

The result is `target\release\fitprint.exe`. The app icon is embedded with `windres` from MSYS2. Without `windres` the app still builds, but the exe has no icon.

## Printing

1. Open FitPrint and choose **Print a file**. It looks for printers on your Wi-Fi automatically. If yours isn't found, choose **Change printer** and enter its IP address.
2. Drag a PDF, PNG or JPG into the window.
3. Choose the paper that is in the tray, then check the preview.
4. Press **Print**.

If something would be cut off, choose **Fit** to shrink the page into the printable area.

## Scanning

1. In the menu, choose **Scan to PDF**.
2. Place the paper face down on the glass, lined up with the marked corner of the scanner.
3. Leave **Paper on the glass** on **Auto**, or choose A4, B5 or A5. Choose the color and resolution (150 to 1200 dpi), then press **Scan page 1**. Repeat for more pages.
4. If the crop isn't right, choose **Full** under **Edges**. Cropping only hides the area outside the paper; the full image stays inside the PDF.
5. Press **Save to PDF** (the button also shows the number of pages), then choose a name and folder.

Higher resolutions take longer. On an HP DeskJet 2900 series, one color page takes about 15 seconds at 300 dpi, 1 minute at 600 dpi, and 5 minutes at 1200 dpi.

## Tests

```powershell
cargo test
```

Tests that need a real printer or extra files are skipped by default. None of the printer tests use paper, but `pindai_asli` scans whatever is on the glass and saves it to the temporary folder:

```powershell
$env:FITPRINT_HOST = "192.168.1.25"; cargo test asli -- --ignored
```

## Code layout

Code comments and [DESIGN.md](DESIGN.md), which records the design direction, are in Indonesian.

| File | Contents |
|---|---|
| `src/app.rs` | Window, menu, print settings, and preview |
| `src/scan_view.rs` | Scan screen |
| `src/scan.rs` | Scanning over eSCL and building the PDF |
| `src/lang.rs` | English and Indonesian text |
| `src/style.rs` | Colors, fonts, and controls |
| `src/worker.rs` | Background work: finding printers, previews, printing, and scanning |
| `src/ipp.rs` | Talking to the printer (IPP) |
| `src/raster.rs` | Building the print data (PWG Raster) |
| `src/doc.rs` | Opening files and placing pages on paper |

## Privacy

Files are only sent to the printer on your network. FitPrint stores the printer's address and name, the paper size, the theme, and the language in `%APPDATA%\FitPrint\config.txt`.

## License

[MIT](LICENSE). This project is not affiliated with HP or any other printer maker.
