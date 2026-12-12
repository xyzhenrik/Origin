//! Disks and partitions, including ones that are not mounted or are encrypted.
//! Listing uses `lsblk`. Mounting goes through KDE's `solid-hardware6` (or
//! `udisksctl`), so that the desktop shows its own password dialog.

use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::i18n::{tr, trf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pub label: String,
    /// Block device to mount (the opened mapping for an unlocked drive).
    pub device: String,
    /// The encrypted partition behind `device`, if any.
    pub container: Option<String>,
    pub mount_point: Option<PathBuf>,
    /// Encrypted and still closed.
    pub locked: bool,
    pub removable: bool,
    /// Used share of a mounted drive, 0 to 1.
    pub usage: Option<f32>,
}

impl Drive {
    /// Whether the user can unmount it (system mounts stay).
    pub fn ejectable(&self) -> bool {
        self.mount_point
            .as_ref()
            .is_some_and(|m| m.starts_with("/run/media") || m.starts_with("/media"))
    }
}

pub fn list() -> Vec<Drive> {
    let output = Command::new("lsblk")
        .args([
            "-P",
            "-b",
            "-o",
            "PATH,PKNAME,LABEL,FSTYPE,SIZE,MOUNTPOINTS,TYPE,HOTPLUG,PARTTYPE,MODEL,NAME",
        ])
        .output();
    let mut drives = match output {
        Ok(o) if o.status.success() => parse(&String::from_utf8_lossy(&o.stdout)),
        _ => vec![Drive {
            label: "System".into(),
            mount_point: Some("/".into()),
            ..Drive::default()
        }],
    };
    for drive in &mut drives {
        drive.usage = drive.mount_point.as_deref().and_then(usage);
    }
    drives
}

fn usage(mount_point: &std::path::Path) -> Option<f32> {
    let output = Command::new("df")
        .args(["-B1", "--output=size,used", "--"])
        .arg(mount_point)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let mut numbers = text.lines().nth(1)?.split_whitespace();
    let size: f64 = numbers.next()?.parse().ok()?;
    let used: f64 = numbers.next()?.parse().ok()?;
    (size > 0.0).then_some((used / size) as f32)
}

/// One `KEY="value"` line of `lsblk -P`.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let pattern = format!("{key}=\"");
    let mut from = 0;
    while let Some(at) = line[from..].find(&pattern) {
        let start = from + at;
        // `NAME=` must not match inside `PKNAME=`.
        if start == 0 || line.as_bytes()[start - 1] == b' ' {
            let value = &line[start + pattern.len()..];
            return value.split('"').next().unwrap_or("");
        }
        from = start + pattern.len();
    }
    ""
}

/// `lsblk` escapes unusual bytes as `\xNN`.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i..].starts_with(b"\\x"))
            .then(|| text.get(i + 2..i + 4))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const EFI_PARTITION: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

fn parse(text: &str) -> Vec<Drive> {
    let lines: Vec<&str> = text.lines().collect();
    let by_name = |name: &str| lines.iter().find(|l| field(l, "NAME") == name).copied();
    let mut drives: Vec<Drive> = Vec::new();
    for line in &lines {
        let fstype = field(line, "FSTYPE");
        let device = field(line, "PATH");
        // Btrfs subvolumes give one device several mount points.
        let mounts = unescape(field(line, "MOUNTPOINTS"));
        let mount = mounts
            .lines()
            .find(|m| *m == "/")
            .or_else(|| mounts.lines().next())
            .unwrap_or_default()
            .to_string();
        if matches!(fstype, "" | "swap" | "LVM2_member" | "linux_raid_member")
            || field(line, "PARTTYPE") == EFI_PARTITION
            || matches!(field(line, "TYPE"), "loop" | "rom")
            || mount == "/boot"
        {
            continue;
        }
        let locked = fstype == "crypto_LUKS";
        if locked {
            // An opened container is represented by its mapping instead.
            let opened = lines
                .iter()
                .any(|l| field(l, "TYPE") == "crypt" && by_name_matches(l, field(line, "NAME")));
            if opened {
                continue;
            }
        }
        // Walk up to the physical disk for its model and hotplug flag.
        let mut disk = *line;
        while let Some(parent) = by_name(field(disk, "PKNAME")) {
            disk = parent;
        }
        let container = (field(line, "TYPE") == "crypt")
            .then(|| by_name(field(line, "PKNAME")))
            .flatten()
            .map(|p| field(p, "PATH").to_string());

        let label = unescape(field(line, "LABEL"));
        let size = field(line, "SIZE").parse().unwrap_or(0);
        let size = crate::files::format_size(size);
        let label = if mount == "/" {
            "System".to_string()
        } else if !label.is_empty() {
            label
        } else if locked {
            trf("{} Encrypted", &[&size])
        } else {
            trf("{} Drive", &[&size])
        };
        drives.push(Drive {
            label,
            device: device.to_string(),
            container,
            mount_point: (!mount.is_empty()).then(|| PathBuf::from(mount)),
            locked,
            removable: field(disk, "HOTPLUG") == "1",
            usage: None,
        });
    }
    // The system drive first, then in device order.
    drives.sort_by_key(|d| d.mount_point.as_deref() != Some("/".as_ref()));
    drives.dedup_by(|a, b| a.device == b.device);
    drives
}

