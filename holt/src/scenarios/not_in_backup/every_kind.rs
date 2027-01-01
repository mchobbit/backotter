// ---- a row for every kind of thing that a dump can record ----
//
// The user, 2026-12-28 ("Build it"): what a restore in place does with each kind that no
// backup has. A kind that is added without a row here fails these tests.

use super::*;
use crate::probe::{bcachefs, bfs, ext, f2fs, fat, geli, hammer2, luks, lvm, md, misc};
use crate::probe::{nilfs2, redoxfs, ufs, xfs};
use ProblemCode as Code;
use What::{Exempt, Gap, Refused, Stopped};

/// What a restore onto the same disks does with one that no backup has.
#[derive(Debug, Clone, Copy)]
enum What {
    /// It is refused until it is accepted: `only_copy`.
    Refused,
    /// Another problem stops it, on a blank disk too.
    Stopped(Code),
    /// It goes unasked, and rightly: why.
    Exempt(&'static str),
    /// It goes unasked, though something may be lost: what is known of that.
    Gap(&'static str),
}

const DISKS: [(&str, &str); 2] = [("sda", "vdc"), ("sdk", "vdd")];

/// Whether a restore of T, a machine with KIND on its disk sdk that nothing had
/// mounted, onto its own disks does WHAT.
fn does(kind: &str, t: &Tree, what: What) {
    let v = run(t, true, FakeRunner::default());
    let p = problems(&v, &itself(t, &DISKS), &in_place(&DISKS), &[]);
    // (The samples are of other sizes, and the rescue system here hasn't every mkfs.)
    let codes = p.iter().map(|p| p.code);
    let codes: Vec<Code> = codes
        .filter(|c| !matches!(c, Code::LayoutInconsistent | Code::ToolMissing))
        .collect();
    let same = match what {
        Refused => codes.contains(&Code::OnlyCopy),
        Stopped(by) => codes.contains(&by) && !codes.contains(&Code::OnlyCopy),
        Exempt(_) | Gap(_) => codes.is_empty(),
    };
    assert!(same, "{kind}: {what:?}, but {p:?}");
}

/// Debian with IMG on the one partition of its data disk sdk.
fn with(img: &[u8]) -> Tree {
    let t = machine("not-in-backup-every-kind", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(img));
    t
}

/// The words that follow each START, up to a quote, in the source file or files AT.
fn in_source(at: &str, start: &str) -> Vec<String> {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(at);
    let files = match std::fs::read_dir(&at) {
        Ok(dir) => dir.map(|f| f.unwrap().path()).collect(),
        Err(_) => vec![at],
    };
    let read = |f: &std::path::PathBuf| std::fs::read_to_string(f).unwrap();
    let text: String = files.iter().map(read).collect();
    let words = text.split(start).skip(1);
    let words: Vec<String> = words
        .map(|w| w.split('"').next().unwrap().to_string())
        .collect();
    assert!(!words.is_empty(), "{start}");
    words
}

/// The lists that the source files at AT put in a dump's `storage`: each `.set("X"` and
/// `.set_some("X"` of a `let storage = ...;`, and each `storage.put("X"`.
fn storage_lists(at: &str) -> Vec<String> {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(at);
    let text = std::fs::read_to_string(&at).unwrap();
    let text: String = text.split_whitespace().collect();
    let word = |from: &str| from.split('"').next().unwrap().to_string();
    let puts = text.split("storage.put(\"").skip(1);
    let mut all: Vec<String> = puts.map(word).collect();
    let text = text.replace("letmutstorage=", "letstorage=");
    for w in text.split("letstorage=").skip(1) {
        let mut depth = 0;
        for (i, c) in w.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ';' if depth == 0 => break,
                '.' if depth == 0 => {
                    let of = |start| w[i..].strip_prefix(start);
                    let of = of(".set(\"").or_else(|| of(".set_some(\""));
                    all.extend(of.map(word));
                }
                _ => (),
            }
        }
    }
    all
}

/// Each of KINDS has a row in ROWS.
fn all_there(kinds: &[String], rows: &[&str]) {
    for k in kinds {
        let row = rows.contains(&k.as_str());
        assert!(row, "{k}: a new kind; say here what a restore does with it");
    }
}

