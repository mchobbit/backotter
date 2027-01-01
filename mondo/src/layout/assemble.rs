//! The finished JSON: the layout's keys in one order, and its `mondo` block.

use super::boot::Boot;
use super::btrfs;
use super::disks::{Disk, Part};
use super::facts::Facts;
use super::fs::Content;
use super::make::Work;
use super::volumes::Lv;
use super::{Answers, Note, Open, OpenKind, Origin, Whence};
use crate::entry::show;
use crate::json::{Obj, Value};

/// The format of a layout with something in it that nobody has accepted, which
/// bko-holt refuses to load.
pub const DRAFT: &str = "bko-mondo-draft";
/// bko-holt's own.
pub const READY: &str = "bko-holt";
/// `mondo.schema`.  1 had no draft.
pub const SCHEMA: u64 = 2;

/// The layout and its `mondo` block.
pub(super) fn layout(work: &Work<'_>, boot: Boot, answers: &Answers) -> Value {
    // autorewritten
    let disks: Vec<Value> = work.disks.iter().map(|d| disk(work, d)).collect();
    let volumes: Vec<Value> = work.volumes.lvs.iter().map(|lv| volume(work, lv)).collect();
    let groups = work.volumes.groups.clone();
    let sources = btrfs::sources(work, &boot.refs.mounts);
    let storage = Obj::new()
        .set("disks", disks)
        .set("dm_devices", volumes)
        .set("lvm", Obj::new().set("volume_groups", groups))
        .set_some("btrfs", unless_empty(btrfs::section(work)))
        .set_some("backup_sources", unless_empty(sources))
        .set("fstab", boot.refs.fstab)
        .set("mounts", boot.refs.mounts)
        .set("swaps", boot.refs.swaps);
    Obj::new()
        .set("format", format(work, answers))
        .set("schema", 1u64)
        .set("privileged", true)
        .set("host", boot.host)
        .set("os", boot.os)
        .set("firmware", boot.firmware)
        .set("storage", storage)
        .set("boot", boot.section)
        .set("mondo", mondo(work, answers))
        .build()
}

/// LIST, for a key that is there only with something in it.
fn unless_empty(list: Vec<Value>) -> Option<Vec<Value>> {
    (!list.is_empty()).then_some(list)
}

