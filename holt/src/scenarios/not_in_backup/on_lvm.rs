// ---- a filesystem on an LV that no backup has all of ----
//
// The user, 2026-12-25: refused in a restore in place as on a partition, mounted
// nowhere, in part or hidden, until --accept-empty VG/LV; those of several LVs
// in one problem.  Before, a note alone, as vgcfgrestore gives an earlier
// restore's volume group the same UUIDs.

use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};

const DISKS: [(&str, &str); 3] = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
const NOWHERE: &str = "it was mounted nowhere when the dump was made (a running container's is mounted in the container alone), so no backup of files has what is on it";
const SINCE: &str = "(or one that a restore has made there since: it doesn't show which)";

fn strs(a: &[String]) -> Vec<&str> {
    a.iter().map(String::as_str).collect()
}

/// An ext4 of 5 extents of 4 MiB.
fn small(id: u8, label: &str) -> Vec<u8> {
    let mut e = ext4(id, label);
    e[1024 + 4..][..4].copy_from_slice(&5120u32.to_le_bytes());
    e
}

fn swap() -> Vec<u8> {
    let mut b = vec![0u8; 8192];
    b[1024..1028].copy_from_slice(&1u32.to_le_bytes());
    b[1028..1032].copy_from_slice(&1023u32.to_le_bytes());
    b[1036..1052].copy_from_slice(&[0x77; 16]);
    b[4086..4096].copy_from_slice(b"SWAPSPACE2");
    b
}

/// The mount ID, of the directory DIR of the filesystem on NR (DEV), at AT.
fn mount(id: u32, (nr, dev): (&str, &str), dir: &str, at: &str) -> String {
    format!("{id} 1 {nr} {dir} {at} rw,relatime - ext4 {dev} rw")
}
const SHARE: (&str, &str) = ("251:21", "/dev/mapper/nas-share");

#[test]
fn in_place_one_on_an_lv_is_refused_until_accepted() {
    let over = mount(92, ("8:177", "/dev/sdl1"), "/", "/srv").replacen(" 1 ", " 91 ", 1);
    let restore = "and the restore would erase it and make it anew";
    let give = "before restoring onto /dev/vdd, or give --accept-empty nas/share to restore";
    for (mounts, why, text) in [
        (
            vec![],
            "unmounted",
            format!(
                "{NOWHERE}: this may be its only copy, {restore}, EMPTY; mount it to see what it holds, and back up again (or copy that off) {give} with it made anew empty"
            ),
        ),
        (
            vec![mount(91, SHARE, "/sub", "/mnt/y")],
            "part",
            format!(
                "it was mounted at /mnt/y (only its directory /sub) when the dump was made, and the files beside that nowhere, so no backup of files has those: this may be their only copy, and the restore would erase them; mount it whole, then dump and back up again (or copy off what it holds) {give} without them"
            ),
        ),
        (
            vec![mount(91, SHARE, "/", "/srv"), over],
            "hidden",
            format!(
                "it was hidden when the dump was made, mounted at /srv, with /dev/sdl1 (ext4 \"new\") mounted over it, so no backup of files has what is on it: this may be its only copy, {restore} without those files; "
            ),
        ),
    ] {
        let t = machine("not-in-backup-on-lvm", "", "");
        share_disk(&t, false);
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x55, "new")));
        for m in &mounts {
            mounted(&t, m);
        }
        if why != "hidden" {
            mounted(&t, &mount(93, ("8:177", "/dev/sdl1"), "/", "/mnt/new"));
        }
        let v = run(&t, true, FakeRunner::default());
        let said = warning_texts(&v);
        let said: Vec<&String> = said.iter().filter(|w| w.contains("nas/share")).collect();
        assert_eq!(said.len(), 1, "{why}: {said:?}");
        assert!(!said[0].contains("dm-21"), "{said:?}");

        let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{why}: {p:?}");
        let start = format!(
            "nas/share: its ext4 \"share\" is on /dev/vdd1 right now, on LVM {SINCE}, but "
        );
        assert!(
            p[0].text.starts_with(&format!("{start}{text}")),
            "{why}: {}",
            p[0].text
        );
        let field = |k: &str| p[0].str_field(k).unwrap_or("none");
        assert_eq!(
            ["dev", "target", "why"].map(field),
            ["nas/share", "vdd", why]
        );
        assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
        assert!(p[0].field("lvs").is_none());
        let (code, text) = load(&v, &on, &strs(&args));
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
        for name in ["nas/share", "dm-21", "nas-share"] {
            let (code, text) = load(
                &v,
                &on,
                &[&strs(&args)[..], &["--accept-empty", name]].concat(),
            );
            assert_eq!(code, EXIT_OK, "{name}: {text}");
            // (mke2fs's heading has the kernel's name, as every other one's.)
            let said = |l: &str| l.contains("dm-21") && l != "# dm-21: ext4 \"share\"";
            assert!(!text.lines().any(said), "{text}");
        }

        // Onto blank disks: nothing is asked, and naming it is no mistake.
        let blank = rescue(&["vdc", "vdd", "vde"]);
        let maps = ["--map", "sda=vdc", "--map", "sdk=vdd", "--map", "sdl=vde"];
        for more in [&[][..], &["--accept-empty", "nas/share"]] {
            let (code, text) = load(&v, &blank, &[&maps[..], more].concat());
            assert_eq!(code, EXIT_OK, "{why}: {text}");
            assert!(!text.contains("only copy"), "{why}: {text}");
        }
    }
}

