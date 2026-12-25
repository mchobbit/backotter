//! Qubes OS in load's boot stage (docs/design/qubes.md, "The design"):
//! GRUB 2 on UEFI without shim, booting Xen and dom0 through `20_linux_xen`.
//! GRUB's EFI image (\EFI\qubes\grubx64.efi, and the fallback
//! EFI/BOOT/BOOTX64.EFI) comes back with the ESP; only grub.cfg is remade,
//! by grub2-mkconfig in the chroot, with /etc/default/grub's
//! `GRUB_CMDLINE_XEN_DEFAULT` and `GRUB_CMDLINE_LINUX` as restored (the LUKS
//! UUID that rd.luks.uuid= names is kept by load, so nothing is rewritten);
//! dracut remakes the initramfs (the generic step); the "Qubes OS" NVRAM
//! entry is made when the source's NVRAM had none.

use super::commands::{Builder, Cmd, efi_dedupe};
use super::layout::mounts_btrfs;
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The loader Qubes's installer puts on the ESP, and its NVRAM entry's name.
pub const LOADER: &str = "EFI/qubes/grubx64.efi";
pub const ENTRY: &str = "Qubes OS";

/// The Qubes releases load restores: 4.3 and later.
fn supported_version(v: &str) -> bool {
    let mut it = v.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    let (a, b) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
    (a, b) >= (4, 3)
}

