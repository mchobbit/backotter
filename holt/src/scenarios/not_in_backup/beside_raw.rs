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
/// wasn't running, an ext4 that nothing had mounted, one in an open LUKS container
/// and one on a running md array; with what the refusal calls it, and why the
/// backup hasn't it.
const KINDS: [(&str, &str, &str); 5] = [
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
    (
        "running",
        "md0: its ext4 \"mine\" is on ",
        "it was mounted nowhere when the dump was made",
    ),
];

/// A member of an md array.
pub(super) fn member() -> Vec<u8> {
    md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0)
}

/// What is on that array: an ext4.
fn on_md() -> Vec<u8> {
    let mut fs = vec![0u8; 80 * MIB];
    put(&mut fs, 0, &ext4(0x66, "mine"));
    fs
}

/// That P offers to leave sdk out, as `disk_not_in_backup` does.
pub(super) fn offers(p: &Problem, os: &str, what: &str) {
    assert!(p.text.ends_with(LEAVE), "{what}: {}", p.text);
    assert_eq!(disks_in(p, "disks"), ["sdk"], "{what}");
    assert_eq!(p.str_field("os"), Some(os), "{what}");
    assert_eq!(images_in(p), one_image("nas/blob", "sdk"), "{what}");
}

/// Disk sdk with nas/blob, the raw volume, and nas/vault with KIND on it.
fn vault(t: &Tree, kind: &str) {
    let mut on = match kind {
        "luks" | "open" => luks::sample::luks2(ID, ""),
        "md" | "running" => member(),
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
    if kind == "running" {
        array(t, "1.2", &["dm-21"], &on_md());
    }
}

/// A rescue system on the machine whose data disk ADD makes: that is vdd, and
/// vdc is blank, for the system's own.
pub(super) fn in_place_of(add: &dyn Fn(&Tree)) -> Tree {
    let t = Tree::new("not-in-backup-beside-raw");
    add(&t);
    let it = itself(&t, &[("sdk", "vdd")]);
    it.disk("vdc", "253:160", &vec![0u8; 200 * MIB], 512);
    it
}

pub(super) fn texts(p: &[Problem]) -> Vec<String> {
    p.iter().map(|p| p.text.clone()).collect()
}

#[test]
fn in_place_an_idle_lv_beside_a_raw_volume_is_refused_on_every_own_tree() {
    for (kind, starts, why) in KINDS {
        let on = in_place_of(&|t| vault(t, kind));
        let blank = rescue(&["vdc", "vdd"]);
        for (os, disk, v) in own_trees(&|t| vault(t, kind)) {
            let what = format!("{os}, {kind}");
            let its = match kind {
                "open" => "dm-42 (mine)",
                "running" => "md0",
                _ => "nas/vault",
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
            offers(&p[0], os, &what);
            // Mounted or opened, it is in no backup of such a system either.
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{what}");
            assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)), "{what}");

            // Each way through that the text names, and the kernel's name.
            let by_kernel = match kind {
                "open" => "dm-42",
                "running" => "md0",
                _ => "dm-21",
            };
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
        let name = match kind {
            "open" => "dm-42",
            "running" => "md0",
            _ => "nas/vault",
        };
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
    offers(&p[0], "KDE Linux", "both");
    let lvs = p[0].field("lvs").and_then(Value::as_array).unwrap();
    assert_eq!(lvs.len(), 2);
    for lv in lvs {
        assert!(lv.get_str("text").unwrap().ends_with(LEAVE), "{lv:?}");
        assert_eq!(lv.arr_at(&["disks"]).len(), 1, "{lv:?}");
    }
}

/// On another partition of that disk: a closed LUKS container, and an ext4 on an
/// md array, which were refused before that disk could be left out.  Now they
/// say so too.
#[test]
fn what_is_on_a_partition_beside_a_raw_volume_offers_to_leave_the_disk_out() {
    for (closed, starts) in [
        (true, "sdk2: it holds a LUKS container"),
        (false, "md0: its ext4 \"mine\" is on md0, over the "),
    ] {
        let add = |t: &Tree| {
            lvm_disk(t, &[]);
            let on = if closed {
                luks::sample::luks2(ID, "")
            } else {
                member()
            };
            let on = &on[..on.len().min(64 * MIB)];
            assert_eq!(extra_of(t, "sdk", None, [LINUX, "ext4"], on), "sdk2");
            if !closed {
                array(t, "1.2", &["sdk2"], &on_md());
            }
        };
        let on = in_place_of(&add);
        let blank = rescue(&["vdc", "vdd"]);
        for (os, disk, v) in own_trees(&add) {
            let what = format!("{os}: {starts}");
            if os == "ZimaOS" {
                continue;
            }
            let args = in_place(&[(disk, "vdc"), ("sdk", "vdd")]);
            let was = texts(&problems(&v, &blank, &args, &[]));
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            assert!(p[0].text.starts_with(starts), "{what}: {}", p[0].text);
            offers(&p[0], os, &what);
            let own = in_place(&[(disk, "vdc")]);
            let left = problems(&v, &on, &own, &["--leave-out-disk", "sdk"]);
            assert_eq!(texts(&left), was, "{what}");
        }
    }
}

/// A mirror over sdk and sdl, of each of which the backup has a raw volume; sdk restored in place and the old sdl chosen for the
/// system's disk: that is wiped, and refused, with both left out too, so it isn't
/// offered.  On new disks for the others it is.
#[test]
fn a_mirror_with_a_half_on_the_systems_target_is_not_offered_to_leave_out() {
    let add = |t: &Tree| {
        lvm_disks(t, 2, &[("blob2", 1, 1, b"some bytes".to_vec())]);
        let on = ["sdk", "sdl"].map(|d| extra_of(t, d, None, [LINUX, ""], &member()));
        array(t, "1.2", &[&on[0], &on[1]], &on_md());
    };
    let t = kdelinux::kdelinux_tree(true);
    add(&t);
    let v = run(&t, true, kdelinux::kdelinux_runner());
    let t = Tree::new("not-in-backup-mirror");
    add(&t);
    let on = itself(&t, &[("sdk", "vdd"), ("sdl", "vde")]);
    for (i, d) in ["vdc", "vdf"].iter().enumerate() {
        on.disk(
            d,
            &format!("253:{}", 160 + i * 16),
            &vec![0u8; 200 * MIB],
            512,
        );
    }
    let out = ["--leave-out-disk", "sdk", "--leave-out-disk", "sdl"];
    for (system, sdl, offered) in [
        ("vdc", "vde", true),
        ("vdc", "vdf", true),
        ("vde", "vdf", false),
    ] {
        let args = in_place(&[("nvme0n1", system), ("sdk", "vdd"), ("sdl", sdl)]);
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{system}, {sdl}: {p:?}");
        assert_eq!(p[0].str_field("dev"), Some("md0"));
        assert_eq!(p[0].str_field("target"), Some("vdd"));
        let text = &p[0].text;
        assert_eq!(text.contains("--leave-out-disk"), offered, "{sdl}: {text}");
        assert_eq!(p[0].field("disks").is_some(), offered, "{sdl}");
        // As it is once they are left out.
        let left = problems(&v, &on, &in_place(&[("nvme0n1", system)]), &out);
        assert_eq!(left.is_empty(), offered, "{system}: {left:?}");
    }
}

/// The disk that holds them chosen for another old disk, the system's: to leave
/// sdk out wouldn't spare it, so only --accept-empty is named, and no `disks`.
#[test]
fn on_another_disks_target_leaving_the_disk_out_is_not_offered() {
    let two = |t: &Tree| {
        lvm_disk(t, &[("a", 8, ext4(0x44, "a")), ("b", 8, ext4(0x55, "b"))]);
    };
    let closed = |t: &Tree| {
        lvm_disk(t, &[]);
        let on = luks::sample::luks2(ID, "");
        let on = &on[..on.len().min(64 * MIB)];
        extra_of(t, "sdk", None, [LINUX, "ext4"], on);
    };
    let stacked = |t: &Tree| {
        lvm_disk(t, &[]);
        extra_of(t, "sdk", None, [LINUX, "ext4"], &member());
        array(t, "1.2", &["sdk2"], &on_md());
    };
    let one = |t: &Tree| vault(t, "luks");
    let adds: [(&str, &dyn Fn(&Tree)); 4] = [
        ("one", &one),
        ("two", &two),
        ("closed", &closed),
        ("stacked", &stacked),
    ];
    for (what, add) in adds {
        let t = kdelinux::kdelinux_tree(true);
        add(&t);
        let v = run(&t, true, kdelinux::kdelinux_runner());
        let on = in_place_of(add);
        for (args, offered) in [
            (in_place(&[("nvme0n1", "vdc"), ("sdk", "vdd")]), true),
            (in_place(&[("nvme0n1", "vdd"), ("sdk", "vdc")]), false),
        ] {
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{what}: {p:?}");
            assert_eq!(p[0].str_field("target"), Some("vdd"), "{what}");
            let text = &p[0].text;
            assert!(text.contains("--accept-empty "), "{what}: {text}");
            assert_eq!(text.contains("--leave-out-disk"), offered, "{what}: {text}");
            for k in ["disks", "os", "images"] {
                assert_eq!(p[0].field(k).is_some(), offered, "{what}: {k}");
            }
            let lvs = p[0].field("lvs").and_then(Value::as_array);
            for lv in lvs.into_iter().flatten() {
                assert_eq!(lv.get("disks").is_some(), offered, "{what}: {lv:?}");
            }
        }
    }
}

/// A data disk whose table load can't make, with nothing but a raw volume that
/// the backup has: no restore asks whether to leave it out, so neither the dump
/// nor load says that one does.
#[test]
fn a_raw_volumes_disk_with_a_table_load_cant_make_is_not_said_to_be_asked_about() {
    let t = kdelinux::kdelinux_tree(true);
    lvm_disk(&t, &[]);
    let mut v = run(&t, true, kdelinux::kdelinux_runner());
    let Some(Value::Arr(disks)) = v.at_mut(&["storage", "disks"]) else {
        panic!()
    };
    let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk"));
    let part = sdk.and_then(|d| d.at_mut(&["partitions", "0"])).unwrap();
    part.put("start_lba", 0u64);
    let stays = "the backup has something of it, so it can't be left out: ";
    let said = crate::load::unmakeable::dump_warnings(&v);
    let [(text, None)] = &said[..] else {
        panic!("{said:?}")
    };
    assert!(text.contains(stays), "{text}");
    let p = planned_on(&v, "nvme0n1").problems;
    let of_it: Vec<_> = p.iter().filter(|p| p.contains("sector 0")).collect();
    assert_eq!(of_it.len(), 1, "{p:?}");
    assert!(of_it[0].contains(stays), "{}", of_it[0]);
    assert!(!of_it[0].contains("--leave-out-disk"), "{}", of_it[0]);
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
