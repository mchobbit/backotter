//! Tests of commands/btrfs.rs.

use super::{
    BTRFS_UUID, add_fstab, btrfs_line, btrfs_top_dir, built_from, built_on, changed, corpus,
    corpus_json, err_of, every_command, fakes, partition_content, run_script, set, subvolume_plan,
    swapped, text, told, with_subvolumes,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::btrfs::btrfs_top;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::sample;
use crate::load::unflag::Walked;
use crate::load::{RUN_DIR, Stage, shell_quote, snapshots};
use crate::testutil::TempDir;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn format_text(b: &Built) -> String {
    text(b.stage(Stage::Format))
}

// A layout's btrfs UUID is one word under `RUN_DIR/btrfs` in every stage that
// mounts its top level: a `..` or `/` in it can't take the mount out
// (ext-audit 002).

/// A real fsid stays as it is.
#[test]
fn btrfs_top_stays_under_run_dir() {
    // autorewritten
    for (uuid, dir) in [
        (BTRFS_UUID, BTRFS_UUID),
        (
            "B7B7B7B7-0000-4000-8000-000000000003",
            "B7B7B7B7-0000-4000-8000-000000000003",
        ),
        ("../../x", ".._.._x"),
        ("..", "fs"),
        ("", "fs"),
    ] {
        assert_eq!(btrfs_top(uuid), format!("{RUN_DIR}/btrfs/{dir}"), "{uuid}");
    }
}

/// A UUID that leads out of `RUN_DIR/btrfs`, and the mount point it gets.
const LEADS_OUT: &str = "../../../etc";
const KEPT_IN: &str = "/btrfs/.._.._.._etc";

#[track_caller]
fn assert_kept_in(script: &str) {
    assert_lacks!(script, "/btrfs/../");
    assert_lacks!(script, " /etc\n");
}

/// The format stage makes its subvolumes, the boot stage sets the top level's
/// read-only flag, also under --only boot.
#[test]
fn a_uuid_that_leads_out_is_kept_in_by_the_format_and_boot_stages() {
    // autorewritten
    let j = sample::bios_mbr()
        .replace(BTRFS_UUID, LEADS_OUT)
        .replace(r#""readonly": false"#, r#""readonly": true"#);
    let top_readonly = [("storage.btrfs.0.top_level", r#"{"readonly": true}"#)];
    let v = changed(&j, &top_readonly);
    for extra in [&[][..], &["--only", "boot"]] {
        let b = built_from(&v, extra);
        let format = format_text(&b);
        assert_has!(format, format!("mkdir -p {RUN_DIR}{KEPT_IN}\n"));
        assert_kept_in(&format);
        let boot = text(b.stage(Stage::Boot));
        assert_has!(
            boot,
            format!("btrfs property set -ts {RUN_DIR}{KEPT_IN} ro true")
        );
        assert_kept_in(&boot);
    }
}

#[test]
fn a_uuid_that_leads_out_is_kept_in_by_the_shared_snapshots_restore() {
    let j = corpus_json("tumbleweed").replace("bc000000-0000-4000-8000-000000000004", LEADS_OUT);
    let b = built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    let late = text(b.stage(Stage::Snapshots));
    assert_has!(
        late,
        format!(" make {RUN_DIR}{KEPT_IN} @/.snapshots/2/snapshot ")
    );
    assert_kept_in(&text(b.stage(Stage::Restore)));
    assert_kept_in(&late);
}

/// NixOS's graphical installer (`BackShot1`'s Thinkpad, NixOS 26.05): /
/// is the btrfs's top level (subvolid=5), /home and /nix subvolumes
/// under it.  SUBVOLUMES is the list of them, in JSON.
fn nixos_top_level(subvolumes: &str) -> Value {
    // autorewritten
    let mut v = changed(
        &sample::bios_mbr(),
        &[
            ("os", r#"{"id": "nixos", "version_id": "26.05"}"#),
            ("storage.btrfs.0.subvolumes", subvolumes),
            (
                "storage.btrfs.0.mounted_subvolumes",
                r#"[{"target": "/", "subvol": "/"}, {"target": "/home", "subvol": "/home"}, {"target": "/nix", "subvol": "/nix"}]"#,
            ),
        ],
    );
    let line = |file: &str, options: &str| {
        let mut line = btrfs_line(file, options);
        set(&mut line, "spec", format!("/dev/disk/by-uuid/{BTRFS_UUID}"));
        line
    };
    set(&mut v, "storage.fstab.0", line("/", "defaults"));
    add_fstab(
        &mut v,
        [
            line("/home", "subvol=home"),
            line("/nix", "subvol=nix,noatime"),
        ],
    );
    v
}

/// NixOS's subvolumes with those that its installer nests in the root's tree
/// and mounts nowhere, by their IDs.
const NIXOS_SUBVOLUMES: [(u64, &str); 7] = [
    (256, "home"),
    (257, "nix"),
    (258, "srv"),
    (259, "var/lib/portables"),
    (260, "var/lib/machines"),
    (261, "tmp"),
    (262, "var/tmp"),
];

fn nixos() -> Built {
    // autorewritten
    let subvolumes = NIXOS_SUBVOLUMES.map(|(id, path)| {
        format!(
            r#"{{"id": {id}, "gen": 9, "top_level": 5, "path": "{path}", "parent_uuid": null, "uuid": "u{id}", "readonly": false, "properties": {{"ro": "false"}}}}"#
        )
    });
    let b = built_from(
        &nixos_top_level(&format!("[{}]", subvolumes.join(", "))),
        &["--repo", "/srv/repo", "--password-file", "/run/pw"],
    );
    assert_empty!(b.problems);
    b
}

/// In ID order, each's parent directory made just before it.
#[test]
fn a_top_level_roots_subvolumes_are_made() {
    // autorewritten
    let (format, top) = (format_text(&nixos()), btrfs_top_dir());
    let mut steps = vec![
        "mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3\n".to_string(),
        format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}\n"),
    ];
    for (_, path) in NIXOS_SUBVOLUMES {
        if let Some((parent, _)) = path.rsplit_once('/') {
            steps.push(format!("mkdir -p {top}/{parent}\n"));
        }
        steps.push(format!("btrfs subvolume create {top}/{path}\n"));
    }
    steps.push(format!("umount {top}\n"));
    assert_order!(format, steps);
    assert_lacks!(format, "property set");
}

#[test]
fn a_top_level_root_is_mounted_before_the_subvolumes_under_it() {
    let mount = text(nixos().stage(Stage::Mount));
    let root = "mount -t btrfs -o defaults /dev/vdb3 /mnt/bko-target\n";
    for under in [
        "mount -t btrfs -o subvol=home /dev/vdb3 /mnt/bko-target/home\n",
        "mount -t btrfs -o subvol=nix,noatime /dev/vdb3 /mnt/bko-target/nix\n",
    ] {
        assert_order!(mount, [root, under]);
    }
}

/// The restore fills the top level and both mounts, leaving nothing out but
/// the backup tool's own files (open question 15): /home and /nix are covered
/// by their own mounts, not aliases.
#[test]
fn a_top_level_roots_restore_leaves_no_subvolume_out() {
    let restore = text(nixos().stage(Stage::Restore));
    assert_has!(
        restore,
        "restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n"
    );
    assert_lacks!(restore, "--glob-file");
}

/// The Thinkpad's layout as dumped before NixOS's tools were on the
/// dump's path: no subvolume list.  The subvolumes its mounts name are
/// made, parents first; the rest come back as directories.
#[test]
fn unlisted_subvolumes_are_made_from_the_mounts() {
    // autorewritten
    let b = built_from(&nixos_top_level("null"), &[]);
    assert_empty!(b.problems);
    let (format, top) = (format_text(&b), btrfs_top_dir());
    assert_order!(
        format,
        [
            format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}\n"),
            format!("btrfs subvolume create {top}/home\n"),
            format!("btrfs subvolume create {top}/nix\n"),
            format!("umount {top}\n"),
        ]
    );
    let made = format.matches("btrfs subvolume create").count();
    assert_eq!(made, 2, "{format}");
    assert_has!(
        b.notes,
        "doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, home, nix"
    );
}

#[test]
fn an_empty_list_of_subvolumes_makes_none() {
    let b = built_from(&nixos_top_level("[]"), &[]);
    assert_lacks!(format_text(&b), "subvolume create");
}

/// Fstab's and those mounted at the dump: a parent before what's in it.
#[test]
fn subvolumes_named_by_mounts_are_made_parents_first() {
    // autorewritten
    let mut v = nixos_top_level("null");
    set(&mut v, "storage.fstab.1.options", "subvol=/@/home");
    set(
        &mut v,
        "storage.fstab.2.options",
        "subvol=<FS_TREE>/@,noatime",
    );
    let made = ["@", "@/home", "home", "nix"]
        .map(|p| format!("btrfs subvolume create {}/{p}\n", btrfs_top_dir()));
    assert_order!(format_text(&built_from(&v, &[])), made);
}

/// What is at a path of a btrfs (`FakeBtrfs`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Dir,
    /// A subvolume, with its ID.
    Sub(u64),
    /// In a snapshot, where its origin had a subvolume nested: an empty
    /// directory btrfs shows there (inode 2), which can be removed or
    /// renamed over, and in which nothing can be made.
    Stub,
}

/// A btrfs's directories and subvolumes, by their paths from its top level,
/// under the tools the format stage makes them with: each step fails where
/// the tool's would.
#[derive(Clone, Debug)]
struct FakeBtrfs {
    at: BTreeMap<String, At>,
    next: u64,
}

impl FakeBtrfs {
    fn new() -> FakeBtrfs {
        FakeBtrfs {
            at: BTreeMap::new(),
            next: 256,
        }
    }

    fn below(&self, p: &str) -> Vec<String> {
        let d = format!("{p}/");
        let all = self.at.keys().filter(|k| k.starts_with(&d));
        all.cloned().collect()
    }

    /// Whether something can be made at P: nothing is there, and what it
    /// is in takes it.
    fn free(&self, p: &str) -> Result<(), String> {
        if let Some(a) = self.at.get(p) {
            return Err(format!("{p} exists: {a:?}"));
        }
        match p.rsplit_once('/').map(|(d, _)| (d, self.at.get(d))) {
            None | Some((_, Some(At::Dir | At::Sub(_)))) => Ok(()),
            Some((d, a)) => Err(format!("{p} can't be made: {d} is {a:?}")),
        }
    }

    fn mkdir(&mut self, p: &str) -> Result<(), String> {
        self.free(p)?;
        self.at.insert(p.into(), At::Dir);
        Ok(())
    }

    fn mkdir_p(&mut self, p: &str) -> Result<(), String> {
        if let Some((d, _)) = p.rsplit_once('/') {
            self.mkdir_p(d)?;
        }
        match self.at.get(p) {
            Some(_) => Ok(()),
            None => self.mkdir(p),
        }
    }

    fn rmdir(&mut self, p: &str) -> Result<(), String> {
        match self.at.get(p) {
            Some(At::Dir | At::Stub) if self.below(p).is_empty() => {
                self.at.remove(p);
                Ok(())
            }
            a => Err(format!("rmdir {p}: {a:?}, holding {:?}", self.below(p))),
        }
    }

    fn create(&mut self, p: &str) -> Result<(), String> {
        self.free(p)?;
        self.at.insert(p.into(), At::Sub(self.next));
        self.next += 1;
        Ok(())
    }

    /// The directory P made a subvolume (/var, say), with all that is in it:
    /// the subvolumes nested there are moved along, older than what they are
    /// in now.
    fn convert(&mut self, p: &str) -> Result<(), String> {
        // autoreviewed: original kept
        let Some(At::Dir) = self.at.get(p) else {
            return Err(format!("{p} is no directory"));
        };
        for q in self.below(p) {
            if self.at[&q] == At::Stub {
                self.at.insert(q, At::Dir);
            }
        }
        self.at.insert(p.into(), At::Sub(self.next));
        self.next += 1;
        Ok(())
    }

    /// FROM's directories, at TO: a subvolume nested in it isn't taken.
    fn snapshot(&mut self, from: &str, to: &str) -> Result<(), String> {
        // autoreviewed: original kept
        let Some(At::Sub(_)) = self.at.get(from) else {
            return Err(format!("{from} is no subvolume"));
        };
        // (btrfs would make it in a directory that exists.)
        self.free(to)?;
        let nested: Vec<String> = self.below(from);
        let nested = nested.iter().filter(|p| matches!(self.at[*p], At::Sub(_)));
        let nested: Vec<String> = nested.map(|p| format!("{p}/")).collect();
        let mut new = Vec::new();
        for p in self.below(from) {
            if !nested.iter().any(|n| p.starts_with(n)) {
                let a = match self.at[&p] {
                    At::Dir => At::Dir,
                    At::Sub(_) | At::Stub => At::Stub,
                };
                new.push((format!("{to}{}", &p[from.len()..]), a));
            }
        }
        self.create(to)?;
        self.at.extend(new);
        Ok(())
    }

    /// `mv -T`: over an empty directory too, as rename(2).
    fn mv(&mut self, from: &str, to: &str) -> Result<(), String> {
        // autoreviewed: original kept
        if matches!(self.at.get(to), Some(At::Dir | At::Stub)) {
            self.rmdir(to)?;
        }
        self.free(to)?;
        for p in self.below(from).into_iter().chain([from.to_string()]) {
            let a = self.at.remove(&p).ok_or(format!("{p} isn't there"))?;
            self.at.insert(format!("{to}{}", &p[from.len()..]), a);
        }
        Ok(())
    }

    fn delete(&mut self, p: &str) -> Result<(), String> {
        let gone = self.below(p);
        if gone.iter().any(|q| matches!(self.at[q], At::Sub(_))) {
            return Err(format!("{p} has a subvolume in it"));
        }
        self.at.retain(|q, _| q != p && !gone.contains(q));
        Ok(())
    }

    /// (ID, path) of each subvolume, in ID order.
    fn subvolumes(&self) -> Vec<(u64, String)> {
        let mut v: Vec<(u64, String)> = Vec::new();
        for (p, a) in &self.at {
            if let At::Sub(id) = a {
                v.push((*id, p.clone()));
            }
        }
        v.sort();
        v
    }

    /// One of the plan's commands, its paths below TOP.
    fn run(&mut self, c: &Cmd, top: &str) -> Result<(), String> {
        // autoreviewed: original kept
        let a: Vec<&str> = c
            .argv
            .iter()
            .map(|x| x.strip_prefix(top).map_or(x.as_str(), |p| &p[1..]))
            .collect();
        match a.as_slice() {
            ["mkdir", "-p", p] => self.mkdir_p(p),
            ["rmdir", ps @ ..] => ps.iter().try_for_each(|p| self.rmdir(p)),
            ["btrfs", "subvolume", "create", p] => self.create(p),
            ["btrfs", "subvolume", "snapshot", from, to] => self.snapshot(from, to),
            ["mv", "-T", from, to] => self.mv(from, to),
            ["btrfs", "subvolume", "delete", "--commit-after", ps @ ..] => {
                ps.iter().try_for_each(|p| self.delete(p))
            }
            _ => Err(format!("what is {a:?}?")),
        }
    }
}

/// Subvolumes in ID order, from 256 (PATH=ORIGIN: a snapshot): each (ID,
/// path, the ID it is a snapshot of or 0).
fn subvolumes(made: &str) -> Vec<(u64, String, u64)> {
    let mut subs: Vec<(u64, String, u64)> = Vec::new();
    for (id, s) in (256..).zip(made.split(' ')) {
        let (p, of) = s.split_once('=').unwrap_or((s, ""));
        let of = subs.iter().find(|(_, q, _)| q == of).map_or(0, |o| o.0);
        subs.push((id, p.to_string(), of));
    }
    subs
}

/// The format stage's commands of the plan B that make the subvolumes: those
/// between the mount of the top level and its umount.
fn subvolume_cmds(b: &Built) -> Vec<Cmd> {
    // autorewritten
    let top = btrfs_top_dir();
    let is = |c: &Cmd, tool: &str| {
        c.argv.first().is_some_and(|a| a == tool) && c.argv.last() == Some(&top)
    };
    let format = b.stage(Stage::Format).iter();
    let mounted = format
        .skip_while(|c| !is(c, "mount"))
        .skip(1)
        .take_while(|c| !is(c, "umount"));
    // (`btrfs subvolume sync` is on the top level too.)
    mounted.filter(|c| !is(c, "btrfs")).cloned().collect()
}

/// A new btrfs on which CMDS ran, which must all succeed.
#[track_caller]
fn made_by(cmds: &[Cmd], case: &str) -> FakeBtrfs {
    let mut fs = FakeBtrfs::new();
    for c in cmds {
        if let Err(e) = fs.run(c, &btrfs_top_dir()) {
            panic!("{case}: {e}\n{}", text(cmds));
        }
    }
    fs
}

/// QA 23: a snapshot has an empty directory where its origin had a
/// subvolume nested when it was taken, and nowhere else.  A subvolume
/// nested in it is made once that is gone, and only that is removed.
#[test]
fn a_subvolume_nested_in_a_snapshot_finds_its_place() {
    // autorewritten
    // The subvolumes, and what is removed.
    let cases = [
        (
            "nested in the origin when the snapshot was taken",
            "@ @/x @c=@ @c/x",
            "rmdir @c/x",
        ),
        (
            "nested in the origin only later: the directory never was",
            "@ @c=@ @/x @c/x",
            "",
        ),
        (
            "a snapshot of a snapshot, which has the directory, no subvolume",
            "@ @/x @b=@ @c=@b @c/x",
            "rmdir @c/x",
        ),
        (
            "the origin's was moved there: made early, not there yet",
            "@/x @ @c=@ @c/x",
            "",
        ),
        ("not nested in the origin at all", "@ @c=@ @c/x", ""),
        (
            "a directory there, down to where one was nested",
            "@old @old/v/l/m @=@old @/v",
            "rmdir @/v/l/m @/v/l @/v",
        ),
        (
            "below where one was nested, twice",
            "@ @/v @c=@ @c/v/l/m @c/v/n",
            "rmdir @c/v",
        ),
        (
            "in its own origin: the directory it was made in",
            "@ @/s/c=@ @/s/c/s",
            "rmdir @/s/c/s",
        ),
        (
            "nested in a later one, so made early: not what goes",
            "@ @/v/l/m @c=@ @c/v/l/m @c/v",
            "rmdir @c/v/l/m @c/v/l @c/v",
        ),
    ];
    for (what, made, removed) in cases {
        let subs = subvolumes(made);
        let b = subvolume_plan(&subs, "@", &["--btrfs-snapshots", "copy"]);
        let cmds = subvolume_cmds(&b);
        let want: Vec<(u64, String)> = subs.into_iter().map(|(id, p, _)| (id, p)).collect();
        assert_eq!(made_by(&cmds, what).subvolumes(), want, "{what}");
        let below_top = |c: &Cmd| {
            c.argv
                .join(" ")
                .replace(&format!("{}/", btrfs_top_dir()), "")
        };
        let mut gone: Vec<String> = cmds.iter().map(below_top).collect();
        gone.retain(|c| c.starts_with("rm"));
        assert_eq!(gone.join("; "), removed, "{what}\n{}", text(&cmds));
    }
}

/// A btrfs made by the SEED-th history of creations, snapshots, renames and
/// deletions, of directories made and removed: it, and the ID that each
/// subvolume's is a snapshot of.
fn random_history(seed: u64) -> (FakeBtrfs, BTreeMap<u64, u64>) {
    // autorewritten
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut rnd = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        usize::try_from(x % n as u64).unwrap()
    };
    let mut fs = FakeBtrfs::new();
    fs.create("@").unwrap();
    let mut of = BTreeMap::from([(256, 0)]);
    for _ in 0..24 {
        let subs = fs.subvolumes();
        let (id, sub) = subs[rnd(subs.len())].clone();
        let dirs: Vec<String> = fs.at.keys().cloned().collect();
        let name = ["a", "b", "c", "a/b", "b/c", "c/a"][rnd(6)];
        let to = match rnd(dirs.len() + 1) {
            0 => name.to_string(),
            i => format!("{}/{name}", dirs[i - 1]),
        };
        let was = fs.next;
        let what = rnd(9);
        if let (0..5, Some((parent, _))) = (what, to.rsplit_once('/')) {
            let _ = fs.mkdir_p(parent);
        }
        // What can't be done there isn't.
        let _ = match what {
            0 | 1 => fs.create(&to),
            2 => fs.snapshot(&sub, &to).map(|()| of.extend([(was, id)])),
            // With a subvolume again wherever its origin has one.
            3 => fs.snapshot(&sub, &to).map(|()| {
                of.extend([(was, id)]);
                for p in fs.below(&to) {
                    if fs.at[&p] == At::Stub {
                        fs.rmdir(&p).and_then(|()| fs.create(&p)).unwrap();
                    }
                }
            }),
            4 => fs.mkdir(&to),
            5 | 6 => fs.rmdir(&dirs[rnd(dirs.len())]),
            7 => fs.convert(&dirs[rnd(dirs.len())]),
            _ if sub == "@" || to.starts_with(&format!("{sub}/")) => Ok(()),
            _ if rnd(2) == 0 => fs.mv(&sub, &to),
            _ => fs.delete(&sub),
        };
    }
    (fs, of)
}

/// Each subvolume is made again at its path with its ID, by commands that all
/// succeed.
#[test]
fn any_history_of_subvolumes_is_made_again() {
    // autorewritten
    for seed in 1..=1000 {
        let (fs, of) = random_history(seed);
        let subs = fs.subvolumes().into_iter();
        let subs: Vec<(u64, String, u64)> = subs
            .map(|(id, p)| (id, p, of.get(&id).copied().unwrap_or(0)))
            .collect();
        let b = subvolume_plan(&subs, "@", &["--btrfs-snapshots", "copy"]);
        let made = made_by(&subvolume_cmds(&b), &format!("history {seed}: {subs:#?}"));
        assert_eq!(made.subvolumes(), fs.subvolumes(), "history {seed}");
    }
}

/// The programs the restore stage's scripts run, over a btrfs of plain
/// directories below T: a subvolume has mode 1755, and the empty directory a
/// snapshot has where one is nested in its origin 555, so that nothing can be
/// made in it.  A step that changes something fails if T/left is down to 1.
fn sh_btrfs(t: &Path) -> String {
    // autorewritten
    let d = t.display();
    let step = format!(
        r#"n=$(cat {d}/left); [ "$n" = 0 ] || echo $((n - 1)) >{d}/left
[ "$n" != 1 ] || {{ echo "cut off: $*" >&2; exit 1; }}"#
    );
    let btrfs = format!(
        r#"case "$1 $2" in
"subvolume show") echo "UUID: $(/usr/bin/stat -c %i "$3")"; exit ;;
"inspect-internal rootid") echo 9999; exit ;;
esac
{step}
can() {{ [ ! -e "$1" ] || {{ echo "ERROR: $1 exists" >&2; exit 1; }}
    [ "$(/usr/bin/stat -c %a "$(dirname "$1")")" != 555 ] || {{ echo "ERROR: Could not create subvolume $1: Inappropriate ioctl for device" >&2; exit 1; }}; }}
case "$1 $2" in
"subvolume create") can "$3"; mkdir -m 1755 "$3" ;;
"subvolume snapshot") can "$4"; cp -a "$3" {d}/new && mv {d}/new "$4" || exit
    find "$4" -mindepth 1 -type d -perm 1755 -prune | while read -r n; do
        rm -rf "$n"; mkdir -m 555 "$n"
    done ;;
