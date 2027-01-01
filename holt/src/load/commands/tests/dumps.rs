//! The dumps that the tests plan from: the corpus's, the small samples of
//! load/layout.rs, and what is changed in them.

use crate::json::{Obj, Value};
use crate::load::RUN_DIR;
use crate::load::commands::names::s;
use crate::load::layout::{Layout, sample};

/// What a test can give as a dump: its text, or its value.
pub(crate) trait Dump {
    fn value(&self) -> Value;

    fn layout(&self) -> Layout {
        Layout::from_json(self.value()).unwrap()
    }
}

impl Dump for Value {
    fn value(&self) -> Value {
        self.clone()
    }
}

impl Dump for str {
    fn value(&self) -> Value {
        json(self)
    }
}

impl Dump for String {
    fn value(&self) -> Value {
        json(self)
    }
}

impl<T: Dump + ?Sized> Dump for &T {
    fn value(&self) -> Value {
        (**self).value()
    }
}

pub(super) fn json(text: &str) -> Value {
    crate::json::parse(text).unwrap_or_else(|e| panic!("{e:?} in {text}"))
}

/// The text of the corpus's dump of GUEST (holt/tests/corpus).
pub(super) fn corpus_json(guest: &str) -> String {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    std::fs::read_to_string(format!("{corpus}/{guest}/src.json")).unwrap()
}

/// The corpus's dump of GUEST.
pub(super) fn corpus(guest: &str) -> Value {
    json(&corpus_json(guest))
}

/// The value at PATH, keys and indexes with a dot between, in V.
#[track_caller]
pub(super) fn at_mut<'v>(v: &'v mut Value, path: &str) -> &'v mut Value {
    let keys: Vec<&str> = path.split('.').collect();
    v.at_mut(&keys)
        .unwrap_or_else(|| panic!("the dump has no {path}"))
}

/// The value at PATH in V made X.  Only the last key may be a new one.
#[track_caller]
pub(super) fn set(v: &mut Value, path: &str, x: impl Into<Value>) {
    // autorewritten
    let (parent, key) = match path.rsplit_once('.') {
        Some((parent, key)) => (at_mut(v, parent), key),
        None => (v, path),
    };
    match parent {
        Value::Arr(_) => *at_mut(parent, key) = x.into(),
        _ => {
            assert!(matches!(parent, Value::Obj(_)), "no object at {path}");
            parent.put(key, x);
        }
    }
}

/// Removes the field at PATH in V, if there is one.
#[track_caller]
pub(super) fn unset(v: &mut Value, path: &str) {
    let (object, key) = match path.rsplit_once('.') {
        Some((object, key)) => (at_mut(v, object), key),
        None => (v, path),
    };
    let Value::Obj(fields) = object else {
        panic!("no object with {path}");
    };
    fields.retain(|(k, _)| k != key);
}

/// DUMP with the value at each of CHANGES' paths made what its JSON text is.
#[track_caller]
pub(super) fn changed(dump: &(impl Dump + ?Sized), changes: &[(&str, &str)]) -> Value {
    let mut v = dump.value();
    for (path, text) in changes {
        set(&mut v, path, json(text));
    }
    v
}

/// FROM replaced in the text T, which must have it.
#[track_caller]
pub(super) fn swapped(t: &str, from: &str, to: &str) -> String {
    assert!(t.contains(from), "the sample changed, no {from}");
    t.replacen(from, to, 1)
}

/// `swapped` by each of PAIRS, in turn.
#[track_caller]
pub(super) fn swapped_all(t: &str, pairs: &[(&str, &str)]) -> String {
    let mut t = t.to_string();
    for (from, to) in pairs {
        t = swapped(&t, from, to);
    }
    t
}

/// T with every one of each of PAIRS changed, in turn.
#[track_caller]
pub(super) fn renamed_all(t: &str, pairs: &[(&str, &str)]) -> String {
    let mut t = t.to_string();
    for (from, to) in pairs {
        assert!(t.contains(from), "the sample changed, no {from}");
        t = t.replace(from, to);
    }
    t
}

/// The UUID of `bios_mbr`'s btrfs, on vda3.
pub(super) const BTRFS_UUID: &str = "b7b7b7b7-0000-4000-8000-000000000003";

/// Where a plan mounts the top level of `bios_mbr`'s btrfs.
pub(super) fn btrfs_top_dir() -> String {
    format!("{RUN_DIR}/btrfs/{BTRFS_UUID}")
}

