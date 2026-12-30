//! Tests of commands/scripts.rs: `CRYPT_SWAPS_VIEW`, update-initramfs shown the
//! LUKS swap that a restored image unlocked (Linux Lite 8.2 on g3, 2026-12-19).

use super::scripts::{Ran, SH, System, ran};
use super::{age, boot_text, built_from, luks_swap, renamed_all, shells, signals, swapped};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::scripts::CRYPT_SWAPS_VIEW;
use crate::load::{Stage, shell_quote};
use std::time::SystemTime;

/// /proc/swaps with no swap on.
const NO_SWAPS: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

const TAB_WITH_SWAP: &str = "luks-root UUID=r none luks\nluks-swap UUID=s none luks\n";

const SWAPS_IMAGE: &str = "boot/initrd.img-7.3.0-linuxlite";

/// update-initramfs that prints the swaps it sees, writes in the target's /tmp
/// and makes each image as cryptsetup-initramfs's hook does: the swap's line
/// only where the device that its `get_resume_devno` reads in /proc/swaps is
/// the swap's mapping, /dev/dm-7.
const CRYPT_UPDATE: &str = r#"echo "update-initramfs $*"; grep '^/dev/' "$R/proc/swaps"
touch "$R/tmp/x" && rm "$R/tmp/x"
dev=$(grep ^/dev/ "$R/proc/swaps" | sort -rnk3 | head -n 1 | cut -d " " -f 1)
for i in "$R"/boot/initrd.img-*; do { echo 'luks-root UUID=r none luks'
[ "$dev" = /dev/dm-7 ] && echo 'luks-swap UUID=s none luks'; } > "$i"; done; :"#;

/// The programs around it: an image is its cryptroot/crypttab; mounting copies
/// the view over $R/proc/swaps, and both are written down in $R/log.
const SWAPS_PROGRAMS: [(&str, &str); 7] = [
    ("chroot", "shift; exec \"$@\""),
    (
        "unmkinitramfs",
        "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\"",
    ),
    (
        "readlink",
        "[ \"$1 $2\" = '-f /dev/mapper/luks-swap' ] && echo /dev/dm-7",
    ),
    (
        "blockdev",
        "[ \"$1 $2\" = '--getsize64 /dev/dm-7' ] && echo 8589934592",
    ),
    (
        "mount",
        "echo \"mount $*\" >> \"$R/log\"; [ \"$1\" = --bind ] && cp \"$3\" \"$3.orig\" && cp \"$2\" \"$3\"",
    ),
    (
        "umount",
        "echo \"umount $*\" >> \"$R/log\"; mv \"$1.orig\" \"$1\"",
    ),
    ("update-initramfs", CRYPT_UPDATE),
];

struct SwapsSystem {
    s: System,
    tmp_was: SystemTime,
}

impl SwapsSystem {
    /// One whose restored image has CRYPTTAB.
    fn new(crypttab: &str) -> Self {
        let s = System::new("crypt-swaps", &["tmp/.keep"]);
        s.write("proc/swaps", NO_SWAPS);
        s.write(SWAPS_IMAGE, crypttab);
        let tmp_was = age(&s.at("tmp"));
        Self { s, tmp_was }
    }

    /// `CRYPT_SWAPS_VIEW` for the swap NAME, by SH, with PROGRAMS in place of
    /// `SWAPS_PROGRAMS`'.
    fn run(&self, sh: &[&str], name: &str, programs: &[(&str, &str)]) -> Ran {
        let bin = self.programs(programs);
        self.s.run(sh, &swaps_script(name, CRYPT_SWAPS_VIEW), &bin)
    }

    fn programs(&self, instead: &[(&str, &str)]) -> String {
        let mut programs = SWAPS_PROGRAMS;
        for (name, body) in instead {
            let old = programs.iter_mut().find(|(n, _)| n == name);
            old.unwrap().1 = body;
        }
        self.s.fakes(&programs)
    }

    fn mounted(&self) -> bool {
        self.s.has("log")
    }

    /// The target is as before but for its image: no view, and /tmp's times.
    #[track_caller]
    fn assert_as_before(&self) {
        assert_eq!(
            self.s.mtime("tmp"),
            self.tmp_was,
            "the target's /tmp's mtime"
        );
        assert_eq!(self.s.read("proc/swaps"), NO_SWAPS);
        assert!(!self.s.has("proc/swaps.orig"), "the view stays");
    }
}

