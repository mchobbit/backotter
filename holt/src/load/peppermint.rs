//! Peppermint OS's Devuan edition in load's boot stage
//! (docs/design/peppermint.md).  Its installer's pep-grub-tool runs
//! `grub-install --removable`, so shim (as BOOTX64.EFI), the signed GRUB,
//! `MokManager`, BOOTX64.CSV and GRUB's stub grub.cfg are at the removable
//! path, EFI/BOOT, only: no EFI/ID directory and no boot entry of its own.
//! load puts them there the same way again, with Debian's grub-install in
//! the chroot (`--removable --no-nvram`), then update-grub with os-prober
//! off.  The generic GRUB step would add an EFI/debian directory
//! (`bootloader_id`'s default when no entry or ESP file names one) that the
//! source didn't have.
//!
//! The rest is load's general handling: the LUKS1 root holding /boot is
//! made again with its UUID (crypttab's luks-UUID and GRUB's stub
//! cryptomount -u stay right), GRUB's prompt gets a passphrase keyslot
//! (`GRUB_ENABLE_CRYPTODISK=y`, Manjaro's Calamares pattern) and crypttab's
//! `/crypto_keyfile.bin` one beside it, before update-initramfs runs
//! (Calamares's `encrypt_hook` copies the key file into the initramfs).

use super::commands::{Builder, Cmd, safe_target_subpath};
use crate::json::Value;

/// Peppermint OS's os-release ID.
pub const OS_ID: &str = "peppermint";

/// The --bootloader-id pep-grub-tool gives grub-install.  With --removable
/// it names no directory; it's given as the installer gave it.
pub const BOOTLOADER_ID: &str = "peppermint";

/// An ESP inventory entry's path.
fn path_of(f: &Value) -> &str {
    f.get("path").and_then(Value::as_str).unwrap_or("")
}

/// An ESP inventory entry's `same_as` (the file it's a byte copy of).
fn same_of(f: &Value) -> &str {
    f.get("same_as").and_then(Value::as_str).unwrap_or("")
}

/// How load's boot stage takes Peppermint OS's GRUB on UEFI
/// (`Builder::peppermint_grub`).
pub(crate) enum PepGrub {
    /// At the removable path only: grub-install --removable again.
    Removable,
    /// Whose GRUB is Peppermint's can't be told: a plan problem, never a
    /// guess that writes into another system's directory.
    Problem(String),
}

