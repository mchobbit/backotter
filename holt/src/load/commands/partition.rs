//! The partition stage: each disk wiped, its table written by sfdisk, and
//! what sfdisk can't write.

use super::Builder;
use super::cmd::{Cmd, write_bytes};
use super::keyslots::{cipher_probes, non_aes_ciphers};
use super::names::part_path;
use super::zero::{release_cmds, zero_disk, zero_parts};
use crate::json::Value;
use crate::load::layout::{Disk, Part, Table, TableKind};
use crate::load::shell_quote;

/// The disk signature of a GPT disk's protective MBR (the dump's first
/// entry's uuid, blkid's SIGNATURE-01), when it isn't zero.
pub fn pmbr_signature(disk: Option<&Value>) -> Option<u32> {
    let u = disk?
        .at(&["partition_table", "protective_mbr", "entries", "0", "uuid"])?
        .as_str()?;
    u32::from_str_radix(u.split('-').next()?, 16)
        .ok()
        .filter(|&n| n != 0)
}

/// GPT attribute bits as sfdisk names them; the first it has no name for.
pub fn gpt_attrs(a: u64) -> Result<String, u32> {
    // autorewritten
    let names: Result<Vec<String>, u32> = (0..64)
        .filter(|bit| a & (1 << bit) != 0)
        .map(|bit| match bit {
            0 => Ok("RequiredPartition".to_string()),
            1 => Ok("NoBlockIOProtocol".to_string()),
            2 => Ok("LegacyBIOSBootable".to_string()),
            48..=63 => Ok(format!("GUID:{bit}")),
            _ => Err(bit),
        })
        .collect();
    Ok(names?.join(" "))
}

/// S as an sfdisk script's quoted value.  A newline, carriage return or
/// NUL would end the script's line (or its string) early: an error (ext-audit
/// 005).  libfdisk's script parser (script.c, `next_token`) has no escapes:
/// a `"` always opens or closes the string, so one inside can't be
/// written; and newer libfdisk unhexmangles a name= (`\x22` is read as
/// `"`), so a backslash isn't sure to stay itself.  Either is an error
/// here too: `sfdisk_script` leaves such a name out, and
/// `sfdisk_late_names` sets it from argv.  Any other byte is the source's
/// and is kept.
fn sfdisk_quote(s: &str) -> Result<String, String> {
    // autoreviewed: original kept
    if s.contains(['\n', '\r', '\0']) {
        return Err(format!(
            "{s:?} has a newline, carriage return or NUL, which an sfdisk script can't hold"
        ));
    }
    if !sfdisk_script_holds(s) {
        return Err(format!(
            "{s:?} has a double quote or a backslash, which an sfdisk script can't hold as it is"
        ));
    }
    Ok(format!("\"{s}\""))
}

/// Whether S (a GPT partition name) goes into an sfdisk script byte for
/// byte (`sfdisk_quote`): no double quote, no backslash.
fn sfdisk_script_holds(s: &str) -> bool {
    !s.contains(['"', '\\'])
}

/// Whether GPT partition name S is set by `sfdisk_late_names` (from argv,
/// after the script) rather than by the script: a double quote or a
/// backslash, and nothing that makes it an error (a newline, carriage
/// return or NUL).
pub fn gpt_name_set_late(s: &str) -> bool {
    !sfdisk_script_holds(s) && !s.contains(['\n', '\r', '\0'])
}

/// The `sfdisk --part-label` commands that give `d`'s GPT partitions on
/// /dev/TARGET the names `sfdisk_script` left out (a double quote or a
/// backslash, `sfdisk_quote`): sfdisk takes the name from argv as it is,
/// no quoting, no escapes (OG4 H-1).  A name with a newline, carriage
/// return or NUL stays `sfdisk_script`'s error: no plan line (nor argv,
/// for NUL) holds it.
pub fn sfdisk_late_names(d: &Disk, target: &str) -> Vec<Cmd> {
    // autorewritten
    if d.table.as_ref().is_none_or(|t| t.kind != TableKind::Gpt) {
        return Vec::new();
    }
    let dev = format!("/dev/{target}");
    let mut out = Vec::new();
    for p in by_number(d) {
        let Some(name) = p.label.as_ref().filter(|l| gpt_name_set_late(l)) else {
            continue;
        };
        let n = p.number.to_string();
        // `--`: a name that starts with '-' is no option.
        out.push(Cmd::new(&["sfdisk", "--part-label", "--", &dev, &n, name]).why(format!(
            "partition {n}'s GPT name, as the source's: it has a double quote or a backslash, which sfdisk's script can't hold as it is"
        )));
    }
    out
}

