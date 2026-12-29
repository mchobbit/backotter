//! Red Hat's mkinitrd (nash) in load's boot stage (docs/design/pclinuxos.md):
//! each kernel's /boot/initrd-K.img made again in the chroot by the command
//! a kernel update runs through installkernel (its INITRDOPTS last), from
//! `/lib/modules` and not from grub.cfg's entries, as bootloader-config's
//! rebuild-initrds does (which also leaves an .old copy of each).  mkinitrd
//! reads /'s type, options and device from the target's /etc/fstab, which
//! --reformat's rewrite has changed by then, and the drivers from the
//! chroot's /sys, which is this machine's.  A / on LUKS, LVM or md is
//! refused by name: the installer makes none, and no test has proven the
//! image mkinitrd makes for one in the chroot.  Where dracut made the images
//! that boot (`PCLinuxOS`'s repository has it), each of its images is made
//! again by dracut, under the name it has.

use super::commands::{Builder, Cmd, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB};
use crate::boot::MKINITRD_RH;
use crate::json::Value;
use std::path::Path;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// `mkinitrd -f` for one kernel, `sh -c MKINITRD_ONE sh KVER`, as
/// installkernel's bootloader-config runs it.  A kernel whose modules are
/// gone (a removed one's directory with only depmod's indexes) keeps its
/// restored image.  Nothing outside /boot may change, as the restored tree
/// is the source's:
/// - mkinitrd 6.0.93 unpacks the kbd package's delete.map.gz beside itself
///   and then removes delete.map: the directory gets back the mtime it had,
///   and a delete.map of the owner's is kept aside meanwhile;
/// - what it runs writes the blkid cache, /etc/blkid/blkid.tab, anew with
///   this machine's devices under their names here (seen on the pclinuxos
///   guest; `BLKID_FILE` in the environment doesn't stop it), so an empty tmpfs
///   is over /etc/blkid meanwhile (where that mount fails, mkinitrd runs
///   without it).
///
/// The directory's mtime is kept in it, as `.delete.map.bko-holt` (made in
/// /tmp, then renamed in, once the owner's delete.map is aside), and taken
/// out again last.  A kill while mkinitrd runs (bko-holt's SIGKILL after a
/// stop, a power cut) leaves it, the owner's file aside and mkinitrd's
/// delete.map (audit mut-9b): with it there, a run again is a rerun, which
/// removes that delete.map first, puts nothing aside again (what is aside
/// is the owner's) and keeps the first run's mtime.  Without it, a
/// delete.map.bko-holt already there is the owner's too (a stop before the
/// mark was made, or an older bko-holt's kill): it isn't overwritten.
///
/// Its variables: k the kernel, c installkernel's settings, m delete.map, q
/// the kept mtime's file, w set when there is an mtime to give back, o when
/// there is an owner's file to put back, b when the tmpfs is mounted, s the
/// exit status (mkinitrd's, or 1 where only the putting back failed).
pub(crate) const MKINITRD_ONE: &str = concat!(
    r#"k=$1; "#,
    r#"[ -d "/lib/modules/$k/kernel" ] || { echo "kernel $k has no modules: its restored /boot/initrd-$k.img stays"; exit 0; }; "#,
    r#"INITRDOPTS=; c=/etc/sysconfig/installkernel; [ ! -f "$c" ] || . "$c"; "#,
    // Keep the owner's delete.map and the directory's mtime.
    r#"m=/usr/lib/kbd/keymaps/i386/include/delete.map; q=${m%/*}/.delete.map.bko-holt; w=; o=; "#,
    r#"if [ -f "$m.gz" ]; then "#,
    r#"if [ -e "$q" ]; then rm -f "$m" || exit; "#,
    r#"else w=$(mktemp) && touch -r "${m%/*}" "$w" || exit; "#,
    r#"if [ ! -e "$m.bko-holt" ] && [ ! -L "$m.bko-holt" ] && { [ -e "$m" ] || [ -L "$m" ]; }; then mv "$m" "$m.bko-holt" || exit; fi; "#,
    r#"mv -f "$w" "$q" || exit; fi; "#,
    r#"w=1; [ ! -e "$m.bko-holt" ] && [ ! -L "$m.bko-holt" ] || o=1; fi; "#,
    // The image, with the blkid cache covered.
    r#"b=; [ ! -d /etc/blkid ] || { mount -n -t tmpfs tmpfs /etc/blkid && b=1; }; "#,
    r#"mkinitrd -f "/boot/initrd-$k.img" "$k" $INITRDOPTS; s=$?; "#,
    r#"[ -z "$b" ] || umount -n /etc/blkid || umount -n -l /etc/blkid; "#,
    // Put back what was kept, the mtime last: the rename before it sets one.
    r#"[ -z "$o" ] || mv -f "$m.bko-holt" "$m" || [ "$s" -ne 0 ] || s=1; "#,
    r#"[ -z "$w" ] || { w=$(mktemp) && mv -f "$q" "$w" && touch -r "$w" "${m%/*}" && rm -f "$w"; } || [ "$s" -ne 0 ] || s=1; "#,
    r#"exit "$s""#,
);

