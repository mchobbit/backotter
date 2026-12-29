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
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher as _};
use std::io::{Read as _, Write as _};
use std::os::fd::AsRawFd as _;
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
    let b = Backup::new(tmp.join("m"), 1, 2, &["/big"], false);
    b.put(1, "0.afio.gz", fixture("afio/tree.afio.gz"));
    b.put(1, "filelist.0", tree_list());
    let long = member(9, 0o120_777, "long", &[b'a'; 300]);
    b.put(1, "1.afio.gz", archive(&[long]));
    b.put(1, "filelist.1", "/long\n");
    b.big(0, "/big", &[&vec![7; 3 << 20]]);
    // How many inodes and bytes are in use.
    let used = |at: &Path| {
        let out = run(
            Command::new("stat")
                .args(["-f", "-c", "%c %d %b %f %S"])
                .arg(at),
            b"",
        );
        let out = String::from_utf8(out).unwrap();
        let n = |s: &str| s.parse::<u64>().unwrap();
        let [inodes, no_inodes, blocks, free, size] =
            out.split_whitespace().map(n).collect::<Vec<_>>()[..]
        else {
            panic!("{out}")
        };
        (inodes - no_inodes, (blocks - free) * size, size)
    };
    let whole = tmp.join("whole");
    mount(&whole, "size=16m,mode=755");
    assert_eq!(b.unpack(&whole).0.exit, 0);
    let (inodes, bytes, block) = used(&whole);

    // That it can't make as many files is known before: each name of a link counts.
    let few = tmp.join("few");
    mount(&few, &format!("size=16m,mode=755,nr_inodes={}", inodes - 1));
    let (ran, doc) = b.unpack(&few);
    assert_eq!((ran.exit, doc.get_str("code")), (3, Some("no_room")));
    assert_eq!(used(&few).0, 1);

    // Where a long link's target lies is each file system's own affair.  Here it takes the
    // block that the last file needs.
    let t = tmp.join("t");
    mount(&t, &format!("size={},mode=755", bytes - block));
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 1);
    let why = doc.get_str("stopped").unwrap();
    assert!(why.starts_with("/big: ") && why.contains("tmpfs"), "{why}");
    assert!(
        ran.err.contains("bko-mondo: stopped: /big: "),
        "{}",
        ran.err
    );
    assert_eq!(doc.u64_at(&["counts", "sets"]), Some(2));
}

/// One file with a name in each of two sets, which comes back as two files.
fn split_link(top: PathBuf) -> Backup {
    let b = Backup::new(top, 1, 2, &[], false);
    let data = vec![7; 600 << 10];
    for (n, name) in ["a", "b"].into_iter().enumerate() {
        let set = [member(5, 0o100_644, name, &data)];
        b.put(1, &format!("{n}.afio.gz"), archive(&set));
        b.put(1, &format!("filelist.{n}"), format!("/{name}\n"));
    }
    b
}

#[test]
fn what_does_not_fit_is_refused_before_the_first_file() {
    let Some(tmp) = as_root("what_does_not_fit_is_refused_before_the_first_file") else {
        return;
    };
    let b = split_link(tmp.join("m"));
    let t = tmp.join("t");
    // The file would fit once.
    mount(&t, "size=1m,mode=755");
    for more in [&[][..], &["--dry-run"]] {
        let args = [&["--json", "--target", arg(&t)][..], more].concat();
        let ran = b.mondo("unpack", &args);
        let doc = ran.json();
        assert_eq!((ran.exit, doc.get_str("code")), (3, Some("no_room")));
        assert_eq!(fs::read_dir(&t).unwrap().count(), 0);
        let text = doc.get_str("text").unwrap();
        for part in [
            "the files don't fit on / (tmpfs): they take about 1.2 MiB (1228800 bytes), and 1 MiB \
             (1048576 bytes) are free.",
            "one file for each of Mondo's sets that has a name of it",
            "restore into a larger one",
            "Nothing was unpacked",
        ] {
            assert!(text.contains(part), "{text}");
        }
        assert!(ran.err.contains("bko-mondo: the files don't fit on / "));
        assert!(
            ran.err.contains("before anything is written"),
            "{}",
            ran.err
        );
    }
    // With very little to spare it is tried, and said.
    let close = tmp.join("close");
    mount(&close, "size=1216k,mode=755");
    let ran = b.mondo("unpack", &["--json", "--dry-run", "--target", arg(&close)]);
    assert_eq!(ran.exit, 0, "{}", ran.err);
    let notes = items(&ran.json(), "notes");
    assert!(notes.contains(&("little_room".into(), None)), "{notes:?}");
    let (ran, doc) = b.unpack(&close);
    assert_eq!(ran.exit, 0, "{}", ran.err);
    let said = "the files may not fit on / (tmpfs): they take about 1.2 MiB (1228800 bytes), and";
    assert!(ran.err.contains(said), "{}", ran.err);
    // It is over, and did fit.
    let notes = items(&doc, "notes");
    assert!(!notes.contains(&("little_room".into(), None)), "{notes:?}");
    assert_eq!(fs::read(close.join("b")).unwrap().len(), 600 << 10);
    // Enough: only the count, and nothing to say.
    let enough = tmp.join("enough");
    mount(&enough, "size=2m,mode=755");
    let (ran, _) = b.unpack(&enough);
    assert!(ran.exit == 0 && !ran.err.contains("may not fit on"));
    // Far more than the sets can hold: nothing is counted first.
    let large = tmp.join("large");
    mount(&large, "size=64m,mode=755");
    let (ran, _) = b.unpack(&large);
    assert!(ran.exit == 0 && !ran.err.contains("ounting"), "{}", ran.err);
}

/// Of two file systems the one that is too small is named, and the other's room
/// doesn't help.
#[test]
fn each_file_system_has_room_of_its_own() {
    let Some(tmp) = as_root("each_file_system_has_room_of_its_own") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &["/srv/big"], false);
    b.put(1, "0.afio.gz", archive(&[member(5, 0o100_644, "a", b"x")]));
    b.put(1, "filelist.0", "/a\n");
    b.big(0, "/srv/big", &[&vec![7; 3 << 20]]);
    let t = tmp.join("t");
    mount(&t, "size=64m,mode=755");
    mount(&t.join("srv"), "size=1m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!((ran.exit, doc.get_str("code")), (3, Some("no_room")));
    let text = doc.get_str("text").unwrap();
    let start = "the files don't fit on /srv (tmpfs): they take about 3 MiB (3145728 bytes)";
    assert!(text.starts_with(start), "{text}");
    assert!(!t.join("a").exists());
}

/// Most sets hold about 20 MiB, but those of `/boot` more: its kernels and their
/// initramfs are large.  How long the set is on the medium says so.
#[test]
fn a_set_that_holds_more_than_most_is_counted() {
    let Some(tmp) = as_root("a_set_that_holds_more_than_most_is_counted") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let data = vec![7; 30 << 20];
    let all = [
        member(5, 0o100_644, "a", &data),
        member(6, 0o040_755, "d", b""),
        member(7, 0o120_777, "l", &[b'x'; 60]),
    ];
    b.put(1, "0.afio.", archive(&all));
    b.put(1, "filelist.0", "/a\n/d\n/l\n");
    let t = tmp.join("t");
    mount(&t, "size=26m,mode=755");
    let (ran, doc) = b.unpack(&t);
    let refused = (3, Some("no_room"));
    assert_eq!((ran.exit, doc.get_str("code")), refused, "{}", ran.err);
    assert!(!t.join("a").exists());
    // A directory and a long symbolic link have a block each.
    let bytes = format!("({} bytes), and", (30 << 20) + 2 * 4096);
    assert!(doc.get_str("text").unwrap().contains(&bytes), "{}", ran.err);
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

/// Mondo runs star again when it complained, over the first try's file.
#[test]
fn a_set_star_had_to_write_twice_is_whole() {
    let name = "a_set_star_had_to_write_twice_is_whole";
    let Some(tmp) = as_root(name) else { return };
    let Some(star) = program("BKO_MONDO_STAR", "star") else {
        return;
    };
    let src = tmp.join("src");
    mount(&src, "size=16m,mode=751");
    let sh = "seq 1 9000 >gone; seq 5 7000 >kept; echo x >acl; setfacl -m u:4001:r-- acl";
    run(Command::new("sh").args(["-ec", sh]).current_dir(&src), b"");
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let list = tmp.join("list");
    fs::write(&list, "gone\nkept\nacl\n").unwrap();
    b.put(1, "filelist.0", "/gone\n/kept\n/acl\n");
    let set = b.dir(1).join("archives/0.star.bz2");
    // The commands are archive_this_fileset's.
    let archive = |acl: &[&str]| {
        let mut cmd = Command::new(&star);
        cmd.args(["H=exustar", "-c", "-sparse", "-xattr-linux", "-bz"]);
        cmd.args(acl).arg(format!("list={}", list.display()));
        cmd.arg(format!("file={}", set.display()));
        let ok = cmd.current_dir(&src).output().unwrap().status.success();
        (ok, fs::metadata(&set).unwrap().len())
    };
    let (ok, first) = archive(&["-acl"]);
    assert!(ok);
    fs::remove_file(src.join("gone")).unwrap();
    let (ok, second) = archive(&[]);
    assert!(!ok && first == second, "star cuts its file off now");
    for command in ["check", "unpack"] {
        let t = tmp.join(command);
        mount(&t, "size=16m,mode=755");
        let more: &[&str] = match command {
            "unpack" => &["--json", "--target", arg(&t)],
            _ => &["--json"],
        };
        let ran = b.mondo(command, more);
        let doc = ran.json();
        assert_eq!(ran.exit, 4);
        assert_eq!(items(&doc, "incomplete"), own(&[("not_in_set", "/gone")]));
        assert_eq!(doc.u64_at(&["counts", "sets"]), Some(1));
        assert!(ran.out.contains("the set is whole; the "), "{}", ran.out);
        assert!(
            ran.out
                .contains("no ACLs where Mondo ran star a second time")
        );
        if command == "unpack" {
            let read = |top: &Path| fs::read(top.join("kept")).unwrap();
            assert!(read(&src) == read(&t));
            assert!(xattr(&t, ".", "acl", "system.posix_acl_access").is_none());
        }
    }
    // With no list nothing says that a file is missing.
    fs::remove_file(b.dir(1).join("archives/filelist.0")).unwrap();
    let t = tmp.join("no-list");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    assert_eq!(ran.exit, 4);
    assert_eq!(items(&doc, "incomplete"), own(&[("set_damaged", "")]));
    assert!(ran.out.contains("no file list to show whether"));
    assert_eq!(b.mondo("check", &[]).exit, 4);
}

/// A set of star's without two sockets, two files and a device of its list.
/// LOG is Mondo's; the attribute lists have all that is missing.
fn star_set_with_gaps(top: PathBuf, log: &[u8]) -> Backup {
    let b = Backup::new(top, 1, 1, &[], true);
    b.put(1, "0.star.gz", fixture("star/tree.star.gz"));
    let missing = ["/run/a.sock", "/dev/log", "/etc/gone", "/dev/gone"];
    let list = missing.map(|n| format!("{n}\n")).concat();
    b.put(
        1,
        "filelist.0",
        [fixture("star/tree.list"), list.into()].concat(),
    );
    let attrs = missing.map(|n| format!("# file: {}\nsecurity.selinux=0x7800\n\n", &n[1..]));
    b.put(1, "xattr_list.0.gz", gzip(attrs.concat().as_bytes()));
    let acls = missing.map(|n| format!("# file: {}\nuser::rw-\nuser:4001:r--\n\n", &n[1..]));
    b.put(1, "acl_list.0.gz", gzip(acls.concat().as_bytes()));
    b.put(1, "0.mondoarchive.log", log);
    b
}

/// The line that OUT, a report as text, has for PATH.
fn line<'a>(out: &'a str, path: &str) -> &'a str {
    let start = format!("  {path}: ");
    let all: Vec<_> = out.lines().filter_map(|l| l.strip_prefix(&start)).collect();
    assert_eq!(all.len(), 1, "{path}: {out}");
    all[0]
}

