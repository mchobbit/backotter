// ---- what a restore in place would erase the only copy of ----
//
// The third review of 2026-12-24: the partitions of the user's own beside KDE
// Linux's, Tiny Hat's and Ubuntu Core's tree that nothing had mounted, and
// what tells the dump's own filesystem on a target from one that a restore
// made there since (load/unbacked.rs).

use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::parttable::ESP;

/// What stands for the loader's word on where it was started from, in KDE
/// Linux's EFI variables: PARTUUID.
fn started_from(t: &Tree, partuuid: &str) {
    let mut b = vec![6u8, 0, 0, 0];
    for u in partuuid.to_uppercase().encode_utf16().chain([0]) {
        b.extend(u.to_le_bytes());
    }
    let name = "LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
    t.file(&format!("/sys/firmware/efi/efivars/{name}"), b);
}

/// The PARTUUIDs of KDE Linux's own ESP, and of `extra_of`'s partition.
const KDES_ESP: &str = "1b5f04ed-e731-4ac6-933e-83ff25657722";
const MINE: &str = "5a5a5a5a-1111-4222-8333-444455556666";

/// The UUID of a LUKS container there.
pub(super) const ID: &str = "5d1e0000-0000-4000-8000-00000000abcd";

/// The warnings of dump V that are about DEV.
pub(super) fn warned(v: &Value, dev: &str) -> Vec<String> {
    let mut w = warning_texts(v);
    w.retain(|w| w.contains(dev));
    w
}

/// Beside KDE Linux's, Tiny Hat's or Ubuntu Core's tree, one that nothing had
/// mounted is in no backup either, whatever it holds: the dump says so, a
/// restore in place is refused, and `--accept-empty` goes on.  Neither says to
/// mount it, which gets it into no backup.
#[test]
fn an_unmounted_partition_beside_an_own_tree_is_refused_whatever_it_holds() {
    const EMPTY: [&str; 3] = [
        "a restore makes it anew, empty; if it holds data",
        "make it anew, EMPTY",
        "with it made anew empty",
    ];
    const LEFT: [&str; 3] = [
        "a restore leaves its partition empty; if it holds data",
        "leave its partition EMPTY",
        "with its partition left empty",
    ];
    const OTHERS: [&str; 3] = [
        "a restore makes it anew, empty; if another system starts from it",
        "make it anew, EMPTY, so that a system that starts from it wouldn't any more",
        "with it made anew empty",
    ];
    // Its name and label, the partition's type, what is on it, whether that is
    // known to be the dump's, and what is said of it.
    type Case<'a> = (&'a str, &'a str, Vec<u8>, &'a str, [&'a str; 3]);
    let files = || fat_with(&[file("a.txt", "mine")]);
    let bcachefs = || bcachefs::sample::image("old", 0);
    // (Of 64 MiB, not the sample's 13 GiB.)
    let f2fs = || {
        let mut fs = f2fs::sample::image("old", 0);
        fs[1024 + 36..][..8].copy_from_slice(&16_384u64.to_le_bytes());
        fs
    };
    let cases: [Case<'_>; 9] = [
        ("ext4 \"mine\"", LINUX, ext4(0x66, "mine"), FOUND, EMPTY),
        (
            "xfs \"old\"",
            LINUX,
            xfs_of(1_765_000_000, 900),
            FOUND,
            EMPTY,
        ),
        ("btrfs \"old\"", LINUX, btrfs_of(51234, 9000), FOUND, EMPTY),
        ("f2fs \"old\"", LINUX, f2fs(), UNSURE, EMPTY),
        ("bcachefs \"old\"", LINUX, bcachefs(), FOUND, EMPTY),
        ("ntfs", LINUX, ntfs(), FOUND, LEFT),
        ("exfat", LINUX, exfat(), FOUND, LEFT),
        ("vfat \"OLD\"", LINUX, files(), WITH_FILES, EMPTY),
        ("vfat \"OLD\"", ESP, files(), WITH_FILES, OTHERS),
    ];
    for (what, ty, fs, is, [warns, then, accepted]) in cases {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [ty, ""], &fs);
            let n = dev.trim_start_matches(disk).trim_start_matches('p');
            let v = dump_of_os(os, &t);
            assert_eq!(dump_refused(&v), None, "{os} {what}");
            let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
            assert_eq!(
                warned(&v, &dev),
                [format!(
                    "{dev} holds {what} that nothing had mounted: no backup of files has what is on it, and {warns}, back it up another way (the backup of {os} is its own tree, {tree})"
                )]
            );
            let disks = [(disk, "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{os} {what}: {p:?}");
            let copy = if is == UNSURE { "may be" } else { "is" };
            assert_eq!(
                p[0].text,
                format!(
                    "{dev}: its {what} is on /dev/vdc{n} right now{is}, but it was mounted nowhere when the dump was made, and the backup of {os} is its own tree, {tree}, so no backup of files has what is on it: this {copy} its only copy, and the restore would erase it and {then}; back it up another way (or copy off what it holds), then give --accept-empty {dev} to restore onto /dev/vdc {accepted}"
                )
            );
            assert_eq!(why_and_way(&p[0]), ("unmounted", None), "{os} {what}");
            let accept = ["--accept-empty", dev.as_str()];
            let given = problems(&v, &on, &args, &accept);
            assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
            // (The rescue system here has no mkfs for those two.)
            let makes = !["f2fs", "bcachefs"].iter().any(|ty| what.starts_with(ty));
            if os == "KDE Linux" && makes {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                assert_eq!(load(&v, &on, &args).0, EXIT_PLAN_PROBLEMS, "{what}");
                let (code, text) = load(&v, &on, &[&args[..], &accept].concat());
                assert_eq!(code, EXIT_OK, "{what}: {text}");
            }
            // On another disk the note alone, and the option is taken there.
            let blank = rescue(&["vdc"]);
            let map = ["--map".to_string(), format!("{disk}=vdc")];
            assert_eq!(only_copies(&v, &blank, &map, &[]).len(), 0, "{os} {what}");
            let given = problems(&v, &blank, &map, &accept);
            assert!(!given.iter().any(|p| p.text.contains(&dev)), "{given:?}");
        }
    }
}

