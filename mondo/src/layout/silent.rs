//! Never silent: whatever is removed from a backup or damaged in it, the
//! result is a refusal, the same layout, or an open point that names each
//! value that changed.  docs/design/mondo-testing.md, "Never silent".

use super::gather::{Backup, fixture};
use super::judge::{
    Blocks, Change, Gap, LVM_HINT, PACKAGE_DB, Said, changes, in_sectors_of, judge, mute, named,
    says, value,
};
use super::logfile::{self, Log};
use super::testing::{all_open, at, told};
use super::{
    Answers, Bad, Found, Names, Note, Small, Stop, facts, homes, make, model, names, refs,
};
use crate::entry::show;
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A kind of value whose change a note may tell of: the note must have the new
/// value, and not be there without the damage.
const NOTED: [(&str, &str); 1] = [
    // The note says that nothing has it.  A wrong one costs the first start
    // half a minute; the file comes back as it is in any case.
    ("/boot/initramfs/resume", "not_found"),
];

/// An open point that has another path tells of the change: how the source was
/// changed and which, the kind of value, and the codes, one of which must be there.
const TOLD: [(&str, &str, &[&str]); 15] = [
    (
        "missing file boot/efi/EFI/*/shimx64.efi",
        ESP_FILES,
        &["efi_shim", "efi_fallback"],
    ),
    // With shim there it is `efi_grub`, which has the path.
    (
        "missing file boot/efi/EFI/*/grubx64.efi",
        ESP_FILES,
        &["efi_fallback"],
    ),
    ("missing files ", BY_HAND[0], NOT_THERE),
    ("missing files ", BY_HAND[1], NOT_THERE),
    ("missing log", BY_HAND[0], NOT_THERE),
    ("unreadable log", BY_HAND[0], NOT_THERE),
    ("damaged log", BY_HAND[0], NOT_THERE),
    ("damaged log", BY_HAND[1], NOT_THERE),
    // Under another name.
    ("damaged log", "/storage/backup_sources/*/subvol", NOT_THERE),
    (
        "damaged file etc/fstab",
        "/storage/backup_sources/*/subvol",
        &["subvolume_differs"],
    ),
    // The mount of that one itself.
    ("damaged log", MOUNTS, NOT_THERE),
    // With another type it is none of the btrfs's: `load` doesn't mount it, and the point
    // names the place.
    ("damaged log", "/storage/mounts/*/fstype", &["not_mounted"]),
    // What fstab has is mounted there too, if the log doesn't show it.
    (
        "damaged file etc/fstab",
        "/storage/backup_sources/*",
        &["fstab_differs"],
    ),
    // A place that a damaged fstab doesn't have any more is one by hand.
    ("damaged file etc/fstab", BY_HAND[0], &["fstab_differs"]),
    ("damaged file etc/fstab", BY_HAND[1], &["fstab_differs"]),
];
/// What a layout has only for a subvolume that was mounted by hand, so that `load`
/// mounts it too: if that one isn't made, the list of those that are says it, and if
/// it has no files, that it stays empty.
const BY_HAND: [&str; 2] = ["/storage/backup_sources", "/storage/mounts/*/root"];
const NOT_THERE: &[&str] = &["btrfs_lost", "mount_empty"];

/// Where nobody could notice: how the source was changed, the source, the kind
/// of value, and why.
///
/// `missing`: a file that many systems don't have, and that isn't in the
/// restored system either, so the layout is right about it.  `damaged`: the
/// source is the only one that has the value, and what it says after the damage
/// is as good as what it said before.  `unreadable`: that it can't be read is
/// told in any case, only not what became of this value.
const QUIET: [(&str, &str, &str); 44] = [
    (
        "missing file etc/initramfs-tools/conf.d/resume",
        "/boot/initramfs/resume",
        "a system without the file is no odd one, and the restored one has none either",
    ),
    (
        "missing file etc/default/grub.d/",
        "/boot/grub/default_grub/GRUB_DISTRIBUTOR",
        "a system without the file is no odd one, and the restored one has none either",
    ),
    ("missing file var/lib/dpkg/status", PACKAGE_DB, NO_LIST),
    ("missing file usr/lib/sysimage/rpm", PACKAGE_DB, NO_LIST),
    (ESP_EXTRA[0], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[1], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[2], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[3], ESP_FILES, NOT_NEEDED),
    (ESP_EXTRA[4], ESP_FILES, NOT_NEEDED),
    (
        "missing file boot/efi/EFI/ubuntu/grub/",
        ESP_FILES,
        GRUB_ON_ESP,
    ),
    (
        "missing files boot/efi/EFI/ubuntu/grub",
        ESP_FILES,
        GRUB_ON_ESP,
    ),
    (
        "missing file boot/efi/EFI/",
        "/boot/esps/*/contents/files/*/same_as",
        "the other file, that it was a copy of, is the missing one",
    ),
    (
        "unreadable file boot/efi/EFI/",
        "/boot/esps/*/contents/files/*/same_as",
        "it is a copy of a third one too, and that is named now",
    ),
    (
        "damaged file boot/grub/grubenv",
        GRUB_ENV,
        "the restored system has the file as it is, and by that GRUB looks for no such block",
    ),
    (
        "missing file boot/grub/grubenv",
        GRUB_ENV,
        "GRUB looks for that block only where grubenv says so, and the restored system has \
         none either",
    ),
    (
        "damaged file etc/hostname",
        "/host/hostname",
        "another name; the restored file has it too",
    ),
    (
        "damaged file etc/default/grub",
        "/boot/grub/default_grub/GRUB_DISTRIBUTOR",
        "another text; the restored file has it too",
    ),
    (
        "damaged file boot/grub/grub.cfg",
        "/boot/grub/grub_cfg/lang",
        "another language for GRUB's menu, and nothing else",
    ),
    (
        "damaged log",
        MOUNTS,
        "a second place of a file system, with no files below it in the backup.  `load` mounts \
         by fstab, and nothing is written there",
    ),
    (
        "damaged file etc/default/grub",
        MAY_BE_LOST,
        "a system without the line is no odd one, the restored file has none either, and `load` \
         asks for it only about an encrypted disk, which no layout has: other sources say that \
         there was none",
    ),
    // Only if that is so: `excused`.
    (
        "damaged record tmp/mountlist.txt",
        VOLUME_UUID,
        "another UUID of a volume that fstab and the command line have by its name, and not one \
         that GRUB looks for: nothing does",
    ),
    (
        "damaged file usr/lib/os-release",
        "/os/version_codename",
        "another word; the restored file has it too",
    ),
    (
        "damaged file usr/lib/os-release",
        "/os/version_id",
        "another number after the dot; the restored file has it too",
    ),
    (
        "damaged log",
        "/storage/disks/*/partitions/*/content/free_blocks",
        DF_FREE,
    ),
    (
        "damaged log",
        "/storage/disks/*/partitions/*/content/reserved_blocks",
        DF_KEPT,
    ),
    (
        "damaged log",
        "/storage/dm_devices/*/content/free_blocks",
        DF_FREE,
    ),
    (
        "damaged log",
        "/storage/dm_devices/*/content/reserved_blocks",
        DF_KEPT,
    ),
    (
        "damaged log",
        "/storage/mounts/*/options",
        "the options in force; every word may be one",
    ),
    (
        "damaged log",
        "/storage/disks/*/partition_table/disk_guid",
        "another GUID: the backup has it nowhere else",
    ),
    // Only if that is so: `excused`.
    (
        "damaged log",
        SWAPS,
        "a swap in memory: the system makes it itself when it starts, and `load` makes none",
    ),
    (LVM_FILE, "/storage/lvm/volume_groups/*/id", LVM_ID),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/id",
        LVM_ID,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/creation_host",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/creation_time",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/creation_host",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/logical_volumes/*/creation_time",
        LVM_MADE,
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/max_pv",
        "another limit that the group keeps to",
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/max_lv",
        "another limit that the group keeps to: one with more volumes is refused",
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/seqno",
        "how often the group was changed; LVM counts on from any number",
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/metadata_copies",
        "on how many of its disks LVM keeps the group's records; with a number too high, on all",
    ),
    (
        LVM_FILE,
        "/storage/lvm/volume_groups/*/physical_volumes/*/dev_size_bytes",
        "less than 1 KiB; the volume gets the size of its partition",
    ),
    (
        LVM_FILE,
        LVM_HINT,
        "a hint that LVM itself doesn't go by: `device` is by the id",
    ),
    ("missing file etc/lvm/backup/", LVM_HINT, LVM_OLD_NAME),
    ("unreadable file etc/lvm/backup/", LVM_HINT, LVM_OLD_NAME),
];
const NO_LIST: &str = "`load` asks it only of a list of packages, and no layout has one";
const GRUB_ENV: &str = "/storage/disks/*/partitions/*/content/grub_env_block";
const SWAPS: &str = "/storage/swaps/*";
const VOLUME_UUID: &str = "/storage/dm_devices/*/content/uuid";
/// One that is as good as before when it is lost from a damaged file.
const MAY_BE_LOST: &str = "/boot/grub/default_grub/GRUB_ENABLE_CRYPTODISK";
const ESP_FILES: &str = "/boot/esps/*/contents/files/*";
/// Neither the shim nor the GRUB of the system's own directory: those are told of.
const ESP_EXTRA: [&str; 5] = [
    // For firmware without an entry: shim again, and what it starts.
    "missing file boot/efi/EFI/BOOT/",
    // Only for the keys of a machine's owner, and to make lost entries again.
    "missing file boot/efi/EFI/*/mmx64.efi",
    "missing file boot/efi/EFI/*/fbx64.efi",
    // The entry's name.
    "missing file boot/efi/EFI/*/BOOTX64.CSV",
    // Red Hat's second name for its shimx64.efi, which the entry has.
    "missing file boot/efi/EFI/*/shim.efi",
];
const NOT_NEEDED: &str = "it doesn't come back, and the entry that is made starts without it";
const DF_FREE: &str = "`df`'s numbers still go together: no more than the device has, and the \
                       percentage is right.  `load` goes by it only for a smaller disk";
const DF_KEPT: &str = "the same, and it is no more than a tenth of the file system: `much_kept` \
                       tells of more";
const LVM_FILE: &str = "damaged file etc/lvm/backup/";
const GRUB_ON_ESP: &str = "only elementary OS has all of GRUB there, in the directory named after \
                           Ubuntu; `load` installs it again, in /boot/grub, and that one starts";
const MOUNTS: &str = "/storage/mounts/*";
const LVM_OLD_NAME: &str = "a hint that LVM itself doesn't go by.  Of a system whose disk was \
                            made on another machine the file has the name it had there";
const LVM_ID: &str = "another id in LVM's own form; no other record has it";
const LVM_MADE: &str = "who made it and when, which only `lvs` shows";

/// The entries of `NOTED`, `TOLD` and `QUIET` that some run needed.
type Used = BTreeSet<(&'static str, &'static str)>;

/// Whether SOURCE begins as PATTERN, where a `*` is any directory's name.
fn begins(source: &str, pattern: &str) -> bool {
    let Some((start, end)) = pattern.split_once('*') else {
        return source.starts_with(pattern);
    };
    let below = source
        .strip_prefix(start)
        .and_then(|s| s.find('/').map(|i| &s[i..]));
    below.is_some_and(|s| s.starts_with(end))
}

