//! The program itself, on whole small backups: genuine afio and star
//! archives, slices and lists on one medium or two, unpacked into file
//! systems of the test's own.
//!
//! What writes needs root, or a user namespace, and mounts of its own; where
//! neither is to be had the test says so and passes.  `BKO_MONDO_AFIO` and
//! `BKO_MONDO_STAR` name the programs where they aren't installed.

use bko_mondo::json::{self, Value};
use bko_mondo::md5::Md5;
use bko_mondo::sys;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher as _};
use std::io::Write as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const INSIDE: &str = "BKO_MONDO_TEST_INSIDE";

/// A directory that goes when the test ends.  The copy of a test that has
/// mounts of its own never deletes: the first one does, and doesn't see them.
struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Self {
        let dir = format!("bko-mondo-cli-{name}-{}", std::process::id());
        let p = std::env::temp_dir().join(dir);
        fs::create_dir(&p).unwrap();
        Self(p)
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        if std::env::var_os(INSIDE).is_none() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// The directory for the copy of the test that is root and has mounts of its
/// own; to the first one, which runs that copy, nothing.
fn as_root(test: &str) -> Option<Tmp> {
    if let Some(p) = std::env::var_os(INSIDE) {
        return Some(Tmp(p.into()));
    }
    let ns: &[&str] = if sys::is_root() {
        &["-m"]
    } else {
        &["-Urm", "--map-auto"]
    };
    let probe = Command::new("unshare").args(ns).arg("true").output();
    if !probe.is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: `unshare {}` doesn't work here", ns.join(" "));
        return None;
    }
    let tmp = Tmp::new(test);
    let out = Command::new("unshare")
        .args(ns)
        .arg(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(INSIDE, &tmp.0)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    for l in err.lines().filter(|l| l.starts_with("skipped")) {
        eprintln!("{l}");
    }
    assert!(
        out.status.success() && text.contains("1 passed"),
        "{text}{err}"
    );
    None
}

/// Runs a program that has to work, with INPUT on its stdin.
fn run(cmd: &mut Command, input: &[u8]) -> Vec<u8> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let feed = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    feed.join().unwrap().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd:?}: {err}");
    out.stdout
}

fn gzip(data: &[u8]) -> Vec<u8> {
    run(Command::new("gzip").arg("-c"), data)
}

fn mount(at: &Path, options: &str) {
    fs::create_dir_all(at).unwrap();
    let args = ["-t", "tmpfs", "-o", options, "tmpfs"];
    run(Command::new("mount").args(args).arg(at), b"");
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::read(dir.join(name)).unwrap()
}

/// The program VAR names, or NAME where it is usually installed.
fn program(var: &str, name: &str) -> Option<PathBuf> {
    let found = std::env::var_os(var).map_or_else(|| Path::new("/usr/bin").join(name), Into::into);
    if found.exists() {
        return Some(found);
    }
    eprintln!("skipped: no {name} here, and {var} doesn't name one");
    None
}

struct Ran {
    exit: i32,
    out: String,
    err: String,
}

impl Ran {
    /// The one JSON document on stdout.
    fn json(&self) -> Value {
        let v = json::parse(&self.out).unwrap_or_else(|e| panic!("{e:?}: {}", self.out));
        assert_eq!(v.get_u64("exit"), Some(self.exit.try_into().unwrap()));
        v
    }
}

fn mondo<S: AsRef<OsStr>>(args: &[S]) -> Ran {
    mondo_env(args, &[])
}

fn mondo_env<S: AsRef<OsStr>>(args: &[S], env: &[(&str, &str)]) -> Ran {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_bko-mondo"))
        .args(args)
        .env_remove("BKO_HOLT_NO_COMMIT")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    Ran {
        exit: status.code().unwrap(),
        out: String::from_utf8(stdout).unwrap(),
        err: String::from_utf8(stderr).unwrap(),
    }
}

/// The codes and paths of one of the report's lists.
fn items(doc: &Value, list: &str) -> Vec<(String, Option<String>)> {
    let text = |i: &Value, k: &str| i.get_str(k).map(ToString::to_string);
    let all = doc.arr_at(&[list, "items"]);
    assert_eq!(doc.u64_at(&[list, "unlisted"]), Some(0));
    all.iter()
        .map(|i| (text(i, "code").unwrap(), text(i, "path")))
        .collect()
}

fn own(want: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
    want.iter()
        .map(|(c, p)| ((*c).into(), (!p.is_empty()).then(|| (*p).into())))
        .collect()
}

/// A backup being put together, each medium a directory.
struct Backup {
    top: PathBuf,
    media: u32,
}

impl Backup {
    /// SETS sets and the big files BIGS on MEDIA media, with nothing on them
    /// yet but Mondo's records.
    fn new(top: PathBuf, media: u32, sets: u32, bigs: &[&str], lists: bool) -> Self {
        let b = Self { top, media };
        for m in 1..=media {
            fs::create_dir_all(b.dir(m).join("archives")).unwrap();
            b.put(m, "THIS-CD-NUMBER", m.to_string());
            b.put(m, "SERIAL-STRING", "one backup\n");
            if m < media {
                b.put(m, "NOT-THE-LAST", "");
            }
        }
        let rec = b.top.join("records");
        fs::create_dir_all(rec.join("tmp")).unwrap();
        let on = if lists { "TRUE" } else { "FALSE" };
        let cfg = format!(
            "last-filelist-number {}\nbackup-media-type iso\ndatestamp Tue Dec 22\n\
             differential 0\nacl {on}\nxattr {on}\n",
            sets - 1
        );
        fs::write(rec.join("tmp/mondorestore.cfg"), cfg).unwrap();
        let names: String = bigs.iter().flat_map(|n| [n, "\n"]).collect();
        fs::write(rec.join("tmp/biggielist.txt"), names).unwrap();
        fs::create_dir(b.dir(1).join("images")).unwrap();
        let mut tar = Command::new("tar");
        tar.arg("-C").arg(&rec).args(["-czf", "-", "./tmp"]);
        fs::write(b.dir(1).join("images/all.tar.gz"), run(&mut tar, b"")).unwrap();
        b
    }

