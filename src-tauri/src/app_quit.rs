// Quitting the app (Cmd+Q, the app menu's Quit) goes through the same
// unsaved-changes confirmation as closing the window. On macOS the stock Quit
// item calls NSApp terminate:, which ends the process without any event the
// app can prevent, so the menu is rebuilt with a Quit item of our own.

use tauri::menu::MenuEvent;
use tauri::{AppHandle, Emitter, Manager};

use crate::file_ops::AppState;

pub const QUIT_MENU_ID: &str = "app-quit";

#[derive(Debug, PartialEq, Eq)]
pub enum QuitAction {
    Confirm,
    Exit,
}

pub fn quit_action(modified: bool) -> QuitAction {
    if modified {
        return QuitAction::Confirm;
    }
    QuitAction::Exit
}

pub fn is_quit_item(id: &str) -> bool {
    id == QUIT_MENU_ID
}

// Confirming ends in force_close, which exits without asking again; exit()
// never comes back here, so there is no loop.
pub fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    if !is_quit_item(event.id().as_ref()) {
        return;
    }
    let modified = has_unsaved_changes(&app.state::<AppState>());
    match quit_action(modified) {
        QuitAction::Confirm => {
            let _ = app.emit("confirm-close", ());
        }
        QuitAction::Exit => quit_after_restore(app),
    }
}

// What every exit asks: closing the window, Quit, the slideshow's Quit and
// on_exit. sdkjs reports the document as saved when a save, a save as or an
// export begins, so any of them still running counts as unsaved; undoing back
// to the saved state, with none running, does not. sdkjs sends no such report
// for a print, which the page counts with them all the same (bridge.js,
// Print). The page applies the same rule (bridge.js, _eoHasUnsavedChanges).
// A write of the Markdown file still running counts too, whatever the page
// reports: the page that began it may be gone (markdown.rs, RunningWrites).
pub fn has_unsaved_changes(state: &AppState) -> bool {
    let modified = *state.modified.lock().unwrap();
    let saving = !state.saves_pending.lock().unwrap().is_empty();
    modified || saving || state.markdown_writes.any()
}

// The modified flag a page reports (set_document_modified). A Markdown page
// reloaded with a recovery copy sends the number its reload gave it, any other
// page none. A report from a page the window no longer shows is dropped: the
// page before a reload may have a report handled after the new page's, with
// the text it showed in the recovery copy alone. False when dropped.
pub fn report_modified(state: &AppState, modified: bool, page: Option<u64>) -> bool {
    let reloads = state.markdown_reloads.lock().unwrap();
    if !reloads.shows(page) {
        return false;
    }
    *state.modified.lock().unwrap() = modified;
    true
}

// A picker, write or print can outlive its document or page. The backend
// issues the ID, never the webview. Clearing the set never reuses IDs, so
// an old or duplicate completion cannot release a newer operation.
pub fn begin_save(state: &AppState) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_SAVE: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_SAVE.fetch_add(1, Ordering::Relaxed);
    state.saves_pending.lock().unwrap().insert(id);
    id
}

pub fn end_save(state: &AppState, id: u64) {
    state.saves_pending.lock().unwrap().remove(&id);
}

// The Markdown page was reloaded: the saves the page before it began and
// never ended are not the new page's to end. They stay counted until the new
// page has reported its own modified flag (markdown.rs,
// end_saves_before_reload): until then the text on screen before the reload
// may be in the recovery copy alone, with `modified` still false. A write of
// theirs still running is counted by the backend itself (markdown.rs,
// RunningWrites).
pub fn forget_page_saves(state: &AppState) {
    state.saves_pending.lock().unwrap().clear();
}

// A document was just opened or created. A save of the previous one that
// never ended (its page reloaded mid-save) must not keep it counted as unsaved,
// and no page of a reload before it ends the saves of this one.
pub fn mark_document_clean(state: &AppState) {
    *state.modified.lock().unwrap() = false;
    state.saves_pending.lock().unwrap().clear();
    state.markdown_reloads.lock().unwrap().end();
}

