#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod ffmpeg;
mod fx_preview;
mod gpu_preview;
mod icons;
mod model;
mod opensvp;

fn main() {
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Regas — VEGAS-Style Video Editor")
        .with_inner_size([1520.0, 900.0])
        .with_min_inner_size([1100.0, 680.0])
        .with_drag_and_drop(true);

    if let Some(icon) = load_embedded_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "Regas",
        options,
        Box::new(|cc| Ok(Box::new(app::RegasApp::new(cc)))),
    ) {
        eprintln!("Failed starting Regas: {e}");
    }
}

fn load_embedded_icon() -> Option<eframe::egui::IconData> {
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon_256.png");
    let img = image::load_from_memory(ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(eframe::egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}