/// Whether something in B looks for the file system with the UUID U.
fn looked_up(b: &Backup, u: &Value) -> bool {
    let all = refs::uuids(&facts::read(b));
    all.iter().any(|(_, o)| u.as_str() == Some(o))
}

/// Why the change C in B's layout may stay unnamed, if there is an entry for it.
fn excused(
    b: &Backup,
    c: &Change,
    new: &Said,
    sources: &[&str],
) -> Option<(&'static str, &'static str)> {
    let some = |v: &Option<Value>| v.as_ref().is_some_and(|v| !v.is_null());
    let noted = NOTED.iter().find(|(kind, code)| {
        let mut notes = new.notes.iter().filter(|n| n.0 == *code);
        let says = |v: &Value| notes.any(|n| says(&n.1, v, kind));
        c.kind == *kind && some(&c.new) && c.new.as_ref().is_some_and(says)
    });
    let told = TOLD.iter().find(|(source, kind, codes)| {
        let from = sources.iter().any(|s| begins(s, source));
        from && c.kind == *kind && new.open.iter().any(|o| codes.contains(&&o.0[..]))
    });
    let told = told.map(|(source, kind, _)| (*source, *kind));
    let quiet = QUIET.iter().find(|(source, kind, _)| {
        let from = sources.iter().any(|s| begins(s, source));
        // What is lost isn't another value: only what was altered can be as
        // good as before.
        let altered = some(&c.old) && some(&c.new);
        let fine = altered || source.starts_with("missing ") || *kind == MAY_BE_LOST;
        // With files below it `not_mounted` is there: refs.rs has the tests.
        let fine = fine || *kind == MOUNTS && c.old.is_none();
        let used = || c.old.as_ref().is_some_and(|u| looked_up(b, u));
        // It can be gone, or another number.
        let zram = |v: &Value| v.get_str("file").is_some_and(|f| f.contains("/zram"));
        let zram = [&c.old, &c.new].into_iter().flatten().all(zram);
        let fine = fine || *kind == SWAPS || *kind == GRUB_ENV;
        let sure = *kind != VOLUME_UUID || !used();
        let sure = sure && (*kind != SWAPS || zram);
        from && c.kind == *kind && fine && sure
    });
    let quiet = quiet.map(|(source, kind, _)| (*source, *kind));
    let noted = noted.map(|(kind, code)| (*code, *kind));
    noted.or(told).or(quiet)
}

/// Everything V's page says of what isn't sure, a sentence for each point and
/// each note.
fn sentences(v: &Value) -> BTreeSet<String> {
    let text = |o: &Value, k| o.get_str(k).unwrap().to_string();
    let open = v.arr_at(&["mondo", "open"]).iter();
    let open = open.map(|o| format!("{}: {}", text(o, "what"), text(o, "why")));
    let notes = v.arr_at(&["mondo", "notes"]).iter();
    open.chain(notes.map(|n| text(n, "text"))).collect()
}

/// What a page calls SOURCE, one of `sources` without its first word: a file
/// by its last name.
fn name_on_page(source: &str) -> &str {
    match source {
        "log mounts" => "list of mounts",
        "log cmdline" => "kernel command line",
        "log swaps" => "list of swaps",
        "log mdstat" => "list of md arrays",
        "log partitions" => "/proc/partitions",
        "log df_inodes" => "df -i",
        "log fdisk" => "list of partition tables",
        _ => source.rsplit(['/', ' ']).next().unwrap(),
    }
}

/// Why a plain machine is refused when something of it is missing or can't be
/// read.  No other reason is true of it: nothing of it is encrypted or on RAID,
/// and it is none of another system's.
const REASONS: [&str; 7] = [
    "arch",
    "loader",
    "needs_answer",
    "not_understood",
    "os_unknown",
    "partial_backup",
    "unreadable",
];

/// The one encrypted device of a plain machine, there `dm-0`.  Without the list
/// of mounts it may be the system's.
const STICK: &str = "/dev/mapper/luks-7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31";

/// What is wrong with the refusal S of a plain machine with SOURCES gone or
/// unreadable.  After damage in one, anything can be true.
fn wrong_reason(s: &Stop, sources: &[&str]) -> Option<String> {
    let why = &s.why;
    let mounts = |s: &&str| s.ends_with(" log mounts");
    let named = [STICK, "/dev/dm-0 "]
        .iter()
        .any(|d| why.text.starts_with(d));
    let stick = why.code == "luks" && named && sources.iter().any(mounts);
    // Nothing is left there that would say that nothing was encrypted.
    let lists = |s: &&str| mounts(s) || s.ends_with(" log");
    let crypttab = |s: &&str| s.ends_with(" etc/crypttab");
    let unsure = why.code == "luks" && why.text.contains("GRUB_ENABLE_CRYPTODISK=y in ");
    let unsure = unsure && sources.iter().any(lists) && sources.iter().any(crypttab);
    // Files where fstab has a disk that nothing else has: that they were on none only
    // the list of mounts says.
    let whose = why.code == "reference" && why.text.contains("without the log's list of mounts");
    let whose = whose && sources.iter().any(lists);
    // Where a logical partition lies nothing else says.
    let tables = |s: &&str| s.ends_with(" log fdisk") || s.ends_with(" log");
    let logical = why.code == "needs_log" && why.text.contains(" has logical partitions.");
    let logical = logical && sources.iter().any(tables);
    if stick || unsure || whose || sources.iter().any(|s| s.starts_with("damaged ")) {
        return None;
    }
    if !logical && !REASONS.contains(&why.code) {
        return Some(format!("refused as {}: {}", why.code, why.text));
    }
    let [one] = sources else { return None };
    let one = one.strip_prefix("unreadable ")?;
    let named = why.text.contains(name_on_page(one));
    (!named).then(|| format!("the refusal doesn't name it: {}", why.text))
}

/// What is gone though no value of a layout shows it: where the undamaged run says so, each
/// one must.  A code, and words of its text.
const UNSEEN: [(&str, &str); 1] = [("btrfs_lost", "in the top level itself")];

const NO_LOG_SAYS: &str = "more was left out when the backup was made isn't known without";

/// How a run with SOURCES changed went against GOOD, the undamaged one: what
/// is wrong with it.
fn faults(
    b: &Backup,
    run: &Result<Value, Stop>,
    good: &Value,
    sources: &[&str],
    used: &mut Used,
) -> Vec<String> {
    let v = match run {
        Err(s) if [make::USAGE, "self_check"].contains(&s.why.code) => {
            return vec![format!("{}: {}", s.why.code, s.why.text)];
        }
        Err(s) => return wrong_reason(s, sources).into_iter().collect(),
        Ok(v) => v,
    };
    let before = Said::of(good);
    let now = Said::of(v);
    let mut out = mute(v);
    // What the undamaged run warns of is still so, as long as the value it is
    // about is there; and one without a path is about none that could go.
    for (code, text, paths) in &before.open {
        // What isn't in the backup isn't written into the wrong file system.
        let mut dirs = sources
            .iter()
            .filter_map(|s| s.strip_prefix("missing files "));
        let of_files = ["not_mounted", "mount_missing"].contains(&&code[..]);
        if of_files && dirs.any(|d| text.contains(&format!("/{d}"))) {
            continue;
        }
        // That it was made from a list of files only the log says, and the note says that.
        let unknown = |n: &&(String, String)| n.0 == "left_out" && n.1.contains(NO_LOG_SAYS);
        if code == "part_saved" && now.notes.iter().any(|n| unknown(&n)) {
            continue;
        }
        let here = |p: &String| {
            let same = value(v, p).is_some() && value(v, p) == value(good, p);
            same && !named(&now, p, None, "")
        };
        let still = now.open.iter().any(|p| p.0 == *code);
        if !still && (paths.is_empty() || paths.iter().any(here)) {
            out.push(format!("the open point {code} is gone"));
        }
    }
    for (code, words) in UNSEEN {
        let says = |s: &Said| {
            s.open
                .iter()
                .any(|(c, t, _)| c == code && t.contains(words))
        };
        if says(&before) && !says(&now) {
            out.push(format!("{code} doesn't say any more: {words}"));
        }
    }
    let new = now.new_to(&before);
    // One that can't be read is named, whatever it would have changed.
    let unreadable = sources.iter().filter_map(|s| s.strip_prefix("unreadable "));
    let old = sentences(good);
    let all = sentences(v);
    let texts: Vec<&String> = all.difference(&old).collect();
    for s in unreadable {
        if !texts.iter().any(|t| t.contains(name_on_page(s))) {
            out.push(format!("nothing names the unreadable {s}"));
        }
    }
    let mut good = good.clone();
    in_sectors_of(v, &mut good);
    let all = changes(v, &good);
    let blocks = Blocks::of(v, &all);
    for c in all {
        if named(&new, &c.path, c.new.as_ref(), &c.kind) {
            continue;
        }
        // Another number only since the block size is a guess now.
        let by = blocks.explain(&c);
        if by.is_some_and(|code| new.open.iter().any(|o| o.0 == code)) {
            continue;
        }
        if let Some(e) = excused(b, &c, &new, sources) {
            used.insert(e);
            continue;
        }
        let word = |v: &Option<Value>| {
            let t = v.as_ref().map_or("-".into(), Value::compact);
            t.chars().take(70).collect::<String>()
        };
        let how = match (&c.old, &c.new) {
            (_, None) => "gone",
            (None, _) => "new",
            _ => "changed",
        };
        let (old, new) = (word(&c.old), word(&c.new));
        out.push(format!("{} ({}) {how}|{old} -> {new}", c.kind, c.of));
    }
    out
}

fn unreadable() -> Bad {
    Bad::Unreadable {
        what: "it".into(),
        why: "damaged by a test".into(),
    }
}

const SECTIONS: [&str; 9] = [
    "mounts",
    "cmdline",
    "swaps",
    "mdstat",
    "partitions",
    "df",
    "df_inodes",
    "fdisk",
    "remarks",
];

/// Whether the layout looks for NAME itself.  All others only count as files
/// below a directory, or not at all: for them their directory will do.
fn looked_for(name: &str) -> bool {
    let of_kernel = ["vmlinuz-", "config-", "System.map-"];
    let kernel = name.strip_prefix("boot/");
    // elementary OS has all of GRUB on the ESP, 330 files.
    let of_grub = name.contains("/grub/") && ![".cfg", ".efi"].iter().any(|e| name.ends_with(e));
    names::small(name).is_some()
        || names::esp(name).is_some() && !of_grub
        || names::THERE.contains(&name)
        || kernel.is_some_and(|k| of_kernel.iter().any(|o| k.starts_with(o)))
        || name.contains("lib/modules/")
        || homes::mark(name).is_some()
        || homes::fscrypt(name).is_some()
}

