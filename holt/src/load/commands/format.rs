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

/// Where a sector's boot code ends: the disk signature and the partition
/// entries follow it.
const AFTER_BOOT_CODE: usize = 440;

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
    // autoreviewed: original kept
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
    // autorewritten
    let refuse = |what: &str, why: String| {
        let text = format!("{src}: {why}");
        Err(Problem::new(ProblemCode::Unsupported, text).with("what", what))
    };
    Ok(match c.get_str("type").unwrap_or_default() {
        "ext2" | "ext3" | "ext4" => Maker::Ext,
        "xfs" => Maker::Xfs,
        "btrfs" => Maker::Btrfs,
        "vfat" | "msdos" => Maker::Fat,
        "f2fs" => Maker::F2fs,
        "bcachefs" if c.get_bool("encrypted") == Some(true) => {
            return refuse(
                "bcachefs_encrypted",
                "encrypted bcachefs isn't one bko-holt load can make".into(),
            );
        }
        "bcachefs" => match num(c, "nr_devices").unwrap_or(1) {
            // No bcachefs writes that.  An older dump took a bcache
            // superblock (whose magic bcachefs's first versions kept) for
            // bcachefs (audit r2stacks-4).
            0 => {
                return refuse(
                    "bcache",
                    "the dump records bcachefs with no devices (nr_devices 0), which is most likely a bcache device (the block-layer cache, not bcachefs) that this dump's bko-holt took for bcachefs: bko-holt load can't make bcache, and won't format it as bcachefs; dump again with this bko-holt to see what it is".into(),
                );
            }
            1 => Maker::Bcachefs,
            _ => {
                return refuse(
                    "bcachefs_multi_device",
                    "bcachefs on more than one device isn't one bko-holt load can make".into(),
                );
            }
        },
        "nilfs2" => Maker::Nilfs2,
        "jfs" if c.get_bool("external_log") == Some(true) => {
            return refuse(
                "jfs_external_log",
                "JFS with an external log isn't one bko-holt load can make".into(),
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
                    "a bcache {} device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, so it can't restore this layout",
                    c.get_str("role").unwrap_or("member")
                ),
            );
        }
        other => {
            return refuse(
                other,
                format!("{other} isn't a filesystem bko-holt load can make"),
            );
        }
    })
}

/// A source device that holds a filesystem or swap, which format makes.
struct Leaf {
    /// Its source name, and its node here.
    src: String,
    dev: String,
    ty: String,
    /// Its content in the dump.
    c: Value,
    /// What the mkfs step says.
    why: String,
    /// The partition stage has written its bytes (`esp_image`).
    imaged: bool,
}

impl Leaf {
    /// The step that makes it, by ARGV.
    fn mkfs(&self, argv: Vec<String>) -> Cmd {
        Cmd {
            argv,
            why: Some(self.why.clone()),
            ..Cmd::default()
        }
    }

    /// The step that reads it back.
    fn read_back(&self) -> Cmd {
        Cmd::read_back(&self.dev, &self.c)
    }
}

/// LABEL in quotes after a space, for a filesystem that has one.
fn label_words(c: &Value) -> String {
    c.get_str("label")
        .map(|l| format!(" \"{l}\""))
        .unwrap_or_default()
}

/// The device V's name and content, where it has both.
fn name_and_content(v: &Value) -> Option<(String, Value)> {
    let content = v.get("content").filter(|c| !c.is_null())?;
    Some((s(v, "name")?, content.clone()))
}

/// Whether an md array doesn't go by the size of its member M: its write
/// journal, or one that was faulty, which `Builder::md` leaves out.
fn set_aside(m: &Value) -> bool {
    let slot = m.get_str("slot").unwrap_or_default();
    let state = m.get_str("state").unwrap_or_default();
    let mut words = state.split(',').chain([slot]);
    slot.parse::<usize>().is_err() && words.any(|w| matches!(w.trim(), "journal" | "faulty"))
}