fn by_number(d: &Disk) -> Vec<&Part> {
    let mut parts: Vec<&Part> = d.parts.iter().collect();
    parts.sort_by_key(|p| p.number);
    parts
}

/// An MBR partition type as sfdisk's script takes it: the hex byte without
/// its 0x ("0x83": "83"), else an error (ext-audit 005).
fn mbr_type(t: &str) -> Result<&str, String> {
    let h = t.trim_start_matches("0x");
    if h.bytes().all(|c| c.is_ascii_hexdigit()) && u8::from_str_radix(h, 16).is_ok() {
        Ok(h)
    } else {
        Err(format!("MBR partition type {t:?} isn't a hex byte"))
    }
}

/// G when it is a GUID (`stick::is_uuid`), else an error naming WHAT
/// (ext-audit 005): the dump's GPT GUIDs go into the script as they are.
fn gpt_guid<'a>(g: &'a str, what: &str) -> Result<&'a str, String> {
    if crate::stick::is_uuid(g) {
        Ok(g)
    } else {
        Err(format!("{what} {g:?} isn't a GUID"))
    }
}

/// The sectors of SS bytes that ENTRIES entries of a GPT take: sfdisk
/// writes 128-byte ones, 128 of them where the dump gives no count (the
/// script has no table-length line then).
pub(crate) fn gpt_entry_sectors(entries: Option<u64>, ss: u64) -> u64 {
    entries
        .unwrap_or(128)
        .saturating_mul(128)
        .div_ceil(ss.max(1))
}

/// The last usable LBA sfdisk gives a GPT on a disk of TOTAL sectors when
/// the script has no last-lba line, and the most it takes in one (past it,
/// "Last LBA specified by script is out of range", and no table): the
/// backup's `ENTRY_SECTORS` of entries and its header end the disk.
pub(crate) fn sfdisk_last_usable(total: u64, entry_sectors: u64) -> u64 {
    total.saturating_sub(2 + entry_sectors)
}

/// The last-lba line `sfdisk_script` gives D's GPT T; None where it gives
/// none, and sfdisk ends the usable range (`sfdisk_last_usable`).  `NEW_END`
/// as `sfdisk_script`'s.  On one the same size the last usable LBA stays
/// put.  On a bigger disk the backup header goes to its end (sfdisk's
/// default), and the last usable LBA keeps the source's tail before it,
/// moved by the growth (`writetable::gpt_last_kept`: FreeBSD's 4 KiB-aligned
/// end, illumos' entry reserve).  Given only where that tail is longer than
/// sfdisk's own (the backup entries and header), so a table with the usual
/// tail is scripted as before.  sfdisk refuses a partition past the last
/// usable LBA, and a line past its own: `sizes::past_target` refuses both
/// before the wipe.
pub(crate) fn gpt_last_lba(d: &Disk, t: &Table, new_end: Option<u64>) -> Option<u64> {
    // autorewritten
    let Some(bytes) = new_end else {
        return t.last_usable_lba;
    };
    let ss = d.sector_size.max(1);
    let entry_sectors = gpt_entry_sectors(t.entry_count, ss);
    let total = bytes / ss;
    let kept = crate::load::writetable::gpt_last_kept(
        d.size_bytes / ss,
        t.last_usable_lba,
        t.backup_lba,
        total,
        entry_sectors,
    );
    // A partition the source ran into its own tail (a table out of spec)
    // still ends inside the usable range: sfdisk refuses one past last-lba,
    // and took it before the tail was kept.
    let ends = d.parts.iter().map(|p| p.start_lba + p.sectors);
    let last_used = ends.max().unwrap_or(0).saturating_sub(1);
    let last = kept.max(last_used);
    (last < sfdisk_last_usable(total, entry_sectors)).then_some(last)
}

