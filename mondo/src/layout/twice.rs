//! The EFI system partition (ESP) mounted at a second place while Mondo ran.
//! docs/design/mondo-unpack.md, "The ESP twice".

use super::facts::parsed;
use super::gather::each_name;
use super::logfile::Log;
use super::mountlist::MountRow;
use super::refuse::files_at;
use super::{Facts, Found, Small, mountlist, tables};
use crate::entry::show;
use crate::media::Media;
use std::collections::{BTreeMap, BTreeSet};

/// Where a system has its ESP.
const PLACES: [&str; 3] = ["/boot/efi", "/efi", "/boot"];

/// A place where the ESP was mounted too, and that the backup has its files from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Second {
    /// `/efi`.
    pub(crate) at: String,
    /// Where fstab has it: `/boot/efi`.
    own: String,
    device: String,
}

/// A line of `mount`, or of `df`.
#[derive(Clone, Copy)]
struct Row<'a> {
    device: &'a str,
    at: &'a str,
    kind: &'a str,
}

/// What may be a second place.  MOUNTS are in the order in which they were made: of
/// two at one place the later one is what was seen.  LISTED are the rows of
/// `mountlist.txt`, which come from fstab: `load` mounts them.
///
/// True with those of which the file lists have to tell the rest: systemd was to
/// mount something there by itself, and by the time of the log it wasn't mounted, or
/// no longer.  It takes an ESP that nobody uses off again after two minutes.
fn places(mounts: &[Row<'_>], listed: &[MountRow]) -> Vec<(Second, bool)> {
    let last: BTreeMap<&str, &Row<'_>> = mounts.iter().map(|m| (m.at, m)).collect();
    let listed: BTreeMap<&str, &str> = listed
        .iter()
        .map(|r| (r.mount.as_str(), r.device.as_str()))
        .collect();
    let mut all = Vec::new();
    for own in PLACES {
        let Some(&device) = listed.get(own) else {
            continue;
        };
        let esp = |m: &Row<'_>| m.device == device && matches!(m.kind, "vfat" | "msdos");
        if !last.get(own).is_some_and(|m| esp(m)) {
            continue;
        }
        for (&at, m) in last.iter().filter(|(at, _)| !listed.contains_key(*at)) {
            let waits = m.kind == "autofs" && m.device == "systemd-1" && PLACES.contains(&at);
            if esp(m) || waits {
                let second = Second {
                    at: at.into(),
                    own: own.into(),
                    device: device.into(),
                };
                all.push((second, waits));
            }
        }
    }
    all
}

/// NAME from DIR on, where it is below that.  NAME has no slash at its start.
fn below<'a>(name: &'a [u8], dir: &str) -> Option<&'a [u8]> {
    let rest = name.strip_prefix(dir.trim_start_matches('/').as_bytes())?;
    rest.strip_prefix(b"/").filter(|r| !r.is_empty())
}

/// What NAMES have below AT, from there, but for OTHER and what is below that.
fn names_at<'a>(names: &[&'a [u8]], at: &str, other: &str) -> BTreeSet<&'a [u8]> {
    let aside = below(&other.as_bytes()[1..], at);
    let own = |n: &&[u8]| {
        aside.is_none_or(|a| {
            let rest = n.strip_prefix(a);
            rest.is_none_or(|r| !r.is_empty() && !r.starts_with(b"/"))
        })
    };
    let all = names.iter().filter_map(|n| below(n, at));
    all.filter(own).collect()
}

/// Whether the backup has files of S, by NAMES, which are all at its two places.
/// WAITS: see `places`.  systemd does it only where the directory is empty, so files
/// there are the partition's, and the same names say that it was the ESP.
fn has_files(names: &[&[u8]], s: &Second, waits: bool) -> bool {
    let there = names_at(names, &s.at, &s.own);
    !there.is_empty() && (!waits || there == names_at(names, &s.own, &s.at))
}

/// Of the backup on MEDIA, whose log is LOG.  Where a list can't be read nothing is
/// said here: that is on the report, or a refusal.
pub(crate) fn of_media(media: &Media, log: &Log) -> Vec<Second> {
    let Some(Small::Bytes(rows)) = media.record_files.get("tmp/mountlist.txt") else {
        return Vec::new();
    };
    let listed = mountlist::parse(rows).unwrap_or_default();
    let (mounts, df) = (
        parsed(&log.mounts, tables::mounts),
        parsed(&log.df, tables::df),
    );
    let all = places(&seen(&mounts, &df), &listed);
    if all.is_empty() {
        return Vec::new();
    }
    let mut names = Vec::new();
    let read = each_name(media, |n, _| {
        let one = |(s, _): &(Second, bool)| [&s.at, &s.own].iter().any(|d| below(n, d).is_some());
        if all.iter().any(one) {
            names.push(n.to_vec());
        }
        Ok(())
    });
    if read.is_err() {
        return Vec::new();
    }
    let names: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    let has = |(s, waits): &(Second, bool)| has_files(&names, s, *waits);
    all.into_iter().filter(has).map(|(s, _)| s).collect()
}

