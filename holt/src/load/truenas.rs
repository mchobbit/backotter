//! `load`'s boot stage for `TrueNAS` Community Edition 25.10
//! (docs/design/truenas.md, decision 5).  It does what `truenas_install`
//! does on a fresh install, less what only matters when unpacking an image.
//! It works in the chroot of the active boot environment (BE), with
//! boot-pool/grub at /boot/grub (`load/zfs_be.rs`'s legacy mounts):
//!
//! 1. bootfs is the source's already (format sets it, as for any pool);
//! 2. no initramfs is made: each BE's initrd came back with it, and none
//!    names a disk (cachefile=none, the pool is imported by name);
//! 3. `grub-install --target=i386-pc` on every disk with a boot-pool vdev,
//!    whatever firmware this machine booted with: `TrueNAS` installs GRUB
//!    for both;
//! 4. each ESP of those disks, which format made again with the source's
//!    volume ID and label: mounted at /boot/efi, `grub-install
//!    --target=x86_64-efi --bootloader-id=debian`, GRUB's image copied to
//!    the removable-media path EFI/boot/bootx64.efi, unmounted;
//! 5. `update-grub` once: `TrueNAS`'s `10_truenas_linux` lists every BE under
//!    boot-pool/ROOT, the active one first;
//! 6. the source's NVRAM entries (`efi_entries`, unless --no-nvram);
//! 7. last, the readonly=on that was held back (`load/zfs_be.rs`).
//!
//! `truenas_boot_cmds` makes steps 3 to 5, `Builder`'s other parts the rest.
//!
//! The pool must keep the name boot-pool, which the GRUB script names, and
//! only `TrueNAS` 25.10 is supported.

use super::commands::{Builder, Cmd, part_node};
use super::layout::Disk;
use super::shell_quote;
use crate::json::Value;
use crate::parttable::ESP;
use crate::zfs_be::TRUENAS_POOL;

impl Builder<'_> {
    /// boot.truenas, when the source is `TrueNAS`.
    pub(crate) fn truenas(&self) -> Option<&Value> {
        self.layout
            .v
            .at(&["boot", "truenas"])
            .filter(|v| v.as_object().is_some())
    }

    /// Refuses `TrueNAS`'s boot-pool under another name: the pool NAME would
    /// be HERE on this system, which has a pool NAME already.
    pub(crate) fn truenas_pool_name(&mut self, name: &str, here: &str) {
        if self.truenas().is_some() && name == TRUENAS_POOL && here != name {
            self.problems.push(format!("TrueNAS: {TRUENAS_POOL} can't be renamed (its GRUB script names it), but a pool of that name is imported here; export it (or restore from another rescue system) first"));
        }
    }

    /// Steps 3 to 5 of the boot stage, in the chroot at T, and the plan's
    /// notes on them.  What is refused doesn't end the plan: it still shows
    /// the steps for the other disks.
    pub(crate) fn truenas_boot_cmds(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        self.problems
            .extend(unsupported_release(layout.str_at(&["os", "product"])));
        // Each disk by its name: of two with one name (a damaged dump), that's
        // the first.
        let disks: Vec<&Disk> = layout
            .disks
            .iter()
            .filter(|d| in_boot_pool(d))
            .filter_map(|d| layout.disk(&d.name))
            .collect();
        if disks.is_empty() {
            self.problems.push(format!("TrueNAS: no disk of the layout holds a {TRUENAS_POOL} vdev, so there's nowhere to install GRUB"));
        }
        let mut out = Vec::new();
        let (mut disks_done, mut esps_done) = (0, 0);
        for disk in disks {
            let name = &disk.name;
            let Some(target) = self.names.mapping.target_of(name) else {
                self.problems.push(format!("TrueNAS: {name} holds a {TRUENAS_POOL} vdev but has no target, so GRUB can't be installed on it"));
                continue;
            };
            let node = format!("/dev/{target}");
            out.push(
                Cmd::new(&["chroot", t, "grub-install", "--target=i386-pc", &node])
                    .why(format!("{name}: GRUB's BIOS core in its BIOS boot partition, as TrueNAS installs it on every boot disk")),
            );
            disks_done += 1;
            let esps = disk
                .parts
                .iter()
                .filter(|p| p.ptype.eq_ignore_ascii_case(ESP));
            for esp in esps {
                if esp.content.get_str("type") != Some("vfat") {
                    self.notes.push(format!("TrueNAS: {} (the ESP of {name}) holds no FAT file system on the source; left as it is", esp.name));
                    continue;
                }
                let node = part_node(layout, disk, target, esp.number);
                out.extend(esp_cmds(t, &esp.name, &node));
                esps_done += 1;
            }
        }
        self.remake_grub_cfg(t, &mut out);
        self.notes.push(summary(
            layout.arr(&["boot", "truenas", "bes"]),
            disks_done,
            esps_done,
        ));
        self.notes.push(
            "TrueNAS: each boot environment's initrd came back with it; none is rebuilt".into(),
        );
        out
    }
}

