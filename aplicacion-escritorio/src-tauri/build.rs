fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "snapshot",
            "browse",
            "layout",
            "save_settings",
            "select_directory",
        ]),
    ))
    .expect("error running tauri build");
}
