//! When assemble may clear a container whose LUKS2 header the backup kept
//! (`Builder::kept_wipe`).  That header brings the source's volume key back,
//! so a container closed after a restore still opens to what was restored:
//! a second assemble over it would lose that data, where elsewhere it only
//! makes the container anew with a new volume key.
//!
//! So assemble may clear one only where this session's partition stage has
//! just emptied the disk.  `emptied_marker` says so: written at that stage's
//! end beside its records, and gone from the moment anything could be put
//! into the new file systems (`ends`).  An assemble that failed is run again
//! as ever.  Everything else is refused before the run writes anything
//! (`problems`, part of every plan and writing run), and `guard` looks at
//! the disks themselves once more when assemble runs.
//!
//! Nothing here does anything for a layout with no kept header.

use super::codes::{Problem, ProblemCode};
use super::commands::{Built, Cmd};
use super::layout::Layout;
use super::plan::WouldRun;
use super::status::restore_mark_text;
use super::target::{self, Mapping, System};
use super::{Options, RUN_DIR, Stage, shell_quote};
use crate::sys::Sys;

/// A container assemble clears before it writes its kept header back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptWipe {
    /// The source's name for what holds it.
    pub under: String,
    /// The node of that here.
    pub dev: String,
    /// The source disks it sits on (`Builder::disks_under`).
    pub disks: Vec<String>,
}

/// The file that says nothing has been restored since the targets were
/// emptied.  It holds `restore_mark_text`, and is there from the end of a
/// partition stage until the mount stage (`ends`).  In `RUN_DIR`, so a
/// reboot forgets it, as it does the partition records.
pub fn emptied_marker() -> String {
    format!("{RUN_DIR}/emptied")
}

/// Whether reaching stage S (run, or skipped as done already) ends what
/// `emptied_marker` says.  MOUNTED: something is mounted under the target.
pub(crate) fn ends(s: Stage, mounted: bool) -> bool {
    // autorewritten
    match s {
        // From mount on, the administrator too may put files into the tree
        // (a restore without --repo).
        Stage::Mount | Stage::Restore | Stage::Boot => true,
        // With nothing mounted, it only lets go of what a failed assemble
        // left open.
        Stage::Close => mounted,
        _ => false,
    }
}

/// Assemble's first step where it clears any of KEPT: all of them are
/// looked at before the first is touched.  One that is open (a holder in
/// SYSFS, /sys but in tests) stops the stage, and so does one that has a
/// LUKS header, unless MARK (`emptied_marker`) is there.
///
/// It relies on the partition stage zeroing each partition's first 4 MiB:
/// after it there's no header until assemble writes one, and only an
/// assemble that failed leaves one beside MARK.
pub(crate) fn guard(kept: &[KeptWipe], sysfs: &str, mark: &str) -> Cmd {
    // autorewritten
    let devs: Vec<String> = kept.iter().map(|k| shell_quote(&k.dev)).collect();
    let mark = shell_quote(mark);
    let script = format!(
        concat!(
            "for d in {devs}; do ",
            // What isn't there yet (on an md array or an LV this stage makes)
            // is passed over.
            r#"[ -e "$d" ] || continue; "#,
            // The holders are under the kernel's name: dm-N for a
            // /dev/mapper link.  (With none, the glob names no file.)
            r#"b=$(basename "$(readlink -f "$d")"); "#,
            r#"for h in {sysfs}/class/block/"$b"/holders/*; do "#,
            r#"[ ! -e "$h" ] || {{ echo "$d is open (${{h##*/}}): no container was cleared" >&2; exit 1; }}; "#,
            "done; ",
            r#"[ -e {mark} ] || [ "$(dd if="$d" bs=4 count=1 2>/dev/null | tr -d '\0')" != LUKS ] || "#,
            r#"{{ echo "$d has a LUKS header, and {mark_name} isn't there to say that nothing was restored into it: no container was cleared" >&2; exit 1; }}; "#,
            "done",
        ),
        devs = devs.join(" "),
        sysfs = shell_quote(sysfs),
        mark = mark,
        // (It stands in double quotes there.)
        mark_name = mark.replace('\'', ""),
    );
    Cmd::new(&["sh", "-c", &script]).why("the containers whose header is kept: all of them closed, and emptied by the partition stage, before any is cleared")
}

