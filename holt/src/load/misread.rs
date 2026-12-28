//! What a dump read wrongly, refused before anything is written (audit
//! 2026-12-14: list A item 14, records-1, records-7, open-5).  Each of
//! these restores today only to fail after the wipe, or to come back other
//! than the source in a way the restored system trips over at boot:
//!
//! - A22 (list A item 14): a dump made before 7abd0f48 split an fstab line
//!   at a no-break or ideographic space in its mount point, so its `type`
//!   is a piece of the path (`/srv/a　b` read as `/srv/a`, type `b`).  The
//!   mount stage's `mount -t b` fails after partition and format.  A type
//!   that isn't among the filesystem types below is taken as such a misread
//!   (a static list, not the rescue system's /proc/filesystems: what the
//!   dump read doesn't change with the kernel load runs on).  Linux layouts
//!   only: the other systems' fstabs are read by their own code.
//! - records-1: a FAT label is in the OEM code page, which the dump doesn't
//!   record; it reads it as UTF-8 (bytes.rs `label`), and mkfs.fat, run
//!   with `LC_ALL=C`, refuses any label that isn't ASCII, after the wipe.
//!   Refused wherever the format stage would pass such a label to mkfs.fat.
//! - records-7: a label (ext, XFS, btrfs, swap and the rest) or an fstab
//!   mount point that isn't UTF-8 is read with U+FFFD in it, so it is made,
//!   or mounted, as other bytes than the source's.  Refused only where
//!   something the restored system reads at boot names it: fstab (its
//!   spec, or its mount point), crypttab, or a kernel command line or
//!   boot entry the dump recorded (`LABEL=`, `/dev/disk/by-label/`).
//!   Elsewhere it is a plan note: a label nothing names comes back as other
//!   bytes, which nothing looks for.  (The narrower of the two forms the
//!   batch plan offered: the owner hasn't chosen yet.)
//! - open-5: a stick backup reads fstab's kernel names (/dev/sda1) in the
//!   stick's own disk numbering, so the `/` line can resolve to another
//!   device than the root was found on; load would mount another
//!   filesystem at / (and the root's files onto it).  Refused where fstab's
//!   `/` line is a kernel name that resolves to another filesystem than the
//!   one the dump found mounted at /.  `source open` refuses such a stick
//!   backup itself now (source/open.rs `root_line`); this is for the dumps
//!   made before it, and for the stick's plain-disk path.
//!
//! All four are `dump_misread` problems (exit 4), with `what` saying which.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, Cmd};
use super::layout::all_devices;
use crate::json::Value;
use crate::mounts::unescape;

/// The replacement character a lossy decode leaves for bytes that aren't
/// UTF-8.
const LOST: char = '\u{fffd}';

/// The filesystem types an fstab line's type field can be on Linux:
/// those the kernel and mount(8) know, the FUSE ones (`fuse.*` too, see
/// `known_types`), the pseudo and network ones, and `auto`, `none`, `bind`.
#[rustfmt::skip] // (It would give each name a line.)
const KNOWN_TYPES: &[&str] = &[
    // On a device.
    "ext2", "ext3", "ext4", "ext4dev", "xfs", "btrfs", "vfat", "fat", "msdos",
    "umsdos", "exfat", "ntfs", "ntfs3", "ntfs-3g", "lowntfs-3g", "exfat-fuse",
    "f2fs", "jfs", "reiserfs", "reiser4", "nilfs2", "bcachefs", "hfs",
    "hfsplus", "apfs", "udf", "iso9660", "squashfs", "erofs", "cramfs",
    "romfs", "minix", "ufs", "zfs", "gfs2", "ocfs2", "qnx4", "qnx6", "sysv",
    "befs", "adfs", "affs", "hpfs", "omfs", "vxfs", "zonefs", "fuseblk",
    "swap", "hammer2", "redoxfs",
    // Memory, the kernel's own views, overlays and binds.
    "tmpfs", "ramfs", "proc", "sysfs", "devtmpfs", "devpts", "securityfs",
    "cgroup", "cgroup2", "pstore", "efivarfs", "bpf", "debugfs", "tracefs",
    "configfs", "fusectl", "mqueue", "hugetlbfs", "autofs", "binfmt_misc",
    "rpc_pipefs", "nfsd", "nsfs", "selinuxfs", "xenfs", "overlay", "overlayfs",
    "aufs", "bind", "rbind", "none", "auto", "ignore",
    // The network and the host's shares.
    "nfs", "nfs4", "cifs", "smb3", "smbfs", "ceph", "glusterfs", "lustre",
    "afs", "coda", "9p", "virtiofs", "vboxsf", "vmhgfs", "davfs", "sshfs",
    "fuse", "fuse3", "ecryptfs",
];

