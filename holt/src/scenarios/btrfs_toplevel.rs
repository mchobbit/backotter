//! / on the btrfs top level itself (docs/design/steamos.md, S3), read-only and compressed.

use super::{bios_btrfs, plan_text, run, s, set_at, u};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// `bios_btrfs`'s Debian with / on the btrfs top level itself (subvolid=5,
/// no subvolumes), made read-only as SteamOS's `holo-readonly enable`
/// does, and compressed with zstd by a mount fstab doesn't give
/// (docs/design/steamos.md, S3): FSTAB_OPTS is fstab's for /.
fn btrfs_top_level(fstab_opts: &str) -> (Tree, FakeRunner) {
    let t = bios_btrfs();
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let fs = format!("/sys/fs/btrfs/{root_uuid}");
    t.file("/proc/self/mountinfo", "26 1 0:25 / / ro,relatime shared:1 - btrfs /dev/vda6 ro,compress-force=zstd:3,space_cache=v2,subvolid=5,subvol=/\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n28 26 0:5 / /dev rw - devtmpfs udev rw\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-6.12.48+deb13-amd64 root=UUID={root_uuid} ro quiet\n"))
        .file("/etc/fstab", format!("UUID={root_uuid} / btrfs {fstab_opts} 0 0\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID={swap_uuid} none swap sw 0 0\n"))
        .file(&format!("{fs}/features/compress_zstd"), "0\n")
        .file(&format!("{fs}/features/no_holes"), "0\n")
        .dir(&format!("{fs}/allocation/data/single"))
        .dir(&format!("{fs}/allocation/metadata/dup"))
        .dir(&format!("{fs}/allocation/system/dup"));
    let r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", "")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=true\n")
        .with("btrfs property get -t i /", "")
        .with("du -sxb /", "7340032\t/\n");
    (t, r)
}

fn btrfs_top_level_plan(v: &Value) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// `btrfs subvolume list` failed: load makes the subvolumes the mounts name,
/// but refuses a default one that no list has, and the dump marks that.
#[test]
fn btrfs_unlisted_default_subvolume_is_marked() {
    let t = bios_btrfs();
    for (default, refused) in [
        ("ID 256 gen 99 top level 5 path @rootfs\n", true),
        ("ID 5 (FS_TREE)\n", false),
    ] {
        let mut r = super::bios_btrfs_runner();
        r.answers
            .retain(|k, _| !k.starts_with("btrfs subvolume list"));
        let r = r.with("btrfs subvolume get-default /", default);
        let v = run(&t, true, r);
        assert!(
            super::warning_texts(&v)
                .iter()
                .any(|w| w.contains("`btrfs subvolume list /` failed")),
            "{default}"
        );
        let marks = super::refusals(&v);
        assert_eq!(marks.len(), usize::from(refused), "{default}: {marks:?}");
        assert!(marks.iter().all(|(_, a)| a.is_none()));
        let p = btrfs_top_level_plan(&v).problems;
        assert_eq!(
            p.iter().any(|x| x.contains("isn't in its subvolume list")),
            refused,
            "{default}: {p:?}"
        );
    }
}

