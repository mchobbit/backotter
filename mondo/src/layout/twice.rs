//! The EFI system partition (ESP) mounted at a second place while Mondo ran.
//! docs/design/mondo-unpack.md, "The ESP twice".

use super::facts::parsed;
use super::gather::each_name;
use super::logfile::Log;
use super::mountlist::MountRow;
use super::{Facts, Found, Small, mountlist, tables};
use crate::entry::show;
use crate::media::Media;
use std::collections::{BTreeMap, BTreeSet};

/// A place where the ESP was mounted too.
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
    /// The file system: `vfat`.
    kind: &'a str,
}

/// What was mounted, by the log's list MOUNTS, or by its DF if that list can't be had.
fn seen<'a>(
    mounts: &'a Found<Vec<tables::Mounted>>,
    df: &'a Found<Vec<tables::DfRow>>,
) -> Vec<Row<'a>> {
    // autorewritten
    let of_mount = |m: &'a tables::Mounted| Row {
        device: &m.source,
        at: &m.target,
        kind: &m.fstype,
    };
    let of_df = |d: &'a tables::DfRow| Row {
        device: &d.device,
        at: &d.target,
        kind: &d.kind,
    };
    match (mounts, df) {
        (Found::Here(mounts), _) => mounts.iter().map(of_mount).collect(),
        (_, Found::Here(df)) => df.iter().map(of_df).collect(),
        _ => Vec::new(),
    }
}

/// Where a system has its ESP.
const PLACES: [&str; 3] = ["/boot/efi", "/efi", "/boot"];

/// What may be a second place, by MOUNTS, in the order in which they were made, and
/// LISTED, the rows of `mountlist.txt`.  Those come from fstab and `load` mounts them,
/// so none of them is a second place.
///
/// The file lists have to tell the rest, `copied`.  A directory of the ESP that is
/// bound somewhere has the same line in `mount` as the whole ESP.  And where only
/// systemd's automount is left, the ESP can have been there before the log: it takes
/// one that nobody uses off again after two minutes.
fn places(mounts: &[Row<'_>], listed: &[MountRow]) -> Vec<Second> {
    // autorewritten
    // Of two at one place the later one stays in the map, and it is what was seen.
    let mounted: BTreeMap<&str, &Row<'_>> = mounts.iter().map(|m| (m.at, m)).collect();
    let listed: BTreeMap<&str, &str> = listed
        .iter()
        .map(|r| (r.mount.as_str(), r.device.as_str()))
        .collect();
    let is_automount =
        |m: &Row<'_>| m.kind == "autofs" && m.device == "systemd-1" && PLACES.contains(&m.at);

    let mut seconds = Vec::new();
    for own in PLACES {
        let Some(&device) = listed.get(own) else {
            continue;
        };
        let is_esp = |m: &Row<'_>| m.device == device && matches!(m.kind, "vfat" | "msdos");
        if !mounted.get(own).is_some_and(|m| is_esp(m)) {
            continue;
        }
        for m in mounted.values() {
            if !listed.contains_key(m.at) && (is_esp(m) || is_automount(m)) {
                seconds.push(Second {
                    at: m.at.into(),
                    own: own.into(),
                    device: device.into(),
                });
            }
        }
    }
    seconds
}

/// What follows DIR and a slash in NAME, if NAME is below DIR.  NAME has no slash at its
/// start.
fn below<'a>(name: &'a [u8], dir: &str) -> Option<&'a [u8]> {
    let rest = name.strip_prefix(dir.trim_start_matches('/').as_bytes())?;
    rest.strip_prefix(b"/").filter(|r| !r.is_empty())
}

/// The part after AT of those NAMES that are below it.  Where OTHER is below AT, as
/// `/boot/efi` is below `/boot`, OTHER and all that is in it are left out.
fn names_at<'a>(names: &[&'a [u8]], at: &str, other: &str) -> BTreeSet<&'a [u8]> {
    let other = below(&other.as_bytes()[1..], at);
    let in_other = |name: &[u8]| {
        let rest = other.and_then(|o| name.strip_prefix(o));
        rest.is_some_and(|r| r.is_empty() || r.starts_with(b"/"))
    };
    let all = names.iter().filter_map(|n| below(n, at));
    all.filter(|n| !in_other(n)).collect()
}

/// Whether the backup has the ESP's files at both places of S, by NAMES, which are all
/// that it has there.  They must be the same names: else it was only a directory of the
/// ESP, or the ESP's own place was left out, and this is no second copy.
fn copied(names: &[&[u8]], s: &Second) -> bool {
    let copy = names_at(names, &s.at, &s.own);
    !copy.is_empty() && copy == names_at(names, &s.own, &s.at)
}

/// Of the backup on MEDIA, whose log is LOG.  Where a list can't be read nothing is
/// said here: that is on the report, or a refusal.
pub(crate) fn of_media(media: &Media, log: &Log) -> Vec<Second> {
    // autorewritten
    let Some(Small::Bytes(rows)) = media.record_files.get("tmp/mountlist.txt") else {
        return Vec::new();
    };
    let listed = mountlist::parse(rows).unwrap_or_default();
    let mounts = parsed(&log.mounts, tables::mounts);
    let df = parsed(&log.df, tables::df);
    let mut seconds = places(&seen(&mounts, &df), &listed);
    // Most backups have none, and the file lists can have millions of names.
    if seconds.is_empty() {
        return seconds;
    }

    // Only the names that `copied` looks at, for the same reason.
    let mut names = Vec::new();
    let read = each_name(media, |name, _| {
        let is_below = |dir: &str| below(name, dir).is_some();
        if seconds.iter().any(|s| is_below(&s.at) || is_below(&s.own)) {
            names.push(name.to_vec());
        }
        Ok(())
    });
    if read.is_err() {
        return Vec::new();
    }
    let names: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    seconds.retain(|s| copied(&names, s));
    seconds
}

