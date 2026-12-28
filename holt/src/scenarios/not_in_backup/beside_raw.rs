// ---- beside a virtual machine's volume, on a data disk of an own-tree system ----
//
// The user, 2026-12-28: what nothing had mounted or open on another LV of that
// disk is refused in a restore in place, until --accept-empty VG/LV or
// --leave-out-disk.  Before, a note alone: the rules for an own tree were for its
// own disk, and for what was mounted on another.

use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::probe::{luks, md};

const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";
const LEAVE: &str = "; or give --leave-out-disk sdk to leave that disk out (no target, nothing erased or written there, so not the image of the raw volume nas/blob either)";

/// What is on nas/vault: a closed LUKS container, a member of an md array that
/// wasn't running, an ext4 that nothing had mounted, and one in an open LUKS
/// container; with what the refusal calls it, and why the backup hasn't it.
const KINDS: [(&str, &str, &str); 4] = [
    (
        "luks",
        "nas/vault: its LUKS container is on ",
        "it was closed when the dump was made",
    ),
    (
        "md",
        "nas/vault: its md array member",
        "it was closed when the dump was made",
    ),
    (
        "ext4",
        "nas/vault: its ext4 \"mine\" is on ",
        "it was mounted nowhere when the dump was made",
    ),
    (
        "open",
        "dm-42: its ext4 \"mine\" is on ",
        "it was mounted nowhere when the dump was made",
    ),
];

/// Disk sdk with nas/blob, the raw volume, and nas/vault with KIND on it.
fn vault(t: &Tree, kind: &str) {
    let mut on = match kind {
        "luks" | "open" => luks::sample::luks2(ID, ""),
        "md" => md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0),
        _ => ext4(0x66, "mine"),
    };
    on.truncate(64 * MIB);
    lvm_disk(t, &[("vault", 16, on)]);
    if kind == "open" {
        let uuid = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
        let mut fs = vec![0u8; 80 * MIB];
        put(&mut fs, 0, &ext4(0x66, "mine"));
        mapped(t, 42, ["mine", &uuid, "dm-21"], &fs);
    }
}

/// A rescue system on the machine whose data disk ADD makes: that is vdd, and
/// vdc is blank, for the system's own.
fn in_place_of(add: &dyn Fn(&Tree)) -> Tree {
    let t = Tree::new("not-in-backup-beside-raw");
    add(&t);
    let it = itself(&t, &[("sdk", "vdd")]);
    it.disk("vdc", "253:160", &vec![0u8; 200 * MIB], 512);
    it
}

fn texts(p: &[Problem]) -> Vec<String> {
    p.iter().map(|p| p.text.clone()).collect()
}

#[test]
fn in_place_an_idle_lv_beside_a_raw_volume_is_refused_on_every_own_tree() {
    for (kind, starts, why) in KINDS {
        let on = in_place_of(&|t| vault(t, kind));
        let blank = rescue(&["vdc", "vdd"]);
        for (os, disk, v) in own_trees(&|t| vault(t, kind)) {
            let what = format!("{os}, {kind}");
            let its = if kind == "open" {
                "dm-42 (mine)"
            } else {
                "nas/vault"
            };
            let said = warning_texts(&v);
            let said = said.iter().filter(|w| w.contains(its));
            assert_eq!(said.count(), 1, "{what}");

            let own = in_place(&[(disk, "vdc")]);
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            // (These systems' samples have problems of their own.)
            let was = texts(&problems(&v, &blank, &args, &[]));
            assert!(!was.iter().any(|p| p.contains("vault")), "{what}: {was:?}");
            let left = problems(&v, &on, &own, &["--leave-out-disk", "sdk"]);
            if os == "ZimaOS" {
                // It refuses any second disk, on any target.
                assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0, "{what}");
                assert_eq!(refused_disks(&planned_on(&v, disk)).len(), 1, "{what}");
                assert!(
                    texts(&left).iter().all(|p| !p.contains("sdk")),
                    "{what}: {left:?}"
                );
                continue;
            }
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            let (text, dev) = (&p[0].text, p[0].str_field("dev").unwrap());
            assert!(text.starts_with(starts), "{what}: {text}");
            for says in [
                "/dev/vdd1 right now, on LVM (or one that a restore has made there since",
                why,
                &format!("the backup of {os} is its own tree, "),
                &format!("then give --accept-empty {dev} to restore onto /dev/vdd "),
            ] {
                assert!(text.contains(says), "{what}: {says}: {text}");
            }
            assert!(text.ends_with(LEAVE), "{what}: {text}");
            // Mounted or opened, it is in no backup of such a system either.
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{what}");
            assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)), "{what}");

            // Each way through that the text names, and the kernel's name.
            let by_kernel = if kind == "open" { "dm-42" } else { "dm-21" };
            for name in [dev, by_kernel] {
                let p = problems(&v, &on, &args, &["--accept-empty", name]);
                assert_eq!(texts(&p), was, "{what}: {name}");
            }
            assert_eq!(texts(&left), was, "{what}");
        }
    }
}