/// star's words for a socket are those of `rocky9`'s log.
#[test]
fn what_a_star_set_lacks_has_one_line_with_a_reason_that_is_true() {
    let name = "what_a_star_set_lacks_has_one_line_with_a_reason_that_is_true";
    let Some(tmp) = as_root(name) else { return };
    let says = |n: &str| format!("star: '{n}' unsupported file type 'socket'. Not dumped.\n");
    let log = [says("/run/a.sock"), says("/dev/log")].concat();
    let socket = "it is a socket, which star can't store.  The program that uses it normally makes \
                  a new one when it starts (set 0)";
    let gone = "it is listed, and isn't in the set: it was gone or unreadable when Mondo came to \
                it, or it is a socket, which star can't store (set 0)";
    let device = "a device that was gone when Mondo came to it, or a socket, which star can't \
                  store (set 0)";
    for (i, (log, socket, dev_log)) in [
        (gzip(log.as_bytes()), socket, socket),
        // Without the log, or with a damaged one, nothing says what they were.
        (Vec::new(), gone, device),
        (gzip(log.as_bytes())[..40].to_vec(), gone, device),
    ]
    .into_iter()
    .enumerate()
    {
        let b = star_set_with_gaps(tmp.join(&format!("m{i}")), &log);
        let t = tmp.join(&format!("t{i}"));
        mount(&t, "size=16m,mode=755");
        for (command, more) in [("check", &[][..]), ("unpack", &["--target", arg(&t)])] {
            let ran = b.mondo(command, more);
            assert_eq!(ran.exit, 4, "{}", ran.err);
            assert_eq!(line(&ran.out, "/run/a.sock"), socket, "{command}");
            assert_eq!(line(&ran.out, "/dev/log"), dev_log, "{command}");
            assert_eq!(line(&ran.out, "/etc/gone"), gone, "{command}");
            assert_eq!(line(&ran.out, "/dev/gone"), device, "{command}");
            let (lost, notes) = ran.out.split_once("\nNotes (").unwrap();
            assert!(lost.contains("  /run/a.sock: ") && notes.contains("  /dev/log: "));
        }
    }
}

/// systemd had mounted the ESP at /efi too, as on `rocky9`.  `unpack` restores both
/// copies, and says so.
#[test]
fn a_second_copy_of_the_esp_is_restored_and_named() {
    let Some(tmp) = as_root("a_second_copy_of_the_esp_is_restored_and_named") else {
        return;
    };
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let row = "/dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";
    fs::write(b.top.join("records/tmp/mountlist.txt"), row).unwrap();
    let mut tar = Command::new("tar");
    tar.arg("-C").arg(b.top.join("records"));
    tar.args(["-czf", "-", "./tmp"]);
    fs::write(b.dir(1).join("images/all.tar.gz"), run(&mut tar, b"")).unwrap();
    let files = ["boot/efi/a.efi", "efi/a.efi"];
    let mut set = ["boot", "boot/efi", "efi"]
        .map(|d| member(1, 0o040_700, d, b""))
        .to_vec();
    set.extend(files.map(|n| member(2, 0o100_700, n, b"loader")));
    b.put(1, "0.afio.gz", archive(&set));
    b.put(
        1,
        "filelist.0",
        "/boot\n/boot/efi\n/efi\n/boot/efi/a.efi\n/efi/a.efi\n",
    );
    let log = "mount result:\n-------------\n\
               systemd-1 on /efi type autofs (rw,relatime)\n\
               /dev/vda2 on /boot/efi type vfat (rw,relatime)\n\
               /dev/vda2 on /efi type vfat (rw,relatime)\n-------------\n";
    let says = "a second copy of the files of the EFI system partition (/dev/vda2).  While Mondo \
                ran, that partition was mounted at /boot/efi and also here, so the backup has its \
                files twice.  Here they come back as ordinary files, which updates of the boot \
                loader don't change.  What to do: start the restored system and run `findmnt \
                /efi`.  If that shows nothing and /boot/efi has the same files, delete the files in \
                /efi, but keep the directory.  If it shows something, change nothing there";
    for (i, (log, twice)) in [
        (log.to_owned(), true),
        (log.replace(" on /efi", " on /x"), false),
    ]
    .into_iter()
    .enumerate()
    {
        b.put(1, "0.mondoarchive.log", gzip(log.as_bytes()));
        let t = tmp.join(&format!("t{i}"));
        mount(&t, "size=16m,mode=755");
        let to = ["--target", arg(&t)];
        let dry = [&to[..], &["--dry-run"]].concat();
        for (command, more) in [("check", &[][..]), ("unpack", &dry), ("unpack", &to)] {
            let ran = b.mondo(command, more);
            assert_eq!(ran.exit, 0, "{}", ran.err);
            assert_eq!(ran.out.contains("second copy"), twice, "{}", ran.out);
            if twice {
                assert_eq!(line(&ran.out, "/efi"), says);
            }
        }
        for n in files {
            assert_eq!(fs::read(t.join(n)).unwrap(), b"loader");
        }
        let doc = b.mondo("check", &["--json"]).json();
        let has = items(&doc, "notes").contains(&own(&[("esp_twice", "/efi")])[0]);
        assert_eq!(has, twice);
    }
}

/// star's own words, from the program itself.
#[test]
fn star_names_the_sockets_that_it_cannot_store() {
    let Some(star) = program("BKO_MONDO_STAR", "star") else {
        return;
    };
    let tmp = Tmp::new("star_names_the_sockets_that_it_cannot_store");
    let src = tmp.join("src");
    fs::create_dir(&src).unwrap();
    let (kept, sock) = (src.join("kept"), src.join("s"));
    fs::write(&kept, "x").unwrap();
    // A socket's path has to be short.
    let dir = File::open(&src).unwrap();
    let short = format!("/proc/self/fd/{}/s", dir.as_raw_fd());
    let _socket = std::os::unix::net::UnixListener::bind(short).unwrap();
    let list = tmp.join("list");
    fs::write(&list, format!("{}\n{}\n", arg(&kept), arg(&sock))).unwrap();
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    b.put(1, "filelist.0", fs::read(&list).unwrap());
    let ran = Command::new(&star)
        .args(["H=exustar", "-c", "-sparse", "-acl"])
        .arg(format!("list={}", list.display()))
        .arg(format!("file={}/archives/0.star.", b.dir(1).display()))
        .output()
        .unwrap();
    b.put(1, "0.mondoarchive.log", ran.stderr);
    let out = b.mondo("check", &[]).out;
    let says = line(&out, arg(&sock));
    assert!(
        says.starts_with("it is a socket, which star can't store."),
        "{out}"
    );
}

/// `check` says of the root what `unpack` does.
#[test]
fn a_root_that_is_no_directory_is_found_by_both() {
    let name = "a_root_that_is_no_directory_is_found_by_both";
    let Some(tmp) = as_root(name) else { return };
    let conflict = own(&[("type_conflict", "/")]);
    for (n, mode) in [0o100_644, 0o120_777, 0o010_644].into_iter().enumerate() {
        let b = Backup::new(tmp.join(&format!("m{n}")), 1, 1, &["/"], false);
        let data: &[u8] = if mode == 0o010_644 { b"" } else { b"/etc" };
        let set = [member(1, mode, ".", data), member(2, 0o100_600, "f", b"")];
        b.put(1, "0.afio.gz", archive(&set));
        b.put(1, "filelist.0", "/\n/f\n");
        // A big file can say the same, or be of a kind that has no data.
        let mut info = slice0("/", b"x");
        let big = if n == 0 {
            conflict.clone()
        } else {
            info[608..612].copy_from_slice(&0o120_777u32.to_le_bytes());
            own(&[("unsupported", "/")])
        };
        b.big(0, "/", &[b"x"]);
        b.put(1, "slice-0000000.00000.dat", info);
        let t = tmp.join(&format!("t{n}"));
        mount(&t, "size=16m,mode=755");
        let (ran, doc) = b.unpack(&t);
        assert_eq!(items(&doc, "incomplete"), [&conflict[..], &big].concat());
        let check = b.mondo("check", &["--json"]);
        assert_eq!(
            items(&check.json(), "incomplete"),
            items(&doc, "incomplete")
        );
        assert_eq!((ran.exit, check.exit), (4, 4));
        assert!(t.is_dir() && t.join("f").exists());
    }
}