/// As `of_media`.  Of a place other than the usual ones FACTS has only how many files
/// are there.
pub(super) fn of_facts(facts: &Facts) -> Vec<Second> {
    let listed = facts.mountlist.here().map_or(&[][..], Vec::as_slice);
    let all = places(&seen(&facts.mounts, &facts.df), listed).into_iter();
    let names: Vec<&[u8]> = facts.names.kept.keys().map(String::as_bytes).collect();
    let has = |(s, waits): &(Second, bool)| {
        has_files(&names, s, *waits) || (!waits && files_at(facts, &s.at) > 0)
    };
    all.filter(has).map(|(s, _)| s).collect()
}

impl Second {
    /// What it is, what becomes of it, and what the user can do: of `Second::at`,
    /// which isn't named first.
    pub(crate) fn text(&self) -> String {
        let (at, own) = (show(self.at.as_bytes()), show(self.own.as_bytes()));
        format!(
            "a second copy of the files of the EFI system partition ({}).  While Mondo ran, \
             that partition was mounted at {own} and also here, so the backup has its files \
             twice.  Here they come back as ordinary files, which updates of the boot loader \
             don't change.  What to do: start the restored system and run `findmnt {at}`.  If \
             that shows nothing and {own} has the same files, delete the files in {at}, but keep \
             the directory.  If it shows something, change nothing there",
            show(self.device.as_bytes())
        )
    }
}

