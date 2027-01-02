// ---- a filesystem of which only a directory was mounted (a bind) ----
//
// The review of 2026-12-25: sdk1 is fstab's /srv, not mounted there at the
// dump; a bind of its /sub was still mounted at /mnt/y.  A restore in place
// made it empty with a note alone (load/unbacked.rs `partly_mounted`).

use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};

const DISKS: [(&str, &str); 3] = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
/// sdl1 is mounted whole, so that only sdk1 is in question.
const OTHER_DISK: &str = "40 22 8:177 / /mnt/new rw - ext4 /dev/sdl1 rw\n";

/// A bind of sdk1's directory DIR at AT.
fn bind(id: u32, dir: &str, at: &str) -> String {
    format!("{id} 22 8:161 {dir} {at} rw,relatime - ext4 /dev/sdk1 rw\n")
}

/// What the plan says where sdk1 was mounted as PLACES say.
fn refusal(places: &str) -> String {
    format!(
        "sdk1: its ext4 \"old\" is on /dev/vdd1 right now, as the dump found it, but it was mounted {places} when the dump was made, and the files beside that nowhere, so no backup of files has those: this is their only copy, and the restore would erase them; mount it whole, then dump and back up again (or copy off what it holds) before restoring onto /dev/vdd, or give --accept-empty sdk1 to restore without them"
    )
}

/// What the dump V says of such filesystems.
fn part_warnings(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains("the files beside that nowhere"));
    w
}

/// The dump's warning where sdk1 was mounted as PLACES say.
fn warning(places: &str) -> String {
    format!(
        "sdk1 holds ext4 \"old\" that is mounted {places}, and the files beside that nowhere: no backup of files has those, and a restore won't bring them back; if there are any, mount it whole, then dump and back up again, or back them up another way"
    )
}

/// The commands of a printed plan, without its notes.
fn commands(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.starts_with("#   - ")).collect()
}

#[test]
fn in_place_a_disk_with_only_a_bind_of_it_mounted_is_refused() {
    let t = two_disks();
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let one = bind(30, "/sub", "/mnt/y");
    let two = format!("{one}{}", bind(31, "/other", "/mnt/z"));
    let sub = "at /mnt/y (only its directory /sub)";
    let both = format!("{sub} and at /mnt/z (only its directory /other)");
    let line = fstab_line(0x33, "/srv");
    let by_bind = format!("{line}/srv/sub /mnt/y none bind 0 0\n");
    for (fstab, mounts, mount, places) in [
        (line.as_str(), &one, "/srv", sub),
        ("", &one, "", sub),
        (&by_bind, &one, "/srv", sub),
        (&line, &two, "/srv", &both),
        // At fstab's own place for it (X-mount.subdir=).
        (
            &line,
            &bind(30, "/sub", "/srv"),
            "/srv",
            "at /srv (only its directory /sub)",
        ),
    ] {
        let v = hidden_dump(&t, fstab, &format!("{mounts}{OTHER_DISK}"), &[]);
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{fstab}{mounts}{p:?}");
        assert_eq!(p[0].text, refusal(places));
        assert_eq!(part_warnings(&v), [warning(places)]);
        assert_eq!(why_and_way(&p[0]), ("part", Some("mount it whole")));
        let field = |k: &str| p[0].str_field(k).unwrap_or("none");
        assert_eq!(
            ["dev", "target", "type", "mount"].map(field),
            ["sdk1", "vdd", "ext4", mount]
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, text) = load(&v, &on, &args);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
        assert!(text.contains(&p[0].text), "{text}");

        // --accept-empty: the plan there was.
        let accept = [&args[..], &["--accept-empty", "sdk1"]].concat();
        let (code, text) = load(&v, &on, &accept);
        assert_eq!(code, EXIT_OK, "{text}");

        // On blank disks nothing is refused, and naming it changes nothing.
        let blank = rescue(&["vdc", "vdd", "vde"]);
        let maps = ["--map", "sda=vdc", "--map", "sdk=vdd", "--map", "sdl=vde"];
        let (code, was) = load(&v, &blank, &maps);
        assert_eq!(code, EXIT_OK, "{was}");
        assert!(!was.contains("only copy"), "{was}");
        let named = [&maps[..], &["--accept-empty", "sdk1"]].concat();
        let (code, text) = load(&v, &blank, &named);
        assert_eq!(code, EXIT_OK, "{text}");
        assert_eq!(commands(&text), commands(&was));

        // With the disk left out of the dump there is nothing to refuse.
        let v = hidden_dump(&t, fstab, &format!("{mounts}{OTHER_DISK}"), &["sdk"]);
        let left = in_place(&[DISKS[0], DISKS[2]]);
        assert_eq!(only_copies(&v, &on, &left, &[]).len(), 0, "{fstab}{mounts}");
        assert!(part_warnings(&v).is_empty(), "{fstab}{mounts}");
    }
}

