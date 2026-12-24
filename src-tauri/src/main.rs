#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_quit;
mod blank_language;
mod bridge;
mod cfb_directory;
mod clipboard;
mod content_parts;
mod converter;
mod default_folders;
mod dictionaries;
mod dictionary_import;
mod dmabuf_default;
mod external_links;
mod file_dialogs;
mod file_ops;
mod fonts_state;
mod launch_args;
mod markdown;
mod new_document_format;
mod new_window;
mod note_separator;
mod odf_links;
mod ods_budget;
mod open_phases;
mod package_family;
mod package_relationships;
mod packaged;
mod path_grants;
mod pending_open;
#[cfg(target_os = "linux")]
mod pdf_pages;
#[cfg(target_os = "linux")]
mod portal_window;
mod presentation;
#[cfg(target_os = "linux")]
mod print_pages;
#[cfg(target_os = "linux")]
mod print_portal;
#[cfg(target_os = "windows")]
mod print_windows;
mod protocol_limits;
mod recent;
mod recovery;
#[cfg(test)]
mod save_full_temp_tests;
mod save_images;
mod save_space;
mod save_target;
mod staged_output;
mod store_migration;
mod temp_layout;
#[cfg(test)]
mod template_round_trip_tests;
mod text_import;
#[cfg(test)]
mod text_round_trip_tests;
mod title_bar_setting;
mod webview2;
mod window_state;
mod x2t_task;

use file_ops::AppState;
use launch_args::{TitleBar, TitleBarSource};
use std::sync::Mutex;
use tauri::utils::config::WindowConfig;
use tauri::{Emitter, Manager};

fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(
                &input[i + 1..i + 3], 16
            ) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn log_startup(msg: &str) {
    temp_layout::append_log(&format!("[STARTUP] {}", msg));
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

// Two tries: the id carries the millisecond, so the second one is a new folder.
fn start_instance(root: &std::path::Path) -> temp_layout::Instance {
    let pid = std::process::id();
    for _ in 0..2 {
        if let Ok(instance) = temp_layout::begin_instance(root, now_ms(), pid) {
            return instance;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    temp_layout::unlocked_instance(root, now_ms(), pid)
}

// tao adds its GTK header bar only when GDK's backend is Wayland, so that is
// the only place the title bar options mean anything. GDK picks the backend in
// gtk_init: running it here, before tauri does, gives the answer tao will get
// (its own gtk::init then returns at once) while the window does not exist yet.
#[cfg(target_os = "linux")]
fn wayland_title_bar(requested: TitleBar, source: TitleBarSource) -> TitleBar {
    use gtk::prelude::*;
    if requested == TitleBar::Default {
        return requested;
    }
    let asked = format!("title bar mode={:?} source={}", requested, source.as_str());
    if let Err(e) = gtk::init() {
        log_startup(&format!("WARNING: {asked} ignored, GTK did not start: {e}"));
        return TitleBar::Default;
    }
    let wayland = gtk::gdk::Display::default()
        .map(|display| display.backend().is_wayland())
        .unwrap_or(false);
    if !wayland {
        log_startup(&format!("{asked} ignored: it only applies on Wayland"));
        return TitleBar::Default;
    }
    requested
}

// main was built hidden (see main), so GTK has not realized it yet and
// negotiates the decorations with the mode already in place when it is shown.
// Straight on the GTK window, which is what tao's set_decorations and show end
// up calling, so the order is fixed and the window is shown before setup goes on.
#[cfg(target_os = "linux")]
fn apply_title_bar(app: &tauri::App, mode: TitleBar, source: TitleBarSource) {
    use gtk::prelude::*;
    if mode == TitleBar::Default {
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        log_startup("ERROR: title bar: no main window");
        return;
    };
    let gtk_window = match window.gtk_window() {
        Ok(gtk_window) => gtk_window,
        Err(e) => {
            log_startup(&format!("ERROR: title bar: no GTK window: {e}"));
            // Never leave the hidden window hidden.
            let _ = window.show();
            return;
        }
    };
    let mut note = "";
    match mode {
        TitleBar::System if gtk_window.titlebar().is_none() => {
            note = " (no GTK header bar to remove)";
        }
        TitleBar::System => gtk_window.set_titlebar(None::<&gtk::Widget>),
        TitleBar::Undecorated => gtk_window.set_decorated(false),
        TitleBar::Default => {}
    }
    let realized_before_show = gtk_window.is_realized();
    gtk_window.show_all();
    log_startup(&format!(
        "title bar mode={:?}{} realized_before_show={} source={}",
        mode,
        note,
        realized_before_show,
        source.as_str()
    ));
}

// What the settings screen needs to know about this start (title_bar_setting.rs).
fn title_bar_startup(app: &tauri::App, source: TitleBarSource) -> title_bar_setting::Startup {
    let wayland = app
        .get_webview_window(window_state::MAIN_WINDOW)
        .is_some_and(|window| on_wayland(&window));
    title_bar_setting::Startup { wayland, source }
}

// GTK is already up here: tao started it to build the window.
#[cfg(target_os = "linux")]
fn on_wayland(window: &tauri::WebviewWindow) -> bool {
    use gtk::prelude::*;
    let Ok(gtk_window) = window.gtk_window() else {
        return false;
    };
    gtk_window.display().backend().is_wayland()
}

#[cfg(not(target_os = "linux"))]
fn on_wayland(_window: &tauri::WebviewWindow) -> bool {
    false
}

// main is left out of the windows Tauri creates by itself, so setup can build it
// with the handler that sends hyperlinks to the system (external_links.rs).
fn take_main_window_config(windows: &mut [WindowConfig]) -> WindowConfig {
    let main = windows
        .iter_mut()
        .find(|window| window.label == window_state::MAIN_WINDOW)
        .expect("main window in tauri.conf.json");
    main.create = false;
    let mut config = main.clone();
    config.create = true;
    config
}

fn build_main_window(
    app: &tauri::App,
    config: &WindowConfig,
) -> tauri::Result<()> {
    tauri::WebviewWindowBuilder::from_config(app.handle(), config)?
        .on_new_window(external_links::handle_new_window)
        .build()?;
    Ok(())
}

// The plugin skips main (see window_state::plugin), so this is the one place it
// is restored, before setup shows it.
fn restore_main_window(app: &tauri::App) {
    use tauri_plugin_window_state::WindowExt;
    let Some(window) = app.get_webview_window(window_state::MAIN_WINDOW) else {
        log_startup("ERROR: restore: no main window");
        return;
    };
    let flags = window_state::restored_flags(on_wayland(&window));
    if let Err(e) = window.restore_state(flags) {
        log_startup(&format!("ERROR: restore main window: {e}"));
    }
}

// The geometry the plugin saved for main, read from its state file. On macOS
// tao queues the restored position, size and zoom on the main dispatch queue,
// so until setup returns the live window still has its default geometry.
fn saved_main_window(app: &tauri::App) -> Option<window_state::SavedWindow> {
    use tauri_plugin_window_state::AppHandleExt;
    let config_dir = app.path().app_config_dir().ok()?;
    let state_path = config_dir.join(app.handle().filename());
    window_state::read_saved_window(&state_path, window_state::MAIN_WINDOW)
}

// The outer rectangle main is restored to, and whether it is maximized.
fn restored_main_geometry(
    app: &tauri::App,
    window: &tauri::WebviewWindow,
) -> Option<(window_state::Area, bool)> {
    let outer = window.outer_size().ok()?;
    let inner = window.inner_size().ok()?;
    if let Some(saved) = saved_main_window(app) {
        let frame_width = outer.width.saturating_sub(inner.width);
        let frame_height = outer.height.saturating_sub(inner.height);
        let area = window_state::saved_outer_area(saved, frame_width, frame_height);
        return Some((area, saved.maximized));
    }
    // Nothing saved, so nothing was restored: the live window is where it opens.
    let position = window.outer_position().ok()?;
    let maximized = window.is_maximized().unwrap_or(false);
    let area = window_state::Area {
        x: position.x,
        y: position.y,
        width: outer.width,
        height: outer.height,
    };
    Some((area, maximized))
}

// A window opened from another one restores the same saved geometry, so it is
// moved right and down to not hide the first. Not when maximized, nor on
// Wayland, where the compositor places the window.
fn offset_new_window(app: &tauri::App) {
    let Some(window) = app.get_webview_window(window_state::MAIN_WINDOW) else {
        log_startup("ERROR: new window offset: no main window");
        return;
    };
    if on_wayland(&window) {
        return;
    }
    let Some((placed, maximized)) = restored_main_geometry(app, &window) else {
        log_startup("ERROR: new window offset: no position or size");
        return;
    };
    let monitors: Vec<window_state::Monitor> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| window_state::Monitor {
            area: window_state::Area {
                x: monitor.position().x,
                y: monitor.position().y,
                width: monitor.size().width,
                height: monitor.size().height,
            },
            scale_factor: monitor.scale_factor(),
        })
        .collect();
    let Some((x, y)) = window_state::new_window_position(placed, maximized, &monitors) else {
        log_startup("new window offset: maximized, on no monitor or no room, not moved");
        return;
    };
    if let Err(e) = window.set_position(tauri::PhysicalPosition { x, y }) {
        log_startup(&format!("ERROR: new window offset: {e}"));
    }
}

// main is built hidden (see main) and restored when setup shows it. On Linux
// the window is either built visible or shown by apply_title_bar.
#[cfg(not(target_os = "linux"))]
fn show_main_window(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        log_startup("ERROR: show: no main window");
        return;
    };
    if let Err(e) = window.show() {
        log_startup(&format!("ERROR: show main window: {e}"));
    }
}

// The first of the places a bundled resource can live that holds it.
fn read_resource(app: &tauri::AppHandle, relative: &std::path::Path) -> Option<Vec<u8>> {
    let resource_dir = app.path().resource_dir().unwrap_or_default();
    let candidates = [
        resource_dir.join(relative),
        resource_dir.join("../src").join(relative),
        resource_dir.join("binaries").join(relative),
    ];
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}

// The fonts the app ships, the ones the bundled AllFonts.js names.
fn bundled_fonts_dir(app: &tauri::AppHandle) -> std::path::PathBuf {
    let resource_dir = app.path().resource_dir().unwrap_or_default();
    x2t_task::strip_extended_prefix(&resource_dir.join("binaries")).join("fonts")
}

// x2t runs with a different working directory, so a relative launch argument
// must be anchored to ours. A plain join, not canonicalize: that would resolve
// symlinks and, on Windows, add the \\?\ prefix to the path kept in recents.
fn absolute_arg_path(arg: &str, cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    if arg.starts_with('-') {
        return None;
    }
    let path = cwd.join(arg);
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

// What copy-to-media reads. An image chosen in the insert dialog comes as
// "eo-grant:<token>/<name>". After a compare or a merge, sdkjs does not
// register the url map convert_for_insert hands it and asks for the bare name
// the inserted binary carries ("image1.png"): that resolves against
// insert_tmp/media/, by file name only so a relative request cannot walk out
// of it with a .. Staging is keyed on content, so the file already staged
// there answers with the name it got at convert time.
fn copy_source(state: &AppState, src_path: &str) -> Result<std::path::PathBuf, String> {
    if let Some(granted) = src_path.strip_prefix(file_ops::IMAGE_GRANT_PREFIX) {
        let token = granted.split('/').next().unwrap_or_default();
        return state.grants.resolve(token, path_grants::GrantKind::Image);
    }
    let requested = std::path::Path::new(src_path);
    if requested.is_absolute() {
        let pasted = state.pasted_images.lock().unwrap();
        if !protocol_limits::may_copy_absolute(requested, &pasted) {
            return Err("not on the clipboard".to_string());
        }
        return Ok(requested.to_path_buf());
    }
    let name = requested.file_name().unwrap_or_default();
    Ok(state.temp_dir.join("insert_tmp").join("media").join(name))
}

// Asked once, with the window on screen, while the installer version is still
// installed next to the Store package.
#[cfg(target_os = "windows")]
fn offer_installer_removal(app: &tauri::App) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

    if !packaged::is_packaged() {
        return;
    }
    let Ok(store_dir) = app.path().app_config_dir() else {
        return;
    };
    if !store_migration::uninstall_offer_pending(&store_dir) {
        return;
    }
    let product_name = app.package_info().name.clone();
    if store_migration::installer_location(&product_name).is_none() {
        return;
    }
    if let Err(e) = store_migration::record_uninstall_offer(&store_dir) {
        log_startup(&format!("ERROR: uninstall offer not recorded: {e}"));
        return;
    }
    log_startup("installer version found: offering to remove it");
    let buttons = MessageDialogButtons::OkCancelCustom("Open Settings".into(), "Not now".into());
    let mut dialog = app
        .dialog()
        .message(
            "The installer version of Euro-Office Lite is also installed on this computer. \
             Your recent files and dictionaries have been copied to this version.\n\n\
             Open Windows Settings to uninstall the installer version?",
        )
        .title("Euro-Office Lite")
        .buttons(buttons);
    if let Some(window) = app.get_webview_window(window_state::MAIN_WINDOW) {
        dialog = dialog.parent(&window);
    }
    dialog.show(|accepted| {
        if !accepted {
            return;
        }
        if let Err(e) = store_migration::open_installed_apps() {
            log_startup(&format!("ERROR: Windows Settings not opened: {e}"));
        }
    });
}

// On the first start as a Store package, copies the settings the installer
// version left in its data folder. None when there is nothing to do.
#[cfg(target_os = "windows")]
fn migrate_installer_data(
    installer_identifier: &str,
    store_identifier: &str,
) -> Option<store_migration::Outcome> {
    if !packaged::is_packaged() {
        return None;
    }
    let installer_dir = store_migration::roaming_dir(installer_identifier)?;
    let store_dir = store_migration::roaming_dir(store_identifier)?;
    let sources = store_migration::Sources {
        files: &[recent::STORE_FILE, tauri_plugin_window_state::DEFAULT_FILENAME],
        folder: dictionaries::DIR_NAME,
    };
    store_migration::run_once(&installer_dir, &store_dir, &sources)
}

fn main() {
    let mut context = tauri::generate_context!();
    // The Store package keeps its settings, web profile and caches apart from
    // the installer version's: Tauri names every data folder after this.
    #[cfg(target_os = "windows")]
    let installer_identifier = context.config().identifier.clone();
    if packaged::is_packaged() {
        let identifier = packaged::store_identifier(&context.config().identifier);
        context.config_mut().identifier = identifier;
    }
    // Before Tauri starts: the window state plugin reads its file as it loads.
    #[cfg(target_os = "windows")]
    let migration = migrate_installer_data(&installer_identifier, &context.config().identifier);

    // WEBKIT_DISABLE_DMABUF_RENDERER is decided here, before anything starts
    // WebKitGTK (dmabuf_default.rs). A value the user set is left as it is.
    #[cfg(target_os = "linux")]
    let dmabuf = dmabuf_default::apply(&context.config().identifier);
    // The user-facing version comes from tauri.conf.json; Cargo's crate version stays independent.
    let app_version = context.package_info().version.clone();

    // The root is shared by every instance; the document's files go in this
    // process's own folder under it (temp_layout.rs).
    let root_choice = match temp_layout::temp_root(&context.config().identifier) {
        Ok(choice) => choice,
        Err(reason) => {
            // Without a temp folder of its own no document can be opened or
            // saved, and there is no log folder to write this to either.
            eprintln!("Euro-Office Lite cannot start: no usable temp folder ({})", reason);
            std::process::exit(1);
        }
    };
    let temp_root = root_choice.path;
    let other_temp_roots = root_choice.others;
    std::fs::create_dir_all(&temp_root).ok();
    let font_choice = temp_layout::font_root(&context.config().identifier, &temp_root);
    let font_root = font_choice.path;
    let read_copies_root = temp_layout::read_copies_root(&context.config().identifier);
    let instance = start_instance(&temp_root);
    let temp_dir = instance.dir.clone();
    let instance_id = instance.id.clone();
    // Document 1 is whatever the instance shows first (temp_layout.rs).
    let _ = temp_layout::write_doc_seq(&temp_dir, 1);

    temp_layout::start_log(
        &temp_root,
        &instance_id,
        &format!(
            "[STARTUP] Euro Office Lite {} platform={} arch={}",
            app_version,
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    );
    log_startup(&format!(
        "packaged={}",
        packaged::package_family_name().unwrap_or("no")
    ));
    #[cfg(target_os = "windows")]
    if let Some(outcome) = &migration {
        log_startup(&outcome.log_line());
    }
    if let Some(note) = &root_choice.note {
        log_startup(&format!(
            "WARNING: temp folder {} is not the preferred one: {}",
            temp_root.display(),
            note
        ));
    }
    if let Some(why) = root_choice.why {
        log_startup(&format!("temp root: {} ({})", temp_root.display(), why));
    }
    if let Some(note) = &font_choice.note {
        log_startup(&format!(
            "WARNING: font cache kept in the temp folder {}: {}",
            font_root.display(),
            note
        ));
    }
    if !instance.holds_lock() {
        log_startup(&format!(
            "WARNING: could not lock the instance folder {}",
            temp_dir.display()
        ));
    }

    #[cfg(target_os = "linux")]
    {
        let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let distro = os_release
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
            .map(|value| value.trim_matches('"'))
            .unwrap_or("unknown");
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".to_string());
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_else(|_| "unknown".to_string());
        let dmabuf_value = std::env::var(dmabuf_default::ENV_NAME).ok();
        let mut dmabuf_field =
            dmabuf_default::log_field(dmabuf_value.as_deref(), dmabuf.decision.reason);
        if let Some(source) = dmabuf.driver_source {
            dmabuf_field.push_str(&format!(" source={}", source));
        }
        if let Some(problem) = dmabuf.setting_problem {
            dmabuf_field.push_str(&format!(" setting_file={}", problem));
        }
        log_startup(&format!(
            "Linux distro={} session={} desktop={} {}",
            distro, session, desktop, dmabuf_field
        ));
    }

    let launch = launch_args::parse_launch_args(std::env::args().skip(1));
    let new_window = launch.new_window;
    // The choice saved in Configuración; only Linux keeps one.
    let saved_title_bar = title_bar_setting::load(&context.config().identifier);
    if let Some(problem) = saved_title_bar.problem {
        log_startup(&format!("WARNING: title bar setting ignored: {problem}"));
    }
    let resolved = launch_args::resolve_title_bar(
        &launch,
        std::env::var(launch_args::TITLE_BAR_ENV).ok().as_deref(),
        saved_title_bar.setting.mode(),
    );
    for note in &resolved.notes {
        log_startup(note);
    }
    let title_bar = resolved.mode;
    let title_bar_source = resolved.source;
    // GTK picks client- or server-side decorations when it realizes the window,
    // and tao realizes a visible window while building it, before setup runs:
    // build it hidden and let setup apply the mode and show it.
    #[cfg(target_os = "linux")]
    let title_bar = wayland_title_bar(title_bar, title_bar_source);
    // Hidden also lets the window state plugin restore size and position before
    // the window is on screen; setup shows it. Linux keeps the default mode
    // visible: tao's Wayland header sits in a GTK event box whose input window,
    // mapped in the same pass as the header, goes over its buttons and they
    // stop taking clicks.
    #[cfg(target_os = "linux")]
    let build_hidden = title_bar != TitleBar::Default;
    #[cfg(not(target_os = "linux"))]
    let build_hidden = true;
    for window in context.config_mut().app.windows.iter_mut() {
        if window.label == "main" && build_hidden {
            window.visible = false;
        }
    }
    // Built in setup instead, where the new-window handler can be attached.
    let main_window_config = take_main_window_config(&mut context.config_mut().app.windows);
    #[cfg(not(target_os = "linux"))]
    if title_bar != TitleBar::Default {
        log_startup(&format!(
            "title bar mode={:?} source={} ignored: it only applies on Linux Wayland",
            title_bar,
            title_bar_source.as_str()
        ));
    }

    let file_to_open: Option<std::path::PathBuf> = {
        // An empty base leaves a relative path untouched, which is what we can do
        // when the working directory is unreadable.
        let cwd = std::env::current_dir().unwrap_or_default();
        let path = launch
            .document
            .as_deref()
            .and_then(|arg| absolute_arg_path(arg, &cwd));
        if let Some(ref path) = path {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("unknown");
            log_startup(&format!("Opening associated file: {}", file_name));
        }
        path
    };
    let blank_document = pending_open::launch_blank(&launch);
    if let Some(doc_type) = blank_document {
        log_startup(&format!("Starting with a blank document: {doc_type}"));
    } else if launch.new_document.is_some() {
        log_startup(&format!(
            "WARNING: {} ignored: it needs word, cell or slide and no document",
            launch_args::NEW_DOCUMENT
        ));
    }

    #[cfg(target_os = "windows")]
    if let Err(e) = tauri::webview_version() {
        log_startup(&format!("ERROR: WebView2 runtime not found: {e}"));
        webview2::report_missing(&log_startup);
        std::process::exit(1);
    }

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(window_state::plugin());

    #[cfg(target_os = "windows")]
    {
        builder = builder.plugin(tauri_plugin_printer_v2::init());
    }

    #[cfg(target_os = "macos")]
    {
        builder = builder.menu(app_quit::macos_menu);
    }

    builder = builder.on_menu_event(app_quit::on_menu_event);

    let fonts = std::sync::Arc::new(fonts_state::FontsState::pending());

    builder
        .manage(AppState {
            current_file: Mutex::new(None),
            temp_dir,
            temp_root: temp_root.clone(),
            other_temp_roots: other_temp_roots.clone(),
            font_root: font_root.clone(),
            read_copies: read_copies_root
                .as_ref()
                .map(|root| temp_layout::ReadCopies::new(root, &instance_id)),
            fonts: fonts.clone(),
            instance,
            doc_seq: std::sync::atomic::AtomicU64::new(1),
            modified: Mutex::new(false),
            saves_pending: Default::default(),
            markdown_writes: markdown::RunningWrites::default(),
            markdown_write: Mutex::new(()),
            markdown_reloads: Mutex::new(markdown::PageReloads::default()),
            pending_recent: Mutex::new(None),
            recovery: Mutex::new(None),
            pending_open: pending_open::PendingOpens::with_launch(
                file_to_open.map(|path| pending_open::launch_file(path, &launch)),
                blank_document,
            ),
            grants: path_grants::PathGrants::default(),
            text_options: Mutex::new(None),
            last_print_pdf: Mutex::new(None),
            pasted_images: Mutex::new(Vec::new()),
            save_suggestion: Mutex::new(None),
            new_document_ext: Mutex::new(None),
            shown_images: Mutex::new(save_images::ShownImages::default()),
            title_bar_args: launch_args::title_bar_options(&launch),
        })
        .manage(presentation::PresentationState::default())
        .manage(presentation::FullscreenFocus::default())
        .invoke_handler(tauri::generate_handler![
            file_ops::open_file,
            file_ops::open_pdf,
            file_ops::save_file,
            file_ops::save_file_as,
            file_ops::save_pdf,
            file_ops::write_editor_bin,
            file_ops::print_document,
            file_ops::create_new,
            file_ops::create_from_template,
            file_ops::current_document,
            file_ops::unsaved_document_extension,
            file_ops::close_document,
            file_dialogs::pick_document,
            file_dialogs::pick_pdf,
            file_dialogs::pick_template,
            file_dialogs::pick_files,
            file_dialogs::pick_save_target,
            file_dialogs::locate_linked_file,
            file_ops::take_pending_open_file,
            file_ops::take_pending_blank_document,
            new_window::open_in_new_window,
            new_window::new_document_in_new_window,
            new_window::new_blank_in_new_window,
            file_ops::open_pdf_viewer,
            file_ops::list_printers,
            file_ops::print_to_printer,
            file_ops::print_with_system_dialog,
            file_ops::convert_for_insert,
            file_ops::get_system_fonts,
            file_ops::bundled_fonts_dir,
            file_ops::fonts_status,
            bridge::set_window_title,
            bridge::set_document_modified,
            bridge::set_save_pending,
            bridge::js_log,
            bridge::force_close,
            note_separator::remove_note_separator,
            clipboard::read_clipboard_image,
            clipboard::read_clipboard_text,
            clipboard::read_clipboard_html,
            clipboard::grant_pasted_image,
            recent::recent_files_state,
            recent::set_recent_files_enabled,
            recent::clear_recent_files,
            dmabuf_default::dmabuf_setting_state,
            dmabuf_default::set_dmabuf_setting,
            title_bar_setting::title_bar_setting_state,
            title_bar_setting::set_title_bar_setting,
            default_folders::default_folders_state,
            default_folders::pick_default_folder,
            default_folders::clear_default_folder,
            new_document_format::new_document_format_state,
            new_document_format::set_new_document_format,
            recovery::recovery_begin,
            recovery::save_changes,
            recovery::recovery_mark_saved,
            recovery::recovery_end,
            recovery::recovery_candidates,
            recovery::recovery_load,
            recovery::recovery_discard,
            dictionaries::list_user_dictionaries,
            dictionary_import::import_dictionary,
            presentation::set_presentation_fullscreen,
            markdown::read_markdown,
            markdown::new_markdown,
            markdown::export_markdown_html,
            markdown::markdown_recovery_write,
            markdown::markdown_recovery_load,
            markdown::markdown_recovery_reload,
            markdown::markdown_reload_reported,
            markdown::save_markdown,
            markdown::markdown_image,
        ])
        .register_uri_scheme_protocol("ascdesktop", |ctx, request| {
            let allow_origin = protocol_limits::allow_origin();
            let uri = request.uri().to_string();
            let path = temp_layout::protocol_path(&uri);

            #[cfg(debug_assertions)]
            eprintln!("[ascdesktop] uri={}", uri);

            let decoded_path = percent_decode_str(path);

            if decoded_path.starts_with("docmedia/") {
                let state = ctx.app_handle().state::<AppState>();
                let document = file_ops::open_document(&state);
                let served = temp_layout::serve_media_path(&document, &decoded_path)
                    .and_then(|full_path| Some((std::fs::read(&full_path).ok()?, full_path)));
                if let Some((data, full_path)) = served {
                    file_ops::note_shown_image(&state, document.seq, &full_path);
                    let fp: &str = decoded_path.as_ref();
                    let ct = if fp.ends_with(".png") { "image/png" }
                        else if fp.ends_with(".jpg") || fp.ends_with(".jpeg") { "image/jpeg" }
                        else if fp.ends_with(".gif") { "image/gif" }
                        else if fp.ends_with(".svg") { "image/svg+xml" }
                        else if fp.ends_with(".bmp") { "image/bmp" }
                        else if fp.ends_with(".webp") { "image/webp" }
                        else { "application/octet-stream" };
                    // no-store: x2t names media image1.jpg, image2.jpg... per document, so the
                    // same URL serves different content across documents
                    return tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", ct)
                        .header("Cache-Control", "no-store")
                        .header(allow_origin.0, allow_origin.1)
                        .body(data)
                        .unwrap();
                }
                return tauri::http::Response::builder()
                    .status(404)
                    .header("Cache-Control", "no-store")
                    .header(allow_origin.0, allow_origin.1)
                    .body(b"Not Found".to_vec())
                    .unwrap();
            }

            // The address the bridge gives the open document's images.
            if temp_layout::is_doc_key_path(&decoded_path) {
                let state = ctx.app_handle().state::<AppState>();
                let doc = file_ops::open_document(&state);
                return tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", "text/plain")
                    .header("Cache-Control", "no-store")
                    .header(allow_origin.0, allow_origin.1)
                    .body(temp_layout::doc_key(doc.id, doc.seq).into_bytes())
                    .unwrap();
            }

            // An image pasted from another document: copied into this one's
            // media/, answered with the name to reference it by.
            if let Some(url) = decoded_path.strip_prefix("import-media/") {
                let state = ctx.app_handle().state::<AppState>();
                let imported = temp_layout::import_media(
                    &file_ops::open_document(&state),
                    url,
                    file_ops::stage_bytes_into_media,
                );
                let shown: String = url.chars().take(200).collect();
                return match imported {
                    Some(name) => {
                        file_ops::log_event(
                            &state,
                            &format!("[PASTE] imported {} -> {}", shown, name),
                        );
                        tauri::http::Response::builder()
                            .status(200)
                            .header("Content-Type", "text/plain")
                            .header("Cache-Control", "no-store")
                            .header(allow_origin.0, allow_origin.1)
                            .body(name.into_bytes())
                            .unwrap()
                    }
                    None => {
                        file_ops::log_event(&state, &format!("[PASTE] source gone {}", shown));
                        tauri::http::Response::builder()
                            .status(404)
                            .header("Cache-Control", "no-store")
                            .header(allow_origin.0, allow_origin.1)
                            .body(b"Not Found".to_vec())
                            .unwrap()
                    }
                };
            }

            if decoded_path.starts_with("copy-to-media/") {
                let src_path = &decoded_path[14..];
                let state = ctx.app_handle().state::<AppState>();
                let media_dir = state.temp_dir.join("media");
                let _ = std::fs::create_dir_all(&media_dir);
                // After a compare or a merge, sdkjs does not register the url map
                // convert_for_insert hands it and asks for the bare name the inserted
                // binary carries ("image1.png"), which is not a path this can read.
                // Resolving it against insert_tmp/media/ is what turns that request
                // into the image the user actually inserted; staging is keyed on
                // content, so the file already staged there answers with the very same
                // name it got at convert time instead of piling up a second copy.
                // Only the file name, so a relative request cannot walk out of that
                // directory with a ..
                let src = match copy_source(&state, src_path) {
                    Ok(src) => src,
                    Err(reason) => {
                        let shown: String = src_path.chars().take(200).collect();
                        file_ops::log_event(
                            &state,
                            &format!("[COPY] refused {}: {}", shown, reason),
                        );
                        return tauri::http::Response::builder()
                            .status(403)
                            .header("Cache-Control", "no-store")
                            .header(allow_origin.0, allow_origin.1)
                            .body(b"Forbidden".to_vec())
                            .unwrap();
                    }
                };
                // The reply is the name sdkjs will write into the document, which is not
                // necessarily the source's: see stage_into_media for the collision rules.
                if let Some(name) = file_ops::stage_into_media(&media_dir, &src) {
                    // no-store: a cached response would skip the actual copy after media/ is
                    // cleared on document switch, leaving a dangling reference
                    return tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", "text/plain")
                        .header("Cache-Control", "no-store")
                        .header(allow_origin.0, allow_origin.1)
                        .body(name.into_bytes())
                        .unwrap();
                }
                return tauri::http::Response::builder()
                    .status(500)
                    .header("Cache-Control", "no-store")
                    .header(allow_origin.0, allow_origin.1)
                    .body(b"Copy failed".to_vec())
                    .unwrap();
            }

            if decoded_path.starts_with("download-to-media/") {
                let url = &decoded_path[18..];
                let state = ctx.app_handle().state::<AppState>();
                let downloads_dir = state.temp_dir.join("downloads");
                let media_dir = state.temp_dir.join("media");
                let _ = std::fs::create_dir_all(&downloads_dir);
                let _ = std::fs::create_dir_all(&media_dir);
                let file_name = url.rsplit('/').next().unwrap_or("download.jpg")
                    .split('?').next().unwrap_or("download.jpg");
                let safe_name: String = file_name.chars()
                    .filter(|c| c.is_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
                    .collect();
                let dest_name = if safe_name.is_empty() { "download.jpg".to_string() } else { safe_name };
                match protocol_limits::download_image(url) {
                    Err(reason) => {
                        let shown: String = url.chars().take(200).collect();
                        file_ops::log_event(
                            &state,
                            &format!("[DOWNLOAD] refused {}: {}", shown, reason),
                        );
                    }
                    Ok(bytes) => {
                        // Staging picks the final name, which may not be dest_name if
                        // media/ already holds a different image under it. downloads/
                        // has to follow that name: the bridge answers this request by
                        // taking the basename of the path below and writing it into the
                        // document, so the two have to agree on one name (bridge.js:1111).
                        if let Some(name) =
                            file_ops::stage_bytes_into_media(&media_dir, &dest_name, &bytes)
                        {
                            let dest_download = downloads_dir.join(&name);
                            if std::fs::write(&dest_download, &bytes).is_ok() {
                                let full_path = dest_download.to_string_lossy().to_string();
                                return tauri::http::Response::builder()
                                    .status(200)
                                    .header("Content-Type", "text/plain")
                                    .header("Cache-Control", "no-store")
                                    .header(allow_origin.0, allow_origin.1)
                                    .body(full_path.into_bytes())
                                    .unwrap();
                            }
                        }
                    }
                }
                return tauri::http::Response::builder()
                    .status(500)
                    .header("Cache-Control", "no-store")
                    .header(allow_origin.0, allow_origin.1)
                    .body(b"Download failed".to_vec())
                    .unwrap();
            }

            // Spellcheck dictionaries. The worker resolves every language
            // against a single base, so this is where the user's own folder and
            // the bundled ones meet: the user's disk answers first and whatever
            // is not there falls back to the asset baked into the binary, which
            // keeps es_ES and en_US coming out of the bundle without a second
            // code path in the bridge. split_request is the whitelist that makes
            // reading from a user-writable directory safe. Hyphenation aliases
            // (de_CH -> de_DE) apply to the bundle only, after the user's folder.
            if decoded_path.starts_with("dictionaries/") {
                let served = dictionaries::split_request(&decoded_path).and_then(|(folder, file)| {
                    dictionaries::read_user_file(ctx.app_handle(), &folder, &file)
                        .map(|bytes| (bytes, "application/octet-stream".to_string()))
                        .or_else(|| {
                            let asset_path = dictionaries::bundled_asset_path(&folder, &file)?;
                            ctx.app_handle()
                                .asset_resolver()
                                .get(asset_path)
                                .filter(|asset| dictionaries::is_servable(&file, &asset.bytes))
                                .map(|asset| (asset.bytes, asset.mime_type))
                        })
                });
                // no-store: the point of the folder is that replacing a file and
                // restarting picks the new one up, which a cached response would
                // quietly defeat.
                return match served {
                    Some((bytes, mime)) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", mime)
                        .header("Cache-Control", "no-store")
                        .header(allow_origin.0, allow_origin.1)
                        .body(bytes)
                        .unwrap(),
                    None => tauri::http::Response::builder()
                        .status(404)
                        .header("Cache-Control", "no-store")
                        .header(allow_origin.0, allow_origin.1)
                        .body(b"Not Found".to_vec())
                        .unwrap(),
                };
            }

            let Some(relative) = protocol_limits::resource_relative(path) else {
                return tauri::http::Response::builder()
                    .status(403)
                    .header(allow_origin.0, allow_origin.1)
                    .body(b"Forbidden".to_vec())
                    .unwrap();
            };
            let result = if decoded_path.starts_with("abs/") {
                let raw_abs_path = &decoded_path[4..];
                // x2t normalizes Windows extended paths (\\?\C:\...) as /?/C:/...
                // in AllFonts.js. That spelling is not a valid path for std::fs::read.
                let abs_path = if raw_abs_path.starts_with("/?/")
                    && raw_abs_path.as_bytes().get(4) == Some(&b':')
                {
                    &raw_abs_path[3..]
                } else {
                    raw_abs_path
                };
                let state = ctx.app_handle().state::<AppState>();
                let generated_list = state.fonts.generated_list();
                let bundled_only = generated_list.is_none();
                // Not read when bundled_only.
                let all_fonts = generated_list.unwrap_or_default();
                let bundled_fonts = bundled_fonts_dir(ctx.app_handle());
                if !protocol_limits::may_serve_font(&all_fonts, abs_path, bundled_only, &bundled_fonts) {
                    return tauri::http::Response::builder()
                        .status(403)
                        .header(allow_origin.0, allow_origin.1)
                        .body(b"Forbidden".to_vec())
                        .unwrap();
                }
                std::fs::read(abs_path).ok()
            } else if decoded_path.ends_with("sdkjs/common/AllFonts.js") {
                let state = ctx.app_handle().state::<AppState>();
                let generated_list = state.fonts.generated_list();
                let cached = generated_list.and_then(|path| std::fs::read(path).ok());
                cached.or_else(|| read_resource(ctx.app_handle(), &relative))
            } else {
                read_resource(ctx.app_handle(), &relative)
            };

            let effective_path: &str = decoded_path.as_ref();
            let mime = if effective_path.ends_with(".ttf") || effective_path.ends_with(".otf") {
                "font/ttf"
            } else if effective_path.ends_with(".js") {
                "application/javascript"
            } else if effective_path.ends_with(".png") {
                "image/png"
            } else if effective_path.ends_with(".jpg") || effective_path.ends_with(".jpeg") {
                "image/jpeg"
            } else if effective_path.ends_with(".gif") {
                "image/gif"
            } else if effective_path.ends_with(".svg") {
                "image/svg+xml"
            } else if effective_path.ends_with(".bmp") {
                "image/bmp"
            } else if effective_path.ends_with(".webp") {
                "image/webp"
            } else if effective_path.ends_with(".tif") || effective_path.ends_with(".tiff") {
                "image/tiff"
            } else if effective_path.ends_with(".ico") {
                "image/x-icon"
            } else {
                "application/octet-stream"
            };

            match result {
                Some(data) => tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", mime)
                    .header(allow_origin.0, allow_origin.1)
                    .body(data)
                    .unwrap(),
                None => tauri::http::Response::builder()
                    .status(404)
                    .header(allow_origin.0, allow_origin.1)
                    .body(b"Not Found".to_vec())
                    .unwrap(),
            }
        })
        .setup(move |app| {
            build_main_window(app, &main_window_config)?;
            // Restored before it is shown, so a hidden window appears once.
            restore_main_window(app);
            if new_window {
                offset_new_window(app);
            }
            // First, so a hidden window is shown as early as the default one.
            #[cfg(target_os = "linux")]
            apply_title_bar(app, title_bar, title_bar_source);
            #[cfg(not(target_os = "linux"))]
            show_main_window(app);
            app.manage(title_bar_startup(app, title_bar_source));
            #[cfg(target_os = "windows")]
            offer_installer_removal(app);

            let resource_dir = app.path().resource_dir().unwrap_or_default();
            let binaries_dir = resource_dir.join("binaries");

            if !binaries_dir.is_dir() {
                log_startup("ERROR: bundled binaries directory is missing");
            }

            temp_layout::set_app_version(app.package_info().version.to_string());
            temp_layout::set_font_sources(temp_layout::font_sources_text(
                &binaries_dir,
                &x2t_task::font_scan_dirs(&binaries_dir),
            ));
            start_font_generation(app.handle(), &fonts, &font_root, &instance_id, &binaries_dir);

            // Off the startup path: nothing on screen waits for it.
            let sweep_root = temp_root.clone();
            let sweep_other_roots = other_temp_roots.clone();
            let sweep_font_root = font_root.clone();
            let sweep_id = instance_id.clone();
            let sweep_handle = app.handle().clone();
            let sweep_read_copies_root = read_copies_root.clone();
            std::thread::spawn(move || {
                sweep_leftovers(&sweep_handle, &sweep_root);
                for root in &sweep_other_roots {
                    if temp_layout::is_usable_root(root) {
                        sweep_leftovers(&sweep_handle, root);
                    }
                }
                if let Some(read_copies) = &sweep_read_copies_root {
                    temp_layout::sweep_read_copies(read_copies);
                }
                sweep_old_font_cache(&sweep_root, &sweep_font_root, &sweep_id);
            });

            let handle = app.handle().clone();
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(debug_assertions)]
                window.open_devtools();

                // On Wayland a trackpad pinch arrives as a GDK_TOUCHPAD_PINCH event
                // that WebKitGTK consumes at the widget level and turns into a scale
                // of the whole interface. Two things were ruled out by testing: it
                // does not go through the WebKitWebView zoom-level property, and it
                // never reaches the DOM, so the JS wheel guard in editor-patches.js
                // has nothing to cancel. None of the 64 WebKitSettings properties
                // switch the gesture off. Claim the event before WebKit's own
                // handler runs, which is the earliest public hook available.
                #[cfg(target_os = "linux")]
                {
                    use gtk::prelude::*;
                    let reported = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let eval_window = window.clone();
                    if let Err(e) = window.with_webview(move |webview| {
                        let wv = webview.inner();
                        log_startup("pinch guard installed at GTK level");

                        // gdk 0.18 mis-generates the phase accessor as is_phase() -> bool,
                        // so gesture boundaries are inferred from the event timestamps
                        // instead. scale() is relative to the start of the gesture, which
                        // makes the ratio between consecutive events the useful quantity.
                        let last_time = std::cell::Cell::new(0u32);
                        let last_scale = std::cell::Cell::new(1.0f64);
                        let pending = std::cell::Cell::new(1.0f64);

                        wv.connect_event(move |_, event| {
                            if event.event_type() != gtk::gdk::EventType::TouchpadPinch {
                                return gtk::glib::Propagation::Proceed;
                            }
                            if !reported.swap(true, std::sync::atomic::Ordering::Relaxed) {
                                log_startup("touchpad pinch seen at GTK level, event claimed");
                            }

                            if let Some(pinch) = event.downcast_ref::<gtk::gdk::EventTouchpadPinch>() {
                                let time = pinch.time();
                                let scale = pinch.scale();
                                if time.saturating_sub(last_time.get()) > 300 {
                                    // Long gap means a new gesture, so start a fresh
                                    // baseline rather than comparing against the old one.
                                    pending.set(1.0);
                                } else if last_scale.get() > 0.0 {
                                    pending.set(pending.get() * (scale / last_scale.get()));
                                }
                                last_scale.set(scale);
                                last_time.set(time);

                                // Apply in 10% steps so the document zoom moves the way it
                                // does for Ctrl+= rather than sliding continuously, which
                                // would re-render the canvas on every event.
                                let ratio = pending.get();
                                if !(0.9..=1.1).contains(&ratio) {
                                    let step = if ratio > 1.0 { 10 } else { -10 };
                                    pending.set(1.0);
                                    // Position travels with the step so the page can
                                    // decide whether the gesture is over the document
                                    // rather than the surrounding chrome.
                                    let (x, y) = pinch.position();
                                    let _ = eval_window.eval(&format!(
                                        "window.__eoPinchZoom && window.__eoPinchZoom({step},{x:.1},{y:.1})"
                                    ));
                                }
                            }
                            gtk::glib::Propagation::Stop
                        });
                    }) {
                        log_startup(&format!("ERROR: pinch guard not installed: {e}"));
                    }
                }

                let h = handle.clone();
                let presented = window.clone();
                window.on_window_event(move |event| {
                    let presentation = h.state::<presentation::PresentationState>();
                    if let tauri::WindowEvent::Resized(_) = event {
                        presentation::on_resized(&presented, &presentation);
                        #[cfg(target_os = "macos")]
                        presentation::refocus_after_fullscreen(
                            &presented,
                            &h.state::<presentation::FullscreenFocus>(),
                        );
                    }
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        if presentation::hold_close_for_restore(&presented, &presentation) {
                            api.prevent_close();
                            return;
                        }
                        let state = h.state::<AppState>();
                        if !app_quit::has_unsaved_changes(&state) {
                            // Tauri closes the window and the app exits.
                            app_quit::mark_exit_confirmed(&state);
                            return;
                        }
                        api.prevent_close();
                        let _ = h.emit("confirm-close", ());
                    }
                });
            }

            Ok(())
        })
        .build(context)
        .expect("error running Euro-Office Lite")
        .run(|app_handle, event| match event {
            tauri::RunEvent::Exit => app_quit::on_exit(&app_handle.state::<AppState>()),
            // The Finder hands files over here, not as launch arguments.
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
            tauri::RunEvent::Opened { urls } => pending_open::on_opened(app_handle, urls),
            _ => {}
        });
}

