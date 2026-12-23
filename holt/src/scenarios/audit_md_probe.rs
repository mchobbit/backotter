// ---- audit 2026-12-14, group "md-probe": the setups next to its fixes ----
//
// probe-1, probe-2 and probe-3 (scenarios/audit_probe.rs) on the same
// Debian 13 BIOS machine: what each fix must leave as it was.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::{MIB, put, run};
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::Built;
use crate::load::{Stage, layout::Layout};
use crate::probe::{lvm, md};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

fn lines(b: &Built, stage: Stage) -> String {
    b.stage(stage).iter().map(|c| c.shell() + "\n").collect()
}

/// The disk entry NAME of dump V, to change.
fn disk_mut<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v.at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("no disk {name}"))
}

/// probe-1's machine: sdb's partition 1 at /srv, the whole of sdb once
/// formatted "OLDWHOLE" (STALE).
fn stale_whole(stale: bool) -> Value {
    let fstab = format!("UUID={} /srv ext4 defaults 0 2\n", uuid(0x33));
    let t = machine(
        "audit-mdp-stale",
        &fstab,
        "23 22 8:17 / /srv rw - ext4 /dev/sdb1 rw\n",
    );
    let mut img = mbr_disk(&ext4(0x33, "part"));
    if stale {
        img[1024..2048].copy_from_slice(&ext4(0x22, "OLDWHOLE")[1024..2048]);
    }
    t.disk("sdb", "8:16", &img, 512)
        .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &img);
    run(&t, true, FakeRunner::default())
}

/// Whether the plan makes a filesystem on the whole of sdb's target, sdr.
fn whole_mkfs(b: &Built) -> bool {
    b.stage(Stage::Format).iter().any(|c| {
        c.argv.iter().any(|a| a.starts_with("mk")) && c.argv.iter().any(|a| a == "/dev/sdr")
    })
}

/// The leftover is said, and the partition is still made.
#[test]
fn probe_1_the_leftover_is_noted() {
    let b = planned(&stale_whole(true));
    assert!(!whole_mkfs(&b));
    assert!(lines(&b, Stage::Format).contains("/dev/sdr1"));
    assert!(
        b.notes.iter().any(|n| n
            .starts_with("sdb: the ext4 \"OLDWHOLE\" signature on the whole disk is a leftover")),
        "{:?}",
        b.notes
    );
    // No note with no leftover.
    let b = planned(&stale_whole(false));
    assert!(
        !b.notes.iter().any(|n| n.contains("leftover")),
        "{:?}",
        b.notes
    );
}

/// The dump's warning for the leftover agrees with load (VM 2a, p1.1): it
/// isn't made, not "made anew, empty" (r2stacks-3's wording, which a
/// filesystem a restore does make keeps).
#[test]
fn probe_1_the_dump_warning_says_the_leftover_isnt_made() {
    let warned = |v: &Value| -> Vec<String> {
        v.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|w| w.starts_with("sdb holds ext4 \"OLDWHOLE\""))
            .map(str::to_string)
            .collect()
    };
    let v = stale_whole(true);
    let w = warned(&v);
    assert_eq!(
        w,
        [
            "sdb holds ext4 \"OLDWHOLE\" that nothing had mounted: no backup of files has what is on it, and a restore doesn't make it (bko-holt load takes a signature on the whole disk for a leftover under its partition table when nothing mounts the whole disk, and makes its partitions); if it holds data, mount it and dump and back up again, or back it up another way"
        ],
        "{:?}",
        v.get("warnings")
    );
    assert!(!w[0].contains("anew"), "{w:?}");
    assert!(!whole_mkfs(&planned(&v)));
    // An fstab line for the whole disk (noauto, so nothing mounted it):
    // load makes it, and the dump says so, as before.
    let fstab = format!(
        "UUID={} /srv ext4 defaults 0 2\n/dev/sdb /old ext4 noauto 0 0\n",
        uuid(0x33)
    );
    let t = machine(
        "audit-mdp-stale-named",
        &fstab,
        "23 22 8:17 / /srv rw - ext4 /dev/sdb1 rw\n",
    );
    let mut img = mbr_disk(&ext4(0x33, "part"));
    img[1024..2048].copy_from_slice(&ext4(0x22, "OLDWHOLE")[1024..2048]);
    t.disk("sdb", "8:16", &img, 512)
        .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &img);
    let v = run(&t, true, FakeRunner::default());
    let w = warned(&v);
    assert!(
        w.len() == 1
            && w[0].contains(" (fstab's line for /old, noauto): ")
            && w[0].contains("and a restore makes it anew, empty;"),
        "{:?}",
        v.get("warnings")
    );
    assert!(whole_mkfs(&planned(&v)));
}