/// Nothing is asked where the whole of it was mounted too, wherever, nor twice
/// where something hid it.
#[test]
fn a_bind_of_a_disk_that_is_mounted_whole_is_no_matter() {
    let t = two_disks();
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let sub = bind(30, "/sub", "/mnt/y");
    let whole = |at: &str| bind(29, "/", at);
    for mounts in [
        format!("{}{sub}", whole("/srv")),
        format!("{}{sub}", whole("/run/media/m/old")),
        format!("{sub}{}", bind(31, "/", "/data")),
        // docker's and snap's own binds of the root's directories.
        format!(
            "{}23 22 8:1 /var/lib/docker /var/lib/docker rw - ext4 /dev/sda1 rw\n24 22 8:1 /snap /snap rw - ext4 /dev/sda1 rw\n",
            whole("/srv")
        ),
    ] {
        let v = hidden_dump(&t, "", &format!("{mounts}{OTHER_DISK}"), &[]);
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 0, "{mounts}{p:?}");
        assert!(part_warnings(&v).is_empty(), "{mounts}");
        let more = ["--accept-empty", "sdk1"];
        let named = problems(&v, &on, &args, &more);
        assert_eq!(named.len(), 1, "{mounts}: not one to accept: {named:?}");
    }
    let tmpfs = "50 30 0:55 / /mnt/y rw - tmpfs tmpfs rw\n";
    let v = hidden_dump(&t, "", &format!("{sub}{tmpfs}{OTHER_DISK}"), &[]);
    let p = only_copies(&v, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("why"), Some("hidden"));
    assert!(part_warnings(&v).is_empty() && !hidden_warnings(&v).is_empty());
}

/// Of a btrfs, a subvolume of which only a directory was mounted; not one that
/// a mount of its own or of what it is in shows.  (@old, mounted nowhere, is
/// refused with it: `in_place_a_subvolume_mounted_nowhere_is_refused`.)
#[test]
fn a_btrfs_subvolume_with_only_a_bind_of_it_mounted_is_refused() {
    let sv = |id: u32, sv: &str, dir: &str, at: &str| {
        format!(
            "{id} 26 0:25 /{sv}{dir} {at} rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid={id},subvol=/{sv}"
        )
    };
    let part = sv(41, "@media", "/films", "/mnt/films");
    let old = sv(40, "@old", "", "/mnt/old");
    for (mounts, refused) in [
        (vec![part.clone(), old.clone()], true),
        (
            vec![sv(41, "@media", "", "/mnt/media"), part.clone(), old],
            false,
        ),
        (vec![sv(5, "", "", "/mnt/top"), part.clone()], false),
        // A directory of the root's own subvolume.
        (
            vec![
                sv(256, "@rootfs", "/var/lib/docker", "/docker"),
                sv(5, "", "", "/mnt/top"),
            ],
            false,
        ),
    ] {
        let t = super::super::bios_btrfs();
        for m in &mounts {
            mounted(&t, m);
        }
        let all = "btrfs subvolume list -a -p -u -q /";
        let list = subvolume_list(&["@rootfs", "@old", "@media"]);
        let v = run(&t, true, super::super::bios_btrfs_runner().with(all, &list));
        let disks = [("vda", "vdc")];
        let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
        assert_eq!(p.len(), usize::from(refused), "{mounts:?}: {p:?}");
        let said = part_warnings(&v);
        assert_eq!(said.len(), usize::from(refused), "{mounts:?}: {said:?}");
        let its = " whose subvolume @media is mounted at /mnt/films (only its directory /@media/films), and ";
        assert!(said.iter().all(|w| w.contains(&its)), "{said:?}");
        for p in p {
            assert_eq!(why_and_way(&p), ("part", Some("mount it whole")));
            assert!(
                p.text.contains("but it was mounted at /mnt/films (only its directory /@media/films) when the dump was made, and the files beside that nowhere, so no backup of files has those: this may be their only copy, and the restore would erase them; "),
                "{}",
                p.text
            );
        }
    }
}

/// Not in any recorded dump, nor beside a system whose backup is its own tree.
#[test]
fn no_recorded_machine_has_only_a_part_of_a_disk_mounted() {
    for name in recorded() {
        let v = super::super::corpus_dump(&name);
        assert!(crate::covered::part_warnings(&v).is_empty(), "{name}");
        assert!(crate::covered::subvolume_warnings(&v).is_empty(), "{name}");
        let b = planned(&v);
        let part = |x: &&crate::load::unbacked::Unbacked| x.lack.as_str() == "part";
        assert!(!b.unbacked.iter().any(|x| part(&x)), "{name}");
        // Nor an md array with a partition that nothing mounted.
        let layout = Layout::from_json(v).unwrap();
        let of_md = |x: &String| crate::load::unbacked::lost_md_partitions(&layout, x);
        assert!(b.closed.iter().all(|x| of_md(x).is_empty()), "{name}");
    }
}