"subvolume delete") shift 2; [ "$1" != --commit-after ] || shift; rm -rf "$@" ;;
"subvolume sync" | "property set") ;;
*) echo "fake btrfs: unexpected: $*" >&2; exit 2 ;;
esac"#
    );
    let stat = r#"[ "$1 $2" = "-c %i" ] || exec /usr/bin/stat "$@"
case $(/usr/bin/stat -c %a "$3") in 1755) echo 256 ;; 555) echo 2 ;; ?*) echo 999 ;; esac"#;
    // The backup has every directory but "gone".
    let archiver = format!("{step}\nfor to; do :; done\nrmdir \"$to/gone\" 2>/dev/null || :");
    let programs = [
        ("btrfs", btrfs),
        ("stat", stat.into()),
        ("rustic-bko", archiver),
    ];
    fakes(t, &programs)
}

/// The same for load/snapshots.rs.
struct ShBtrfs<'a> {
    /// With `left`, `run` and `tmp` in it.
    dir: &'a Path,
    bin: &'a str,
    said: RefCell<String>,
}

impl ShBtrfs<'_> {
    fn step(&self, what: &str) -> std::io::Result<()> {
        let left = self.dir.join("left");
        let n: usize = std::fs::read_to_string(&left)?.trim().parse().unwrap();
        std::fs::write(&left, n.saturating_sub(1).to_string())?;
        if n == 1 {
            return Err(std::io::Error::other(format!("cut off: {what}")));
        }
        Ok(())
    }

    fn output(&self, argv: &[&str]) -> (bool, String) {
        // autoreviewed: original kept
        let script: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
        let o = run_script(
            &script.join(" "),
            self.bin,
            self.dir,
            &self.dir.join("tmp"),
            None,
        );
        let all = [o.stdout, o.stderr].concat();
        (o.status.success(), String::from_utf8_lossy(&all).into())
    }
}

