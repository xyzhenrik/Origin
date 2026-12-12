//! Translation of interface texts. The English text is the key; the German
//! table is in `i18n/de.rs`.

mod de;

use std::sync::atomic::{AtomicBool, Ordering};

static GERMAN: AtomicBool = AtomicBool::new(false);

pub fn set_german(german: bool) {
    GERMAN.store(german, Ordering::Relaxed);
}

pub fn is_german() -> bool {
    GERMAN.load(Ordering::Relaxed)
}

/// Whether the system language is German.
pub fn system_is_german() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
        .is_some_and(|v| v.starts_with("de"))
}

/// The text in the current language.
pub fn tr(english: &'static str) -> &'static str {
    if !is_german() {
        return english;
    }
    de::TABLE
        .iter()
        .find(|(key, _)| *key == english)
        .map_or(english, |(_, german)| german)
}

/// A keyboard shortcut with the names printed on German keyboards.
pub fn keys(shortcut: &str) -> String {
    if !is_german() {
        return shortcut.to_string();
    }
    shortcut
        .replace("Ctrl", "Strg")
        .replace("Shift", "Umschalt")
        .replace("Del", "Entf")
        .replace("Space", "Leertaste")
        .replace("Enter", "Eingabe")
}

/// [`tr`] with every `{}` replaced by the next argument.
pub fn trf(english: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut parts = tr(english).split("{}");
    let mut out = parts.next().unwrap_or_default().to_string();
    for (i, part) in parts.enumerate() {
        if let Some(arg) = args.get(i) {
            out.push_str(&arg.to_string());
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Every `tr("…")` and `trf("…"` key used anywhere in the sources.
    fn used_keys(dir: &Path, keys: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                used_keys(&path, keys);
            } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for call in ["tr(", "trf("] {
                    for (at, _) in text.match_indices(call) {
                        // Not the end of a longer name such as `str(`.
                        let before = text[..at].chars().next_back();
                        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                            continue;
                        }
                        let rest = text[at + call.len()..].trim_start();
                        if let Some(literal) = rest.strip_prefix('"') {
                            let end = literal.find('"').unwrap();
                            keys.push(literal[..end].to_string());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn german_covers_every_text() {
        let mut keys = Vec::new();
        used_keys(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut keys,
        );
        keys.sort();
        keys.dedup();
        assert!(keys.len() > 50);
        let missing: Vec<&String> = keys
            .iter()
            .filter(|k| !de::TABLE.iter().any(|(key, _)| key == k))
            .collect();
        assert!(missing.is_empty(), "no German text for {missing:#?}");
        for (key, german) in de::TABLE {
            assert_eq!(
                key.matches("{}").count(),
                german.matches("{}").count(),
                "placeholders differ for {key:?}"
            );
        }
    }
}