/// How many bytes bigger the md array or LUKS mapping D is, on devices of the
/// sizes NOW, than on those of the sizes WAS.
fn more_here(d: &Value, was: &[u64], now: &[u64]) -> u64 {
    // autorewritten
    let sum = |v: &[u64]| v.iter().copied().fold(0, u64::saturating_add);
    let least = |v: &[u64]| v.iter().copied().min().unwrap_or(0);
    let each = least(now).saturating_sub(least(was));
    let md = |k: &str| d.get("md").and_then(|m| num(m, k));
    let disks = md("raid_disks").unwrap_or(1);
    match d.str_at(&["md", "level"]) {
        Some("linear" | "raid0") => sum(now).saturating_sub(sum(was)),
        Some("raid4" | "raid5") => each.saturating_mul(disks.saturating_sub(1)),
        Some("raid6") => each.saturating_mul(disks.saturating_sub(2)),
        Some("raid10") => {
            let layout = md("layout").unwrap_or(0x102);
            let (near, far) = (layout & 0xff, layout >> 8 & 0xff);
            each.saturating_mul(disks) / (near * far).max(1)
        }
        _ => each,
    }
}

impl Builder<'_> {
    /// Every source device that holds a filesystem or swap, with its content.
    pub(super) fn leaves(&self) -> Vec<(String, Value)> {
        // autorewritten
        let mut out = Vec::new();
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_none() {
                continue;
            }
            let whole = (!Self::leftover_under_table(&self.layout.v, d))
                .then_some((&d.name, &d.content))
                .into_iter();
            let device = self.layout.device(&d.name);
            let is_labelled =
                |name: &str| device.is_some_and(|v| crate::other::dfly::is_labelled(v, name));
            let parts = d.parts.iter().filter(|p| !is_labelled(&p.name));
            let parts = parts.map(|p| (&p.name, &p.content));
            for (name, content) in whole.chain(parts) {
                if !content.is_null() {
                    out.push((name.clone(), content.clone()));
                    out.extend(crate::other::geli::inner_leaf(self.layout, name));
                }
            }
            let labels = device.map_or(&[][..], |v| v.arr_at(&["label_partitions"]));
            out.extend(labels.iter().filter_map(name_and_content));
        }
        // Not a thin pool's own devices (its data and metadata LVs, the pool,
        // their raid1, mirror or cache sub-LVs): what a probe found on them
        // is a thin LV's, or nothing.  lvcreate makes them (vg).
        for list in ["md_arrays", "dm_devices"] {
            let devices = self.layout.arr(&["storage", list]).iter();
            let devices =
                devices.filter(|x| !crate::load::layout::thin_pool_own(&self.layout.v, x));
            out.extend(devices.filter_map(name_and_content));
        }
        // OpenBSD's softraid volumes' disklabel partitions, once assemble
        // has planned the volume (other/softraid.rs).
        let softraid = crate::other::softraid::leaves(self.layout).into_iter();
        out.extend(softraid.filter(|(n, _)| self.names.made.contains_key(n)));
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
        // autorewritten
        let ty = d.content.get_str("type").unwrap_or_default();
        let mbr = d.table.as_ref().is_some_and(|t| t.kind == TableKind::Mbr);
        if d.content.is_null() || !mbr || d.parts.is_empty() || MADE_BY_ASSEMBLE.contains(&ty) {
            return false;
        }
        let named = |(list, key): (&str, &str)| {
            let mut entries = v.arr_at(&["storage", list]).iter();
            entries.any(|e| e.get_str(key) == Some(&d.name))
        };
        ![
            ("fstab", "resolves_to"),
            ("crypttab", "resolves_to"),
            ("mounts", "device"),
            ("swaps", "device"),
            ("backup_sources", "device"),
        ]
        .into_iter()
        .any(named)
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
        // autorewritten
        let targets = &self.names.mapping.target_bytes;
        if let Some(&(_, b)) = targets.iter().find(|(d, _)| d == src) {
            return Some(b);
        }
        let d = self.layout.device(src)?;
        let size = num(d, "size_bytes")?;
        let on = match d.at(&["md", "members"]).and_then(Value::as_array) {
            _ if depth > 8 => return Some(size),
            Some(members) => members
                .iter()
                .filter(|m| !set_aside(m))
                .filter_map(|m| s(m, "device"))
                .collect(),
            None if d.str_at(&["dm", "target"]) == Some("crypt") => self.layout.slaves(src),
            None => return Some(size),
        };
        // What each has in the layout, and has here.
        let (was, now): (Vec<u64>, Vec<u64>) = on
            .iter()
            .filter_map(|x| {
                let was = num(self.layout.device(x)?, "size_bytes")?;
                Some((was, self.bytes_here(x, depth + 1)?))
            })
            .unzip();
        Some(size.saturating_add(more_here(d, &was, &now)))
    }

    pub(super) fn format(&mut self) -> Vec<Cmd> {
        // autorewritten
        self.leftover_notes();
        let mut out = Vec::new();
        let mut btrfs_done: Vec<String> = Vec::new();
        let mut on = OnMark::at(out.len());
        // Beside an own tree (not on `SteamOS`, whose plan has no way through).
        let own_tree = crate::load::unbacked::own_tree(&self.layout.v).is_some();
        let apart = own_tree.then(|| crate::load::apart::all(self.layout));
        let apart = apart.unwrap_or_default();
        for (src, c) in self.leaves() {
            on.next(&mut out, self.disks_under(&src));
            let Some(dev) = self.format_here(&src, &c) else {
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
            let ty = s(&c, "type").unwrap_or_default();
            let device = self.layout.device(&src);
            let leaf = Leaf {
                why: format!("{src}: {ty}{}", label_words(&c)),
                imaged: device.is_some_and(|v| v.get("esp_image").is_some()),
                src,
                dev,
                ty,
                c,
            };
            self.format_leaf(&leaf, &mut btrfs_done, &mut on, &mut out);
        }
        on.done(&mut out);
        self.datasets(&mut out);
        self.keystores(&mut out);
        if self.fam == Some(crate::other::Family::FreeBsd) {
            out.extend(self.other_glabels());
        }
        out
    }

    /// Says which whole disks' signatures aren't made (`leftover_under_table`).
    fn leftover_notes(&mut self) {
        // autorewritten
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_none()
                || !Self::leftover_under_table(&self.layout.v, d)
            {
                continue;
            }
            self.notes.push(format!(
                "{}: the {}{} signature on the whole disk is a leftover under its partition table (nothing mounts the whole disk): it isn't made; its partitions are",
                d.name,
                d.content.get_str("type").unwrap_or_default(),
                label_words(&d.content)
            ));
        }
    }

    /// The node here of SRC, whose content is C; None where format makes
    /// nothing on it, with what there is to say of that.
    fn format_here(&mut self, src: &String, c: &Value) -> Option<String> {
        // autorewritten
        let ty = c.get_str("type").unwrap_or_default();
        if self.beside_freebsd(src, ty) {
            return None;
        }
        if MADE_BY_ASSEMBLE.contains(&ty) {
            // (One beside an own tree is among `apart_notes`' already.)
            let said = self.unbacked.iter().any(|x| x.dev == *src);
            if !said && self.closed_container(src) && !self.closed.contains(src) {
                self.closed.push(src.clone());
            }
            self.closed_lv_note(src, ty);
            return None;
        }
        // A raw volume (load/rawvol.rs) gets its bytes in the restore stage,
        // whatever they hold.
        if self.is_raw_volume(src) {
            return None;
        }
        // On GNOME OS, a dm-verity device (its /usr): nothing to make; the
        // raw partitions under it come back byte for byte, and the restored
        // system opens it at boot (load/gnomeos.rs; one over anything else is
        // a problem there).
        if crate::load::gnomeos::of(&self.layout.v).is_some() {
            let verity = crate::load::gnomeos::verity_devices(self.layout);
            if let Some((_, under)) = verity.into_iter().find(|(n, _)| n == src) {
                self.notes.push(format!(
                    "{src} ({ty}) is a dm-verity device on {}: nothing is made on it; the restored system opens it at boot over the partitions the restore stage writes back byte for byte",
                    under.join(" and ")
                ));
                return None;
            }
        }
        // crypttab makes it, and what's on it, at boot (items()).
        if self.layout.random_key_crypt(src).is_some() {
            return None;
        }
        let dev = self.names.dev(src);
        if dev.is_none() && !self.names.made.contains_key(src) && !self.lost_group(src) {
            self.problems.push(format!(
                "{src} holds {ty}, but nothing in this layout makes {src}"
            ));
            self.unread_vg_problem(src);
        }
        dev
    }

    /// The steps that make LEAF, with the disks it's on besides its own in
    /// ON.  `BTRFS_DONE` has the UUIDs of the btrfs filesystems made.
    fn format_leaf(
        &mut self,
        leaf: &Leaf,
        btrfs_done: &mut Vec<String>,
        on: &mut OnMark,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let Leaf {
            src, dev, ty, c, ..
        } = leaf;
        let linux = self.fam.is_none_or(crate::other::Family::on_linux);
        let made_with = maker(src, c, self.fam);
        self.number_problems(leaf);
        // Only what is formatted here: not an ESP written byte for byte, nor
        // swap where that needs no format, nor what can't be made.
        let uuid = match &made_with {
            Err(_) | Ok(Maker::LeftEmpty) => None,
            Ok(Maker::Redoxfs | Maker::Befs | Maker::Hammer2 | Maker::Ufs) => Some(None),
            Ok(Maker::Swap) if !linux => None,
            Ok(_) => (!leaf.imaged).then(|| s(c, "uuid")),
        };
        if let Some(uuid) = uuid {
            self.filesystems.push((dev.clone(), ty.clone(), uuid));
        }
        let made_with = match made_with {
            Ok(m) => m,
            Err(p) => {
                self.coded(p);
                return;
            }
        };
        match made_with {
            Maker::Ext => self.format_ext(leaf, out),
            Maker::Xfs => self.format_xfs(leaf, on, out),
            Maker::Btrfs => self.format_btrfs(leaf, btrfs_done, on, out),
            Maker::Fat if leaf.imaged => self.notes.push(format!(
                "{src}: the ESP, written as the source's with the partition table"
            )),
            Maker::Fat if linux => self.format_fat(leaf, out),
            Maker::Fat => out.extend(self.other_newfs_msdos(src, dev, c)),
            Maker::F2fs => {
                let mut argv = mkfs_f2fs(dev, c);
                if self.past_f2fs_most(src) {
                    let at = argv.len() - 1;
                    argv.splice(at..at, ["-w".to_string(), "512".into()]);
                    argv.push((F2FS_MOST / 512).to_string());
                }
                out.extend([leaf.mkfs(argv), leaf.read_back()]);
            }
            Maker::Bcachefs => out.extend([leaf.mkfs(mkfs_bcachefs(dev, c)), leaf.read_back()]),
            Maker::Nilfs2 => {
                out.push(leaf.mkfs(mkfs_nilfs2(dev, c)));
                out.extend(nilfs_tune(dev, c).map(|argv| {
                    Cmd::new(&argv).why("the source's UUID (mkfs.nilfs2 can't set one)")
                }));
                out.push(leaf.read_back());
            }
            Maker::Jfs => {
                out.push(leaf.mkfs(mkfs_jfs(dev, c)));
                if let Some(argv) = jfs_tune(dev, c) {
                    out.push(Cmd::new(&argv).why("the source's UUID (mkfs.jfs can't set one)"));
                    if c.get_str("version") == Some("1") {
                        out.push(Cmd::new(&jfs_version1(dev)).why("jfs_tune -U makes the superblock version 2; mkfs.jfs's, and the source's, is 1"));
                    }
                }
                out.push(leaf.read_back());
            }
            Maker::Swap if !linux => {
                self.notes.push(format!("{src}: swap needs no format here"));
            }
            Maker::Swap => {
                if c.get("hibernation_image").is_some_and(|h| !h.is_null()) {
                    self.notes.push(format!(
                        "{src}: the source's swap held a hibernation image; the new swap doesn't"
                    ));
                }
                out.extend([leaf.mkfs(mkswap(dev, c)), leaf.read_back()]);
            }
            Maker::LeftEmpty => self.notes.push(format!(
                "{src}: {ty} isn't restored by BackOtter; the partition is left empty"
            )),
            Maker::Redoxfs => {
                out.push(Cmd::new(&["redoxfs-mkfs", dev]).why(format!("{src}: RedoxFS")));
            }
            Maker::Befs => out.extend(self.other_mkbfs(src, dev, c)),
            Maker::Hammer2 => out.extend(self.other_newfs_hammer2(src, dev)),
            Maker::Ufs => out.extend(self.other_newfs(src, dev)),
        }
    }

    /// The problems with what the layout says of LEAF that its maker would
    /// not say in time, or at all.
    fn number_problems(&mut self, leaf: &Leaf) {
        // autorewritten
        let Leaf { src, ty, c, .. } = leaf;
        // plan's check 4: a feature the probes can't name is one load can't
        // ask for, nor read back.
        let unnamed = crate::load::readback::unnamed(c);
        if !leaf.imaged && crate::load::readback::reads_back(ty) && !unnamed.is_empty() {
            self.problems.push(format!("{src}: its {ty} has features bko-holt can't name ({}), so load can't promise to make them again", unnamed.join(", ")));
        }
        // The types whose maker is given it, and would refuse only once the
        // disk is wiped.
        let size = match ty.as_str() {
            "ext2" | "ext3" | "ext4" | "xfs" | "nilfs2" | "befs" | "ufs" => "block_size",
            "btrfs" => "sector_size",
            _ => "",
        };
        if num(c, size) == Some(0) {
            self.problems.push(format!("{src}: the layout gives its {ty} a block size of 0, which none has: the layout file is damaged or was changed"));
        }
    }

    fn format_ext(&mut self, leaf: &Leaf, out: &mut Vec<Cmd>) {
        // autorewritten
        let Leaf { src, dev, c, .. } = leaf;
        if let Some(p) = ext_bigalloc_problem(c) {
            self.problems.push(format!("{src}: {p}"));
        } else if let Some(p) = ext_size_problem(c) {
            let text = format!("{src}: {p}");
            self.coded(Problem::new(ProblemCode::Unsupported, text).with("what", "ext_size"));
        }
        self.notes
            .extend(ext_orphan_note(c).map(|n| format!("{src}: {n}")));
        out.push(leaf.mkfs(mke2fs(dev, c)));
        // The exact count: mke2fs takes only a percentage, and rounds it
        // down.
        if let Some(r) = num(c, "reserved_blocks") {
            out.push(Cmd::new(&["tune2fs", "-r", &r.to_string(), dev]));
        }
        out.push(leaf.read_back());
    }

    fn format_xfs(&mut self, leaf: &Leaf, on: &mut OnMark, out: &mut Vec<Cmd>) {
        // autorewritten
        let Leaf { src, dev, c, .. } = leaf;
        let uuid = c.get_str("uuid").unwrap_or_default();
        let logs = self.layout.arr(&["storage", "xfs_external_logs"]);
        let log = logs
            .iter()
            .find(|l| l.get_str("filesystem_uuid") == Some(uuid))
            .and_then(|l| l.get_str("log_device"));
        if let Some(log) = log {
            on.add(self.disks_under(log));
        }
        let logdev = log.and_then(|l| self.names.dev(l));
        let logdev = logdev.as_deref();
        // A realtime section (audit probe-5): mkfs.xfs would get no -r
        // rtdev=, and the mount the source's rtdev=.
        if let Some(rt) = num(c, "realtime_blocks").filter(|&n| n > 0) {
            self.coded(Problem::new(ProblemCode::Unsupported, format!("{src}: its XFS has a realtime section ({rt} blocks, on a realtime device of its own): bko-holt load can't make an XFS realtime section, so it can't restore this filesystem")).with("what", "xfs_realtime"));
        }
        if let Some((ag, n, b)) = xfs_group_past_fs(c) {
            let h = |n: u64| crate::report::human(n.saturating_mul(b));
            self.notes.push(format!(
                "{src}: its XFS is one allocation group of {} ({ag} blocks) in the dump, more than the filesystem itself, {} ({n} blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made {}: the restored XFS's ag_blocks is {n}, not the source's {ag}",
                h(ag),
                h(n),
                h(n)
            ));
        }
        self.xfs_short_group(src, c, logdev);
        out.extend([leaf.mkfs(mkfs_xfs(dev, c, logdev)), leaf.read_back()]);
    }

    /// A last group under 16 MiB of the XFS C on SRC, which `xfs_growfs` leaves
    /// and mkfs.xfs doesn't make (`xfs_made`): refused where mkfs.xfs would
    /// refuse the one group left (`xfs_one_group_left`), said in a note else.
    fn xfs_short_group(&mut self, src: &str, c: &Value, logdev: Option<&str>) {
        // autorewritten
        let (Some(made), Some(blocks), Some(block)) =
            (xfs_made(c), num(c, "blocks"), num(c, "block_size"))
        else {
            return;
        };
        if made.blocks >= blocks {
            return;
        }
        let size = |n: u64| {
            let bytes = crate::report::human(n.saturating_mul(block));
            format!("{bytes} ({n} blocks)")
        };
        let stub = format!(
            "{src}: its XFS ends in an allocation group of {}, under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out",
            size(blocks - made.blocks)
        );
        if xfs_one_group_left(c, logdev).is_some() {
            self.coded(Problem::new(ProblemCode::Unsupported, format!("{stub}, and refuses the one group of {} left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem", size(made.blocks))).with("what", "xfs_short_last_group"));
            return;
        }
        let groups = |n: u64| match n {
            1 => "one group".to_string(),
            n => format!("{n} groups"),
        };
        self.notes.push(format!(
            "{stub}, so the restored XFS is {} in {}, not the source's {} in {}",
            size(made.blocks),
            groups(made.groups),
            size(blocks),
            groups(made.groups + 1)
        ));
    }

    /// The btrfs filesystem that LEAF is a device of, on all of them: once,
    /// at the first (DONE has the UUIDs of those made).
    fn format_btrfs(
        &mut self,
        leaf: &Leaf,
        done: &mut Vec<String>,
        on: &mut OnMark,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        let Leaf { src, dev, c, .. } = leaf;
        let uuid = s(c, "uuid").unwrap_or_default();
        if done.contains(&uuid) {
            return;
        }
        done.push(uuid.clone());
        let all = self.layout.arr(&["storage", "btrfs"]);
        let fs = all.iter().find(|f| f.get_str("uuid") == Some(&uuid));
        let (fs, _) = crate::load::seeds::lowered(fs.cloned().unwrap_or(Value::Null), c);
        // Each device's devid, its node here, and GRUB's environment block.
        let mut members: Vec<(u64, String, Option<&Value>)> = vec![];
        for m in fs.arr_at(&["devices"]).iter().filter_map(Value::as_str) {
            on.add(self.disks_under(m));
            let content = self.layout.content(m);
            members.push((
                content.and_then(|c| num(c, "devid")).unwrap_or(0),
                self.names.node(m),
                content.and_then(|c| c.get("grub_env_block")),
            ));
        }
        if members.is_empty() {
            members.push((1, dev.clone(), c.get("grub_env_block")));
        }
        members.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let devs: Vec<String> = members.iter().map(|m| m.1.clone()).collect();
        out.extend([leaf.mkfs(mkfs_btrfs(&devs, c, &fs)), leaf.read_back()]);
        for (_, node, env) in members {
            let Some(env) = env.filter(|e| !e.is_null()) else {
                continue;
            };
            match grub_env_block(&node, env) {
                Ok(step) => out.push(step),
                Err(e) => self.problems.push(format!("{src}: {e}")),
            }
        }
        self.btrfs_inside(&uuid, &devs[0], &fs, out);
    }

    fn format_fat(&mut self, leaf: &Leaf, out: &mut Vec<Cmd>) {
        // autorewritten
        let Leaf { src, dev, c, .. } = leaf;
        // A FAT on a whole disk: the disk here, by its size.
        let disk = self.layout.disk(src);
        let here = disk.map(|d| {
            let targets = &self.names.mapping.target_bytes;
            let target = targets.iter().find(|(s, _)| s == src);
            target.map_or(d.size_bytes, |&(_, bytes)| bytes)
        });
        match mkfs_fat_on(dev, c, here) {
            Ok(argv) => out.push(leaf.mkfs(argv)),
            Err(e) => {
                self.problems.push(format!("{src}: {e}"));
                return;
            }
        }
        // On a whole disk mkfs.fat 4.2 puts a partition entry in the FAT's
        // first sector by its own rule, older ones none; and into FAT32's
        // backup boot sector, its copy.
        let entries = disk.and_then(|d| crate::wholedisk::fat_mbr(c, d.size_bytes, d.sector_size));
        if let Some(b) = entries {
            out.push(write_bytes(dev, AFTER_BOOT_CODE, &b).why(format!(
                "{src}: the partition entries in the FAT's first sector, as the source's"
            )));
            let backup = fat_backup_boot(c).filter(|&s| s > 0);
            let at = backup
                .zip(num(c, "bytes_per_sector"))
                .and_then(|(s, bytes)| usize::try_from(s.checked_mul(bytes)?).ok())
                .and_then(|at| at.checked_add(AFTER_BOOT_CODE));
            if let (Some(s), Some(at)) = (backup, at) {
                out.push(write_bytes(dev, at, &b).why(format!(
                    "{src}: the same in the FAT's backup boot sector (sector {s}), the first one's copy"
                )));
            }
        }
        out.push(leaf.read_back());
    }
}
