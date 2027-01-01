//! `bko-mondo layout` makes layouts out of Mondo Rescue backups; `load` has
//! to be able to use them.  The three golden ones, of real backups
//! (mondo/tests/fixtures/layout/NAME.json), are in the accepted form, the only
//! one that `load` takes, and are planned here as
//! `golden_plans.rs` plans a dump, held to the same invariants, and their
//! commands compared with NAME.plan beside them.
//! docs/design/mondo-layout.md, "Tests".
//!
//! A NAME.plan holds what could go wrong with the layout and nothing else:
//! the plan's problems and notes, the commands that make and mount the file
//! systems, and those that make the initramfs and install the loader.  The
//! archiver isn't in it, since Mondo's files don't come from one.
//! `BKO_HOLT_MONDO_PLANS=bless` writes them anew.
//!
//! Some more layouts, made from records written by hand, have no NAME.plan: of
//! those only what they mount is checked.
//!
//! Where there is no mondo/ beside holt/, each test says that it checked
//! nothing (common/skip.rs): gate:holt puts it there, and fails without.

mod common;
#[path = "common/skip.rs"]
mod skip;

use bko_holt::json;
use bko_holt::testutil::Tree;
use common::invariants::{Sections, invariants, prog, words};
use common::{BIGGER, Planned};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const NAMES: [&str; 3] = ["deb", "ubuefi", "rlvm"];
/// Compared whole.
const STAGES: [&str; 4] = ["partition", "assemble", "format", "mount"];
/// The boot stage's commands that the layout decides about.
const BOOT: [&str; 6] = [
    "update-initramfs",
    "grub-install",
    "grub2-install",
    "update-grub",
    "grub2-mkconfig",
    "efibootmgr",
];

fn layouts() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mondo/tests/fixtures/layout");
    if !dir.is_dir() {
        skip::skip(&format!("{} isn't there", dir.display()));
        return None;
    }
    Some(dir)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// What a NAME.plan holds of P.
fn kept(p: &Planned) -> String {
    let sec = Sections::of(&p.out);
    let mut s = String::new();
    for title in ["# Problems", "# Notes"] {
        let _ = writeln!(s, "{title}");
        for l in sec.list(title) {
            let _ = writeln!(s, "  - {l}");
        }
    }
    for stage in STAGES {
        let _ = writeln!(s, "# {stage}");
        for step in sec.steps(stage) {
            let _ = writeln!(s, "{}", step.text());
        }
    }
    let _ = writeln!(s, "# boot");
    for step in sec.steps("boot") {
        let named = |w: &String| BOOT.contains(&prog(w));
        if words(&step.cmd).iter().any(named) {
            let _ = writeln!(s, "{}", step.text());
        } else if step.cmd.starts_with("chroot ") && step.cmd.contains("dracut") {
            // How is the boot stage's own business.
            let _ = writeln!(s, "(a script with dracut)");
        }
    }
    s
}

fn sound(name: &str, text: &str, p: &Planned) {
    assert_eq!((p.code, &p.err[..]), (0, ""), "{name}");
    let c = invariants(&json::parse(text).unwrap(), p);
    assert_eq!(c.violations, [""; 0], "{name}");
    let problems = Sections::of(&p.out).list("# Problems");
    assert_eq!(problems, [""; 0], "{name}");
}

#[test]
fn mondo_layouts_are_planned_as_kept() {
    let Some(dir) = layouts() else { return };
    let bless = std::env::var("BKO_HOLT_MONDO_PLANS").is_ok_and(|v| v == "bless");
    for name in NAMES {
        let text = read(&dir.join(format!("{name}.json")));
        let p = common::plan(&text, 0).unwrap();
        sound(name, &text, &p);
        let (now, path) = (kept(&p), dir.join(format!("{name}.plan")));
        if bless {
            common::write_atomic(&path, now.as_bytes()).unwrap();
            continue;
        }
        let was = read(&path);
        for (a, b) in was.lines().zip(now.lines()).filter(|(a, b)| a != b) {
            println!("{name}\n  kept {a}\n  now  {b}");
        }
        assert!(was == now, "{name}: the plan isn't the one kept");
    }
}

/// fstab has a place, which wasn't mounted, and its btrfs subvolume, or one in it, was
/// mounted by hand.  `unpack` looks for both mounts once the disks are made anew, so `load`
/// has to make both, also where one is below the other.
#[test]
fn a_mondo_layout_with_a_line_that_was_not_mounted_has_it_mounted() {
    let Some(dir) = layouts() else { return };
    for (name, listed, by_hand) in [
        ("not-mounted", "/data", "/mnt/x"),
        ("in-one-not-mounted", "/data", "/mnt/y"),
        ("below-one-not-mounted", "/mnt", "/mnt/x"),
    ] {
        let text = read(&dir.join(format!("{name}.json")));
        let p = common::plan(&text, 0).unwrap();
        sound(name, &text, &p);
        let steps = Sections::of(&p.out).steps("mount");
        for at in [listed, by_hand] {
            let end = format!(" /mnt/bko-target{at}");
            let is_it = |cmd: &str| cmd.starts_with("mount ") && cmd.ends_with(&end);
            assert!(
                steps.iter().any(|s| is_it(&s.cmd)),
                "{name}: {at} isn't mounted"
            );
        }
    }
}

