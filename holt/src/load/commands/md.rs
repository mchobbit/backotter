//! md arrays, and the partitions inside them.

use super::Builder;
use super::cmd::{Cmd, settled_unless_gone};
use super::names::{num, s};
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};

/// mdadm's name for a layout number sysfs gives.
pub fn md_layout_name(level: &str, n: u64) -> Option<String> {
    // autorewritten
    match level {
        "raid4" | "raid5" | "raid6" => {
            let parity = [
                "left-asymmetric",
                "right-asymmetric",
                "left-symmetric",
                "right-symmetric",
                "parity-first",
                "parity-last",
            ];
            let name = parity.get(usize::try_from(n).ok()?)?;
            Some((*name).to_string())
        }
        "raid10" => {
            let (near, far, is_offset) = (n & 0xff, (n >> 8) & 0xff, n & 0x10000 != 0);
            Some(if is_offset {
                format!("o{far}")
            } else if far > 1 {
                format!("f{far}")
            } else {
                format!("n{near}")
            })
        }
        _ => None,
    }
}

/// How many of an array's members of LEVEL hold parity, in each row.
pub(crate) fn md_parity(level: &str) -> usize {
    match level {
        "raid4" | "raid5" => 1,
        "raid6" => 2,
        _ => 0,
    }
}

/// An array's members by what they are to it: their nodes here.
struct Members {
    /// One for each slot, `missing` where the dump has none.
    slots: Vec<String>,
    /// Hot spares, outside the slots (sysfs slot `none`): counted with
    /// --spare-devices, as mdadm refuses more devices than --raid-devices
    /// without it.
    spares: Vec<String>,
    /// The RAID4/5/6 write journal (slot `journal`): --write-journal.
    journals: Vec<String>,
    /// All of these in the dump's order: (source device, node here).
    all: Vec<(String, String)>,
    /// The first source device in a slot.
    first_active: Option<String>,
}

impl Members {
    /// The source device whose superblock has the array's figures (version,
    /// data offset, bitmap): one in a slot, as a spare's or journal's may
    /// differ.
    fn superblock_of(&self) -> Option<&str> {
        let first = self.all.first().map(|(dev, _)| dev);
        self.first_active.as_ref().or(first).map(String::as_str)
    }

    /// How many slots have no member.
    fn missing(&self) -> usize {
        self.slots.iter().filter(|x| *x == "missing").count()
    }

    /// Whether an array of LEVEL made of these has parity to compute: with as
    /// many missing as it has of that, there is none.
    fn parity_due(&self, level: &str) -> bool {
        self.missing() < md_parity(level)
    }
}