/// What can be on a device: each type that a prober has, and what none knows.
#[test]
fn each_type_of_content_has_a_row() {
    let ext = |compat, incompat| ext::sample::image(compat, incompat, 0, "x");
    let mut iso = vec![0u8; 1 << 20];
    iso[0x8000] = 1;
    iso[0x8001..0x8006].copy_from_slice(b"CD001");
    let pool = zfs::pack::vdev(64 * MIB, &pool("old", 9, 0, "sdk1"));
    let array = md::sample::v1(64 * MIB, 4096, "h:0", 1, 0, 0);
    let rows: Vec<(&str, Vec<u8>, What)> = vec![
        ("ext2", ext(0, 0), Refused),
        ("ext3", ext(4, 0), Refused),
        ("ext4", ext(4, 0x40), Refused),
        ("jbd", ext(0, 8), Stopped(Code::Unsupported)),
        ("xfs", xfs::sample::image("x"), Refused),
        (
            "xfs_external_log",
            xfs::sample::log_record(1),
            Exempt("it has no files, and load makes it with its XFS"),
        ),
        ("btrfs", btrfs_of(51234, 9000), Refused),
        ("f2fs", f2fs::sample::image("f", 0), Refused),
        ("bcachefs", bcachefs::sample::image("c", 0), Refused),
        (
            "bcache",
            bcachefs::sample::bcache(1),
            Stopped(Code::Unsupported),
        ),
        ("nilfs2", nilfs2::sample::image("n", 0), Refused),
        ("jfs", misc::sample::jfs(1, "j"), Refused),
        ("ufs", ufs::sample::image("u"), Stopped(Code::Unsupported)),
        (
            "hammer2",
            hammer2::sample::image(),
            Stopped(Code::Unsupported),
        ),
        (
            "befs",
            bfs::sample::image("Haiku"),
            Stopped(Code::Unsupported),
        ),
        (
            "redoxfs",
            redoxfs::sample::image(),
            Gap("load makes it anew where redoxfs-mkfs is, and neither asks nor warns"),
        ),
        (
            "erofs",
            misc::sample::erofs(16, 12, "e"),
            Stopped(Code::Unsupported),
        ),
        ("vfat", fat::sample::fat32(1 << 17, 1, "FAT"), Refused),
        ("ntfs", ntfs(), Refused),
        ("exfat", exfat(), Refused),
        ("iso9660", iso, Stopped(Code::Unsupported)),
        ("swap", misc::sample::swap(64, ""), Exempt("swap")),
        (
            "DM_verity_hash",
            misc::sample::verity_hash(),
            Stopped(Code::Unsupported),
        ),
        ("crypto_LUKS", luks::sample::luks2("5d1e", ""), Refused),
        // (Off FreeBSD: there it isn't tried here.)
        ("geli", geli::sample::guest(64 * MIB), Stopped(Code::Other)),
        (
            "LVM2_member",
            lvm::sample::pv_with(
                512,
                64 << 20,
                &lvm::sample::fitted(lvm::sample::METADATA, 131_072),
            ),
            Stopped(Code::LvUnread),
        ),
        ("zfs_member", pool, Stopped(Code::ZfsNotImported)),
        ("linux_raid_member", array, Refused),
    ];
    for (kind, img, what) in &rows {
        let found = crate::probe::probe_all(&crate::bytes::MemSource(img.clone()));
        assert_eq!(&found[0].kind, kind);
        does(kind, &with(img), *what);
    }
    // (ext.rs has no such line: its four are all that its prober tells apart.)
    let names: Vec<&str> = rows.iter().map(|(k, ..)| *k).collect();
    all_there(&in_source("probe", "kind: \""), &names);
    // What no prober knows, by udev's name, and what has none.
    let named = with(&vec![0x5a; 4 * MIB]);
    does(
        "no name",
        &named,
        Exempt("nothing says that it holds anything; a note at most"),
    );
    named.file("/run/udev/data/b8:161", "E:ID_FS_TYPE=BitLocker\n");
    does("BitLocker", &named, Refused);
}

