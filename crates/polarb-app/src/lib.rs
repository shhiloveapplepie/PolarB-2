pub mod app;
pub mod engine;
pub mod platform;
pub mod screens;
pub mod theme;
pub mod widgets;

use std::path::PathBuf;

use app::PolarBApp;
use eframe::egui;
use polarb_core::store::Store;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(not(target_os = "android"))]
fn host_store_root() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("polarb")
}

#[cfg(not(target_os = "android"))]
fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 880.0])
            .with_min_inner_size([320.0, 560.0])
            .with_title("PolarB"),
        ..Default::default()
    }
}

#[cfg(target_os = "android")]
fn options(app: winit::platform::android::activity::AndroidApp) -> eframe::NativeOptions {
    eframe::NativeOptions {
        android_app: Some(app),
        ..Default::default()
    }
}

fn build_app(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Result<Box<dyn eframe::App>, String> {
    let store = Store::new(&root).map_err(|error| format!("Store: {error}"))?;
    let mut app = PolarBApp::new(cc, store);
    app.wide = cc.egui_ctx.content_rect().width() >= 840.0;
    Ok(Box::new(app))
}

#[cfg(not(target_os = "android"))]
pub fn run_host() -> eframe::Result<()> {
    let root = host_store_root();
    eframe::run_native(
        "PolarB",
        options(),
        Box::new(move |cc| build_app(cc, root.clone()).map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { error.into() })),
    )
}

#[cfg(target_os = "android")]
#[allow(improper_ctypes_definitions)]
#[no_mangle]
pub extern "C" fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("PolarB"),
    );
    platform::init(&app);
    let root = app
        .internal_data_path()
        .unwrap_or_else(|| PathBuf::from("/data/data/app.polarb.music/files"));
    let native_options = options(app);
    let _ = eframe::run_native(
        "PolarB",
        native_options,
        Box::new(move |cc| build_app(cc, root.clone()).map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { error.into() })),
    );
}