// Folders and logs of instances that are gone, in the root of this instance
// or in another one instances can have run in. Which folders a crashed
// document still needs is only known from the recovery folders, so without
// them nothing is removed.
fn sweep_leftovers(app: &tauri::AppHandle, root: &std::path::Path) {
    let Ok(recover_root) = recovery::recover_root(app) else {
        return;
    };
    let referenced = recovery::referenced_instances(&recover_root);
    let removed =
        temp_layout::sweep_dead_instances(root, now_ms(), &referenced, temp_layout::is_locked);
    let pruned = temp_layout::prune_logs(root, temp_layout::LOGS_KEPT, |id| {
        temp_layout::instance_alive(root, id)
    });
    if !removed.is_empty() || !pruned.is_empty() {
        log_startup(&format!(
            "Removed {} folders and {} logs of closed instances from {}",
            removed.len(),
            pruned.len(),
            root.display()
        ));
    }
}

// The single cache earlier versions kept, and generations nobody reads, in
// the font root and in the temp root, where the cache was before or falls
// back to.
fn sweep_old_font_cache(temp_root: &std::path::Path, font_root: &std::path::Path, own_id: &str) {
    let mut roots = vec![font_root];
    if temp_root != font_root {
        roots.push(temp_root);
    }
    for root in roots {
        if temp_layout::remove_legacy_font_cache(root, temp_root, own_id) {
            log_startup(&format!(
                "Removed the font cache an earlier version left in {}",
                root.display()
            ));
        }
        let removed = temp_layout::remove_old_font_generations(root);
        if removed > 0 {
            log_startup(&format!(
                "Removed {} unused font cache generations from {}",
                removed,
                root.display()
            ));
        }
    }
}

