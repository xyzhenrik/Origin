//! Origin as the file chooser of the desktop: the `org.freedesktop.impl.portal`
//! backend that browsers and other programs reach through xdg-desktop-portal.
//!
//! `origin --portal-service` runs without a window. For every request it starts
//! `origin --pick …`, which shows the chooser and prints the result. If that
//! fails, the call is handed to the KDE backend, so a dialog always appears.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dbus::arg::{prop_cast, PropMap, RefArg, Variant};
use dbus::channel::{BusType, Channel};
use dbus::{Message, MessageType};

const NAME: &str = "org.freedesktop.impl.portal.desktop.origin";
const KDE: &str = "org.freedesktop.impl.portal.desktop.kde";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
/// The service ends when it has been idle this long; D-Bus starts it again.
const IDLE: Duration = Duration::from_secs(60);

const INTROSPECTION: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.FileChooser">
    <method name="OpenFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
    <method name="SaveFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;

type Running = Arc<Mutex<HashMap<String, Arc<Mutex<Child>>>>>;

/// What the chooser window is asked to do, as command line arguments.
#[derive(Debug, Default, PartialEq)]
pub struct Spec {
    pub save: bool,
    pub multiple: bool,
    pub directory: bool,
    pub title: String,
    pub accept: String,
    pub name: String,
    pub folder: Option<PathBuf>,
    /// Label and glob patterns; no patterns means everything.
    pub filters: Vec<(String, Vec<String>)>,
}

impl Spec {
    pub fn to_args(&self) -> Vec<String> {
        let mut args = vec![
            "--pick".to_string(),
            if self.save { "save" } else { "open" }.into(),
        ];
        let mut flag = |on: bool, name: &str| {
            if on {
                args.push(name.into());
            }
        };
        flag(self.multiple, "--multiple");
        flag(self.directory, "--directory");
        for (name, value) in [
            ("--title", &self.title),
            ("--accept", &self.accept),
            ("--name", &self.name),
        ] {
            if !value.is_empty() {
                args.push(name.into());
                args.push(value.clone());
            }
        }
        if let Some(folder) = &self.folder {
            args.push("--folder".into());
            args.push(folder.to_string_lossy().into_owned());
        }
        for (label, patterns) in &self.filters {
            args.push("--filter".into());
            args.push(format!("{label}\u{1f}{}", patterns.join(",")));
        }
        args
    }

    /// The reverse of [`Spec::to_args`], for the chooser window.
    pub fn from_args(args: &[String]) -> Spec {
        let mut spec = Spec {
            save: args.first().is_some_and(|a| a == "save"),
            ..Spec::default()
        };
        let mut it = args.iter().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--multiple" => spec.multiple = true,
                "--directory" => spec.directory = true,
                "--title" => spec.title = it.next().cloned().unwrap_or_default(),
                "--accept" => spec.accept = it.next().cloned().unwrap_or_default(),
                "--name" => spec.name = it.next().cloned().unwrap_or_default(),
                "--folder" => spec.folder = it.next().map(PathBuf::from),
                "--filter" => {
                    if let Some((label, patterns)) = it.next().and_then(|f| f.split_once('\u{1f}'))
                    {
                        let patterns = patterns
                            .split(',')
                            .filter(|p| !p.is_empty())
                            .map(String::from);
                        spec.filters.push((label.into(), patterns.collect()));
                    }
                }
                _ => {}
            }
        }
        spec
    }
}

