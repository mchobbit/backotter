//! A filesystem that was hidden where the boot stage reads and writes (/boot,
//! an ESP, /usr), and mounted at a second place too (load/elsewhere.rs): the
//! restore mounts fstab's at both, with its own files, and leaves out what was
//! seen in its place, with a WARNING of the disk that this was on.

use super::net::{dump_with, globs, last_notes, machine, subvol_line};
use super::*;

/// How notes name the filesystems of `machine`.
const FIRST: &str = "the ext4 \"first\" on sdk1";
const BY_NEW: &str = "/dev/sdl1 (ext4 \"new\")";
/// What the backup has at such a place: files that were seen there, or only the
/// directory.
const SEEN: &str = "what was seen there";
const DIR: &str = "the directory of the filesystem below";

/// load's notes of those that it mounts where they were hidden all the same.
fn kept_notes(b: &Built) -> Vec<String> {
    let mut n = b.notes.clone();
    n.retain(|n| n.contains(" mounted there for the restore all the same, "));
    n
}

/// Its note of WHAT, which fstab has at AT, with BY mounted over OVER; BACK: where
/// its own files come back; SEEN: what the backup has at AT.
fn kept_at(what: &str, at: &str, by: &str, over: &str, back: &str, seen: &str) -> String {
    format!(
        "fstab's {at} ({what}) was hidden when the source was dumped, with {by} mounted over {over}: it is mounted there for the restore all the same, as the boot stage needs it, and {back}; what the backup has under {at} is {seen}, and is left out of the restore"
    )
}

/// The WARNING of a filesystem (SHOWN, its disk; WHAT) that hid OVER at AT, and
/// that the backup was read from nowhere else.
fn left_out_at(shown: &str, what: &str, over: &str, at: &str) -> String {
    format!(
        "{shown}: WARNING: {what} is made anew, EMPTY, and whatever the target holds there is erased: it was mounted over {over} at {at} when the dump was made, so the backup has its files under {at}, but the restore leaves those out; to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or restore them onto it by hand afterwards"
    )
}