/// Mounted whole anywhere, nothing is asked, a bind beside that or not.
#[test]
fn one_on_an_lv_that_is_mounted_whole_is_no_matter() {
    for bind in [false, true] {
        let t = machine("not-in-backup-on-lvm-whole", "", "");
        share_disk(&t, true);
        if bind {
            mounted(&t, &mount(92, SHARE, "/sub", "/mnt/y"));
        }
        let v = run(&t, true, FakeRunner::default());
        let (on, args) = (itself(&t, &DISKS[..2]), in_place(&DISKS[..2]));
        assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0);
        assert!(!warning_texts(&v).iter().any(|w| w.contains("nas/share")));
        let named = problems(&v, &on, &args, &["--accept-empty", "nas/share"]);
        assert_eq!(named.len(), 1, "not one to accept: {named:?}");
    }
}

/// The user, 2026-12-28: what is in a LUKS container on an LV is refused as one on
/// the LV itself, and what is on an md array that runs there; so is a container,
/// or an md member, that was closed.
#[test]
fn in_place_a_container_on_an_lv_is_refused_until_accepted() {
    use crate::probe::{luks, md};
    const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";
    let line = |dir: &str, at: &str| mount(91, ("251:42", "/dev/mapper/mine"), dir, at);
    let over = mount(92, ("8:177", "/dev/sdl1"), "/", "/srv").replacen(" 1 ", " 91 ", 1);
    let member = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    let header = luks::sample::luks2(ID, "");
    let shut = "but it was closed when the dump was made, so no backup of files has what is on it: this may be its only copy, ";
    let (open, run_it) = (
        "open it (cryptsetup open) and mount it",
        "assemble its array (mdadm --assemble) and mount it",
    );
    let ext = "dm-42: its ext4 \"mine\" is on ";
    let on_md = "md0: its ext4 \"mine\" is on ";
    let md_line = |dir: &str, at: &str| mount(91, ("9:0", "/dev/md0"), dir, at);
    // (Dev, mounts: None closed.)
    for (on, mounts, want, starts, says) in [
        (
            &header,
            None,
            Some(("unmounted", Some(open))),
            "nas/vault: its LUKS container is on /dev/vdd1 right now, on LVM ",
            shut,
        ),
        (
            &member,
            None,
            Some(("unmounted", Some(run_it))),
            "nas/vault: its md array member",
            shut,
        ),
        (
            &header,
            Some(vec![]),
            Some(("unmounted", None)),
            ext,
            "it was mounted nowhere when the dump was made",
        ),
        (
            &header,
            Some(vec![line("/sub", "/mnt/y")]),
            Some(("part", Some("mount it whole"))),
            ext,
            "(only its directory /sub)",
        ),
        (
            &header,
            Some(vec![line("/", "/srv"), over]),
            Some(("hidden", None)),
            ext,
            "it was hidden when the dump was made",
        ),
        (&header, Some(vec![line("/", "/srv")]), None, "", ""),
        // (On a running array.)
        (
            &member,
            Some(vec![]),
            Some(("unmounted", None)),
            on_md,
            "it was mounted nowhere when the dump was made",
        ),
        (
            &member,
            Some(vec![md_line("/sub", "/mnt/y")]),
            Some(("part", Some("mount it whole"))),
            on_md,
            "(only its directory /sub)",
        ),
        (&member, Some(vec![md_line("/", "/srv")]), None, "", ""),
    ] {
        let runs = *on == member && mounts.is_some();
        let t = machine("not-in-backup-in-lvm", "", "");
        let on = on[..on.len().min(64 * MIB)].to_vec();
        lvm_disk(&t, &[("vault", 16, on)]);
        data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x55, "new")));
        let hides = matches!(want, Some(("hidden", _)));
        if !hides {
            mounted(&t, &mount(93, ("8:177", "/dev/sdl1"), "/", "/mnt/new"));
        }
        if let Some(mounts) = &mounts {
            let uuid = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
            let mut fs = vec![0u8; 48 * MIB];
            put(&mut fs, 0, &small(0x66, "mine"));
            if runs {
                array(&t, "1.2", &["dm-21"], &fs);
            } else {
                mapped(&t, 42, ["mine", &uuid, "dm-21"], &fs);
            }
            mounts.iter().for_each(|m| mounted(&t, m));
        }
        let v = run(&t, true, FakeRunner::default());
        let (it, args) = (itself(&t, &DISKS), in_place(&DISKS));
        let p = only_copies(&v, &it, &args, &[]);
        assert_eq!(p.len(), usize::from(want.is_some()), "{starts}: {p:?}");
        let (Some((why, way)), Some(p)) = (want, p.first()) else {
            continue;
        };
        assert!(p.text.starts_with(starts), "{}", p.text);
        assert!(p.text.contains(says), "{}", p.text);
        assert!(p.text.contains("doesn't show which"), "{}", p.text);
        let said = why_and_way(p);
        assert_eq!(said.0, why);
        assert!(way.is_none() || said.1 == way, "{said:?}");
        // As the text names it, or by the kernel's name.
        let dev = p.str_field("dev").unwrap();
        assert!(
            p.text.contains(&format!("--accept-empty {dev} ")),
            "{}",
            p.text
        );
        assert!(p.field("disks").is_none(), "{p:?}");
        let other = match (runs, mounts.is_some()) {
            (true, _) => "md0",
            (false, true) => "dm-42",
            (false, false) => "dm-21",
        };
        for name in [dev, other] {
            let (code, text) = load(
                &v,
                &it,
                &[&strs(&args)[..], &["--accept-empty", name]].concat(),
            );
            assert_eq!(code, EXIT_OK, "{name}: {text}");
        }
        let blank = rescue(&["vdc", "vdd", "vde"]);
        let maps = ["--map", "sda=vdc", "--map", "sdk=vdd", "--map", "sdl=vde"];
        let (code, text) = load(&v, &blank, &maps);
        assert_eq!(code, EXIT_OK, "{text}");
        assert!(!text.contains("only copy"), "{text}");
    }
}

