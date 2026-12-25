#[cfg(not(target_os = "android"))]
fn main() {
    let _ = polarb::run_host();
}

#[cfg(target_os = "android")]
fn main() {}