/// A line of fstab that mounts `bios_mbr`'s btrfs at FILE with OPTIONS.
pub(super) fn btrfs_line(file: &str, options: &str) -> Value {
    json(&format!(
        r#"{{"spec": "UUID={BTRFS_UUID}", "file": "{file}", "type": "btrfs", "options": "{options}", "freq": 0, "passno": 0, "resolves_to": "vda3"}}"#
    ))
}

/// Puts LINES into V's fstab after its first one, `bios_mbr`'s of /.
pub(super) fn add_fstab(v: &mut Value, lines: impl IntoIterator<Item = Value>) {
    let fstab = at_mut(v, "storage.fstab").as_array_mut().unwrap();
    fstab.splice(1..1, lines);
}

/// The subvolume PATH of the top level in the list of a btrfs, its UUID
/// "uID": a snapshot of the one of the ID OF, unless that is 0.
pub(super) fn subvolume(id: u64, path: &str, of: u64, readonly: bool) -> String {
    let of = match of {
        0 => "null".to_string(),
        of => format!(r#""u{of}""#),
    };
    format!(
        r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{path}", "uuid": "u{id}", "parent_uuid": {of}, "readonly": {readonly}, "properties": null}}"#
    )
}

/// `bios_mbr` with SUBVOLUMES, in JSON, in its btrfs.
pub(super) fn with_subvolumes(subvolumes: &[String]) -> Value {
    let list = format!("[{}]", subvolumes.join(", "));
    changed(
        &sample::bios_mbr(),
        &[("storage.btrfs.0.subvolumes", &list)],
    )
}

/// The disk NAME of the dump V.
pub(super) fn disk_mut<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    let disks = at_mut(v, "storage.disks").as_array_mut().unwrap();
    let mut disks = disks.iter_mut();
    disks.find(|d| d.get_str("name") == Some(name)).expect(name)
}

/// The content of the partition NAME in the dump V, to change.
pub(super) fn partition_content<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    // autorewritten
    let disks = at_mut(v, "storage.disks").as_array_mut().unwrap();
    let partitions = disks
        .iter_mut()
        .filter_map(|d| d.get_mut("partitions")?.as_array_mut())
        .flatten();
    partitions
        .into_iter()
        .find(|p| p.get_str("name") == Some(name))
        .and_then(|p| p.get_mut("content"))
        .unwrap_or_else(|| panic!("the corpus changed, no {name}"))
}

/// Adds to V's disks a copy of the disk FROM, named TO.
pub(super) fn add_disk_like(v: &mut Value, from: &str, to: &str) {
    let disks = at_mut(v, "storage.disks").as_array_mut().unwrap();
    let mut of = disks.iter().filter(|d| d.get_str("name") == Some(from));
    let copy = json(&of.next().unwrap().compact().replace(from, to));
    disks.push(copy);
}

/// `bios_mbr`'s line of fstab for its /boot, on vda1, with the comma after.
pub(super) const BIOS_BOOT_FSTAB: &str = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;

/// Its swap, vda2's content, and that one's line of fstab, the last.
pub(super) const BIOS_SWAP: &str = r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;

pub(super) const BIOS_SWAP_FSTAB: &str = r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#;

/// debian13-4kn's dump with REPL applied, each of whose patterns must be in
/// it.
#[track_caller]
pub(super) fn debian13_4kn_with(repl: &[(&str, &str)]) -> String {
    swapped_all(&corpus_json("debian13-4kn"), repl)
}

// Volume groups.

/// A volume group with one linear LV, `root`, as a dump has it.
pub(super) fn vg0() -> Value {
    json(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
            "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
            "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device_hint": "/dev/md0", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
            "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "creation_host": "h", "creation_time": 1700000000,
              "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
}

/// The LV NAME of the group VG.
#[track_caller]
pub(super) fn lv_mut<'v>(vg: &'v mut Value, name: &str) -> &'v mut Value {
    let lvs = at_mut(vg, "logical_volumes").as_array_mut().unwrap();
    let found = lvs.iter_mut().find(|lv| lv.get_str("name") == Some(name));
    found.unwrap_or_else(|| panic!("no LV {name}"))
}

/// `vg0` with its LV read-only, and not activated by itself.
pub(super) fn vg0_read_only() -> Value {
    let mut vg = vg0();
    set(lv_mut(&mut vg, "root"), "status", vec!["READ", "VISIBLE"]);
    set(lv_mut(&mut vg, "root"), "flags", vec!["ACTIVATION_SKIP"]);
    vg
}

// Mounts and subvolumes.

