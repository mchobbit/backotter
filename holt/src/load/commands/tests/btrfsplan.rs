//! Tests of commands/btrfsplan.rs.

use super::{SrcMount, bios_mbr_unlisted, built_from, text};
use crate::load::commands::btrfsplan::{NotMade, nobara_updater_snapshot, timeshift_snapshot};
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage};

#[test]
fn timeshift_snapshots_are_told_apart() {
    use crate::load::shared::Mount;
    let m = |t: &str, s: &str| Mount {
        target: t.into(),
        subvol: s.into(),
    };
    let ms = [m("/", "@"), m("/home", "@home")];
    assert_eq!(
        timeshift_snapshot("timeshift-btrfs/snapshots/2026-11-14_10-00-01/@", &ms, &[]),
        Some("2026-11-14_10-00-01")
    );
    assert_eq!(
        timeshift_snapshot(
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@home",
            &ms,
            &[]
        ),
        Some("2026-11-14_10-00-01")
    );
    for p in [
        "timeshift-btrfs/snapshots/X/home",
        "timeshift-btrfs/snapshots/X/@/var",
        "timeshift-btrfs/snapshots//@",
        "timeshift-btrfs/X/@",
        "@/timeshift-btrfs/snapshots/X/@",
        "@snapshots/1/snapshot",
    ] {
        assert_eq!(timeshift_snapshot(p, &ms, &[]), None, "{p}");
    }
    // Mounted, or in the backup through a mount of the top level: not left out.
    let p = "timeshift-btrfs/snapshots/X/@";
    assert_eq!(
        timeshift_snapshot(p, &[m("/", "@"), m("/mnt/old", p)], &[]),
        None
    );
    assert_eq!(
        timeshift_snapshot(p, &[m("/", "@"), m("/mnt/top", "")], &[]),
        None
    );
}

