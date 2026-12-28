//! Soplos Linux in load's boot stage (docs/design/soplos-support.md): it
//! follows what the dump worked out (`crate::boot::soplos`, `boot.soplos`),
//! its refusal too.
//!
//! dracut remakes each `/boot/initrd.img-K`.  systemd-boot and Limine read
//! theirs from a FAT, so those are renewed too: a copy of /boot's by a copy
//! of the new one, another in place.  GRUB is the general step's, in the
//! edition's own directory under EFI/ (`soplos_efi_dir`).  systemd-boot, and
//! Limine on UEFI, came back with the ESP; for BIOS, Limine's boot code is
//! written again (`LIMINE_BIOS`).  Soplos's own update-initramfs and
//! limine-update aren't run: the one would lose what load keeps of the
//! source's images, the other would put the rescue stick in Limine's menu.

use super::commands::{
    Builder, Cmd, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
    DRACUT_ONE_IMAGE_TAB, Loader, OptionalData, dir_has, efi_dir_of, efi_optional_data,
    safe_target_subpath,
};
use crate::boot::soplos::EDITIONS;
use crate::json::Value;

/// Limine's BIOS boot code: `sh -c LIMINE_BIOS sh FAT DISK [NUMBER]` in the
/// chroot, NUMBER the BIOS boot partition's on a GPT.  limine-bios.sys on the
/// FAT is made the package's first, as `limine-install` does: the boot code
/// loads it, and is the package's.
pub(crate) const LIMINE_BIOS: &str = "b=$(limine --print-datadir)/limine-bios.sys; s=$1/limine-bios.sys; \
[ -f \"$b\" ] && [ -f \"$s\" ] || { echo \"limine-bios.sys is missing: $b or $s\" >&2; exit 1; }; \
cmp -s \"$b\" \"$s\" || cp \"$b\" \"$s\" || exit; \
limine bios-install \"$2\" ${3:+\"$3\"}";

/// --removable for Limine: `sh -c LIMINE_REMOVABLE sh DIR EFI/BOOT`, both on
/// the mounted target.  Its loader reads the limine.conf beside itself; the
/// loader goes last, as it says that the copy is whole.
const LIMINE_REMOVABLE: &str = "[ -e \"$2/BOOTX64.EFI\" ] || \
{ mkdir -p \"$2\" && cp \"$1/limine.conf\" \"$2/limine.conf\" && cp \"$1/BOOTX64.EFI\" \"$2/BOOTX64.EFI\"; }";

/// One name in a path, and no option: a kernel's version, a folder's name.
fn one_name(n: &str) -> bool {
    !matches!(n, "" | "." | "..") && !n.starts_with('-') && !n.contains(['/', '\0'])
}