impl snapshots::Host for ShBtrfs<'_> {
    fn run(&self, argv: &[&str]) -> Result<u8, String> {
        let (ok, said) = self.output(argv);
        self.warn(&said);
        Ok(u8::from(!ok))
    }

    fn run_watched(&self, argv: &[&str], _: snapshots::IsLow<'_>) -> Result<Option<u8>, String> {
        self.run(argv).map(Some)
    }

    fn room(&self, _: &Path) -> Option<snapshots::Room> {
        None
    }

    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String> {
        Ok(self.output(argv))
    }

    fn is_sub(&self, p: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.mode() & 0o7777 == 0o1755)
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.step("rename")?;
        std::fs::rename(from, to)
    }

    fn clear(&self, p: &Path) -> Result<Walked, String> {
        self.step("clear").map_err(|e| e.to_string())?;
        let stubs = [
            "-type", "d", "-perm", "555", "-exec", "rm", "-rf", "{}", "+",
        ];
        self.output(&[&["find", &p.to_string_lossy()], &stubs[..]].concat());
        Ok(Walked::default())
    }

    fn fs_uuids(&self, top: &Path) -> std::io::Result<[String; 2]> {
        let its: String = top.file_name().unwrap_or_default().to_string_lossy().into();
        Ok([its.clone(), its])
    }

    fn sync(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }

    fn run_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    fn state(&self) -> Option<String> {
        None
    }

    fn backup(&self) -> Option<String> {
        None
    }

    fn say(&self, _: &str) {}

    fn warn(&self, text: &str) {
        *self.said.borrow_mut() += &format!("{text}\n");
    }
}

