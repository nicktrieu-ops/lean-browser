fn main() {
    // No commands are exposed to JavaScript: only the Rust shell drives the view.
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .ios_path("ios")
        .build();
}
