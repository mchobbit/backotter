//! A LUKS mapping whose name LVM takes for one of a volume group's LVs.
//!
//! `vgcfgrestore VG` asks before it writes VG's metadata while VG has active
//! LVs, and with no terminal the answer is no ("Restore aborted", exit 5).
//! It counts them by name alone (LVM 2.03's tools/vgcfgrestore.c,
//! `_check_all_dm_devices`): every device-mapper device whose name, taken
//! apart as `VG-LV`, gives VG, whatever its UUID says it is.  LMDE's
//! installer calls its LUKS mapping and the group in it alike (`lvmlmde`:
//! VG "lvmlmde", LV ""), so the mapping that assemble has just opened, the
//! group's own PV, looks like an active LV (HoltTest1 lmde1); `vg0-crypt`
//! under the group vg0 would too.
//!
//! Only for such a layout, vgcfgrestore is run by `SCRIPT`, which looks at
//! the devices there are at that moment and answers yes only when load's
//! own mappings are all that LVM can mean.

use super::commands::Cmd;
use super::shtools::RUN;

/// `sh -c SCRIPT sh VG DM_VG OWN... --run vgcfgrestore ... VG`.  DM_VG is
/// VG as a device-mapper name begins with it (`dm_vg`), each OWN how the
/// line of a mapping that load opened begins (`Opened::line`).
///
/// - The devices are `dmsetup`'s, the list LVM itself goes by, a line each,
///   `NAME/UUID` as the kernel has both (`--manglename none`: else dmsetup
///   writes `\x20` as a space; no name has a `/`).  Those that LVM takes for VG's LVs
///   are the names DM_VG, DM_VG-LV (a hyphen doubled is one of the group's
///   name), and, for a VG that ends in a hyphen, that hyphen alone.
/// - One that is no OWN ends it: a real LV (of this VG or of another by the
///   same name: their UUIDs begin `LVM-`), or a mapping that isn't load's.
/// - With an OWN there, and only then, --yes.  Without any the command runs
///   as it is, and LVM asks, and refuses, by itself.
/// - A dmsetup that failed may have left a device out (it goes on after one
///   whose info call fails, and exits 1), so its list never gives --yes:
///   LVM asks.  One that is no OWN ends it all the same.
const SCRIPT: &str = "vg=$1; q=$2; shift 2; own=; yes=; ok=--yes; while [ \"$1\" != --run ]; do own=\"$own $1\"; shift; done; shift; set -f; \
     l=$(dmsetup --manglename none info -c --noheadings --separator / -o name,uuid) || ok=; for d in $l; do \
     case ${d%%/*} in \"$q\" | \"${q%-}\" | \"$q\"-[!-]*) ;; *) continue ;; esac; \
     mine=; for o in $own; do case $d in \"$o\"*) mine=1 ;; esac; done; \
     [ -n \"$mine\" ] || { printf 'volume group %s: the device-mapper device %s is there, an active logical volume of a group of this name or something else LVM takes for one, so its metadata is not written: deactivate it (vgchange --activate n %s, or dmsetup remove), then run assemble again\\n' \"$vg\" \"${d%%/*}\" \"$vg\" >&2; exit 1; }; \
     yes=$ok; done; exec \"$@\" $yes";

/// A LUKS mapping that assemble has opened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Opened {
    /// Its name as device-mapper has it (`sys::dm_escaped`).
    pub(crate) name: String,
    /// The container's LUKS UUID, where the plan knows it.
    pub(crate) uuid: Option<String>,
}

impl Opened {
    /// How `SCRIPT`'s line for this mapping begins: its name, and the UUID
    /// cryptsetup gives a mapping, `CRYPT-LUKS2-HEX-NAME` (no `LVM-`), as
    /// far as it is known.  LUKS1 or LUKS2 isn't told apart: a name has one
    /// mapping, and HEX is the container's.
    fn lines(&self) -> Vec<String> {
        let Some(hex) = self.uuid.as_deref().filter(|u| crate::stick::is_uuid(u)) else {
            return vec![format!("{}/CRYPT-LUKS", self.name)];
        };
        // (luksFormat writes it in lower case, a kept header has the
        // source's.)
        let hex = hex.replace('-', "");
        let mut lines = Vec::new();
        for h in [hex.to_ascii_lowercase(), hex] {
            for v in ["1", "2"] {
                let line = format!("{}/CRYPT-LUKS{v}-{h}-", self.name);
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        lines
    }
}

/// VG as a device-mapper name of one of its LVs begins with it: its hyphens
/// doubled.
fn dm_vg(vg: &str) -> String {
    vg.replace('-', "--")
}

/// The volume group that LVM reads in the device-mapper name DM
/// (libdevmapper's `dm_split_lvm_name`): up to the first hyphen that isn't
/// doubled, each doubled one read as one.  All of it when there is none; a
/// single hyphen at the very end belongs to it.
fn lvm_reads(dm: &str) -> String {
    let mut vg = String::new();
    let mut rest = dm.chars().peekable();
    while let Some(c) = rest.next() {
        if c == '-' && rest.peek().is_some() && rest.next() != Some('-') {
            break;
        }
        vg.push(c);
    }
    vg
}

/// The step that runs RESTORE, volume group VG's vgcfgrestore: RESTORE
/// itself, unless LVM takes one of OPENED, the mappings assemble has opened by
/// now, for one of VG's LVs.  One opened later (on an LV of VG) isn't there
/// yet: the take-down before a rerun closes it first.
pub(crate) fn restore_step(opened: &[Opened], vg: &str, restore: Cmd) -> Cmd {
    let alike: Vec<&Opened> = opened.iter().filter(|o| lvm_reads(&o.name) == vg).collect();
    if alike.is_empty() {
        return restore;
    }
    let names: Vec<&str> = alike.iter().map(|o| o.name.as_str()).collect();
    let mut args = vec![vg.to_string(), dm_vg(vg)];
    args.extend(alike.iter().flat_map(|o| o.lines()));
    args.push(RUN.to_string());
    args.extend(restore.argv);
    Cmd::script(SCRIPT, &args).why(format!(
        "volume group {vg}: vgcfgrestore goes by the name and takes the LUKS mapping {}, opened above, for an active logical volume of {vg}; it is told to go on (--yes) only when nothing else by such a name is there, so no real one",
        names.join(", ")
    ))
}

/// The vgcfgrestore command C runs, by itself or by `SCRIPT`.
pub(crate) fn vgcfgrestore_of(c: &Cmd) -> Option<&[String]> {
    let argv = match c.argv.as_slice() {
        [_, _, script, ..] if script == SCRIPT => {
            let run = c.argv.iter().position(|a| a == RUN)?;
            &c.argv[run + 1..]
        }
        a => a,
    };
    (argv.first()? == "vgcfgrestore").then_some(argv)
}

#[cfg(test)]
mod tests;