/// VIEW run for the swap NAME before update-initramfs in the chroot.
fn swaps_script(name: &str, view: &str) -> String {
    format!(
        "set -- \"$R\" {} -- chroot \"$R\" update-initramfs -u -k all; {}",
        shell_quote(name),
        view.replace("/boot/", "$R/boot/")
    )
}

/// What it says of NAME, and update-initramfs then.
fn shown(name: &str) -> String {
    format!(
        "{name}: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows /dev/dm-7 while the initramfs is remade\nupdate-initramfs -u -k all\n"
    )
}

/// The swap's line is as the kernel's `swap_show` writes it: the path padded
/// with spaces to column 40, and two tabs after a size under 10000000 KiB.
#[test]
fn update_initramfs_sees_a_swap_that_the_restored_image_unlocks() {
    // autorewritten
    for (blockdev, size_and_tabs) in [
        ("echo 8589934592", "8388608\t\t"),
        ("echo 10239998976", "9999999\t\t"),
        ("echo 10240000000", "10000000\t"),
        ("echo 17179869184", "16777216\t"),
    ] {
        for sh in shells() {
            let system = SwapsSystem::new(TAB_WITH_SWAP);
            let r = system.run(&sh, "luks-swap", &[("blockdev", blockdev)]);
            let swap = format!("{:<40}partition\t{size_and_tabs}0\t\t-2\n", "/dev/dm-7");
            assert_eq!(r, ran(0, &(shown("luks-swap") + &swap), ""), "{sh:?}");
            assert_eq!(system.s.read(SWAPS_IMAGE), TAB_WITH_SWAP, "{sh:?}");
            system.assert_as_before();
        }
    }
}

#[test]
fn the_view_of_the_swaps_is_a_temporary_file_bound_and_taken_away() {
    // autorewritten
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    system.run(SH, "luks-swap", &[]);
    let log = system.s.read("log");
    let swaps = system.s.at("proc/swaps");
    let (swaps, tmp) = (swaps.display(), system.s.dir.path().join("tmp"));
    let start = format!("mount --bind {}/", tmp.display());
    assert!(log.starts_with(&start), "{log}");
    assert!(
        log.ends_with(&format!(" {swaps}\numount {swaps}\n")),
        "{log}"
    );
    assert_eq!(log.lines().count(), 2, "{log}");
}

/// In the plan's own script: device-mapper escapes the name in its node's.
#[test]
fn a_swaps_mapping_is_found_by_its_nodes_name() {
    // autorewritten
    const DUMPS_NAME: &str = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    for (name, node) in [
        ("\u{e9}change", r"\xc3\xa9change"),
        ("swap(1)", r"swap\x281\x29"),
    ] {
        let in_crypttab = |name: &str| format!(r#""crypttab": [{{"name": "{name}""#);
        let dump = luks_swap("initramfs-tools", "");
        let dump = swapped(&dump, &in_crypttab(DUMPS_NAME), &in_crypttab(name));
        let dump = renamed_all(&dump, &[(DUMPS_NAME, &node.replace('\\', r"\\"))]);
        let b = built_from(&dump, &[]);
        let of_name = |c: &&Cmd| c.argv.get(5).is_some_and(|a| a == name);
        let view = b.stage(Stage::Boot).iter().find(of_name);
        let view = view.unwrap_or_else(|| panic!("{name}: {}", boot_text(&b)));
        let readlink = format!("[ \"$1 $2\" = '-f /dev/mapper/{node}' ] && echo /dev/dm-7");
        let update = CRYPT_UPDATE.replace("luks-swap", name);
        for sh in shells() {
            let crypttab = TAB_WITH_SWAP.replace("luks-swap", name);
            let system = SwapsSystem::new(&crypttab);
            let bin = system.programs(&[("readlink", &readlink), ("update-initramfs", &update)]);
            let r = system.s.run(&sh, &swaps_script(name, &view.argv[2]), &bin);
            assert!(r.out.starts_with(&shown(name)), "{sh:?}: {r:?}");
            assert_eq!((r.status, &*r.err), (Some(0), ""), "{sh:?}");
            assert_eq!(system.s.read(SWAPS_IMAGE), crypttab, "{sh:?}");
            system.assert_as_before();
        }
    }
}

/// update-initramfs as it is, then: nothing mounted, and nothing said.
#[test]
fn a_swap_that_no_restored_image_unlocks_isnt_shown() {
    // autorewritten
    let stopped = "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\" && kill -TERM $PPID";
    let commented = "luks-root UUID=r none luks\n#luks-swap UUID=s none luks\n";
    let root = "luks-root UUID=r none luks\n";
    for (what, crypttab, name, programs) in [
        ("no line", root, "luks-swap", &[][..]),
        ("a comment", commented, "luks-swap", &[]),
        ("a name load doesn't give", TAB_WITH_SWAP, "luks-other", &[]),
        ("part of a name", TAB_WITH_SWAP, "luks-swa", &[]),
        // By a TERM to the chroot's shell, whose directory goes all the same.
        (
            "unpacking stopped",
            TAB_WITH_SWAP,
            "luks-swap",
            &[("unmkinitramfs", stopped)],
        ),
    ] {
        let system = SwapsSystem::new(crypttab);
        let r = system.run(SH, name, programs);
        assert_eq!(r, ran(0, "update-initramfs -u -k all\n", ""), "{what}");
        assert!(!system.mounted(), "{what}");
        system.assert_as_before();
    }
}

#[test]
fn no_swap_is_shown_without_unmkinitramfs() {
    // autorewritten
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let programs = [
        ("chroot", "shift; exec \"$@\""),
        ("update-initramfs", CRYPT_UPDATE),
    ];
    let tools = [
        "awk", "grep", "mktemp", "rm", "cat", "touch", "sort", "head", "cut",
    ];
    let bin = system.s.fakes_and_only(&programs, &tools);
    let script = swaps_script("luks-swap", CRYPT_SWAPS_VIEW);
    let r = system.s.run_with_only(SH, &script, &bin);
    assert_eq!(r, ran(0, "update-initramfs -u -k all\n", ""));
    system.assert_as_before();
}

#[test]
fn a_swap_whose_mapping_isnt_open_is_named() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("readlink", "exit 1")]);
    let said = "warning: luks-swap: a restored initramfs unlocks it, but /dev/mapper/luks-swap isn't open: the remade one won't\n";
    assert_eq!(r, ran(0, "update-initramfs -u -k all\n", said));
    assert!(!system.mounted());
    system.assert_as_before();
}