/// What an ext4 can be on: each kind of device of a dump, and a pool's parts, which
/// have tests of their own.
#[test]
fn each_kind_of_device_has_a_row() {
    let uuid = "5d1e0000-0000-4000-8000-00000000abcd";
    let bare = uuid.replace('-', "");
    let mut inside = vec![0u8; 64 * MIB];
    put(&mut inside, 0, &ext4(0x66, "mine"));
    let new = || machine("not-in-backup-every-kind", "", "");
    let disk = new();
    disk.disk("sdk", "8:160", &inside, 512);
    let lv = new();
    lvm_disk(&lv, &[("share", 16, ext4(0x44, "share"))]);
    let member = md::sample::v1(64 * MIB, 4096, "nas:0", 1, 0, 0);
    let (whole, parts) = (with(&member), with(&member));
    array(&whole, "1.2", &["sdk1"], &inside);
    let table = mbr_disk(&ext4(0x66, "mine"));
    array(&parts, "1.2", &["sdk1"], &table);
    parts.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &table);
    // The other device-mapper devices, by what their UUID says that they are.
    let over = |id: &str, below: &[u8]| {
        let t = with(below);
        mapped(&t, 40, ["mine", id, "sdk1"], &inside);
        t
    };
    let raw = vec![0u8; 64 * MIB];
    let luks = over(
        &format!("CRYPT-LUKS2-{bare}-mine"),
        &luks::sample::luks2(uuid, ""),
    );
    let other = Stopped(Code::Other);
    for (kind, t, what) in [
        ("disk", disk, Refused),
        ("partition of a disk", with(&ext4(0x66, "mine")), Refused),
        ("lvm", lv, Refused),
        ("md", whole, Refused),
        ("partition of an md array", parts, Refused),
        ("crypt", luks, Refused),
        ("crypt, plain", over("CRYPT-PLAIN-mine", &raw), other),
        ("verity", over("CRYPT-VERITY-mine", &raw), other),
        ("multipath", over("mpath-3600", &raw), other),
        ("partition", over("part1-mpath-3600", &raw), other),
        ("integrity", over("INTEGRITY-mine", &raw), other),
        ("unknown", over("", &raw), other),
        ("other", over("DMRAID-mine", &raw), other),
    ] {
        does(kind, &t, what);
    }
    let dm = [
        "lvm",
        "crypt",
        "verity",
        "multipath",
        "partition",
        "integrity",
    ];
    all_there(&in_source("report.rs", "o.put(\"target\", \""), &dm);

    // Where the dump lists devices, or what is on them. One that is new may have a kind
    // that isn't above.  Many are there only sometimes: so those of a dump made here, of
    // each recorded machine, and what the source has.
    let v = run(&new(), true, FakeRunner::default());
    let dumps = recorded()
        .into_iter()
        .map(|n| super::super::corpus_dump(&n));
    let mut lists: Vec<String> = Vec::new();
    for v in std::iter::once(v).chain(dumps) {
        let storage = v.get("storage").and_then(Value::as_object).unwrap();
        lists.extend(storage.iter().map(|(k, _)| k.clone()));
    }
    for (at, one) in [
        ("report.rs", "dmcrypt"),
        ("other/dfly.rs", "disks"),
        ("other/freebsd.rs", "glabels"),
        ("other/haiku.rs", "disks"),
        ("other/illumos.rs", "vfstab"),
        ("other/labelled.rs", "softraid_volumes"),
        ("other/offline.rs", "disks"),
    ] {
        let its = storage_lists(at);
        assert!(its.iter().any(|k| k == one), "{at}: {its:?}");
        lists.extend(its);
    }
    let known = [
        // Above.
        "disks",
        "md_arrays",
        "dm_devices",
        "lvm",
        // zfs_sets.rs (volumes and datasets), pools.rs; partly.rs (subvolumes).
        "zfs",
        "btrfs",
        // Not on a disk of their own: a file in a filesystem, which counts by that; and
        // memory, or a CD or a floppy, which load writes nothing to.
        "loop_devices",
        "other_devices",
        // No device: how those are used, or belong together.
        "topology",
        "xfs_external_logs",
        "mounts",
        "physical_root",
        "backup_sources",
        "swaps",
        "fstab",
        "crypttab",
        "mdadm_conf",
        "covered_by_recorded",
        "vfstab",
        "dmcrypt",
        // Names of what is in `disks`, and headers of the LUKS containers above.
        "glabels",
        "luks_headers",
        // Which LVs are Qubes' own, of those in `lvm`; and the kernel's time zone.
        "qubes",
        "sys_tz_minuteswest",
        // OpenBSD's own RAID and encrypted volumes, which aren't tried here.
        "softraid_volumes",
    ];
    all_there(&lists, &known);
}