// An exit the user confirmed: there were no changes, or they chose to discard
// them. Clearing the flags is what tells on_exit to delete the recovery folder.
pub fn mark_exit_confirmed(state: &AppState) {
    *state.modified.lock().unwrap() = false;
    state.saves_pending.lock().unwrap().clear();
}

// The only exit(0) of the app: every confirmed exit goes through here.
pub fn exit_confirmed(app: &AppHandle) {
    mark_exit_confirmed(&app.state::<AppState>());
    app.exit(0);
}

// An exit nobody confirmed still has unsaved changes: on macOS, Quit from the
// Dock, logging out and shutting down end the process without asking (tao does
// not implement applicationShouldTerminate:). Their recovery folder stays, so
// the next start offers it.
pub fn discard_recovery_on_exit(modified: bool) -> bool {
    !modified
}

// The document's images are in the instance folder (media/), and a kept
// recovery folder is recovered with them, so the instance folder stays with it.
// The OS drops its lock when the process ends; the next start's sweep keeps it
// while a recovery folder cites it (temp_layout::sweep_dead_instances).
pub fn remove_instance_on_exit(recovery_discarded: bool) -> bool {
    recovery_discarded
}

// RunEvent::Exit: the one point every exit that runs the event loop's end
// passes through. A killed process never gets here; its folder stays too.
pub fn on_exit(state: &AppState) {
    let modified = has_unsaved_changes(state);
    let discard = discard_recovery_on_exit(modified);
    crate::recovery::end_session(state, discard);
    if !remove_instance_on_exit(discard) {
        return;
    }
    state.instance.end();
}

// The slideshow window is restored first so the window-state plugin saves its
// normal size on RunEvent::Exit. A quit checks for changes again once
// restored; a discard does not.
fn quit_after_restore(app: &AppHandle) {
    let Some(window) = app.get_webview_window(crate::window_state::MAIN_WINDOW) else {
        exit_confirmed(app);
        return;
    };
    let state = app.state::<crate::presentation::PresentationState>();
    crate::presentation::quit_when_restored(&window, &state);
}

pub fn discard_after_restore(app: &AppHandle) {
    let Some(window) = app.get_webview_window(crate::window_state::MAIN_WINDOW) else {
        exit_confirmed(app);
        return;
    };
    let state = app.state::<crate::presentation::PresentationState>();
    crate::presentation::discard_when_restored(&window, &state);
}

