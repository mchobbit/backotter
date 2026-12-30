//! Tests of commands/sharing.rs.

use super::{built_from, text};
use crate::load::Stage;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::sharing::snapshot_path;
use crate::load::layout::sample;
#[cfg(target_os = "linux")]
use crate::load::shared::mounted_tests::Bench;

#[test]
fn snapshot_paths() {
    assert_eq!(
        snapshot_path("latest", "/.snapshots/2/snapshot"),
        ("latest".into(), "/.snapshots/2/snapshot".into())
    );
    assert_eq!(
        snapshot_path("latest:/mnt/src", "/.snapshots/2/snapshot"),
        ("latest".into(), "/mnt/src/.snapshots/2/snapshot".into())
    );
    assert_eq!(
        snapshot_path("1a2b:/mnt/src/", "/"),
        ("1a2b".into(), "/mnt/src".into())
    );
    assert_eq!(
        snapshot_path("1a2b:/", "/home"),
        ("1a2b".into(), "/home".into())
    );
}

#[test]
fn shared_snapshots_whatever_the_stage() {
    // format without --repo plans what restore with it does.
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    let fmt = |extra: &[&str]| {
        let b = built_from(&j, extra);
        text(b.stage(Stage::Format))
    };
    let a = fmt(&[]);
    assert_eq!(a, fmt(&["--repo", "/r", "--snapshot", "latest:/mnt/src"]));
    assert!(!a.contains(".snapshots/2/snapshot"), "{a}");
    assert!(
        fmt(&["--repo", "/r", "--btrfs-snapshots", "copy"]).contains("@/.snapshots/2/snapshot")
    );
    let r = text(
        built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]).stage(Stage::Restore),
    );
    assert!(
        r.contains(" --from latest:/mnt/src/.snapshots/2/snapshot "),
        "{r}"
    );
    assert!(r.contains(" --clone-at /mnt/src --clone-from @/"), "{r}");
}