/// `mdadm --create` of NODE from the dump's MD facts, a member's SUPERBLOCK
/// and the array's METADATA version.
fn md_create(
    node: &str,
    md: &Value,
    superblock: &Value,
    metadata: &str,
    members: &Members,
) -> Vec<String> {
    // autorewritten
    let level = md.get_str("level").unwrap_or_default();
    let n = members.slots.len();
    let due = members.parity_due(level);
    let mut argv: Vec<String> = ["mdadm", "--create", node, "--run"]
        .map(str::to_string)
        .to_vec();
    // The partition stage zeroes only the ends of the members: what is
    // between them needn't agree.  Of the copies of a mirror it doesn't
    // matter, as nothing reads what wasn't written; but md may go by old
    // parity as it writes, and a rebuild after a disk's failure does.
    // DECISION(parity-resync): RAID4, 5 and 6 are made with a resync due, which their superblocks
    // record: md computes the parity from the data, and goes on by itself after a restart.
    // Alternative: --assume-clean, and a note to start a repair. Default, not asked.
    // (Where no parity is due it's given too: mdadm sees that by itself, but
    // not always where there is a write journal, and md doesn't start such an
    // array unless it's clean.)
    if !due {
        argv.push("--assume-clean".into());
    }
    argv.push(format!("--metadata={metadata}"));
    argv.push(format!("--level={level}"));
    // An array of one device (a mirror shrunk to one disk, or made to
    // be grown later): mdadm creates it only with --force, given
    // before the number ("'1' is an unusual number of drives").
    // A RAID4 or RAID5: without it mdadm takes the last member for a
    // spare, and rebuilds that from the others, over what it held.  (Not
    // a RAID6: with one member missing, md then doesn't start it.)
    if n == 1 || (due && md_parity(level) == 1) {
        argv.push("--force".into());
    }
    argv.push(format!("--raid-devices={n}"));
    if !members.spares.is_empty() {
        argv.push(format!("--spare-devices={}", members.spares.len()));
    }
    if let Some(journal) = members.journals.first() {
        argv.push(format!("--write-journal={journal}"));
    }
    if let Some(bytes) = num(md, "chunk_size").filter(|&c| c > 0 && level != "raid1") {
        argv.push(format!("--chunk={}K", bytes / 1024));
    }
    // (mdadm refuses a layout for a RAID4, which has one: "not meaningful".)
    let layout = num(md, "layout").filter(|_| level != "raid4");
    if let Some(layout) = layout.and_then(|l| md_layout_name(level, l)) {
        argv.push(format!("--layout={layout}"));
    }
    if let Some(uuid) = md.get_str("uuid") {
        argv.push(format!("--uuid={uuid}"));
    }
    if let Some(full) = md.get_str("name") {
        let (host, short) = full
            .split_once(':')
            .map_or((None, full), |(h, n)| (Some(h), n));
        argv.extend(host.map(|h| format!("--homehost={h}")));
        argv.push(format!("--name={short}"));
    }
    // Metadata 1.0 keeps the data at the start of the member (offset 0),
    // which mdadm's --data-offset refuses: only 1.1 and 1.2 take one.
    let offset = num(superblock, "data_offset_bytes").filter(|&o| o > 0);
    if let Some(bytes) = offset.filter(|_| metadata.starts_with('1')) {
        argv.push(format!("--data-offset={}K", bytes / 1024));
    }
    let has_bitmap = superblock.get_bool("write_intent_bitmap") == Some(true);
    let bitmap = if has_bitmap { "internal" } else { "none" };
    argv.push(format!("--bitmap={bitmap}"));
    argv.extend_from_slice(&members.slots);
    argv.extend_from_slice(&members.spares);
    argv
}