impl Builder<'_> {
    pub(crate) fn is_qubes(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some(crate::qubes::OS_ID)
    }

    /// What load refuses on a Qubes source, whatever the stage: a release
    /// before 4.3, Qubes's btrfs layout (its root on btrfs, or a
    /// file-reflink pool), and a pool qubes.xml names that the dump's LVM
    /// doesn't have.
    pub(crate) fn qubes_problems(&mut self) {
        if !self.is_qubes() {
            return;
        }
        let ver = self
            .layout
            .str_at(&["os", "version_id"])
            .unwrap_or("")
            .to_string();
        if !supported_version(&ver) {
            self.problems.push(format!(
                "Qubes OS {ver}: bko-holt load restores Qubes OS 4.3 and later only"
            ));
        }
        if !self.layout.uefi() {
            self.problems.push("Qubes OS booting by BIOS: bko-holt load restores only a Qubes OS that boots by UEFI (GRUB 2, without shim); nothing here would make this one boot".into());
        }
        let root_btrfs = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .any(|e| s(e, "file").as_deref() == Some("/") && mounts_btrfs(&self.layout.v, e));
        let pools = self.layout.arr(&["storage", "qubes", "pools"]).to_vec();
        if root_btrfs
            || pools
                .iter()
                .any(|p| s(p, "driver").as_deref() == Some("file-reflink"))
        {
            self.problems.push("Qubes OS on btrfs (the installer's btrfs layout, a file-reflink pool) isn't supported by bko-holt load; only its default LVM thin layout is".into());
        }
        let vgs = self
            .layout
            .arr(&["storage", "lvm", "volume_groups"])
            .to_vec();
        for p in pools
            .iter()
            .filter(|p| s(p, "driver").as_deref() == Some("lvm_thin"))
        {
            let (vg, tp) = (
                s(p, "volume_group").unwrap_or_default(),
                s(p, "thin_pool").unwrap_or_default(),
            );
            let has = vgs.iter().any(|g| {
                s(g, "name").as_deref() == Some(vg.as_str())
                    && g.get("logical_volumes")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .any(|l| {
                            s(l, "name").as_deref() == Some(tp.as_str())
                                && l.at(&["segments", "0", "type"]).and_then(Value::as_str)
                                    == Some("thin-pool")
                        })
            });
            if !has {
                self.problems.push(format!("Qubes OS: qubes.xml's pool {} is the thin pool {vg}/{tp}, which isn't in the dump", s(p, "name").unwrap_or_default()));
            }
        }
    }

    /// Whether the source boots through shim.  `via_shim` may be the dumping
    /// machine's word (a dump made offline, in a rescue system whose own
    /// firmware has MOK variables), so the files of the ESPs decide, as the
    /// dump lists them; without a list, VIA_SHIM does.
    fn qubes_shim(&self, via_shim: bool) -> bool {
        let files: Vec<String> = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .filter_map(|e| e.at(&["contents", "files"]).and_then(Value::as_array))
            .flatten()
            .filter_map(|f| s(f, "path"))
            .collect();
        if files.is_empty() {
            return via_shim;
        }
        files.iter().any(|p| {
            let n = p.rsplit('/').next().unwrap_or(p).to_ascii_lowercase();
            // shim, MokManager and the fallback that comes with them.
            n.strip_suffix(".efi").is_some_and(|n| {
                n.starts_with("shim")
                    || n == "mokmanager"
                    || ["mm", "fb"].iter().any(|x| {
                        n.strip_prefix(x)
                            .is_some_and(|a| matches!(a, "x64" | "ia32" | "aa64"))
                    })
            })
        })
    }

    /// The boot stage's Qubes arm (UEFI GRUB 2, no shim): grub.cfg remade
    /// with `20_linux_xen` and checked for its Xen entries.
    pub(crate) fn qubes_boot_cmds(&mut self, t: &str, via_shim: bool) -> Vec<Cmd> {
        let mut out = Vec::new();
        if self.qubes_shim(via_shim) {
            self.problems.push("Qubes OS through shim (Secure Boot): Qubes boots GRUB without shim, with Secure Boot off; bko-holt load doesn't support another setup".into());
            return out;
        }
        let xen = self.layout.v.at(&["boot", "xen"]);
        let Some(xen) = xen.filter(|x| !x.is_null()).cloned() else {
            self.problems.push("Qubes OS: the dump has no boot.xen (no /boot/xen-*.gz was found), so there is no hypervisor for GRUB to boot".into());
            return out;
        };
        if xen.get("grub_d_20_linux_xen").and_then(Value::as_bool) == Some(false) {
            self.problems.push("Qubes OS: /etc/grub.d/20_linux_xen isn't installed, so grub2-mkconfig would make a menu without Xen".into());
        }
        // rd.luks.uuid= names a LUKS container load makes with its UUID
        // kept; one that names none here would stop dom0's boot.
        let luks: Vec<String> = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter_map(|d| {
                d.at(&["dm", "luks_uuid"])
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase)
            })
            .collect();
        for w in s(&xen, "cmdline_linux")
            .unwrap_or_default()
            .split_whitespace()
        {
            if let Some(u) = w.strip_prefix("rd.luks.uuid=") {
                let u = u.trim_start_matches("luks-").to_ascii_lowercase();
                if !luks.contains(&u) {
                    self.problems.push(format!("Qubes OS: GRUB_CMDLINE_LINUX's rd.luks.uuid={u} names no LUKS container of the layout, so dom0's initramfs wouldn't unlock its disk"));
                }
            }
        }
        let cfg = s(&xen, "grub_cfg").unwrap_or_else(|| "/boot/grub2/grub.cfg".into());
        self.notes.push(format!(
            "Qubes OS: GRUB 2 without shim (Secure Boot off): {LOADER} and EFI/BOOT/BOOTX64.EFI are the restored ESP's; only {cfg} is remade, by grub2-mkconfig with 20_linux_xen (Xen {}); GRUB_CMDLINE_XEN_DEFAULT and GRUB_CMDLINE_LINUX stay as restored (rd.luks.uuid= names the LUKS UUID, which load keeps)",
            s(&xen, "version").unwrap_or_else(|| "?".into())
        ));
        let (off, on) = os_prober_off(t, false);
        let lang = match self.layout.str_at(&["boot", "grub", "grub_cfg", "lang"]) {
            Some(l) if !l.is_empty() => format!("LANG={l}.UTF-8"),
            _ => "LANG=C".to_string(),
        };
        out.push(
            Cmd::new(&["sh", "-c", &off])
                .why("os-prober off: it would list the rescue system's disks"),
        );
        out.push(Cmd::new(&[
            "chroot",
            t,
            "env",
            &lang,
            "grub2-mkconfig",
            "-o",
            &cfg,
        ]));
        out.push(Cmd::new(&["sh", "-c", &on]));
        out.push(
            Cmd::new(&["sh", "-c", &xen_check(t, &cfg)]).why("Qubes OS: the remade menu boots Xen"),
        );
        out
    }

    /// The "Qubes OS" boot entry for \EFI\qubes\grubx64.efi, when the
    /// source's NVRAM had none for it on the layout's disks (a dump taken
    /// where the NVRAM isn't the source's).  Made last, so it comes first.
    pub(crate) fn qubes_entry(&mut self) -> Vec<Cmd> {
        let loader = format!("\\{}", LOADER.replace('/', "\\"));
        let order: Vec<String> = self
            .layout
            .v
            .at(&["boot", "efi", "boot_order"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let on_layout = |part: &str| {
            self.layout
                .disks
                .iter()
                .any(|d| d.parts.iter().any(|p| p.name == part))
        };
        let made = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .any(|e| {
                s(e, "number").is_some_and(|n| order.contains(&n))
                    && s(e, "file").is_some_and(|f| {
                        f.replace('/', "\\")
                            .trim_start_matches('\\')
                            .eq_ignore_ascii_case(&loader[1..])
                    })
                    && e.at(&["partition", "device"])
                        .and_then(Value::as_str)
                        .is_some_and(on_layout)
            });
        if made {
            return Vec::new();
        }
        let holds = |esp: &Value| {
            esp.at(&["contents", "files"])
                .and_then(Value::as_array)
                .is_some_and(|f| {
                    f.iter().any(|f| {
                        f.get("path")
                            .and_then(Value::as_str)
                            .is_some_and(|p| p.eq_ignore_ascii_case(LOADER))
                    })
                })
        };
        let esps = self.layout.arr(&["boot", "esps"]).to_vec();
        let Some(part) = esps
            .iter()
            .find(|e| holds(e))
            .or_else(|| esps.first())
            .and_then(|e| s(e, "device"))
        else {
            self.problems.push(format!(
                "Qubes OS: the dump has no ESP, so there's nowhere for {LOADER}"
            ));
            return Vec::new();
        };
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|p| p.name == part)
                .map(|p| (d.name.clone(), p.number))
        }) else {
            self.notes.push(format!(
                "Qubes OS: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        vec![
            efi_dedupe(&format!("/dev/{tgt}"), num, &loader),
            Cmd::new(&[
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &format!("/dev/{tgt}"),
                "--part",
                &num.to_string(),
                "--label",
                ENTRY,
                "--loader",
                &loader,
            ])
            .why("Qubes OS: the boot entry its installer makes (the dump's NVRAM had none for it)"),
        ]
    }
}