/// Why a run that would run WOULD may not run assemble over the containers
/// it clears (`Built::kept`): a problem per target disk that this session's
/// partition stage didn't just empty, or that has one of them still open.
/// None for a blank disk, nor for one named with --erase that this run's own
/// partition stage wipes.  LAYOUT is the one the stages build from.
pub(crate) fn problems(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    built: &Built,
    would: &WouldRun,
) -> Vec<Problem> {
    // autorewritten
    // (Not root, the disks can't be read and the plan is refused for that.)
    if built.kept.is_empty() || !would.remaking.contains(&Stage::Assemble) || !sys.privileged {
        return Vec::new();
    }
    let marked = sys
        .read(&emptied_marker())
        .is_some_and(|text| text == restore_mark_text(layout, mapping));

    let refusal = |src: &String, tgt: &str| {
        let (d, t) = (layout.disk(src)?, system.disk(tgt)?);
        let kept: Vec<&KeptWipe> = (built.kept.iter())
            .filter(|k| k.disks.contains(src))
            .collect();
        if kept.is_empty() || t.blank() || (would.partition && target::is_erased(opts, t, sys)) {
            return None;
        }
        let recorded = target::load_wrote(layout, d, t, sys);
        if !recorded || !marked {
            return Some(maybe_restored(src, &t.path(), &kept, recorded));
        }
        // Just emptied.  An assemble that failed part way may have left one
        // open; that is refused here only where no partition stage comes
        // first.
        if would.partition {
            return None;
        }
        let open: Vec<&KeptWipe> = kept.into_iter().filter(|k| is_open(k, system)).collect();
        (!open.is_empty()).then(|| left_open(src, &t.path(), &open))
    };
    (mapping.pairs.iter())
        .filter_map(|(src, tgt)| {
            let problem = Problem::new(ProblemCode::RemakeAfterRestore, refusal(src, tgt)?)
                .with("disk", src)
                .with("target", tgt)
                .with("stage", Stage::Assemble.name());
            Some(problem)
        })
        .collect()
}

/// Whether something holds K's node here, which `KeptWipe::dev` gives by its
/// kernel name or as /dev/mapper/NAME.
fn is_open(k: &KeptWipe, system: &System) -> bool {
    let node = k.dev.trim_start_matches("/dev/");
    let dm_name = node.strip_prefix("mapper/");
    system.devs.iter().any(|b| {
        let is_it = b.name == node || (dm_name.is_some() && b.dm_name.as_deref() == dm_name);
        is_it && !b.holders.is_empty()
    })
}

// The refusals' words.  testvm/test2/tests/test_restore_retry.py reads them
// here, so each stays one literal, `format!(` and "to start again" on a line.

/// PATH (SRC's target) may hold a finished restore; RECORDED: this session's
/// partition stage did wipe it once.
fn maybe_restored(src: &str, path: &str, kept: &[&KeptWipe], recorded: bool) -> String {
    // autorewritten
    let why = if recorded {
        "this session has gone on to mount or restore there since it wiped the disk"
    } else {
        "this session has no record that it wiped the disk (a reboot forgets it)"
    };
    let start_again = start_again(path);
    format!(
        "{src} -> {path}: assemble would clear the LUKS containers whose headers the backup kept, {}, and {why}; to open what was restored there, run --only open, then the stages after it, without --erase; {start_again}",
        names(kept)
    )
}

/// A failed assemble left the containers OPEN on PATH, SRC's target.
fn left_open(src: &str, path: &str, open: &[&KeptWipe]) -> String {
    let start_again = start_again(path);
    format!(
        "{src} -> {path}: assemble would clear the LUKS containers whose headers the backup kept, and {} is open, from an assemble that didn't finish; close it (cryptsetup close) and run this again, or {start_again}",
        names(open)
    )
}

fn start_again(path: &str) -> String {
    format!("to start again, run --only partition with --erase {path}, which wipes it first")
}

