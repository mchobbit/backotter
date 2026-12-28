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
    use crate::layout::testing::{self, bad, keep, line, made, mount, open, ubuefi};
    use crate::media::{Format, Medium, Place, SetFile};
    use crate::render::tests::no_media;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The rows of `rocky9`'s log, 2026-12-27.
    const AUTO: &str = "systemd-1 on /efi type autofs (rw,relatime,fd=54,pgrp=1,timeout=120)\n";
    const OWN: &str = "/dev/vda2 on /boot/efi type vfat (rw,relatime,fmask=0077)\n";
    const TWICE: &str = "/dev/vda2 on /efi type vfat (rw,relatime,fmask=0077)\n";
    const LISTED: &str = "/dev/rocky/lvroot / xfs lvm 2164ede9-3ad9-444e-b1c1-ea9312928237\n\
                          /dev/vda3 /boot xfs 1024000 bf561be7-f6f0-475f-9a36-6be64b1a82dd\n\
                          /dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";

    /// What the backup has at both places.
    const OWN_FILES: &str = "boot/efi boot/efi/EFI boot/efi/EFI/BOOT.EFI";
    const COPIES: &str = "efi efi/EFI efi/EFI/BOOT.EFI";

    /// What is found in the example: the device, its own place, the second one.
    const AT_EFI: &str = "/dev/vda2 /boot/efi /efi";

    fn shown(all: &[Second]) -> Vec<String> {
        let one = |s: &Second| format!("{} {} {}", s.device, s.own, s.at);
        all.iter().map(one).collect()
    }

    /// What may be a second place by MOUNTS, a log's list, and LISTED.
    fn maybe(mounts: &[&str], listed: &str) -> Vec<Second> {
        let mounts = Found::Here(tables::mounts(mounts.concat().as_bytes()).unwrap());
        let listed = mountlist::parse(listed.as_bytes()).unwrap();
        places(&seen(&mounts, &Found::Absent), &listed)
    }

    /// Those of `maybe` that are one by NAMES too, which have spaces between them.
    fn found(mounts: &[&str], listed: &str, names: &[&str]) -> Vec<String> {
        let names = names.iter().flat_map(|n| n.split_whitespace());
        let names: Vec<&[u8]> = names.map(str::as_bytes).collect();
        let mut all = maybe(mounts, listed);
        all.retain(|s| copied(&names, s));
        shown(&all)
    }

    fn second(at: &str, own: &str, device: &str) -> Second {
        Second {
            at: at.into(),
            own: own.into(),
            device: device.into(),
        }
    }

    fn df_row(at: &str, kind: &str) -> tables::DfRow {
        tables::DfRow {
            device: "/dev/vda2".into(),
            kind: kind.into(),
            target: at.into(),
            total: 9,
            used: 1,
            available: 8,
        }
    }

    #[test]
    fn an_esp_at_two_places_is_found_and_the_one_of_fstab_is_its_own() {
        // autorewritten
        let files = [OWN_FILES, COPIES];
        assert_eq!(found(&[AUTO, OWN, TWICE], LISTED, &files), [AT_EFI]);
        // By hand, and at any other place.
        assert_eq!(found(&[OWN, TWICE], LISTED, &files), [AT_EFI]);
        let by_hand = TWICE.replace("/efi", "/srv/esp");
        let got = found(&[OWN, &by_hand], LISTED, &["boot/efi/EFI srv/esp/EFI"]);
        assert_eq!(got, ["/dev/vda2 /boot/efi /srv/esp"]);
        // The other way round, as on EndeavourOS, if /boot/efi is there too.
        let other = LISTED.replace("/boot/efi", "/efi");
        let got = found(&[AUTO, OWN, TWICE], &other, &files);
        assert_eq!(got, ["/dev/vda2 /efi /boot/efi"]);
        // FAT has two names in `mount`.
        let [own, twice] = [OWN, TWICE].map(|m| m.replace("vfat", "msdos"));
        assert_eq!(found(&[&own, &twice], LISTED, &files), [AT_EFI]);
    }

    #[test]
    fn what_is_mounted_once_or_is_another_file_system_is_no_second_place() {
        // autorewritten
        let none = |mounts: &[&str], listed: &str| {
            let got = shown(&maybe(mounts, listed));
            assert!(got.is_empty(), "{mounts:?} {listed}: {got:?}");
        };
        none(&[OWN], LISTED);
        none(&[TWICE], LISTED);
        // fstab has both places, so `load` mounts both, whatever it has at the second.
        for row in ["/dev/vda2 /efi vfat", "/dev/vdb1 /efi ext4"] {
            none(&[OWN, TWICE], &format!("{LISTED}{row} 102400 EC04-E03C\n"));
        }
        // Something else is at one of the places, or was mounted over the ESP there.
        for (from, to) in [("/dev/vda2", "/dev/vdb1"), ("vfat", "ext4")] {
            let [own, twice] = [OWN, TWICE].map(|m| m.replace(from, to));
            none(&[OWN, &twice], LISTED);
            none(&[OWN, TWICE, &twice], LISTED);
            none(&[&own, TWICE], LISTED);
            none(&[OWN, TWICE, &own], LISTED);
        }
        // Not where a system has its ESP.
        let data = LISTED.replace("/boot/efi", "/srv/a");
        none(&[AUTO, &OWN.replace("/boot/efi", "/srv/a"), TWICE], &data);
        // Of two rows of `mountlist.txt` at one place the last one counts.
        let more = "/dev/vdb1 /boot/efi vfat 102400 EC04-E03D\n";
        none(&[OWN, TWICE], &[LISTED, more].concat());
        let got = maybe(&[OWN, TWICE], &[more, LISTED].concat());
        assert_eq!(shown(&got), [AT_EFI]);
    }

    /// By their own place, `/boot/efi` before `/efi` before `/boot`, then by the second.
    #[test]
    fn all_second_places_are_found_in_a_fixed_order() {
        // autorewritten
        let row = |device: &str, at: &str| format!("{device} on {at} type vfat (rw)\n");
        let listed =
            "/dev/c /boot vfat 9 A-A\n/dev/b /efi vfat 9 A-B\n/dev/a /boot/efi vfat 9 A-C\n";
        let mounts = [
            row("/dev/c", "/boot"),
            row("/dev/c", "/srv/c"),
            row("/dev/b", "/efi"),
            row("/dev/b", "/srv/b"),
            row("/dev/a", "/boot/efi"),
            row("/dev/a", "/srv/z"),
            row("/dev/a", "/srv/a"),
        ];
        let got = maybe(&mounts.each_ref().map(String::as_str), listed);
        let want = [
            "/dev/a /boot/efi /srv/a",
            "/dev/a /boot/efi /srv/z",
            "/dev/b /efi /srv/b",
            "/dev/c /boot /srv/c",
        ];
        assert_eq!(shown(&got), want);
        // An automount can be of either ESP, so the names have to tell.
        let auto = AUTO.replace("/efi", "/boot");
        let got = maybe(
            &[&auto, &mounts[2], &mounts[4]],
            &listed.replace("/boot ", "/x "),
        );
        assert_eq!(shown(&got), ["/dev/a /boot/efi /boot", "/dev/b /efi /boot"]);
    }

    /// The table of mounts alone doesn't say that.
    #[test]
    fn what_is_no_second_copy_of_the_whole_esp_is_not_called_one() {
        // autorewritten
        let none = |names: &[&str]| {
            let got = found(&[OWN, TWICE], LISTED, names);
            assert!(got.is_empty(), "{names:?}");
        };
        // One of the two was left out, as by `-E /boot/efi`.
        none(&[COPIES]);
        none(&[OWN_FILES]);
        none(&[OWN_FILES, "efi"]);
        // Nothing at either.
        none(&[]);
        none(&["boot/efi efi"]);
        // A file more, or one less.
        none(&[OWN_FILES, COPIES, "efi/own"]);
        none(&[OWN_FILES, COPIES, "boot/efi/own"]);
        none(&[OWN_FILES, "efi efi/EFI"]);

        // The ESP at /efi and its EFI/arch bound at /boot, as Arch's wiki has it.
        let bound = OWN.replace("/boot/efi", "/boot");
        let listed = LISTED
            .replace("/boot/efi", "/efi")
            .replace("/boot xfs", "/x xfs");
        let esp = "efi/EFI/arch/vmlinuz efi/EFI/BOOT/BOOTX64.EFI";
        let got = found(&[&bound, TWICE], &listed, &[esp, "boot/vmlinuz"]);
        assert!(got.is_empty());
        // The whole of it bound there is a second copy.
        let whole = "boot/EFI/arch/vmlinuz boot/EFI/BOOT/BOOTX64.EFI";
        let got = found(&[&bound, TWICE], &listed, &[esp, whole]);
        assert_eq!(got, ["/dev/vda2 /efi /boot"]);
    }

    #[test]
    fn names_are_compared_as_sets_of_bytes() {
        // autorewritten
        let s = second("/efi", "/boot/efi", "/dev/vda2");
        // In any order, and one that is in two file lists counts once.
        assert!(copied(
            &[b"efi/b", b"boot/efi/a", b"efi/a", b"boot/efi/b", b"efi/b"],
            &s
        ));
        assert!(copied(&[b"boot/efi/\xff", b"efi/\xff"], &s));
        assert!(!copied(&[b"boot/efi/\xff", b"efi/\xfe"], &s));
        // These aren't below /efi.
        assert!(copied(
            &[b"boot/efi/a", b"efi/a", b"efi/", b"efi2/b", b"srv/efi/c"],
            &s
        ));
    }

    /// The names of a place inside the other don't count for that, whichever is the copy.
    #[test]
    fn an_esp_inside_the_other_place_is_not_a_part_of_it() {
        // autorewritten
        let inside = "boot boot/efi boot/efi/EFI";
        for (at, own) in [("/boot", "/boot/efi"), ("/boot/efi", "/boot")] {
            let mounts = [at, own].map(|p| TWICE.replace("/efi", p));
            let listed = format!("/dev/vda2 {own} vfat 102400 EC04-E03C\n");
            let got = |more: &str| found(&[&mounts[0], &mounts[1]], &listed, &[inside, more]);
            assert!(got("").is_empty(), "{at}");
            assert_eq!(got("boot/EFI"), [format!("/dev/vda2 {own} {at}")]);
            // One that only begins alike does.
            assert!(got("boot/EFI boot/efi2").is_empty(), "{at}");
        }
    }

    /// systemd takes it off again after two minutes, so the log can be too late.
    #[test]
    fn an_automount_that_is_over_is_told_by_the_same_names() {
        // autorewritten
        assert_eq!(found(&[AUTO, OWN], LISTED, &[OWN_FILES, COPIES]), [AT_EFI]);
        for copies in ["", "efi efi/EFI", &format!("{COPIES} efi/own")] {
            let got = found(&[AUTO, OWN], LISTED, &[OWN_FILES, copies]);
            assert!(got.is_empty(), "{copies}");
        }
        // Only systemd's own, and only where it does this.
        for (from, to) in [
            ("systemd-1", "auto.misc"),
            ("autofs", "tmpfs"),
            ("/efi", "/srv/efi"),
        ] {
            assert!(
                maybe(&[&AUTO.replace(from, to), OWN], LISTED).is_empty(),
                "{to}"
            );
        }
        // It doesn't show that the ESP was at its own place.
        assert!(maybe(&[&AUTO.replace("/efi", "/boot/efi"), TWICE], LISTED).is_empty());
        // With the ESP's own place inside it.
        let boot = AUTO.replace("/efi", "/boot");
        let listed = "/dev/vda2 /boot/efi vfat 102400 EC04-E03C\n";
        let inside = "boot boot/efi boot/efi/EFI";
        assert!(found(&[&boot, OWN], listed, &[inside]).is_empty());
        let got = found(&[&boot, OWN], listed, &[inside, "boot/EFI"]);
        assert_eq!(got, ["/dev/vda2 /boot/efi /boot"]);
    }

    #[test]
    fn without_the_list_of_mounts_df_tells_it() {
        // autorewritten
        let listed = mountlist::parse(LISTED.as_bytes()).unwrap();
        let got = |mounts, df| shown(&places(&seen(&mounts, &df), &listed));
        let df = |kind| Found::Here(vec![df_row("/boot/efi", "vfat"), df_row("/efi", kind)]);
        assert_eq!(got(Found::Absent, df("vfat")), [AT_EFI]);
        assert_eq!(got(bad("cut off"), df("vfat")), [AT_EFI]);
        assert!(got(Found::Absent, df("ext4")).is_empty());
        // A list that is there is right, also if it is empty.
        assert!(got(Found::Here(Vec::new()), df("vfat")).is_empty());
        for none in [Found::Absent, bad("cut off")] {
            assert!(got(Found::Absent, none).is_empty());
        }
    }

    /// `of_media` of a backup with ROWS as its `mountlist.txt`, and sets with these file
    /// LISTS: `None` is one that is missing.
    fn on_media(rows: &str, log: &Log, lists: &[Option<&str>]) -> Vec<String> {
        // autorewritten
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("bko-mondo-twice-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut media = no_media();
        media.discs.push(Medium {
            number: 1,
            dir: dir.clone(),
        });
        let rows = Small::Bytes(rows.into());
        media.record_files.insert("tmp/mountlist.txt".into(), rows);
        for (number, list) in (0..).zip(lists) {
            let place = |rel: String| Place { medium: 0, rel };
            let filelist = list.map(|names| {
                let rel = format!("filelist.{number}");
                std::fs::write(dir.join(&rel), names).unwrap();
                place(rel)
            });
            media.sets.push(SetFile {
                number,
                format: Format::Afio,
                codec: None,
                place: place(format!("{number}.afio")),
                size: 0,
                filelist,
                xattrs: None,
                acls: None,
            });
        }
        let got = shown(&of_media(&media, log));
        std::fs::remove_dir_all(&dir).unwrap();
        got
    }

    #[test]
    fn all_file_lists_of_the_media_are_asked_or_nothing_is_said() {
        // autorewritten
        let log = |mounts: &str, df: &str| Log {
            mounts: Found::Here(mounts.into()),
            df: Found::Here(df.into()),
            ..Log::default()
        };
        let twice = log(&[OWN, TWICE].concat(), "");
        let own = Some("/\n/boot/efi\n/boot/efi/EFI\n/etc/fstab\n");
        let copy = Some("/efi\n/efi/EFI\n/home/efi/x\n");
        assert_eq!(on_media(LISTED, &twice, &[own, copy]), [AT_EFI]);
        assert!(on_media(LISTED, &twice, &[own]).is_empty());
        assert!(on_media(LISTED, &twice, &[own, copy, Some("/efi/own\n")]).is_empty());
        // Not even by the names that were read before the bad list.
        assert!(on_media(LISTED, &twice, &[own, copy, None]).is_empty());

        // Records that can't be read.
        let odd = format!("{LISTED}/dev/vda9\n");
        assert!(mountlist::parse(odd.as_bytes()).is_err());
        assert!(on_media(&odd, &twice, &[own, copy]).is_empty());
        assert!(on_media(LISTED, &Log::default(), &[own, copy]).is_empty());
        assert!(of_media(&no_media(), &twice).is_empty());
        // `df` in place of the list of mounts.
        let df = "Filesystem     Type 1K-blocks  Used Available Use% Mounted on\n\
                  /dev/vda2      vfat    102400 10240     92160  10% /boot/efi\n\
                  /dev/vda2      vfat    102400 10240     92160  10% /efi\n";
        let got = on_media(LISTED, &log("no such row\n", df), &[own, copy]);
        assert_eq!(got, [AT_EFI]);
    }

    #[test]
    fn the_facts_of_layout_tell_the_same() {
        // autorewritten
        let mut f = Facts {
            mountlist: Found::Here(mountlist::parse(LISTED.as_bytes()).unwrap()),
            df: Found::Here(vec![df_row("/boot/efi", "vfat"), df_row("/efi", "vfat")]),
            ..Facts::default()
        };
        assert!(of_facts(&f).is_empty());
        keep(&mut f, &[OWN_FILES, COPIES].join(" "));
        assert_eq!(shown(&of_facts(&f)), [AT_EFI]);
        f.mounts = Found::Here(tables::mounts(OWN.as_bytes()).unwrap());
        assert!(of_facts(&f).is_empty());
        f.mounts = Found::Here(tables::mounts([OWN, TWICE].concat().as_bytes()).unwrap());
        assert_eq!(shown(&of_facts(&f)), [AT_EFI]);
        for none in [Found::Absent, bad("damaged")] {
            f.mountlist = none;
            assert!(of_facts(&f).is_empty());
        }
    }

    #[test]
    fn the_text_says_what_it_is_and_what_to_do() {
        // autorewritten
        let want = "a second copy of the files of the EFI system partition (/dev/vda2).  While \
                    Mondo ran, that partition was mounted at /boot/efi and also here, so the \
                    backup has its files twice.  Here they come back as ordinary files, which \
                    updates of the boot loader don't change.  What to do: start the restored \
                    system and run `findmnt /efi`.  If that shows nothing and /boot/efi has the \
                    same files, delete the files in /efi, but keep the directory.  If it shows \
                    something, change nothing there";
        assert_eq!(second("/efi", "/boot/efi", "/dev/vda2").text(), want);
        // No name can forge a line, or hide.
        let odd = second("/a\n\u{200b}", "/b\u{1b}", "/dev/c\\\n").text();
        assert!(!odd.contains(['\n', '\u{1b}', '\u{200b}']), "{odd}");
        for shown in [
            "partition (/dev/c\\\\\\012).",
            "mounted at /b\\033 and",
            "`findmnt /a\\012\\342\\200\\213`.",
            "and /b\\033 has the same files",
            "the files in /a\\012\\342\\200\\213, but",
        ] {
            assert!(odd.contains(shown), "{shown}: {odd}");
        }
    }

    /// Who deletes everything below /boot deletes the ESP at /boot/efi.
    #[test]
    fn the_advice_keeps_an_esp_that_is_below_the_copy() {
        // autorewritten
        let text = |at: &str, own: &str| second(at, own, "/dev/vda2").text();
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

    /// The texts of the page's notes with CODE.
    fn notes(page: &crate::json::Value, code: &str) -> Vec<String> {
        let all = page.arr_at(&["mondo", "notes"]).iter();
        let of = all.filter(|n| n.get_str("code") == Some(code));
        of.map(|n| n.get_str("text").unwrap().to_owned()).collect()
    }

    /// The page says it once, in words of its own.
    #[test]
    fn the_page_has_a_note_of_it() {
        // autorewritten
        let mut f = ubuefi();
        assert!(notes(&made(&f, &[]), "esp_twice").is_empty());
        let check = |f: &Facts, want: usize| {
            let page = made(f, &[]);
            let twice = notes(&page, "esp_twice");
            assert_eq!(twice.len(), want, "{twice:?}");
            assert!(notes(&page, "mounted_twice").is_empty());
            assert!(!open(&page).contains(&"not_mounted"));
            twice
        };
        let on_esp = ["EFI", "EFI/ubuntu", "EFI/ubuntu/shimx64.efi"];
        keep(&mut f, &on_esp.map(|n| format!("boot/efi/{n}")).join(" "));
        // The log is too late: first without the files, then with them.
        mount(&mut f, "systemd-1 /efi autofs rw,relatime");
        check(&f, 0);
        keep(&mut f, &on_esp.map(|n| format!("efi/{n}")).join(" "));
        check(&f, 1);
        // The log has it.
        mount(&mut f, "/dev/vda1 /efi vfat rw,relatime");
        testing::below(&mut f, "efi", 9);
        let text = &check(&f, 1)[0];
        let start = "/efi: a second copy of the files of the EFI system partition (/dev/vda1).  \
                     While Mondo ran, that partition was mounted at /boot/efi and also here";
        assert!(text.starts_with(start), "{text}");
        // Another second place still has its own note.
        mount(&mut f, "/dev/vda2 /snap/x ext4 ro");
        testing::below(&mut f, "snap/x", 3);
        let page = made(&f, &[]);
        let other = &notes(&page, "mounted_twice")[0];
        assert!(other.contains("/dev/vda2 at /snap/x.") && !other.contains("/efi"));
        assert_eq!(notes(&page, "esp_twice").len(), 1);
    }

    /// A directory of the ESP, bound by fstab: `mount` has the ESP's device there.
    #[test]
    fn the_page_calls_a_bound_directory_of_the_esp_what_it_is() {
        // autorewritten
        // Of a place like /srv/k the facts have no names.
        for (at, names) in [("srv/k", ""), ("efi", "efi/ubuntu/shimx64.efi")] {
            let mut f = ubuefi();
            keep(
                &mut f,
                "boot/efi/EFI boot/efi/EFI/ubuntu boot/efi/EFI/ubuntu/shimx64.efi",
            );
            keep(&mut f, names);
            line(&mut f, &format!("/boot/efi/EFI /{at} none defaults,bind"));
            mount(&mut f, &format!("/dev/vda1 /{at} vfat rw,relatime"));
            testing::below(&mut f, at, 1);
            let page = made(&f, &[]);
            assert!(notes(&page, "esp_twice").is_empty(), "{at}");
            let other = notes(&page, "mounted_twice");
            assert!(other.len() == 1 && other[0].contains(at), "{other:?}");
        }
    }
}
