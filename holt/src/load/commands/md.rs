//! md arrays, and the partitions inside them.

use super::Builder;
use super::cmd::{Cmd, settled_unless_gone};
use super::names::{num, s};
use crate::json::Value;
use crate::load::codes::{Problem, ProblemCode};

/// mdadm's name for a layout number sysfs gives.
pub fn md_layout_name(level: &str, n: u64) -> Option<String> {
    match level {
        "raid5" | "raid6" | "raid4" => Some(
            match n {
                0 => "left-asymmetric",
                1 => "right-asymmetric",
                2 => "left-symmetric",
                3 => "right-symmetric",
                4 => "parity-first",
                5 => "parity-last",
                _ => return None,
            }
            .to_string(),
        ),
        "raid10" => {
            let near = n & 0xff;
            let far = (n >> 8) & 0xff;
            let offset = n & 0x10000 != 0;
            Some(if offset {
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
        let parts: Vec<(String, String)> = v
            .get("partitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let n = s(p, "name")?;
                let ty = p
                    .str_at(&["content", "type"])
                    .or(p.str_at(&["unrecognised", "type"]))
                    .unwrap_or("nothing recognised")
                    .to_string();
                Some((n, ty))
            })
            .collect();
        if parts.is_empty() {
            return;
        }
        let l = self.layout;
        let named = |list: &str, key: &str, dev: &str, skip_swap: bool| {
            l.arr(&["storage", list]).iter().any(|e| {
                e.get(key).and_then(Value::as_str) == Some(dev)
                    && !(skip_swap && s(e, "type").as_deref() == Some("swap"))
            })
        };
        let mut used = Vec::new();
        let mut soft = Vec::new();
        let mut rest = Vec::new();
        for (p, ty) in &parts {
            let at: Vec<String> = l
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| s(e, "resolves_to").as_deref() == Some(p.as_str()))
                .filter_map(|e| s(e, "file"))
                .filter(|f| f.starts_with('/'))
                .collect();
            let what = if at.is_empty() {
                format!("{p} ({ty})")
            } else {
                format!("{p} ({ty}, {})", at.join(", "))
            };
            if l.md_partition_use(p).is_some() {
                used.push(what);
            } else if named("fstab", "resolves_to", p, true)
                || named("mounts", "device", p, false)
                || named("backup_sources", "device", p, false)
            {
                // Only nofail or noauto fstab lines, a mount or the backup:
                // the restored system boots without it, as before this was
                // checked (audit b3, probe-2-nofail).
                soft.push(what);
            } else {
                rest.push(what);
            }
        }
        if !used.is_empty() {
            self.problems.push(format!(
                "md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they would not come back, their files restored into the filesystem above and their fstab lines failing at boot; put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                used.join(", ")
            ));
        }
        if !soft.is_empty() {
            self.notes.push(format!(
                "WARNING: md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they won't come back; the array is made without them, what the backup has under their mount points is restored into the filesystem above, and no fstab line the boot waits for names them (theirs, if any, are nofail or noauto); but whatever else mounts them at boot, such as a systemd .mount unit, finds no device: the boot waits for it (90 s by default), and stops in emergency mode if local-fs.target requires that unit, so disable it on the restored system; to keep them, put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                soft.join(", ")
            ));
        }
        if !rest.is_empty() {
            self.notes.push(format!(
                "md array {name} has a partition table: bko-holt load makes no partitions inside an md array, so it doesn't make {} again (nothing mounts a filesystem from them, and the backup doesn't have them); on the source's own disks they may still be there afterwards, but don't count on that",
                rest.join(", ")
            ));
        }
        // (Refused where a target holds them: `closed_problems`.)
        if !crate::load::unbacked::lost_md_partitions(l, name).is_empty() {
            self.closed.push(name.to_string());
        }
    }

    pub(super) fn md(&mut self, v: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
        let name = s(v, "name").unwrap_or_default();
        self.md_partitions(v, &name);
        let md = v.get("md").cloned().unwrap_or(Value::Null);
        let node = outs.first().map(|o| o.1.clone()).unwrap_or_default();
        let level = s(&md, "level").unwrap_or_default();
        let n = num(&md, "raid_disks").unwrap_or(0);
        if n > u64::from(crate::probe::md::MAX_DISKS) {
            self.problems.push(format!(
                "md array {name}: the layout gives it {n} devices (raid_disks), more than the {} an md array can have: the layout file is damaged or was changed",
                crate::probe::md::MAX_DISKS
            ));
            return;
        }
        let n = n as usize;
        let mut slots: Vec<String> = vec!["missing".into(); n];
        // Members outside the array's slots (sysfs slot `none` or
        // `journal`): hot spares, counted with --spare-devices, and the
        // RAID4/5/6 write journal, given with --write-journal; mdadm
        // refuses more devices than --raid-devices without them.  A member
        // the kernel had marked faulty and taken out of its slot is left
        // out, with a note: it held nothing of the array's.
        let mut spares: Vec<String> = Vec::new();
        let mut journals: Vec<String> = Vec::new();
        let mut first_member = None;
        let mut first_active = None;
        // (source device, node here) of each member, for open.
        let mut members: Vec<(String, String)> = Vec::new();
        for m in md
            .get("members")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let dev = s(m, "device").unwrap_or_default();
            let node = self.names.node(&dev);
            let slot = s(m, "slot").unwrap_or_default();
            let state = s(m, "state").unwrap_or_default();
            let has = |w: &str| state.split(',').any(|x| x.trim() == w);
            match slot.parse::<usize>().ok() {
                Some(i) if i < n => {
                    first_active.get_or_insert(dev.clone());
                    slots[i] = node.clone();
                }
                _ if slot == "journal" || has("journal") => journals.push(node.clone()),
                _ if has("faulty") => {
                    if !self.md_left_out.contains(&dev) {
                        self.md_left_out.push(dev.clone());
                    }
                    self.notes.push(format!(
                        "md array {name}: its member {dev} was marked faulty and out of the array (slot {}): it is left out, as the source's array ran without it; {node} gets only its partition",
                        if slot.is_empty() { "not recorded" } else { slot.as_str() }
                    ));
                    continue;
                }
                _ => spares.push(node.clone()), // a hot spare
            }
            first_member.get_or_insert(dev.clone());
            members.push((dev, node));
        }
        if journals.len() > 1 {
            self.problems.push(format!(
                "md array {name}: the dump gives it {} write journals ({}); md takes one",
                journals.len(),
                journals.join(", ")
            ));
        }
        // The superblock's figures (version, data offset, bitmap) from a
        // member in a slot: a spare's or journal's may differ.
        let sb = first_active
            .or(first_member)
            .and_then(|m| self.layout.content(&m).cloned())
            .unwrap_or(Value::Null);
        let meta = s(&md, "metadata_version")
            .or_else(|| s(&sb, "version"))
            .unwrap_or("1.2".into());
        // Firmware RAID (audit probe-4): Intel Matrix Storage (IMSM) or
        // SNIA DDF, the metadata the machine's firmware (its "RAID" mode)
        // keeps: md records it as `external:` (`external:imsm`, a
        // container; `external:/md127/0`, a volume in it).  `mdadm
        // --create --metadata=external:...` refuses that, after the
        // partition stage has wiped the targets.
        if meta.starts_with("external:") {
            self.coded(Problem::new(ProblemCode::Unsupported, format!("md array {name}: firmware RAID (metadata {meta}: Intel Matrix Storage/IMSM or DDF, which the machine's firmware sets up), not a native md array: bko-holt load can't make it, so it can't restore this layout")).with("what", "md_external_metadata"));
        }
        let mut a = vec![
            "mdadm".to_string(),
            "--create".into(),
            node.clone(),
            "--run".into(),
            "--assume-clean".into(),
            format!("--metadata={meta}"),
            format!("--level={level}"),
        ];
        // An array of one device (a mirror shrunk to one disk, or made to
        // be grown later): mdadm creates it only with --force, given
        // before the number ("'1' is an unusual number of drives").
        if n == 1 {
            a.push("--force".into());
        }
        a.push(format!("--raid-devices={n}"));
        if !spares.is_empty() {
            a.push(format!("--spare-devices={}", spares.len()));
        }
        if let Some(j) = journals.first() {
            a.push(format!("--write-journal={j}"));
        }
        if let Some(c) = num(&md, "chunk_size").filter(|&c| c > 0 && level != "raid1") {
            a.push(format!("--chunk={}K", c / 1024));
        }
        if let Some(l) = num(&md, "layout").and_then(|l| md_layout_name(&level, l)) {
            a.push(format!("--layout={l}"));
        }
        if let Some(u) = s(&md, "uuid") {
            a.push(format!("--uuid={u}"));
        }
        if let Some(full) = s(&md, "name") {
            match full.split_once(':') {
                Some((host, short)) => {
                    a.push(format!("--homehost={host}"));
                    a.push(format!("--name={short}"));
                }
                None => a.push(format!("--name={full}")),
            }
        }
        // Metadata 1.0 keeps the data at the start of the member (offset 0),
        // which mdadm's --data-offset refuses: only 1.1 and 1.2 take one.
        if meta.starts_with('1') {
            if let Some(off) = num(&sb, "data_offset_bytes").filter(|&o| o > 0) {
                a.push(format!("--data-offset={}K", off / 1024));
            }
        }
        let bitmap = sb
            .get("write_intent_bitmap")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        a.push(format!(
            "--bitmap={}",
            if bitmap { "internal" } else { "none" }
        ));
        a.extend(slots);
        a.extend(spares);
        out.push(Cmd {
            argv: a,
            why: Some(format!("md array {name} ({level})")),
            ..Cmd::default()
        });
        self.closers.push(settled_unless_gone(
            &["test", "-e", &node],
            &format!("{node}: not there, nothing to stop"),
            &["mdadm", "--stop", &node],
        ));
        self.open_md(&name, &node, s(&md, "uuid").as_deref(), &level, &members);
    }
}