/// The steps for the shared snapshots of a plan, on a btrfs of plain directories
/// (`sh_btrfs`).
struct SharedRestore {
    t: TempDir,
    bin: String,
    top: String,
    /// The format stage's script that makes the subvolumes.
    format: String,
    /// What begins their list, if there is one, and what makes them while the top level
    /// is mounted.
    begin: Vec<Cmd>,
    restore: Vec<Cmd>,
    /// Where the shared snapshots go.
    places: Vec<String>,
}

impl SharedRestore {
    fn new(b: &Built) -> Self {
        // autorewritten
        let (t, top) = (TempDir::new("shared-nested"), btrfs_top_dir());
        let steps = [Stage::Restore, Stage::Snapshots]
            .map(|s| b.stage(s))
            .concat();
        let on_top = |c: &Cmd| {
            let others = ["mkdir", "mount", "touch", "umount"];
            let is_on_it = c.argv.iter().any(|a| a.contains(&top));
            is_on_it && !others.contains(&&*c.argv[0]) && !c.argv.contains(&"list-booted".into())
        };
        let steps = steps.into_iter().filter(on_top);
        let (begin, restore) = steps.partition(|c| c.argv.contains(&"list-begin".into()));
        let mut shared = Self {
            bin: sh_btrfs(t.path()),
            top: String::new(),
            format: String::new(),
            places: vec![],
            begin,
            restore,
            t,
        };
        let makes = |c: &&Cmd| c.argv.get(2).is_some_and(|v| v == "make");
        let places = shared.restore.iter().filter(makes);
        shared.places = places
            .map(|c| shared.here(&format!("{top}/{}", c.argv[4])))
            .collect();
        shared.top = shared.here(&top);
        shared.format = shared.script(&subvolume_cmds(b));
        shared
    }