/// A read-only btrfs top level (docs/design/steamos.md, S3), on a system
/// that isn't SteamOS: dump records subvolume 5's ro, its properties and
/// what its files take uncompressed; load sets ro back as the boot stage's
/// very last write, and, with nothing in fstab or a property saying how the
/// filesystem got its zstd, writes it through compress-force=zstd.
#[test]
fn btrfs_read_only_top_level() {
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let (t, r) = btrfs_top_level("defaults");
    let v = run(&t, true, r);
    let b = v.at(&["storage", "btrfs", "0"]).unwrap();
    assert_eq!(b.at(&["top_level", "readonly"]), Some(&Value::Bool(true)));
    assert_eq!(s(b, &["top_level", "properties", "ro"]), "true");
    assert_eq!(u(b, &["top_level", "uncompressed_bytes"]), 7_340_032);
    let built = btrfs_top_level_plan(&v);
    assert!(built.problems.is_empty(), "{:?}", built.problems);
    let text = plan_text(&built);
    assert!(
        text.contains("mount -t btrfs -o compress-force=zstd /dev/vdb6 /mnt/bko-target\n"),
        "{text}"
    );
    let boot: Vec<String> = built
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    let top = format!("{RUN_DIR}/btrfs/{root_uuid}");
    let n = boot.len();
    assert_eq!(
        boot[n - 4..],
        [
            format!("mkdir -p {top}\n"),
            format!("mount -t btrfs -o subvolid=5 /dev/vdb6 {top}\n"),
            format!(
                "# the top level (subvolume 5) read-only, as the source's was\nbtrfs property set -ts {top} ro true\n"
            ),
            format!("umount {top}\n"),
        ],
        "{boot:?}"
    );
    assert!(boot[n - 5].contains("atimes"), "{}", boot[n - 5]);

    // fstab compresses: its options as they are, and ro still set.
    let (t, r) = btrfs_top_level("defaults,compress=zstd:1");
    let v = run(&t, true, r);
    let built = btrfs_top_level_plan(&v);
    let text = plan_text(&built);
    assert!(!text.contains("compress-force"), "{text}");
    assert!(
        text.contains("mount -t btrfs -o compress=zstd:1 /dev/vdb6 /mnt/bko-target\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "btrfs property set -ts {RUN_DIR}/btrfs/{root_uuid} ro true\n"
        )),
        "{text}"
    );

    // A writable top level (dev mode): no ro line at all.
    let (t, r) = btrfs_top_level("defaults");
    let r = r.with("btrfs property get -t s /", "ro=false\n");
    let v = run(&t, true, r);
    assert_eq!(
        v.at(&["storage", "btrfs", "0", "top_level", "readonly"]),
        Some(&Value::Bool(false))
    );
    let text = plan_text(&btrfs_top_level_plan(&v));
    assert!(!text.contains("ro true"), "{text}");
    assert!(!text.contains("subvolid=5"), "{text}");
}

/// The doesn't-fit plan problem (S3): a top level whose files take more
/// uncompressed than the filesystem holds, where the restore wouldn't
/// compress them; at the source's ratio (compress-force=zstd) they fit.
#[test]
fn btrfs_top_level_that_cant_fit() {
    let (t, r) = btrfs_top_level("defaults");
    let mut v = run(&t, true, r.with("du -sxb /", "10737418240\t/\n"));
    // Forced to zstd: the source's bytes_used, which fits.
    assert!(btrfs_top_level_plan(&v).problems.is_empty());
    // No zstd anywhere: uncompressed, 10 GiB into 35 MiB.
    let Some(Value::Arr(fss)) = v.at_mut(&["storage", "btrfs"]) else {
        panic!("no storage.btrfs")
    };
    set_at(&mut fss[0], &["features"], Value::Arr(vec![]));
    let p = btrfs_top_level_plan(&v).problems;
    assert!(
        p.iter().any(|x| x.starts_with("btrfs b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf: its top level's files take 10 GiB uncompressed, and nothing would compress them, more than its ")),
        "{p:?}"
    );
}

/// `bios_btrfs` whose fstab names no subvolume for / though @rootfs is
/// mounted there, as openSUSE has it; quotas on; FEATURE in its superblock;
/// the runner's answers without those that start with one of FAIL.
fn failing_tools(feature: &str, fail: &[&str]) -> Value {
    let t = bios_btrfs();
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let fs = format!("/sys/fs/btrfs/{root_uuid}");
    t.file("/etc/fstab", format!("UUID={root_uuid} / btrfs defaults 0 0\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID={swap_uuid} none swap sw 0 0\n"))
        .file(&format!("{fs}/features/{feature}"), "0\n")
        .dir(&format!("{fs}/qgroups"));
    let mut r = super::bios_btrfs_runner()
        .with("btrfs subvolume get-default /", "ID 256 gen 99 top level 5 path @rootfs\n")
        .with("btrfs qgroup show -p -r -e --raw /", "qgroupid rfer excl max_rfer max_excl parent\n-------- ---- ---- -------- -------- ------\n0/256 16384 16384 1048576 none ---\n");
    r.answers
        .retain(|k, _| !fail.iter().any(|f| k.starts_with(f)));
    run(&t, true, r)
}