/// Every source that `gather` reads for B, `missing` and, where it is read,
/// `unreadable`.  A field that is new in `Backup`, `Log` or `Names` must get
/// its place here before this compiles.  EACH: every file by itself.
fn sources(b: &Backup, each: bool) -> Vec<String> {
    let Backup {
        serial: _,
        made: _,
        records,
        log,
        names:
            Names {
                kept,
                below,
                bigs,
                sets,
                big_bytes,
            },
        files,
        loaders,
        dirs,
        notes,
    } = b;
    let Log {
        mounts: _,
        cmdline: _,
        swaps: _,
        mdstat: _,
        partitions: _,
        df: _,
        df_inodes: _,
        fdisk: _,
        include: _,
        own_list: _,
        exclude: _,
        left_out: _,
        excluded: _,
        // Only `check` and `unpack` want these.
        sockets: _,
    } = log;
    assert!(notes.is_empty());
    // They go with their directory.
    assert!(bigs.keys().all(|d| below.contains_key(d)));
    // Without a file list there is no layout: `gather::count`.
    let mut dirs_of = sets.keys().flatten().chain(big_bytes.keys());
    assert!(dirs_of.all(|d| below.contains_key(d)));
    let mut read = files.keys().chain(loaders.keys());
    assert!(read.all(|n| kept.contains_key(n) && looked_for(n)));

    let mut all = BTreeSet::new();
    let mut add = |what: &str, both: bool| {
        all.insert(format!("missing {what}"));
        if both {
            all.insert(format!("unreadable {what}"));
        }
    };
    for what in ["serial", "made"] {
        add(what, false);
    }
    add("log", true);
    for s in SECTIONS {
        add(&format!("log {s}"), s != "remarks");
    }
    for n in records.keys() {
        add(&format!("record {n}"), true);
    }
    for n in kept.keys() {
        if each || looked_for(n) {
            let read = files.contains_key(n) || loaders.contains_key(n);
            add(&format!("file {n}"), read);
        }
        if let Some((dir, _)) = n.rsplit_once('/').filter(|_| !looked_for(n)) {
            add(&format!("files {dir}"), false);
        }
    }
    for n in below.keys().chain(dirs) {
        add(&format!("files {n}"), false);
    }
    // There, but not to be read, where the machine itself had none.
    let mut all: Vec<String> = all.into_iter().collect();
    let more = names::SMALL.iter().filter(|n| !kept.contains_key(**n));
    all.extend(more.map(|n| format!("unreadable file {n}")));
    all
}

/// B without SOURCE, one of `sources`.
pub(super) fn without(b: &mut Backup, source: &str) {
    let (how, what) = source.split_once(' ').unwrap();
    let (of, name) = what.split_once(' ').unwrap_or((what, ""));
    let missing = how == "missing";
    let small = || {
        if missing {
            Small::Absent
        } else {
            Small::Unreadable("damaged by a test".into())
        }
    };
    let section = || {
        if missing {
            Found::Absent
        } else {
            Found::Bad(unreadable())
        }
    };
    match (of, name) {
        ("serial", _) => b.serial = None,
        ("made", _) => b.made = None,
        ("record", n) => drop(b.records.insert(n.into(), small())),
        ("log", "") => {
            b.log = Log::default();
            // As `gather` does it.
            b.notes.push(Note {
                code: "no_log",
                text: "Mondo's log can't be read".into(),
            });
        }
        ("log", "mounts") => b.log.mounts = section(),
        ("log", "cmdline") => b.log.cmdline = section(),
        ("log", "swaps") => b.log.swaps = section(),
        ("log", "mdstat") => b.log.mdstat = section(),
        ("log", "partitions") => b.log.partitions = section(),
        ("log", "df") => b.log.df = section(),
        ("log", "df_inodes") => b.log.df_inodes = section(),
        ("log", "fdisk") => b.log.fdisk = section(),
        ("log", "remarks") => {
            (b.log.include, b.log.own_list) = (None, None);
            (b.log.exclude, b.log.left_out) = (None, None);
            b.log.excluded.clear();
        }
        ("file", n) if !missing => {
            b.names.kept.entry(n.into()).or_insert(Some(1));
            if names::small(n).is_some() {
                b.files.insert(n.into(), small());
            }
            b.loaders.remove(n);
        }
        ("file", n) => forget(b, n),
        ("files", dir) => {
            let under = format!("{dir}/");
            let own = |n: &str| dir.is_empty() || n == dir || n.starts_with(&under);
            let all: Vec<_> = b.names.kept.keys().filter(|n| own(n)).cloned().collect();
            for n in all {
                forget(b, &n);
            }
            let counts = b.names.below.iter_mut();
            counts.filter(|(d, _)| own(d)).for_each(|(_, n)| *n = 0);
            b.names.bigs.retain(|d, _| !own(d));
        }
        _ => panic!("{source}"),
    }
}

/// The file NAME isn't in B's lists.
fn forget(b: &mut Backup, name: &str) {
    if b.names.kept.remove(name).is_none() {
        return;
    }
    b.files.remove(name);
    b.loaders.remove(name);
    b.dirs.remove(name);
    // `gather` looks what a name on the ESP is that has none below it.
    if let Some((up, _)) = name.rsplit_once('/').filter(|(up, _)| up.contains("/EFI/")) {
        let below = format!("{up}/");
        if !b.names.kept.keys().any(|k| k.starts_with(&below)) {
            b.dirs.insert(up.into());
        }
    }
    let mut dir = name;
    loop {
        dir = dir.rsplit_once('/').map_or("", |(up, _)| up);
        if let Some(n) = b.names.below.get_mut(dir) {
            *n = n.saturating_sub(1);
            return;
        }
        if dir.is_empty() {
            return;
        }
    }
}

fn made_of(b: &Backup) -> Result<Value, Stop> {
    made_with(b, &[])
}

/// With the answers SET, as `--set` has them.
fn made_with(b: &Backup, set: &[&str]) -> Result<Value, Stop> {
    make::make(&facts::read(b), &Answers::parse(set).unwrap())
}

/// What went wrong, and how often; which entries of `QUIET` were needed; how
/// many runs there were.
#[derive(Default)]
struct Tally {
    /// The answers that each run has.
    set: Set,
    wrong: BTreeMap<String, (usize, String)>,
    used: Used,
    runs: usize,
}

type Set = &'static [&'static str];

impl Tally {
    fn with(set: Set) -> Self {
        Self {
            set,
            ..Self::default()
        }
    }

    /// One run of B, with SOURCES changed.  HOW says more of it, if there is
    /// more.
    fn run(&mut self, b: &Backup, good: &Value, sources: &[&str], how: impl Fn() -> String) {
        self.runs += 1;
        for f in faults(b, &made_with(b, self.set), good, sources, &mut self.used) {
            let (what, example) = f.split_once('|').unwrap_or((&f, ""));
            let text = format!("{}: {what}", sources.join(" + "));
            let example = || format!("{example}{}", how());
            let e = self.wrong.entry(text).or_insert_with(|| (0, example()));
            e.0 += 1;
        }
    }

    /// T, of the machine NAME, too.
    fn add(&mut self, name: &str, t: Self) {
        let wrong = t.wrong.into_iter();
        self.wrong
            .extend(wrong.map(|(k, n)| (format!("{name}: {k}"), n)));
        self.used.extend(t.used);
        self.runs += t.runs;
    }

    /// There must have been runs, and nothing wrong.
    fn end(&self, name: &str) {
        assert!(self.runs > 50, "{name}: {} runs", self.runs);
        assert!(self.wrong.is_empty(), "{name}: {:#?}", self.wrong);
    }
}

/// Every source gone and unreadable, by itself.
fn one_gone(b: &Backup, set: Set, each: bool) -> Tally {
    let good = made_with(b, set).unwrap();
    let mut t = Tally::with(set);
    for s in sources(b, each) {
        let mut c = b.clone();
        without(&mut c, &s);
        t.run(&c, &good, &[&s], String::new);
    }
    t
}

/// Whether A, a source gone, takes with it what B is about.
fn undoes(a: &str, b: &str) -> bool {
    let what = |s: &str| s.split_once(' ').map(|(_, what)| what.to_string());
    let below = a.strip_prefix("missing files ");
    let file = b.strip_prefix("unreadable file ");
    let in_it = |d: &str| file.is_some_and(|f| f.starts_with(&format!("{d}/")));
    let of_log = what(a).as_deref() == Some("log") && b.contains(" log ");
    what(a) == what(b) || below.is_some_and(in_it) || of_log
}

/// Every STEP-th pair of sources gone or unreadable.
fn two_gone(b: &Backup, set: Set, step: usize) -> Tally {
    let good = made_with(b, set).unwrap();
    let all = sources(b, false);
    let mut t = Tally::with(set);
    let mut n = 0;
    for (i, one) in all.iter().enumerate() {
        let mut first = b.clone();
        without(&mut first, one);
        for other in all[..i]
            .iter()
            .filter(|o| !undoes(o, one) && !undoes(one, o))
        {
            n += 1;
            if n % step == 0 {
                let mut c = first.clone();
                without(&mut c, other);
                t.run(&c, &good, &[one, other], String::new);
            }
        }
    }
    t
}

/// The first line in which TEXT and BAD aren't the same.
fn first_change(text: &[u8], bad: &[u8]) -> String {
    let line = |t: &[u8], n| {
        let l = t.split(|&b| b == b'\n').nth(n);
        l.map_or("the end".into(), show)
    };
    let mut n = 0;
    let (mut a, mut b) = (text.split(|&b| b == b'\n'), bad.split(|&b| b == b'\n'));
    while let (Some(a), Some(b)) = (a.next(), b.next()) {
        if a != b {
            break;
        }
        n += 1;
    }
    format!(" (line {}: {} -> {})", n + 1, line(text, n), line(bad, n))
}

/// TEXT with one digit altered by one bit, of the lines whose numbers go into the layout:
/// in a log those of `mount`, `df`, `df -i` and fdisk about a device, in LVM's file the
/// group's own.  Of a whole log `damaged` tries only 250 bits.
fn wrong_digits(text: &[u8], mut f: impl FnMut(Vec<u8>)) {
    let own = [
        "/dev/",
        "seqno =",
        "max_lv =",
        "metadata_copies =",
        "dev_size =",
    ];
    let mut at = 0;
    for line in text.split_inclusive(|&b| b == b'\n') {
        let words = line.trim_ascii_start();
        if own.iter().any(|w| words.starts_with(w.as_bytes())) {
            for (i, bit) in (0..line.len()).flat_map(|i| (0..4).map(move |bit| (i, bit))) {
                let digit = line[i] ^ 1 << bit;
                if line[i].is_ascii_digit() && digit.is_ascii_digit() {
                    let mut t = text.to_vec();
                    t[at + i] = digit;
                    f(t);
                }
            }
        }
        at += line.len();
    }
}

/// Every STEP-th way to damage each source of B whose name has ONLY in it; LOG is
/// its log, whole.
fn damaged(b: &Backup, set: Set, log: Option<Vec<u8>>, step: usize, only: &str) -> Tally {
    let good = made_with(b, set).unwrap();
    let small = |m: &BTreeMap<String, Small>, of: &str| -> Vec<(String, Vec<u8>)> {
        let bytes = m.iter().filter_map(|(n, s)| match s {
            Small::Bytes(b) => Some((format!("damaged {of} {n}"), b.clone())),
            _ => None,
        });
        bytes.collect()
    };
    let mut all = small(&b.records, "record");
    all.extend(small(&b.files, "file"));
    all.extend(log.map(|l| ("damaged log".into(), l)));
    all.retain(|(source, _)| source.contains(only));
    let (mut t, mut n) = (Tally::with(set), 0);
    for (source, text) in all {
        let mut one = |bad: Vec<u8>| {
            n += 1;
            if n % step != 0 {
                return;
            }
            let how = first_change(&text, &bad);
            let mut c = b.clone();
            let mut words = source.splitn(3, ' ').skip(1);
            let (of, name) = (words.next().unwrap(), words.next().unwrap_or(""));
            match of {
                "record" => drop(c.records.insert(name.into(), Small::Bytes(bad))),
                "file" => drop(c.files.insert(name.into(), Small::Bytes(bad))),
                _ => c.log = logfile::read(&mut bad.as_slice()).unwrap_or_default(),
            }
            t.run(&c, &good, &[&source], || how.clone());
        };
        fixture::damaged(&text, &mut one);
        if source == "damaged log" || source.starts_with(LVM_FILE) {
            wrong_digits(&text, one);
        }
    }
    t
}

