//! Old signatures zeroed, and what holds a disk let go of, before anything
//! new is written there.

use super::Builder;
use super::cmd::{Cmd, lvm_argv};
use super::names::{num, s};
use crate::json::Value;
use crate::load::layout::{Disk, Part};
use crate::load::release::Action;
use crate::load::shell_quote;

/// How much of a disk's (and each new partition's) start and end the
/// partition stage zeroes.  wipefs erases only the magic it recognizes, on
/// the device it's given; these cover what sits around it: a GPT and its
/// backup at the disk's end, the LVM label and metadata area, LUKS2's two
/// headers, md 1.1/1.2 superblocks at the start and 0.90/1.0 ones at the
/// end, ZFS's two labels at each end, filesystem superblocks.
pub const ZERO_HEAD: u64 = 4 << 20;

/// The end's part of it.
pub const ZERO_TAIL: u64 = 1 << 20;

/// As `ZERO_HEAD`, for what a kept LUKS2 header brings back (`kept_wipe`):
/// past 4 MiB, the furthest from its start that a LUKS2 container's second
/// header can be.
pub(super) const KEPT_HEAD: u64 = 8 << 20;

/// `dd` writing COUNT blocks of BS zero bytes to DEV, SEEK blocks in.
pub(crate) fn zero(dev: &str, bs: u64, seek: u64, count: u64) -> Cmd {
    // autorewritten
    let mut argv = vec![
        "dd".to_string(),
        "if=/dev/zero".into(),
        format!("of={dev}"),
        format!("bs={bs}"),
    ];
    if seek > 0 {
        argv.push(format!("seek={seek}"));
    }
    argv.extend([format!("count={count}"), "conv=fsync".into()]);
    Cmd::new(&argv)
}

/// A target disk's first 4 MiB and last 1 MiB, its size read when it runs
/// (`blockdev --getsz`, in 512-byte sectors, whatever the disk's own).
pub(crate) fn zero_disk(dev: &str) -> Vec<Cmd> {
    // autorewritten
    let (head_mib, tail_mib) = (ZERO_HEAD >> 20, ZERO_TAIL >> 20);
    let (of, count) = (format!("of={dev}"), format!("count={head_mib}"));
    let head = Cmd::new(&["dd", "if=/dev/zero", &of, "bs=1M", &count, "conv=fsync"]);
    let (q, sectors) = (shell_quote(dev), ZERO_TAIL / 512);
    let tail = format!(
        "n=$(blockdev --getsz {q}) && dd if=/dev/zero of={q} bs=512 seek=$((n - {sectors})) count={sectors} conv=fsync"
    );
    vec![
        head.why(format!(
            "{dev}: its first {head_mib} MiB zeroed, and its last {tail_mib} MiB (a GPT's backup, md 0.90/1.0 superblocks, ZFS's end labels)"
        )),
        Cmd::new(&["sh", "-c", &tail]),
    ]
}

/// LEN zero bytes at byte OFFSET of DEV (both whole 512-byte sectors), in
/// the largest blocks they are whole numbers of.
pub(super) fn zero_at(dev: &str, offset: u64, len: u64) -> Cmd {
    let bs = [1 << 20, 4096]
        .into_iter()
        .find(|bs| offset % bs == 0 && len % bs == 0)
        .unwrap_or(512);
    zero(dev, bs, offset / bs, len / bs)
}

/// The data segment of a LUKS2 container on DEV that starts at byte OFFSET
/// and has SIZE bytes (None: `dynamic`, to DEV's end, read when it runs):
/// its first 8 MiB and its last 1 MiB, or all of it when it's smaller.
pub(super) fn zero_segment(dev: &str, offset: u64, size: Option<u64>) -> Cmd {
    // autorewritten
    let end = size.map_or_else(
        || "$n".to_string(),
        |s| (offset.saturating_add(s) / 512).to_string(),
    );
    let (o, head, tail) = (offset / 512, KEPT_HEAD / 512, ZERO_TAIL / 512);
    let script = format!(
        "d={}; o={o}; n=$(blockdev --getsz \"$d\") || exit; e={end}; \
         [ \"$o\" -lt \"$e\" ] && [ \"$e\" -le \"$n\" ] || {{ echo \"$d has $n sectors: the data segment ($o to $e) isn't in it\" >&2; exit 1; }}; \
         h=$((o + {head})); [ \"$h\" -le \"$e\" ] || h=$e; t=$((e - {tail})); [ \"$t\" -ge \"$h\" ] || t=$h; \
         z() {{ [ \"$1\" -ge \"$2\" ] || dd if=/dev/zero of=\"$d\" bs=512 seek=\"$1\" count=$(($2 - $1)) conv=notrunc,fsync; }}; z \"$o\" \"$h\" && z \"$t\" \"$e\"",
        shell_quote(dev)
    );
    Cmd::new(&["sh", "-c", &script])
}