/// An NTFS too, whose partition load leaves empty.
#[test]
fn in_place_an_ntfs_with_only_a_bind_of_it_mounted_is_refused() {
    let t = machine("not-in-backup-partly-ntfs", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ntfs()));
    mounted(&t, "30 22 8:161 /sub /mnt/y rw - ntfs3 /dev/sdk1 rw");
    let v = run(&t, true, FakeRunner::default());
    let (on, args) = (itself(&t, &DISKS[..2]), in_place(&DISKS[..2]));
    let p = only_copies(&v, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(why_and_way(&p[0]), ("part", Some("mount it whole")));
    assert_eq!(part_warnings(&v).len(), 1);
    let accept = ["--accept-empty", "sdk1"];
    assert_eq!(only_copies(&v, &on, &args, &accept).len(), 0);
    let named = problems(&v, &on, &args, &accept);
    assert!(
        !named.iter().any(|p| p.text.contains("--accept-empty")),
        "{named:?}"
    );
}

/// The mount of a btrfs subvolume SV of `bios_btrfs`, its directory DIR, at AT.
fn sv(id: u32, sv: &str, dir: &str, at: &str) -> String {
    format!(
        "{id} 26 0:25 /{sv}{dir} {at} rw - btrfs /dev/vda6 rw,space_cache=v2,subvolid={id},subvol=/{sv}"
    )
}

/// `bios_btrfs` with these mounts more, and fstab's line for @media: its dump
/// (with the subvolumes @rootfs, @old and @media), and what a restore in place
/// is refused for.
fn of_btrfs(mounts: &[String]) -> (Value, Vec<Problem>) {
    of_btrfs_with(mounts, &["@rootfs", "@old", "@media"])
}

/// The same with the subvolumes SUBS.
fn of_btrfs_with(mounts: &[String], subs: &[&str]) -> (Value, Vec<Problem>) {
    let t = super::super::bios_btrfs();
    for m in mounts {
        mounted(&t, m);
    }
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    let root = fstab.lines().find(|l| l.contains(" / btrfs ")).unwrap();
    let id = root.split(' ').next().unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}{id} /media btrfs noauto,subvol=@media 0 0\n"),
    );
    let all = "btrfs subvolume list -a -p -u -q /";
    let list = subvolume_list(subs);
    let v = run(&t, true, super::super::bios_btrfs_runner().with(all, &list));
    let disks = [("vda", "vdc")];
    let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
    (v, p)
}

/// The mount point is the subvolume's, not the root's, whose loss bko-rescue
/// doesn't ask about.
#[test]
fn a_part_of_a_subvolume_has_its_own_line_of_fstab() {
    for mounts in [&[sv(41, "@media", "/films", "/mnt/films")][..], &[]] {
        let (_, p) = of_btrfs(mounts);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].str_field("mount"), Some("/media"));
    }
}

/// One answer gives up both: a subvolume that was hidden and one of which only
/// a directory was mounted.
#[test]
fn a_hidden_subvolume_and_a_part_of_another_are_both_named() {
    let (v, p) = of_btrfs(&[
        sv(40, "@old", "", "/mnt/old"),
        "95 40 0:77 / /mnt/old rw - tmpfs tmpfs rw".into(),
        sv(41, "@media", "/films", "/mnt/films"),
    ]);
    assert_eq!(p.len(), 1, "{p:?}");
    let (why, way) = why_and_way(&p[0]);
    assert_eq!(why, "hidden_part");
    assert!(
        way.unwrap()
            .ends_with(" and mount its subvolume @media whole"),
        "{way:?}"
    );
    for says in [
        "its subvolume @old was hidden when the dump was made, mounted at /mnt/old, with ",
        ", and its subvolume @media was mounted at /mnt/films (only its directory /@media/films), and the files beside that nowhere, so a backup of files has only part of what is on those: this may be the only copy of the rest",
    ] {
        assert!(p[0].text.contains(says), "{}", p[0].text);
    }
    assert_eq!(hidden_warnings(&v).len(), 1);
    let said = part_warnings(&v);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(" whose subvolume @media is mounted at /mnt/films "));
}