/// Runs the service until it has been idle for a while.
pub fn serve() -> i32 {
    let Ok(channel) = Channel::get_private(BusType::Session) else {
        return 1;
    };
    let channel = Arc::new(channel);
    let Ok(call) = Message::new_method_call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
    ) else {
        return 1;
    };
    let call = call.append2(NAME, 4u32);
    // 1: now the owner, 4: already was. Anything else: somebody else has it.
    match channel.send_with_reply_and_block(call, Duration::from_secs(5)) {
        Ok(reply) if matches!(reply.read1::<u32>(), Ok(1 | 4)) => {}
        _ => return 1,
    }

    let running: Running = Arc::default();
    let active = Arc::new(AtomicUsize::new(0));
    let mut last = Instant::now();
    loop {
        let message = match channel.blocking_pop_message(Duration::from_secs(1)) {
            Ok(Some(message)) => message,
            Ok(None) => {
                if active.load(Ordering::Relaxed) == 0 && last.elapsed() > IDLE {
                    return 0;
                }
                continue;
            }
            Err(_) => return 1,
        };
        last = Instant::now();
        if message.msg_type() != MessageType::MethodCall {
            continue;
        }
        let interface = message
            .interface()
            .map(|i| i.to_string())
            .unwrap_or_default();
        let member = message.member().map(|m| m.to_string()).unwrap_or_default();
        match (interface.as_str(), member.as_str()) {
            (CHOOSER, "OpenFile" | "SaveFile" | "SaveFiles") => {
                let (channel, running, active) = (channel.clone(), running.clone(), active.clone());
                active.fetch_add(1, Ordering::Relaxed);
                std::thread::spawn(move || {
                    handle(&channel, &message, &running);
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
            ("org.freedesktop.impl.portal.Request", "Close") => {
                let handle = message.path().map(|p| p.to_string()).unwrap_or_default();
                if let Some(child) = running.lock().ok().and_then(|r| r.get(&handle).cloned()) {
                    if let Ok(mut child) = child.lock() {
                        let _ = child.kill();
                    }
                }
                let _ = channel.send(message.method_return());
            }
            ("org.freedesktop.DBus.Properties", "Get") => {
                let reply = message.method_return().append1(Variant(1u32));
                let _ = channel.send(reply);
            }
            ("org.freedesktop.DBus.Properties", "GetAll") => {
                let mut all: PropMap = HashMap::new();
                all.insert("version".into(), Variant(Box::new(1u32)));
                let _ = channel.send(message.method_return().append1(all));
            }
            ("org.freedesktop.DBus.Introspectable", "Introspect") => {
                let _ = channel.send(message.method_return().append1(INTROSPECTION));
            }
            ("org.freedesktop.DBus.Peer", "Ping") => {
                let _ = channel.send(message.method_return());
            }
            _ => {
                let error = message.error(
                    &"org.freedesktop.DBus.Error.UnknownMethod".into(),
                    c"Origin does not know this call",
                );
                let _ = channel.send(error);
            }
        }
    }
}

/// Answers one OpenFile or SaveFile call.
fn handle(channel: &Channel, message: &Message, running: &Running) {
    let parsed = message.read5::<dbus::Path, &str, &str, &str, PropMap>();
    let Ok((handle, _app, _parent, title, options)) = parsed else {
        let error = message.error(
            &"org.freedesktop.DBus.Error.InvalidArgs".into(),
            c"Expected (o, s, s, s, a{sv})",
        );
        let _ = channel.send(error);
        return;
    };
    let member = message.member().map(|m| m.to_string()).unwrap_or_default();
    let spec = spec_of(&member, title, &options);
    let handle = handle.to_string();

    let outcome = run_chooser(&spec, &handle, running);
    let reply = match outcome {
        Outcome::Chosen(uris) => {
            let mut results: PropMap = HashMap::new();
            results.insert("uris".into(), Variant(Box::new(uris) as Box<dyn RefArg>));
            message.method_return().append2(0u32, results)
        }
        Outcome::Cancelled => message.method_return().append2(1u32, PropMap::new()),
        // The chooser could not run: let the KDE dialog do it.
        Outcome::Failed => forward(channel, message, &member)
            .unwrap_or_else(|| message.method_return().append2(2u32, PropMap::new())),
    };
    let _ = channel.send(reply);
}

fn spec_of(member: &str, title: &str, options: &PropMap) -> Spec {
    let text = |key: &str| {
        prop_cast::<String>(options, key)
            .cloned()
            .unwrap_or_default()
    };
    let flag = |key: &str| prop_cast::<bool>(options, key).copied().unwrap_or(false);
    // Folders and files come as NUL-terminated byte strings.
    let path = |key: &str| {
        prop_cast::<Vec<u8>>(options, key).map(|bytes| {
            use std::os::unix::ffi::OsStringExt;
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            PathBuf::from(std::ffi::OsString::from_vec(bytes[..end].to_vec()))
        })
    };
    let folder = path("current_folder")
        .or_else(|| path("current_file").and_then(|f| f.parent().map(PathBuf::from)));
    Spec {
        save: member != "OpenFile",
        multiple: flag("multiple"),
        directory: flag("directory"),
        title: title.to_string(),
        accept: text("accept_label"),
        name: if text("current_name").is_empty() {
            path("current_file")
                .and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_default()
        } else {
            text("current_name")
        },
        folder,
        filters: filters_of(options),
    }
}

/// `a(sa(us))`: label, then (kind, pattern) pairs, kind 0 = glob, 1 = mime type.
fn filters_of(options: &PropMap) -> Vec<(String, Vec<String>)> {
    let Some(filters) = options.get("filters") else {
        return Vec::new();
    };
    let Some(list) = filters.0.as_iter() else {
        return Vec::new();
    };
    list.filter_map(|entry| {
        let mut parts = entry.as_iter()?;
        let label = parts.next()?.as_str()?.to_string();
        let mut patterns = Vec::new();
        for pair in parts.next()?.as_iter()? {
            let mut pair = pair.as_iter()?;
            let kind = pair.next()?.as_u64()?;
            let pattern = pair.next()?.as_str()?.to_string();
            if kind == 0 {
                patterns.push(pattern);
            } else {
                patterns.extend(globs_of_mime(&pattern));
            }
        }
        Some((label, patterns))
    })
    .collect()
}

/// The usual extensions of a few common types; others show every file.
fn globs_of_mime(mime: &str) -> Vec<String> {
    let list: &[&str] = match mime {
        "image/*" => &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "tif", "tiff",
        ],
        "image/png" => &["png"],
        "image/jpeg" => &["jpg", "jpeg"],
        "image/webp" => &["webp"],
        "image/gif" => &["gif"],
        "video/*" => &["mp4", "mkv", "webm", "mov", "avi"],
        "audio/*" => &["mp3", "flac", "ogg", "wav", "m4a", "opus"],
        "text/plain" => &["txt"],
        "text/html" => &["html", "htm"],
        "application/pdf" => &["pdf"],
        "application/zip" => &["zip"],
        _ => &[],
    };
    list.iter().map(|e| format!("*.{e}")).collect()
}

enum Outcome {
    Chosen(Vec<String>),
    Cancelled,
    Failed,
}

/// Starts the chooser window and waits for its answer.
fn run_chooser(spec: &Spec, handle: &str, running: &Running) -> Outcome {
    let Ok(exe) = std::env::current_exe() else {
        return Outcome::Failed;
    };
    let child = Command::new(exe)
        .args(spec.to_args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Outcome::Failed;
    };
    let Some(stdout) = child.stdout.take() else {
        return Outcome::Failed;
    };
    let child = Arc::new(Mutex::new(child));
    if let Ok(mut map) = running.lock() {
        map.insert(handle.to_string(), child.clone());
    }
    let uris: Vec<String> = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| line.strip_prefix("URI ").map(String::from))
        .collect();
    let status = child.lock().ok().and_then(|mut c| c.wait().ok());
    if let Ok(mut map) = running.lock() {
        map.remove(handle);
    }
    match status.and_then(|s| s.code()) {
        Some(0) if !uris.is_empty() => Outcome::Chosen(uris),
        // The window was closed, or the request cancelled.
        Some(1) | None => Outcome::Cancelled,
        _ => Outcome::Failed,
    }
}