/// The whole command, and nothing asked on a blank disk.
#[test]
fn an_idle_lv_beside_a_raw_volume_is_restored_once_accepted_or_left_out() {
    for (kind, ..) in KINDS {
        let t = kdelinux::kdelinux_tree(true);
        vault(&t, kind);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let on = in_place_of(&|t| vault(t, kind));
        let args = in_place(&[("nvme0n1", "vdc"), ("sdk", "vdd")]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, text) = load(&v, &on, &args);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{kind}: {text}");
        let name = if kind == "open" { "dm-42" } else { "nas/vault" };
        let (code, text) = load(&v, &on, &[&args[..], &["--accept-empty", name]].concat());
        assert_eq!(code, EXIT_OK, "{kind}: {text}");
        let maps = ["--map", "nvme0n1=vdc"];
        let (code, text) = load(&v, &on, &[&maps[..], &["--leave-out-disk", "sdk"]].concat());
        assert_eq!(code, EXIT_OK, "{kind}: {text}");
        let of_it = ["vdd", "sdk1", "dm-2", "blob.img", "raw-write"];
        assert!(!of_it.iter().any(|x| text.contains(x)), "{kind}: {text}");
        let stays = "the image of the raw volume nas/blob isn't written, and stays in the backup";
        assert!(text.contains(stays), "{kind}: {text}");
        let blank = rescue(&["vdc", "vdd"]);
        let (code, text) = load(&v, &blank, &[&maps[..], &["--map", "sdk=vdd"]].concat());
        assert_eq!(code, EXIT_OK, "{kind}: {text}");
        assert!(!text.contains("only copy"), "{kind}: {text}");
    }
}

/// Several are one problem, which doesn't say to mount them.
#[test]
fn idle_lvs_beside_a_raw_volume_are_one_problem() {
    let add = |t: &Tree| {
        let on = |id, label| {
            let mut e = ext4(id, label);
            e[1024 + 4..][..4].copy_from_slice(&8192u32.to_le_bytes());
            e
        };
        lvm_disk(t, &[("a", 8, on(0x44, "a")), ("b", 8, on(0x55, "b"))]);
    };
    let t = kdelinux::kdelinux_tree(true);
    add(&t);
    let v = run(&t, true, kdelinux::kdelinux_runner());
    let args = in_place(&[("nvme0n1", "vdc"), ("sdk", "vdd")]);
    let p = only_copies(&v, &in_place_of(&add), &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let todo = "; back them up another way (or copy off what they hold), then give --accept-empty nas/a --accept-empty nas/b to restore onto /dev/vdd without those files";
    assert!(
        p[0].text.ends_with(&format!("{todo}{LEAVE}")),
        "{}",
        p[0].text
    );
    let lvs = p[0].field("lvs").and_then(Value::as_array).unwrap();
    assert_eq!(lvs.len(), 2);
}

/// A group with nothing to lose: the virtual machine's volume, alone, with swap
/// or with an LV that is blank.
#[test]
fn a_raw_volume_with_nothing_beside_it_is_restored_in_place() {
    let mut swap = vec![0u8; 8192];
    swap[1024..1028].copy_from_slice(&1u32.to_le_bytes());
    swap[1028..1032].copy_from_slice(&1023u32.to_le_bytes());
    swap[4086..4096].copy_from_slice(b"SWAPSPACE2");
    for lvs in [vec![], vec![("swap", 1, swap)], vec![("none", 1, vec![])]] {
        let what = lvs.first().map_or("alone", |l| l.0);
        let on = in_place_of(&|t| lvm_disk(t, &lvs));
        for (os, disk, v) in own_trees(&|t| lvm_disk(t, &lvs)) {
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0, "{os}, {what}");
            let out = refused_disks(&planned_on(&v, disk)).len();
            assert_eq!(out, usize::from(os == "ZimaOS"), "{os}, {what}");
        }
    }
}
