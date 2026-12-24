//! The `open` stage (holt-json.md, "Resume after a reboot: the `open`
//! stage", J14; RT10o): what assemble made, opened again without making
//! anything.  `--only open --commit` is a resume's way on after a reboot
//! (or after `--only close`) once status finds the containers there, closed.
//!
//! Each builder of assemble's (md, LUKS, LVM, ZFS here; GELI and softraid
//! in other/) pushes its opening steps onto `Builder::openers` as it plans
//! what it makes, in the same order, so what sits on something is opened
//! after it.  Each opening is:
//!
//! - a read-back first: the member devices still hold what the layout says
//!   they held, by type and identifier, read by bko-holt's own probe
//!   (readback.rs, `identity`); a device that doesn't stops the stage
//!   there, named, before anything is opened on it;
//! - the opening command, guarded so that what is open already is left as
//!   it is: `mdadm --assemble`, `cryptsetup open`, `vgchange -ay` with
//!   `--devices`, `zpool import -N` (and `zfs load-key`), `geli attach`,
//!   `bioctl -c C` on a chunk with softraid metadata;
//! - for md and LUKS, after the opening or its skip: the node is open on
//!   the members just read back (`on_members`), never another disk's.
//!
//! Nothing is created, formatted or wiped: no step here takes a `--uuid`,
//! a `create`, a `-C force` or an `init`.  After its commands the stage's
//! read-back is assemble's status row (exec.rs): every node assemble makes
//! is there, and every pool imported.
//!
//! The stage isn't in the text plan or `plan_sha256` (both are the
//! `WRITING` stages'): its commands follow from the same layout, mapping and
//! keys as assemble's.  `--only open` prints them without `--commit`.

use super::commands::{Builder, Cmd, dq_escape, echo_for, lvm_argv, zvol_wait};
use super::{RUN_DIR, shell_quote};
use crate::json::Value;

/// What `open`'s read-back of a member compares: the source's content as
/// the layout has it, its `uuid` cleared where load couldn't give the made
/// one the source's (illumos' pools, a pool whose GUID the dump lacks).
pub(crate) fn identity_of(content: &Value, keep_uuid: bool) -> Value {
    let mut c = content.clone();
    if !keep_uuid {
        c.put("uuid", Value::Null);
    }
    c
}

/// The types `open` reads back before opening (readback.rs, `identity`).
pub(crate) fn is_container(ty: &str) -> bool {
    matches!(
        ty,
        "crypto_LUKS" | "linux_raid_member" | "LVM2_member" | "zfs_member" | "geli"
    )
}

/// The check after an md or LUKS opening (sh): NODE is open on each of
/// MEMBERS (sysfs: each member's `holders` names NODE's device).  A node of
/// the layout's name may be there already, not opened by this stage: an
/// old disk's array that udev assembled at the same node (load keeps the
/// md UUID), or a container the user opened by hand under the crypttab
/// name.  The stages after open would then write into it, so it stops
/// here, named.  It also stops an array mdadm started without one of the
/// members (degraded, a member it found stale).
pub(crate) fn on_members(node: &str, members: &[&str]) -> String {
    let qn = shell_quote(node);
    let ms = members
        .iter()
        .map(|d| shell_quote(d))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "n=$(basename \"$(readlink -f {qn})\"); for m in {ms}; do b=$(basename \"$(readlink -f \"$m\")\"); [ -e /sys/class/block/\"$b\"/holders/\"$n\" ] || {{ {} \"{} is open, but not on $m (another disk's, or opened without it): left alone; close it, then run open again\" >&2; exit 1; }}; done",
        echo_for(&[&[node][..], members].concat()),
        dq_escape(node)
    )
}