/// The empty line it leaves in the list isn't the root, which the set has.
#[test]
fn a_name_that_ends_in_a_newline_is_lost_and_said_to_be() {
    let name = "a_name_that_ends_in_a_newline_is_lost_and_said_to_be";
    let Some(tmp) = as_root(name) else { return };
    let b = Backup::new(tmp.join("m"), 1, 1, &[], false);
    let set = [
        member(1, 0o040_755, ".", b""),
        member(2, 0o100_600, "x", b""),
    ];
    b.put(1, "0.afio.gz", archive(&set));
    b.put(1, "filelist.0", "\n/\n/x\n/x\n");
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let (ran, doc) = b.unpack(&t);
    let check = b.mondo("check", &["--json"]);
    for (exit, doc) in [(ran.exit, doc), (check.exit, check.json())] {
        assert_eq!(
            (exit, items(&doc, "incomplete")),
            (4, own(&[("newline_name", "")]))
        );
    }
}

/// getfattr and getfacl leave nothing of `/` on some systems, and a dot on
/// others.
#[test]
fn the_root_gets_what_the_lists_have_for_it() {
    let name = "the_root_gets_what_the_lists_have_for_it";
    let Some(tmp) = as_root(name) else { return };
    let mut got = Vec::new();
    for (n, root) in ["", ".", "/"].iter().enumerate() {
        let b = Backup::new(tmp.join(&format!("m{n}")), 1, 1, &[], true);
        let set = [member(1, 0o040_555, ".", b"")];
        b.put(1, "0.afio.gz", archive(&set));
        b.put(1, "filelist.0", "/\n");
        let attrs = format!("# file: {root}\nuser.x=0x01\n\n");
        b.put(1, "xattr_list.0.gz", gzip(attrs.as_bytes()));
        let acl = format!(
            "# file: {root}\n# owner: root\n# group: root\nuser::r-x\nuser:4001:r-x\n\
             group::r-x\nmask::r-x\nother::r-x\ndefault:user::rwx\ndefault:group::r-x\n\
             default:other::---\n\n"
        );
        b.put(1, "acl_list.0.gz", gzip(acl.as_bytes()));
        let t = tmp.join(&format!("t{n}"));
        mount(&t, "size=16m,mode=755");
        let (ran, doc) = b.unpack(&t);
        assert_eq!((ran.exit, items(&doc, "incomplete")), (0, vec![]));
        assert_eq!(b.mondo("check", &[]).exit, 0);
        let m = fs::metadata(&t).unwrap();
        assert_eq!((m.mode() & 0o7777, m.mtime()), (0o555, 1_600_000_000));
        let of = |a: &str| xattr(&t, ".", ".", a);
        assert_eq!(of("user.x"), Some(vec![1]));
        got.push(["access", "default"].map(|k| of(&format!("system.posix_acl_{k}")).unwrap()));
    }
    assert!(got[0][0].len() == 4 + 5 * 8 && got[0][1].len() == 4 + 3 * 8);
    assert!(got[0] == got[1] && got[1] == got[2]);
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

/// What DOC says isn't as in the backup, as whoever compares two reports sees it: the
/// code, the path with its exact bytes, the set.  Not the text, which differs.
type Named = (String, Option<String>, Option<String>, Option<u64>);

fn named(doc: &Value) -> Vec<Named> {
    assert_eq!(doc.u64_at(&["incomplete", "unlisted"]), Some(0));
    let text = |i: &Value, k: &str| i.get_str(k).map(ToString::to_string);
    let one = |i: &Value| {
        let code = text(i, "code").unwrap();
        (code, text(i, "path"), text(i, "path_hex"), i.get_u64("set"))
    };
    let all = doc.arr_at(&["incomplete", "items"]).iter();
    all.map(one).collect()
}

/// `member` as one of LINKS names of its file.
fn linked(links: u32, mut m: Vec<u8>) -> Vec<u8> {
    m[36..42].copy_from_slice(format!("{links:06o}").as_bytes());
    m
}

/// DATA with one bit of its checksum changed: gzip's last 8 bytes are that and the length.
fn bad_sum(data: &[u8]) -> Vec<u8> {
    let mut z = gzip(data);
    let at = z.len() - 8;
    z[at] ^= 1;
    z
}

/// A kind of damage: its name, what makes it of `two_media`, and all that is wrong then:
/// the code, the path and the set.
type Kind<'a> = (
    &'a str,
    &'a dyn Fn(&Backup),
    &'a [(&'a str, &'a str, Option<u64>)],
);

/// `check` before a restore and `unpack` in it name the same damage in the same way, for
/// each kind of it.  Whoever compares the two takes damage that only `unpack` has for a
/// backup that couldn't be read that time.
// It is a table.
#[allow(clippy::too_many_lines)]
#[test]
fn check_and_unpack_name_the_same_damage_in_the_same_way() {
    let name = "check_and_unpack_name_the_same_damage_in_the_same_way";
    let Some(tmp) = as_root(name) else { return };
    let path = |b: &Backup, m, name: &str| b.dir(m).join("archives").join(name);
    let cut = |b: &Backup, m, name: &str, by: usize| {
        let data = fs::read(path(b, m, name)).unwrap();
        b.put(m, name, &data[..data.len() - by]);
    };
    let set = |b: &Backup, members: &[Vec<u8>], list: &[u8]| {
        b.put(2, "1.afio.gz", archive(members));
        b.put(2, "filelist.1", list);
    };
    let file = |name: &str, data: &[u8]| member(9, 0o100_644, name, data);
    let kinds: [Kind<'_>; 17] = [
        ("nothing", &|_| {}, &[]),
        (
            "other bytes in a set",
            &|b| {
                let bad = [file("one", b"1"), b"garbage".to_vec()].concat();
                b.put(2, "1.afio.gz", bad);
                b.put(2, "filelist.1", "/one\n/two\n/dev/x\n");
            },
            &[
                ("set_damaged", "", Some(1)),
                ("after_damage", "/dev/x", Some(1)),
                ("after_damage", "/two", Some(1)),
            ],
        ),
        (
            "a set cut within a file",
            &|b| {
                b.put(2, "1.afio.gz", file("a/later", b"later\n"));
                cut(b, 2, "1.afio.gz", 2);
            },
            &[
                ("data_damaged", "/a/later", Some(1)),
                ("set_damaged", "", Some(1)),
            ],
        ),
        (
            "an empty set",
            &|b| b.put(2, "1.afio.gz", ""),
            &[
                ("set_damaged", "", Some(1)),
                ("after_damage", "/a/later", Some(1)),
            ],
        ),
        (
            "a star set cut short",
            &|b| {
                fs::remove_file(path(b, 2, "1.afio.gz")).unwrap();
                b.put(2, "1.star.gz", fixture("star/tree.star.gz"));
                cut(b, 2, "1.star.gz", 9);
                b.put(2, "filelist.1", "/not/there\n");
            },
            &[
                ("set_damaged", "", Some(1)),
                ("after_damage", "/not/there", Some(1)),
            ],
        ),
        (
            "a file with two names",
            &|b| {
                let first = linked(2, file("n1.z", &bad_sum(b"data")));
                let second = linked(2, file("n2", b""));
                set(b, &[first, second], b"/n1\n/n2\n");
            },
            &[
                ("data_damaged", "/n1", Some(1)),
                ("data_damaged", "/n2", Some(1)),
            ],
        ),
        (
            "a file that isn't compressed",
            &|b| set(b, &[file("n.z", b"plain")], b"/n\n"),
            &[("data_damaged", "/n", Some(1))],
        ),
        (
            "links without a target",
            &|b| {
                let none = member(3, 0o120_777, "none", b"");
                let nul = member(4, 0o120_777, "nul", b"a\0b");
                let long = member(5, 0o120_777, "long", &[b'x'; 1023]);
                set(b, &[none, nul, long], b"/none\n/nul\n/long\n");
            },
            &[
                ("data_damaged", "/none", Some(1)),
                ("data_damaged", "/nul", Some(1)),
                ("data_damaged", "/long", Some(1)),
            ],
        ),
        (
            "a list of files with too many names",
            &|b| b.put(2, "filelist.1", vec![b'\n'; (4 << 20) + 1]),
            &[("list_damaged", "", Some(1))],
        ),
        (
            "lists of attributes that aren't there",
            &|b| {
                for name in ["xattr_list.1.gz", "xattr_list.big.gz"] {
                    fs::remove_file(path(b, 2, name)).unwrap();
                }
            },
            &[("list_damaged", "", Some(1)), ("list_damaged", "", None)],
        ),
        (
            "empty lists of attributes",
            &|b| {
                for name in ["xattr_list.1.gz", "acl_list.1.gz", "xattr_list.big.gz"] {
                    b.put(2, name, "");
                }
            },
            &[
                ("list_damaged", "", Some(1)),
                ("list_damaged", "", Some(1)),
                ("list_damaged", "", None),
            ],
        ),
        (
            "blocks of a list that make no sense",
            &|b| {
                let attrs = b"# file: a/later\nuser.x=0x0\n\n";
                b.put(2, "xattr_list.1.gz", gzip(attrs));
                let acls = b"# file: a/later\nuser::rwq\n\n";
                b.put(2, "acl_list.1.gz", gzip(acls));
            },
            &[
                ("list_damaged", "/a/later", Some(1)),
                ("list_damaged", "/a/later", Some(1)),
            ],
        ),
        (
            "lists that are cut short",
            &|b| {
                cut(b, 1, "xattr_list.0.gz", 9);
                cut(b, 1, "acl_list.0.gz", 9);
            },
            &[("list_damaged", "", Some(0)), ("list_damaged", "", Some(0))],
        ),
        (
            "a slice with a bad checksum",
            &|b| b.put(2, "slice-0000000.00002.dat.gz", bad_sum(b"second ")),
            &[("data_damaged", "/boot/big", None)],
        ),
        (
            "a slice that is another one",
            &|b| b.put(2, "slice-0000000.00002.dat.gz", gzip(b"SECOND ")),
            &[("mismatch", "/boot/big", None)],
        ),
        (
            "a slice that is too short",
            &|b| b.put(2, "slice-0000000.00002.dat.gz", gzip(b"sec")),
            &[("mismatch", "/boot/big", None)],
        ),
        (
            "what was never in the backup",
            &|b| set(b, &[file("x", b"")], b"/x\n/gone\npiece\n"),
            &[
                ("not_in_set", "/gone", Some(1)),
                ("newline_name", "/piece", Some(1)),
            ],
        ),
    ];
    let mut codes = BTreeSet::new();
    for (n, (what, spoil, want)) in kinds.into_iter().enumerate() {
        let b = two_media(tmp.join(&format!("m{n}")));
        spoil(&b);
        let t = tmp.join(&format!("t{n}"));
        mount(&t, "size=16m,mode=755");
        let check = b.mondo("check", &["--json"]);
        let (unpack, doc) = b.unpack(&t);
        let found = named(&check.json());
        assert_eq!(named(&doc), found, "{what}");
        let short = found.iter().map(|(code, path, _, set)| {
            let path = path.as_deref().unwrap_or("");
            (code.as_str(), path, *set)
        });
        assert_eq!(short.collect::<Vec<_>>(), want, "{what}");
        let exit = if want.is_empty() { 0 } else { 4 };
        assert_eq!((check.exit, unpack.exit), (exit, exit), "{what}");
        codes.extend(want.iter().map(|w| w.0));
    }
    // All codes of damage were among them.
    for code in [
        "set_damaged",
        "after_damage",
        "data_damaged",
        "mismatch",
        "list_damaged",
    ] {
        assert!(codes.contains(code), "{code}");
    }
}