    /// S with the run directory the test's.
    fn here(&self, s: &str) -> String {
        s.replace(RUN_DIR, &format!("{}/run", self.t.path().display()))
    }

    fn script(&self, cmds: &[Cmd]) -> String {
        format!("set -e\n{}", self.here(&text(cmds)))
    }

    /// Runs SCRIPT, or fails with what it said.  (From a file, as it may be
    /// longer than an argument.)
    fn sh(&self, script: &str) -> Result<(), String> {
        let file = self.t.path().join("script");
        std::fs::write(&file, script).unwrap();
        let source = format!(". {}", file.display());
        let tmp = self.t.path().join("tmp");
        let o = run_script(&source, &self.bin, self.t.path(), &tmp, None);
        o.status.success().then_some(()).ok_or_else(|| err_of(&o))
    }

    /// How many more things are changed until one fails, and none after it.
    fn set_left(&self, left: usize) {
        std::fs::write(self.t.path().join("left"), left.to_string()).unwrap();
    }

    fn left(&self) -> usize {
        let left = std::fs::read_to_string(self.t.path().join("left")).unwrap();
        left.trim().parse().unwrap()
    }

    /// A new btrfs with the format stage's subvolumes.  Its UUIDs are in no
    /// list (here they are inode numbers, which ext4 uses again).
    fn format(&self) {
        let _ = std::fs::remove_dir_all(&self.top);
        std::fs::create_dir_all(&self.top).unwrap();
        for list in ["whole", "begun", "made"] {
            let _ = std::fs::remove_file(self.t.path().join(format!("run/btrfs.{list}")));
        }
        self.set_left(0);
        self.sh(&self.format)
            .unwrap_or_else(|e| panic!("{e}\n{}", self.format));
        assert_eq!(self.run(&self.begin), Ok(()));
    }

    /// The steps run, the `CUT`th thing that they change failing (0: none).
    fn restore(&self, cut: usize) -> Result<(), String> {
        // autorewritten
        // The main restore makes a directory in each's place.
        for p in &self.places {
            std::fs::create_dir_all(p).map_err(|e| format!("{p}: {e}"))?;
        }
        self.set_left(cut);
        self.run(&self.restore)
    }

    fn run(&self, steps: &[Cmd]) -> Result<(), String> {
        for c in steps {
            let done = if c.argv[1] == snapshots::VERB {
                let args: Vec<String> = c.argv[2..].iter().map(|a| self.here(a)).collect();
                let on = ShBtrfs {
                    dir: self.t.path(),
                    bin: &self.bin,
                    said: RefCell::default(),
                };
                let status = snapshots::run(&args, &on);
                let said = on.said.into_inner();
                (status == 0).then_some(()).ok_or(said)
            } else {
                self.sh(&self.script(std::slice::from_ref(c)))
            };
            done.map_err(|said| format!("{}: {said}", c.shell()))?;
        }
        Ok(())
    }

    /// The paths of the subvolumes there are, sorted.
    fn subvolumes(&self) -> Vec<String> {
        let find = format!(
            "cd {}; find . -type d -perm 1755 | sed 's,^./,,' | LC_ALL=C sort",
            self.top
        );
        let tmp = self.t.path().join("tmp");
        let there = run_script(&find, "", self.t.path(), &tmp, None).stdout;
        let there = String::from_utf8(there).unwrap();
        there.lines().map(str::to_string).collect()
    }
}

/// QA 23: a subvolume nested in a shared snapshot, below where what that is
/// a snapshot of has one nested, and a shared snapshot that goes there
/// itself: the empty directory btrfs leaves is in nobody's way.  The commands
/// are run, and run again after each of the restore's failed once.
#[test]
fn a_subvolume_nested_in_a_shared_snapshot_finds_its_place() {
    // autorewritten
    // As Docker's btrfs driver names its own.
    let docker = |n| format!(" 5/var/lib/docker/btrfs/subvolumes/{n:064o}");
    let docker: String = (1..=80).map(docker).collect();
    let docker = format!("@ @/.snapshots 5=@{docker}");
    // The subvolumes (N is /.snapshots/N/snapshot; / is on 9, or else on @).
    let cases = [
        ("more there than one argument has room for", &*docker),
        (
            "below where the root has one nested",
            "@ @/.snapshots 5 5/v/l/d/a 9=5 9/v/l/d",
        ),
        (
            "two there, and one deeper",
            "@ @/.snapshots 5 5/v/a 5/v/b 5/v/c/d 9=5 9/v",
        ),
        (
            "where the root has such a directory itself",
            "@ @/.snapshots @/v 5 5/v/a 9=@",
        ),
        (
            "where the snapshot made before it has one",
            "@ @/.snapshots 5 7 7/v/a 9=5 9/v",
        ),
        (
            "where that had one, until its restore",
            "@ @/.snapshots 5 7 7/gone/a 9=5 9/gone",
        ),
        (
            "in a nested one, made as a snapshot of the root's",
            "@ @/.snapshots 5 5/e 5/e/x/a 9=5 9/e 9/e/x",
        ),
        (
            "at the place itself, as ever",
            "@ @/.snapshots 5 5/v/a 9=5 9/v/a",
        ),
        (
            "the shared snapshot itself, below where one was nested",
            "@old @old/v @=@old @/v/s=@ @/v/t=@",
        ),
        ("above where one was", "@old @old/v/s/t @=@old @/v/s=@"),
        ("at the place itself, as ever", "@old @old/v @=@old @/v=@"),
    ];
    for (what, made) in cases {
        let root = if made.contains('9') { "9" } else { "@" };
        let subs = subvolumes(&in_slots(made));
        let b = subvolume_plan(&subs, &in_slots(root), &["--repo", "/srv/repo"]);
        let commands = b.stages.iter().flat_map(|(_, cmds)| cmds);
        for arg in commands.flat_map(|c| &c.argv) {
            let len = arg.len();
            assert!(len < 128 << 10, "{what}: {len} bytes: {arg:.80}");
        }
        let mut want: Vec<&str> = subs.iter().map(|s| s.1.as_str()).collect();
        want.sort_unstable();

        let shared = SharedRestore::new(&b);
        let step = if subs.len() > 60 { 100 } else { 1 };
        for cut in (0..).step_by(step) {
            shared.format();
            let first = shared.restore(cut);
            let was_cut = cut > 0 && shared.left() == 0;
            assert_eq!(first.is_err(), was_cut, "{what}, cut {cut}: {first:?}");
            if first.is_err() {
                let again = shared.restore(0);
                assert_eq!(again, Ok(()), "{what}, cut {cut}");
            }
            assert_eq!(shared.subvolumes(), want, "{what}, cut {cut}");
            if cut > 0 && !was_cut {
                assert!(cut > 3, "{what}: only {cut} steps");
                break;
            }
        }
    }
}