/// What the dump says the whole disk is used for keeps its content made, as
/// before; so does a disk whose table has no partitions (a FAT on the whole
/// disk reads as one), and a GPT disk is never probed whole.
#[test]
fn probe_1_a_whole_disk_something_names_is_still_made() {
    for (list, key) in [
        ("mounts", "device"),
        ("backup_sources", "device"),
        ("fstab", "resolves_to"),
    ] {
        let mut v = stale_whole(true);
        let entry = v
            .at_mut(&["storage", list])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|e| {
                e.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|d| d == "sdb1")
            })
            .unwrap_or_else(|| panic!("no {list} entry for sdb1"));
        *entry.get_mut(key).unwrap() = Value::from("sdb");
        let b = planned(&v);
        assert!(whole_mkfs(&b), "{list}: {}", lines(&b, Stage::Format));
        assert!(!b.notes.iter().any(|n| n.contains("leftover")), "{list}");
    }
    // A table with no partitions.
    let mut v = stale_whole(true);
    if let Value::Obj(o) = disk_mut(&mut v, "sdb") {
        for (k, x) in o.iter_mut() {
            if k == "partitions" {
                *x = Value::Arr(vec![]);
            }
        }
    }
    let l = Layout::from_json(v.clone()).unwrap();
    assert!(l.disk("sdb").unwrap().parts.is_empty());
    assert!(whole_mkfs(&planned(&v)));
}

/// probe-2's array, partitioned, with md0p1 at /data when MOUNTED, else
/// in neither fstab nor the mounts.
fn partitioned_md(mounted: bool) -> Value {
    partitioned_md_at(mounted.then_some("defaults"), mounted)
}

/// probe-2's array, partitioned: md0p1 in fstab at /data with OPTIONS
/// (None: no line), and mounted there when MOUNTED.
fn partitioned_md_at(options: Option<&str>, mounted: bool) -> Value {
    run(
        &partitioned_md_tree(options, mounted),
        true,
        FakeRunner::default(),
    )
}

/// `partitioned_md_at`'s machine.
fn partitioned_md_tree(options: Option<&str>, mounted: bool) -> Tree {
    let fstab = options
        .map(|o| format!("/dev/md0p1 /data ext4 {o} 0 2\n"))
        .unwrap_or_default();
    let mounts = if mounted {
        "23 22 259:0 / /data rw - ext4 /dev/md0p1 rw\n"
    } else {
        ""
    };
    let t = machine("audit-mdp-md", &fstab, mounts);
    for (n, d, i) in [("sdb", "8:16", 0u16), ("sdc", "8:32", 1)] {
        let m = md::sample::v1(73 * MIB, 4096, "deb13:0", 1, u32::from(i), i);
        t.disk(n, d, &m, 512)
            .file(&format!("/sys/block/{n}/holders/md0"), "");
    }
    let array = mbr_disk(&ext4(0x44, "data"));
    t.disk("md0", "9:0", &array, 512)
        .file("/sys/block/md0/slaves/sdb", "")
        .file("/sys/block/md0/slaves/sdc", "")
        .file("/sys/block/md0/md/level", "raid1\n")
        .file("/sys/block/md0/md/raid_disks", "2\n")
        .file("/sys/block/md0/md/metadata_version", "1.2\n")
        .file("/sys/block/md0/md/array_state", "clean\n")
        .file("/sys/block/md0/md/dev-sdb/slot", "0\n")
        .file("/sys/block/md0/md/dev-sdc/slot", "1\n")
        .partition("md0", "md0p1", "259:0", 1, START, SECTORS, &array);
    t
}

