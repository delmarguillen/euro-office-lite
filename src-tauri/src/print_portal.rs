// Printing through org.freedesktop.portal.Print: the desktop shows its own
// print dialog and sends the PDF to the printer picked there. The app needs
// no access to CUPS, so it works the same installed and inside a Flatpak.
// Without that portal, org.freedesktop.portal.OpenURI opens the PDF viewer.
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
const OPEN_URI_INTERFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";

// How a dialog of the portal was closed.
#[derive(Debug, PartialEq)]
pub enum Dialog<Accepted> {
    Accepted(Accepted),
    Cancelled,
}

// What the print dialog was accepted with.
#[derive(Debug, PartialEq)]
pub struct PrintChoice {
    // Names the printer and the settings picked, for the Print that follows.
    token: u32,
    // The pages picked, when not all: the application sends only those. As
    // "0-2,4": counted from 0, both ends included.
    pub page_ranges: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    // The portal, or this interface of it, is not there: nothing was shown.
    Unavailable(String),
    // The portal was asked and could not do it.
    Failed(String),
}

// The code of a Response signal: 0 when the request was carried out. The
// other codes are a cancel (1) and "ended some other way" (2).
const CARRIED_OUT: u32 = 0;
const CANCELLED: u32 = 1;

// Shows the print dialog. `parent` names the window it opens over, empty for
// none. Blocks until the dialog is closed: call it from a worker thread.
pub fn show_print_dialog(title: &str, parent: &str) -> Result<Dialog<PrintChoice>, Failure> {
    let portal = Portal::connect()?;
    let arguments = |handle_token: &str| prepare_arguments(parent, title, handle_token);
    let (code, results) = portal
        .request(PRINT_INTERFACE, "PreparePrint", None, arguments)
        .map_err(Failure::Unavailable)?;
    // Older GTK portals answer 2, not 1, when the dialog is closed with
    // Escape: every close without an accept is a cancel.
    if code != CARRIED_OUT {
        return Ok(Dialog::Cancelled);
    }
    let choice = print_choice(&results)
        .ok_or_else(|| Failure::Failed("the print dialog gave no token".into()))?;
    Ok(Dialog::Accepted(choice))
}

// Prints `pdf` on the printer and with the settings of `choice`, without
// asking again. The KDE portal prints nothing without the token.
pub fn print(pdf: &Path, title: &str, parent: &str, choice: &PrintChoice) -> Result<(), Failure> {
    let portal = Portal::connect()?;
    let (descriptors, index) = descriptors_for(pdf).map_err(Failure::Failed)?;
    let arguments = print_arguments(parent, title, index, choice.token, &next_handle_token());
    // The Response to Print is not waited for, as GTK does not: the KDE
    // portal answers with a failure code when its print command succeeds.
    portal
        .call(PRINT_INTERFACE, "Print", Some(&descriptors), &arguments)
        .map_err(Failure::Failed)
}

// Opens `pdf` in the PDF viewer of the desktop and waits until the portal
// says whether it did. Cancelled is the "open with" dialog closed.
pub fn open_in_viewer(pdf: &Path, parent: &str) -> Result<Dialog<()>, Failure> {
    let portal = Portal::connect()?;
    let file = File::open(pdf).map_err(|e| Failure::Failed(e.to_string()))?;
    let descriptors = gio::UnixFDList::new();
    let index = descriptors
        .append(file.as_raw_fd())
        .map_err(|e| Failure::Failed(e.to_string()))?;
    let arguments = |handle_token: &str| open_file_arguments(parent, index, handle_token);
    let (code, _results) = portal
        .request(OPEN_URI_INTERFACE, "OpenFile", Some(&descriptors), arguments)
        .map_err(Failure::Unavailable)?;
    viewer_outcome(code)
}

