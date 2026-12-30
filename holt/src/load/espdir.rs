//! `load`'s side of the boot filesystems that the installed system never
//! mounts (docs/design/stick-stacks.md, D9, the user 2026-12-08).
//!
//! - The ESPs that a stick backup has in its tree under
//!   `crate::boot::TREE_ESP_DIR` (a RAID's ESP copies, proxmox-boot-tool's;
//!   `bko-holt source open` mounted them there).  The mount stage mounts each
//!   restored one at its path under the target, so the archiver fills it from
//!   the backup.  The boot stage first unmounts them, removes the directories
//!   and puts the restored /run's times back as the backup had them, as
//!   `crate::load::zfs_be` does for /run/bko-be.
//! - One of those copies in the place of the ESP that fstab mounts at
//!   /boot/efi, when that was on the missing disk of a degraded array built as
//!   it was (`bko-stick-stacks heal`'s DEGRADED layout): the copy with the
//!   UUID that fstab names.  It is filled at its path under `TREE_ESP_DIR`
//!   like the others, and once they are unmounted the boot stage mounts it at
//!   /boot/efi, for GRUB to be installed on it (the user's decision,
//!   2026-12-14).  Not before: the backup's /boot/efi is an empty directory,
//!   and the restored tree is compared with the backup before the boot stage.
//! - An ESP that no fstab line mounts, but that a dump made in an opened
//!   source has at /efi or /boot and marks `gpt_auto` in boot.esps (source
//!   open put it where systemd's gpt-auto would), with a backup source there:
//!   mounted there for the restore, so that its files go back on it, not into
//!   the root's directory.  A running dump's ESP there has no such mark;
//!   since the A100's neon (2026-12-15) `crate::load::unlisted` mounts it
//!   there too, as any filesystem mounted where no fstab line mounts it.
//!
//! The systems with their own tree (Solus, GNOME OS, KDE Linux, `SteamOS`,
//! Ubuntu Core, Tiny Hat) mount theirs in their own modules and are left alone
//! here.

