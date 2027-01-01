//! Tests of commands/mount.rs: what is mounted for the restore, how, and what
//! a note says of the rest.

use super::{
    SrcMount, add_fstab, at_mut, bios_mbr_unlisted, built_from, built_on, corpus, json,
    partition_content, set, steps, subvolume, text, with_subvolumes,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::mount::{mount_options, view_options};
use crate::load::layout::{Layout, sample};
use crate::load::{RUN_DIR, Stage, reformat};

/// B's mount stage.
fn mounts(b: &Built) -> String {
    text(b.stage(Stage::Mount))
}

/// How many `mount`s of B are at AT.
fn mounts_at(b: &Built, at: &str) -> usize {
    let end = format!(" /mnt/bko-target{at}");
    let mounts = mounts(b);
    let lines = mounts.lines();
    lines
        .filter(|l| l.starts_with("mount ") && l.ends_with(&end))
        .count()
}

/// Whether a note of B has each of PARTS.
fn noted(b: &Built, parts: &[&str]) -> bool {
    let mut notes = b.notes.iter();
    notes.any(|n| parts.iter().all(|part| n.contains(part)))
}

#[track_caller]
fn assert_noted(b: &Built, parts: &[&str]) {
    assert!(noted(b, parts), "no note of {parts:?}: {:#?}", b.notes);
}

/// B makes vda1's ext4 anew.
#[track_caller]
fn assert_vda1_is_made(b: &Built) {
    let format = text(b.stage(Stage::Format));
    let makes = |l: &str| l.starts_with("mke2fs ") && l.contains(" /dev/vdb1 ");
    assert!(format.lines().any(makes), "{format}");
}

// A line of fstab that names no device the dump could resolve (OG4 H-2):
// debian13-4kn's of /boot/efi, on vda1.

const EFI_LINE: &str = "storage.fstab.1";
const EFI_MOUNT: &str = "storage.mounts.1";

/// debian13-4kn without the device of its /boot/efi line.
fn unresolved_efi() -> Value {
    let mut v = corpus("debian13-4kn");
    assert_eq!(at_mut(&mut v, EFI_LINE).get_str("file"), Some("/boot/efi"));
    assert_eq!(
        at_mut(&mut v, EFI_MOUNT).get_str("target"),
        Some("/boot/efi")
    );
    set(&mut v, &format!("{EFI_LINE}.resolves_to"), Value::Null);
    v
}

/// The mount stage of debian13-4kn, whose line of /boot/efi resolves.
fn mounts_when_resolved() -> String {
    let b = built_from(&corpus("debian13-4kn"), &[]);
    let mounts = mounts(&b);
    assert_has!(mounts, " /dev/vdb1 /mnt/bko-target/boot/efi\n");
    assert_eq!(mounts_at(&b, "/boot/efi"), 1, "{mounts}");
    mounts
}

/// How many notes of B say that a mount stands in for a line of fstab.
fn stand_ins(b: &Built) -> usize {
    let stands_in = |n: &&String| n.contains("names no device the dump could resolve");
    b.notes.iter().filter(stands_in).count()
}

/// OG4 H-2's load side: an fstab entry whose spec the dump couldn't
/// resolve (a dump before the fix took PARTLABEL=data,\040"x" for
/// `data, "x`), at a mount point the source had a device mounted on, is
/// mounted from that device, with a Note: its files go back on it, not
/// into the file system below, where the restored system's own mount
/// would hide them.
#[test]
fn unresolved_fstab_entry_mounts_the_device_the_source_had_there() {
    // autorewritten
    let mut v = unresolved_efi();
    set(&mut v, &format!("{EFI_LINE}.spec"), r#"PARTLABEL=EFI "x"#);
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    assert_eq!(mounts(&b), mounts_when_resolved());
    assert_one_is!(
        b.notes,
        "fstab's /boot/efi (PARTLABEL=EFI \"x, vfat) names no device the dump could resolve; mounted from vda1, which the source had mounted there when it was dumped, so that the backup's files under /boot/efi go back on it"
    );
}

/// With nothing mounted there, another type, or a bind of a directory.
#[test]
fn unresolved_fstab_entry_without_its_mount_is_not_mounted() {
    // autorewritten
    for (field, value) in [
        ("target", "/boot/efi2"),
        ("fstype", "ext4"),
        ("root", "/sub"),
    ] {
        let mut v = unresolved_efi();
        set(&mut v, &format!("{EFI_MOUNT}.{field}"), value);
        let b = built_from(&v, &[]);
        assert_lacks!(mounts(&b), "/boot/efi\n", "{field}");
        assert_one_is!(
            b.notes,
            "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted",
            "{field}"
        );
    }
}

/// A second line there that doesn't resolve (stale, noauto): the mount stands
/// in for one line at most, and for none beside one that resolves.
#[test]
fn a_mount_stands_in_for_one_line_at_most() {
    // autorewritten
    let stale = r#"{"spec": "PARTLABEL=gone", "file": "/boot/efi", "type": "vfat", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": null}"#;
    for (mut v, notes) in [(corpus("debian13-4kn"), 0), (unresolved_efi(), 1)] {
        let fstab = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
        fstab.insert(2, json(stale));
        let b = built_from(&v, &[]);
        assert_eq!(mounts(&b), mounts_when_resolved());
        assert_eq!(stand_ins(&b), notes, "{:?}", b.notes);
        if notes == 0 {
            assert_one_is!(
                b.notes,
                "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted"
            );
        }
    }
}

/// The device the source had there isn't restored: no Note that says it's
/// mounted from it.
#[test]
fn a_mount_of_a_disk_left_out_does_not_stand_in() {
    // autorewritten
    let mut v = unresolved_efi();
    set(&mut v, &format!("{EFI_MOUNT}.devno"), "8:1");
    set(&mut v, &format!("{EFI_MOUNT}.device"), "sdz1");
    let b = built_from(&v, &[]);
    assert_eq!(mounts_at(&b, "/boot/efi"), 0, "{}", mounts(&b));
    assert_eq!(stand_ins(&b), 0, "{:?}", b.notes);
    assert_one_is!(
        b.notes,
        "fstab's /boot/efi is on sdz1, which isn't restored"
    );
}

/// btrfs: the mount's root must be the subvolume that the line names, the last
/// one where it names two.
#[test]
fn a_btrfs_mount_stands_in_for_a_line_of_its_subvolume() {
    // autorewritten
    for (options, root, stands_in) in [
        ("subvol=@home", "/@home", true),
        ("subvol=/@home", "/@home", true),
        (r#"subvol="@home""#, "/@home", true),
        ("subvol=@old,subvol=@home", "/@home", true),
        ("subvol=@old,subvol=@home", "/@old", false),
        (r#"subvol=@home,subvol="@old"#, "/@home", true),
        (r#"x="a,subvol=@home"#, "/", true),
        (r#"x="a,subvolid=257"#, "/", true),
        ("noatime,subvol=@home", "/@old", false),
        ("subvol=@home", "/", false),
        ("subvolid=257", "/@home", false),
        ("defaults", "/", true),
        ("defaults", "/@home", false),
    ] {
        let mut v = unresolved_efi();
        set(&mut v, &format!("{EFI_LINE}.type"), "btrfs");
        set(&mut v, &format!("{EFI_LINE}.options"), options);
        set(&mut v, &format!("{EFI_MOUNT}.fstype"), "btrfs");
        set(&mut v, &format!("{EFI_MOUNT}.root"), root);
        let b = built_from(&v, &[]);
        let count = usize::from(stands_in);
        assert_eq!(mounts_at(&b, "/boot/efi"), count, "{options} {root}");
        assert_eq!(stand_ins(&b), count, "{options} {root}: {:?}", b.notes);
    }
}

/// The mount that stands in for an fstab line the dump couldn't resolve is
/// the one seen at the mount point: the last of two stacked there, and no
/// bind or alias of another.
#[test]
fn unresolved_fstab_fallback_takes_the_mount_seen_there() {
    // autorewritten
    let other = r#"{"target": "/boot/efi", "source": "/dev/sdz1", "fstype": "vfat", "devno": "8:1", "device": "sdz1", "root": "/"}"#;
    let mut alias = json(other);
    alias.put("alias_of", "/srv/esp");
    // Another file system mounted there first, hidden under the ESP; and an
    // alias listed after the ESP's own mount.
    for (index, mount) in [(1, json(other)), (2, alias)] {
        let mut v = unresolved_efi();
        let mounted = at_mut(&mut v, "storage.mounts").as_array_mut().unwrap();
        mounted.insert(index, mount);
        assert_eq!(mounts(&built_from(&v, &[])), mounts_when_resolved());
    }
}

// Mounts of the source's with no line in fstab, and noauto lines: `bios_mbr`'s
// vda1.

/// vda1's ext4, which the source had mounted at TARGET.
fn vda1_at(target: &str) -> SrcMount<'_> {
    // autorewritten
    SrcMount {
        target,
        device: "vda1",
        fstype: "ext4",
        root: "/",
        options: "rw,relatime",
        super_options: "rw",
        subvol: None,
    }
}

/// `bios_mbr` with vda1's line of fstab at FILE with OPTIONS, and the mounts ON
/// beside that of /.
fn with_vda1_line(file: &str, options: &str, on: &[SrcMount<'_>]) -> Value {
    let mut v = json(&bios_mbr_unlisted(on));
    let line = json(&format!(
        r#"{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "{file}", "type": "ext4", "options": "{options}", "freq": 0, "passno": 0, "resolves_to": "vda1"}}"#
    ));
    add_fstab(&mut v, [line]);
    v
}

/// Makes vda1 of V a vfat.
fn make_vda1_vfat(v: &mut Value) {
    *partition_content(v, "vda1") = json(
        r#"{"type": "vfat", "usage": "filesystem", "uuid": "1A2B-3C4D", "label": null, "version": "FAT32"}"#,
    );
}

/// cmds2-1: a filesystem the source mounted without an fstab line (Proxmox
/// VE's directory storage is a mnt-pve-NAME.mount unit) is in the backup's
/// tree (`backup_sources`), and format makes it, so the mount stage must mount
/// it.  Else the restore writes its files into the parent filesystem, and the
/// unit mounts the empty one over them at boot.
#[test]
fn a_filesystem_mounted_without_an_fstab_line_is_mounted_for_the_restore() {
    let b = built_from(&bios_mbr_unlisted(&[vda1_at("/mnt/pve/data")]), &[]);
    assert_empty!(b.problems);
    assert_vda1_is_made(&b);
    assert_has!(mounts(&b), " /dev/vdb1 /mnt/bko-target/mnt/pve/data\n");
}

/// A btrfs subvolume and a vfat mounted with no fstab line are mounted as
/// the source had them: the subvolume by its `subvol=` (not the source's
/// `subvolid=`, which the new btrfs needn't give it) with the source's
/// compression; the vfat with the source's options, whose codepage,
/// iocharset and shortname decide the names written.  A note says so.
#[test]
fn an_unlisted_mount_takes_the_sources_subvolume_and_options() {
    // autorewritten
    let mut v = json(&bios_mbr_unlisted(&[
        SrcMount {
            target: "/srv/data",
            device: "vda3",
            fstype: "btrfs",
            root: "/@data",
            options: "rw,noatime",
            super_options: "rw,compress=zstd:3,ssd,space_cache=v2,subvolid=257,subvol=/@data",
            subvol: Some("@data"),
        },
        SrcMount {
            fstype: "vfat",
            super_options: "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro",
            ..vda1_at("/srv/fat")
        },
    ]));
    make_vda1_vfat(&mut v);
    let subvolumes = at_mut(&mut v, "storage.btrfs.0.subvolumes").as_array_mut();
    subvolumes
        .unwrap()
        .push(json(&subvolume(257, "@data", 0, false)));
    let b = built_from(&v, &[]);
    let mounts = mounts(&b);
    assert_has!(
        mounts,
        "\nmount -t btrfs -o subvol=/@data,compress=zstd:3 /dev/vdb3 /mnt/bko-target/srv/data\n"
    );
    let vfat = mounts.lines().find(|l| l.starts_with("mount -t vfat -o "));
    let vfat = vfat.unwrap();
    assert_has!(vfat, "codepage=437,iocharset=ascii,shortname=mixed");
    assert!(
        vfat.ends_with(" /dev/vdb1 /mnt/bko-target/srv/fat"),
        "{vfat}"
    );
    assert_lacks!(mounts, "subvolid=");
    for at in ["/srv/data", "/srv/fat"] {
        assert_noted(&b, &[at, "fstab has no line"]);
    }
}

/// A running dump's gpt-auto ESP at /efi is mounted there, so that its files
/// go back on it (the user's "fix it" of 2026-12-15, a077652e;
/// load/unlisted.rs's module doc).
#[test]
fn an_esp_that_gpt_auto_mounted_is_mounted_for_the_restore() {
    // autorewritten
    let mut v = json(&bios_mbr_unlisted(&[SrcMount {
        fstype: "vfat",
        super_options: "rw,fmask=0077,dmask=0077",
        ..vda1_at("/efi")
    }]));
    make_vda1_vfat(&mut v);
    let esps = json(r#"[{"device": "vda1", "mounted_at": "/efi"}]"#);
    set(&mut v, "boot.esps", esps);
    let b = built_from(&v, &[]);
    let mounts = mounts(&b);
    let vfat = mounts.lines().find(|l| l.starts_with("mount -t vfat "));
    let vfat = vfat.unwrap();
    assert!(vfat.ends_with(" /dev/vdb1 /mnt/bko-target/efi"), "{vfat}");
    assert_noted(&b, &["/efi", "fstab has no line"]);
}

/// What the mount stage can't mount as the source had it, with no fstab
/// line, isn't mounted, and a note says where its files go: a directory
/// of a filesystem bound there (its root isn't the filesystem's), any
/// such mount on an ostree system (fstab's lines only).
#[test]
fn an_unlisted_mount_load_cannot_make_as_the_source_had_it_is_said() {
    // autorewritten
    let sub = SrcMount {
        root: "/sub",
        ..vda1_at("/srv/sub")
    };
    let bound = json(&bios_mbr_unlisted(&[sub]));
    let mut ostree = json(&bios_mbr_unlisted(&[vda1_at("/srv/data")]));
    set(&mut ostree, "boot.ostree", json("{}"));
    for (v, at, said) in [
        (bound, "/srv/sub", "filesystem below"),
        (ostree, "/srv/data", "ostree"),
    ] {
        let b = built_from(&v, &[]);
        assert_lacks!(mounts(&b), format!("/mnt/bko-target{at}\n"));
        assert_noted(&b, &[at, said]);
    }
}

/// cmds2-7: a noauto fstab filesystem that wasn't mounted when the source
/// was dumped is not in the backup; what the backup has under its mount
/// point are /'s own files.  Mounting it for the restore puts them on it,
/// hidden from the restored system, which doesn't mount it.  A note says that
/// it comes back empty.
#[test]
fn an_unmounted_noauto_filesystem_is_not_mounted_for_the_restore() {
    // autorewritten
    let at = "/mnt/backup";
    let b = built_from(&with_vda1_line(at, "noauto", &[]), &[]);
    assert_empty!(b.problems);
    assert_vda1_is_made(&b);
    assert_lacks!(mounts(&b), "/mnt/bko-target/mnt/backup\n");
    assert_noted(&b, &[at, "made empty and not mounted", "filesystem below"]);

    // Mounted when dumped, it is in the backup.
    let b = built_from(&with_vda1_line(at, "noauto", &[vda1_at(at)]), &[]);
    assert_empty!(b.problems);
    assert_has!(mounts(&b), " /dev/vdb1 /mnt/bko-target/mnt/backup\n");
}

/// The noauto lines that are mounted for the restore all the same: /boot,
/// which the boot stage writes (a note says the backup has none of its
/// files); an x-systemd.automount line (the restored system mounts it at
/// the first access); one the source had mounted, though the backup
/// sources don't list it (--only-disk's way); and any, in a dump without
/// backup sources (an older one, which can't tell).
#[test]
fn the_noauto_lines_still_mounted_for_the_restore() {
    // autorewritten
    let plan = |v: &Value, at: &str| {
        let b = built_from(v, &[]);
        assert_has!(mounts(&b), format!(" /dev/vdb1 /mnt/bko-target{at}\n"));
        b
    };
    let b = plan(&with_vda1_line("/boot", "defaults,noauto", &[]), "/boot");
    assert_noted(&b, &["/boot", "none of its files"]);

    let auto = with_vda1_line("/mnt/auto", "noauto,x-systemd.automount", &[]);
    assert_lacks!(plan(&auto, "/mnt/auto").notes, "noauto");

    let at = "/mnt/backup";
    let mut mounted = with_vda1_line(at, "noauto", &[vda1_at(at)]);
    let sources = at_mut(&mut mounted, "storage.backup_sources");
    let not_listed = sources.as_array_mut().unwrap().pop().unwrap();
    assert_eq!(not_listed.get_str("path"), Some(at));
    plan(&mounted, at);

    let mut older = json(&sample::bios_mbr());
    assert_eq!(older.at(&["storage", "backup_sources"]), None);
    set(&mut older, "storage.fstab.1.options", "noauto");
    plan(&older, "/boot");
}

// With --reformat.

/// The plan for V with --reformat AT=TO: as load does it (load/mod.rs), the
/// layout edited, then planned.
fn reformatted(v: &Value, at: &str, to: &str) -> Built {
    let work = reformat::work_out(v, &[(at.into(), to.into())]);
    let edited = reformat::apply(v.clone(), &work);
    let b = built_from(&edited, &["--reformat", &format!("{at}={to}")]);
    assert_empty!(b.problems, "{at}={to}");
    b
}

/// fedora44's corpus dump with the backup sources a dump of it records
/// now (the VM's, batch 6 re-check): / and /home are subvolumes `root` and
/// `home` of vda3's btrfs, both on fstab lines, /boot is vda1.
fn fedora44_with_sources() -> Value {
    // autorewritten
    let mut v = corpus("fedora44");
    let now = v.at(&["storage", "backup_sources"]);
    assert!(now.is_none_or(Value::is_null));
    let sources = json(
        r#"[{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/root"},
            {"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null},
            {"path": "/home", "from": "/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/home"}]"#,
    );
    set(&mut v, "storage.backup_sources", sources);
    v
}

/// Batch 6 re-check: on stock Fedora (/ and /home subvolumes of one btrfs),
/// `--reformat /=xfs` or `=ext4` drops fstab's /home line (/home is a
/// directory of / now), and cmds2-1's unlisted mounts took the backup
/// source at /home for a mount with no fstab line: the plan mounted
/// `-t btrfs -o subvol=/home` on the new xfs or ext4, and the commit
/// failed at the mount stage after partition and format had wiped the
/// target.  A filesystem --reformat makes again has no such mounts.
#[test]
fn audit_b6_recheck_a_reformatted_btrfs_subvolume_is_not_an_unlisted_mount() {
    // autorewritten
    let v = fedora44_with_sources();
    // Without --reformat, fstab's /home line mounts it, once.
    let b = built_from(&v, &[]);
    assert_eq!(mounts_at(&b, "/home"), 1, "{}", mounts(&b));
    assert_lacks!(b.notes, "though fstab has no line");
    for to in ["xfs", "ext4"] {
        let b = reformatted(&v, "/", to);
        let mounts = mounts(&b);
        assert_lacks!(mounts, "btrfs", "{to}");
        assert_lacks!(mounts, "/mnt/bko-target/home", "{to}");
        let root = format!("mount -t {to} -o defaults /dev/vdb3 /mnt/bko-target\n");
        assert_has!(mounts, root);
        let note = format!("fstab's /home: a directory of / now (--reformat /={to})");
        assert_one_is!(b.notes, note);
        assert!(!noted(&b, &["/home", "no fstab line"]), "{:?}", b.notes);
        // The restore still writes /home's files, into /'s directory.
        assert_lacks!(text(b.stage(Stage::Restore)), "!/home", "{to}");
    }
}

/// cmds2-1's unlisted mounts under --reformat: one on another device than
/// the reformatted one is still mounted as the source had it.
#[test]
fn audit_b6_recheck_an_unlisted_mount_beside_a_reformat_is_mounted() {
    // / is vda3, a btrfs with /boot inside it, so GRUB's: ext4 only.
    let v = json(&bios_mbr_unlisted(&[vda1_at("/mnt/pve/data")]));
    assert_has!(
        mounts(&reformatted(&v, "/", "ext4")),
        "mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/mnt/pve/data\n"
    );
}

/// One on the reformatted device outside the mount kept is not, and a note
/// says so: vda1, mounted at /data by fstab and seen again at /mnt/pve/data
/// with no line.
#[test]
fn audit_b6_recheck_an_unlisted_mount_of_a_reformatted_device_is_said() {
    // autorewritten
    let on = [vda1_at("/data"), vda1_at("/mnt/pve/data")];
    let mut v = with_vda1_line("/data", "defaults", &on);
    // The dump lists a filesystem as a backup source once.
    let sources = at_mut(&mut v, "storage.backup_sources").as_array_mut();
    let first = sources.unwrap().remove(1);
    assert_eq!(first.get_str("path"), Some("/data"));
    let as_it_was = mounts(&built_from(&v, &[]));
    assert_has!(as_it_was, " /dev/vdb1 /mnt/bko-target/data\n");
    assert_has!(as_it_was, " /dev/vdb1 /mnt/bko-target/mnt/pve/data\n");

    let b = reformatted(&v, "/data", "xfs");
    let mounts = mounts(&b);
    assert_has!(
        mounts,
        "mount -t xfs -o defaults /dev/vdb1 /mnt/bko-target/data\n"
    );
    assert_lacks!(mounts, "/mnt/pve/data");
    assert_has!(
        b.notes,
        "mounted at /mnt/pve/data with no fstab line, and --reformat makes vda1 xfs"
    );
}

// Options.

/// fstab's `X-mount.subdir=` (or `X-mount.idmap=`): the restore's mount
/// would leave it out with libmount's other X-* options, and the backup's
/// files under that mount point would go back at the filesystem's root:
/// a problem.  A noauto line the source hadn't mounted (not in the backup,
/// not mounted for the restore) isn't one.
#[test]
fn fstab_view_options_are_a_problem() {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    assert_empty!(built_from(&v, &[]).problems);
    let options = "defaults,X-mount.subdir=data";
    set(&mut v, "storage.fstab.1.options", options);
    let b = built_from(&v, &[]);
    assert_eq!(
        b.problems,
        [
            "fstab's /boot mounts with X-mount.subdir=data: a subdirectory or an ID-mapped view of its filesystem, which the restore's mount doesn't make (mount_options drops libmount's X-* options); the backup's files under /boot would go back at the filesystem's root or with other owners"
        ]
    );
    assert_lacks!(mounts(&b), "X-mount");

    let options = "noauto,X-mount.subdir=data";
    let b = built_from(&with_vda1_line("/mnt/backup", options, &[]), &[]);
    assert_empty!(b.problems);
}

/// The stage writes into every mount, ostree's ro `/` too; x-* are systemd's
/// and mount(8)'s own, and libmount's X-* are userspace-only too (Nobara's
/// btrfs lines).
#[test]
fn mount_options_are_fstabs_without_ro_and_userspaces_own() {
    // autorewritten
    for (options, want) in [
        ("defaults", "defaults"),
        (
            "defaults,noatime,x-systemd.device-timeout=5,nofail",
            "noatime",
        ),
        (
            "subvol=root,compress=zstd:1,ro",
            "subvol=root,compress=zstd:1",
        ),
        ("ro,noatime", "noatime"),
        ("ro", "defaults"),
        // What the kernel takes only with ro, or that leaves an old log unread.
        ("ro,norecovery", "defaults"),
        ("ro,norecovery,nouuid", "nouuid"),
        (
            "ro,nologreplay,subvol=@old,rescue=nologreplay:ignorebadroots",
            "subvol=@old",
        ),
        ("rescue=usebackuproot,noatime", "noatime"),
        ("usebackuproot,noatime", "noatime"),
        ("ro,recovery,compress=zstd", "compress=zstd"),
        ("ro,noload,data=ordered", "data=ordered"),
        ("errors=remount-ro", "errors=remount-ro"),
        (
            "subvol=/@,defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0",
            "subvol=/@,relatime,compress=zstd:1,discard=async",
        ),
        ("X-mount.mkdir", "defaults"),
        // Those that change what the mount shows: dropped too, but told
        // apart (a problem, `fstab_view_options_are_a_problem`).
        (
            "defaults,X-mount.subdir=data,x-mount.idmap=b:0:1000:1",
            "defaults",
        ),
        // A comma in quotes is part of its option; one whose quotes aren't
        // closed is none, nor is any after it.
        (r#"x-a="b, main",subvol="/a,ro",ro"#, r#"subvol="/a,ro""#),
        (r#"noatime,x-a="b, main,subvol=@old"#, "noatime"),
    ] {
        assert_eq!(mount_options(options), want, "{options}");
    }
}

#[test]
fn view_options_are_those_that_change_what_a_mount_shows() {
    // autorewritten
    let none: &[&str] = &[];
    for (options, want) in [
        (
            "defaults,X-mount.subdir=data,X-mount.mkdir,x-mount.idmap=b:0:1000:1,X-mount.idmap=u:0:1:1,X-fstrim.notrim",
            &[
                "X-mount.subdir=data",
                "x-mount.idmap=b:0:1000:1",
                "X-mount.idmap=u:0:1:1",
            ][..],
        ),
        (
            "subvol=/@,X-fstrim.notrim,x-systemd.automount,X-mount.subdirx=1",
            none,
        ),
        (
            r#"x-a="b,X-mount.subdir=c",X-mount.subdir="d,e",x-b="f,X-mount.subdir=g"#,
            &[r#"X-mount.subdir="d,e""#],
        ),
    ] {
        assert_eq!(view_options(options), want, "{options}");
    }
}

/// The whole stage: each on a directory made for it, the root first.
#[test]
fn the_samples_file_systems_are_mounted() {
    // autorewritten
    let b = built_from(&sample::bios_mbr(), &[]);
    assert_eq!(
        steps(&b, Stage::Mount),
        [
            "mkdir -p /mnt/bko-target",
            "mount -t btrfs -o subvol=@rootfs /dev/vdb3 /mnt/bko-target",
            "mkdir -p /mnt/bko-target/boot",
            "mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/boot",
        ]
    );
}

/// Nothing that the restore sees says how its files came to be compressed.
#[test]
fn a_compressed_btrfs_is_mounted_so_for_the_restore() {
    let mut v = with_subvolumes(&[subvolume(256, "@rootfs", 0, false)]);
    let features = vec!["compress_zstd"];
    set(partition_content(&mut v, "vda3"), "features", features);
    assert_one_is!(
        steps(&built_from(&v, &[]), Stage::Mount),
        "mount -t btrfs -o subvol=@rootfs,compress-force=zstd /dev/vdb3 /mnt/bko-target"
    );
}

/// The whole command that mounts the root, word for word, each system's or file
/// system's own.
#[test]
fn a_root_is_mounted_by_its_systems_own_command() {
    // autorewritten
    let redoxfs = format!(
        "sh -c redoxfs /dev/sdq3 /mnt/bko-target >{RUN_DIR}/redoxfs.log 2>&1 </dev/null; i=0; until mountpoint -q /mnt/bko-target; do i=$((i + 1)); [ $i -lt 60 ] || {{ cat {RUN_DIR}/redoxfs.log; exit 1; }}; sleep 1; done"
    );
    for (guest, disk, want) in [
        ("redox", "vdb", redoxfs.as_str()),
        (
            "haiku6",
            "scsi_2_0_0",
            "mount -t bfs /dev/disk/sdq/0 /mnt/bko-target",
        ),
        (
            "dragonfly6",
            "vbd0",
            "mount -t hammer2 -o rw /dev/sdqs1d@ROOT /mnt/bko-target",
        ),
        (
            "omnios58",
            "c3t0d0",
            "zfs mount -O rpool/ROOT/omnios-r151058y",
        ),
        (
            "omnios60",
            "c3t0d0",
            "mount -F zfs rpool/ROOT/omnios-r151060 /mnt/bko-target",
        ),
        (
            "truenas25",
            "vda",
            "mount -t zfs boot-pool/ROOT/25.10.8 /mnt/bko-target",
        ),
        // The slot that was booted, not the default subvolume.
        (
            "microos",
            "vda",
            "mount -t btrfs -o subvol=@/.snapshots/3/snapshot /dev/sdq3 /mnt/bko-target",
        ),
        (
            "steamos3",
            "nvme0n1",
            "mount -t btrfs -o compress-force=zstd /dev/sdq5 /mnt/bko-target",
        ),
    ] {
        let b = built_on(&corpus(guest), &[(disk, "sdq")], &[]);
        assert_one_is!(steps(&b, Stage::Mount), want, "{guest}");
    }
}

const XFS_UUID: &str = "0b0e2c6e-1111-4222-8333-444455556666";

/// The sample with /boot on an XFS on vda1, whose log is INTERNAL or on
/// another device: LOG_DEVICE (JSON), where that is given.  Its fstab line has
/// OPTIONS.
fn boot_on_xfs(internal: bool, log_device: Option<&str>, options: &str) -> Value {
    let mut v = json(&sample::bios_mbr());
    *partition_content(&mut v, "vda1") = json(&format!(
        r#"{{"type": "xfs", "usage": "filesystem", "uuid": "{XFS_UUID}", "label": null,
             "block_size": 4096, "blocks": 244224, "size_bytes": 1000341504, "ag_blocks": 61056, "ag_count": 4,
             "log_blocks": 2560, "log_internal": {internal}, "free_blocks": 200000, "features": ["crc", "finobt"]}}"#
    ));
    *partition_content(&mut v, "vda2") = json(r#"{"type": "xfs_external_log", "usage": "other"}"#);
    if let Some(device) = log_device {
        let logs = format!(r#"[{{"filesystem_uuid": "{XFS_UUID}", "log_device": {device}}}]"#);
        set(&mut v, "storage.xfs_external_logs", json(&logs));
    }
    let fstab = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
    fstab.truncate(2);
    set(&mut v, "storage.fstab.1.type", "xfs");
    set(&mut v, "storage.fstab.1.options", options);
    v
}

/// An fstab line of an XFS with an external log is mounted with the log's node
/// here, the one that format made it with, never the source's name: that may be
/// the source's own disk, with a log of the same UUID.
#[test]
fn fstabs_xfs_log_is_the_targets() {
    for (internal, log, options, want) in [
        (
            false,
            Some("\"vda2\""),
            "defaults,logdev=/dev/vda2",
            "logdev=/dev/vdb2",
        ),
        (
            false,
            Some("\"vda2\""),
            "logdev=/dev/disk/by-partuuid/x,noatime",
            "noatime,logdev=/dev/vdb2",
        ),
        (
            false,
            Some("\"vda2\""),
            "logbufs=8",
            "logbufs=8,logdev=/dev/vdb2",
        ),
        // mkfs.xfs makes the log inside.
        (true, None, "noatime,logdev=/dev/vda2", "noatime"),
        (true, None, "logdev=/dev/vda2,rtdev=/dev/vda4", "defaults"),
        (true, None, "defaults", "defaults"),
        // The kernel refuses norecovery without ro.
        (true, None, "ro,norecovery", "defaults"),
    ] {
        let b = built_from(&boot_on_xfs(internal, log, options), &[]);
        assert_empty!(b.problems, "{options}");
        let format = text(b.stage(Stage::Format));
        assert_eq!(
            format.contains("logdev=/dev/vdb2"),
            log.is_some(),
            "{format}"
        );
        let line = format!("mount -t xfs -o {want} /dev/vdb1 /mnt/bko-target/boot");
        assert_one_is!(steps(&b, Stage::Mount), line, "{options}");
    }
}

/// Where the log isn't restored, or the dump doesn't say where it is, the plan
/// is refused before anything is wiped.
#[test]
fn an_xfs_whose_log_is_nowhere_is_refused() {
    for (log, named) in [
        (Some("\"vdz1\""), "vdz1"),
        (Some("null"), "the dump doesn't say which"),
        (None, "the dump doesn't say which"),
    ] {
        let b = built_from(&boot_on_xfs(false, log, "logdev=/dev/vda2"), &[]);
        let refused = format!(
            "fstab's /boot is an XFS on vda1 with its log on another device ({named}), which isn't restored: it can't be mounted without its log"
        );
        assert_one_is!(b.problems, refused);
        assert_lacks!(mounts(&b), "/dev/vda2");
    }
}

/// Where `--pools` leaves out the disk that holds the log, the plan is refused,
/// even if fstab doesn't name the log, where nothing else would say that load
/// makes it inside.  A text on the fstab line says where the log is.
#[test]
fn an_xfs_whose_log_is_on_a_left_out_pools_disk_is_refused() {
    for (options, of_the_line) in [("defaults,logdev=/dev/vdc2", 1), ("defaults", 0)] {
        let mut v = boot_on_xfs(false, Some("\"vdc2\""), options);
        let logs = at_mut(&mut v, "storage.xfs_external_logs.0");
        logs.put("filesystem_device", "vda1");
        let part = |n: u32, content: &str| {
            let start = 2048 * n;
            format!(
                r#"{{"name": "vdc{n}", "number": {n}, "start_lba": {start}, "sectors": 2048, "type": "0x83", "bootable": false, "content": {content}}}"#
            )
        };
        let vdc = format!(
            r#"{{"name": "vdc", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "2f2e3d4c"}}, "partitions": [{}, {}], "content": null}}"#,
            part(1, r#"{"type": "zfs_member", "pool_name": "tank"}"#),
            part(2, r#"{"type": "xfs_external_log", "usage": "other"}"#)
        );
        let disks = at_mut(&mut v, "storage.disks").as_array_mut().unwrap();
        disks.push(json(&vdc));
        let pools = r#"[{"name": "rpool", "pool_guid": "1"}, {"name": "tank", "pool_guid": "2"}]"#;
        set(&mut v, "storage.zfs.pools_from_labels", json(pools));

        let only = Layout::from_json(v)
            .unwrap()
            .only_pools(&["rpool".to_string()]);
        assert_one_is!(
            only.problems,
            "--pools: XFS filesystem vda1 (its log is on vdc2) spans kept and left-out disks; bko-holt load can't do half of it"
        );
        let b = built_from(&only.layout.v, &[]);
        let said: Vec<_> = b.problems.iter().filter(|p| p.contains("XFS")).collect();
        assert_eq!(said.len(), of_the_line, "{said:?}");
        let names_it = |p: &&String| p.contains("its log on another device (vdc2), which");
        assert!(said.iter().all(names_it), "{said:?}");
        assert_lacks!(text(b.stage(Stage::Format)), "logdev=");
    }
}

/// Nor is a btrfs mounted with its devices as the source named them.
#[test]
fn fstabs_btrfs_devices_are_not_the_sources() {
    let mut v = json(&sample::bios_mbr());
    let options = "device=/dev/vda3,noatime,device=/dev/vdc1,subvol=@rootfs";
    set(&mut v, "storage.fstab.0.options", options);
    let mounts = mounts(&built_from(&v, &[]));
    assert_has!(mounts, "mount -t btrfs -o noatime,subvol=@rootfs");
    assert_lacks!(mounts, "device=");
}