/// The refusal names the partition and where it is mounted.
#[test]
fn probe_2_a_used_md_partition_is_refused_by_name() {
    let b = planned(&partitioned_md(true));
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("md array md0 has a partition table")
                && p.contains("md0p1 (ext4, /data)")),
        "{:?}",
        b.problems
    );
}

/// A partition of the array that nothing uses isn't in the backup: the
/// restore goes on as before, and a note says it won't come back.
#[test]
fn probe_2_an_unused_md_partition_is_a_note() {
    let v = partitioned_md(false);
    let b = planned(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("md array md0 has a partition table")
                && n.contains("md0p1 (ext4)")),
        "{:?}",
        b.notes
    );
    assert!(lines(&b, Stage::Assemble).contains("mdadm --create"));
}

/// Audit b3 probe-2-nofail: md0p1 used only by fstab lines with nofail or
/// noauto, a mount or the backup.  The restored system boots without it,
/// as it did before the refusal (origin/main: load 0, booted, the files
/// at /data on /): a WARNING note, and the array is still made.  A line the
/// boot waits for stays refused (`probe_2_a_used_md_partition_is_refused_by_name`).
#[test]
fn probe_2_a_partition_the_boot_does_without_is_a_warning() {
    for (opts, mounted) in [
        (Some("defaults,nofail"), true),
        (Some("defaults,noauto"), false),
        (Some("noauto,x-systemd.automount"), false),
        (None, true),
    ] {
        let b = planned(&partitioned_md_at(opts, mounted));
        let what = format!("{opts:?} mounted {mounted}");
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let at = if opts.is_some() { "md0p1 (ext4, /data)" } else { "md0p1 (ext4)" };
        assert!(
            b.notes.iter().any(|n| n
                .starts_with("WARNING: md array md0 has a partition table, and its partitions")
                && n.contains(at)
                && n.contains("restored into the filesystem above")),
            "{what}: {:?}",
            b.notes
        );
        assert!(lines(&b, Stage::Assemble).contains("mdadm --create"), "{what}");
    }
    // nofail on one line, the boot waiting on another: refused.
    let b = planned(&partitioned_md_at(
        Some("defaults,nofail 0 2\n/dev/md0p1 /srv ext4 defaults"),
        true,
    ));
    assert!(
        b.problems.iter().any(|p| p.starts_with("md array md0 has a partition table")),
        "{:?}",
        b.problems
    );
}

/// Audit b5 mount-unit-warning-wording: md0p1 mounted at /data by an
/// enabled systemd data.mount, no fstab line, reads in the dump as a hand
/// mount does (the dump reads no .mount units).  The restored unit does
/// mount it at boot: it waited 90 s for the device, and one
/// local-fs.target requires stopped the boot in emergency mode, on
/// origin/main as on the fix.  The WARNING said "nothing mounts them at
/// boot"; it now says what holds, and what such a unit does.  The plan is
/// as before: no problem, the array made.
#[test]
fn audit_b5_the_md_partition_warning_names_a_mount_unit() {
    for (opts, mounted) in [(None, true), (Some("defaults,nofail"), true)] {
        let b = planned(&partitioned_md_at(opts, mounted));
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let w: Vec<&str> = b
            .notes
            .iter()
            .map(String::as_str)
            .filter(|n| n.starts_with("WARNING: md array md0 has a partition table"))
            .collect();
        assert_eq!(w.len(), 1, "{:?}", b.notes);
        let w = w[0];
        assert!(!w.contains("nothing mounts them at boot"), "{w}");
        assert!(
            w.contains("no fstab line the boot waits for names them (theirs, if any, are nofail or noauto)")
                && w.contains("such as a systemd .mount unit, finds no device")
                && w.contains("90 s")
                && w.contains("emergency mode if local-fs.target requires that unit"),
            "{w}"
        );
        assert!(lines(&b, Stage::Assemble).contains("mdadm --create"));
    }
}

