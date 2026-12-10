fn main() {
    // The seed UI is embedded with include_dir!, which cargo does not track.
    println!("cargo:rerun-if-changed=../default-ui");
    println!("cargo:rerun-if-changed=../shell");
    // The icon is built into the program, and nothing else watches it.
    println!("cargo:rerun-if-changed=icons");
    // Listing the app's commands in a manifest makes them subject to the
    // capability files, so each window only gets the commands it needs.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "items_list",
            "items_get",
            "items_upsert",
            "items_delete",
            "items_search",
            "attachment_add",
            "attachments_list",
            "voice_transcribe",
            "speech_speak",
            "speech_voices",
            "attachment_open",
            "ui_revert",
            "ui_reload",
            "ui_ready",
            "report_ui_error",
            "command_bar_toggle",
            "app_status",
            "app_usage",
            "menu_action",
            "ui_history",
            "window_control",
            "link_open",
            "link_pending",
            "link_answer",
            "command_bar_hide",            "command_bar_resize",
            "dock_width",
            "panel_theme",
            "acp_prompt",
            "acp_cancel",
            "acp_undo_stopped",
            "acp_new_session",
            "acp_permission_respond",
            "acp_status",
            "acp_subscribe",
            "acp_options",
            "acp_set_option",
            "acp_startup",
            "acp_held",
            "acp_release",
            "command_bar_take_prefill",
            "note_open",
            "note_open_reply",
            "setup_call",
        ]),
    ))
    .expect("failed to run tauri-build");
}