/// The plan of the dump V that restores from a repository.
fn plan(v: &Value) -> Built {
    let b = planned_with(v, &["--repo", "/r"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

/// The mounts of plan B but the root's, sorted: the place, and what is there.
fn mounts_of(b: &Built) -> Vec<String> {
    let all = places(b);
    let of = |p: &String| p.split_once(' ').map(|(dev, at)| format!("{at} {dev}"));
    let mut all: Vec<String> = all[1..].iter().filter_map(of).collect();
    all.sort();
    all
}

/// What the notes say beside those of filesystems that were mounted nowhere.
fn warnings_of(b: &Built) -> Vec<String> {
    let mut n = b.notes.clone();
    n.retain(|n| n.contains("WARNING: ") && !n.contains(": it was mounted nowhere when "));
    n
}

/// /var and /usr/local are fstab's as /srv is: the disk that was hidden there is
/// mounted only where it was read, and the one over it gets its own files back.
/// So it is with two that were mounted by hand at /boot, /efi or below: neither
/// is an ESP.
#[test]
fn what_the_boot_stage_doesnt_need_is_any_other_place() {
    let t = machine();
    for (at, is_fstabs) in [
        ("/var", true),
        ("/var/lib", true),
        ("/usr/local", true),
        ("/usr/local/x", true),
        ("/boot/x", false),
        ("/boot", false),
        ("/efi", false),
    ] {
        let line = if is_fstabs {
            fstab_line(0x66, at)
        } else {
            String::new()
        };
        let v = dump_with(
            &t,
            &(
                line,
                &[('k', "/", at), ('l', "/", at), ('k', "/", "/mnt/x")],
            ),
        );
        let b = plan(&v);
        let mut shown = [format!("{at} sds1"), "/mnt/x sdr1".into()];
        shown.sort();
        assert_eq!(mounts_of(&b), shown);
        assert!(globs(&b).is_empty(), "{:?}", globs(&b));
        assert!(
            warnings_of(&b).is_empty() && kept_notes(&b).is_empty(),
            "{:?}",
            b.notes
        );
        let by = format!("{BY_NEW} mounted over it");
        let says = back_at("/mnt/x", FIRST, at, &by, "goes back onto sdl1");
        assert_eq!(moved_notes(&b), if is_fstabs { vec![says] } else { vec![] });
        for old in [claimed(&v), unrecorded(&v)] {
            assert!(same_plan(&b, &plan(&old)), "{at}");
        }
    }
}

/// fstab's disk is mounted at its place and where it was read, so that its files
/// are at both.  What was seen at the first is left out: another's files, a
/// share's, or the directory below a memory filesystem.  The disk that they are
/// from comes back without them, and a WARNING says that, unless it was read at
/// a second place too.
#[test]
fn what_the_boot_stage_needs_has_its_own_files_there() {
    let t = machine();
    let emptied = |at: &str| left_out_at("sdl1", "its ext4 \"new\"", FIRST, at);
    let below = "sdl1: WARNING: its ext4 \"new\" is made anew, but what the backup has of it under /boot/x (if anything) is left out of the restore; to have that on it again, restore it there by hand afterwards";
    let sub = "/dev/sda1 (ext4, only its directory /sub)";
    // fstab's place; what was mounted over it, and where; what else the restore
    // mounts; the name of what hid it; what was seen; the WARNINGs.
    for (at, over, more, by, seen, says) in [
        (
            "/boot",
            ('l', "/", "/boot"),
            "",
            BY_NEW,
            SEEN,
            vec![emptied("/boot")],
        ),
        (
            "/boot/x",
            ('l', "/", "/boot/x"),
            "",
            BY_NEW,
            SEEN,
            vec![emptied("/boot/x")],
        ),
        (
            "/usr",
            ('l', "/", "/usr"),
            "",
            BY_NEW,
            SEEN,
            vec![emptied("/usr")],
        ),
        (
            "/etc",
            ('l', "/", "/etc"),
            "",
            BY_NEW,
            SEEN,
            vec![emptied("/etc")],
        ),
        (
            "/nix/store",
            ('l', "/", "/nix/store"),
            "",
            BY_NEW,
            SEEN,
            vec![emptied("/nix/store")],
        ),
        (
            "/boot/x",
            ('l', "/", "/boot"),
            "/boot sds1",
            BY_NEW,
            SEEN,
            vec![below.into()],
        ),
        ("/boot/x", ('t', "/", "/boot/x"), "", "a tmpfs", DIR, vec![]),
        (
            "/boot/x",
            ('n', "/", "/boot/x"),
            "",
            "nas:/export/srv (nfs4)",
            SEEN,
            vec![],
        ),
        ("/boot/x", ('r', "/sub", "/boot/x"), "", sub, DIR, vec![]),
        (
            "/boot",
            ('l', "/", "/boot"),
            "/mnt/y sds1",
            BY_NEW,
            SEEN,
            vec![],
        ),
    ] {
        let k = [('k', "/", at), over, ('k', "/", "/mnt/x")];
        let both = [k[0], k[1], k[2], ('l', "/", "/mnt/y")];
        let is_both = more == "/mnt/y sds1";
        let v = dump_with(
            &t,
            &(fstab_line(0x66, at), if is_both { &both } else { &k }),
        );
        let b = plan(&v);
        let mut shown = vec![format!("{at} sdr1"), "/mnt/x sdr1".into()];
        shown.extend((!more.is_empty()).then(|| more.to_string()));
        shown.sort();
        assert_eq!(mounts_of(&b), shown, "{over:?}");
        assert_eq!(
            globs(&b),
            [format!("!{at}/**"), format!("!{at}")],
            "{over:?}"
        );
        let over_it = if over.2 == at { "it" } else { over.2 };
        let back = "at /mnt/x, where the backup has its files";
        let kept = kept_at(FIRST, at, by, over_it, back, seen);
        assert_eq!(kept_notes(&b), [kept], "{over:?}");
        // (And not that it has no line in fstab.)
        let again = "the ext4 on sdk1 was mounted at /mnt/x when backed up, though";
        assert!(
            !b.notes.iter().any(|n| n.starts_with(again)),
            "{:?}",
            b.notes
        );
        assert_eq!(warnings_of(&b), says, "{over:?}");
        assert!(moved_notes(&b).is_empty(), "{:?}", b.notes);
        let is_gone = says.iter().any(|n| n.contains(", EMPTY, "));
        assert_eq!(
            displaced(&v, &b),
            if is_gone { vec!["sdl1"] } else { vec![] }
        );
        // An older dump shows no memory filesystem, nor one below a directory.
        assert!(same_plan(&b, &plan(&claimed(&v))), "{over:?}");
        if over.0 != 't' && over.2 == at {
            assert!(same_plan(&b, &plan(&unrecorded(&v))), "{over:?}");
        }
    }
}

/// What was mounted below such a place goes back onto that, where the restore
/// mounts it again, but for what of it another glob leaves out.  Where it
/// doesn't, its files are left out with what else was seen there.
#[test]
fn what_was_mounted_below_such_a_place_is_let_through() {
    let t = machine();
    reformat_tools(&t);
    let line = |at: &str| fstab_line(0x66, at);
    let hid = [
        ('k', "/", "/boot"),
        ('l', "/", "/boot"),
        ('k', "/", "/mnt/x"),
    ];
    let empty = |what: &str, at: &str, dir: &str, goes: &str| {
        format!(
            "{what}, mounted at {at} when backed up, is made again empty: only its directory {dir} was mounted there (a bind mount, its filesystem not mounted whole), and load mounts whole filesystems; what the backup has under {at} {goes}"
        )
    };
    let out = ["!/boot/**", "!/boot"];
    let through = ["**", "!/boot/**", "!/boot", "/boot/x/**", "/boot/x"];
    for (more, shown, says, all) in [
        (
            vec![('m', "/", "/boot/x")],
            vec!["/boot/x sdt1"],
            None,
            through.to_vec(),
        ),
        (
            vec![('m', "/sub", "/boot/x")],
            vec![],
            Some(empty(
                "the ext4 on sdm1",
                "/boot/x",
                "/sub",
                "is left out of the restore",
            )),
            out.to_vec(),
        ),
        (
            vec![('m', "/", "/boot/x"), ('b', "/@h/in", "/boot/x/y")],
            vec!["/boot/x sdt1"],
            Some(empty(
                "the btrfs on sdn1",
                "/boot/x/y",
                "/@h/in",
                "goes into the filesystem below it",
            )),
            through.to_vec(),
        ),
        // (The restore has @a at /srv, not a second time in the whole.)
        (
            vec![('b', "/@a", "/srv"), ('b', "/", "/boot/x")],
            vec!["/boot/x sdu1", "/srv sdu1"],
            None,
            [
                &["**", "!/boot/x/@a/**"],
                &through[1..],
                &["!/boot/x/@a/**"],
            ]
            .concat(),
        ),
    ] {
        let mounts = [hid.to_vec(), more].concat();
        let srv = shown
            .contains(&"/srv sdu1")
            .then(|| subvol_line("/@a", "/srv"));
        let fstab = line("/boot") + &srv.unwrap_or_default();
        let b = plan(&dump_with(&t, &(fstab, &mounts)));
        let mut want = [vec!["/boot sdr1", "/mnt/x sdr1"], shown].concat();
        want.sort_unstable();
        assert_eq!(mounts_of(&b), want, "{mounts:?}");
        assert_eq!(globs(&b), all, "{mounts:?}");
        let is_empty = |n: &&String| n.contains(" is made again empty: ");
        assert_eq!(b.notes.iter().find(is_empty), says.as_ref(), "{mounts:?}");
        assert!(last_notes(&b).is_empty(), "{:?}", b.notes);
        let why = b.stage(Stage::Restore).iter().filter_map(|c| c.why.clone());
        let why: Vec<String> = why
            .filter(|w| w.contains("where another mount hid"))
            .collect();
        let but = "but not what is mounted below that again";
        assert_eq!(why.len(), 1, "{mounts:?}");
        assert_eq!(why[0].contains(but), all.len() > out.len(), "{why:?}");
    }
    // In a restore by hand.
    let mounts = [&hid[..], &[('m', "/", "/boot/x")]].concat();
    let b = planned(&dump_with(&t, &(line("/boot"), &mounts)));
    let why = b.stage(Stage::Restore).iter().filter_map(|c| c.why.clone());
    let why: Vec<String> = why.filter(|w| w.contains("/boot")).collect();
    let by_hand = [
        "leave out /boot/** too (a filesystem was hidden there, whose files are restored at another place: the plan's notes say which)",
        "but restore /boot/x/** (what was mounted there goes back onto that)",
    ];
    assert_eq!(why, by_hand);
    // One that --reformat makes another type isn't mounted there again.
    let mounts = [mounts, vec![('m', "/", "/srv")]].concat();
    let fstab = line("/boot") + &fstab_line(0x55, "/srv");
    let v = reformatted(dump_with(&t, &(fstab, &mounts)), "/srv", "xfs");
    let b = plan(&v);
    assert_eq!(mounts_of(&b), ["/boot sdr1", "/mnt/x sdr1", "/srv sdt1"]);
    assert_eq!(globs(&b), out);
    let says = "so it isn't mounted for the restore: its files are left out of the restore, and the restored system's own mount of it (a .mount unit, say) needs changing for xfs";
    assert!(b.notes.iter().any(|n| n.ends_with(says)), "{:#?}", b.notes);
}

/// One that fstab has below such a place, but that wasn't mounted there when backed
/// up, is mounted there too.  What the backup has in that directory is left out
/// with the rest, unless it is of another that was mounted there.
#[test]
fn one_that_fstab_has_below_such_a_place_is_mounted_there_too() {
    let t = machine();
    let fstab = fstab_line(0x66, "/boot") + &fstab_line(0x55, "/boot/x");
    let mounts = [
        ('k', "/", "/boot"),
        ('l', "/", "/boot"),
        ('k', "/", "/mnt/x"),
        ('m', "/", "/mnt/y"),
        ('n', "/", "/boot/x"),
    ];
    let out = "is left out, so that it doesn't stand for the filesystem's root";
    let share = format!(
        "(nas:/export/srv (nfs4) was mounted there) {out}, but files in it, if the backup has any, go onto the ext4 on sdm1"
    );
    let all = [
        "**",
        "!/boot/x",
        "!/boot/**",
        "!/boot",
        "/boot/x/**",
        "/boot/x",
        "!/boot/x",
    ];
    for (n, itself, left) in [
        (
            4,
            format!("(the directory of the filesystem below) {out}"),
            &all[1..4],
        ),
        (5, share, &all),
    ] {
        let b = plan(&dump_with(&t, &(fstab.clone(), &mounts[..n])));
        let shown = ["/boot sdr1", "/boot/x sdt1", "/mnt/x sdr1", "/mnt/y sdt1"];
        assert_eq!(mounts_of(&b), shown);
        assert_eq!(globs(&b), left);
        let itself = format!("; the backup's /boot/x itself {itself}");
        let is_said = b.notes.iter().any(|n| n.ends_with(&itself));
        assert!(is_said, "{:#?}", b.notes);
    }
}

/// The system's ESP is mounted where fstab has it, and at one of the usual places
/// without a line too, with its own files.  Anywhere else it is a disk like any
/// other.
#[test]
fn a_hidden_esp_is_mounted_there_with_its_own_files() {
    let t = two_disks();
    let mut esp = mbr_disk(&fat::sample::fat32(131_072, 7, "OTHER"));
    esp[446 + 4] = 0xef;
    data_disk(&t, "sdm", (8, 192), &esp);
    let what = "the vfat \"OTHER\" on sdm1";
    let line = |at: &str| format!("/dev/sdm1 {at} vfat umask=0077 0 1\n");
    let by_hand = |n: &str, at: &str| {
        n.replace(
            &format!("fstab's {at} ({what}) was hidden when the source was dumped"),
            &format!("{what} was mounted at {at} too when backed up, but hidden there"),
        )
    };
    let new = "8:177 / AT rw - ext4 /dev/sdl1 rw";
    for (at, fstab, over, stays) in [
        ("/boot/efi", line("/boot/efi"), new, true),
        ("/esp", line("/esp"), new, true),
        ("/efi", String::new(), new, true),
        ("/efi", String::new(), "0:55 / AT rw - tmpfs tmpfs rw", true),
        ("/esp", String::new(), new, false),
    ] {
        let over = over.replace("AT", at);
        let mounts = format!(
            "23 22 8:193 / {at} rw - vfat /dev/sdm1 rw\n24 23 {over}\n25 22 8:193 / /mnt/esp rw - vfat /dev/sdm1 rw\n"
        );
        let v = hidden_dump(&t, &fstab, &mounts, &[]);
        let b = plan(&v);
        if !stays {
            assert_eq!(mounts_of(&b), [&format!("{at} sds1"), "/mnt/esp sdt1"]);
            assert!(
                globs(&b).is_empty() && warnings_of(&b).is_empty(),
                "{:?}",
                b.notes
            );
            continue;
        }
        assert_eq!(mounts_of(&b), [&format!("{at} sdt1"), "/mnt/esp sdt1"]);
        assert_eq!(globs(&b), [format!("!{at}/**"), format!("!{at}")]);
        let (by, seen, says) = if over.contains("tmpfs") {
            ("a tmpfs", DIR, vec![])
        } else {
            let says = left_out_at("sdl1", "its ext4 \"new\"", what, at);
            (BY_NEW, SEEN, vec![says])
        };
        let back = "at /mnt/esp, where the backup has its files";
        let kept = kept_at(what, at, by, "it", back, seen);
        let kept = if fstab.is_empty() {
            by_hand(&kept, at)
        } else {
            kept
        };
        assert_eq!(kept_notes(&b), std::slice::from_ref(&kept));
        assert_eq!(warnings_of(&b), says, "{mounts}");
        // An older dump has only the size of a memory filesystem.
        if !over.contains("tmpfs") {
            continue;
        }
        let mut v = unrecorded(&claimed(&v));
        if let Some(Value::Arr(all)) = v.at_mut(&["storage", "mounts"]) {
            for (e, size) in all.iter_mut().skip(1).zip([1024_u64 << 20, 60 << 20]) {
                e.put("size_bytes", size);
                e.put("used_bytes", 0_u64);
            }
        }
        let old = plan(&v);
        assert!(same_plan(&b, &old), "{:?}", mounts_of(&old));
        let kept = kept.replace(", with a tmpfs mounted over it", AS_SHOWN);
        let kept = kept.replace(DIR, SEEN);
        assert_eq!(kept_notes(&old), [kept]);
        assert!(warnings_of(&old).is_empty(), "{:?}", old.notes);
    }
}

/// So it is with a subvolume of a btrfs, whatever hid it, also where the backup
/// has its files through another mount of the btrfs only: they come back there.
#[test]
fn a_hidden_subvolume_for_the_boot_has_its_own_files() {
    let t = machine();
    let a = "subvolume @a of the btrfs \"old\" on sdn1";
    let fstab = subvol_line("/@a", "/boot");
    let hid = |over: (char, &'static str), read: &'static str| {
        [
            ('b', "/@a", "/boot"),
            (over.0, over.1, "/boot"),
            ('b', read, "/mnt/x"),
        ]
    };
    let at_x = "at /mnt/x, where the backup has its files";
    let through = "its files come back at /mnt/x/@a, where the backup has them";
    let by_b = "/dev/sdn1 (btrfs \"old\", subvolume @b)";
    let new = left_out_at("sdl1", "its ext4 \"new\"", a, "/boot");
    let top_out = left_out_at("sdn1", "its btrfs \"old\"", a, "/boot")
        .replace("anew, EMPTY,", "anew with only part of the files it had,");
    let b_out = left_out_at("sdn1", "subvolume @b of its btrfs \"old\"", a, "/boot");
    for (mounts, by, back, says) in [
        (hid(('l', "/"), "/@a"), BY_NEW, at_x, vec![new.clone()]),
        (hid(('b', "/@b"), "/@a"), by_b, at_x, vec![b_out]),
        (hid(('l', "/"), "/"), BY_NEW, through, vec![new]),
        (
            hid(('b', "/"), "/@a"),
            "/dev/sdn1 (btrfs \"old\")",
            at_x,
            vec![top_out],
        ),
        // (@b's files are at /mnt/x/@b too.)
        (hid(('b', "/@b"), "/"), by_b, through, vec![]),
    ] {
        let v = dump_with(&t, &(fstab.clone(), &mounts));
        let b = plan(&v);
        assert_eq!(mounts_of(&b), ["/boot sdu1", "/mnt/x sdu1"], "{mounts:?}");
        assert_eq!(globs(&b), ["!/boot/**", "!/boot"], "{mounts:?}");
        let kept = kept_at(a, "/boot", by, "it", back, SEEN);
        assert_eq!(kept_notes(&b), [kept], "{mounts:?}");
        assert_eq!(warnings_of(&b), says, "{mounts:?}");
        for old in [claimed(&v), unrecorded(&v)] {
            assert!(same_plan(&b, &plan(&old)), "{mounts:?}");
        }
    }
}

/// Where the backup has such a subvolume through a mount of the whole btrfs too,
/// and by one of its own, its files come back at one of the two, as they do with
/// nothing hidden: through the first, unless fstab has the other.
#[test]
fn one_seen_through_the_whole_btrfs_too_comes_back_once() {
    let t = machine();
    let what = "subvolume @b of the btrfs \"old\" on sdn1";
    let by = "/dev/sdm1 (ext4 \"third\")";
    let third = left_out_at("sdm1", "its ext4 \"third\"", what, "/boot");
    for (own, is_fstabs, left_out) in [
        ("/srv", false, Some("!/srv/**")),
        ("/srv", true, Some("!/mnt/x/@b/**")),
        ("/mnt/x/@b", false, None),
    ] {
        let mounts = [
            ('b', "/@b", "/boot"),
            ('m', "/", "/boot"),
            ('b', "/", "/mnt/x"),
            ('b', "/@b", own),
        ];
        let mut fstab = subvol_line("/@b", "/boot") + &subvol_line("/", "/mnt/x");
        let mut shown = vec!["/boot sdu1", "/mnt/x sdu1"];
        let mut back = "its files come back at /mnt/x/@b, where the backup has them";
        if is_fstabs {
            fstab += &subvol_line("/@b", own);
            shown.push("/srv sdu1");
            back = "at /srv, where the backup has its files";
        }
        let v = dump_with(&t, &(fstab, &mounts));
        let b = plan(&v);
        assert_eq!(mounts_of(&b), shown, "{own} {is_fstabs}");
        let out = left_out.into_iter().chain(["!/boot/**", "!/boot"]);
        assert_eq!(globs(&b), out.collect::<Vec<_>>(), "{own} {is_fstabs}");
        let kept = kept_at(what, "/boot", by, "it", back, SEEN);
        assert_eq!(kept_notes(&b), [kept], "{own} {is_fstabs}");
        assert_eq!(warnings_of(&b), [&third[..]], "{own} {is_fstabs}");
        for old in [claimed(&v), unrecorded(&v)] {
            assert!(same_plan(&b, &plan(&old)), "{own} {is_fstabs}");
        }
    }
}

/// At any other place it is mounted only where it was read, by an older dump too,
/// also where the btrfs that was mounted over it whole shows its files as well.
#[test]
fn a_subvolume_under_its_own_btrfs_comes_back_where_it_was_read() {
    let t = machine();
    let a = "subvolume @a of the btrfs \"old\" on sdn1";
    let mounts = [
        ('b', "/@a", "/srv"),
        ('b', "/", "/srv"),
        ('b', "/@a", "/mnt/x"),
    ];
    let v = dump_with(&t, &(subvol_line("/@a", "/srv"), &mounts));
    let b = plan(&v);
    assert_eq!(mounts_of(&b), ["/mnt/x sdu1", "/srv sdu1"]);
    assert_eq!(globs(&b), ["!/srv/@a/**"]);
    let by = "/dev/sdn1 (btrfs \"old\") mounted over it";
    let says = back_at("/mnt/x", a, "/srv", by, "goes back onto sdn1");
    assert_eq!(moved_notes(&b), [says]);
    assert!(warnings_of(&b).is_empty(), "{:?}", b.notes);
    for old in [claimed(&v), unrecorded(&v)] {
        assert!(same_plan(&b, &plan(&old)));
    }
}

/// Nor is it left to a mount of the whole btrfs that was hidden itself, where the
/// backup has another's files.
#[test]
fn one_isnt_left_to_a_hidden_mount_of_its_btrfs() {
    let t = machine();
    for (at, whole, by) in [
        ("/srv", "/srv/data", "mounted over it"),
        ("/srv/data", "/srv/data/x", "mounted over /srv"),
    ] {
        let fstab = subvol_line("/@b", at) + &subvol_line("/", whole);
        let mounts = [
            ('b', "/@b", at),
            ('b', "/", whole),
            ('b', "/@b", "/mnt/y"),
            ('m', "/", "/srv"),
        ];
        let v = dump_with(&t, &(fstab, &mounts));
        let b = plan(&v);
        let shown = [
            "/mnt/y sdu1".to_string(),
            "/srv sdt1".into(),
            format!("{whole} sdu1"),
        ];
        assert_eq!(mounts_of(&b), shown);
        assert_eq!(globs(&b), [format!("!{whole}/@b/**")]);
        let what = "subvolume @b of the btrfs \"old\" on sdn1";
        let by = format!("/dev/sdm1 (ext4 \"third\") {by}");
        let says = back_at("/mnt/y", what, at, &by, "goes back onto sdm1");
        assert_eq!(moved_notes(&b), [says]);
        assert_eq!(whats(&hidden_notes(&b)), [("covered", "sdn1")]);
        for old in [claimed(&v), unrecorded(&v)] {
            assert!(same_plan(&b, &plan(&old)), "{at}");
        }
    }
}

/// Nor to a mount of the whole btrfs that shows it where something else was mounted
/// over it, or over its own mount there: the backup has nothing of it there.
#[test]
fn one_isnt_left_to_a_place_where_it_was_hidden() {
    let t = machine();
    let fstab = subvol_line("/", "/mnt/x");
    let its = [('b', "/", "/mnt/x"), ('b', "/@b", "/srv")];
    let (hid, at) = (('b', "/@b", "/mnt/x/@b"), "/mnt/x/@b");
    let home = [('b', "/@b", "/home"), ('l', "/", "/home")];
    for more in [
        vec![hid, ('r', "/opt", at)],
        vec![hid, ('t', "/", at)],
        [&home[..], &[('r', "/opt", at)]].concat(),
    ] {
        let mounts = [&its[..], &more].concat();
        let v = dump_with(&t, &(fstab.clone(), &mounts));
        let sdl1 = more.contains(&home[1]).then_some("/home sds1");
        let shown: Vec<&str> = sdl1
            .into_iter()
            .chain(["/mnt/x sdu1", "/srv sdu1"])
            .collect();
        // (An older dump has no word of a memory filesystem.)
        let older = (more[1].0 != 't').then(|| unrecorded(&v));
        for v in older.into_iter().chain([claimed(&v), v]) {
            let b = plan(&v);
            assert_eq!(mounts_of(&b), shown, "{more:?}");
            let mut left = globs(&b);
            left.retain(|g| g != "!/mnt/x/@b");
            left.dedup();
            assert_eq!(left, ["!/mnt/x/@b/**"], "{more:?}");
            assert!(last_notes(&b).is_empty(), "{:#?}", b.notes);
        }
    }
}

/// Nor to one that fstab has where another subvolume was mounted, whatever type
/// its line gives: its files are in the backup at its own place only, and what
/// was seen there is said to go onto fstab's.
#[test]
fn one_isnt_left_to_a_mount_that_was_another_subvolumes() {
    let t = machine();
    let what = "subvolume @b of the btrfs \"old\" on sdn1";
    let by = "/dev/sdm1 (ext4 \"third\") mounted over it";
    for (line, there, glob, says) in [
        (
            "/",
            "/@b",
            "!/boot/@b/**",
            format!(
                "sdn1: WARNING: its btrfs \"old\" gets files that aren't its own: what the backup has under /boot, of {what}, goes onto it"
            ),
        ),
        (
            "/@b",
            "/",
            "!/boot",
            "sdn1: WARNING: its btrfs \"old\" is made anew with only part of the files it had, and whatever the target holds there is erased: it was mounted at /boot when the dump was made, so the backup has its files under /boot, but the restore mounts subvolume @b of sdn1 there (fstab's line for /boot), and they go onto that; to have them on it again, mount it elsewhere instead, then dump and back up again before restoring onto that disk, or copy them onto it afterwards".to_string(),
        ),
    ] {
        let fstab = subvol_line(line, "/boot") + &subvol_line("/@b", "/srv");
        let mounts = [
            ('b', "/@b", "/srv"),
            ('b', there, "/boot"),
            ('b', "/@b", "/mnt/y"),
            ('m', "/", "/srv"),
        ];
        for fstab in [fstab.replace(" btrfs ", " auto "), fstab] {
            let b = plan(&dump_with(&t, &(fstab, &mounts)));
            assert_eq!(mounts_of(&b), ["/boot sdu1", "/mnt/y sdu1", "/srv sdt1"]);
            assert_eq!(globs(&b), [glob]);
            let back = back_at("/mnt/y", what, "/srv", by, "goes back onto sdm1");
            assert_eq!(moved_notes(&b), [back]);
            assert_eq!(warnings_of(&b), [&says[..]]);
            let out = "; the backup's /boot itself (the btrfs \"old\" on sdn1 was mounted there) is left out, so that it doesn't stand for the filesystem's root, but files in it, if the backup has any, go onto the btrfs on sdn1";
            let is_out = b.notes.iter().any(|n| n.ends_with(out));
            assert_eq!(is_out, glob == "!/boot", "{:#?}", b.notes);
        }
    }
}

/// A line that names no device the dump knows has what was mounted there last:
/// that comes back there with its own files too, where the directory above was
/// covered.  Where another disk was mounted over it at its place, that is the
/// last, and gets its files back there.
#[test]
fn a_line_that_names_no_known_device_has_what_was_there() {
    let t = machine();
    let line = |at: &str| format!("/dev/disk/by-id/gone {at} ext4 defaults 0 2\n");
    let note = |at: &str, on: &str, back: &str| {
        format!(
            "fstab's {at} (/dev/disk/by-id/gone, ext4) names no device the dump could resolve; mounted from {on}, which the source had mounted there when it was dumped{back}"
        )
    };
    let below = [
        ('k', "/", "/boot/x"),
        ('l', "/", "/boot"),
        ('k', "/", "/mnt/x"),
    ];
    let v = dump_with(&t, &(line("/boot/x"), &below));
    let b = plan(&v);
    assert_eq!(mounts_of(&b), ["/boot sds1", "/boot/x sdr1", "/mnt/x sdr1"]);
    assert_eq!(globs(&b), ["!/boot/x/**", "!/boot/x"]);
    assert_eq!(kept_notes(&b).len(), 1, "{:?}", b.notes);
    assert!(
        b.notes.contains(&note("/boot/x", "sdk1", "")),
        "{:?}",
        b.notes
    );
    for old in [claimed(&v), unrecorded(&v)] {
        assert!(same_plan(&b, &plan(&old)));
    }
    let same = [
        ('k', "/", "/boot"),
        ('l', "/", "/boot"),
        ('k', "/", "/mnt/x"),
    ];
    let b = plan(&dump_with(&t, &(line("/boot"), &same)));
    assert_eq!(mounts_of(&b), ["/boot sds1", "/mnt/x sdr1"]);
    assert!(
        globs(&b).is_empty() && kept_notes(&b).is_empty(),
        "{:?}",
        b.notes
    );
    let back = ", so that the backup's files under /boot go back on it";
    assert!(
        b.notes.contains(&note("/boot", "sdl1", back)),
        "{:?}",
        b.notes
    );
    // It isn't the last where that is of another type than the line's.  One that
    // was hidden elsewhere and read there comes back at its third place then.
    let types = [
        ('k', "/", "/srv"),
        ('l', "/", "/srv"),
        ('b', "/", "/boot"),
        ('k', "/", "/boot"),
        ('k', "/", "/mnt/x"),
    ];
    let fstab = line("/boot").replace(" ext4 ", " btrfs ") + &fstab_line(0x66, "/srv");
    let b = plan(&dump_with(&t, &(fstab, &types)));
    assert_eq!(mounts_of(&b), ["/boot sdu1", "/mnt/x sdr1", "/srv sds1"]);
    let by = format!("{BY_NEW} mounted over it");
    let says = back_at("/mnt/x", FIRST, "/srv", &by, "goes back onto sdl1");
    assert_eq!(moved_notes(&b), [says]);
}

/// Where one that was hidden elsewhere was read at two places, and the boot stage
/// has another disk of fstab's at one, its files come back at the other.  A
/// share's line for one takes nothing: it isn't mounted.
#[test]
fn one_read_where_the_boot_stage_has_another_comes_back_elsewhere() {
    let t = machine();
    let (k, m) = (
        |at: &str| fstab_line(0x66, at),
        |at: &str| fstab_line(0x55, at),
    );
    let hid = [('k', "/", "/srv"), ('l', "/", "/srv")];
    let share = "nas:/export/srv /boot nfs4 noauto 0 0\n";
    let by = format!("{BY_NEW} mounted over it");
    let back = |to: &str| back_at(to, FIRST, "/srv", &by, "goes back onto sdl1");
    let no_share = format!(
        "fstab's /boot (nas:/export/srv) isn't mounted for the restore: {FIRST} was mounted there when the source was dumped, and what the backup has under /boot goes back onto that; the restored fstab is the source's"
    );
    let gets = "sdm1: WARNING: its ext4 \"third\" gets files that aren't its own: what the backup has under /boot, of the ext4 \"first\" on sdk1, goes onto it";
    let both = ["/boot sdt1", "/mnt/x sdr1", "/srv sds1"];
    let at_boot = [
        ('m', "/", "/boot"),
        ('k', "/", "/boot"),
        ('k', "/", "/mnt/x"),
    ];
    for (line, more, shown, says, last) in [
        (
            m("/boot"),
            &at_boot[..],
            &both[..],
            vec![back("/mnt/x")],
            None,
        ),
        (
            m("/boot"),
            &at_boot[1..],
            &both,
            vec![back("/mnt/x")],
            Some(gets),
        ),
        (
            share.into(),
            &at_boot[1..2],
            &["/boot sdr1", "/srv sds1"],
            vec![back("/boot"), no_share],
            None,
        ),
    ] {
        let mounts = [&hid, more].concat();
        let b = plan(&dump_with(&t, &(k("/srv") + &line, &mounts)));
        assert_eq!(mounts_of(&b), shown, "{mounts:?}");
        assert!(globs(&b).is_empty(), "{:?}", globs(&b));
        assert_eq!(moved_notes(&b), says, "{mounts:?}");
        assert_eq!(last_notes(&b), Vec::from_iter(last), "{mounts:?}");
    }
}

/// A system with transactional-update has notes in /var that the boot stage
/// writes: there /var is fstab's too.
#[test]
fn the_var_of_a_system_with_transactional_update_stays() {
    let t = machine();
    for (at, stays) in [("/var", true), ("/var/lib", true), ("/var/log", false)] {
        let mounts = [('k', "/", at), ('l', "/", at), ('k', "/", "/mnt/x")];
        let mut v = dump_with(&t, &(fstab_line(0x66, at), &mounts));
        let hidden = |v: &Value| {
            let all = v.arr_at(&["storage", "mounts"]).iter();
            all.clone()
                .find(|e| e.get("covered_by").is_some_and(|c| !c.is_null()))
                .unwrap()
                .clone()
        };
        let e = hidden(&v);
        assert!(crate::load::elsewhere::puts_back(&v, &e), "{at}");
        let booted = crate::json::Obj::new().build();
        v.at_mut(&["boot"]).unwrap().put("transactional", booted);
        assert_eq!(crate::load::elsewhere::puts_back(&v, &e), !stays, "{at}");
    }
}