/// An unmounted ESP beside the tree that has no files on it, as load leaves
/// one, isn't refused, nor is a target that holds something else there.  Another
/// FAT is, as on any system: only an ext or XFS is known to hold nothing.
#[test]
fn an_unmounted_esp_without_files_beside_an_own_tree_is_not_refused() {
    let files = fat_with(&[file("a.txt", "mine")]);
    for ty in [LINUX, ESP] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [ty, ""], &files);
            let n = dev.trim_start_matches(disk).trim_start_matches('p');
            let v = dump_of_os(os, &t);
            let disks = [(disk, "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            assert_eq!(only_copies(&v, &on, &args, &[]).len(), 1, "{os} {ty}");
            for (now, refused) in [(fat_with(&[]), ty == LINUX), (ntfs(), false)] {
                std::fs::write(on.p(&format!("/dev/vdc{n}")), now).unwrap();
                let p = only_copies(&v, &on, &args, &[]).len();
                assert_eq!(p, usize::from(refused), "{os} {ty}");
            }
        }
    }
}

/// On an ordinary system an unmounted NTFS is left as it was: the plan's note
/// says that its partition is left empty, and nothing else is said of it.
#[test]
fn an_unmounted_ntfs_elsewhere_is_said_by_the_plan_alone() {
    let t = machine("not-in-backup-ntfs", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ntfs()));
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(warned(&v, "sdk1"), Vec::<String>::new());
    let disks = [("sda", "vdc"), ("sdk", "vdd")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0);
    let p = problems(&v, &on, &args, &["--accept-empty", "sdk1"]);
    assert!(
        p.iter()
            .any(|p| p.text.starts_with("--accept-empty sdk1: "))
    );
    let notes = planned(&v).notes;
    let notes: Vec<&String> = notes.iter().filter(|n| n.starts_with("sdk1")).collect();
    assert_eq!(
        notes,
        ["sdk1: ntfs isn't restored by BackOtter; the partition is left empty"]
    );
}