fn by_name_matches(line: &str, parent: &str) -> bool {
    field(line, "PKNAME") == parent
}

/// The name UDisks gives a block device object: `/dev/dm-0` is `dm_2d0`.
fn object_name(device: &str) -> String {
    let name = device.rsplit('/').next().unwrap_or(device);
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("_{b:02x}")
            }
        })
        .collect()
}

/// `mount` or `unmount` through Solid, falling back to `udisksctl`. Both let
/// the desktop ask for passwords; this program never sees them.
fn storage(verb: &str, device: &str) -> io::Result<()> {
    let udi = format!(
        "/org/freedesktop/UDisks2/block_devices/{}",
        object_name(device)
    );
    let run = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
    };
    let output = match run("solid-hardware6", &[verb, &udi]) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => run("udisksctl", &[verb, "-b", device])?,
        output => output?,
    };
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let short = text.trim().rsplit(": ").next().unwrap_or_default();
    let short = if short.is_empty() {
        tr("The drive could not be accessed")
    } else {
        short
    };
    Err(io::Error::other(short.to_string()))
}

/// Mounts a drive, unlocking it first if it is encrypted, and returns where it
/// ended up.
pub fn mount(drive: &Drive) -> io::Result<PathBuf> {
    storage("mount", &drive.device)?;
    // The desktop may still be waiting for a passphrase.
    let patience = Duration::from_secs(if drive.locked { 60 } else { 10 });
    let start = Instant::now();
    loop {
        let found = list()
            .into_iter()
            .find(|d| d.device == drive.device || d.container.as_deref() == Some(&drive.device));
        match found {
            Some(Drive {
                mount_point: Some(point),
                ..
            }) => return Ok(point),
            // Unlocked, but the volume inside still needs mounting.
            Some(inner) if drive.locked && !inner.locked => storage("mount", &inner.device)?,
            _ => {}
        }
        if start.elapsed() > patience {
            return Err(io::Error::other(tr("The drive was not mounted")));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

pub fn eject(drive: &Drive) -> io::Result<()> {
    storage("unmount", &drive.device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(
        name: &str,
        pk: &str,
        fstype: &str,
        mount: &str,
        kind: &str,
        label: &str,
        model: &str,
    ) -> String {
        format!(
            "PATH=\"/dev/{name}\" PKNAME=\"{pk}\" LABEL=\"{label}\" FSTYPE=\"{fstype}\" \
             SIZE=\"500000000000\" MOUNTPOINTS=\"{mount}\" TYPE=\"{kind}\" HOTPLUG=\"0\" \
             PARTTYPE=\"\" MODEL=\"{model}\" NAME=\"{name}\""
        )
    }

    #[test]
    fn lists_unmounted_and_locked_partitions() {
        let text = [
            line("sda", "", "", "", "disk", "", "WDC WDS500"),
            line("sda2", "sda", "btrfs", "", "part", "", ""),
            line("sdb", "", "", "", "disk", "", "LITEON IT"),
            line("sdb2", "sdb", "crypto_LUKS", "", "part", "", ""),
            line("zram0", "", "swap", "[SWAP]", "disk", "zram0", ""),
            line("nvme0n1p2", "", "btrfs", "/home\\x0a/", "part", "", ""),
        ]
        .join("\n");
        let drives = parse(&text);
        let summary: Vec<(&str, bool)> = drives
            .iter()
            .map(|d| (d.label.as_str(), d.locked))
            .collect();
        assert_eq!(
            summary,
            [
                ("System", false),
                ("500.0 GB Drive", false),
                ("500.0 GB Encrypted", true)
            ]
        );
    }

    #[test]
    fn an_opened_container_shows_its_volume() {
        let text = [
            line("sdb2", "", "crypto_LUKS", "", "part", "", ""),
            line(
                "luks-1",
                "sdb2",
                "ext4",
                "/run/media/u/Data",
                "crypt",
                "Data",
                "",
            ),
        ]
        .join("\n");
        let drives = parse(&text);
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].container.as_deref(), Some("/dev/sdb2"));
        assert!(drives[0].ejectable());
    }

    #[test]
    fn udisks_object_names() {
        assert_eq!(object_name("/dev/sda2"), "sda2");
        assert_eq!(object_name("/dev/dm-0"), "dm_2d0");
    }

    #[test]
    fn escaped_labels() {
        assert_eq!(unescape("My\\x20Disk"), "My Disk");
    }
}
