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
/// The directory's mtime is kept as that of a mark in it, put there before
/// anything else changes and taken out last: `.delete.map.bko-holt.owner`
/// where there is a file of the owner's, else `.delete.map.bko-holt.none`.
/// It gets that mtime in /tmp and is renamed in, so a half-made one is never
/// in the directory (unless /tmp is another filesystem).  A kill (bko-holt's
/// SIGKILL after a stop, a power cut) leaves the mark, and a run again is
/// then a rerun, which keeps the first run's mtime:
/// - with delete.map.bko-holt there, or without an owner's file, a
///   delete.map is mkinitrd's (audit mut-9b) and is removed;
/// - with the owner's mark and nothing aside, delete.map is the owner's, not
///   yet put aside or already put back: it is put aside (again).
///
/// Taking the mark out changes the directory's mtime, so the mark goes to
/// /tmp and is removed there once the mtime is back.  One found there, with
/// none in the directory, is from a kill between the two: the directory gets
/// its mtime first.
///
/// An older bko-holt's mark, `.delete.map.bko-holt`, doesn't say whether
/// there is an owner's file, so it is renamed to the one that fits.  With
/// nothing aside, a delete.map is taken for mkinitrd's only if it is root's
/// and just what delete.map.gz unpacks to.  So an owner's file that is the
/// same is lost there, and one mkinitrd had only begun to write stays.
///
/// Without a mark, a delete.map.bko-holt already there is the owner's too (an
/// older bko-holt's kill): it isn't overwritten, and it ends as delete.map,
/// over one that is there.
///
/// Its variables: k the kernel, c installkernel's settings, d the directory,
/// m delete.map, a the owner's put aside, q the mark, t the mark in /tmp, w
/// set when there is an mtime to give back, o when there is an owner's file
/// to put back, b when the tmpfs is mounted, s the exit status (mkinitrd's,
/// or 1 where only the putting back failed).
pub(crate) const MKINITRD_ONE: &str = concat!(
    r#"k=$1; "#,
    r#"[ -d "/lib/modules/$k/kernel" ] || { echo "kernel $k has no modules: its restored /boot/initrd-$k.img stays"; exit 0; }; "#,
    r#"INITRDOPTS=; c=/etc/sysconfig/installkernel; [ ! -f "$c" ] || . "$c"; "#,
    // Keep the owner's delete.map and the directory's mtime.
    r#"d=/usr/lib/kbd/keymaps/i386/include; m=$d/delete.map; a=$m.bko-holt; "#,
    r#"q=$d/.delete.map.bko-holt; t=/tmp/.delete.map.bko-holt; w=; o=; "#,
    r#"has() { [ -e "$1" ] || [ -L "$1" ]; }; "#,
    r#"roots() { [ -f "$1" ] && [ ! -L "$1" ] && [ -O "$1" ]; }; "#,
    r#"unpacked() { roots "$m" && gzip -dc "$m.gz" | cmp -s - "$m"; }; "#,
    r#"if [ -f "$m.gz" ]; then "#,
    // In /tmp what isn't a file of root's is someone else's: it stays, and
    // the mark gets another name.
    r#"while has "$t" && ! roots "$t"; do t=$t.; done; "#,
    // An older bko-holt's mark.
    r#"if [ -e "$q" ]; then "#,
    r#"if has "$a" || { has "$m" && ! unpacked; }; then mv "$q" "$q.owner"; else mv "$q" "$q.none"; fi || exit; fi; "#,
    r#"if [ -e "$q.owner" ] || [ -e "$q.none" ]; then "#,
    r#"if has "$a" || [ -e "$q.none" ]; then rm -f "$m" || exit; fi; "#,
    r#"else [ ! -e "$t" ] || touch -r "$t" "$d" || exit; "#,
    r#"rm -f "$t.new" && touch -r "$d" "$t.new" || exit; "#,
    r#"if has "$m" || has "$a"; then mv "$t.new" "$q.owner"; else mv "$t.new" "$q.none"; fi || exit; fi; "#,
    r#"w=1; if [ -e "$q.owner" ]; then o=1; q=$q.owner; has "$a" || mv "$m" "$a" || exit; else q=$q.none; fi; fi; "#,
    // The image, with the blkid cache covered.
    r#"b=; [ ! -d /etc/blkid ] || { mount -n -t tmpfs tmpfs /etc/blkid && b=1; }; "#,
    r#"mkinitrd -f "/boot/initrd-$k.img" "$k" $INITRDOPTS; s=$?; "#,
    r#"[ -z "$b" ] || umount -n /etc/blkid || umount -n -l /etc/blkid; "#,
    // Put back what was kept, the mtime last: the rename before it sets one.
    r#"[ -z "$o" ] || mv -f "$a" "$m" || [ "$s" -ne 0 ] || s=1; "#,
    r#"[ -z "$w" ] || { mv -f "$q" "$t" && touch -r "$t" "$d" && rm -f "$t"; } || [ "$s" -ne 0 ] || s=1; "#,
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
    use crate::json::parse;
    use crate::load::Stage;
    use crate::load::commands::{Built, tests::built_from};
    use crate::testutil::Tree;

    /// The end of the init mkinitrd 6.0.93 wrote on pclinuxos-bios.
    const INIT: &str = "#!/bin/nash\n\nmount -t proc /proc /proc\nmodprobe -q xfs\nmkblkdevs\nnash-resume\necho Creating root device.\nmkrootdev -t xfs -o defaults,rw,ro UUID=f015415f-9ec3-4878-b0b7-e23931afd0b5\necho Mounting root filesystem.\nmount /sysroot\nsetuproot\nswitchroot\n";
    /// Some of that image's files, and of its kernel's own lists.
    const LIST: &str = "sbin/modprobe\nlib/modules\nlib/modules/6.18.64-pclos1\nlib/modules/6.18.64-pclos1/virtio.ko.gz\nlib/modules/6.18.64-pclos1/virtio_blk.ko.gz\nlib/modules/6.18.64-pclos1/vivaldi-fmap.ko.gz\nlib/modules/6.18.64-pclos1/xfs.ko.gz\nbin/nash\ninit\n";
    const BUILTIN: &str = "kernel/fs/ext4/ext4.ko\nkernel/drivers/nvme/host/nvme-core.ko\nkernel/drivers/nvme/host/nvme.ko\n";
    const DEP: &str = "kernel/fs/xfs/xfs.ko.gz:\nkernel/fs/f2fs/f2fs.ko.gz: kernel/lib/lz4/lz4_compress.ko.gz\nkernel/drivers/block/virtio_blk.ko.gz: kernel/drivers/virtio/virtio.ko.gz\nkernel/drivers/scsi/megaraid/megaraid_sas.ko.gz:\n";

    /// The pclinuxos corpus machine (/ on vda3, two kernels), each value at
    /// a PATH ("storage/fstab") replaced by a JSON text.
    fn pclinuxos_with(edits: &[(&str, &str)]) -> Built {
        // autorewritten
        let src = include_str!("../../tests/corpus/pclinuxos/src.json");
        let mut layout = parse(src).unwrap();
        for (path, json) in edits {
            let (parent, key) = path.rsplit_once('/').unwrap();
            let parent: Vec<&str> = parent.split('/').collect();
            layout
                .at_mut(&parent)
                .unwrap()
                .put(key, parse(json).unwrap());
        }
        built_from(&layout.compact(), &[])
    }

    /// The boot stage's commands that make an image: their words.
    fn image_commands(b: &Built) -> Vec<Vec<&str>> {
        // autorewritten
        let makes_one = |c: &&Cmd| {
            c.argv
                .iter()
                .any(|a| [MKINITRD_ONE, DRACUT_ONE_IMAGE].contains(&a.as_str()))
        };
        b.stage(Stage::Boot)
            .iter()
            .filter(makes_one)
            .map(|c| c.argv.iter().map(String::as_str).collect())
            .collect()
    }

    /// Those of LINES that start with TOOL.
    fn of<'a>(tool: &str, lines: &'a [String]) -> Vec<&'a str> {
        lines
            .iter()
            .map(String::as_str)
            .filter(|l| l.starts_with(tool))
            .collect()
    }

    #[test]
    fn nash_mounts_the_type_it_is_given() {
        // autorewritten
        let is_xfs = || Ok("its init mounts / as xfs (mkrootdev -t)".into());
        let no_line =
            || Err("its init has no mkrootdev line, so it wouldn't know / is xfs".to_string());
        assert_eq!(root_type_verdict(INIT, "xfs"), is_xfs());
        assert_eq!(
            root_type_verdict(INIT, "ext4"),
            Err("its init mounts / as xfs (mkrootdev -t), not ext4".into())
        );
        for (init, want) in [
            // No -t, nothing after it, another word, no line at all.
            ("#!/bin/nash\nmkrootdev UUID=x\n", no_line()),
            ("mkrootdev UUID=x -t\n", no_line()),
            ("mkrootdev -txfs UUID=x\n", no_line()),
            ("", no_line()),
            // An indented line, and one that only starts like it.
            ("if x\n\t mkrootdev -o ro -t xfs UUID=x\n", is_xfs()),
            ("mkrootdevs -t ext4 x\nmkrootdev -t xfs x\n", is_xfs()),
            ("echo mkrootdev -t ext4 x\nmkrootdev -t xfs x\n", is_xfs()),
            // The first line counts, and its first -t.
            (
                "mkrootdev -t xfs -t ext4 x\nmkrootdev -t ext4 x\n",
                is_xfs(),
            ),
            ("mkrootdev UUID=x\nmkrootdev -t xfs x\n", no_line()),
        ] {
            assert_eq!(root_type_verdict(init, "xfs"), want, "{init:?}");
        }
    }

    /// Which images are made again, and the reason each other one stays:
    /// the kernel's name comes first, then its modules, then who made it.
    #[test]
    fn the_kernels_whose_image_is_made_again() {
        // autorewritten
        let images = r#"[
            {"kernel": "nash", "made_by": "nash"},
            {"kernel": "dracut", "made_by": "dracut"},
            {"kernel": "unread", "made_by": null},
            {"kernel": "other", "made_by": "x"},
            {"made_by": "nash"},
            {"kernel": "6.1+a~b_c-d", "made_by": "nash"},
            {"kernel": "bare", "made_by": "nash"},
            {"kernel": "gone", "made_by": "x"},
            {"kernel": "a b", "made_by": "nash"},
            {"kernel": "../x", "made_by": "x"},
            {"kernel": "", "made_by": null}]"#;
        let installed = r#"[
            {"version": "nash", "modules_installed": true},
            {"version": "dracut", "modules_installed": true},
            {"version": "unread", "modules_installed": false},
            {"version": "unread", "modules_installed": true},
            {"version": "other", "modules_installed": true},
            {"version": "6.1+a~b_c-d", "modules_installed": true},
            {"version": "bare", "modules_installed": false},
            {"version": "a b", "modules_installed": true}]"#;
        let kernels_of = |generator: &str| {
            let layout = format!(
                r#"{{"boot": {{"initramfs": {{"generator": {generator}, "mkinitrd_rh": {{"images": {images}}}}}, "kernels": {{"installed": {installed}}}}}}}"#
            );
            kernels(&parse(&layout).unwrap())
        };
        let kept = |by_maker: &[(&str, &'static str)]| -> Vec<(String, &'static str)> {
            let always = [
                ("bare", "has no modules in /lib/modules"),
                ("gone", "has no modules in /lib/modules"),
                ("a b", "isn't a kernel version's name"),
                ("../x", "isn't a kernel version's name"),
                ("", "isn't a kernel version's name"),
            ];
            by_maker
                .iter()
                .chain(&always)
                .map(|(k, why)| (k.to_string(), *why))
                .collect()
        };

        // Any generator but dracut's is taken for mkinitrd.
        for generator in [r#""mkinitrd-rh""#, "null"] {
            let (made, left) = kernels_of(generator);
            assert_eq!(made, ["nash", "unread", "6.1+a~b_c-d"]);
            assert_eq!(
                left,
                kept(&[
                    ("dracut", "has an image dracut made"),
                    ("other", "has an image mkinitrd didn't make"),
                ])
            );
        }
        let (made, left) = kernels_of(r#""dracut""#);
        assert_eq!(made, ["dracut"]);
        assert_eq!(
            left,
            kept(&[
                ("nash", "has an image mkinitrd made"),
                ("unread", "has an image that couldn't be read"),
                ("other", "has an image dracut didn't make"),
                ("6.1+a~b_c-d", "has an image mkinitrd made"),
            ])
        );
        assert_eq!(kernels(&parse("{}").unwrap()), (vec![], vec![]));
    }

    /// In the image (flat, gzipped, either spelling), built in, or missing:
    /// an error for /'s own type and for a driver the kernel could have
    /// given it, said for one the kernel doesn't have.
    #[test]
    fn a_module_in_the_image_or_the_kernel() {
        // autorewritten
        let v = |m: &str, required: bool| module_verdict(m, LIST, BUILTIN, DEP, required);
        assert_eq!(v("xfs", true), Ok("has xfs".into()));
        for vivaldi in ["vivaldi_fmap", "vivaldi-fmap"] {
            assert_eq!(v(vivaldi, false), Ok(format!("has {vivaldi}")));
        }
        assert_eq!(v("ext4", true), Ok("ext4 is built into its kernel".into()));
        for nvme in ["nvme", "nvme_core", "nvme-core"] {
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
        // lz4_compress is in modules.dep only as what another one needs.
        for m in ["pcieportdrv", "lz4_compress"] {
            assert_eq!(
                v(m, false),
                Ok(format!("{m}: its kernel has no module of that name"))
            );
        }
        // Not by a part of a name, nor by a file that isn't a module's.
        assert!(module_verdict("virtio_b", LIST, "", DEP, true).is_err());
        assert!(module_verdict("modprobe", LIST, "", "", true).is_err());
    }

    /// Which lines of an image's list are the module xfs.
    #[test]
    fn a_modules_file_in_the_list() {
        // autorewritten
        for (line, is_xfs) in [
            ("lib/modules/K/xfs.ko", true),
            ("lib/modules/K/xfs.ko.zst", true),
            ("usr/lib/modules/K/kernel/fs/xfs.ko.gz", true),
            ("  lib/modules/K/xfs.ko  ", true),
            ("root/xfs.ko", false),
            ("lib/modules/K/xfs.kobject", false),
            ("lib/modules/K/xfs.ko/", false),
            ("lib/modules/K/xfs", false),
            ("lib/modules/K/XFS.ko", false),
        ] {
            let found = module_verdict("xfs", line, "", "", true);
            assert_eq!(found.is_ok(), is_xfs, "{line:?}: {found:?}");
        }
    }

    /// virtio's and `NVMe`'s sysfs: the disk's driver, then its PCI device's;
    /// a partition's disk is above it; nothing for a name not there.
    #[test]
    fn the_drivers_under_a_disk() {
        // autorewritten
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
        assert!(disk_drivers(&t.p("/none"), "vdb3").is_empty());
    }

    /// The walk up stays below /sys/devices, says a module once, where it
    /// is first met, and goes on past a driver that has none.
    #[test]
    fn the_walk_up_from_a_disk() {
        // autorewritten
        let t = Tree::new("mkinitrd-rh-walk");
        for (dir, module) in [
            ("/sys/devices", "top"),
            ("/sys/devices/bus", "sd_mod"),
            ("/sys/devices/bus/host", "ahci"),
            ("/sys/devices/bus/host/port", "gone"),
            ("/sys/devices/bus/host/port/sda", "sd_mod"),
            ("/elsewhere/sdb", "sd_mod"),
        ] {
            t.symlink(
                &format!("{dir}/driver/module"),
                &t.p(&format!("/sys/module/{module}")).to_string_lossy(),
            );
        }
        for module in ["top", "sd_mod", "ahci"] {
            t.dir(&format!("/sys/module/{module}"));
        }
        for (name, dir) in [
            ("sda", "/sys/devices/bus/host/port/sda"),
            ("sdb", "/elsewhere/sdb"),
        ] {
            t.symlink(
                &format!("/sys/class/block/{name}"),
                &t.p(dir).to_string_lossy(),
            );
        }
        assert_eq!(disk_drivers(&t.p("/sys"), "sda"), ["sd_mod", "ahci"]);
        assert!(disk_drivers(&t.p("/sys"), "sdb").is_empty());
    }

    /// mkinitrd's plan: a command for each kernel, a note for each image and
    /// .old copy that stays, a problem when no image is made.
    #[test]
    fn the_plan_with_mkinitrd() {
        // autorewritten
        let b = pclinuxos_with(&[
            (
                "boot/initramfs/mkinitrd_rh/images",
                r#"[{"kernel": "6.18.64-pclos1", "made_by": "nash"}, {"kernel": "6.18.66-pclos1", "made_by": "dracut"}]"#,
            ),
            ("boot/kernels/old_copies", r#"["a.old", 1, "b.old"]"#),
        ]);
        assert_eq!(
            image_commands(&b),
            [[
                "chroot",
                "/mnt/bko-target",
                "sh",
                "-c",
                MKINITRD_ONE,
                "sh",
                "6.18.64-pclos1"
            ]]
        );
        assert_eq!(
            of("mkinitrd: ", &b.notes),
            [
                "mkinitrd: kernel 6.18.66-pclos1 has an image dracut made; its restored image stays",
                "mkinitrd: bootloader-config's .old copies in /boot (a.old, b.old) came back as they were; this stage doesn't remake them",
            ]
        );
        assert!(of("mkinitrd: ", &b.problems).is_empty(), "{:?}", b.problems);

        let b = pclinuxos_with(&[("boot/initramfs/mkinitrd_rh/images", "[]")]);
        assert!(image_commands(&b).is_empty());
        assert!(of("mkinitrd: ", &b.notes).is_empty(), "{:?}", b.notes);
        assert_eq!(
            of("mkinitrd: ", &b.problems),
            [
                "mkinitrd: no kernel in /boot has an initrd-K.img that Red Hat's mkinitrd made and modules to make it again from"
            ]
        );
    }

    /// dracut's, where it made the images that boot: each by its own name.
    #[test]
    fn the_plan_with_dracut() {
        // autorewritten
        let dracut = ("boot/initramfs/generator", r#""dracut""#);
        let b = pclinuxos_with(&[
            dracut,
            (
                "boot/initramfs/mkinitrd_rh/images",
                r#"[{"kernel": "6.18.64-pclos1", "made_by": "nash"}, {"kernel": "6.18.66-pclos1", "made_by": "dracut"}]"#,
            ),
            ("boot/kernels/old_copies", r#"["a.old"]"#),
        ]);
        assert_eq!(
            image_commands(&b),
            [[
                "chroot",
                "/mnt/bko-target",
                "sh",
                "-c",
                DRACUT_ONE_IMAGE,
                "sh",
                "6.18.66-pclos1",
                "/boot/initrd-6.18.66-pclos1.img"
            ]]
        );
        assert_eq!(
            of("dracut: ", &b.notes),
            ["dracut: kernel 6.18.64-pclos1 has an image mkinitrd made; its restored image stays"]
        );
        assert!(of("mkinitrd: ", &b.notes).is_empty(), "{:?}", b.notes);
        assert!(of("dracut: ", &b.problems).is_empty(), "{:?}", b.problems);

        // The corpus's images are both mkinitrd's.
        let b = pclinuxos_with(&[dracut]);
        assert!(image_commands(&b).is_empty());
        assert_eq!(
            of("dracut: ", &b.problems),
            [
                "dracut: no kernel in /boot has an initrd-K.img that dracut made and modules to make it again from"
            ]
        );
    }

    /// A / on LUKS, LVM or md is refused, by all it stands on from the top
    /// down, and then nothing else is said or run of mkinitrd.
    #[test]
    fn a_root_on_a_stack_is_refused() {
        // autorewritten
        let what = |fstab: &str, storage: &[(&str, &str)]| -> Option<String> {
            let mut edits = vec![
                ("storage/fstab", fstab),
                ("storage/mounts", r#"[{"target": "/", "device": "crypt"}]"#),
                ("boot/kernels/old_copies", r#"["a.old"]"#),
                (
                    "storage/dm_devices",
                    r#"[
                    {"name": "crypt", "dm": {"target": "crypt"}, "slaves": ["vda3"]},
                    {"name": "crypt2", "dm": {"dm_uuid": "CRYPT-LUKS2-x"}, "slaves": ["lv2"]},
                    {"name": "lv", "dm": {"target": "lvm"}, "slaves": ["crypt"]},
                    {"name": "lv2", "dm": {"dm_uuid": "LVM-x"}, "slaves": ["crypt", "crypt2"]},
                    {"name": "linear", "dm": {"target": "linear", "dm_uuid": "x"}, "md": null, "slaves": ["vda3"]},
                    {"name": "two", "slaves": ["lv2", "md0"]},
                    {"name": "on_part", "dm": {"target": "linear"}, "slaves": ["md0p1"]}]"#,
                ),
                (
                    "storage/md_arrays",
                    r#"[{"name": "md0", "md": {"members": [{"device": "lv"}]}, "slaves": ["vda3"], "partitions": [{"name": "md0p1"}]}]"#,
                ),
            ];
            edits.extend(storage);
            let b = pclinuxos_with(&edits);
            let refused = b.problems.iter().find_map(|p| {
                p.strip_prefix("PCLinuxOS's root is on ")?
                    .strip_suffix("; bko-holt has no tested way to rebuild a mkinitrd (nash) image that opens it, so it won't restore this machine")
            });
            let planned = image_commands(&b).len() + of("mkinitrd: ", &b.notes).len();
            assert_eq!(planned, if refused.is_some() { 0 } else { 3 }, "{fstab}");
            refused.map(str::to_string)
        };
        let on = |device: &str| {
            format!(
                r#"[{{"file": "/home", "resolves_to": "crypt"}}, {{"file": "/", "spec": "/dev/mapper/x", "resolves_to": "{device}"}}]"#
            )
        };
        for (device, want) in [
            ("vda3", None),
            ("linear", None),
            ("crypt", Some("LUKS")),
            ("lv", Some("LVM on LUKS")),
            // A loop, and LUKS on both sides of the LVM: each named once.
            ("lv2", Some("LVM on LUKS")),
            ("crypt2", Some("LUKS on LVM")),
            // Two side by side come before what is under the first.
            ("two", Some("LVM on md RAID on LUKS")),
            // By the array's members, also from a partition of it.
            ("md0", Some("md RAID on LVM on LUKS")),
            ("md0p1", Some("md RAID on LVM on LUKS")),
            ("on_part", Some("md RAID on LVM on LUKS")),
        ] {
            assert_eq!(what(&on(device), &[]).as_deref(), want, "{device}");
        }
        // Every device of a btrfs, as a text or an object.
        for (devices, want) in [
            (r#"["vda3", "crypt"]"#, "LUKS"),
            (r#"["vda3", {"device": "lv"}]"#, "LVM on LUKS"),
        ] {
            let btrfs = format!(r#"[{{"devices": {devices}}}]"#);
            assert_eq!(
                what(&on("vda3"), &[("storage/btrfs", &btrfs)]).as_deref(),
                Some(want)
            );
        }
        // No device in fstab: the mount's; none there: the name.
        let by_spec = |spec: &str| format!(r#"[{{"file": "/", "spec": "{spec}"}}]"#);
        assert_eq!(what(&by_spec("UUID=x"), &[]).as_deref(), Some("LUKS"));
        for (spec, want) in [
            ("/dev/mapper/vg-root", Some("LUKS or LVM")),
            ("/dev/md0", Some("md RAID")),
            ("/dev/sda1", None),
        ] {
            assert_eq!(
                what(&by_spec(spec), &[("storage/mounts", "[]")]).as_deref(),
                want,
                "{spec}"
            );
        }
    }
}