/// Whether fstab's type field TY names filesystem types only (mount(8)
/// takes a list: `udf,iso9660`).
pub(crate) fn known_types(ty: &str) -> bool {
    ty.split(',')
        .all(|t| KNOWN_TYPES.contains(&t) || t.starts_with("fuse.") || t.starts_with("fuse3."))
}

/// Whether SPEC is a disk's kernel name (/dev/sda1, /dev/vdb, /dev/nvme0n1p2,
/// /dev/mmcblk0p1): the names that depend on the order the kernel found
/// the disks in.
pub(crate) fn kernel_disk_name(spec: &str) -> bool {
    // autorewritten
    // (fstab's spec can stand in quotes.)
    let Some(name) = spec.trim_matches('"').strip_prefix("/dev/") else {
        return false;
    };
    let numbered = |rest: &str| rest.starts_with(|c: char| c.is_ascii_alphanumeric());
    !name.contains('/')
        && ["sd", "vd", "hd", "xvd", "nvme", "mmcblk"]
            .iter()
            .any(|driver| name.strip_prefix(driver).is_some_and(numbered))
}

/// The string V has at K.
fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// Whether FOUND is true of any string in V, at any depth.
fn any_string(v: &Value, found: &impl Fn(&str) -> bool) -> bool {
    match v {
        Value::Str(text) => found(text),
        Value::Arr(a) => a.iter().any(|x| any_string(x, found)),
        Value::Obj(o) => o.iter().any(|(_, x)| any_string(x, found)),
        _ => false,
    }
}

/// Whether TEXT names the label L (`LABEL=L`, `LABEL="L"`, a by-label link,
/// `root=LABEL=L`), as a whole word: up to the end, white space, a quote,
/// a comma or a colon (crypttab's `DEV:PATH` key).
fn names_label(text: &str, l: &str) -> bool {
    // autorewritten
    let ends = |rest: &str| {
        rest.is_empty()
            || rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '"' | ',' | ':'))
    };
    ["LABEL=", "LABEL=\"", "by-label/"].iter().any(|key| {
        text.match_indices(key).any(|(at, _)| {
            let named = &text[at + key.len()..];
            named.strip_prefix(l).is_some_and(ends)
        })
    })
}

