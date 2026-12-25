use eframe::egui;

struct Bootstrap;

impl eframe::App for Bootstrap {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.heading("PolarB");
                ui.label("Starting...");
            });
        });
    }
}

#[cfg(not(target_os = "android"))]
fn options() -> eframe::NativeOptions {
    eframe::NativeOptions::default()
}

#[cfg(target_os = "android")]
fn options(
    app: Option<winit::platform::android::activity::AndroidApp>,
) -> eframe::NativeOptions {
    eframe::NativeOptions {
        android_app: app,
        ..Default::default()
    }
}

pub fn run_host() -> eframe::Result<()> {
    eframe::run_native(
        "PolarB",
        options(),
        Box::new(|_cc| Ok(Box::new(Bootstrap))),
    )
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("PolarB"),
    );
    let _ = eframe::run_native(
        "PolarB",
        options(Some(app)),
        Box::new(|_cc| Ok(Box::new(Bootstrap))),
    );
}