/// Two guests whose log and fstab have much of a btrfs.
const WITH_SUBVOLUMES: [&str; 2] = ["debian13-sv", "fedora44"];

/// Every bit of what the log and fstab of the guest NAME say of subvolumes, or one of
/// STEP: `damaged` hits few of them.
fn subvolume_bits(name: &str, step: usize) -> Tally {
    let (b, log) = (fixture::load(name), fixture::log(name));
    let good = made_of(&b).unwrap();
    let Small::Bytes(fstab) = b.files["etc/fstab"].clone() else {
        panic!("{name}")
    };
    let (mut t, mut n) = (Tally::default(), 0);
    for (source, text) in [("damaged log", log), ("damaged file etc/fstab", fstab)] {
        let lines = String::from_utf8_lossy(&text).into_owned();
        let mut bits = Vec::new();
        for (i, _) in lines.match_indices("subvol") {
            let line = lines[i..].split([')', ' ', '\n']).next().unwrap();
            bits.extend(i * 8..(i + line.len()) * 8);
        }
        assert!(bits.len() > 200, "{name}: {source}");
        for bit in bits {
            n += 1;
            if n % step != 0 {
                continue;
            }
            let mut bad = text.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            let how = first_change(&text, &bad);
            let mut c = b.clone();
            if source == "damaged log" {
                c.log = logfile::read(&mut bad.as_slice()).unwrap();
            } else {
                c.files.insert("etc/fstab".into(), Small::Bytes(bad));
            }
            t.run(&c, &good, &[source], || how.clone());
        }
    }
    t
}

#[test]
fn each_bit_of_a_subvolumes_name_and_id_counts() {
    for name in WITH_SUBVOLUMES {
        subvolume_bits(name, 5).end(name);
    }
}

type Section = fn(&mut Log) -> &mut Found<Vec<u8>>;

/// That there was another device only the log's list of disks shows.
#[test]
fn each_bit_of_another_devices_line_counts() {
    let mut all = others().into_iter();
    let (name, b, _) = all.find(|o| o.0 == TWO_DEVICES).unwrap();
    let good = made_of(&b).unwrap();
    let mut t = Tally::default();
    let sections: [Section; 2] = [|l| &mut l.fdisk, |l| &mut l.partitions];
    for of in sections {
        let Found::Here(text) = of(&mut b.clone().log).clone() else {
            panic!("{name}");
        };
        let start = text.windows(3).position(|w| w == b"vdc").unwrap();
        for bit in start * 8..text.len() * 8 {
            let mut bad = text.clone();
            bad[bit / 8] ^= 1 << (bit % 8);
            let how = first_change(&text, &bad);
            let mut c = b.clone();
            *of(&mut c.log) = Found::Here(bad);
            t.run(&c, &good, &["damaged log"], || how.clone());
        }
    }
    t.end(name);
}

/// That something was on top of a place either list shows by itself, and both have to be wrong
/// before nothing is said of it.
#[test]
fn each_bit_of_what_was_on_top_counts() {
    for [name, guest, at, mount, df] in ON_TOP {
        let b = on_top(guest, at, mount, df);
        let good = made_of(&b).unwrap();
        let told = |v: &Value| {
            let mut all = v.arr_at(&["mondo", "open"]).iter();
            let was = format!("{at} was ");
            all.any(|o| o.get_str("what").is_some_and(|w| w.starts_with(&was)))
        };
        assert!(told(&good), "{name}");
        let mut t = Tally::default();
        let sections: [(Section, &str); 2] = [(|l| &mut l.mounts, mount), (|l| &mut l.df, df)];
        for (of, line) in sections {
            let Found::Here(text) = of(&mut b.clone().log).clone() else {
                panic!("{name}");
            };
            let start = text.len() - line.len();
            for bit in start * 8..text.len() * 8 {
                let mut bad = text.clone();
                bad[bit / 8] ^= 1 << (bit % 8);
                let how = first_change(&text, &bad);
                let mut c = b.clone();
                *of(&mut c.log) = Found::Here(bad);
                t.run(&c, &good, &["damaged log"], || how.clone());
                let still = made_of(&c).as_ref().map_or(true, told);
                assert!(still, "{name}{how}");
            }
        }
        t.end(name);
    }
}

/// Adds TEXT to the file or record NAME of each of ALL that has it.
fn add_to(all: [&mut BTreeMap<String, Small>; 2], name: &str, text: &str) {
    for m in all {
        if let Some(Small::Bytes(b)) = m.get_mut(name) {
            b.extend(text.as_bytes());
        }
    }
}

fn add_lines(section: &mut Found<Vec<u8>>, text: &str) {
    if let Found::Here(t) = section {
        t.extend(text.as_bytes());
    }
}

fn swap_text(m: &mut BTreeMap<String, Small>, name: &str, from: &str, to: &str) {
    let Some(Small::Bytes(b)) = m.get_mut(name) else {
        panic!("{name}");
    };
    let text = String::from_utf8(b.clone()).unwrap();
    assert!(text.contains(from), "{name}: {from}");
    *b = text.replace(from, to).into();
}

/// The UUID of deb's `/`.
const ROOT: &str = "UUID=5dac49a0-9320-405a-8aea-f90d880a43b0";

/// A deb whose `/` is on a btrfs: what fstab has as its options, what `mount` lists
/// after the common ones, and what the kernel was told.
fn on_btrfs(listed: &str, shown: &str, flags: &str) -> Backup {
    let mut b = fixture::load("deb");
    let line = format!("{ROOT} /               ext4    errors=remount-ro");
    everywhere(&mut b, &line, &format!("{ROOT} / btrfs {listed}"));
    everywhere(&mut b, "/dev/vda3 / ext4", "/dev/vda3 / btrfs");
    let mount = format!("/dev/vda3 on / type btrfs (rw,relatime,space_cache=v2,{shown})");
    let old = "/dev/vda3 on / type ext4 (rw,relatime,errors=remount-ro)";
    everywhere(&mut b, old, &mount);
    // df has the size of the device, and `df -i` nothing.
    let df = "/dev/vda3      ext4         13453016 1932948  10814892  16% /";
    let new = "/dev/vda3      btrfs        13775872 1932948  10814892  16% /";
    everywhere(&mut b, df, new);
    let inodes = "/dev/vda3      861568 42053 819515    5% /";
    everywhere(&mut b, inodes, "/dev/vda3           0     0      0     - /");
    if !flags.is_empty() {
        let root = format!("root={ROOT} ro");
        everywhere(&mut b, &root, &format!("{root} rootflags={flags}"));
    }
    b
}

/// B's btrfs at AT too, with FILES there, by fstab if LISTED isn't empty.
fn also_at(b: &mut Backup, at: &str, listed: &str, shown: &str, files: u64) {
    if !listed.is_empty() {
        let line = format!("{ROOT} {at} btrfs {listed} 0 0\n");
        add_to([&mut b.files, &mut b.records], "etc/fstab", &line);
        // Mindi has a row for each line of fstab with the device, and all are doubled.
        let row = format!("/dev/vda3 {at} btrfs 13775872 {}\n", &ROOT[5..]);
        let own = [&mut b.records, &mut BTreeMap::new()];
        add_to(own, "tmp/mountlist.txt", &row);
    }
    let mount = format!("/dev/vda3 on {at} type btrfs (rw,relatime,space_cache=v2,{shown})\n");
    add_lines(&mut b.log.mounts, &mount);
    let row = format!("/dev/vda3 btrfs 13775872 1932948 10814892 16% {at}\n");
    add_lines(&mut b.log.df, &row);
    b.names.below.insert(at[1..].into(), files);
}

/// What is mounted on top of a place that fstab has: a guest, the place, and the lines that
/// `mount` and `df` have of it.  On the place itself, and above it.
const ON_TOP: [[&str; 5]; 2] = [
    [
        "a stick on top of /boot",
        "deb",
        "/boot",
        "/dev/vdd1 on /boot type xfs (rw,relatime)\n",
        "/dev/vdd1 xfs 4046560 1000 4045560 1% /boot\n",
    ],
    [
        "a tmpfs above the ESP",
        "ubuefi",
        "/boot/efi",
        "tmpfs on /boot type tmpfs (rw,relatime)\n",
        "tmpfs tmpfs 4046560 24 4046536 1% /boot\n",
    ],
];

/// The GUEST with the lines MOUNT and DF of what is on top of AT.
fn on_top(guest: &str, at: &str, mount: &str, df: &str) -> Backup {
    let mut b = fixture::load(guest);
    add_lines(&mut b.log.mounts, mount);
    // `df -a` has what is hidden without numbers, and `df -i` not at all.
    for section in [&mut b.log.df, &mut b.log.df_inodes] {
        let Found::Here(text) = section else {
            panic!("{guest}");
        };
        let old = String::from_utf8(text.clone()).unwrap();
        let lines = old.split_inclusive('\n');
        let rest = lines
            .filter(|l| !l.ends_with(&format!("% {at}\n")) && !l.ends_with(&format!("- {at}\n")));
        *text = rest.collect::<String>().into();
    }
    add_lines(&mut b.log.df, &format!("/dev/vda1 - - - - - {at}\n{df}"));
    b
}

