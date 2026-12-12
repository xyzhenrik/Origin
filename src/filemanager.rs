//! The `org.freedesktop.FileManager1` service on the session bus, which
//! browsers and other programs call for "Show in folder". Whoever owns the
//! name opens the folder, so while Origin runs it is Origin and not Dolphin.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use dbus::blocking::Connection;
use dbus::{Message, MessageType};
use eframe::egui;

const NAME: &str = "org.freedesktop.FileManager1";
const INTERFACE: &str = "org.freedesktop.FileManager1";

const INTROSPECTION: &str = r#"<node>
  <interface name="org.freedesktop.FileManager1">
    <method name="ShowFolders"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
    <method name="ShowItems"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
    <method name="ShowItemProperties"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
  </interface>
</node>"#;

/// What a program asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// Open these folders.
    Folders(Vec<PathBuf>),
    /// Open the folder of each item and select the item.
    Items(Vec<PathBuf>),
    /// Show the properties of these items.
    Properties(Vec<PathBuf>),
}

/// Starts the service on a background thread. `None` if there is no session
/// bus, or another program (Dolphin, say) already has the name.
pub fn start(ctx: &egui::Context) -> Option<Receiver<Request>> {
    let connection = Connection::new_session().ok()?;
    // Never queue behind the current owner: it would take over unexpectedly.
    connection.request_name(NAME, false, false, true).ok()?;
    let (sender, receiver) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || loop {
        let message = match connection
            .channel()
            .blocking_pop_message(Duration::from_secs(1))
        {
            Ok(Some(message)) => message,
            Ok(None) => continue,
            Err(_) => return,
        };
        if message.msg_type() != MessageType::MethodCall {
            continue;
        }
        let (reply, request) = answer(&message);
        if connection.channel().send(reply).is_err() {
            return;
        }
        if let Some(request) = request {
            if sender.send(request).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    Some(receiver)
}

/// The reply to a call, and what it asks the window to do.
fn answer(message: &Message) -> (Message, Option<Request>) {
    let interface = message
        .interface()
        .map(|i| i.to_string())
        .unwrap_or_default();
    let member = message.member().map(|m| m.to_string()).unwrap_or_default();
    match (interface.as_str(), member.as_str()) {
        (INTERFACE, "ShowFolders" | "ShowItems" | "ShowItemProperties") => {
            let Ok((uris, _startup)) = message.read2::<Vec<String>, String>() else {
                return (invalid(message), None);
            };
            let paths = paths_of(&uris);
            let request = match member.as_str() {
                "ShowFolders" => Request::Folders(paths),
                "ShowItems" => Request::Items(paths),
                _ => Request::Properties(paths),
            };
            (message.method_return(), Some(request))
        }
        ("org.freedesktop.DBus.Introspectable", "Introspect") => {
            (message.method_return().append1(INTROSPECTION), None)
        }
        ("org.freedesktop.DBus.Peer", "Ping") => (message.method_return(), None),
        _ => (
            message.error(
                &"org.freedesktop.DBus.Error.UnknownMethod".into(),
                c"Origin does not know this call",
            ),
            None,
        ),
    }
}

fn invalid(message: &Message) -> Message {
    message.error(
        &"org.freedesktop.DBus.Error.InvalidArgs".into(),
        c"Expected an array of URIs and a string",
    )
}

/// `file://` addresses to paths; anything else is ignored.
fn paths_of(uris: &[String]) -> Vec<PathBuf> {
    uris.iter()
        .flat_map(|uri| crate::system::paths_from_uris(uri))
        .filter(|p| p.is_absolute())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_paths() {
        let uris = [
            "file:///home/u/My%20Docs/a.txt".to_string(),
            "http://x/y".into(),
        ];
        assert_eq!(paths_of(&uris), [PathBuf::from("/home/u/My Docs/a.txt")]);
    }
}