/// Asks the KDE backend the same question and returns its answer.
fn forward(channel: &Channel, message: &Message, member: &str) -> Option<Message> {
    let mut call = Message::new_method_call(KDE, PATH, CHOOSER, member).ok()?;
    call.append_items(&message.get_items());
    let reply = channel
        .send_with_reply_and_block(call, Duration::from_secs(900))
        .ok()?;
    let mut answer = message.method_return();
    answer.append_items(&reply.get_items());
    Some(answer)
}

/// `file://` address of a path, percent-encoded.
pub fn uri_of(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_survives_the_command_line() {
        let spec = Spec {
            save: true,
            multiple: false,
            directory: false,
            title: "Datei speichern".into(),
            accept: "Speichern".into(),
            name: "CHANGELOG (1).md".into(),
            folder: Some("/home/u/Downloads".into()),
            filters: vec![
                ("Bilder".into(), vec!["*.png".into(), "*.jpg".into()]),
                ("Alle".into(), vec![]),
            ],
        };
        assert_eq!(Spec::from_args(&spec.to_args()[1..]), spec);
    }

    #[test]
    fn uris_are_encoded() {
        assert_eq!(
            uri_of(std::path::Path::new("/home/u/Mein Ordner/ä.txt")),
            "file:///home/u/Mein%20Ordner/%C3%A4.txt"
        );
    }
}