/// Where the LVs of VG start and end on its physical volume PV, in bytes
/// of PV: (LV, offset, length), the first HEAD and the last 1 MiB of each
/// (of each of its stripes).  Any number the dump lacks, or that overflows,
/// leaves that LV out.
pub(in crate::load) fn lv_ends(vg: &Value, pv: &Value, head: u64) -> Vec<(String, u64, u64)> {
    // autorewritten
    let mut out = Vec::new();
    let (Some(pv_name), Some(start), Some(extent)) = (
        pv.get_str("name"),
        num(pv, "pe_start_bytes"),
        num(vg, "extent_size_bytes"),
    ) else {
        return out;
    };
    for lv in vg.arr_at(&["logical_volumes"]) {
        let name = s(lv, "name").unwrap_or_default();
        let segments = lv.arr_at(&["segments"]);
        // How far into the LV the segment starts.
        let mut into = 0u64;
        for (i, segment) in segments.iter().enumerate() {
            // [PV, its extent there, PV, its extent there, ...]
            let stripes = segment.arr_at(&["stripes"]);
            let n = (stripes.len() / 2) as u64;
            // What of the segment is on each stripe.
            let Some(len) = num(segment, "extent_count")
                .and_then(|c| c.checked_div(n))
                .and_then(|c| c.checked_mul(extent))
                .filter(|&l| l > 0)
            else {
                continue;
            };
            let head = head.saturating_sub(into / n).min(len);
            into = into.saturating_add(len.saturating_mul(n));
            let is_last = i + 1 == segments.len();
            let tail = if is_last {
                (len - head).min(ZERO_TAIL)
            } else {
                0
            };
            for stripe in stripes.chunks_exact(2) {
                let at = stripe[1]
                    .as_u64()
                    .and_then(|e| e.checked_mul(extent))
                    .and_then(|b| b.checked_add(start))
                    .filter(|b| b.checked_add(len).is_some());
                let Some(at) = at.filter(|_| stripe[0].as_str() == Some(pv_name)) else {
                    continue;
                };
                let ends = [(at, head), (at + len - tail, tail)];
                let ends = ends.into_iter().filter(|(_, len)| *len > 0);
                out.extend(ends.map(|(at, len)| (name.clone(), at, len)));
            }
        }
    }
    out
}

/// Each partition the table will have: its first 4 MiB (all of it when
/// it's smaller) and its last 1 MiB, written through the disk before the
/// table is, so neither udev nor LVM's autoactivation, md's incremental
/// assembly or a ZFS import ever sees an old layer on a new partition (the
/// old partitions' content is all still there; wipefs saw only the disk's).
/// A partition inside the disk's first 4 MiB is zeroed already; the
/// extended partition holds only the EBRs sfdisk writes.
pub(crate) fn zero_parts(d: &Disk, dev: &str) -> Vec<Cmd> {
    // autoreviewed: original kept
    let ss = d.sector_size;
    let (head, tail) = (ZERO_HEAD / ss, ZERO_TAIL / ss);
    let mut parts: Vec<&Part> = d
        .parts
        .iter()
        .filter(|p| !p.extended && p.sectors > 0 && p.start_lba + p.sectors > head)
        .collect();
    parts.sort_by_key(|p| p.number);
    let mut out = Vec::new();
    if !parts.is_empty() {
        out.push(Cmd::note(format!("the new partitions' old content zeroed through {dev}, before its table names them (blocks of {ss} bytes, at their start= sectors)")));
    }
    for p in parts {
        let h = p.sectors.min(head);
        if h == p.sectors {
            out.push(zero(dev, ss, p.start_lba, h).why(format!("{}: all of it", p.name)));
            continue;
        }
        let t = (p.sectors - h).min(tail);
        out.push(zero(dev, ss, p.start_lba, h).why(format!(
            "{}: its first {} MiB and its last {} MiB",
            p.name,
            ZERO_HEAD >> 20,
            ZERO_TAIL >> 20
        )));
        out.push(zero(dev, ss, p.start_lba + p.sectors - t, t));
    }
    out
}

