//! An LVM volume group made anew.

use super::Builder;
use super::cmd::{Cmd, lv_flag_closer, lvm_argv, settled_unless_gone};
use super::lvmtext::{LvAttrs, Thin, ThinLv, ThinPool, vg_metadata, vg_metadata_at};
use super::names::{num, s};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};

/// `lvchange --setautoactivation n` of FULL (`VG/LV`), which has no
/// autoactivation on the source.  Only such an LV gets one, and after it is
/// made: lvcreate refuses the option with thin pools, thin LVs and snapshots
/// (LVM 2.03.31 as Debian has it; Proxmox patches that), and a thin snapshot
/// doesn't take the flag from its origin.  vgcfgrestore keeps the group's own
/// flag and its other LVs'.  The flag stops autoactivation (`-aay`) alone:
/// load's own `--activate y` activates such an LV like any other.
pub(crate) fn no_autoactivation<'a>(devices: &'a str, full: &'a str) -> Vec<&'a str> {
    lvm_argv("lvchange", devices, &["--setautoactivation", "n", full])
}

/// A size for an LVM command, exact: MiB where it is a whole number of
/// them, else KiB, else 512-byte sectors.
pub(crate) fn lvm_size(bytes: u64) -> String {
    if bytes % (1 << 20) == 0 {
        format!("{}m", bytes >> 20)
    } else if bytes % 1024 == 0 {
        format!("{}k", bytes >> 10)
    } else {
        format!("{}s", bytes / 512)
    }
}

/// The seqno of the metadata file vgcfgrestore reads, so that the group
/// comes out at the source's own SOURCE after vgcfgrestore and the WRITES
/// metadata changes that follow it: each commits once more (vgcfgrestore
/// writes the file's seqno + 1, an lvchange of a flag + 1; LVM 2.03.31).
/// Not one more: the restored root's /etc/lvm/backup/VG is the source's, at
/// SOURCE, and the first LVM command on the restored system that sees the
/// group at another seqno (its boot's `vgchange -aay --autoactivation
/// event`, even a `vgs`) archives that file and the group into
/// /etc/lvm/archive, which it makes, and writes the backup anew (LVM's
/// `check_current_backup`; `BackShot1`, Xubuntu 26.04 on x13).  0 at the least.
pub(crate) fn restore_seqno(source: Option<u64>, writes: u64) -> u64 {
    source.unwrap_or(1).saturating_sub(1 + writes)
}

/// Close's check that volume group NAME (its PVs DEVICES) ends at the
/// source's seqno WANT, the last of its metadata commits done: a warning
/// (on the terminal too: `warns`) where it doesn't, or where vgs fails,
/// never a failure.  The commits `restore_seqno` counts are lvm2 2.03.31's;
/// the rescue system's LVM may commit otherwise, and a resumed load's open
/// and close run the lvchanges again, which it doesn't count.
pub(crate) fn seqno_check(name: &str, devices: &str, want: u64) -> Cmd {
    // autorewritten
    let vgs: Vec<String> = lvm_argv("vgs", devices, &["--noheadings", "-o", "vg_seqno", name])
        .iter()
        .map(|w| shell_quote(w))
        .collect();
    let failed = shell_quote(&format!(
        "warning: volume group {name}: vgs failed, so its seqno isn't checked against the source's {want}"
    ));
    let differs = shell_quote(&format!(
        "warning: volume group {name} is at seqno %s, not the source's {want} (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/{name} is at {want}, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\\n"
    ));
    let script = format!(
        "n=$({}) || {{ echo {failed} >&2; exit 0; }}; n=$(echo $n); [ \"$n\" = {want} ] || printf {differs} \"$n\" >&2; true",
        vgs.join(" ")
    );
    Cmd::new(&["sh", "-c", &script])
        .warns()
        .may_lack(&["vgs"])
        .why(format!(
            "volume group {name}: at the source's seqno {want}, as its restored /etc/lvm/backup has it"
        ))
}