// The font cache is shared by every instance and slow to build (about 30 s on
// a Raspberry Pi), so an instance that starts while another is building it
// waits for that run, up to this long, instead of building it again.
const FONT_CACHE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
const FONT_CACHE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

// Off the startup path: the window paints while the cache is built, and the
// frontend waits for "fonts-ready" before it opens the editor. A warm cache is
// Ready before anything starts.
fn start_font_generation(
    app: &tauri::AppHandle,
    fonts: &std::sync::Arc<fonts_state::FontsState>,
    font_root: &std::path::Path,
    instance_id: &str,
    binaries_dir: &std::path::Path,
) {
    let warm = temp_layout::current_font_generation(font_root);
    let cache_ready = warm.is_some();
    if let Some(generation) = warm {
        fonts.adopt(generation);
    }
    let font_root = font_root.to_path_buf();
    let instance_id = instance_id.to_string();
    let binaries_dir = binaries_dir.to_path_buf();
    let built_for = fonts.clone();
    let generate = move || {
        let Some(generation) = run_font_generation(&font_root, &instance_id, &binaries_dir) else {
            return false;
        };
        built_for.adopt(generation);
        true
    };
    let handle = app.clone();
    let on_settled = move |status: fonts_state::FontsStatus| {
        log_startup(&format!("Font cache status: {:?}", status));
        if status == fonts_state::FontsStatus::Ready {
            protocol_limits::forget_font_list();
        }
        let _ = handle.emit(fonts_state::FONTS_READY_EVENT, status);
    };
    let started = fonts_state::start(fonts.clone(), cache_ready, generate, on_settled);
    if !cache_ready && started.is_none() {
        log_startup("ERROR: could not start the font cache thread");
        fonts.finish(fonts_state::FontsStatus::Failed);
        let _ = app.emit(fonts_state::FONTS_READY_EVENT, fonts_state::FontsStatus::Failed);
    }
}