#[test]
fn a_swap_that_the_remade_image_doesnt_unlock_is_named() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let deaf = "echo \"update-initramfs $*\"; echo 'luks-root UUID=r none luks' > \"$R/boot/initrd.img-7.3.0-linuxlite\"";
    let r = system.run(SH, "luks-swap", &[("update-initramfs", deaf)]);
    let said = "warning: luks-swap: no remade initramfs's cryptroot/crypttab has its line, which the restored one had: the restored system won't unlock it at boot\n";
    assert_eq!(r, ran(0, &shown("luks-swap"), said));
    system.assert_as_before();
}

/// And no check of the image after it.
#[test]
fn a_failed_update_initramfs_fails_the_step_and_the_view_goes() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let failing =
        "echo \"update-initramfs $*\"; grep -q '^/dev/dm-7' \"$R/proc/swaps\" || exit 9; exit 5";
    let r = system.run(SH, "luks-swap", &[("update-initramfs", failing)]);
    assert_eq!(r, ran(5, &shown("luks-swap"), ""));
    system.assert_as_before();
}

#[test]
fn the_view_goes_when_a_signal_ends_the_step() {
    // autorewritten
    for (signal, status) in signals() {
        let killed = format!(
            "grep -q '^/dev/dm-7' \"$R/proc/swaps\" && echo saw; kill -{signal} $PPID; echo built"
        );
        for sh in shells() {
            let system = SwapsSystem::new(TAB_WITH_SWAP);
            let r = system.run(&sh, "luks-swap", &[("update-initramfs", &killed)]);
            assert_eq!(r.status, Some(status), "{sh:?}: {r:?}");
            assert!(r.out.ends_with("saw\nbuilt\n"), "{sh:?}: {r:?}");
            assert_has!(system.s.read("log"), "umount ", "{sh:?}");
            system.assert_as_before();
        }
    }
}

/// Before update-initramfs runs.
#[test]
fn a_view_that_cant_be_bound_fails_the_step() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("mount", "exit 32")]);
    assert_eq!(r.status, Some(32), "{r:?}");
    assert_lacks!(r.out, "update-initramfs");
    system.assert_as_before();
}

#[test]
fn a_view_that_isnt_taken_away_fails_the_step() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("umount", "exit 32")]);
    assert_eq!(r.status, Some(1), "{r:?}");
    let said = "/proc/swaps: the view of the swaps not taken away\n";
    assert_has!(r.err, said);
    assert_eq!(system.s.mtime("tmp"), system.tmp_was);
}
