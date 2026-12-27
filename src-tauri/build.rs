fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "init", "new_tab", "switch_tab", "close_tab", "shortcut", "navigate",
            "history_action", "set_adblock", "window_action", "find_in_page",
            "set_marks_bar", "set_overlay", "check_update", "install_update", "clear_data", "open_downloads", "set_side_panel",
            "move_tab", "tab_action", "media_action", "set_zoom", "page_image",
        ]),
    ))
    .expect("build hatasi");
}