// What the code of the Response to OpenFile means. A cancel is the user
// closing the dialog that asks which program to use, or the one that says
// there is none: nothing more to tell them.
fn viewer_outcome(code: u32) -> Result<Dialog<()>, Failure> {
    match code {
        CARRIED_OUT => Ok(Dialog::Accepted(())),
        CANCELLED => Ok(Dialog::Cancelled),
        _ => Err(Failure::Failed("the desktop could not open the PDF".into())),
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

struct Portal {
    connection: gio::DBusConnection,
}

impl Portal {
    fn connect() -> Result<Portal, Failure> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(|e| Failure::Unavailable(e.to_string()))?;
        Ok(Portal { connection })
    }

    // A method that answers twice: at once, with the path of a request, and
    // when the request ends, with a Response signal on that path. Returns the
    // code and the results of that signal. `arguments` builds the method's
    // arguments around the token that names the request.
    fn request(
        &self,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: impl Fn(&str) -> glib::Variant,
    ) -> Result<(u32, glib::Variant), String> {
        // The Response arrives in this context, on this thread.
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| self.request_in(&context, interface, method, descriptors, arguments))
            .map_err(|e| e.to_string())?
    }

    fn request_in(
        &self,
        context: &glib::MainContext,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: impl Fn(&str) -> glib::Variant,
    ) -> Result<(u32, glib::Variant), String> {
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
        let called = self.call(interface, method, descriptors, &arguments(&handle_token));
        if called.is_ok() {
            while pending.borrow().is_none() {
                context.iteration(true);
            }
        }
        self.connection.signal_unsubscribe(subscription);
        called?;
        let answered = pending.borrow_mut().take();
        answered.ok_or_else(|| "the portal sent no response".to_string())
    }

    // A method of the portal, with the files it hands over. A message rather
    // than call_with_unix_fd_list_sync: gio 0.18 panics there when the reply
    // carries no file descriptors.
    fn call(
        &self,
        interface: &str,
        method: &str,
        descriptors: Option<&gio::UnixFDList>,
        arguments: &glib::Variant,
    ) -> Result<(), String> {
        let message =
            gio::DBusMessage::new_method_call(Some(PORTAL_BUS), PORTAL_PATH, Some(interface), method);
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

// The code and the results of a Response signal, (ua{sv}). A signal of any
// other shape counts as not carried out, so the wait for it still ends.
fn response(parameters: &glib::Variant) -> (u32, glib::Variant) {
    if parameters.type_().as_str() != "(ua{sv})" {
        return (2, empty_dictionary());
    }
    let code = parameters.child_value(0).get::<u32>().unwrap_or(2);
    (code, parameters.child_value(1))
}

// An error reply means the portal, or the interface asked, is not there.
fn accepted(reply: &gio::DBusMessage) -> Result<(), String> {
    if reply.message_type() != gio::DBusMessageType::Error {
        return Ok(());
    }
    let name = reply.error_name();
    Err(name.map_or_else(|| "D-Bus error".to_string(), |name| name.to_string()))
}

// The token and the page ranges in the results of PreparePrint.
fn print_choice(results: &glib::Variant) -> Option<PrintChoice> {
    let results = glib::VariantDict::new(Some(results));
    let token = results.lookup::<u32>("token").ok().flatten()?;
    let settings = results.lookup_value("settings", None);
    let page_ranges = settings.as_ref().and_then(page_ranges_for_the_application);
    Some(PrintChoice { token, page_ranges })
}

// The ranges of "print-pages: ranges". The portals print the whole file they
// are given: the GTK and GNOME ones through GTK, which leaves the range to
// the application, and the KDE one through lpr, without the range. With
// "all", and with "current" and "selection", which these dialogs do not
// offer here, the whole document prints.
fn page_ranges_for_the_application(settings: &glib::Variant) -> Option<String> {
    let dictionary = glib::VariantDict::new(Some(settings));
    let setting = |key: &str| dictionary.lookup::<String>(key).ok().flatten();
    if setting("print-pages").as_deref() != Some("ranges") {
        return None;
    }
    setting("page-ranges").filter(|ranges| !ranges.trim().is_empty())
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

// (parent_window, fd, options). The viewer only reads the PDF, and the
// desktop opens its default one without asking which.
fn open_file_arguments(parent: &str, index: i32, handle_token: &str) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &handle_token.to_variant());
    options.insert_value("writable", &false.to_variant());
    options.insert_value("ask", &false.to_variant());
    glib::Variant::tuple_from_iter([
        parent.to_variant(),
        glib::variant::Handle(index).to_variant(),
        options.end(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(entries: &[(&str, &str)]) -> glib::Variant {
        let settings = glib::VariantDict::new(None);
        for (key, value) in entries {
            settings.insert_value(key, &value.to_variant());
        }
        settings.end()
    }

    // The settings a dialog was accepted with, as the results of PreparePrint.
    fn results(entries: &[(&str, &str)]) -> glib::Variant {
        let results = glib::VariantDict::new(None);
        results.insert_value("token", &7u32.to_variant());
        results.insert_value("settings", &settings(entries));
        results.end()
    }

    // Part of what xdg-desktop-portal-gtk 1.15.1 answers for "Pages: 2-3".
    const GTK_RANGE: &[(&str, &str)] = &[
        ("printer", "PDF"),
        ("print-pages", "ranges"),
        ("page-ranges", "1-2"),
        ("n-copies", "1"),
        ("collate", "false"),
        ("reverse", "false"),
    ];

    // What xdg-desktop-portal-kde 5.27.11 answers for "Pages from 2 to 3".
    const KDE_RANGE: &[(&str, &str)] = &[
        ("print-pages", "ranges"),
        ("page-ranges", "1-2"),
        ("n-copies", "1"),
        ("collate", "yes"),
        ("reverse", "no"),
        ("duplex", "simplex"),
        ("use-color", "yes"),
        ("resolution", "100"),
        ("number-up", "1"),
        ("number-up-layout", "lrtb"),
    ];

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
    fn a_response_gives_its_code_and_results() {
        let signal = glib::Variant::tuple_from_iter([0u32.to_variant(), results(&[])]);
        let (code, results) = response(&signal);
        assert_eq!(code, CARRIED_OUT);
        let results = glib::VariantDict::new(Some(&results));
        assert_eq!(results.lookup::<u32>("token").unwrap(), Some(7));
    }

    #[test]
    fn a_response_of_another_shape_is_not_carried_out() {
        let (code, _) = response(&"unexpected".to_variant());
        assert_ne!(code, CARRIED_OUT);
        assert_ne!(code, CANCELLED);
    }

    #[test]
    fn the_choice_carries_the_token_of_the_dialog() {
        let choice = print_choice(&results(&[("printer", "PDF")])).unwrap();
        assert_eq!(choice.token, 7);
        assert_eq!(choice.page_ranges, None);
    }

    #[test]
    fn results_without_a_token_are_no_choice() {
        assert_eq!(print_choice(&empty_dictionary()), None);
    }

    #[test]
    fn the_ranges_of_the_gtk_dialog_are_for_the_application() {
        let choice = print_choice(&results(GTK_RANGE)).unwrap();
        assert_eq!(choice.page_ranges.as_deref(), Some("1-2"));
    }

    #[test]
    fn the_ranges_of_the_kde_dialog_are_for_the_application() {
        let choice = print_choice(&results(KDE_RANGE)).unwrap();
        assert_eq!(choice.page_ranges.as_deref(), Some("1-2"));
    }

    #[test]
    fn ranges_only_count_when_the_dialog_asked_for_ranges() {
        let all = [("printer", "PDF"), ("print-pages", "all"), ("page-ranges", "1-2")];
        assert_eq!(print_choice(&results(&all)).unwrap().page_ranges, None);
        let none = [("printer", "PDF"), ("print-pages", "ranges"), ("page-ranges", " ")];
        assert_eq!(print_choice(&results(&none)).unwrap().page_ranges, None);
        let missing = [("printer", "PDF"), ("print-pages", "ranges")];
        assert_eq!(print_choice(&results(&missing)).unwrap().page_ranges, None);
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

    #[test]
    fn a_viewer_the_desktop_could_not_open_is_a_failure() {
        assert_eq!(viewer_outcome(0), Ok(Dialog::Accepted(())));
        assert_eq!(viewer_outcome(1), Ok(Dialog::Cancelled));
        assert!(matches!(viewer_outcome(2), Err(Failure::Failed(_))));
    }

    #[test]
    fn open_file_has_the_signature_of_the_portal() {
        let arguments = open_file_arguments("wayland:abc", 0, "eurooffice_7_2");
        assert_eq!(arguments.type_().as_str(), "(sha{sv})");
        assert_eq!(arguments.child_value(0).str(), Some("wayland:abc"));
        let options = glib::VariantDict::new(Some(&arguments.child_value(2)));
        assert_eq!(options.lookup::<bool>("writable").unwrap(), Some(false));
        assert_eq!(options.lookup::<bool>("ask").unwrap(), Some(false));
    }
}