/// The `sh -c` scripts that turn os-prober off under target T for
/// grub2-mkconfig (true bound over it) and on again; T and the paths in it
/// shell-quoted (a word with nothing to quote stays bare).  With `BIN_TRUE`
/// (`PCLinuxOS`, whose /bin isn't a link to usr/bin), T/bin/true where T has
/// no /usr/bin/true.
pub(crate) fn os_prober_off(t: &str, bin_true: bool) -> (String, String) {
    let q = super::shell_quote;
    let p = format!("{t}/usr/bin/os-prober");
    let qp = q(&p);
    let yes = q(&format!("{t}/usr/bin/true"));
    let off = if bin_true {
        format!(
            "[ ! -e {qp} ] || {{ f={yes}; [ -e \"$f\" ] || f={}; mount --bind \"$f\" {qp}; }}",
            q(&format!("{t}/bin/true"))
        )
    } else {
        format!("[ ! -e {qp} ] || mount --bind {yes} {qp}")
    };
    let on = format!(
        "! grep -q {} /proc/self/mountinfo || umount {qp}",
        q(&format!(" {p} "))
    );
    (off, on)
}

/// The `sh -c` script that fails unless T's grub.cfg CFG has a Xen entry.
fn xen_check(t: &str, cfg: &str) -> String {
    let q = super::shell_quote;
    let msg =
        format!("{cfg}: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)");
    format!(
        "grep -q '^[[:space:]]*multiboot2[[:space:]].*/xen' {} || {{ echo {} >&2; exit 1; }}",
        q(&format!("{t}{cfg}")),
        q(&msg)
    )
}

#[cfg(test)]
mod tests {
    use crate::testutil::Tree;