/// A mount of the source's, as the dump records it.
#[derive(Default)]
pub(super) struct SrcMount<'a> {
    pub(super) target: &'a str,
    pub(super) device: &'a str,
    pub(super) fstype: &'a str,
    pub(super) root: &'a str,
    pub(super) options: &'a str,
    pub(super) super_options: &'a str,
    pub(super) subvol: Option<&'a str>,
}

/// `bios_mbr` without vda1's fstab line, with the source's mounts at / and
/// at each of ON as the dump records them, each one a backup source too.
pub(super) fn bios_mbr_unlisted(on: &[SrcMount<'_>]) -> String {
    // autorewritten
    let root = SrcMount {
        target: "/",
        device: "vda3",
        fstype: "btrfs",
        root: "/@rootfs",
        options: "rw,relatime",
        super_options: "rw,subvol=/@rootfs",
        subvol: Some("@rootfs"),
    };
    let mut mounts = Vec::new();
    let mut sources = Vec::new();
    for m in std::iter::once(&root).chain(on) {
        let node = format!("/dev/{}", m.device);
        let mount = Obj::new()
            .set("target", m.target)
            .set("source", &node)
            .set("device", m.device)
            .set("fstype", m.fstype)
            .set("root", m.root)
            .set("options", m.options)
            .set("super_options", m.super_options);
        mounts.push(mount.build().compact());
        let source = Obj::new()
            .set("path", m.target)
            .set("from", m.target)
            .set("device", m.device)
            .set("fstype", m.fstype)
            .set("source", &node)
            .set("subvol", m.subvol.map_or(Value::Null, Value::from));
        sources.push(source.build().compact());
    }
    let recorded = format!(
        r#""mounts": [{}], "backup_sources": [{}],"#,
        mounts.join(", "),
        sources.join(", ")
    );
    swapped_all(
        &sample::bios_mbr(),
        &[(BIOS_BOOT_FSTAB, ""), (r#""mounts": [],"#, &recorded)],
    )
}

// ESPs and boot entries.

/// An ESP's file list, each file as "PATH" or, when the dump found it to be a
/// copy of another, as "PATH = THE OTHER".
pub(super) fn esp_files(files: &[&str]) -> String {
    let file = |f: &&str| match f.split_once(" = ") {
        Some((path, same_as)) => format!(r#"{{"path": "{path}", "same_as": "{same_as}"}}"#),
        None => format!(r#"{{"path": "{f}"}}"#),
    };
    let files: Vec<String> = files.iter().map(file).collect();
    format!("[{}]", files.join(", "))
}

/// `bios_mbr` started by UEFI, with FILES on its ESP (`esp_files`) and the
/// firmware's variables EFI (JSON).
pub(super) fn uefi_sample(files: &[&str], efi: &str) -> Value {
    // autorewritten
    let esps = format!(r#"[{{"contents": {{"files": {}}}}}]"#, esp_files(files));
    changed(
        &sample::bios_mbr(),
        &[
            ("firmware.mode", r#""uefi""#),
            ("boot.loader.firmware", r#""uefi""#),
            ("boot.efi", efi),
            ("boot.esps", &esps),
        ],
    )
}

/// The firmware's variables (JSON) with no boot entry, and with one, LABEL,
/// for the file LOADER of vda1, that started the source.
pub(super) const NO_ENTRIES: &str = r#"{"entries": [], "boot_order": []}"#;

pub(super) fn one_entry(label: &str, loader: &str) -> String {
    let loader = loader.replace('\\', r"\\");
    format!(
        r#"{{"entries": [{{"number": "0001", "description": "{label}", "file": "{loader}", "partition": {{"device": "vda1"}}}}], "boot_current": "0001", "boot_order": ["0001"]}}"#
    )
}

/// Makes V the dump of the system with the os-release's ID and VERSION (""
/// where it has none).
pub(super) fn set_os(v: &mut Value, id: &str, version: &str) {
    let version = match version {
        "" => Value::Null,
        version => version.into(),
    };
    set(v, "os.id", id);
    set(v, "os.version_id", version);
}

/// `bios_mbr` as the system ID, VERSION, whose initramfs GENERATOR makes.
pub(super) fn bios_system((id, version): (&str, &str), generator: &str) -> Value {
    let mut v = json(&sample::bios_mbr());
    set_os(&mut v, id, version);
    let initramfs = Obj::new().set("generator", generator);
    set(&mut v, "boot.initramfs", initramfs.build());
    v
}

/// The corpus's dump of GUEST with its first ESP's file list FILES (JSON),
/// and its boot entries kept or not (ENTRIES).
pub(super) fn with_esp_files(guest: &str, files: &str, entries: bool) -> Value {
    let mut v = corpus(guest);
    set(&mut v, "boot.esps.0.contents.files", json(files));
    if !entries {
        set(&mut v, "boot.efi.entries", Value::Arr(vec![]));
    }
    v
}

/// GUEST's dump with the ESP's FILES, its own entry 0006, and one for DIR's
/// shim, 0007, last in `BootOrder`, that started it.
pub(super) fn started_from(guest: &str, files: &str, dir: &str) -> Value {
    // autorewritten
    let mut v = with_esp_files(guest, files, true);
    let efi = at_mut(&mut v, "boot.efi");
    let mut entry = at_mut(efi, "entries.6").clone();
    assert_eq!(entry.get_str("number"), Some("0006"));
    entry.put("number", "0007");
    entry.put("description", dir);
    entry.put("file", format!("\\EFI\\{dir}\\shimx64.efi"));
    let entries = at_mut(efi, "entries").as_array_mut().unwrap();
    entries.push(entry);
    let order = at_mut(efi, "boot_order").as_array_mut().unwrap();
    order.push("0007".into());
    efi.put("boot_current", "0007");
    v
}

/// An ESP's file list: a shim and a GRUB in each of DIRS, all different, and
/// the fallback, a copy of `FALLBACK_OF` unless that is "".
pub(super) fn esp_of(dirs: &[&str], fallback_of: &str) -> String {
    // autorewritten
    let mut files = vec!["EFI/BOOT/BOOTX64.EFI".to_string()];
    if !fallback_of.is_empty() {
        files[0] += &format!(" = {fallback_of}");
    }
    for dir in dirs {
        files.push(format!("EFI/{dir}/grubx64.efi"));
        files.push(format!("EFI/{dir}/shimx64.efi"));
    }
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    esp_files(&files)
}

// ZFS.

/// V (a dump) with no hostid in its pool labels: its `zpool create`s are
/// plain commands, not F6's `under_hostid` scripts, for the tests that
/// read a create's own words (the vdev layout's tests, audit cmds-2 and
/// lead-2).
pub(super) fn without_label_hostid(v: &mut Value) {
    let labels = at_mut(v, "storage.zfs.pools_from_labels");
    for label in labels.as_array_mut().unwrap() {
        unset(label, "hostid");
    }
}

/// The dataset NAME that `zfs` lists in the dump V, to change.
#[track_caller]
pub(super) fn dataset_mut<'v>(v: &'v mut Value, name: &str) -> &'v mut Value {
    let all = at_mut(v, "storage.zfs.tools.datasets").as_array_mut();
    let mut datasets = all.unwrap().iter_mut();
    datasets
        .find(|d| d.get_str("name") == Some(name))
        .unwrap_or_else(|| panic!("the dump has no dataset {name}"))
}

/// Adds to V a copy of the dataset LIKE, with FIELDS (JSON) in place of its
/// own, and PROPERTIES (JSON) as its `zfs get -s local`.
#[track_caller]
pub(super) fn add_dataset(v: &mut Value, like: &str, fields: &str, properties: &str) {
    // autorewritten
    let mut dataset = dataset_mut(v, like).clone();
    let Value::Obj(fields) = json(fields) else {
        panic!("no object: {fields}");
    };
    for (key, x) in fields {
        dataset.put(&key, x);
    }
    dataset.put("properties", json(properties));
    let all = at_mut(v, "storage.zfs.tools.datasets").as_array_mut();
    all.unwrap().push(dataset);
}

/// `zpool status -j`'s leaf for the device NODE, and the one for partition 3
/// of DISK.
pub(super) fn leaf(node: &str) -> String {
    format!(r#""{node}": {{"name": "{node}", "vdev_type": "disk", "path": "{node}"}}"#)
}

pub(super) fn leaf3(disk: &str) -> String {
    leaf(&format!("/dev/{disk}3"))
}

/// Its vdev KIND-0 with CHILDREN; the type of a raidz1 is `raidz`.
pub(super) fn vdev(kind: &str, children: &[&str]) -> String {
    // autorewritten
    let of_type = if kind.starts_with("raidz") {
        "raidz"
    } else {
        kind
    };
    let children = children.join(", ");
    format!(
        r#""{kind}-0": {{"name": "{kind}-0", "vdev_type": "{of_type}", "vdevs": {{{children}}}}}"#
    )
}

/// The dump of corpus freebsd15 (ZFS root) with MORE: what is mounted where,
/// and datasets like its zroot/home but for some fields and properties.
pub(super) fn freebsd_zfs_with(
    mounts: &[(&str, &str)],
    datasets: &[(&str, &[(&str, &str)], &[(&str, &str)])],
) -> Value {
    // autorewritten
    let mut v = corpus("freebsd15");
    let all = at_mut(&mut v, "storage.zfs.tools.datasets");
    let all = all.as_array_mut().unwrap();
    let is_home = |d: &&Value| s(d, "name").as_deref() == Some("zroot/home");
    let home = all.iter().find(is_home).unwrap().clone();
    for (name, fields, props) in datasets {
        let mut dataset = home.clone();
        dataset.put("name", *name);
        for (k, x) in *fields {
            let number = x.parse::<u64>().map(Value::UInt);
            dataset.put(k, number.unwrap_or_else(|_| Value::from(*x)));
        }
        let mut own = Obj::new();
        for (k, x) in *props {
            own.put(k, Obj::new().set("value", *x).set("source", "local"));
        }
        dataset.put("properties", own);
        all.push(dataset);
    }
    let all = at_mut(&mut v, "storage.mounts").as_array_mut().unwrap();
    for (at, dataset) in mounts {
        let mount = Obj::new()
            .set("target", *at)
            .set("source", *dataset)
            .set("fstype", "zfs")
            .set("options", "rw");
        all.push(mount.build());
    }
    v
}

// LUKS.

/// `luks_keyfile` with the swap in a LUKS1 container of its own, in
/// crypttab as Calamares names it (Linux Lite 8.2's layout), and
/// initramfs-tools's generator (EXTRA after it).
pub(super) fn luks_swap(generator: &str, extra: &str) -> String {
    // autorewritten
    const NAME: &str = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let container = r#""content": {"type": "crypto_LUKS", "usage": "crypto", "uuid": "c5c5c5c5-0000-4000-8000-000000000005", "label": null, "version": "1"}"#;
    let dm = format!(
        r#""dm_devices": [{{"name": "dm-2", "kind": "dm", "size_bytes": 1997586432, "slaves": ["vda2"], "holders": [], {BIOS_SWAP},
           "dm": {{"dm_name": "{NAME}", "mapper_path": "/dev/mapper/{NAME}", "target": "crypt", "crypt_type": "LUKS1"}}}},"#
    );
    let crypttab = format!(
        r#""crypttab": [{{"name": "{NAME}", "device": "UUID=c5c5c5c5-0000-4000-8000-000000000005", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}}, "#
    );
    let fstab = format!(
        r#",
      {{"spec": "/dev/mapper/{NAME}", "file": "none", "type": "swap", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "dm-2"}}"#
    );
    let initramfs = format!(r#""efi": null, "initramfs": {{"generator": "{generator}"{extra}}},"#);
    swapped_all(
        &sample::luks_keyfile(),
        &[
            (BIOS_SWAP, container),
            (r#""dm_devices": ["#, &dm),
            (r#""crypttab": ["#, &crypttab),
            (BIOS_SWAP_FSTAB, &fstab),
            (r#""efi": null,"#, &initramfs),
        ],
    )
}

pub(super) const DATA_UUID: &str = "da7ada7a-0000-4000-8000-000000000002";

/// A crypttab of one line, for the LUKS2 container on UNDER.
pub(super) fn data_crypttab(under: &str, key: Option<&str>, options: &[&str]) -> String {
    // autorewritten
    let line = Obj::new()
        .set("name", "data")
        .set("device", format!("UUID={DATA_UUID}"))
        .set("key_file", key.map_or(Value::Null, Value::from))
        .set(
            "options",
            Value::Arr(options.iter().map(|o| Value::from(*o)).collect()),
        )
        .set("resolves_to", under);
    format!(r#""crypttab": [{}]"#, line.build().compact())
}

/// A LUKS2 container's content, HEADER its further fields, each after a
/// comma.
pub(super) fn data_content(header: &str) -> String {
    format!(
        r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{DATA_UUID}", "label": null, "version": "2"{header}}}"#
    )
}

/// `bios_mbr` with vda2, its swap, a LUKS2 data container instead: open as
/// `data`, its ext4 on dm-0 at /srv, its crypttab line's key field KEY.
pub(super) fn data_luks(header: &str, key: Option<&str>, options: &[&str]) -> String {
    // autorewritten
    let container = format!(r#""size_bytes": 1999634432, {}"#, data_content(header));
    swapped_all(
        &sample::bios_mbr(),
        &[
            (BIOS_SWAP, &container),
            (
                r#""dm_devices": []"#,
                r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": [],
            "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 484096, "size_bytes": 1982857216, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 400000, "features": ["has_journal", "extent", "64bit"]},
            "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}]"#,
            ),
            (
                BIOS_SWAP_FSTAB,
                r#",
      {"spec": "/dev/mapper/data", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "dm-0"}"#,
            ),
            (r#""crypttab": null"#, &data_crypttab("vda2", key, options)),
        ],
    )
}

/// crypttab's key file for `data_luks`'s container.
pub(super) const DATA_KEY: Option<&str> = Some("/etc/keys/data.key");

/// load's option that gives a key for it.
pub(super) const DATA_KEY_GIVEN: &[&str] = &["--key-file", "data=/root/pass"];

/// `data_luks` as LUKS1, crypttab's options "luks".
pub(super) fn data_luks1(header: &str, key: Option<&str>) -> Value {
    let mut v = json(&data_luks(header, key, &["luks"]));
    let version = "storage.disks.0.partitions.1.content.version";
    set(&mut v, version, "1");
    v
}

/// `bios_mbr` with a LUKS2 container on vda2, HEADER's, that was closed when
/// the dump was made: crypttab doesn't open it at boot.
pub(super) fn closed_data_luks(header: &str) -> String {
    // autorewritten
    let crypttab = data_crypttab("vda2", None, &["luks", "noauto"]);
    swapped_all(
        &sample::bios_mbr(),
        &[
            (BIOS_SWAP_FSTAB, ""),
            (BIOS_SWAP, &data_content(header)),
            (r#""crypttab": null"#, &crypttab),
        ],
    )
}

/// V, a dump of `data_luks`, made with --keep-luks-header vda2.
pub(super) fn keep_data_header(v: &mut Value) {
    let kept = json(&format!(
        r#"[{{"device": "vda2", "uuid": "{DATA_UUID}", "file": "luks2-header-{DATA_UUID}.img", "bytes": 16777216, "sha256": "{}"}}]"#,
        "0".repeat(64)
    ));
    set(v, "storage.luks_headers", kept);
}

/// What `data_luks` takes for a LUKS2 header whose JSON area the dump
/// couldn't read: the binary header's fields and why (probe/luks.rs).
pub(super) const LUKS2_UNREAD: &str = r#", "header_size": 16384, "sequence_id": 7, "subsystem": "tagged", "checksum_algorithm": "sha256", "json_error": "unexpected character at 0", "secondary_header": true"#;

pub(super) const ARGON2_SLOT0: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": 4, "kdf_memory": 1048576, "kdf_cpus": 4}"#;

pub(super) const PBKDF2_SLOT1: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 2000000}"#;

/// Debian 13's GRUB, which opens PBKDF2 keyslots only.
pub(super) const GRUB_212: Option<&str> = Some("2.12-9+deb13u4");

/// A LUKS2 root (holding /boot) with keyslots SLOTS, crypttab's key file
/// KEY (or none: a typed passphrase).  GRUB: the version of the source's
/// grub2-common ("" for none recorded), with `GRUB_ENABLE_CRYPTODISK=y`; None
/// when GRUB doesn't read /boot through it.
pub(super) fn grub_luks_layout(slots: &str, key: Option<&str>, grub: Option<&str>) -> String {
    // autorewritten
    let header =
        format!(r#""label": null, "version": "2", "keyslots": [{slots}], "tokens": []}}, "x""#);
    let mut t = swapped_all(
        &sample::luks_keyfile(),
        &[
            (r#""label": null, "version": "2"}, "x""#, &header),
            // / holds /boot: no file system of its own for it.
            (BIOS_BOOT_FSTAB, ""),
            (
                r#""mounts": []"#,
                r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
            ),
        ],
    );
    if key.is_none() {
        let key = r#""key_file": "/etc/keys/root.key""#;
        t = swapped(&t, key, r#""key_file": null"#);
    }
    let packages = match grub {
        None => return t,
        Some("") => String::new(),
        Some(v) => format!(r#""packages": {{"grub2-common": "{v}"}}, "#),
    };
    let grub = format!(
        r#"{packages}"grub": {{"default_grub": {{"GRUB_ENABLE_CRYPTODISK": "y"}}, "debconf""#
    );
    swapped(&t, r#""grub": {"debconf""#, &grub)
}
