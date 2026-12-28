//! A LUKS mapping whose name LVM takes for one of a volume group's LVs.
//!
//! `vgcfgrestore VG` asks before it writes VG's metadata while VG has active
//! LVs, and with no terminal the answer is no ("Restore aborted", exit 5).
//! It counts them by name alone (LVM 2.03's tools/vgcfgrestore.c,
//! `_check_all_dm_devices`): every device-mapper device whose name, taken
//! apart as `VG-LV`, gives VG, whatever its UUID says it is.
//!
//! LMDE's installer calls its LUKS mapping and the group in it alike
//! (`lvmlmde`: VG "lvmlmde", LV ""), so the mapping that assemble has just
//! opened, the group's own PV, looks like an active LV (HoltTest1 lmde1).
//! `vg0-crypt` under the group vg0 would too.
//!
//! Only for such a layout, vgcfgrestore is run by `SCRIPT`, which looks at
//! the devices there are at that moment and answers yes only when load's
//! own mappings are all that LVM can mean.  A yes over a real LV would
//! rewrite the metadata under it.

use super::commands::Cmd;
use super::shtools::RUN;

/// `sh -c SCRIPT sh VG DM_VG OWN... --run vgcfgrestore ... VG`.  DM_VG is
/// VG as a device-mapper name begins with it (`dm_vg`), each OWN how the
/// line of a mapping that load opened begins (`Opened::lines`).
///
/// It goes through the devices whose names LVM takes for VG's LVs:
///
/// - One that is no OWN ends it: a real LV (of this VG or of another by the
///   same name: their UUIDs begin `LVM-`), or a mapping that isn't load's.
/// - With an OWN there, and only then, --yes.  Without any the command runs
///   as it is, and LVM asks, and refuses, by itself.
///
/// The plan shows this text and its checksum covers it: a changed byte is a
/// changed plan.
const SCRIPT: &str = concat!(
    r#"vg=$1; q=$2; shift 2; own=; yes=; ok=--yes; "#,
    r#"while [ "$1" != --run ]; do own="$own $1"; shift; done; shift; "#,
    // $l and $own are split into words below, and a name may hold a `*`.
    r#"set -f; "#,
    // The list LVM itself goes by, a line each, NAME/UUID as the kernel has
    // both (--manglename none: else dmsetup writes `\x20` as a space).  No
    // name has a `/`.
    r#"l=$(dmsetup --manglename none info -c --noheadings --separator / -o name,uuid) "#,
    // A dmsetup that failed may have left a device out (it goes on after one
    // whose info call fails, and exits 1), so its list never gives --yes:
    // LVM asks.  One in it that is no OWN ends the step all the same.
    r#"|| ok=; "#,
    r#"for d in $l; do "#,
    // The names LVM takes for VG's LVs: DM_VG; for a VG that ends in a
    // hyphen, also DM_VG with that hyphen single; and DM_VG-LV (a doubled
    // hyphen there is the group's name going on).
    r#"case ${d%%/*} in "$q" | "${q%-}" | "$q"-[!-]*) ;; *) continue ;; esac; "#,
    r#"mine=; for o in $own; do case $d in "$o"*) mine=1 ;; esac; done; "#,
    r#"[ -n "$mine" ] || { printf 'volume group %s: the device-mapper device %s is there, "#,
    r#"an active logical volume of a group of this name or something else LVM takes for one, "#,
    r#"so its metadata is not written: deactivate it (vgchange --activate n %s, "#,
    r#"or dmsetup remove), then run assemble again\n' "$vg" "${d%%/*}" "$vg" >&2; exit 1; }; "#,
    r#"yes=$ok; done; "#,
    r#"exec "$@" $yes"#,
);

/// A LUKS mapping that assemble has opened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Opened {
    /// Its name as device-mapper has it (`sys::dm_escaped`).
    pub(crate) name: String,
    /// The container's LUKS UUID, where the plan knows it.
    pub(crate) uuid: Option<String>,
}

impl Opened {
    /// How `SCRIPT`'s line for this mapping can begin: its name, and the UUID
    /// cryptsetup gives a mapping, `CRYPT-LUKS2-HEX-NAME` (no `LVM-`), as
    /// far as it is known.  Both LUKS1 and LUKS2 will do: a name has one
    /// mapping, and HEX is the container's.
    fn lines(&self) -> Vec<String> {
        // autorewritten
        let name = &self.name;
        let Some(uuid) = self.uuid.as_deref().filter(|u| crate::stick::is_uuid(u)) else {
            return vec![format!("{name}/CRYPT-LUKS")];
        };
        // luksFormat writes the UUID in lower case, a kept header has the
        // source's: one spelling where the two are the same.
        let as_given = uuid.replace('-', "");
        let mut spellings = vec![as_given.to_ascii_lowercase(), as_given];
        spellings.dedup();
        spellings
            .iter()
            .flat_map(|hex| [1, 2].map(|luks| format!("{name}/CRYPT-LUKS{luks}-{hex}-")))
            .collect()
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
    // autorewritten
    let mut vg = String::new();
    let mut rest = dm.chars();
    while let Some(c) = rest.next() {
        // A hyphen is read together with what comes after it.
        if c == '-' && !matches!(rest.next(), Some('-') | None) {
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
    // autorewritten
    let alike: Vec<&Opened> = opened.iter().filter(|o| lvm_reads(&o.name) == vg).collect();
    if alike.is_empty() {
        return restore;
    }
    let mut args = vec![vg.to_string(), dm_vg(vg)];
    args.extend(alike.iter().flat_map(|o| o.lines()));
    args.push(RUN.to_string());
    args.extend(restore.argv);

    let names: Vec<&str> = alike.iter().map(|o| o.name.as_str()).collect();
    let names = names.join(", ");
    Cmd::script(SCRIPT, &args).why(format!(
        "volume group {vg}: vgcfgrestore goes by the name and takes the LUKS mapping {names}, opened above, for an active logical volume of {vg}; it is told to go on (--yes) only when nothing else by such a name is there, so no real one"
    ))
}

/// The vgcfgrestore command C runs, by itself or by `SCRIPT`.
pub(crate) fn vgcfgrestore_of(c: &Cmd) -> Option<&[String]> {
    let command = match c.argv.as_slice() {
        [_, _, script, ..] if script == SCRIPT => {
            let run = c.argv.iter().position(|a| a == RUN)?;
            &c.argv[run + 1..]
        }
        whole => whole,
    };
    (command.first()? == "vgcfgrestore").then_some(command)
}

#[cfg(test)]
mod tests;
