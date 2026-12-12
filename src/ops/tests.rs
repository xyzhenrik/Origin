use super::*;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::sync::atomic::AtomicU32;

use super::trashcan::{put, trash_into, volume_trash};
use zip::write::FileOptions;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        Temp::within(&std::env::temp_dir())
    }

    fn within(base: &Path) -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = base.join(format!(
            "origin-ops-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Temp(fs::canonicalize(path).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn dir(&self, name: &str) -> PathBuf {
        fs::create_dir_all(self.path(name)).unwrap();
        self.path(name)
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn link(&self, name: &str, target: impl AsRef<Path>) -> PathBuf {
        symlink(target, self.path(name)).unwrap();
        self.path(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn is_link(path: impl AsRef<Path>) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

fn ok(report: Report) -> Report {
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    report
}

#[test]
fn unique_names() {
    let t = Temp::new();
    assert_eq!(unique_path(&t.0, "a.txt"), t.path("a.txt"));
    t.file("a.txt", "");
    assert_eq!(unique_path(&t.0, "a.txt"), t.path("a copy.txt"));
    t.link("a copy.txt", "nowhere");
    assert_eq!(unique_path(&t.0, "a.txt"), t.path("a copy 2.txt"));
    t.dir("v1.2");
    assert_eq!(unique_path(&t.0, "v1.2"), t.path("v1.2 copy"));
    t.file(".rc", "");
    assert_eq!(unique_path(&t.0, ".rc"), t.path(".rc copy"));
    t.file("b.tar.gz", "");
    assert_eq!(unique_path(&t.0, "b.tar.gz"), t.path("b copy.tar.gz"));
}

#[test]
fn create_and_rename_never_replace() {
    let t = Temp::new();
    let a = t.file("a", "A");
    t.file("b", "B");
    t.link("dangling", "nowhere");
    t.dir("empty");
    for name in ["b", "dangling", "empty"] {
        let kind = io::ErrorKind::AlreadyExists;
        assert_eq!(rename(&a, name).unwrap_err().kind(), kind);
        assert_eq!(create_file(&t.0, name).unwrap_err().kind(), kind);
        assert_eq!(create_folder(&t.0, name).unwrap_err().kind(), kind);
    }
    assert!(rename(&t.dir("d"), "empty").is_err());
    for name in ["", ".", "..", "x/y", "x\0y"] {
        assert!(rename(&a, name).is_err(), "{name:?}");
        assert!(create_file(&t.0, name).is_err());
        assert!(create_folder(&t.0, name).is_err());
    }
    assert!(!t.path("nowhere").exists());
    assert_eq!(read(&a), "A");
    assert_eq!(read(t.path("b")), "B");
    assert_eq!(rename(&a, "a").unwrap(), a);
    assert_eq!(rename(&a, "c").unwrap(), t.path("c"));
    assert_eq!(read(t.path("c")), "A");
}

#[test]
fn conflicts_get_new_names() {
    let t = Temp::new();
    let src = t.file("src/a.txt", "new");
    t.file("src/dir/inner", "i");
    t.file("dst/a.txt", "old");
    t.file("dst/dir/keep", "k");
    let sources = [src.clone(), t.path("src/dir")];

    let report = ok(transfer(
        &sources,
        &t.path("dst"),
        Transfer::Copy,
        &Progress::default(),
    ));
    assert_eq!(
        report.created,
        [t.path("dst/a copy.txt"), t.path("dst/dir copy")]
    );
    let report = ok(transfer(
        &sources,
        &t.path("dst"),
        Transfer::Move,
        &Progress::default(),
    ));
    assert_eq!(
        report.created,
        [t.path("dst/a copy 2.txt"), t.path("dst/dir copy 2")]
    );
    assert_eq!(read(t.path("dst/a.txt")), "old");
    assert_eq!(read(t.path("dst/dir/keep")), "k");
    assert!(!t.path("dst/dir/inner").exists());
    assert!(!occupied(&src));
    assert_eq!(read(t.path("dst/dir copy 2/inner")), "i");
}

#[test]
fn same_folder_move_is_noop_and_copy_duplicates() {
    let t = Temp::new();
    let a = t.file("a", "A");
    t.link("alias", &t.0);
    for dest in [t.0.clone(), t.path("alias")] {
        let report = ok(transfer(
            std::slice::from_ref(&a),
            &dest,
            Transfer::Move,
            &Progress::default(),
        ));
        assert!(report.created.is_empty());
        assert_eq!(read(&a), "A");
    }
    let report = ok(transfer(&[a], &t.0, Transfer::Copy, &Progress::default()));
    assert_eq!(report.created, [t.path("a copy")]);
}

#[test]
fn folder_into_itself_is_refused() {
    let t = Temp::new();
    let d = t.dir("d");
    t.dir("d/sub");
    t.link("alias", t.path("d/sub"));
    for dest in [d.clone(), t.path("d/sub"), t.path("alias")] {
        for mode in [Transfer::Copy, Transfer::Move] {
            let report = transfer(std::slice::from_ref(&d), &dest, mode, &Progress::default());
            assert_eq!(report.errors.len(), 1);
            assert!(report.created.is_empty());
        }
    }
    assert_eq!(fs::read_dir(t.path("d/sub")).unwrap().count(), 0);
}

#[test]
fn links_are_never_followed() {
    let t = Temp::new();
    t.file("target/precious", "p");
    t.file("src/f", "f");
    t.link("src/to-dir", t.path("target"));
    t.link("src/dangling", "nowhere");
    t.dir("copy");
    t.dir("moved");
    let src = t.path("src");
    ok(transfer(
        std::slice::from_ref(&src),
        &t.path("copy"),
        Transfer::Copy,
        &Progress::default(),
    ));
    assert!(is_link(t.path("copy/src/to-dir")));
    assert!(is_link(t.path("copy/src/dangling")));

    // A trailing slash must not turn the link into its target.
    let slashed = PathBuf::from(format!("{}/", t.path("src/to-dir").display()));
    ok(transfer(
        std::slice::from_ref(&slashed),
        &t.path("moved"),
        Transfer::Move,
        &Progress::default(),
    ));
    assert!(is_link(t.path("moved/to-dir")));
    assert!(t.path("target/precious").exists());

    let link = t.link("link", t.path("target"));
    let trashed = ok(trash_into(&t.path("Trash"), &[link], &Progress::default()));
    assert!(is_link(&trashed.trashed[0].in_trash));

    let link = t.link("link", t.path("target"));
    ok(delete_permanently(
        &[link.clone(), t.path("copy")],
        &Progress::default(),
    ));
    assert!(!occupied(&link));
    assert!(!t.path("copy").exists());
    assert_eq!(read(t.path("target/precious")), "p");
}

#[test]
fn delete_refuses_paths_without_a_name() {
    let t = Temp::new();
    t.file("d/f", "");
    let report = delete_permanently(&[t.path("d/..")], &Progress::default());
    assert_eq!(report.errors.len(), 1);
    assert!(t.path("d/f").exists());
}

#[test]
fn special_files_are_errors_and_block_source_removal() {
    let t = Temp::new();
    t.file("src/f", "f");
    let _socket = UnixListener::bind(t.path("src/sock")).unwrap();
    t.dir("dst");

    let report = transfer(
        &[t.path("src")],
        &t.path("dst"),
        Transfer::Copy,
        &Progress::default(),
    );
    assert_eq!(report.errors.len(), 1);
    assert!(!occupied(&t.path("dst/src/sock")));
    assert_eq!(read(t.path("dst/src/f")), "f");

    // The copying half of a cross-filesystem move.
    let mut report = Report::default();
    copy_item(
        &t.path("src"),
        t.path("dst/moved"),
        Transfer::Move,
        &Progress::default(),
        &mut report,
    );
    assert_eq!(report.errors.len(), 1);
    assert!(report.created.is_empty());
    assert!(!occupied(&t.path("dst/moved")));
    assert_eq!(read(t.path("src/f")), "f");
    assert!(occupied(&t.path("src/sock")));

    let report = compress(&[t.path("src")], &t.path("dst"), &Progress::default());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.created, [t.path("dst/src.zip")]);

    let report = extract(&t.path("src/sock"), &t.path("dst"), &Progress::default());
    assert_eq!(report.errors.len(), 1);
}

#[test]
fn cancel_removes_only_partial_output() {
    let t = Temp::new();
    t.file("first", "1");
    t.file("src/a", "a");
    t.file("src/sub/__cancel__", "c");
    t.file("src/z", "z");
    t.file("dst/other", "o");
    for mode in [Transfer::Copy, Transfer::Move] {
        let mut report = Report::default();
        let progress = Progress::default();
        copy_item(
            &t.path("src"),
            t.path("dst/src"),
            mode,
            &progress,
            &mut report,
        );
        assert!(progress.cancel.load(Ordering::Relaxed));
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.created.is_empty());
        assert!(!occupied(&t.path("dst/src")));
        assert_eq!(read(t.path("src/a")), "a");
        assert_eq!(read(t.path("src/z")), "z");
    }
    // Items finished before the cancel stay.
    let report = ok(transfer(
        &[t.path("first"), t.path("src")],
        &t.path("dst"),
        Transfer::Copy,
        &Progress::default(),
    ));
    assert_eq!(report.created, [t.path("dst/first")]);
    assert_eq!(read(t.path("dst/other")), "o");

    let report = compress(&[t.path("src")], &t.0, &Progress::default());
    assert!(report.created.is_empty() && report.errors.is_empty());
    assert!(!occupied(&t.path("src.zip")));
}

#[test]
fn move_across_filesystems() {
    let t = Temp::new();
    let shm = Path::new("/dev/shm");
    let device = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if device(shm).is_none() || device(shm) == device(&t.0) {
        eprintln!("skipped: no second filesystem");
        return;
    }
    let other = Temp::within(shm);
    t.file("src/sub/f", "data");
    t.link("src/link", "sub/f");
    fs::set_permissions(t.path("src/sub"), Permissions::from_mode(0o750)).unwrap();
    let report = ok(transfer(
        &[t.path("src")],
        &other.0,
        Transfer::Move,
        &Progress::default(),
    ));
    assert_eq!(report.created, [other.path("src")]);
    assert!(!occupied(&t.path("src")));
    assert_eq!(read(other.path("src/link")), "data");
    assert!(is_link(other.path("src/link")));
    let mode = fs::metadata(other.path("src/sub")).unwrap().mode();
    assert_eq!(mode & 0o777, 0o750);
}

#[test]
fn trash_and_restore() {
    let t = Temp::new();
    let home = t.path("data/Trash");
    let a = t.file("dir/a b%é.txt", "one");
    let first = ok(trash_into(
        &home,
        std::slice::from_ref(&a),
        &Progress::default(),
    ));
    let one = &first.trashed[0];
    assert_eq!(one.original, a);
    assert_eq!(one.in_trash, home.join("files/a b%é.txt"));
    assert_eq!(one.info, home.join("info/a b%é.txt.trashinfo"));
    let info = read(&one.info);
    let expected = format!(
        "[Trash Info]\nPath={}/dir/a%20b%25%C3%A9.txt\nDeletionDate=",
        t.0.display()
    );
    assert!(info.starts_with(&expected), "{info}");
    let date = info.lines().last().unwrap().split_once('=').unwrap().1;
    assert_eq!(date.len(), 19);

    // Same name again, with a stale file occupying the next candidate.
    t.file("dir/a b%é.txt", "two");
    t.file("data/Trash/files/a b%é 2.txt", "orphan");
    let second = ok(trash_into(
        &home,
        std::slice::from_ref(&a),
        &Progress::default(),
    ));
    assert_eq!(second.trashed[0].in_trash, home.join("files/a b%é 3.txt"));
    assert_eq!(read(home.join("files/a b%é 2.txt")), "orphan");
    assert!(!home.join("info/a b%é 2.txt.trashinfo").exists());

    // Restoring both keeps both.
    let restored = ok(restore(&first.trashed));
    assert_eq!(restored.created, [a.clone()]);
    let restored = ok(restore(&second.trashed));
    assert_eq!(restored.created, [t.path("dir/a b%é copy.txt")]);
    assert_eq!(read(&a), "one");
    assert_eq!(read(t.path("dir/a b%é copy.txt")), "two");
    assert!(!second.trashed[0].info.exists());

    let long = t.file(&"x".repeat(255), "");
    let report = ok(trash_into(&home, &[long], &Progress::default()));
    assert!(report.trashed[0].info.exists());
}

#[test]
fn trash_never_deletes_on_failure() {
    let t = Temp::new();
    let a = t.file("a", "A");
    // The trash cannot be created below a file.
    let blocker = t.file("blocker", "");
    let report = trash_into(
        &blocker.join("Trash"),
        std::slice::from_ref(&a),
        &Progress::default(),
    );
    assert_eq!(report.errors.len(), 1);
    assert_eq!(read(&a), "A");

    let home = t.path("data/Trash");
    ok(trash_into(&home, &[a], &Progress::default()));
    let inside = home.join("files/a");
    for item in [t.path("data"), inside.clone()] {
        let report = trash_into(&home, &[item], &Progress::default());
        assert_eq!(report.errors.len(), 1);
    }
    assert_eq!(read(inside), "A");
}

#[test]
fn volume_trash_layout() {
    let t = Temp::new();
    let item = t.file("music/song", "s");
    let trash = volume_trash(&t.0).unwrap();
    let uid = fs::metadata("/proc/self").unwrap().uid();
    assert_eq!(trash, t.path(&format!(".Trash-{uid}")));
    let (_, info) = put(
        &trash,
        &item,
        Path::new("music/song"),
        "2026-01-02T03:04:05",
    )
    .unwrap();
    assert_eq!(
        read(info),
        "[Trash Info]\nPath=music/song\nDeletionDate=2026-01-02T03:04:05\n"
    );

    let planted = Temp::new();
    planted.link(&format!(".Trash-{uid}"), &t.0);
    assert!(volume_trash(&planted.0).is_err());
}

#[test]
fn compress_and_extract() {
    let t = Temp::new();
    t.file("src/sub/f", "data");
    let script = t.file("src/run.sh", "#!/bin/sh");
    fs::set_permissions(&script, Permissions::from_mode(0o4755)).unwrap();
    t.link("src/link", "sub/f");
    t.link("src/sub/up", "../run.sh");
    t.dir("out");
    t.file("out/src.zip", "keep");

    let report = ok(compress(
        &[t.path("src")],
        &t.path("out"),
        &Progress::default(),
    ));
    assert_eq!(report.created, [t.path("out/src copy.zip")]);
    assert_eq!(read(t.path("out/src.zip")), "keep");

    t.file("out/src copy/mine", "m");
    let report = ok(extract(
        &report.created[0],
        &t.path("out"),
        &Progress::default(),
    ));
    let root = t.path("out/src copy copy");
    assert_eq!(report.created, [root.clone()]);
    assert_eq!(read(t.path("out/src copy/mine")), "m");
    assert_eq!(read(root.join("src/link")), "data");
    assert!(is_link(root.join("src/link")));
    assert_eq!(read(root.join("src/sub/up")), "#!/bin/sh");
    let mode = fs::metadata(root.join("src/run.sh")).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o755);

    // Equal names from different folders, and the archive inside its source.
    t.file("x/n", "1");
    t.file("y/n", "2");
    let report = ok(compress(
        &[t.path("x/n"), t.path("y/n")],
        &t.0,
        &Progress::default(),
    ));
    assert_eq!(report.created, [t.path("Archive.zip")]);
    let report = ok(extract(&report.created[0], &t.0, &Progress::default()));
    assert_eq!(read(report.created[0].join("n")), "1");
    assert_eq!(read(report.created[0].join("n 2")), "2");
    ok(compress(&[t.path("x")], &t.path("x"), &Progress::default()));
}

#[test]
fn hostile_archives_stay_inside() {
    let t = Temp::new();
    t.dir("a/b");
    let outside = t.dir("a/outside");
    let victim = t.file("a/outside/victim", "safe");
    let path = t.path("a/b/evil.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = FileOptions::default();
    for name in ["../escape", "/tmp/origin-absolute", "d/../../escape2"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"evil").unwrap();
    }
    let absolute = outside.to_str().unwrap();
    zip.add_symlink("abs", absolute, options).unwrap();
    zip.add_symlink("rel", "../../outside", options).unwrap();
    // A chain that is harmless on paper but climbs out when resolved.
    zip.add_symlink("self", ".", options).unwrap();
    zip.add_symlink("chain", "self/..", options).unwrap();
    // Writing through a link, in both orders.
    zip.add_symlink("door", absolute, options).unwrap();
    zip.start_file("door/victim", options).unwrap();
    zip.write_all(b"evil").unwrap();
    zip.add_symlink("self/self/nested", "x", options).unwrap();
    // The same name as link and file.
    zip.start_file("twice", options).unwrap();
    zip.write_all(b"file").unwrap();
    zip.add_symlink("twice", "self", options).unwrap();
    zip.finish().unwrap();

    let report = extract(&path, &t.path("a/b"), &Progress::default());
    let root = t.path("a/b/evil");
    assert!(!report.errors.is_empty());
    assert_eq!(read(&victim), "safe");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert!(!t.path("a/b/escape").exists() && !t.path("a/escape2").exists());
    assert!(!Path::new("/tmp/origin-absolute").exists());
    for name in ["abs", "rel", "chain"] {
        assert!(!occupied(&root.join(name)), "{name}");
    }
    // "door" became a real folder and the absolute link of that name was
    // refused. Nothing left in the tree leads outside.
    assert!(fs::symlink_metadata(root.join("door")).unwrap().is_dir());
    assert!(!occupied(&root.join("door copy")));
    assert_eq!(read(root.join("twice")), "file");
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if let Ok(real) = fs::canonicalize(entry.path()) {
                assert!(real.starts_with(&root), "{real:?}");
            }
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            }
        }
    }
}