impl Builder<'_> {
    pub(super) fn is_soplos(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("soplos")
    }

    /// Why Soplos isn't restored: the dump's own refusal, in its words.
    pub(super) fn soplos_refused(&self) -> Option<String> {
        if !self.is_soplos() {
            return None;
        }
        match self.layout.v.at(&["boot", "soplos"]) {
            None | Some(Value::Null) => Some("Soplos Linux: the dump doesn't say which boot loader starts it and which initramfs images that one reads (no boot.soplos): dump again with this bko-holt".into()),
            Some(s) => s.get_str("refused").map(str::to_string),
        }
    }

    /// Soplos's directory under EFI/, by its installer: the edition's
    /// codename (`tyron`).  None for another system.
    pub(super) fn soplos_efi_dir(&self) -> Option<String> {
        let edition = self.layout.str_at(&["os", "version_codename"]);
        self.is_soplos().then(|| {
            edition
                .filter(|e| one_name(e))
                .unwrap_or("soplos")
                .to_string()
        })
    }

    /// Whether EFI/DIR is another Soplos's: another edition's, where this
    /// edition's own has a GRUB or shim.  Without one there, DIR can be this
    /// Soplos's from before a change of edition.
    pub(super) fn other_soplos_dir(&self, dir: &str) -> bool {
        let names = self.boot_names();
        self.soplos_efi_dir().is_some_and(|own| {
            let has = |f| dir_has(self.grub_esp_files(), &own, &format!("/{f}"));
            !own.eq_ignore_ascii_case(dir)
                && EDITIONS.iter().any(|e| e.eq_ignore_ascii_case(dir))
                && (has(names.grub) || has(names.shim))
        })
    }

    /// What the person restoring has to know of the target's processor and
    /// of Secure Boot.
    pub(super) fn soplos_notes(&mut self) {
        // The installer's kernels are built for a level of x86-64, v1 to v4.
        let kernels = self.layout.arr(&["boot", "kernels", "installed"]).iter();
        let levels = kernels
            .filter(|k| k.get_bool("modules_installed") == Some(true))
            .map(|k| {
                let v = k.get_str("version").unwrap_or_default();
                ["-v2", "-v3", "-v4"].into_iter().find(|l| v.ends_with(l))
            });
        // (With one that has no level, or none at all: nothing to say.)
        let levels: Option<Vec<&str>> = levels.collect();
        if let Some(least) = levels.and_then(|l| l.into_iter().min()) {
            self.notes.push(format!("Soplos Linux: every kernel is built for x86-64{least} or higher: the target's processor must have at least that level, or no kernel starts"));
        }
        if self.layout.uefi()
            && self.layout.str_at(&["boot", "loader", "name"]) == Some("grub")
            && self.layout.v.bool_at(&["firmware", "secure_boot"]) == Some(true)
            && self
                .layout
                .str_at(&["boot", "packages", "grub-efi-amd64-signed"])
                .is_none()
        {
            self.notes.push("Soplos Linux: the new GRUB is unsigned: turn Secure Boot off for the first start, and sign the boot files on Kernel Installer's Secure Boot page before turning it on again".into());
        }
    }

    /// Each image of `boot.soplos.images` made again, /boot's first, as the
    /// dump lists them.  On a FAT the mode and owner are the mount's.
    pub(super) fn soplos_images(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut remade: Vec<&str> = Vec::new();
        let layout = self.layout;
        for i in layout.arr(&["boot", "soplos", "images"]) {
            let k = i.get_str("version").unwrap_or_default();
            let path = i.get_str("path").unwrap_or_default();
            if !one_name(k) || !safe_target_subpath(path) {
                self.problems.push(format!("Soplos Linux: the dump's initramfs {path:?} of kernel {k:?} isn't a plain path and version: bko-holt load can't make it again"));
                continue;
            }
            if let Some(new) = i.get_str("copy_of").filter(|of| remade.contains(of)) {
                let (src, dst) = (format!("{t}{new}"), format!("{t}{path}"));
                out.push(Cmd::new(&["cp", &src, &dst]).why(format!(
                    "the remade {new} over its copy {path}, which the boot loader reads"
                )));
                out.push(Cmd::new(&["touch", "-r", &src, &dst]));
            } else if i.get_bool("modules") == Some(true) {
                let (plain, tab) = if i.get_bool("fat") == Some(true) {
                    (DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB)
                } else {
                    (DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB)
                };
                out.push(self.dracut_one(t, plain, tab, k, path).why(format!(
                    "kernel {k}'s initramfs {path}, with the restored image's modules and resume"
                )));
                remade.push(path);
            } else {
                self.notes.push(format!("Soplos Linux: kernel {k} has no modules in /lib/modules/{k}, so dracut can't remake its initramfs; the restored {path} stays"));
            }
        }
        out
    }

    /// Whether the loader is one that came back with the ESP: systemd-boot
    /// or Limine by UEFI, where GRUB is written again.
    pub(super) fn soplos_loader_kept(&self) -> bool {
        let name = self.layout.str_at(&["boot", "loader", "name"]);
        self.is_soplos() && self.layout.uefi() && matches!(name, Some("systemd-boot" | "limine"))
    }

    /// The name of that loader's file in EFI/OWN.  None: shim's or GRUB's.
    pub(super) fn soplos_loader_file(&self, own: &str) -> Option<&'static str> {
        let n = self.boot_names();
        let limine = self.layout.str_at(&["boot", "loader", "name"]) == Some("limine");
        match own {
            _ if !self.soplos_loader_kept() => None,
            _ if limine => Some(n.fallback_file),
            "systemd" => Some(n.systemd_boot),
            _ => None,
        }
    }

    /// The index in boot.esps of the ESP with that loader: its entry, its
    /// fallback copy and --removable's are for that one (`grub_esp`).
    pub(super) fn soplos_esp(&self) -> Option<usize> {
        if !self.soplos_loader_kept() {
            return None;
        }
        let limine = self.layout.str_at(&["boot", "soplos", "limine", "fat"]);
        let sd_boot = format!("/{}", self.boot_names().systemd_boot);
        let mut esps = self.layout.arr(&["boot", "esps"]).iter();
        esps.position(|e| match limine {
            Some(fat) => e.get_str("mounted_at") == Some(fat),
            None => dir_has(e.arr_at(&["contents", "files"]), "systemd", &sd_boot),
        })
    }

    /// The optional data with which EFI/OWN's shim starts systemd-boot, as
    /// Debian's systemd-boot.postinst writes it.  None: OWN's loader is no
    /// such shim.
    pub(super) fn soplos_shim_starts(&self, own: &str) -> Option<String> {
        let shim = self.soplos_loader_kept() && self.soplos_loader_file(own).is_none();
        shim.then(|| format!("\\EFI\\systemd\\{} \\0", self.boot_names().systemd_boot))
    }

    /// Whether the boot entry E, for FILE on the I'th of boot.esps, starts
    /// Soplos where that loader is kept.  COPIES, FILE or what it is a copy
    /// of in this system's folders, must have the loader's own file (a
    /// Limine with its limine.conf beside FILE), or shim's, told to start
    /// systemd-boot by E or, at the fallback path, by fbx64.efi: a GRUB from
    /// before a change of loader stops at its prompt.  None: such a shim
    /// without that, and with no GRUB beside it, starts nothing.
    pub(super) fn soplos_starts(
        &self,
        e: &Value,
        i: Option<usize>,
        file: &Value,
        copies: &[&Value],
    ) -> Option<bool> {
        if !self.soplos_loader_kept() {
            return Some(true);
        }
        let names = self.boot_names();
        let path = |f: &Value| f.get_str("path").unwrap_or_default().to_string();
        let is = |f: &Value, p: &str| path(f).eq_ignore_ascii_case(p);
        let esp = i.unwrap_or_default().to_string();
        let files = self
            .layout
            .arr(&["boot", "esps", &esp, "contents", "files"]);
        let at = path(file);
        let dir = at.rsplit_once('/').map_or("", |(d, _)| d);
        let beside = |n: &str| files.iter().any(|f| is(f, &format!("{dir}/{n}")));
        // Whether a copy is the file that NAME gives for its folder.
        let any = |name: &dyn Fn(&str) -> Option<&'static str>| {
            copies.iter().any(|f| {
                efi_dir_of(&path(f)).is_some_and(|d| {
                    name(&d.to_ascii_lowercase()).is_some_and(|n| is(f, &format!("EFI/{d}/{n}")))
                })
            })
        };
        let limine = self.layout.str_at(&["boot", "loader", "name"]) == Some("limine");
        let mut starts = any(&|d| self.soplos_loader_file(d)) && (!limine || beside("limine.conf"));
        if !limine && any(&|_| Some(names.shim)) {
            let told = efi_optional_data(e);
            let systemd = matches!(&told, Some(OptionalData::Text(t))
                if t.to_ascii_lowercase().contains(names.systemd_boot));
            starts = systemd || (efi_dir_of(&at).is_none() && beside("fbx64.efi"));
            if !starts && told.is_none() && !beside(names.grub) {
                return None;
            }
        }
        // (Another ESP's has the images of before.)
        Some(starts && i == self.soplos_esp())
    }

    /// What starts the restored Soplos, whose loader is in the directories
    /// OWNS under EFI/ (`Builder::put_own_first`): its own boot entry first
    /// where the source's first one would stop at another system's loader,
    /// as with GRUB.  Then said: that no entry made starts it, where another
    /// system's menu started the source; and a WARNING where nothing is
    /// known to start it, or where the first entry that starts anything is
    /// nobody's known (Arch's GRUB in EFI/GRUB) and may have lost its menu.
    fn soplos_start(&mut self, owns: &[String]) {
        let disks = &self.layout.disks;
        if disks
            .iter()
            .any(|d| d.used && self.names.mapping.target_of(&d.name).is_none())
        {
            return; // The plan is refused.
        }
        let fallback = self.boot_names().fallback;
        // (Neither loader's --removable writes over one that is there.)
        let mut esp = self.grub_esp_files().iter();
        let there = esp.any(|f| {
            f.get_str("path")
                .is_some_and(|p| p.eq_ignore_ascii_case(fallback))
        });
        // (Limine's goes to its FAT, which can be no ESP.)
        let written = self.opts.removable && !there && self.soplos_esp().is_some();
        let by_fallback = matches!(self.fallback_loader(owns, written), Some(Loader::Own));
        // (With --no-nvram, and nothing at the fallback path: the last WARNING.)
        if by_fallback || !self.opts.no_nvram {
            if let Some(said) = self.put_own_first(owns, written, true) {
                self.notes.push(said);
                return;
            }
        }
        let own = &owns[0];
        let fix = self.own_fix(own);
        let (entries, order) = (self.layout_entries(), self.boot_order());
        let made: Vec<(&str, Loader<'_>)> = order
            .iter()
            .filter(|_| !self.opts.no_nvram)
            .filter_map(|n| entries.iter().find(|e| e.get_str("number") == Some(n)))
            .filter_map(|e| Some((e.get_str("file")?, self.loader_of(e, owns, written)?)))
            .collect();
        if let Some((by, Loader::Unknown)) = made.first() {
            if let Some((why, _)) = self.menu_not_restored("", &Value::Null) {
                self.notes.push(format!(
                    "WARNING: Soplos Linux may not start by itself on the restored machine: the entry for {by} is the first in the source's boot order that starts anything, and what it starts isn't known; {why}: it can stop there with nothing to start. If it does, {fix}"
                ));
                return;
            }
        }
        let own_made = made.iter().any(|(_, l)| matches!(l, Loader::Own));
        let said = match made.first() {
            _ if own_made => return,
            Some((by, _)) => format!(
                "Soplos Linux: the source's boot order has no entry for EFI/{own}'s loader, and none is made: the first one that starts anything is for {by}, left as restored; to start Soplos by its own, {fix}"
            ),
            None if by_fallback => return,
            None => format!(
                "WARNING: Soplos Linux may not start by itself on the restored machine: no boot entry that starts EFI/{own}'s loader is made, and no copy of it that is known to start is at the ESP's fallback path ({fallback}). After the restore, {fix}"
            ),
        };
        self.notes.push(said);
    }

    /// systemd-boot's and Limine's part, after the images.
    pub(super) fn soplos_loader(&mut self, t: &str, loader: &str) -> Vec<Cmd> {
        if self.layout.uefi() {
            let loader = if loader == "limine" { "Limine" } else { loader };
            let made = if self.opts.no_nvram {
                "no boot entry is made (--no-nvram)"
            } else {
                "only the boot entries are made"
            };
            self.notes.push(format!(
                "Soplos Linux: {loader}, its menu and the kernels came back with the ESP; {made}"
            ));
        }
        if loader == "systemd-boot" {
            // Behind shim, shim starts it: Debian's puts that in EFI/soplos.
            // (A GRUB beside it is no matter: the entry says what it starts.)
            let shim = [Some("soplos".into()), self.soplos_efi_dir()];
            let shim = shim
                .into_iter()
                .flatten()
                .filter(|d| dir_has(self.grub_esp_files(), d, "/shimx64.efi"));
            let owns: Vec<String> = shim.chain(["systemd".into()]).collect();
            self.soplos_start(&owns);
            return self.store_removable("EFI/systemd/systemd-bootx64.efi");
        }
        let limine = self.layout.v.at(&["boot", "soplos", "limine"]);
        let at = |k| limine.and_then(|l| l.get_str(k));
        let paths = (at("fat"), at("name"));
        let (Some(fat), Some(name)) = (
            paths.0.filter(|f| safe_target_subpath(f)),
            paths.1.filter(|n| one_name(n)),
        ) else {
            self.problems.push(format!("Soplos Linux: the dump's folder of Limine isn't a plain path ({paths:?}): bko-holt load can't tell where Limine is"));
            return Vec::new();
        };
        if self.layout.uefi() {
            self.soplos_start(&[name.to_string()]);
            if !self.opts.removable {
                return Vec::new();
            }
            let efi = format!("{t}{fat}/EFI");
            return vec![
                Cmd::script(LIMINE_REMOVABLE, &[format!("{efi}/{name}"), format!("{efi}/BOOT")])
                    .why("--removable: Limine and its limine.conf at the fallback path too, unless a loader is there"),
            ];
        }
        // The target of the disk that FAT is on, never install.conf's DISK.
        let disk = at("disk").unwrap_or_default();
        let Some(target) = self.names.mapping.target_of(disk) else {
            self.problems.push(format!("Soplos Linux: no target for {disk:?}, the disk with Limine's BIOS boot code, so there is no disk to write that to"));
            return Vec::new();
        };
        let mut argv = ["chroot", t, "sh", "-c", LIMINE_BIOS, "sh", fat]
            .map(str::to_string)
            .to_vec();
        argv.push(format!("/dev/{target}"));
        argv.extend(
            limine
                .and_then(|l| l.get_u64("bios_part"))
                .map(|n| n.to_string()),
        );
        // DECISION(limine-bios-disk-name): the disk's name in Soplos's install.conf stays the
        // source's, with a note. Alternative: write the target's name there.
        // Default, not asked.
        let named = at("conf_disk").unwrap_or("none");
        self.notes.push(format!("Soplos Linux: /etc/limine-soplos/install.conf still names the source's disk ({named}), and a later upgrade of limine writes boot code to that name: on the restored system, run \"sudo limine-install\" once if its disk has another name"));
        vec![
            Cmd {
                argv,
                ..Cmd::default()
            }
            .why("Limine's BIOS boot code, on the disk that its files are on"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMINE_BIOS, LIMINE_REMOVABLE};
    use crate::load::commands::tests::fakes;
    use crate::testutil::TempDir;
    use std::path::Path;

    /// SCRIPT run by sh with ARGS, BIN's programs first: its exit status,
    /// stdout and stderr.
    fn sh(script: &str, bin: &str, args: &[&str]) -> (Option<i32>, String, String) {
        let o = std::process::Command::new("/bin/sh")
            .args(["-c", script, "sh"])
            .args(args)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (o.status.code(), text(o.stdout), text(o.stderr))
    }

    /// `LIMINE_BIOS` with a stand-in for limine: limine-bios.sys renewed only
    /// where it isn't the package's, then the boot code; nothing written
    /// with either file missing; and limine's failure is the script's.
    #[test]
    fn limine_bios_script() {
        let t = TempDir::new("limine-bios");
        let (data, fat) = (t.path().join("data"), t.path().join("my fat"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&fat).unwrap();
        let (new, sys) = (data.join("limine-bios.sys"), fat.join("limine-bios.sys"));
        let limine = |end: &str| {
            let body = format!(
                "[ \"$1\" = --print-datadir ] && {{ echo '{}'; exit; }}\nfor a; do printf '<%s>' \"$a\"; done; {end}",
                data.display()
            );
            fakes(t.path(), &[("limine", body)])
        };
        let (ok, fails) = (limine(""), limine("exit 3"));
        let at = fat.to_str().unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let mtime = |p: &Path| p.metadata().unwrap().modified().unwrap();
        std::fs::write(&new, "12.11.1").unwrap();
        for (was, args, said) in [
            (
                "12.11.1",
                &[at, "/dev/vda", "1"][..],
                "<bios-install></dev/vda><1>",
            ),
            ("12.11.1", &[at, "/dev/vda"], "<bios-install></dev/vda>"),
            (
                "12.9.0",
                &[at, "/dev/nvme0n1", "14"],
                "<bios-install></dev/nvme0n1><14>",
            ),
        ] {
            std::fs::write(&sys, was).unwrap();
            let f = std::fs::File::options().write(true).open(&sys).unwrap();
            f.set_modified(old).unwrap();
            assert_eq!(
                sh(LIMINE_BIOS, &ok, args),
                (Some(0), said.into(), String::new())
            );
            assert_eq!(std::fs::read_to_string(&sys).unwrap(), "12.11.1");
            assert_eq!(mtime(&sys) == old, was == "12.11.1");
        }
        let args = [at, "/dev/vda", "1"];
        assert_eq!(sh(LIMINE_BIOS, &fails, &args).0, Some(3));
        for gone in [&sys, &new] {
            std::fs::remove_file(gone).unwrap();
            let (code, out, err) = sh(LIMINE_BIOS, &ok, &args);
            assert_eq!((code, &*out), (Some(1), ""));
            assert!(err.starts_with("limine-bios.sys is missing: "), "{err}");
            std::fs::write(gone, "x").unwrap();
        }
    }

    /// `LIMINE_REMOVABLE`: both files, unless a loader is there.
    #[test]
    fn limine_removable_script() {
        let t = TempDir::new("limine-removable");
        let (own, boot) = (t.path().join("EFI/my os"), t.path().join("EFI/BOOT"));
        std::fs::create_dir_all(&own).unwrap();
        for (f, text) in [("BOOTX64.EFI", "limine"), ("limine.conf", "menu")] {
            std::fs::write(own.join(f), text).unwrap();
        }
        let args = [own.to_str().unwrap(), boot.to_str().unwrap()];
        let read = |f: &str| std::fs::read_to_string(boot.join(f)).unwrap_or_default();
        assert_eq!(sh(LIMINE_REMOVABLE, "/bin", &args).0, Some(0));
        assert_eq!(
            (&*read("BOOTX64.EFI"), &*read("limine.conf")),
            ("limine", "menu")
        );
        std::fs::write(boot.join("BOOTX64.EFI"), "another").unwrap();
        std::fs::remove_file(boot.join("limine.conf")).unwrap();
        assert_eq!(sh(LIMINE_REMOVABLE, "/bin", &args).0, Some(0));
        assert_eq!(
            (&*read("BOOTX64.EFI"), &*read("limine.conf")),
            ("another", "")
        );
    }
}
