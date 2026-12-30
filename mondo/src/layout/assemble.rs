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

fn disk(work: &Work<'_>, d: &Disk) -> Value {
    let id = if d.gpt { "disk_guid" } else { "disk_signature" };
    let mut table = Obj::new().set("type", if d.gpt { "gpt" } else { "dos" });
    table.put_some("first_usable_lba", d.first_usable());
    let table = table.set(id, d.id.as_str());
    let parts: Vec<Value> = d.parts.iter().map(|p| part(work, p)).collect();
    let code = d.grub.then(|| Obj::new().set("kind", "grub2").build());
    Obj::new()
        .set("name", d.name.as_str())
        .set("size_bytes", d.bytes)
        .set("logical_sector_size", d.sector)
        // `load` would match a disk by these.
        .set("model", Value::Null)
        .set("serial", Value::Null)
        .set("wwid", Value::Null)
        .set("content", Value::Null)
        .set("boot_code", code)
        .set("partition_table", table)
        .set("partitions", parts)
        .build()
}

fn part(work: &Work<'_>, p: &Part) -> Value {
    let mut o = Obj::new()
        .set("name", p.name.as_str())
        .set("number", u64::from(p.number))
        .set("start_lba", p.start)
        .set("sectors", p.sectors)
        .set("type", p.kind.as_str())
        .set("bootable", p.active);
    o.put_some("uuid", p.uuid.as_deref());
    o.put_some("partlabel", p.label.as_deref());
    // Without the key `load` makes no file system and says nothing.
    o.set("content", content(work.contents.get(&p.name)))
        .build()
}

fn content(c: Option<&Content>) -> Value {
    let Some(c) = c else {
        return Value::Null;
    };
    let mut o = Obj::new()
        .set("type", c.kind.as_str())
        .set("uuid", c.uuid.as_str());
    if c.kind == "LVM2_member" {
        return o.build();
    }
    o.put("label", c.label.as_deref());
    // None is what these are made with; of ext and XFS it isn't so.
    let none = matches!(c.kind.as_str(), "btrfs" | "f2fs" | "nilfs2");
    if none || !c.features.is_empty() {
        o.put("features", c.features.clone());
    }
    if c.kind == btrfs::KIND {
        o.put("compat_ro_features", c.compat_ro.clone());
        o.put_some("checksum", c.checksum);
    }
    let bytes = if c.kind == btrfs::KIND {
        "total_bytes"
    } else {
        "size_bytes"
    };
    for (key, value) in [
        ("block_size", c.block_size),
        ("inode_size", c.inode_size),
        ("inodes", c.inodes),
        ("blocks", c.blocks),
        ("free_blocks", c.free_blocks),
        ("reserved_blocks", c.reserved_blocks),
        ("fat_bits", c.fat_bits),
        ("sectors_per_cluster", c.cluster),
        ("node_size", c.node_size),
        ("sector_size", c.sector_size),
        ("blocks_per_segment", c.blocks_per_segment),
        ("reserved_segments_percentage", c.reserved),
        (bytes, c.bytes),
    ] {
        o.put_some(key, value);
    }
    if c.env_block {
        o.put("grub_env_block", Obj::new().build());
    }
    if c.kind == "swap" {
        // x86-64 has no other.
        o.put("page_size", 4096u64);
    }
    o.build()
}

fn volume(work: &Work<'_>, l: &Lv) -> Value {
    let c = work.contents.get(&l.name);
    // A list, as in a dump.
    let mounted = c.into_iter().flat_map(Content::mounts);
    let mounted: Vec<String> = mounted.cloned().collect();
    Obj::new()
        .set("name", l.name.as_str())
        .set("size_bytes", l.bytes)
        .set("content", content(c))
        .set("slaves", l.slaves.clone())
        .set("mounted_at", mounted)
        .set(
            "dm",
            Obj::new()
                .set("dm_name", l.dm_name.as_str())
                .set("mapper_path", format!("/dev/mapper/{}", l.dm_name))
                .set("target", "lvm")
                .set("vg", l.vg.as_str())
                .set("lv", l.volume.as_str()),
        )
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