/// `check` reads what `unpack` doesn't need, so it can name more damage; never less.  And
/// a name that isn't UTF-8 has its bytes in both.
#[test]
fn check_can_name_damage_that_unpack_never_meets() {
    let name = "check_can_name_damage_that_unpack_never_meets";
    let Some(tmp) = as_root(name) else { return };
    let b = Backup::new(tmp.join("m"), 1, 1, &["/dev/vda9", "/a", "/b"], false);
    let mut odd = member(2, 0o100_600, "o?.z", &bad_sum(b"x"));
    let at = odd.iter().position(|&c| c == b'?').unwrap();
    odd[at] = 0xff;
    b.put(1, "0.afio.gz", archive(&[odd]));
    b.put(1, "filelist.0", b"/o\xff\n");
    b.big(0, "/dev/vda9", &[b"image"]);
    for (n, name) in [(1, "/a"), (2, "/b")] {
        b.big(n, name, &[b"whole"]);
        let mut first = slice0(name, b"whole");
        first[600..608].copy_from_slice(&2u64.to_le_bytes()); // links
        b.put(1, &format!("slice-{n:07}.00000.dat"), first);
    }
    // An image isn't written, and /b is made as a link to /a.
    for n in [0, 2] {
        b.put(1, &format!("slice-{n:07}.00001.dat.gz"), bad_sum(b"whole"));
    }
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let check = named(&b.mondo("check", &["--json"]).json());
    let (_, doc) = b.unpack(&t);
    let unpack = named(&doc);
    let one = |code: &str, path: &str| (code.into(), Some(path.into()), None, None);
    let odd = Some("2f6fff".to_string());
    let odd = (
        "data_damaged".into(),
        Some("/o\u{fffd}".into()),
        odd,
        Some(0),
    );
    assert_eq!(unpack, [one("partition_image", "/dev/vda9"), odd]);
    let more: Vec<_> = check.iter().filter(|i| !unpack.contains(i)).collect();
    let want = ["/dev/vda9", "/b"].map(|p| one("data_damaged", p));
    assert_eq!(more, want.iter().collect::<Vec<_>>());
    assert_eq!(check.len(), unpack.len() + more.len());
    assert_eq!(fs::read(t.join("b")).unwrap(), b"whole");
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

/// The real backup NAME of `fixtures/layout` on one medium, with what
/// `layout` reads of it.  Its other files are only in the list.
fn real_backup(top: PathBuf, name: &str) -> Backup {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/layout");
    let from = from.join(name);
    let text = |file: &str| fs::read_to_string(from.join(file)).unwrap();
    let b = Backup::new(top, 1, 1, &[], false);
    let rec = b.top.join("records");
    let copy = Command::new("cp")
        .arg("-rT")
        .arg(from.join("records"))
        .arg(&rec)
        .status();
    assert!(copy.unwrap().success());
    let cfg = text("records/tmp/mondorestore.cfg");
    // One set and no lists of attributes, unlike the real one.
    let line = |l: &str| match l.split_once(' ') {
        Some((k @ "last-filelist-number", _)) => format!("{k} 0\n"),
        Some((k @ ("xattr" | "acl"), _)) => format!("{k} FALSE\n"),
        _ => format!("{l}\n"),
    };
    let cfg: String = cfg.lines().map(line).collect();
    fs::write(rec.join("tmp/mondorestore.cfg"), cfg).unwrap();
    let mut tar = Command::new("tar");
    tar.arg("-C").arg(&rec).args(["-czf", "-", "."]);
    fs::write(b.dir(1).join("images/all.tar.gz"), run(&mut tar, b"")).unwrap();
    b.put(1, "SERIAL-STRING", text("serial"));
    b.put(1, "0.mondoarchive.log", text("log"));

    let odd = text("odd");
    let (mut list, mut set) = (String::new(), Vec::new());
    for (i, l) in text("names").lines().enumerate() {
        let name = l.split_once(' ').unwrap().1;
        let _ = writeln!(list, "/{name}");
        let ino = u32::try_from(i + 2).unwrap();
        if odd.contains(&format!("l {name}\n")) {
            set.push(member(ino, 0o120_777, name, b"../usr/lib/os-release"));
        } else if let Ok(data) = fs::read(from.join("files").join(name)) {
            set.push(member(ino, 0o100_644, name, &data));
        }
    }
    // Some of each directory with a file system of its own to be.
    for d in ["usr/share", "var/lib", "etc"] {
        for i in 0..3 {
            let _ = writeln!(list, "/{d}/more{i}");
        }
    }
    b.put(1, "filelist.0", list);
    b.put(1, "0.afio.gz", archive(&set));
    b
}

/// A file as an argument.
fn arg(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn a_layout_is_made_checked_and_accepted() {
    let tmp = Tmp::new("layout");
    let b = real_backup(tmp.join("m"), "deb");
    let file = tmp.join("deb.json");
    let ran = b.mondo("layout", &["--output", arg(&file)]);
    assert_eq!(ran.exit, 4);
    let first = fs::read(&file).unwrap();
    let format = || {
        let text = fs::read_to_string(&file).unwrap();
        json::parse(&text)
            .unwrap()
            .get_str("format")
            .unwrap()
            .to_string()
    };
    assert_eq!(format(), "bko-mondo-draft");
    assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o600);
    // Nothing is replaced, and the same backup gives the same bytes.
    let ran = b.mondo("layout", &["--json", "--output", arg(&file)]);
    assert_eq!((ran.exit, ran.json().get_str("code")), (3, Some("output")));
    let other = tmp.join("other.json");
    let ran = b.mondo("layout", &["--json", "--output", arg(&other)]);
    let doc = ran.json();
    assert_eq!(fs::read(&other).unwrap(), first);
    assert_eq!(doc.get_str("format"), Some("bko-mondo-layout"));
    assert_eq!(doc.get_str("action"), Some("make"));
    assert_eq!(doc.get_str("file"), Some(arg(&other)));
    assert_eq!(doc.get_bool("written"), Some(true));
    assert_eq!(doc.get_bool("accepted"), Some(false));
    assert_eq!(doc.get_bool("loadable"), Some(false));
    let open = doc.arr_at(&["layout", "mondo", "open"]);
    assert_eq!(open[0].get_str("level"), Some("start"));
    let grade = doc.str_at(&["layout", "mondo", "grade", "name"]);
    assert_eq!(grade, Some("proven"));
    assert_eq!(doc.u64_at(&["media", "count"]), Some(1));
    let sha = run(Command::new("sha256sum").arg(&other), b"");
    let sha = String::from_utf8(sha).unwrap();
    assert_eq!(doc.get_str("file_sha256"), sha.split(' ').next());

    // Looked at: the same token, no edits, not accepted.
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    let seen = ran.json();
    assert_eq!((ran.exit, seen.arr_at(&["edits"]).len()), (4, 0));
    assert_eq!(seen.get_str("token"), doc.get_str("token"));
    assert_eq!(seen.get_str("file_sha256"), doc.get_str("file_sha256"));
    let token = seen.get_str("token").unwrap().to_string();

    // Accepted by its token, and only by that.
    let ran = b.mondo("layout", &["--accept", arg(&file)]);
    assert_eq!((ran.exit, ran.out.as_str()), (2, ""), "no terminal here");
    let wrong = "0".repeat(64);
    let ran = b.mondo(
        "layout",
        &["--json", "--accept", arg(&file), "--hash", &wrong],
    );
    assert_eq!((ran.exit, ran.json().get_str("code")), (3, Some("hash")));
    assert_eq!(fs::read(&file).unwrap(), first);
    let accept = ["--json", "--accept", arg(&file), "--hash", &token];
    let ran = b.mondo_env("layout", &accept, &[("BKO_HOLT_NO_COMMIT", "1")]);
    // Still a draft, so it isn't 0.
    assert_eq!((ran.exit, ran.json().get_bool("written")), (4, Some(false)));
    assert_eq!(ran.json().get_bool("accepted"), Some(false));
    assert_eq!(fs::read(&file).unwrap(), first);
    let ran = b.mondo("layout", &accept);
    let doc = ran.json();
    assert_eq!((ran.exit, doc.get_bool("written")), (0, Some(true)));
    assert_eq!(doc.get_bool("accepted"), Some(true));
    assert_eq!(doc.get_bool("loadable"), Some(true));
    assert_eq!(format(), "bko-holt");
    let ran = b.mondo("layout", &["--check", arg(&file)]);
    assert_eq!(ran.exit, 0, "{}", ran.out);
    // Once more: there is nothing to do.
    let ran = b.mondo("layout", &accept);
    assert_eq!((ran.exit, ran.json().get_bool("written")), (0, Some(false)));

    // An edit undoes it.
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("\"deb12\"", "\"deb13\"")).unwrap();
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    let doc = ran.json();
    assert_eq!((ran.exit, doc.get_bool("accepted")), (4, Some(false)));
    let edit = &doc.arr_at(&["edits"])[0];
    assert_eq!(edit.get_str("path"), Some("/host/hostname"));
    assert_eq!(edit.get_str("file"), Some("deb13"));
    // bko-holt can't see that, and would load it.
    assert_eq!(doc.get_bool("loadable"), Some(true));
    let ran = b.mondo("layout", &accept);
    assert_eq!((ran.exit, ran.json().get_str("code")), (3, Some("hash")));
}