    fn dir(&self, medium: u32) -> PathBuf {
        self.top.join(medium.to_string())
    }

    fn put(&self, medium: u32, name: &str, data: impl AsRef<[u8]>) {
        fs::write(self.dir(medium).join("archives").join(name), data).unwrap();
    }

    /// Big file N called NAME, in slices of PARTS, spread over the media.
    fn big(&self, n: u32, name: &str, parts: &[&[u8]]) {
        let slice = |i: usize| format!("slice-{n:07}.{i:05}.dat");
        let whole = parts.concat();
        self.put(1, &slice(0), slice0(name, &whole));
        for (i, p) in parts.iter().enumerate() {
            let m = u32::try_from(i).unwrap() % self.media + 1;
            self.put(m, &format!("{}.gz", slice(i + 1)), gzip(p));
        }
        self.put(self.media, &slice(parts.len() + 1), "");
    }

    /// `COMMAND`, the media with the last one first, then MORE.
    fn mondo(&self, command: &str, more: &[&str]) -> Ran {
        self.mondo_env(command, more, &[])
    }

    fn mondo_env(&self, command: &str, more: &[&str], env: &[(&str, &str)]) -> Ran {
        let mut args = vec![command.to_string()];
        for m in (1..=self.media).rev() {
            args.push("--media".into());
            args.push(self.dir(m).to_str().unwrap().into());
        }
        args.extend(more.iter().map(ToString::to_string));
        mondo_env(&args, env)
    }

    /// `unpack` into TARGET, with its JSON document.
    fn unpack(&self, target: &Path) -> (Ran, Value) {
        let ran = self.mondo("unpack", &["--json", "--target", target.to_str().unwrap()]);
        let doc = ran.json();
        (ran, doc)
    }
}