use super::commands::{Builder, Cmd, mount_options};
use super::shell_quote;
use crate::boot::TREE_ESP_DIR;
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// Whether PATH is one directory right under `TREE_ESP_DIR`, of the names
/// source open gives them (a PARTUUID, a volume ID, a kernel name).  Such a path stays
/// below the target it is put after.
pub(crate) fn is_tree_esp_path(path: &str) -> bool {
    path.strip_prefix(TREE_ESP_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|name| {
            !matches!(name, "" | "." | "..")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}

impl Builder<'_> {
    /// The backup sources of ESPs under `TREE_ESP_DIR`: (path, the dump's
    /// device, the options the backup read it with), by path.
    fn tree_esp_sources(&self) -> Vec<(String, String, String)> {
        // autorewritten
        let mut sources: Vec<_> = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter(|b| b.get("from").is_none_or(Value::is_null))
            .filter(|b| b.get_str("fstype") == Some("vfat"))
            .filter_map(|b| {
                let path = s(b, "path").filter(|p| is_tree_esp_path(p))?;
                let options = b.str_at(&["mount", "options"]).unwrap_or_default();
                Some((path, s(b, "device")?, options.to_string()))
            })
            .collect();
        sources.sort();
        sources
    }

    /// The tree ESPs this plan mounts, those whose device is restored: (path,
    /// the target's device), by path.
    pub(crate) fn tree_esp_mounted(&self) -> Vec<(String, String)> {
        self.tree_esp_sources()
            .into_iter()
            .filter(|(_, dev, _)| !self.unmade.contains(dev))
            .filter_map(|(path, dev, _)| Some((path, self.names.dev(&dev)?)))
            .collect()
    }

    /// The ESP copy that stands in for fstab's /boot/efi, whose own disk the
    /// backup lacks: (the dump's device, the target's, fstab's options).
    /// Only where no vfat (or auto) /boot/efi line of fstab resolves to
    /// anything in the dump, a restored tree ESP has the UUID one of them
    /// names, and the mount stage mounts nothing there.  No dump is like
    /// that by itself (its fstab line would resolve): `bko-stick-stacks
    /// heal` makes it so.
    pub(crate) fn tree_esp_for_boot_efi(&self) -> Option<(String, String, String)> {
        // autorewritten
        let at = format!("{}/boot/efi", self.opts.target);
        if self.fam.is_some() || self.mount_points.contains(&at) {
            return None;
        }
        let lines: Vec<&Value> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|line| matches!(line.get_str("type"), Some("vfat" | "auto")))
            .filter(|line| {
                line.get_str("file")
                    .is_some_and(|file| file.trim_end_matches('/') == "/boot/efi")
            })
            .collect();
        if lines.iter().any(|l| l.get_str("resolves_to").is_some()) {
            return None;
        }
        let copies = self.tree_esp_sources();
        lines.into_iter().find_map(|line| {
            let spec = line.get_str("spec")?;
            let uuid = spec
                .strip_prefix("UUID=")
                .or_else(|| spec.strip_prefix("/dev/disk/by-uuid/"))?
                .trim_matches('"');
            let has_uuid = |dev: &str| {
                self.layout
                    .content(dev)
                    .and_then(|c| c.get_str("uuid"))
                    .is_some_and(|u| u.eq_ignore_ascii_case(uuid))
            };
            // The first copy with that UUID only: where its disk isn't
            // restored, no other is looked for.
            let (_, dev, _) = copies
                .iter()
                .find(|(_, dev, _)| !self.unmade.contains(dev) && has_uuid(dev))?;
            let to = self.names.dev(dev)?;
            Some((dev.clone(), to, s(line, "options").unwrap_or_default()))
        })
    }

    /// The boot stage's mount of it, after `tree_esp_unmount_cmds`; the close
    /// stage unmounts the whole target.  `noatime`: the atimes the boot stage
    /// puts back were listed with nothing mounted there, so what it reads of
    /// the copy's files mustn't change theirs.  A second run of the stage
    /// finds it mounted.
    pub(crate) fn tree_esp_boot_efi_mount(&self) -> Option<Cmd> {
        // autorewritten
        let (dev, to, options) = self.tree_esp_for_boot_efi()?;
        let at = format!("{}/boot/efi", self.opts.target);
        let options = format!("{},noatime", mount_options(&options));
        let mut mount = Cmd::new(&["mount", "-t", "vfat", "-o", &options, &to, &at]);
        // Its `why` is then that of the time option added, if one was.
        self.fat_time("/boot/efi", &mut mount);
        let time = mount.why.map(|w| format!("; {w}")).unwrap_or_default();
        let words: Vec<String> = mount.argv.iter().map(|a| shell_quote(a)).collect();
        let script = format!("mountpoint -q {} || {}", shell_quote(&at), words.join(" "));
        Some(
            Cmd::new(&["sh", "-c", &script])
                .may_lack(&["mountpoint"])
                .why(format!(
                    "{dev}, an ESP copy the backup has, with the UUID fstab names for /boot/efi: the ESP that had it was on a disk missing from the backup{time}"
                )),
        )
    }

    /// The mount stage's mounts of the ESPs under `TREE_ESP_DIR`, each with
    /// its path; a note for one whose disk isn't restored.
    pub(crate) fn tree_esp_mounts(&mut self) -> Vec<(String, Cmd)> {
        // autorewritten
        if self.fam.is_some() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (path, dev, options) in self.tree_esp_sources() {
            if self.unmade.contains(&dev) {
                continue;
            }
            let Some(to) = self.names.dev(&dev) else {
                self.notes.push(format!(
                    "the ESP {dev} the backup has at {path} (one the installed system never mounts) isn't restored: its files aren't either"
                ));
                continue;
            };
            // The options the backup read it with (D11's), less `ro`: the
            // names it writes are the ones it read.
            let options = mount_options(&options);
            let at = format!("{}{path}", self.opts.target);
            let mount = Cmd::new(&["mount", "-t", "vfat", "-o", &options, &to, &at]).why(format!(
                "{dev}: an ESP the installed system never mounts (a RAID's copy, proxmox-boot-tool's), filled from the backup's {path}; unmounted again before the boot stage"
            ));
            out.push((path, mount));
        }
        out
    }

    /// The mount stage's mount of an ESP no fstab line mounts at /efi or
    /// /boot (gpt-auto's), when a dump made in an opened source marks it
    /// `gpt_auto` and the backup has its files there: of several at one
    /// place, the first that can be mounted.  HAVE: the mount points the
    /// stage has already.
    pub(crate) fn gpt_auto_esp_mounts(&mut self, have: &[String]) -> Vec<(String, Cmd)> {
        // autorewritten
        if self.fam.is_some() {
            return Vec::new();
        }
        let in_fstab = |at: &str| {
            let lines = self.layout.arr(&["storage", "fstab"]).iter();
            lines
                .filter_map(|l| l.get_str("file"))
                .any(|f| f.trim_end_matches('/') == at)
        };
        let backed_up = |dev: &str, at: &str| {
            let sources = self.layout.arr(&["storage", "backup_sources"]);
            sources
                .iter()
                .any(|b| b.get_str("path") == Some(at) && b.get_str("device") == Some(dev))
        };
        let mut out: Vec<(String, Cmd)> = Vec::new();
        for esp in self.layout.arr(&["boot", "esps"]) {
            let (Some(at), Some(dev)) = (esp.get_str("mounted_at"), esp.get_str("device")) else {
                continue;
            };
            if esp.get_bool("gpt_auto") != Some(true)
                || !matches!(at, "/efi" | "/boot")
                || have.iter().any(|p| p == at)
                || out.iter().any(|(p, _)| p == at)
                || in_fstab(at)
                || !backed_up(dev, at)
                || self.unmade.contains(dev)
            {
                continue;
            }
            let Some(to) = self.names.dev(dev) else {
                continue;
            };
            self.notes.push(format!(
                "the ESP {dev} is mounted at {at} for the restore, though fstab has no line for it (systemd's gpt-auto mounts it there)"
            ));
            // The options the source had it mounted with, less `ro`; the
            // defaults where the dump doesn't list the mount.
            let mounts = self.layout.arr(&["storage", "mounts"]);
            let mounted = mounts.iter().find(|m| m.get_str("target") == Some(at));
            let had = |k: &str| mounted.and_then(|m| m.get_str(k)).unwrap_or_default();
            let options = mount_options(&format!("{},{}", had("options"), had("super_options")));
            let dir = format!("{}{at}", self.opts.target);
            let mount = Cmd::new(&["mount", "-t", "vfat", "-o", &options, &to, &dir]);
            out.push((at.to_string(), mount));
        }
        out
    }

    /// The boot stage's first steps: the tree ESPs unmounted (the last
    /// mounted first), their directories and `TREE_ESP_DIR` removed, the
    /// restored /run's times put back as the archiver set them.
    pub(crate) fn tree_esp_unmount_cmds(&self) -> Vec<Cmd> {
        // autorewritten
        if self.fam.is_some() {
            return Vec::new();
        }
        let t = &self.opts.target;
        let dirs: Vec<String> = self
            .tree_esp_mounted()
            .iter()
            .map(|(path, _)| shell_quote(&format!("{t}{path}")))
            .collect();
        let mut out: Vec<Cmd> = dirs
            .iter()
            .rev()
            .map(|d| Cmd::new(&["sh", "-c", &format!("! mountpoint -q {d} || umount {d}")]))
            .collect();
        let Some(first) = out.first_mut() else {
            return out;
        };
        first.why = Some(format!(
            "the ESPs the installed system never mounts, restored: unmounted, {t}{TREE_ESP_DIR} removed, {t}/run's times kept"
        ));
        let top = shell_quote(&format!("{t}{TREE_ESP_DIR}"));
        let rmdirs: Vec<String> = dirs
            .iter()
            .chain([&top])
            .map(|d| format!("[ ! -d {d} ] || rmdir {d}"))
            .collect();
        let rmdirs = rmdirs.join("; ");
        let run = shell_quote(&format!("{t}/run"));
        // Without a file to keep /run's times in, or with no directory of
        // its own at /run, nothing is removed.  Otherwise the exit status is
        // the removals'.
        out.push(Cmd::new(&[
            "sh",
            "-c",
            &format!(
                "[ -d {run} ] && [ ! -L {run} ] || exit 0; r=$(mktemp) || exit 1; touch -r {run} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; {{ {rmdirs}; }}; s=$?; touch -c -r \"$r\" {run}; rm -f \"$r\"; exit $s"
            ),
        ]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse as json;
    use crate::load::layout::{Layout, sample};
    use crate::load::{Parsed, Stage, commands, parse_args, target::Mapping};

    #[test]
    fn tree_esp_paths() {
        for name in ["0b0b0b0b-0000-4000-8000-000000000001", "sd_B.1", "..."] {
            assert!(is_tree_esp_path(&format!("/run/bko-esp/{name}")), "{name}");
        }
        for rest in ["", "/", "/.", "/..", "/a/b", "//a", "/a b", "/é", "x"] {
            assert!(!is_tree_esp_path(&format!("/run/bko-esp{rest}")), "{rest}");
        }
        assert!(!is_tree_esp_path("/mnt/run/bko-esp/a"));
    }

    /// V with CHANGES made, each `PATH = JSON`, one a line.
    fn with(v: &Value, changes: &str) -> Value {
        let mut v = v.clone();
        for (path, to) in changes.lines().filter_map(|c| c.split_once(" = ")) {
            let path: Vec<&str> = path.split_whitespace().collect();
            let (key, parent) = path.split_last().unwrap();
            v.at_mut(parent).expect(to).put(key, json(to).expect(to));
        }
        v
    }

    /// Two disks with ESPs, for `small`.
    const DISKS: [&str; 2] = [
        r#"{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "content": null,
            "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4d"}, "partitions": [
              {"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 204800, "type": "0xef", "content": {"type": "vfat", "uuid": "c1c1-c1c1"}},
              {"name": "vdc2", "number": 2, "start_lba": 206848, "sectors": 204800, "type": "0xef", "content": {"type": "vfat", "uuid": "c2c2-c2c2"}}]}"#,
        r#"{"name": "vdd", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "content": null,
            "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4e"}, "partitions": [
              {"name": "vdd1", "number": 1, "start_lba": 2048, "sectors": 204800, "type": "0xef", "content": {"type": "vfat", "uuid": "d1d1-d1d1"}}]}"#,
    ];

    /// `bios_mbr` with vdc, restored onto vdy, and vdd, which isn't.  The
    /// backup has their ESPs under `TREE_ESP_DIR`, in no order: vdd1 at a,
    /// vdc1 at b, vdc2 at c.
    fn small() -> Value {
        let mut v = json(&sample::bios_mbr()).unwrap();
        let disks = v.at_mut(&["storage", "disks"]);
        let disks = disks.and_then(Value::as_array_mut).unwrap();
        disks.extend(DISKS.map(|d| json(d).unwrap()));
        with(
            &v,
            r#"storage backup_sources = [{"path": "/run/bko-esp/b", "device": "vdc1", "fstype": "vfat", "from": null, "mount": {"options": "ro,umask=0077"}}, {"path": "/run/bko-esp/c", "device": "vdc2", "fstype": "vfat"}, {"path": "/run/bko-esp/a", "device": "vdd1", "fstype": "vfat"}]"#,
        )
    }

    /// What the plan of V has of its ESPs: the steps that mount a vfat, ask
    /// for a mount point or remove a directory, each with a `#`, the tools it
    /// may lack and its `why`; then the notes.
    fn planned(v: &Value, args: &[&str]) -> Vec<String> {
        // autorewritten
        let layout = Layout::from_json(v.clone()).unwrap();
        let args = [&["l.json"], args].concat();
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let Ok(Parsed::Run(opts)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let pairs = vec![("vda".into(), "vdx".into()), ("vdc".into(), "vdy".into())];
        let mapping = Mapping {
            pairs,
            ..Mapping::default()
        };
        let mut plan = commands::build(&layout, &opts, &mapping);
        let mut got = Vec::new();
        for c in [Stage::Mount, Stage::Boot].map(|s| plan.stage(s)).concat() {
            let step = c.argv.join(" ");
            let words = ["mount -t vfat ", "mountpoint -q ", "rmdir "];
            if words.iter().any(|w| step.contains(w)) {
                let (lacks, why) = (c.may_lack.concat(), c.why.unwrap_or_default());
                got.push(format!("{step} #{lacks} {why}"));
            }
        }
        plan.notes.retain(|n| n.starts_with("the ESP "));
        got.extend(plan.notes);
        got
    }

    #[test]
    fn tree_esps_are_filled_and_taken_away() {
        // autorewritten
        let want = r#"mount -t vfat -o umask=0077 /dev/vdy1 /mnt/x y/run/bko-esp/b # vdc1: an ESP the installed system never mounts (a RAID's copy, proxmox-boot-tool's), filled from the backup's /run/bko-esp/b; unmounted again before the boot stage
mount -t vfat -o defaults /dev/vdy2 /mnt/x y/run/bko-esp/c # vdc2: an ESP the installed system never mounts (a RAID's copy, proxmox-boot-tool's), filled from the backup's /run/bko-esp/c; unmounted again before the boot stage
sh -c ! mountpoint -q '/mnt/x y/run/bko-esp/c' || umount '/mnt/x y/run/bko-esp/c' # the ESPs the installed system never mounts, restored: unmounted, /mnt/x y/run/bko-esp removed, /mnt/x y/run's times kept
sh -c ! mountpoint -q '/mnt/x y/run/bko-esp/b' || umount '/mnt/x y/run/bko-esp/b' # 
sh -c [ -d '/mnt/x y/run' ] && [ ! -L '/mnt/x y/run' ] || exit 0; r=$(mktemp) || exit 1; touch -r '/mnt/x y/run' "$r" || { rm -f "$r"; exit 1; }; { [ ! -d '/mnt/x y/run/bko-esp/b' ] || rmdir '/mnt/x y/run/bko-esp/b'; [ ! -d '/mnt/x y/run/bko-esp/c' ] || rmdir '/mnt/x y/run/bko-esp/c'; [ ! -d '/mnt/x y/run/bko-esp' ] || rmdir '/mnt/x y/run/bko-esp'; }; s=$?; touch -c -r "$r" '/mnt/x y/run'; rm -f "$r"; exit $s # 
the ESP vdd1 the backup has at /run/bko-esp/a (one the installed system never mounts) isn't restored: its files aren't either"#;
        let got = planned(&small(), &["--target", "/mnt/x y"]);
        assert_eq!(got, want.lines().collect::<Vec<_>>());
        let other = planned(&with(&small(), r#"os family = "freebsd""#), &[]).concat();
        assert!(!other.contains("bko-esp"), "{other}");
    }

    #[test]
    fn which_sources_are_tree_esps() {
        // autorewritten
        let unread = "storage disks 1 partitions 0 content = null";
        for (change, args, steps) in [
            ("", &[][..], 3),
            (r#"storage backup_sources 0 path = "/bko-esp/b""#, &[], 0),
            (r#"storage backup_sources 0 from = "/x""#, &[], 0),
            (r#"storage backup_sources 0 fstype = "msdos""#, &[], 0),
            ("storage backup_sources 0 fstype = null", &[], 0),
            ("storage backup_sources 0 device = null", &[], 0),
            // Nothing recognised on it, and restored without: `unmade`.
            (unread, &["--accept-empty", "vdc1"], 0),
        ] {
            let got = planned(&with(&small(), change), args);
            // (Elsewhere, unlisted.rs mounts it, where it was.)
            for (at, steps) in [("bko-esp/b", steps), ("bko-esp/c", 3)] {
                let its = |l: &&String| l.contains(at) && !l.contains("by no fstab line");
                let n = got.iter().filter(its).count();
                assert_eq!(n, steps, "{at}, {change}: {got:#?}");
            }
        }
    }

    #[test]
    fn a_copy_with_fstabs_uuid_stands_in_for_boot_efi() {
        // autorewritten
        let v = with(
            &small(),
            r#"storage fstab = [{"spec": "UUID=D1D1-D1D1", "file": "/boot/efi", "type": "vfat"}, {"spec": "UUID=\"C1C1-C1C1\"", "file": "/boot/efi//", "type": "vfat", "options": "umask=0022,ro", "resolves_to": null}, {"spec": "/dev/vda1", "file": "/srv", "type": "ext4", "options": "defaults", "resolves_to": "vda1"}]"#,
        );
        let usual = Some(("umask=0022,noatime", 1));
        let by_id = r#"storage fstab 1 spec = "/dev/disk/by-uuid/c1c1-c1c1""#;
        let bare = "storage fstab 1 options = null";
        let vdc2 = r#"storage fstab 0 spec = "UUID=c2c2-c2c2""#;
        // vdd1, not restored, is now the first copy with the UUID.
        let hidden = r#"storage disks 2 partitions 0 content uuid = "c1c1-c1c1""#;
        for (change, want) in [
            ("", usual),
            (by_id, usual),
            (r#"storage fstab 1 type = "auto""#, usual),
            (bare, Some(("defaults,noatime", 1))),
            (vdc2, Some(("defaults,noatime", 2))),
            (r#"storage fstab 1 spec = "PARTUUID=c1c1-c1c1""#, None),
            (r#"storage fstab 1 spec = "UUID=c1c1""#, None),
            (r#"storage fstab 1 type = "ext4""#, None),
            (r#"storage fstab 1 file = "/boot/efi2""#, None),
            (r#"storage fstab 0 resolves_to = "vdd1""#, None),
            (r#"storage fstab 1 resolves_to = "vdd1""#, None),
            // Something else is mounted there.
            (r#"storage fstab 2 file = "/boot/efi""#, None),
            (hidden, None),
            (r#"os family = "freebsd""#, None),
        ] {
            let mut got = planned(&with(&v, change), &["--target", "/mnt/x y"]);
            got.retain(|l| l.contains("mountpoint -q '/mnt/x y/boot/efi' "));
            let want = want.map(|(options, n)| format!("sh -c mountpoint -q '/mnt/x y/boot/efi' || mount -t vfat -o {options} /dev/vdy{n} '/mnt/x y/boot/efi' #mountpoint vdc{n}, an ESP copy the backup has, with the UUID fstab names for /boot/efi: the ESP that had it was on a disk missing from the backup"));
            assert_eq!(got, Vec::from_iter(want), "{change}");
        }
        // The time option, and why.
        let got = planned(&with(&v, "storage sys_tz_minuteswest = -60"), &[]);
        let got = got.join("\n");
        for timed in [
            ",noatime,time_offset=60 ",
            "backup; time_offset=60: ",
            " kept /boot/efi's FAT ",
        ] {
            assert!(got.contains(timed), "{timed}: {got}");
        }
    }

    #[test]
    fn a_gpt_auto_esp_is_mounted_where_it_was() {
        // autorewritten
        let v = with(
            &small(),
            r#"storage backup_sources = [{"path": "/efi", "device": "vdc1"}, {"path": "/efi", "device": "vdc2"}, {"path": "/efi", "device": "vdd1"}, {"path": "/boot/efi", "device": "vdc1"}]
               storage mounts = [{"target": "/srv", "options": "no"}, {"target": "/efi", "options": "ro,umask=0077", "super_options": "ro,utf8"}, {"target": "/efi", "options": "no"}]
               boot esps = [{"mounted_at": "/efi", "device": "vdc1", "gpt_auto": true}, {"mounted_at": "/efi", "device": "vdc2", "gpt_auto": true}]"#,
        );
        let first = Some(("umask=0077,utf8", 1));
        let second = Some(("umask=0077,utf8", 2));
        let unread = "storage disks 1 partitions 0 content = null\nstorage backup_sources 0 fstype = \"vfat\"";
        for (change, want) in [
            ("", first),
            ("storage mounts = []", Some(("defaults", 1))),
            ("boot esps 0 gpt_auto = false", second),
            (r#"boot esps 0 device = "vdd1""#, second),
            (r#"boot esps 0 mounted_at = "/boot/efi""#, second),
            ("boot esps 0 mounted_at = null", second),
            (r#"storage backup_sources 0 path = "/boot""#, second),
            // Nothing recognised on it, and restored without: `unmade`.
            (unread, second),
            (r#"storage fstab 1 file = "/efi/""#, None),
            (r#"os family = "freebsd""#, None),
        ] {
            let want = want.map(|(options, n)| format!("mount -t vfat -o {options} /dev/vdy{n} /mnt/bko-target/efi # \nthe ESP vdc{n} is mounted at /efi for the restore, though fstab has no line for it (systemd's gpt-auto mounts it there)"));
            let got = planned(&with(&v, change), &["--accept-empty", "vdc1"]).join("\n");
            assert_eq!(got, want.unwrap_or_default(), "{change}");
        }
        // At /boot too, where fstab has no line for it.
        let boot = "storage fstab 1 file = \"/x\"\nboot esps 0 mounted_at = \"/boot\"\nstorage backup_sources 0 path = \"/boot\"";
        let got = planned(&with(&v, boot), &[]).join("\n");
        for at in ["vdc1 is mounted at /boot", "vdc2 is mounted at /efi"] {
            assert!(got.contains(at), "{at}: {got}");
        }
    }
}