/// The dump's word on an unmounted md partition matches load's: a restore
/// doesn't make it (it said "makes it anew, empty", and load refused).
#[test]
fn probe_2_the_dump_says_an_md_partition_isnt_made() {
    let v = partitioned_md_at(Some("defaults,noauto"), false);
    let w: Vec<&str> = v
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|w| w.starts_with("md0p1 holds ext4"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", v.get("warnings"));
    assert!(
        w[0].contains("a restore doesn't make it (bko-holt load makes no partitions inside an md array)")
            && !w[0].contains("anew"),
        "{}",
        w[0]
    );
}

/// The dump marks an md partition's warning as load's refusal exactly when
/// load refuses it: a line of fstab that the boot waits for, no option
/// answering it; also where nothing was recognised on it, which
/// --accept-empty doesn't answer there.
#[test]
fn probe_2_the_dump_marks_an_md_partition_as_load_does() {
    for (opts, mounted) in [
        (Some("defaults"), false),
        (Some("defaults"), true),
        (Some("defaults,noauto"), false),
        (
            Some("defaults,nofail 0 2\n/dev/md0p1 /srv ext4 defaults"),
            false,
        ),
        (Some("defaults,nofail"), false),
    ] {
        let v = partitioned_md_at(opts, mounted);
        let refused = !planned(&v).problems.is_empty();
        let r = super::refusals(&v);
        assert_eq!(!r.is_empty(), refused, "{opts:?}: {r:?}");
        assert!(
            r.iter()
                .all(|(t, a)| t.starts_with("md array md0 has a partition table")
                    && t.contains("its partitions md0p1 are in use")
                    && t.contains("or give their fstab lines nofail")
                    && a.is_none())
        );
    }
    for (opts, mounted) in [
        (Some("defaults"), true),
        (Some("defaults"), false),
        (Some("defaults,nofail"), true),
        (Some("noauto"), true),
        (None, true),
    ] {
        let mut v = partitioned_md_at(opts, mounted);
        *v.at_mut(&["storage", "md_arrays", "0", "partitions", "0", "content"])
            .unwrap() = Value::Null;
        let what = format!("{opts:?} mounted {mounted}");
        let refused = planned(&v)
            .problems
            .iter()
            .any(|p| p.starts_with("md array md0 has a partition table"));
        let w = crate::load::unrecognised::dump_warnings(&v);
        let n = crate::load::unrecognised::dump_notes(&v);
        assert_eq!(
            (w.len(), n.len()),
            if refused { (1, 0) } else { (0, 1) },
            "{what}"
        );
        assert_eq!(refused, opts == Some("defaults"), "{what}");
        assert!(
            w.iter()
                .all(|(t, a)| a.is_none() && !t.contains("--accept-empty")),
            "{w:?}"
        );
        assert!(
            n.iter().all(|t| t.contains("a restore doesn't make it")),
            "{n:?}"
        );
    }
}

/// Firmware RAID is refused whole, so the md text, whose way out (what they
/// hold on the array itself) wouldn't do there, isn't said.  A dump not
/// made as root isn't read by load at all: no note says what a restore does.
#[test]
fn probe_2_the_md_texts_say_nothing_untrue() {
    use crate::load::unrecognised::{dump_notes, dump_warnings};
    let mut v = partitioned_md_at(Some("defaults"), false);
    assert_eq!(dump_warnings(&v).len(), 1);
    *v.at_mut(&["storage", "md_arrays", "0", "md", "metadata_version"])
        .unwrap() = Value::from("external:/md127/0");
    assert!(
        planned(&v)
            .problems
            .iter()
            .any(|p| p.contains("firmware RAID")),
        "still refused"
    );
    assert_eq!(dump_warnings(&v), []);
    let mut v = partitioned_md_at(Some("defaults"), false);
    *v.at_mut(&["storage", "md_arrays", "0", "partitions", "0", "content"])
        .unwrap() = Value::Null;
    *v.at_mut(&["privileged"]).unwrap() = Value::from(false);
    assert_eq!(dump_notes(&v), Vec::<String>::new());
}

/// So too where no fstab line is what needs a partition: md0p2 is the PV
/// of a group whose LV is mounted (a BIOS machine's / on LVM on a
/// partitioned array), with md0p1 (/boot there) beside it.  nofail, which
/// answers md0p1's line, doesn't answer the PV, so it isn't named.
#[test]
fn probe_2_the_dump_marks_a_stack_on_an_md_partition() {
    let marks = |v: &Value| -> Vec<String> {
        super::refusals(v)
            .into_iter()
            .filter(|(t, _)| t.starts_with("md array "))
            .map(|(t, a)| {
                assert_eq!(a, None, "{t}");
                t
            })
            .collect()
    };
    for (opts, used) in [
        (Some("defaults"), "md0p1, md0p2"),
        (Some("defaults,nofail"), "md0p2"),
        (None, "md0p2"),
    ] {
        let t = partitioned_md_tree(opts, opts == Some("defaults"));
        let mut array = mbr_disk(&ext4(0x44, "data"));
        array.resize(80 * MIB, 0);
        let at = START + SECTORS;
        super::mbr_entry(&mut array[..512], 1, 0, 0x8e, at as u32, 8192);
        put(
            &mut array,
            at as usize,
            &lvm::sample::pv_with(512, 1 << 20, lvm::sample::METADATA),
        );
        let vgid = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
        t.disk("md0", "9:0", &array, 512)
            .partition("md0", "md0p2", "259:1", 2, at, 8192, &array)
            .file("/sys/block/md0/md0p2/holders/dm-0", "")
            .disk("dm-0", "253:0", &ext4(0x55, "lv"), 512)
            .file("/sys/block/dm-0/dm/name", "vg0-root\n")
            .file(
                "/sys/block/dm-0/dm/uuid",
                format!("LVM-{vgid}r00t00aaaabbbbccccddddeeeeffffff\n"),
            )
            .file("/sys/block/dm-0/slaves/md0p2", "");
        let v = run(&t, true, FakeRunner::default());
        let p = planned(&v).problems;
        assert!(
            p.iter()
                .any(|p| p.starts_with("md array md0 has a partition table")
                    && p.contains("md0p2 (LVM2_member)")),
            "{opts:?}: {p:?}"
        );
        let m = marks(&v);
        assert!(
            m.len() == 1
                && m[0].contains(&format!("its partitions {used} are in use"))
                && !m[0].contains("nofail"),
            "{opts:?}: {m:?}"
        );
    }
    // What else makes load refuse md0p1, or not, with no fstab line for it:
    // a container crypttab opens or that is open, a member of another array;
    // not what crypttab makes afresh at each boot.
    let json = |x: &str| crate::json::parse(x).unwrap();
    for (list, entry, refused) in [
        (
            "crypttab",
            r#"{"name": "c", "resolves_to": "md0p1", "key_file": null, "options": ["luks"]}"#,
            true,
        ),
        (
            "crypttab",
            r#"{"name": "c", "resolves_to": "md0p1", "key_file": "/dev/urandom", "options": ["swap"]}"#,
            false,
        ),
        (
            "dm_devices",
            r#"{"name": "dm-9", "slaves": ["md0p1"], "dm": {"target": "linear", "dm_name": "c"}}"#,
            true,
        ),
        (
            "md_arrays",
            r#"{"name": "md9", "md": {"level": "raid1", "raid_disks": 1, "members": [{"device": "md0p1", "slot": "0"}]}, "partitions": []}"#,
            true,
        ),
    ] {
        let mut v = partitioned_md_at(None, false);
        match v.at_mut(&["storage", list]) {
            Some(Value::Arr(a)) => a.push(json(entry)),
            _ => v
                .at_mut(&["storage"])
                .unwrap()
                .put(list, Value::Arr(vec![json(entry)])),
        }
        let p = planned(&v).problems;
        assert_eq!(
            p.iter()
                .any(|p| p.starts_with("md array md0 has a partition table")),
            refused,
            "{entry}: {p:?}"
        );
        let w: Vec<_> = crate::load::unrecognised::dump_warnings(&v)
            .into_iter()
            .filter(|(t, _)| t.starts_with("md array md0 "))
            .collect();
        assert_eq!(w.len(), usize::from(refused), "{entry}: {w:?}");
        assert!(
            w.iter().all(|(t, a)| a.is_none() && !t.contains("nofail")),
            "{w:?}"
        );
    }
}

/// probe-3's ReiserFS on the whole of sdb at /data: fstab's OPTIONS, and
/// whether it is MOUNTED; SECTOR0 written over its first sector.
fn whole_reiserfs(options: &str, mounted: bool, sector0: Option<&[u8]>) -> Value {
    let t = machine(
        "audit-mdp-whole",
        &format!("/dev/sdb /data reiserfs {options} 0 2\n"),
        if mounted {
            "23 22 8:16 / /data rw - reiserfs /dev/sdb rw\n"
        } else {
            ""
        },
    );
    let mut img = vec![0u8; MIB];
    img[65536 + 52..65536 + 61].copy_from_slice(b"ReIsEr2Fs");
    if let Some(b) = sector0 {
        put(&mut img, 0, b);
    }
    t.disk("sdb", "8:16", &img, 512);
    run(&t, true, FakeRunner::default())
}

fn refused(b: &Built) -> bool {
    b.coded_problems()
        .0
        .iter()
        .any(|p| p.code == ProblemCode::FsUnrecognised)
}

/// A loader's code in the whole disk's first sector (it ends in 55AA, so it
/// reads as an MBR table with no partitions) doesn't hide it either.
#[test]
fn probe_3_a_whole_disk_with_code_in_sector_0_is_refused() {
    let mut s0 = vec![0u8; 512];
    s0[..440].copy_from_slice(&crate::bootcode::samples::grub2_boot_img(1)[..440]);
    s0[510] = 0x55;
    s0[511] = 0xaa;
    let v = whole_reiserfs("defaults", true, Some(&s0));
    let d = v
        .at(&["storage", "disks"])
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some("sdb"))
        .unwrap();
    assert!(
        d.get("partition_table").is_some_and(|t| !t.is_null()),
        "{}",
        d.compact()
    );
    assert!(refused(&planned(&v)));
}