/// `BigLinux`'s btrfs with two Timeshift snapshots of / (one read-only,
/// with a qgroup), Arch's @snapshots unmounted, another Timeshift-looking
/// subvolume mounted at /mnt/old, and @var made after them all.
fn timeshift_layout(default_id: u64) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let subs = [
        sub(256, "@rootfs", "null", false),
        sub(257, "@snapshots", "null", false),
        sub(
            258,
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@rootfs",
            "\"u256\"",
            true,
        ),
        sub(
            260,
            "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@rootfs",
            "\"u256\"",
            false,
        ),
        sub(
            261,
            "timeshift-btrfs/snapshots/2026-11-01_00-00-01/@",
            "null",
            false,
        ),
        sub(262, "@var", "null", false),
    ];
    sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
        )
        .replace(r#""default_subvolume": {"id": 5}, "quota_enabled": false, "qgroups": null"#, &format!(
            r#""default_subvolume": {{"id": {default_id}}}, "quota_enabled": true, "qgroups": [{{"qgroupid": "0/256", "parents": ["1/0"]}}, {{"qgroupid": "0/258", "parents": ["1/0"], "max_referenced": 1000}}, {{"qgroupid": "1/0", "parents": []}}]"#
        ))
        .replace(
            r#""resolves_to": "vda3"},"#,
            &format!(
                r#""resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/var", "type": "btrfs", "options": "subvol=@var", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/mnt/old", "type": "btrfs", "options": "subvol=timeshift-btrfs/snapshots/2026-11-01_00-00-01/@", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

/// Timeshift's snapshots (Decision 3 of docs/design/biglinux.md): not
/// in the backup, so neither their subvolumes nor their NAME
/// directories are made, nor their qgroups, IDs or read-only flags; one
/// note names them.  An unmounted subvolume that isn't one, and a
/// mounted one under timeshift-btrfs, are made as before.
#[test]
fn timeshift_snapshots_are_not_made() {
    let j = timeshift_layout(5);
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    for p in [
        "@rootfs",
        "@snapshots",
        "timeshift-btrfs/snapshots/2026-11-01_00-00-01/@",
        "@var",
    ] {
        assert!(
            f.contains(&format!("btrfs subvolume create {top}/{p}\n")),
            "{p} not made in\n{f}"
        );
    }
    assert!(
        f.contains(&format!(
            "mkdir -p {top}/timeshift-btrfs/snapshots/2026-11-01_00-00-01\n"
        )),
        "{f}"
    );
    assert!(
        !f.contains("2026-11-14") && !f.contains("2026-11-15") && !f.contains("subvolume snapshot"),
        "{f}"
    );
    // Their IDs burnt, so that the mounted one and @var keep theirs.
    for n in 258..=260 {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(
        !f.contains("placeholder-261") && !f.contains("placeholder-262"),
        "{f}"
    );
    // Quotas: / 's qgroup in 1/0; the left-out snapshot's not at all.
    assert!(
        f.contains(&format!(
            "btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n"
        )) && !f.contains("0/258"),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains("btrfs b7b7b7b7-0000-4000-8000-000000000003: 2 Timeshift snapshots (2026-11-14_10-00-01, 2026-11-15_10-00-01) are not in the backup; not made"), "{n}");
    assert_eq!(
        b.notes.iter().filter(|x| x.contains("Timeshift")).count(),
        1,
        "{n}"
    );
    assert!(!n.contains("snapshot of a subvolume that's gone"), "{n}");
    // Arch's @snapshots, mounted nowhere, is made empty, and the plan says so.
    assert!(n.contains("btrfs b7b7b7b7-0000-4000-8000-000000000003: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @snapshots"), "{n}");
    // No shared snapshot for them, and no read-only flag.
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("--exact") && !r.contains("timeshift"), "{r}");
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("timeshift") && !bt.contains("ro true"), "{bt}");
    // The default subvolume being one of them is a problem.
    let b = built_from(&timeshift_layout(258), &[]);
    assert_eq!(b.problems, vec!["btrfs b7b7b7b7-0000-4000-8000-000000000003: the default subvolume (ID 258) is a Timeshift snapshot, which isn't in the backup".to_string()]);
}

#[test]
fn nobara_updater_snapshots_are_told_apart() {
    use crate::load::shared::Mount;
    let m = |t: &str, s: &str| Mount {
        target: t.into(),
        subvol: s.into(),
    };
    let ms = [m("/", "@"), m("/home", "@home")];
    let job = "0123456789abcdef0123456789abcdef";
    for name in ["saved", "root", "displaced"] {
        let p = format!(".nobara-updater/{job}/{name}");
        assert_eq!(nobara_updater_snapshot(&p, &ms, &[]), Some(job), "{p}");
        assert_eq!(
            NotMade::of(&p, &ms, &[]),
            Some((NotMade::NobaraUpdater, job))
        );
    }
    for p in [
        ".nobara-updater/1/root",
        ".nobara-updater/0123456789ABCDEF0123456789ABCDEF/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef0/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef/other",
        ".nobara-updater/0123456789abcdef0123456789abcdef/root/var",
        ".nobara-updater/0123456789abcdef0123456789abcdef",
        "@/.nobara-updater/0123456789abcdef0123456789abcdef/root",
        "nobara-updater/0123456789abcdef0123456789abcdef/root",
    ] {
        assert_eq!(nobara_updater_snapshot(p, &ms, &[]), None, "{p}");
    }
    // The recovery boot's / (update_recovery.py's rootflags=subvol=), or in
    // the backup through a mount of the top level: not left out.
    let p = format!(".nobara-updater/{job}/root");
    assert_eq!(nobara_updater_snapshot(&p, &[m("/", &p)], &[]), None);
    assert_eq!(
        nobara_updater_snapshot(&p, &[m("/", "@"), m("/mnt/top", "")], &[]),
        None
    );
    // Timeshift's are still Timeshift's.
    assert_eq!(
        NotMade::of("timeshift-btrfs/snapshots/X/@", &ms, &[]),
        Some((NotMade::Timeshift, "X"))
    );
}

/// Nobara 44's btrfs after two updates with nobara-updater's recovery
/// (docs/design/nobara.md, gap (a)): each job's `saved` (read-only, a
/// snapshot of /, with a qgroup) and `root` (a snapshot of `saved`) under
/// `.nobara-updater/JOB/`, mounted nowhere; a subvolume under
/// `.nobara-updater` that isn't a job's; @var made after them all.  `ROOT`:
/// the subvolume fstab mounts at /.
fn nobara_updater_layout(default_id: u64, root: &str) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let (j1, j2) = (NOBARA_JOB1, NOBARA_JOB2);
    let subs = [
        sub(256, "@rootfs", "null", false),
        sub(
            258,
            &format!(".nobara-updater/{j1}/saved"),
            "\"u256\"",
            true,
        ),
        sub(
            259,
            &format!(".nobara-updater/{j1}/root"),
            "\"u258\"",
            false,
        ),
        sub(
            260,
            &format!(".nobara-updater/{j2}/saved"),
            "\"u256\"",
            true,
        ),
        sub(
            261,
            &format!(".nobara-updater/{j2}/root"),
            "\"u260\"",
            false,
        ),
        sub(262, ".nobara-updater/manual/root", "\"u256\"", false),
        sub(263, "@var", "null", false),
    ];
    sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
        )
        .replace(r#""default_subvolume": {"id": 5}, "quota_enabled": false, "qgroups": null"#, &format!(
            r#""default_subvolume": {{"id": {default_id}}}, "quota_enabled": true, "qgroups": [{{"qgroupid": "0/256", "parents": ["1/0"]}}, {{"qgroupid": "0/258", "parents": ["1/0"]}}, {{"qgroupid": "1/0", "parents": []}}]"#
        ))
        .replace(
            r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
            &format!(
                r#""options": "defaults,subvol={root}", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/var", "type": "btrfs", "options": "subvol=@var", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

const NOBARA_JOB1: &str = "0123456789abcdef0123456789abcdef";

const NOBARA_JOB2: &str = "fedcba9876543210fedcba9876543210";

/// nobara-updater's recovery snapshots (docs/design/nobara.md, gap (a)):
/// not in the backup, so, as Timeshift's, neither their subvolumes nor
/// their JOB directories are made, nor their qgroups, IDs or read-only
/// flags; one note names the jobs.  Another subvolume under
/// `.nobara-updater`, mounted nowhere, is made empty as before, and a note
/// says so.  Booted into a recovery root, that one is made (it's /), as a
/// plain subvolume: its `saved` isn't made.
#[test]
fn nobara_updater_snapshots_are_not_made() {
    let (j1, j2) = (NOBARA_JOB1, NOBARA_JOB2);
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let j = nobara_updater_layout(5, "@rootfs");
    assert_eq!(j.matches(".nobara-updater/").count(), 5, "{j}");
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/{fsu}");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@rootfs\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@var\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!(
            "btrfs subvolume snapshot {top}/@rootfs {top}/.nobara-updater/manual/root\n"
        )),
        "{f}"
    );
    // Neither the jobs' subvolumes nor their directories.
    assert!(!f.contains(j1) && !f.contains(j2), "{f}");
    // Their IDs burnt, so that the others keep theirs.
    for n in 258..=261 {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(!f.contains("placeholder-262"), "{f}");
    assert!(
        f.contains(&format!(
            "btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n"
        )) && !f.contains("0/258"),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 nobara-updater recovery jobs ({j1}, {j2}): their snapshots are not in the backup; not made"
        )),
        "{n}"
    );
    assert_eq!(
        b.notes
            .iter()
            .filter(|x| x.contains("recovery job"))
            .count(),
        1,
        "{n}"
    );
    // Their recovery entries, restored with /boot, boot nothing now.
    assert!(n.contains(&format!("btrfs {fsu}: nobara-updater's recovery entries (/boot/loader/entries/nobara-recovery-{j1}.conf and /boot/nobara-updater/{j1}/; /boot/loader/entries/nobara-recovery-{j2}.conf and /boot/nobara-updater/{j2}/), restored with /boot, boot nothing: their root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove them; delete them, and unset nobara_fallback in /boot/grub2/grubenv if it is set")), "{n}");
    assert!(!n.contains("recovery root"), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): .nobara-updater/manual/root")), "{n}");
    assert!(
        !n.contains("snapshot of a subvolume that's gone") && !n.contains("which isn't made"),
        "{n}"
    );
    // No shared snapshot for them, and no read-only flag.
    let r = text(b.stage(Stage::Restore));
    assert!(
        !r.contains("--exact") && !r.contains(j1) && !r.contains(j2),
        "{r}"
    );
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains(j1) && !bt.contains(j2) && !bt.contains("ro true"),
        "{bt}"
    );
    // One job alone: "snapshot ... is".
    let one = j.replace(&format!("{j2}/"), "manual2/");
    let b1 = built_from(&one, &[]);
    assert!(
        b1.notes.iter().any(|x| x
            == &format!(
                "btrfs {fsu}: 1 nobara-updater recovery job ({j1}): its snapshots are not in the backup; not made"
            )),
        "{:?}",
        b1.notes
    );
    // The default subvolume being one of them is a problem.
    let b = built_from(&nobara_updater_layout(259, "@rootfs"), &[]);
    assert_eq!(
        b.problems,
        vec![format!(
            "btrfs {fsu}: the default subvolume (ID 259) is a Nobara updater snapshot, which isn't in the backup"
        )]
    );
    // Booted into job 1's recovery root: that one is made, as a plain
    // subvolume (its `saved` isn't); @rootfs, mounted nowhere now, empty.
    let rec = format!("/.nobara-updater/{j1}/root");
    let b = built_from(&nobara_updater_layout(5, &rec), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains(&format!("mkdir -p {top}/.nobara-updater/{j1}\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!(
            "btrfs subvolume create {top}/.nobara-updater/{j1}/root\n"
        )),
        "{f}"
    );
    assert!(
        !f.contains(&format!("{j1}/saved")) && !f.contains(j2),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: .nobara-updater/{j1}/root was a snapshot of .nobara-updater/{j1}/saved, which isn't made (not in the backup); it's made as a plain subvolume")), "{n}");
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 nobara-updater recovery jobs ({j1}, {j2}): their snapshots are not in the backup; not made"
        )),
        "{n}"
    );
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 subvolumes are made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @rootfs, .nobara-updater/manual/root"
        )),
        "{n}"
    );
    // The booted job's entry boots the restored root; job 2's, nothing.
    assert!(n.contains(&format!("btrfs {fsu}: the source ran from nobara-updater's recovery root .nobara-updater/{j1}/root (at /), restored there: its entry nobara-recovery-{j1} boots it; an entry whose root is one made empty (@rootfs, .nobara-updater/manual/root) boots an empty root")), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: nobara-updater's recovery entry (/boot/loader/entries/nobara-recovery-{j2}.conf and /boot/nobara-updater/{j2}/), restored with /boot, boots nothing: its root")), "{n}");
    assert!(!n.contains(&format!("nobara-recovery-{j1}.conf")), "{n}");
}