/// Why load refuses PRODUCT, the dump's os.product; None for `TrueNAS` 25.10
/// and its point releases.
fn unsupported_release(product: Option<&str>) -> Option<String> {
    let Some(product) = product else {
        return Some("TrueNAS: the dump names no TrueNAS release (/etc/version wasn't read); bko-holt load supports TrueNAS 25.10 only".into());
    };
    let supported = product == "TrueNAS 25.10" || product.starts_with("TrueNAS 25.10.");
    (!supported).then(|| {
        format!("TrueNAS: the source is {product}; bko-holt load supports TrueNAS 25.10 only")
    })
}

/// Whether DISK holds a boot-pool vdev, on the whole disk or in a partition.
fn in_boot_pool(disk: &Disk) -> bool {
    let is_vdev = |content: &Value| {
        // The pool's name; a vdev's label is that too.
        let pool = content
            .get_str("pool_name")
            .or_else(|| content.get_str("label"));
        content.get_str("type") == Some("zfs_member") && pool == Some(TRUENAS_POOL)
    };
    is_vdev(&disk.content) || disk.parts.iter().any(|p| is_vdev(&p.content))
}

/// Step 4 for one ESP, NAME on the source and NODE here: GRUB installed to it
/// from the chroot at T.
///
/// `TrueNAS`'s BEs have no /boot/efi.  One made for the mount goes again after
/// it; a mark in load's run directory says that this stage made it.
fn esp_cmds(t: &str, name: &str, node: &str) -> Vec<Cmd> {
    // autorewritten
    let efi = format!("{t}/boot/efi");
    let made = format!("{}/truenas-boot-efi-made", super::RUN_DIR);
    let (efi_word, made_word) = (shell_quote(&efi), shell_quote(&made));
    let make = format!("[ -d {efi_word} ] || {{ mkdir {efi_word} && : > {made_word}; }}");
    let take_away = format!("[ ! -f {made_word} ] || {{ rmdir {efi_word} && rm {made_word}; }}");
    vec![
        Cmd::new(&["sh", "-c", &make])
            .why("its mount point, made only if the BE hasn't one (TrueNAS's haven't)"),
        Cmd::new(&["mount", "-t", "vfat", node, &efi]).why(format!(
            "{name}: the ESP, mounted only while GRUB is installed to it (as truenas_install does)"
        )),
        Cmd::new(&[
            "chroot",
            t,
            "grub-install",
            "--target=x86_64-efi",
            "--efi-directory=/boot/efi",
            "--bootloader-id=debian",
            "--recheck",
            "--no-floppy",
            "--no-nvram",
        ]),
        Cmd::new(&["mkdir", "-p", &format!("{efi}/EFI/boot")]),
        Cmd::new(&[
            "cp",
            &format!("{efi}/EFI/debian/grubx64.efi"),
            &format!("{efi}/EFI/boot/bootx64.efi"),
        ])
        .why("the removable-media path too, as TrueNAS installs it"),
        Cmd::new(&["umount", &efi]),
        Cmd::new(&["sh", "-c", &take_away])
            .why("the mount point taken away again when this stage made it"),
    ]
}

