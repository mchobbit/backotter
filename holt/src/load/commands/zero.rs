//! Old signatures zeroed, and what holds a disk let go of, before anything
//! new is written there.

use super::Builder;
use super::cmd::{Cmd, lvm_argv};
use super::names::{num, s};
use crate::json::Value;
use crate::load::layout::{Disk, Part};
use crate::load::shell_quote;

/// How much of a disk's (and each new partition's) start and end the
/// partition stage zeroes.  wipefs erases only the magic it recognizes, on
/// the device it's given; these cover what sits around it: a GPT and its
/// backup at the disk's end, the LVM label and metadata area, LUKS2's two
/// headers, md 1.1/1.2 superblocks at the start and 0.90/1.0 ones at the
/// end, ZFS's two labels at each end, filesystem superblocks.
pub const ZERO_HEAD: u64 = 4 << 20;

pub const ZERO_TAIL: u64 = 1 << 20;

/// As `ZERO_HEAD`, for what a kept LUKS2 header brings back (`kept_wipe`):
/// past 4 MiB, the furthest from its start that a LUKS2 container's second
/// header can be.
pub(super) const KEPT_HEAD: u64 = 8 << 20;

/// `dd` writing COUNT blocks of BS zero bytes to DEV, SEEK blocks in.
pub(crate) fn zero(dev: &str, bs: u64, seek: u64, count: u64) -> Cmd {
    let mut a = vec![
        "dd".to_string(),
        "if=/dev/zero".into(),
        format!("of={dev}"),
        format!("bs={bs}"),
    ];
    if seek > 0 {
        a.push(format!("seek={seek}"));
    }
    a.push(format!("count={count}"));
    a.push("conv=fsync".into());
    Cmd::new(&a)
}

/// A target disk's first 4 MiB and last 1 MiB, its size read when it runs
/// (`blockdev --getsz`, in 512-byte sectors, whatever the disk's own).
pub(crate) fn zero_disk(dev: &str) -> Vec<Cmd> {
    let tail = ZERO_TAIL / 512;
    let q = shell_quote(dev);
    vec![
        Cmd::new(&["dd", "if=/dev/zero", &format!("of={dev}"), "bs=1M", &format!("count={}", ZERO_HEAD >> 20), "conv=fsync"]).why(format!("{dev}: its first {} MiB zeroed, and its last {} MiB (a GPT's backup, md 0.90/1.0 superblocks, ZFS's end labels)", ZERO_HEAD >> 20, ZERO_TAIL >> 20)),
        Cmd::new(&["sh", "-c", &format!("n=$(blockdev --getsz {q}) && dd if=/dev/zero of={q} bs=512 seek=$((n - {tail})) count={tail} conv=fsync")]),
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
    let end = size.map_or_else(
        || "e=$n".to_string(),
        |s| format!("e={}", offset.saturating_add(s) / 512),
    );
    let (o, head, tail) = (offset / 512, KEPT_HEAD / 512, ZERO_TAIL / 512);
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "d={}; o={o}; n=$(blockdev --getsz \"$d\") || exit; {end}; \
[ \"$o\" -lt \"$e\" ] && [ \"$e\" -le \"$n\" ] || {{ echo \"$d has $n sectors: the data segment ($o to $e) isn't in it\" >&2; exit 1; }}; \
h=$((o + {head})); [ \"$h\" -le \"$e\" ] || h=$e; t=$((e - {tail})); [ \"$t\" -ge \"$h\" ] || t=$h; \
z() {{ [ \"$1\" -ge \"$2\" ] || dd if=/dev/zero of=\"$d\" bs=512 seek=\"$1\" count=$(($2 - $1)) conv=notrunc,fsync; }}; z \"$o\" \"$h\" && z \"$t\" \"$e\"",
            shell_quote(dev)
        ),
    ])
}

