//! The systems whose installer runs `grub-install --removable` (`SYSTEMS`),
//! in load's boot stage: Peppermint OS's Devuan edition
//! (docs/design/peppermint.md), by its pep-grub-tool, and Vendefoul Wolf 6
//! (docs/design/vendefoul-wolf.md), by its Refracta.  So shim (as
//! BOOTX64.EFI), the signed GRUB, `MokManager`, BOOTX64.CSV and GRUB's stub
//! grub.cfg are at the removable path, EFI/BOOT, only: no EFI/ID directory
//! and no boot entry of its own.  load puts them there the same way again,
//! with Debian's grub-install in the chroot (`--removable --no-nvram`), then
//! remakes grub.cfg with os-prober off.  The generic GRUB step would add an
//! EFI/debian directory (`bootloader_id`'s default when no entry or ESP file
//! names one) that the source didn't have, or, beside another Linux, write
//! over that one's GRUB.
//!
//! The rest of Peppermint's is load's general handling: the LUKS1 root
//! holding /boot is made again with its UUID (crypttab's luks-UUID and
//! GRUB's stub cryptomount -u stay right), GRUB's prompt gets a passphrase
//! keyslot (`GRUB_ENABLE_CRYPTODISK=y`, Manjaro's Calamares pattern) and
//! crypttab's `/crypto_keyfile.bin` one beside it, before update-initramfs
//! runs (Calamares's `encrypt_hook` copies the key file into the initramfs).

use super::commands::{Builder, Cmd, safe_target_subpath};
use crate::json::Value;

/// A system whose installer runs `grub-install --removable` on UEFI.
pub(crate) struct RemovableSystem {
    /// Its os-release ID.
    os_id: &'static str,
    /// The --bootloader-id its installer gives grub-install.  With
    /// --removable it names no directory; it's given as the installer gave
    /// it.
    bootloader_id: &'static str,
    /// The EFI/ directories (lower case) that are its own: where a
    /// grub-install without --removable puts its GRUB.
    dirs: &'static [&'static str],
    /// Whether the first word of `GRUB_DISTRIBUTOR` names one too.
    distributor_dir: bool,
    /// What the plan calls the system, and its GRUB.
    name: &'static str,
    short: &'static str,
    /// The installer's tool that runs grub-install.
    tool: &'static str,
    /// Whether no fallback loader is a problem too (else the generic step
    /// goes on), and the refusals say that a boot entry counts and what to
    /// do.  Not Peppermint's: its plans stay as they were (user,
    /// 2026-12-28).
    strict: bool,
}

const SYSTEMS: [RemovableSystem; 2] = [
    RemovableSystem {
        os_id: "peppermint",
        bootloader_id: "peppermint",
        dirs: &["peppermint"],
        distributor_dir: true,
        name: "Peppermint OS",
        short: "Peppermint",
        tool: "pep-grub-tool",
        strict: false,
    },
    // DECISION(vendefoul-grub-removable): Vendefoul Wolf's GRUB goes back to EFI/BOOT alone, as
    // its Refracta puts it, and beside another system's GRUB the plan is refused unless GRUB goes
    // in a directory of its own. Alternative: the generic step, in EFI/debian or the other
    // system's directory. User, 2026-12-28.
    //
    // EFI/vendefoulwolf is its other installer's, Lupinus's: a plain
    // grub-install, whose default is GRUB_DISTRIBUTOR's first word, and that
    // is a command (os-release's NAME).  A literal one is a person's edit
    // and isn't counted: "Debian" would make a real Debian's directory its
    // own.
    RemovableSystem {
        os_id: "vendefoul",
        bootloader_id: "vendefoul",
        dirs: &["vendefoul", "vendefoulwolf"],
        distributor_dir: false,
        name: "Vendefoul Wolf",
        short: "Vendefoul Wolf",
        tool: "Refracta",
        strict: true,
    },
];

/// An ESP inventory entry's path.
fn path_of(f: &Value) -> &str {
    f.get("path").and_then(Value::as_str).unwrap_or("")
}

/// An ESP inventory entry's `same_as` (the file it's a byte copy of).
fn same_of(f: &Value) -> &str {
    f.get("same_as").and_then(Value::as_str).unwrap_or("")
}