/// A subvolume `home` left in a btrfs whose top level is /, mounted at
/// /mnt/oldhome, while another file system (ext4) is mounted at /home, or
/// below it: the backup holds that file system's files at those paths, so
/// the restore must not leave them out as an alias's (btrfs-snapshots.md
/// "Words", Alias: "no mount covers that path"; compare.py's
/// `btrfs_aliases()` counts every mount).
#[test]
fn another_file_systems_files_on_an_alias_path_are_restored() {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let top_level_root = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/home", "readonly": false}],"#,
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                   {{"spec": "UUID={fs}", "file": "/mnt/oldhome", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    let built = |j: &str| {
        let b = built_from(j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b
    };
    // Control: nothing else on /home, so the top level does show the
    // subvolume there again, and it is left out.
    let r = text(built(&top_level_root).stage(Stage::Restore));
    assert!(r.contains("\n!/home/**\n"), "{r}");

    let mut lost = Vec::new();
    // vda1 (ext4) at /home, then below it.
    for at in ["/home", "/home/data"] {
        let b = built(&top_level_root.replace(
            r#""file": "/boot", "type": "ext4""#,
            &format!(r#""file": "{at}", "type": "ext4""#),
        ));
        // The ext4 is mounted there before the restore, which fills it.
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(&format!("/dev/vdb1 /mnt/bko-target{at}\n")),
            "{m}"
        );
        let r = text(b.stage(Stage::Restore));
        if r.contains("\n!/home/**\n") && !r.contains(&format!("\n{at}/**\n")) {
            lost.push(format!(
                "the ext4 mounted at {at} is left out of the restore (!/home/**):\n{r}"
            ));
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

/// Tumbleweed's restore stage up to the end of its shared snapshots, on a bench
/// (`mounted_tests::Bench`) with what format makes and the main restore leaves:
/// /.snapshots/2/snapshot an empty plain directory.  With READS its dump.
#[cfg(target_os = "linux")]
fn tumbleweeds_snapshots(name: &str, reads: impl Fn(String) -> String) -> (Bench, Vec<Cmd>) {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap()
    .replace(
        "bc000000-0000-4000-8000-000000000004",
        "b7b7b7b7-0000-4000-8000-000000000003",
    );
    let b = built_from(&reads(j), &["--repo", "/srv/repo"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let cmds = b.stage(Stage::Restore);
    let ends = |c: &Cmd| c.argv.first().is_some_and(|a| a == "umount");
    let end = cmds.iter().position(ends).unwrap();
    let t = Bench::new(name);
    t.write("next", "264");
    t.subvolume("@/.snapshots/1/snapshot");
    std::fs::create_dir_all(t.top("@/.snapshots/2/snapshot")).unwrap();
    (t, cmds[..=end].to_vec())
}

/// Try again and Go on run the restore stage again (`--only restore`) over
/// what a failed attempt left: the shared snapshot, begun, under its temporary
/// name.  As dumped, and with the snapshot three IDs higher (snapshots deleted
/// since).
#[cfg(target_os = "linux")]
#[test]
fn a_failed_shared_snapshot_restore_can_be_run_again() {
    let two = "@/.snapshots/2/snapshot";
    for id in [265, 268] {
        let higher = |j: String| j.replace(r#""id": 265,"#, &format!(r#""id": {id},"#));
        let (t, cmds) = tumbleweeds_snapshots(&format!("rerun-{id}"), higher);
        let failed = || cmds.iter().map(|c| t.run(c)).find(|x| x.0 != Some(0));
        t.write("why", "sftp: connection lost");
        t.write("bad", "latest:/.snapshots/2/snapshot\n");
        let (_, err) = failed().expect("the snapshot's restore fails");
        assert!(
            err.contains("sftp: connection lost") && t.id(two).is_none(),
            "{err}"
        );
        t.write("bad", "");
        assert_eq!(failed(), None);
        assert_eq!(t.id(two), Some(id));
        assert_eq!(t.names(), ["@"]);
    }
}

/// Audit meta-3, as the VM re-run found it: the restore stage run again over a
/// complete one, in the same session and after a reboot (Go on), which forgets
/// that the snapshot is whole.  The bench has what a real btrfs refuses: a
/// restore over a read-only subvolume, moving one, and a qgroup or a membership
/// made again.  The stage passes, the snapshot stays the one it was (its ID),
/// and is read-only at the end; only after the reboot is it made exact again.
#[cfg(target_os = "linux")]
#[test]
fn a_shared_snapshot_restore_run_again_keeps_the_snapshot() {
    let two = "@/.snapshots/2/snapshot";
    let (t, cmds) = tumbleweeds_snapshots("again", |j| j);
    assert!(
        cmds.iter()
            .any(|c| c.argv.join(" ").contains("qgroup create 1/0"))
    );
    for (how, exact) in [("first", 1), ("again", 0), ("after a reboot", 1)] {
        if how == "after a reboot" {
            t.write("run/bko-holt/btrfs.whole", "");
        }
        for c in &cmds {
            let (code, out) = t.run(c);
            assert_eq!(code, Some(0), "{how}: {}{out}", c.shell());
        }
        let its = t.log("restore").into_iter();
        let its = its.filter(|l| l.contains(" --clone-from "));
        assert_eq!((its.count(), t.id(two)), (exact, Some(265)), "{how}");
        assert!(t.is_ro(two), "{how}");
    }
}

/// Audit meta-1, the glob file itself: an ext4 mounted below the alias
/// /home is let through again right after `!/home/**`, and since that is
/// a glob without `!`, the file starts with `**` (else it would let
/// through nothing else); with nothing below the alias the file is as it
/// was, all exclusions.
#[test]
fn a_mount_below_an_alias_is_let_through_after_it() {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let top_level_root = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/home", "readonly": false}],"#,
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                   {{"spec": "UUID={fs}", "file": "/mnt/oldhome", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    let glob_lines = |j: &str| -> Vec<String> {
        let b = built_from(j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let w = b
            .stage(Stage::Restore)
            .iter()
            .find_map(|c| {
                c.write
                    .as_ref()
                    .and(c.stdin.as_ref())
                    .filter(|s| s.contains("!/home/**"))
                    .cloned()
            })
            .expect("the glob file");
        w.lines().map(str::to_string).collect()
    };
    let plain = glob_lines(&top_level_root);
    assert!(plain.iter().all(|g| g.starts_with('!')), "{plain:?}");
    let below = glob_lines(&top_level_root.replace(
        r#""file": "/boot", "type": "ext4""#,
        r#""file": "/home/data", "type": "ext4""#,
    ));
    assert_eq!(below[0], "**", "{below:?}");
    let at = below.iter().position(|g| g == "!/home/**").unwrap();
    assert_eq!(
        below[at + 1..at + 3],
        ["/home/data/**", "/home/data"],
        "{below:?}"
    );
}
