//! Tests of commands/mount.rs.

use super::{bios_mbr_unlisted, built_from, corpus_json, debian13_4kn_with, text};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::layout::sample;

/// OG4 H-2's load side: an fstab entry whose spec the dump couldn't
/// resolve (a dump before the fix took PARTLABEL=data,\040"x" for
/// `data, "x`), at a mount point the source had a device mounted on, is
/// mounted from that device, with a Note: its files go back on it, not
/// into the file system below, where the restored system's own mount
/// would hide them.  Without such a mount (or one of another type, or a
/// bind of a directory) it isn't mounted, as before.
#[test]
fn unresolved_fstab_entry_mounts_the_device_the_source_had_there() {
    let spec = r#""spec": "UUID=BC00-0001","#;
    let resolved = r#""passno": 1,
        "resolves_to": "vda1""#;
    let unresolved = r#""passno": 1,
        "resolves_to": null"#;
    let hostile = r#""spec": "PARTLABEL=EFI \"x","#;
    let mount_of = |b: &Built| text(b.stage(Stage::Mount));
    let want = mount_of(&built_from(&debian13_4kn_with(&[]), &[]));
    assert!(
        want.contains(" /dev/vdb1 /mnt/bko-target/boot/efi\n"),
        "{want}"
    );
    let b = built_from(
        &debian13_4kn_with(&[(spec, hostile), (resolved, unresolved)]),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(mount_of(&b), want);
    assert!(
        b.notes.iter().any(|n| n
            == "fstab's /boot/efi (PARTLABEL=EFI \"x, vfat) names no device the dump could resolve; mounted from vda1, which the source had mounted there when it was dumped, so that the backup's files under /boot/efi go back on it"),
        "{:?}",
        b.notes
    );
    // Nothing mounted there, another type, a bind: not mounted, as before.
    for mount in [
        (r#""target": "/boot/efi","#, r#""target": "/boot/efi2","#),
        (r#""fstype": "vfat","#, r#""fstype": "ext4","#),
        (
            r#""root": "/",
        "options": "rw,relatime",
        "super_options": "rw,fmask"#,
            r#""root": "/sub",
        "options": "rw,relatime",
        "super_options": "rw,fmask"#,
        ),
    ] {
        let b = built_from(
            &debian13_4kn_with(&[(spec, hostile), (resolved, unresolved), mount]),
            &[],
        );
        let t = mount_of(&b);
        assert!(!t.contains("/boot/efi\n"), "{mount:?}: {t}");
        assert!(
            b.notes
                .iter()
                .any(|n| n == "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted"),
            "{mount:?}: {:?}",
            b.notes
        );
    }
}

/// The fallback of `unresolved_fstab_entry_mounts_the_device_the_source_had_there`
/// (OG4 H-2) stays out of the way: beside a line at the same mount point
/// that resolves (a stale or alternate line), for a second unresolved line
/// there, for a btrfs subvolume other than the one the line names (or one
/// named by id only), and its Note only when the mount is planned.
#[test]
fn unresolved_fstab_fallback_only_where_it_is_the_mount() {
    let efi_entry = r#""resolves_to": "vda1"
      },"#;
    let line = |spec: &str, ty: &str, opts: &str| {
        format!(
            r#""resolves_to": "vda1"
      }},
      {{
        "spec": "{spec}",
        "file": "/boot/efi",
        "type": "{ty}",
        "options": "{opts}",
        "freq": 0,
        "passno": 0,
        "resolves_to": null
      }},"#
        )
    };
    let mount_of = |b: &Built| text(b.stage(Stage::Mount));
    let fell_back = |b: &Built| {
        b.notes
            .iter()
            .filter(|n| n.contains("names no device the dump could resolve"))
            .count()
    };
    let want = mount_of(&built_from(&debian13_4kn_with(&[]), &[]));
    let n_efi = |t: &str| {
        t.lines()
            .filter(|l| l.starts_with("mount ") && l.ends_with(" /mnt/bko-target/boot/efi"))
            .count()
    };
    assert_eq!(n_efi(&want), 1, "{want}");

    // A stale noauto line beside the one that resolves: one mount, as before.
    let stale = line("PARTLABEL=gone", "vfat", "noauto");
    let b = built_from(&debian13_4kn_with(&[(efi_entry, &stale)]), &[]);
    assert_eq!(mount_of(&b), want);
    assert_eq!(fell_back(&b), 0, "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted"),
        "{:?}",
        b.notes
    );

    // Two lines that don't resolve: the first falls back, the second doesn't.
    let unresolved = (
        r#""passno": 1,
        "resolves_to": "vda1""#,
        r#""passno": 1,
        "resolves_to": null"#,
    );
    let b = built_from(
        &debian13_4kn_with(&[
            (efi_entry, &line("PARTLABEL=gone", "vfat", "noauto")),
            unresolved,
        ]),
        &[],
    );
    assert_eq!(mount_of(&b), want);
    assert_eq!(fell_back(&b), 1, "{:?}", b.notes);

    // The device the source had there isn't restored: no Note that says
    // it's mounted from it.
    let b = built_from(
        &debian13_4kn_with(&[
            unresolved,
            (
                r#""devno": "254:1",
        "device": "vda1","#,
                r#""devno": "8:1",
        "device": "sdz1","#,
            ),
        ]),
        &[],
    );
    assert_eq!(n_efi(&mount_of(&b)), 0, "{}", mount_of(&b));
    assert_eq!(fell_back(&b), 0, "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /boot/efi is on sdz1, which isn't restored"),
        "{:?}",
        b.notes
    );

    // btrfs: the mount's root must be the subvolume the line names.
    let btrfs = |opts: &str, root: &str| {
        built_from(
            &debian13_4kn_with(&[
                (
                    r#""type": "vfat",
        "options": "umask=0077",
        "freq": 0,
        "passno": 1,
        "resolves_to": "vda1""#,
                    &format!(
                        r#""type": "btrfs",
        "options": "{opts}",
        "freq": 0,
        "passno": 1,
        "resolves_to": null"#
                    ),
                ),
                (
                    r#""fstype": "vfat",
        "devno": "254:1",
        "device": "vda1",
        "root": "/","#,
                    &format!(
                        r#""fstype": "btrfs",
        "devno": "254:1",
        "device": "vda1",
        "root": "{root}","#
                    ),
                ),
            ]),
            &[],
        )
    };
    for (opts, root, mounted) in [
        ("subvol=@home", "/@home", true),
        ("subvol=/@home", "/@home", true),
        (r#"subvol=\"@home\""#, "/@home", true),
        ("subvol=@old,subvol=@home", "/@home", true),
        ("subvol=@old,subvol=@home", "/@old", false),
        (r#"subvol=@home,subvol=\"@old"#, "/@home", true),
        (r#"x=\"a,subvol=@home"#, "/", true),
        (r#"x=\"a,subvolid=257"#, "/", true),
        ("noatime,subvol=@home", "/@old", false),
        ("subvol=@home", "/", false),
        ("subvolid=257", "/@home", false),
        ("defaults", "/", true),
        ("defaults", "/@home", false),
    ] {
        let b = btrfs(opts, root);
        assert_eq!(
            n_efi(&mount_of(&b)),
            usize::from(mounted),
            "{opts} {root}: {}",
            mount_of(&b)
        );
        assert_eq!(
            fell_back(&b),
            usize::from(mounted),
            "{opts} {root}: {:?}",
            b.notes
        );
    }
}

/// `bios_mbr` with vda1's fstab line replaced by `line` (nothing, when
/// empty), and `mounts` and `backup_sources` as the dump records them.
fn bios_mbr_vda1(line: &str, data_at: Option<&str>) -> String {
    let boot = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let mut mounts = vec![r#"{"target": "/", "source": "/dev/vda3", "device": "vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "rw,relatime", "super_options": "rw,subvol=/@rootfs"}"#.to_string()];
    let mut sources = vec![r#"{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "@rootfs"}"#.to_string()];
    if let Some(at) = data_at {
        mounts.push(format!(
            r#"{{"target": "{at}", "source": "/dev/vda1", "device": "vda1", "fstype": "ext4", "root": "/", "options": "rw,relatime", "super_options": "rw"}}"#
        ));
        sources.push(format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}}"#
        ));
    }
    let j = sample::bios_mbr();
    assert!(j.contains(boot) && j.contains(r#""mounts": [],"#));
    j.replace(boot, line).replace(
        r#""mounts": [],"#,
        &format!(
            r#""mounts": [{}], "backup_sources": [{}],"#,
            mounts.join(", "),
            sources.join(", ")
        ),
    )
}

/// cmds2-1: a filesystem the source mounted without an fstab line (Proxmox
/// VE's directory storage is a mnt-pve-NAME.mount unit) is in the backup's
/// tree (`backup_sources`), and format makes it, so the mount stage must mount
/// it (or load must refuse).  Else the restore writes its files into the
/// parent filesystem, and the unit mounts the empty one over them at boot.
#[test]
fn a_filesystem_mounted_without_an_fstab_line_is_mounted_for_the_restore() {
    let j = bios_mbr_vda1("", Some("/mnt/pve/data"));
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    // The premise: its filesystem is made anew.
    let f = text(b.stage(Stage::Format));
    assert!(
        f.lines()
            .any(|l| l.starts_with("mke2fs ") && l.contains(" /dev/vdb1 ")),
        "{f}"
    );
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(" /dev/vdb1 /mnt/bko-target/mnt/pve/data\n")
            || b.problems.iter().any(|p| p.contains("/mnt/pve/data")),
        "vda1 is made but never mounted, so /mnt/pve/data's files are restored into /\nmount stage:\n{m}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// cmds2-7: a noauto fstab filesystem that wasn't mounted when the source
/// was dumped is not in the backup; what the backup has under its mount
/// point are /'s own files.  Mounting it for the restore puts them on it,
/// hidden from the restored system, which doesn't mount it.
#[test]
fn an_unmounted_noauto_filesystem_is_not_mounted_for_the_restore() {
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/mnt/backup", "type": "ext4", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": "vda1"},"#;
    let at = " /dev/vdb1 /mnt/bko-target/mnt/backup\n";
    // The control: mounted when dumped, it is in the backup, and is mounted.
    let b = built_from(&bios_mbr_vda1(line, Some("/mnt/backup")), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        b.problems.is_empty() && m.contains(at),
        "{m}{:?}",
        b.problems
    );
    let b = built_from(&bios_mbr_vda1(line, None), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        !m.contains(at),
        "the unmounted noauto filesystem is mounted over /'s own /mnt/backup, whose files the restore then puts on it\nmount stage:\n{m}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// vda1 made a vfat (the sample's is an ext4).
fn vda1_vfat(j: &str) -> String {
    let ext4 = r#"{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,"#;
    let start = j.find(ext4).unwrap();
    let end = start + j[start..].find("\"blocks\": 244224}").unwrap() + "\"blocks\": 244224}".len();
    format!(
        "{}{}{}",
        &j[..start],
        r#"{"type": "vfat", "usage": "filesystem", "uuid": "1A2B-3C4D", "label": null, "version": "FAT32"}"#,
        &j[end..]
    )
}

/// A btrfs subvolume and a vfat mounted with no fstab line are mounted as
/// the source had them: the subvolume by its `subvol=` (not the source's
/// `subvolid=`, which the new btrfs needn't give it) with the source's
/// compression; the vfat with the source's options, whose codepage,
/// iocharset and shortname decide the names written.  A note says so.
#[test]
fn an_unlisted_mount_takes_the_sources_subvolume_and_options() {
    let j = bios_mbr_unlisted(&[
        (
            "/srv/data",
            "vda3",
            "btrfs",
            "/@data",
            "rw,noatime",
            "rw,compress=zstd:3,ssd,space_cache=v2,subvolid=257,subvol=/@data",
            Some("@data"),
        ),
        (
            "/srv/fat",
            "vda1",
            "vfat",
            "/",
            "rw,relatime",
            "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro",
            None,
        ),
    ])
    .replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}, {"id": 257, "top_level": 5, "path": "<FS_TREE>/@data", "readonly": false}],"#,
    );
    let b = built_from(&vda1_vfat(&j), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(
            "\nmount -t btrfs -o subvol=/@data,compress=zstd:3 /dev/vdb3 /mnt/bko-target/srv/data\n"
        ),
        "{m}"
    );
    assert!(
        m.lines().any(|l| l.starts_with("mount -t vfat -o ")
            && l.contains("codepage=437,iocharset=ascii,shortname=mixed")
            && l.ends_with(" /dev/vdb1 /mnt/bko-target/srv/fat")),
        "{m}"
    );
    assert!(!m.contains("subvolid="), "{m}");
    for at in ["/srv/data", "/srv/fat"] {
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains(at) && n.contains("fstab has no line")),
            "{at}: {:?}",
            b.notes
        );
    }
}

/// What the mount stage can't mount as the source had it, with no fstab
/// line, isn't mounted, and a note says where its files go: a directory
/// of a filesystem bound there (its root isn't the filesystem's), any
/// such mount on an ostree system.  A running dump's gpt-auto ESP at /efi
/// is mounted there, so that its files go back on it (the user's "fix
/// it" of 2026-12-15, a077652e; load/unlisted.rs's module doc).
#[test]
fn an_unlisted_mount_load_cannot_make_as_the_source_had_it_is_said() {
    let said = |b: &Built, at: &str, what: &str| {
        let m = text(b.stage(Stage::Mount));
        assert!(!m.contains(&format!("/mnt/bko-target{at}\n")), "{m}");
        assert!(
            b.notes.iter().any(|n| n.contains(at) && n.contains(what)),
            "{at}: no note says {what:?}: {:?}",
            b.notes
        );
    };
    // A directory of vda1, bound at /srv/sub.
    let j = bios_mbr_unlisted(&[("/srv/sub", "vda1", "ext4", "/sub", "rw", "rw", None)]);
    said(&built_from(&j, &[]), "/srv/sub", "filesystem below");
    // A running dump's ESP at /efi, gpt-auto's.
    let j = vda1_vfat(&bios_mbr_unlisted(&[(
        "/efi",
        "vda1",
        "vfat",
        "/",
        "rw,relatime",
        "rw,fmask=0077,dmask=0077",
        None,
    )]))
    .replace(
        r#""efi": null,"#,
        r#""efi": null, "esps": [{"device": "vda1", "mounted_at": "/efi"}],"#,
    );
    let b = built_from(&j, &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.lines()
            .any(|l| l.starts_with("mount -t vfat ")
                && l.ends_with(" /dev/vdb1 /mnt/bko-target/efi")),
        "{m}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("/efi") && n.contains("fstab has no line")),
        "{:?}",
        b.notes
    );
    // ostree: fstab's lines only.
    let j = bios_mbr_unlisted(&[("/srv/data", "vda1", "ext4", "/", "rw", "rw", None)])
        .replace(r#""efi": null,"#, r#""efi": null, "ostree": {},"#);
    said(&built_from(&j, &[]), "/srv/data", "ostree");
}

/// The noauto lines that are mounted for the restore all the same: /boot,
/// which the boot stage writes (a note says the backup has none of its
/// files); an x-systemd.automount line (the restored system mounts it at
/// the first access); one the source had mounted, though the backup
/// sources don't list it; and any, in a dump without backup sources (an
/// older one, which can't tell).
#[test]
fn the_noauto_lines_still_mounted_for_the_restore() {
    let line = |at: &str, o: &str| {
        format!(
            r#"{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "{at}", "type": "ext4", "options": "{o}", "freq": 0, "passno": 0, "resolves_to": "vda1"}},"#
        )
    };
    let mounted = |j: &str, at: &str| {
        let b = built_from(j, &[]);
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(&format!(" /dev/vdb1 /mnt/bko-target{at}\n")),
            "{at}: {m}{:?}",
            b.problems
        );
        b
    };
    let b = mounted(
        &bios_mbr_vda1(&line("/boot", "defaults,noauto"), None),
        "/boot",
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("/boot") && n.contains("none of its files")),
        "{:?}",
        b.notes
    );
    let b = mounted(
        &bios_mbr_vda1(&line("/mnt/auto", "noauto,x-systemd.automount"), None),
        "/mnt/auto",
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("noauto")),
        "{:?}",
        b.notes
    );
    // Mounted when dumped, but not a backup source (--only-disk's way).
    let j = bios_mbr_vda1(&line("/mnt/backup", "noauto"), Some("/mnt/backup")).replace(
        r#", {"path": "/mnt/backup", "from": "/mnt/backup", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}"#,
        "",
    );
    assert!(!j.contains(r#""path": "/mnt/backup""#));
    mounted(&j, "/mnt/backup");
    // No backup sources at all.
    let j = sample::bios_mbr().replace(
        r#""options": "defaults", "freq": 0, "passno": 2"#,
        r#""options": "noauto", "freq": 0, "passno": 2"#,
    );
    assert!(j.contains(r#""options": "noauto""#) && !j.contains("backup_sources"));
    mounted(&j, "/boot");
}

/// The unmounted noauto line that isn't mounted (the audit's test): a note
/// says it comes back empty, and that what the backup has under it is the
/// filesystem below's.
#[test]
fn an_unmounted_noauto_line_left_unmounted_is_said() {
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/mnt/backup", "type": "ext4", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": "vda1"},"#;
    let b = built_from(&bios_mbr_vda1(line, None), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains("/mnt/backup")
            && n.contains("made empty and not mounted")
            && n.contains("filesystem below")),
        "{:?}",
        b.notes
    );
    // Still made (empty, as the source's had what the backup can't give).
    let f = text(b.stage(Stage::Format));
    assert!(
        f.lines()
            .any(|l| l.starts_with("mke2fs ") && l.contains(" /dev/vdb1 ")),
        "{f}"
    );
}

/// The mount that stands in for an fstab line the dump couldn't resolve is
/// the one seen at the mount point: the last of two stacked there, and no
/// bind or alias of another.
#[test]
fn unresolved_fstab_fallback_takes_the_mount_seen_there() {
    let unresolved = (
        r#""passno": 1,
        "resolves_to": "vda1""#,
        r#""passno": 1,
        "resolves_to": null"#,
    );
    let mount_of =
        |repl: &[(&str, &str)]| text(built_from(&debian13_4kn_with(repl), &[]).stage(Stage::Mount));
    let want = mount_of(&[]);
    assert!(
        want.contains(" /dev/vdb1 /mnt/bko-target/boot/efi\n"),
        "{want}"
    );
    let other = r#""target": "/boot/efi", "source": "/dev/sdz1", "fstype": "vfat", "devno": "8:1", "device": "sdz1", "root": "/""#;
    // Another file system mounted there first, hidden under the ESP.
    let under = format!(r#"{other}}}, {{"target": "/boot/efi","#);
    assert_eq!(
        mount_of(&[unresolved, (r#""target": "/boot/efi","#, &under)]),
        want
    );
    // An alias listed after the ESP's own mount.
    let alias = format!(r#""available_bytes": 526209024}}, {{{other}, "alias_of": "/srv/esp""#);
    assert_eq!(
        mount_of(&[unresolved, (r#""available_bytes": 526209024"#, &alias)]),
        want
    );
}

/// fedora44's corpus dump with the backup sources a dump of it records
/// now (the VM's, batch 6 re-check): / and /home are subvolumes `root` and
/// `home` of vda3's btrfs, both on fstab lines, /boot is vda1.
fn fedora44_with_sources() -> Value {
    let mut v = crate::json::parse(&corpus_json("fedora44")).unwrap();
    assert!(
        v.at(&["storage", "backup_sources"])
            .is_none_or(Value::is_null)
    );
    v.at_mut(&["storage"]).unwrap().put(
        "backup_sources",
        crate::json::parse(
            r#"[{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/root"},
                {"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null},
                {"path": "/home", "from": "/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/home"}]"#,
        )
        .unwrap(),
    );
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
    let v = fedora44_with_sources();
    // Control: without --reformat, fstab's /home line mounts it, once.
    let b = built_from(&v.compact(), &[]);
    let m = text(b.stage(Stage::Mount));
    let home = |m: &str| {
        m.lines()
            .filter(|l| l.starts_with("mount ") && l.ends_with(" /mnt/bko-target/home"))
            .count()
    };
    assert_eq!(home(&m), 1, "{m}");
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("though fstab has no line")),
        "{:?}",
        b.notes
    );
    for to in ["xfs", "ext4"] {
        // As load does it (load/mod.rs): the layout edited, then planned.
        let r = crate::load::reformat::work_out(&v, &[("/".into(), to.into())]);
        let edited = crate::load::reformat::apply(v.clone(), &r).compact();
        let b = built_from(&edited, &["--reformat", &format!("/={to}")]);
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let m = text(b.stage(Stage::Mount));
        assert!(
            !m.contains("btrfs") && !m.contains("/mnt/bko-target/home"),
            "{to}: the mount stage mounts the old btrfs's /home on the new {to}\n{m}"
        );
        assert!(
            m.contains(&format!(
                "mount -t {to} -o defaults /dev/vdb3 /mnt/bko-target\n"
            )),
            "{to}: {m}"
        );
        assert!(
            b.notes
                .iter()
                .any(|n| n == &format!("fstab's /home: a directory of / now (--reformat /={to})")),
            "{to}: {:?}",
            b.notes
        );
        assert!(
            !b.notes
                .iter()
                .any(|n| n.contains("/home") && n.contains("no fstab line")),
            "{to}: {:?}",
            b.notes
        );
        // The restore still writes /home's files, into /'s directory.
        let rs = text(b.stage(Stage::Restore));
        assert!(!rs.contains("!/home"), "{to}: {rs}");
    }
}

/// cmds2-1's unlisted mounts under --reformat: one on another device than
/// the reformatted one is still mounted as the source had it; one on the
/// reformatted device outside the mount kept is not, and a note says so.
#[test]
fn audit_b6_recheck_unlisted_mounts_beside_a_reformat() {
    // vda1 (ext4) mounted at /mnt/pve/data with no fstab line; / (vda3,
    // btrfs, /boot inside it, so GRUB's: ext4 only) reformatted.
    let v = crate::json::parse(&bios_mbr_vda1("", Some("/mnt/pve/data"))).unwrap();
    let r = crate::load::reformat::work_out(&v, &[("/".into(), "ext4".into())]);
    let edited = crate::load::reformat::apply(v.clone(), &r).compact();
    let b = built_from(
        &edited,
        &[
            "--repo",
            "/srv/repo",
            "--password-file",
            "/run/pw",
            "--reformat",
            "/=ext4",
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains("mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/mnt/pve/data\n"),
        "{m}"
    );
    // vda1 mounted at /data by fstab and seen again at /mnt/pve/data with
    // no fstab line; --reformat /data=xfs: the second has no new mount.
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/data", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let j = bios_mbr_vda1(line, Some("/mnt/pve/data")).replacen(
        r#""mounts": ["#,
        r#""mounts": [{"target": "/data", "source": "/dev/vda1", "device": "vda1", "fstype": "ext4", "root": "/", "options": "rw,relatime", "super_options": "rw"}, "#,
        1,
    );
    let v = crate::json::parse(&j).unwrap();
    // Control: without --reformat, both are mounted.
    let b = built_from(&j, &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(" /dev/vdb1 /mnt/bko-target/data\n")
            && m.contains(" /dev/vdb1 /mnt/bko-target/mnt/pve/data\n"),
        "{m}"
    );
    let r = crate::load::reformat::work_out(&v, &[("/data".into(), "xfs".into())]);
    let edited = crate::load::reformat::apply(v.clone(), &r).compact();
    let b = built_from(&edited, &["--reformat", "/data=xfs"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains("mount -t xfs -o defaults /dev/vdb1 /mnt/bko-target/data\n"),
        "{m}"
    );
    assert!(!m.contains("/mnt/pve/data"), "{m}");
    assert!(
        b.notes.iter().any(|n| n.contains(
            "mounted at /mnt/pve/data with no fstab line, and --reformat makes vda1 xfs"
        )),
        "{:?}",
        b.notes
    );
}

/// fstab's `X-mount.subdir=` (or `X-mount.idmap=`): the restore's mount
/// would leave it out with libmount's other X-* options, and the backup's
/// files under that mount point would go back at the filesystem's root:
/// a problem.  A noauto line the source hadn't mounted (not in the backup,
/// not mounted for the restore) isn't one.
#[test]
fn fstab_view_options_are_a_problem() {
    let line = r#""options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let j = sample::bios_mbr();
    assert!(j.contains(line), "{j}");
    let sub = j.replace(
        line,
        &line.replace("\"defaults\"", "\"defaults,X-mount.subdir=data\""),
    );
    let b = built_from(&sub, &[]);
    assert_eq!(
        b.problems,
        vec!["fstab's /boot mounts with X-mount.subdir=data: a subdirectory or an ID-mapped view of its filesystem, which the restore's mount doesn't make (mount_options drops libmount's X-* options); the backup's files under /boot would go back at the filesystem's root or with other owners".to_string()]
    );
    assert!(!text(b.stage(Stage::Mount)).contains("X-mount"));
    assert!(built_from(&j, &[]).problems.is_empty());
}