/// The subvolumes MADE, of `subvolumes`, each whose path begins with a number N
/// in /.snapshots/N/snapshot.
fn in_slots(made: &str) -> String {
    // autorewritten
    let slot = |p: &str| match p.strip_prefix(['5', '7', '9']) {
        Some(rest) => format!("@/.snapshots/{}/snapshot{rest}", &p[..1]),
        None => p.to_string(),
    };
    let made = made.split(' ').map(|s| {
        let paths: Vec<String> = s.split('=').map(slot).collect();
        paths.join("=")
    });
    made.collect::<Vec<_>>().join(" ")
}

/// The step that fills a snapshot, and no other, says where its password file is named.
#[test]
fn a_fill_step_marks_its_password_file() {
    let subs = subvolumes("@ @/.snapshots @/.snapshots/5/snapshot=@");
    let given = ["--repo", "/srv/repo", "--password-file", "/k/pw"];
    for (args, marked) in [(&given[..], 1), (&given[..2], 0)] {
        let b = subvolume_plan(&subs, "@", args);
        let steps = b.stage(Stage::Snapshots).iter();
        let steps: Vec<_> = steps.filter(|c| c.password_at.is_some()).collect();
        assert_eq!(steps.len(), marked);
        for c in steps {
            assert_eq!(c.argv[2], "fill");
            assert_eq!(c.argv[c.password_at.unwrap()], "/k/pw");
        }
    }
}

/// @ with one shared snapshot, whose backup has the file w/d/e/f and nothing else, w/d/e
/// being a subvolume nested in it: on a btrfs of plain directories (`sh_btrfs`).
struct NestedInShared {
    t: TempDir,
    top: PathBuf,
    bin: String,
    /// The arguments of the snapshot's steps: make, nest, fill and place.
    steps: Vec<Vec<String>>,
}

impl NestedInShared {
    fn new() -> Self {
        // autorewritten
        let subs =
            subvolumes("@ @/.snapshots @/.snapshots/5/snapshot=@ @/.snapshots/5/snapshot/w/d/e");
        let b = subvolume_plan(&subs, "@", &["--repo", "/srv/repo"]);
        let t = TempDir::new("nested-symlink");
        let run_dir = t.path().join("run").display().to_string();
        let steps = b.stage(Stage::Snapshots).iter();
        let steps = steps.filter(|c| c.argv.get(1).is_some_and(|v| v == snapshots::VERB));
        let steps = steps.filter(|c| NESTED_STEPS.contains(&&*c.argv[2]));
        // As for a live one, whose steps go by what is in `RUN_DIR`.
        let steps: Vec<Vec<String>> = steps
            .map(|c| {
                let args = c.argv[2..].iter().filter(|a| *a != "--late");
                args.map(|a| a.replace(RUN_DIR, &run_dir)).collect()
            })
            .collect();
        let verbs: Vec<&str> = steps.iter().map(|s| s[0].as_str()).collect();
        assert_eq!(verbs, ["make", "nest", "fill", "place"]);
        let top = steps[0][1].clone().into();

        // The exact restore: a folder in the place of whatever else is there, and what
        // the backup hasn't got goes, a subvolume too.
        let plain = sh_btrfs(t.path());
        let exact = format!(
            r#"{plain}/rustic-bko "$@" || exit
for to; do :; done
cd "$to" || exit
only() {{ find "$1" -mindepth 1 -maxdepth 1 ! -name "$2" -exec rm -rf {{}} +; }}
folder() {{ [ -d "$1" ] && [ ! -L "$1" ] || {{ rm -f "$1"; mkdir "$1"; }}; }}
only . w; folder w; only w d; folder w/d; only w/d e; folder w/d/e; only w/d/e f
echo restored >w/d/e/f"#
        );
        let exact = fakes(t.path(), &[("rustic-bko", exact)]);
        let bin = format!("{exact}:{plain}");
        Self { t, top, bin, steps }
    }

    fn live(&self) -> PathBuf {
        self.top.join("@")
    }

    fn place(&self) -> PathBuf {
        self.top.join("@/.snapshots/5/snapshot")
    }

    fn temp(&self) -> PathBuf {
        self.top
            .join(snapshots::unfinished(snapshots::UNFINISHED, 258))
    }

    fn outside(&self) -> PathBuf {
        self.t.path().join("outside")
    }

    /// The subvolume P, as `sh_btrfs` has one.
    fn subvolume(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(p).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o1755)).unwrap();
    }

    /// A new btrfs, as the main restore leaves it, with the folders real/d and w/k in @,
    /// real/d outside it, and then what CHANGE, a script run in @, makes of that.
    fn begin(&self, change: &str) {
        // autoreviewed: original kept
        for d in [&self.top, &self.outside(), &self.t.path().join("run")] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        Self::subvolume(&self.live());
        Self::subvolume(&self.live().join(".snapshots"));
        std::fs::create_dir_all(self.place()).unwrap();
        let script = format!(
            "set -e; o={}; cd {}; mkdir -p real/d w/k $o/real/d; echo x >real/d/x; echo x >$o/real/d/x\n{change}",
            self.outside().display(),
            self.live().display(),
        );
        self.sh(&script);
    }

    fn sh(&self, script: &str) -> String {
        let o = run_script(script, "", self.t.path(), &self.t.path().join("tmp"), None);
        assert_ran!(o, "{script}");
        String::from_utf8(o.stdout).unwrap()
    }

    /// Runs the steps VERBS; the `CUT`th thing they change fails (0: none does).  Whether
    /// all ended well, and what they said.
    fn run(&self, verbs: &[&str], cut: usize) -> (bool, String) {
        // autoreviewed: original kept
        std::fs::write(self.t.path().join("left"), cut.to_string()).unwrap();
        let on = ShBtrfs {
            dir: self.t.path(),
            bin: &self.bin,
            said: RefCell::default(),
        };
        let mut steps = self.steps.iter().filter(|s| verbs.contains(&s[0].as_str()));
        let ok = steps.all(|s| snapshots::run(s, &on) == 0);
        (ok, on.said.into_inner())
    }

    /// Everything but the snapshot: names, modes, times, and where symlinks lead.
    fn others(&self) -> String {
        self.sh(&format!(
            "cd {}; find real w ../../../../outside -printf '%p %y %m %T@ %l\\n' | LC_ALL=C sort",
            self.live().display()
        ))
    }

    /// The snapshot in its place is the backup's: what is in it, subvolumes with `s`.
    fn restored(&self) -> String {
        let find = "find . -mindepth 1 -perm 1755 -printf '%P s\\n' -o -mindepth 1 -printf '%P\\n'";
        self.sh(&format!(
            "cd {}; {find} | LC_ALL=C sort",
            self.place().display()
        ))
    }
}

