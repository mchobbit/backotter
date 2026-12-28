//! Soplos Linux in the dump (docs/design/soplos-support.md): which of its
//! three boot loaders starts it (GRUB, systemd-boot or Limine), the initramfs
//! images load remakes, Limine's setup, and what load refuses, said at the
//! dump.  Its EFI directory is the edition's codename (`EFI/tyron`), which
//! `detect_loader` doesn't know, and its Limine is
//! `EFI/CODENAME/BOOTX64.EFI`, with nothing of Limine in the path.  Worked
//! out from the finished report; only on Soplos, so no other dump changes.

use super::{gentoo_bls, started_file, systemd_boot_json};
use crate::json::{Obj, Value};
use crate::parttable::BIOS_BOOT;
use crate::sys::Sys;

/// Where `limine-install` (package limine-soplos) keeps how it set Limine up.
const INSTALL_CONF: &str = "/etc/limine-soplos/install.conf";
/// Kernel Installer's mark that limine.conf has file hashes.
const ENROLLED: &str = "/etc/soplos-kernel-installer/limine-enrolled";
const SD_BOOT: &str = "efi/systemd/systemd-bootx64.efi";
const FALLBACK: &str = "efi/boot/bootx64.efi";
/// The editions' codenames.
pub(crate) const EDITIONS: [&str; 4] = ["tyron", "tyson", "boro", "sway"];
/// Less free than this on a FAT with images: dump warns (our judgement).
const FAT_FREE: u64 = 64 << 20;

/// An initramfs: its kernel's version and its path.
type Image = (String, String);

/// The finished report, and what is asked of it more than once.
struct Report<'a> {
    sys: &'a Sys,
    out: &'a Value,
    uefi: bool,
    /// The folders on the ESP that Soplos's GRUB and shim are in: the
    /// edition's codename, and `soplos`, which a `grub-install` without an id
    /// makes.
    own: [String; 2],
}

/// `boot.soplos` in OUT, the finished report of a Soplos, and `boot.loader`
/// where the files and the last start say another than it has.
pub(crate) fn settle(sys: &Sys, out: &mut Value) {
    if out.str_at(&["os", "id"]) != Some("soplos") {
        return;
    }
    let edition = out.str_at(&["os", "version_codename"]).unwrap_or("soplos");
    let r = Report {
        sys,
        out,
        uefi: out.str_at(&["boot", "loader", "firmware"]) == Some("uefi"),
        own: [edition.to_ascii_lowercase(), "soplos".into()],
    };
    let limine = r.limine();
    let found = r.loaders_found(limine.is_ok());
    let start = r.last_start(limine.as_ref().ok().and_then(|l| l.get_str("name")));
    let today = out.str_at(&["boot", "loader", "name"]).unwrap_or("unknown");
    let limine_said =
        start == Some("limine") || sys.exists(INSTALL_CONF) || (!r.uefi && r.limine_left());
    let loader = match (&found[..], start) {
        ([], _) if limine_said => Some("limine"),
        // Only a package says GRUB here, as no MBR has it.
        ([], _) if !r.uefi && today == "grub" => Some("unknown"),
        ([], _) => Some(today),
        (_, Some(l)) if found.contains(&l) => Some(l),
        ([one], None) => Some(*one),
        _ => None,
    };
    let mut boot = r.images_in("/boot");
    // (A kept older one is no kernel's: `kernels_json`.)
    boot.retain(|(k, _)| k.strip_suffix(".old").is_none());
    let (fat, place) = match (loader, &limine) {
        (Some("limine"), Ok(l)) => {
            let at = |k| l.get_str(k).unwrap_or_default();
            let dir = format!("{}/{}", at("fat"), at("name"));
            (r.images_in(&dir), format!("{dir}/initrd.img-K"))
        }
        (Some("systemd-boot"), _) => r.sd_boot_images(),
        _ => (Vec::new(), "/boot/initrd.img-K".into()),
    };
    let read = if loader == Some("grub") { &boot } else { &fat };
    let refused = match loader {
        None => Some(r.uncertain(&found)),
        Some(l) => r.refusal(l, &limine, read, &place).err(),
    }
    .map(|why| format!("Soplos Linux: {why}"));
    match &refused {
        Some(why) => sys.warn_refused(why.as_str(), None),
        None => r.warn_little_room(&fat),
    }
    let images: Vec<Value> = boot
        .iter()
        .map(|i| (i, None))
        .chain(fat.iter().map(|i| {
            let of = format!("/boot/initrd.img-{}", i.0);
            (
                i,
                Some(of).filter(|of| sys.same_bytes(&i.1, of) == Some(true)),
            )
        }))
        .map(|((k, p), copy_of)| {
            Obj::new()
                .set("version", k.as_str())
                .set("path", p.as_str())
                .set("fat", r.fat_at(p).is_some())
                .set("modules", r.has_modules(k))
                .set("copy_of", copy_of)
                .build()
        })
        .collect();
    let named = loader.filter(|l| *l != today).map(|l| r.loader(l));
    let soplos = Obj::new()
        .set("refused", refused)
        .set("images", images)
        .set("limine", limine.ok().filter(|_| loader == Some("limine")))
        .build();
    if let Some(b) = out.get_mut("boot") {
        if let Some(l) = named {
            b.put("loader", l);
        }
        b.put("soplos", soplos);
    }
}