/// A target of another size is the usual one: the backup's disk is broken.
#[test]
fn mondo_layouts_fit_disks_of_another_size() {
    let Some(dir) = layouts() else { return };
    for name in NAMES {
        let text = read(&dir.join(format!("{name}.json")));
        let same = kept(&common::plan(&text, 0).unwrap());
        let fit: &[&[&str]] = &[&["--fit", "vda=10"], &["--fit-largest", "10"]];
        for args in fit {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            let smaller = common::plan_onto(&text, &|_, size| size - BIGGER, &args).unwrap();
            sound(name, &text, &smaller);
            assert_ne!(kept(&smaller), same, "{name}: nothing was made smaller");
        }
        let fill = ["--fit".to_string(), "vda=fill".to_string()];
        let bigger = common::plan_onto(&text, &|_, size| size + BIGGER, &fill).unwrap();
        sound(name, &text, &bigger);
        assert_ne!(kept(&bigger), same, "{name}: nothing was made bigger");
    }
}

/// What `layout` writes before the user has accepted its guesses: `load`
/// doesn't know the format, so it stops before it looks at a disk.
#[test]
fn a_draft_is_refused_and_the_disk_stays_as_it_was() {
    let Some(dir) = layouts() else { return };
    for name in NAMES {
        let accepted = read(&dir.join(format!("{name}.json")));
        let format = "\"format\": \"bko-holt\"";
        assert!(accepted.starts_with(&format!("{{\n  {format}")), "{name}");
        let draft = accepted.replacen(format, "\"format\": \"bko-mondo-draft\"", 1);

        let t = Tree::new("mondo-draft");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n")
            .file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file("/layout.json", &draft);
        let disk = t.p("/dev/vdb");
        std::fs::create_dir_all(disk.parent().unwrap()).unwrap();
        let old: Vec<u8> = (0..1_u32 << 18).flat_map(u32::to_le_bytes).collect();
        std::fs::write(&disk, &old).unwrap();
        let load = |more: &[&str]| {
            let exe = std::env::var("BKO_HOLT_BIN")
                .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
            let out = Command::new(exe)
                .arg("load")
                .arg(t.p("/layout.json"))
                .arg("--sysroot")
                .arg(t.root())
                .args(["--map", "vda=vdb"])
                .args(more)
                .env_remove("BKO_ARCHIVER_THREADS")
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr).into_owned();
            (out.status.code(), err)
        };
        for more in [&[][..], &["--through", "mount", "--commit"]] {
            let (code, err) = load(more);
            assert_eq!(code, Some(3), "{name}: {err}");
            let want = "(format \"bko-mondo-draft\", want \"bko-holt\")";
            assert!(err.contains(want), "{name}: {err}");
            assert!(std::fs::read(&disk).unwrap() == old, "{name}");
        }
        // The format alone is why: accepted, it gets as far as a plan.
        t.file("/layout.json", &accepted);
        let (code, err) = load(&[]);
        assert_ne!(code, Some(3), "{name}: {err}");
        assert!(!err.contains("not a bko-holt dump"), "{name}: {err}");
    }
}

/// mondo/ compiles some of holt's files as its own, and holt's tests don't
/// build it: what such a file takes from `crate::`, mondo has to have.
#[test]
fn files_shared_with_mondo_use_only_its_modules() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mondo/src");
    if !src.is_dir() {
        skip::skip(&format!("{} isn't there", src.display()));
        return;
    }
    let lib = read(&src.join("lib.rs"));
    let mut shared = 0;
    let mut paths = vec![src];
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(path.read_dir().unwrap().map(|e| e.unwrap().path()));
        }
        if path.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        for l in read(&path).lines().filter(|l| l.starts_with("#[path")) {
            let Some((_, name)) = l.split_once("/holt/src/") else {
                continue;
            };
            let name = name.trim_end_matches("\"]");
            shared += 1;
            let text = read(&Path::new("src").join(name));
            for l in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for used in l.split("crate::").skip(1) {
                    let m = used.split([':', ';']).next().unwrap();
                    let has = lib.contains(&format!("\npub mod {m};"));
                    assert!(has, "mondo/ has no {m}, used in {name}: {l}");
                }
            }
        }
    }
    assert!(shared > 0, "mondo/ has no file of holt's: stale test?");
}