/// Nothing printed invites to load a draft, or to accept without a look.
#[test]
fn the_page_says_what_comes_next_and_nothing_else() {
    let tmp = Tmp::new("layout-next");
    let b = real_backup(tmp.join("m"), "deb");
    let medium = b.dir(1);
    let medium = arg(&medium);
    let page = |args: &[&str], want: i32| {
        let ran = b.mondo("layout", args);
        assert_eq!(ran.exit, want, "{}{}", ran.out, ran.err);
        assert!(!ran.out.contains("--hash"), "{}", ran.out);
        assert_eq!(ran.out.contains("bko-holt load "), want == 0, "{}", ran.out);
        ran.out
    };
    let out = page(&[], 4);
    assert!(
        out.starts_with("Backup of deb12: Debian GNU/Linux 12"),
        "{out}"
    );
    let level =
        "\nIf one of these is wrong, the restored system may not start:\n  ext4 on vda1, vda3: ";
    assert!(out.contains(level), "{out}");
    let end = format!(
        "\nNothing has been written to a disk.  To go on with these guesses, write the\n\
         layout to a file first, and then accept that:\n    \
         bko-mondo layout --output FILE --media {medium}\n"
    );
    assert!(out.ends_with(&end), "{out}");

    let file = tmp.join("deb.json");
    let name = arg(&file);
    let to_accept = format!(
        "\nNothing has been written to a disk.  To go on with these guesses:\n    \
         bko-mondo layout --accept {name} --media {medium}\n"
    );
    let out = page(&["--output", name], 4);
    let end = format!(
        "\nWritten to {name}, as a draft:\nbko-holt doesn't load it until it is accepted.  Before \
         that it only says\n    not a bko-holt dump (format \"bko-mondo-draft\", want \
         \"bko-holt\")\n{to_accept}"
    );
    assert!(out.ends_with(&end), "{out}");
    let out = page(&["--check", name], 4);
    assert!(
        out.ends_with(&format!("\nIt isn't accepted.\n{to_accept}")),
        "{out}"
    );

    // Accepted: a look at it, and then `load`.
    let doc = b.mondo("layout", &["--json", "--check", name]).json();
    let token = doc.get_str("token").unwrap();
    let load = format!(
        "  bko-holt load {name} --map vda=TARGET\n      \
         shows what will be done; writes nothing\n"
    );
    let next = format!(
        "one after the other:\n  bko-mondo layout --check {name} --media {medium}\n      \
         looks at the file and the backup once more; writes nothing\n{load}"
    );
    let out = page(&["--accept", name, "--hash", token], 0);
    let end = format!("\nAccepted, and written to {name}.  Next, as root, {next}");
    assert!(out.contains(&end), "{out}");
    let commands = out.lines().filter_map(|l| l.strip_prefix("  bko-"));
    let of = |l: &str| l.replace(name, "FILE").replace(medium, "DIR");
    let commands: Vec<String> = commands.map(of).collect();
    assert_eq!(
        commands,
        [
            "mondo layout --check FILE --media DIR",
            "holt load FILE --map vda=TARGET",
            "holt load FILE --map vda=TARGET --through mount --commit",
            "mondo unpack --layout FILE --media DIR",
            "holt load FILE --map vda=TARGET --only boot --commit",
            "holt load FILE --map vda=TARGET --only close --commit",
        ]
    );
    let taken = "\nIt is accepted as it is.  Next, as root, ";
    let out = page(&["--accept", name, "--hash", token], 0);
    assert!(out.contains(&format!("{taken}{next}")), "{out}");
    let out = page(&["--check", name], 0);
    assert!(
        out.contains(&format!("{taken}one after the other:\n{load}")),
        "{out}"
    );

    // Changed after that.  bko-holt can't see it.
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("\"deb12\"", "\"deb13\"")).unwrap();
    let ran = b.mondo("layout", &["--check", name]);
    assert_eq!(ran.exit, 4);
    let says = "\nIt isn't accepted.  But bko-holt would load it, since its format says it is:\n";
    assert!(
        ran.out.contains(says) && ran.out.ends_with(&to_accept),
        "{}",
        ran.out
    );
}

/// The format alone changed by hand, either way, and a file from before there
/// were drafts.
#[test]
fn a_format_that_nobody_accepted_is_caught() {
    let tmp = Tmp::new("layout-format");
    let b = real_backup(tmp.join("m"), "deb");
    let file = tmp.join("a.json");
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    let text = fs::read_to_string(&file).unwrap();
    let (draft, ready) = ("\"bko-mondo-draft\"", "\"bko-holt\"");
    let swap = |from: &str, to: &str| {
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(from));
        fs::write(&file, text.replacen(from, to, 1)).unwrap();
    };
    let check = || {
        let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
        let doc = ran.json();
        let get = |k| doc.get_bool(k).unwrap();
        (ran.exit, get("accepted"), get("loadable"))
    };
    let target = tmp.join("t");
    fs::create_dir(&target).unwrap();
    let unpack = || {
        let args = ["--json", "--target", arg(&target), "--layout", arg(&file)];
        let doc = b.mondo("unpack", &args).json();
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        let get = |k| doc.get_str(k).unwrap().to_string();
        (get("code"), get("text"))
    };
    swap(draft, ready);
    assert_eq!(check(), (4, false, true));
    let (code, why) = unpack();
    assert_eq!(code, "layout_not_accepted");
    assert!(why.contains("though its format says it is"), "{why}");
    // What a program is given of it is a draft again.
    let doc = b.mondo("layout", &["--json", "--check", arg(&file)]).json();
    assert_eq!(doc.str_at(&["layout", "format"]), Some("bko-mondo-draft"));

    let token = doc.get_str("token").unwrap().to_string();
    let accept = ["--accept", arg(&file), "--hash", &token];
    assert_eq!(b.mondo("layout", &accept).exit, 0);
    assert_eq!(check(), (0, true, true));
    swap(ready, draft);
    assert_eq!(check(), (4, false, false));
    assert_eq!(unpack().0, "layout_not_accepted");
    assert_eq!(b.mondo("layout", &accept).exit, 0);
    assert_eq!(check(), (0, true, true));

    let old = text
        .replace(draft, ready)
        .replace("\"schema\": 2", "\"schema\": 1");
    fs::write(&file, old).unwrap();
    let (code, why) = unpack();
    assert_eq!(code, "layout_old");
    assert!(why.contains("make it again with `bko-mondo layout --output`"));
    for form in ["--check", "--accept"] {
        let args = ["--json", form, arg(&file), "--hash", &token];
        let args = &args[..if form == "--check" { 3 } else { 5 }];
        let ran = b.mondo("layout", args);
        let doc = ran.json();
        assert_eq!((ran.exit, doc.get_str("code")), (3, Some("layout_old")));
    }
}