fn first_subvolume(v: &mut Value) -> &mut Value {
    let fs = v
        .at_mut(&["storage", "btrfs"])
        .and_then(Value::as_array_mut)
        .unwrap();
    let subs = fs[0].get_mut("subvolumes").and_then(Value::as_array_mut);
    &mut subs.unwrap()[0]
}

/// Each btrfs query that fails (audit gap-silent-dump-3) leaves a warning and
/// a mark, not "none"; load goes on, says what it couldn't bring back, and
/// takes the default subvolume from what was mounted (the user, 2026-12-22).
#[test]
fn btrfs_queries_that_fail() {
    let warnings = |v: &Value| v.get("warnings").map(Value::compact).unwrap_or_default();
    let unread = |b: &crate::load::commands::Built| -> Vec<String> {
        b.notes
            .iter()
            .filter(|n| n.contains("the dump couldn't read"))
            .cloned()
            .collect()
    };
    let set_default = |b: &crate::load::commands::Built| {
        plan_text(b)
            .lines()
            .filter(|l| l.starts_with("btrfs subvolume set-default"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let fs = |v: &Value| v.at(&["storage", "btrfs", "0"]).unwrap().clone();

    // All answer: no warning, no mark, no note.
    let good = failing_tools("default_subvol", &[]);
    assert_eq!(warnings(&good), "[]");
    assert!(!good.compact().contains("compression_unread"));
    let g = btrfs_top_level_plan(&good);
    assert!(g.problems.is_empty(), "{:?}", g.problems);
    assert!(unread(&g).is_empty(), "{:?}", unread(&g));
    assert_eq!(set_default(&g).len(), 1);
    assert!(plan_text(&g).contains("btrfs qgroup limit 1048576 0/256"));

    // The default subvolume: the one mounted at /, the same plan but a note.
    let v = failing_tools("default_subvol", &["btrfs subvolume get-default"]);
    assert_eq!(fs(&v).get("default_subvolume"), Some(&Value::Null));
    let w = warnings(&v);
    assert!(
        w.contains("get-default /` failed: its default subvolume isn't recorded"),
        "{w}"
    );
    let b = btrfs_top_level_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(set_default(&b), set_default(&g));
    let n = unread(&b);
    assert!(
        n.len() == 1 && n[0].contains("taken is @rootfs, which the source had mounted"),
        "{n:?}"
    );
    for st in crate::load::Stage::ALL {
        let text = |b: &crate::load::commands::Built| -> String {
            b.stage(st)
                .iter()
                .map(crate::load::commands::Cmd::shell)
                .collect()
        };
        assert_eq!(text(&b), text(&g), "{st:?}");
    }
    // Not in the dump's list: refused.
    let mut lost = v.clone();
    first_subvolume(&mut lost).put("path", "<FS_TREE>/@other");
    let p = btrfs_top_level_plan(&lost).problems;
    assert!(
        p.iter()
            .any(|p| p.contains("couldn't read its default subvolume, which fstab mounts at /")),
        "{p:?}"
    );
    // The dump says so itself, where the list failed too; only then.
    let refused = |v: &Value| v.get("restore_refused").map(Value::compact);
    assert_eq!((refused(&good), refused(&v)), (None, None));
    let both = failing_tools(
        "default_subvol",
        &["btrfs subvolume get-default", "btrfs subvolume list"],
    );
    let r = refused(&both).unwrap_or_default();
    assert!(
        r.contains("its default subvolume, which fstab mounts at /, couldn't be read")
            && r.contains("bko-holt load refuses this layout"),
        "{r}"
    );
    let p = btrfs_top_level_plan(&both).problems;
    assert!(
        p.iter()
            .any(|p| p.contains("couldn't read its default subvolume")),
        "{p:?}"
    );
    // Without the feature it is the top level: nothing is assumed.
    let v = failing_tools("no_holes", &["btrfs subvolume get-default"]);
    let b = btrfs_top_level_plan(&v);
    assert!(unread(&b).is_empty(), "{:?}", unread(&b));
    assert!(set_default(&b).is_empty());

    // Quota groups and limits.
    let v = failing_tools("default_subvol", &["btrfs qgroup"]);
    let w = warnings(&v);
    assert!(
        w.contains("failed: its quota groups and limits aren't recorded"),
        "{w}"
    );
    let b = btrfs_top_level_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let n = unread(&b);
    assert!(
        n.len() == 1 && n[0].contains("quota groups and limits"),
        "{n:?}"
    );
    let text = plan_text(&b);
    assert!(
        text.contains("btrfs quota enable") && !text.contains("btrfs qgroup limit"),
        "{text}"
    );

    // The read-only flag: from the property when the list fails, unknown
    // when both do.
    let v = failing_tools("default_subvol", &["btrfs subvolume list -a -r"]);
    assert_eq!(
        fs(&v).at(&["subvolumes", "0", "readonly"]),
        Some(&Value::Bool(false))
    );
    assert_eq!(warnings(&v), "[]");
    let v = failing_tools(
        "default_subvol",
        &["btrfs subvolume list -a -r", "btrfs property get"],
    );
    assert_eq!(
        fs(&v).at(&["subvolumes", "0", "readonly"]),
        Some(&Value::Null)
    );
    let w = warnings(&v);
    assert!(
        w.contains("whether @rootfs is read-only isn't recorded")
            && w.contains("the compression property of @rootfs isn't recorded"),
        "{w}"
    );
    let b = btrfs_top_level_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let n = unread(&b);
    assert!(
        n.len() == 2
            && n[0].contains("whether @rootfs was read-only: restored writable")
            && n[1].contains("the compression property of @rootfs"),
        "{n:?}"
    );

    // An older dump said "writable" beside the property that says it isn't.
    let mut old = good;
    for (k, x) in [
        ("readonly", Value::Bool(false)),
        (
            "properties",
            crate::json::parse(r#"{"ro": "true"}"#).unwrap(),
        ),
    ] {
        first_subvolume(&mut old).put(k, x);
    }
    assert!(plan_text(&btrfs_top_level_plan(&old)).contains("/@rootfs ro true\n"));
    // Not where the list answered, which says another is: its word counts.
    let subs = old
        .at_mut(&["storage", "btrfs", "0", "subvolumes"])
        .and_then(Value::as_array_mut)
        .unwrap();
    let mut snap = subs[0].clone();
    snap.put("id", 257u64);
    snap.put("path", "<FS_TREE>/@rootfs/snap");
    snap.put("readonly", true);
    subs.push(snap);
    let text = plan_text(&btrfs_top_level_plan(&old));
    assert!(
        text.contains("/@rootfs/snap ro true\n") && !text.contains("/@rootfs ro true\n"),
        "{text}"
    );
}

/// A nested subvolume another file system is mounted on, or over a directory
/// above it, is like one no mount reaches: no query there, no warning, no
/// note.  One reached by another mount too is read there; one that nothing
/// covers and whose query fails is still marked.
#[test]
fn btrfs_subvolumes_under_another_mount() {
    let dump = |mounts: &str| {
        let t = bios_btrfs();
        let info = std::fs::read_to_string(t.root().join("proc/self/mountinfo")).unwrap();
        t.file("/proc/self/mountinfo", format!("{info}{mounts}"))
            .dir("/tmp")
            .dir("/var/tmp/x")
            .dir("/srv")
            .dir("/mnt/top/@rootfs/tmp");
        let subs: String = [(256, 5, "@rootfs"), (257, 256, "@rootfs/tmp"), (258, 256, "@rootfs/var/tmp/x"), (259, 256, "@rootfs/srv")]
            .iter()
            .map(|(id, up, path)| format!("ID {id} gen 99 parent {up} top level {up} parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000{id} path {path}\n"))
            .collect();
        let r = super::bios_btrfs_runner()
            .with("btrfs subvolume list -a -p -u -q /", &subs)
            .with("btrfs property get -t s /mnt/top", "ro=false\n")
            .with("btrfs property get -t i /mnt/top", "")
            .with(
                "btrfs property get -t i /mnt/top/@rootfs/tmp",
                "compression=lzo\n",
            )
            // What covers it is a btrfs of its own.
            .with("btrfs property get -t i /var/tmp/x", "compression=zlib\n");
        run(&t, true, r)
    };
    let sub = |v: &Value, i: &str, k: &str| {
        v.at(&["storage", "btrfs", "0", "subvolumes", i, k])
            .cloned()
    };
    let said = |v: &Value| -> Vec<String> {
        v.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_string))
            .filter(|w| w.contains("property"))
            .collect()
    };
    let over = "30 26 0:30 / /tmp rw - tmpfs tmpfs rw\n31 26 0:31 / /var/tmp rw - btrfs /dev/vdb rw,subvolid=5,subvol=/\n";
    let v = dump(over);
    for i in ["1", "2"] {
        assert_eq!(sub(&v, i, "properties"), Some(Value::Null), "{i}");
        assert_eq!(sub(&v, i, "readonly"), Some(Value::Bool(false)), "{i}");
        assert_eq!(sub(&v, i, "compression_unread"), None, "{i}");
    }
    assert_eq!(sub(&v, "3", "compression_unread"), Some(Value::Bool(true)));
    let w = said(&v);
    assert!(
        w.len() == 1 && w[0].contains("the compression property of @rootfs/srv isn't recorded"),
        "{w:?}"
    );
    let notes: Vec<String> = btrfs_top_level_plan(&v)
        .notes
        .into_iter()
        .filter(|n| n.contains("the dump couldn't read"))
        .collect();
    assert!(
        notes.len() == 1 && notes[0].contains("the compression property of @rootfs/srv:"),
        "{notes:?}"
    );

    // A directory bound onto itself shows the same files, but for what is
    // mounted on it there; another directory bound there doesn't.
    let bind = "34 26 0:25 /@rootfs/var/tmp /var/tmp rw - btrfs /dev/vda6 rw,subvolid=256,subvol=/@rootfs\n";
    for (mounts, seen) in [
        (bind.to_string(), true),
        (
            format!("{bind}35 34 0:35 / /var/tmp rw - tmpfs tmpfs rw\n"),
            false,
        ),
        (
            format!("{bind}35 34 0:35 / /var/tmp/x rw - tmpfs tmpfs rw\n"),
            false,
        ),
        (bind.replace("/@rootfs/var/tmp /", "/@rootfs/opt /"), false),
    ] {
        let props = sub(&dump(&mounts), "2", "properties").unwrap();
        assert_eq!(props.get("compression").is_some(), seen, "{mounts}");
        assert_eq!(props == Value::Null, !seen, "{mounts}");
    }

    // The top level mounted elsewhere, where nothing covers them.
    let v = dump(&format!(
        "{over}32 26 0:25 / /mnt/top rw - btrfs /dev/vda6 rw,subvolid=5,subvol=/\n"
    ));
    assert_eq!(
        v.at(&[
            "storage",
            "btrfs",
            "0",
            "subvolumes",
            "1",
            "properties",
            "compression"
        ])
        .and_then(Value::as_str),
        Some("lzo")
    );
    // Hidden itself by a mount on the same place.
    let v = dump(&format!(
        "{over}32 26 0:25 / /mnt/top rw - btrfs /dev/vda6 rw,subvolid=5,subvol=/\n33 32 0:33 / /mnt/top rw - tmpfs tmpfs rw\n"
    ));
    assert_eq!(sub(&v, "1", "properties"), Some(Value::Null));
    assert_eq!(
        v.at(&["storage", "btrfs", "0", "top_level"]),
        Some(&Value::Null)
    );
}

/// A btrfs mount another file system covers isn't asked for the subvolumes,
/// the default one and the quota groups: what covers it would answer.  Asked
/// is a mount of the same btrfs that is seen, a bind of a directory in it
/// too; without one, nothing is recorded, and a warning says so.
#[test]
fn btrfs_mounts_under_another_mount() {
    let qgroups = "qgroupid rfer excl max_rfer max_excl parent\n-------- ---- ---- -------- -------- ------\n0/256 16384 16384 1048576 none ---\n";
    let sub = |path: &str| {
        format!(
            "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path {path}\n"
        )
    };
    let dump = |mounts: &str| {
        let t = bios_btrfs();
        t.file("/proc/self/mountinfo", mounts)
            .dir("/sys/fs/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf/qgroups")
            .dir("/srv")
            .dir("/opt")
            .file("/etc/one", "");
        // (dump's own mount of a top level that another hides.)
        let own = "/run/bko-holt/btrfs-b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
        let mut r = super::bios_btrfs_runner()
            .with("btrfs qgroup show -p -r -e --raw /", qgroups)
            .with(
                &format!("mount -t btrfs -o ro,noexec,nodev,nosuid,subvolid=5 /dev/vda6 {own}"),
                "",
            )
            .with(&format!("umount {own}"), "")
            .with(&format!("btrfs property get -t s {own}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {own}"), "");
        for (at, name) in [("/srv", "@upper"), ("/opt", "@rootfs")] {
            r = r
                .with(
                    &format!("btrfs subvolume list -a -p -u -q {at}"),
                    &sub(name),
                )
                .with(&format!("btrfs subvolume list -a -r {at}"), "")
                .with(
                    &format!("btrfs subvolume get-default {at}"),
                    &format!("ID 256 gen 99 top level 5 path {name}\n"),
                )
                .with(&format!("btrfs qgroup show -p -r -e --raw {at}"), qgroups);
        }
        run(&t, true, r)
    };
    let fs = |v: &Value| v.at(&["storage", "btrfs", "0"]).cloned().unwrap();
    let covered = |v: &Value| -> Vec<String> {
        v.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_string))
            .filter(|w| w.starts_with("btrfs "))
            .collect()
    };
    let srv = "40 26 0:25 / /srv rw - btrfs /dev/vda6 rw,subvolid=5,subvol=/\n";
    let upper = "41 40 0:31 / /srv rw - btrfs /dev/vdb rw,subvolid=5,subvol=/\n";

    // Its first mount is covered, its second is /.
    let v = dump(&format!(
        "{srv}{upper}26 1 0:25 /@rootfs / rw - btrfs /dev/vda6 rw,subvolid=256,subvol=/@rootfs\n"
    ));
    assert_eq!(s(&fs(&v), &["subvolumes", "0", "path"]), "@rootfs");
    assert_eq!(u(&fs(&v), &["default_subvolume", "id"]), 5);
    assert_eq!(covered(&v), Vec::<String>::new());

    // Its only mount is covered, by another btrfs or a tmpfs; a bind of one
    // of its files isn't a place to ask at.
    let root = "26 1 254:1 / / rw - ext4 /dev/vda1 rw\n";
    let file =
        "42 26 0:25 /@rootfs/one /etc/one rw - btrfs /dev/vda6 rw,subvolid=256,subvol=/@rootfs\n";
    for over in [upper, "41 40 0:32 / /srv rw - tmpfs tmpfs rw\n"] {
        let v = dump(&format!("{root}{srv}{over}{file}"));
        let f = fs(&v);
        assert_eq!(f.get("subvolumes"), Some(&Value::Null), "{over}");
        assert_eq!(f.get("default_subvolume"), Some(&Value::Null), "{over}");
        assert!(f.at(&["qgroups", "error"]).is_some(), "{over}");
        let w = covered(&v);
        assert!(
            w.len() == 1
                && w[0].contains("another mount covers it at /srv: its subvolumes, its default subvolume, its quota groups and limits aren't recorded"),
            "{w:?}"
        );
    }

    // A directory of it is bound elsewhere: asked there, not at the file,
    // also where no mount is a subvolume's own root.
    let bind =
        "43 26 0:25 /@rootfs/opt /opt rw - btrfs /dev/vda6 rw,subvolid=256,subvol=/@rootfs\n";
    let covered_bind = srv.replace(" / /srv ", " /home /srv ");
    for mounts in [
        format!("{srv}{upper}{file}{bind}"),
        format!("{covered_bind}{upper}{file}{bind}"),
        format!("{file}{bind}"),
    ] {
        let v = dump(&format!("{root}{mounts}"));
        assert_eq!(
            s(&fs(&v), &["subvolumes", "0", "path"]),
            "@rootfs",
            "{mounts}"
        );
        assert_eq!(s(&fs(&v), &["default_subvolume", "path"]), "@rootfs");
        assert_eq!(covered(&v), Vec::<String>::new(), "{mounts}");
    }
}