impl Builder<'_> {
    /// What names the label L in the restored system: "fstab",
    /// "crypttab" or "the boot entries", or None.
    fn label_named_by(&self, l: &str) -> Option<&'static str> {
        // autorewritten
        // As the text is, or without fstab's escapes (`\040` for a space).
        let named = |text: &str| names_label(text, l) || names_label(&unescape(text), l);
        let any_named = |v: Option<&Value>| v.is_some_and(|v| any_string(v, &named));

        let mut fstab = self.layout.arr(&["storage", "fstab"]).iter();
        if fstab.any(|line| s(line, "spec").is_some_and(named)) {
            Some("fstab")
        } else if any_named(self.layout.v.at(&["storage", "crypttab"])) {
            Some("crypttab")
        } else if any_named(self.layout.v.get("boot")) {
            Some("the boot entries")
        } else {
            None
        }
    }

    /// A22: fstab's line at FILE, of type TY, from SRC, is mounted by the
    /// mount stage: a type that isn't one is a misread line.
    pub(crate) fn fstab_type_problem(&mut self, file: &str, ty: &str, src: &str) {
        // autorewritten
        // (The other systems' fstabs are read by their own code.)
        if self.fam.is_some() || known_types(ty) {
            return;
        }
        let text = format!(
            "fstab's {file} on {src} is of type {ty:?}, which isn't a filesystem type: \
             the dump misread the line (a bko-holt before 7abd0f48 split an fstab line at \
             a no-break or ideographic space in its mount point), and the mount stage \
             would fail after the disks are written; dump again with this bko-holt"
        );
        self.problem_once_coded(
            Problem::new(ProblemCode::DumpMisread, text)
                .with("what", "fs_type")
                .with("mount", file)
                .with("dev", src)
                .with("type", ty),
        );
    }

    /// records-7: fstab's mount point FILE, mounted by the mount stage, was
    /// read with bytes that aren't UTF-8.
    pub(crate) fn mount_point_problem(&mut self, file: &str, src: &str) {
        // autorewritten
        if !file.contains(LOST) {
            return;
        }
        let text = format!(
            "fstab's mount point {file:?} (on {src}) isn't UTF-8: the dump read it with \
             U+FFFD for the bytes it couldn't, so the restore would mount the filesystem at \
             another path than fstab's, and the backup's files under it would go onto the \
             filesystem below; rename the directory (and fstab's line) to UTF-8 on the \
             source and back up again"
        );
        self.problem_once_coded(
            Problem::new(ProblemCode::DumpMisread, text)
                .with("what", "mount_point")
                .with("mount", file)
                .with("dev", src),
        );
    }

    /// records-1 and records-7's labels, open-5's `/`, and the notes for
    /// the lossy text nothing names; after the stages are built (MADE:
    /// format with the stages before it, MOUNT the mount stage).
    pub(crate) fn misread_problems(&mut self, made: &[&[Cmd]], mount: &[Cmd]) {
        // autorewritten
        let layout = self.layout;
        for d in all_devices(&layout.v) {
            let content = |k| d.get("content").and_then(|c| s(c, k));
            let (Some(dev), Some(ty), Some(label)) =
                (s(d, "name"), content("type"), content("label"))
            else {
                continue;
            };
            // The format stage makes an `msdos` with mkfs.fat as it does a
            // `vfat` (commands.rs).
            if matches!(ty, "vfat" | "msdos") {
                self.fat_label_problem(dev, label, made);
            } else {
                self.lost_label_problem(dev, ty, label, made);
            }
        }
        self.lost_mount_point_notes(mount);
        self.root_line_problem();
    }

    /// records-1: mkfs.fat takes only ASCII under `LC_ALL=C`, and MADE gives
    /// it the LABEL of the FAT on DEV.
    fn fat_label_problem(&mut self, dev: &str, label: &str, made: &[&[Cmd]]) {
        // autorewritten
        let given_to_mkfs = |c: &Cmd| {
            c.argv.first().is_some_and(|tool| tool == "mkfs.fat")
                && c.argv.windows(2).any(|w| w == ["-n", label])
        };
        if label.is_ascii() || !made.iter().copied().flatten().any(given_to_mkfs) {
            return;
        }
        let lost = if label.contains(LOST) {
            ", U+FFFD for those it couldn't"
        } else {
            ""
        };
        let text = format!(
            "{dev}: the FAT's label {label:?} isn't ASCII: a FAT label is in the DOS code \
             page, which the dump doesn't record (it read the bytes as UTF-8{lost}), and \
             mkfs.fat refuses it, after the disks are written; give the source's FAT an \
             ASCII label (fatlabel) and back up again"
        );
        self.problem_once_coded(
            Problem::new(ProblemCode::DumpMisread, text)
                .with("what", "fat_label")
                .with("dev", dev)
                .with("label", label),
        );
    }

    /// records-7: the LABEL of the TY on DEV wasn't UTF-8, and MADE gives
    /// the new one what the dump read: refused where the restored system
    /// looks for that label, a note where nothing does.
    fn lost_label_problem(&mut self, dev: &str, ty: &str, label: &str, made: &[&[Cmd]]) {
        // autorewritten
        let given = |c: &Cmd| c.argv.iter().chain(&c.stdin).any(|a| a.contains(label));
        if !label.contains(LOST) || !made.iter().copied().flatten().any(given) {
            return;
        }
        let misread = format!(
            "{dev}: the {ty}'s label isn't UTF-8: the dump read it as {label:?}, U+FFFD for \
             the bytes it couldn't"
        );
        let Some(by) = self.label_named_by(label) else {
            self.notes.push(format!(
                "{misread}, and it is made with that text, other bytes than the source's \
                 (nothing in fstab, crypttab or the boot entries names it)"
            ));
            return;
        };
        let text = format!(
            "{misread}, so the restore would make it with other bytes than the source's, and \
             {by} names it by that label, which would then name nothing; give the source's \
             {ty} a UTF-8 label (and {by} with it) and back up again"
        );
        self.problem_once_coded(
            Problem::new(ProblemCode::DumpMisread, text)
                .with("what", "label")
                .with("dev", dev)
                .with("type", ty)
                .with("label", label)
                .with("named_by", by),
        );
    }

    /// records-7: the mount points of MOUNT that aren't UTF-8 and aren't
    /// fstab's (fstab's are refused in the mount stage,
    /// `mount_point_problem`).
    fn lost_mount_point_notes(&mut self, mount: &[Cmd]) {
        // autorewritten
        let (layout, opts) = (self.layout, self.opts);
        let in_fstab = |dir: &str| {
            let mut fstab = layout.arr(&["storage", "fstab"]).iter();
            fstab.any(|line| s(line, "file") == Some(dir))
        };
        let mut dirs: Vec<&str> = mount
            .iter()
            .filter_map(|c| c.argv.last())
            .filter(|dir| dir.contains(LOST))
            .filter_map(|dir| dir.strip_prefix(&opts.target))
            .filter(|dir| !in_fstab(dir))
            .collect();
        // The mkdir and the mount after it end in the same directory.
        dirs.dedup();
        for dir in dirs {
            self.notes.push(format!(
                "{dir:?} isn't UTF-8: the dump read the mount point with U+FFFD for the bytes \
                 it couldn't, so the restore mounts the filesystem at that path, and the \
                 backup's files under the source's path go onto the filesystem below (fstab \
                 doesn't name it)"
            ));
        }
    }

    /// open-5: fstab's `/` line is a kernel name that resolves to another
    /// filesystem than the one mounted at / when the dump was made (one it
    /// resolved to nothing the mount stage takes from the mounts).
    fn root_line_problem(&mut self) {
        if self.fam.is_some() {
            return;
        }
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let Some(e) = fstab
            .iter()
            .find(|e| s(e, "file") == Some("/") && s(e, "spec").is_some_and(kernel_disk_name))
        else {
            return;
        };
        let spec = s(e, "spec").unwrap_or_default().to_string();
        let Some(at) = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target") == Some("/"))
            .and_then(|m| s(m, "device"))
            .map(str::to_string)
        else {
            return;
        };
        // Resolved to nothing: the mount stage mounts / from the device
        // that was mounted there (commands.rs, `fell_back`).
        let Some(to) = s(e, "resolves_to").map(str::to_string) else {
            return;
        };
        if to == at {
            return;
        }
        // A seed device: `btrfs_seeds` refuses that line.
        if super::seeds::is_seed(&self.layout.v, &to) {
            return;
        }
        // Two devices of one filesystem (a btrfs on two disks) are one.
        let uuid = |d: &str| {
            self.layout
                .content(d)
                .and_then(|c| s(c, "uuid"))
                .map(str::to_ascii_lowercase)
        };
        if uuid(&to).is_some() && uuid(&to) == uuid(&at) {
            return;
        }
        self.problem_once_coded(
            Problem::new(
                ProblemCode::DumpMisread,
                format!(
                    "fstab mounts / from {spec}, which the dump took as {to}, but / was mounted from {at} when it was made: a kernel name read in another disk numbering than the installed system's (a stick backup), so the restore would mount another filesystem at /; change fstab's / line to UUID= (or LABEL=, PARTUUID=) on the installed system and back up again"
                ),
            )
            .with("what", "root_line")
            .with("mount", "/")
            .with("spec", spec.as_str())
            .with("dev", at.as_str())
            .with("resolves_to", to.as_str()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::codes::ProblemCode;
    use crate::load::commands::{Built, build};
    use crate::load::layout::{Layout, sample};
    use crate::load::target::Mapping;

    fn built(json: &str) -> Built {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        build(&l, &o, &m)
    }

    /// The `dump_misread` problems' `what`s.
    fn misread(b: &Built) -> Vec<String> {
        b.coded_problems()
            .iter()
            .filter(|p| p.code == ProblemCode::DumpMisread)
            .filter_map(|p| p.str_field("what").map(str::to_string))
            .collect()
    }

    /// `bios_mbr` with /boot's ext4 labelled L and fstab's /boot line
    /// SPEC at FILE.
    fn boot(l: &str, spec: &str, file: &str) -> String {
        let from = r#""uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null"#;
        let j = sample::bios_mbr();
        assert!(j.contains(from));
        j.replacen(
            from,
            &format!(r#""uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": "{l}""#),
            1,
        )
        .replace(
            r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot""#,
            &format!(r#"{{"spec": "{spec}", "file": "{file}""#),
        )
    }

    /// The dump's controls: none of these is refused.
    #[test]
    fn the_samples_controls_are_not_refused() {
        let uuid = "UUID=0b0e2c6e-1111-4222-8333-444455556666";
        for j in [
            sample::bios_mbr(),
            sample::fittable(),
            boot("data", "LABEL=data", "/boot"),
            boot("Donn\\u00e9es", "LABEL=Donn\\u00e9es", "/boot"),
            boot("donn\\u00e9es", uuid, "/srv/donn\\u00e9es"),
        ] {
            let b = built(&j);
            assert!(misread(&b).is_empty(), "{:?}", b.problems);
        }
    }

    /// A22: a dump before 7abd0f48 read `/srv/a\u{3000}b ext4` as /srv/a of
    /// type b: refused, not mounted with `-t b` after the wipe.
    #[test]
    fn a22_an_fstab_type_that_is_no_filesystem_is_refused() {
        let j = sample::bios_mbr().replace(
            r#""file": "/boot", "type": "ext4""#,
            r#""file": "/srv/a", "type": "b""#,
        );
        let b = built(&j);
        assert_eq!(misread(&b), ["fs_type"], "{:?}", b.problems);
        assert!(
            b.problems
                .iter()
                .any(|p| p.contains("/srv/a") && p.contains("dump again"))
        );
        // A line the mount stage doesn't mount isn't looked at.
        let j = j.replace(
            r#""passno": 2, "resolves_to": "vda1""#,
            r#""passno": 2, "resolves_to": null"#,
        );
        assert!(misread(&built(&j)).is_empty());
    }

    /// records-7: a label read with U+FFFD is refused where fstab names it,
    /// and only noted where nothing does.
    #[test]
    fn records7_a_lossy_label_is_refused_only_where_something_names_it() {
        let l = "Donn\\ufffdes";
        let b = built(&boot(l, &format!("LABEL={l}"), "/boot"));
        assert_eq!(misread(&b), ["label"], "{:?}", b.problems);
        let b = built(&boot(l, &format!("/dev/disk/by-label/{l}"), "/boot"));
        assert_eq!(misread(&b), ["label"], "{:?}", b.problems);
        let b = built(&boot(
            l,
            "UUID=0b0e2c6e-1111-4222-8333-444455556666",
            "/boot",
        ));
        assert!(misread(&b).is_empty(), "{:?}", b.problems);
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains("isn't UTF-8") && n.contains("vda1")),
            "{:?}",
            b.notes
        );
        // The kernel command line names it.
        let j = boot(l, "UUID=0b0e2c6e-1111-4222-8333-444455556666", "/boot");
        let at = j.find(r#""boot": {"#).expect("a boot section");
        let j = format!(
            "{}\"boot\": {{\"cmdline\": \"root=LABEL={l} ro\", {}",
            &j[..at],
            &j[at + r#""boot": {"#.len()..]
        );
        let b = built(&j);
        assert_eq!(misread(&b), ["label"], "{:?}", b.problems);
    }

    /// records-7: an fstab mount point read with U+FFFD is refused.
    #[test]
    fn records7_a_lossy_fstab_mount_point_is_refused() {
        let b = built(&boot(
            "data",
            "UUID=0b0e2c6e-1111-4222-8333-444455556666",
            "/srv/donn\\ufffdes",
        ));
        assert_eq!(misread(&b), ["mount_point"], "{:?}", b.problems);
    }

    /// open-5: fstab's / by a kernel name that the dump resolved to another
    /// device than / was mounted from (a stick backup's numbering).
    #[test]
    fn open5_a_root_line_by_kernel_name_on_another_device_is_refused() {
        let j = sample::fittable();
        let root = r#""spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3""#;
        assert!(j.contains(root));
        // Right: the name is where / was.
        let ok = j.replace(
            root,
            &root.replace("UUID=b7b7b7b7-0000-4000-8000-000000000003", "/dev/vda3"),
        );
        assert!(misread(&built(&ok)).is_empty());
        // Wrong: the name is another disk's partition here.
        let bad = ok.replace(
            r#""passno": 0, "resolves_to": "vda3""#,
            r#""passno": 0, "resolves_to": "vda1""#,
        );
        let b = built(&bad);
        assert_eq!(misread(&b), ["root_line"], "{:?}", b.problems);
        // Nothing here: the mount stage mounts / from what was mounted there.
        let none = ok.replace(
            r#""passno": 0, "resolves_to": "vda3""#,
            r#""passno": 0, "resolves_to": null"#,
        );
        assert!(misread(&built(&none)).is_empty());
        // A UUID is never misread so.
        let uuid = j.replace(
            r#""passno": 0, "resolves_to": "vda3""#,
            r#""passno": 0, "resolves_to": "vda1""#,
        );
        assert!(misread(&built(&uuid)).is_empty());
    }

    /// records-1: a FAT label that isn't ASCII is refused wherever the
    /// format stage gives it to mkfs.fat, an `msdos` as a `vfat`; an ASCII
    /// one isn't.  (vda1 is a FAT32 here, /boot.)
    #[test]
    fn records1_a_fat_label_that_isnt_ascii_is_refused_as_msdos_too() {
        let j = sample::bios_mbr();
        let a = j
            .find(r#""content": {"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e"#)
            .expect("vda1's ext4");
        let end = r#""blocks": 244224}"#;
        let z = j[a..].find(end).expect("its end") + a + end.len();
        for ty in ["vfat", "msdos"] {
            for (l, refused) in [
                ("DONNEES", false),
                ("DONN\\u00c9ES", true),
                ("DONN\\ufffdES", true),
            ] {
                let fat = format!(
                    r#""content": {{"type": "{ty}", "usage": "filesystem", "uuid": "0B0E-2C6E", "label": "{l}", "fat_bits": 32}}"#
                );
                let j = format!("{}{fat}{}", &j[..a], &j[z..]).replace(
                    r#""file": "/boot", "type": "ext4""#,
                    &format!(r#""file": "/boot", "type": "{ty}""#),
                );
                let b = built(&j);
                let mkfs = b
                    .stages
                    .iter()
                    .flat_map(|(_, c)| c)
                    .any(|c| c.argv.first().is_some_and(|p| p == "mkfs.fat"));
                assert!(mkfs, "{ty} {l}: no mkfs.fat: {:?}", b.problems);
                let want: &[&str] = if refused { &["fat_label"] } else { &[] };
                assert_eq!(misread(&b), want, "{ty} {l}: {:?}", b.problems);
            }
        }
    }

    #[test]
    fn types_and_kernel_names() {
        for t in [
            "ext4",
            "udf,iso9660",
            "fuse.sshfs",
            "fuse3.rclone",
            "none",
            "bind",
            "9p",
            "virtiofs",
            "zfs",
            "overlay",
            "auto",
            "lowntfs-3g",
            "exfat-fuse",
        ] {
            assert!(known_types(t), "{t}");
        }
        for t in ["b", "", "ext4,b", "srv"] {
            assert!(!known_types(t), "{t}");
        }
        for n in [
            "/dev/sda1",
            "/dev/vdb",
            "/dev/nvme0n1p2",
            "/dev/mmcblk0p1",
            "/dev/xvda1",
            "/dev/hda1",
        ] {
            assert!(kernel_disk_name(n), "{n}");
        }
        for n in [
            "/dev/mapper/root",
            "/dev/md0",
            "/dev/disk/by-uuid/x",
            "UUID=x",
            "/dev/vg/root",
            "/dev/sr0x/y",
            "/dev/dm-0",
        ] {
            assert!(!kernel_disk_name(n), "{n}");
        }
    }

    #[test]
    fn a_label_is_named_as_a_whole_word() {
        let l = "Donn\u{fffd}es";
        for t in [
            "LABEL=Donn\u{fffd}es",
            "LABEL=\"Donn\u{fffd}es\"",
            "root=LABEL=Donn\u{fffd}es ro quiet",
            "/dev/disk/by-label/Donn\u{fffd}es",
            "/dev/disk/by-label/Donn\u{fffd}es:/key",
        ] {
            assert!(names_label(t, l), "{t}");
        }
        for t in ["LABEL=Donn\u{fffd}es2", "LABEL=data", "Donn\u{fffd}es"] {
            assert!(!names_label(t, l), "{t}");
        }
    }
}