/// Machines with what the three don't have, and their open points: those
/// without a path, and lines of fstab for what isn't made.
#[allow(clippy::too_many_lines)]
fn others() -> Vec<(&'static str, Backup, &'static [&'static str])> {
    let mut all = Vec::new();

    let mut b = fixture::load("deb");
    let mount = "/home/.ecryptfs/ann/.Private on /home/ann type ecryptfs (rw,nosuid)\n\
                 /home/bob/.vault on /home/bob/Vault type fuse.gocryptfs (rw,nosuid)\n";
    add_lines(&mut b.log.mounts, mount);
    for n in ["home/.ecryptfs/ann", "home/bob/.vault/gocryptfs.conf"] {
        b.names.kept.insert(n.into(), Some(1));
    }
    all.push((
        "encrypted homes",
        b,
        &["ext_features", "encrypted_home"][..],
    ));

    // Opened by hand, for the ISOs: the backup has nothing of it.
    let mut b = fixture::load("ubuefi");
    let name = STICK;
    let mount = format!("{name} on /mnt/work type ext4 (rw,relatime)\n");
    everywhere(
        &mut b,
        "/dev/vdb on /mnt/work type ext4 (rw,relatime)\n",
        &mount,
    );
    add_device(&mut b, name, "dm-0", 12_566_528);
    all.push(("an encrypted stick", b, &["ext_features", "efi_entry"]));

    let mut b = fixture::load("deb");
    swap_text(&mut b.files, "usr/lib/os-release", "\"12\"", "\"13\"");
    all.push(("unproven", b, &["ext_features", "system_unproven"]));

    let mut b = fixture::load("rlvm");
    let cfg = "tmp/mondorestore.cfg";
    swap_text(&mut b.records, cfg, "xattr TRUE", "xattr FALSE");
    all.push(("no labels", b, &["xfs_features", "no_labels"]));

    let mut b = fixture::load("deb");
    let id = "5dac49a0-9320-405a-8aea-000000000001";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to(
        [files, records],
        "etc/fstab",
        &format!(
            "UUID={id} /srv ext4 defaults 0 2\nLABEL=usb /mnt/usb ext4 noauto,nofail 0 0\n\
             nas:/x /mnt/nas nfs defaults 0 0\n"
        ),
    );
    let row = format!("/dev/vdc1 /srv ext4 4193280 {id}\n");
    add_to(
        [&mut b.records, &mut BTreeMap::new()],
        "tmp/mountlist.txt",
        &row,
    );
    add_lines(
        &mut b.log.mounts,
        "/dev/vdc1 on /srv type ext4 (rw,relatime)\n",
    );
    add_lines(
        &mut b.log.partitions,
        " 254       32    4194304 vdc\n 254       33    4193280 vdc1\n",
    );
    add_lines(
        &mut b.log.fdisk,
        "Disk /dev/vdc: 4 GiB, 4294967296 bytes, 8388608 sectors\n\
         Units: sectors of 1 * 512 = 512 bytes\n\
         Sector size (logical/physical): 512 bytes / 512 bytes\n\
         I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
         Disklabel type: dos\nDisk identifier: 0x6fbfc5dc\n\n\
         Device     Boot Start     End Sectors Size Id Type\n\
         /dev/vdc1        2048 8388607 8386560   4G 83 Linux\n\n",
    );
    all.push(("a disk not made", b, &["disk_left_out", "ext_features"]));

    // As elementary OS and Mageia write it on every machine.
    let mut b = fixture::load("ubuefi");
    let grub = "\nGRUB_ENABLE_CRYPTODISK=y\n";
    let own = [&mut b.files, &mut BTreeMap::new()];
    add_to(own, "etc/default/grub", grub);
    let open = &["ext_features", "efi_entry"];
    all.push(("a GRUB that may open disks", b, open));

    // Linux Mint has a file of its own over Ubuntu's.
    let mut b = fixture::load("ubuefi");
    let mint = "#! /bin/sh\nset -e\n\nGRUB_DISTRIBUTOR=\"Mint\"\n";
    add_file(&mut b, "etc/default/grub.d/50_linuxmint.cfg", mint);
    all.push(("a file over GRUB's settings", b, open));

    // A share, and `mount --bind` by fstab, each with files.
    let mut b = fixture::load("deb");
    let lines = "nas:/x /mnt/nas nfs defaults 0 0\n/srv/marks /export none bind 0 0\n";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to([files, records], "etc/fstab", lines);
    let mounts = "nas:/x on /mnt/nas type nfs4 (rw)\n/dev/vda3 on /export type ext4 (rw)\n";
    add_lines(&mut b.log.mounts, mounts);
    let row = "nas:/x nfs4 4046560 24 3820440 1% /mnt/nas\n";
    add_lines(&mut b.log.df, row);
    for (dir, files) in [("mnt/nas", 12), ("export", 5000)] {
        b.names.below.insert(dir.into(), files);
    }
    let open = &["ext_features", "not_mounted", "not_mounted"];
    all.push(("a share and a second place", b, open));

    // What is hidden has no numbers in the log.
    let open: [&[&str]; 2] = [
        &["ext_features", "ext_inodes", "not_mounted", "not_known"],
        &[
            "ext_features",
            "fat_bits",
            "not_mounted",
            "efi_entry",
            "not_known",
        ],
    ];
    for ([name, guest, at, mount, df], open) in ON_TOP.into_iter().zip(open) {
        all.push((name, on_top(guest, at, mount, df), open));
    }

    let mut b = fixture::load("rlvm");
    let id = "UUID=ed2eba30-f65c-4d0c-a038-a32055e08142 ";
    let link = "/dev/disk/by-id/dm-name-rl_rocky10--lvm-root ";
    for m in [&mut b.files, &mut b.records] {
        swap_text(m, "etc/fstab", id, link);
    }
    all.push(("a volume by its link", b, &["xfs_features"]));

    // It was attached, and not mounted.
    let mut b = fixture::load("deb");
    let line = "UUID=5dac49a0-9320-405a-8aea-000000000002 /mnt/usb ext4 noauto 0 0\n";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to([files, records], "etc/fstab", line);
    b.names.below.insert("mnt/usb".into(), 40);
    let open = &["ext_features", "mount_missing"];
    all.push(("files where a disk would be", b, open));

    let shown = "subvolid=256,subvol=/@rootfs";
    let mut b = on_btrfs("subvol=@rootfs", shown, "subvol=@rootfs");
    also_at(
        &mut b,
        "/home",
        "subvol=@home",
        "subvolid=257,subvol=/@home",
        40,
    );
    also_at(&mut b, "/srv/x", "", "subvolid=300,subvol=/@x", 12);
    let open = &[
        "ext_features",
        "btrfs_default",
        "btrfs_features",
        "btrfs_lost",
        "system_unproven",
    ];
    all.push(("a btrfs and more by hand", b, open));

    // It had two devices of one size, or may have had, and the type of the other says nothing.
    let mut b = on_btrfs("subvol=@rootfs", shown, "subvol=@rootfs");
    let size = 13_775_872;
    let row = format!(" 254       32   14680064 vdc\n 254       33   {size} vdc1\n");
    add_lines(&mut b.log.partitions, &row);
    let end = 2047 + size * 2;
    let table = format!(
        "Disk /dev/vdc: 14 GiB, 15032385536 bytes, 29360128 sectors\n\
         Units: sectors of 1 * 512 = 512 bytes\n\
         Sector size (logical/physical): 512 bytes / 512 bytes\n\
         I/O size (minimum/optimal): 512 bytes / 512 bytes\n\
         Disklabel type: dos\nDisk identifier: 0x6fbfc5dc\n\n\
         Device     Boot Start      End  Sectors  Size Id Type\n\
         /dev/vdc1        2048 {end} {} 13.1G  7 HPFS/NTFS/exFAT\n\n",
        size * 2
    );
    add_lines(&mut b.log.fdisk, &table);
    all.push((TWO_DEVICES, b, TWO_OPEN));

    // No name in fstab, and `/boot` on it (deb's own is `/data` here), with a block of GRUB's own.
    let mut b = on_btrfs("defaults", shown, "");
    everywhere(&mut b, " /boot ", " /data ");
    everywhere(&mut b, "% /boot\n", "% /data\n");
    everywhere(&mut b, "vda1  *       2048", "vda1          2048");
    everywhere(&mut b, "vda3       6000640", "vda3  *    6000640");
    b.names.below.insert("data".into(), 0);
    let env = "# GRUB Environment Block\nenv_block=512+1\n";
    add_file(&mut b, "boot/grub/grubenv", env);
    let open = &[
        "ext_features",
        "btrfs_default",
        "btrfs_features",
        "btrfs_lost",
        "grub_env",
        "mount_empty",
        "system_unproven",
    ];
    all.push(("a btrfs by its default subvolume", b, open));
    all
}

/// What B is made of, by its LOG and its names, is LIST and not everything.
fn made_only_of(b: &mut Backup, log: &[u8], list: &str) -> Vec<u8> {
    let log = String::from_utf8(log.into()).unwrap();
    let line = "include_paths = '/'\n";
    assert!(log.contains(line));
    let log = log.replace(line, &format!("include_paths = '|{list}'\n"));
    b.log = logfile::read(&mut log.as_bytes()).unwrap();
    let kept = |n: &String| n.contains('/') || list.split('|').any(|l| l[1..] == *n);
    b.names.kept.retain(|n, _| kept(n));
    log.into()
}

/// Backups of less than the whole system, with their logs and their open points.
fn partial() -> Vec<(&'static str, Backup, Vec<u8>, &'static [&'static str])> {
    // It has all that `refuse` asks for.
    let mut some = fixture::load("devuan6");
    let list = "/bin|/boot|/etc|/lib|/lib64|/sbin|/usr|/var";
    let some_log = made_only_of(&mut some, &fixture::log("devuan6"), list);
    // By `-J`: the names are those of everything, so nothing but the log tells.
    let mut listed = fixture::load("deb");
    let log = String::from_utf8(fixture::log("deb")).unwrap();
    let lines = log.split_inclusive('\n').map(|l| {
        if l.contains("include_paths = ") {
            "DBG1: [Main] libmondo-devices.c->mr_make_devlist_from_pathlist#2111: include_paths \
             is now '/root/files'\nDBG1: [Main] libmondo-filelist.c->mondo_makefilelist#1544: \
             Using the user-specified filelist - /root/files - instead of calculating one\n"
        } else if l.contains("Excluding paths") {
            ""
        } else {
            l
        }
    });
    let listed_log: String = lines.collect();
    listed.log = logfile::read(&mut listed_log.as_bytes()).unwrap();
    vec![
        (
            "some directories alone",
            some,
            some_log,
            &["ext_features", "part_saved"],
        ),
        (
            "a list of files",
            listed,
            listed_log.into(),
            &["ext_features", "part_saved"],
        ),
    ]
}

/// Machines of which no file says what they are: the user's answers, and then
/// the open points.
fn answered() -> Vec<(&'static str, Backup, Set, &'static [&'static str])> {
    let nameless = |name: &str| {
        let mut b = fixture::load(name);
        without(&mut b, "missing file usr/lib/os-release");
        without(&mut b, "missing file etc/os-release");
        b
    };
    vec![
        (
            "deb by its user's word",
            nameless("deb"),
            &["os=debian:12"],
            &[
                "ext_features",
                "os_answered",
                "not_known",
                "system_unproven",
            ],
        ),
        (
            "rlvm by its user's word",
            nameless("rlvm"),
            &["os=rocky:10"],
            &["xfs_features", "os_answered", "system_unproven"],
        ),
    ]
}

/// FROM becomes TO in everything B says of the machine.
fn everywhere(b: &mut Backup, from: &str, to: &str) {
    let new = |t: &mut Vec<u8>| {
        if let Ok(old) = std::str::from_utf8(t) {
            *t = old.replace(from, to).into();
        }
    };
    for s in b.records.values_mut().chain(b.files.values_mut()) {
        if let Small::Bytes(t) = s {
            new(t);
        }
    }
    let log = &mut b.log;
    for s in [
        &mut log.mounts,
        &mut log.cmdline,
        &mut log.swaps,
        &mut log.mdstat,
        &mut log.partitions,
        &mut log.df,
        &mut log.df_inodes,
        &mut log.fdisk,
    ] {
        if let Found::Here(t) = s {
            new(t);
        }
    }
}

/// The file NAME of the last set, with TEXT.
fn add_file(b: &mut Backup, name: &str, text: &str) {
    b.names.kept.insert(name.into(), Some(1));
    if names::small(name).is_some() {
        b.files.insert(name.into(), Small::Bytes(text.into()));
    }
}

/// What fdisk and the kernel have of the device NAME without partitions, the
/// `dm-0` or `md0` NODE, and those after it.
fn add_device(b: &mut Backup, name: &str, node: &str, kib: u64) {
    let bytes = kib << 10;
    let text = format!(
        "Disk {name}: 1 GiB, {bytes} bytes, {} sectors\nUnits: sectors of 1 * 512 = 512 bytes\n\
         Sector size (logical/physical): 512 bytes / 512 bytes\n\
         I/O size (minimum/optimal): 512 bytes / 512 bytes\n\n",
        bytes / 512
    );
    add_lines(&mut b.log.fdisk, &text);
    let row = format!(" 254        9 {kib:10} {node}\n");
    add_lines(&mut b.log.partitions, &row);
}

/// Machines that no layout can be made of, and the code of the refusal.  All
/// sizes and places are as if nothing were special about them: no other check
/// is to stand in for the one that is missing.
#[allow(clippy::too_many_lines)]
fn refused() -> Vec<(&'static str, Backup, &'static str)> {
    let mut all = Vec::new();
    let crypttab = |b: &mut Backup, name: &str| {
        let line = format!("{name} UUID=7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31 none luks\n");
        add_file(b, "etc/crypttab", &line);
    };

    // LVM on LUKS: as Red Hat's installer names it, as Debian's, and by a
    // name that says nothing.
    for (what, name, words) in [
        (
            "LVM on luks-...",
            "luks-7e3f36a4-1c17-4e29-9d53-a1ee94a4ba31",
            true,
        ),
        ("LVM on vda3_crypt", "vda3_crypt", false),
        ("LVM on disk-a", "disk-a", false),
        ("LVM on the mountlist's vda3", "luks-x", false),
    ] {
        let mut b = fixture::load("rlvm");
        let mapped = format!("/dev/mapper/{name}");
        let table = b.log.fdisk.clone();
        let mountlist = b.records["tmp/mountlist.txt"].clone();
        everywhere(&mut b, "/dev/vda3", &mapped);
        b.log.fdisk = table;
        if what.contains("mountlist") {
            // As a review had it, though Mindi doesn't write it so.
            b.records.insert("tmp/mountlist.txt".into(), mountlist);
        }
        let devices = "etc/lvm/devices/system.devices";
        swap_text(&mut b.files, devices, "IDTYPE=devname", "IDTYPE=crypt_uuid");
        everywhere(&mut b, "dm-1", "dm-2");
        everywhere(&mut b, "dm-0", "dm-1");
        crypttab(&mut b, name);
        add_device(&mut b, &mapped, "dm-0", 15_725_568);
        if words {
            let word = format!("rd.luks.uuid={name} rd.lvm.lv=");
            everywhere(&mut b, "rd.lvm.lv=", &word);
        }
        all.push((what, b, "luks"));
    }

    for (what, name) in [
        ("/ on vda3_crypt", "/dev/mapper/vda3_crypt"),
        ("/ on secret", "/dev/mapper/secret"),
    ] {
        let mut b = fixture::load("deb");
        let table = b.log.fdisk.clone();
        everywhere(&mut b, "/dev/vda3", name);
        everywhere(&mut b, "UUID=5dac49a0-9320-405a-8aea-f90d880a43b0", name);
        b.log.fdisk = table;
        crypttab(&mut b, name.strip_prefix("/dev/mapper/").unwrap());
        add_device(&mut b, name, "dm-0", 13_775_872);
        all.push((what, b, "luks"));
    }

    // Everything but the ESP is encrypted, and GRUB opens it.
    let mut b = fixture::load("ubuefi");
    let (name, id) = ("/dev/mapper/cr_a", "29c1c826-d4e3-460d-bc21-c0c1df419ae1");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", name);
    everywhere(&mut b, "/dev/disk/by-uuid/29c1", "UUID=29c1");
    b.log.fdisk = table;
    crypttab(&mut b, "cr_a");
    add_device(&mut b, name, "dm-0", 15_993_856);
    let search = format!("search --no-floppy --fs-uuid --set=root {id}");
    let open = format!("cryptomount -u 7e3f36a41c174e299d53a1ee94a4ba31\n{search}");
    everywhere(&mut b, &search, &open);
    add_to(
        [&mut b.files, &mut BTreeMap::new()],
        "etc/default/grub",
        "\nGRUB_ENABLE_CRYPTODISK=y\n",
    );
    add_file(&mut b, "etc/cryptsetup-keys.d/cr_a.key", "");
    all.push(("/boot on LUKS", b, "luks"));

    let mut b = fixture::load("deb");
    let (name, id) = (
        "/dev/mapper/cryptswap",
        "UUID=652d9ab8-3955-4d1b-9641-56440532510d",
    );
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", "/dev/dm-0");
    swap_text(
        &mut b.records,
        "tmp/mountlist.txt",
        "/dev/dm-0 swap swap 1999868 652d9ab8-3955-4d1b-9641-56440532510d",
        "/dev/mapper/cryptswap swap swap 1999868 ",
    );
    everywhere(&mut b, id, name);
    b.log.fdisk = table;
    crypttab(&mut b, "cryptswap");
    add_device(&mut b, name, "dm-0", 1_999_872);
    all.push(("swap on LUKS", b, "luks"));

    // Opened at login, so fstab hasn't got it.
    let mut b = fixture::load("deb");
    let mount = "/dev/mapper/ann on /home/ann type ext4 (rw,relatime)\n";
    add_lines(&mut b.log.mounts, mount);
    let row = "/dev/mapper/ann ext4 4046560 24 3820440 1% /home/ann\n";
    add_lines(&mut b.log.df, row);
    b.names.below.insert("home/ann".into(), 400);
    crypttab(&mut b, "ann");
    add_device(&mut b, "/dev/mapper/ann", "dm-0", 4_194_304);
    all.push(("/home/ann on LUKS", b, "luks"));

    // In fstab by its UUID, and the system starts without it.  Without crypttab and
    // the log nothing says that it was encrypted, but files are there.
    let mut b = fixture::load("deb");
    let line = "UUID=5dac49a0-9320-405a-8aea-000000000003 /data ext4 nofail 0 2\n";
    let (files, records) = (&mut b.files, &mut b.records);
    add_to([files, records], "etc/fstab", line);
    let mount = "/dev/mapper/secret on /data type ext4 (rw,relatime)\n";
    add_lines(&mut b.log.mounts, mount);
    let row = "/dev/mapper/secret ext4 4046560 24 3820440 1% /data\n";
    add_lines(&mut b.log.df, row);
    b.names.below.insert("data".into(), 400);
    crypttab(&mut b, "secret");
    add_device(&mut b, "/dev/mapper/secret", "dm-0", 4_194_304);
    all.push(("/data on LUKS, with nofail", b, "luks"));

    // Open, but nothing on it was mounted; and one that wasn't even open.
    let mut b = fixture::load("deb");
    crypttab(&mut b, "secret");
    add_device(&mut b, "/dev/mapper/secret", "dm-0", 4_194_304);
    all.push(("an idle one", b, "luks"));

    let mut b = fixture::load("deb");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda3", "/dev/md0");
    b.log.fdisk = table;
    everywhere(&mut b, "28G 83 Linux", "28G fd Linux raid autodetect");
    everywhere(&mut b, "insmod part_msdos", "insmod mdraid1x");
    let conf = "ARRAY /dev/md0 metadata=1.2 UUID=7e3f36a4:1c174e29:9d53a1ee:94a4ba31\n";
    add_file(&mut b, "etc/mdadm/mdadm.conf", conf);
    b.log.mdstat = Found::Here(
        "Personalities : [raid1] \nmd0 : active raid1 vda3[0] vdc3[1]\n      13775872 blocks \
         super 1.2 [2/2] [UU]\n\nunused devices: <none>\n"
            .into(),
    );
    add_device(&mut b, "/dev/md0", "md0", 13_775_872);
    all.push(("/ on md0", b, "md"));

    // Each of three records shows the second device by itself.
    let shown = "subvolid=256,subvol=/@rootfs";
    let two = "device=/dev/vda3,device=/dev/vdc,subvol=@rootfs";
    let mut b = on_btrfs(two, shown, "subvol=@rootfs");
    everywhere(&mut b, "btrfs        13775872 ", "btrfs        22164480 ");
    all.push(("a btrfs on two disks", b, "btrfs"));

    let mut b = fixture::load("ubuefi");
    let id = "/dev/disk/by-uuid/29c1c826-d4e3-460d-bc21-c0c1df419ae1 / ext4 defaults 0 1\n";
    everywhere(&mut b, id, "");
    let row = "/dev/vda2 / ext4 15993856 29c1c826-d4e3-460d-bc21-c0c1df419ae1\n";
    everywhere(&mut b, row, "");
    let root = "root=UUID=29c1c826-d4e3-460d-bc21-c0c1df419ae1";
    everywhere(&mut b, root, "root=ZFS=rpool/ROOT/one");
    let table = b.log.fdisk.clone();
    everywhere(&mut b, "/dev/vda2", "rpool/ROOT/one");
    b.log.fdisk = table;
    everywhere(&mut b, "type ext4", "type zfs");
    add_file(&mut b, "etc/zfs/zpool.cache", "");
    all.push(("/ on ZFS", b, "zfs"));

    // The files below /tank count as files of /.
    let mut b = fixture::load("ubuefi");
    let mount = "tank on /tank type zfs (rw,relatime,xattr,noacl)\n";
    add_lines(&mut b.log.mounts, mount);
    add_lines(&mut b.log.df, "tank zfs 4046560 24 4046536 1% /tank\n");
    add_file(&mut b, "etc/zfs/zpool.cache", "");
    all.push(("/tank on ZFS", b, "zfs"));
    all
}

const TWO_DEVICES: &str = "a btrfs that may be on two";
const TWO_OPEN: &[&str] = &[
    "ext_features",
    "btrfs_default",
    "btrfs_features",
    "btrfs_devices",
    "btrfs_lost",
    "system_unproven",
];

/// The open points of a system on btrfs, with `/boot` on ext4.
const BTRFS: &[&str] = &[
    "ext_features",
    "btrfs_default",
    "btrfs_features",
    "btrfs_lost",
];

/// The real backups with a dump that a layout is made of, among the fixtures:
/// the name, what the tests call it, as there are modelled guests too, and the
/// open points it has.
const MADE: [(&str, &str, &[&str]); 21] = [
    ("debian12", "the real debian12", &["ext_features"]),
    (
        "debian13-4kn",
        "the real debian13-4kn",
        &["ext_features", "fat_bits", "efi_entry", "not_known"],
    ),
    ("debian13", "the real debian13", BTRFS),
    ("debian13-old", "the real debian13-old", &["ext_features"]),
    ("debian13-sv", "the real debian13-sv", BTRFS),
    ("devuan6", "the real devuan6", &["ext_features"]),
    (
        "elementary8",
        "the real elementary8",
        &["ext_features", "efi_entry", "may_not_fit"],
    ),
    (
        "fedora44",
        "the real fedora44",
        &[
            "ext_features",
            "btrfs_default",
            "mount_empty",
            "btrfs_features",
            "btrfs_lost",
        ],
    ),
    (
        "fedora44-uefi",
        "the real fedora44-uefi",
        &[
            "xfs_features",
            "btrfs_default",
            "btrfs_features",
            "btrfs_lost",
            "efi_entry",
        ],
    ),
    ("kali", "the real kali", &["ext_features", "efi_entry"]),
    (
        "kali-old-kernel",
        "the real kali-old-kernel",
        &["ext_features", "efi_entry"],
    ),
    (
        "mint22",
        "the real mint22",
        &["ext_features", "f2fs_features"],
    ),
    ("mint22-ext4", "the real mint22-ext4", &["ext_features"]),
    ("mx25", "the real mx25", &["ext_features"]),
    ("neon24", "the real neon24", &["ext_features", "efi_entry"]),
    ("rocky10-lvm", "the real rocky10-lvm", &["xfs_features"]),
    ("rocky10-old", "the real rocky10-old", &["xfs_features"]),
    (
        "ubuntu24-uefi",
        "the real ubuntu24-uefi",
        &["ext_features", "efi_entry"],
    ),
    (
        "ubuntu26-uefi",
        "the real ubuntu26-uefi",
        &["ext_features", "efi_entry"],
    ),
    (
        "zorin18",
        "the real zorin18",
        &["ext_features", "nilfs2_features", "nilfs2_checkpoints"],
    ),
    ("zorin18-ext4", "the real zorin18-ext4", &["ext_features"]),
];

/// Those that no layout can be made of.
const REFUSED: [(&str, &str); 5] = [
    ("debian13-hostile", "luks"),
    ("endeavouros-grub", "os_unsupported"),
    ("rocky10-thinlvm", "lvm_segment"),
    ("ubuntu24-luks", "luks"),
    ("ubuntu26-raid", "md"),
];

/// Those, and the made up ones.
fn all_refused() -> impl Iterator<Item = (&'static str, Backup, &'static str)> {
    let real = REFUSED.map(|(name, code)| (name, fixture::load(name), code));
    refused().into_iter().chain(real)
}

/// What to change in a machine's backup.
#[derive(Debug, Clone, Copy)]
enum How {
    /// Each source alone; EACH: every file by itself.
    One { each: bool },
    /// Two sources at once, one pair of so many.
    Two(usize),
    /// Damage in a source, one of so many.
    Damage(usize),
    /// Of a machine that is refused, with this code: each source alone, and
    /// two at once, one pair of so many.
    Refused(&'static str, usize),
}

impl How {
    /// SET is what the user answers.  LOG is B's, whole, if there is one.
    fn run(self, b: &Backup, set: Set, log: Option<Vec<u8>>) -> Tally {
        match self {
            Self::One { each } => one_gone(b, set, each),
            Self::Two(step) => two_gone(b, set, step),
            Self::Damage(step) => damaged(b, set, log, step, ""),
            Self::Refused(code, step) => still_refused(b, code, step),
        }
    }
}

/// One of so many in the normal test; all of them with `--ignored`.
const SHARE: usize = 11;

fn some(name: &str) {
    let b = fixture::load(name);
    for how in [
        How::One { each: false },
        How::Two(SHARE),
        How::Damage(SHARE),
    ] {
        how.run(&b, &[], Some(fixture::log(name))).end(name);
    }
}

#[test]
fn nothing_of_deb_goes_in_silence() {
    some("deb");
}

#[test]
fn nothing_of_ubuefi_goes_in_silence() {
    some("ubuefi");
}

#[test]
fn nothing_of_rlvm_goes_in_silence() {
    some("rlvm");
}

/// / on a volume that everything but GRUB has by its name: root's UUID is only in
/// the mountlist and in GRUB's files.
#[test]
fn damage_of_a_uuid_that_only_grub_looks_for_is_told_of() {
    let (_, m) = model::taken().find(|t| t.0 == "elementary8").unwrap();
    damaged(&m.backup, &[], None, 1, "record tmp/mountlist.txt").end("elementary8");
}

/// An odd number of KiB rules out all blocks but the smallest, and one wrong bit makes
/// it odd; another makes one device another, or a partition's type.
#[test]
fn damage_of_the_logs_numbers_is_told_of() {
    let dfs = |guest: &str, b: &Backup, log: Vec<u8>| {
        let good = made_of(b).unwrap();
        let mut t = Tally::default();
        wrong_digits(&log, |bad| {
            let how = first_change(&log, &bad);
            let mut c = b.clone();
            c.log = logfile::read(&mut bad.as_slice()).unwrap();
            t.run(&c, &good, &["damaged log"], || how.clone());
        });
        t.end(guest);
        t.used
    };
    for guest in ["deb", "debian13-old"] {
        dfs(guest, &fixture::load(guest), fixture::log(guest));
    }
    let (_, m) = model::taken().find(|t| t.0 == "elementary8").unwrap();
    let used = dfs("elementary8", &m.backup, m.log.clone());
    for quiet in ["free_blocks", "reserved_blocks"] {
        let quiet = format!("/storage/dm_devices/*/content/{quiet}");
        assert!(used.contains(&("damaged log", &quiet[..])), "{used:?}");
    }
}

/// The numbers of LVM's file that only LVM goes by.
#[test]
fn damage_of_what_lvm_counts_is_told_of() {
    let b = fixture::load("rlvm");
    let good = made_of(&b).unwrap();
    let (name, text) = b
        .files
        .iter()
        .find_map(|(n, s)| match s {
            Small::Bytes(t) if n.starts_with("etc/lvm/backup/") => Some((n.clone(), t.clone())),
            _ => None,
        })
        .unwrap();
    let source = format!("damaged file {name}");
    let mut t = Tally::default();
    wrong_digits(&text, |bad| {
        let how = first_change(&text, &bad);
        let mut c = b.clone();
        c.files.insert(name.clone(), Small::Bytes(bad));
        t.run(&c, &good, &[&source], || how.clone());
    });
    t.end("rlvm");
    for quiet in ["max_lv", "seqno", "metadata_copies"] {
        let quiet = format!("/storage/lvm/volume_groups/*/{quiet}");
        assert!(t.used.contains(&(LVM_FILE, &quiet[..])), "{:?}", t.used);
    }
}

/// The type of a mount by hand, which only the log has.  Of the 250 bits that the full test
/// flips in the log one was in it, by chance.
#[test]
fn a_mount_by_hand_with_a_damaged_type_is_told_of() {
    let b = fixture::load("debian13-sv");
    let good = made_of(&b).unwrap();
    let text = String::from_utf8(fixture::log("debian13-sv")).unwrap();
    let line = "/dev/vda3 on /srv/byhand type btrfs (";
    let at = text.find(line).unwrap() + line.len() - "btrfs (".len();
    let mut t = Tally::default();
    for bit in 0..8 * "btrfs".len() {
        let mut bad = text.clone().into_bytes();
        bad[at + bit / 8] ^= 1 << (bit % 8);
        let mut c = b.clone();
        c.log = logfile::read(&mut bad.as_slice()).unwrap_or_default();
        t.run(&c, &good, &["damaged log"], || format!(" (bit {bit})"));
        // Its files go into a directory of /, and the page says where that is.
        let v = made_of(&c).unwrap();
        let what = told(&v, "not_mounted", "what");
        assert!(what.contains("/dev/vda3 at /srv/byhand"), "{bit}: {what}");
    }
    assert!(t.wrong.is_empty(), "{:#?}", t.wrong);
}

/// One wrong bit makes a kernel's version none.
#[test]
fn damage_of_the_running_kernels_name_is_told_of() {
    let (_, m) = model::taken().find(|t| t.0 == "elementary8").unwrap();
    let good = made_of(&m.backup).unwrap();
    let mut b = m.backup.clone();
    let Found::Here(line) = &mut b.log.cmdline else {
        panic!("no command line");
    };
    let text = String::from_utf8(line.clone()).unwrap();
    assert!(text.contains("vmlinuz-6."), "{text}");
    *line = text.replace("vmlinuz-6.", "vmlinuz-&.").into();
    let mut t = Tally::default();
    t.run(&b, &good, &["damaged log"], String::new);
    assert!(t.wrong.is_empty(), "{:#?}", t.wrong);
}

/// One wrong bit makes the version of Ubuntu 26.04 that of another release that was
/// tested.
#[test]
fn damage_that_makes_another_release_of_it_is_told_of() {
    let (_, m) = model::taken().find(|t| t.0 == "ubuntu26-uefi").unwrap();
    let good = made_of(&m.backup).unwrap();
    assert!(!all_open(&good).contains(&"system_unproven"));
    let mut b = m.backup.clone();
    let from = "VERSION_ID=\"26.04\"";
    let to = "VERSION_ID=\"24.04\"";
    swap_text(&mut b.files, "usr/lib/os-release", from, to);
    let v = made_of(&b).unwrap();
    assert_eq!(at(&v, "/os/version_id").as_str(), Some("24.04"));
    assert!(all_open(&v).contains(&"system_unproven"));
    let mut t = Tally::default();
    t.run(&b, &good, &["damaged file usr/lib/os-release"], String::new);
    assert!(t.wrong.is_empty(), "{:#?}", t.wrong);
}

/// A line of os-release that is there, but says nothing any more.
#[test]
fn an_empty_line_of_os_release_is_told_of() {
    const FILE: &str = "usr/lib/os-release";
    let mut all = Tally::default();
    for (guest, name, _) in MADE {
        let b = fixture::load(guest);
        let good = made_of(&b).unwrap();
        let Some(Small::Bytes(text)) = b.files.get(FILE) else {
            panic!("{name}: no {FILE}");
        };
        let text = String::from_utf8(text.clone()).unwrap();
        let mut t = Tally::default();
        for line in text.lines() {
            let Some((key, _)) = line.split_once('=') else {
                continue;
            };
            for empty in [format!("{key}="), format!("{key}=\"\"")] {
                let mut c = b.clone();
                let lines = text.lines().map(|l| if l == line { &empty } else { l });
                let lines = lines.collect::<Vec<_>>().join("\n");
                c.files.insert(FILE.into(), Small::Bytes(lines.into()));
                let source = format!("damaged file {FILE}");
                t.run(&c, &good, &[&source], || format!(" ({empty})"));
            }
        }
        assert!(t.runs > 10, "{name}: {} runs", t.runs);
        all.add(name, t);
    }
    all.end("all");
}

#[test]
fn nothing_of_odder_machines_goes_in_silence() {
    for (name, b, _) in others() {
        How::One { each: false }.run(&b, &[], None).end(name);
    }
    for (name, b, set, _) in answered() {
        How::One { each: false }.run(&b, set, None).end(name);
        How::Two(SHARE).run(&b, set, None).end(name);
    }
    for (name, b, _, _) in partial() {
        How::One { each: true }.run(&b, &[], None).end(name);
    }
}

/// Of the guests as tests/model/make.py has them.
#[test]
fn nothing_of_the_modelled_guests_goes_in_silence() {
    for (name, m) in model::taken() {
        How::One { each: false }.run(&m.backup, &[], None).end(name);
    }
}

#[test]
fn nothing_of_the_real_guests_goes_in_silence() {
    for (guest, name, _) in MADE {
        How::One { each: false }
            .run(&fixture::load(guest), &[], None)
            .end(name);
    }
    // None is forgotten here.
    let made = MADE.map(|m| m.0).into_iter();
    let all: BTreeSet<&str> = made.chain(REFUSED.map(|r| r.0)).collect();
    assert_eq!(all, model::calibrated_guests().collect());
}

/// B, a machine of `refused`, without each of its sources, and without every
/// STEP-th pair of them.  Where it isn't refused any more, the page must have
/// the reason.
fn still_refused(b: &Backup, code: &str, step: usize) -> Tally {
    let reason = match code {
        "luks" => "encrypted",
        "zfs" => "ZFS",
        "btrfs" => "more than one device",
        "md" => "RAID",
        "lvm_segment" => "thin",
        // Nothing else of such a machine is odd.
        "os_unsupported" => "which system",
        _ => panic!("{code}"),
    };
    let mut t = Tally::default();
    let mut look = |b: &Backup, sources: &[&str]| {
        t.runs += 1;
        let Ok(v) = made_of(b) else { return };
        let said = Said::of(&v);
        let texts = said.open.iter().map(|o| &o.1);
        let mut texts = texts.chain(said.notes.iter().map(|n| &n.1));
        if !texts.any(|t| t.contains(reason)) {
            t.wrong.insert(sources.join(" + "), (1, String::new()));
        }
    };
    let all = sources(b, false);
    let mut n = 0;
    for (i, one) in all.iter().enumerate() {
        let mut first = b.clone();
        without(&mut first, one);
        look(&first, &[one]);
        for other in &all[..i] {
            n += 1;
            if n % step == 0 {
                let mut c = first.clone();
                without(&mut c, other);
                look(&c, &[one, other]);
            }
        }
    }
    t
}

/// Every bit of the lines that say what the backup was made of.
#[test]
fn damage_of_what_was_saved_is_told_of() {
    for (name, b, log, _) in partial() {
        let good = made_of(&b).unwrap();
        let mut t = Tally::with(&[]);
        let mut at = 0;
        for line in log.split_inclusive(|&c| c == b'\n') {
            let text = String::from_utf8_lossy(line);
            if ["include_paths", "user-specified"]
                .iter()
                .any(|w| text.contains(w))
            {
                for (i, bit) in (0..line.len()).flat_map(|i| (0..8).map(move |bit| (i, bit))) {
                    let mut bad = log.clone();
                    bad[at + i] ^= 1 << bit;
                    let mut c = b.clone();
                    c.log = logfile::read(&mut bad.as_slice()).unwrap();
                    let how = || first_change(&log, &bad);
                    t.run(&c, &good, &["damaged log"], how);
                }
            }
            at += line.len();
        }
        t.end(name);
    }
}

/// The reason for a refusal can't go with the records that have it.
#[test]
fn what_is_refused_stays_so_whatever_is_missing() {
    for (name, b, code) in all_refused() {
        let why = made_of(&b).map(drop).unwrap_err().why;
        assert_eq!(why.code, code, "{name}: {}", why.text);
        still_refused(&b, code, 2 * SHARE + 1).end(name);
    }
}

/// The whole rule.  Six at a time, since others work on the machine too.
#[test]
#[ignore = "takes minutes: every pair and all damage, not one of eleven"]
fn nothing_at_all_goes_in_silence() {
    let started = std::time::Instant::now();
    let none: Set = &[];
    let whole = |name, guest| (name, fixture::load(guest), none, Some(fixture::log(guest)));
    let real = fixture::ALL.map(|n| whole(n, n));
    let odd = others().into_iter().map(|(n, b, _)| (n, b, none, None));
    let named = answered()
        .into_iter()
        .map(|(n, b, set, _)| (n, b, set, None));
    let modelled = model::taken().map(|(n, m)| (n, m.backup.clone(), none, Some(m.log.clone())));
    let guests = MADE.map(|(n, name, _)| whole(name, n));
    let partial = partial()
        .into_iter()
        .map(|(n, b, log, _)| (n, b, none, Some(log)));
    let machines = real.into_iter().chain(guests).chain(odd);
    let machines = machines.chain(named).chain(modelled).chain(partial);
    let mut machines: Vec<(&str, Backup, Set, Option<Vec<u8>>)> = machines.collect();
    // The longest first.
    let all = [How::Damage(1), How::Two(1), How::One { each: true }];
    let mut jobs: Vec<(How, usize)> = all
        .into_iter()
        .flat_map(|h| (0..machines.len()).map(move |m| (h, m)))
        .collect();
    for (name, b, code) in all_refused() {
        jobs.push((How::Refused(code, 1), machines.len()));
        machines.push((name, b, none, None));
    }
    let next = std::sync::Mutex::new(jobs.into_iter());
    let whole = std::sync::Mutex::new(Tally::default());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let Some((how, m)) = next.lock().unwrap().next() else {
                        return;
                    };
                    let (name, b, set, log) = &machines[m];
                    let t = how.run(b, set, log.clone());
                    let (n, wrong) = (t.runs, t.wrong.len());
                    let after = started.elapsed().as_secs();
                    eprintln!("{name}: {how:?}: {n} runs, {wrong} silent; after {after} s");
                    if wrong > 0 {
                        eprintln!("{:#?}", t.wrong);
                    }
                    whole.lock().unwrap().add(name, t);
                }
            });
        }
    });
    let mut t = whole.into_inner().unwrap();
    for name in WITH_SUBVOLUMES {
        t.add(name, subvolume_bits(name, 1));
    }
    eprintln!("{} runs in {} s", t.runs, started.elapsed().as_secs());
    t.end("");
    // What nobody needs only hides the next fault.
    let noted = NOTED.iter().map(|(kind, code)| (*code, *kind));
    let told = TOLD.iter().map(|(source, kind, _)| (*source, *kind));
    let quiet = QUIET.iter().map(|(source, kind, _)| (*source, *kind));
    let unused: Vec<_> = noted
        .chain(told)
        .chain(quiet)
        .filter(|e| !t.used.contains(e))
        .collect();
    assert_eq!(unused, []);
}