impl Builder<'_> {
    /// The read-back before an opening: DEV, made for the layout's SRC,
    /// still holds what SRC held (its type and identifier).  Nothing when the
    /// layout records no container there (the opening command checks it
    /// itself, as `geli attach` and `mdadm --assemble --uuid` do).
    pub(crate) fn open_check(&mut self, src: &str, dev: &str, keep_uuid: bool) {
        let Some(c) = self.layout.content(src) else {
            return;
        };
        if !c
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(is_container)
        {
            return;
        }
        let want = identity_of(c, keep_uuid);
        self.openers.push(Cmd::read_back(dev, &want));
    }

    /// md: the members read back, then `mdadm --assemble` by the array's
    /// UUID onto its node, unless the node is there.  An array the rescue
    /// system assembled by itself from these members (udev's incremental
    /// assembly, under another name, `/dev/md127`) is stopped first: it's
    /// this array, its members just read back as the layout's.
    pub(crate) fn open_md(&mut self, name: &str, node: &str, uuid: Option<&str>, members: &[(String, String)]) {
        for (src, dev) in members {
            self.open_check(src, dev, true);
        }
        let devs: Vec<&str> = members.iter().map(|(_, d)| d.as_str()).collect();
        let mut a = vec![
            "mdadm".to_string(),
            "--assemble".into(),
            node.to_string(),
            "--run".into(),
        ];
        if let Some(u) = uuid {
            a.push(format!("--uuid={u}"));
        }
        a.extend(devs.iter().map(|d| (*d).to_string()));
        let assemble = a
            .iter()
            .map(|w| shell_quote(w))
            .collect::<Vec<_>>()
            .join(" ");
        let qn = shell_quote(node);
        let ms = devs
            .iter()
            .map(|d| shell_quote(d))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "[ -e {qn} ] || {{ for m in {ms}; do b=$(basename \"$(readlink -f \"$m\")\"); for h in /sys/class/block/\"$b\"/holders/md*; do [ -e \"$h\" ] || continue; mdadm --stop \"/dev/${{h##*/}}\" || exit; done; done; {assemble} || exit; }}; {}",
            on_members(node, &devs)
        );
        self.openers.push(
            Cmd::new(&["sh", "-c", &script]).why(format!(
                "md array {name}: assembled from its members as they are, nothing made (unless {node} is there already); then each member must be in it"
            )),
        );
    }

    /// LUKS: the container read back, then `cryptsetup open` with the key
    /// it was made or written back with (KEY: --key-file's, or load's
    /// temporary key; None asks on the terminal, text mode only), unless
    /// /dev/mapper/OPEN_AS (as `dm_escaped` has it) is there.
    pub(crate) fn open_luks(&mut self, under: &str, dev: &str, open_as: &str, key: Option<&str>) {
        self.open_check(under, dev, true);
        let mut o = vec!["cryptsetup".to_string(), "open".into()];
        if let Some(k) = key {
            o.push(format!("--key-file={k}"));
        }
        o.push(dev.to_string());
        o.push(open_as.to_string());
        let open = o.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        let mapper = format!("/dev/mapper/{}", crate::sys::dm_escaped(open_as));
        let node = shell_quote(&mapper);
        self.openers.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!("[ -e {node} ] || {open} || exit; {}", on_members(&mapper, &[dev])),
            ])
            .why(format!(
                "LUKS on {dev}: opened as {open_as}, nothing made (unless it is open already); then it must be open on {dev}"
            )),
        );
    }

    /// LVM: each physical volume read back, the LVs the source had
    /// read-only made writable again (close made them read-only; the
    /// restore writes into them, and close sets it back), then the group
    /// activated with `--devices`, its ACTIVATION_SKIP LVs too (close
    /// set those flags; assemble's run had them active).  `vgchange -ay` of
    /// an active group changes nothing.
    pub(crate) fn open_vg(&mut self, vg: &str, devices: &str, pvs: &[(String, String)], read_only: &[String]) {
        for (src, dev) in pvs {
            self.open_check(src, dev, true);
        }
        for full in read_only {
            let lvs = lvm_argv("lvs", devices, &["--noheadings", "-o", "lv_permissions", full])
                .iter()
                .map(|w| shell_quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            let rw = lvm_argv("lvchange", devices, &["--permission", "rw", full])
                .iter()
                .map(|w| shell_quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            self.openers.push(
                Cmd::new(&["sh", "-c", &format!("p=$({lvs}) || exit; case $p in *read-only*) {rw} ;; esac")])
                    .why(format!("{full}: writable while the stages write (read-only on the source: close sets it back)")),
            );
        }
        self.open_lv_size(vg, devices);
        self.openers.push(
            Cmd::new(&lvm_argv(
                "vgchange",
                devices,
                &["--activate", "y", "--ignoreactivationskip", vg],
            ))
            .why(format!("volume group {vg}: activated as it is, nothing made")),
        );
    }

    /// The gate before group VG is activated, where a disk of it is fitted
    /// with `--fit SRC=fill` or `fill-lv` (holt-json.md, "Fill that grows
    /// one LV too"): the one LV fill-lv grows must be this plan's size, by
    /// LVM's metadata on DEVICES (after the unlock, for a PV inside LUKS,
    /// which status can't read before).  Both write the same table, so
    /// after a reboot lost the record nothing else tells them apart.
    fn open_lv_size(&mut self, vg: &str, devices: &str) {
        let fitted: Vec<(String, super::fit::By)> = self
            .names
            .mapping
            .pairs
            .iter()
            .filter_map(|(src, _)| Some((src.clone(), self.opts.fit_by(src)?)))
            .collect();
        for (src, by) in fitted {
            if !matches!(by, super::fit::By::Fill | super::fit::By::FillLv) {
                continue;
            }
            let Some(at) = super::fit::fill_lv_at(&self.layout.v, &src).filter(|a| a.vg == vg) else {
                continue;
            };
            let other = if by == super::fit::By::Fill {
                super::fit::By::FillLv
            } else {
                super::fit::By::Fill
            };
            let full = at.full();
            let tgt = self.names.mapping.target_of(&src).unwrap_or_default().to_string();
            let lvs = lvm_argv(
                "lvs",
                devices,
                &["--noheadings", "--nosuffix", "--units", "b", "-o", "lv_size", &full],
            )
            .iter()
            .map(|w| shell_quote(w))
            .collect::<Vec<_>>()
            .join(" ");
            // $s is the script's: each value is escaped, not the message.
            let (esrc, etgt) = (dq_escape(&src), dq_escape(&tgt));
            let msg = format!(
                "{esrc} -> /dev/{etgt}: the table there is this layout's, and {} is $s bytes there, this plan makes it {} bytes ({}): {} made it; run the stages with the fit that wrote it, or --erase /dev/{etgt} to start again",
                dq_escape(&full),
                at.bytes,
                crate::report::human(at.bytes),
                other.flag(&esrc)
            );
            self.openers.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "s=$({lvs}) || exit; s=$(echo $s); [ \"$s\" = {} ] || {{ {} \"{msg}\" >&2; exit 1; }}",
                        at.bytes,
                        echo_for(&[&src, &tgt, &full])
                    ),
                ])
                .why(format!(
                    "{full}: this plan's size ({}) before the group is activated; {} writes the same table with {full} another size",
                    crate::report::human(at.bytes),
                    other.flag(&src)
                )),
            );
        }
    }

    /// ZFS: each leaf read back (its pool GUID too, where load gave the
    /// pool the source's: `keep_guid`), then the pool imported by that GUID
    /// (else by name) from these devices alone, without mounting (`-N`;
    /// mount mounts), under --target, unless a pool of its name here is
    /// imported already; its encryption roots' keys loaded (--key-file's,
    /// or load's temporary key: boot points keylocation back at the
    /// source's), its renamed pool's mountpoint as assemble set it, and its
    /// zvols waited for.  `-f`: a pool a reboot left imported (never
    /// exported) names the rescue system's earlier hostid.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_pool(
        &mut self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
        keys: &[(String, String)],
        mountpoint: bool,
        zvols: &[String],
    ) {
        let keep_guid = guid.is_some() && self.fam != Some(crate::other::Family::Illumos);
        for (src, dev) in leaves {
            self.open_check(src, dev, keep_guid);
        }
        let (c, hostid) = self.pool_import(name, here, guid, leaves);
        let c = c.why(format!(
            "ZFS pool {name}: imported from its own disks, nothing made or mounted (unless {here} is imported already){}",
            hostid.map_or_else(String::new, |h| format!(", {}", super::commands::hostid_words(h)))
        ));
        self.openers.push(c);
        for (ds, key) in keys {
            self.openers.push(zfs_load_key(ds, key));
        }
        if mountpoint {
            self.openers.push(
                Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), here])
                    .why(format!("{here} mounts where {name} does, as assemble set it")),
            );
        }
        let on_linux = self.fam.is_none_or(crate::other::Family::on_linux);
        for zv in zvols.iter().filter(|_| on_linux) {
            self.openers.push(zvol_wait(zv));
        }
    }

    /// The import of pool NAME (HERE on this system) from its LEAVES'
    /// devices alone, by its GUID where load gave the pool the source's
    /// (else by name), without mounting, under --target, unless a pool
    /// named HERE is imported already: a `sh -c`, under the source's hostid
    /// where the dump has one (F6; that hostid given back), with no why.
    /// The open stage's, and assemble's import again of a pool whose
    /// source's vdevs record a `devid` or `phys_path` (`pool_rescan`).
    pub(crate) fn pool_import(
        &self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
    ) -> (Cmd, Option<u64>) {
        let illumos = self.fam == Some(crate::other::Family::Illumos);
        let keep_guid = guid.is_some() && !illumos;
        let mut a: Vec<String> = ["zpool", "import", "-f", "-N", "-o", "cachefile=none", "-R"]
            .iter()
            .map(ToString::to_string)
            .collect();
        a.push(self.opts.target.clone());
        if illumos {
            // illumos' -d takes a directory only.
            a.extend(["-d".into(), "/dev/dsk".into()]);
        } else {
            for (_, d) in leaves {
                a.extend(["-d".into(), d.clone()]);
            }
        }
        let id = match guid {
            Some(g) if keep_guid => g.to_string(),
            _ => name.to_string(),
        };
        if here == name {
            a.push(id);
        } else {
            a.extend(["-t".into(), id, here.to_string()]);
        }
        let import = a.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        let qh = shell_quote(here);
        // Under the source's hostid, as assemble made it (F6): the labels
        // it writes from here on, the export's too, carry the source's.
        let hostid = self.source_hostid(name);
        let script = match hostid {
            Some(h) => format!(
                "zpool list -H -o name {qh} >/dev/null 2>&1 && exit 0; {}",
                super::commands::under_hostid(h, &[], &import, &[])
            ),
            None => format!("zpool list -H -o name {qh} >/dev/null 2>&1 || {import}"),
        };
        let mut c = Cmd::new(&["sh", "-c", &script]);
        if hostid.is_some() {
            c = c.warns();
        }
        (c, hostid)
    }
}

