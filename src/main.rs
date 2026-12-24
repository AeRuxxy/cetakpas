#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod clean;
mod doc;
mod ipp;
mod lang;
mod ocr;
mod plan;
mod preset;
mod raster;
mod scan;
mod scan_view;
mod style;
mod worker;

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../aset/ikon.png")).expect("ikon.png rusak");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_icon(icon).with_inner_size([1080.0, 720.0]).with_min_inner_size([860.0, 600.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("FitPrint", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