/// `--hash` is for a program, which has no terminal on stdin.
#[test]
fn nobody_accepts_on_a_terminal_what_they_were_not_shown() {
    let tmp = Tmp::new("layout-hash");
    let b = real_backup(tmp.join("m"), "deb");
    let file = tmp.join("a.json");
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    let before = fs::read(&file).unwrap();
    let doc = b.mondo("layout", &["--json", "--check", arg(&file)]).json();
    let token = doc.get_str("token").unwrap();
    let disc = b.dir(1);
    let args = ["layout", "--accept", arg(&file), "--hash", token];
    let args = [&args[..], &["--media", arg(&disc)]].concat();
    let Some((exit, text)) = on_a_terminal(&args, "") else {
        eprintln!("skipped: no `script` here");
        return;
    };
    assert_eq!(exit, 2, "{text}");
    assert!(
        text.contains("Leave it out: --accept shows them here"),
        "{text}"
    );
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn a_layout_that_cannot_be_written_or_read_says_why() {
    let tmp = Tmp::new("layout-odd");
    let b = real_backup(tmp.join("m"), "deb");
    let code = |args: &[&str]| {
        let ran = b.mondo("layout", &[&["--json"], args].concat());
        (
            ran.exit,
            ran.json().get_str("code").unwrap_or("").to_string(),
        )
    };
    let file = tmp.join("a.json");
    let link = tmp.join("link");
    symlink(&file, &link).unwrap();
    let want = |exit, c: &str| (exit, c.to_string());
    assert_eq!(code(&["--output", arg(&link)]), want(3, "output"));
    assert_eq!(code(&["--output", "/nonexistent/a"]), want(3, "output"));
    assert_eq!(code(&["--check", arg(&file)]), want(3, "not_a_layout"));
    let none = [("BKO_HOLT_NO_COMMIT", "1")];
    let ran = b.mondo_env("layout", &["--output", arg(&file)], &none);
    assert_eq!((ran.exit, file.exists()), (4, false));
    assert!(
        ran.out
            .ends_with("\nBKO_HOLT_NO_COMMIT is set: nothing was written.\n")
    );
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    assert_eq!(code(&["--check", arg(&link)]), want(3, "output"));
    let hash = "0".repeat(64);
    assert_eq!(
        code(&["--accept", arg(&link), "--hash", &hash]),
        want(3, "output")
    );
    for bad in ["", "{", "{}", "\u{ff}"] {
        fs::write(tmp.join("bad"), bad).unwrap();
        assert_eq!(
            code(&["--check", arg(&tmp.join("bad"))]),
            want(3, "not_a_layout")
        );
    }

    // Answers that can't be: of the wrong form, and of the wrong kind.
    assert_eq!(code(&["--set", "vda.table=x"]), want(2, "usage"));
    assert_eq!(code(&["--set", "vda.table=gpt"]), want(2, "usage"));
    // Faults, each on a line of its own and in the document.
    let text = fs::read_to_string(&file).unwrap();
    let broken = text.replace("\"start_lba\": 2048", "\"start_lba\": 63");
    assert_ne!(broken, text);
    let broken = broken.replace(
        "\"format\": \"bko-mondo-draft\"",
        "\"format\": \"bko-mondo-draft\", \"x\": 1",
    );
    fs::write(&file, broken.replacen("\"vda1\"", "\"vda9\"", 1)).unwrap();
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    let doc = ran.json();
    assert_eq!((ran.exit, doc.get_str("code")), (3, Some("layout_bad")));
    let faults = doc.arr_at(&["faults"]);
    assert!(!faults.is_empty() && doc.get("needs").unwrap().is_null());
    assert!(
        ran.err.contains(faults[0].get_str("path").unwrap()),
        "{}",
        ran.err
    );

    // Another backup's.
    let other = real_backup(tmp.join("n"), "ubuefi");
    fs::write(&file, text).unwrap();
    let ran = other.mondo("layout", &["--json", "--check", arg(&file)]);
    assert_eq!(ran.json().get_str("code"), Some("layout_other_backup"));
}

#[test]
fn what_only_the_user_knows_is_asked_for_in_the_document() {
    let tmp = Tmp::new("layout-needs");
    let b = real_backup(tmp.join("m"), "deb");
    let list = b.dir(1).join("archives/filelist.0");
    let text = fs::read_to_string(&list).unwrap();
    let kept = text
        .lines()
        .filter(|l| !l.contains("mkinitramfs") && !l.contains("initramfs-tools"));
    fs::write(&list, kept.collect::<Vec<_>>().join("\n") + "\n").unwrap();
    let ran = b.mondo("layout", &["--json"]);
    let doc = ran.json();
    assert_eq!((ran.exit, doc.get_str("code")), (3, Some("needs_answer")));
    let need = &doc.arr_at(&["needs"])[0];
    assert_eq!(need.get_str("name"), Some("boot.generator"));
    assert!(ran.err.contains("--set boot.generator="), "{}", ran.err);
    let ran = b.mondo("layout", &["--set", "boot.generator=initramfs-tools"]);
    assert_eq!(ran.exit, 4, "{}", ran.err);
    assert!(
        ran.out
            .contains("\nGiven by you:\n  boot.generator=initramfs-tools\n")
    );
}

#[test]
fn a_layout_that_finds_no_room_leaves_nothing() {
    let Some(tmp) = as_root("a_layout_that_finds_no_room_leaves_nothing") else {
        return;
    };
    let b = real_backup(tmp.join("m"), "deb");
    let t = tmp.join("t");
    mount(&t, "size=1m,mode=755");
    let file = t.join("deb.json");
    let fill = || assert!(fs::write(t.join("full"), vec![1; 1 << 21]).is_err());
    fill();
    let ran = b.mondo("layout", &["--json", "--output", arg(&file)]);
    assert_eq!((ran.exit, ran.json().get_str("code")), (1, Some("output")));
    assert_eq!(fs::read_dir(&t).unwrap().count(), 1);
    // An accepted one that finds none stays as it was.
    fs::remove_file(t.join("full")).unwrap();
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    let before = fs::read(&file).unwrap();
    let token = b.mondo("layout", &["--json", "--check", arg(&file)]).json();
    let token = token.get_str("token").unwrap().to_string();
    fill();
    let ran = b.mondo("layout", &["--accept", arg(&file), "--hash", &token]);
    assert_eq!((ran.exit, fs::read(&file).unwrap() == before), (1, true));
    assert_eq!(fs::read_dir(&t).unwrap().count(), 2);
}

/// Every golden layout comes out of the command as it is, and is taken back.
#[test]
fn each_real_backup_goes_through_all_three_forms() {
    let tmp = Tmp::new("layout-all");
    for (name, codes) in [
        ("deb", &["ext_features"][..]),
        // Nor has it the loaders' bytes: whose copy one is can't be told.
        ("ubuefi", &["ext_features", "efi_entry", "not_known"]),
        // SELinux is on and `real_backup` has no lists of attributes, but star
        // keeps the labels in its sets.
        ("rlvm", &["xfs_features"]),
    ] {
        let b = real_backup(tmp.join(&format!("m-{name}")), name);
        let file = tmp.join(&format!("{name}.json"));
        let ran = b.mondo("layout", &["--json", "--output", arg(&file)]);
        let doc = ran.json();
        assert_eq!((ran.exit, &ran.err[..]), (4, ""), "{name}");
        let layout = doc.get("layout").unwrap();
        let open = layout.arr_at(&["mondo", "open"]);
        let open: Vec<_> = open.iter().filter_map(|o| o.get_str("code")).collect();
        assert_eq!(open, codes, "{name}");
        let written = json::parse(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written.compact(), layout.compact(), "{name}");
        // The golden one, but for the loaders on the ESP: their bytes are too
        // many to keep, so nothing is known of them here.
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/layout");
        let golden = fs::read_to_string(format!("{fixtures}/{name}.json")).unwrap();
        let golden = json::parse(&golden).unwrap();
        for part in ["host", "os", "firmware", "storage", "boot"] {
            let of = |v: &Value| -> Vec<(String, String)> {
                let all = v.get(part).unwrap().as_object().unwrap().iter();
                all.filter(|(k, _)| k != "esps")
                    .map(|(k, v)| (k.clone(), v.compact()))
                    .collect()
            };
            assert_eq!(of(&written), of(&golden), "{name}: {part}");
        }

        let token = doc.get_str("token").unwrap();
        let ran = b.mondo("layout", &["--accept", arg(&file), "--hash", token]);
        assert_eq!(ran.exit, 0, "{name}: {}", ran.err);
        let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
        let doc = ran.json();
        assert_eq!((ran.exit, doc.get_bool("accepted")), (0, Some(true)));
        assert_eq!(doc.get_str("token"), Some(token), "{name}");
    }
}

/// The real records and one made up big file: whether that fits on /boot.
#[test]
fn check_says_whether_the_files_fit_on_a_layouts_file_systems() {
    let tmp = Tmp::new("layout-room");
    let b = real_backup(tmp.join("m"), "deb");
    b.big(0, "/boot/big", &[&vec![7; 9 << 20]]);
    // Else nobody could give it a smaller /boot.
    let log = String::from_utf8(fixture("layout/deb/log")).unwrap();
    let used = "  93608    804940  11%";
    assert!(log.contains(used));
    b.put(
        1,
        "0.mondoarchive.log",
        log.replace(used, " 3608 894940 1%"),
    );
    // It needn't be accepted for this.
    let made = |name: &str, more: &[&str]| {
        let file = tmp.join(name);
        let ran = b.mondo("layout", &[&["--output", arg(&file)], more].concat());
        assert_eq!(ran.exit, 4, "{}{}", ran.out, ran.err);
        file
    };
    let file = made("deb.json", &[]);
    let ran = b.mondo("check", &["--layout", arg(&file)]);
    let room = "\nRoom for the files:\n  \
                / (ext4 on vda3): the files take about 68 KiB, and it holds 12.8 GiB: they fit\n  \
                /boot (ext4 on vda1): the files take about 9 MiB, and it holds 926.3 MiB: they \
                fit\n\n";
    assert!(ran.out.contains(room), "{}", ran.out);
    let missing = "\n\nBackup: something is damaged or missing: see above.\nRoom: ";
    let end = format!("{missing}the files fit on the layout's file systems.\n");
    assert!(ran.out.ends_with(&end), "{}", ran.out);
    assert_eq!(ran.exit, 4);
    let doc = |b: &Backup, more: &[&str]| b.mondo("check", &[&["--json"], more].concat()).json();
    let of = |doc: &Value| -> Vec<(String, String)> {
        let get = |r: &Value, k| r.get_str(k).unwrap().to_string();
        let all = doc.arr_at(&["room"]).iter();
        all.map(|r| (get(r, "mounted_at"), get(r, "fits")))
            .collect()
    };
    let want = |boot: &str| [("/".into(), "yes".into()), ("/boot".into(), boot.into())];
    let got = doc(&b, &["--layout", arg(&file)]);
    assert_eq!(of(&got), want("yes"));
    // Without a layout there is nothing to compare with.
    assert!(doc(&b, &[]).get("room").unwrap().is_null());
    // They fit, so no disk has to be larger.
    let boot = &got.arr_at(&["room"])[1];
    assert!(boot.get("larger_by_bytes").unwrap().is_null());

    // `layout --check` says the same of the file systems, and doesn't read the backup for
    // it: with a damaged slice it is as well.
    let slice = b.dir(1).join("archives/slice-0000000.00001.dat.gz");
    let whole = fs::read(&slice).unwrap();
    fs::write(&slice, "damaged").unwrap();
    let bytes = fs::read(&file).unwrap();
    let look = b.mondo("layout", &["--json", "--check", arg(&file)]);
    assert_eq!((look.exit, &look.err[..]), (4, ""));
    let look = look.json();
    let (of_layout, of_check) = (look.arr_at(&["room"]), got.arr_at(&["room"]));
    assert_eq!((of_layout.len(), of_check.len()), (2, 2));
    for (a, b) in of_layout.iter().zip(of_check) {
        for k in ["mounted_at", "on", "holds_bytes"] {
            assert!(!a.get(k).unwrap().is_null(), "{k}");
        }
        // Each of its fields is one of `check`'s too.
        for (k, v) in a.as_object().unwrap() {
            assert_eq!(Some(v), b.get(k), "{k}");
        }
        assert!(a.get("needs_bytes").is_none() && a.get("fits").is_none());
    }
    let fit = |r: &Value| r.get_str("fit").map(ToString::to_string);
    assert_eq!(fit(&of_layout[0]).as_deref(), Some("vda=fill"));
    assert_eq!(fit(&of_layout[1]), None);
    // The file is as it was, and the other two forms have nothing there.
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let anew = b.mondo("layout", &["--json"]).json();
    assert!(anew.get("room").unwrap().is_null());
    let token = look.get_str("token").unwrap();
    let copy = tmp.join("accepted.json");
    fs::copy(&file, &copy).unwrap();
    let accept = ["--json", "--accept", arg(&copy), "--hash", token];
    let done = b.mondo("layout", &accept);
    assert_eq!(done.exit, 0, "{}", done.err);
    assert!(done.json().get("room").unwrap().is_null());
    fs::write(&slice, whole).unwrap();

    // By the user's answer /boot is too small.
    let small = made("small.json", &["--set", "vda1.sectors=16384"]);
    let ran = b.mondo("check", &["--layout", arg(&small)]);
    // Something is missing too, as nearly always, but this comes first.
    assert_eq!(ran.exit, 7);
    let room = "\n  /boot (ext4 on vda1): the files take about 9 MiB, and it holds 5.3 MiB: they \
                don't fit\n  \
                That can be more than on the old machine, since a file with several names (hard \
                links) comes back as one file for each of Mondo's sets that has a name of it.\n  \
                What to do: a larger disk alone doesn't help /boot: ";
    assert!(ran.out.contains(room), "{}", ran.out);
    let missing = "\n\nBackup: something is damaged or missing: see above.\nRoom: ";
    let end = format!(
        "{missing}the files DON'T FIT on the layout's file systems.  What to do is above.\n"
    );
    assert!(ran.out.ends_with(&end), "{}", ran.out);
    let got = doc(&b, &["--layout", arg(&small)]);
    assert_eq!(got.get_u64("exit"), Some(7));
    assert_eq!(of(&got), want("no"));
    // No larger disk helps /boot.
    let boot = &got.arr_at(&["room"])[1];
    assert!(boot.get("larger_by_bytes").unwrap().is_null());

    // A layout of another backup says nothing of this one.
    let other = real_backup(tmp.join("n"), "ubuefi");
    let got = doc(&other, &["--layout", arg(&file)]);
    assert_eq!(got.get_u64("exit"), Some(3));
    assert_eq!(got.get_str("code"), Some("layout_other_backup"));
}

/// What every refusal ends with: `the_way_on_of_a_refusal_leads_somewhere`.
const WAY_ON: &str = ".  The files in the backup can still be restored: mount an empty file system, \
                      and give its mount point to `bko-mondo unpack --target DIR`";

/// A refusal has its code in the document and its text on stderr, exits 3,
/// and leaves no file.
#[test]
fn what_cannot_be_made_again_is_refused_by_its_code() {
    let tmp = Tmp::new("layout-refused");
    let file = tmp.join("out.json");
    let check = |b: &Backup, code: &str, words: &str| {
        let ran = b.mondo("layout", &["--json", "--output", arg(&file)]);
        let doc = ran.json();
        assert_eq!((ran.exit, doc.get_str("code")), (3, Some(code)));
        assert_eq!(doc.get_str("format"), Some("bko-mondo-error"));
        assert!(doc.get("needs").unwrap().is_null(), "{code}");
        let text = doc.get_str("text").unwrap();
        assert!(text.contains(words), "{text}");
        // Each says what can still be done.
        assert_eq!(text.matches(WAY_ON).count(), 1, "{text}");
        let ran = b.mondo("layout", &["--output", arg(&file)]);
        assert_eq!((ran.exit, &ran.out[..]), (3, ""), "{code}");
        assert!(ran.err.starts_with("bko-mondo: "), "{}", ran.err);
        assert!(ran.err.contains(words), "{}", ran.err);
        assert!(!file.exists(), "{code}");
    };
    // NAME with its file list, and FILE in its only set, changed.
    let list = |name: &str, keep: &dyn Fn(&str) -> bool| {
        let b = real_backup(tmp.join(&format!("{name}-{}", fresh())), name);
        let path = b.dir(1).join("archives/filelist.0");
        let text = fs::read_to_string(&path).unwrap();
        let kept: String = text.split_inclusive('\n').filter(|l| keep(l)).collect();
        assert_ne!(kept, text);
        fs::write(&path, kept).unwrap();
        b
    };
    let etc = list("deb", &|l| l.starts_with("/etc/"));
    check(&etc, "partial_backup", "a kernel in /boot");
    // As `trial-formats/lzo`: not even os-release.
    let link = list("rlvm", &|l| {
        l.starts_with("/etc/") || l.starts_with("/usr/share")
    });
    check(&link, "partial_backup", "GRUB's directory in /boot");
    let no_id = list("deb", &|l| !l.contains("os-release"));
    check(&no_id, "os_unknown", "no os-release");
    let no_x86 = list("deb", &|l| !l.contains("ld-linux"));
    check(&no_x86, "arch", "x86-64");

    // Records: a file system that can't be made yet, and one no line of the
    // system's own files agrees with.
    let records = |name: &str, from: &str, to: &str| {
        let b = real_backup(tmp.join(&format!("{name}-{}", fresh())), name);
        let rec = b.top.join("records");
        let path = rec.join("tmp/mountlist.txt");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{text}");
        fs::write(&path, text.replacen(from, to, 1)).unwrap();
        let mut tar = Command::new("tar");
        tar.arg("-C").arg(&rec).args(["-czf", "-", "."]);
        fs::write(b.dir(1).join("images/all.tar.gz"), run(&mut tar, b"")).unwrap();
        b
    };
    let b = records("deb", "/dev/vda3 / ext4", "/dev/vda3 / zfs");
    check(&b, "zfs", "/ is on ZFS");
    // One that can be made, but the log has another there.
    let b = records("deb", "/dev/vda3 / ext4", "/dev/vda3 / btrfs");
    check(&b, "records_disagree", "btrfs");
    let b = records("deb", "/dev/vda1 /boot ext4", "/dev/vda1 image ntfs");
    check(&b, "partition_image", "/dev/vda1");
    let b = records("deb", "/dev/vda3 / ext4", "/dev/vda3 / ext4 much");
    check(&b, "not_understood", "mountlist.txt, line ");

    let b = real_backup(tmp.join("no-list"), "deb");
    fs::remove_file(b.dir(1).join("archives/filelist.0")).unwrap();
    check(&b, "unreadable", "the file list of set 0 can't be read");
}

/// The user who is refused does what the text says, and nothing else.
#[test]
fn the_way_on_of_a_refusal_leads_somewhere() {
    let Some(tmp) = as_root("the_way_on_of_a_refusal_leads_somewhere") else {
        return;
    };
    let b = real_backup(tmp.join("m"), "deb");
    let list = b.dir(1).join("archives/filelist.0");
    let text = fs::read_to_string(&list).unwrap();
    fs::write(&list, text.replace("os-release", "os-releases")).unwrap();
    let ran = b.mondo("layout", &[]);
    assert_eq!(ran.exit, 3, "{}", ran.out);
    assert!(ran.err.ends_with(&format!("{WAY_ON}\n")), "{}", ran.err);

    let t = tmp.join("t");
    fs::create_dir(&t).unwrap();
    let dry = ["--target", arg(&t), "--dry-run"];
    // An empty directory alone isn't enough, so the text doesn't say that.
    let ran = b.mondo("unpack", &dry);
    assert_eq!(ran.exit, 3, "{}", ran.out);
    assert!(ran.err.contains("nothing is mounted at "), "{}", ran.err);
    mount(&t, "size=16m,mode=755");
    let ran = b.mondo("unpack", &dry);
    assert!([0, 4].contains(&ran.exit), "{}", ran.err);
    assert_eq!(fs::read_dir(&t).unwrap().count(), 0);
    let ran = b.mondo("unpack", &dry[..2]);
    // The set has only what `layout` reads, and that is said.
    assert_eq!(ran.exit, 4, "{}", ran.err);
    let from = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/layout/deb/files"
    );
    for name in ["etc/fstab", "boot/grub/grub.cfg"] {
        let same = fs::read(t.join(name)).unwrap();
        assert!(
            same == fs::read(Path::new(from).join(name)).unwrap(),
            "{name}"
        );
    }
}

