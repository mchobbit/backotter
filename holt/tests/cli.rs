//! The binary: arguments, exit codes, the Debian 13 gate, and a dump of the
//! machine the tests run on checked against lsblk.  `load` has its own tests
//! (`tests/load_cli.rs`).

use bko_holt::json::{self, Value};
use bko_holt::testutil::Tree;
use std::process::{Command, Output};

fn bin(args: &[&str], env: &[(&str, &str)]) -> Output {
    // BKO_HOLT_BIN: the binary, when these tests run outside the build
    // tree (copied into a test guest).
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    let mut c = Command::new(exe);
    // The archiver thread cap (load/archcap.rs) a shell may export changes
    // the plans; ENV gives it when a test wants one.
    c.args(args).env_remove("BKO_ARCHIVER_THREADS");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

/// The core file limits, soft and hard, of a bko-holt run with ARGS, looked
/// at while it waits to write to a full socket.
/// (Under testvm/holt-warm the hard limit is 0 already, which shows
/// nothing: run the test binary from a login shell there to see it fail.)
#[cfg(target_os = "linux")]
fn core_limits(args: &[&str]) -> Option<String> {
    use std::io::{ErrorKind, Read, Write};
    let (mut into, mut from) = std::os::unix::net::UnixStream::pair().unwrap();
    into.set_nonblocking(true).unwrap();
    let mut full = 0;
    loop {
        match into.write(&[b' '; 4096]) {
            Ok(n) => full += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => panic!("{e}"),
        }
    }
    into.set_nonblocking(false).unwrap();
    let exe = std::env::var("BKO_HOLT_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    let mut c = Command::new(exe)
        .args(args)
        .stderr(std::os::fd::OwnedFd::from(into.try_clone().unwrap()))
        .stdout(std::os::fd::OwnedFd::from(into))
        .spawn()
        .unwrap();
    let core = || {
        let l = std::fs::read_to_string(format!("/proc/{}/limits", c.id())).unwrap_or_default();
        let l = l.lines().find(|l| l.starts_with("Max core file size"))?.to_string();
        Some(l.split_whitespace().skip(4).take(2).collect::<Vec<_>>().join(" "))
    };
    let mut got = None;
    for _ in 0..200 {
        got = core();
        if got.as_deref() == Some("0 0") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut out = Vec::new();
    from.read_to_end(&mut out).unwrap();
    c.wait().unwrap();
    assert!(out.len() > full, "it was still to write");
    got
}

/// dump leaves no core file: its limit is 0, for it and its children.
#[cfg(target_os = "linux")]
#[test]
fn dump_makes_no_core_file() {
    let t = Tree::new("cli-core");
    t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
    let got = core_limits(&["dump", "--sysroot", t.root().to_str().unwrap()]);
    assert_eq!(got.as_deref(), Some("0 0"));
}

/// Nor does a load that writes, in text mode as under --json.
#[cfg(target_os = "linux")]
#[test]
fn load_makes_no_core_file() {
    let t = Tree::new("cli-core-load");
    t.file("/layout.json", "{}");
    let layout = t.p("/layout.json");
    // (It refuses that layout, on standard error.)
    for more in [&["--only", "boot"][..], &["--only", "boot", "--json"]] {
        let args = ["load", layout.to_str().unwrap(), "--sysroot", t.root().to_str().unwrap()];
        let got = core_limits(&[&args[..], more].concat());
        assert_eq!(got.as_deref(), Some("0 0"), "{more:?}");
    }
}

#[test]
fn help_and_version() {
    for a in ["-h", "--help"] {
        let o = bin(&[a], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert!(stdout(&o).starts_with("Usage: bko-holt dump"));
        let o = bin(&["dump", a], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert!(stdout(&o).starts_with("Usage: bko-holt dump [--compact]"));
        let o = bin(&["load", a], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert!(stdout(&o).starts_with("Usage: bko-holt load LAYOUT.json"));
    }
    for a in ["-V", "--version"] {
        let o = bin(&[a], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert_eq!(
            stdout(&o),
            format!("bko-holt {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
    let o = bin(&["--license"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(stdout(&o), include_str!("../LICENSE"));
    assert!(
        stdout(&o)
            .contains("GNU GENERAL PUBLIC LICENSE\n                       Version 3, 29 June 2007")
    );
}

#[test]
fn bad_arguments_exit_2() {
    let o = bin(&[], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("say dump or load"));
    let o = bin(&["--frobnicate"], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("unknown argument \"--frobnicate\""));
    assert!(stdout(&o).is_empty());
    let o = bin(&["dump", "--frobnicate"], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("unknown argument \"--frobnicate\""));
    let o = bin(&["dump", "--sysroot"], &[]);
    assert_eq!(o.status.code(), Some(2));
    let o = bin(&["dump", "--sysroot", "/no/such/dir"], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("not a directory"));
}

/// bko-holt with ARGS, its standard output or error (ERR) on what takes no
/// writing.
fn onto(args: &[&str], sink: std::process::Stdio, err: bool) -> Output {
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    let mut c = Command::new(exe);
    c.args(args);
    if err { c.stderr(sink) } else { c.stdout(sink) };
    c.output().unwrap()
}

/// A stream whose reader has gone.
fn no_reader() -> std::process::Stdio {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(theirs);
    std::os::fd::OwnedFd::from(ours).into()
}

/// Output that can't be written ends in no panic (exit 101), and a result
/// cut short not in 0.
#[test]
fn output_that_cant_be_written() {
    for a in [&["--license"][..], &["--version"], &["dump", "--help"]] {
        let o = onto(a, no_reader(), false);
        assert_eq!(o.status.code(), Some(1), "{a:?}");
        assert!(stderr(&o).starts_with("bko-holt: standard output: Broken pipe"), "{a:?}: {}", stderr(&o));
        // Linux's file that is always full.
        if cfg!(target_os = "linux") {
            let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
            let o = onto(a, full.into(), false);
            assert_eq!(o.status.code(), Some(1), "{a:?}");
            assert!(
                stderr(&o).starts_with("bko-holt: standard output: No space left on device")
                    && stderr(&o).lines().count() == 1,
                "{a:?}: {}",
                stderr(&o)
            );
        }
    }
    let o = onto(&["--frobnicate"], no_reader(), true);
    assert_eq!(o.status.code(), Some(2));
    // A JSON document, and a dump, which name the error too.
    let o = onto(&["source", "close", "--help"], no_reader(), false);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let t = Tree::new("cli-cut-short");
    t.debian13();
    let root = t.root().to_str().unwrap();
    for (a, exit) in [
        (&["dump", "--sysroot", root][..], 1),
        (&["stick", "--sysroot", root, "--json"], 1),
        (&["load", "/no/such/layout.json", "--sysroot", root, "--json"], 2),
    ] {
        let o = onto(a, no_reader(), false);
        assert_eq!(o.status.code(), Some(exit), "{a:?}: {}", stderr(&o));
        assert_eq!(stderr(&o).matches("bko-holt: standard output: Broken pipe").count(), 1, "{a:?}: {}", stderr(&o));
    }
}

/// An argument that isn't UTF-8: refused by its place, not quoted.
#[test]
fn an_argument_that_isnt_utf8_exits_2() {
    use std::os::unix::ffi::OsStrExt;
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    let odd = std::ffi::OsStr::from_bytes(b"/mnt/B\xfcro/layout.json");
    let o = Command::new(&exe).arg("load").arg(odd).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(stdout(&o).is_empty());
    let e = stderr(&o);
    assert!(e.starts_with("bko-holt: argument 2 isn't UTF-8 text"), "{e}");
    assert!(!e.contains("ro/layout") && e.lines().count() == 1, "{e}");
    let o = Command::new(&exe).arg(odd).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).starts_with("bko-holt: argument 1 isn't"));
    // Under --json, a document as well.
    let o = Command::new(&exe)
        .arg("load")
        .arg(odd)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    let v = json::parse(&stdout(&o)).unwrap();
    assert_eq!(v.get_str("format"), Some("bko-holt-error"));
    assert_eq!(v.get_str("code"), Some("bad_args"));
    assert_eq!(v.get_str("text"), Some(stderr(&o).trim_end()));
}

#[test]
fn refuses_other_systems_with_exit_3() {
    let t = Tree::new("cli-buster");
    t.file(
        "/etc/os-release",
        "PRETTY_NAME=\"Debian GNU/Linux 10 (buster)\"\nID=debian\nVERSION_ID=\"10\"\n",
    );
    let o = bin(&["dump", "--sysroot", t.root().to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(3));
    assert!(
        stderr(&o).contains("Debian GNU/Linux 10 (buster)"),
        "{}",
        stderr(&o)
    );
    assert!(stdout(&o).is_empty());
    let empty = Tree::new("cli-empty");
    let o = bin(&["dump", "--sysroot", empty.root().to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(3));
}

/// dump's warnings are printed too, one line each: after the layout, which
/// stays JSON alone on standard output, and with exit 0.
#[test]
fn dump_prints_its_warnings() {
    let t = Tree::new("cli-warnings");
    t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
    // A vfat that fstab mounts and nothing has mounted, its label shaped
    // like a recovery key and followed by an escape.
    let key = ["cbdefghi"; 8].join("-");
    t.file(
        "/etc/fstab",
        format!("PARTLABEL={key}\u{1b}[31m /boot/efi vfat defaults 0 1\n"),
    );
    let o = bin(&["dump", "--sysroot", t.root().to_str().unwrap()], &[]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    let v = json::parse(&stdout(&o)).unwrap();
    let said: Vec<&str> = err
        .lines()
        .filter(|l| l.starts_with("bko-holt dump: warning: "))
        .collect();
    assert_eq!(
        Some(said.len()),
        v.get("warnings").and_then(Value::as_array).map(|a| a.len()),
        "{err}"
    );
    assert!(
        said.iter()
            .any(|l| l.contains("fstab mounts a vfat /boot/efi (PARTLABEL=<recovery-key>")),
        "{err}"
    );
    assert!(!err.contains(&key) && !err.contains('\u{1b}'), "{err}");
}

/// A dump that isn't root's: load refuses it, and the dump says so.
#[test]
fn unprivileged_dump_is_marked_as_refused() {
    let t = Tree::new("cli-refused");
    t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
    let o = bin(&["dump", "--sysroot", t.root().to_str().unwrap()], &[]);
    let v = json::parse(&stdout(&o)).unwrap();
    let texts: Vec<&str> = v
        .get("restore_refused")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect();
    let root = v.get("privileged") == Some(&Value::Bool(true));
    assert_eq!(
        texts.iter().any(|x| x.starts_with("not running as root")),
        !root,
        "{texts:?}"
    );
}

#[test]
fn sysroot_dump_is_json() {
    let t = Tree::new("cli-sysroot");
    t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
    let root = t.root().to_str().unwrap();
    let o = bin(
        &["dump", "--sysroot", root],
        &[("SOURCE_DATE_EPOCH", "1793828645")],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let text = stdout(&o);
    assert!(text.starts_with("{\n  \"format\": \"bko-holt\",\n  \"schema\": 1,\n"));
    let v = json::parse(&text).unwrap();
    assert_eq!(
        v.get("generated").and_then(Value::as_str),
        Some("2026-11-04T21:44:05Z")
    );
    assert_eq!(
        v.at(&["tool", "name"]).and_then(Value::as_str),
        Some("bko-holt")
    );
    assert_eq!(
        v.at(&["storage", "disks", "0", "name"])
            .and_then(Value::as_str),
        Some("vda")
    );
    let c = bin(
        &["dump", "--compact", "--sysroot", root],
        &[("SOURCE_DATE_EPOCH", "1793828645")],
    );
    let ct = stdout(&c);
    assert_eq!(ct.lines().count(), 1);
    assert_eq!(json::parse(&ct).unwrap().compact(), v.compact());
    // The same input gives the same output.
    let again = bin(
        &["dump", "--sysroot", root],
        &[("SOURCE_DATE_EPOCH", "1793828645")],
    );
    assert_eq!(stdout(&again), text);
}

/// The keyboard and time sections (RT10l) in a --sysroot dump, and
/// --keyboard-desktop: the users' layouts only with it, no user named.
#[test]
fn sysroot_dump_keyboard_and_time() {
    let t = Tree::new("cli-keyboard");
    t.debian13()
        .disk("vda", "254:0", &vec![0u8; 1 << 20], 512)
        .file(
            "/etc/default/keyboard",
            "XKBMODEL=pc105\nXKBLAYOUT=de,us\nXKBVARIANT=nodeadkeys,\n",
        )
        .file("/etc/timezone", "Europe/Berlin\n")
        .file("/etc/passwd", "ada:x:1000:1000::/home/ada:/bin/bash\n")
        .file(
            "/home/ada/.config/kxkbrc",
            "[Layout]\nLayoutList=fr\nUse=true\n",
        );
    let root = t.root().to_str().unwrap();
    let env = [("SOURCE_DATE_EPOCH", "1793828645")];
    let v = json::parse(&stdout(&bin(&["dump", "--sysroot", root], &env))).unwrap();
    let s = |p: &[&str]| v.at(p).and_then(Value::as_str).map(str::to_string);
    assert_eq!(s(&["keyboard", "canonical", "layout"]).as_deref(), Some("de"));
    assert_eq!(
        s(&["keyboard", "canonical", "variant"]).as_deref(),
        Some("nodeadkeys")
    );
    assert_eq!(s(&["keyboard", "boot_prompt", "where"]).as_deref(), Some("none"));
    assert!(v.at(&["keyboard", "desktop"]).is_some_and(Value::is_null));
    assert!(v.at(&["keyboard", "at_setup"]).is_some_and(Value::is_null));
    assert_eq!(s(&["time", "zone"]).as_deref(), Some("Europe/Berlin"));
    assert_eq!(s(&["time", "zone_from"]).as_deref(), Some("hint-file"));
    assert_eq!(
        s(&["time", "measured_at"]).as_deref(),
        Some("2026-11-04T21:44:05Z")
    );
    let o = bin(&["dump", "--keyboard-desktop", "--sysroot", root], &env);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let text = stdout(&o);
    let d = json::parse(&text).unwrap();
    assert_eq!(
        d.at(&["keyboard", "desktop", "0", "source"])
            .and_then(Value::as_str),
        Some("kxkbrc")
    );
    assert_eq!(
        d.at(&["keyboard", "desktop", "0", "layouts", "0", "layout"])
            .and_then(Value::as_str),
        Some("fr")
    );
    assert!(
        !text.contains("/home/ada") && !text.contains("\"ada\""),
        "a user's name or home in the dump"
    );
    // --disk's systems get no keyboard section: the flag is refused there
    // (review of RT10l).
    let o = bin(&["dump", "--keyboard-desktop", "--disk", "/dev/null"], &env);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(stderr(&o).contains("--keyboard-desktop doesn't go with --disk"));
}

/// A dump whose zfs tools failed is one load refuses: dump says so on
/// standard error, once, marks it in the layout (`restore_refused`, which a
/// stick's backup reads), and still writes it and ends with 0 (review of
/// 7b5648fc3, Z1).  (Under --sysroot no command is run, so a mounted ZFS
/// without a zpool that answers.)  Without ZFS neither says a word of it.
#[test]
fn dump_says_when_zfs_failed() {
    for (name, fstype, fails) in [("cli-zfs-lost", "zfs", true), ("cli-no-zfs", "ext4", false)] {
        let t = Tree::new(name);
        t.debian13()
            .disk("vda", "254:0", &vec![0u8; 1 << 20], 512)
            .file("/proc/self/mountinfo", format!("22 1 0:20 / / rw,relatime shared:1 - {fstype} rpool/ROOT/debian rw\n"));
        let o = bin(&["dump", "--sysroot", t.root().to_str().unwrap()], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        let v = json::parse(&stdout(&o)).unwrap();
        let e = v.str_at(&["storage", "zfs", "tools", "error"]);
        assert_eq!(e.is_some(), fails, "{e:?}");
        // (Not the line a user who isn't root gets, which names ZFS labels.)
        let zfs = |l: &&str| l.contains("ZFS") && !l.contains("not running as root");
        let said: Vec<String> = stderr(&o).lines().filter(zfs).map(str::to_string).collect();
        let want: Vec<String> = e.iter().map(|e| format!("bko-holt dump: warning: {e}")).collect();
        assert_eq!(said, want);
        assert!(!fails || want[0].contains("bko-holt load refuses this dump"), "{want:?}");
        let marks: Vec<&str> =
            v.arr_at(&["restore_refused"]).iter().filter_map(|m| m.get_str("text")).filter(zfs).collect();
        assert_eq!(marks, e.into_iter().collect::<Vec<_>>());
    }
}

/// Dumps the machine the tests run on (a Debian 13 host or guest) and checks
/// it against lsblk.  As root this compares our own superblock reading with
/// udev/blkid's; as another user, the udev fallback.
///
/// The dump and lsblk are two reads of a tree that changes under them on a
/// busy test host (loop, nbd and zvol devices, RAM disks and filesystems on
/// them come and go), so a disagreement is read again, both sides, up to
/// three times: a device made or formatted between the reads agrees the
/// next time, a real disagreement every time.  A dump that fails fails at
/// once.
#[test]
#[cfg(target_os = "linux")]
fn live_host_matches_lsblk() {
    let mut errors = Vec::new();
    for attempt in 1..=3 {
        if attempt > 1 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let o = bin(&["dump"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        let v = json::parse(&stdout(&o)).unwrap();
        assert_eq!(v.at(&["os", "id"]).and_then(Value::as_str), Some("debian"));
        let ls = Command::new("lsblk")
            .args([
                "--json",
                "-b",
                "-o",
                "NAME,KNAME,SIZE,FSTYPE,UUID,LABEL,PTTYPE,PTUUID,TYPE,PARTUUID",
            ])
            .output()
            .unwrap();
        assert!(ls.status.success());
        let ls = json::parse(&String::from_utf8(ls.stdout).unwrap()).unwrap();
        let privileged = v.get("privileged") == Some(&Value::Bool(true));
        match compare_with_lsblk(&v, &ls, privileged) {
            Ok(checked) => {
                assert!(checked > 0, "lsblk listed nothing to check");
                eprintln!(
                    "checked {checked} devices against lsblk (privileged: {privileged}, attempt {attempt})"
                );
                return;
            }
            Err(e) => {
                eprintln!("attempt {attempt}: {e}");
                errors.push(e);
            }
        }
    }
    panic!(
        "the dump disagreed with lsblk three times:\n{}",
        errors.join("\n")
    );
}

/// The devices of lsblk's tree LS checked against the dump V: the number
/// checked, or the first disagreement.
#[cfg(target_os = "linux")]
fn compare_with_lsblk(v: &Value, ls: &Value, privileged: bool) -> Result<usize, String> {
    macro_rules! check_eq {
        ($a:expr, $b:expr, $($m:tt)+) => {{
            let (a, b) = (&$a, &$b);
            if a != b {
                return Err(format!("{}: dump {:?}, lsblk {:?}", format!($($m)+), a, b));
            }
        }};
    }
    // Flatten lsblk's tree.
    fn walk(v: &Value, out: &mut Vec<Value>) {
        for d in v.as_array().into_iter().flatten() {
            out.push(d.clone());
            if let Some(c) = d.get("children") {
                walk(c, out);
            }
        }
    }
    let mut lsblk = Vec::new();
    walk(ls.get("blockdevices").unwrap(), &mut lsblk);
    // Ours, flattened too.
    let mut ours: Vec<Value> = Vec::new();
    for sec in [
        "disks",
        "md_arrays",
        "dm_devices",
        "loop_devices",
        "other_devices",
    ] {
        for d in v
            .at(&["storage", sec])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            ours.push(d.clone());
            for p in d
                .get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                ours.push(p.clone());
            }
        }
    }
    let mut checked = 0;
    for l in &lsblk {
        let kname = l.get("kname").and_then(Value::as_str).unwrap();
        let size = l.get("size").and_then(Value::as_u64).unwrap_or(0);
        if size == 0 || l.get("type").and_then(Value::as_str) == Some("rom") {
            continue;
        }
        let d = ours
            .iter()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(kname))
            .ok_or_else(|| format!("{kname} missing from the dump"))?;
        check_eq!(
            d.get("size_bytes").and_then(Value::as_u64),
            Some(size),
            "size of {kname}"
        );
        let fstype = l.get("fstype").and_then(Value::as_str);
        let our_type = d.at(&["content", "type"]).and_then(Value::as_str);
        // blkid's known false positive: a partitioned disk whose last
        // partition is a ZFS vdev has that vdev's end labels at its own
        // end, and blkid calls the whole disk a zfs_member.  We don't.
        let blkid_zfs_quirk = privileged
            && fstype == Some("zfs_member")
            && l.get("pttype").is_some_and(|p| !p.is_null())
            && l.get("type").and_then(Value::as_str) == Some("disk");
        if blkid_zfs_quirk {
            check_eq!(our_type, None::<&str>, "{kname}: whole disk with a table");
        } else if fstype.is_some() {
            check_eq!(
                our_type,
                fstype,
                "content type of {kname} (privileged: {privileged})"
            );
            let uuid = l.get("uuid").and_then(Value::as_str);
            let our_uuid = d.at(&["content", "uuid"]).and_then(Value::as_str);
            check_eq!(
                our_uuid.map(str::to_lowercase),
                uuid.map(str::to_lowercase),
                "uuid of {kname}"
            );
            check_eq!(
                d.at(&["content", "label"]).and_then(Value::as_str),
                l.get("label").and_then(Value::as_str),
                "label of {kname}"
            );
        }
        if let Some(pt) = l.get("pttype").and_then(Value::as_str) {
            if l.get("type").and_then(Value::as_str) != Some("part") {
                check_eq!(
                    d.at(&["partition_table", "type"]).and_then(Value::as_str),
                    Some(pt),
                    "table of {kname}"
                );
            }
        }
        if let (Some(pu), Some("part")) = (
            l.get("partuuid").and_then(Value::as_str),
            l.get("type").and_then(Value::as_str),
        ) {
            check_eq!(
                d.get("uuid").and_then(Value::as_str).map(str::to_lowercase),
                Some(pu.to_lowercase()),
                "partuuid of {kname}"
            );
        }
        checked += 1;
    }
    Ok(checked)
}

/// `ovl-origin` (load's step on `SteamOS`) on a var with no /etc upper: with
/// --upper-absent (the dump saw none: a slot that never booted) nothing to
/// do, no warning; without it, or with the dump's pairs, that the upper is
/// missing.  Never advice to remove an xattr.
#[test]
#[cfg(target_os = "linux")]
fn ovl_origin_without_an_upper() {
    let t = Tree::new("ovl-no-upper");
    t.file("root/etc/hostname", "x\n");
    let origin =
        "00fb29004d651004c475094853b71ccacc991d8c8d0701000000000000050000000000000009000000";
    t.file(
        "pairs",
        format!(r#"[{{"path":"ssh/x","lower":"ssh/x","origin":"{origin}"}}]"#),
    );
    t.file("none", "[]");
    let p = |x: &str| t.p(x).to_string_lossy().into_owned();
    let (upper, lower) = (p("var/lib/overlays/etc/upper"), p("root/etc"));
    let (none, pairs) = (p("none"), p("pairs"));
    let source = ["ovl-origin", "--source", "77:0701", "--what", "slot B"];
    let run = |extra: &[&str]| {
        let o = bin(&[&source[..], extra, &[&upper, &lower]].concat(), &[]);
        assert_eq!(o.status.code(), Some(0), "{extra:?}");
        (stdout(&o), stderr(&o))
    };
    for extra in [
        &["--upper-absent"][..],
        &["--upper-absent", "--entries", none.as_str()][..],
    ] {
        let (o, e) = run(extra);
        assert_eq!(e, "");
        assert!(o.contains("nothing to do"), "{o}");
    }
    let unsaid = "the dump doesn't say that there was none";
    let paired = "the dump paired 1 copied-up entries in it (first: ssh/x)";
    for (extra, want) in [
        (&[][..], unsaid),
        (&["--entries", none.as_str()][..], unsaid),
        (&["--entries", pairs.as_str()][..], paired),
        (&["--upper-absent", "--entries", pairs.as_str()][..], paired),
    ] {
        let (o, e) = run(extra);
        assert_eq!(o, "", "{extra:?}");
        assert!(
            e.contains("warning: slot B")
                && e.contains(want)
                && e.contains("the upper was lost, or its var isn't mounted there"),
            "{extra:?}: {e}"
        );
        assert!(!e.contains("setfattr") && !e.contains("ESTALE"), "{e}");
    }
}
