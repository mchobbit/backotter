//! An LVM volume group made anew.

use super::Builder;
use super::cmd::{Cmd, lv_flag_closer, lvm_argv, settled_unless_gone};
use super::lvmtext::{LvAttrs, vg_metadata, vg_metadata_at};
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
/// check_current_backup; BackShot1, Xubuntu 26.04 on x13).  0 at the least.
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
    let vgs = lvm_argv("vgs", devices, &["--noheadings", "-o", "vg_seqno", name])
        .iter()
        .map(|w| shell_quote(w))
        .collect::<Vec<_>>()
        .join(" ");
    let failed = shell_quote(&format!(
        "warning: volume group {name}: vgs failed, so its seqno isn't checked against the source's {want}"
    ));
    let differs = shell_quote(&format!(
        "warning: volume group {name} is at seqno %s, not the source's {want} (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/{name} is at {want}, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\\n"
    ));
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "n=$({vgs}) || {{ echo {failed} >&2; exit 0; }}; n=$(echo $n); [ \"$n\" = {want} ] || printf {differs} \"$n\" >&2; true"
        ),
    ])
    .warns()
    .may_lack(&["vgs"])
    .why(format!(
        "volume group {name}: at the source's seqno {want}, as its restored /etc/lvm/backup has it"
    ))
}