/// A loader's name in a message.
fn label(loader: &str) -> &str {
    match loader {
        "grub" => "GRUB",
        "limine" => "Limine",
        l => l,
    }
}

/// A file on an ESP, as the report or NVRAM has it: `efi/tyron/grubx64.efi`.
fn plain(file: &str) -> String {
    file.replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

impl<'a> Report<'a> {
    fn has(&self, package: &str) -> bool {
        self.out.str_at(&["boot", "packages", package]).is_some()
    }

    /// PACKAGE isn't installed, and the package list was read.
    fn lacks(&self, package: &str) -> bool {
        self.out.at(&["boot", "packages_error"]).is_none() && !self.has(package)
    }

    /// (By kernel/, as load's general dracut step: a removed kernel can leave
    /// its directory with only depmod's indexes or DKMS's modules.)
    fn has_modules(&self, k: &str) -> bool {
        ["/lib", "/usr/lib"]
            .iter()
            .any(|d| self.sys.is_dir(&format!("{d}/modules/{k}/kernel")))
    }

    /// The FAT that PATH is on, by the mount that holds it: the deepest one,
    /// and of two at one place the later.
    fn fat_at(&self, path: &str) -> Option<&'a Value> {
        let below = |m: &Value| {
            let t = m.get_str("target")?.trim_end_matches('/');
            let rest = path.strip_prefix(t)?;
            (rest.is_empty() || rest.starts_with('/')).then_some(t.len())
        };
        let mounts = self.out.arr_at(&["storage", "mounts"]).iter();
        let (_, m) = mounts
            .filter_map(|m| Some((below(m)?, m)))
            .max_by_key(|(n, _)| *n)?;
        (m.get_str("fstype") == Some("vfat")).then_some(m)
    }

    /// The mounted ESPs' files: the ESP, the file and what it is a copy of.
    fn esp_files(&self) -> impl Iterator<Item = (&'a Value, String, Option<String>)> {
        let esps = self.out.arr_at(&["boot", "esps"]).iter();
        esps.filter(|e| e.get_str("mounted_at").is_some())
            .flat_map(|e| {
                let files = e.arr_at(&["contents", "files"]).iter();
                files.filter_map(move |f| {
                    Some((
                        e,
                        plain(f.get_str("path")?),
                        f.get_str("same_as").map(plain),
                    ))
                })
            })
    }

    fn on_esp(&self, file: &str) -> bool {
        self.esp_files().any(|(_, f, _)| f == file)
    }

    fn in_own_folder(&self, file: &str) -> bool {
        self.uefi
            && self
                .own
                .iter()
                .any(|d| self.on_esp(&format!("efi/{d}/{file}")))
    }

    /// The loaders whose files are there as Soplos has them.  LIMINE: as
    /// `limine-install` sets it up.
    fn loaders_found(&self, limine: bool) -> Vec<&'static str> {
        let disks = self.out.arr_at(&["storage", "disks"]);
        let code = |kind| {
            let mut kinds = disks.iter().map(|d| d.str_at(&["boot_code", "kind"]));
            !self.uefi && kinds.any(|k| k == Some(kind))
        };
        let grub = code("grub2") || self.in_own_folder("grubx64.efi");
        // One that isn't, by BIOS: with boot code that can be its own, a
        // GRUB on another disk isn't sure to be what starts Soplos.
        let limine = limine || (self.limine_left() && code("unknown"));
        let sd_boot = self.uefi && self.on_esp(SD_BOOT) && !self.lacks("systemd-boot");
        let all = [
            (grub, "grub"),
            (sd_boot, "systemd-boot"),
            (limine, "limine"),
        ];
        let mut found: Vec<&str> = all
            .into_iter()
            .filter_map(|(there, l)| there.then_some(l))
            .collect();
        // A GRUB in another edition's folder is this Soplos's from before a
        // change of edition, or another Soplos's.  Alone, `detect_loader`
        // says; beside another loader it isn't certain, unless the start says.
        let other = |d: &&str| self.uefi && self.on_esp(&format!("efi/{d}/grubx64.efi"));
        if !grub && !found.is_empty() && EDITIONS.iter().any(other) {
            found.insert(0, "grub");
        }
        found
    }

    /// What is left of a Limine that is no longer used, or not set up well.
    fn limine_left(&self) -> bool {
        self.sys.exists(INSTALL_CONF) || self.has("limine")
    }

    /// The loader that the last start says (UEFI): `LoaderInfo`'s, else the
    /// started file's.  None where the file is in another system's folder:
    /// that one's menu started Soplos.  LIMINE: Limine's folder.
    fn last_start(&self, limine: Option<&str>) -> Option<&'static str> {
        let efi = self.out.at(&["boot", "efi"]).filter(|_| self.uefi)?;
        let esps = self.out.arr_at(&["boot", "esps"]).iter();
        let mounted = esps.filter(|e| e.get_str("mounted_at").is_some());
        let devs: Vec<String> = mounted
            .filter_map(|e| e.get_str("device").map(str::to_string))
            .collect();
        // Of the fallback, what it is a copy of says which loader it is.
        let file = started_file(self.sys, efi, &devs)
            .map(|f| plain(&f))
            .filter(|f| f != FALLBACK)
            .or_else(|| self.esp_files().find(|(_, f, _)| f == FALLBACK)?.2);
        if let Some(f) = &file {
            let folder = f.strip_prefix("efi/").and_then(|r| r.split_once('/'))?.0;
            let own = self
                .own
                .iter()
                .map(String::as_str)
                .chain(["systemd", "boot"]);
            if !own.chain(limine).any(|d| d.eq_ignore_ascii_case(folder)) {
                return None;
            }
        }
        // (In a source the stick opened, it is the stick's.)
        let info = efi
            .str_at(&["loader_interface", "loader_info"])
            .filter(|_| !self.sys.offline_source());
        for l in ["grub", "systemd-boot", "limine"] {
            if info.is_some_and(|i| i.starts_with(label(l))) {
                return Some(l);
            }
        }
        let (folder, name) = file.as_deref()?.rsplit_once('/')?;
        match name {
            "grubx64.efi" => Some("grub"),
            "bootx64.efi" => Some("limine"),
            "shimx64.efi" if self.on_esp(&format!("{folder}/grubx64.efi")) => Some("grub"),
            // Debian's systemd-boot puts shim there without a GRUB.
            "systemd-bootx64.efi" | "shimx64.efi" => Some("systemd-boot"),
            _ => None,
        }
    }

    /// `boot.loader`, as it is but for the loader, which is NAME.
    fn loader(&self, name: &str) -> Value {
        let mut l = self
            .out
            .at(&["boot", "loader"])
            .cloned()
            .unwrap_or(Value::Null);
        let arch = crate::arch::names_of(self.sys);
        let packages = match name {
            "grub" if self.uefi => arch.grub_efi_packages,
            "grub" => arch.grub_bios_packages,
            "systemd-boot" => &["systemd-boot"],
            "limine" => &["limine"],
            _ => &[],
        };
        let shim = name != "limine" && self.in_own_folder("shimx64.efi");
        l.put("name", name);
        l.put("via_shim", shim);
        l.put("package", packages.iter().copied().find(|p| self.has(p)));
        if let Value::Obj(o) = &mut l {
            o.retain(|(k, _)| shim || k != "shim_package");
        }
        if let Some(Value::Arr(e)) = l.get_mut("evidence") {
            e.push(
                format!(
                    "Soplos: by its own files and the last start, {}",
                    label(name)
                )
                .into(),
            );
        }
        l
    }

    /// Limine as install.conf and the files have it (`boot.soplos.limine`),
    /// or why it isn't as `limine-install` sets it up.
    fn limine(&self) -> Result<Value, String> {
        let text = self.sys.read(INSTALL_CONF);
        let text = text.ok_or_else(|| format!("{INSTALL_CONF} is missing or can't be read"))?;
        let name = |v: &str| !matches!(v, "" | "." | "..") && !v.contains('/');
        let path = |v: &str| v.strip_prefix('/').is_some_and(|p| p.split('/').all(name));
        let need = |k: &str, ok: &dyn Fn(&str) -> bool| {
            let v = conf_value(&text, k).filter(|v| ok(v));
            v.ok_or_else(|| format!("{INSTALL_CONF} has no {k} that bko-holt can read"))
        };
        if (need("FIRMWARE", &name)? == "uefi") != self.uefi {
            return Err(format!(
                "{INSTALL_CONF} is for the other firmware (UEFI or BIOS)"
            ));
        }
        let (fat, folder) = (need("FAT_DIR", &path)?, need("NAME", &name)?);
        let (dir, loader) = if self.uefi {
            let file = need("EFI_FILE", &name)?;
            if file != "BOOTX64.EFI" {
                return Err(format!(
                    "its EFI_FILE is {file}, not 64-bit x86's BOOTX64.EFI"
                ));
            }
            (format!("{fat}/EFI/{folder}"), file)
        } else {
            (fat.to_string(), "limine-bios.sys")
        };
        if self.fat_at(fat).and_then(|m| m.get_str("target")) != Some(fat) {
            return Err(format!("no FAT is mounted at {fat}"));
        }
        let conf = format!("{dir}/limine.conf");
        for f in [&format!("{dir}/{loader}"), &conf] {
            if !self.sys.is_file(f) {
                return Err(format!("{f} is missing"));
            }
        }
        if self.lacks("limine") {
            return Err("the package limine isn't installed".into());
        }
        let (disk, bios_part) = if self.uefi {
            (None, None)
        } else {
            self.bios_disk(fat)?
        };
        Ok(Obj::new()
            .set("fat", fat)
            .set("name", folder)
            .set("conf", conf)
            .set("disk", disk)
            .set("bios_part", bios_part)
            .set("conf_disk", conf_value(&text, "DISK").filter(|v| path(v)))
            .build())
    }

    /// The disk with Limine's BIOS boot code, and its BIOS boot partition's
    /// number (GPT): the disk that FAT is on, as install.conf's DISK can be
    /// out of date.
    fn bios_disk(&self, fat: &str) -> Result<(Option<&'a str>, Option<u64>), String> {
        let on = |p: &Value| {
            p.arr_at(&["mounted_at"])
                .iter()
                .any(|m| m.as_str() == Some(fat))
        };
        let parts = |d: &'a Value| d.arr_at(&["partitions"]).iter();
        let mut disks = self.out.arr_at(&["storage", "disks"]).iter();
        let disk = disks.find(|d| parts(d).any(on));
        let disk = disk.ok_or_else(|| format!("{fat} isn't on a partition of a disk"))?;
        let dev = disk.get_str("name").unwrap_or_default();
        let bios = parts(disk).find(|p| p.get_str("type") == Some(BIOS_BOOT));
        let bios = bios.and_then(|p| p.get_u64("number"));
        if bios.is_none() && disk.str_at(&["partition_table", "type"]) == Some("gpt") {
            return Err(format!("{dev} has a GPT without a BIOS boot partition"));
        }
        if disk.str_at(&["boot_code", "kind"]) != Some("unknown") {
            return Err(format!("the MBR of {dev} doesn't have Limine's boot code"));
        }
        Ok((Some(dev), bios))
    }

    /// DIR's own `initrd.img-K` files.
    fn images_in(&self, dir: &str) -> Vec<Image> {
        let files = self.sys.list(dir).into_iter();
        files
            .filter_map(|f| Some((f.strip_prefix("initrd.img-")?.into(), format!("{dir}/{f}"))))
            .filter(|(_, p)| self.sys.is_file(p))
            .collect()
    }

    /// The images that systemd-boot's entries of this system name, and where
    /// they are looked for: kernel-install's, under the entry token, else the
    /// machine ID, on the ESP with systemd-boot and on a FAT /boot (which it
    /// reads both).
    fn sd_boot_images(&self) -> (Vec<Image>, String) {
        let mut ids = gentoo_bls::ENTRY_TOKEN.iter().chain(&["/etc/machine-id"]);
        let token = ids.find_map(|p| self.sys.read_trim(p)).unwrap_or_default();
        let esp = self.esp_files().find(|(_, f, _)| f == SD_BOOT);
        let esp = esp
            .and_then(|(e, ..)| e.get_str("mounted_at"))
            .unwrap_or("/boot");
        let boot = Some("/boot").filter(|b| *b != esp && self.fat_at(b).is_some());
        let (mut images, mut place): (Vec<Image>, _) = (Vec::new(), esp);
        for at in [esp].into_iter().chain(boot) {
            let sd = systemd_boot_json(self.sys, at).unwrap_or(Value::Null);
            let bls = gentoo_bls::bls_json(self.sys, at, &sd).unwrap_or(Value::Null);
            let kernels = bls.arr_at(&["kernels"]).iter();
            for k in kernels.filter(|k| k.get_str("token") == Some(&token)) {
                place = at;
                // (An entry whose image isn't there has no size for it.)
                let there = k.get_u64("initrd_bytes").is_some();
                if let (true, Some(v), Some(i)) = (there, k.get_str("version"), k.get_str("initrd"))
                {
                    let image = (v.into(), format!("{at}{i}"));
                    if !images.contains(&image) {
                        images.push(image);
                    }
                }
            }
        }
        (images, format!("{place}/{token}/K/"))
    }

    /// The refusal where the files and the last start don't agree on one of
    /// FOUND (the spec's row 2).
    fn uncertain(&self, found: &[&str]) -> String {
        let names: Vec<&str> = found.iter().map(|l| label(l)).collect();
        let why = self.out.arr_at(&["boot", "loader", "evidence"]).iter();
        let why: Vec<&str> = why.filter_map(Value::as_str).collect();
        format!(
            "it has the files of {}, and it isn't certain which of them starts it ({}): bko-holt load refuses this layout; start Soplos by its own boot entry, or remove the loader that isn't used, then dump and back up again",
            names.join(" and "),
            why.join("; ")
        )
    }

    /// The first of what load refuses with LOADER (the spec's rows 1 and 3 to
    /// 8), in words.  IMAGES: those at PLACE, where the loader reads them.
    fn refusal(
        &self,
        loader: &str,
        limine: &Result<Value, String>,
        images: &[Image],
        place: &str,
    ) -> Result<(), String> {
        let (package, firmware) = if self.uefi {
            ("grub-efi-amd64-bin", "UEFI")
        } else {
            ("grub-pc-bin", "BIOS")
        };
        let cryptodisk = ["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"];
        match (loader, limine) {
            ("grub", _) if self.lacks(package) => return Err(format!("a GRUB was found, but {package} isn't installed, so load couldn't install GRUB again: it refuses this layout; if another system's menu started Soplos, start it by its own boot entry, then dump and back up again")),
            ("grub", _) if self.out.str_at(&cryptodisk) == Some("y") => return Err("GRUB opens the encryption itself (GRUB_ENABLE_CRYPTODISK=y), which bko-holt load hasn't been tested with on Soplos: it refuses this layout".into()),
            ("limine", Err(reason)) => return Err(format!("Limine is the boot loader, but {reason}: bko-holt load refuses this layout; run \"sudo limine-install\", then dump and back up again")),
            ("limine", Ok(l)) if self.hashed(l) => return Err("Limine's files carry hashes (Kernel Installer's Secure Boot hardening), and the initramfs that load remakes would not match them: bko-holt load refuses this layout; turn the hardening off in Kernel Installer, then dump and back up again, and turn it on again after a restore".into()),
            ("grub" | "systemd-boot" | "limine", _) => {}
            _ => return Err(format!("its boot loader is {loader} ({firmware}), and bko-holt load restores Soplos only with GRUB, systemd-boot or Limine: it refuses this layout")),
        }
        match self.out.str_at(&["boot", "initramfs", "generator"]) {
            Some("dracut") if images.iter().any(|(k, _)| self.has_modules(k)) => Ok(()),
            Some("dracut") => Err(format!(
                "no kernel in /lib/modules has an initramfs at {place}: bko-holt load refuses this layout; run \"sudo update-initramfs -u -k all\" (Limine: then \"sudo limine-update\"), then dump and back up again"
            )),
            // GRUB reads /boot's image, which load's general step remakes.
            _ if loader == "grub" => Ok(()),
            other => Err(format!(
                "the initramfs generator is {}, and with {} bko-holt load remakes only dracut's: it refuses this layout",
                other.unwrap_or("not found"),
                label(loader)
            )),
        }
    }

    /// Whether Limine checks its files by hash: Kernel Installer's mark, or a
    /// path in limine.conf that ends in one (`path#HASH`).
    fn hashed(&self, limine: &Value) -> bool {
        let conf = limine.get_str("conf").and_then(|p| self.sys.read(p));
        let hash = |h: &str| h.len() >= 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
        self.sys.exists(ENROLLED)
            || conf.is_some_and(|t| {
                t.lines()
                    .any(|l| l.trim_end().rsplit_once('#').is_some_and(|(_, h)| hash(h)))
            })
    }

    /// A warning for a FAT with little room, where load remakes IMAGES.
    fn warn_little_room(&self, images: &[Image]) {
        let Some(m) = images.first().and_then(|(_, p)| self.fat_at(p)) else {
            return;
        };
        if let Some(free) = m.get_u64("available_bytes").filter(|n| *n < FAT_FREE) {
            self.sys.warn(format!(
                "Soplos Linux: {} has only {} MiB free, and bko-holt load remakes the initramfs images there, which can come out larger: if one doesn't fit, the restore's boot stage stops with a message; free some space there, then dump and back up again",
                m.get_str("target").unwrap_or_default(),
                free >> 20
            ));
        }
    }
}

