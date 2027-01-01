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

/// The loader Qubes's installer puts on the ESP, and its NVRAM entry's name.
pub const LOADER: &str = "EFI/qubes/grubx64.efi";
pub const ENTRY: &str = "Qubes OS";

/// The Qubes releases load restores: 4.3 and later.  A piece of V that isn't
/// a number, or isn't there, counts as 0.
fn supported_version(v: &str) -> bool {
    let mut numbers = v.split('.').map(|n| n.parse::<u64>().unwrap_or(0));
    let major = numbers.next().unwrap_or(0);
    let minor = numbers.next().unwrap_or(0);
    (major, minor) >= (4, 3)
}

/// Whether one of the volume groups VGS is VG with the thin pool POOL.
fn has_thin_pool(vgs: &[Value], vg: &str, pool: &str) -> bool {
    vgs.iter()
        .filter(|g| g.get_str("name") == Some(vg))
        .flat_map(|g| g.arr_at(&["logical_volumes"]))
        .any(|lv| {
            lv.get_str("name") == Some(pool)
                && lv.str_at(&["segments", "0", "type"]) == Some("thin-pool")
        })
}

impl Builder<'_> {
    pub(crate) fn is_qubes(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some(crate::qubes::OS_ID)
    }

    /// What load refuses on a Qubes source, whatever the stage: a release
    /// before 4.3, one that boots by BIOS, Qubes's btrfs layout (its root on
    /// btrfs, or a file-reflink pool), and a thin pool qubes.xml names that
    /// the dump's LVM doesn't have.
    pub(crate) fn qubes_problems(&mut self) {
        // autorewritten
        if !self.is_qubes() {
            return;
        }
        let layout = self.layout;

        let version = layout.str_at(&["os", "version_id"]).unwrap_or_default();
        if !supported_version(version) {
            self.problems.push(format!(
                "Qubes OS {version}: bko-holt load restores Qubes OS 4.3 and later only"
            ));
        }

        if !layout.uefi() {
            self.problems.push("Qubes OS booting by BIOS: bko-holt load restores only a Qubes OS that boots by UEFI (GRUB 2, without shim); nothing here would make this one boot".into());
        }

        let pools = layout.arr(&["storage", "qubes", "pools"]);
        let btrfs_root = layout
            .arr(&["storage", "fstab"])
            .iter()
            .any(|line| line.get_str("file") == Some("/") && mounts_btrfs(&layout.v, line));
        let reflink_pool = pools
            .iter()
            .any(|p| p.get_str("driver") == Some("file-reflink"));
        if btrfs_root || reflink_pool {
            self.problems.push("Qubes OS on btrfs (the installer's btrfs layout, a file-reflink pool) isn't supported by bko-holt load; only its default LVM thin layout is".into());
        }

        let vgs = layout.arr(&["storage", "lvm", "volume_groups"]);
        for pool in pools {
            if pool.get_str("driver") != Some("lvm_thin") {
                continue;
            }
            let vg = pool.get_str("volume_group").unwrap_or_default();
            let thin_pool = pool.get_str("thin_pool").unwrap_or_default();
            if !has_thin_pool(vgs, vg, thin_pool) {
                let name = pool.get_str("name").unwrap_or_default();
                self.problems.push(format!("Qubes OS: qubes.xml's pool {name} is the thin pool {vg}/{thin_pool}, which isn't in the dump"));
            }
        }
    }

    /// Whether the source boots through shim.  `via_shim` may be the dumping
    /// machine's word (a dump made offline, in a rescue system whose own
    /// firmware has MOK variables), so the files of the ESPs decide, as the
    /// dump lists them; without a list, `via_shim` does.
    fn qubes_shim(&self, via_shim: bool) -> bool {
        // autorewritten
        let files: Vec<&str> = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .flat_map(|esp| esp.arr_at(&["contents", "files"]))
            .filter_map(|f| f.get_str("path"))
            .collect();
        if files.is_empty() {
            return via_shim;
        }
        files.iter().any(|path| {
            let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
            let Some(name) = name.strip_suffix(".efi") else {
                return false;
            };
            // shim, MokManager and the fallback that comes with them.
            name.starts_with("shim")
                || matches!(name, "mokmanager" | "mmx64" | "mmia32" | "mmaa64")
                || matches!(name, "fbx64" | "fbia32" | "fbaa64")
        })
    }

    /// The boot stage's Qubes arm (UEFI GRUB 2, no shim): grub.cfg remade
    /// with `20_linux_xen` and checked for its Xen entries.
    pub(crate) fn qubes_boot_cmds(&mut self, t: &str, via_shim: bool) -> Vec<Cmd> {
        // autorewritten
        if self.qubes_shim(via_shim) {
            self.problems.push("Qubes OS through shim (Secure Boot): Qubes boots GRUB without shim, with Secure Boot off; bko-holt load doesn't support another setup".into());
            return Vec::new();
        }
        let layout = self.layout;
        let Some(xen) = layout.v.at(&["boot", "xen"]).filter(|x| !x.is_null()) else {
            self.problems.push("Qubes OS: the dump has no boot.xen (no /boot/xen-*.gz was found), so there is no hypervisor for GRUB to boot".into());
            return Vec::new();
        };
        if xen.get_bool("grub_d_20_linux_xen") == Some(false) {
            self.problems.push("Qubes OS: /etc/grub.d/20_linux_xen isn't installed, so grub2-mkconfig would make a menu without Xen".into());
        }

        // rd.luks.uuid= names a LUKS container load makes with its UUID
        // kept; one that names none here would stop dom0's boot.
        let dm_devices = layout.arr(&["storage", "dm_devices"]);
        let cmdline = xen.get_str("cmdline_linux").unwrap_or_default();
        for word in cmdline.split_whitespace() {
            let Some(uuid) = word.strip_prefix("rd.luks.uuid=") else {
                continue;
            };
            let uuid = uuid.trim_start_matches("luks-").to_ascii_lowercase();
            let in_layout = dm_devices
                .iter()
                .filter_map(|d| d.str_at(&["dm", "luks_uuid"]))
                .any(|u| u.eq_ignore_ascii_case(&uuid));
            if !in_layout {
                self.problems.push(format!("Qubes OS: GRUB_CMDLINE_LINUX's rd.luks.uuid={uuid} names no LUKS container of the layout, so dom0's initramfs wouldn't unlock its disk"));
            }
        }

        let cfg = xen.get_str("grub_cfg").unwrap_or("/boot/grub2/grub.cfg");
        let version = xen.get_str("version").unwrap_or("?");
        self.notes.push(format!(
            "Qubes OS: GRUB 2 without shim (Secure Boot off): {LOADER} and EFI/BOOT/BOOTX64.EFI are the restored ESP's; only {cfg} is remade, by grub2-mkconfig with 20_linux_xen (Xen {version}); GRUB_CMDLINE_XEN_DEFAULT and GRUB_CMDLINE_LINUX stay as restored (rd.luks.uuid= names the LUKS UUID, which load keeps)"
        ));

        let lang = match layout.str_at(&["boot", "grub", "grub_cfg", "lang"]) {
            Some(l) if !l.is_empty() => format!("LANG={l}.UTF-8"),
            _ => "LANG=C".into(),
        };
        let (off, on) = os_prober_off(t, false);
        vec![
            Cmd::new(&["sh", "-c", &off])
                .why("os-prober off: it would list the rescue system's disks"),
            Cmd::new(&["chroot", t, "env", &lang, "grub2-mkconfig", "-o", cfg]),
            Cmd::new(&["sh", "-c", &on]),
            Cmd::new(&["sh", "-c", &xen_check(t, cfg)]).why("Qubes OS: the remade menu boots Xen"),
        ]
    }

    /// The "Qubes OS" boot entry for \EFI\qubes\grubx64.efi, when the
    /// source's NVRAM had none for it on the layout's disks (a dump taken
    /// where the NVRAM isn't the source's).  Made last, so it comes first.
    pub(crate) fn qubes_entry(&mut self) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;

        let order = layout.arr(&["boot", "efi", "boot_order"]);
        let in_order = |number: &str| order.iter().any(|n| n.as_str() == Some(number));
        // The NVRAM has it as \EFI\..., in upper or lower case.
        let is_loader = |file: &str| {
            file.replace('\\', "/")
                .trim_start_matches('/')
                .eq_ignore_ascii_case(LOADER)
        };
        let on_layout = |part: &str| {
            let mut parts = layout.disks.iter().flat_map(|d| &d.parts);
            parts.any(|p| p.name == part)
        };
        let made = layout.arr(&["boot", "efi", "entries"]).iter().any(|e| {
            e.get_str("number").is_some_and(in_order)
                && e.get_str("file").is_some_and(is_loader)
                && e.str_at(&["partition", "device"]).is_some_and(on_layout)
        });
        if made {
            return Vec::new();
        }

        // The ESP that holds the loader, else the first.
        let holds_loader = |esp: &&Value| {
            esp.arr_at(&["contents", "files"])
                .iter()
                .filter_map(|f| f.get_str("path"))
                .any(|path| path.eq_ignore_ascii_case(LOADER))
        };
        let esps = layout.arr(&["boot", "esps"]);
        let esp = esps.iter().find(holds_loader).or(esps.first());
        let Some(part) = esp.and_then(|e| e.get_str("device")) else {
            self.problems.push(format!(
                "Qubes OS: the dump has no ESP, so there's nowhere for {LOADER}"
            ));
            return Vec::new();
        };

        let disk_and_number = layout.disks.iter().find_map(|d| {
            let p = d.parts.iter().find(|p| p.name == part)?;
            Some((&d.name, p.number))
        });
        let Some((disk, number)) = disk_and_number else {
            self.notes.push(format!(
                "Qubes OS: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(target) = self.names.mapping.target_of(disk) else {
            return Vec::new();
        };

        let dev = format!("/dev/{target}");
        let loader = format!("\\{}", LOADER.replace('/', "\\"));
        vec![
            efi_dedupe(&dev, number, &loader),
            Cmd::new(&[
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &dev,
                "--part",
                &number.to_string(),
                "--label",
                ENTRY,
                "--loader",
                &loader,
            ])
            .why("Qubes OS: the boot entry its installer makes (the dump's NVRAM had none for it)"),
        ]
    }
}