    /// The scripts' text for the usual target, as before they were quoted.
    #[test]
    fn scripts_for_a_plain_target() {
        let (off, on) = super::os_prober_off("/mnt/bko-target", false);
        assert_eq!(
            off,
            "[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"
        );
        assert_eq!(
            on,
            "! grep -q ' /mnt/bko-target/usr/bin/os-prober ' /proc/self/mountinfo || umount /mnt/bko-target/usr/bin/os-prober"
        );
        assert_eq!(
            super::xen_check("/mnt/bko-target", "/boot/grub2/grub.cfg"),
            "grep -q '^[[:space:]]*multiboot2[[:space:]].*/xen' /mnt/bko-target/boot/grub2/grub.cfg || { echo '/boot/grub2/grub.cfg: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)' >&2; exit 1; }"
        );
    }

    /// `RustAudit1` H8-02: a --target with a space, quotes, $, a backtick
    /// and a newline reaches mount, grep and umount as one word each.
    #[test]
    fn scripts_quote_a_hostile_target() {
        let tree = Tree::new("qubes-quote");
        let t = format!("{}/a b'c\"d$HOME`id`\ne", tree.root().display());
        let p = format!("{t}/usr/bin/os-prober");
        for f in [
            "/usr/bin/os-prober",
            "/usr/bin/true",
            "/boot/grub2/grub.cfg",
        ] {
            let path = format!("{t}{f}");
            std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
            std::fs::write(&path, "menuentry 'Qubes' {\n\tmultiboot2 /xen-4.19.gz\n}\n").unwrap();
        }
        // mount, umount and grep that print their arguments, a line each.
        let log = tree.p("/log");
        for c in ["mount", "umount", "grep"] {
            tree.file(&format!("/bin/{c}"), format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s|' \"$a\"; done >> '{}'\necho >> '{}'\n", log.display(), log.display()));
            std::process::Command::new("chmod")
                .arg("755")
                .arg(tree.p(&format!("/bin/{c}")))
                .status()
                .unwrap();
        }
        let path = format!(
            "{}:{}",
            tree.p("/bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let run = |script: &str, fake: bool| {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg(script);
            if fake {
                c.env("PATH", &path);
            }
            c.output().unwrap()
        };
        let (off, on) = super::os_prober_off(&t, false);
        assert!(run(&off, true).status.success());
        assert!(run(&on, true).status.success());
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!("--bind|{t}/usr/bin/true|{p}|\n-q| {p} |/proc/self/mountinfo|\n{p}|\n")
        );
        // PCLinuxOS's form: /usr/bin/true where there is one, else /bin/true.
        let usr_true = format!("{t}/usr/bin/true");
        let (off, _) = super::os_prober_off(&t, true);
        std::fs::create_dir_all(format!("{t}/bin")).unwrap();
        std::fs::write(format!("{t}/bin/true"), "").unwrap();
        for keep in [true, false] {
            std::fs::remove_file(&log).unwrap();
            if !keep {
                std::fs::remove_file(&usr_true).unwrap();
            }
            assert!(run(&off, true).status.success());
            let from = if keep {
                usr_true.clone()
            } else {
                format!("{t}/bin/true")
            };
            assert_eq!(
                std::fs::read_to_string(&log).unwrap(),
                format!("--bind|{from}|{p}|\n")
            );
        }
        // The real grep: a menu with Xen passes; one without fails, saying so.
        assert!(
            run(&super::xen_check(&t, "/boot/grub2/grub.cfg"), false)
                .status
                .success()
        );
        std::fs::write(format!("{t}/boot/grub2/grub.cfg"), "menuentry 'Linux' {}\n").unwrap();
        let o = run(&super::xen_check(&t, "/boot/grub2/grub.cfg"), false);
        assert_eq!(o.status.code(), Some(1));
        assert_eq!(
            String::from_utf8_lossy(&o.stderr),
            "/boot/grub2/grub.cfg: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)\n"
        );
    }

    #[test]
    fn versions() {
        assert!(super::supported_version("4.3"));
        assert!(super::supported_version("4.3.2"));
        assert!(super::supported_version("5.0"));
        assert!(!super::supported_version("4.2"));
        assert!(!super::supported_version(""));
    }
}
