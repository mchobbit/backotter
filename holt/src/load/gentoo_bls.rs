//! Gentoo's systemd-boot layout in load's initramfs step
//! (docs/design/gentoo-finish.md GF5; the dump's side is
//! boot/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: each kernel's dracut image is remade where
//! the systemd-boot entry names it, ESP/TOKEN/KVER/initrd, by the same
//! `DRACUT_ONE_IMAGE` as the compat layout's (not its `_KEEP_MODE`: the
//! ESP is vfat, whose files have the mount's mode and owner).  The token
//! must be what kernel-install names the directory by on the restored
//! system (/etc/kernel/entry-token, else /etc/machine-id): a source whose
//! two differ (a reinstalled ESP) is refused, not given a new directory.
//!
//! The boot stage's generic systemd-boot arm (`bootctl install
//! --no-variables`) and the NVRAM entry follow, as for any systemd-boot.

use super::commands::{Builder, Cmd, DRACUT_ONE_IMAGE};
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A path from the ESP's root as the dump has it: absolute, with no empty,
/// `.` or `..` component.
fn plain(p: &str) -> bool {
    p.strip_prefix('/')
        .is_some_and(|r| r.split('/').all(|c| !c.is_empty() && c != "." && c != ".."))
}

impl Builder<'_> {
    /// installkernel's `bls` layout (`layout`), with the dump's generator
    /// (boot.initramfs.generator).
    pub(super) fn gentoo_sd_layouts(&mut self, t: &str, layout: &str) -> Vec<Cmd> {
        let loader = self
            .layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("unknown")
            .to_string();
        if loader != "systemd-boot" || !self.layout.uefi() {
            self.problems.push(format!("Gentoo: installkernel's layout={layout} with boot loader {loader}: bko-holt load supports that layout only with systemd-boot on UEFI"));
            return Vec::new();
        }
        self.gentoo_bls(t)
    }

    /// `layout=bls`: boot.gentoo.bls's kernels.
    fn gentoo_bls(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let Some(bls) = self
            .layout
            .v
            .at(&["boot", "gentoo", "bls"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            self.problems.push("Gentoo: installkernel's layout=bls, but the dump found no systemd-boot entry naming a kernel under /TOKEN/KVER/ on the ESP (no boot.gentoo.bls): bko-holt load can't tell which images to remake; dump the source again with this bko-holt".into());
            return out;
        };
        let esp = s(&bls, "esp").unwrap_or_default();
        let esp = esp.trim_end_matches('/');
        if !esp.is_empty() && !plain(esp) {
            self.problems.push(format!("Gentoo: the dump's systemd-boot ESP {esp:?} isn't a plain path"));
            return out;
        }
        // What kernel-install names the directory by on the restored
        // system: its entry token, else its machine ID.
        let (want, by) = match (s(&bls, "entry_token"), s(&bls, "machine_id")) {
            (Some(e), _) if !e.is_empty() => (e, "/etc/kernel/entry-token"),
            (_, Some(m)) if !m.is_empty() => (m, "/etc/machine-id"),
            _ => {
                self.problems.push("Gentoo: installkernel's layout=bls, but the source has no /etc/machine-id (nor /etc/kernel/entry-token): kernel-install on the restored system couldn't name the ESP's kernel directories; bko-holt load refuses it".into());
                return out;
            }
        };
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .map(str::to_string);
        let mut with_image = 0;
        let mut refused = false;
        for k in bls.get("kernels").and_then(Value::as_array).cloned().unwrap_or_default() {
            let v = s(&k, "version").unwrap_or_default();
            let token = s(&k, "token").unwrap_or_default();
            let entry = s(&k, "entry").unwrap_or_else(|| "?".into());
            if token != want {
                self.problems.push(format!("Gentoo: systemd-boot's entry {entry} keeps kernel {v} under {esp}/{token}/, but the source's {by} is {want}: kernel-install would put the next kernel in another directory (a reinstalled ESP?); bko-holt load refuses an ESP whose kernel directory isn't the machine's"));
                refused = true;
                continue;
            }
            let Some(initrd) = s(&k, "initrd") else {
                continue;
            };
            if !plain(&initrd) {
                self.problems.push(format!("Gentoo: systemd-boot's entry {entry} names initrd {initrd:?}, not a plain path on the ESP"));
                refused = true;
                continue;
            }
            with_image += 1;
            if generator.as_deref() != Some("dracut") {
                continue;
            }
            if k.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                self.notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so dracut can't remake its initramfs; the restored {esp}{initrd} stays"));
                continue;
            }
            let image = format!("{esp}{initrd}");
            out.push(
                Cmd::new(&["chroot", t, "sh", "-c", DRACUT_ONE_IMAGE, "sh", &v, &image])
                    .why(format!("kernel {v}'s initramfs on the ESP, where installkernel's bls layout put it and systemd-boot's entry {entry} names it, with the restored image's modules and resume")),
            );
        }
        if refused {
            return Vec::new();
        }
        match generator.as_deref() {
            Some("dracut") if with_image == 0 => self.problems.push("Gentoo: the initramfs generator is dracut, but no systemd-boot entry names an initramfs on the ESP to remake".into()),
            Some("dracut") => {}
            Some("none") if with_image == 0 => self.notes.push("Gentoo: no initramfs generator (installkernel's initrd_generator=none): nothing is made, and the kernels boot from the ESP without one, as on the source".into()),
            Some("none") => self.notes.push("Gentoo: installkernel's initrd_generator=none, but systemd-boot's entries still name an initramfs on the ESP: nothing is made, and the restored images stay as they were".into()),
            None => self.problems.push("Gentoo: the dump records no initramfs generator (no boot.initramfs.generator); dump the source again with this bko-holt".into()),
            Some(g) => self.problems.push(format!("Gentoo: with installkernel's bls layout, bko-holt load remakes only dracut's initramfs (or none), not {g}'s")),
        }
        if !out.is_empty() {
            self.notes.push(format!("Gentoo: installkernel's bls layout: the kernels and their entries on the ESP ({esp}/{want}/) came back as they were; dracut remakes each initramfs there"));
        }
        out
    }
}