/// The sfdisk script that makes `d`'s table on `target` (a kernel name).
/// `NEW_END`: None where the table stays the source's length (a target the
/// same size); the target's bytes where its end moves there (a bigger
/// target, or one --fit-largest sized the table to).
pub fn sfdisk_script(d: &Disk, target: &str, new_end: Option<u64>) -> Result<String, String> {
    // autorewritten
    let t = d.table.as_ref().ok_or("no partition table")?;
    let mut out = sfdisk_header(d, t, new_end)?;
    for p in by_number(d) {
        if p.sectors == 0 {
            return Err(format!(
                "the layout gives partition {} a size of 0, which none has: the layout file is damaged or was changed",
                p.number
            ));
        }
        let mut fields = vec![
            format!("start={}", p.start_lba),
            format!("size={}", p.sectors),
        ];
        fields.extend(match t.kind {
            TableKind::Gpt => gpt_fields(p)?,
            TableKind::Mbr => mbr_fields(p)?,
        });
        let node = part_path(target, p.number);
        out += &format!("{node} : {}\n", fields.join(", "));
    }
    Ok(out)
}

/// The script's lines before its partitions, the empty one that ends them too.
fn sfdisk_header(d: &Disk, t: &Table, new_end: Option<u64>) -> Result<String, String> {
    // autorewritten
    let gpt = t.kind == TableKind::Gpt;
    let mut lines = vec![format!("label: {}", if gpt { "gpt" } else { "dos" })];
    if let Some(id) = &t.id {
        let id = if gpt {
            gpt_guid(id, "the disk GUID")?
        } else {
            id
        };
        lines.push(format!("label-id: {id}"));
    }
    lines.push("unit: sectors".into());
    lines.push(format!("sector-size: {}", d.sector_size));
    if gpt {
        let numbers = [
            ("table-length", t.entry_count),
            ("first-lba", t.first_usable_lba),
            ("last-lba", gpt_last_lba(d, t, new_end)),
        ];
        let given = numbers.iter().filter_map(|(k, n)| Some((k, (*n)?)));
        lines.extend(given.map(|(k, n)| format!("{k}: {n}")));
    }
    Ok(lines.join("\n") + "\n\n")
}

/// GPT partition P's fields after its place: its type, GUID, name and
/// attributes.
fn gpt_fields(p: &Part) -> Result<Vec<String>, String> {
    // autorewritten
    let num = p.number;
    let ty = gpt_guid(&p.ptype, &format!("partition {num}'s type"))?;
    let mut f = vec![format!("type={}", ty.to_ascii_uppercase())];
    if let Some(u) = &p.uuid {
        let guid = gpt_guid(u, &format!("partition {num}'s GUID"))?;
        f.push(format!("uuid={}", guid.to_ascii_uppercase()));
    }
    // A name the script can't hold as it is is set after it
    // (sfdisk_late_names); one no plan line holds, an error.
    if let Some(l) = p.label.as_ref().filter(|l| !gpt_name_set_late(l)) {
        let name = sfdisk_quote(l).map_err(|e| format!("partition {num}'s name {e}"))?;
        f.push(format!("name={name}"));
    }
    let attrs = gpt_attrs(p.attributes).map_err(|bit| {
        format!("partition {num} has GPT attribute bit {bit}, which sfdisk can't set")
    })?;
    if !attrs.is_empty() {
        f.push(format!("attrs={}", sfdisk_quote(&attrs)?));
    }
    Ok(f)
}

/// MBR partition P's fields after its place: its type, and whether it's active.
fn mbr_fields(p: &Part) -> Result<Vec<String>, String> {
    let ty = mbr_type(&p.ptype).map_err(|e| format!("partition {}: {e}", p.number))?;
    let mut f = vec![format!("type={ty}")];
    if p.bootable {
        f.push("bootable".into());
    }
    Ok(f)
}

/// BYTES written over DEV's protective MBR from its byte AT.
fn patch_mbr(dev: &str, at: usize, bytes: &[u8]) -> Cmd {
    let octal: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    let (dev, count) = (shell_quote(dev), bytes.len());
    let script = format!(
        "printf '{octal}' | dd of={dev} bs=1 seek={at} count={count} conv=notrunc status=none"
    );
    Cmd::new(&["sh", "-c", &script])
}