#[test]
fn cancelled_extract_leaves_nothing() {
    let t = Temp::new();
    t.dir("out");
    let path = t.path("hook.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    zip.start_file("d/a", FileOptions::default()).unwrap();
    // Reaching this entry cancels (see `Progress::start`).
    zip.start_file("d/__cancel__", FileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();
    let report = extract(&path, &t.path("out"), &Progress::default());
    assert!(report.created.is_empty() && report.errors.is_empty());
    assert_eq!(fs::read_dir(t.path("out")).unwrap().count(), 0);
}

#[test]
fn trashed_items_know_where_they_came_from() {
    let dir = std::env::temp_dir().join(format!("origin-lookup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("Trash/files")).unwrap();
    fs::create_dir_all(dir.join("Trash/info")).unwrap();
    fs::write(dir.join("Trash/files/a b"), "x").unwrap();
    let record = "[Trash Info]\nPath=/home/u/a%20b\nDeletionDate=2026-12-11T10:00:00\n";
    fs::write(dir.join("Trash/info/a b.trashinfo"), record).unwrap();
    let files = dir.join("Trash/files");
    let found = super::trashcan::lookup_in(&files, &files.join("a b")).unwrap();
    assert_eq!(found.original, std::path::Path::new("/home/u/a b"));
    assert!(super::trashcan::lookup_in(&files, &files.join("missing")).is_none());
    assert!(super::trashcan::lookup_in(&files, &dir.join("a b")).is_none());
    fs::remove_dir_all(dir).unwrap();
}

// ---------------------------------------------------------------- conflict policies

/// Transfer whose Trash is the temp folder `home` instead of the real one.
fn transfer_in(
    home: &Path,
    sources: &[PathBuf],
    dest: &Path,
    mode: Transfer,
    policy: Conflict,
) -> Report {
    let trasher = |paths: &[PathBuf], p: &Progress| trash_into(home, paths, p);
    transfer_core(sources, dest, mode, policy, &Progress::default(), &trasher)
}

#[test]
fn replace_trashes_the_old_item() {
    for mode in [Transfer::Copy, Transfer::Move] {
        let t = Temp::new();
        let home = t.path("Trash");
        let src = t.file("src/a.txt", "new");
        t.file("src/d/n", "n");
        t.file("dst/a.txt", "old");
        t.file("dst/d/o", "o");
        let sources = [src.clone(), t.path("src/d")];
        let report = ok(transfer_in(
            &home,
            &sources,
            &t.path("dst"),
            mode,
            Conflict::Replace,
        ));
        assert_eq!(report.created, [t.path("dst/a.txt"), t.path("dst/d")]);
        assert_eq!(read(t.path("dst/a.txt")), "new");
        assert_eq!(read(t.path("dst/d/n")), "n");
        assert!(
            !t.path("dst/d/o").exists(),
            "folders are replaced, not merged"
        );
        assert_eq!(report.trashed.len(), 2);
        assert_eq!(read(home.join("files/a.txt")), "old");
        assert_eq!(read(home.join("files/d/o")), "o");
        assert_eq!(report.trashed[0].original, t.path("dst/a.txt"));
        assert_eq!(src.exists(), mode == Transfer::Copy);
    }
}

#[test]
fn replace_never_overwrites_when_trashing_fails() {
    let t = Temp::new();
    let src = t.file("src/a", "new");
    t.file("dst/a", "old");
    // The Trash cannot be created below a file.
    let blocker = t.file("blocker", "");
    for mode in [Transfer::Copy, Transfer::Move] {
        let report = transfer_in(
            &blocker.join("Trash"),
            std::slice::from_ref(&src),
            &t.path("dst"),
            mode,
            Conflict::Replace,
        );
        assert_eq!(report.errors.len(), 1, "{report:?}");
        assert!(report.created.is_empty() && report.trashed.is_empty());
        assert_eq!(read(t.path("dst/a")), "old");
        assert_eq!(read(&src), "new");
    }
}

#[test]
fn replace_puts_the_old_item_back_if_nothing_replaces_it() {
    let t = Temp::new();
    let home = t.path("Trash");
    t.file("src/a", "new");
    t.file("dst/a", "old");
    // A special file cannot be copied, so the copy fails after the trashing.
    let fifo = t.path("src/f");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    t.file("dst/f", "old f");
    let report = transfer_in(
        &home,
        &[fifo],
        &t.path("dst"),
        Transfer::Copy,
        Conflict::Replace,
    );
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert_eq!(read(t.path("dst/f")), "old f");
    assert!(report.created.is_empty() && report.trashed.is_empty());
}

#[test]
fn replace_refuses_a_source_inside_the_target() {
    let t = Temp::new();
    let home = t.path("Trash");
    let inner = t.file("dst/b/b", "inner");
    for mode in [Transfer::Copy, Transfer::Move] {
        let report = transfer_in(
            &home,
            std::slice::from_ref(&inner),
            &t.path("dst"),
            mode,
            Conflict::Replace,
        );
        assert_eq!(report.errors.len(), 1, "{report:?}");
        assert_eq!(read(&inner), "inner");
        assert!(!home.exists());
    }
}

#[test]
fn replace_never_applies_to_the_same_item() {
    let t = Temp::new();
    let home = t.path("Trash");
    let a = t.file("dir/a.txt", "A");
    let report = ok(transfer_in(
        &home,
        std::slice::from_ref(&a),
        &t.path("dir"),
        Transfer::Copy,
        Conflict::Replace,
    ));
    assert_eq!(report.created, [t.path("dir/a copy.txt")]);
    assert!(report.trashed.is_empty() && !home.exists());
    assert_eq!(read(&a), "A");
    // Also via a different spelling of the same folder, and with Skip.
    let again = ok(transfer_in(
        &home,
        std::slice::from_ref(&a),
        &t.path("dir/../dir"),
        Transfer::Copy,
        Conflict::Skip,
    ));
    assert_eq!(again.created, [t.path("dir/../dir/a copy 2.txt")]);
    // A move into its own folder stays a no-op.
    let moved = ok(transfer_in(
        &home,
        std::slice::from_ref(&a),
        &t.path("dir"),
        Transfer::Move,
        Conflict::Replace,
    ));
    assert!(moved.created.is_empty() && a.exists());
}

#[test]
fn skip_leaves_items_alone() {
    for mode in [Transfer::Copy, Transfer::Move] {
        let t = Temp::new();
        let a = t.file("src/a", "new");
        let b = t.file("src/b", "bnew");
        t.file("dst/a", "old");
        t.link("dst/b", "nowhere");
        let c = t.file("src/c", "c");
        let progress = Progress::default();
        let report = transfer_with(
            &[a.clone(), b.clone(), c],
            &t.path("dst"),
            mode,
            Conflict::Skip,
            &progress,
        );
        assert!(report.errors.is_empty(), "{report:?}");
        assert_eq!(report.created, [t.path("dst/c")]);
        assert_eq!(read(t.path("dst/a")), "old");
        assert!(is_link(t.path("dst/b")));
        assert!(a.exists() && b.exists());
        // Skipped items are not part of the work.
        assert_eq!(progress.total_files.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn replace_keeps_items_made_in_the_same_run() {
    let t = Temp::new();
    let home = t.path("Trash");
    let one = t.file("x/n", "1");
    let two = t.file("y/n", "2");
    let report = ok(transfer_in(
        &home,
        &[one, two],
        &t.dir("dst"),
        Transfer::Copy,
        Conflict::Replace,
    ));
    assert_eq!(report.created, [t.path("dst/n"), t.path("dst/n copy")]);
    assert!(report.trashed.is_empty());
}

#[test]
fn conflict_listing() {
    let t = Temp::new();
    let a = t.file("src/a", "");
    let b = t.file("src/b", "");
    let dir = t.file("src/dir/x", "");
    t.file("dst/a", "");
    t.link("dst/dir", "nowhere");
    let all = [a.clone(), b, t.path("src/dir")];
    for mode in [Transfer::Copy, Transfer::Move] {
        assert_eq!(conflicts(&all, &t.path("dst"), mode), ["a", "dir"]);
    }
    // Same folder: copying is never a conflict, neither is moving.
    for mode in [Transfer::Copy, Transfer::Move] {
        assert!(conflicts(&all, &t.path("src"), mode).is_empty());
    }
    assert!(conflicts(&[t.path("nothing")], &t.path("dst"), Transfer::Copy).is_empty());
    assert!(dir.exists());
}

// ---------------------------------------------------------------- progress

fn load(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

#[test]
fn copy_reports_totals_and_bytes() {
    let t = Temp::new();
    let big = vec![7u8; (2 << 20) + 5];
    fs::create_dir_all(t.path("src/d")).unwrap();
    fs::write(t.path("src/d/big"), &big).unwrap();
    t.file("src/d/small", "12345");
    t.link("src/d/link", "big");
    t.dir("src/d/empty");
    let progress = Progress::default();
    let missing = transfer_with(
        &[t.path("src/d")],
        &t.path("dst"),
        Transfer::Copy,
        Conflict::KeepBoth,
        &progress,
    );
    // `dst` does not exist: nothing happens and nothing is counted.
    assert_eq!(missing.errors.len(), 1);
    assert_eq!(load(&progress.total_files), 0);
    fs::create_dir(t.path("dst")).unwrap();
    let report = ok(transfer(
        &[t.path("src/d")],
        &t.path("dst"),
        Transfer::Copy,
        &progress,
    ));
    assert_eq!(report.created.len(), 1);
    assert_eq!(load(&progress.total_files), 3);
    assert_eq!(load(&progress.done), 3);
    assert_eq!(load(&progress.total_bytes), big.len() as u64 + 5);
    assert_eq!(load(&progress.bytes), load(&progress.total_bytes));
}

#[test]
fn same_filesystem_move_counts_items_only() {
    let t = Temp::new();
    t.file("src/d/a", "aaaa");
    t.file("src/d/b", "bbbb");
    t.file("src/f", "f");
    let progress = Progress::default();
    ok(transfer(
        &[t.path("src/d"), t.path("src/f")],
        &t.dir("dst"),
        Transfer::Move,
        &progress,
    ));
    assert_eq!(load(&progress.total_files), 2);
    assert_eq!(load(&progress.done), 2);
    assert_eq!(load(&progress.total_bytes), 0);
    assert_eq!(load(&progress.bytes), 0);
}

#[test]
fn scan_counts_without_following_links() {
    let t = Temp::new();
    t.file("a/f", "123");
    t.file("outside/big", "0123456789");
    t.link("a/link", t.path("outside"));
    t.dir("a/empty");
    assert_eq!(scan(&[t.path("a")], &Progress::default()), (2, 3));
    // A trailing slash must not make a link followable.
    let slashed = PathBuf::from(format!("{}/", t.path("a/link").display()));
    assert_eq!(scan(&[slashed], &Progress::default()), (1, 0));
    let cancelled = Progress::default();
    cancelled.cancel.store(true, Ordering::Relaxed);
    assert_eq!(scan(&[t.path("a")], &cancelled), (0, 0));
}

#[test]
fn delete_trash_compress_extract_totals() {
    let t = Temp::new();
    t.file("d/a", "aaaa");
    t.file("d/sub/b", "bb");

    let progress = Progress::default();
    let packed = ok(compress(&[t.path("d")], &t.dir("out"), &progress));
    assert_eq!(load(&progress.total_files), 2);
    assert_eq!(load(&progress.total_bytes), 6);
    assert_eq!(load(&progress.done), 2);
    assert_eq!(load(&progress.bytes), 6);

    let progress = Progress::default();
    ok(extract(&packed.created[0], &t.dir("out2"), &progress));
    assert_eq!(load(&progress.total_files), 2);
    assert_eq!(load(&progress.total_bytes), 6);
    assert_eq!(load(&progress.done), 2);
    assert_eq!(load(&progress.bytes), 6);

    let progress = Progress::default();
    ok(trash_into(
        &t.path("Trash"),
        &[t.path("d/a"), t.path("d/sub")],
        &progress,
    ));
    assert_eq!(load(&progress.total_files), 2);
    assert_eq!(load(&progress.done), 2);

    t.file("e/x", "x");
    t.file("e/y/z", "z");
    let progress = Progress::default();
    ok(delete_permanently(&[t.path("e")], &progress));
    assert_eq!(load(&progress.total_files), 2);
    assert_eq!(load(&progress.done), 2);
}

#[test]
fn external_archives_report_sizes() {
    let t = Temp::new();
    t.file("d/a", "hello");
    let progress = Progress::default();
    let made = compress_as(&[t.path("d")], &t.dir("out"), "tar.gz", &progress);
    assert!(made.errors.is_empty(), "{made:?}");
    assert_eq!(load(&progress.total_files), 1);
    assert_eq!(load(&progress.total_bytes), 5);
    let progress = Progress::default();
    let out = extract_any(&made.created[0], &t.dir("out2"), &progress);
    assert!(out.errors.is_empty(), "{out:?}");
    let size = fs::metadata(&made.created[0]).unwrap().len();
    assert_eq!(load(&progress.total_bytes), size);
    assert_eq!(load(&progress.bytes), size);
}

// ---------------------------------------------------------------- all trashes

fn mounts_text(entries: &[(&Path, &str)]) -> String {
    let mut text = String::from("proc /proc proc rw 0 0\n");
    for (path, kind) in entries {
        let escaped = path
            .to_str()
            .unwrap()
            .replace('\\', "\\134")
            .replace(' ', "\\040");
        text.push_str(&format!("/dev/x {escaped} {kind} rw 0 0\n"));
    }
    text
}

fn uid() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

#[test]
fn trash_dirs_cover_all_drives() {
    use super::trashcan::trash_dirs_in;
    let t = Temp::new();
    let uid = uid();
    let home = t.dir("home/Trash/files");
    // Drive 1: private trash. The mount path has a space.
    let d1 = t.dir("drive one");
    let f1 = t.dir(&format!("drive one/.Trash-{uid}/files"));
    // Drive 2: shared .Trash with the sticky bit.
    let d2 = t.dir("d2");
    let f2 = t.dir(&format!("d2/.Trash/{uid}/files"));
    fs::set_permissions(t.path("d2/.Trash"), Permissions::from_mode(0o1777)).unwrap();
    // Drive 3: .Trash without the sticky bit is ignored.
    let d3 = t.dir("d3");
    t.dir(&format!("d3/.Trash/{uid}/files"));
    // Drive 4: .Trash is a symlink, which is ignored.
    let d4 = t.dir("d4");
    let elsewhere = t.dir(&format!("elsewhere/{uid}/files"));
    fs::set_permissions(t.path("elsewhere"), Permissions::from_mode(0o1777)).unwrap();
    symlink(t.path("elsewhere"), t.path("d4/.Trash")).unwrap();
    // Drive 5: a virtual filesystem, ignored even with a trash inside.
    let d5 = t.dir("d5");
    t.dir(&format!("d5/.Trash-{uid}/files"));
    // Drive 6: symlinked .Trash-uid is ignored.
    let d6 = t.dir("d6");
    symlink(t.path("drive one"), t.path(&format!("d6/.Trash-{uid}"))).unwrap();
    // Drive 7: the same folder mounted twice appears once.
    let mounts = mounts_text(&[
        (&d1, "ext4"),
        (&d2, "btrfs"),
        (&d3, "ext4"),
        (&d4, "ext4"),
        (&d5, "sysfs"),
        (&d6, "ext4"),
        (&d1, "ext4"),
        (&t.path("missing"), "ext4"),
    ]);
    let found = trash_dirs_in(Some(home.clone()), &mounts, uid);
    assert_eq!(found, [home.clone(), f1, f2]);
    assert!(!found.contains(&elsewhere));
    // Without a home trash, or if it is missing.
    assert_eq!(trash_dirs_in(None, "", uid), Vec::<PathBuf>::new());
    assert!(trash_dirs_in(Some(t.path("nope")), "", uid).is_empty());
    // Another user's trash is not ours.
    assert!(trash_dirs_in(None, &mounts, uid + 1).is_empty());
}

#[test]
fn mount_escapes_are_decoded() {
    use super::trashcan::unescape_mount;
    assert_eq!(
        unescape_mount("/mnt/a\\040b\\011c\\134d"),
        Path::new("/mnt/a b\tc\\d")
    );
    assert_eq!(unescape_mount("/plain"), Path::new("/plain"));
    assert_eq!(unescape_mount("/odd\\9"), Path::new("/odd\\9"));
    assert_eq!(unescape_mount("/end\\04"), Path::new("/end\\04"));
}

#[test]
fn trash_membership_by_path_shape() {
    use super::trashcan::is_in_trash_for;
    let home = Path::new("/home/u/.local/share/Trash/files");
    let check = |p: &str| is_in_trash_for(Path::new(p), home, 1000);
    assert!(check("/home/u/.local/share/Trash/files"));
    assert!(check("/home/u/.local/share/Trash/files/a/b"));
    assert!(!check("/home/u/.local/share/Trash/info/a.trashinfo"));
    assert!(!check("/home/u/.local/share/Trash"));
    assert!(!check("/home/u/.local/share/Trashy/files/a"));
    assert!(check("/mnt/usb/.Trash-1000/files/a"));
    assert!(!check("/mnt/usb/.Trash-1000/info/a.trashinfo"));
    assert!(!check("/mnt/usb/.Trash-1001/files/a"));
    assert!(check("/mnt/usb/.Trash/1000/files/a/b"));
    assert!(!check("/mnt/usb/.Trash/1001/files/a"));
    assert!(!check("/mnt/usb/.Trash/files/a"));
    assert!(!check("/mnt/usb/files/a"));
    assert!(!check("/home/u/.local/share/Trash/files/../../x"));
    assert!(!check("/mnt/.Trash-1000/files/../../x"));
    assert!(!is_in_trash_for(Path::new("/a"), Path::new(""), 1000));
}

#[test]
fn lookup_in_volume_trashes() {
    use super::trashcan::{lookup_with, volume_top};
    let t = Temp::new();
    let uid = uid();
    let top = t.dir("usb");
    let files = t.dir(&format!("usb/.Trash-{uid}/files"));
    t.dir(&format!("usb/.Trash-{uid}/info"));
    t.file(&format!("usb/.Trash-{uid}/files/a b"), "x");
    t.file(
        &format!("usb/.Trash-{uid}/info/a b.trashinfo"),
        "[Trash Info]\nPath=music/a%20b\nDeletionDate=2026-12-11T10:00:00\n",
    );
    assert_eq!(volume_top(&files, uid), Some(top.clone()));
    let found = lookup_with(&files, &files.join("a b"), Some(&top)).unwrap();
    assert_eq!(found.original, top.join("music/a b"));
    assert_eq!(
        found.info,
        t.path(&format!("usb/.Trash-{uid}/info/a b.trashinfo"))
    );
    // A relative path needs a drive, and must not climb out of it.
    assert!(lookup_with(&files, &files.join("a b"), None).is_none());
    t.file(
        &format!("usb/.Trash-{uid}/info/up.trashinfo"),
        "[Trash Info]\nPath=../../etc/passwd\n",
    );
    t.file(&format!("usb/.Trash-{uid}/files/up"), "");
    assert!(lookup_with(&files, &files.join("up"), Some(&top)).is_none());
    // The public entry point recognises the shape on its own.
    let found = lookup(&files.join("a b")).unwrap();
    assert_eq!(found.original, top.join("music/a b"));
    assert!(lookup(&files.join("nothing")).is_none());
    assert!(lookup(&t.path("usb/stray")).is_none());

    // The shared layout: $top/.Trash/$uid/files.
    let shared = t.dir(&format!("nas/.Trash/{uid}/files"));
    t.dir(&format!("nas/.Trash/{uid}/info"));
    t.file(&format!("nas/.Trash/{uid}/files/f"), "");
    t.file(
        &format!("nas/.Trash/{uid}/info/f.trashinfo"),
        "[Trash Info]\nPath=/abs/f\n",
    );
    assert_eq!(volume_top(&shared, uid), Some(t.path("nas")));
    assert_eq!(
        lookup(&shared.join("f")).unwrap().original,
        Path::new("/abs/f")
    );
    // Items that were trashed come back to the right place.
    let restored = ok(restore(&[lookup(&files.join("a b")).unwrap()]));
    assert_eq!(restored.created, [top.join("music/a b")]);
}

#[test]
fn volume_trash_round_trip_with_lookup() {
    let t = Temp::new();
    let item = t.file("usb/music/song", "s");
    let top = t.path("usb");
    let trash = volume_trash(&top).unwrap();
    put(
        &trash,
        &item,
        Path::new("music/song"),
        "2026-01-02T03:04:05",
    )
    .unwrap();
    let found = lookup(&trash.join("files/song")).unwrap();
    assert_eq!(found.original, item);
    ok(restore(&[found]));
    assert_eq!(read(&item), "s");
}

#[test]
fn emptying_trashes_never_follows_links() {
    use super::trashcan::empty_trash_in;
    let t = Temp::new();
    let uid = uid();
    let outside = t.file("outside/keep", "keep");
    let home = t.path("home/Trash");
    t.file("home/Trash/files/a", "a");
    t.file("home/Trash/files/d/x/y", "y");
    t.link("home/Trash/files/link", t.path("outside"));
    t.link("home/Trash/files/dir link", t.path("outside"));
    t.file("home/Trash/info/a.trashinfo", "i");
    t.file("home/Trash/directorysizes", "1 2 a");
    let vol = t.path(&format!("usb/.Trash-{uid}"));
    t.file(&format!("usb/.Trash-{uid}/files/b"), "b");
    t.file(&format!("usb/.Trash-{uid}/info/b.trashinfo"), "i");
    let bystander = t.file("usb/data", "data");

    let progress = Progress::default();
    let report = ok(empty_trash_in(
        &[home.join("files"), vol.join("files")],
        &progress,
    ));
    assert!(report.created.is_empty());
    assert_eq!(read(&outside), "keep");
    assert_eq!(read(&bystander), "data");
    for root in [&home, &vol] {
        assert_eq!(fs::read_dir(root.join("files")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(root.join("info")).unwrap().count(), 0);
    }
    assert!(!home.join("directorysizes").exists());
    // a, d/x/y, two links, info a, directorysizes, b, info b
    assert_eq!(load(&progress.total_files), 8);
    assert_eq!(load(&progress.done), 8);

    // Emptying again, or with missing folders, is fine.
    ok(empty_trash_in(&[home.join("files")], &Progress::default()));
    ok(empty_trash_in(
        &[t.path("gone/files")],
        &Progress::default(),
    ));
    // Anything not shaped like a trash is refused.
    let report = empty_trash_in(&[t.path("outside")], &Progress::default());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(read(&outside), "keep");
}

#[test]
fn emptying_can_be_cancelled() {
    use super::trashcan::empty_trash_in;
    let t = Temp::new();
    t.file("Trash/files/a", "a");
    t.file("Trash/files/__cancel__", "");
    t.file("Trash/files/z", "z");
    let progress = Progress::default();
    let report = empty_trash_in(&[t.path("Trash/files")], &progress);
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(progress.cancel.load(Ordering::Relaxed));
    assert!(fs::read_dir(t.path("Trash/files")).unwrap().count() > 0);
}

#[test]
fn trash_in_the_users_folder_on_another_drive_is_found() {
    use std::os::unix::fs::MetadataExt;
    let uid = fs::metadata("/proc/self").unwrap().uid();
    let top = std::env::temp_dir().join(format!("origin-drive-{}", std::process::id()));
    let _ = fs::remove_dir_all(&top);
    let files = top.join("@home/me/.local/share/Trash/files");
    fs::create_dir_all(&files).unwrap();
    fs::create_dir_all(top.join("@home/me/.local/share/Trash/info")).unwrap();
    fs::write(files.join("x"), "1").unwrap();
    let mounts = format!("/dev/sdz1 {} btrfs rw 0 0\n", top.display());
    let found = super::trashcan::trash_dirs_in(None, &mounts, uid);
    assert_eq!(found, [files.clone()]);
    assert!(super::trashcan::is_in_trash_for(
        &files.join("x"),
        Path::new(""),
        uid
    ));
    assert!(!super::trashcan::is_in_trash_for(
        &top.join("@home/me/doc"),
        Path::new(""),
        uid
    ));
    fs::remove_dir_all(top).unwrap();
}

/// Trashes a throwaway file on a real second drive and cleans up after itself.
/// Run with `ORIGIN_DRIVE_TEST=/path/in/your/folder/on/that/drive cargo test -- --ignored`.
#[test]
#[ignore]
fn trash_on_a_real_second_drive() {
    let Ok(dir) = std::env::var("ORIGIN_DRIVE_TEST") else {
        return;
    };
    let file = Path::new(&dir).join(format!("origin-trash-test-{}.txt", std::process::id()));
    fs::write(&file, "test").unwrap();
    let report = trash(&[file.clone()], &Progress::default());
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let item = &report.trashed[0];
    println!("trashed to {}", item.in_trash.display());
    assert!(!file.exists() && item.in_trash.exists());
    assert!(is_in_trash(&item.in_trash));
    assert!(trash_dirs().iter().any(|d| item.in_trash.starts_with(d)));
    let record = lookup(&item.in_trash).expect("a record to put it back");
    assert_eq!(record.original, file);
    let back = restore(&report.trashed);
    assert!(back.errors.is_empty() && file.exists());
    fs::remove_file(&file).unwrap();
    let _ = fs::remove_file(&item.info);
}