/// Slice 0 as an x86-64 Mondo writes it, from the real one: 0600, 1:2, a
/// time with nanoseconds, all its blocks there.
fn slice0(name: &str, data: &[u8]) -> Vec<u8> {
    let mut b = fixture("slices/x86_64.dat");
    let mut set = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    set(0, name.as_bytes());
    set(name.len(), &[0]);
    let mut m = Md5::new();
    m.update(data);
    set(512, hex(&m.finish()).as_bytes());
    let long = |v: u64| v.to_le_bytes();
    set(600, &long(1)); // links
    set(608, &0o100_600u32.to_le_bytes());
    set(612, &1u32.to_le_bytes());
    set(616, &2u32.to_le_bytes());
    set(632, &long(data.len() as u64));
    set(648, &long((data.len() as u64).div_ceil(512)));
    set(672, &long(1_600_000_000));
    set(680, &long(123_456_789));
    b
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// One entry of the oldest of afio's forms, for what afio won't make.
fn member(ino: u32, mode: u32, name: &str, data: &[u8]) -> Vec<u8> {
    let mut m = format!(
        "0707070000{ino:06o}{mode:06o}{:06o}{:06o}{:06o}{:06o}{:011o}{:06o}{:011o}",
        0,
        0,
        1,
        0,
        1_600_000_000,
        name.len() + 1,
        data.len()
    )
    .replacen("0707070000", "070707000001", 1)
    .into_bytes();
    m.extend_from_slice(name.as_bytes());
    m.push(0);
    m.extend_from_slice(data);
    m
}

fn archive(members: &[Vec<u8>]) -> Vec<u8> {
    let mut a = members.concat();
    a.extend(member(0, 0, "TRAILER!!!", b""));
    a
}

/// The names of `fixtures/afio/tree.afio.*`, as Mondo's list has them.
fn tree_list() -> Vec<u8> {
    let mut l = b"/\n/a/tab\there \xff\n".to_vec();
    for n in [
        "", "/small", "/text", "/x.z", "/y.gz", "/empty", "/h1", "/h2", "/e1", "/e2", "/abs",
        "/up", "/s1", "/s2", "/fifo", "/sock", "/1960", "/2050", "/setuid", "/dir",
    ] {
        l.extend(format!("/a{n}\n").bytes());
    }
    l
}

fn xattr(top: &Path, dir: &str, name: &str, attr: &str) -> Option<Vec<u8>> {
    let dir = File::open(top.join(dir)).unwrap();
    sys::get_xattr(&dir, name.as_bytes(), attr.as_bytes()).unwrap()
}

/// Two media: genuine afio sets of two compressors, a big file over both
/// media, attribute lists.
fn two_media(top: PathBuf) -> Backup {
    let b = Backup::new(top, 2, 2, &["/boot/big"], true);
    b.put(1, "0.afio.gz", fixture("afio/tree.afio.gz"));
    b.put(1, "filelist.0", tree_list());
    let attrs = "# file: a/small\nuser.x=0x0041\nsecurity.capability=\
                 0x0100000200200000000000000000000000000000\n\n# file: a/dir\nuser.d=0x\n\n";
    b.put(1, "xattr_list.0.gz", gzip(attrs.as_bytes()));
    let acl = "# file: a/dir\n# owner: root\n# group: root\n# flags: --t\nuser::rwx\n\
               group::rwx\nother::rwx\ndefault:user::rwx\ndefault:group::r-x\ndefault:other::---\n\n";
    b.put(1, "acl_list.0.gz", gzip(acl.as_bytes()));
    // The second set makes a file in /a after the first gave it its time.
    let set = [member(9, 0o100_640, "a/later", b"later\n")];
    b.put(2, "1.afio.gz", archive(&set));
    b.put(2, "filelist.1", "/a/later\n");
    b.put(2, "xattr_list.1.gz", gzip(b""));
    b.put(2, "acl_list.1.gz", gzip(b""));
    b.big(0, "/boot/big", &[b"first ", b"second ", b"third"]);
    let attrs = b"# file: boot/big\nuser.big=0x01\n\n";
    b.put(2, "xattr_list.big.gz", gzip(attrs));
    b.put(2, "acl_list.big.gz", gzip(b""));
    b
}

#[test]
fn check_reads_two_media_in_any_order_and_needs_no_root() {
    let tmp = Tmp::new("check");
    let b = two_media(tmp.join("m"));
    let ran = b.mondo("check", &[]);
    assert_eq!(ran.exit, 0, "{}{}", ran.out, ran.err);
    assert!(
        ran.out
            .starts_with("Mondo backup: 2 media, 2 file sets, 1 big file, made Tue")
    );
    assert!(
        ran.out.ends_with("\nNo damage found in the backup.\n"),
        "{}",
        ran.out
    );
    assert!(ran.err.contains("bko-mondo check: 0%, "), "{}", ran.err);

    let ran = b.mondo("check", &["--json"]);
    let doc = ran.json();
    assert_eq!(doc.get_str("format"), Some("bko-mondo-check"));
    assert_eq!(doc.u64_at(&["media", "count"]), Some(2));
    assert_eq!(doc.u64_at(&["counts", "sets"]), Some(2));
    assert_eq!(doc.u64_at(&["counts", "big_files"]), Some(1));
    assert_eq!(items(&doc, "incomplete"), []);

    // One bit of the big file: found, and by what.
    let slice = b.dir(2).join("archives/slice-0000000.00002.dat.gz");
    let mut data = fs::read(&slice).unwrap();
    let last = data.len() - 9;
    data[last] ^= 1;
    fs::write(&slice, data).unwrap();
    let ran = b.mondo("check", &["--json"]);
    assert_eq!(ran.exit, 4);
    let want = own(&[("data_damaged", "/boot/big")]);
    assert_eq!(items(&ran.json(), "incomplete"), want);
}

#[test]
fn what_cannot_start_says_why_in_one_document() {
    let tmp = Tmp::new("refusals");
    let b = two_media(tmp.join("m"));
    let one = b.dir(1);
    let one = one.to_str().unwrap();
    let error = |args: &[&str], exit: i32| {
        let ran = mondo(args);
        assert_eq!(ran.exit, exit, "{}", ran.err);
        let doc = ran.json();
        assert_eq!(doc.get_str("format"), Some("bko-mondo-error"));
        assert!(ran.err.contains(doc.get_str("text").unwrap()));
        doc.get_str("code").unwrap().to_string()
    };
    assert_eq!(error(&["unpack", "--json"], 2), "usage");
    assert_eq!(error(&["restore", "--json"], 2), "usage");
    let missing = ["check", "--json", "--media", one];
    assert_eq!(error(&missing, 3), "medium_missing");
    let none = ["check", "--json", "--media", "/nonexistent"];
    assert_eq!(error(&none, 3), "not_a_medium");
    // Without --json nothing is on stdout.
    let ran = mondo(&["check", "--media", one]);
    assert_eq!((ran.exit, ran.out.as_str()), (3, ""));
    if sys::is_root() {
        eprintln!("skipped: root can't be refused for not being root");
        return;
    }
    let to = tmp.join("t");
    fs::create_dir(&to).unwrap();
    let ran = b.mondo("unpack", &["--json", "--target", to.to_str().unwrap()]);
    assert_eq!(ran.exit, 3);
    assert_eq!(ran.json().get_str("code"), Some("not_root"));
}

#[test]
fn a_backup_on_two_media_comes_back() {
    let Some(tmp) = as_root("a_backup_on_two_media_comes_back") else {
        return;
    };
    let b = two_media(tmp.join("m"));
    let t = tmp.join("t");
    let to = t.to_str().unwrap();
    let refused = |more: &[&str]| {
        let ran = b.mondo("unpack", &[&["--json", "--target", to], more].concat());
        assert_eq!(ran.exit, 3, "{}", ran.err);
        ran.json().get_str("code").unwrap().to_string()
    };
    fs::create_dir(&t).unwrap();
    assert_eq!(refused(&[]), "target"); // nothing mounted there
    mount(&t, "size=16m,mode=755");
    mount(&t.join("boot"), "size=16m,mode=700");
    fs::write(t.join("old"), "").unwrap();
    assert_eq!(refused(&["--dry-run"]), "target"); // not empty
    fs::remove_file(t.join("old")).unwrap();

    // Neither way of only looking writes anything.
    for (more, env) in [
        (&["--dry-run", "--target", to][..], &[][..]),
        (&["--target", to], &[("BKO_HOLT_NO_COMMIT", "1")]),
    ] {
        let ran = b.mondo_env("unpack", more, env);
        assert_eq!(ran.exit, 0, "{}", ran.err);
        assert!(ran.out.contains("Dry run: nothing was written."));
        assert_eq!(fs::read_dir(&t).unwrap().count(), 1);
    }

    let (ran, doc) = b.unpack(&t);
    assert_eq!(items(&doc, "incomplete"), [], "{}", ran.err);
    assert_eq!(ran.exit, 0);
    assert_eq!(doc.get_str("target"), Some(to));
    let notes = own(&[
        ("split_link", "/a/h1"),
        ("split_link", "/a/h2"),
        ("no_checksum", ""),
    ]);
    assert_eq!(items(&doc, "notes"), notes);
    for (what, n) in [
        ("sets", 2),
        ("files", 12),
        ("big_files", 1),
        ("dirs", 3),
        ("symlinks", 3),
        ("hard_links", 3),
        ("specials", 2),
        ("xattrs", 4),
        ("acls", 1),
    ] {
        assert_eq!(doc.u64_at(&["counts", what]), Some(n), "{what}");
    }

    let meta = |n: &str| t.join(n).symlink_metadata().unwrap();
    let big = meta("boot/big");
    assert_ne!(big.dev(), meta("a").dev());
    assert_eq!(fs::read(t.join("boot/big")).unwrap(), b"first second third");
    assert_eq!((big.mode(), big.uid(), big.gid()), (0o100_600, 1, 2));
    assert_eq!(
        (big.mtime(), big.mtime_nsec()),
        (1_600_000_000, 123_456_789)
    );
    assert_eq!(xattr(&t, "boot", "big", "user.big").unwrap(), [1]);
    assert_eq!(xattr(&t, "a", "small", "user.x").unwrap(), [0, 0x41]);
    assert_eq!(xattr(&t, "a", "dir", "user.d").unwrap(), b"");
    assert!(xattr(&t, "a", "small", "security.capability").is_some());
    assert!(xattr(&t, "a", "dir", "system.posix_acl_default").is_some());
    // /a's own time, though the second set wrote into it.
    assert_eq!(fs::read(t.join("a/later")).unwrap(), b"later\n");
    assert_eq!(meta("a").mtime(), 1_580_702_706);
    assert_eq!(meta("a/setuid").mode(), 0o104_755);

    // It isn't empty now, and nothing in it is touched.
    assert_eq!(refused(&[]), "target");
    assert_eq!(fs::read(t.join("a/small")).unwrap(), b"hello\n");
}

#[test]
fn a_path_in_two_sets_has_only_the_later_ones_attributes() {
    let Some(tmp) = as_root("a_path_in_two_sets_has_only_the_later_ones_attributes") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 2, &[], true);
    for (n, what) in ["old", "new"].iter().enumerate() {
        let set = [
            member(1, 0o040_755, "d", b""),
            member(2, 0o100_644, "f", what.as_bytes()),
        ];
        b.put(1, &format!("{n}.afio.gz"), archive(&set));
        b.put(1, &format!("filelist.{n}"), "/d\n/f\n");
        let attrs = format!("# file: d\nuser.{what}=0x01\n\n# file: f\nuser.{what}=0x01\n\n");
        b.put(1, &format!("xattr_list.{n}.gz"), gzip(attrs.as_bytes()));
        b.put(1, &format!("acl_list.{n}.gz"), gzip(b""));
    }
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 0, "{}", ran.out);
    assert_eq!(
        items(&doc, "notes"),
        own(&[("repeated", "/f"), ("no_checksum", "")])
    );
    assert_eq!(fs::read(t.join("f")).unwrap(), b"new");
    let has = |n: &str, a: &str| xattr(&t, ".", n, a).is_some();
    assert!(!has("f", "user.old") && has("f", "user.new"));
    // The directory is one and the same.
    assert!(has("d", "user.old") && has("d", "user.new"));
}

