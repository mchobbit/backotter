//! Tests of commands/sharing.rs: the snapshots that share their files with a
//! subvolume restored before them, and the paths left out of the restore.

use super::{
    BTRFS_UUID, add_fstab, btrfs_line, built_from, corpus, corpus_json, renamed_all, set,
    subvolume, text, with_subvolumes,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::sharing::snapshot_path;
#[cfg(target_os = "linux")]
use crate::load::shared::mounted_tests::Bench;

#[test]
fn snapshot_paths() {
    // autorewritten
    let two = "/.snapshots/2/snapshot";
    for (snapshot, path, id, inside) in [
        ("latest", two, "latest", two),
        (
            "latest:/mnt/src",
            two,
            "latest",
            "/mnt/src/.snapshots/2/snapshot",
        ),
        ("1a2b:/mnt/src/", "/", "1a2b", "/mnt/src"),
        ("1a2b:/", "/home", "1a2b", "/home"),
    ] {
        assert_eq!(
            snapshot_path(snapshot, path),
            (id.into(), inside.into()),
            "{snapshot} {path}"
        );
    }
}

/// format without --repo plans what restore with it does.
#[test]
fn shared_snapshots_whatever_the_stage() {
    // autorewritten
    let tumbleweed = corpus("tumbleweed");
    let two = ".snapshots/2/snapshot";
    let from_src = ["--repo", "/r", "--snapshot", "latest:/mnt/src"];
    let format = |args: &[&str]| text(built_from(&tumbleweed, args).stage(Stage::Format));
    assert_lacks!(format(&[]), two);
    assert_eq!(format(&[]), format(&from_src));
    let copied = format(&["--repo", "/r", "--btrfs-snapshots", "copy"]);
    assert_has!(copied, format!("@/{two}"));

    let restore = text(built_from(&tumbleweed, &from_src).stage(Stage::Restore));
    assert_has!(restore, format!(" --from latest:/mnt/src/{two} "));
    assert_has!(restore, " --clone-at /mnt/src --clone-from @/");
}

// A subvolume `home` left in a btrfs whose top level is /, mounted at
// /mnt/oldhome: /home shows it again.

/// `bios_mbr` so, with vda1's ext4 mounted at `EXT4_AT`.
fn with_an_alias_at_home(ext4_at: &str) -> Value {
    let mut v = with_subvolumes(&[subvolume(256, "home", 0, false)]);
    set(&mut v, "storage.fstab.0.options", "defaults");
    set(&mut v, "storage.fstab.1.file", ext4_at);
    add_fstab(&mut v, [btrfs_line("/mnt/oldhome", "subvol=home")]);
    v
}

/// The lines of the files that the restore of `with_an_alias_at_home` writes:
/// its globs.
#[track_caller]
fn globs(ext4_at: &str) -> Vec<String> {
    // autorewritten
    let args = ["--repo", "/srv/repo", "--password-file", "/run/pw"];
    let b = built_from(&with_an_alias_at_home(ext4_at), &args);
    assert_empty!(b.problems);
    // The ext4 is mounted there before the restore, which fills it.
    let mounts = text(b.stage(Stage::Mount));
    assert_has!(mounts, format!("/dev/vdb1 /mnt/bko-target{ext4_at}\n"));
    let steps = b.stage(Stage::Restore).iter();
    let written = steps.filter_map(|c| c.write.as_ref().and(c.stdin.as_ref()));
    let lines = written.flat_map(|text| text.lines());
    lines.map(str::to_string).collect()
}

/// With nothing else on /home, the top level does show the subvolume there
/// again, and it is left out: the file is all exclusions.
#[test]
fn an_alias_is_left_out_of_the_restore() {
    let globs = globs("/boot");
    assert_one_is!(globs, "!/home/**");
    assert!(globs.iter().all(|g| g.starts_with('!')), "{globs:?}");
}

/// Another file system (ext4) mounted at /home: the backup holds that file
/// system's files there, so the restore must not leave them out as an alias's
/// (btrfs-snapshots.md "Words", Alias: "no mount covers that path"; compare.py's
/// `btrfs_aliases()` counts every mount).
#[test]
fn another_file_systems_files_on_an_alias_path_are_restored() {
    assert_lacks!(globs("/home"), "!/home");
}

/// Audit meta-1, the glob file itself: an ext4 mounted below the alias
/// /home is let through again right after `!/home/**`, and since that is
/// a glob without `!`, the file starts with `**` (else it would let
/// through nothing else).
#[test]
fn a_mount_below_an_alias_is_let_through_after_it() {
    let globs = globs("/home/data");
    assert_eq!(globs[0], "**", "{globs:?}");
    let alias = globs.iter().position(|g| g == "!/home/**").unwrap();
    let after = &globs[alias + 1..alias + 3];
    assert_eq!(after, ["/home/data/**", "/home/data"]);
}

// Tumbleweed's shared snapshots, on a bench (`mounted_tests::Bench`).

/// The shared snapshot, of the ID 265.
#[cfg(target_os = "linux")]
const TWO: &str = "@/.snapshots/2/snapshot";

/// The restore stage of the tumbleweed dump V up to the end of its shared
/// snapshots, and a bench with what format makes and the main restore leaves:
/// /.snapshots/2/snapshot an empty plain directory.
#[cfg(target_os = "linux")]
fn tumbleweeds_snapshots(name: &str, v: &str) -> (Bench, Vec<Cmd>) {
    // autorewritten
    let fs = ("bc000000-0000-4000-8000-000000000004", BTRFS_UUID);
    let b = built_from(&renamed_all(v, &[fs]), &["--repo", "/srv/repo"]);
    assert_empty!(b.problems);
    let restore = b.stage(Stage::Restore);
    let is_end = |c: &Cmd| c.argv.first().is_some_and(|a| a == "umount");
    let end = restore.iter().position(is_end).unwrap();
    let bench = Bench::new(name);
    bench.write("next", "264");
    bench.subvolume("@/.snapshots/1/snapshot");
    std::fs::create_dir_all(bench.top(TWO)).unwrap();
    (bench, restore[..=end].to_vec())
}

/// Try again and Go on run the restore stage again (`--only restore`) over
/// what a failed attempt left: the shared snapshot, begun, under its temporary
/// name.  As dumped, and with the snapshot three IDs higher (snapshots deleted
/// since).
#[cfg(target_os = "linux")]
#[test]
fn a_failed_shared_snapshot_restore_can_be_run_again() {
    // autorewritten
    for id in [265, 268] {
        let its_id = (r#""id": 265,"#, &*format!(r#""id": {id},"#));
        let v = renamed_all(&corpus_json("tumbleweed"), &[its_id]);
        let (bench, steps) = tumbleweeds_snapshots(&format!("rerun-{id}"), &v);
        let failure = || {
            let mut runs = steps.iter().map(|c| bench.run(c));
            runs.find(|(code, _)| *code != Some(0))
        };
        bench.write("why", "sftp: connection lost");
        bench.write("bad", "latest:/.snapshots/2/snapshot\n");
        let (_, err) = failure().expect("the snapshot's restore fails");
        assert_has!(err, "sftp: connection lost");
        assert_eq!(bench.id(TWO), None, "{err}");

        bench.write("bad", "");
        assert_eq!(failure(), None);
        assert_eq!(bench.id(TWO), Some(id));
        assert_eq!(bench.names(), ["@"]);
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
    // autorewritten
    let (bench, steps) = tumbleweeds_snapshots("again", &corpus_json("tumbleweed"));
    assert_has!(text(&steps), "qgroup create 1/0");
    for (when, clones) in [("first", 1), ("again", 0), ("after a reboot", 1)] {
        if when == "after a reboot" {
            bench.write("run/bko-holt/btrfs.whole", "");
        }
        for step in &steps {
            let (code, out) = bench.run(step);
            assert_eq!(code, Some(0), "{when}: {}{out}", step.shell());
        }
        let restores = bench.log("restore").into_iter();
        let cloned = restores.filter(|l| l.contains(" --clone-from "));
        assert_eq!(cloned.count(), clones, "{when}");
        assert_eq!(bench.id(TWO), Some(265), "{when}");
        assert!(bench.is_ro(TWO), "{when}");
    }
}