/// The dump warns of one in a LUKS container on an LV too.
#[test]
fn a_part_of_one_in_luks_on_an_lv_is_warned_of() {
    let id = "0f0e0d0c-1111-4222-8333-444455556666";
    let t = machine("not-in-backup-partly-luks", "", "");
    lvm_disk(
        &t,
        &[("vault", 16, crate::probe::luks::sample::luks2(id, ""))],
    );
    let uuid = format!("CRYPT-LUKS2-{}-mine", id.replace('-', ""));
    let mut on = vec![0u8; 48 * MIB];
    put(&mut on, 0, &ext4(0x66, "mine"));
    mapped(&t, 42, ["mine", &uuid, "dm-21"], &on);
    mounted(&t, "91 1 251:42 /sub /mnt/y rw - ext4 /dev/mapper/mine rw");
    let said = part_warnings(&run(&t, true, FakeRunner::default()));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with(
            "dm-42 (mine) holds ext4 \"mine\" that is mounted at /mnt/y (only its directory /sub), "
        ),
        "{said:?}"
    );
}

/// V as a dump of before 2026-11-11 has it: without `backup_sources`.
fn older(mut v: Value) -> Value {
    let Some(Value::Obj(storage)) = v.at_mut(&["storage"]) else {
        panic!()
    };
    storage.retain(|(k, _)| k != "backup_sources" && k != "covered_by_recorded");
    v
}

/// An older dump, which has no `backup_sources`, goes by its mounts.
#[test]
fn an_older_dump_goes_by_what_was_mounted() {
    let t = two_disks();
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let whole = "30 22 8:161 / /srv rw,relatime - ext4 /dev/sdk1 rw\n";
    for (mounts, why) in [
        (String::new(), Some("unmounted")),
        (bind(30, "/sub", "/mnt/y"), Some("part")),
        (whole.to_string(), None),
    ] {
        let mut v = older(hidden_dump(&t, "", &format!("{mounts}{OTHER_DISK}"), &[]));
        let p = only_copies(&v, &on, &args, &[]);
        let said: Vec<_> = p
            .iter()
            .map(|p| (p.str_field("dev"), why_and_way(p).0))
            .collect();
        let want: Vec<_> = why.map(|w| (Some("sdk1"), w)).into_iter().collect();
        assert_eq!(said, want, "{mounts}");
        assert_eq!(
            only_copies(&v, &on, &args, &["--accept-empty", "sdk1"]).len(),
            0
        );
        // One that has no mounts either can't tell.
        v.at_mut(&["storage"])
            .unwrap()
            .put("mounts", Vec::<Value>::new());
        assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0, "{mounts}");
    }
}

/// Which subvolumes the dump V says no mount shows.
fn unmounted_subvolumes(v: &Value) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains(" mounted nowhere: no backup of files has what is in "));
    w
}

/// The dump warns of the subvolumes that no mount shows.
#[test]
fn a_subvolume_mounted_nowhere_is_warned_of() {
    const TWO: &str = "its subvolumes @old, @media were mounted nowhere: no backup of files has what is in them, and a restore makes them empty; if there are files in them, mount them, then dump and back up again, or back them up another way";
    let (v, _) = of_btrfs(&[]);
    let said = unmounted_subvolumes(&v);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("btrfs ") && said[0].ends_with(TWO),
        "{said:?}"
    );
    for (mounts, left) in [
        (vec![sv(40, "@old", "", "/mnt/old")], Some("@media was")),
        // What has a warning of its own.
        (
            vec![sv(41, "@media", "/films", "/mnt/films")],
            Some("@old was"),
        ),
        (vec![sv(5, "", "", "/mnt/top")], None),
    ] {
        let said = unmounted_subvolumes(&of_btrfs(&mounts).0);
        assert_eq!(
            said.len(),
            usize::from(left.is_some()),
            "{mounts:?}{said:?}"
        );
        let one = left.map(|x| format!(": its subvolume {x} "));
        assert!(
            said.iter().all(|w| w.contains(one.as_deref().unwrap())),
            "{mounts:?}{said:?}"
        );
    }
}

