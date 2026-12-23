// No console window alongside the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg_attr(not(windows), allow(dead_code))]
mod browser;
mod clipboard;
mod date;
mod dotenv;
mod generator;
mod import;
mod model;
mod sites;
mod vault;
#[cfg(windows)]
mod wire;

use std::path::PathBuf;

use eframe::egui;

/// `SECRETS_MANAGER_VAULT` overrides the default per-user location.
fn vault_path() -> PathBuf {
    if let Some(path) = std::env::var_os("SECRETS_MANAGER_VAULT") {
        return path.into();
    }
    directories::ProjectDirs::from("", "", "Secrets Manager")
        .map(|dirs| dirs.data_dir().join("secrets.vault"))
        .unwrap_or_else(|| "secrets.vault".into())
}

/// A white keyhole on a teal tile, drawn here to avoid shipping an image file.
fn icon() -> egui::IconData {
    const SIZE: usize = 64;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (x, y) = (x as f32 - 31.5, y as f32 - 31.5);
            let corner = (x.abs() - 18.0).max(0.0).hypot((y.abs() - 18.0).max(0.0));
            let head = x.hypot(y + 8.0) < 10.0;
            let stem = (-4.0..18.0).contains(&y) && x.abs() < 3.5 + (y + 4.0) * 0.2;
            rgba.extend(match (corner > 13.5, head || stem) {
                (true, _) => [0, 0, 0, 0],
                (_, true) => [255, 255, 255, 255],
                _ => [20, 104, 98, 255],
            });
        }
    }
    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1160.0, 740.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Secrets Manager",
        options,
        Box::new(|cc| {
            #[cfg_attr(not(windows), allow(unused_mut))]
            let mut app = app::App::new(&cc.egui_ctx, vault_path());
            #[cfg(windows)]
            app.serve_browser(&cc.egui_ctx, &wire::pipe_name());
            Ok(Box::new(app))
        }),
    )
}