/// The EFI/ directories V, as a problem lists them, with SEP between.
fn efi_dirs(v: &[String], sep: &str) -> String {
    v.iter()
        .map(|d| format!("EFI/{d}"))
        .collect::<Vec<_>>()
        .join(sep)
}

/// How load's boot stage takes such a system's GRUB on UEFI
/// (`Builder::removable_grub`).
pub(crate) enum RemovableGrub {
    /// At the removable path only: grub-install --removable again.
    Removable,
    /// Which GRUB is the system's can't be told: a plan problem, never a
    /// guess that writes into another system's directory.
    Problem(String),
}

impl Builder<'_> {
    /// The source's row in `SYSTEMS`, on UEFI.
    fn removable_system(&self) -> Option<&'static RemovableSystem> {
        let id = self.layout.str_at(&["os", "id"])?;
        SYSTEMS
            .iter()
            .find(|y| y.os_id == id)
            .filter(|_| self.layout.uefi())
    }

    /// The EFI/ directory names (lower case) that are SYS's own: its row's,
    /// and, where the row says so, Debian grub-install's default, the first
    /// word of `GRUB_DISTRIBUTOR` in lower case.
    fn removable_dirs(&self, sys: &RemovableSystem) -> Vec<String> {
        let mut own: Vec<String> = sys.dirs.iter().map(|d| (*d).to_string()).collect();
        if !sys.distributor_dir {
            return own;
        }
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

    /// A system of `SYSTEMS` on UEFI, unless its GRUB is in a directory of
    /// its own that the generic GRUB step installs into (`bootloader_id`
    /// names it): None.  Every directory under EFI/ but BOOT holding a GRUB or
    /// shim image (on GRUB's ESP, or in a boot entry on the layout's
    /// disks) counts; other loaders (Windows's bootmgfw.efi) don't.
    /// - none of its own (`removable_dirs`) and none of another system's,
    ///   with the fallback loader there and its own (GRUB's stub grub.cfg
    ///   beside it, and not a copy of a loader outside EFI/BOOT):
    ///   `Removable`, as the installer puts it; another loader's there:
    ///   `Problem`; no fallback loader: `Problem` for a `strict` row, since
    ///   the generic step would add an EFI/debian or write into Windows's
    ///   directory, else None;
    /// - none of its own but another system's (Ubuntu's EFI/ubuntu
    ///   on the same ESP): `Problem`, since EFI/BOOT may be either's, and
    ///   the generic step would install over the other system's GRUB;
    /// - its own, but `bootloader_id` picks another's (its entry
    ///   ranks first, say): `Problem`, for the same reason.
    pub(crate) fn removable_grub(&self) -> Option<RemovableGrub> {
        let sys = self.removable_system()?;
        let RemovableSystem {
            name,
            short,
            strict,
            ..
        } = sys;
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
        let own = self.removable_dirs(sys);
        let (mine, others): (Vec<String>, Vec<String>) =
            dirs.into_iter().partition(|d| own.contains(d));
        let list = |v: &[String]| efi_dirs(v, ", ");
        // A boot entry counts without its directory on GRUB's ESP: a
        // leftover, or another disk's.
        let way_out = "if the other system is gone, delete its directory and boot entries; if it's on another disk, leave that disk out (--exclude-disk); then dump and back up again";
        if !mine.is_empty() {
            let id = self.bootloader_id();
            if own.contains(&id.to_ascii_lowercase()) {
                return None;
            }
            if *strict {
                return Some(RemovableGrub::Problem(format!(
                    "{name}: GRUB's ESP or the boot entries of the backed-up disks have {short}'s {} and another system's EFI/{id}, and the boot entries, or with none the ESP's file list, put EFI/{id} first: load would install {short}'s GRUB into EFI/{id}, so it doesn't guess (put a boot entry for {short}'s own directory first and restart from it, then dump and back up again; or, {way_out})",
                    list(&mine)
                )));
            }
            return Some(RemovableGrub::Problem(format!(
                "{name}: GRUB's ESP has {short}'s {} and another system's EFI/{id}, and the boot entries rank EFI/{id} first: load would install {short}'s GRUB into the other system's directory, so it doesn't guess (give {short} its own ESP, or make its entry first)",
                list(&mine)
            )));
        }
        if !others.is_empty() && *strict {
            return Some(RemovableGrub::Problem(format!(
                "{name}: GRUB's ESP or the boot entries of the backed-up disks have another system's GRUB ({}) and no directory of {short}'s ({}), so whether EFI/BOOT is {short}'s GRUB (its installer's grub-install --removable) can't be told: load won't install into the other system's directory or guess ({way_out})",
                list(&others),
                efi_dirs(&own, " or ")
            )));
        }
        if !others.is_empty() {
            return Some(RemovableGrub::Problem(format!(
                "{name}: GRUB's ESP has another system's GRUB ({}) and no directory of {short}'s ({}), so whether EFI/BOOT is {short}'s GRUB (its installer's grub-install --removable) can't be told: load won't install into the other system's directory or guess",
                list(&others),
                efi_dirs(&own, " or ")
            )));
        }
        self.removable_fallback(sys, &files)
    }

    /// The boot stage's GRUB for `removable_grub`: its problem, or
    /// grub-install --removable as the installer ran it (no NVRAM write
    /// either way), checked to have left the chroot's own loader at the
    /// fallback path, then grub.cfg remade.
    pub(crate) fn removable_grub_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let Some(sys) = self.removable_system() else {
            return out;
        };
        match self.removable_grub() {
            None => return out,
            Some(RemovableGrub::Problem(p)) => {
                self.problems.push(p);
                return out;
            }
            Some(RemovableGrub::Removable) => {}
        }
        let n = self.boot_names();
        let esp = self
            .layout
            .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
            .filter(|m| safe_target_subpath(m))
            .unwrap_or("/boot/efi")
            .to_string();
        self.notes.push(format!("{}: shim and GRUB at the removable path only ({}), as its installer's grub-install --removable put them; made there again the same way, with no EFI/{} directory and no NVRAM write", sys.name, n.fallback, sys.bootloader_id));
        out.push(
            Cmd::new(&[
                "chroot",
                t,
                "grub-install",
                &format!("--target={}", n.grub_efi_target),
                &format!("--efi-directory={esp}"),
                &format!("--bootloader-id={}", sys.bootloader_id),
                "--removable",
                "--no-nvram",
            ])
            .why(format!(
                "{}: shim and GRUB at the removable path only, as {} installs them",
                sys.name, sys.tool
            )),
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

    /// `removable_grub`'s last step, with no GRUB directory of anyone's on
    /// the ESP: without a fallback loader None (`Problem` for a `strict`
    /// row), `Removable` when it's SYS's own, else `Problem`.  FILES: GRUB's ESP's paths, in
    /// lower case.
    fn removable_fallback(&self, sys: &RemovableSystem, files: &[String]) -> Option<RemovableGrub> {
        let RemovableSystem { name, short, .. } = sys;
        let n = self.boot_names();
        // The fallback loader must be the system's own, as its installer's
        // grub-install --removable left it (the dump records each file's
        // size, and for an EFI binary the file elsewhere on the ESP it's a
        // byte copy of): GRUB's stub grub.cfg beside it on Debian's signed
        // path, and not a copy of another loader outside EFI/BOOT (Windows's bootmgfw.efi,
        // systemd-boot's systemd-bootx64.efi by bootctl), which
        // grub-install --removable would overwrite.
        let fallback = n.fallback.to_ascii_lowercase();
        if !files.contains(&fallback) {
            return sys.strict.then(|| {
                RemovableGrub::Problem(format!(
                    "{name}: the dump lists no {} on GRUB's ESP and no GRUB in {short}'s own directory ({}), so where {short}'s GRUB goes can't be told: load won't add a directory that the source doesn't have, or write into another system's (install GRUB again on the source, then dump and back up again)",
                    n.fallback,
                    efi_dirs(&self.removable_dirs(sys), " or ")
                ))
            });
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
            return Some(RemovableGrub::Problem(format!(
                "{name}: its ESP's fallback loader {} is a copy of {c}, another loader's, not {short}'s GRUB: grub-install --removable would overwrite it, so load doesn't guess",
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
            return Some(RemovableGrub::Problem(format!(
                "{name}: its ESP has {} but no EFI/BOOT/grub.cfg, the stub its installer's grub-install --removable writes beside it with grub-efi-{}-signed installed, so whether the fallback loader is {short}'s GRUB can't be told: grub-install --removable would overwrite it, so load doesn't guess",
                n.fallback, n.debian
            )));
        }
        Some(RemovableGrub::Removable)
    }
}
