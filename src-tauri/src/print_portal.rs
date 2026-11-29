// Printing through org.freedesktop.portal.Print: the desktop shows its own
// print dialog and sends the PDF to the printer picked there. The app needs
// no access to CUPS, so it works the same installed and inside a Flatpak.
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PRINT_INTERFACE: &str = "org.freedesktop.portal.Print";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Printed,
    Cancelled,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    // No print dialog was shown: the caller can still open the PDF viewer.
    Unavailable(String),
    // The dialog was accepted and the document could not be handed over.
    Failed(String),
}

// The code of a Response signal: 0 when the request was carried out. The
// other codes are a cancel (1) and "ended some other way" (2), which is what
// older GTK portals answer when the dialog is closed with Escape.
fn carried_out(code: u32) -> bool {
    code == 0
}

// Shows the print dialog and prints `pdf` on the printer chosen in it.
// `parent` names the window the dialog opens over, empty for none.
// Blocks until the dialog is closed: call it from a worker thread.
pub fn print_pdf(pdf: &Path, title: &str, parent: &str) -> Result<Outcome, Failure> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| Failure::Unavailable(e.to_string()))?;
    // The Response signals arrive in this context, on this thread.
    let context = glib::MainContext::new();
    let portal = Portal { connection: &connection, context: &context, title, parent };
    context
        .with_thread_default(|| portal.print(pdf))
        .map_err(|e| Failure::Unavailable(e.to_string()))?
}

struct Portal<'a> {
    connection: &'a gio::DBusConnection,
    context: &'a glib::MainContext,
    title: &'a str,
    parent: &'a str,
}

impl Portal<'_> {
    // PreparePrint shows the dialog and answers with a token for the settings
    // chosen in it. Print with that token sends the file without asking again.
    // The KDE portal prints nothing without the token.
    fn print(&self, pdf: &Path) -> Result<Outcome, Failure> {
        let (code, results) = self.prepare().map_err(Failure::Unavailable)?;
        if !carried_out(code) {
            return Ok(Outcome::Cancelled);
        }
        let print_token = glib::VariantDict::new(Some(&results))
            .lookup::<u32>("token")
            .ok()
            .flatten()
            .ok_or_else(|| Failure::Failed("the print dialog gave no token".into()))?;
        let (descriptors, index) = descriptors_for(pdf).map_err(Failure::Failed)?;
        let arguments =
            print_arguments(self.parent, self.title, index, print_token, &next_handle_token());
        // The Response to Print is not waited for, as GTK does not: the KDE
        // portal answers with a failure code when its print command succeeds.
        self.call("Print", Some(&descriptors), &arguments)
            .map_err(Failure::Failed)?;
        Ok(Outcome::Printed)
    }

    // PreparePrint returns at once; how the dialog ended comes later, as a
    // Response signal on the object path of the request.
    fn prepare(&self) -> Result<(u32, glib::Variant), String> {
        let handle_token = next_handle_token();
        let unique_name = self.connection.unique_name().ok_or("not connected to the session bus")?;
        let path = request_path(&unique_name, &handle_token);

        // Subscribed before the call, so a fast answer is not missed.
        let pending = Rc::new(RefCell::new(None));
        let received = pending.clone();
        let subscription = self.connection.signal_subscribe(
            Some(PORTAL_BUS),
            Some(REQUEST_INTERFACE),
            Some("Response"),
            Some(&path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                *received.borrow_mut() = Some(response(parameters));
            },
        );
        let arguments = prepare_arguments(self.parent, self.title, &handle_token);
        let called = self.call("PreparePrint", None, &arguments);
        if called.is_ok() {
            while pending.borrow().is_none() {
                self.context.iteration(true);
            }
        }
        self.connection.signal_unsubscribe(subscription);
        called?;
        let answered = pending.borrow_mut().take();
        answered.ok_or_else(|| "the portal sent no response".to_string())
    }

    // A method of the Print interface, with the files it hands over. A message
    // rather than call_with_unix_fd_list_sync: gio 0.18 panics there when the
    // reply carries no file descriptors.
    fn call(
        &self,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: &glib::Variant,
    ) -> Result<(), String> {
        let message = gio::DBusMessage::new_method_call(
            Some(PORTAL_BUS),
            PORTAL_PATH,
            Some(PRINT_INTERFACE),
            method,
        );
        message.set_body(arguments);
        message.set_unix_fd_list(descriptors);
        let (reply, _serial) = self
            .connection
            .send_message_with_reply_sync(
                &message,
                gio::DBusSendMessageFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .map_err(|e| e.to_string())?;
        accepted(&reply)
    }
}

// The files handed over with Print, and which of them is the document.
// xdg-desktop-portal-gtk closes file descriptor 0 when it removes the dialog
// of PreparePrint; in a portal with 0 free, the first file of a message that
// arrives before that gets that number and is closed with it. The document
// goes second, behind another handle to the same PDF.
fn descriptors_for(pdf: &Path) -> Result<(gio::UnixFDList, i32), String> {
    let descriptors = gio::UnixFDList::new();
    let mut index = 0;
    for _ in 0..2 {
        let file = File::open(pdf).map_err(|e| e.to_string())?;
        // The list keeps its own duplicate; `file` closes here.
        index = descriptors.append(file.as_raw_fd()).map_err(|e| e.to_string())?;
    }
    Ok((descriptors, index))
}