/// Target T's os-prober, which `os_prober_off` binds T's true over.
pub(crate) fn os_prober_at(t: &str) -> String {
    format!("{t}/usr/bin/os-prober")
}

/// The `sh -c` scripts that turn os-prober off under target T for
/// grub2-mkconfig (true bound over it) and on again; T and the paths in it
/// shell-quoted (a word with nothing to quote stays bare).  With `BIN_TRUE`
/// (`PCLinuxOS`, whose /bin isn't a link to usr/bin), T/bin/true where T has
/// no /usr/bin/true.
pub(crate) fn os_prober_off(t: &str, bin_true: bool) -> (String, String) {
    // autorewritten
    let q = super::shell_quote;
    let path = os_prober_at(t);
    let prober = q(&path);
    let usr_true = q(&format!("{t}/usr/bin/true"));
    let off = if bin_true {
        let bin_true = q(&format!("{t}/bin/true"));
        format!(
            "[ ! -e {prober} ] || {{ f={usr_true}; [ -e \"$f\" ] || f={bin_true}; mount --bind \"$f\" {prober}; }}"
        )
    } else {
        format!("[ ! -e {prober} ] || mount --bind {usr_true} {prober}")
    };
    // A mount point stands between blanks in mountinfo.
    let mounted = q(&format!(" {path} "));
    let on = format!("! grep -q {mounted} /proc/self/mountinfo || umount {prober}");
    (off, on)
}

