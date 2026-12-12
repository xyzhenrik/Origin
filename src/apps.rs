//! Installed applications, for "Open With". Types and launching are left to
//! the desktop's tools.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::i18n::is_german;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Application {
    /// The `.desktop` file.
    pub desktop: PathBuf,
    pub name: String,
    pub types: Vec<String>,
    /// Shown in application menus.
    pub listed: bool,
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::places::home_dir().join(".local/share"));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(home)
        .chain(system.split(':').map(PathBuf::from))
        .collect()
}

/// All applications, by name. The user's own entries override the system's.
pub fn installed() -> Vec<Application> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in data_dirs() {
        let Ok(read) = fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "desktop") && seen.insert(entry.file_name()) {
                let text = fs::read_to_string(&path).unwrap_or_default();
                found.extend(parse(&path, &text, is_german()));
            }
        }
    }
    found.sort_by_key(|a| a.name.to_lowercase());
    found
}

fn parse(path: &Path, text: &str, german: bool) -> Option<Application> {
    let mut app = Application {
        desktop: path.to_path_buf(),
        listed: true,
        ..Application::default()
    };
    let mut localized = None;
    let mut inside = false;
    let (mut application, mut runnable) = (false, false);
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line.trim() == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
            continue;
        };
        match key.trim() {
            "Type" => application = value == "Application",
            "Name" => app.name = value.into(),
            "Name[de]" if german => localized = Some(value.to_string()),
            "Exec" => runnable = true,
            "Hidden" if value == "true" => return None,
            "NoDisplay" if value == "true" => app.listed = false,
            "MimeType" => {
                app.types = value
                    .split(';')
                    .filter(|t| !t.is_empty())
                    .map(Into::into)
                    .collect();
            }
            _ => {}
        }
    }
    if let Some(name) = localized {
        app.name = name;
    }
    (application && runnable && !app.name.is_empty()).then_some(app)
}

fn output(program: &str, args: &[&std::ffi::OsStr]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The content type of a file, such as `image/png`.
fn type_of(path: &Path) -> Option<String> {
    let text = output(
        "gio",
        &[
            "info".as_ref(),
            "-a".as_ref(),
            "standard::content-type".as_ref(),
            path.as_os_str(),
        ],
    )?;
    text.lines()
        .find_map(|l| l.trim().strip_prefix("standard::content-type: "))
        .map(str::to_string)
}

/// The applications that can open `path`, the default one first.
pub fn suited(all: &[Application], path: &Path) -> Vec<Application> {
    let Some(kind) = type_of(path) else {
        return Vec::new();
    };
    let default = output(
        "xdg-mime",
        &["query".as_ref(), "default".as_ref(), kind.as_ref()],
    )
    .unwrap_or_default();
    // Any editor that opens plain text can open other kinds of text.
    let text = kind.starts_with("text/");
    let mut suited: Vec<Application> = all
        .iter()
        .filter(|a| {
            a.types
                .iter()
                .any(|t| *t == kind || (text && t == "text/plain"))
        })
        .cloned()
        .collect();
    suited.sort_by_key(|a| a.desktop.file_name() != Some(default.trim().as_ref()));
    suited.truncate(12);
    suited
}

/// Starts `app` with `files`.
pub fn launch(app: &Application, files: &[PathBuf]) -> io::Result<()> {
    let mut child = Command::new("gio")
        .arg("launch")
        .arg(&app.desktop)
        .args(files)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_files() {
        let text = "[Desktop Entry]\nType=Application\nName=Viewer\nName[de]=Betrachter\n\
                    Exec=viewer %F\nMimeType=image/png;image/jpeg;\n[Desktop Action x]\nName=Other\n";
        let app = parse(Path::new("/a/v.desktop"), text, true).unwrap();
        assert_eq!(app.name, "Betrachter");
        assert_eq!(app.types, ["image/png", "image/jpeg"]);
        assert!(app.listed);
        let hidden = "[Desktop Entry]\nType=Application\nName=X\nExec=x\nHidden=true\n";
        assert_eq!(parse(Path::new("/a/x.desktop"), hidden, false), None);
    }
}