/// Not an md member that was kicked out of an array that was running without it:
/// a stale copy of what that has.
#[test]
fn a_stale_md_member_on_an_lv_is_no_only_copy() {
    let member = crate::probe::md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    let t = machine("not-in-backup-stale-on-lvm", "", "");
    lvm_disk(&t, &[("vault", 16, member)]);
    let mut v = run(&t, true, FakeRunner::default());
    let (it, args) = (itself(&t, &DISKS[..2]), in_place(&DISKS[..2]));
    let notes = |v: &Value| {
        let all = planned(v).notes;
        all.iter().filter(|n| n.contains("nas/vault")).count()
    };
    assert_eq!((only_copies(&v, &it, &args, &[]).len(), notes(&v)), (1, 1));
    let dms = v.arr_at(&["storage", "dm_devices"]).iter();
    let mut its = dms.filter(|d| d.get_str("name") == Some("dm-21"));
    let id = its.next().unwrap().str_at(&["content", "uuid"]).unwrap();
    let array = format!(r#"[{{"name": "md7", "md": {{"uuid": "{id}"}}}}]"#);
    let arrays = crate::json::parse(&array).unwrap();
    v.at_mut(&["storage"]).unwrap().put("md_arrays", arrays);
    assert_eq!((only_copies(&v, &it, &args, &[]).len(), notes(&v)), (0, 0));
    // (By its other name either: close doesn't look for it, so nothing is said.)
    let b = planned(&v);
    assert!(
        !b.notes.iter().any(|n| n.contains("old member")),
        "{:?}",
        b.notes
    );
    assert!(b.left_blank.is_empty(), "{:?}", b.left_blank);
}

/// As on Proxmox: two running containers' volumes, one of the host's own that
/// is mounted, swap, and a virtual machine's disk, which the backup has an image
/// of.  One problem names the two; each takes its own --accept-empty.
#[test]
fn in_place_the_lvs_of_two_containers_are_one_problem() {
    let t = machine("not-in-backup-on-lvm-two", "", "");
    lvm_disk(
        &t,
        &[
            ("c100", 5, small(0x44, "")),
            ("c101", 5, small(0x55, "web")),
            ("own", 5, small(0x66, "own")),
            ("swap", 1, swap()),
        ],
    );
    mounted(
        &t,
        &mount(91, ("251:23", "/dev/mapper/nas-own"), "/", "/srv"),
    );
    let v = run(&t, true, FakeRunner::default());
    let (on, args) = (itself(&t, &DISKS[..2]), in_place(&DISKS[..2]));
    let p = only_copies(&v, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        p[0].text,
        format!(
            "2 LVs with files that no backup has are on /dev/vdd1 right now (or ones that a restore has made there since: it doesn't show which): nas/c100 (ext4), nas/c101 (ext4 \"web\"), each: {NOWHERE}; this may be the only copy of those files, and the restore would erase them; mount those that are this system's own, then dump and back up again (or copy off what they hold) before restoring onto /dev/vdd, or give --accept-empty nas/c100 --accept-empty nas/c101 to restore without those files"
        )
    );
    assert_eq!(p[0].str_field("dev"), Some("nas/c100"));
    let lvs = p[0].field("lvs").and_then(Value::as_array).unwrap();
    let devs: Vec<_> = lvs.iter().filter_map(|l| l.get_str("dev")).collect();
    assert_eq!(devs, ["nas/c100", "nas/c101"]);
    assert!(lvs.iter().all(|l| l.get_str("code") == Some("only_copy")
        && l.get_str("why") == Some("unmounted")
        && l.get_bool("undated") == Some(true)));

    let one = ["--accept-empty", "nas/c100"];
    let p = only_copies(&v, &on, &args, &one);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.starts_with("nas/c101: its ext4 \"web\" is on "),
        "{}",
        p[0].text
    );
    assert!(p[0].field("lvs").is_none());
    let both = [&one[..], &["--accept-empty", "nas/c101"]].concat();
    let (code, text) = load(&v, &on, &[&strs(&args)[..], &both].concat());
    assert_eq!(code, EXIT_OK, "{text}");
}