const NESTED_STEPS: [&str; 4] = ["make", "nest", "fill", "place"];

/// `NestedInShared::restored`, of the whole snapshot.
const NESTED_WHOLE: &str = "w\nw/d\nw/d/e s\nw/d/e/f\n";

/// What `NestedInShared` is made from has something else now where the snapshot has the
/// folders down to the subvolume nested in it.
const NO_FOLDERS: [(&str, &str); 8] = [
    ("a relative symlink", "rm -r w; ln -s real w"),
    ("an absolute symlink", "rm -r w; ln -s $o/real w"),
    (
        "a symlink out of the snapshot",
        "rm -r w; ln -s ../@/real w",
    ),
    ("a symlink deeper in the path", "ln -s ../real/d w/d"),
    (
        "a symlink at the subvolume's place",
        "mkdir w/d; ln -s ../../real/d w/d/e",
    ),
    ("a symlink to nothing", "rm -r w; ln -s nowhere w"),
    ("a file", "rm -r w; echo x >w"),
    ("real folders, as ever", "mkdir -p w/d/e; echo x >w/d/e/x"),
];

/// A subvolume nested in a shared snapshot is made in the snapshot's own folders, not where
/// a symlink leads that the live one has there now: also where the restore was cut off
/// anywhere, and run again.  Nothing else is touched.
#[test]
fn a_nested_subvolume_isnt_made_through_a_symlink() {
    // autorewritten
    let n = NestedInShared::new();
    let mut wrong: Vec<String> = Vec::new();
    for (what, change) in NO_FOLDERS {
        for cut in 0.. {
            n.begin(change);
            let others = n.others();
            let (mut ok, mut said) = n.run(&NESTED_STEPS, cut);
            let is_last = cut > 0 && ok;
            if cut > 0 && !ok {
                (ok, said) = n.run(&NESTED_STEPS, 0);
            }
            let there = n.restored();
            if !ok || there != NESTED_WHOLE {
                wrong.push(format!("{what}, cut {cut}: {ok} {said}: {there:?}"));
            }
            if n.others() != others {
                wrong.push(format!(
                    "{what}, cut {cut}: outside:\n{others}now\n{}",
                    n.others()
                ));
            }
            // (What fails without a cut does so with each.)
            if is_last || (cut == 0 && !ok) {
                break;
            }
        }
    }
    assert_empty!(wrong);
}

/// An earlier bko-holt made it through the symlink, and was cut off then: it is made
/// where it belongs.
#[test]
fn a_nested_subvolume_in_the_wrong_place_is_made_in_the_right_one() {
    // autoreviewed: original kept
    let n = NestedInShared::new();
    for (change, misplaced) in [
        ("rm -r w; ln -s real w", "real/d/e"),
        ("ln -s ../real w/d", "real/e"),
    ] {
        n.begin(change);
        let others = n.others();
        assert!(n.run(&["make"], 0).0);
        NestedInShared::subvolume(&n.temp().join(misplaced));
        assert!(n.temp().join("w/d/e").is_dir(), "the symlink leads there");
        let (ok, said) = n.run(&["make", "nest"], 0);
        assert!(ok, "{change}: {said}");
        let there = n.temp().join(misplaced);
        assert!(there.is_dir(), "{change}: a subvolume isn't removed");
        let (ok, said) = n.run(&NESTED_STEPS, 0);
        assert!(ok, "{change}: {said}");
        assert_eq!(n.restored(), NESTED_WHOLE, "{change}");
        assert_eq!(n.others(), others, "{change}");
    }
}

// The snapshot is in its place, with files, and in no list, as after a
// restart: it may be whole, so nothing in it is removed before the exact
// restore, and nothing is made where a symlink leads.

/// `NestedInShared`, its snapshot in its place, and in no list.
fn nested_in_its_place() -> NestedInShared {
    let n = NestedInShared::new();
    put_in_its_place(&n);
    n
}

fn put_in_its_place(n: &NestedInShared) {
    n.begin("");
    assert!(n.run(&NESTED_STEPS, 0).0);
    std::fs::remove_file(n.t.path().join("run/btrfs.whole")).unwrap();
}

#[test]
fn a_whole_snapshot_in_its_place_keeps_the_subvolume_it_has() {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let n = nested_in_its_place();
    let inode = || std::fs::metadata(n.place().join("w/d/e")).unwrap().ino();
    let was = inode();
    let (ok, said) = n.run(&NESTED_STEPS, 0);
    assert!(ok, "{said}");
    assert_lacks!(said, "w/d/e");
    assert_eq!(n.restored(), NESTED_WHOLE);
    assert_eq!(inode(), was);
}

/// That is said, and the files come right, as ever.
#[test]
fn a_symlink_in_a_snapshot_in_its_place_gets_no_nested_subvolume() {
    // autorewritten
    let n = NestedInShared::new();
    // The place is four levels below the top.
    for to in ["real", "../../../real", "$o/real"] {
        put_in_its_place(&n);
        n.sh(&format!(
            "o={}; cd {}; mkdir -p real/d; rm -r w; ln -s {to} w",
            n.outside().display(),
            n.place().display()
        ));
        let (others, there) = (n.others(), n.restored());

        let (ok, said) = n.run(&["make", "nest"], 0);
        assert!(ok, "{to}: {said}");
        assert_eq!(n.restored(), there, "{to}");
        assert_eq!(n.others(), others, "{to}");
        assert_has!(
            said,
            "@/.snapshots/5/snapshot/w/d/e: comes back as a directory, not as a subvolume",
            "{to}"
        );

        let (ok, said) = n.run(&NESTED_STEPS, 0);
        assert!(ok, "{to}: {said}");
        assert_eq!(n.restored(), NESTED_WHOLE.replace(" s", ""), "{to}");
        assert_eq!(n.others(), others, "{to}");
    }
}

/// The step fails, as ever: only the restore may replace it.
#[test]
fn a_file_in_a_snapshot_in_its_place_stays() {
    // autorewritten
    let n = NestedInShared::new();
    for at in ["w", "w/d", "w/d/e"] {
        put_in_its_place(&n);
        let file = n.place().join(at);
        std::fs::remove_dir_all(&file).unwrap();
        std::fs::write(&file, "kept").unwrap();
        let (ok, said) = n.run(&["make", "nest"], 0);
        assert!(!ok, "{at}: {said}");
        assert_lacks!(said, "comes back", "{at}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept", "{at}");
    }
}