// The code and the results of a Response signal, (ua{sv}). A signal of any
// other shape counts as not carried out, so the wait for it still ends.
fn response(parameters: &glib::Variant) -> (u32, glib::Variant) {
    if parameters.type_().as_str() != "(ua{sv})" {
        return (2, empty_dictionary());
    }
    let code = parameters.child_value(0).get::<u32>().unwrap_or(2);
    (code, parameters.child_value(1))
}

// An error reply means the portal, or its Print interface, is not there.
fn accepted(reply: &gio::DBusMessage) -> Result<(), String> {
    if reply.message_type() != gio::DBusMessageType::Error {
        return Ok(());
    }
    let name = reply.error_name();
    Err(name.map_or_else(|| "D-Bus error".to_string(), |name| name.to_string()))
}

// Each request gets its own token, which names its object path.
fn next_handle_token() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("eurooffice_{}_{}", std::process::id(), count)
}

// Where the portal answers a request: the caller's bus name without its
// colon and with underscores for dots, then the token.
fn request_path(unique_name: &str, handle_token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("{}/request/{}/{}", PORTAL_PATH, sender, handle_token)
}

fn empty_dictionary() -> glib::Variant {
    glib::VariantDict::new(None).end()
}

// (parent_window, title, settings, page_setup, options). The app only has a
// PDF to hand over, so that is the only format offered for printing to a file.
fn prepare_arguments(parent: &str, title: &str, handle_token: &str) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("supported_output_file_formats", &vec!["pdf"].to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        title.to_variant(),
        empty_dictionary(),
        empty_dictionary(),
        options.end(),
    ])
}

// (parent_window, title, fd, options).
fn print_arguments(
    parent: &str,
    title: &str,
    index: i32,
    print_token: u32,
    handle_token: &str,
) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("token", &print_token.to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        title.to_variant(),
        glib::variant::Handle(index).to_variant(),
        options.end(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_path_follows_the_portal_rule() {
        assert_eq!(
            request_path(":1.42", "eurooffice_7_0"),
            "/org/freedesktop/portal/desktop/request/1_42/eurooffice_7_0"
        );
    }

    #[test]
    fn handle_tokens_do_not_repeat() {
        assert_ne!(next_handle_token(), next_handle_token());
    }

    #[test]
    fn only_the_code_zero_is_a_request_carried_out() {
        assert!(carried_out(0));
        assert!(!carried_out(1));
        assert!(!carried_out(2));
    }

    #[test]
    fn a_response_gives_its_code_and_results() {
        let results = glib::VariantDict::new(None);
        results.insert_value("token", &7u32.to_variant());
        let signal = glib::Variant::tuple_from_iter([0u32.to_variant(), results.end()]);
        let (code, results) = response(&signal);
        assert_eq!(code, 0);
        let results = glib::VariantDict::new(Some(&results));
        assert_eq!(results.lookup::<u32>("token").unwrap(), Some(7));
    }

    #[test]
    fn a_response_of_another_shape_is_not_carried_out() {
        let (code, _) = response(&"unexpected".to_variant());
        assert!(!carried_out(code));
    }

    #[test]
    fn the_document_is_not_the_first_file_handed_over() {
        let pdf = std::env::temp_dir().join(format!("eo-print-portal-{}.pdf", std::process::id()));
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let (descriptors, index) = descriptors_for(&pdf).unwrap();
        std::fs::remove_file(&pdf).unwrap();
        assert_eq!(descriptors.length(), 2);
        assert_eq!(index, 1);
    }

    #[test]
    fn prepare_print_has_the_signature_of_the_portal() {
        let arguments = prepare_arguments("x11:2a", "report.docx", "eurooffice_7_0");
        assert_eq!(arguments.type_().as_str(), "(ssa{sv}a{sv}a{sv})");
        assert_eq!(arguments.child_value(0).str(), Some("x11:2a"));
        let options = glib::VariantDict::new(Some(&arguments.child_value(4)));
        assert_eq!(
            options.lookup::<Vec<String>>("supported_output_file_formats").unwrap(),
            Some(vec!["pdf".to_string()])
        );
    }

    #[test]
    fn print_carries_the_file_and_the_token_of_the_dialog() {
        let arguments = print_arguments("", "report.docx", 1, 99, "eurooffice_7_1");
        assert_eq!(arguments.type_().as_str(), "(ssha{sv})");
        let file = arguments.child_value(2).get::<glib::variant::Handle>();
        assert_eq!(file.map(|handle| handle.0), Some(1));
        let options = glib::VariantDict::new(Some(&arguments.child_value(3)));
        assert_eq!(options.lookup::<u32>("token").unwrap(), Some(99));
        assert_eq!(
            options.lookup::<String>("handle_token").unwrap(),
            Some("eurooffice_7_1".to_string())
        );
    }
}