// The generation this instance reads from now on, or None without one.
fn run_font_generation(
    font_root: &std::path::Path,
    instance_id: &str,
    binaries_dir: &std::path::Path,
) -> Option<temp_layout::FontGeneration> {
    let outcome = temp_layout::ensure_font_cache(
        font_root,
        instance_id,
        |fontdata_dir: &std::path::Path| generate_fonts(fontdata_dir, binaries_dir),
        FONT_CACHE_WAIT,
        FONT_CACHE_POLL,
    );
    match outcome {
        temp_layout::FontCache::Ready(generation) => Some(generation),
        temp_layout::FontCache::Generated(generation) => {
            log_startup("Built a new font cache generation");
            Some(generation)
        }
        temp_layout::FontCache::GeneratedByOther(generation) => {
            log_startup("Font cache built by another instance");
            Some(generation)
        }
        temp_layout::FontCache::GaveUp => {
            log_startup(
                "WARNING: another instance is still building the font cache, starting without it",
            );
            None
        }
        temp_layout::FontCache::Failed => None,
    }
}

// The folder of the running executable: the last place x2t is looked for on
// Linux and macOS (Windows only looks in binaries\).
fn app_exe_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
}

// Runs x2t's font scan into `fontdata_dir` and reports whether it succeeded.
fn generate_fonts(fontdata_dir: &std::path::Path, binaries_dir: &std::path::Path) -> bool {
    x2t_task::generate_fonts(fontdata_dir, binaries_dir, app_exe_dir().as_deref(), &log_startup)
}