/// A volume group being made, as LVM's commands name it.
struct Group<'a> {
    name: &'a str,
    /// Its PVs' nodes, for `--devices` (and no devices file): LVM sees only
    /// these.  So a group of the same name elsewhere on this system, or a PV
    /// of another's with one of this group's UUIDs, is never what these
    /// commands act on (target.rs refuses the first, for the boot stage's
    /// sake).
    devices: String,
}

impl Group<'_> {
    fn lvm(&self, tool: &str, args: &[&str]) -> Cmd {
        Cmd::new(&lvm_argv(tool, &self.devices, args))
    }

    /// The flags AT of the LV LV that are set once the stages that write are
    /// done: a read-only LV can't be formatted or restored into, and lvcreate
    /// doesn't activate an LV it makes with `ACTIVATION_SKIP`.
    fn later_flags(&self, lv: &str, at: &LvAttrs) -> Vec<Cmd> {
        // autorewritten
        let full = format!("{}/{lv}", self.name);
        let skip = at.activation_skip.then(|| {
            self.lvm("lvchange", &["--setactivationskip", "y", &full])
                .why(format!("{full}: ACTIVATION_SKIP, as on the source"))
        });
        let read_only = at.read_only.then(|| {
            self.lvm("lvchange", &["--permission", "r", &full])
                .why(format!("{full}: read-only, as on the source"))
        });
        skip.into_iter().chain(read_only).collect()
    }

    /// `lvcreate` with ARGS and AT's tags.
    fn lvcreate(&self, args: &[&str], at: &LvAttrs) -> Cmd {
        let mut a = args.to_vec();
        for tag in &at.tags {
            a.extend(["--addtag", tag]);
        }
        a.push(self.name);
        self.lvm("lvcreate", &a)
    }

    /// Thin pool P, empty, at the dump's sizes; its metadata spare is made
    /// too where SPARE.
    fn thin_pool(&self, p: &ThinPool, spare: bool) -> Cmd {
        // autorewritten
        let name = self.name;
        let yes_no = |yes: bool| if yes { "y" } else { "n" };
        let (data, meta) = (lvm_size(p.data_bytes), lvm_size(p.meta_bytes));
        let stripes = p
            .data_stripes
            .map(|(n, size)| (n.to_string(), lvm_size(size)));
        let chunk = p.chunk_bytes.map(lvm_size);
        let mut a = vec!["--yes", "--type", "thin-pool", "-n", &p.name, "-L", &data];
        a.extend(["--poolmetadatasize", &meta]);
        if let Some((n, size)) = &stripes {
            a.extend(["-i", n, "-I", size]);
        }
        if let Some(c) = &chunk {
            a.extend(["--chunksize", c]);
        }
        if let Some(d) = &p.discards {
            a.extend(["--discards", d]);
        }
        // (Not --errorwhenfull: lvm2 2.03's lvcreate refuses it with --type
        // thin-pool, "unsupported with thin pools" (HoltTest1's vanilla3,
        // V7); a new pool queues writes when full, and lvchange sets
        // error-when-full just after (`error_when_full`).)
        a.extend(["--zero", yes_no(p.zero)]);
        a.extend(["--poolmetadataspare", yes_no(spare)]);
        let thins: Vec<String> = p
            .thins
            .iter()
            .map(|l| format!("{name}/{}", l.name))
            .collect();
        let thins = if thins.is_empty() {
            "its thin LVs' (it has none)".to_string()
        } else {
            format!("those of its thin LVs ({})", thins.join(", "))
        };
        self.lvcreate(&a, &p.attrs).why(format!(
            "volume group {name}: thin pool {} (data {}, metadata {}) made again by lvcreate, empty; its LV UUID, its data and metadata LVs', {thins} and their device ids are new (vgcfgrestore keeps the PVs', the group's and its other LVs' UUIDs); tags, activation skip and read-only are set as on the source, a profile and crop_metadata aren't carried over{}",
            p.name,
            crate::report::human(p.data_bytes),
            crate::report::human(p.meta_bytes),
            if p.attrs.read_only { "; the pool itself was read-only, and is made read-write" } else { "" },
        ))
    }

    /// (Only for a pool that had it: lvchange fails when the flag is already
    /// as asked, "Error when full is already unset".)
    fn error_when_full(&self, p: &ThinPool) -> Option<Cmd> {
        p.error_when_full.then(|| {
            let full = format!("{}/{}", self.name, p.name);
            self.lvm("lvchange", &["--errorwhenfull", "y", &full])
                .why(format!(
                    "{full}: errors at once when its data space is full, as on the source"
                ))
        })
    }

    /// The thin LV L of pool POOL, empty.
    fn thin_lv(&self, pool: &str, l: &ThinLv) -> Cmd {
        // autorewritten
        let size = lvm_size(l.bytes);
        let a = [
            "--type",
            "thin",
            "-V",
            &size,
            "-n",
            &l.name,
            "--thinpool",
            pool,
        ];
        self.lvcreate(&a, &l.attrs).why(format!(
            "thin LV {}/{}: {} virtual, device id {} on the source",
            self.name,
            l.name,
            crate::report::human(l.bytes),
            l.device_id
        ))
    }

    /// The step that turns off LV's autoactivation, where it had none.
    fn auto_off(&self, thin: &Thin, lv: &str) -> Option<Cmd> {
        thin.no_autoactivation.contains(lv).then(|| {
            let full = format!("{}/{lv}", self.name);
            Cmd::new(&no_autoactivation(&self.devices, &full))
                .why(format!("{full}: no autoactivation, as on the source"))
        })
    }
}