/// The kernels whose image load makes again: the dump's images the
/// generator made (mkinitrd, or dracut where it made the ones that boot)
/// whose kernel has its modules; and (kernel, why) for those it leaves as
/// restored.
pub(crate) fn kernels(layout: &Value) -> (Vec<String>, Vec<(String, &'static str)>) {
    // autorewritten
    let dracut = layout.str_at(&["boot", "initramfs", "generator"]) == Some("dracut");
    let has_modules = |kernel: &str| {
        layout
            .arr_at(&["boot", "kernels", "installed"])
            .iter()
            .any(|x| {
                x.get_str("version") == Some(kernel)
                    && x.get_bool("modules_installed") == Some(true)
            })
    };
    let (mut made, mut kept) = (Vec::new(), Vec::new());
    for image in layout.arr_at(&["boot", "initramfs", "mkinitrd_rh", "images"]) {
        let Some(k) = s(image, "kernel") else {
            continue;
        };
        let why_kept = if !crate::sys::safe_name(&k, b"._+~-") {
            Some("isn't a kernel version's name")
        } else if !has_modules(&k) {
            Some("has no modules in /lib/modules")
        } else {
            match (image.get_str("made_by"), dracut) {
                // One nobody could read is taken for mkinitrd's, which a
                // kernel update runs, unless dracut makes the images here.
                (Some("dracut"), true) | (Some("nash") | None, false) => None,
                (None, true) => Some("has an image that couldn't be read"),
                (Some("nash"), true) => Some("has an image mkinitrd made"),
                (Some("dracut"), false) => Some("has an image dracut made"),
                (Some(_), true) => Some("has an image dracut didn't make"),
                (Some(_), false) => Some("has an image mkinitrd didn't make"),
            }
        };
        match why_kept {
            None => made.push(k),
            Some(why) => kept.push((k, why)),
        }
    }
    (made, kept)
}

/// What an image's nash init (INIT) says of a / made TYPE: it mounts / as
/// the type its first mkrootdev line gives.
pub(crate) fn root_type_verdict(init: &str, ty: &str) -> Result<String, String> {
    // autorewritten
    let given = init
        .lines()
        .find_map(|l| l.trim().strip_prefix("mkrootdev "))
        .and_then(|args| args.split_whitespace().skip_while(|w| *w != "-t").nth(1));
    match given {
        Some(g) if g == ty => Ok(format!("its init mounts / as {ty} (mkrootdev -t)")),
        Some(g) => Err(format!("its init mounts / as {g} (mkrootdev -t), not {ty}")),
        // Or the line gives no type.
        None => Err(format!(
            "its init has no mkrootdev line, so it wouldn't know / is {ty}"
        )),
    }
}

/// Whether kernel K finds MODULE at boot from its image: in the image's
/// file LIST (mkinitrd keeps modules flat, lib/modules/K/NAME.ko.gz), or
/// built in (modules.builtin).  Neither is an error when K's tree has the
/// module (modules.dep), or REQUIRED (/'s own type); a driver K doesn't
/// have under that name is only said.
pub(crate) fn module_verdict(
    module: &str,
    list: &str,
    builtin: &str,
    dep: &str,
    required: bool,
) -> Result<String, String> {
    // autorewritten
    // The kernel's own two spellings (nvme-core.ko is nvme_core) made one.
    let wanted = module.replace('-', "_");
    let is = |path: &str| module_of(path).is_some_and(|m| m.replace('-', "_") == wanted);

    if list.lines().any(|l| l.contains("lib/modules/") && is(l)) {
        return Ok(format!("has {module}"));
    }
    if builtin.lines().any(is) {
        return Ok(format!("{module} is built into its kernel"));
    }
    // modules.dep's lines are "PATH: the paths it needs".
    let in_tree = || {
        dep.lines()
            .filter_map(|l| l.split_once(':'))
            .any(|(path, _)| is(path))
    };
    if required || in_tree() {
        Err(format!(
            "has no {module} module, and its kernel doesn't have it built in"
        ))
    } else {
        Ok(format!("{module}: its kernel has no module of that name"))
    }
}

/// The module whose file PATH names: the file name up to ".ko", which ends
/// it or has a suffix after it (.ko.gz).
fn module_of(path: &str) -> Option<&str> {
    let file = path.trim().rsplit('/').next()?;
    let (name, rest) = file.split_once(".ko")?;
    (rest.is_empty() || rest.starts_with('.')).then_some(name)
}

/// The modules of the drivers under the block device NAME ("vdb3"), the
/// disk's own first, then its controller's and the buses' above it, as
/// SYSFS (/sys) has them here: the rescue system, on the machine that will
/// boot.  Empty for a device without any.
pub(crate) fn disk_drivers(sysfs: &Path, name: &str) -> Vec<String> {
    // autorewritten
    let mut modules = Vec::new();
    let Ok(devices) = sysfs.join("devices").canonicalize() else {
        return modules;
    };
    let Ok(device) = sysfs.join("class/block").join(name).canonicalize() else {
        return modules;
    };
    // A disk's `device` is a directory above its own, so the walk up meets it.
    for dir in device
        .ancestors()
        .take_while(|d| *d != devices && d.starts_with(&devices))
    {
        let Ok(module) = dir.join("driver/module").canonicalize() else {
            continue;
        };
        let Some(m) = module.file_name().map(|m| m.to_string_lossy().into_owned()) else {
            continue;
        };
        if !modules.contains(&m) {
            modules.push(m);
        }
    }
    modules
}

impl Builder<'_> {
    pub(crate) fn is_pclinuxos(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("pclinuxos")
    }

    /// Whether the source's initramfs generator is Red Hat's mkinitrd.
    pub(crate) fn mkinitrd_rh(&self) -> bool {
        self.layout.str_at(&["boot", "initramfs", "generator"]) == Some(MKINITRD_RH)
    }

    /// The boot stage's mkinitrd, one command per kernel.
    pub(crate) fn mkinitrd_rh_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        if let Some(what) = self.root_on_a_stack() {
            self.problems.push(format!("PCLinuxOS's root is on {what}; bko-holt has no tested way to rebuild a mkinitrd (nash) image that opens it, so it won't restore this machine"));
            return Vec::new();
        }
        let made = self.kernels_or_problem("mkinitrd", "Red Hat's mkinitrd");
        let old: Vec<&str> = self
            .layout
            .arr(&["boot", "kernels", "old_copies"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if !old.is_empty() {
            self.notes.push(format!("mkinitrd: bootloader-config's .old copies in /boot ({}) came back as they were; this stage doesn't remake them", old.join(", ")));
        }
        made.iter()
            .map(|k| {
                Cmd::new(&["chroot", t, "sh", "-c", MKINITRD_ONE, "sh", k]).why(format!(
                    "kernel {k}'s initramfs, as installkernel has mkinitrd make it"
                ))
            })
            .collect()
    }

    /// Whether dracut made the `/boot/initrd-K.img` that boots, on a system
    /// with Red Hat's mkinitrd.
    pub(crate) fn mkinitrd_rh_images_of_dracut(&self) -> bool {
        self.layout.str_at(&["boot", "initramfs", "generator"]) == Some("dracut")
            && !self
                .layout
                .arr(&["boot", "initramfs", "mkinitrd_rh", "images"])
                .is_empty()
    }

    /// The boot stage's dracut there, one command per image it made: named,
    /// as GRUB's entries name `initrd-K.img` (`PCLinuxOS`'s `10_linux` takes it
    /// before `initramfs-K.img`, dracut's own name for a kernel's image).
    pub(crate) fn dracut_initrd_images(&mut self, t: &str) -> Vec<Cmd> {
        let made = self.kernels_or_problem("dracut", "dracut");
        made.iter()
            .map(|k| {
                let image = format!("/boot/initrd-{k}.img");
                self.dracut_one(t, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB, k, &image)
                    .why(format!("kernel {k}'s initramfs, under the name GRUB boots it by, with the restored image's modules and resume"))
            })
            .collect()
    }

    /// The kernels whose image is made again (`kernels`), with a note for
    /// each one left as restored, and a problem when there is none to make.
    /// TOOL starts these lines; MAKER is what the problem calls it.
    fn kernels_or_problem(&mut self, tool: &str, maker: &str) -> Vec<String> {
        // autorewritten
        let (made, kept) = kernels(&self.layout.v);
        for (k, why) in kept {
            self.notes.push(format!(
                "{tool}: kernel {k} {why}; its restored image stays"
            ));
        }
        if made.is_empty() {
            self.problems.push(format!("{tool}: no kernel in /boot has an initrd-K.img that {maker} made and modules to make it again from"));
        }
        made
    }

    /// What / is on that a nash image has to open or assemble first (LUKS,
    /// LVM, md RAID; "LVM on LUKS"), or None: anywhere in the stack under
    /// fstab's / by the device it resolves to (else the mount's), and under
    /// every device of its btrfs.  Where neither says which device it is,
    /// the name fstab gives it may tell.
    fn root_on_a_stack(&self) -> Option<String> {
        // autorewritten
        let entry_of_root = |section: &str, key: &str| {
            self.layout
                .arr(&["storage", section])
                .iter()
                .find(|e| e.get_str(key) == Some("/"))
        };
        let line = entry_of_root("fstab", "file");
        let Some(root) = line
            .and_then(|l| s(l, "resolves_to"))
            .or_else(|| s(entry_of_root("mounts", "target")?, "device"))
        else {
            let spec = line?.get_str("spec")?;
            return if spec.starts_with("/dev/mapper/") {
                Some("LUKS or LVM".into())
            } else if spec.starts_with("/dev/md") {
                Some("md RAID".into())
            } else {
                None
            };
        };

        let mut kinds: Vec<&str> = Vec::new();
        for name in self.stack_under(root) {
            let kind = self.layout.device(&name).and_then(stack_kind);
            kinds.extend(kind.filter(|k| !kinds.contains(k)));
        }
        (!kinds.is_empty()).then(|| kinds.join(" on "))
    }

    /// ROOT, the other devices of its btrfs, and all that these are on, each
    /// once and the nearest first.
    fn stack_under(&self, root: String) -> Vec<String> {
        // autorewritten
        let btrfs = self.btrfs_fs_on(&root);
        let mut todo = std::collections::VecDeque::from([root]);
        todo.extend(
            btrfs
                .iter()
                .flat_map(|fs| fs.arr_at(&["devices"]))
                .filter_map(|d| s(d, "device").or_else(|| d.as_str().map(str::to_string))),
        );
        let mut found = Vec::new();
        while let Some(name) = todo.pop_front() {
            if found.contains(&name) {
                continue;
            }
            todo.extend(self.layout.slaves(&name));
            // A partition of an array is on the array.
            let has_it = |array: &&Value| {
                array
                    .arr_at(&["partitions"])
                    .iter()
                    .any(|p| p.get_str("name") == Some(&name))
            };
            let arrays = self.layout.arr(&["storage", "md_arrays"]).iter();
            todo.extend(arrays.filter(has_it).filter_map(|a| s(a, "name")));
            found.push(name);
        }
        found
    }
}

/// What a nash image would have to do for DEVICE, a dump's entry: open it
/// (LUKS, LVM) or assemble it (md RAID); None for a plain one.
fn stack_kind(device: &Value) -> Option<&'static str> {
    // autorewritten
    let is_dm = |target: &str, uuid: &str| {
        device.str_at(&["dm", "target"]) == Some(target)
            || device
                .str_at(&["dm", "dm_uuid"])
                .is_some_and(|u| u.starts_with(uuid))
    };
    if is_dm("crypt", "CRYPT-") {
        Some("LUKS")
    } else if is_dm("lvm", "LVM-") {
        Some("LVM")
    } else if device.get("md").is_some_and(|md| !md.is_null()) {
        Some("md RAID")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tree;

    /// The end of the init mkinitrd 6.0.93 wrote on pclinuxos-bios.
    const INIT: &str = "#!/bin/nash\n\nmount -t proc /proc /proc\nmodprobe -q xfs\nmkblkdevs\nnash-resume\necho Creating root device.\nmkrootdev -t xfs -o defaults,rw,ro UUID=f015415f-9ec3-4878-b0b7-e23931afd0b5\necho Mounting root filesystem.\nmount /sysroot\nsetuproot\nswitchroot\n";
    /// Some of that image's files, and of its kernel's own lists.
    const LIST: &str = "sbin/modprobe\nlib/modules\nlib/modules/6.18.64-pclos1\nlib/modules/6.18.64-pclos1/virtio.ko.gz\nlib/modules/6.18.64-pclos1/virtio_blk.ko.gz\nlib/modules/6.18.64-pclos1/vivaldi-fmap.ko.gz\nlib/modules/6.18.64-pclos1/xfs.ko.gz\nbin/nash\ninit\n";
    const BUILTIN: &str = "kernel/fs/ext4/ext4.ko\nkernel/drivers/nvme/host/nvme-core.ko\nkernel/drivers/nvme/host/nvme.ko\n";
    const DEP: &str = "kernel/fs/xfs/xfs.ko.gz:\nkernel/fs/f2fs/f2fs.ko.gz: kernel/lib/lz4/lz4_compress.ko.gz\nkernel/drivers/block/virtio_blk.ko.gz: kernel/drivers/virtio/virtio.ko.gz\nkernel/drivers/scsi/megaraid/megaraid_sas.ko.gz:\n";

    #[test]
    fn nash_mounts_the_type_it_is_given() {
        assert_eq!(
            root_type_verdict(INIT, "xfs"),
            Ok("its init mounts / as xfs (mkrootdev -t)".into())
        );
        assert_eq!(
            root_type_verdict(INIT, "ext4"),
            Err("its init mounts / as xfs (mkrootdev -t), not ext4".into())
        );
        assert!(
            root_type_verdict("#!/bin/nash\nmkrootdev UUID=x\n", "ext4")
                .unwrap_err()
                .contains("no mkrootdev line")
        );
    }

    /// In the image (flat, gzipped, either spelling), built in, or missing:
    /// an error for /'s own type and for a driver the kernel could have
    /// given it, said for one the kernel doesn't have.
    #[test]
    fn a_module_in_the_image_or_the_kernel() {
        let v = |m: &str, required: bool| module_verdict(m, LIST, BUILTIN, DEP, required);
        assert_eq!(v("xfs", true), Ok("has xfs".into()));
        assert_eq!(v("vivaldi_fmap", false), Ok("has vivaldi_fmap".into()));
        assert_eq!(v("ext4", true), Ok("ext4 is built into its kernel".into()));
        for nvme in ["nvme", "nvme_core"] {
            assert_eq!(
                v(nvme, false),
                Ok(format!("{nvme} is built into its kernel"))
            );
        }
        for (m, required) in [("f2fs", true), ("btrfs", true), ("megaraid_sas", false)] {
            assert_eq!(
                v(m, required),
                Err(format!(
                    "has no {m} module, and its kernel doesn't have it built in"
                ))
            );
        }
        assert_eq!(
            v("pcieportdrv", false),
            Ok("pcieportdrv: its kernel has no module of that name".into())
        );
        // Not by a part of a name, nor by a file that isn't a module's.
        assert!(module_verdict("virtio_b", LIST, "", DEP, true).is_err());
        assert!(module_verdict("modprobe", LIST, "", "", true).is_err());
    }

    /// virtio's and `NVMe`'s sysfs: the disk's driver, then its PCI device's;
    /// a partition's disk is above it; nothing for a name not there.
    #[test]
    fn the_drivers_under_a_disk() {
        let t = Tree::new("mkinitrd-rh-drivers");
        let pci = "/sys/devices/pci0000:00";
        for (dev, driver, module) in [
            ("0000:00:03.0/virtio1", "virtio_blk", "virtio_blk"),
            ("0000:00:03.0", "virtio-pci", "virtio_pci"),
            ("0000:00:04.0", "nvme", "nvme"),
        ] {
            t.symlink(
                &format!("{pci}/{dev}/driver"),
                &t.p(&format!("/sys/bus/drivers/{driver}")).to_string_lossy(),
            )
            .dir(&format!("/sys/module/{module}"))
            .symlink(
                &format!("/sys/bus/drivers/{driver}/module"),
                &format!("../../../module/{module}"),
            );
        }
        for (name, at) in [
            ("vdb3", "0000:00:03.0/virtio1/block/vdb/vdb3"),
            ("nvme0n1p2", "0000:00:04.0/nvme/nvme0/nvme0n1/nvme0n1p2"),
        ] {
            t.dir(&format!("{pci}/{at}")).symlink(
                &format!("/sys/class/block/{name}"),
                &t.p(&format!("{pci}/{at}")).to_string_lossy(),
            );
        }
        let sysfs = t.p("/sys");
        assert_eq!(disk_drivers(&sysfs, "vdb3"), ["virtio_blk", "virtio_pci"]);
        assert_eq!(disk_drivers(&sysfs, "nvme0n1p2"), ["nvme"]);
        assert!(disk_drivers(&sysfs, "dm-0").is_empty());
    }
}
