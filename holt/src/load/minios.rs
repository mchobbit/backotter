//! `MiniOS` 6's native install on UEFI, in load's boot stage
//! (docs/design/minios-native.md; dump's part is `crate::minios`).  Its
//! installer copies shim and GRUB, signed by Debian, onto the ESP: into
//! EFI/BOOT when it makes the ESP, into EFI/minios (with a boot entry) when
//! the ESP was there.  There is no grub-install and no update-grub on it, so
//! load installs no loader: the ESP comes back as it was, and grub.cfg is
//! remade where grub-common is there to do it.
//!
//! On BIOS it has GRUB's tools (dump refuses one that hasn't), and Debian's
//! steps are the right ones.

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
        if self.layout.arr(&["boot", "esps"]).is_empty() {
            self.problems.push("MiniOS: the dump has no EFI system partition, which holds MiniOS's loader: it wasn't mounted when the dump was made.  Mount /boot/efi on the source, then dump and back up again".into());
            return out;
        }
        if let Some(why) = self.minios_grub_problem(loader) {
            self.problems.push(format!("MiniOS: {why}.  bko-holt load installs no loader for MiniOS on UEFI, and supports only the shim and GRUB that MiniOS's installer put on the ESP, so the restored machine might not start MiniOS; repair them on the source, then dump and back up again"));
            return out;
        }
        // Not told by EFI/BOOT: that may hold another system's GRUB.
        if self.minios_grub_in(ESP_DIR) {
            if self.opts.removable {
                self.problems.push(format!("MiniOS: --removable isn't supported here: its shim and GRUB are in {ESP_DIR}, and bko-holt load doesn't copy them to the fallback path.  Leave it out: load makes the source's boot entries again"));
            }
            let why = if self.opts.no_nvram {
                Some("--no-nvram: no boot entry is made")
            } else if !self.minios_entry() {
                Some("the dump has no boot entry for MiniOS, so none is made")
            } else {
                None
            };
            if let Some(why) = why {
                let ia32 = self.layout.str_at(&["firmware", "efi_arch"]) == Some("ia32");
                let file = if ia32 { "bootia32.efi" } else { "bootx64.efi" };
                self.notes.push(format!("WARNING: {why}, and MiniOS's shim and GRUB are in {ESP_DIR}, where the firmware doesn't look by itself: the restored machine may not start MiniOS until an entry for \\EFI\\minios\\{file} is made (efibootmgr --create)"));
            }
        }
        self.notes.push(
            "MiniOS: the ESP's shim and GRUB are the restored ones; no grub-install is run".into(),
        );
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

    /// Whether the source's boot order has an entry that starts `MiniOS`'s
    /// shim on a restored partition, which `efi_entries` makes again.
    fn minios_entry(&self) -> bool {
        let order = self.boot_order();
        let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
        self.layout_entries().into_iter().any(|e| {
            text(e, "number").is_some_and(|n| order.contains(&n))
                && text(e, "file").is_some_and(|f| {
                    let f = f.replace('\\', "/").to_ascii_lowercase();
                    f.trim_start_matches('/').starts_with("efi/minios/boot")
                })
        })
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
        // Dump names GRUB, whatever menu started the source, wherever the ESP
        // has it for MiniOS (`crate::minios::esp_grub`).
        if loader != "grub" {
            return Some(format!(
                "its loader on UEFI is GRUB, and the dump found {loader}"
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
        // Beside another system EFI/BOOT's GRUB may be that system's.
        let dirs: &[&str] = if hands_over {
            &[ESP_DIR]
        } else {
            &["EFI/BOOT", ESP_DIR]
        };
        if !dirs.iter().any(|d| self.minios_grub_in(d)) {
            return Some(format!(
                "the ESP has no {} in {}",
                self.boot_names().grub,
                dirs.join(" or ")
            ));
        }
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
