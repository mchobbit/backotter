//! The finished JSON: the layout's keys in one order, and its `mondo` block.

use super::boot::Boot;
use super::btrfs;
use super::disks::{Disk, Part};
use super::fs::Content;
use super::make::Work;
use super::volumes::Lv;
use super::{Answers, Open, OpenKind, Origin, Whence};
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

fn mondo(work: &Work<'_>, answers: &Answers) -> Value {
    let facts = work.facts;
    let disk = |d: &Disk| {
        Obj::new()
            .set("name", d.name.as_str())
            .set("size_bytes", d.bytes)
            .set("model", d.model.as_deref().map(|m| show(m.as_bytes())))
            .build()
    };
    let note = |code: &str, text: &str| Obj::new().set("code", code).set("text", text).build();
    let notes = facts.notes.iter().chain(&work.marks.notes);
    // An empty line is as good as none.
    let pretty = facts.os_release.here().and_then(|o| o.get("PRETTY_NAME"));
    let pretty = pretty.filter(|p| !p.trim().is_empty());
    Obj::new()
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set(
            "backup",
            Obj::new()
                .set("serial", facts.serial.as_deref())
                .set("made", facts.made.as_deref())
                .set("system", pretty.map(|p| show(p.as_bytes())))
                .set("records_sha256", facts.records_sha256.as_str()),
        )
        .set("grade", work.grade.clone())
        .set("answers", answers.list())
        .set(
            "values",
            work.marks.values.iter().map(origin).collect::<Vec<_>>(),
        )
        .set("open", work.marks.open.iter().map(open).collect::<Vec<_>>())
        .set(
            "notes",
            notes.map(|n| note(n.code, &n.text)).collect::<Vec<_>>(),
        )
        .set("disks", work.disks.iter().map(disk).collect::<Vec<_>>())
        .set("accepted", Value::Null)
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

fn origin(v: &Origin) -> Value {
    Obj::new()
        .set("path", v.path.as_str())
        .set("from", whence(v.from))
        .set("source", v.source.as_str())
        .set("checked_by", v.checked_by.clone())
        .build()
}

fn open(o: &Open) -> Value {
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