#[test]
fn a_damaged_set_costs_what_follows_in_it_and_no_more() {
    let Some(tmp) = as_root("a_damaged_set_costs_what_follows_in_it_and_no_more") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 2, &["/big", "/gone"], false);
    let set = [member(1, 0o100_644, "one", b"1"), b"garbage".to_vec()];
    b.put(1, "0.afio.gz", set.concat());
    b.put(1, "filelist.0", "/one\n/two\n");
    let set = [member(3, 0o100_644, "three", b"3")];
    b.put(1, "1.afio.gz", archive(&set));
    b.put(1, "filelist.1", "/three\n/four\n/dev/x\n");
    b.big(0, "/big", &[b"whole"]);
    let mut other = slice0("/big", b"other");
    other[632..640].copy_from_slice(&5u64.to_le_bytes());
    b.put(1, "slice-0000000.00000.dat", other);
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 4);
    let lost = own(&[
        ("big_file_missing", "/gone"),
        ("set_damaged", ""),
        ("after_damage", "/two"),
        ("not_in_set", "/four"),
        ("mismatch", "/big"),
    ]);
    assert_eq!(items(&doc, "incomplete"), lost);
    // No lists, and a device that came and went.
    let notes = own(&[
        ("records", ""),
        ("device_gone", "/dev/x"),
        ("no_checksum", ""),
    ]);
    assert_eq!(items(&doc, "notes"), notes);
    assert!(doc.at(&["stopped"]).unwrap().is_null());
    for (n, want) in [("one", "1"), ("three", "3"), ("big", "whole")] {
        assert_eq!(fs::read_to_string(t.join(n)).unwrap(), want, "{n}");
    }
    // `check` finds the same without writing.
    let ran = b.mondo("check", &["--json"]);
    assert_eq!(ran.exit, 4);
    assert_eq!(items(&ran.json(), "incomplete"), lost);
    let text = b.mondo("check", &[]).out;
    assert!(text.contains("\n  /two: it is listed"), "{text}");
}