/// After a rollback (update_btrfs.py's `restore_root_layout`): the
/// recovered root took @rootfs's name (a new ID, a snapshot of the job's
/// `saved`), and the old @rootfs (ID 256) is the job's `displaced`, with
/// `saved` beside it.  Neither is made; @rootfs is made as a plain
/// subvolume (its origin `saved` isn't made), and the IDs below it,
/// 256 included, are burnt so that it keeps its own.
#[test]
fn nobara_updater_displaced_root_is_not_made() {
    let j1 = NOBARA_JOB1;
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let subs = [
        sub(
            256,
            &format!(".nobara-updater/{j1}/displaced"),
            "null",
            false,
        ),
        sub(
            258,
            &format!(".nobara-updater/{j1}/saved"),
            "\"u256\"",
            true,
        ),
        sub(259, "@rootfs", "\"u258\"", false),
    ];
    let j = sample::bios_mbr().replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
    );
    assert!(j.contains("displaced"), "{j}");
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/{fsu}");
    for n in [256, 257, 258] {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@rootfs\n")) && !f.contains(j1),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: 1 nobara-updater recovery job ({j1}): its snapshots are not in the backup; not made")), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: @rootfs was a snapshot of .nobara-updater/{j1}/saved, which isn't made (not in the backup); it's made as a plain subvolume")), "{n}");
    assert!(n.contains(&format!("nobara-recovery-{j1}.conf")), "{n}");
    assert!(!n.contains("made empty"), "{n}");
}