/// A subvolume nested below a mounted one, whose place there another
/// mount covers (`shared::hidden`): made empty, and the note says where
/// it lies and which mount covers it.
#[test]
fn a_hidden_subvolume_made_empty_says_what_covers_it() {
    // autorewritten
    let mut v = with_subvolumes(&[
        r#"{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}"#.into(),
        r#"{"id": 257, "top_level": 5, "path": "<FS_TREE>/@srv", "readonly": false}"#.into(),
        r#"{"id": 258, "top_level": 256, "path": "<FS_TREE>/@rootfs/srv/data", "readonly": false}"#.into(),
    ]);
    add_fstab(&mut v, [btrfs_line("/srv", "subvol=@srv")]);
    assert_has!(
        built_from(&v, &[]).notes,
        format!(
            "btrfs {BTRFS_UUID}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @rootfs/srv/data (at /srv/data, covered by the mount at /srv)"
        )
    );
}

// A btrfs whose superblock has the feature `default_subvol`.

/// The format stage of the sample, its btrfs with FEATURES and the default
/// subvolume of the ID DEFAULT.
fn with_default_subvolume(features: &str, default: u64) -> String {
    // autorewritten
    let default = default.to_string();
    let v = changed(
        &sample::bios_mbr(),
        &[
            ("storage.btrfs.0.features", features),
            ("storage.btrfs.0.default_subvolume.id", &default),
        ],
    );
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    format_text(&b)
}

const DEFAULT_SUBVOL: &str = r#"["mixed_backref", "default_subvol", "extended_iref"]"#;

/// The top level is its default (`BigLinux`'s set-default to ID 5, run at
/// every boot): one `set-default` of the top level sets the flag again.
#[test]
fn default_subvol_flag_is_set_again_by_the_top_level() {
    // autorewritten
    let (format, top) = (with_default_subvolume(DEFAULT_SUBVOL, 5), btrfs_top_dir());
    let sets = format.matches("btrfs subvolume set-default").count();
    assert_eq!(sets, 1, "{format}");
    assert_order!(
        format,
        [
            format!("btrfs subvolume create {top}/@rootfs\n"),
            format!("btrfs subvolume set-default {top}\n"),
            format!("umount {top}\n"),
        ]
    );
}

#[test]
fn another_default_subvolume_is_the_only_one_set() {
    let format = with_default_subvolume(DEFAULT_SUBVOL, 256);
    let sets = format.matches("btrfs subvolume set-default").count();
    assert_eq!(sets, 1, "{format}");
    assert_has!(
        format,
        format!("btrfs subvolume set-default {}/@rootfs\n", btrfs_top_dir())
    );
}

#[test]
fn no_default_subvolume_is_set_without_the_flag() {
    let format = with_default_subvolume(r#"["mixed_backref", "extended_iref"]"#, 5);
    assert_lacks!(format, "set-default");
    let b = built_from(&sample::bios_mbr(), &[]);
    assert_lacks!(format_text(&b), "set-default");
}

/// btrfs numbers subvolumes in the order they are made, so a gap in the
/// source's IDs is burnt with placeholders.  Past 4096 none are made: each
/// subvolume after such a gap gets another ID than the source's, which a
/// plan must at least say.  (A text that names the subvolume says nothing of
/// its ID: a note lists the ones made empty.)
#[test]
#[ignore = "cmds-7: subvolume IDs after a gap over 4096 change unsaid"]
fn btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be() {
    // autorewritten
    let subs = [
        (256, "@rootfs"),
        (5000, "@swap"),
        (5001, "@images"),
        (5003, "@libvirt"),
    ];
    let list = subs.map(|(id, path)| {
        format!(r#"{{"id": {id}, "top_level": 5, "path": "<FS_TREE>/{path}", "readonly": false}}"#)
    });
    let b = built_from(&with_subvolumes(&list), &[]);
    assert_empty!(b.problems);

    // btrfs gives each subvolume made the next ID, from 256 up.
    let cmds = b.stage(Stage::Format).iter();
    let makes = cmds.filter(|c| {
        let [btrfs, subvolume, verb, ..] = &c.argv[..] else {
            return false;
        };
        btrfs == "btrfs" && subvolume == "subvolume" && ["create", "snapshot"].contains(&&**verb)
    });
    let made: Vec<(&String, u64)> = makes.map(|c| c.argv.last().unwrap()).zip(256..).collect();
    let mut wrong: Vec<String> = Vec::new();
    for (id, path) in subs {
        let at = format!("{}/{path}", btrfs_top_dir());
        let got = made.iter().find(|(p, _)| **p == at).map(|(_, id)| *id);
        let said = told(&b, |m| {
            m.contains(&id.to_string()) || m.contains("subvolume ID") || m.contains("subvolid")
        });
        if got != Some(id) && !said {
            wrong.push(format!(
                "{path}: source ID {id}, made as {got:?}, with no problem or note"
            ));
        }
    }
    assert_empty!(wrong, "notes: {:?}", b.notes);
}

// r2fields-6: a filesystem with quotas on has limits in its metadata that no
// archiver carries: load puts them back or says they're gone.

/// Whether B puts quota limits back, or says something of quotas.
fn speaks_of_quotas(b: &Built) -> bool {
    let tools = ["xfs_quota", "setquota", "edquota", "repquota"];
    let commands = every_command(b);
    told(b, |m| m.to_lowercase().contains("quota")) || tools.iter().any(|t| commands.contains(t))
}

/// XFS's `quota_flags`: user quotas accounted, enforced and checked (the
/// superblock's qflags).
#[test]
#[ignore = "r2fields-6: quota limits are lost unsaid"]
fn audit_r2fields6_xfs_quota_limits_are_not_lost_silently() {
    let mut v = corpus("rocky10");
    let plain = built_on(&v, &[("vda", "sdq")], &[]);
    assert_empty!(plain.problems);
    assert!(!speaks_of_quotas(&plain), "{:?}", plain.notes);
    set(partition_content(&mut v, "vda3"), "quota_flags", "0x0007");
    let b = built_on(&v, &[("vda", "sdq")], &[]);
    assert!(speaks_of_quotas(&b), "lost unsaid: {:?}", b.notes);
}

/// ext4's `quota` feature.
#[test]
#[ignore = "r2fields-6: quota limits are lost unsaid"]
fn audit_r2fields6_ext4_quota_limits_are_not_lost_silently() {
    let j = sample::bios_mbr();
    let plain = built_from(&j, &[]);
    assert!(!speaks_of_quotas(&plain), "{:?}", plain.notes);
    let feature = r#""has_journal", "quota", "#;
    let b = built_from(&swapped(&j, r#""has_journal", "#, feature), &[]);
    assert_has!(every_command(&b), "quota", "the feature is asked of mke2fs");
    assert!(speaks_of_quotas(&b), "lost unsaid: {:?}", b.notes);
}