/// ZFS encryption root DS's key loaded from the file KEY (the one
/// assemble made it with), unless it is loaded already.
pub(crate) fn zfs_load_key(ds: &str, key: &str) -> Cmd {
    let q = shell_quote(ds);
    let loc = shell_quote(&format!("file://{key}"));
    Cmd::new(&[
        "sh",
        "-c",
        &format!("[ \"$(zfs get -H -o value keystatus {q})\" = available ] || zfs load-key -L {loc} {q}"),
    ])
    .why(format!("ZFS encryption root {ds}: its key, the one assemble made it with"))
}

impl Builder<'_> {
    /// GELI: the provider read back, then `geli attach` with the key it was
    /// made with (ATTACH: assemble's own key arguments; empty asks on the
    /// terminal, text mode only), unless its .eli node is there.
    pub(crate) fn open_geli(&mut self, src: &str, dev: &str, eli: &str, attach: &[String]) {
        self.open_check(src, dev, true);
        let mut a = vec!["geli".to_string(), "attach".into()];
        a.extend(attach.iter().cloned());
        a.push(dev.to_string());
        let at = a.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        self.openers.push(
            Cmd::new(&["sh", "-c", &format!("[ -e {} ] || {at}", shell_quote(eli))])
                .why(format!("GELI on {dev}: attached, nothing made (unless {eli} is there already)")),
        );
    }

    /// OpenBSD softraid CRYPTO: unless a volume on the chunk is attached
    /// already, `bioctl -c C` on it, only when the chunk holds softraid
    /// metadata (its magic at block 16): on a chunk without, bioctl would
    /// make a new volume.  PASS: the passphrase file bioctl -p takes (the
    /// copy of --key-file's that assemble makes the same way), or None
    /// (bioctl asks, text mode only).
    pub(crate) fn open_softraid(&mut self, name: &str, chunk: &str, pass: Option<(&str, &str)>) {
        let at = chunk.trim_start_matches("/dev/");
        let raw = shell_quote(&format!("/dev/r{at}"));
        let tag = shell_quote(&format!("<{at}>"));
        let mut cmd = format!(
            "[ \"$(dd if={raw} bs=512 skip=16 count=1 2>/dev/null | dd bs=8 count=1 2>/dev/null)\" = marcCRAM ] || {{ echo {} >&2; exit 1; }}; ",
            shell_quote(&format!(
                "{chunk}: no softraid metadata on it, so there is no volume to attach; left alone"
            ))
        );
        let mut b = vec!["bioctl".to_string(), "-c".into(), "C".into(), "-l".into(), chunk.to_string()];
        let mut after = String::new();
        if let Some((from, p)) = pass {
            self.openers.push(Cmd::new(&[
                "mkdir",
                "-p",
                "-m",
                "700",
                &format!("{RUN_DIR}/keys"),
            ]));
            cmd += &format!("{} && ", crate::other::softraid::pass_copy(from, p));
            b.extend(["-p".into(), p.to_string()]);
            after = format!("; s=$?; rm -f {}; exit $s", shell_quote(p));
        }
        b.push("softraid0".into());
        cmd += &b.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        cmd += &after;
        self.openers.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!("if bioctl softraid0 2>/dev/null | grep -qF {tag}; then :; else {cmd}; fi"),
            ])
            .why(format!(
                "{name}: the softraid CRYPTO volume on {chunk} attached, nothing made (unless it is attached already)"
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::on_members;
    use std::path::Path;
    use std::process::Command;

    /// `on_members` run by sh over a tree standing for /dev and sysfs:
    /// whether it passes, and what it says.
    fn check(root: &Path, node: &str, members: &[&str]) -> (bool, String) {
        let node = format!("{}{node}", root.display());
        let ms: Vec<String> = members.iter().map(|m| format!("{}{m}", root.display())).collect();
        let refs: Vec<&str> = ms.iter().map(String::as_str).collect();
        let script = on_members(&node, &refs).replace(
            "/sys/class/block/",
            &format!("{}/sys/class/block/", root.display()),
        );
        let out = Command::new("sh").args(["-c", &script]).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// An md node that is there already must be the array on the members
    /// open just read back: another disk's array at the same node (udev's
    /// assembly of an old disk, same md UUID) stops open, named; and so
    /// does an array started without one of them.  The same for LUKS.
    #[test]
    fn a_node_there_already_must_be_on_the_members() {
        let root = std::env::temp_dir().join(format!("bko-open-members-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| {
            let f = root.join(p.trim_start_matches('/'));
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        };
        for d in ["/dev/md127", "/dev/vdb1", "/dev/vdc1", "/dev/sda1", "/dev/vdb3", "/dev/dm-0"] {
            mk(d);
        }
        std::fs::create_dir_all(root.join("dev/md")).unwrap();
        std::os::unix::fs::symlink("../md127", root.join("dev/md/root")).unwrap();
        std::fs::create_dir_all(root.join("dev/mapper")).unwrap();
        std::os::unix::fs::symlink("../dm-0", root.join("dev/mapper/cryptroot")).unwrap();
        // The old disk's array at the layout's node: on sda1, not on the targets.
        mk("/sys/class/block/sda1/holders/md127");
        let (ok, err) = check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]);
        assert!(!ok && err.contains("/dev/md/root is open, but not on ") && err.contains("/dev/vdb1"), "{err}");
        // One member in it, the other not (degraded, or a stale member).
        mk("/sys/class/block/vdb1/holders/md127");
        let (ok, err) = check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]);
        assert!(!ok && err.contains("/dev/vdc1"), "{err}");
        mk("/sys/class/block/vdc1/holders/md127");
        assert_eq!(check(&root, "/dev/md/root", &["/dev/vdb1", "/dev/vdc1"]), (true, String::new()));
        // LUKS: /dev/mapper/NAME open on another device, then on the target's.
        let (ok, err) = check(&root, "/dev/mapper/cryptroot", &["/dev/vdb3"]);
        assert!(!ok && err.contains("not on ") && err.contains("/dev/vdb3"), "{err}");
        mk("/sys/class/block/vdb3/holders/dm-0");
        assert_eq!(check(&root, "/dev/mapper/cryptroot", &["/dev/vdb3"]), (true, String::new()));
        // A name device-mapper escapes is named as its node is.
        std::os::unix::fs::symlink("../dm-1", root.join(r"dev/mapper/data\x281\x29")).unwrap();
        let (ok, err) = check(&root, r"/dev/mapper/data\x281\x29", &["/dev/vdb3"]);
        assert!(
            !ok && err.contains(r"/dev/mapper/data\x281\x29 is open, but not on "),
            "{err}"
        );
        // Named as it is, whatever sh reads into its name.
        let odd = "/dev/mapper/o'd \"$x`y\\cz";
        let (ok, err) = check(&root, odd, &["/dev/vdb3"]);
        assert!(!ok && err.contains(&format!("{odd} is open, but not on ")), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