/// A nofail line for a whole disk nothing mounted (a removable drive): boot
/// goes on without it, so it isn't named, as a noauto one isn't.  Mounted,
/// it is.
#[test]
fn probe_3_a_nofail_whole_disk_is_named_only_when_mounted() {
    let v = whole_reiserfs("defaults,nofail", false, None);
    let b = planned(&v);
    assert!(!refused(&b), "{:?}", b.problems);
    assert!(
        !v.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|w| w.as_str().is_some_and(|w| w.starts_with("sdb: "))),
        "{:?}",
        v.get("warnings").map(Value::compact)
    );
    assert!(refused(&planned(&whole_reiserfs(
        "defaults,nofail",
        true,
        None
    ))));
    // Not mounted, with no nofail: its fstab line would fail at boot.
    assert!(refused(&planned(&whole_reiserfs("defaults", false, None))));
}

/// The dump reads no filesystem on a whole GPT disk: one mounted from it all
/// the same would fail to mount once the disks were wiped, so it is refused
/// too, for that reason (scenarios/wholedisk.rs).
#[test]
fn probe_3_a_whole_gpt_disk_is_refused_for_its_table() {
    let mut v = whole_reiserfs("defaults", true, None);
    if let Value::Obj(o) = disk_mut(&mut v, "sdb") {
        o.retain(|(k, _)| k != "partition_table");
        o.push((
            "partition_table".into(),
            crate::json::parse(r#"{"type": "gpt"}"#).unwrap(),
        ));
    }
    let b = planned(&v);
    assert!(refused(&b));
    assert!(b.problems.iter().any(|p| p.contains("it has a GPT, an older one's remains")));
}