/// A machine's backup says all it can: more to accept, and nobody reads it.
#[test]
fn an_undamaged_backup_has_its_own_open_points_and_no_more() {
    let codes = |b: &Backup| -> Vec<String> {
        let all = Said::of(&made_of(b).unwrap()).open;
        all.into_iter().map(|o| o.0).collect()
    };
    for (name, want) in [
        ("deb", &["ext_features"][..]),
        ("ubuefi", &["ext_features", "efi_entry"]),
        ("rlvm", &["xfs_features"]),
    ] {
        assert_eq!(codes(&fixture::load(name)), want, "{name}");
    }
    for (guest, name, want) in MADE {
        assert_eq!(codes(&fixture::load(guest)), want, "{name}");
    }
    for (name, b, want) in others() {
        assert_eq!(codes(&b), want, "{name}");
    }
    for (name, b, _, want) in partial() {
        assert_eq!(codes(&b), want, "{name}");
    }
    for (name, b, set, want) in answered() {
        let all = Said::of(&made_with(&b, set).unwrap()).open;
        let all: Vec<String> = all.into_iter().map(|o| o.0).collect();
        assert_eq!(all, want, "{name}");
    }
}

/// A fixture, the dump of its machine, and the ids there and here.
type Guest = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The ids of the dumps in bko-holt's tests, which are made up there, and the
/// machines' own: from `blkid`, `sfdisk -d` and `lvs` before the backup.  Of
/// deb nothing was written down then, and of a volume group's own id nothing
/// but LVM's file tells: these are as the records have them.
const REAL: [Guest; 3] = [
    (
        "deb",
        "debian12",
        &[
            ("host1", "deb12"),
            ("bc000001", "6fbfc5db"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "792b8695-24e4-43bf-8003-0151b424a789",
            ),
            (
                "bc000000-0000-4000-8000-000000000003",
                "652d9ab8-3955-4d1b-9641-56440532510d",
            ),
            (
                "bc000000-0000-4000-8000-000000000004",
                "5dac49a0-9320-405a-8aea-f90d880a43b0",
            ),
        ],
    ),
    (
        "ubuefi",
        "ubuntu24-uefi",
        &[
            ("host-1", "ubuntu24-uefi"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "48334649-cf12-462e-ac15-9e95ec9245a6",
            ),
            ("BC00-0001", "DF75-11F7"),
            (
                "bc000000-0000-4000-8000-000000000004",
                "29c1c826-d4e3-460d-bc21-c0c1df419ae1",
            ),
        ],
    ),
    (
        "rlvm",
        "rocky10-lvm",
        &[
            ("rl_host--1", "rl_rocky10--lvm"),
            ("host-1", "rocky10-lvm"),
            (
                "bc000000-0000-4000-8000-000000000001",
                "38593463-1ce1-4f69-b7fd-dc78158014ff",
            ),
            (
                "bc000000-0000-4000-8000-000000000004",
                "b9bbcd69-0048-4f7c-88f7-078ffceaf78e",
            ),
            (
                "bc000000-0000-4000-8000-000000000006",
                "ed2eba30-f65c-4d0c-a038-a32055e08142",
            ),
            (
                "bc000000-0000-4000-8000-000000000007",
                "b045d99f-7cde-44c8-a429-cfdb710efa38",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000001",
                "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000002",
                "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000003",
                "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
            ),
            (
                "bkoLVM-0000-0000-0000-0000-0000-000004",
                "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
            ),
        ],
    ),
];

