//! `MiniOS` 6's native install on UEFI, in load's boot stage
//! (docs/design/minios-native.md; dump's part is `crate::minios`).  Its
//! installer copies shim and GRUB, signed by Debian, onto the ESP: into
//! EFI/BOOT when it makes the ESP, into EFI/minios (with a boot entry) when
//! the ESP was there.  There is no grub-install and no update-grub on it, so
//! load installs no loader: the ESP comes back as it was, and grub.cfg is
//! remade where grub-common is there to do it.
//!
//! On BIOS it has grub-pc, and Debian's steps are the right ones.

use super::commands::{Builder, Cmd};
use crate::json::Value;
use crate::minios::{ESP_DIR, ESP_GRUB_CFG};

impl Builder<'_> {
    pub(crate) fn is_minios(&self) -> bool {
        self.layout.v.at(&["os", "minios"]).is_some()
    }

    /// The boot stage's part after the initramfs: a problem unless the
    /// restored ESP's GRUB starts this system, and grub.cfg.  LOADER is the
    /// dump's boot.loader.name.
    pub(crate) fn minios_boot_cmds(&mut self, t: &str, loader: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        if let Some(why) = self.minios_grub_problem(loader) {
            self.problems.push(format!("MiniOS: {why}.  bko-holt load installs no loader for MiniOS on UEFI, so the restored machine wouldn't start; repair the loader on the source, then dump and back up again"));
            return out;
        }
        if !self.minios_grub_in("EFI/BOOT") {
            if self.opts.removable {
                self.problems.push(format!("MiniOS: --removable isn't supported here: its shim and GRUB are in {ESP_DIR}, and bko-holt load doesn't copy them to the fallback path.  Leave it out, and the boot entry is made as the source had it"));
            }
            if self.opts.no_nvram {
                self.notes.push(format!("WARNING: --no-nvram: no boot entry is made, and MiniOS's shim and GRUB are in {ESP_DIR}, where the firmware doesn't look by itself: the restored machine may not start MiniOS until an entry for \\EFI\\minios\\{} is made", self.boot_names().fallback_file.to_ascii_lowercase()));
            }
        }
        self.notes.push("MiniOS: the ESP's shim and GRUB are the restored ones; no grub-install is run, as MiniOS has none for UEFI".into());
        if self
            .layout
            .str_at(&["boot", "packages", "grub-common"])
            .is_some()
        {
            self.remake_grub_cfg(t, &mut out);
        } else {
            self.notes.push("MiniOS: grub.cfg is the restored one, as its installer wrote it: the system has no grub-mkconfig (the package grub-common isn't installed)".into());
        }
        out
    }

    /// Whether GRUB's ESP has GRUB's image in its directory DIR.
    fn minios_grub_in(&self, dir: &str) -> bool {
        let want = format!("{dir}/{}", self.boot_names().grub);
        self.grub_esp_files()
            .iter()
            .filter_map(|f| f.get("path").and_then(Value::as_str))
            .any(|p| p.eq_ignore_ascii_case(&want))
    }

    /// Why the restored ESP wouldn't start this system, if it wouldn't.
    /// Debian's signed GRUB reads EFI/debian/grub.cfg wherever it is itself;
    /// that names the file system with /boot, or hands over to `MiniOS`'s
    /// own in EFI/minios, which does.
    fn minios_grub_problem(&self, loader: &str) -> Option<String> {
        if loader != "grub" {
            return Some(format!(
                "its loader on UEFI is GRUB, and the dump found {loader}"
            ));
        }
        if !self.minios_grub_in("EFI/BOOT") && !self.minios_grub_in(ESP_DIR) {
            return Some(format!(
                "the ESP has no {} in EFI/BOOT or {ESP_DIR}",
                self.boot_names().grub
            ));
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let uuid = ["/boot", "/"]
            .iter()
            .find_map(|t| {
                mounts
                    .iter()
                    .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
            })
            .and_then(|m| m.get("device")?.as_str())
            .and_then(|d| self.layout.content(d)?.get("uuid")?.as_str());
        let Some(uuid) = uuid else {
            return Some("the dump doesn't say which file system /boot is on".into());
        };
        let esp = self.grub_esp();
        let stub = |k: &str| self.layout.v.at(&["boot", "esps", &esp, "contents", k]);
        let debian = stub("debian_grub_stub");
        let hands_over = debian
            .and_then(|g| g.get("configfile")?.as_str())
            .is_some_and(|c| c.eq_ignore_ascii_case(&format!("($root)/{ESP_GRUB_CFG}")));
        let (stub, file) = if hands_over {
            (stub("minios_grub_stub"), ESP_GRUB_CFG)
        } else {
            (debian, "EFI/debian/grub.cfg")
        };
        let named = stub
            .and_then(|g| g.get("search_uuids")?.as_array())
            .is_some_and(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .any(|u| u.eq_ignore_ascii_case(uuid))
            });
        (!named).then(|| format!("GRUB on the ESP doesn't find this system: {file}, which it reads, doesn't name the file system with /boot ({uuid})"))
    }
}