#[test]
fn nothing_in_a_backup_reaches_out_of_the_target() {
    let Some(tmp) = as_root("nothing_in_a_backup_reaches_out_of_the_target") else {
        return;
    };
    let out = tmp.join("outside");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("mine"), "mine").unwrap();
    let b = Backup::new(tmp.join("m"), 1, 1, &["/../outside/big", "/link/big"], true);
    let to = out.to_str().unwrap();
    let set = [
        member(1, 0o120_777, "link", to.as_bytes()),
        member(2, 0o100_644, "link/new", b"x"),
        member(3, 0o100_644, "link/mine", b"x"),
        member(4, 0o100_644, "../outside/mine", b"x"),
        member(5, 0o100_644, "a/../../outside/mine", b"x"),
        member(6, 0o040_777, "link", b""),
        member(7, 0o100_644, "after", b"x"),
    ];
    // The first name again, as a link, for the big file to go through.
    let set = [&set[..], &[member(8, 0o120_777, "l2", to.as_bytes())]].concat();
    b.put(1, "0.afio.gz", archive(&set));
    let names =
        "/link\n/link/new\n/link/mine\n/../outside/mine\n/a/../../outside/mine\n/after\n/l2\n";
    b.put(1, "filelist.0", names);
    let attrs = "# file: l2/mine\nuser.x=0x01\n\n# file: ../outside/mine\nuser.x=0x01\n\n";
    b.put(1, "xattr_list.0.gz", gzip(attrs.as_bytes()));
    b.put(1, "acl_list.0.gz", gzip(b""));
    b.put(1, "xattr_list.big.gz", gzip(b""));
    b.big(0, "/../outside/big", &[b"x"]);
    b.big(1, "/l2/big", &[b"x"]);
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 4);
    let lost = items(&doc, "incomplete");
    let has = |c: &str, p: &str| lost.contains(&(c.into(), Some(p.into())));
    assert!(has("not_created", "/link/new"), "{lost:?}");
    assert!(has("not_created", "/link/mine"), "{lost:?}");
    assert!(has("bad_name", "/../outside/mine"), "{lost:?}");
    assert!(has("bad_name", "/a/../../outside/mine"), "{lost:?}");
    assert!(has("type_conflict", "/link"), "{lost:?}");
    assert!(has("bad_name", "/../outside/big"), "{lost:?}");
    assert!(has("not_created", "/l2/big"), "{lost:?}");
    assert!(has("no_such_path", "/l2/mine"), "{lost:?}");
    assert_eq!(fs::read(t.join("after")).unwrap(), b"x");
    let there: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(there, ["mine"]);
    assert_eq!(fs::read(out.join("mine")).unwrap(), b"mine");
    assert_eq!(xattr(&out, ".", "mine", "user.x"), None);
}

#[test]
fn a_full_target_stops_the_run_and_says_where() {
    let Some(tmp) = as_root("a_full_target_stops_the_run_and_says_where") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &["/big"], false);
    b.put(1, "0.afio.gz", fixture("afio/tree.afio.gz"));
    b.put(1, "filelist.0", tree_list());
    b.big(0, "/big", &[&vec![7; 3 << 20]]);
    let t = tmp.join("t");
    mount(&t, "size=1m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 1);
    let why = doc.get_str("stopped").unwrap();
    assert!(why.starts_with("/big: ") && why.contains("tmpfs"), "{why}");
    assert!(
        ran.err.contains("bko-mondo: stopped: /big: "),
        "{}",
        ran.err
    );
    assert_eq!(doc.u64_at(&["counts", "sets"]), Some(1));
}

/// What a tree holds, by path, and which names are one file.  Without
/// `ALL_TIMES` those of directories and symbolic links are left out.
fn tree(top: &Path, all_times: bool) -> BTreeMap<Vec<u8>, String> {
    let mut all = BTreeMap::new();
    let mut first = BTreeMap::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        let at = top.join(&rel);
        let m = at.symlink_metadata().unwrap();
        let kind = m.file_type();
        let what = if kind.is_dir() {
            let mut names: Vec<_> = fs::read_dir(&at).unwrap().map(|e| e.unwrap()).collect();
            names.sort_by_key(fs::DirEntry::file_name);
            todo.extend(names.iter().rev().map(|e| rel.join(e.file_name())));
            "dir".into()
        } else if kind.is_symlink() {
            hex(&fs::read_link(&at).unwrap().into_os_string().into_vec())
        } else if kind.is_file() {
            // std's, which is quick in a debug build too.
            let mut sum = DefaultHasher::new();
            sum.write(&fs::read(&at).unwrap());
            format!("{} bytes, {:x}", m.len(), sum.finish())
        } else {
            format!("fifo {} socket {}", kind.is_fifo(), kind.is_socket())
        };
        let time = if (kind.is_dir() || kind.is_symlink()) && !all_times {
            0
        } else {
            m.mtime()
        };
        let path = rel.into_os_string().into_vec();
        let one = if kind.is_dir() {
            path.clone()
        } else {
            first.entry(m.ino()).or_insert_with(|| path.clone()).clone()
        };
        let about = format!(
            "{:o} {}:{} {time} {what}, one with {}",
            m.mode(),
            m.uid(),
            m.gid(),
            String::from_utf8_lossy(&one)
        );
        all.insert(path, about);
    }
    all
}

