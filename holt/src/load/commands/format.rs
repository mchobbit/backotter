//! The format stage: which device gets which filesystem.

use super::Builder;
use super::cmd::{Cmd, OnMark, write_bytes};
use super::ext::{ext_bigalloc_problem, ext_orphan_note, ext_size_problem, mke2fs};
use super::fat::{fat_backup_boot, mkfs_fat_on};
use super::mkfs::{
    F2FS_MOST, grub_env_block, jfs_tune, jfs_version1, mkfs_bcachefs, mkfs_btrfs, mkfs_f2fs,
    mkfs_jfs, mkfs_nilfs2, mkswap, nilfs_tune,
};
use super::names::{num, s};
use super::xfs::{mkfs_xfs, xfs_group_past_fs, xfs_made, xfs_one_group_left};
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::{Disk, TableKind};

/// Contents assemble makes, not format.
pub(crate) const MADE_BY_ASSEMBLE: [&str; 6] = [
    "linux_raid_member",
    "crypto_LUKS",
    "LVM2_member",
    "zfs_member",
    "xfs_external_log",
    "geli",
];

/// Whether `format` makes nothing of a content for its kind alone, on a
/// system of the family FAM (none: Linux): NTFS and exFAT, whose device it
/// leaves empty; swap on a system other than Linux, which needs no format;
/// what another system has beside `FreeBSD` (`beside_freebsd`);
/// and a FAT whose bytes the partition stage has written (IMAGED: its
/// partition's `esp_image`).
pub(in crate::load) fn passed_over(
    c: &Value,
    fam: Option<crate::other::Family>,
    imaged: bool,
) -> bool {
    if crate::other::geom::is_foreign(fam, c) {
        return true;
    }
    match maker("", c, fam) {
        Ok(Maker::LeftEmpty) => true,
        Ok(Maker::Swap) => fam.is_some_and(|f| !f.on_linux()),
        Ok(Maker::Fat) => imaged,
        _ => false,
    }
}

/// What format makes a content with (`maker`), and what of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Maker {
    Ext,
    Xfs,
    Btrfs,
    Fat,
    F2fs,
    Bcachefs,
    Nilfs2,
    Jfs,
    Swap,
    Redoxfs,
    Befs,
    Hammer2,
    Ufs,
    /// Not made, and not refused: a note says that it is left empty.
    LeftEmpty,
}

/// What format makes the content C of the source device SRC with, on a
/// system of the family FAM (none: Linux), or the plan's problem where it is
/// one load can't make at all, whatever its features.
fn maker(src: &str, c: &Value, fam: Option<crate::other::Family>) -> Result<Maker, Problem> {
    let refuse = |what: &str, text: String| {
        Err(Problem::new(ProblemCode::Unsupported, text).with("what", what))
    };
    let ty = s(c, "type").unwrap_or_default();
    Ok(match ty.as_str() {
        "ext2" | "ext3" | "ext4" => Maker::Ext,
        "xfs" => Maker::Xfs,
        "btrfs" => Maker::Btrfs,
        "vfat" | "msdos" => Maker::Fat,
        "f2fs" => Maker::F2fs,
        "bcachefs" => {
            if c.get("encrypted").and_then(Value::as_bool) == Some(true) {
                return refuse(
                    "bcachefs_encrypted",
                    format!("{src}: encrypted bcachefs isn't one bko-holt load can make"),
                );
            }
            // No devices: no bcachefs writes that.  An older dump took a
            // bcache superblock (whose magic bcachefs's first versions kept)
            // for bcachefs (audit r2stacks-4).
            match num(c, "nr_devices").unwrap_or(1) {
                0 => {
                    return refuse(
                        "bcache",
                        format!(
                            "{src}: the dump records bcachefs with no devices (nr_devices 0), which is most likely a bcache device (the block-layer cache, not bcachefs) that this dump's bko-holt took for bcachefs: bko-holt load can't make bcache, and won't format it as bcachefs; dump again with this bko-holt to see what it is"
                        ),
                    );
                }
                1 => Maker::Bcachefs,
                _ => {
                    return refuse(
                        "bcachefs_multi_device",
                        format!(
                            "{src}: bcachefs on more than one device isn't one bko-holt load can make"
                        ),
                    );
                }
            }
        }
        "nilfs2" => Maker::Nilfs2,
        "jfs" if c.get("external_log").and_then(Value::as_bool) == Some(true) => {
            return refuse(
                "jfs_external_log",
                format!("{src}: JFS with an external log isn't one bko-holt load can make"),
            );
        }
        "jfs" => Maker::Jfs,
        "swap" => Maker::Swap,
        "ntfs" | "exfat" => Maker::LeftEmpty,
        "redoxfs" => Maker::Redoxfs,
        "befs" if fam.is_some() => Maker::Befs,
        "hammer2" if fam.is_some() => Maker::Hammer2,
        "ufs" if fam.is_some() => Maker::Ufs,
        // The block-layer cache (audit r2stacks-4): its backing and cache
        // devices, and what is on bcache0.
        "bcache" => {
            return refuse(
                "bcache",
                format!(
                    "{src}: a bcache {} device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, so it can't restore this layout",
                    s(c, "role").unwrap_or_else(|| "member".into())
                ),
            );
        }
        other => {
            return refuse(
                other,
                format!("{src}: {other} isn't a filesystem bko-holt load can make"),
            );
        }
    })
}

