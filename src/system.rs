//! Handing files over to the rest of the desktop.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Starts a detached program and reaps it in the background.
fn launch(mut command: Command) -> io::Result<()> {
    let mut child: Child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Opens a file with the user's default application.
pub fn open(path: &Path) -> io::Result<()> {
    let mut command = Command::new("xdg-open");
    command.arg(path);
    launch(command)
}

/// Another Origin window showing `dir`.
pub fn new_window(dir: &Path) -> io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(dir);
    launch(command)
}

/// Shows what takes up space below `dir`, in Filelight.
pub fn disk_usage(dir: &Path) -> io::Result<()> {
    let mut command = Command::new("filelight");
    command.arg(dir);
    launch(command)
}

/// Opens a terminal whose working directory is `dir`.
pub fn open_terminal(dir: &Path) -> io::Result<()> {
    let preferred = std::env::var("TERMINAL").ok();
    let candidates = preferred.as_deref().into_iter().chain([
        "konsole",
        "gnome-terminal",
        "kitty",
        "alacritty",
        "foot",
        "xfce4-terminal",
        "xterm",
    ]);
    for exe in candidates {
        let mut command = Command::new(exe);
        // The working directory is inherited; these two need it spelled out
        // because they hand off to an already running instance.
        match exe {
            "konsole" => {
                command.arg("--workdir").arg(dir);
            }
            "gnome-terminal" => {
                command.arg("--working-directory").arg(dir);
            }
            _ => {}
        }
        command.current_dir(dir);
        if launch(command).is_ok() {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no terminal emulator found",
    ))
}

/// `file://` URI list (as other file managers put it on the clipboard) to paths.
pub fn paths_from_uris(text: &str) -> Vec<PathBuf> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let paths: Vec<PathBuf> = lines
        .iter()
        .filter_map(|l| l.trim().strip_prefix("file://"))
        .filter(|p| p.starts_with('/'))
        .map(percent_decode)
        .collect();
    if paths.len() == lines.len() {
        paths
    } else {
        Vec::new()
    }
}

pub(crate) fn percent_decode(s: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_lists_are_decoded() {
        assert_eq!(
            paths_from_uris("file:///a/b%20c\nfile:///d\n"),
            [PathBuf::from("/a/b c"), PathBuf::from("/d")]
        );
        assert!(paths_from_uris("hello\nfile:///d").is_empty());
    }
}