impl Builder<'_> {
    pub(super) fn vg(&mut self, vg: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let name = vg.get_str("name").unwrap_or_default();
        if self.lost_pv_problems(name) || self.refused_groups.contains(name) {
            return;
        }
        let text = match vg_metadata(vg) {
            Ok(t) => t,
            Err(e) => {
                self.problems.push(format!("volume group {name:?}: {e}"));
                return;
            }
        };
        // The PVs: source device, node here, UUID.
        let pvs: Vec<(String, String, &str)> = vg
            .arr_at(&["physical_volumes"])
            .iter()
            .map(|pv| {
                let src = s(pv, "device").unwrap_or_default();
                let node = self.names.node(&src);
                (src, node, pv.get_str("id").unwrap_or_default())
            })
            .collect();
        let nodes: Vec<&str> = pvs.iter().map(|(_, node, _)| node.as_str()).collect();
        let group = Group {
            name,
            devices: nodes.join(","),
        };
        let dir = format!("{RUN_DIR}/lvm");
        let file = format!("{dir}/{name}.vg");
        out.push(Cmd::new(&["mkdir", "-p", "-m", "700", &dir]));
        // (Its seqno is set below, once the plan's later writes are known.)
        let text_at = out.len();
        out.push(Cmd::write_file(&file, text).why(format!(
            "volume group {name}: its metadata, for pvcreate and vgcfgrestore"
        )));
        out.extend(pvs.iter().map(|(_, node, id)| {
            group.lvm("pvcreate", &["--uuid", id, "--restorefile", &file, node])
        }));
        let restore = group.lvm("vgcfgrestore", &["--file", &file, name]);
        let restore = crate::load::vgname::restore_step(&self.opened, name, restore);
        out.push(restore);
        out.push(group.lvm("vgchange", &["--activate", "y", name]));
        out.extend(self.accepted_wipes(vg));
        let thin = self.thin(vg).unwrap_or_default();
        self.notes.extend(thin.spare_note.clone());
        let mut later: Vec<Cmd> = vec![];
        for lv in vg.arr_at(&["logical_volumes"]) {
            let ln = lv.get_str("name").unwrap_or_default();
            if !ln.is_empty() && !thin.dropped.iter().any(|d| d == ln) {
                later.extend(group.later_flags(ln, &LvAttrs::of(lv)));
            }
        }
        self.thin_pools(vg, &group, &thin, &mut later, out);
        let want = self.vg_seqno(vg, name, &thin, later.len() as u64, &mut out[text_at]);
        self.closers.push(settled_unless_gone(
            &lvm_argv("vgs", &group.devices, &[name]),
            &format!("volume group {name}: not found, nothing to deactivate"),
            &lvm_argv("vgchange", &group.devices, &["--activate", "n", name]),
        ));
        // (Closers run last first: this after close's lvchanges, before the
        // group's vgchange -an.)
        self.closers
            .extend(want.map(|want| seqno_check(name, &group.devices, want)));
        // open: the PVs read back, close's read-only LVs writable again,
        // the group active (load/open.rs).
        let read_only: Vec<String> = later
            .iter()
            .filter(|c| c.argv.windows(2).any(|w| w == ["--permission", "r"]))
            .filter_map(|c| c.argv.last().cloned())
            .collect();
        let pvs: Vec<(String, String)> =
            pvs.into_iter().map(|(src, node, _)| (src, node)).collect();
        self.open_vg(name, &group.devices, &pvs, &read_only);
        let flags = later.into_iter().map(|c| lv_flag_closer(c, &group.devices));
        self.closers.extend(flags);
    }

    /// Thin pools and their thin LVs, which vgcfgrestore left out: made empty
    /// by lvcreate, at the dump's sizes and names, before the format stage
    /// formats the thin LVs.  Their flags go to LATER.
    fn thin_pools(
        &mut self,
        vg: &Value,
        group: &Group<'_>,
        thin: &Thin,
        later: &mut Vec<Cmd>,
        out: &mut Vec<Cmd>,
    ) {
        // autorewritten
        for p in &thin.pools {
            // A read-only pool stays as lvcreate makes it: its thin LVs are
            // what format and restore write to.
            let attrs = LvAttrs {
                read_only: false,
                ..p.attrs.clone()
            };
            later.extend(group.later_flags(&p.name, &attrs));
            out.push(group.thin_pool(p, thin.spare));
            out.extend(group.error_when_full(p));
            out.extend(group.auto_off(thin, &p.name));
            let note = crate::load::rawvol::pool_use_note(group.name, p, &mut self.problems);
            out.extend(note);
            self.pool_unshared(vg, p);
            self.pool_snapshots_note(vg, p);
            // A thin snapshot waits for its origin's content: the restore
            // stage makes it (load/rawvol.rs).
            for l in p.thins.iter().filter(|l| l.origin.is_none()) {
                later.extend(group.later_flags(&l.name, &l.attrs));
                out.push(group.thin_lv(&p.name, l));
                out.extend(group.auto_off(thin, &l.name));
            }
        }
    }

    /// Gives the metadata file that `TEXT_STEP` writes the seqno from which the
    /// group NAME (VG) comes out at the source's own (`restore_seqno`), which
    /// is returned: one short of it for vgcfgrestore's commit and one more
    /// for each of close's WRITES lvchanges (a read-only LV's, an
    /// `ACTIVATION_SKIP` LV's), at least 0, so a source seqno too small for
    /// them leaves the group above it.  (Close runs each only where `lvs`
    /// finds its LV, `lv_flag_closer`: on a load that got this far all of
    /// them, since vgcfgrestore made every LV they name; one that stopped
    /// earlier has no group to check.)
    ///
    /// Not with thin pools: lvcreate commits a pool or a thin LV two or three
    /// times (a new spare), as the LVM version has it.  Nor where the fit
    /// changed the group (`Mapping::fitted_vgs`): there the restored
    /// /etc/lvm/backup describes the group before the fit, and a seqno other
    /// than its own is what makes LVM write it anew.  Both keep the dump's
    /// seqno in the file and come out above the source's.  Not counted: the
    /// restore stage's thin snapshots (rawvol.rs), and a resumed load's open
    /// and close, which run a read-only LV's and an `ACTIVATION_SKIP` LV's
    /// lvchanges again.
    fn vg_seqno(
        &mut self,
        vg: &Value,
        name: &str,
        thin: &Thin,
        writes: u64,
        text_step: &mut Cmd,
    ) -> Option<u64> {
        // autorewritten
        let fitted = self.names.mapping.fitted_vgs.iter().any(|v| v == name);
        if fitted || !thin.pools.is_empty() {
            return None;
        }
        let source = num(vg, "seqno");
        match vg_metadata_at(vg, restore_seqno(source, writes)) {
            Ok(text) => text_step.stdin = Some(text),
            Err(e) => self.problems.push(format!("volume group {name:?}: {e}")),
        }
        source
    }
}