/// Not of a snapshot, an empty one, or one that holds others that are mounted.
#[test]
fn a_subvolume_that_nothing_is_lost_of_is_no_matter() {
    let said = |subs: &str| {
        let v = format!(
            r#"{{"storage": {{"btrfs": [{{"uuid": "U", "devices": ["sda1"], "subvolumes": [{{"path": "<FS_TREE>/@", "uuid": "A", "properties": {{}}}}, {subs}]}}]}}}}"#
        );
        crate::covered::subvolume_warnings(&crate::json::parse(&v).unwrap()).len()
    };
    let old = r#""path": "<FS_TREE>/x", "uuid": "B", "properties": null"#;
    assert_eq!(said(&format!("{{{old}}}")), 1);
    for more in [
        r#""parent_uuid": "A", "readonly": true"#,
        r#""space": {"full_bytes": 0, "has_files": false}"#,
    ] {
        assert_eq!(said(&format!("{{{old}, {more}}}")), 0, "{more}");
    }
    // Read-only by hand, or a snapshot that is written to: not told from data.
    // Nor is one empty that has no file with blocks of its own.
    for more in [
        r#""parent_uuid": "A""#,
        r#""readonly": true"#,
        r#""space": {"full_bytes": 0}"#,
        r#""space": {"full_bytes": 0, "has_files": true}"#,
    ] {
        assert_eq!(said(&format!("{{{old}, {more}}}")), 1, "{more}");
    }
    let inner = r#"{"path": "<FS_TREE>/x/home", "uuid": "C", "properties": {}}"#;
    // One that holds others that are mounted: where files of its own are known.
    for (more, n) in [
        ("", 0),
        (r#", "space": {"has_files": false}"#, 0),
        (r#", "space": {"has_files": true}"#, 1),
    ] {
        assert_eq!(said(&format!("{{{old}{more}}}, {inner}")), n, "{more}");
    }
    let gone = r#"{"path": "<FS_TREE>/timeshift-btrfs/snapshots/2026-11-14_04-34-40/@", "uuid": "D", "parent_uuid": "E", "properties": null}"#;
    assert_eq!(said(gone), 0);
}

/// The user, 2026-12-28: refused in place, one problem for the btrfs, which
/// names them; not onto a blank disk.
#[test]
fn in_place_a_subvolume_mounted_nowhere_is_refused() {
    let part = sv(41, "@media", "/films", "/mnt/films");
    let old = sv(40, "@old", "", "/mnt/old");
    for (mounts, says, way) in [
        (
            vec![],
            "but its subvolumes @old, @media were mounted nowhere when the dump was made, so no backup of files has the files in them: this may be their only copy, and the restore would erase them; mount its subvolumes @old, @media, then dump and back up again (or copy off what it holds) ",
            "mount its subvolumes @old, @media",
        ),
        (
            vec![old.clone()],
            "but its subvolume @media was mounted nowhere when the dump was made, so no backup of files has the files in it: this may be their only copy, ",
            "mount its subvolume @media",
        ),
        (
            vec![part],
            "and the files beside that nowhere, and its subvolume @old was mounted nowhere when the dump was made, so no backup of files has those: this may be their only copy, ",
            "mount it whole and mount its subvolume @old",
        ),
    ] {
        let (_, p) = of_btrfs(&mounts);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.contains(says), "{}", p[0].text);
        assert_eq!(why_and_way(&p[0]), ("part", Some(way)));
        assert_eq!(p[0].str_field("dev"), Some("vda6"));
    }
    // One that was hidden, and one mounted nowhere.
    let (_, p) = of_btrfs(&[old, "95 40 0:77 / /mnt/old rw - tmpfs tmpfs rw".into()]);
    assert_eq!(p.len(), 1, "{p:?}");
    let says = ", and its subvolume @media was mounted nowhere, so ";
    assert!(p[0].text.contains(says), "{}", p[0].text);
    let (_, way) = why_and_way(&p[0]);
    let too = " and mount its subvolume @media";
    assert!(way.unwrap().ends_with(too), "{way:?}");

    let (v, _) = of_btrfs(&[]);
    let t = super::super::bios_btrfs();
    let disks = [("vda", "vdc")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let accept = ["--accept-empty", "vda6"];
    let left = problems(&v, &on, &args, &accept);
    let about = |p: &&Problem| p.text.contains("--accept-empty") || p.text.contains("only copy");
    assert_eq!(left.iter().find(about), None);
    let blank = rescue(&["vdc"]);
    for more in [&[][..], &accept] {
        let (_, text) = load(&v, &blank, &[&["--map", "vda=vdc"], more].concat());
        assert!(!text.contains("only copy"), "{text}");
        assert!(!text.contains("--accept-empty"), "{text}");
    }
}

/// V with the row of its btrfs (load/toprow.rs), whose backup left out EXCLUDE.
fn with_row(v: &Value, exclude: &[&str]) -> Value {
    let uuid = v.str_at(&["storage", "btrfs", "0", "uuid"]).unwrap();
    let row = crate::json::parse(&format!(
        r#"{{"path": "/.bko-holt/btrfs/{uuid}", "from": null, "device": "vda6", "fstype": "btrfs", "source": "/dev/vda6", "subvol": "/", "mount": {{"device": "UUID={uuid}", "fstype": "btrfs", "options": "ro,noatime,subvolid=5"}}}}"#
    ));
    let mut row = row.unwrap();
    row.put("exclude", exclude.to_vec());
    let mut v = v.clone();
    let sources = v.at_mut(&["storage", "backup_sources"]).unwrap();
    sources.as_array_mut().unwrap().push(row);
    v
}

/// A backup that has the files of a subvolume that nothing mounted, or that another
/// mount hid, changes nothing about the question before they are erased.
#[test]
fn in_place_a_row_is_no_answer() {
    let hidden = [
        sv(40, "@old", "", "/mnt/old"),
        "95 40 0:77 / /mnt/old rw - tmpfs tmpfs rw".into(),
    ];
    let t = super::super::bios_btrfs();
    let disks = [("vda", "vdc")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let part = sv(41, "@media", "/films", "/mnt/films");
    for mounts in [&[][..], &[part], &hidden, &hidden[..1]] {
        let (v, was) = of_btrfs(mounts);
        assert_eq!(was.len(), 1, "{mounts:?}");
        for left_out in [&["/@rootfs"][..], &["/@rootfs", "/@old"], &[]] {
            let now = only_copies(&with_row(&v, left_out), &on, &args, &[]);
            assert_eq!(now, was, "{mounts:?} {left_out:?}");
        }
    }
}

/// What the plan of a dump with a row says is another, and without --repo little else: of
/// what the backup has of the btrfs, or, where that becomes an ext4, that it has files of it.
#[test]
fn a_row_is_told_of_in_the_plan() {
    let (mut v, _) = of_btrfs(&[]);
    let packages = v.at_mut(&["boot", "packages"]).unwrap();
    packages.put("e2fsprogs", "1.47.2-3");
    let blank = rescue(&["vdc"]);
    let plan = |v: &Value, more: &[&str]| {
        let (code, text) = load(v, &blank, &[&["--map", "vda=vdc"], more].concat());
        let lines = text.lines().map(str::to_string);
        (code, lines.collect::<Vec<String>>())
    };
    let row = with_row(&v, &["/@rootfs"]);
    let uuid = v.str_at(&["storage", "btrfs", "0", "uuid"]).unwrap();
    for (more, lost, told) in [
        (
            &[][..],
            1,
            format!(
                "#   - btrfs {uuid}: the backup also has, at /.bko-holt/btrfs/{uuid}, what no mount showed when it was made: the files of the top level itself, and the subvolumes @old, @media. Only a load with --repo restores them.  By hand, after the restore and before the boot stage: mount this btrfs with -o subvolid=5, and restore /.bko-holt/btrfs/{uuid} onto that, with the archiver's --numeric-id and --target-metadata, and with neither --exact nor --delete, which would delete all that the backup has elsewhere"
            ),
        ),
        (
            &["--reformat", "/=ext4"],
            0,
            format!(
                "#   - the backup also has files at /.bko-holt/btrfs/{uuid}, of a btrfs that this restore doesn't make: they aren't restored"
            ),
        ),
    ] {
        let ((was_code, mut was), (code, mut now)) = (plan(&v, more), plan(&row, more));
        assert_eq!(code, was_code);
        let notes: Vec<&String> = now.iter().filter(|l| l.starts_with("#   - ")).collect();
        assert!(notes.contains(&&told), "{notes:#?}");
        now.retain(|l| *l != told);
        for l in &mut was {
            *l = l.replace(
                "nor below a mount, so it isn't in the backup",
                "nor below a mount",
            );
            // (Of fstab's line for /media.)
            *l = l.replace(
                ": the backup has none of its files, so it is made empty and not mounted for the restore",
                &format!(", so it isn't mounted for the restore: the backup has its files at /.bko-holt/btrfs/{uuid}/@media (another note says what becomes of those)"),
            );
        }
        let all = was.len();
        was.retain(|l| !l.contains("made empty, the backup having none of"));
        assert_eq!(all - was.len(), lost);
        // (And the steps for the list, which an earlier run with --repo may have made.)
        let lists = ["list-boot ", "list-end "].map(|verb| now.iter().any(|l| l.contains(verb)));
        assert_eq!(lists, [more.is_empty(); 2]);
        if more.is_empty() {
            let new = now.iter().filter(|l| !was.contains(l)).count();
            assert!(new <= 15, "{new}: {now:#?}");
            let mut old = was.iter().peekable();
            now.retain(|l| old.next_if_eq(&l).is_some());
        }
        assert_eq!(now, was, "{more:?}");
    }
    // One with everything in the backup's usual places has no row.
    let top = sv(5, "", "", "/mnt/top");
    let (v, _) = of_btrfs(&[top.clone()]);
    assert_eq!(plan(&with_row(&v, &[]), &[]), plan(&v, &[]));
    // But where another mount hid those, the backup has them at the row alone.
    for (below, over) in [(5, "/mnt/top"), (26, "/mnt")] {
        let (v, _) = of_btrfs(&[
            top.clone(),
            format!("95 {below} 0:77 / {over} rw - tmpfs tmpfs rw"),
        ]);
        let (was, now) = (plan(&v, &[]).1, plan(&with_row(&v, &["/@rootfs"]), &[]).1);
        let note = |plan: &[String], what: &str| {
            let mut notes = plan.iter().filter(|l| l.starts_with("#   - "));
            notes.any(|l| l.contains(what))
        };
        let (lost, there) = (
            "its own, which aren't in the backup",
            format!("its own, which the backup has at /.bko-holt/btrfs/{uuid};"),
        );
        let named = "the subvolumes @old, @media. ";
        for (what, is_now) in [(lost, false), (&there, true), (named, true)] {
            let has = [&was, &now].map(|plan| note(plan, what));
            assert_eq!(has, [!is_now, is_now], "{over}: {what}: {now:#?}");
        }
    }
}

/// One answer gives up all of them, so the refusal names each; the way and the
/// dump's warning, the first ones.
#[test]
fn a_refusal_names_every_subvolume() {
    let subs = ["@rootfs", "@1", "@2", "@3", "@4", "@5", "@6", "@7"];
    let (v, p) = of_btrfs_with(&[], &subs);
    assert_eq!(p.len(), 1, "{p:?}");
    let all = "but its subvolumes @1, @2, @3, @4, @5, @6, @7 were mounted nowhere when";
    assert!(p[0].text.contains(all), "{}", p[0].text);
    let first = "its subvolumes @1, @2, @3, @4, @5 and 2 more";
    assert_eq!(why_and_way(&p[0]).1, Some(&format!("mount {first}")[..]));
    let said = unmounted_subvolumes(&v);
    assert!(said.len() == 1 && said[0].contains(first), "{said:?}");
}

/// A subvolume with files of its own, mounted nowhere, though one in it is
/// mounted: refused, and among those that the plan's note says are made empty.
#[test]
fn one_that_holds_a_mounted_subvolume_is_refused_for_its_own_files() {
    let (mut v, _) = of_btrfs_with(
        &[sv(258, "data/home", "", "/mnt/home")],
        &["@rootfs", "data", "data/home"],
    );
    let t = super::super::bios_btrfs();
    let disks = [("vda", "vdc")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    for (files, refused) in [(None, false), (Some(false), false), (Some(true), true)] {
        if let Some(files) = files {
            let fs = v.at_mut(&["storage", "btrfs"]).unwrap();
            let fs = &mut fs.as_array_mut().unwrap()[0];
            let subs = fs.get_mut("subvolumes").unwrap().as_array_mut().unwrap();
            let is_data = |s: &&mut Value| s.get_str("path").is_some_and(|p| p.ends_with("data"));
            let data = subs.iter_mut().find(is_data).unwrap();
            data.put(
                "space",
                crate::json::Obj::new().set("has_files", files).build(),
            );
        }
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), usize::from(refused), "{files:?}: {p:?}");
        let says = "but its subvolume data was mounted nowhere when";
        assert!(p.iter().all(|p| p.text.contains(says)), "{p:?}");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (_, text) = load(&v, &on, &args);
        let note = "1 subvolume is made empty, the backup having none of its files";
        assert_eq!(text.contains(note), refused, "{files:?}: {text}");
    }
}

/// The user, 2026-12-28: a partition of an md array that nothing mounted, by the
/// array's members, wherever its data begins; not swap.
#[test]
fn in_place_an_md_array_with_a_partition_mounted_nowhere_is_refused() {
    let member = |offset: usize, made: u64| {
        let mut m = crate::probe::md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
        m[4096 + 64..][..8].copy_from_slice(&made.to_le_bytes());
        m[4096 + 128..][..8].copy_from_slice(&(offset as u64 / 512).to_le_bytes());
        m
    };
    let mut swap = vec![0u8; 4096];
    swap[4086..].copy_from_slice(b"SWAPSPACE2");
    swap[1024..1032].copy_from_slice(&[1, 0, 0, 0, 0, 0x20, 0, 0]);
    let ext = ext4(0x66, "mine");
    let up = "91 22 259:0 / /srv rw - ext4 /dev/md0p1 rw";
    let maps = ["--map", "sda=vdc", "--map", "sdk=vdd", "--map", "sdl=vde"];
    for (on, offset, mounts, refused) in [
        (&ext, MIB, None, true),
        (&ext, 8 * MIB, None, true),
        (&ext, 8 * MIB, Some(up), false),
        (&swap, MIB, None, false),
    ] {
        let t = machine("not-in-backup-md-partition", "", "");
        let img = mbr_disk(on);
        let members = |a: &[u8], b: &[u8]| {
            data_disk(&t, "sdk", (8, 160), &mbr_disk(a));
            data_disk(&t, "sdl", (8, 176), &mbr_disk(b));
        };
        let old = member(offset, 1_762_300_000);
        members(&old, &old);
        array(&t, "1.2", &["sdk1", "sdl1"], &img);
        t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
        mounts.iter().for_each(|m| mounted(&t, m));
        let v = run(&t, true, FakeRunner::default());
        let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
        let p = only_copies(&v, &it, &args, &[]);
        assert_eq!(p.len(), usize::from(refused), "{offset} {mounts:?}: {p:?}");
        let accept = ["--accept-empty", "md0"];
        assert!(only_copies(&v, &it, &args, &accept).is_empty());
        let Some(p) = p.first() else {
            continue;
        };
        let text = |member: &str, at: &str, on: &str| {
            let (starts, ends) = (
                format!(
                    "md0: its partition md0p1 (ext4) was mounted nowhere when the dump was made, so no backup of files has what is in it; the md array member {member} (UUID "
                ),
                format!(
                    ") is on /dev/{at} right now, as the dump found it: this is its only copy, and the restore may erase it (load makes the array anew, without partitions); mount it, then dump and back up again (or copy off what is in it) before restoring onto /dev/{on}, or give --accept-empty md0 to restore without it"
                ),
            );
            move |p: &Problem| p.text.starts_with(&starts) && p.text.ends_with(&ends)
        };
        assert!(text("sdk1", "vdd1", "vdd")(p), "{}", p.text);
        let field = |k: &str| p.str_field(k).unwrap_or("none");
        assert_eq!(["dev", "target"].map(field), ["md0", "vdd"]);
        let parts = p.field("partitions").map(Value::compact);
        assert_eq!(parts.as_deref(), Some(r#"["md0p1 (ext4)"]"#));
        assert!(problems(&v, &it, &args, &accept).is_empty());
        assert!(p.field("undated").is_none(), "{p:?}");
        // A dump that doesn't say when the array was made can't tell which it is.
        let older = v.compact().replace(r#""creation_time""#, r#""x""#);
        let older = crate::json::parse(&older).unwrap();
        let p = only_copies(&older, &it, &args, &[]);
        assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
        // Onto blank disks no; and the note doesn't say for certain that it's lost.
        let blank = rescue(&["vdc", "vdd", "vde"]);
        let (code, plan) = load(&v, &blank, &maps);
        assert_eq!(code, EXIT_OK, "{plan}");
        assert!(
            plan.contains("so it doesn't make md0p1 (ext4) again ("),
            "{plan}"
        );
        // One disk of it is a new one: the other has the only copy.
        members(&[0; 512], &old);
        let p = only_copies(&v, &itself(&t, &DISKS), &args, &[]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(text("sdl1", "vde1", "vde")(&p[0]), "{}", p[0].text);
        // Nor of an array that an earlier restore made.
        let new = member(offset, 1_765_000_000);
        members(&new, &new);
        assert!(only_copies(&v, &itself(&t, &DISKS), &args, &[]).is_empty());
    }
}

/// Only the partition that nothing mounted is named, in the text and to
/// bko-rescue and bko-stick-restore (`partitions`).
#[test]
fn of_an_md_array_only_the_partition_mounted_nowhere_is_named() {
    let half = SECTORS / 2;
    let small = |id: u8, label: &str| {
        let mut e = ext4(id, label);
        e[1024 + 4..][..4].copy_from_slice(&4096u32.to_le_bytes());
        e
    };
    let mut img = vec![0u8; 512];
    let start = |n: u64| START + n * half;
    for n in 0..2 {
        let (at, len) = (start(n).try_into().unwrap(), half.try_into().unwrap());
        mbr_entry(&mut img, n.try_into().unwrap(), 0, 0x83, at, len);
    }
    img.resize(72 * MIB, 0);
    let at = |n: u64| usize::try_from(start(n)).unwrap();
    put(&mut img, at(0), &small(0x66, "kept"));
    put(&mut img, at(1), &small(0x77, "mine"));
    let t = machine("not-in-backup-md-two-partitions", "", "");
    let member = crate::probe::md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&member));
    data_disk(&t, "sdl", (8, 176), &mbr_disk(&member));
    array(&t, "1.2", &["sdk1", "sdl1"], &img);
    t.partition("md0", "md0p1", "259:0", 1, start(0), half, &img);
    t.partition("md0", "md0p2", "259:1", 2, start(1), half, &img);
    mounted(&t, "91 22 259:0 / /srv rw - ext4 /dev/md0p1 rw");
    let v = run(&t, true, FakeRunner::default());
    let p = only_copies(&v, &itself(&t, &DISKS), &in_place(&DISKS), &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text
            .starts_with("md0: its partition md0p2 (ext4) was ")
            && !p[0].text.contains("md0p1"),
        "{}",
        p[0].text
    );
    let parts = p[0].field("partitions").map(Value::compact);
    assert_eq!(parts.as_deref(), Some(r#"["md0p2 (ext4)"]"#));
}