impl Builder<'_> {
    /// An md array's own partitions (a table on md0, md0p1 ...): nothing
    /// here makes them (`probe-2`), so the array comes back without them.
    /// One that the boot waits for (an fstab line without nofail or
    /// noauto), a crypttab line or a stack on it needs is a problem: its
    /// files would land on the filesystem above and the boot would stop.
    /// One that only nofail or noauto fstab lines, a mount or the backup
    /// name is a WARNING note: the restored system boots as it did before
    /// this was checked, with those files in the filesystem above.  The
    /// dump reads no systemd .mount units, so one of those is not told
    /// apart from a mount by hand: its restored unit waits for the device
    /// at boot (90 s), and one local-fs.target requires stops the boot, as
    /// on origin/main; the WARNING says so (audit b5
    /// mount-unit-warning-wording).  One that only swap or nothing uses is
    /// a note.
    fn md_partitions(&mut self, v: &Value, name: &str) {
        // autorewritten
        let mut waited_for = Vec::new();
        let mut mounted = Vec::new();
        let mut rest = Vec::new();
        for p in v.arr_at(&["partitions"]) {
            let Some(dev) = p.get_str("name") else {
                continue;
            };
            let called = self.md_partition_called(p, dev);
            if self.layout.md_partition_use(dev).is_some() {
                waited_for.push(called);
            } else if self.is_mounted_or_backed_up(dev) {
                // Only nofail or noauto fstab lines, a mount or the backup:
                // the restored system boots without it, as before this was
                // checked (audit b3, probe-2-nofail).
                mounted.push(called);
            } else {
                rest.push(called);
            }
        }
        if waited_for.is_empty() && mounted.is_empty() && rest.is_empty() {
            return;
        }
        if !waited_for.is_empty() {
            self.problems.push(format!(
                "md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they would not come back, their files restored into the filesystem above and their fstab lines failing at boot; put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                waited_for.join(", ")
            ));
        }
        if !mounted.is_empty() {
            self.notes.push(format!(
                "WARNING: md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they won't come back; the array is made without them, what the backup has under their mount points is restored into the filesystem above, and no fstab line the boot waits for names them (theirs, if any, are nofail or noauto); but whatever else mounts them at boot, such as a systemd .mount unit, finds no device: the boot waits for it (90 s by default), and stops in emergency mode if local-fs.target requires that unit, so disable it on the restored system; to keep them, put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                mounted.join(", ")
            ));
        }
        if !rest.is_empty() {
            self.notes.push(format!(
                "md array {name} has a partition table: bko-holt load makes no partitions inside an md array, so it doesn't make {} again (nothing mounts a filesystem from them, and the backup doesn't have them); on the source's own disks they may still be there afterwards, but don't count on that",
                rest.join(", ")
            ));
        }
        // (Refused where a target holds them: `closed_problems`.)
        if !crate::load::unbacked::lost_md_partitions(self.layout, name).is_empty() {
            self.closed.push(name.to_string());
        }
    }

    /// What the plan calls an array's partition P (DEV): its type and where
    /// fstab mounts it.
    fn md_partition_called(&self, p: &Value, dev: &str) -> String {
        // autorewritten
        let ty = p
            .str_at(&["content", "type"])
            .or_else(|| p.str_at(&["unrecognised", "type"]))
            .unwrap_or("nothing recognised");
        let at: Vec<&str> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| e.get_str("resolves_to") == Some(dev))
            .filter_map(|e| e.get_str("file"))
            .filter(|f| f.starts_with('/'))
            .collect();
        if at.is_empty() {
            format!("{dev} ({ty})")
        } else {
            format!("{dev} ({ty}, {})", at.join(", "))
        }
    }

    /// Whether an fstab line (not a swap's), a mount or the backup names DEV.
    fn is_mounted_or_backed_up(&self, dev: &str) -> bool {
        let storage = |list: &str| self.layout.arr(&["storage", list]).iter();
        storage("fstab")
            .any(|e| e.get_str("resolves_to") == Some(dev) && e.get_str("type") != Some("swap"))
            || storage("mounts")
                .chain(storage("backup_sources"))
                .any(|m| m.get_str("device") == Some(dev))
    }

    /// The members of array NAME, of N slots, from its MD facts.  One the
    /// kernel had marked faulty and taken out of its slot is left out, with a
    /// note: it held nothing of the array's.
    fn md_members(&mut self, name: &str, md: &Value, n: usize) -> Members {
        // autorewritten
        let mut members = Members {
            slots: vec!["missing".into(); n],
            spares: vec![],
            journals: vec![],
            all: vec![],
            first_active: None,
        };
        for m in md.arr_at(&["members"]) {
            let dev = s(m, "device").unwrap_or_default();
            let node = self.names.node(&dev);
            let slot = m.get_str("slot").unwrap_or_default();
            let state = m.get_str("state").unwrap_or_default();
            let has = |word: &str| state.split(',').any(|x| x.trim() == word);
            match slot.parse::<usize>() {
                Ok(i) if i < n => {
                    members.first_active.get_or_insert(dev.clone());
                    members.slots[i].clone_from(&node);
                }
                _ if slot == "journal" || has("journal") => members.journals.push(node.clone()),
                _ if has("faulty") => {
                    self.notes.push(format!(
                        "md array {name}: its member {dev} was marked faulty and out of the array (slot {}): it is left out, as the source's array ran without it; {node} gets only its partition",
                        if slot.is_empty() { "not recorded" } else { slot }
                    ));
                    if !self.md_left_out.contains(&dev) {
                        self.md_left_out.push(dev);
                    }
                    continue;
                }
                _ => members.spares.push(node.clone()),
            }
            members.all.push((dev, node));
        }
        members
    }

    /// Makes array V on the node of OUTS.
    pub(super) fn md(&mut self, v: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
        // autorewritten
        let name = s(v, "name").unwrap_or_default();
        self.md_partitions(v, &name);
        let md = v.get("md").unwrap_or(&Value::Null);
        let n = num(md, "raid_disks").unwrap_or(0);
        let most = crate::probe::md::MAX_DISKS;
        if n > u64::from(most) {
            self.problems.push(format!(
                "md array {name}: the layout gives it {n} devices (raid_disks), more than the {most} an md array can have: the layout file is damaged or was changed"
            ));
            return;
        }
        let members = self.md_members(&name, md, n as usize);
        if members.journals.len() > 1 {
            self.problems.push(format!(
                "md array {name}: the dump gives it {} write journals ({}); md takes one",
                members.journals.len(),
                members.journals.join(", ")
            ));
        }
        let superblock = members
            .superblock_of()
            .and_then(|dev| self.layout.content(dev))
            .unwrap_or(&Value::Null);
        let metadata = md
            .get_str("metadata_version")
            .or_else(|| superblock.get_str("version"))
            .unwrap_or("1.2");
        // Firmware RAID (audit probe-4): Intel Matrix Storage (IMSM) or
        // SNIA DDF, the metadata the machine's firmware (its "RAID" mode)
        // keeps: md records it as `external:` (`external:imsm`, a
        // container; `external:/md127/0`, a volume in it).  `mdadm
        // --create --metadata=external:...` refuses that, after the
        // partition stage has wiped the targets.
        if metadata.starts_with("external:") {
            self.coded(Problem::new(ProblemCode::Unsupported, format!("md array {name}: firmware RAID (metadata {metadata}: Intel Matrix Storage/IMSM or DDF, which the machine's firmware sets up), not a native md array: bko-holt load can't make it, so it can't restore this layout")).with("what", "md_external_metadata"));
        }
        let node = outs.first().map_or("", |(_, node)| node);
        let level = md.get_str("level").unwrap_or_default();
        out.push(
            Cmd::new(&md_create(node, md, superblock, metadata, &members))
                .why(format!("md array {name} ({level})")),
        );
        if members.parity_due(level) && members.missing() > 0 {
            // A RAID6 with one missing.  mdadm counts the journal as a device
            // before the slots, so it overlooks that the last one is missing,
            // and md refuses what it makes, after the targets were wiped.
            if !members.journals.is_empty() && members.slots.last().is_some_and(|x| x == "missing")
            {
                self.problems.push(format!(
                    "md array {name}: it is a RAID6 with a write journal, and the member in its last slot ({}) is missing: mdadm can't make such an array; on the source, add a disk in its place and let md rebuild it, then dump and back up again",
                    n - 1
                ));
            }
            self.notes.push(format!(
                "md array {name} ({level}): one of its members is missing, and its disks may hold old data, so md rebuilds another member from the rest in the background, during the restore and after a restart; until that is done (see /proc/mdstat), the array can't lose a disk"
            ));
        } else if members.parity_due(level) {
            self.notes.push(format!(
                "md array {name} ({level}): its disks may hold old data, so md computes its parity anew in the background, during the restore and after a restart; until that is done (see /proc/mdstat), a disk that fails can cost data"
            ));
        }
        self.closers.push(settled_unless_gone(
            &["test", "-e", node],
            &format!("{node}: not there, nothing to stop"),
            &["mdadm", "--stop", node],
        ));
        self.open_md(&name, node, md.get_str("uuid"), level, &members.all);
    }
}