/// The note on what came back: BES (boot.truenas's), and GRUB on so many
/// DISKS and ESPS.
fn summary(bes: &[Value], disks: usize, esps: usize) -> String {
    // autorewritten
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let active = bes
        .iter()
        .find(|be| be.get_bool("active") == Some(true))
        .and_then(|be| be.get_str("version").or_else(|| be.get_str("name")))
        .unwrap_or("unknown");
    let and_esps = match esps {
        0 => String::new(),
        n => format!(" and {n} ESP{}", plural(n)),
    };
    format!(
        "TrueNAS: {} boot environment{} restored (active {active}); GRUB reinstalled on {disks} disk{}{and_esps}, its menu rebuilt",
        bes.len(),
        plural(bes.len()),
        plural(disks),
    )
}

#[cfg(test)]
mod tests {
    use crate::json::parse;
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::{Options, RUN_DIR, Stage, layout::Layout, shell_quote, target::Mapping};
    use crate::parttable::ESP;

    const BOOT_POOL: &str = r#"{"type": "zfs_member", "pool_name": "boot-pool", "label": "x"}"#;
    const FAT: &str = r#"{"type": "vfat"}"#;
    const NO_BES: &str = r#"{"bes": []}"#;
    const RELEASE: &str = r#""TrueNAS 25.10.8""#;