/// A draft, which nothing loads, if the user has something to accept: an open
/// point, or an answer (`--set`).
fn format(work: &Work<'_>, answers: &Answers) -> &'static str {
    if work.marks.open.is_empty() && answers.0.is_empty() {
        READY
    } else {
        DRAFT
    }
}

/// Brings LAYOUT up to date with the open points of WORK: `room` finds one only
/// by looking at the layout.
pub(super) fn opened(layout: &mut Value, work: &Work<'_>, answers: &Answers) {
    layout.put("format", format(work, answers));
    layout.put("mondo", mondo(work, answers));
}

/// One of `storage.disks`.
fn disk(work: &Work<'_>, d: &Disk) -> Value {
    // autorewritten
    let (kind, id) = if d.gpt {
        ("gpt", "disk_guid")
    } else {
        ("dos", "disk_signature")
    };
    let table = Obj::new()
        .set("type", kind)
        .set_some("first_usable_lba", d.first_usable())
        .set(id, d.id.as_str());
    let parts: Vec<Value> = d.parts.iter().map(|p| part(work, p)).collect();
    Obj::new()
        .set("name", d.name.as_str())
        .set("size_bytes", d.bytes)
        .set("logical_sector_size", d.sector)
        // `load` would match a disk by these three.
        .set("model", Value::Null)
        .set("serial", Value::Null)
        .set("wwid", Value::Null)
        .set("content", Value::Null)
        .set("boot_code", d.grub.then(|| Obj::new().set("kind", "grub2")))
        .set("partition_table", table)
        .set("partitions", parts)
        .build()
}

fn part(work: &Work<'_>, p: &Part) -> Value {
    // autorewritten
    Obj::new()
        .set("name", p.name.as_str())
        .set("number", p.number)
        .set("start_lba", p.start)
        .set("sectors", p.sectors)
        .set("type", p.kind.as_str())
        .set("bootable", p.active)
        .set_some("uuid", p.uuid.as_deref())
        .set_some("partlabel", p.label.as_deref())
        // Null if there is none.  `load` makes no file system then either, but
        // says so if something mounts the partition; without the key it says
        // nothing.
        .set("content", work.contents.get(&p.name).map(content))
        .build()
}

/// One of `storage.dm_devices`.
fn volume(work: &Work<'_>, lv: &Lv) -> Value {
    // autorewritten
    let on_it = work.contents.get(&lv.name);
    let mounts: Vec<&String> = on_it.into_iter().flat_map(Content::mounts).collect();
    let dm = Obj::new()
        .set("dm_name", lv.dm_name.as_str())
        .set("mapper_path", format!("/dev/mapper/{}", lv.dm_name))
        .set("target", "lvm")
        .set("vg", lv.vg.as_str())
        .set("lv", lv.volume.as_str());
    Obj::new()
        .set("name", lv.name.as_str())
        .set("size_bytes", lv.bytes)
        .set("content", on_it.map(content))
        .set("slaves", lv.slaves.clone())
        // A list, as in a dump.
        .set("mounted_at", mounts)
        .set("dm", dm)
        .build()
}

/// What is on a partition or a volume.  A value that isn't known has no key,
/// but for the label, which is null.
fn content(c: &Content) -> Value {
    // autorewritten
    let kind = c.kind.as_str();
    let base = Obj::new().set("type", kind).set("uuid", c.uuid.as_str());
    if kind == "LVM2_member" {
        return base.build();
    }
    let is_btrfs = kind == btrfs::KIND;
    // An empty list says that these three are made with none.  ext and XFS always
    // have some, and FAT and swap have no such key.
    let may_have_none = is_btrfs || matches!(kind, "f2fs" | "nilfs2");
    let features = (may_have_none || !c.features.is_empty()).then(|| c.features.clone());
    let size = if is_btrfs {
        "total_bytes"
    } else {
        "size_bytes"
    };
    base.set("label", c.label.as_deref())
        .set_some("features", features)
        .set_some("compat_ro_features", is_btrfs.then(|| c.compat_ro.clone()))
        .set_some("checksum", c.checksum.filter(|_| is_btrfs))
        .set_some("block_size", c.block_size)
        .set_some("inode_size", c.inode_size)
        .set_some("inodes", c.inodes)
        .set_some("blocks", c.blocks)
        .set_some("free_blocks", c.free_blocks)
        .set_some("reserved_blocks", c.reserved_blocks)
        .set_some("fat_bits", c.fat_bits)
        .set_some("sectors_per_cluster", c.cluster)
        .set_some("node_size", c.node_size)
        .set_some("sector_size", c.sector_size)
        .set_some("blocks_per_segment", c.blocks_per_segment)
        .set_some("reserved_segments_percentage", c.reserved)
        .set_some(size, c.bytes)
        .set_some("grub_env_block", c.env_block.then(Obj::new))
        // x86-64 has no other.
        .set_some("page_size", (kind == "swap").then_some(4096u64))
        .build()
}

/// What bko-mondo says of the layout: which backup it is from, and what of it is
/// sure.
fn mondo(work: &Work<'_>, answers: &Answers) -> Value {
    // autorewritten
    let marks = &work.marks;
    let notes = work.facts.notes.iter().chain(&marks.notes);
    Obj::new()
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("backup", backup(work.facts))
        .set("grade", work.grade.clone())
        .set("answers", answers.list())
        .set("values", list(&marks.values, origin))
        .set("open", list(&marks.open, open))
        .set("notes", list(notes, note))
        .set("disks", list(&work.disks, old_disk))
        .set("accepted", Value::Null)
        .build()
}

fn list<T>(all: impl IntoIterator<Item = T>, one: fn(T) -> Value) -> Vec<Value> {
    all.into_iter().map(one).collect()
}

/// Which backup it is.
fn backup(facts: &Facts) -> Value {
    // autorewritten
    let release = facts.os_release.here();
    // An empty line is as good as none.
    let system = release
        .and_then(|r| r.get("PRETTY_NAME"))
        .filter(|name| !name.trim().is_empty());
    Obj::new()
        .set("serial", facts.serial.as_deref())
        .set("made", facts.made.as_deref())
        .set("system", system.map(|name| show(name.as_bytes())))
        .set("records_sha256", facts.records_sha256.as_str())
        .build()
}

/// With its model, which `disk` leaves out: by that the user finds it.
fn old_disk(d: &Disk) -> Value {
    Obj::new()
        .set("name", d.name.as_str())
        .set("size_bytes", d.bytes)
        .set("model", d.model.as_deref().map(|m| show(m.as_bytes())))
        .build()
}

fn note(n: &Note) -> Value {
    Obj::new()
        .set("code", n.code)
        .set("text", n.text.as_str())
        .build()
}

fn origin(v: &Origin) -> Value {
    Obj::new()
        .set("path", v.path.as_str())
        .set("from", whence(v.from))
        .set("source", v.source.as_str())
        .set("checked_by", v.checked_by.clone())
        .build()
}

fn open(o: &Open) -> Value {
    // autoreviewed: original kept
    let kind = match o.kind {
        OpenKind::Guess => "guess",
        OpenKind::LeftOut => "left_out",
        OpenKind::Answer => "answer",
        OpenKind::Unproven => "unproven",
        OpenKind::Possible => "possible",
    };
    Obj::new()
        .set("code", o.code)
        .set("level", o.level.name())
        .set("kind", kind)
        .set("paths", o.paths.clone())
        .set("from", whence(o.from))
        .set("source", o.source.as_str())
        .set("what", o.what.as_str())
        .set("why", o.why.as_str())
        .set("risk", o.risk.as_str())
        .set("change", o.change.clone())
        .build()
}

fn whence(from: Whence) -> &'static str {
    match from {
        Whence::Record => "record",
        Whence::File => "file",
        Whence::Log => "log",
        Whence::Derived => "derived",
        Whence::Default => "default",
        Whence::User => "user",
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Found, Note};
    use super::{DRAFT, READY, SCHEMA};
    use crate::json::{Value, parse};

    /// V has WANT at PATH, with the same keys in the same order.
    #[track_caller]
    fn is(v: &Value, path: &str, want: &str) {
        let want = parse(want).unwrap().compact();
        assert_eq!(at(v, path).compact(), want, "{path}");
    }

    fn keys(v: &Value, path: &str) -> String {
        let all = at(v, path).as_object().unwrap().iter();
        all.map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_layout_has_its_keys_in_one_order() {
        // autorewritten
        // Layouts that were saved before have these.
        assert_eq!((DRAFT, READY, SCHEMA), ("bko-mondo-draft", "bko-holt", 2));
        let mut v = made(&rlvm(), &[]);
        for (path, want) in [
            ("/os/id", r#""rocky""#),
            ("/storage/lvm/volume_groups/0/name", r#""rl_rocky10-lvm""#),
            ("/storage/fstab/1/file", r#""/boot""#),
            ("/storage/mounts/1/target", r#""/boot""#),
            ("/storage/swaps/0/file", r#""/dev/dm-1""#),
            ("/boot/package_db", r#""rpm""#),
        ] {
            is(&v, path, want);
        }
        for long in ["/os", "/storage", "/boot", "/mondo"] {
            set(&mut v, long, 0u64);
        }
        let want = r#"{"format": "bko-mondo-draft", "schema": 1, "privileged": true,
            "host": {"hostname": "rocky10-lvm"}, "os": 0, "firmware": {"mode": "bios"},
            "storage": 0, "boot": 0, "mondo": 0}"#;
        is(&v, "", want);

        let root = ("/", "subvol=@", "subvol=/@");
        let by_hand = ("/srv", "", "subvol=/@srv");
        for (f, some) in [
            (deb(), ""),
            (on_btrfs(&[root]), "btrfs "),
            (on_btrfs(&[root, by_hand]), "btrfs backup_sources "),
        ] {
            let v = made(&f, &[]);
            let want = format!("disks dm_devices lvm {some}fstab mounts swaps");
            assert_eq!(keys(&v, "/storage"), want);
            is(&v, "/storage/dm_devices", "[]");
            if some.contains("sources") {
                is(&v, "/storage/btrfs/0/devices", r#"["vda3"]"#);
                is(&v, "/storage/backup_sources/2/path", r#""/srv""#);
            }
        }
    }

    #[test]
    fn a_disk_with_an_mbr_and_one_with_a_gpt() {
        // autorewritten
        let mut old = deb();
        vda(&mut old).model = Some("QEMU".into());
        let old_want = r#"[{"name": "vda", "size_bytes": 17179869184, "logical_sector_size": 512,
            "model": null, "serial": null, "wwid": null, "content": null,
            "boot_code": {"kind": "grub2"},
            "partition_table": {"type": "dos", "disk_signature": "6fbfc5db"}, "partitions": [
            {"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 1998848,
             "type": "0x83", "bootable": true, "content": "ext4"},
            {"name": "vda2", "number": 2, "start_lba": 2000896, "sectors": 3999744,
             "type": "0x82", "bootable": false, "content": {"type": "swap",
             "uuid": "652d9ab8-3955-4d1b-9641-56440532510d", "label": null, "page_size": 4096}},
            {"name": "vda3", "number": 3, "start_lba": 6000640, "sectors": 27551744,
             "type": "0x83", "bootable": false, "content": "ext4"}]}]"#;
        let mut new = ubuefi();
        here(&mut new.fstab)[0].spec = "PARTLABEL=Root".into();
        here(&mut new.fstab)[1].spec = "PARTUUID=0e2eb5c8-0d05-4a6e-9d7b-000000000002".into();
        let new_want = r#"[{"name": "vda", "size_bytes": 17179869184, "logical_sector_size": 512,
            "model": null, "serial": null, "wwid": null, "content": null, "boot_code": null,
            "partition_table": {"type": "gpt", "first_usable_lba": 2048,
             "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"}, "partitions": [
            {"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 1562624,
             "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "bootable": false,
             "uuid": "0e2eb5c8-0d05-4a6e-9d7b-000000000002", "content": {"type": "vfat",
             "uuid": "DF75-11F7", "label": null, "fat_bits": 32, "sectors_per_cluster": 8}},
            {"name": "vda2", "number": 2, "start_lba": 1564672, "sectors": 31987712,
             "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "bootable": false,
             "partlabel": "Root", "content": "ext4"}]}]"#;
        // An ext4 is in the next test.
        for (f, ext4, want) in [(old, &[0, 2][..], old_want), (new, &[1], new_want)] {
            let mut v = made(&f, &[]);
            for i in ext4 {
                let content = format!("/storage/disks/0/partitions/{i}/content");
                set(&mut v, &content, "ext4");
            }
            is(&v, "/storage/disks", want);
        }
    }

    #[test]
    fn each_file_system_has_its_own_keys() {
        // autorewritten
        for want in [
            r#"{"type": "ext4", "uuid": "ROOT", "label": "top", "features": ["has_journal",
            "ext_attr", "resize_inode", "dir_index", "filetype", "extent", "64bit", "flex_bg",
            "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize", "metadata_csum"],
            "block_size": 4096, "inode_size": 256, "inodes": 861568, "blocks": 3443968,
            "free_blocks": 2880017, "reserved_blocks": 172198}"#,
            r#"{"type": "xfs", "uuid": "ROOT", "label": "top", "features": ["lazysbcount", "attr2",
            "projid32bit", "crc", "finobt", "reflink", "inobtcount", "ftype", "sparse", "bigtime"],
            "block_size": 4096, "blocks": 3443968, "free_blocks": 2959450}"#,
            r#"{"type": "f2fs", "uuid": "ROOT", "label": "top", "features": [],
            "block_size": 4096, "blocks": 3443968}"#,
            r#"{"type": "nilfs2", "uuid": "ROOT", "label": "top", "features": [],
            "block_size": 4096, "blocks_per_segment": 2048, "reserved_segments_percentage": 5,
            "size_bytes": 14106492928}"#,
            r#"{"type": "btrfs", "uuid": "ROOT", "label": "top", "features": ["extended_iref",
            "skinny_metadata", "no_holes"], "compat_ro_features": [], "checksum": "crc32c",
            "node_size": 16384, "sector_size": 4096, "total_bytes": 14106492928,
            "grub_env_block": {}}"#,
        ] {
            let mut f = deb();
            let kind = parse(want).unwrap();
            let kind = kind.get_str("type").unwrap();
            if kind != "ext4" {
                // The old one of btrfs, which is no feature.
                root_is(&mut f, kind, "rw,space_cache");
            }
            // GRUB's own block is in the file system that has `/boot`.
            f.env_block = Found::Here("512+1".into());
            here(&mut f.mountlist).retain(|r| r.mount != "/boot");
            here(&mut f.mounts).retain(|m| m.target != "/boot");
            here(&mut f.fstab).retain(|l| l.file != "/boot");
            here(&mut f.fstab)[0].spec = "LABEL=top".into();
            let content = "/storage/disks/0/partitions/2/content";
            is(&made(&f, &[]), content, &want.replace("ROOT", ROOT));
        }
    }

    #[test]
    fn volumes_and_what_they_lie_on() {
        // autorewritten
        let mut f = rlvm();
        let v = made(&f, &[]);
        // Nothing is made on the first, and on the last only the group.
        is(&v, "/storage/disks/0/partitions/0/content", "null");
        let pv = format!(r#"{{"type": "LVM2_member", "uuid": "{PV}"}}"#);
        is(&v, "/storage/disks/0/partitions/2/content", &pv);
        let swap = r#"{"name": "dm-1", "size_bytes": 1719664640, "content": {"type": "swap",
            "uuid": "b045d99f-7cde-44c8-a429-cfdb710efa38", "label": null, "page_size": 4096},
            "slaves": ["vda3"], "mounted_at": [], "dm": {"dm_name": "rl_rocky10--lvm-swap",
            "mapper_path": "/dev/mapper/rl_rocky10--lvm-swap", "target": "lvm",
            "vg": "rl_rocky10-lvm", "lv": "swap"}}"#;
        is(&v, "/storage/dm_devices/1", swap);

        // Two subvolumes of one btrfs.
        root_is(&mut f, "btrfs", "rw,subvol=/@");
        here(&mut f.fstab)[0].options = "subvol=@".into();
        line(&mut f, &format!("UUID={XROOT} /home btrfs subvol=@home"));
        mount(&mut f, &format!("{LV_ROOT} /home btrfs rw,subvol=/@home"));
        let v = made(&f, &[]);
        is(&v, "/storage/dm_devices/0/mounted_at", r#"["/", "/home"]"#);
        let root = r#"{"type": "btrfs", "uuid": "ed2eba30-f65c-4d0c-a038-a32055e08142",
            "label": null, "features": ["extended_iref", "skinny_metadata", "no_holes"],
            "compat_ro_features": ["free_space_tree"], "checksum": "crc32c",
            "node_size": 16384, "sector_size": 4096, "total_bytes": 14382268416}"#;
        is(&v, "/storage/dm_devices/0/content", root);

        // Two disks, and on a volume what `load` can't make.
        let mut f = rlvm();
        data_group(&mut f, "data", &["old"]);
        row(&mut f, "/dev/mapper/data-old /srv ntfs3 lvm");
        let v = made(&f, &["vdb.use=yes"]);
        is(&v, "/storage/dm_devices/2/content", "null");
        for disks in ["/storage/disks", "/mondo/disks"] {
            is(&v, &format!("{disks}/0/name"), r#""vda""#);
            is(&v, &format!("{disks}/1/name"), r#""vdb""#);
        }
    }

    #[test]
    fn the_mondo_block_tells_of_the_backup() {
        // autorewritten
        let mut f = deb();
        f.records_sha256 = "ab12".into();
        let (code, text) = ("first", "of the facts".into());
        f.notes.push(Note { code, text });
        vda(&mut f).model = Some("QEMU \\ \u{7}".into());
        let mut v = made(&f, &["vda1.start=2048", "vda.table=dos"]);
        // The layout's own notes come after those of the facts.
        let notes = v.arr_at(&["mondo", "notes"]);
        assert_eq!(notes[1].get_str("code"), Some("disk_left_out"));
        let first = notes[0].clone();
        set(&mut v, "/mondo/notes", vec![first]);
        // These two are in the next test.
        set(&mut v, "/mondo/values", "long");
        set(&mut v, "/mondo/open", "long");
        let want = r#"{"schema": 2, "version": "VERSION", "backup": {"serial": "deb-1",
             "made": "Tue Dec 22 06:19:58 AM UTC 2026", "system": "Debian GNU/Linux 12 (bookworm)",
             "records_sha256": "ab12"}, "grade": {"name": "proven",
             "text": "Restores of this system from Mondo backups have been tested."},
            "answers": ["vda.table=dos", "vda1.start=2048"], "values": "long", "open": "long",
            "notes": [{"code": "first", "text": "of the facts"}],
            "disks": [{"name": "vda", "size_bytes": 17179869184, "model": "QEMU \\\\ \\007"}],
            "accepted": null}"#;
        let want = want.replace("VERSION", env!("CARGO_PKG_VERSION"));
        is(&v, "/mondo", &want);

        // What isn't known is null.
        (f.serial, f.made) = (None, None);
        vda(&mut f).model = None;
        for (name, system) in [(" \t", "null"), ("", "null"), ("A\u{7}", r#""A\\007""#)] {
            here(&mut f.os_release).set("PRETTY_NAME", name.into());
            let v = made(&f, &[]);
            is(&v, "/mondo/backup/system", system);
            is(&v, "/mondo/answers", "[]");
            for path in ["backup/serial", "backup/made", "disks/0/model"] {
                is(&v, &format!("/mondo/{path}"), "null");
            }
        }
    }

    #[test]
    fn values_and_open_points_tell_where_they_are_from() {
        // autorewritten
        let mut f = deb();
        f.mke2fs = Found::Absent;
        mount(&mut f, "/home/.ecryptfs/ann/.Private /home/ann ecryptfs rw");
        f.names.sets.insert(vec!["usr".into()], 5000);
        here(&mut f.os_release).set("VERSION_CODENAME", "bullseye".into());
        let v = made(&f, &["vda.sectors=33554430"]);
        // In this order, with others between them.
        let mut values = v.arr_at(&["mondo", "values"]).iter();
        for want in [
            r#"disks/0/size_bytes","from":"user","source":"--set","checked_by":[]"#,
            r#"disks/0/partitions/0/start_lba","from":"log","source":"fdisk in Mondo's log","checked_by":[]"#,
            r#"disks/0/partitions/2/content/type","from":"record","source":"mountlist.txt","checked_by":["mount","fstab"]"#,
            r#"disks/0/partitions/2/content/blocks","from":"derived","source":"the device's size","checked_by":[]"#,
            r#"disks/0/partitions/2/content/features","from":"default","source":"the usual ones","checked_by":[]"#,
            r#"fstab/0/resolves_to","from":"file","source":"/etc/fstab","checked_by":[]"#,
        ] {
            let want = format!(r#"{{"path":"/storage/{want}}}"#);
            assert!(values.any(|o| o.compact() == want), "{want}");
        }

        let words = |o: &Value| {
            let all = ["code", "level", "kind", "from"].map(|k| o.get_str(k).unwrap());
            all.join(" ")
        };
        let open = v.arr_at(&["mondo", "open"]).iter().map(words);
        let want = [
            "overruled stop answer user",
            "ext_features start guess default",
            "encrypted_home loss left_out log",
            "system_unproven start unproven derived",
            // By `opened`, when the layout was there already.
            "may_not_fit stop possible derived",
        ];
        assert_eq!(open.collect::<Vec<_>>(), want);
        let all = "format schema privileged host os firmware storage boot mondo";
        assert_eq!(keys(&v, ""), all);
        is(&v, "/format", r#""bko-mondo-draft""#);
        let want = r#"{"code": "overruled", "level": "stop", "kind": "answer",
            "paths": ["/storage/disks/0/size_bytes"], "from": "user", "source": "--set",
            "what": "vda.sectors is 33554430, as you say; the backup says 33554432",
            "why": "you gave --set vda.sectors=33554430; the other value is from fdisk in Mondo's log",
            "risk": "a disk that would do may be refused as too small, or one too small taken",
            "change": ["vda.sectors=33554432"]}"#;
        is(&v, "/mondo/open/0", want);
    }
}
