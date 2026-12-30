//! Tests of commands/btrfs.rs.

use super::{
    built_from, built_pairs, corpus_dump, every_command, fakes, partition_content, run_script,
    subvolume_plan, swapped, text, told,
};
use crate::load::commands::Built;
use crate::load::commands::btrfs::btrfs_top;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage, shell_quote, snapshots};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// A layout's btrfs UUID is one word under `RUN_DIR/btrfs` in every
/// stage that mounts its top level: a `..` or `/` in it can't take the
/// mount out (ext-audit 002).  A real fsid stays as it is.
#[test]
fn btrfs_top_stays_under_run_dir() {
    assert_eq!(
        btrfs_top("b7b7b7b7-0000-4000-8000-000000000003"),
        format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003")
    );
    assert_eq!(
        btrfs_top("B7B7B7B7-0000-4000-8000-000000000003"),
        format!("{RUN_DIR}/btrfs/B7B7B7B7-0000-4000-8000-000000000003")
    );
    assert_eq!(btrfs_top("../../x"), format!("{RUN_DIR}/btrfs/.._.._x"));
    assert_eq!(btrfs_top(".."), format!("{RUN_DIR}/btrfs/fs"));
    assert_eq!(btrfs_top(""), format!("{RUN_DIR}/btrfs/fs"));
    let bad = "../../../etc";
    let safe = format!("{RUN_DIR}/btrfs/.._.._.._etc");
    let outside = |t: &str| t.contains("/btrfs/../") || t.contains(" /etc\n");
    // The format stage (its subvolumes) and the boot stage (the
    // top level's read-only flag, also under --only boot).
    let j = sample::bios_mbr()
        .replace("b7b7b7b7-0000-4000-8000-000000000003", bad)
        .replace(
            r#""path": "<FS_TREE>/@rootfs", "readonly": false"#,
            r#""path": "<FS_TREE>/@rootfs", "readonly": true"#,
        )
        .replace(
            r#""default_subvolume": {"id": 5}"#,
            r#""top_level": {"readonly": true}, "default_subvolume": {"id": 5}"#,
        );
    assert!(j.contains(r#""top_level": {"readonly": true}"#));
    for extra in [&[][..], &["--only", "boot"][..]] {
        let b = built_from(&j, extra);
        let f = text(b.stage(Stage::Format));
        assert!(
            f.contains(&format!("mkdir -p {safe}\n")) && !outside(&f),
            "{f}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert!(
            bt.contains(&format!("btrfs property set -ts {safe} ro true")) && !outside(&bt),
            "{bt}"
        );
    }
    // The restore stage (shared snapshots).
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap()
    .replace("bc000000-0000-4000-8000-000000000004", bad);
    let r = text(
        built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]).stage(Stage::Restore),
    );
    assert!(
        r.contains(&format!(" make {safe} @/.snapshots/2/snapshot ")) && !outside(&r),
        "{r}"
    );
}

/// NixOS's graphical installer (`BackShot1`'s Thinkpad, NixOS 26.05): /
/// is the btrfs's top level (subvolid=5), /home and /nix subvolumes
/// under it, and srv, var/lib/portables, var/lib/machines, tmp and
/// var/tmp subvolumes nested in its tree, mounted nowhere.
fn nixos_top_level(subvolumes: &str) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "nixos", "version_id": "26.05""#)
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""mounted_subvolumes": [{{"target": "/", "subvol": "/"}}, {{"target": "/home", "subvol": "/home"}}, {{"target": "/nix", "subvol": "/nix"}}], "subvolumes": {subvolumes},"#),
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "/dev/disk/by-uuid/{fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                       {{"spec": "/dev/disk/by-uuid/{fs}", "file": "/home", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                       {{"spec": "/dev/disk/by-uuid/{fs}", "file": "/nix", "type": "btrfs", "options": "subvol=nix,noatime", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