/// Another directory each time.
fn fresh() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// An answer that overrules the backup waits for a yes, is kept in the file,
/// and is judged with it.
#[test]
fn an_answer_is_kept_and_an_edit_needs_a_new_yes() {
    let tmp = Tmp::new("layout-set");
    let b = real_backup(tmp.join("m"), "ubuefi");
    let file = tmp.join("a.json");
    let id = "11111111-2222-4333-8444-555555555555";
    let set = format!("vda.id={id}");
    let ran = b.mondo("layout", &["--json", "--set", &set, "--output", arg(&file)]);
    let doc = ran.json();
    assert_eq!(ran.exit, 4, "{}", ran.err);
    let layout = doc.get("layout").unwrap();
    let table = layout.arr_at(&["storage", "disks"])[0].get("partition_table");
    assert_eq!(table.unwrap().get_str("disk_guid"), Some(id));
    let answers = layout.arr_at(&["mondo", "answers"]);
    assert_eq!(answers[0].as_str(), Some(&set[..]));
    let open = layout.arr_at(&["mondo", "open"]);
    let codes: Vec<_> = open.iter().filter_map(|o| o.get_str("code")).collect();
    // `not_known`: `real_backup` hasn't the bytes of the loaders.
    let want = ["overruled", "ext_features", "efi_entry", "not_known"];
    assert_eq!(codes, want);
    let ran = b.mondo("layout", &["--check", arg(&file)]);
    assert_eq!(ran.exit, 4);
    assert!(ran.out.contains(&format!("\nGiven by you:\n  {set}\n")));

    let seen = |b: &Backup| {
        let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
        let doc = ran.json();
        (
            ran.exit,
            doc.arr_at(&["edits"]).len(),
            doc.get_str("token").unwrap().to_string(),
        )
    };
    let (exit, edits, first) = seen(&b);
    assert_eq!((exit, edits), (4, 0));
    let yes = |t: &str| b.mondo("layout", &["--accept", arg(&file), "--hash", t]);
    assert_eq!(yes(&first).exit, 0);
    assert_eq!(seen(&b), (0, 0, first.clone()));

    // An edit that is sound: accepted by its own token, and by no older one.
    let text = fs::read_to_string(&file).unwrap();
    let edited = text.replace("\"reserved_blocks\": 199923", "\"reserved_blocks\": 100000");
    assert_ne!(edited, text);
    fs::write(&file, edited).unwrap();
    let (exit, edits, second) = seen(&b);
    assert_eq!((exit, edits), (4, 1));
    assert_ne!(second, first);
    assert_eq!(yes(&first).exit, 3);
    assert_eq!(yes(&second).exit, 0);
    assert_eq!(seen(&b), (0, 1, second));

    // Another answer in the file is another layout.
    let text = fs::read_to_string(&file).unwrap();
    let other = text.replace(&set, "vda.id=99999999-2222-4333-8444-555555555555");
    fs::write(&file, other).unwrap();
    let (exit, edits, _) = seen(&b);
    assert_eq!((exit, edits), (4, 2));
    // And one that can't be is none.
    fs::write(&file, text.replace(&set, "vda.id=none")).unwrap();
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    assert_eq!(
        (ran.exit, ran.json().get_str("code")),
        (3, Some("layout_bad"))
    );
}