/// What holds the targets named with --erase, let go of from the top of
/// each stack down (target.rs and release.rs worked out that none of it is
/// mounted, swap, open, or on a disk that isn't named with --erase), with
/// udev let finish before and after, so wipefs's `O_EXCL` open finds the
/// disks free.  Each command refuses a device still in use, and the stage
/// stops there: nothing is written.  Plain commands, not `settled`'s retry
/// loop, so the plan reads as what a person would type.
pub(super) fn release_cmds(steps: &[crate::load::release::Step]) -> Vec<Cmd> {
    // autorewritten
    if steps.is_empty() {
        return vec![];
    }
    let mut disks: Vec<String> = Vec::new();
    for d in steps.iter().flat_map(|s| &s.disks) {
        let dev = format!("/dev/{d}");
        if !disks.contains(&dev) {
            disks.push(dev);
        }
    }
    let settle = Cmd::new(&["udevadm", "settle"]);
    let mut out = vec![settle.clone().why(format!(
        "--erase {}: what this system started on it (at boot, most often) is let go of first, top of the stack down; none of it is mounted, swap, open, or on a disk not named with --erase",
        disks.join(", ")
    ))];
    out.extend(steps.iter().map(|step| {
        release(&step.action).why(format!("{} ({})", step.what(), step.stops.join(", ")))
    }));
    out.push(settle.why("udev done with what was let go of, before wipefs opens the disks O_EXCL"));
    out
}

/// The command that lets go of what ACTION names.
fn release(action: &Action) -> Cmd {
    // autorewritten
    match action {
        Action::Pool(n) => Cmd::new(&["zpool", "export", n]),
        Action::Crypt(n) => Cmd::new(&["cryptsetup", "close", n]),
        Action::Lvm { vg, pvs } => {
            let devices = pvs.join(",");
            Cmd::new(&lvm_argv("vgchange", &devices, &["--activate", "n", vg]))
        }
        Action::Md(n) => Cmd::new(&["mdadm", "--stop", &format!("/dev/{n}")]),
        Action::Dm(n) => Cmd::new(&["dmsetup", "remove", n]),
    }
}

/// Where a LUKS2 container's data segment starts, and its size (None:
/// `dynamic`, to the device's end), in bytes.
struct Segment {
    offset: u64,
    size: Option<u64>,
}

/// The data segments of a kept LUKS2 header (its content C), or why what they
/// hold can't be cleared.
fn kept_segments(c: &Value) -> Result<Vec<Segment>, &'static str> {
    // autorewritten
    let all = c.arr_at(&["segments"]);
    let segments: Option<Vec<Segment>> = all
        .iter()
        .map(|g| {
            let offset = num(g, "offset").filter(|o| o % 512 == 0)?;
            let size = num(g, "size");
            Some(Segment { offset, size })
        })
        .collect();
    let Some(segments) = segments.filter(|s| !s.is_empty()) else {
        return Err(
            "the dump doesn't say where its kept LUKS2 header's data segment starts, so what the source's volume key would bring back there can't be cleared",
        );
    };
    let on_integrity = |g: &Value| g.get("integrity").is_some_and(|i| !i.is_null());
    if all.iter().any(on_integrity) {
        return Err(
            "its kept LUKS2 header has dm-integrity under the data segment, whose superblock and tags aren't in the header: load can't make them again",
        );
    }
    Ok(segments)
}