#[cfg(test)]
mod arg_path_tests {
    use super::absolute_arg_path;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!("eo-arg-{}-{}", name, unique));
            std::fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn existing_absolute_path_is_kept() {
        let temp = TempDir::new("abs");
        let file = temp.0.join("doc.docx");
        std::fs::write(&file, b"x").expect("write file");
        let elsewhere = std::env::temp_dir();

        assert_eq!(
            absolute_arg_path(file.to_str().unwrap(), &elsewhere),
            Some(file.clone())
        );
    }

    #[test]
    fn existing_relative_path_is_joined_to_cwd() {
        let temp = TempDir::new("rel");
        std::fs::write(temp.0.join("doc.docx"), b"x").expect("write file");

        assert_eq!(
            absolute_arg_path("doc.docx", &temp.0),
            Some(temp.0.join("doc.docx"))
        );
    }

    #[test]
    fn missing_path_yields_none() {
        let temp = TempDir::new("missing");

        assert_eq!(absolute_arg_path("missing.docx", &temp.0), None);
    }

    #[test]
    fn dash_argument_is_ignored() {
        let temp = TempDir::new("dash");
        std::fs::write(temp.0.join("-flag"), b"x").expect("write file");

        assert_eq!(absolute_arg_path("-flag", &temp.0), None);
    }
}