/// The `sh -c` script that fails unless T's grub.cfg CFG has a Xen entry.
fn xen_check(t: &str, cfg: &str) -> String {
    let q = super::shell_quote;
    let file = q(&format!("{t}{cfg}"));
    let message = q(&format!(
        "{cfg}: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)"
    ));
    format!(
        "grep -q '^[[:space:]]*multiboot2[[:space:]].*/xen' {file} || {{ echo {message} >&2; exit 1; }}"
    )
}

#[cfg(test)]
mod tests {
    use super::{ENTRY, LOADER, os_prober_off, supported_version, xen_check};
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::testutil::{Tree, executable};

    /// Where load mounts the target unless --target says otherwise.
    const TARGET: &str = "/mnt/bko-target";

    /// The plan for corpus qubes43 with CHANGES made in it, each a path (its
    /// steps between dots) and the JSON to put there.  They are made after
    /// `from_json`, which wouldn't take a dump without a version.  Disk vdb
    /// goes on sdq.
    fn plan(changes: &[(&str, &str)]) -> Built {
        plan_onto(&[("vdb", "sdq")], changes)
    }

    fn plan_onto(disks: &[(&str, &str)], changes: &[(&str, &str)]) -> Built {
        // autorewritten
        let dump = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/corpus/qubes43/src.json"
        ));
        let mut layout = Layout::from_json(crate::json::parse(dump).unwrap()).unwrap();
        for (path, json) in changes {
            let steps: Vec<&str> = path.split('.').collect();
            *layout.v.at_mut(&steps).expect(path) = crate::json::parse(json).expect(json);
        }
        let args = ["l.json", "--repo", "/srv/bko-repo"].map(String::from);
        let Ok(Parsed::Run(opts)) = parse_args(&args) else {
            unreachable!()
        };
        let mapping = Mapping {
            pairs: disks
                .iter()
                .map(|(from, to)| ((*from).into(), (*to).into()))
                .collect(),
            ..Mapping::default()
        };
        build(&layout, &opts, &mapping)
    }

    /// Those of TEXTS that are this file's: the rest of load speaks too.
    fn ours(texts: &[String]) -> Vec<&str> {
        texts
            .iter()
            .map(String::as_str)
            .filter(|text| text.starts_with("Qubes OS"))
            .collect()
    }

    /// The boot stage's commands from os-prober off to the Xen check, four
    /// or none.
    fn grub_cmds(plan: &Built) -> &[Cmd] {
        // autorewritten
        let boot = plan.stage(Stage::Boot);
        boot.iter()
            .position(|c| c.why.as_deref().is_some_and(|w| w.starts_with("os-prober")))
            .map_or(&[], |first| {
                let cmds = &boot[first..first + 4];
                let last = cmds[3].why.as_deref();
                assert_eq!(last, Some("Qubes OS: the remade menu boots Xen"));
                cmds
            })
    }

    /// The words of the entry's efi-dedupe (after bko-holt's own path) and of
    /// its efibootmgr.
    fn entry_cmds(plan: &Built) -> Option<[Vec<String>; 2]> {
        let boot = plan.stage(Stage::Boot);
        let made = boot.iter().position(|c| {
            c.why.as_deref() == Some("Qubes OS: the boot entry its installer makes (the dump's NVRAM had none for it)")
        })?;
        Some([boot[made - 1].argv[1..].to_vec(), boot[made].argv.clone()])
    }

    fn entry_on(disk: &str, part: u32) -> [Vec<String>; 2] {
        let part = &part.to_string();
        let loader = r"\EFI\qubes\grubx64.efi";
        let dedupe = ["efi-dedupe", disk, part, loader];
        let mut create = vec!["efibootmgr", "--quiet", "--create"];
        create.extend(["--disk", disk, "--part", part]);
        create.extend(["--label", "Qubes OS", "--loader", loader]);
        [dedupe.to_vec(), create].map(|words| words.into_iter().map(String::from).collect())
    }

    #[test]
    fn versions() {
        for good in ["4.3", "4.3.2", "5.0", "4.10", "4.3.x", "5", "5.x"] {
            assert!(supported_version(good), "{good}");
        }
        for bad in ["4.2", "", "4", "3.9", "4.3-rc1", "v4.3", " 4.3", "4..3"] {
            assert!(!supported_version(bad), "{bad}");
        }
        // One past u64 is no number either.
        assert!(!supported_version("4.18446744073709551616"));
    }

    /// All that load refuses whatever the stage, together and in order.
    #[test]
    fn every_problem_is_said() {
        // autorewritten
        let wrong = [
            ("os.version_id", r#""4.2""#),
            ("boot.loader.firmware", r#""bios""#),
            ("firmware.mode", r#""bios""#),
            ("storage.fstab.0.type", r#""btrfs""#),
            (
                "storage.qubes.pools",
                r#"[{"name": "a", "driver": "lvm_thin", "volume_group": "vg", "thin_pool": "tp"},
                    {"name": "b", "driver": "file-reflink"},
                    {"driver": "lvm_thin"}]"#,
            ),
        ];
        assert_eq!(
            ours(&plan(&wrong).problems),
            [
                "Qubes OS 4.2: bko-holt load restores Qubes OS 4.3 and later only",
                "Qubes OS booting by BIOS: bko-holt load restores only a Qubes OS that boots by UEFI (GRUB 2, without shim); nothing here would make this one boot",
                "Qubes OS on btrfs (the installer's btrfs layout, a file-reflink pool) isn't supported by bko-holt load; only its default LVM thin layout is",
                "Qubes OS: qubes.xml's pool a is the thin pool vg/tp, which isn't in the dump",
                "Qubes OS: qubes.xml's pool  is the thin pool /, which isn't in the dump",
            ]
        );
        let mut other_os = wrong.to_vec();
        other_os.push(("os.id", r#""fedora""#));
        assert!(ours(&plan(&other_os).problems).is_empty());

        assert!(ours(&plan(&[]).problems).is_empty());
        assert_eq!(
            ours(&plan(&[("os.version_id", "null")]).problems),
            ["Qubes OS : bko-holt load restores Qubes OS 4.3 and later only"]
        );
        // Either word for UEFI will do.
        for one in ["boot.loader.firmware", "firmware.mode"] {
            assert!(ours(&plan(&[(one, r#""bios""#)]).problems).is_empty());
        }
    }

    #[test]
    fn btrfs_is_refused_for_the_root_or_a_pool() {
        // autorewritten
        let refused = |path: &str, json: &str| {
            let plan = plan(&[(path, json)]);
            let problems = ours(&plan.problems);
            assert!(problems.iter().all(|p| p.starts_with("Qubes OS on btrfs")));
            problems.len() == 1
        };
        assert!(refused(
            "storage.qubes.pools",
            r#"[{"name": "x", "driver": "file"}, {"name": "y", "driver": "file-reflink"}]"#
        ));
        // Any of fstab's lines for /, but only those.
        assert!(refused(
            "storage.fstab",
            r#"[{"file": "/", "type": "ext4"}, {"file": "/", "type": "btrfs"}]"#
        ));
        assert!(!refused(
            "storage.fstab",
            r#"[{"file": "/", "type": "ext4"}, {"file": "/home", "type": "btrfs"}]"#
        ));
    }

    /// A pool is found in any group of its name, in any LV of its name, by
    /// the type of the LV's first segment; each one that isn't is a problem.
    /// A group or an LV without a name is no pool's.
    #[test]
    fn pools_the_lvm_lacks() {
        // autorewritten
        let plan = plan(&[
            (
                "storage.lvm.volume_groups",
                r#"[{"name": "vg", "logical_volumes": []},
                    {"name": "vg", "logical_volumes": [
                        {"name": "tp", "segments": [{"type": "linear"}]},
                        {"name": "tp", "segments": [{"type": "thin-pool"}]},
                        {"name": "second", "segments": [{"type": "thin"}, {"type": "thin-pool"}]}]},
                    {"name": "other", "logical_volumes": []},
                    {"logical_volumes": [{"name": "", "segments": [{"type": "thin-pool"}]}]},
                    {"name": "", "logical_volumes": [{"segments": [{"type": "thin-pool"}]}]}]"#,
            ),
            (
                "storage.qubes.pools",
                r#"[{"name": "there", "driver": "lvm_thin", "volume_group": "vg", "thin_pool": "tp"},
                    {"name": "2nd", "driver": "lvm_thin", "volume_group": "vg", "thin_pool": "second"},
                    {"name": "group", "driver": "lvm_thin", "volume_group": "other", "thin_pool": "tp"},
                    {"name": "group", "driver": "lvm_thin", "volume_group": "other", "thin_pool": "tp"},
                    {"name": "file", "driver": "file", "volume_group": "no", "thin_pool": "no"},
                    {"name": "nameless", "driver": "lvm_thin"}]"#,
            ),
        ]);
        assert_eq!(
            ours(&plan.problems),
            [
                "Qubes OS: qubes.xml's pool 2nd is the thin pool vg/second, which isn't in the dump",
                "Qubes OS: qubes.xml's pool group is the thin pool other/tp, which isn't in the dump",
                "Qubes OS: qubes.xml's pool group is the thin pool other/tp, which isn't in the dump",
                "Qubes OS: qubes.xml's pool nameless is the thin pool /, which isn't in the dump",
            ]
        );
    }

    /// Shim is told by the names of all ESPs' files, whatever `via_shim`
    /// says, which counts only where none is listed.  With shim there are no
    /// GRUB commands and no note.
    #[test]
    fn shim_by_its_files() {
        // autorewritten
        let with = |path: &str, via_shim: &str| {
            let esps = format!(
                r#"[{{"device": "vdb1", "contents": {{"files": [{{"path": "{LOADER}"}}]}}}},
                    {{"device": "vdb2", "contents": {{"files": [{{"path": "{path}"}}]}}}}]"#
            );
            plan(&[("boot.esps", &esps), ("boot.loader.via_shim", via_shim)])
        };
        for shim in [
            "EFI/BOOT/shimx64.efi",
            "SHIM.EFI",
            "EFI/qubes/MokManager.efi",
            "EFI/qubes/mmx64.efi",
            "EFI/qubes/mmia32.efi",
            "EFI/qubes/mmaa64.efi",
            "EFI/BOOT/fbx64.efi",
            "EFI/BOOT/fbia32.efi",
            "EFI/BOOT/fbaa64.efi",
        ] {
            let plan = with(shim, "false");
            assert_eq!(
                ours(&plan.problems),
                [
                    "Qubes OS through shim (Secure Boot): Qubes boots GRUB without shim, with Secure Boot off; bko-holt load doesn't support another setup"
                ],
                "{shim}"
            );
            assert!(ours(&plan.notes).is_empty() && grub_cmds(&plan).is_empty());
        }
        for other in [
            "EFI/BOOT/shimx64.efi.signed",
            "EFI/BOOT/notshim.efi",
            "EFI/shim/grub.efi",
            "EFI/BOOT/mm.efi",
            "EFI/BOOT/mmx64-old.efi",
        ] {
            let plan = with(other, "true");
            assert!(ours(&plan.problems).is_empty(), "{other}");
            assert_eq!(grub_cmds(&plan).len(), 4, "{other}");
        }
        for (via_shim, cmds) in [("true", 0), ("false", 4)] {
            let plan = plan(&[
                ("boot.esps.0.contents.files", "[]"),
                ("boot.loader.via_shim", via_shim),
            ]);
            assert_eq!(grub_cmds(&plan).len(), cmds);
        }
    }

    #[test]
    fn boot_commands() {
        // autorewritten
        let argvs = |plan: &Built| -> Vec<Vec<String>> {
            grub_cmds(plan).iter().map(|c| c.argv.clone()).collect()
        };
        let sh = |script: String| vec!["sh".to_string(), "-c".to_string(), script];
        let want = |lang: &str, cfg: &str| {
            let (off, on) = os_prober_off(TARGET, false);
            let mkconfig = ["chroot", TARGET, "env", lang, "grub2-mkconfig", "-o", cfg];
            vec![
                sh(off),
                mkconfig.map(String::from).to_vec(),
                sh(on),
                sh(xen_check(TARGET, cfg)),
            ]
        };

        // A boot.xen that says nothing: the defaults.
        let bare = plan(&[("boot.xen", "{}")]);
        assert_eq!(argvs(&bare), want("LANG=C", "/boot/grub2/grub.cfg"));
        let whys: Vec<_> = grub_cmds(&bare).iter().map(|c| c.why.as_deref()).collect();
        assert_eq!(
            whys,
            [
                Some("os-prober off: it would list the rescue system's disks"),
                None,
                None,
                Some("Qubes OS: the remade menu boots Xen"),
            ]
        );
        assert!(ours(&bare.problems).is_empty());
        assert_eq!(
            ours(&bare.notes),
            [
                "Qubes OS: GRUB 2 without shim (Secure Boot off): EFI/qubes/grubx64.efi and EFI/BOOT/BOOTX64.EFI are the restored ESP's; only /boot/grub2/grub.cfg is remade, by grub2-mkconfig with 20_linux_xen (Xen ?); GRUB_CMDLINE_XEN_DEFAULT and GRUB_CMDLINE_LINUX stay as restored (rd.luks.uuid= names the LUKS UUID, which load keeps)"
            ]
        );

        let own = plan(&[
            ("boot.xen.grub_cfg", r#""/boot/my.cfg""#),
            ("boot.xen.version", r#""4.20""#),
            ("boot.grub.grub_cfg.lang", r#""fr_FR""#),
        ]);
        assert_eq!(argvs(&own), want("LANG=fr_FR.UTF-8", "/boot/my.cfg"));
        assert!(ours(&own.notes)[0].contains("only /boot/my.cfg is remade"));
        assert!(ours(&own.notes)[0].contains("(Xen 4.20)"));
        let empty = plan(&[("boot.grub.grub_cfg.lang", r#""""#)]);
        assert_eq!(argvs(&empty), want("LANG=C", "/boot/grub2/grub.cfg"));
    }

    /// Without Xen there are no GRUB commands and no note; the other problems
    /// leave both in the plan.
    #[test]
    fn boot_problems() {
        // autorewritten
        let no_xen = plan(&[("boot.xen", "null")]);
        assert_eq!(
            ours(&no_xen.problems),
            [
                "Qubes OS: the dump has no boot.xen (no /boot/xen-*.gz was found), so there is no hypervisor for GRUB to boot"
            ]
        );
        assert!(ours(&no_xen.notes).is_empty() && grub_cmds(&no_xen).is_empty());

        // The first two are the dump's own container: case doesn't matter.
        let rest = plan(&[
            (
                "storage.dm_devices.0.dm.luks_uuid",
                r#""BC000000-0000-4000-8000-00000000000a""#,
            ),
            ("boot.xen.grub_d_20_linux_xen", "false"),
            (
                "boot.xen.cmdline_linux",
                r#""rd.luks.uuid=luks-luks-BC000000-0000-4000-8000-00000000000A rd.luks.uuid=bc000000-0000-4000-8000-00000000000a rd.luks.uuid=luks-Bad\trd.luks.uuid=LUKS-bad\u2003rd.luks.uuid= quiet rd.luks.uuid=bad RD.LUKS.UUID=no""#,
            ),
        ]);
        let unknown = |uuid: &str| {
            format!(
                "Qubes OS: GRUB_CMDLINE_LINUX's rd.luks.uuid={uuid} names no LUKS container of the layout, so dom0's initramfs wouldn't unlock its disk"
            )
        };
        assert_eq!(
            ours(&rest.problems),
            [
                "Qubes OS: /etc/grub.d/20_linux_xen isn't installed, so grub2-mkconfig would make a menu without Xen",
                &unknown("bad"),
                &unknown("luks-bad"),
                &unknown(""),
                &unknown("bad"),
            ]
        );
        assert_eq!(ours(&rest.notes).len(), 1);
        assert_eq!(grub_cmds(&rest).len(), 4);
    }

    /// An entry is the source's own only if it is in the boot order, starts
    /// the loader and is on the layout's disks, all three.
    #[test]
    fn entry_unless_the_source_has_it() {
        // autorewritten
        assert_eq!(ENTRY, "Qubes OS");
        let entry = |number: &str, file: &str, device: &str| {
            format!(
                r#"{{"number": "{number}", "file": "{file}", "partition": {{"device": "{device}"}}}}"#
            )
        };
        let made = |entries: &[String]| {
            let entries = format!("[{}]", entries.join(","));
            entry_cmds(&plan(&[
                ("boot.efi.boot_order", r#"["0001", "0002"]"#),
                ("boot.efi.entries", &entries),
            ]))
        };
        let qubes = r"\\EFI\\qubes\\grubx64.efi";
        assert_eq!(
            made(&[
                entry("0003", qubes, "vdb1"),
                entry("0001", r"\\EFI\\fedora\\grubx64.efi", "vdb1"),
                entry("0002", qubes, "sdz1"),
            ]),
            Some(entry_on("/dev/sdq", 1))
        );
        for spelled in [qubes, r"/\\efi/QUBES\\GrubX64.EFI", LOADER] {
            assert_eq!(made(&[entry("0002", spelled, "vdb1")]), None, "{spelled}");
        }
    }

    #[test]
    fn entry_on_the_esp_with_the_loader() {
        // autorewritten
        let other =
            r#"{"device": "vdb1", "contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}]}}"#;
        let holds = r#"{"device": "vdb2", "contents": {"files": [{"path": "x"}, {"path": "efi/QUBES/grubx64.EFI"}]}}"#;
        let made = |esps: &str| entry_cmds(&plan(&[("boot.esps", esps)]));
        assert_eq!(
            made(&format!("[{other}, {holds}]")),
            Some(entry_on("/dev/sdq", 2))
        );
        // None has it: the first.
        assert_eq!(
            made(&format!("[{other}, {}]", holds.replace("QUBES", "no"))),
            Some(entry_on("/dev/sdq", 1))
        );

        // Nowhere to make it.
        let unnamed = plan(&[("boot.esps.0.device", "null")]);
        assert_eq!(entry_cmds(&unnamed), None);
        assert_eq!(
            ours(&unnamed.problems),
            ["Qubes OS: the dump has no ESP, so there's nowhere for EFI/qubes/grubx64.efi"]
        );
        let elsewhere = plan(&[("boot.esps.0.device", r#""sdz1""#)]);
        assert_eq!(entry_cmds(&elsewhere), None);
        assert!(ours(&elsewhere.problems).is_empty());
        assert_eq!(
            ours(&elsewhere.notes)[1..],
            ["Qubes OS: its ESP sdz1 isn't on the layout's disks; no boot entry made"]
        );
        // The disk has no target: this file says nothing of it.
        let no_target = plan_onto(&[], &[]);
        assert_eq!(entry_cmds(&no_target), None);
        assert!(ours(&no_target.problems).is_empty());
        assert_eq!(ours(&no_target.notes).len(), 1);
    }

    /// The scripts' text for the usual target, as before they were quoted.
    #[test]
    fn scripts_for_a_plain_target() {
        // autorewritten
        let (off, on) = os_prober_off(TARGET, false);
        assert_eq!(
            off,
            "[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"
        );
        assert_eq!(
            on,
            "! grep -q ' /mnt/bko-target/usr/bin/os-prober ' /proc/self/mountinfo || umount /mnt/bko-target/usr/bin/os-prober"
        );
        assert_eq!(
            os_prober_off(TARGET, true),
            (
                "[ ! -e /mnt/bko-target/usr/bin/os-prober ] || { f=/mnt/bko-target/usr/bin/true; [ -e \"$f\" ] || f=/mnt/bko-target/bin/true; mount --bind \"$f\" /mnt/bko-target/usr/bin/os-prober; }".to_string(),
                on
            )
        );
        assert_eq!(
            xen_check(TARGET, "/boot/grub2/grub.cfg"),
            "grep -q '^[[:space:]]*multiboot2[[:space:]].*/xen' /mnt/bko-target/boot/grub2/grub.cfg || { echo '/boot/grub2/grub.cfg: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)' >&2; exit 1; }"
        );
    }

    /// `RustAudit1` H8-02: a --target with a space, quotes, $, a backtick
    /// and a newline reaches mount, grep and umount as one word each.
    #[test]
    fn scripts_quote_a_hostile_target() {
        // autorewritten
        let tree = Tree::new("qubes-quote");
        let hostile = "/a b'c\"d$HOME`id`\ne";
        let t = format!("{}{hostile}", tree.root().display());
        let prober = format!("{t}/usr/bin/os-prober");
        let usr_true = format!("{t}/usr/bin/true");
        let cfg = "/boot/grub2/grub.cfg";
        tree.file(&format!("{hostile}/usr/bin/os-prober"), "")
            .file(&format!("{hostile}/usr/bin/true"), "")
            .file(
                &format!("{hostile}{cfg}"),
                "menuentry 'Qubes' {\n\tmultiboot2 /xen-4.19.gz\n}\n",
            );

        // mount, umount and grep that print their arguments, a line each.
        let log = tree.p("/log");
        for tool in ["mount", "umount", "grep"] {
            let tool = format!("/bin/{tool}");
            tree.file(
                &tool,
                format!(
                    "#!/bin/sh\n{{ for a in \"$@\"; do printf '%s|' \"$a\"; done; echo; }} >> '{}'\n",
                    log.display()
                ),
            );
            executable(tree.p(&tool));
        }
        let run = |script: &str, path: &str| {
            std::process::Command::new("sh")
                .args(["-c", script])
                .env("PATH", path)
                .output()
                .unwrap()
        };
        let real = std::env::var("PATH").unwrap_or_default();
        let fakes = format!("{}:{real}", tree.p("/bin").display());
        // What the fakes were given by SCRIPTS, which succeed.
        let logged = |scripts: &[&str]| {
            let _ = std::fs::remove_file(&log);
            for script in scripts {
                assert!(run(script, &fakes).status.success(), "{script}");
            }
            std::fs::read_to_string(&log).unwrap()
        };

        let (off, on) = os_prober_off(&t, false);
        assert_eq!(
            logged(&[&off, &on]),
            format!(
                "--bind|{usr_true}|{prober}|\n-q| {prober} |/proc/self/mountinfo|\n{prober}|\n"
            )
        );
        // PCLinuxOS's form: /usr/bin/true where there is one when the script
        // runs, else /bin/true.
        let (off, _) = os_prober_off(&t, true);
        tree.file(&format!("{hostile}/bin/true"), "");
        assert_eq!(logged(&[&off]), format!("--bind|{usr_true}|{prober}|\n"));
        std::fs::remove_file(&usr_true).unwrap();
        assert_eq!(logged(&[&off]), format!("--bind|{t}/bin/true|{prober}|\n"));

        // The real grep: a menu with Xen passes; one without fails, saying so.
        let check = xen_check(&t, cfg);
        assert!(run(&check, &real).status.success());
        tree.file(&format!("{hostile}{cfg}"), "menuentry 'Linux' {}\n");
        let o = run(&check, &real);
        assert_eq!(o.status.code(), Some(1));
        assert_eq!(
            String::from_utf8_lossy(&o.stderr),
            "/boot/grub2/grub.cfg: grub2-mkconfig made no Xen entry (20_linux_xen found no /boot/xen-*.gz?)\n"
        );
    }
}