#[test]
fn btrfs_top_level_root_makes_its_subvolumes() {
    let subs = [
        (256, "home"),
        (257, "nix"),
        (258, "srv"),
        (259, "var/lib/portables"),
        (260, "var/lib/machines"),
        (261, "tmp"),
        (262, "var/tmp"),
    ];
    let list: Vec<String> = subs
        .iter()
        .map(|(id, p)| format!(r#"{{"id": {id}, "gen": 9, "top_level": 5, "path": "{p}", "parent_uuid": null, "uuid": "u{id}", "readonly": false, "properties": {{"ro": "false"}}}}"#))
        .collect();
    let b = built_from(
        &nixos_top_level(&format!("[{}]", list.join(", "))),
        &["--repo", "/srv/repo", "--password-file", "/run/pw"],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let at = |l: &str| {
        f.find(&format!("{l}\n"))
            .unwrap_or_else(|| panic!("{l} not in\n{f}"))
    };
    let mut prev = at(&format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}"));
    assert!(
        at(
            "mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3"
        ) < prev
    );
    // Each after the one before, in ID order, its parent directory made
    // just before it.
    for (_, p) in subs {
        let after = |l: &str, from: usize| {
            f[from..]
                .find(&format!("{l}\n"))
                .map_or_else(|| panic!("{l} not after {from} in\n{f}"), |i| i + from)
        };
        if let Some((parent, _)) = p.rsplit_once('/') {
            prev = after(&format!("mkdir -p {top}/{parent}"), prev);
        }
        prev = after(&format!("btrfs subvolume create {top}/{p}"), prev);
    }
    assert!(at(&format!("umount {top}")) > prev);
    assert!(!f.contains("property set"), "{f}");
    // The mount stage: the top level, then /boot, /home and /nix.
    let m = text(b.stage(Stage::Mount));
    let root = m
        .find("mount -t btrfs -o defaults /dev/vdb3 /mnt/bko-target\n")
        .expect(&m);
    let home = m
        .find("mount -t btrfs -o subvol=home /dev/vdb3 /mnt/bko-target/home\n")
        .expect(&m);
    let nix = m
        .find("mount -t btrfs -o subvol=nix,noatime /dev/vdb3 /mnt/bko-target/nix\n")
        .expect(&m);
    assert!(root < home && root < nix, "{m}");
    // The restore fills the top level and both mounts, leaving nothing
    // out but the backup tool's own files (open question 15): /home and
    // /nix are covered by their own mounts, not aliases.
    let r = text(b.stage(Stage::Restore));
    assert!(
        r.contains("restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n"),
        "{r}"
    );
    assert!(!r.contains("--glob-file"), "{r}");
}

/// The Thinkpad's layout as dumped before NixOS's tools were on the
/// dump's path: no subvolume list.  The subvolumes its mounts name are
/// made, parents first; the rest come back as directories.
#[test]
fn btrfs_unlisted_subvolumes_from_its_mounts() {
    let b = built_from(&nixos_top_level("null"), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let mnt = f
        .find(&format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}\n"))
        .expect(&f);
    let home = f
        .find(&format!("btrfs subvolume create {top}/home\n"))
        .expect(&f);
    let nix = f
        .find(&format!("btrfs subvolume create {top}/nix\n"))
        .expect(&f);
    assert!(
        mnt < home && home < nix && nix < f.find(&format!("umount {top}\n")).unwrap(),
        "{f}"
    );
    assert_eq!(f.matches("btrfs subvolume create").count(), 2, "{f}");
    let n = b.notes.join("\n");
    assert!(n.contains("doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, home, nix"), "{n}");
    // A layout that lists none (an empty list) makes none.
    let b = built_from(&nixos_top_level("[]"), &[]);
    assert!(!text(b.stage(Stage::Format)).contains("subvolume create"));
}

#[test]
fn named_subvolumes_parents_first() {
    let j = nixos_top_level("null")
        .replace(
            r#""options": "subvol=home""#,
            r#""options": "subvol=/@/home""#,
        )
        .replace(
            r#""options": "subvol=nix,noatime""#,
            r#""options": "subvol=<FS_TREE>/@,noatime""#,
        );
    let f = text(built_from(&j, &[]).stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    // fstab's and those mounted at the dump: a parent before what's in it.
    let order: Vec<usize> = ["@", "@/home", "home", "nix"]
        .iter()
        .map(|p| {
            f.find(&format!("btrfs subvolume create {top}/{p}\n"))
                .expect(&f)
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{f}");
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

/// The format stage's commands of the plan B that make the subvolumes.
fn subvolume_cmds(b: &Built) -> (String, Vec<Cmd>) {
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let is = |c: &Cmd, tool: &str| {
        c.argv.first().is_some_and(|t| t == tool) && c.argv.last() == Some(&top)
    };
    let cmds: Vec<Cmd> = b
        .stage(Stage::Format)
        .iter()
        .skip_while(|c| !is(c, "mount"))
        .skip(1)
        .take_while(|c| !is(c, "umount"))
        .filter(|c| !is(c, "btrfs")) // subvolume sync
        .cloned()
        .collect();
    (top, cmds)
}

/// QA 23: a snapshot has an empty directory where its origin had a
/// subvolume nested when it was taken, and nowhere else.  A subvolume
/// nested in it is made once that is gone, and only that is removed.
#[test]
fn a_subvolume_nested_in_a_snapshot_finds_its_place() {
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
        // Every one of them made there.
        let b = subvolume_plan(&subs, "@", &["--btrfs-snapshots", "copy"]);
        let (top, cmds) = subvolume_cmds(&b);
        let mut fs = FakeBtrfs::new();
        for c in &cmds {
            fs.run(c, &top)
                .unwrap_or_else(|e| panic!("{what}: {e}\n{}", text(&cmds)));
        }
        let want: Vec<(u64, String)> = subs.into_iter().map(|(id, p, _)| (id, p)).collect();
        assert_eq!(fs.subvolumes(), want, "{what}\n{}", text(&cmds));
        let gone: Vec<String> = cmds
            .iter()
            .map(|c| c.argv.join(" ").replace(&format!("{top}/"), ""))
            .filter(|c| c.starts_with("rm"))
            .collect();
        assert_eq!(gone.join("; "), removed, "{what}\n{}", text(&cmds));
    }
}

/// The subvolumes of a btrfs made by any history (creations, snapshots,
/// renames, deletions; directories made and removed) are made again, each
/// at its path with its ID, by commands that all succeed.
#[test]
fn any_history_of_subvolumes_is_made_again() {
    for seed in 1..=1000u64 {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut rnd = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            usize::try_from(x % n as u64).unwrap()
        };
        let mut fs = FakeBtrfs::new();
        fs.create("@").unwrap();
        // ID to the ID it is a snapshot of.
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
            // What can't be done there isn't.
            let what = rnd(9);
            if let (0..5, Some((parent, _))) = (what, to.rsplit_once('/')) {
                let _ = fs.mkdir_p(parent);
            }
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
        let subs: Vec<(u64, String, u64)> = fs
            .subvolumes()
            .into_iter()
            .map(|(id, p)| (id, p, of.get(&id).copied().unwrap_or(0)))
            .collect();
        let b = subvolume_plan(&subs, "@", &["--btrfs-snapshots", "copy"]);
        let (top, cmds) = subvolume_cmds(&b);
        let mut made = FakeBtrfs::new();
        for c in &cmds {
            made.run(c, &top)
                .unwrap_or_else(|e| panic!("history {seed}: {e}\n{subs:#?}\n{}", text(&cmds)));
        }
        assert_eq!(
            made.subvolumes(),
            fs.subvolumes(),
            "history {seed}\n{}",
            text(&cmds)
        );
    }
}

/// The programs the restore stage's scripts run, over a btrfs of plain
/// directories below T: a subvolume has mode 1755, and the empty directory a
/// snapshot has where one is nested in its origin 555, so that nothing can be
/// made in it.  A step that changes something fails if T/left is down to 1.
fn sh_btrfs(t: &std::path::Path) -> String {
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
    dir: &'a std::path::Path,
    bin: &'a str,
    said: std::cell::RefCell<String>,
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

    fn ask(&self, argv: &[&str]) -> Result<(bool, String), String> {
        Ok(self.output(argv))
    }

    fn is_sub(&self, p: &std::path::Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.mode() & 0o7777 == 0o1755)
    }

    fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        self.step("rename")?;
        std::fs::rename(from, to)
    }

    fn clear(&self, p: &std::path::Path) -> Result<crate::load::unflag::Walked, String> {
        self.step("clear").map_err(|e| e.to_string())?;
        let stubs = [
            "-type", "d", "-perm", "555", "-exec", "rm", "-rf", "{}", "+",
        ];
        self.output(&[&["find", &p.to_string_lossy()], &stubs[..]].concat());
        Ok(crate::load::unflag::Walked::default())
    }

    fn fs_uuids(&self, top: &std::path::Path) -> std::io::Result<[String; 2]> {
        let its: String = top.file_name().unwrap_or_default().to_string_lossy().into();
        Ok([its.clone(), its])
    }

    fn run_dir(&self) -> std::path::PathBuf {
        self.dir.join("run")
    }

    fn state(&self) -> Option<String> {
        None
    }

    fn say(&self, _: &str) {}

    fn warn(&self, text: &str) {
        *self.said.borrow_mut() += &format!("{text}\n");
    }
}

/// QA 23: a subvolume nested in a shared snapshot, below where what that is
/// a snapshot of has one nested, and a shared snapshot that goes there
/// itself: the empty directory btrfs leaves is in nobody's way.  The commands
/// are run, and run again after each of the restore's failed once.
#[test]
fn a_subvolume_nested_in_a_shared_snapshot_finds_its_place() {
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
    let slot = |p: &str| match p.strip_prefix(['5', '7', '9']) {
        Some(rest) => format!("@/.snapshots/{}/snapshot{rest}", &p[..1]),
        None => p.to_string(),
    };
    for (what, made) in cases {
        let root = slot(if made.contains('9') { "9" } else { "@" });
        let made = made.split(' ').map(|s| {
            let paths: Vec<String> = s.split('=').map(slot).collect();
            paths.join("=")
        });
        let subs = subvolumes(&made.collect::<Vec<_>>().join(" "));
        let b = subvolume_plan(&subs, &root, &["--repo", "/srv/repo"]);
        let (top, format) = subvolume_cmds(&b);
        // What the restore stage does while the top level is mounted.
        let cmds = b.stage(Stage::Restore);
        let at = |tool: &str| {
            let is = |c: &Cmd| c.argv.last() == Some(&top) && c.argv[0] == tool;
            cmds.iter().position(is).unwrap()
        };
        let restore = &cmds[at("mount") + 1..at("umount")];

        let t = crate::testutil::TempDir::new("shared-nested");
        let d = t.path().display().to_string();
        let here = |s: &str| s.replace(RUN_DIR, &format!("{d}/run"));
        for a in b
            .stages
            .iter()
            .flat_map(|(_, cmds)| cmds)
            .flat_map(|c| &c.argv)
        {
            assert!(a.len() < 128 << 10, "{what}: {} bytes: {a:.80}", a.len());
        }
        // Where the shared snapshots go.
        let is_made = |c: &&Cmd| c.argv.get(2).is_some_and(|v| v == "make");
        let places = restore.iter().filter(is_made);
        let places: Vec<String> = places
            .map(|c| here(&format!("{top}/{}", c.argv[4])))
            .collect();
        let script = |cmds: &[Cmd]| format!("set -e\n{}", here(&text(cmds)));
        let (format, top) = (script(&format), here(&top));
        let bin = sh_btrfs(t.path());
        let (tmp, left) = (t.path().join("tmp"), t.path().join("left"));
        let file = t.path().join("script");
        let run = |script: &str, cut: usize| {
            std::fs::write(&left, cut.to_string()).unwrap();
            std::fs::write(&file, script).unwrap();
            let out = run_script(&format!(". {}", file.display()), &bin, t.path(), &tmp, None);
            let said = String::from_utf8_lossy(&out.stderr).into_owned();
            (out.status.success(), said)
        };
        let restored = |cut: usize| {
            // The main restore makes a directory in each's place.
            for p in &places {
                if let Err(e) = std::fs::create_dir_all(p) {
                    return (false, format!("{p}: {e}"));
                }
            }
            std::fs::write(&left, cut.to_string()).unwrap();
            for c in restore {
                let (ok, said) = if c.argv[1] == snapshots::VERB {
                    let args: Vec<String> = c.argv[2..].iter().map(|a| here(a)).collect();
                    let on = ShBtrfs {
                        dir: t.path(),
                        bin: &bin,
                        said: std::cell::RefCell::default(),
                    };
                    let ok = snapshots::run(&args, &on) == 0;
                    (ok, on.said.into_inner())
                } else {
                    let cut = std::fs::read_to_string(&left).unwrap();
                    run(
                        &script(std::slice::from_ref(c)),
                        cut.trim().parse().unwrap(),
                    )
                };
                if !ok {
                    return (false, format!("{}: {said}", c.shell()));
                }
            }
            (true, String::new())
        };
        let mut want: Vec<&str> = subs.iter().map(|s| s.1.as_str()).collect();
        want.sort_unstable();
        let find = format!("cd {top}; find . -type d -perm 1755 | sed 's,^./,,' | LC_ALL=C sort");
        let step = if subs.len() > 60 { 100 } else { 1 };
        for cut in (0..).step_by(step) {
            let _ = std::fs::remove_dir_all(&top);
            std::fs::create_dir_all(&top).unwrap();
            // A new btrfs: its UUIDs are in no list (here they are inode numbers, which ext4 uses again).
            for list in ["whole", "begun", "made"] {
                let _ = std::fs::remove_file(t.path().join(format!("run/btrfs.{list}")));
            }
            let (ok, e) = run(&format, 0);
            assert!(ok, "{what}: {e}\n{format}");
            let (mut ok, mut e) = restored(cut);
            if cut > 0 {
                let left = std::fs::read_to_string(&left).unwrap();
                assert_eq!(ok, left.trim() != "0", "{what}: {cut}: {e}");
                if ok {
                    assert!(cut > 3, "{what}: only {cut} steps");
                    break;
                }
                (ok, e) = restored(0);
            }
            assert!(ok, "{what}, cut {cut}: {e}\n{}", text(restore));
            let there = run_script(&find, "", t.path(), &tmp, None).stdout;
            let there = String::from_utf8(there).unwrap();
            assert_eq!(there.lines().collect::<Vec<_>>(), want, "{what}, cut {cut}");
        }
    }
}

/// @ with one shared snapshot, whose backup has the file w/d/e/f and nothing else, w/d/e
/// being a subvolume nested in it: on a btrfs of plain directories (`sh_btrfs`).
struct NestedInShared {
    t: crate::testutil::TempDir,
    top: std::path::PathBuf,
    bin: String,
    /// The arguments of the snapshot's steps: make, nest, fill and place.
    steps: Vec<Vec<String>>,
}

impl NestedInShared {
    fn new() -> Self {
        let subs =
            subvolumes("@ @/.snapshots @/.snapshots/5/snapshot=@ @/.snapshots/5/snapshot/w/d/e");
        let b = subvolume_plan(&subs, "@", &["--repo", "/srv/repo"]);
        let t = crate::testutil::TempDir::new("nested-symlink");
        let run_dir = t.path().join("run").display().to_string();
        let steps = b.stage(Stage::Restore).iter();
        let steps = steps.filter(|c| c.argv.get(1).is_some_and(|v| v == snapshots::VERB));
        let steps: Vec<Vec<String>> = steps
            .map(|c| {
                c.argv[2..]
                    .iter()
                    .map(|a| a.replace(RUN_DIR, &run_dir))
                    .collect()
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

    fn live(&self) -> std::path::PathBuf {
        self.top.join("@")
    }

    fn place(&self) -> std::path::PathBuf {
        self.top.join("@/.snapshots/5/snapshot")
    }

    fn temp(&self) -> std::path::PathBuf {
        self.top
            .join(snapshots::unfinished(snapshots::UNFINISHED, 258))
    }

    fn outside(&self) -> std::path::PathBuf {
        self.t.path().join("outside")
    }

    /// The subvolume P, as `sh_btrfs` has one.
    fn subvolume(p: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(p).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o1755)).unwrap();
    }

    /// A new btrfs, as the main restore leaves it, with the folders real/d and w/k in @,
    /// real/d outside it, and then what CHANGE, a script run in @, makes of that.
    fn begin(&self, change: &str) {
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
        assert!(o.status.success(), "{script}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    }

    /// Runs the steps VERBS; the `CUT`th thing they change fails (0: none does).  Whether
    /// all ended well, and what they said.
    fn run(&self, verbs: &[&str], cut: usize) -> (bool, String) {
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
    let n = NestedInShared::new();
    let mut wrong = Vec::new();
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
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An earlier bko-holt made it through the symlink, and was cut off then: it is made
/// where it belongs.
#[test]
fn a_nested_subvolume_in_the_wrong_place_is_made_in_the_right_one() {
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

/// The snapshot is in its place, with files, and in no list, as after a restart: it may
/// be whole, so nothing in it is removed before the exact restore, and nothing is made where
/// a symlink leads.  That is said, and the files come right, as ever.
#[test]
fn nothing_is_removed_for_a_nested_subvolume_in_a_snapshot_in_its_place() {
    use std::os::unix::fs::MetadataExt;
    let n = NestedInShared::new();
    let forget = || std::fs::remove_file(n.t.path().join("run/btrfs.whole")).unwrap();
    // Whole: the subvolume stays the one it was.
    n.begin("");
    assert!(n.run(&NESTED_STEPS, 0).0);
    let e = n.place().join("w/d/e");
    let was = std::fs::metadata(&e).unwrap().ino();
    forget();
    let (ok, said) = n.run(&NESTED_STEPS, 0);
    assert!(ok && !said.contains("w/d/e"), "{said}");
    assert_eq!(n.restored(), NESTED_WHOLE);
    assert_eq!(std::fs::metadata(&e).unwrap().ino(), was);

    // Changed since.  (The place is four levels below the top.)
    for to in ["real", "../../../real", "$o/real"] {
        n.begin("");
        assert!(n.run(&NESTED_STEPS, 0).0);
        forget();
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
        let is_said =
            "@/.snapshots/5/snapshot/w/d/e: comes back as a directory, not as a subvolume";
        assert!(said.contains(is_said), "{to}: {said}");
        let (ok, said) = n.run(&NESTED_STEPS, 0);
        assert!(ok, "{to}: {said}");
        assert_eq!(n.restored(), NESTED_WHOLE.replace(" s", ""), "{to}");
        assert_eq!(n.others(), others, "{to}");
    }

    // A file stays too, and the step fails, as ever: only the restore may replace it.
    for at in ["w", "w/d", "w/d/e"] {
        n.begin("");
        assert!(n.run(&NESTED_STEPS, 0).0);
        forget();
        let file = n.place().join(at);
        std::fs::remove_dir_all(&file).unwrap();
        std::fs::write(&file, "kept").unwrap();
        let (ok, said) = n.run(&["make", "nest"], 0);
        assert!(!ok && !said.contains("comes back"), "{at}: {said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept", "{at}");
    }
}

/// A subvolume nested below a mounted one, whose place there another
/// mount covers (`shared::hidden`): made empty, and the note says where
/// it lies and which mount covers it.
#[test]
fn a_hidden_subvolume_made_empty_says_what_covers_it() {
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let j = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}, {"id": 257, "top_level": 5, "path": "<FS_TREE>/@srv", "readonly": false}, {"id": 258, "top_level": 256, "path": "<FS_TREE>/@rootfs/srv/data", "readonly": false}],"#,
        )
        .replace(
            r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
            &format!(
                r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fsu}", "file": "/srv", "type": "btrfs", "options": "subvol=@srv", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    assert!(
        j.contains("@rootfs/srv/data") && j.contains("subvol=@srv"),
        "{j}"
    );
    let b = built_from(&j, &[]);
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @rootfs/srv/data (at /srv/data, covered by the mount at /srv)")), "{n}");
}

/// A btrfs whose superblock has `default_subvol` with the top level as
/// its default (`BigLinux`'s set-default to ID 5, run at every boot): one
/// `set-default` of the top level sets the flag again.  Without the
/// flag, nothing; with another default, only that subvolume's.
#[test]
fn default_subvol_flag_kept() {
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let plain = r#""default_subvolume": {"id": 5}, "quota_enabled": false"#;
    let flagged = sample::bios_mbr().replace(
        plain,
        &format!(r#""features": ["mixed_backref", "default_subvol", "extended_iref"], {plain}"#),
    );
    assert_ne!(flagged, sample::bios_mbr());
    let b = built_from(&flagged, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    assert_eq!(f.matches("btrfs subvolume set-default").count(), 1, "{f}");
    let set = f
        .find(&format!("btrfs subvolume set-default {top}\n"))
        .expect(&f);
    assert!(
        f.find(&format!("btrfs subvolume create {top}/@rootfs\n"))
            .expect(&f)
            < set
            && set < f.find(&format!("umount {top}\n")).expect(&f),
        "{f}"
    );
    assert!(
        !text(built_from(&sample::bios_mbr(), &[]).stage(Stage::Format)).contains("set-default")
    );
    let other = flagged.replace(
        r#""default_subvolume": {"id": 5}"#,
        r#""default_subvolume": {"id": 256}"#,
    );
    let f = text(built_from(&other, &[]).stage(Stage::Format));
    assert_eq!(f.matches("btrfs subvolume set-default").count(), 1, "{f}");
    assert!(
        f.contains(&format!("btrfs subvolume set-default {top}/@rootfs\n")),
        "{f}"
    );
}

/// btrfs numbers subvolumes in the order they are made, so a gap in the
/// source's IDs is burnt with placeholders.  Past 4096 none are made: each
/// subvolume after such a gap gets another ID than the source's, which a
/// plan must at least say.  (A text that names the subvolume says nothing of
/// its ID: a note lists the ones made empty.)
#[test]
#[ignore = "cmds-7: subvolume IDs after a gap over 4096 change unsaid"]
fn btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be() {
    let subs: [(u64, &str); 4] = [
        (256, "@rootfs"),
        (5000, "@swap"),
        (5001, "@images"),
        (5003, "@libvirt"),
    ];
    let list: Vec<String> = subs
        .iter()
        .map(|(id, p)| {
            format!(r#"{{"id": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "readonly": false}}"#)
        })
        .collect();
    let one = r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#;
    let j = sample::bios_mbr().replace(one, &format!(r#""subvolumes": [{}],"#, list.join(", ")));
    assert_ne!(j, sample::bios_mbr());
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // btrfs gives each subvolume made the next ID, from 256 up.
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/");
    let mut next = 256u64;
    let mut made: Vec<(String, u64)> = Vec::new();
    for c in b.stage(Stage::Format) {
        let a: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        if let ["btrfs", "subvolume", "create" | "snapshot", .., path] = a.as_slice() {
            if let Some(p) = path.strip_prefix(&top) {
                made.push((p.to_string(), next));
            }
            next += 1;
        }
    }
    let mut wrong = Vec::new();
    for (id, path) in subs {
        let got = made
            .iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("{path} isn't made: {made:?}"))
            .1;
        let said = b.problems.iter().chain(&b.notes).any(|t| {
            t.contains(&id.to_string()) || t.contains("subvolume ID") || t.contains("subvolid")
        });
        if got != id && !said {
            wrong.push(format!(
                "{path}: source ID {id}, made as {got}, with no problem or note"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes: {:?}", b.notes);
}

/// r2fields-6: a filesystem with quotas on (XFS's quota_flags, ext4's
/// `quota` feature) has limits in its metadata that no archiver carries:
/// load puts them back or says they're gone.
#[test]
#[ignore = "r2fields-6: quota limits are lost unsaid"]
fn audit_r2fields6_quota_limits_are_not_lost_silently() {
    let speaks = |b: &Built| {
        told(b, |m| m.to_lowercase().contains("quota"))
            || every_command(b).lines().any(|l| {
                ["xfs_quota", "setquota", "edquota", "repquota"]
                    .iter()
                    .any(|t| l.contains(t))
            })
    };
    let mut silent = Vec::new();

    let mut v = corpus_dump("rocky10");
    let plain = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(
        plain.problems.is_empty() && !speaks(&plain),
        "{:?}",
        plain.notes
    );
    // User quotas accounted, enforced and checked (the superblock's qflags).
    partition_content(&mut v, "vda3").put("quota_flags", "0x0007");
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    if !speaks(&b) {
        silent.push(format!("xfs quota_flags: notes {:?}", b.notes));
    }

    let plain = built_from(&sample::bios_mbr(), &[]);
    assert!(!speaks(&plain), "{:?}", plain.notes);
    let ext4 = swapped(
        &sample::bios_mbr(),
        r#""has_journal", "#,
        r#""has_journal", "quota", "#,
    );
    let b = built_from(&ext4, &[]);
    assert!(
        every_command(&b).contains("quota"),
        "the feature is asked of mke2fs"
    );
    if !speaks(&b) {
        silent.push(format!("ext4 quota: notes {:?}", b.notes));
    }
    assert!(
        silent.is_empty(),
        "the limits come back empty, unsaid: {silent:#?}"
    );
}