/// As `of_media`, but only of places at or below `/boot` and `/efi`: of others FACTS
/// has no names, and `refs` has its note `mounted_twice`.
pub(super) fn of_facts(facts: &Facts) -> Vec<Second> {
    let listed = facts.mountlist.here().map_or(&[][..], Vec::as_slice);
    let mut seconds = places(&seen(&facts.mounts, &facts.df), listed);
    let names: Vec<&[u8]> = facts.names.kept.keys().map(String::as_bytes).collect();
    seconds.retain(|s| copied(&names, s));
    seconds
}

impl Second {
    /// What it is, what becomes of it, and what the user can do.  This is about
    /// `Second::at`, which the caller has to name before it.
    pub(crate) fn text(&self) -> String {
        // autorewritten
        let [at, own, device] =
            [&self.at, &self.own, &self.device].map(|name| show(name.as_bytes()));
        let own_is_below = below(&self.own.as_bytes()[1..], &self.at).is_some();
        // `findmnt /boot` shows nothing of an ESP at /boot/efi, so who deletes all of
        // /boot after it deletes the ESP.
        let delete = if own_is_below {
            format!(
                "delete from {at} only what {own} has too.  Keep {at} itself and everything in \
                 {own}: that is the partition itself"
            )
        } else {
            format!("delete the files in {at}, but keep the directory")
        };
        format!(
            "a second copy of the files of the EFI system partition ({device}).  While Mondo \
             ran, that partition was mounted at {own} and also here, so the backup has its files \
             twice.  Here they come back as ordinary files, which updates of the boot loader \
             don't change.  What to do: start the restored system and run `findmnt {at}`.  If \
             that shows nothing and {own} has the same files, {delete}.  If it shows something, \
             change nothing there"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::testing::{self, keep, line, made, mount, open, ubuefi};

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
        let all = all.filter(|s| copied(&names, s));
        all.map(|s| format!("{} {} {}", s.device, s.own, s.at))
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

    /// The table of mounts alone doesn't say that.
    #[test]
    fn what_is_no_second_copy_of_the_whole_esp_is_not_called_one() {
        let both = [OWN, TWICE].concat();
        // `-E /boot/efi`: the only copy.
        assert!(found(&both, LISTED, &FILES[3..]).is_empty());
        // A file more, or one less.
        assert!(found(&both, LISTED, &[&FILES[..], &["efi/own"]].concat()).is_empty());
        assert!(found(&both, LISTED, &FILES[..5]).is_empty());
        // The ESP at /efi and its EFI/arch bound at /boot, as Arch's wiki has it.
        let bound = both.replace("/boot/efi", "/boot");
        let listed = LISTED
            .replace("/boot/efi", "/efi")
            .replace("/boot xfs", "/x xfs");
        let mut names = vec![
            "efi/EFI/arch/vmlinuz",
            "efi/EFI/BOOT/BOOTX64.EFI",
            "boot/vmlinuz",
        ];
        assert!(found(&bound, &listed, &names).is_empty());
        // The whole of it bound there is a second copy.
        names.pop();
        names.extend(["boot/EFI/arch/vmlinuz", "boot/EFI/BOOT/BOOTX64.EFI"]);
        assert_eq!(found(&bound, &listed, &names), ["/dev/vda2 /efi /boot"]);
    }

    /// Who deletes everything below /boot deletes the ESP at /boot/efi.
    #[test]
    fn the_advice_keeps_an_esp_that_is_below_the_copy() {
        let text = |at: &str, own: &str| {
            let device = "/dev/vda2".into();
            let (at, own) = (at.into(), own.into());
            Second { at, own, device }.text()
        };
        let one = text("/boot", "/boot/efi");
        let end = "run `findmnt /boot`.  If that shows nothing and /boot/efi has the same files, \
                   delete from /boot only what /boot/efi has too.  Keep /boot itself and \
                   everything in /boot/efi: that is the partition itself.  If it shows something, \
                   change nothing there";
        assert!(one.ends_with(end), "{one}");
        for (at, own) in [
            ("/efi", "/boot/efi"),
            ("/boot/efi", "/boot"),
            ("/boot", "/efi"),
        ] {
            let want = format!("same files, delete the files in {at}, but keep the directory.  If");
            assert!(text(at, own).contains(&want), "{at} {own}");
        }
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

    /// A directory of the ESP, bound by fstab: `mount` has the ESP's device there.
    #[test]
    fn the_page_calls_a_bound_directory_of_the_esp_what_it_is() {
        for (at, bound) in [("srv/k", "shimx64.efi"), ("efi", "ubuntu/shimx64.efi")] {
            let mut f = ubuefi();
            let on_esp = "boot/efi/EFI boot/efi/EFI/ubuntu boot/efi/EFI/ubuntu/shimx64.efi";
            keep(&mut f, on_esp);
            line(&mut f, &format!("/boot/efi/EFI /{at} none defaults,bind"));
            mount(&mut f, &format!("/dev/vda1 /{at} vfat rw,relatime"));
            testing::below(&mut f, at, 1);
            if at == "efi" {
                keep(&mut f, &format!("{at}/{bound}"));
            }
            let v = made(&f, &[]);
            assert!(note(&v, "esp_twice").is_empty(), "{at}");
            let other = note(&v, "mounted_twice");
            assert!(other.len() == 1 && other[0].contains(at), "{other:?}");
        }
    }
}