/// A backup without os-release is asked for its system, and takes only a true
/// answer; the restored system is then what the user has accepted.
#[test]
fn a_system_without_a_name_is_named_by_the_user() {
    let tmp = Tmp::new("layout-os");
    let b = real_backup(tmp.join("m"), "deb");
    let list = b.dir(1).join("archives/filelist.0");
    let text = fs::read_to_string(&list).unwrap();
    let kept = text.split_inclusive('\n');
    let kept: String = kept.filter(|l| !l.contains("os-release")).collect();
    fs::write(&list, kept).unwrap();
    let file = tmp.join("a.json");
    let make = |set: &str| b.mondo("layout", &["--json", "--set", set, "--output", arg(&file)]);

    let ran = b.mondo("layout", &[]);
    assert_eq!(ran.exit, 3, "{}", ran.out);
    let way = "it looks like Debian 12: if that is so, give --set os=debian:12.  ";
    // The text is broken into lines, or not.
    let err = ran.err.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(err.contains(way.trim()), "{err}");
    let ran = make("os=rocky:10");
    assert_eq!(ran.exit, 2, "{}", ran.err);
    assert_eq!(make("os=debian:11").exit, 2);
    assert!(!file.exists());

    let ran = make("os=debian:12");
    assert_eq!(ran.exit, 4, "{}", ran.err);
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    assert_eq!(ran.exit, 4, "{}", ran.err);
    let doc = ran.json();
    assert_eq!(doc.arr_at(&["edits"]).len(), 0);
    let token = doc.get_str("token").unwrap().to_string();
    let ran = b.mondo("layout", &["--accept", arg(&file), "--hash", &token]);
    assert_eq!(ran.exit, 0, "{}", ran.err);
    // An edit can't put in what the answers don't give.
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"os=debian:12\""));
    fs::write(&file, text.replace("\"os=debian:12\"", "\"os=debian:11\"")).unwrap();
    let ran = b.mondo("layout", &["--json", "--check", arg(&file)]);
    assert_eq!(ran.exit, 3, "{}", ran.out);
}

/// The list for programs has what `--set os=` takes, and all of it.
#[test]
fn the_systems_that_layout_takes_are_listed() {
    let ran = mondo(&["systems", "--json"]);
    assert_eq!((ran.exit, &ran.err[..]), (0, ""));
    let doc = ran.json();
    assert_eq!(doc.get_str("format"), Some("bko-mondo-systems"));
    let get = |s: &Value, k: &str| s.get_str(k).unwrap().to_string();
    let all = doc.arr_at(&["systems"]).iter();
    let all: Vec<_> = all.map(|s| (get(s, "name"), get(s, "os"))).collect();
    let has = |name: &str, os: &str| all.contains(&(name.into(), os.into()));
    assert!(has("Debian 12", "debian:12") && has("Ubuntu 24.04", "ubuntu:24.04"));
    // It has no releases.
    assert!(has("Kali Linux", "kali"));

    let text = mondo(&["systems"]).out;
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), all.len());
    for (line, (name, os)) in lines.iter().zip(&all) {
        assert!(line.starts_with(name.as_str()), "{line}");
        assert!(line.ends_with(&format!(" os={os}")), "{line}");
        assert!(line.len() <= 80, "{line}");
    }

    // A wrong answer is told the same list.
    let tmp = Tmp::new("systems");
    let b = real_backup(tmp.join("m"), "deb");
    let ran = b.mondo("layout", &["--json", "--set", "os=arch:1"]);
    assert_eq!(ran.exit, 2, "{}", ran.err);
    let each: Vec<_> = all.iter().map(|(_, os)| os.as_str()).collect();
    let takes = format!("It takes {}", each.join(", "));
    let doc = ran.json();
    assert!(doc.get_str("text").unwrap().ends_with(&takes));
}

/// `bko-mondo ARGS` on a terminal of its own (`script`), with ANSWER typed
/// after a question, and an `accept` before it.
fn on_a_terminal(args: &[&str], answer: &str) -> Option<(i32, String)> {
    asked_on_a_terminal(args, answer, || {})
}

/// The same, with THINKING done between the question and the answer.
fn asked_on_a_terminal(args: &[&str], answer: &str, thinking: impl Fn()) -> Option<(i32, String)> {
    let mut line = env!("CARGO_BIN_EXE_bko-mondo").to_string();
    for a in args {
        let _ = write!(line, " '{a}'");
    }
    let mut child = Command::new("script")
        .args(["-qec", &line, "/dev/null"])
        .env_remove("BKO_HOLT_NO_COMMIT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take().unwrap();
    // Too early to be an answer.
    stdin.write_all(b"accept\n").unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (mut text, mut part, mut asked) = (Vec::new(), [0; 4096], false);
    loop {
        let n = stdout.read(&mut part).unwrap();
        text.extend(&part[..n]);
        if n == 0 {
            break;
        }
        let question = b"\nType accept to take ";
        let there = text.windows(question.len()).any(|w| w == question);
        if there && text.ends_with(b": ") && !asked {
            thinking();
            stdin.write_all(answer.as_bytes()).unwrap();
            asked = true;
        }
    }
    let status = child.wait().unwrap();
    drop(stdin);
    let text = String::from_utf8(text).unwrap().replace('\r', "");
    // The terminal shows what is typed too early at once.
    let text = text.strip_prefix("accept\n").unwrap_or(&text).into();
    Some((status.code().unwrap(), text))
}

#[test]
fn only_the_word_accept_is_a_yes() {
    let tmp = Tmp::new("layout-ask");
    let b = real_backup(tmp.join("m"), "deb");
    let file = tmp.join("deb.json");
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    let before = fs::read(&file).unwrap();
    let disc = b.dir(1);
    let args = ["layout", "--accept", arg(&file), "--media", arg(&disc)];
    for no in ["\n", "yes\n", "y\n", "accept it\n", "ACCEPT\n"] {
        let Some((exit, text)) = on_a_terminal(&args, no) else {
            eprintln!("skipped: no `script` here");
            return;
        };
        assert_eq!(exit, 4, "{no:?}: {text}");
        assert!(text.contains("\n  ext4 on vda1, vda3: "), "{text}");
        assert!(
            text.contains("\nType accept to take this point as it is: "),
            "{text}"
        );
        assert!(
            text.ends_with("Not accepted.  Nothing was written.\n"),
            "{text}"
        );
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    // A yes is to what was shown, not to what an editor has made of the file
    // since.
    let edited = String::from_utf8(before.clone()).unwrap();
    let edited = edited.replace("\"deb12\"", "\"deb13\"");
    let edit = || fs::write(&file, &edited).unwrap();
    let (exit, text) = asked_on_a_terminal(&args, "accept\n", edit).unwrap();
    assert_eq!(exit, 3, "{text}");
    let says = "the file has changed since it was read: look at it again with --check";
    assert!(text.contains(says), "{text}");
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    fs::write(&file, &before).unwrap();
    let (exit, text) = on_a_terminal(&args, "accept\n").unwrap();
    assert_eq!(exit, 0, "{text}");
    assert!(text.contains("\nAccepted, and written to "), "{text}");
    assert_eq!(b.mondo("layout", &["--check", arg(&file)]).exit, 0);
    let (exit, text) = on_a_terminal(&args, "").unwrap();
    assert_eq!(exit, 0, "{text}");
    assert!(
        text.contains("\nIt is accepted as it is.  Next, as root, one after the other:\n"),
        "{text}"
    );
}

#[test]
fn unpack_wants_an_accepted_layout_and_its_file_systems() {
    let Some(tmp) = as_root("unpack_wants_an_accepted_layout_and_its_file_systems") else {
        return;
    };
    let b = real_backup(tmp.join("m"), "deb");
    let t = tmp.join("t");
    mount(&t, "size=16m,mode=755");
    let file = tmp.join("deb.json");
    assert_eq!(b.mondo("layout", &["--output", arg(&file)]).exit, 4);
    let code = |b: &Backup| {
        let args = ["--json", "--target", arg(&t), "--layout", arg(&file)];
        let ran = b.mondo("unpack", &args);
        let doc = ran.json();
        assert_eq!(ran.exit, 3, "{}", ran.err);
        assert_eq!(fs::read_dir(&t).unwrap().count(), 0, "nothing was written");
        let get = |k| doc.get_str(k).unwrap().to_string();
        (get("code"), get("text"))
    };
    let (c, text) = code(&b);
    assert_eq!(c, "layout_not_accepted");
    assert!(text.contains("bko-mondo layout --accept "), "{text}");
    let doc = b.mondo("layout", &["--json", "--check", arg(&file)]).json();
    let token = doc.get_str("token").unwrap();
    let ran = b.mondo("layout", &["--accept", arg(&file), "--hash", token]);
    assert_eq!(ran.exit, 0, "{}", ran.err);
    // The tests' file system isn't the layout's.
    let (c, text) = code(&b);
    assert_eq!(c, "target");
    assert!(
        text.contains("type ext4 at /, and in the target that is of the type tmpfs"),
        "{text}"
    );
    let other = real_backup(tmp.join("n"), "ubuefi");
    assert_eq!(code(&other).0, "layout_other_backup");

    // Nobody but root of the machine can mount ext4, so the mount table that
    // the command sees is changed: these two are of that type.
    mount(&t.join("boot"), "size=16m,mode=755");
    let script = "sed 's/ - tmpfs / - ext4 /' /proc/self/mountinfo > \"$1\" && \
                  mount --bind \"$1\" /proc/$$/mountinfo && shift && exec \"$@\"";
    let mut unpack = Command::new("sh");
    unpack.args(["-c", script, "-", arg(&tmp.join("mounts"))]);
    unpack.arg(env!("CARGO_BIN_EXE_bko-mondo"));
    unpack.args(["unpack", "--json", "--target", arg(&t)]);
    unpack.args(["--layout", arg(&file), "--media", arg(&b.dir(1))]);
    let out = unpack.env_remove("BKO_HOLT_NO_COMMIT").output().unwrap();
    let doc = json::parse(&String::from_utf8(out.stdout).unwrap()).unwrap();
    // The set has only what `layout` reads.
    assert_eq!(out.status.code(), Some(4), "{doc:?}");
    assert_eq!(doc.get_str("format"), Some("bko-mondo-unpack"));
    // What to look at, for who asked, and nowhere in the target.
    let now = doc.arr_at(&["check_now"]);
    let now: Vec<_> = now
        .iter()
        .map(|o| (o.get_str("code"), o.get_str("level")))
        .collect();
    assert_eq!(now, [(Some("ext_features"), Some("start"))]);
    let grep = Command::new("grep")
        .args(["-rlF", "Check these now", arg(&t)])
        .output();
    assert_eq!(grep.unwrap().stdout, b"");
    let fixture = "tests/fixtures/layout/deb/files/";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join(fixture);
    for name in ["etc/fstab", "boot/grub/grub.cfg"] {
        let same = fs::read(t.join(name)).unwrap() == fs::read(fixture.join(name)).unwrap();
        assert!(same, "{name}");
    }
}