const LATER: &str = "the dump is of another day, with other updates and files";
/// What is otherwise in these dumps, beside `judge::GAPS`.
const OTHER_DAY: [Gap; 5] = [
    ("/os/version_id", "", LATER),
    ("/os/kernel_release", "", LATER),
    (
        "/storage/disks/*/partitions/*/content/free_blocks",
        "",
        LATER,
    ),
    ("/boot/kernels/installed/*", "", LATER),
    ("/boot/kernels/installed/*/running", "", LATER),
];

/// The undamaged layouts of the real backups against the machines themselves, as
/// bko-holt saw them on another day: what is otherwise and has no open point and
/// is in none of the lists; and which entries of the lists were needed.
pub(super) fn undamaged() -> (Vec<String>, BTreeSet<Gap>, BTreeSet<&'static str>) {
    let (mut gaps, mut never) = (BTreeSet::new(), BTreeSet::new());
    let mut wrong = Vec::new();
    for (name, guest, ids) in REAL {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../holt/tests/corpus");
        let text = std::fs::read_to_string(format!("{corpus}/{guest}/src.json"));
        let text = ids.iter().fold(text.unwrap(), |t, (from, to)| {
            assert!(t.contains(from), "{name}: {from}");
            t.replace(from, to)
        });
        let dump = json::parse(&text).unwrap();
        let ours = made_of(&fixture::load(name)).unwrap();
        let j = judge(&ours, &dump, &OTHER_DAY);
        wrong.extend(j.silent().iter().map(|s| format!("{name}: {s}")));
        gaps.extend(j.gaps);
        never.extend(j.never);
    }
    (wrong, gaps, never)
}

#[test]
fn the_undamaged_layouts_are_the_machines_or_say_so() {
    let (wrong, gaps, _) = undamaged();
    assert_eq!(wrong, [""; 0]);
    // `judge`'s own lists are held to be needed in tests/model.rs.
    for g in &OTHER_DAY {
        assert!(gaps.contains(g), "{g:?}");
    }
}
