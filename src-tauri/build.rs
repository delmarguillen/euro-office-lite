// Commands the webview may invoke. Each one also needs its allow-* permission
// in a capability.
const APP_COMMANDS: &[&str] = &[
    "open_file",
    "open_pdf",
    "save_file",
    "save_file_as",
    "save_pdf",
    "write_editor_bin",
    "print_document",
    "create_new",
    "create_from_template",
    "current_document",
    "unsaved_document_extension",
    "close_document",
    "pick_document",
    "pick_pdf",
    "pick_template",
    "pick_files",
    "pick_save_target",
    "locate_linked_file",
    "take_pending_open_file",
    "take_pending_blank_document",
    "open_in_new_window",
    "new_document_in_new_window",
    "new_blank_in_new_window",
    "open_pdf_viewer",
    "list_printers",
    "print_to_printer",
    "print_with_system_dialog",
    "convert_for_insert",
    "get_system_fonts",
    "bundled_fonts_dir",
    "fonts_status",
    "set_window_title",
    "set_document_modified",
    "set_save_pending",
    "js_log",
    "force_close",
    "remove_note_separator",
    "read_clipboard_image",
    "read_clipboard_text",
    "read_clipboard_html",
    "grant_pasted_image",
    "recent_files_state",
    "set_recent_files_enabled",
    "clear_recent_files",
    "dmabuf_setting_state",
    "set_dmabuf_setting",
    "title_bar_setting_state",
    "set_title_bar_setting",
    "default_folders_state",
    "pick_default_folder",
    "clear_default_folder",
    "new_document_format_state",
    "set_new_document_format",
    "recovery_begin",
    "save_changes",
    "recovery_mark_saved",
    "recovery_end",
    "recovery_candidates",
    "recovery_load",
    "recovery_discard",
    "list_user_dictionaries",
    "import_dictionary",
    "set_presentation_fullscreen",
    "read_markdown",
    "new_markdown",
    "export_markdown_html",
    "markdown_recovery_write",
    "markdown_recovery_load",
    "markdown_recovery_reload",
    "markdown_reload_reported",
    "save_markdown",
    "markdown_image",
];

fn main() {
    // tauri_build tracks tauri.conf.json, capabilities and the bundled
    // resources, but not frontendDist. The frontend is embedded into the binary
    // by generate_context! at compile time, so without these lines cargo has no
    // dependency edge to the wrapper's own JS: editing it does not mark the
    // crate dirty, and `tauri dev` keeps serving whatever was embedded the last
    // time something else forced a rebuild.
    //
    // frontendDist is ../src-dist: a junction to ../src in dev on Windows, and a
    // copy made by the staging scripts in a regular build, which is what gets
    // embedded. Tracking the files there covers both. Only the wrapper's own
    // files are listed; the directory also holds the sdkjs and web-apps trees,
    // and walking those would add tens of thousands of paths to every build's
    // dependency check.
    for file in [
        "index.html",
        "bridge.js",
        "button-hint-patch.js",
        "font-patches.js",
        "editor-patches.js",
        "markdown/markdown.html",
        "markdown/markdown.js",
        "markdown/markdown-text.js",
        "markdown/markdown.css",
        "markdown/markdown-preview.css",
    ] {
        println!("cargo:rerun-if-changed=../src-dist/{file}");
    }

    let manifest = tauri_build::AppManifest::new().commands(APP_COMMANDS);
    let attributes = tauri_build::Attributes::new().app_manifest(manifest);
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