fn names(kept: &[&KeptWipe]) -> String {
    let each: Vec<String> = (kept.iter())
        .map(|k| format!("{} ({})", k.under, k.dev))
        .collect();
    each.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::commands;
    use crate::load::exec::run_with;
    use crate::load::layout::sample;
    use crate::load::{EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, Parsed, parse_args};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// (the source's partition, its node here, opened as, its LUKS UUID)
    const BOXES: [(&str, &str, &str, &str); 2] = [
        (
            "vda2",
            "/dev/vdb2",
            "cryptswap",
            "a2a2a2a2-0000-4000-8000-000000000002",
        ),
        (
            "vda3",
            "/dev/vdb3",
            "cryptroot",
            "a3a3a3a3-0000-4000-8000-000000000003",
        ),
    ];
    const ROOT: &str = "b7b7b7b7-0000-4000-8000-000000000003";
    const SWAP: &str = "5e5e5e5e-0000-4000-8000-000000000002";
    const PARTS: [(u32, u32, u32); 3] = [
        (1, 2048, 1_953_792),
        (2, 1_955_840, 3_905_536),
        (3, 5_861_376, 27_693_056),
    ];

    fn with_uuid(mut img: Vec<u8>, at: usize, uuid: &str) -> Vec<u8> {
        let hex: String = uuid.chars().filter(|c| *c != '-').collect();
        for i in 0..16 {
            img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        img
    }

    /// A rescue system with the sample's disk as vdb, its swap and its root
    /// each in a LUKS2 container whose header the dump kept (KEPT: else
    /// neither is).  `go` runs load with a stand-in for the commands that
    /// keeps what each container holds.
    struct Rescue {
        t: Tree,
        s: Sys,
        lay: Layout,
        /// The opened containers' contents, by name.
        held: RefCell<BTreeMap<String, Vec<u8>>>,
        /// The command that fails, once: the first with this in it.
        fails: RefCell<Option<&'static str>>,
    }

    impl Rescue {
        fn new(name: &str, kept: bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let t = Tree::new(name);
            // The source's own table: its own disk as found.
            let mut table = vec![0u8; 512];
            table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
            for (n, start, len) in PARTS {
                crate::parttable::build::mbr_entry(&mut table, n as usize - 1, 0, 0x83, start, len);
            }
            t.disk("vdb", "253:16", &table, 512)
                .file("/sys/block/vdb/size", "33554432\n");
            for (n, start, len) in PARTS {
                t.partition(
                    "vdb",
                    &format!("vdb{n}"),
                    &format!("253:{}", 16 + n),
                    n,
                    start.into(),
                    len.into(),
                    &table,
                );
            }
            t.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            for p in [
                "wipefs",
                "dd",
                "sfdisk",
                "udevadm",
                "mke2fs",
                "tune2fs",
                "mkswap",
                "mkfs.btrfs",
                "btrfs",
                "mkdir",
                "mount",
                "umount",
                "chroot",
                "cp",
                "sh",
                "bash",
                "cryptsetup",
                "blockdev",
                "grub-install",
                "update-grub",
                "rustic-bko",
            ] {
                t.file(&format!("/usr/sbin/{p}"), "");
            }
            t.bko_holt();
            t.file("/k/pw", "pw");
            std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut l = sample::luks_keyfile()
                .replacen(r#""key_file": "/etc/keys/root.key""#, r#""key_file": null"#, 1)
                .replacen(
                    r#""label": null, "version": "2"}"#,
                    r#""label": null, "version": "2", "segments": [{"offset": "16777216", "size": "dynamic"}]}"#,
                    1,
                )
                .replacen(
                    &format!(r#""content": {{"type": "swap", "usage": "other", "uuid": "{SWAP}", "label": null, "page_size": 4096}}"#),
                    &format!(r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{}", "label": null, "version": "2", "segments": [{{"offset": "16777216", "size": "dynamic"}}]}}"#, BOXES[0].3),
                    1,
                )
                .replacen(
                    r#""dm_devices": ["#,
                    &format!(
                        r#""dm_devices": [{{"name": "dm-2", "kind": "dm", "size_bytes": 1982857216, "slaves": ["vda2"], "holders": [],
                          "content": {{"type": "swap", "usage": "other", "uuid": "{SWAP}", "label": null, "page_size": 4096}},
                          "dm": {{"dm_name": "cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS2"}}}},"#
                    ),
                    1,
                )
                .replacen(r#""resolves_to": "vda2""#, r#""resolves_to": "dm-2""#, 1);
            if kept {
                let mut hs = Vec::new();
                for (part, _, _, uuid) in BOXES {
                    let file = format!("/hdr/{part}.img");
                    t.file(&file, format!("{part}'s header"));
                    hs.push(format!(
                        r#"{{"device": "{part}", "luks_uuid": "{uuid}", "file": "{part}.img", "sha256": "{}"}}"#,
                        crate::bytes::sha256_file(&t.p(&file)).unwrap()
                    ));
                }
                l = l.replacen(
                    r#""md_arrays": []"#,
                    &format!(r#""luks_headers": [{}], "md_arrays": []"#, hs.join(", ")),
                    1,
                );
            }
            let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
            let s = Sys::new(
                t.root(),
                Box::new(FakeRunner::default().with(
                    "/usr/sbin/rustic-bko --version",
                    "rustic 0.12.0+backotter.4\n",
                )),
                true,
            );
            Self {
                t,
                s,
                lay,
                held: RefCell::default(),
                fails: RefCell::default(),
            }
        }

        fn opts(&self, a: &[&str]) -> Options {
            let dir = self.t.p("/hdr").to_string_lossy().into_owned();
            let mut v: Vec<String> = ["l.json", "--map", "vda=vdb", "--luks-header-dir", &dir]
                .map(str::to_string)
                .into();
            for (_, _, n, _) in BOXES {
                v.extend(["--key-file".to_string(), format!("{n}=/k/pw")]);
            }
            v.extend(a.iter().map(ToString::to_string));
            match parse_args(&v).unwrap() {
                Parsed::Run(o) => o,
                Parsed::Help => unreachable!(),
            }
        }

        fn rm(&self, p: &str) {
            let _ = std::fs::remove_file(self.t.p(p));
        }

        fn open(&self, i: usize) {
            let (_, dev, n, _) = BOXES[i];
            let held = self.held.borrow().get(n).cloned().unwrap_or_default();
            self.t.file(&format!("/dev/mapper/{n}"), held);
            let d = dev.trim_start_matches("/dev/");
            self.t
                .file(&format!("/sys/block/vdb/{d}/holders/dm-{i}"), "");
        }

        fn close(&self, i: usize) {
            let (_, dev, n, _) = BOXES[i];
            self.rm(&format!("/dev/mapper/{n}"));
            let d = dev.trim_start_matches("/dev/");
            self.rm(&format!("/sys/block/vdb/{d}/holders/dm-{i}"));
        }

        /// What the command C does here.
        fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
            let w = c.argv.join(" ");
            if self.fails.borrow().is_some_and(|f| w.contains(f)) {
                *self.fails.borrow_mut() = None;
                return Err("it failed".into());
            }
            // Close's, not boot's of what it bound into the tree: by
            // itself, or in close's `mountpoint -q` choice of it and
            // umount-tree (audit r2rerun-1).
            let unmount = w.contains("umount") && w.ends_with(" /mnt/bko-target")
                || w.contains("then umount --recursive /mnt/bko-target;");
            if w == "wipefs --all /dev/vdb" {
                for (n, _, _) in PARTS {
                    self.t.file(&format!("/dev/vdb{n}"), "");
                }
                self.held.borrow_mut().clear();
            }
            for (i, (_, dev, n, uuid)) in BOXES.into_iter().enumerate() {
                let node = format!("/dev/mapper/{n}");
                if w == format!("wipefs --all {dev}") {
                    assert!(!self.s.exists(&node), "{dev} is open: wipefs refuses it");
                    self.held.borrow_mut().remove(n);
                    self.t.file(dev, "");
                } else if w.contains("luksHeaderRestore") && w.contains(dev)
                    || w.contains("luksFormat") && w.contains(dev)
                {
                    // (A new volume key: what was under the old one is noise.)
                    if w.contains("luksFormat") {
                        self.held.borrow_mut().remove(n);
                    }
                    self.t
                        .file(dev, crate::probe::luks::sample::luks2(uuid, ""));
                } else if w.contains("cryptsetup open") && w.contains(dev) && !self.s.exists(&node)
                {
                    self.open(i);
                } else if w.contains(&format!("cryptsetup close {n}")) {
                    self.close(i);
                }
            }
            let fs = |n: &str, img: Vec<u8>| {
                self.t.file(&format!("/dev/mapper/{n}"), &img);
                self.held.borrow_mut().insert(n.to_string(), img);
            };
            match c.argv.first().map_or("", String::as_str) {
                "mkswap" => fs(
                    "cryptswap",
                    with_uuid(crate::probe::misc::sample::swap(16, ""), 1036, SWAP),
                ),
                "mkfs.btrfs" => fs(
                    "cryptroot",
                    with_uuid(crate::probe::btrfs::sample::image("", 0), 0x10020, ROOT),
                ),
                "mke2fs" => {
                    let img = crate::probe::ext::sample::image(0, 0, 0, "");
                    self.t.file(
                        "/dev/vdb1",
                        with_uuid(img, 1024 + 104, "0b0e2c6e-1111-4222-8333-444455556666"),
                    );
                }
                // Format's own, while it makes a btrfs.
                "mount" if w.contains(RUN_DIR) => {}
                "mount" => {
                    self.t.file("/proc/self/mountinfo", "36 35 0:44 / /mnt/bko-target rw,relatime - btrfs /dev/mapper/cryptroot rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n");
                }
                _ if unmount => {
                    assert!(self.s.exists("/dev/mapper/cryptroot"));
                    self.t.file("/proc/self/mountinfo", "");
                    self.rm("/mnt/bko-target/etc/fstab");
                    self.rm("/mnt/bko-target/etc/os-release");
                }
                _ if c.archiver => self.restored(),
                _ => {}
            }
            Ok(Vec::new())
        }

        /// A restored system in the tree, by the archiver or by hand.
        fn restored(&self) {
            self.t
                .file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            self.held
                .borrow_mut()
                .get_mut("cryptroot")
                .unwrap()
                .extend(b"restored");
        }

        /// `load` with A: its exit, its output and standard error, and the
        /// commands it ran.
        fn go(&self, a: &[&str]) -> (u8, String, Vec<String>) {
            let o = self.opts(a);
            if o.stages() == [Stage::Plan] {
                let (code, out, err) = crate::load::plan::run(&self.lay, &o, &self.s);
                return (code, out + &err, Vec::new());
            }
            let ran = RefCell::new(Vec::new());
            let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
                ran.borrow_mut().push(c.argv.join(" "));
                self.step(c)
            });
            (code, out + &err, ran.into_inner())
        }

        fn ok(&self, a: &[&str]) -> Vec<String> {
            let (code, text, ran) = self.go(a);
            assert_eq!(code, EXIT_OK, "{a:?}: {text}");
            ran
        }

        /// A is refused with nothing run, saying each of WANT and both ways
        /// on; what the containers hold stays.
        fn refused(&self, a: &[&str], want: &str) {
            let held = self.held.borrow().clone();
            let (code, text, ran) = self.go(a);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, vec![]), "{a:?}: {text}");
            for w in [want, "run --only partition with --erase /dev/vdb"] {
                assert!(text.contains(w), "{a:?}: {w}: {text}");
            }
            assert_eq!(*self.held.borrow(), held, "{a:?}");
        }

        /// A is refused with nothing run by the erase gate (target.rs
        /// `erase_gate`, in text mode too since audit mut-1): the run
        /// would wipe a disk that carries the layout's identifiers, with
        /// no record that load wrote it and no --erase.  As under --json
        /// (`json_refuses_once`), that refusal stands for the target, and
        /// the kept header's isn't said twice.
        fn refused_erase(&self, a: &[&str]) {
            let held = self.held.borrow().clone();
            let (code, text, ran) = self.go(a);
            assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, vec![]), "{a:?}: {text}");
            assert!(
                text.contains("give --erase /dev/vdb to wipe it"),
                "{a:?}: {text}"
            );
            assert!(!text.contains(NO_RECORD), "{a:?}: {text}");
            assert_eq!(*self.held.borrow(), held, "{a:?}");
        }

        fn root(&self) -> Vec<u8> {
            self.held
                .borrow()
                .get("cryptroot")
                .cloned()
                .unwrap_or_default()
        }
    }

    const REPO: [&str; 4] = ["--repo", "/srv/r", "--password-file", "/k/pw"];
    const GONE_ON: &str = "this session has gone on to mount or restore there";
    const NO_RECORD: &str = "this session has no record that it wiped the disk";

    /// REPO's options and A.
    fn with<'a>(a: &[&'a str]) -> Vec<&'a str> {
        [&REPO[..], a].concat()
    }

    fn clears(ran: &[String]) -> usize {
        ran.iter()
            .filter(|w| *w == "wipefs --all /dev/vdb2" || *w == "wipefs --all /dev/vdb3")
            .count()
    }

    /// Another backup over a closed restore, no header kept: its run makes
    /// the containers and the file systems anew and stops at the mount
    /// stage.  Nothing of the first copy is left, so run again it goes on.
    #[test]
    fn another_backup_stopped_before_its_copy_goes_on() {
        let r = Rescue::new("keptwipe-another-backup", false);
        let run = ["--erase", "/dev/vdb", "--through", "close", "--commit"];
        let of = |snap| with(&[&["--snapshot", snap][..], &run].concat());
        r.ok(&of("3a91f0c2"));
        *r.fails.borrow_mut() = Some(" /mnt/bko-target");
        let (code, text, _) = r.go(&of("b70d52e4"));
        assert_eq!(code, EXIT_FAILED, "{text}");
        assert!(!r.root().ends_with(b"restored"));
        r.ok(&of("b70d52e4"));
        assert!(r.root().ends_with(b"restored"));
    }

    /// bko-stick-restore's and bs1-restore's runs: the plan, `--through
    /// restore`, `--through close`, status, --erase in each, on the source's
    /// own disk.  Then (A) any run that would make the containers again is
    /// refused, `--only open` opens them and the stages after it go on, and
    /// `--only partition` starts again.
    #[test]
    fn a_finished_restore_is_not_cleared() {
        let r = Rescue::new("keptwipe-finished", true);
        let erase = ["--erase", "/dev/vdb"];
        let e = |a: &[&'static str]| with(&[&erase[..], a].concat());
        r.ok(&e(&[]));
        let ran = r.ok(&e(&["--through", "restore", "--commit"]));
        assert_eq!(clears(&ran), 2, "{ran:?}");
        // The guard is before the first of them.
        let at = |w: &str| ran.iter().position(|x| x.contains(w)).unwrap();
        assert!(
            at("no container was cleared")
                < at("wipefs --all /dev/vdb2").min(at("wipefs --all /dev/vdb3"))
        );
        assert!(r.root().ends_with(b"restored") && !r.s.exists(&emptied_marker()));
        let ran = r.ok(&e(&["--through", "close", "--commit"]));
        assert_eq!(clears(&ran), 0, "{ran:?}");
        let o = r.opts(&e(&["--only", "status"]));
        let (_, st, _) = crate::load::status::run(&r.lay, &o, &r.s);
        assert!(st.contains("next: nothing; every stage is done"), "{st}");
        for a in [
            &[][..],
            &["--through", "close", "--commit"],
            &["--through", "boot", "--commit"],
            &["--through", "restore", "--commit"],
            &["--only", "assemble", "--commit"],
            &["--only", "assemble"],
        ] {
            r.refused(&e(a), GONE_ON);
            r.refused(&with(a), GONE_ON);
            assert!(
                r.go(&e(a))
                    .1
                    .contains("run --only open, then the stages after it")
            );
        }
        // (C) One of them open: the closed one isn't cleared either.
        r.open(1);
        r.refused(&e(&["--through", "close", "--commit"]), GONE_ON);
        r.close(1);
        // What the message says.
        let ran = r.ok(&with(&["--only", "open", "--commit"]));
        assert_eq!(clears(&ran), 0);
        let ran = r.ok(&with(&["--through", "close", "--commit"]));
        assert_eq!(clears(&ran), 0);
        assert!(r.root().ends_with(b"restored"));
        r.ok(&e(&["--only", "partition", "--commit"]));
        assert!(r.root().is_empty());
        let ran = r.ok(&e(&["--through", "restore", "--commit"]));
        assert_eq!(clears(&ran), 2);
        r.ok(&e(&["--through", "close", "--commit"]));
    }

    /// (B) After a reboot, or on the source's own disk as found: without
    /// --erase nothing is cleared, nor with it by a run whose partition
    /// stage doesn't run.  `--only open` opens an earlier restore; what it
    /// opened isn't cleared later either.
    #[test]
    fn no_record_of_the_erase() {
        let r = Rescue::new("keptwipe-reboot", true);
        let all = with(&["--erase", "/dev/vdb", "--through", "close", "--commit"]);
        r.ok(&all);
        std::fs::remove_dir_all(r.t.p(RUN_DIR)).unwrap();
        // Without --erase, the erase gate's refusal (audit mut-1) is the
        // one said; with it, the kept header's.
        r.refused_erase(&with(&[]));
        r.refused_erase(&with(&["--through", "close", "--commit"]));
        r.refused_erase(&with(&["--only", "assemble", "--commit"]));
        r.refused(
            &with(&["--erase", "/dev/vdb", "--only", "assemble", "--commit"]),
            NO_RECORD,
        );
        r.ok(&with(&["--only", "open", "--commit"]));
        r.ok(&with(&["--only", "close", "--commit"]));
        r.refused_erase(&with(&["--through", "close", "--commit"]));
        // --erase names it and the partition stage runs: agreed.
        let ran = r.ok(&all);
        assert_eq!(clears(&ran), 2);
        // Another disk's mark, or another layout's, says nothing here.
        r.t.file(&emptied_marker(), "layout other -\ntarget vda vdb\n");
        r.refused(&with(&["--through", "close", "--commit"]), GONE_ON);
    }

    /// Assemble that failed before anything was restored is run again: with
    /// the containers closed (a wrong key), and with one open once it's
    /// closed, the closed one left alone until then (C).
    #[test]
    fn a_failed_assemble_runs_again() {
        let r = Rescue::new("keptwipe-retry", true);
        let run = with(&["--erase", "/dev/vdb", "--through", "restore", "--commit"]);
        *r.fails.borrow_mut() = Some("cryptsetup open");
        let (code, text, _) = r.go(&run);
        assert_eq!(code, EXIT_FAILED, "{text}");
        assert!(r.s.exists(&emptied_marker()));
        // Nothing is mounted before that, and assemble may still clear them.
        let (code, text, ran) = r.go(&with(&["--only", "mount", "--commit"]));
        assert_eq!((code, ran), (EXIT_PLAN_PROBLEMS, vec![]), "{text}");
        assert!(text.contains("run --only assemble again"), "{text}");
        assert!(r.s.exists(&emptied_marker()));
        // The second container's header fails: the first is open.
        let dev = second(&r);
        *r.fails.borrow_mut() = Some(if dev == "/dev/vdb2" {
            "--batch-mode /dev/vdb2"
        } else {
            "--batch-mode /dev/vdb3"
        });
        let (code, text, ran) = r.go(&run);
        assert_eq!((code, clears(&ran)), (EXIT_FAILED, 2), "{text}");
        let open = BOXES.iter().position(|b| b.1 != dev).unwrap();
        r.refused(&run, "is open, from an assemble that didn't finish");
        r.close(open);
        let ran = r.ok(&run);
        assert_eq!(clears(&ran), 2);
        assert!(r.root().ends_with(b"restored"));
        // Restored, the tree let go of (bko-stick-restore's `finish`): the
        // close runs, and assemble is refused from then on.
        r.ok(&with(&[
            "--erase", "/dev/vdb", "--only", "close", "--commit",
        ]));
        r.refused(&run, GONE_ON);
    }

    /// The node of the container assemble makes second.
    fn second(r: &Rescue) -> &'static str {
        let o = r.opts(&REPO);
        let m = target::prepare(&r.lay, &o, &r.s).mapping;
        let b = commands::build(&r.lay, &o, &m);
        assert_eq!(b.kept.len(), 2);
        BOXES.iter().find(|x| x.1 == b.kept[1].dev).unwrap().1
    }

    /// A restore by hand (no --repo) has no copy mark; the mount stage ends
    /// what the partition stage said all the same, and so does a tree
    /// mounted by hand once boot or close comes by.
    #[test]
    fn a_restore_by_hand_is_not_cleared() {
        let r = Rescue::new("keptwipe-hand", true);
        r.ok(&["--erase", "/dev/vdb", "--through", "mount", "--commit"]);
        r.restored();
        assert!(!r.s.exists(&crate::load::status::restore_started_marker()));
        r.ok(&["--only", "boot", "--commit"]);
        r.ok(&["--only", "close", "--commit"]);
        r.refused(&["--through", "mount", "--commit"], GONE_ON);
        r.ok(&["--erase", "/dev/vdb", "--only", "partition", "--commit"]);
        r.ok(&["--through", "format", "--commit"]);
        assert!(r.s.exists(&emptied_marker()));
        r.step(&Cmd::new(&["mount"])).unwrap();
        r.restored();
        r.ok(&["--only", "close", "--commit"]);
        r.refused(&["--only", "assemble", "--commit"], GONE_ON);
    }

    /// Under --json a target refused already is refused once; what its own
    /// checks don't see (opened after a reboot, then closed) is refused too.
    #[test]
    fn json_refuses_once() {
        let r = Rescue::new("keptwipe-json", true);
        r.ok(&with(&[
            "--erase",
            "/dev/vdb",
            "--through",
            "close",
            "--commit",
        ]));
        let o = r.opts(&with(&["--only", "assemble", "--json"]));
        let codes = || {
            let p = crate::load::plan::check(&r.lay, &o, &r.s).problems;
            p.iter().map(|x| x.code.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(codes(), ["remake_after_restore"]);
        r.rm(&crate::load::status::restore_started_marker());
        assert_eq!(codes(), ["remake_after_restore"]);
        std::fs::remove_dir_all(r.t.p(RUN_DIR)).unwrap();
        assert_eq!(codes(), ["erase_required"]);
    }

    /// A layout with no kept header: no mark, no guard, no refusal.
    #[test]
    fn without_a_kept_header_as_before() {
        let r = Rescue::new("keptwipe-none", false);
        let run = with(&["--erase", "/dev/vdb", "--through", "close", "--commit"]);
        let ran = r.ok(&run);
        assert!(
            !ran.iter().any(|w| w.contains("no container was cleared")),
            "{ran:?}"
        );
        assert!(!r.s.exists(&emptied_marker()));
        let ran = r.ok(&run);
        assert!(ran.iter().any(|w| w.contains("luksFormat")), "{ran:?}");
    }

    /// Nor is a restore that finished lost there to a run without --erase:
    /// closed, every stage from assemble on would make it anew.
    #[test]
    fn a_finished_restore_without_a_kept_header() {
        let r = Rescue::new("keptwipe-none-finished", false);
        r.ok(&with(&[
            "--erase",
            "/dev/vdb",
            "--through",
            "close",
            "--commit",
        ]));
        for (a, stage) in [
            (&["--through", "close", "--commit"][..], "assemble"),
            (&["--through", "mount", "--commit"], "assemble"),
            (&[], "assemble"),
            (&["--only", "assemble", "--commit"], "assemble"),
            (&["--only", "format", "--commit"], "format"),
        ] {
            r.refused(
                &with(a),
                &format!("vda -> /dev/vdb: {stage} would make /dev/vdb"),
            );
        }
        // What the message says.
        for s in ["open", "mount", "close"] {
            r.ok(&with(&["--only", s, "--commit"]));
        }
        assert!(r.root().ends_with(b"restored"));
        // Named, it's made anew; /boot is there until format is run so too.
        r.ok(&with(&[
            "--erase", "/dev/vdb", "--only", "assemble", "--commit",
        ]));
        assert!(r.root().is_empty());
        r.refused(
            &with(&["--only", "format", "--commit"]),
            "format would make /dev/vdb1 (ext2) anew",
        );
        r.ok(&with(&[
            "--erase", "/dev/vdb", "--only", "format", "--commit",
        ]));
        r.ok(&with(&["--only", "format", "--commit"]));
    }

    /// The guard's script, run on files: nothing there, empty, a header
    /// with and without the mark, and one open behind an empty one.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_guards_script() {
        let t = Tree::new("keptwipe-guard");
        let kept: Vec<KeptWipe> = ["vdb2", "it's 3"]
            .iter()
            .map(|n| KeptWipe {
                under: (*n).to_string(),
                dev: t.p(&format!("/dev/{n}")).to_string_lossy().into_owned(),
                disks: vec![],
            })
            .collect();
        let path = |p: &str| t.p(p).to_string_lossy().into_owned();
        let c = guard(&kept, &path("/sys"), &path("/emptied"));
        let run = || {
            let o = std::process::Command::new(&c.argv[0])
                .args(&c.argv[1..])
                .output()
                .unwrap();
            (
                o.status.success(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            )
        };
        assert_eq!(run(), (true, String::new()));
        t.file("/dev/vdb2", vec![0u8; 4096])
            .file("/dev/it's 3", vec![0u8; 4096]);
        assert_eq!(run(), (true, String::new()));
        t.file(
            "/dev/it's 3",
            crate::probe::luks::sample::luks2(BOXES[1].3, ""),
        );
        let (ok, said) = run();
        assert!(!ok && said.contains("it's 3 has a LUKS header"), "{said}");
        t.file("/emptied", "");
        assert_eq!(run(), (true, String::new()));
        t.file("/sys/class/block/it's 3/holders/dm-0", "");
        let (ok, said) = run();
        assert!(!ok && said.contains("it's 3 is open (dm-0)"), "{said}");
    }
}
