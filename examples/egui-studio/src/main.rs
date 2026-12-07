//! Native desktop binary launcher for `egui-studio`.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Jellyflow Studio — egui Showcase")
            .with_inner_size([1360.0, 840.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Jellyflow Studio",
        options,
        Box::new(|cc| Ok(Box::new(egui_studio::StudioApp::new(cc)))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {}