/// The sample with btrfs subvolumes @nasv (on a noauto fstab line at
/// /mnt/nasv, not mounted when the source was dumped), a read-only
/// snapshot of it at the top level and one nested in it; with TOP, the top
/// level mounted at /mnt/btr_pool by an fstab line, a backup source.
fn btrfs_noauto_subvol(top: bool) -> String {
    let pool = (
        "/mnt/btr_pool",
        "vda3",
        "btrfs",
        "/",
        "rw,relatime",
        "rw,space_cache=v2,subvolid=5,subvol=/",
        Some("/"),
    );
    let on: Vec<SrcMount<'_>> = if top { vec![pool] } else { vec![] };
    let nasv = "423e17ca-b86e-4147-8a7a-d8e7ec7f71aa";
    let mut fstab = String::from(
        r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/nasv", "type": "btrfs", "options": "noauto,subvol=@nasv", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
    );
    if top {
        fstab += r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/btr_pool", "type": "btrfs", "options": "subvolid=5", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    }
    let root = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    let j = bios_mbr_unlisted(&on);
    assert!(j.contains(root));
    j.replace(root, &format!("{root}{fstab}")).replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        &format!(
            r#""subvolumes": [{{"id": 256, "gen": 86, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "uuid": "e3af679a-2461-d144-86b0-1f6a6e42200f", "properties": {{"compression": "zstd"}}}},
              {{"id": 257, "gen": 85, "top_level": 5, "path": "<FS_TREE>/@nasv", "readonly": false, "uuid": "{nasv}"}},
              {{"id": 258, "gen": 84, "top_level": 5, "path": "<FS_TREE>/@nasv-snap1", "readonly": true, "uuid": "507271af-6a86-a841-a4f4-8dce97546ae7", "parent_uuid": "{nasv}"}},
              {{"id": 259, "gen": 85, "top_level": 257, "path": "<FS_TREE>/@nasv/.snaps/s1", "readonly": true, "uuid": "0bb5b7f7-2992-624f-b78e-c9cce9a2650d", "parent_uuid": "{nasv}"}}],"#
        ),
    )
}