impl Builder<'_> {
    /// Every source device that holds a filesystem or swap, with its content.
    pub(super) fn leaves(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_none() {
                continue;
            }
            if !d.content.is_null() && !Self::leftover_under_table(&self.layout.v, d) {
                out.push((d.name.clone(), d.content.clone()));
                out.extend(crate::other::geli::inner_leaf(self.layout, &d.name));
            }
            for p in &d.parts {
                if !p.content.is_null() {
                    out.push((p.name.clone(), p.content.clone()));
                    out.extend(crate::other::geli::inner_leaf(self.layout, &p.name));
                }
            }
            for p in self
                .layout
                .device(&d.name)
                .and_then(|v| v.get("label_partitions"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let (Some(n), Some(c)) =
                    (s(p, "name"), p.get("content").filter(|c| !c.is_null()))
                {
                    out.push((n, c.clone()));
                }
            }
        }
        for sect in ["md_arrays", "dm_devices"] {
            for x in self.layout.arr(&["storage", sect]) {
                // A thin pool's own devices (its data and metadata LVs, the
                // pool, their raid1, mirror or cache sub-LVs): what a probe
                // found on them is a thin LV's, or nothing.  lvcreate makes
                // them (vg).
                if crate::load::layout::thin_pool_own(&self.layout.v, x) {
                    continue;
                }
                if let (Some(n), Some(c)) =
                    (s(x, "name"), x.get("content").filter(|c| !c.is_null()))
                {
                    out.push((n, c.clone()));
                }
            }
        }
        // OpenBSD's softraid volumes' disklabel partitions, once assemble
        // has planned the volume (other/softraid.rs).
        out.extend(
            crate::other::softraid::leaves(self.layout)
                .into_iter()
                .filter(|(n, _)| self.names.made.contains_key(n)),
        );
        out
    }

    /// Whether the own content of disk D of layout V is a leftover under its
    /// partition table (`probe-1`): a filesystem made on the whole disk
    /// before an MBR table was written over it by a tool that didn't wipe (a
    /// scripted sfdisk), whose superblock past sector 0 is still there.  The
    /// kernel made partitions from the table, and nothing mounts or reads the
    /// whole disk, so the table is what the disk holds: making that
    /// filesystem on the whole target would wipe the table the partition
    /// stage has just written.  (A FAT on the whole disk reads as a table
    /// with no partitions, and stays.)  Members and containers, which
    /// assemble judges, are left as they are.
    pub(in crate::load) fn leftover_under_table(v: &Value, d: &Disk) -> bool {
        if d.content.is_null()
            || MADE_BY_ASSEMBLE.contains(&s(&d.content, "type").unwrap_or_default().as_str())
            || d.parts.is_empty()
            || d.table.as_ref().is_none_or(|t| t.kind != TableKind::Mbr)
        {
            return false;
        }
        let names = |list: &str, key: &str| {
            v.arr_at(&["storage", list])
                .iter()
                .any(|e| e.get(key).and_then(Value::as_str) == Some(d.name.as_str()))
        };
        ![
            ("fstab", "resolves_to"),
            ("crypttab", "resolves_to"),
            ("mounts", "device"),
            ("swaps", "device"),
            ("backup_sources", "device"),
        ]
        .iter()
        .any(|(list, key)| names(list, key))
    }

    /// Whether SRC goes on a device mkfs.f2fs refuses to fill (`F2FS_MOST`).
    fn past_f2fs_most(&self, src: &str) -> bool {
        self.bytes_here(src, 0).is_some_and(|b| b > F2FS_MOST)
    }

    /// How big SRC is here: a whole disk as its target; a LUKS mapping or an
    /// md array, which fill what they are on (mdadm gets no --size), as much
    /// bigger than the layout says as that makes them; and any other as the
    /// layout says, which `--fit` may have grown.
    pub(crate) fn bytes_here(&self, src: &str, depth: usize) -> Option<u64> {
        let targets = &self.names.mapping.target_bytes;
        if let Some(&(_, b)) = targets.iter().find(|(d, _)| d == src) {
            return Some(b);
        }
        let d = self.layout.device(src)?;
        let size = num(d, "size_bytes")?;
        let members = d.at(&["md", "members"]).and_then(Value::as_array);
        let crypt = d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt");
        if depth > 8 || members.is_none() && !crypt {
            return Some(size);
        }
        // An array goes by neither its write journal nor a member that was
        // faulty, which `md` leaves out.
        let aside = |m: &Value| {
            let slot = s(m, "slot").unwrap_or_default();
            let state = s(m, "state").unwrap_or_default();
            let mut words = state.split(',').chain([slot.as_str()]);
            slot.parse::<usize>().is_err()
                && words.any(|w| matches!(w.trim(), "journal" | "faulty"))
        };
        let on: Vec<String> = match members {
            Some(m) => m
                .iter()
                .filter(|m| !aside(m))
                .filter_map(|m| s(m, "device"))
                .collect(),
            None => self.layout.slaves(src),
        };
        // What each has in the layout, and has here.
        let (was, now): (Vec<u64>, Vec<u64>) = on
            .iter()
            .filter_map(|x| {
                let was = num(self.layout.device(x)?, "size_bytes")?;
                Some((was, self.bytes_here(x, depth + 1)?))
            })
            .unzip();
        let sum = |v: &[u64]| v.iter().copied().fold(0, u64::saturating_add);
        let least = |v: &[u64]| v.iter().copied().min().unwrap_or(0);
        let more = least(&now).saturating_sub(least(&was));
        let n = |k: &str| d.get("md").and_then(|m| num(m, k));
        let disks = n("raid_disks").unwrap_or(1);
        let more = match d.at(&["md", "level"]).and_then(Value::as_str) {
            Some("linear" | "raid0") => sum(&now).saturating_sub(sum(&was)),
            Some("raid4" | "raid5") => more.saturating_mul(disks.saturating_sub(1)),
            Some("raid6") => more.saturating_mul(disks.saturating_sub(2)),
            Some("raid10") => {
                // Its copies: near ones by far ones.
                let l = n("layout").unwrap_or(0x102);
                more.saturating_mul(disks) / ((l & 0xff) * (l >> 8 & 0xff)).max(1)
            }
            _ => more,
        };
        Some(size.saturating_add(more))
    }

    pub(super) fn format(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut btrfs_done: Vec<String> = Vec::new();
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_some()
                && Self::leftover_under_table(&self.layout.v, d)
            {
                self.notes.push(format!(
                    "{}: the {}{} signature on the whole disk is a leftover under its partition table (nothing mounts the whole disk): it isn't made; its partitions are",
                    d.name,
                    s(&d.content, "type").unwrap_or_default(),
                    s(&d.content, "label")
                        .map(|l| format!(" \"{l}\""))
                        .unwrap_or_default()
                ));
            }
        }
        let mut on = OnMark::at(out.len());
        // Beside an own tree (not on `SteamOS`, whose plan has no way through).
        let own_tree = crate::load::unbacked::own_tree(&self.layout.v).is_some();
        let apart = own_tree.then(|| crate::load::apart::all(self.layout));
        let apart = apart.unwrap_or_default();
        for (src, c) in self.leaves() {
            on.next(&mut out, self.disks_under(&src));
            let ty = s(&c, "type").unwrap_or_default();
            if self.beside_freebsd(&src, &ty) {
                continue;
            }
            if MADE_BY_ASSEMBLE.contains(&ty.as_str()) {
                // (One beside an own tree is among `apart_notes`' already.)
                let said = self.unbacked.iter().any(|x| x.dev == src);
                if !said && self.closed_container(&src) && !self.closed.contains(&src) {
                    self.closed.push(src.clone());
                }
                self.closed_lv_note(&src, &ty);
                continue;
            }
            // A raw volume (load/rawvol.rs) gets its bytes in the restore
            // stage, whatever they hold.
            if self.is_raw_volume(&src) {
                continue;
            }
            // On GNOME OS, a dm-verity device (its /usr): nothing to make; the
            // raw partitions under it come back byte for byte, and the
            // restored system opens it at boot (load/gnomeos.rs; one over
            // anything else is a problem there).
            if let Some((_, under)) = crate::load::gnomeos::of(&self.layout.v)
                .map(|_| crate::load::gnomeos::verity_devices(self.layout))
                .unwrap_or_default()
                .into_iter()
                .find(|(n, _)| *n == src)
            {
                self.notes.push(format!(
                    "{src} ({ty}) is a dm-verity device on {}: nothing is made on it; the restored system opens it at boot over the partitions the restore stage writes back byte for byte",
                    under.join(" and ")
                ));
                continue;
            }
            // crypttab makes it, and what's on it, at boot (items()).
            if self.layout.random_key_crypt(&src).is_some() {
                continue;
            }
            let Some(dev) = self.names.dev(&src) else {
                if !self.names.made.contains_key(&src) && !self.lost_group(&src) {
                    self.problems.push(format!(
                        "{src} holds {ty}, but nothing in this layout makes {src}"
                    ));
                    self.unread_vg_problem(&src);
                }
                continue;
            };
            // (`apart_notes` has said what becomes of it.)
            if apart.iter().any(|a| a.dev == src) {
                if let Err(p) = maker(&src, &c, self.fam) {
                    self.apart_problem(&src, p);
                }
                continue;
            }
            // (A seed device's files are in the backup: `btrfs_seeds`.)
            if !crate::load::seeds::is_seed(&self.layout.v, &src) {
                self.unmounted_lv_note(&src, &c);
                self.unbacked_note(&src, &c);
            }
            let why = format!(
                "{src}: {ty}{}",
                s(&c, "label")
                    .map(|l| format!(" \"{l}\""))
                    .unwrap_or_default()
            );
            // An ESP written byte for byte by the partition stage (esp_image)
            // isn't format's.
            let imaged = self
                .layout
                .device(&src)
                .is_some_and(|v| v.get("esp_image").is_some());
            let made_with = maker(&src, &c, self.fam);
            // Record only targets that format() actually formats (including
            // supported bcachefs, and excluding unformatted non-Linux swap or
            // unsupported bcachefs/jfs configurations).
            let non_linux_swap = ty == "swap" && self.fam.is_some_and(|f| !f.on_linux());
            if !imaged
                && !non_linux_swap
                && matches!(
                    made_with,
                    Ok(Maker::Ext
                        | Maker::Xfs
                        | Maker::Btrfs
                        | Maker::F2fs
                        | Maker::Bcachefs
                        | Maker::Nilfs2
                        | Maker::Jfs
                        | Maker::Fat
                        | Maker::Swap)
                )
            {
                self.filesystems
                    .push((dev.clone(), ty.clone(), s(&c, "uuid")));
            }
            // plan's check 4: a feature the probes can't name is one load
            // can't ask for, nor read back.
            let unnamed = crate::load::readback::unnamed(&c);
            if !imaged && crate::load::readback::reads_back(&ty) && !unnamed.is_empty() {
                self.problems.push(format!("{src}: its {ty} has features bko-holt can't name ({}), so load can't promise to make them again", unnamed.join(", ")));
            }
            // The types whose maker is given it, and would refuse only once
            // the disk is wiped.
            let size = match ty.as_str() {
                "ext2" | "ext3" | "ext4" | "xfs" | "nilfs2" | "befs" | "ufs" => "block_size",
                "btrfs" => "sector_size",
                _ => "",
            };
            if num(&c, size) == Some(0) {
                self.problems.push(format!("{src}: the layout gives its {ty} a block size of 0, which none has: the layout file is damaged or was changed"));
            }
            let made_with = match made_with {
                Ok(m) => m,
                Err(p) => {
                    self.coded(p);
                    continue;
                }
            };
            match made_with {
                Maker::Ext => {
                    if let Some(p) = ext_bigalloc_problem(&c) {
                        self.problems.push(format!("{src}: {p}"));
                    } else if let Some(p) = ext_size_problem(&c) {
                        self.coded(
                            Problem::new(ProblemCode::Unsupported, format!("{src}: {p}"))
                                .with("what", "ext_size"),
                        );
                    }
                    if let Some(n) = ext_orphan_note(&c) {
                        self.notes.push(format!("{src}: {n}"));
                    }
                    out.push(Cmd {
                        argv: mke2fs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    // The exact count: mke2fs takes only a percentage, and
                    // rounds it down.
                    if let Some(r) = num(&c, "reserved_blocks") {
                        out.push(Cmd::new(&["tune2fs", "-r", &r.to_string(), &dev]));
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Xfs => {
                    let uuid = s(&c, "uuid").unwrap_or_default();
                    let logsrc = self
                        .layout
                        .arr(&["storage", "xfs_external_logs"])
                        .iter()
                        .find(|l| s(l, "filesystem_uuid").as_deref() == Some(uuid.as_str()))
                        .and_then(|l| s(l, "log_device"));
                    if let Some(ld) = &logsrc {
                        on.add(self.disks_under(ld));
                    }
                    let logdev = logsrc.and_then(|ld| self.names.dev(&ld));
                    // A realtime section (audit probe-5): mkfs.xfs would get
                    // no -r rtdev=, and the mount the source's rtdev=.
                    if let Some(rt) = num(&c, "realtime_blocks").filter(|&n| n > 0) {
                        self.coded(Problem::new(ProblemCode::Unsupported, format!("{src}: its XFS has a realtime section ({rt} blocks, on a realtime device of its own): bko-holt load can't make an XFS realtime section, so it can't restore this filesystem")).with("what", "xfs_realtime"));
                    }
                    if let Some((ag, n, b)) = xfs_group_past_fs(&c) {
                        let h = |n: u64| crate::report::human(n.saturating_mul(b));
                        self.notes.push(format!(
                            "{src}: its XFS is one allocation group of {} ({ag} blocks) in the dump, more than the filesystem itself, {} ({n} blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made {}: the restored XFS's ag_blocks is {n}, not the source's {ag}",
                            h(ag),
                            h(n),
                            h(n)
                        ));
                    }
                    // A last group under 16 MiB, which xfs_growfs leaves
                    // and mkfs.xfs doesn't make (`xfs_made`): refused where
                    // mkfs.xfs would refuse the one group left
                    // (`xfs_one_group_left`), said in a note else.
                    if let (Some(m), Some(n), Some(b)) =
                        (xfs_made(&c), num(&c, "blocks"), num(&c, "block_size"))
                    {
                        if m.blocks < n {
                            let h = |n: u64| crate::report::human(n.saturating_mul(b));
                            let stub = format!(
                                "{src}: its XFS ends in an allocation group of {} ({} blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out",
                                h(n - m.blocks),
                                n - m.blocks
                            );
                            if xfs_one_group_left(&c, logdev.as_deref()).is_some() {
                                self.coded(Problem::new(ProblemCode::Unsupported, format!("{stub}, and refuses the one group of {} ({} blocks) left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem", h(m.blocks), m.blocks)).with("what", "xfs_short_last_group"));
                            } else {
                                let groups = |k: u64| {
                                    if k == 1 {
                                        "one group".to_string()
                                    } else {
                                        format!("{k} groups")
                                    }
                                };
                                self.notes.push(format!(
                                    "{stub}, so the restored XFS is {} ({} blocks) in {}, not the source's {} ({n} blocks) in {}",
                                    h(m.blocks),
                                    m.blocks,
                                    groups(m.groups),
                                    h(n),
                                    groups(m.groups + 1)
                                ));
                            }
                        }
                    }
                    out.push(Cmd {
                        argv: mkfs_xfs(&dev, &c, logdev.as_deref()),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Btrfs => {
                    let uuid = s(&c, "uuid").unwrap_or_default();
                    if btrfs_done.contains(&uuid) {
                        continue;
                    }
                    btrfs_done.push(uuid.clone());
                    let fs = self
                        .layout
                        .arr(&["storage", "btrfs"])
                        .iter()
                        .find(|f| s(f, "uuid").as_deref() == Some(uuid.as_str()))
                        .cloned()
                        .unwrap_or(Value::Null);
                    let (fs, _) = crate::load::seeds::lowered(fs, &c);
                    let mut members: Vec<(u64, String, Option<Value>)> = vec![];
                    for m in fs
                        .get("devices")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str())
                    {
                        on.add(self.disks_under(m));
                        let mc = self.layout.content(m);
                        let devid = mc.and_then(|c| num(c, "devid")).unwrap_or(0);
                        members.push((
                            devid,
                            self.names.node(m),
                            mc.and_then(|c| c.get("grub_env_block")).cloned(),
                        ));
                    }
                    if members.is_empty() {
                        members.push((1, dev.clone(), c.get("grub_env_block").cloned()));
                    }
                    members.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
                    let devs: Vec<String> = members.iter().map(|m| m.1.clone()).collect();
                    out.push(Cmd {
                        argv: mkfs_btrfs(&devs, &c, &fs),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                    for (_, d, env) in &members {
                        match env
                            .as_ref()
                            .filter(|e| !e.is_null())
                            .map(|e| grub_env_block(d, e))
                        {
                            Some(Ok(cmd)) => out.push(cmd),
                            Some(Err(e)) => self.problems.push(format!("{src}: {e}")),
                            None => {}
                        }
                    }
                    self.btrfs_inside(&uuid, &devs[0], &fs, &mut out);
                }
                Maker::Fat
                    if self.fam.is_none_or(crate::other::Family::on_linux)
                        && self
                            .layout
                            .device(&src)
                            .is_none_or(|v| v.get("esp_image").is_none()) =>
                {
                    // A FAT on a whole disk: the disk here, by its size.
                    let whole = self.layout.disk(&src);
                    let here = whole.map(|d| {
                        let m = &self.names.mapping;
                        let here = m.target_bytes.iter().find(|(s, _)| *s == src);
                        here.map_or(d.size_bytes, |&(_, b)| b)
                    });
                    match mkfs_fat_on(&dev, &c, here) {
                        Ok(argv) => out.push(Cmd {
                            argv,
                            why: Some(why),
                            ..Cmd::default()
                        }),
                        Err(e) => {
                            self.problems.push(format!("{src}: {e}"));
                            continue;
                        }
                    }
                    // On a whole disk mkfs.fat 4.2 puts a partition entry in
                    // the FAT's first sector by its own rule, older ones none;
                    // and into FAT32's backup boot sector, its copy.
                    if let Some(b) = whole
                        .and_then(|d| crate::wholedisk::fat_mbr(&c, d.size_bytes, d.sector_size))
                    {
                        out.push(write_bytes(&dev, 440, &b).why(format!(
                            "{src}: the partition entries in the FAT's first sector, as the source's"
                        )));
                        let backup = fat_backup_boot(&c).filter(|&s| s > 0);
                        let at = backup
                            .zip(num(&c, "bytes_per_sector"))
                            .and_then(|(s, bps)| {
                                usize::try_from(s.checked_mul(bps)?.checked_add(440)?).ok()
                            });
                        if let (Some(s), Some(at)) = (backup, at) {
                            out.push(write_bytes(&dev, at, &b).why(format!(
                                "{src}: the same in the FAT's backup boot sector (sector {s}), the first one's copy"
                            )));
                        }
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::F2fs => {
                    let mut argv = mkfs_f2fs(&dev, &c);
                    if self.past_f2fs_most(&src) {
                        let at = argv.len() - 1;
                        argv.splice(at..at, ["-w".to_string(), "512".into()]);
                        argv.push((F2FS_MOST / 512).to_string());
                    }
                    out.push(Cmd {
                        argv,
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Bcachefs => {
                    out.push(Cmd {
                        argv: mkfs_bcachefs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Nilfs2 => {
                    out.push(Cmd {
                        argv: mkfs_nilfs2(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    if let Some(t) = nilfs_tune(&dev, &c) {
                        out.push(Cmd {
                            argv: t,
                            why: Some("the source's UUID (mkfs.nilfs2 can't set one)".into()),
                            ..Cmd::default()
                        });
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Jfs => {
                    out.push(Cmd {
                        argv: mkfs_jfs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    if let Some(t) = jfs_tune(&dev, &c) {
                        out.push(Cmd {
                            argv: t,
                            why: Some("the source's UUID (mkfs.jfs can't set one)".into()),
                            ..Cmd::default()
                        });
                        if s(&c, "version").as_deref() == Some("1") {
                            out.push(Cmd { argv: jfs_version1(&dev), why: Some("jfs_tune -U makes the superblock version 2; mkfs.jfs's, and the source's, is 1".into()), ..Cmd::default() });
                        }
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Swap if self.fam.is_some_and(|f| !f.on_linux()) => {
                    self.notes.push(format!("{src}: swap needs no format here"));
                }
                Maker::Swap => {
                    if c.get("hibernation_image").is_some_and(|h| !h.is_null()) {
                        self.notes.push(format!("{src}: the source's swap held a hibernation image; the new swap doesn't"));
                    }
                    out.push(Cmd {
                        argv: mkswap(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::LeftEmpty => self.notes.push(format!(
                    "{src}: {ty} isn't restored by BackOtter; the partition is left empty"
                )),
                Maker::Fat
                    if self
                        .layout
                        .device(&src)
                        .is_some_and(|v| v.get("esp_image").is_some()) =>
                {
                    self.notes.push(format!(
                        "{src}: the ESP, written as the source's with the partition table"
                    ));
                }
                Maker::Fat => out.extend(self.other_newfs_msdos(&src, &dev, &c)),
                Maker::Redoxfs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    out.push(Cmd::new(&["redoxfs-mkfs", &dev]).why(format!("{src}: RedoxFS")));
                }
                Maker::Befs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c2 = self.other_mkbfs(&src, &dev, &c);
                    out.extend(c2);
                }
                Maker::Hammer2 => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c = self.other_newfs_hammer2(&src, &dev);
                    out.extend(c);
                }
                Maker::Ufs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c = self.other_newfs(&src, &dev);
                    out.extend(c);
                }
            }
        }
        on.done(&mut out);
        self.datasets(&mut out);
        self.keystores(&mut out);
        if self.fam == Some(crate::other::Family::FreeBsd) {
            out.extend(self.other_glabels());
        }
        out
    }
}