impl Builder<'_> {
    pub(super) fn partition(&mut self) -> Vec<Cmd> {
        // autorewritten
        let restored = |n: &str| {
            self.disks_under(n)
                .iter()
                .any(|d| self.names.mapping.target_of(d).is_some())
        };
        let (probes, notes) = non_aes_ciphers(self.layout, &restored);
        self.notes.extend(notes);
        let mut out = cipher_probes(&probes);
        let mapping = self.names.mapping;
        out.extend(release_cmds(&mapping.release));
        if let Some(fam) = self.fam {
            out.extend(self.other_partition(fam));
            return out;
        }
        let layout = self.layout;
        for (src, target) in &mapping.pairs {
            if let Some(d) = layout.disk(src) {
                self.partition_disk(d, src, target, &mut out);
            }
        }
        if !out.is_empty() {
            out.push(Cmd::new(&["udevadm", "settle"]));
        }
        out
    }

    /// The steps that clear TARGET and give it the table of D, source disk
    /// SRC.
    fn partition_disk(&mut self, d: &Disk, src: &str, target: &str, out: &mut Vec<Cmd>) {
        // autorewritten
        let dev = format!("/dev/{target}");
        // wipefs first: it opens the disk O_EXCL, so a disk with a partition
        // still mounted or held fails here, before dd (which takes no such
        // lock) writes anything.
        out.push(Cmd::new(&["wipefs", "--all", &dev]).why(format!(
            "{src} -> {dev}: clear the old table and signatures"
        )));
        out.extend(zero_disk(&dev));
        if d.table.is_none() {
            out.push(Cmd::note(format!(
                "{src} has no partition table: its content goes on {dev} itself"
            )));
            return;
        }
        let dumped = self.layout.device(src);
        if let Some(sector) = dumped.and_then(crate::wholedisk::code_sector) {
            out.push(write_bytes(&dev, 0, &sector).why(format!(
                "{src} has an MBR with no partition: its boot code and disk signature, as the source's"
            )));
            return;
        }
        out.extend(zero_parts(d, &dev));
        out.push(
            Cmd::new(&["udevadm", "settle"])
                .why(format!("udev done with {dev} before sfdisk takes it")),
        );
        // Where the table's end moves: the target's size, as found (the
        // dump's own where the scan gave none).
        let new_end = self.names.mapping.new_end(src, d.size_bytes);
        let sfdisk = Cmd::new(&[
            "sfdisk",
            "--wipe",
            "always",
            "--wipe-partitions",
            "always",
            &dev,
        ]);
        match sfdisk_script(d, target, new_end) {
            Ok(script) => out.push(sfdisk.input(script)),
            Err(e) => self.problems.push(format!("{src}: {e}")),
        }
        // Before the protective MBR's bytes: writing a GPT, sfdisk writes its
        // protective MBR.
        out.extend(sfdisk_late_names(d, target));
        out.extend(self.protective_mbr(src, &dev));
        if d.parts.iter().any(|p| p.extended) {
            self.notes.push(format!("{src}: the extended partition and its EBRs are made by sfdisk; logical partitions keep their starts"));
        }
    }

    /// What the protective MBR of SRC, a GPT disk, had and sfdisk's on DEV
    /// hasn't.
    fn protective_mbr(&mut self, src: &str, dev: &str) -> Vec<Cmd> {
        // autorewritten
        let dumped = self.layout.device(src);
        let first = [
            "partition_table",
            "protective_mbr",
            "entries",
            "0",
            "bootable",
        ];
        let mut out = Vec::new();
        // A hybrid MBR (or an 0xEE entry in another slot): the source's four
        // entries over sfdisk's (load/biosboot.rs), its active flags with them.
        if let Some(c) = self.hybrid_mbr(src, dev) {
            out.push(c);
        } else if dumped.and_then(|d| d.bool_at(&first)) == Some(true) {
            // Anaconda marks it so on BIOS, for firmware that boots only an
            // active partition.
            out.push(
                patch_mbr(dev, 446, &[0x80])
                    .why("the protective MBR's entry active, as the source's"),
            );
        }
        // A disk signature (KIWI's images, MicroOS's: bytes 440-443); sfdisk
        // writes a GPT's as zero.
        if let Some(sig) = pmbr_signature(dumped) {
            out.push(patch_mbr(dev, 440, &sig.to_le_bytes()).why(format!(
                "the protective MBR's disk signature, {sig:08x}, as the source's"
            )));
        }
        out
    }
}