/// A btrfs whose mounts give no answer within the time limit (a hung NFS
/// mount above them) isn't asked there, by no fallback either: not for its
/// subvolumes, its default subvolume or its quota groups, and a warning
/// says what isn't recorded.  A mount of it that answers is asked.
#[test]
fn btrfs_mounts_that_hang_are_not_asked() {
    let qgroups = "qgroupid rfer excl max_rfer max_excl parent\n-------- ---- ---- -------- -------- ------\n0/256 16384 16384 1048576 none ---\n";
    let dump = |mounts: &str| {
        let t = bios_btrfs();
        t.file("/proc/self/mountinfo", mounts)
            .dir("/sys/fs/btrfs/b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf/qgroups")
            .dir("/srv");
        let r = super::bios_btrfs_runner().with("btrfs qgroup show -p -r -e --raw /", qgroups);
        let calls = r.calls.clone();
        let sys = crate::sys::Sys::new(t.root(), Box::new(r), true).with_hung("/srv");
        let os = crate::osrel::read(&sys);
        let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
        let asked: Vec<String> = calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("btrfs ") && c.contains(" /srv"))
            .cloned()
            .collect();
        (v, asked)
    };
    let fs = |v: &Value| v.at(&["storage", "btrfs", "0"]).cloned().unwrap();
    let said = |v: &Value| -> Vec<String> {
        v.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_string))
            .filter(|w| w.starts_with("btrfs "))
            .collect()
    };
    let srv = "40 26 0:25 / /srv rw - btrfs /dev/vda6 rw,subvolid=5,subvol=/\n";

    // Its only mount hangs.
    let root = "26 1 254:1 / / rw - ext4 /dev/vda1 rw\n";
    let (v, asked) = dump(&format!("{root}{srv}"));
    let f = fs(&v);
    assert_eq!(asked, Vec::<String>::new());
    assert_eq!(f.get("subvolumes"), Some(&Value::Null));
    assert_eq!(f.get("default_subvolume"), Some(&Value::Null));
    assert_eq!(f.get("top_level"), Some(&Value::Null));
    assert!(f.at(&["qgroups", "error"]).is_some());
    let w = said(&v);
    assert!(
        w.len() == 1
            && w[0].contains("no answer at /srv within the time limit (a hung NFS or FUSE mount above it?): its subvolumes, its default subvolume, its quota groups and limits aren't recorded"),
        "{w:?}"
    );

    // It hangs at /srv, and answers at /.
    let (v, asked) = dump(&format!(
        "{srv}26 1 0:25 /@rootfs / rw - btrfs /dev/vda6 rw,subvolid=256,subvol=/@rootfs\n"
    ));
    assert_eq!(asked, Vec::<String>::new());
    assert_eq!(s(&fs(&v), &["subvolumes", "0", "path"]), "@rootfs");
    assert_eq!(u(&fs(&v), &["default_subvolume", "id"]), 5);
    assert_eq!(said(&v), Vec::<String>::new());
}

/// The top level's own flag and compression, where `property get` fails:
/// null and marked, a note, and no `ro true`.
#[test]
fn btrfs_top_level_property_that_fails() {
    let (t, mut r) = btrfs_top_level("defaults");
    r.answers
        .retain(|k, _| !k.starts_with("btrfs property get"));
    let v = run(&t, true, r);
    let top = v
        .at(&["storage", "btrfs", "0", "top_level"])
        .unwrap()
        .clone();
    assert_eq!(top.get("readonly"), Some(&Value::Null));
    assert_eq!(top.get("compression_unread"), Some(&Value::Bool(true)));
    let w = v.get("warnings").map(Value::compact).unwrap_or_default();
    assert!(
        w.contains("whether its top level is read-only isn't recorded"),
        "{w}"
    );
    let b = btrfs_top_level_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("whether the top level was read-only: restored writable")),
        "{:?}",
        b.notes
    );
    assert!(!plan_text(&b).contains("ro true"));
}