// Tauri's default macOS menu with its last app-menu item (the stock Quit)
// swapped for ours.
#[cfg(target_os = "macos")]
pub fn macos_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem};

    let menu = Menu::default(app)?;
    let Some(first) = menu.items()?.into_iter().next() else {
        return Ok(menu);
    };
    let Some(app_menu) = first.as_submenu() else {
        return Ok(menu);
    };
    let last = app_menu.items()?.len().saturating_sub(1);
    app_menu.remove_at(last)?;
    let label = format!("Quit {}", app.package_info().name);
    let quit = MenuItem::with_id(app, QUIT_MENU_ID, label, true, Some("CmdOrCtrl+Q"))?;
    app_menu.append(&quit)?;
    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_ops::{test_state, test_state_for};
    use crate::recovery::{
        changes_path, copy_recovered_images, read_doc_info, referenced_instances, scan_candidates,
        write_changes_file, write_doc_info, DocInfo, RecoverySession,
    };
    use crate::temp_layout::{
        begin_instance, is_locked, sweep_dead_instances, take_lock, unlocked_instance,
        MIN_SWEEP_AGE_MS,
    };
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "eo-app-quit-test-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    // A live session the way recovery_begin and save_changes leave it: the
    // opened document, its doc.info naming this instance, one change past the
    // last save and the lock held.
    fn live_session(state: &AppState, recover_root: &Path) -> PathBuf {
        let dir = recover_root.join("1000-1");
        std::fs::create_dir_all(dir.join("changes")).unwrap();
        std::fs::write(dir.join("Editor.bin"), b"DOCY;v10").unwrap();
        let info = DocInfo {
            path: None,
            format: None,
            name: "a.docx".to_string(),
            doc_type: "word".to_string(),
            app_version: String::new(),
            saved_count: 0,
            created_ms: now_ms(),
            instance: Some(state.instance.id.clone()),
            source: None,
            save_ext: None,
        };
        write_doc_info(&dir, &info).unwrap();
        let entries = write_changes_file(&changes_path(&dir), &["AAAA".to_string()]).unwrap();
        let lock = take_lock(&dir.join("rec.lock")).unwrap();
        *state.recovery.lock().unwrap() = Some(RecoverySession {
            dir: dir.clone(),
            _lock: lock,
            base: 0,
            entries,
            saved_count: 0,
            capped: false,
            markdown: false,
        });
        dir
    }

    const IMAGE_NAME: &str = "image1.png";

    // An image inserted into the open document, where copy-to-media puts it.
    fn insert_image(state: &AppState) -> PathBuf {
        let media = state.temp_dir.join("media");
        std::fs::create_dir_all(&media).unwrap();
        let image = media.join(IMAGE_NAME);
        std::fs::write(&image, b"\x89PNG").unwrap();
        image
    }

    #[test]
    fn an_exit_with_changes_keeps_the_recovery_folder() {
        assert!(!discard_recovery_on_exit(true));
    }

    #[test]
    fn an_exit_without_changes_deletes_the_recovery_folder() {
        assert!(discard_recovery_on_exit(false));
    }

    #[test]
    fn a_discarded_recovery_removes_the_instance_folder() {
        assert!(remove_instance_on_exit(true));
    }

    #[test]
    fn a_kept_recovery_keeps_the_instance_folder() {
        assert!(!remove_instance_on_exit(false));
    }

    #[test]
    fn an_exit_with_changes_keeps_the_instance_folder_and_its_images() {
        let root = scratch("instance-kept");
        let state = test_state(&root);
        live_session(&state, &root.join("recover"));
        let image = insert_image(&state);
        *state.modified.lock().unwrap() = true;

        on_exit(&state);

        assert!(image.exists());
    }

    #[test]
    fn an_exit_without_changes_removes_the_instance_folder() {
        let root = scratch("instance-removed");
        let state = test_state(&root);
        live_session(&state, &root.join("recover"));
        insert_image(&state);

        on_exit(&state);

        assert!(!state.instance.dir.exists());
    }

    // The next start: the exited instance is dead, and the sweep keeps its
    // folder while a recovery folder cites it. Recovering rewrites the
    // citation to the new instance and discarding removes the recovery
    // folder; either way nothing cites it any more and the sweep removes it.
    #[test]
    fn the_sweep_keeps_the_instance_folder_while_a_recovery_folder_cites_it() {
        let root = scratch("sweep");
        let recover_root = root.join("recover");
        let created_ms = 1_000;
        let state = test_state_for(&root, begin_instance(&root, created_ms, 1).unwrap());
        let instance_dir = state.instance.dir.clone();
        let recovery_dir = live_session(&state, &recover_root);
        *state.modified.lock().unwrap() = true;
        on_exit(&state);
        // The process ends: the instance lock goes with it.
        drop(state);
        let next_start_ms = created_ms + MIN_SWEEP_AGE_MS;

        let cited = referenced_instances(&recover_root);
        sweep_dead_instances(&root, next_start_ms, &cited, is_locked);
        assert!(instance_dir.exists());

        std::fs::remove_dir_all(&recovery_dir).unwrap();
        let cited = referenced_instances(&recover_root);
        sweep_dead_instances(&root, next_start_ms, &cited, is_locked);
        assert!(!instance_dir.exists());
    }

    // The next start recovers the folder: the images come from the instance
    // folder the exit kept, the way recovery_load copies them.
    #[test]
    fn a_recovery_after_an_exit_with_changes_gets_the_images() {
        let root = scratch("images");
        let exited = test_state(&root);
        let recovery_dir = live_session(&exited, &root.join("recover"));
        insert_image(&exited);
        *exited.modified.lock().unwrap() = true;
        on_exit(&exited);
        drop(exited);

        let next = test_state_for(&root, unlocked_instance(&root, 2, std::process::id()));
        let info = read_doc_info(&recovery_dir);
        let copied = copy_recovered_images(&next, info.as_ref()).unwrap();

        assert!(copied >= 1);
        assert!(next.temp_dir.join("media").join(IMAGE_NAME).exists());
    }

    // The order sdkjs follows: a change, then the "saved" report as the save
    // begins, while the save is still running (set_save_pending).
    fn begin_save_after_a_change(state: &AppState) -> u64 {
        *state.modified.lock().unwrap() = true;
        let save = begin_save(state);
        *state.modified.lock().unwrap() = false;
        save
    }

    #[test]
    fn an_exit_during_a_save_keeps_the_recovery_and_instance_folders() {
        let root = scratch("during-save");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        let image = insert_image(&state);
        begin_save_after_a_change(&state);

        on_exit(&state);

        assert!(dir.exists());
        assert!(image.exists());
    }

    #[test]
    fn a_save_running_asks_before_quitting() {
        let state = test_state(&scratch("during-save-quit"));
        begin_save_after_a_change(&state);
        assert_eq!(
            quit_action(has_unsaved_changes(&state)),
            QuitAction::Confirm
        );
    }

    // Save A begins, the user edits and begins save B, and A ends: the edit
    // is in no file while B runs.
    #[test]
    fn a_save_ending_while_another_runs_asks_before_quitting() {
        let state = test_state(&scratch("overlapping-saves-quit"));
        let first = begin_save_after_a_change(&state);
        begin_save_after_a_change(&state);

        end_save(&state, first);

        assert_eq!(
            quit_action(has_unsaved_changes(&state)),
            QuitAction::Confirm
        );
    }

    #[test]
    fn an_exit_with_one_save_ended_and_another_running_keeps_the_recovery_folder() {
        let root = scratch("overlapping-saves-exit");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        let first = begin_save_after_a_change(&state);
        begin_save_after_a_change(&state);

        end_save(&state, first);
        on_exit(&state);

        assert!(dir.exists());
    }

    #[test]
    fn two_saves_that_both_ended_leave_nothing_unsaved() {
        let state = test_state(&scratch("overlapping-saves-ended"));
        let first = begin_save_after_a_change(&state);
        let second = begin_save_after_a_change(&state);

        end_save(&state, first);
        end_save(&state, second);

        assert!(!has_unsaved_changes(&state));
    }

    #[test]
    fn a_change_made_while_a_save_ran_is_unsaved_once_it_ends() {
        let state = test_state(&scratch("change-during-save"));
        let save = begin_save_after_a_change(&state);
        *state.modified.lock().unwrap() = true;

        end_save(&state, save);

        assert!(has_unsaved_changes(&state));
    }

    #[test]
    fn stale_completion_cannot_release_a_new_documents_save() {
        let state = test_state(&scratch("save-identity"));
        let a = begin_save(&state);
        mark_document_clean(&state);
        let b = begin_save(&state);
        end_save(&state, a);
        assert_eq!(quit_action(has_unsaved_changes(&state)), QuitAction::Confirm);
        end_save(&state, b);
        assert!(!has_unsaved_changes(&state));

        let next = begin_save(&state);
        end_save(&state, b);
        assert!(has_unsaved_changes(&state));
        end_save(&state, next);
        assert!(!has_unsaved_changes(&state));
    }

    #[test]
    fn a_save_ending_after_its_document_was_replaced_counts_nothing() {
        let state = test_state(&scratch("save-ended-late"));
        let save = begin_save_after_a_change(&state);
        mark_document_clean(&state);

        end_save(&state, save);
        begin_save_after_a_change(&state);

        assert!(has_unsaved_changes(&state));
    }

    #[test]
    fn a_markdown_write_still_running_asks_before_quitting() {
        let state = test_state(&scratch("markdown-write-quit"));
        let write = state.markdown_writes.begin();
        assert_eq!(
            quit_action(has_unsaved_changes(&state)),
            QuitAction::Confirm
        );

        drop(write);

        assert!(!has_unsaved_changes(&state));
    }

    // The page that began the save was reloaded while the file was written,
    // and the new page reported: the write is still running.
    #[test]
    fn a_reloaded_page_starts_with_no_save_of_its_own_and_the_write_still_counts() {
        let state = test_state(&scratch("reload-during-write"));
        begin_save_after_a_change(&state);
        let write = state.markdown_writes.begin();

        forget_page_saves(&state);

        assert!(state.saves_pending.lock().unwrap().is_empty());
        assert!(has_unsaved_changes(&state));
        drop(write);
        assert!(!has_unsaved_changes(&state));
    }

    #[test]
    fn an_exit_during_a_markdown_write_keeps_the_recovery_folder() {
        let root = scratch("exit-during-markdown-write");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        let _write = state.markdown_writes.begin();

        mark_exit_confirmed(&state);
        on_exit(&state);

        assert!(dir.exists());
    }

    #[test]
    fn an_exit_after_a_finished_save_deletes_the_recovery_and_instance_folders() {
        let root = scratch("after-save");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        insert_image(&state);
        let save = begin_save_after_a_change(&state);

        end_save(&state, save);
        on_exit(&state);

        assert!(!dir.exists());
        assert!(!state.instance.dir.exists());
    }

    #[test]
    fn an_exit_confirmed_during_a_save_deletes_the_recovery_and_instance_folders() {
        let root = scratch("confirmed-during-save");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        insert_image(&state);
        begin_save_after_a_change(&state);

        mark_exit_confirmed(&state);
        on_exit(&state);

        assert!(!dir.exists());
        assert!(!state.instance.dir.exists());
    }

    #[test]
    fn opening_a_document_ends_a_save_that_never_finished() {
        let state = test_state(&scratch("open-after-save"));
        begin_save_after_a_change(&state);

        mark_document_clean(&state);

        assert!(!has_unsaved_changes(&state));
    }

    #[test]
    fn undoing_back_to_the_saved_state_leaves_nothing_unsaved() {
        let state = test_state(&scratch("undo"));
        *state.modified.lock().unwrap() = true;
        *state.modified.lock().unwrap() = false;
        assert!(!has_unsaved_changes(&state));
    }

    #[test]
    fn a_confirmed_exit_clears_the_modified_flag() {
        let state = test_state(&scratch("confirmed-flag"));
        *state.modified.lock().unwrap() = true;
        mark_exit_confirmed(&state);
        assert!(!*state.modified.lock().unwrap());
    }

    #[test]
    fn an_unconfirmed_exit_leaves_a_folder_the_next_start_offers() {
        let root = scratch("unconfirmed");
        let recover_root = root.join("recover");
        let state = test_state(&root);
        let dir = live_session(&state, &recover_root);
        *state.modified.lock().unwrap() = true;

        on_exit(&state);

        assert!(dir.exists());
        let candidates = scan_candidates(&recover_root, now_ms(), |path| is_locked(path));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].changes, 1);
    }

    #[test]
    fn a_confirmed_exit_deletes_the_recovery_folder() {
        let root = scratch("confirmed");
        let state = test_state(&root);
        let dir = live_session(&state, &root.join("recover"));
        *state.modified.lock().unwrap() = true;

        mark_exit_confirmed(&state);
        on_exit(&state);

        assert!(!dir.exists());
    }

    // force_close, the menu's Quit and anything added later must clear the
    // flag before exiting, so none of them may call exit() on its own.
    #[test]
    fn exit_confirmed_holds_the_only_exit_call() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files_with_exit = Vec::new();
        for entry in std::fs::read_dir(&src).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // Every module keeps its tests at the end: this one's needle is
            // not a call.
            let code = text.split("#[cfg(test)]").next().unwrap();
            let calls = code.matches(".exit(").count();
            if calls > 0 {
                let name = entry.file_name().to_string_lossy().to_string();
                files_with_exit.push((name, calls));
            }
        }
        assert_eq!(files_with_exit, vec![("app_quit.rs".to_string(), 1)]);
    }

    #[test]
    fn modified_document_asks_before_quitting() {
        assert_eq!(quit_action(true), QuitAction::Confirm);
    }

    #[test]
    fn unmodified_document_quits_at_once() {
        assert_eq!(quit_action(false), QuitAction::Exit);
    }

    #[test]
    fn only_our_quit_item_is_handled() {
        assert!(is_quit_item(QUIT_MENU_ID));
        assert!(!is_quit_item("quit"));
        assert!(!is_quit_item(""));
    }
}