/// A btrfs subvolume on a noauto fstab line the source hadn't mounted is
/// in the backup all the same when another mount shows it: the top level
/// at /mnt/btr_pool holds it at /mnt/btr_pool/@nasv.  It is restored from
/// there, not left out as an alias of a mount the restore doesn't make
/// (that dropped its only copy: 0 of 22 files on a VM), and so are its
/// snapshots, from the paths the backup has.  /mnt/nasv isn't
/// mounted (cmds2-7), and the note says where its files come from.  With
/// no such mount, it is made empty and the note says so, as before.
#[test]
fn a_noauto_btrfs_subvolume_shown_by_the_top_level_is_restored_from_there() {
    let repo = ["--repo", "/r", "--password-file", "/k/pw"];
    let b = built_from(&btrfs_noauto_subvol(true), &repo);
    let m = text(b.stage(Stage::Mount));
    let r = text(b.stage(Stage::Restore));
    assert!(
        m.contains(" /dev/vdb3 /mnt/bko-target/mnt/btr_pool\n") && !m.contains("/mnt/nasv"),
        "{m}"
    );
    // Nothing of /mnt/btr_pool/@nasv is left out, its nested snapshot
    // included: with @nasv not mounted for the restore, nothing is made
    // before them to snapshot, and they come back as full copies, as any
    // snapshot of an unmounted subvolume does.
    assert!(!r.contains("!/mnt/btr_pool/@nasv"), "{r}");
    assert!(!r.contains("/mnt/nasv"), "{r}");
    for p in ["@nasv-snap1", "@nasv/.snaps/s1"] {
        assert!(
            b.notes.iter().any(|n| n.contains(&format!(
                "{p}: nothing restored before it to make it from, so it is restored as a full copy"
            ))),
            "{p}: {:?}",
            b.notes
        );
    }
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/nasv")).collect();
    assert_eq!(notes.len(), 1, "{:?}", b.notes);
    assert!(
        notes[0].contains("its files come back through /mnt/btr_pool/@nasv")
            && !notes[0].contains("has none of its files"),
        "{}",
        notes[0]
    );
    // No mount shows it: not in the backup, made empty, and said so.
    let b = built_from(&btrfs_noauto_subvol(false), &repo);
    let m = text(b.stage(Stage::Mount));
    assert!(!m.contains("/mnt/nasv"), "{m}");
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/nasv")).collect();
    assert_eq!(notes.len(), 1, "{:?}", b.notes);
    assert!(
        notes[0].contains("the backup has none of its files"),
        "{}",
        notes[0]
    );
    // The general note names its snapshots, not @nasv again (the noauto
    // line's note says it's made empty).
    assert!(b.notes.iter().any(|n| n.ends_with("made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @nasv-snap1, @nasv/.snaps/s1")), "{:?}", b.notes);
}