/// Where the LVs of VG start and end on its physical volume PV, in bytes
/// of PV: (LV, offset, length), the first HEAD and the last 1 MiB of each
/// (of each of its stripes).  Any number the dump lacks, or that overflows,
/// leaves that LV out.
pub(in crate::load) fn lv_ends(vg: &Value, pv: &Value, head: u64) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    let (Some(pv_name), Some(start), Some(ext)) = (
        s(pv, "name"),
        num(pv, "pe_start_bytes"),
        num(vg, "extent_size_bytes"),
    ) else {
        return out;
    };
    for lv in vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = s(lv, "name").unwrap_or_default();
        let segs = lv.get("segments").and_then(Value::as_array);
        let segs = segs.map_or(&[][..], |a| a);
        // How far into the LV the segment starts.
        let mut into = 0u64;
        for (i, seg) in segs.iter().enumerate() {
            let last = i + 1 == segs.len();
            let stripes = seg.get("stripes").and_then(Value::as_array);
            let stripes = stripes.map_or(&[][..], |a| a);
            let n = (stripes.len() / 2) as u64;
            let Some(len) = num(seg, "extent_count")
                .and_then(|c| c.checked_div(n))
                .and_then(|c| c.checked_mul(ext))
                .filter(|&l| l > 0)
            else {
                continue;
            };
            let head = head.saturating_sub(into / n).min(len);
            into = into.saturating_add(len.saturating_mul(n));
            for st in stripes.chunks_exact(2) {
                let at = st[1]
                    .as_u64()
                    .and_then(|e| e.checked_mul(ext))
                    .and_then(|b| b.checked_add(start))
                    .filter(|b| b.checked_add(len).is_some());
                let Some(at) = at.filter(|_| st[0].as_str() == Some(pv_name.as_str())) else {
                    continue;
                };
                let tail = if last { (len - head).min(ZERO_TAIL) } else { 0 };
                for (o, l) in [(at, head), (at + len - tail, tail)] {
                    if l > 0 {
                        out.push((name.clone(), o, l));
                    }
                }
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
    use crate::load::release::Action;
    if steps.is_empty() {
        return vec![];
    }
    let mut disks: Vec<String> = Vec::new();
    for d in steps
        .iter()
        .flat_map(|s| s.disks.iter())
        .map(|d| format!("/dev/{d}"))
    {
        if !disks.contains(&d) {
            disks.push(d);
        }
    }
    let mut out = vec![Cmd::new(&["udevadm", "settle"]).why(format!(
        "--erase {}: what this system started on it (at boot, most often) is let go of first, top of the stack down; none of it is mounted, swap, open, or on a disk not named with --erase",
        disks.join(", ")
    ))];
    for st in steps {
        let why = format!("{} ({})", st.what(), st.stops.join(", "));
        let c = match &st.action {
            Action::Pool(n) => Cmd::new(&["zpool", "export", n]),
            Action::Crypt(n) => Cmd::new(&["cryptsetup", "close", n]),
            Action::Lvm { vg, pvs } => {
                let devices = pvs.join(",");
                Cmd::new(&lvm_argv("vgchange", &devices, &["--activate", "n", vg]))
            }
            Action::Md(n) => Cmd::new(&["mdadm", "--stop", &format!("/dev/{n}")]),
            Action::Dm(n) => Cmd::new(&["dmsetup", "remove", n]),
        };
        out.push(c.why(why));
    }
    out.push(
        Cmd::new(&["udevadm", "settle"])
            .why("udev done with what was let go of, before wipefs opens the disks O_EXCL"),
    );
    out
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
        let segs = c.get("segments").and_then(Value::as_array);
        let segs: Vec<(Option<u64>, Option<u64>, bool)> = segs
            .into_iter()
            .flatten()
            .map(|g| {
                (
                    num(g, "offset").filter(|o| o % 512 == 0),
                    num(g, "size"),
                    g.get("integrity").is_some_and(|i| !i.is_null()),
                )
            })
            .collect();
        if segs.is_empty() || segs.iter().any(|(o, _, _)| o.is_none()) {
            self.problems.push(format!("{under}: the dump doesn't say where its kept LUKS2 header's data segment starts, so what the source's volume key would bring back there can't be cleared"));
            return vec![];
        }
        if segs.iter().any(|(_, _, integrity)| *integrity) {
            self.problems.push(format!("{under}: its kept LUKS2 header has dm-integrity under the data segment, whose superblock and tags aren't in the header: load can't make them again"));
            return vec![];
        }
        let mut out = vec![Cmd::new(&["wipefs", "--all", dev]).why(format!(
            "{dev}: what the source's volume key would bring back of its old contents, cleared before its header is there (wipefs first: it refuses a container still open)"
        ))];
        for (offset, size, _) in &segs {
            out.push(zero_segment(dev, offset.unwrap_or(0), *size).why(format!(
                "{under}: its data segment's first {} MiB and last {} MiB",
                KEPT_HEAD >> 20,
                ZERO_TAIL >> 20
            )));
        }
        // With one segment, a byte of the container is that byte of the
        // segment; with more (a reencryption under way) the LVs aren't
        // worked out.
        let [(Some(offset), size, _)] = segs[..] else {
            return out;
        };
        let have = self.layout.device(under).and_then(|v| num(v, "size_bytes"));
        let end = size.map_or(have, |s| offset.checked_add(s));
        let mut lvs: Vec<(String, u64, u64)> = Vec::new();
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            let pvs = vg.get("physical_volumes").and_then(Value::as_array);
            for pv in pvs.into_iter().flatten() {
                if s(pv, "device").as_deref() == Some(name) {
                    let vn = s(vg, "name").unwrap_or_default();
                    lvs.extend(
                        lv_ends(vg, pv, KEPT_HEAD)
                            .into_iter()
                            .map(|(l, o, n)| (format!("{vn}/{l}"), o, n)),
                    );
                }
            }
        }
        let mut last = String::new();
        for (lv, o, len) in lvs {
            let Some(at) = offset.checked_add(o).filter(|a| {
                a % 512 == 0
                    && len % 512 == 0
                    && a.checked_add(len)
                        .is_some_and(|e| end.is_some_and(|end| e <= end))
            }) else {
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
}