fn same(a: &BTreeMap<Vec<u8>, String>, b: &BTreeMap<Vec<u8>, String>) {
    let differ = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k));
    let differ: Vec<_> = differ
        .map(|k| (String::from_utf8_lossy(k), a.get(k), b.get(k)))
        .collect();
    assert!(differ.is_empty(), "{differ:#?}");
}

/// The programs' own unpacking of their own archives against ours.
#[test]
fn the_same_tree_as_afio_and_star_give() {
    let Some(tmp) = as_root("the_same_tree_as_afio_and_star_give") else {
        return;
    };
    let mount_at = |n: &str| {
        let at = tmp.join(n);
        mount(&at, "size=32m,mode=755");
        at
    };
    if let Some(afio) = program("BKO_MONDO_AFIO", "afio") {
        for suffix in ["gz", "bz2", "lzma", "xz", "none"] {
            let theirs = mount_at(&format!("afio-{suffix}"));
            let set = fixture(&format!("afio/tree.afio.{suffix}"));
            let from = tmp.join(&format!("set.{suffix}"));
            fs::write(&from, &set).unwrap();
            let mut cmd = Command::new(&afio);
            cmd.args(["-i", "-b", "5120", "-M", "16m", "-c", "8"]);
            // Without this it rewrites the links that lead out.
            cmd.args(["-8", "allowinsecuresymlinks"]);
            match suffix {
                "gz" => cmd.args(["-Z", "-P", "gzip"]),
                "bz2" => cmd.args(["-Z", "-P", "bzip2"]),
                // With -Z it would take the real x.z for a packed x.
                "none" => &mut cmd,
                program => cmd.args(["-Z", "-P", program]),
            };
            cmd.arg(&from).current_dir(&theirs);
            run(&mut cmd, b"");
            let b = Backup::new(tmp.join(&format!("m-{suffix}")), 1, 1, &[], false);
            let ext = if suffix == "none" { "" } else { suffix };
            b.put(1, &format!("0.afio.{ext}"), &set);
            b.put(1, "filelist.0", tree_list());
            let ours = mount_at(&format!("ours-{suffix}"));
            let (ran, _) = b.unpack(&ours);
            assert_eq!(ran.exit, 0, "{suffix}: {}", ran.out);
            // It sets the mode before the data, and outside the first user
            // namespace a write takes setuid away, root or not.
            run(
                Command::new("chmod")
                    .arg("4755")
                    .arg(theirs.join("a/setuid")),
                b"",
            );
            // It never sets a link's time, and changes a directory's by what
            // it puts there after.
            same(&tree(&theirs, false), &tree(&ours, false));
        }
    }
    if let Some(star) = program("BKO_MONDO_STAR", "star") {
        let theirs = mount_at("star");
        let from = tmp.join("set.star");
        let packed = fixture("star/tree.star.gz");
        fs::write(&from, run(Command::new("bzip2").arg("-dc"), &packed)).unwrap();
        let mut cmd = Command::new(&star);
        cmd.args(["-x", "-p", "-acl", "-xattr-linux", "-no-secure-links"])
            .arg(format!("file={}", from.display()))
            .env("LC_ALL", "C.UTF-8")
            .current_dir(&theirs);
        run(&mut cmd, b"");
        let b = Backup::new(tmp.join("m-star"), 1, 1, &[], false);
        b.put(1, "0.star.gz", &packed);
        b.put(1, "filelist.0", fixture("star/tree.list"));
        let ours = mount_at("ours-star");
        let (ran, _) = b.unpack(&ours);
        assert_eq!(ran.exit, 0, "{}", ran.out);
        // These aren't in the set: each program made them when it ran.
        for top in [&theirs, &ours] {
            let made = ["mnt/t", "mnt", "."].map(|d| top.join(d));
            run(Command::new("touch").args(["-d", "@0"]).args(made), b"");
        }
        same(&tree(&theirs, true), &tree(&ours, true));
    }
}

