//! `bko-holt load` as a program: arguments, exit codes, and a plan and a
//! status on a fake rescue system (--sysroot), which runs no commands.

use bko_holt::testutil::Tree;
use std::process::{Command, Output};

fn bin(args: &[&str]) -> Output {
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    // The archiver thread cap (load/archcap.rs) a shell may export changes
    // the plans.
    Command::new(exe)
        .arg("load")
        .args(args)
        .env_remove("BKO_ARCHIVER_THREADS")
        .output()
        .unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A Debian 13 dump with one BIOS + MBR disk holding a single ext4.
const LAYOUT: &str = r#"{
  "format": "bko-holt", "schema": 1, "privileged": true,
  "host": {"hostname": "t"}, "os": {"id": "debian", "version_id": "13"},
  "storage": {
    "disks": [{"name": "vda", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512,
      "partition_table": {"type": "dos", "disk_signature": "0x00c0ffee"},
      "partitions": [{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 2095104, "type": "0x83", "bootable": true,
        "content": {"type": "ext4", "uuid": "11111111-2222-4333-8444-555555555555", "features": ["has_journal", "extent"]}}],
      "content": null, "boot_code": {"kind": "grub2"}}],
    "fstab": [{"spec": "UUID=11111111-2222-4333-8444-555555555555", "file": "/", "type": "ext4", "options": "errors=remount-ro", "resolves_to": "vda1"}]
  },
  "boot": {"loader": {"name": "grub", "firmware": "bios"}}
}"#;

fn setup() -> (Tree, String) {
    let t = Tree::new("load-cli");
    t.file("/layout.json", LAYOUT);
    // A rescue system with a blank 1 GiB vdb.
    t.disk("vdb", "253:16", &[], 512)
        .file("/sys/block/vdb/size", "2097152\n");
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let layout = t.p("/layout.json").to_string_lossy().into_owned();
    (t, layout)
}

#[test]
fn arguments() {
    let o = bin(&[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("which layout?"));
    let o = bin(&["/nonexistent/layout.json"]);
    assert_eq!(o.status.code(), Some(2));
    let o = bin(&["x.json", "--through", "boot"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("restore needs --repo"));
}

#[test]
fn not_a_layout_exits_3() {
    let (t, layout) = setup();
    std::fs::write(&layout, "{\"format\": \"something-else\"}").unwrap();
    let o = bin(&[&layout, "--sysroot", t.root().to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(3));
    assert!(err(&o).contains("not a bko-holt dump"));
}

#[test]
fn plan_and_status() {
    let (t, layout) = setup();
    let root = t.root().to_str().unwrap();
    // Unprivileged (euid isn't 0 in most test runs) or not, a plan with no
    // tools installed in the fake tree has problems: exit 4.
    let o = bin(&[&layout, "--sysroot", root, "--map", "vda=vdb"]);
    assert_eq!(o.status.code(), Some(4), "{}{}", out(&o), err(&o));
    assert!(
        out(&o).contains("#   vda (1 GiB) -> /dev/vdb"),
        "{}",
        out(&o)
    );
    assert!(out(&o).contains("isn't installed here"));
    assert!(out(&o).contains("# ---- partition ----"));
    let o = bin(&[
        &layout,
        "--sysroot",
        root,
        "--map",
        "vda=vdb",
        "--only",
        "status",
    ]);
    assert_eq!(o.status.code(), Some(0), "{}{}", out(&o), err(&o));
    assert!(out(&o).contains("next: partition"), "{}", out(&o));
}

/// The text of a run that writes no disk is its result: cut short, it isn't
/// 0 (bko-stick-restore erases the disks after a plan's 0).
#[test]
fn text_that_was_cut_short_doesnt_end_with_0() {
    let (t, layout) = setup();
    let root = t.root().to_str().unwrap();
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    // Links resolved, as the plan's own commands name it.
    let exe = std::fs::canonicalize(exe).unwrap();
    let exe = exe.to_str().unwrap();
    let check_as = |su: &[&str], stage: &str, exit: i32, json: &[&str]| {
        let run = |sink: std::process::Stdio| {
            let argv = [su, &[exe, "load", &layout, "--sysroot", root, "--map", "vda=vdb", "--only", stage], json].concat();
            Command::new(argv[0])
                .args(&argv[1..])
                .env_remove("BKO_ARCHIVER_THREADS")
                .stdout(sink)
                .output()
                .unwrap()
        };
        let o = run(std::process::Stdio::piped());
        assert_eq!(o.status.code(), Some(exit), "{stage}: {}{}", out(&o), err(&o));
        let cut = Some(if exit == 0 { 1 } else { exit });
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(theirs);
        let o = run(std::os::fd::OwnedFd::from(ours).into());
        assert_eq!(o.status.code(), cut, "{stage}: {}", err(&o));
        assert!(err(&o).contains("bko-holt: standard output: Broken pipe"), "{}", err(&o));
        if cfg!(target_os = "linux") {
            let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
            let o = run(full.into());
            assert_eq!(o.status.code(), cut, "{stage}: {}", err(&o));
            assert_eq!(err(&o).matches("bko-holt: standard output: No space left on device").count(), 1, "{}", err(&o));
        }
    };
    // As text, and as the --json document.
    let check = |su: &[&str], stage: &str, exit: i32| {
        check_as(su, stage, exit, &[]);
        check_as(su, stage, exit, &["--json"]);
    };
    check(&[], "status", 0);
    // No tools here yet: problems, root or not.
    check(&[], "plan", 4);
    // A plan without problems: with its tools, as root in a user namespace,
    // which some systems have off.
    for tool in ["wipefs", "dd", "sh", "udevadm", "sfdisk", "mke2fs", "mkdir", "mount", "bash", "chroot", "umount",
        // What only its scripts run (load/shtools.rs).
        "awk", "blockdev", "cat", "cmp", "comm", "cp", "find", "grep", "gzip", "ls", "mktemp", "mv", "readlink", "rm", "rmdir", "sort", "stat", "touch"] {
        t.file(&format!("/usr/bin/{tool}"), "");
    }
    t.file(exe, "");
    let su = ["unshare", "-U", "-r"];
    let able = Command::new(su[0])
        .args(&su[1..])
        .arg("true")
        .stderr(std::process::Stdio::null())
        .status();
    if !able.is_ok_and(|s| s.success()) {
        eprintln!("no user namespaces here: no plan without problems tried");
        return;
    }
    check(&su, "plan", 0);
    check(&su, "partition", 0);
}

#[test]
fn writing_stages_check_first() {
    // With plan's problems (no tools in the fake tree), nothing runs.
    let (t, layout) = setup();
    let o = bin(&[
        &layout,
        "--sysroot",
        t.root().to_str().unwrap(),
        "--map",
        "vda=vdb",
        "--through",
        "mount",
        "--commit",
    ]);
    assert_eq!(o.status.code(), Some(4));
    assert!(err(&o).contains("nothing was written"), "{}", err(&o));
}