impl Builder<'_> {
    pub(super) fn vg(&mut self, vg: &Value, out: &mut Vec<Cmd>) {
        let name = s(vg, "name").unwrap_or_default();
        if self.lost_pv_problems(&name) {
            return;
        }
        let text = match vg_metadata(vg) {
            Ok(t) => t,
            Err(e) => {
                self.problems.push(format!("volume group {name:?}: {e}"));
                return;
            }
        };
        let file = format!("{RUN_DIR}/lvm/{name}.vg");
        out.push(Cmd::new(&[
            "mkdir",
            "-p",
            "-m",
            "700",
            &format!("{RUN_DIR}/lvm"),
        ]));
        // (Its seqno is set below, once the plan's later writes are known.)
        let text_at = out.len();
        out.push(Cmd::write_file(&file, text).why(format!(
            "volume group {name}: its metadata, for pvcreate and vgcfgrestore"
        )));
        // LVM sees the group's own PVs only (--devices, and no devices file):
        // a group of the same name elsewhere on this system, or a PV of
        // another's with one of this group's UUIDs, is never what these
        // commands act on (target.rs refuses the first, for the boot stage's
        // sake).
        let pvs: Vec<(String, String)> = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pv| {
                let src = s(pv, "device").unwrap_or_default();
                (self.names.node(&src), s(pv, "id").unwrap_or_default())
            })
            .collect();
        let devices = pvs
            .iter()
            .map(|(d, _)| d.as_str())
            .collect::<Vec<_>>()
            .join(",");
        for (dev, id) in &pvs {
            out.push(Cmd::new(&lvm_argv(
                "pvcreate",
                &devices,
                &["--uuid", id, "--restorefile", &file, dev],
            )));
        }
        let restore = Cmd::new(&lvm_argv(
            "vgcfgrestore",
            &devices,
            &["--file", &file, &name],
        ));
        out.push(crate::load::vgname::restore_step(
            &self.opened,
            &name,
            restore,
        ));
        out.push(Cmd::new(&lvm_argv(
            "vgchange",
            &devices,
            &["--activate", "y", &name],
        )));
        // Thin pools and their thin LVs, which vgcfgrestore left out: made
        // empty by lvcreate, at the dump's sizes and names, before the
        // format stage formats the thin LVs.
        out.extend(self.accepted_wipes(vg));
        let thin = self.thin(vg).unwrap_or_default();
        self.notes.extend(thin.spare_note.clone());
        // Flags set once the stages that write are done (close runs its
        // closers last first, so these before the group's vgchange -an): a
        // read-only LV can't be formatted or restored into, and lvcreate
        // doesn't activate an LV it makes with ACTIVATION_SKIP.
        let mut later: Vec<Cmd> = vec![];
        let attrs = |lv: &str, at: &LvAttrs, a: &mut Vec<String>, later: &mut Vec<Cmd>| {
            for tag in &at.tags {
                a.extend(["--addtag".into(), tag.clone()]);
            }
            let full = format!("{name}/{lv}");
            if at.activation_skip {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--setactivationskip", "y", &full],
                    ))
                    .why(format!("{full}: ACTIVATION_SKIP, as on the source")),
                );
            }
            if at.read_only {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--permission", "r", &full],
                    ))
                    .why(format!("{full}: read-only, as on the source")),
                );
            }
        };
        for lv in vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let ln = s(lv, "name").unwrap_or_default();
            if ln.is_empty() || thin.dropped.contains(&ln) {
                continue;
            }
            let at = LvAttrs::of(lv);
            let full = format!("{name}/{ln}");
            if at.activation_skip {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--setactivationskip", "y", &full],
                    ))
                    .why(format!("{full}: ACTIVATION_SKIP, as on the source")),
                );
            }
            if at.read_only {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--permission", "r", &full],
                    ))
                    .why(format!("{full}: read-only, as on the source")),
                );
            }
        }
        for p in &thin.pools {
            let (data, meta) = (lvm_size(p.data_bytes), lvm_size(p.meta_bytes));
            let mut a: Vec<String> = [
                "--yes",
                "--type",
                "thin-pool",
                "-n",
                &p.name,
                "-L",
                &data,
                "--poolmetadatasize",
                &meta,
            ]
            .iter()
            .map(ToString::to_string)
            .collect();
            if let Some((n, size)) = p.data_stripes {
                a.extend(["-i".into(), n.to_string(), "-I".into(), lvm_size(size)]);
            }
            if let Some(c) = p.chunk_bytes {
                a.extend(["--chunksize".into(), lvm_size(c)]);
            }
            if let Some(d) = &p.discards {
                a.extend(["--discards".into(), d.clone()]);
            }
            a.extend(["--zero".into(), if p.zero { "y" } else { "n" }.into()]);
            // (Not --errorwhenfull: lvm2 2.03's lvcreate refuses it with
            // --type thin-pool, "unsupported with thin pools" (HoltTest1's
            // vanilla3, V7); a new pool queues writes when full, and
            // lvchange sets error-when-full just after, below, where the
            // source's had it.)
            a.extend([
                "--poolmetadataspare".into(),
                if thin.spare { "y" } else { "n" }.into(),
            ]);
            // A read-only pool stays as lvcreate makes it: its thin LVs are
            // what format and restore write to.
            let pool_attrs = LvAttrs {
                read_only: false,
                ..p.attrs.clone()
            };
            attrs(&p.name, &pool_attrs, &mut a, &mut later);
            a.push(name.clone());
            let rest: Vec<&str> = a.iter().map(String::as_str).collect();
            let thins = p
                .thins
                .iter()
                .map(|l| format!("{name}/{}", l.name))
                .collect::<Vec<_>>()
                .join(", ");
            out.push(Cmd::new(&lvm_argv("lvcreate", &devices, &rest)).why(format!(
                "volume group {name}: thin pool {} (data {}, metadata {}) made again by lvcreate, empty; its LV UUID, its data and metadata LVs', {} and their device ids are new (vgcfgrestore keeps the PVs', the group's and its other LVs' UUIDs); tags, activation skip and read-only are set as on the source, a profile and crop_metadata aren't carried over{}",
                p.name,
                crate::report::human(p.data_bytes),
                crate::report::human(p.meta_bytes),
                if thins.is_empty() { "its thin LVs' (it has none)".to_string() } else { format!("those of its thin LVs ({thins})") },
                if p.attrs.read_only { "; the pool itself was read-only, and is made read-write" } else { "" },
            )));
            // (Only then: lvchange fails when the flag is already as asked,
            // "Error when full is already unset".)
            if p.error_when_full {
                let full = format!("{name}/{}", p.name);
                out.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--errorwhenfull", "y", &full],
                    ))
                    .why(format!(
                        "{full}: errors at once when its data space is full, as on the source"
                    )),
                );
            }
            let auto_off = |lv: &str| {
                thin.no_autoactivation.contains(lv).then(|| {
                    let full = format!("{name}/{lv}");
                    Cmd::new(&no_autoactivation(&devices, &full))
                        .why(format!("{full}: no autoactivation, as on the source"))
                })
            };
            out.extend(auto_off(&p.name));
            out.extend(crate::load::rawvol::pool_use_note(
                &name,
                p,
                &mut self.problems,
            ));
            self.pool_unshared(vg, p);
            self.pool_snapshots_note(vg, p);
            for l in &p.thins {
                // A thin snapshot waits for its origin's content: the restore
                // stage makes it (load/rawvol.rs).
                if l.origin.is_some() {
                    continue;
                }
                let v = lvm_size(l.bytes);
                let mut a: Vec<String> = [
                    "--type",
                    "thin",
                    "-V",
                    &v,
                    "-n",
                    &l.name,
                    "--thinpool",
                    &p.name,
                ]
                .iter()
                .map(ToString::to_string)
                .collect();
                attrs(&l.name, &l.attrs, &mut a, &mut later);
                a.push(name.clone());
                let rest: Vec<&str> = a.iter().map(String::as_str).collect();
                out.push(
                    Cmd::new(&lvm_argv("lvcreate", &devices, &rest)).why(format!(
                        "thin LV {name}/{}: {} virtual, device id {} on the source",
                        l.name,
                        crate::report::human(l.bytes),
                        l.device_id
                    )),
                );
                out.extend(auto_off(&l.name));
            }
        }
        // The group's seqno after this plan, the source's (`restore_seqno`):
        // the file's is one short of it for vgcfgrestore's commit and one
        // more for each of close's lvchanges (a read-only LV's, an
        // ACTIVATION_SKIP LV's), at least 0, so a source seqno too small
        // for them leaves the group above it.  (Close runs each only where
        // `lvs` finds its LV, `lv_flag_closer`: on a load that got this far
        // all of them, since vgcfgrestore made every LV they name; one that
        // stopped earlier has no group to check.)  Not with thin pools:
        // lvcreate commits a pool or a thin LV two or three times (a new
        // spare), as the LVM version has it.  Nor where the fit changed the group
        // (`Mapping::fitted_vgs`): there the restored /etc/lvm/backup
        // describes the group before the fit, and a seqno other than its
        // own is what makes LVM write it anew.  Both keep the dump's seqno
        // in the file and come out above the source's.  Not counted: the
        // restore stage's thin snapshots (rawvol.rs), and a resumed load's
        // open and close, which run a read-only LV's and an ACTIVATION_SKIP
        // LV's lvchanges again.
        let source = num(vg, "seqno");
        let exact = thin.pools.is_empty() && !self.names.mapping.fitted_vgs.contains(&name);
        if exact {
            let writes = later
                .iter()
                .filter(|c| c.argv.first().is_some_and(|a| a == "lvchange"))
                .count() as u64;
            match vg_metadata_at(vg, restore_seqno(source, writes)) {
                Ok(t) => out[text_at].stdin = Some(t),
                Err(e) => self.problems.push(format!("volume group {name:?}: {e}")),
            }
        }
        self.closers.push(settled_unless_gone(
            &lvm_argv("vgs", &devices, &[&name]),
            &format!("volume group {name}: not found, nothing to deactivate"),
            &lvm_argv("vgchange", &devices, &["--activate", "n", &name]),
        ));
        // (Closers run last first: this after close's lvchanges, before the
        // group's vgchange -an.)
        if let Some(want) = source.filter(|_| exact) {
            self.closers.push(seqno_check(&name, &devices, want));
        }
        // open: the PVs read back, close's read-only LVs writable again,
        // the group active (load/open.rs).
        let read_only: Vec<String> = later
            .iter()
            .filter(|c| {
                c.argv
                    .windows(2)
                    .any(|w| w[0] == "--permission" && w[1] == "r")
            })
            .filter_map(|c| c.argv.last().cloned())
            .collect();
        let pv_srcs: Vec<(String, String)> = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pv| s(pv, "device").unwrap_or_default())
            .zip(pvs.iter().map(|(d, _)| d.clone()))
            .collect();
        self.open_vg(&name, &devices, &pv_srcs, &read_only);
        self.closers
            .extend(later.into_iter().map(|c| lv_flag_closer(c, &devices)));
    }
}