impl Builder<'_> {
    /// What a kept header would bring back with it, zeroed on DEV before
    /// the header is written there.  The header has the source's volume key,
    /// so on the source's own disk (or one restored to before) the old
    /// ciphertext, which the partition stage left beyond the partition's
    /// ends, decrypts to the old contents: pvcreate refuses a physical volume
    /// that is in a group ("without -ff", deepin's first real cycle), LVM,
    /// md or udev may take the old layers up as soon as the container is
    /// open, and an LV load leaves empty (NTFS, a closed LUKS container)
    /// would have its old filesystem.  A container luksFormat makes has a
    /// new volume key, and none of this.  So, on the raw device, where
    /// nothing sees the old signatures even for a moment: both ends of each
    /// data segment, and of each LV of the group on the container, which
    /// vgcfgrestore puts back at the same extents.
    ///
    /// Only the assemble stage has this, and it would clear a finished
    /// restore just as well: `--through` runs assemble again once close has
    /// taken the containers' nodes away, the partition stage skipped by its
    /// record (or by the table alone, without --erase).  So such a run is
    /// refused before it writes anything, unless this session's partition
    /// stage has just emptied the disk, and the stage's first command looks
    /// at every container once more (load/keptwipe.rs).  wipefs goes first,
    /// for its `O_EXCL` open: a container still open stops there, with
    /// nothing of it written.  And the header goes on last, so no offset here
    /// can harm it.
    pub(super) fn kept_wipe(&mut self, name: &str, under: &str, dev: &str, c: &Value) -> Vec<Cmd> {
        // autorewritten
        let segments = match kept_segments(c) {
            Ok(segments) => segments,
            Err(why) => {
                self.problems.push(format!("{under}: {why}"));
                return vec![];
            }
        };
        let mut out = vec![Cmd::new(&["wipefs", "--all", dev]).why(format!(
            "{dev}: what the source's volume key would bring back of its old contents, cleared before its header is there (wipefs first: it refuses a container still open)"
        ))];
        out.extend(segments.iter().map(|g| {
            zero_segment(dev, g.offset, g.size).why(format!(
                "{under}: its data segment's first {} MiB and last {} MiB",
                KEPT_HEAD >> 20,
                ZERO_TAIL >> 20
            ))
        }));
        // With one segment, a byte of the container is that byte of the
        // segment; with more (a reencryption under way) the LVs aren't
        // worked out.
        if let [segment] = segments.as_slice() {
            out.extend(self.zero_lvs(name, under, dev, segment));
        }
        out
    }

    /// Both ends of each LV of the group on the container NAME, zeroed on
    /// DEV through the container's one SEGMENT.
    fn zero_lvs(&self, name: &str, under: &str, dev: &str, segment: &Segment) -> Vec<Cmd> {
        // autorewritten
        let end = match segment.size {
            Some(size) => segment.offset.checked_add(size),
            None => self.layout.device(under).and_then(|v| num(v, "size_bytes")),
        };
        let fits = |at: u64, len: u64| {
            at % 512 == 0 && len % 512 == 0 && at.checked_add(len).is_some_and(|e| Some(e) <= end)
        };
        let mut out = Vec::new();
        let mut last = String::new();
        for (lv, at, len) in self.lvs_on(name) {
            let at = segment.offset.checked_add(at);
            let Some(at) = at.filter(|at| fits(*at, len)) else {
                continue;
            };
            let mut z = zero_at(dev, at, len);
            if lv != last {
                z = z.why(format!("{lv}: where it starts and ends in the container"));
                last = lv;
            }
            out.push(z);
        }
        out
    }

    /// `lv_ends` of each group (its LVs as `VG/LV`) on the device NAME.
    fn lvs_on(&self, name: &str) -> Vec<(String, u64, u64)> {
        // autorewritten
        let mut lvs = Vec::new();
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            let group = vg.get_str("name").unwrap_or_default();
            let pvs = vg.arr_at(&["physical_volumes"]).iter();
            for pv in pvs.filter(|pv| pv.get_str("device") == Some(name)) {
                let ends = lv_ends(vg, pv, KEPT_HEAD).into_iter();
                lvs.extend(ends.map(|(lv, at, len)| (format!("{group}/{lv}"), at, len)));
            }
        }
        lvs
    }
}