/// A tree of files of every kind through afio, called as Mondo calls it, and
/// back.
#[test]
fn a_tree_goes_through_afio_and_comes_back() {
    let Some(tmp) = as_root("a_tree_goes_through_afio_and_comes_back") else {
        return;
    };
    let Some(afio) = program("BKO_MONDO_AFIO", "afio") else {
        return;
    };
    let src = tmp.join("src");
    mount(&src, "size=64m,mode=751");
    let at = |n: &str| src.join(n);
    fs::create_dir_all(at("d/e")).unwrap();
    fs::write(at("d/text"), "some text\n".repeat(3000)).unwrap();
    fs::write(at("d/tiny"), "x").unwrap();
    fs::write(at("d/real.z"), "not compressed\n".repeat(500)).unwrap();
    fs::write(at("d/none"), "").unwrap();
    fs::hard_link(at("d/text"), at("d/e/again")).unwrap();
    symlink("/nowhere/../at/all", at("d/link")).unwrap();
    // Past Mondo's limit for a big file, with little in it.
    let sparse = File::create(at("d/sparse")).unwrap();
    sparse.set_len(66 << 20).unwrap();
    std::os::unix::fs::FileExt::write_all_at(&sparse, b"near the end", 65 << 20).unwrap();
    std::os::unix::fs::chown(at("d/tiny"), Some(3000), Some(4)).unwrap();
    let sh = "mkfifo d/fifo; chmod 4711 d/tiny; chmod 1777 d/e; \
              find . -depth -exec touch -h -d '2021-03-04 05:06:07' {} +";
    run(Command::new("sh").args(["-c", sh]).current_dir(&src), b"");

    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let names: Vec<_> = tree(&src, true).into_keys().collect();
    let lines = |before: &str| {
        let line = |n: &Vec<u8>| [before.as_bytes(), n, b"\n"].concat();
        names.iter().flat_map(line).collect::<Vec<u8>>()
    };
    b.put(1, "filelist.0", lines("/"));
    let list = String::from_utf8(lines(""))
        .unwrap()
        .replacen('\n', ".\n", 1);
    let mut cmd = Command::new(&afio);
    cmd.args([
        "-o", "-b", "5120", "-M", "16m", "-Z", "-P", "gzip", "-G", "3", "-T", "3k",
    ])
    .arg(b.dir(1).join("archives/0.afio.gz"))
    .current_dir(&src);
    run(&mut cmd, list.as_bytes());
    let t = tmp.join("t");
    mount(&t, "size=64m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 0, "{}", ran.out);
    let notes = own(&[
        ("records", ""),
        ("made_sparse", "/d/sparse"),
        ("no_checksum", ""),
    ]);
    assert_eq!(items(&doc, "notes"), notes);
    same(&tree(&src, true), &tree(&t, true));
    let blocks = |top: &Path| top.join("d/sparse").metadata().unwrap().blocks();
    assert_eq!(blocks(&t), blocks(&src));
}

/// Each name of a linked file has the same mode, owner and time in star's
/// headers, whatever they are: no link is taken for another file's.
#[test]
fn linked_files_go_through_star_and_come_back() {
    let Some(tmp) = as_root("linked_files_go_through_star_and_come_back") else {
        return;
    };
    let Some(star) = program("BKO_MONDO_STAR", "star") else {
        return;
    };
    let src = tmp.join("src");
    mount(&src, "size=16m,mode=751");
    let sh = "mkdir d e; echo x >d/plain; echo x >d/old; echo x >d/later; echo x >d/setuid; \
              : >d/empty; ln -s to d/link; mkfifo d/fifo; echo x >d/owned; \
              chown 60000:50000 d/owned; chown -h 7:8 d/link; chmod 6751 d/setuid; \
              touch -d '2021-03-04 05:06:07.123456789' d/plain; touch -d '1960-01-01' d/old; \
              touch -d '2150-01-01 00:00:00.5' d/later; \
              long=$(printf '%0120d' 0); echo x >\"d/$long\"; \
              for f in d/*; do ln \"$f\" \"e/${f#d/}\"; ln \"$f\" \"e/${f#d/}2\"; done";
    run(Command::new("sh").args(["-ec", sh]).current_dir(&src), b"");
    let names: Vec<_> = tree(&src, true).into_keys().collect();
    let lines = |before: &str| {
        let line = |n: &Vec<u8>| [before.as_bytes(), n, b"\n"].concat();
        let names = names.iter().filter(|n| !n.is_empty());
        names.flat_map(line).collect::<Vec<u8>>()
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    b.put(1, "filelist.0", lines("/"));
    let mut cmd = Command::new(&star);
    cmd.args(["-c", "H=exustar", "-acl", "list=-"])
        .arg(format!("file={}/archives/0.star.", b.dir(1).display()))
        .env("LC_ALL", "C.UTF-8")
        .current_dir(&src);
    run(&mut cmd, &lines(""));
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!((ran.exit, items(&doc, "incomplete")), (0, vec![]));
    assert_eq!(doc.u64_at(&["counts", "hard_links"]), Some(18));
    run(
        Command::new("touch").args(["-d", "@0"]).args([&src, &t]),
        b"",
    );
    run(Command::new("chmod").arg("755").args([&src, &t]), b"");
    same(&tree(&src, true), &tree(&t, true));
}

/// afio cuts a long link's target and says nothing.
#[test]
fn a_link_afio_cut_is_not_passed_off_as_restored() {
    let Some(tmp) = as_root("a_link_afio_cut_is_not_passed_off_as_restored") else {
        return;
    };
    let Some(afio) = program("BKO_MONDO_AFIO", "afio") else {
        return;
    };
    let src = tmp.join("src");
    fs::create_dir(&src).unwrap();
    symlink("x".repeat(1499), src.join("long")).unwrap();
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let mut cmd = Command::new(&afio);
    cmd.args(["-o", "-b", "5120", "-Z", "-P", "gzip"])
        .arg(b.dir(1).join("archives/0.afio.gz"))
        .current_dir(&src);
    run(&mut cmd, b"long\n");
    b.put(1, "filelist.0", "/long\n");
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    let to = fs::read_link(t.join("long")).unwrap();
    assert_eq!((ran.exit, to.as_os_str().len()), (4, 1023));
    let want = own(&[("data_damaged", "/long")]);
    assert_eq!(items(&doc, "incomplete"), want);
    assert_eq!(b.mondo("check", &[]).exit, 4);
}

/// What the backup can't show to be damaged is said, not called sound.
#[test]
fn data_without_a_checksum_are_named_as_such() {
    let tmp = Tmp::new("sums");
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    b.put(
        1,
        "0.afio.gz",
        archive(&[member(2, 0o100_600, "f", b"abc")]),
    );
    b.put(1, "filelist.0", "/f\n");
    let ran = b.mondo("check", &["--json"]);
    let doc = ran.json();
    assert_eq!(ran.exit, 0);
    assert_eq!(doc.u64_at(&["counts", "no_checksum"]), Some(1));
    assert_eq!(doc.u64_at(&["counts", "no_checksum_bytes"]), Some(3));
    let text = b.mondo("check", &[]).out;
    let want = "no checksum for the data of 1 files (3 bytes)";
    assert!(text.contains(want) && text.contains("modes"), "{text}");
}

/// The kernel drops setgid without a word where the group is a foreign one
/// and the right to set it is missing: a file system that stores another
/// mode than it was given.
#[test]
fn a_mode_stored_otherwise_is_reported() {
    let Some(tmp) = as_root("a_mode_stored_otherwise_is_reported") else {
        return;
    };
    let less = ["--inh-caps=-fsetid", "--bounding-set=-fsetid"];
    let can = Command::new("setpriv").args(less).arg("true").output();
    if !can.is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: `setpriv` doesn't work here");
        return;
    }
    let b = Backup::new(tmp.join("m"), 1, 1, &["/big"], false);
    b.put(1, "0.afio.gz", archive(&[]));
    b.put(1, "filelist.0", "");
    b.big(0, "/big", &[b"data"]);
    let mut first = slice0("/big", b"data"); // group 2
    first[608..612].copy_from_slice(&0o102_755u32.to_le_bytes());
    b.put(1, "slice-0000000.00000.dat", first);
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let out = Command::new("setpriv")
        .args(less)
        .arg(env!("CARGO_BIN_EXE_bko-mondo"))
        .args(["unpack", "--json", "--media"])
        .arg(b.dir(1))
        .arg("--target")
        .arg(&t)
        .output()
        .unwrap();
    let doc = json::parse(&String::from_utf8(out.stdout).unwrap()).unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(doc.at(&["incomplete"]).is_some(), "{err}");
    assert_eq!(items(&doc, "incomplete"), own(&[("mode", "/big")]));
    let mode = t.join("big").metadata().unwrap().mode();
    assert_eq!((out.status.code(), mode), (Some(4), 0o100_755));
}

#[test]
fn a_damaged_list_is_called_by_its_name() {
    let Some(tmp) = as_root("a_damaged_list_is_called_by_its_name") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &[], true);
    b.put(1, "0.afio.gz", archive(&[member(2, 0o100_600, "f", b"")]));
    b.put(1, "filelist.0", "/f\n");
    b.put(1, "xattr_list.0.gz", "");
    b.put(1, "acl_list.0.gz", "");
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    let texts = |doc: &Value| -> Vec<String> {
        let all = doc.arr_at(&["incomplete", "items"]);
        let text = |i: &Value| i.get_str("text").unwrap().to_string();
        all.iter().map(text).collect()
    };
    let got = texts(&doc);
    assert_eq!((ran.exit, got.len()), (4, 2));
    assert!(got[0].contains("the xattr list") && got[1].contains("the ACL list"));
    assert_eq!(texts(&b.mondo("check", &["--json"]).json()), got);
}