/// Those on several disks of a volume group too, each with its own reason.
#[test]
fn in_place_lvs_on_two_disks_are_one_problem() {
    let t = machine("not-in-backup-on-lvm-disks", "", "");
    let lvs = [("a", 16, 0, ext4(0x44, "a")), ("b", 16, 1, ext4(0x55, "b"))];
    lvm_disks(&t, 2, &lvs);
    mounted(
        &t,
        &mount(91, ("251:22", "/dev/mapper/nas-b"), "/sub", "/mnt/y"),
    );
    let v = run(&t, true, FakeRunner::default());
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let p = only_copies(&v, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    for says in [
        "2 LVs with files that no backup has are on /dev/vdd1 and /dev/vde1 right now",
        &format!(
            ": nas/a (ext4 \"a\"): {NOWHERE}; nas/b (ext4 \"b\"): it was mounted at /mnt/y (only its directory /sub) when"
        ),
        "so no backup of files has those (mount it whole); this may be",
        "before restoring onto /dev/vdd and /dev/vde, or give --accept-empty nas/a --accept-empty nas/b to",
    ] {
        assert!(p[0].text.contains(says), "{says}: {}", p[0].text);
    }
}

/// No recorded machine has such an LV, nor such a filesystem on what is on one.
#[test]
fn no_recorded_machine_is_asked_about_an_lv() {
    for name in recorded() {
        let v = super::super::corpus_dump(&name);
        let layout = Layout::from_json(v.clone()).unwrap();
        let lv = |d: &str| crate::load::unbacked::lv_name(&layout, d);
        let all = planned(&v).unbacked;
        let with = |d: &String| [vec![d.clone()], layout.slaves(d)].concat();
        let all = all.iter().flat_map(|x| with(&x.dev));
        let all: Vec<_> = all.filter_map(|d| lv(&d)).collect();
        assert!(all.is_empty(), "{name}: {all:?}");
    }
}

/// An ordinary system: a partition of an md array on an LV, and a volume in LUKS on an
/// md array on one, that nothing had mounted.  Before 2026-12-28, a note alone.
#[test]
fn in_place_what_is_more_layers_over_an_lv_is_refused_until_accepted() {
    use super::beside_raw::member;
    const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";
    const TWO: [(&str, &str); 2] = [("sda", "vdc"), ("sdk", "vdd")];
    let add = |t: &Tree, luks: bool, up: bool| {
        lvm_disk(t, &[("vault", 16, member())]);
        let (nr, dev) = if luks {
            array(
                t,
                "1.2",
                &["dm-21"],
                &crate::probe::luks::sample::luks2(ID, ""),
            );
            let uuid = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
            let mut fs = vec![0u8; 48 * MIB];
            put(&mut fs, 0, &small(0x66, "mine"));
            mapped(t, 42, ["mine", &uuid, "md0"], &fs);
            ("251:42", "mapper/mine")
        } else {
            let mut img = mbr_disk(&ext4(0x66, "mine"));
            img.resize(72 * MIB, 0);
            array(t, "1.2", &["dm-21"], &img);
            t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &img);
            ("259:0", "md0p1")
        };
        if up {
            mounted(t, &format!("91 22 {nr} / /srv rw - ext4 /dev/{dev} rw"));
        }
    };
    for (luks, starts, names) in [
        (
            false,
            "md0: its partition md0p1 (ext4) was mounted nowhere when the dump was made, so no backup of files has what is in it; the LVM physical volume sdk1 (UUID ",
            &["md0"][..],
        ),
        (
            true,
            "dm-42: its ext4 \"mine\" is on /dev/vdd1 right now, on LVM (or one that a restore",
            &["dm-42", "mine"],
        ),
    ] {
        let t = machine("not-in-backup-over-lvm", "", "");
        add(&t, luks, false);
        let v = run(&t, true, FakeRunner::default());
        let (on, args) = (itself(&t, &TWO), in_place(&TWO));
        let blank = rescue(&["vdc", "vdd"]);
        let was = problems(&v, &blank, &args, &[]);
        let (of, was) = (|p: &Problem| p.code == ProblemCode::OnlyCopy, was);
        assert!(!was.iter().any(of), "{luks}: {was:?}");
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{luks}: {p:?}");
        assert!(p[0].text.starts_with(starts), "{luks}: {}", p[0].text);
        let give = format!(
            "before restoring onto /dev/vdd, or give --accept-empty {} to restore",
            names[0]
        );
        assert!(p[0].text.contains(&give), "{luks}: {}", p[0].text);
        assert_eq!(
            why_and_way(&p[0]),
            ("unmounted", Some("mount it")),
            "{luks}"
        );
        assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)), "{luks}");
        for name in names {
            let p = problems(&v, &on, &args, &["--accept-empty", name]);
            assert_eq!(p, was, "{luks}: {name}");
        }
        // Mounted, it is in the backup.
        let t = machine("not-in-backup-over-lvm", "", "");
        add(&t, luks, true);
        let v = run(&t, true, FakeRunner::default());
        assert!(only_copies(&v, &on, &args, &[]).is_empty(), "{luks}");
    }
}