/// The system's own ESP isn't taken for another's, wherever it is mounted, or
/// if it isn't, and whatever else is: a mounted ESP is then the one that the
/// dump took for the system's.  Nothing is said to come back empty of it, by
/// the dump or by load, and it isn't refused.
#[test]
fn the_systems_own_esp_is_never_another_systems() {
    let files = fat_with(&[file("a.txt", "mine")]);
    for (at, loader) in [
        (Some("/boot"), false),
        (Some("/efi"), false),
        (Some("/boot/efi"), false),
        (None, false),
        (None, true),
    ] {
        // Another on the same disk, mounted or not, or on another disk.
        for other in ["none", "beside", "beside, mounted", "elsewhere, mounted"] {
            let t = kdelinux::kdelinux_tree(true);
            let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
            let of_esp = |l: &&str| l.contains(" /boot ") && l.contains(" vfat ");
            let esp = mi.lines().find(of_esp).unwrap();
            let line = at.map(|at| esp.replace(" /boot ", &format!(" {at} ")));
            t.file(
                "/proc/self/mountinfo",
                mi.replace(esp, &line.unwrap_or_default()),
            );
            if let Some(at) = at.filter(|at| *at != "/boot") {
                std::fs::rename(t.p("/boot"), t.p("/was")).unwrap();
                std::fs::create_dir_all(t.p("/boot")).unwrap();
                std::fs::rename(t.p("/was"), t.p(at)).unwrap();
            }
            if loader {
                started_from(&t, KDES_ESP);
            }
            let media = other.contains("mounted").then_some("/media/OTHER");
            if other.starts_with("beside") {
                extra_of(&t, "nvme0n1", media, [ESP, "vfat"], &files);
            } else if other != "none" {
                let mut img = mbr_disk(&files);
                img[446 + 4] = 0xef;
                data_disk(&t, "sdk", (8, 160), &img);
                mounted(&t, "970 1 8:161 / /media/OTHER rw - vfat /dev/sdk1 rw");
            }
            let what = format!("own at {at:?}, loader {loader}, other {other}");
            let v = match own_dump("KDE Linux", &t, &[]) {
                Ok(v) => v,
                Err(e) => {
                    assert!(
                        at.is_none() && e.contains("no ESP is mounted"),
                        "{what}: {e}"
                    );
                    continue;
                }
            };
            let own = |w: &String| w.starts_with("nvme0n1p1 ") || w.starts_with("nvme0n1p1: ");
            assert!(!warning_texts(&v).iter().any(own), "{what}: {v:?}");
            let disks = [("nvme0n1", "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            let p = problems(&v, &on, &args, &["--leave-out-disk", "sdk"]);
            assert!(!p.iter().any(|p| own(&p.text)), "{what}: {p:?}");
            let layout = Layout::from_json(v.clone()).unwrap();
            let notes = not_restored(&plan_on(&layout, &disks));
            let of: Vec<&str> = whats(&notes).into_iter().map(|(_, d)| d).collect();
            assert!(!of.contains(&"nvme0n1p1"), "{what}: {of:?}");
            // The other one beside it is, once the system's own is known.
            let known = at.is_some() || loader;
            if other == "beside" && known {
                assert_eq!(only_copies(&v, &on, &args, &[]).len(), 1, "{what}");
            }
        }
    }
    // A copy of it mounted in its place, which has KDE Linux's images too:
    // the backup has that one, and only the loader tells which is its own.
    for loader in [true, false] {
        let t = kdelinux::kdelinux_tree(true);
        let dev = extra_of(&t, "nvme0n1", None, [ESP, "vfat"], &files);
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let of_esp = |l: &&str| l.contains(" /boot ") && l.contains(" vfat ");
        let own = mi.lines().find(of_esp).unwrap();
        let copy = own.replace("nvme0n1p1", &dev).replace(" 259:1 ", " 259:3 ");
        assert_ne!(own, copy);
        t.file("/proc/self/mountinfo", mi.replace(own, &copy));
        if loader {
            started_from(&t, KDES_ESP);
        }
        let v = own_dump("KDE Linux", &t, &[]).unwrap();
        let esp = v.at(&["boot", "sysupdate", "kdelinux", "esp"]).unwrap();
        assert_eq!(esp.get_str("device"), Some(dev.as_str()));
        let disks = [("nvme0n1", "vdc")];
        let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
        let said = warned(&v, "nvme0n1p1 ").len();
        let n = usize::from(!loader);
        assert_eq!((p.len(), said), (n, n), "loader {loader}: {p:?}");
    }
    for (os, disk, t) in that_take_extra() {
        let v = dump_of_os(os, &t);
        let disks = [(disk, "vdc")];
        let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
        assert_eq!(p.len(), 0, "{os}: {p:?}");
        let notes = plan_on(&Layout::from_json(v).unwrap(), &disks);
        assert_eq!(whats(&not_restored(&notes)), [], "{os}");
    }
}

/// `--reformat` of a filesystem that no backup has, hidden or unmounted: the
/// disk holds what the dump found until it is formatted, so it is refused as
/// without the option, in the same words.  One that such a restore made there
/// is another type, and isn't.
#[test]
fn a_reformat_of_a_filesystem_in_no_backup_is_refused_all_the_same() {
    const OLD_AT_SRV: &str = "23 22 8:161 / /srv rw - TYPE /dev/sdk1 rw\n";
    let disks = [("sda", "vdc"), ("sdk", "vdd"), ("sdl", "vde")];
    let args = in_place(&disks);
    let types: [(&str, Vec<u8>, [&str; 2]); 3] = [
        ("ext4", ext4(0x33, "old"), ["xfs", "btrfs"]),
        ("xfs", xfs_of(1_765_000_000, 900), ["ext4", "btrfs"]),
        ("btrfs", btrfs_of(51234, 9000), ["ext4", "xfs"]),
    ];
    for (ty, fs, to) in types {
        for hidden in [true, false] {
            let t = machine("not-in-backup-reformat", "", "");
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
            data_disk(&t, "sdl", (8, 176), &mbr_disk(&ext4(0x44, "new")));
            let status = "/var/lib/dpkg/status";
            let mut all = std::fs::read_to_string(t.p(status)).unwrap_or_default();
            for (name, version) in [
                ("e2fsprogs", "1.47.2-3"),
                ("xfsprogs", "6.13.0-2"),
                ("btrfs-progs", "6.14-1"),
            ] {
                let _ = write!(
                    all,
                    "\nPackage: {name}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {version}\n"
                );
            }
            t.file(status, all);
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let f = sys.open_dev("/dev/sdk1").unwrap();
            let mut on_it = crate::probe::probe_all(&f).into_iter();
            let id = on_it.find(|x| x.kind == ty).unwrap().uuid.unwrap();
            let (opts, mounts) = if hidden {
                (
                    "defaults",
                    format!("{}{NEW}", OLD_AT_SRV.replace("TYPE", ty)),
                )
            } else {
                (
                    "noauto",
                    NEW.replace("/srv", "/new").replace("24 23", "24 22"),
                )
            };
            let fstab = format!("UUID={id} /srv {ty} {opts} 0 2\n");
            let v = hidden_dump(&t, &fstab, &mounts, &[]);
            let on = itself(&t, &disks);
            let plain = only_copies(&v, &on, &args, &[]);
            assert_eq!(plain.len(), 1, "{ty} {hidden}: {plain:?}");
            assert!(
                plain[0]
                    .text
                    .starts_with(&format!("sdk1: its {ty} \"old\" "))
            );
            for to in to {
                let what = format!("{ty} to {to}, hidden: {hidden}");
                let new = format!("/srv={to}");
                let more = ["--reformat", new.as_str()];
                let p = problems(&v, &on, &args, &more);
                assert_eq!(p.len(), 1, "{what}: {p:?}");
                assert_eq!(p[0].text, plain[0].text, "{what}");
                assert_eq!(
                    p[0].to_json().compact(),
                    plain[0].to_json().compact(),
                    "{what}"
                );
                let accept = [&more[..], &["--accept-empty", "sdk1"]].concat();
                assert_eq!(problems(&v, &on, &args, &accept).len(), 0, "{what}");
                let blank = rescue(&["vdc", "vdd", "vde"]);
                assert_eq!(only_copies(&v, &blank, &args, &more).len(), 0, "{what}");
            }
            // The note says what it was, not what it becomes.
            let all: Vec<&str> = args.iter().map(String::as_str).collect();
            let more = [
                "--reformat",
                &format!("/srv={}", to[0]),
                "--accept-empty",
                "sdk1",
            ];
            let (code, text) = load(&v, &on, &[&all[..], &more].concat());
            assert_eq!(code, EXIT_OK, "{ty} {hidden}: {text}");
            let said = format!("sdk1: WARNING: its {ty} \"old\" is made anew");
            assert!(text.contains(&said), "{ty} {hidden}: {text}");
            // Restored so before: the new type is what the target holds.
            if ty == "ext4" {
                let made = xfs_of(1_766_000_000, 900);
                std::fs::write(on.p("/dev/vdd1"), made).unwrap();
                let more = ["--reformat", "/srv=xfs"];
                assert_eq!(only_copies(&v, &on, &args, &more).len(), 0);
            }
        }
    }
}

/// KDE Linux's own ESP at /boot/efi, with another system's on the same disk
/// mounted before it: the boot loader's word on where it was started from
/// tells which is its own, so the dump has that one and not the other, which
/// it says comes back empty, and load refuses in place.
#[test]
fn kde_linuxs_esp_is_the_one_its_loader_was_started_from() {
    let files = fat_with(&[file("a.txt", "mine")]);
    let with = |at: &str, first: bool, started: &str| {
        let t = own_machine("KDE Linux");
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let of_esp = |l: &&str| l.contains(" /boot ") && l.contains(" vfat ");
        let esp = mi.lines().find(of_esp).unwrap();
        let moved = esp.replace(" /boot ", &format!(" {at} "));
        t.file("/proc/self/mountinfo", mi.replace(esp, &moved));
        if at != "/boot" {
            std::fs::rename(t.p("/boot"), t.p("/was")).unwrap();
            std::fs::create_dir_all(t.p("/boot")).unwrap();
            std::fs::rename(t.p("/was"), t.p(at)).unwrap();
        }
        extra_of(&t, "nvme0n1", Some("/media/OTHER"), [ESP, "vfat"], &files);
        if first {
            let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
            let last = mi.lines().next_back().unwrap().to_string();
            let rest = mi.replace(&format!("{last}\n"), "");
            t.file("/proc/self/mountinfo", format!("{last}\n{rest}"));
        }
        if !started.is_empty() {
            started_from(&t, started);
        }
        (own_dump("KDE Linux", &t, &[]).unwrap(), t)
    };
    let its = |v: &Value| {
        let esp = v.at(&["boot", "sysupdate", "kdelinux", "esp"]).unwrap();
        esp.get_str("device").unwrap().to_string()
    };
    for (at, first) in [
        ("/boot", false),
        ("/boot", true),
        ("/boot/efi", false),
        ("/boot/efi", true),
    ] {
        let (v, t) = with(at, first, KDES_ESP);
        assert_eq!(its(&v), "nvme0n1p1", "{at} {first}");
        let disks = [("nvme0n1", "vdc")];
        let (on, args) = (itself(&t, &disks), in_place(&disks));
        let p = only_copies(&v, &on, &args, &[]);
        let devs: Vec<&str> = p.iter().filter_map(|p| p.str_field("dev")).collect();
        assert_eq!(devs, ["nvme0n1p3"], "{at} {first}");
        // Without that word, or with one of no partition here, as ever: by
        // the place, then by the order.
        for started in ["", MINE] {
            let own = if at == "/boot/efi" && first {
                "nvme0n1p3"
            } else {
                "nvme0n1p1"
            };
            let nowhere = started.replace("5a5a5a5a", "00000000");
            assert_eq!(its(&with(at, first, &nowhere).0), own, "{at} {first}");
        }
    }
    // Of a system that the rescue stick opened the word is the stick's.
    let (_, t) = with("/boot/efi", true, KDES_ESP);
    let by = crate::sys::SourceChroot {
        altroot: "/mnt/bko-src".into(),
        ..Default::default()
    };
    let r = Box::new(FakeRunner::default());
    let sys = Sys::new(t.root(), r, true).with_source(Some(by));
    assert_eq!(crate::efi::loader_device_partuuid(&sys), None);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let own = crate::efi::loader_device_partuuid(&sys);
    assert_eq!(own.as_deref(), Some(KDES_ESP));
}

/// One in LUKS beside the tree, mounted or open alone, is refused by the
/// container that it is in: that is what a target shows, and load makes that
/// with the same UUID, so the text says that it can't tell.  Gone from the
/// target, or remade there with another UUID, nothing is refused.
#[test]
fn a_partition_in_luks_beside_an_own_tree_is_refused_by_its_container() {
    let header = |id: &str| crate::probe::luks::sample::luks2(id, "");
    let mut inside = vec![0u8; 64 * MIB];
    put(&mut inside, 0, &ext4(0x66, "mine"));
    for at in [Some("/media/mine"), None] {
        for (os, disk, t) in that_take_extra() {
            let dev = extra_of(&t, disk, None, [LINUX, ""], &header(ID));
            let dm = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
            mapped(&t, 40, ["mine", &dm, &dev], &inside);
            t.file(&format!("/sys/block/{disk}/{dev}/holders/dm-40"), "");
            if let Some(at) = at {
                mounted(
                    &t,
                    &format!("980 1 251:40 / {at} rw - ext4 /dev/mapper/mine rw"),
                );
            }
            let v = dump_of_os(os, &t);
            assert_eq!(dump_refused(&v), None, "{os}");
            let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
            let own = format!("the backup of {os} is its own tree, {tree}");
            if at.is_none() {
                let said = warned(&v, "dm-40");
                assert_eq!(said.len(), 1, "{os}: {said:?}");
                let todo = format!("; if it holds data, back it up another way ({own})");
                assert!(said[0].ends_with(&todo), "{os}: {said:?}");
            }
            let n = dev.trim_start_matches(disk).trim_start_matches('p');
            let disks = [(disk, "vdc")];
            let (on, args) = (itself(&t, &disks), in_place(&disks));
            let p = only_copies(&v, &on, &args, &[]);
            assert_eq!(p.len(), 1, "{os}: {p:?}");
            let but = match at {
                Some(at) => format!(
                    "{own}, so no backup of files has what is on it, though it was mounted at {at} when the dump was made"
                ),
                None => format!(
                    "it was mounted nowhere when the dump was made, and {own}, so no backup of files has what is on it"
                ),
            };
            assert_eq!(
                p[0].text,
                format!(
                    "dm-40: its ext4 \"mine\" is on /dev/vdc{n} right now, in LUKS (or one that a restore has made there since: it doesn't show which), but {but}: this may be its only copy, and the restore would erase it and make it anew, EMPTY; back it up another way (or copy off what it holds), then give --accept-empty dm-40 to restore onto /dev/vdc with it made anew empty"
                )
            );
            let why = if at.is_some() {
                "own_tree"
            } else {
                "unmounted"
            };
            assert_eq!(why_and_way(&p[0]), (why, None), "{os}");
            // (By the name it was opened under and its partition's too.)
            for (name, n) in [("dm-40", 0), ("mine", 0), (&dev, 0), ("yours", 2)] {
                let mut given = problems(&v, &on, &args, &["--accept-empty", name]);
                given.retain(|p| p.text.contains("--accept-empty"));
                assert_eq!(given.len(), n, "{os} {name}: {given:?}");
            }
            let blank = only_copies(&v, &rescue(&["vdc"]), &args, &[]);
            assert_eq!(blank.len(), 0, "{os}: {blank:?}");
            for now in [header(&ID.replace("5d1e", "5d1f")), ext4(0x66, "mine")] {
                std::fs::write(on.p(&format!("/dev/vdc{n}")), now).unwrap();
                assert_eq!(only_copies(&v, &on, &args, &[]).len(), 0, "{os}");
            }
        }
    }
    // The system's own partitions in LUKS are its tree.
    for (os, disk, t) in [
        (
            "KDE Linux",
            "nvme0n1",
            kdelinux::kdelinux_tree_with(true, true),
        ),
        ("Ubuntu Core", "vda", ubuntu_core::snapcore_tree(true)),
    ] {
        let v = dump_of_os(os, &t);
        assert_eq!(dump_refused(&v), None, "{os}");
        let disks = [(disk, "vdc")];
        let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
        assert_eq!(p.len(), 0, "{os}: {p:?}");
    }
    // Elsewhere one that is open but not mounted has its note, and where the dump
    // doesn't say which luksFormat made it, the plan can't tell and asks.
    let t = machine("not-in-backup-luks", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&header(ID)));
    let dm = format!("CRYPT-LUKS2-{}-mine", ID.replace('-', ""));
    mapped(&t, 40, ["mine", &dm, "sdk1"], &inside);
    let v = run(&t, true, FakeRunner::default());
    let said = warned(&v, "dm-40");
    assert!(
        said.len() == 1 && said[0].contains("if it holds data, mount it and dump"),
        "{said:?}"
    );
    let disks = [("sda", "vdc"), ("sdk", "vdd")];
    let p = only_copies(&v, &itself(&t, &disks), &in_place(&disks), &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
}

/// A FAT that has no volume ID can't be told on a target.  Where its place
/// can be read, nothing is asked; where it can't, it isn't known whether it is
/// there still, and it is refused like one that has an ID.
#[test]
fn a_fat_without_a_volume_id_is_asked_about_where_its_place_cannot_be_read() {
    let mut fs = fat::sample::fat32(131_072, 0x1234_5678, "MINE");
    // (The extended boot signature, by which there is one.)
    fs[66] = 0;
    let unread = |dev: &str, at: &str, disk: &str, why: &str, then: &str| {
        format!(
            "{dev}: {at} can't be read at byte 0 (Input/output error (os error 5)), so it isn't known whether its vfat \"MINE\" is still on {disk}; {why}, so no backup of files has what is on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; copy off what can still be read of {disk}, or restore onto another disk, or give --accept-empty {dev} to restore {then}"
        )
    };
    let nowhere = "it was mounted nowhere when the dump was made";
    let asked = |v: &Value, on: &Tree, disks: &[(&str, &str)], more: &[&str]| -> Vec<String> {
        let p = only_copies(v, on, &in_place(disks), more).into_iter();
        p.map(|p| p.text).collect()
    };
    let t = machine("not-in-backup-fat-id", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&fs));
    let v = run(&t, true, FakeRunner::default());
    let disks = [("sda", "vdc"), ("sdk", "vdd")];
    let on = itself(&t, &disks);
    assert_eq!(asked(&v, &on, &disks, &[]), Vec::<String>::new());
    crate::bytes::fail_read(&on.p("/dev/vdd1"), 0);
    let anew = "with it made anew empty";
    assert_eq!(
        asked(&v, &on, &disks, &[]),
        [unread("sdk1", "vdd1", "/dev/vdd", nowhere, anew)]
    );
    let accept = ["--accept-empty", "sdk1"];
    assert_eq!(asked(&v, &on, &disks, &accept), Vec::<String>::new());

    // Beside an own tree too.
    for (os, disk, t) in that_take_extra() {
        let dev = extra_of(&t, disk, None, [LINUX, ""], &fs);
        let n = dev.trim_start_matches(disk).trim_start_matches('p');
        let v = dump_of_os(os, &t);
        let (_, tree) = crate::load::unbacked::own_tree(&v).unwrap();
        let disks = [(disk, "vdc")];
        let on = itself(&t, &disks);
        assert_eq!(asked(&v, &on, &disks, &[]), Vec::<String>::new(), "{os}");
        crate::bytes::fail_read(&on.p(&format!("/dev/vdc{n}")), 0);
        let why = format!("{nowhere}, and the backup of {os} is its own tree, {tree}");
        let at = format!("vdc{n}");
        assert_eq!(
            asked(&v, &on, &disks, &[]),
            [unread(&dev, &at, "/dev/vdc", &why, anew)],
            "{os}"
        );
    }
}

/// `--only plan` says what the whole run would be refused for, and fails by it.
#[test]
fn only_plan_refuses_what_the_whole_run_would() {
    use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
    let t = machine("not-in-backup-only-plan", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&ext4(0x66, "mine")));
    let v = run(&t, true, FakeRunner::default());
    let disks = [("sda", "vdc"), ("sdk", "vdd")];
    let (on, args) = (itself(&t, &disks), in_place(&disks));
    let all = only_copies(&v, &on, &args, &[]);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(only_copies(&v, &on, &args, &["--only", "plan"]), all);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let plan = [&args[..], &["--only", "plan"]].concat();
    let (code, text) = load(&v, &on, &plan);
    assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
    for (t, more) in [
        (&on, &["--accept-empty", "sdk1"][..]),
        (&rescue(&["vdc", "vdd"]), &[]),
    ] {
        let (code, text) = load(&v, t, &[&plan[..], more].concat());
        assert_eq!(code, EXIT_OK, "{text}");
    }
}
