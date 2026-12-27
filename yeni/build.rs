fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "init", "new_tab", "switch_tab", "close_tab", "shortcut", "navigate",
            "history_action", "set_adblock", "window_action", "find_in_page",
            "set_marks_bar", "set_overlay", "check_update", "install_update",
        ]),
    ))
    .expect("build hatasi");
}