/// The btrfs top level mounted with no fstab line (at /mnt/top), by
/// subvolid=5 (load/unlisted.rs `unlisted_options`): the shared
/// snapshots' and aliases' plan knows the mount stage mounts it, so the
/// restore leaves out the root's subvolume seen again under it, as it does
/// when an fstab line mounts it there.
#[test]
fn an_unlisted_btrfs_mount_is_in_the_btrfs_plan() {
    let unit = bios_mbr_unlisted(&[(
        "/mnt/top",
        "vda3",
        "btrfs",
        "/",
        "rw,relatime",
        "rw,space_cache=v2,subvolid=5,subvol=/",
        Some("/"),
    )]);
    let line = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/top", "type": "btrfs", "options": "subvol=/", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    let fstab = unit.replace(r#""fstab": ["#, &format!(r#""fstab": [{line}"#));
    let opts = ["--repo", "/srv/repo", "--password-file", "/run/pw"];
    let (u, f) = (built_from(&unit, &opts), built_from(&fstab, &opts));
    assert!(
        u.problems.is_empty() && f.problems.is_empty(),
        "{:?} {:?}",
        u.problems,
        f.problems
    );
    let mu = text(u.stage(Stage::Mount));
    assert!(
        mu.contains("\nmount -t btrfs -o subvolid=5 /dev/vdb3 /mnt/bko-target/mnt/top\n"),
        "{mu}"
    );
    let (ru, rf) = (text(u.stage(Stage::Restore)), text(f.stage(Stage::Restore)));
    assert!(
        rf.contains("/mnt/top/@rootfs"),
        "the control leaves out no alias:\n{rf}"
    );
    assert_eq!(ru, rf);
}