#[test]
fn big_files_that_were_one_come_back_on_two_file_systems() {
    let Some(tmp) = as_root("big_files_that_were_one_come_back_on_two_file_systems") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &["/a", "/boot/b", "/boot/c"], false);
    b.put(1, "0.afio.gz", archive(&[]));
    b.put(1, "filelist.0", "");
    for (n, name) in [(0, "/a"), (1, "/boot/b"), (2, "/boot/c")] {
        b.big(n, name, &[b"whole"]);
        let mut first = slice0(name, b"whole");
        first[600..608].copy_from_slice(&3u64.to_le_bytes()); // links
        b.put(1, &format!("slice-{n:07}.00000.dat"), first);
    }
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    mount(&t.join("boot"), "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 0, "{}", ran.out);
    assert_eq!(doc.u64_at(&["counts", "big_files"]), Some(2));
    assert_eq!(doc.u64_at(&["counts", "hard_links"]), Some(1));
    let notes = items(&doc, "notes");
    for name in ["/boot/b", "/boot/c"] {
        assert!(notes.contains(&("split_link".into(), Some(name.into()))));
    }
    let m = t.join("boot/b").metadata().unwrap();
    assert_eq!(fs::read(t.join("boot/b")).unwrap(), b"whole");
    assert_eq!((m.uid(), m.mtime_nsec()), (1, 123_456_789));
    let c = t.join("boot/c").metadata().unwrap();
    assert_eq!((m.nlink(), m.ino()), (2, c.ino()));
}

#[test]
fn the_text_for_people_is_all_there() {
    let ran = mondo(&["--help"]);
    assert!(ran.exit == 0 && ran.out.starts_with("Usage: bko-mondo unpack"));
    let ran = mondo(&["--version"]);
    let want = format!("bko-mondo {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!((ran.exit, ran.out), (0, want));
    assert!(
        mondo(&["--license"])
            .out
            .contains("GNU GENERAL PUBLIC LICENSE")
    );
    // A name that isn't UTF-8 is an argument like any other.
    let odd = OsStr::from_bytes(b"/nonexistent\xff");
    let ran = mondo(&[OsStr::new("check"), OsStr::new("--media"), odd]);
    assert_eq!(ran.exit, 3);
}