impl Builder<'_> {
    /// The EFI/ directory names (lower case) that are Peppermint's own:
    /// pep-grub-tool's --bootloader-id, and Debian grub-install's default,
    /// the first word of `GRUB_DISTRIBUTOR` in lower case.
    fn peppermint_dirs(&self) -> Vec<String> {
        let mut own = vec![BOOTLOADER_ID.to_string()];
        let d = self
            .layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .unwrap_or("")
            .trim()
            .trim_matches(['"', '\''])
            .trim();
        let word = d
            .split_whitespace()
            .next()
            .filter(|w| !w.contains(['`', '$', '(', '/', '\\']))
            .map(str::to_ascii_lowercase);
        if let Some(w) = word.filter(|w| !own.contains(w)) {
            own.push(w);
        }
        own
    }

    /// Peppermint OS on UEFI, unless its GRUB is in a directory of its own
    /// that the generic GRUB step installs into (`bootloader_id` names
    /// it): None.  Every directory under EFI/ but BOOT holding a GRUB or
    /// shim image (on GRUB's ESP, or in a boot entry on the layout's
    /// disks) counts; other loaders (Windows's bootmgfw.efi) don't.
    /// - none of Peppermint's own (`peppermint_dirs`) and none of another
    ///   system's, with the fallback loader there and its own (GRUB's
    ///   stub grub.cfg beside it, and not a copy of a loader outside
    ///   EFI/BOOT): `Removable`, as pep-grub-tool installs it; another
    ///   loader's there: `Problem`; no fallback loader: None;
    /// - none of Peppermint's own but another system's (Ubuntu's EFI/ubuntu
    ///   on the same ESP): `Problem`, since EFI/BOOT may be either's, and
    ///   the generic step would install over the other system's GRUB;
    /// - Peppermint's own, but `bootloader_id` picks another's (its entry
    ///   ranks first): `Problem`, for the same reason.
    pub(crate) fn peppermint_grub(&self) -> Option<PepGrub> {
        if self.layout.str_at(&["os", "id"]) != Some(OS_ID) || !self.layout.uefi() {
            return None;
        }
        let n = self.boot_names();
        let (grub, shim) = (n.grub.to_ascii_lowercase(), n.shim.to_ascii_lowercase());
        // The EFI/ directory a GRUB or shim image at P is in, but BOOT.
        let dir_of = |p: &str| -> Option<String> {
            let p = p.replace('\\', "/").to_ascii_lowercase();
            let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty()).collect();
            (parts.len() == 3
                && parts[0] == "efi"
                && parts[1] != "boot"
                && (parts[2] == grub || parts[2] == shim))
                .then(|| parts[1].to_string())
        };
        let files: Vec<String> = self
            .layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
            .iter()
            .filter_map(|f| f.get("path").and_then(Value::as_str))
            .map(str::to_ascii_lowercase)
            .collect();
        let on_layout = |e: &Value| {
            e.at(&["partition", "device"])
                .and_then(Value::as_str)
                .is_some_and(|part| {
                    self.layout
                        .disks
                        .iter()
                        .any(|d| d.parts.iter().any(|p| p.name == part))
                })
        };
        let mut dirs: Vec<String> = files.iter().filter_map(|p| dir_of(p)).collect();
        dirs.extend(
            self.layout
                .arr(&["boot", "efi", "entries"])
                .iter()
                .filter(|e| on_layout(e))
                .filter_map(|e| e.get("file").and_then(Value::as_str))
                .filter_map(dir_of),
        );
        dirs.sort();
        dirs.dedup();
        let own = self.peppermint_dirs();
        let (mine, others): (Vec<String>, Vec<String>) =
            dirs.into_iter().partition(|d| own.contains(d));
        let list = |v: &[String]| {
            v.iter()
                .map(|d| format!("EFI/{d}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !mine.is_empty() {
            let id = self.bootloader_id();
            if own.contains(&id.to_ascii_lowercase()) {
                return None;
            }
            return Some(PepGrub::Problem(format!(
                "Peppermint OS: GRUB's ESP has Peppermint's {} and another system's EFI/{id}, and the boot entries rank EFI/{id} first: load would install Peppermint's GRUB into the other system's directory, so it doesn't guess (give Peppermint its own ESP, or make its entry first)",
                list(&mine)
            )));
        }
        if !others.is_empty() {
            return Some(PepGrub::Problem(format!(
                "Peppermint OS: GRUB's ESP has another system's GRUB ({}) and no directory of Peppermint's ({}), so whether EFI/BOOT is Peppermint's GRUB (its installer's grub-install --removable) can't be told: load won't install into the other system's directory or guess",
                list(&others),
                own.iter()
                    .map(|d| format!("EFI/{d}"))
                    .collect::<Vec<_>>()
                    .join(" or ")
            )));
        }
        self.peppermint_fallback(&files)
    }

    /// The boot stage's GRUB for `peppermint_grub`: its problem, or
    /// grub-install --removable as pep-grub-tool ran it (no NVRAM write
    /// either way), checked to have left the chroot's own loader at the
    /// fallback path, then grub.cfg remade.
    pub(crate) fn peppermint_grub_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        match self.peppermint_grub() {
            None => return out,
            Some(PepGrub::Problem(p)) => {
                self.problems.push(p);
                return out;
            }
            Some(PepGrub::Removable) => {}
        }
        let n = self.boot_names();
        let esp = self
            .layout
            .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
            .filter(|m| safe_target_subpath(m))
            .unwrap_or("/boot/efi")
            .to_string();
        self.notes.push(format!("Peppermint OS: shim and GRUB at the removable path only ({}), as its installer's grub-install --removable put them; made there again the same way, with no EFI/{BOOTLOADER_ID} directory and no NVRAM write", n.fallback));
        out.push(
            Cmd::new(&[
                "chroot",
                t,
                "grub-install",
                &format!("--target={}", n.grub_efi_target),
                &format!("--efi-directory={esp}"),
                &format!("--bootloader-id={BOOTLOADER_ID}"),
                "--removable",
                "--no-nvram",
            ])
            .why("Peppermint OS: shim and GRUB at the removable path only, as pep-grub-tool installs them"),
        );
        // What Debian's grub-install puts at the fallback path: shim (the
        // signed one, else shim's own), else the signed GRUB (Secure Boot
        // without shim), else the core image it just built
        // (/boot/grub/TARGET/core.efi).  The restore wrote the source's
        // file there first, so being there proves nothing; being the
        // restored system's own loader does.  Compared in the chroot, so
        // an absolute symlink resolves in the restored system.
        let fb = super::shell_quote(&format!("{esp}/{}", n.fallback));
        let cands = [
            format!("/usr/lib/shim/shim{}.efi.signed", n.efi),
            format!("/usr/lib/shim/shim{}.efi", n.efi),
            format!(
                "/usr/lib/grub/{}-signed/grub{}.efi.signed",
                n.grub_efi_target, n.efi
            ),
            format!("/boot/grub/{}/core.efi", n.grub_efi_target),
        ];
        let list = cands
            .iter()
            .map(|c| super::shell_quote(c))
            .collect::<Vec<_>>()
            .join(" ");
        out.push(
            Cmd::new(&[
                "chroot",
                t,
                "sh",
                "-c",
                &format!(
                    "for f in {list}; do [ -f \"$f\" ] && cmp -s {fb} \"$f\" && exit 0; done; echo \"{}: not a copy of the restored system shim, signed GRUB or core.efi after grub-install --removable\" >&2; exit 1",
                    n.fallback
                ),
            ])
            .why(format!(
                "{} must be the restored system's own loader after grub-install --removable",
                n.fallback
            )),
        );
        self.remake_grub_cfg(t, &mut out);
        out
    }

    /// `peppermint_grub`'s last step, with no GRUB directory of anyone's on
    /// the ESP: None without a fallback loader, `Removable` when it's
    /// Peppermint's own, else `Problem`.  FILES: GRUB's ESP's paths, in
    /// lower case.
    fn peppermint_fallback(&self, files: &[String]) -> Option<PepGrub> {
        let n = self.boot_names();
        // The fallback loader must be Peppermint's own, as its installer's
        // grub-install --removable left it (the dump records each file's
        // size, and for an EFI binary the file elsewhere on the ESP it's a
        // byte copy of): GRUB's stub grub.cfg beside it on Debian's signed
        // path, and not a copy of another loader outside EFI/BOOT (Windows's bootmgfw.efi,
        // systemd-boot's systemd-bootx64.efi by bootctl), which
        // grub-install --removable would overwrite.
        let fallback = n.fallback.to_ascii_lowercase();
        if !files.contains(&fallback) {
            return None;
        }
        // Its copy group: every file the dump's same_as links join it to,
        // both ways and transitively (same_as names the first byte-identical
        // EFI binary only, so two copies of one loader may both point at a
        // third, EFI/BOOT/AAA.EFI, instead of at each other).
        let inv = self
            .layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"]);
        let mut group = vec![fallback.clone()];
        loop {
            let before = group.len();
            for f in inv {
                let (p, c) = (
                    path_of(f).to_ascii_lowercase(),
                    same_of(f).to_ascii_lowercase(),
                );
                if c.is_empty() || !(group.contains(&p) || group.contains(&c)) {
                    continue;
                }
                for x in [p, c] {
                    if !group.contains(&x) {
                        group.push(x);
                    }
                }
            }
            if group.len() == before {
                break;
            }
        }
        let copy_of = inv
            .iter()
            .map(path_of)
            .find(|p| {
                let l = p.to_ascii_lowercase();
                group.contains(&l) && !l.starts_with("efi/boot/")
            })
            .map(str::to_string);
        if let Some(c) = copy_of {
            return Some(PepGrub::Problem(format!(
                "Peppermint OS: its ESP's fallback loader {} is a copy of {c}, another loader's, not Peppermint's GRUB: grub-install --removable would overwrite it, so load doesn't guess",
                n.fallback
            )));
        }
        // Debian's grub-install writes the stub grub.cfg beside it on its
        // signed path (grub-efi-ARCH-signed installed: shim, or the signed
        // GRUB); unsigned, the configuration is built into the core image
        // at the fallback path, and there's none.
        let signed = self
            .layout
            .str_at(&["boot", "packages", &format!("grub-efi-{}-signed", n.debian)])
            .is_some();
        if signed && !files.contains(&"efi/boot/grub.cfg".to_string()) {
            return Some(PepGrub::Problem(format!(
                "Peppermint OS: its ESP has {} but no EFI/BOOT/grub.cfg, the stub its installer's grub-install --removable writes beside it with grub-efi-{}-signed installed, so whether the fallback loader is Peppermint's GRUB can't be told: grub-install --removable would overwrite it, so load doesn't guess",
                n.fallback, n.debian
            )));
        }
        Some(PepGrub::Removable)
    }
}