/// What was mounted, by MOUNTS, the log's list, or else by its DF.
fn seen<'a>(
    mounts: &'a Found<Vec<tables::Mounted>>,
    df: &'a Found<Vec<tables::DfRow>>,
) -> Vec<Row<'a>> {
    if let Some(all) = mounts.here() {
        let row = |m: &'a tables::Mounted| Row {
            device: &m.source,
            at: &m.target,
            kind: &m.fstype,
        };
        return all.iter().map(row).collect();
    }
    let row = |m: &'a tables::DfRow| Row {
        device: &m.device,
        at: &m.target,
        kind: &m.kind,
    };
    df.here().into_iter().flatten().map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::testing::{self, keep, made, mount, open, ubuefi};

    /// The rows of `rocky9`'s log, 2026-12-27.
    const AUTO: &str = "systemd-1 on /efi type autofs (rw,relatime,fd=54,pgrp=1,timeout=120)\n";
    const OWN: &str = "/dev/vda2 on /boot/efi type vfat (rw,relatime,fmask=0077)\n";
    const TWICE: &str = "/dev/vda2 on /efi type vfat (rw,relatime,fmask=0077)\n";
    const LISTED: &str = "/dev/rocky/lvroot / xfs lvm 2164ede9-3ad9-444e-b1c1-ea9312928237\n\
                          /dev/vda3 /boot xfs 1024000 bf561be7-f6f0-475f-9a36-6be64b1a82dd\n\
                          /dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";

    /// Second places by MOUNTS, a log's list, LISTED and NAMES.
    fn found(mounts: &str, listed: &str, names: &[&str]) -> Vec<String> {
        let mounts = Found::Here(tables::mounts(mounts.as_bytes()).unwrap());
        let listed = mountlist::parse(listed.as_bytes()).unwrap();
        let names: Vec<&[u8]> = names.iter().map(|n| n.as_bytes()).collect();
        let all = places(&seen(&mounts, &Found::Absent), &listed).into_iter();
        let all = all.filter(|(s, waits)| has_files(&names, s, *waits));
        all.map(|(s, _)| format!("{} {} {}", s.device, s.own, s.at))
            .collect()
    }

    const FILES: [&str; 6] = [
        "boot/efi",
        "boot/efi/EFI",
        "boot/efi/EFI/BOOT.EFI",
        "efi",
        "efi/EFI",
        "efi/EFI/BOOT.EFI",
    ];

    #[test]
    fn an_esp_at_two_places_is_found_and_the_one_of_fstab_is_its_own() {
        let one = ["/dev/vda2 /boot/efi /efi"];
        let none: [&str; 0] = [];
        let both = [AUTO, OWN, TWICE].concat();
        assert_eq!(found(&both, LISTED, &FILES), one);
        // By hand, and at any other place.
        assert_eq!(found(&[OWN, TWICE].concat(), LISTED, &FILES), one);
        let by_hand = TWICE.replace("/efi", "/srv/esp");
        let names = ["boot/efi/EFI", "srv/esp/EFI"];
        let got = found(&[OWN, &by_hand].concat(), LISTED, &names);
        assert_eq!(got, ["/dev/vda2 /boot/efi /srv/esp"]);
        // The other way round, as on EndeavourOS, if /boot/efi is there too.
        let other = LISTED.replace("/boot/efi", "/efi");
        assert_eq!(found(&both, &other, &FILES), ["/dev/vda2 /efi /boot/efi"]);

        // Mounted once.
        assert_eq!(found(OWN, LISTED, &FILES), none);
        // fstab has both places, so `load` mounts both.
        let two = format!("{LISTED}/dev/vda2 /efi vfat 102400 EC04-E03C\n");
        assert_eq!(found(&both, &two, &FILES), none);
        // Something else is there, or was mounted over it.
        for (from, to) in [("/dev/vda2", "/dev/vdb1"), ("vfat", "ext4")] {
            let another = [OWN, &TWICE.replace(from, to)].concat();
            assert_eq!(found(&another, LISTED, &FILES), none, "{to}");
            let over = [OWN, TWICE, &TWICE.replace(from, to)].concat();
            assert_eq!(found(&over, LISTED, &FILES), none, "{to}");
        }
        // No files from there: it was left out.
        assert_eq!(found(&both, LISTED, &FILES[..4]), none);
        // Not the ESP.
        let data = LISTED.replace("/boot/efi", "/srv/a");
        assert_eq!(
            found(&both.replace("/boot/efi", "/srv/a"), &data, &FILES),
            none
        );
    }

    /// systemd takes it off again after two minutes, so the log can be too late.
    #[test]
    fn an_automount_that_is_over_is_told_by_the_same_names() {
        let over = [AUTO, OWN].concat();
        assert_eq!(found(&over, LISTED, &FILES), ["/dev/vda2 /boot/efi /efi"]);
        let more = [&FILES[..], &["efi/own"]].concat();
        for names in [&FILES[..5], &FILES[..3], &more] {
            assert!(found(&over, LISTED, names).is_empty(), "{names:?}");
        }
        // Only systemd's own, and only where it does this.
        for (from, to) in [("systemd-1", "auto.misc"), ("/efi", "/srv/efi")] {
            let other = [&AUTO.replace(from, to), OWN].concat();
            assert!(found(&other, LISTED, &FILES).is_empty(), "{to}");
        }
        // The names of a place inside the other don't count for that.
        let boot = [&AUTO.replace("/efi", "/boot"), OWN].concat();
        let listed = "/dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";
        let own = ["boot", "boot/efi", "boot/efi/EFI"];
        assert!(found(&boot, listed, &own).is_empty());
        let both = [&own[..], &["boot/EFI"]].concat();
        assert_eq!(found(&boot, listed, &both), ["/dev/vda2 /boot/efi /boot"]);
        // One that only begins alike does.
        let more = [&both[..], &["boot/efi2"]].concat();
        assert!(found(&boot, listed, &more).is_empty());
    }

    #[test]
    fn without_the_list_of_mounts_df_tells_it() {
        let row = |at: &str| tables::DfRow {
            device: "/dev/vda2".into(),
            kind: "vfat".into(),
            target: at.into(),
            total: 9,
            used: 1,
            available: 8,
        };
        let df = Found::Here(vec![row("/boot/efi"), row("/efi")]);
        let listed = mountlist::parse(LISTED.as_bytes()).unwrap();
        assert_eq!(places(&seen(&Found::Absent, &df), &listed).len(), 1);
        assert!(places(&seen(&Found::Absent, &Found::Absent), &listed).is_empty());
    }

    fn note(v: &crate::json::Value, code: &str) -> Vec<String> {
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let of = all.filter(|n| n.get_str("code") == Some(code));
        of.map(|n| n.get_str("text").unwrap().to_owned()).collect()
    }

    /// The page says it once, in words of its own.
    #[test]
    fn the_page_has_a_note_of_it() {
        let mut f = ubuefi();
        assert!(note(&made(&f, &[]), "esp_twice").is_empty());
        let on_esp = ["EFI", "EFI/ubuntu", "EFI/ubuntu/shimx64.efi"];
        keep(&mut f, &on_esp.map(|n| format!("boot/efi/{n}")).join(" "));
        let copy = on_esp.map(|n| format!("efi/{n}")).join(" ");
        mount(&mut f, "systemd-1 /efi autofs rw,relatime");
        for (late, files) in [(true, false), (true, true), (false, true)] {
            if files {
                keep(&mut f, &copy);
            }
            if !late {
                mount(&mut f, "/dev/vda1 /efi vfat rw,relatime");
                testing::below(&mut f, "efi", 9);
            }
            let v = made(&f, &[]);
            let want = usize::from(files);
            assert_eq!(note(&v, "esp_twice").len(), want, "{late} {files}");
            assert!(note(&v, "mounted_twice").is_empty());
            assert!(!open(&v).contains(&"not_mounted"));
        }
        let text = &note(&made(&f, &[]), "esp_twice")[0];
        let start = "/efi: a second copy of the files of the EFI system partition (/dev/vda1).  \
                     While Mondo ran, that partition was mounted at /boot/efi and also here";
        assert!(text.starts_with(start), "{text}");
        // Another second place still has its own note.
        mount(&mut f, "/dev/vda2 /snap/x ext4 ro");
        testing::below(&mut f, "snap/x", 3);
        let v = made(&f, &[]);
        let other = &note(&v, "mounted_twice")[0];
        assert!(other.contains("/dev/vda2 at /snap/x.") && !other.contains("/efi"));
        assert_eq!(note(&v, "esp_twice").len(), 1);
    }
}