// Builds the font cache with a real x2t, off the startup path. Ignored by
// default: it needs x2t and its libraries in EO_X2T_BINARIES (the folder the
// app ships as binaries/), as get-x2t-ci.sh unpacks them.
// Run: EO_X2T_BINARIES=/path/binaries cargo test -- --ignored real_x2t
#[cfg(test)]
mod font_startup_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore]
    fn real_x2t_builds_the_cache_after_startup_returns() {
        let Ok(binaries) = std::env::var("EO_X2T_BINARIES") else {
            panic!("EO_X2T_BINARIES is not set");
        };
        let binaries_dir = std::path::PathBuf::from(binaries);
        let font_root = std::env::temp_dir().join(format!("eo-real-x2t-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&font_root);
        std::fs::create_dir_all(&font_root).unwrap();
        temp_layout::set_font_sources(temp_layout::font_sources_text(
            &binaries_dir,
            &x2t_task::font_scan_dirs(&binaries_dir),
        ));
        assert!(temp_layout::current_font_generation(&font_root).is_none(), "the cache starts cold");

        let fonts = std::sync::Arc::new(fonts_state::FontsState::pending());
        let (root, dir) = (font_root.clone(), binaries_dir.clone());
        let started = Instant::now();
        let thread = fonts_state::start(
            fonts.clone(),
            false,
            move || run_font_generation(&root, "real-x2t", &dir).is_some(),
            |_| {},
        );
        let startup = started.elapsed();

        assert!(thread.is_some());
        assert_eq!(fonts.status(), fonts_state::FontsStatus::Pending);
        let status = fonts.wait_settled(Duration::from_secs(300));
        let build = started.elapsed();
        eprintln!("startup returned after {:?}, cache built after {:?}", startup, build);
        assert_eq!(status, fonts_state::FontsStatus::Ready);
        assert!(temp_layout::current_font_generation(&font_root).is_some());
        assert!(startup < build / 10, "startup {:?} vs build {:?}", startup, build);
        let _ = std::fs::remove_dir_all(&font_root);
    }
}

#[cfg(test)]
mod capability_tests {
    fn permissions() -> Vec<String> {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json"))
                .expect("capability JSON");
        capability["permissions"]
            .as_array()
            .expect("permission list")
            .iter()
            .filter_map(|permission| permission.as_str())
            .map(str::to_string)
            .collect()
    }

    // The file dialogs open in the backend (file_dialogs.rs).
    #[test]
    fn the_webview_has_no_open_or_save_dialog() {
        let permissions = permissions();
        for refused in ["dialog:default", "dialog:allow-open", "dialog:allow-save"] {
            assert!(!permissions.iter().any(|p| p == refused), "{refused}");
        }
    }

    // x2t runs through the shell plugin from Rust, which needs no permission.
    #[test]
    fn the_webview_has_no_shell_permission() {
        assert!(!permissions().iter().any(|p| p.starts_with("shell:")));
    }

    // Fullscreen goes through set_presentation_fullscreen (presentation.rs).
    #[test]
    fn the_webview_has_no_window_write_permission() {
        let permissions = permissions();
        for refused in ["core:window:allow-set-fullscreen", "core:window:allow-set-always-on-top"] {
            assert!(!permissions.iter().any(|p| p == refused), "{refused}");
        }
    }
}

#[cfg(test)]
mod csp_tests {
    fn csp() -> serde_json::Value {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        config["app"]["security"]["csp"].clone()
    }

    fn sources(directive: &str) -> Vec<String> {
        csp()[directive]
            .as_array()
            .unwrap_or_else(|| panic!("no {directive}"))
            .iter()
            .filter_map(|source| source.as_str())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn the_network_stays_out_of_reach() {
        for directive in [
            "default-src",
            "connect-src",
            "img-src",
            "font-src",
            "frame-src",
            "media-src",
        ] {
            for source in sources(directive) {
                assert!(source != "*", "{directive} {source}");
                assert!(!source.starts_with("https:"), "{directive} {source}");
                let local =
                    source == "http://ascdesktop.localhost" || source == "http://ipc.localhost";
                assert!(
                    !source.starts_with("http:") || local,
                    "{directive} {source}"
                );
            }
        }
    }

    // sdkjs compiles code at run time and the editors use inline styles.
    #[test]
    fn the_editor_keeps_eval_and_inline() {
        let scripts = sources("script-src");
        assert!(scripts.iter().any(|s| s == "'unsafe-eval'"));
        assert!(scripts.iter().any(|s| s == "'unsafe-inline'"));
        assert!(sources("style-src").iter().any(|s| s == "'unsafe-inline'"));
    }
}