/// KEY's value in install.conf's TEXT: the last line's, which the shell that
/// sources it would have.  None with no such line, or a value of other
/// characters than letters, digits and `/._-` (a quoted one); `''` is empty.
fn conf_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = text.lines().rev();
    let v = lines.find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))?;
    let v = if v == "''" { "" } else { v };
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._-".contains(&b);
    v.bytes().all(plain).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::conf_value;

    /// install.conf's values: only plain ones, the last line's.
    #[test]
    fn install_conf_plain_values_only() {
        let t = "# limine-install\nFIRMWARE=bios\nFIRMWARE=uefi\nFAT_DIR=/boot/efi\nEFI_FILE=BOOTIA32.EFI\nDISK=''\nEMPTY=\nNAME='my os'\nQ=\"tyron\"\nRUN=$(id)\nUP=/boot/../efi\n";
        for (key, want) in [
            ("FIRMWARE", Some("uefi")),
            ("FAT_DIR", Some("/boot/efi")),
            ("EFI_FILE", Some("BOOTIA32.EFI")),
            ("DISK", Some("")),
            ("EMPTY", Some("")),
            // Plain, but no safe path: `limine` refuses it.
            ("UP", Some("/boot/../efi")),
            ("NAME", None),
            ("Q", None),
            ("RUN", None),
            ("FAT", None),
        ] {
            assert_eq!(conf_value(t, key), want, "{key}");
        }
    }
}