    /// Disk NAME, whose partitions have these types and contents.
    fn disk(name: &str, parts: &[(&str, &str)]) -> String {
        // autorewritten
        let parts: Vec<String> = parts
            .iter()
            .zip(1..)
            .map(|((ptype, content), n)| {
                format!(r#"{{"name": "{name}{n}", "number": {n}, "start_lba": {n}000, "sectors": 1000, "type": "{ptype}", "content": {content}}}"#)
            })
            .collect();
        format!(
            r#"{{"name": "{name}", "size_bytes": 1000000000, "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
            parts.join(", ")
        )
    }

    /// Disk NAME as `TrueNAS`'s installer makes it: the BIOS boot partition,
    /// the ESP, boot-pool.
    fn boot_disk(name: &str) -> String {
        disk(name, &[("bios", "null"), (ESP, FAT), ("zfs", BOOT_POOL)])
    }

    /// A Debian 12 dump with os.product PRODUCT, boot.truenas TN, these DISKS
    /// and imported POOLS.
    fn dump(product: &str, tn: &str, disks: &[String], pools: &str) -> Layout {
        let dump = format!(
            r#"{{"format": "bko-holt", "schema": 1, "boot": {{"truenas": {tn}}},
                "os": {{"id": "debian", "version_id": "12", "product": {product}}},
                "storage": {{"disks": [{}], "zfs": {{"tools": {{"imported_pools": [{pools}]}}}}}}}}"#,
            disks.join(", ")
        );
        Layout::from_json(parse(&dump).unwrap()).unwrap()
    }

    /// The plan of LAYOUT for a restore to TARGET, PAIRS the disks, each
    /// "SOURCE:TARGET".
    fn plan_to(target: &str, layout: &Layout, pairs: &str) -> Built {
        let mut options = Options::new("l.json");
        options.target = target.into();
        build(layout, &options, &onto(pairs))
    }

    fn onto(pairs: &str) -> Mapping {
        let pairs = pairs.split(' ').filter_map(|pair| pair.split_once(':'));
        Mapping {
            pairs: pairs.map(|(s, t)| (s.into(), t.into())).collect(),
            ..Mapping::default()
        }
    }

    /// The plan with every disk vdX going to sdX.
    fn plan(product: &str, tn: &str, disks: &[String]) -> Built {
        let pairs = "vda:sda vdb:sdb vdc:sdc vdd:sdd vde:sde vdf:sdf";
        plan_to("/t", &dump(product, tn, disks, ""), pairs)
    }

    /// Those of LINES that are `TrueNAS`'s.
    fn ours(lines: &[String]) -> Vec<&str> {
        let ours = lines.iter().filter(|line| line.starts_with("TrueNAS: "));
        ours.map(String::as_str).collect()
    }

    /// The boot stage's steps from where the chroot is ready (/run is the
    /// last bound into it) to update-grub.
    fn steps(b: &Built) -> &[Cmd] {
        let boot = b.stage(Stage::Boot);
        let has = |c: &Cmd, word: &str| c.argv.iter().any(|a| a == word);
        let bound = boot.iter().rposition(|c| has(c, "--rbind")).unwrap();
        let menu = boot.iter().position(|c| has(c, "update-grub")).unwrap();
        &boot[bound + 1..=menu]
    }

    /// The disks and ESPs GRUB is installed on, in the steps' order.
    fn installed_on(b: &Built) -> Vec<String> {
        let device = |c: &Cmd| match c.argv.as_slice() {
            [.., target, disk] if target == "--target=i386-pc" => Some(disk.clone()),
            [mount, _, _, esp, _] if mount == "mount" => Some(esp.clone()),
            _ => None,
        };
        steps(b).iter().filter_map(device).collect()
    }

    /// All steps for one disk, onto an `NVMe` disk and a target with a blank.
    #[test]
    fn steps_of_one_disk() {
        // autorewritten
        let layout = dump(RELEASE, NO_BES, &[boot_disk("vda")], "");
        let b = plan_to("/m t", &layout, "vda:nvme0n1");
        let steps: Vec<String> = steps(&b).iter().map(Cmd::shell).collect();
        let made = format!("{RUN_DIR}/truenas-boot-efi-made");
        let scripts = [
            format!("[ -d '/m t/boot/efi' ] || {{ mkdir '/m t/boot/efi' && : > {made}; }}"),
            format!("[ ! -f {made} ] || {{ rmdir '/m t/boot/efi' && rm {made}; }}"),
        ]
        .map(|script| shell_quote(&script));
        let want = [
            "# vda: GRUB's BIOS core in its BIOS boot partition, as TrueNAS installs it on every boot disk\nchroot '/m t' grub-install --target=i386-pc /dev/nvme0n1\n".into(),
            format!("# its mount point, made only if the BE hasn't one (TrueNAS's haven't)\nsh -c {}\n", scripts[0]),
            "# vda2: the ESP, mounted only while GRUB is installed to it (as truenas_install does)\nmount -t vfat /dev/nvme0n1p2 '/m t/boot/efi'\n".into(),
            "chroot '/m t' grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --recheck --no-floppy --no-nvram\n".into(),
            "mkdir -p '/m t/boot/efi/EFI/boot'\n".into(),
            "# the removable-media path too, as TrueNAS installs it\ncp '/m t/boot/efi/EFI/debian/grubx64.efi' '/m t/boot/efi/EFI/boot/bootx64.efi'\n".into(),
            "umount '/m t/boot/efi'\n".into(),
            format!("# the mount point taken away again when this stage made it\nsh -c {}\n", scripts[1]),
        ];
        assert_eq!(steps[..want.len()], want);
        // Then os-prober off and update-grub.
        assert_eq!(steps.len(), want.len() + 2, "{steps:#?}");
        assert_eq!(ours(&b.problems), [""; 0]);
    }

    /// GRUB goes on each disk with a boot-pool vdev, all of a disk's ESPs
    /// after the disk itself; disks of other pools get none.
    #[test]
    fn disks_with_a_boot_pool_vdev() {
        // autorewritten
        let vfat_member = r#"{"type": "vfat", "label": "boot-pool"}"#;
        let labelled = |label: &str| format!(r#"{{"type": "zfs_member", "label": "{label}"}}"#);
        let other = r#"{"type": "zfs_member", "pool_name": "tank", "label": "boot-pool"}"#;
        let whole = r#"{"name": "vdf", "size_bytes": 1000000000, "content": {"type": "zfs_member", "pool_name": "boot-pool"}}"#;
        let disks = [
            // Two ESPs, one with its type in capitals, after the vdev.
            disk(
                "vdb",
                &[("zfs", BOOT_POOL), (ESP, FAT), (&ESP.to_uppercase(), FAT)],
            ),
            boot_disk("vda"),
            // The label is the pool's name where the dump has no other.
            disk("vdc", &[("zfs", &labelled("boot-pool"))]),
            disk(
                "vdd",
                &[(ESP, FAT), ("zfs", other), ("zfs", &labelled("boot-pool2"))],
            ),
            disk("vde", &[(ESP, vfat_member)]),
            whole.into(),
        ];
        let b = plan(RELEASE, NO_BES, &disks);
        assert_eq!(
            installed_on(&b),
            [
                "/dev/sdb",
                "/dev/sdb2",
                "/dev/sdb3",
                "/dev/sda",
                "/dev/sda2",
                "/dev/sdc",
                "/dev/sdf"
            ]
        );
        assert_eq!(
            ours(&b.notes),
            [
                "TrueNAS: 0 boot environments restored (active unknown); GRUB reinstalled on 4 disks and 3 ESPs, its menu rebuilt",
                "TrueNAS: each boot environment's initrd came back with it; none is rebuilt",
            ]
        );
        assert_eq!(ours(&b.problems), [""; 0]);
    }

    /// Of two disks with one name (a damaged dump), GRUB goes on the first,
    /// whichever holds the vdev.
    #[test]
    fn two_disks_with_one_name() {
        let disks = [disk("vda", &[(ESP, FAT)]), boot_disk("vda")];
        let b = plan(RELEASE, NO_BES, &disks);
        assert_eq!(installed_on(&b), ["/dev/sda", "/dev/sda1"]);
    }

    /// An ESP without a FAT is left alone, and said before the other notes.
    #[test]
    fn esp_without_fat() {
        // autorewritten
        let disks = [disk(
            "vda",
            &[
                (ESP, "null"),
                (ESP, r#"{"type": "ext4"}"#),
                ("zfs", BOOT_POOL),
            ],
        )];
        let b = plan(RELEASE, NO_BES, &disks);
        assert_eq!(installed_on(&b), ["/dev/sda"]);
        assert_eq!(
            ours(&b.notes)[..3],
            [
                "TrueNAS: vda1 (the ESP of vda) holds no FAT file system on the source; left as it is",
                "TrueNAS: vda2 (the ESP of vda) holds no FAT file system on the source; left as it is",
                "TrueNAS: 0 boot environments restored (active unknown); GRUB reinstalled on 1 disk, its menu rebuilt",
            ]
        );
    }

    /// Each refusal, the release's first; what can be planned still is.
    #[test]
    fn refusals_of_disks() {
        // autorewritten
        let two = [boot_disk("vda"), boot_disk("vdb")];
        let b = plan_to("/t", &dump("null", NO_BES, &two, ""), "vdb:sda");
        assert_eq!(
            ours(&b.problems),
            [
                "TrueNAS: the dump names no TrueNAS release (/etc/version wasn't read); bko-holt load supports TrueNAS 25.10 only",
                "TrueNAS: vda holds a boot-pool vdev but has no target, so GRUB can't be installed on it",
            ]
        );
        assert_eq!(installed_on(&b), ["/dev/sda", "/dev/sda2"]);

        let b = plan(RELEASE, NO_BES, &[disk("vda", &[(ESP, FAT)])]);
        assert_eq!(
            ours(&b.problems),
            [
                "TrueNAS: no disk of the layout holds a boot-pool vdev, so there's nowhere to install GRUB"
            ]
        );
        // os-prober off and update-grub.
        assert_eq!(steps(&b).len(), 2);
        assert!(
            ours(&b.notes)[0].contains("GRUB reinstalled on 0 disks, its menu rebuilt"),
            "{:?}",
            b.notes
        );
    }

    #[test]
    fn releases() {
        // autorewritten
        for (product, supported) in [
            ("TrueNAS 25.10", true),
            ("TrueNAS 25.10.0", true),
            ("TrueNAS 25.10-BETA.1", false),
            ("TrueNAS 25.100", false),
            ("TrueNAS 25.04.2", false),
            ("TrueNAS  25.10", false),
            ("25.10.8", false),
            ("", false),
        ] {
            let b = plan(&format!("{product:?}"), NO_BES, &[boot_disk("vda")]);
            let refused = format!(
                "TrueNAS: the source is {product}; bko-holt load supports TrueNAS 25.10 only"
            );
            let want: &[&str] = if supported { &[] } else { &[&refused] };
            assert_eq!(ours(&b.problems), want, "{product:?}");
        }
    }

    /// The note's numbers, and the active BE: by its version, else its name.
    #[test]
    fn restored_note() {
        // autorewritten
        for (bes, said) in [
            (
                r#"{"name": "a", "version": "1", "active": true}"#,
                "1 boot environment restored (active 1)",
            ),
            (
                r#"{"name": "a", "active": false}, {"name": "b", "version": null, "active": true}, {"name": "c", "version": "3", "active": true}"#,
                "3 boot environments restored (active b)",
            ),
            (
                r#"{"active": true}, {"name": "b", "active": "true"}"#,
                "2 boot environments restored (active unknown)",
            ),
        ] {
            let tn = format!(r#"{{"bes": [{bes}]}}"#);
            let b = plan(RELEASE, &tn, &[boot_disk("vda")]);
            let want =
                format!("TrueNAS: {said}; GRUB reinstalled on 1 disk and 1 ESP, its menu rebuilt");
            assert_eq!(ours(&b.notes)[0], want);
        }
    }

    /// Any object as boot.truenas makes it a `TrueNAS`; os.product doesn't.
    #[test]
    fn told_by_boot_truenas() {
        // autorewritten
        for (tn, is_truenas) in [
            ("{}", true),
            ("null", false),
            ("[]", false),
            ("true", false),
        ] {
            let b = plan(RELEASE, tn, &[boot_disk("vda")]);
            assert_eq!(!ours(&b.notes).is_empty(), is_truenas, "{tn}");
        }
    }

    /// boot-pool must keep its name on a `TrueNAS`, and only that pool there.
    #[test]
    fn pool_names() {
        // autorewritten
        let pool = |name: &str| {
            format!(
                r#"{{"name": "{name}", "vdevs": {{"name": "{name}", "vdevs": {{"{name}": {{"vdevs": {{"/dev/vda3": {{"vdev_type": "disk", "path": "/dev/vda3"}}}}}}}}}}}}"#
            )
        };
        let refused = "TrueNAS: boot-pool can't be renamed (its GRUB script names it), but a pool of that name is imported here; export it (or restore from another rescue system) first";
        for (tn, name, here, want) in [
            (NO_BES, "boot-pool", "boot-pool_bko", &[refused][..]),
            (NO_BES, "boot-pool", "boot-pool", &[]),
            (NO_BES, "tank", "tank_bko", &[]),
            ("null", "boot-pool", "boot-pool_bko", &[]),
        ] {
            let mapping = Mapping {
                pool_names: vec![(name.into(), here.into())],
                ..onto("vda:sda")
            };
            let layout = dump(RELEASE, tn, &[boot_disk("vda")], &pool(name));
            let b = build(&layout, &Options::new("l.json"), &mapping);
            assert_eq!(ours(&b.problems), want, "{tn} {name} {here}");
            // (The pool's name was looked at: it was made.)
            let made = |c: &Cmd| c.argv.starts_with(&["zpool".into(), "create".into()]);
            assert!(
                b.stages.iter().any(|(_, cmds)| cmds.iter().any(made)),
                "{name}"
            );
        }
    }
}
