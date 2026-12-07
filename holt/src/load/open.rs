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
//!   `bioctl -c C` on a chunk with softraid metadata.
//!
//! Nothing is created, formatted or wiped: no step here takes a `--uuid`,
//! a `create`, a `-C force` or an `init`.  After its commands the stage's
//! read-back is assemble's status row (exec.rs): every node assemble makes
//! is there, and every pool imported.
//!
//! The stage isn't in the text plan or `plan_sha256` (both are the
//! `WRITING` stages'): its commands follow from the same layout, mapping and
//! keys as assemble's.  `--only open` prints them without `--commit`.

use super::commands::{Builder, Cmd, lvm_argv, zvol_wait};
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
            "[ -e {qn} ] || {{ for m in {ms}; do b=$(basename \"$(readlink -f \"$m\")\"); for h in /sys/class/block/\"$b\"/holders/md*; do [ -e \"$h\" ] || continue; mdadm --stop \"/dev/${{h##*/}}\" || exit; done; done; {assemble}; }}"
        );
        self.openers.push(
            Cmd::new(&["sh", "-c", &script]).why(format!(
                "md array {name}: assembled from its members as they are, nothing made (unless {node} is there already)"
            )),
        );
    }

    /// LUKS: the container read back, then `cryptsetup open` with the key
    /// it was made or written back with (KEY: --key-file's, or load's
    /// temporary key; None asks on the terminal, text mode only), unless
    /// /dev/mapper/OPEN_AS is there.
    pub(crate) fn open_luks(&mut self, under: &str, dev: &str, open_as: &str, key: Option<&str>) {
        self.open_check(under, dev, true);
        let mut o = vec!["cryptsetup".to_string(), "open".into()];
        if let Some(k) = key {
            o.push(format!("--key-file={k}"));
        }
        o.push(dev.to_string());
        o.push(open_as.to_string());
        let open = o.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
        let node = shell_quote(&format!("/dev/mapper/{open_as}"));
        self.openers.push(
            Cmd::new(&["sh", "-c", &format!("[ -e {node} ] || {open}")]).why(format!(
                "LUKS on {dev}: opened as {open_as}, nothing made (unless it is open already)"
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
        self.openers.push(
            Cmd::new(&lvm_argv(
                "vgchange",
                devices,
                &["--activate", "y", "--ignoreactivationskip", vg],
            ))
            .why(format!("volume group {vg}: activated as it is, nothing made")),
        );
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
        let illumos = self.fam == Some(crate::other::Family::Illumos);
        let keep_guid = guid.is_some() && !illumos;
        for (src, dev) in leaves {
            self.open_check(src, dev, keep_guid);
        }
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
        self.openers.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!("zpool list -H -o name {qh} >/dev/null 2>&1 || {import}"),
            ])
            .why(format!(
                "ZFS pool {name}: imported from its own disks, nothing made or mounted (unless {here} is imported already)"
            )),
        );
        for (ds, key) in keys {
            let q = shell_quote(ds);
            let loc = shell_quote(&format!("file://{key}"));
            self.openers.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!("[ \"$(zfs get -H -o value keystatus {q})\" = available ] || zfs load-key -L {loc} {q}"),
                ])
                .why(format!("ZFS encryption root {ds}: its key, the one assemble made it with")),
            );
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
