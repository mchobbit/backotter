//! D9 (docs/design/stick-stacks.md, the user 2026-12-08): the filesystems
//! the installed system never mounts but boots from are mounted read-only
//! in the tree too, so the backup holds them and load recreates and fills
//! them, and the restored machine boots from any disk.  After fstab's and
//! the pools' mounts (`Opener::mount_rest`), before `coverage`:
//!
//! - `ABRoot`'s `init` LV (its label from abroot.json's thinInitVolume) at
//!   /boot/init, where `ABRoot` mounts it and the dump's boot.abroot and
//!   load's `abroot_mounts` have it;
//! - clr-boot-manager's ESP (Solus) at /boot, as `clr-boot-manager
//!   mount-boot` mounts it (the one named ESP, else the ESP type on the
//!   root's disk), when nothing is mounted at /boot;
//! - systemd's gpt-auto ESP at /boot, else /efi (an empty directory of the
//!   root, not mounted, no XBOOTLDR on the disk for /boot), when fstab
//!   mounts no ESP, the root has systemd-gpt-auto-generator and the ESP is
//!   on the root's disk;
//! - every other ESP nothing mounts (the copies of a RAID's ESP that
//!   grub-multi-install keeps, proxmox-boot-tool's) under
//!   `crate::boot::TREE_ESP_DIR`, one directory per PARTUUID, on a tmpfs
//!   the opener mounts over the root's /run (an empty directory of the
//!   root: a read-only root takes no new directory) with that directory's
//!   mode, owner, extended attributes and times, so the backup records
//!   /run as the root has it.  The state file lists them (`tree_esps`):
//!   a dump chrooted into the tree, whose /run is the stick's bound over
//!   the tree's, finds them there.
//!
//! Every mount is read-only, as fstab's (vfat `ro`, S1).  Inactive boot
//! environments, `ABRoot`'s other root, D8's subvolumes and swap keep their
//! treatment (`coverage` lists them); anything else nothing mounts still
//! stops the run.

use super::{MOUNTABLE, Opener, R, Root, RootAt, refuse_dev};
use crate::json::{Obj, Value};
use crate::source::parse::{self, Dev};

/// The tmpfs over the root's /run that holds `TREE_ESP_DIR`: small, it
/// holds directories only.
const RUN_TMPFS_OPTS: &str = "size=1m,nr_inodes=4096";

/// systemd's gpt-auto generator, where the root keeps it.
const GPT_AUTO: [&str; 2] = [
    "usr/lib/systemd/system-generators/systemd-gpt-auto-generator",
    "lib/systemd/system-generators/systemd-gpt-auto-generator",
];

/// clr-boot-manager, where Solus keeps it.
const CBM: [&str; 2] = ["usr/bin/clr-boot-manager", "usr/sbin/clr-boot-manager"];

/// The root's /run as `stat` and `getfattr` read it before the tmpfs hides
/// it: mode (octal), uid, gid, atime and mtime (SECONDS.NANOSECONDS), and
/// each extended attribute as (name, 0x-hex value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DirMeta {
    pub mode: String,
    pub uid: String,
    pub gid: String,
    pub atime: String,
    pub mtime: String,
    pub xattrs: Vec<(String, String)>,
}

/// `stat -c '%a %u %g %.9X %.9Y'`'s line, checked word by word.
pub(super) fn parse_stat(line: &str) -> Option<DirMeta> {
    let w: Vec<&str> = line.split_whitespace().collect();
    let [mode, uid, gid, atime, mtime] = w[..] else {
        return None;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let time = |s: &str| match s.split_once('.') {
        Some((a, b)) => digits(a) && digits(b),
        None => digits(s),
    };
    (mode.len() <= 4
        && mode.bytes().all(|b| (b'0'..=b'7').contains(&b))
        && !mode.is_empty()
        && digits(uid)
        && digits(gid)
        && time(atime)
        && time(mtime))
    .then(|| DirMeta {
        mode: mode.into(),
        uid: uid.into(),
        gid: gid.into(),
        atime: atime.into(),
        mtime: mtime.into(),
        xattrs: Vec::new(),
    })
}

/// `getfattr -h -d -m - -e hex --absolute-names DIR`'s `name=0x...` lines
/// (its `# file:` line and blank lines left out).  None when a line is
/// neither: then nothing is copied, rather than half.
pub(super) fn parse_getfattr(text: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    for l in text.lines().map(str::trim) {
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (k, v) = l.split_once('=')?;
        let hex = v.strip_prefix("0x")?;
        let name_ok = !k.is_empty()
            && k.contains('.')
            && k.bytes().all(|b| b.is_ascii_graphic() && b != b'=');
        if !name_ok || !hex.bytes().all(|b| b.is_ascii_hexdigit()) || hex.len() % 2 != 0 {
            return None;
        }
        out.push((k.to_string(), v.to_string()));
    }
    Some(out)
}

/// The directory name an ESP gets under `TREE_ESP_DIR`: its PARTUUID
/// (lower case), else its kernel name.
pub(super) fn esp_key(d: &Dev) -> String {
    let u = d.partuuid.to_ascii_lowercase();
    if !u.is_empty() && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        u
    } else {
        d.kname.clone()
    }
}

/// abroot.json's thinInitVolume: the image's file, then /etc's (the later
/// wins, viper's `MergeInConfig`), keys in any case.
pub(super) fn abroot_init_label(files: &[Option<String>]) -> Option<String> {
    let mut found = None;
    for t in files.iter().flatten() {
        let Ok(Value::Obj(o)) = crate::json::parse(t) else {
            continue;
        };
        for (k, v) in &o {
            if k.eq_ignore_ascii_case("thinInitVolume") {
                if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
                    found = Some(s.to_string());
                }
            }
        }
    }
    found
}

impl Opener<'_> {
    /// D9's mounts (the module's comment).
    pub(super) fn extra_filesystems(&mut self, root: &Root) -> R<()> {
        self.abroot_init(root)?;
        let mut esps = self.unmounted_esps();
        if esps.is_empty() {
            return Ok(());
        }
        if let Some(i) = self.cbm_esp(&esps) {
            let d = esps.remove(i);
            self.extra_mount(
                &d,
                "/boot",
                "esp_cbm",
                "Solus keeps its ESP out of fstab; clr-boot-manager mounts it at /boot",
                "",
            )?;
        } else if let Some((i, at)) = self.gpt_auto_esp(&esps) {
            let d = esps.remove(i);
            // gpt-auto's own options for an ESP, as the installed systemd has them.
            let opts = self.gpt_auto_options();
            self.extra_mount(
                &d,
                &at,
                "esp_gpt_auto",
                "no fstab line: systemd's gpt-auto mounts the root disk's ESP here",
                opts,
            )?;
        }
        if esps.is_empty() {
            return Ok(());
        }
        self.tree_esps(&esps)
    }

    /// Whether D is mounted somewhere in the tree.
    fn in_tree(&self, d: &Dev) -> bool {
        let alt = &self.o.altroot;
        let mi = crate::mounts::parse_mountinfo(
            &self.h.read("/proc/self/mountinfo").unwrap_or_default(),
        );
        mi.iter()
            .filter(|m| m.target == *alt || m.target.starts_with(&format!("{alt}/")))
            .any(|m| {
                m.source == d.name
                    || (!d.majmin.is_empty() && m.devno == d.majmin)
                    || self
                        .h
                        .realpath(&m.source)
                        .is_some_and(|r| r == format!("/dev/{}", d.kname))
            })
    }

    /// The ESPs on the internal disks nothing in the tree mounts, by
    /// kernel name.
    fn unmounted_esps(&self) -> Vec<Dev> {
        let mut v: Vec<Dev> = self
            .devs
            .iter()
            .filter(|d| d.is_esp() && !self.in_tree(d))
            .cloned()
            .collect();
        v.sort_by(|a, b| crate::sys::natural_cmp(&a.kname, &b.kname));
        v
    }

    /// The whole disks under the root's device (none for a ZFS root).
    fn root_disks(&self, root: &Root) -> Vec<String> {
        let dev = match &root.at {
            RootAt::Dev { dev, .. } | RootAt::Btrfs { dev, .. } => dev.clone(),
            RootAt::Zfs { .. } => return Vec::new(),
        };
        let o = self.cmd(&["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", &dev]);
        if !o.ok() {
            return Vec::new();
        }
        parse::disks_under(&o.stdout).unwrap_or_default()
    }

    /// Whether the partition D is on the whole disk DISK (a kernel name).
    fn on_disk(&self, d: &Dev, disk: &str) -> bool {
        self.devs
            .iter()
            .find(|x| x.kname == disk)
            .is_some_and(|x| x.children.contains(&d.name))
    }

    fn root_has(&self, rels: &[&str]) -> bool {
        rels.iter().any(|r| {
            self.in_root(&self.o.altroot, r)
                .is_some_and(|p| self.h.lexists(&p))
        })
    }

    /// Whether REL (/boot, /efi) is a real empty directory of the tree,
    /// with nothing mounted on it.
    fn empty_dir(&self, rel: &str) -> bool {
        let p = format!("{}{rel}", self.o.altroot);
        self.safe_target(rel) && !super::close::is_mounted(self.h, &p) && self.h.list(&p).is_empty()
    }

    /// clr-boot-manager's ESP, as `cbm_esps` in the dump finds it: the one
    /// named ESP, else the ESP type on the root's disk (by its order).
    fn cbm_esp(&self, esps: &[Dev]) -> Option<usize> {
        // A /boot of the root that holds files keeps them: the ESP goes
        // where it hides nothing (gpt-auto's /efi, or the tree's /run).
        if !self.root_has(&CBM) || !self.empty_dir("/boot") {
            return None;
        }
        if let Some(i) = esps.iter().position(|d| d.partlabel == "ESP") {
            return Some(i);
        }
        let root = self.root_at()?;
        let disks = self.root_disks(&root);
        esps.iter()
            .position(|d| disks.iter().any(|k| self.on_disk(d, k)))
    }

    /// The root as found (the `/` mount's source), for its disks.
    fn root_at(&self) -> Option<Root> {
        let src = self
            .mounts
            .iter()
            .find(|m| m.get_str("target") == Some("/"))?
            .get_str("source")?
            .to_string();
        src.starts_with("/dev/").then(|| Root {
            at: RootAt::Dev {
                dev: src,
                fstype: String::new(),
            },
            abroot: None,
        })
    }

    /// systemd's gpt-auto ESP and where its generator would mount it: only
    /// when the tree has no ESP mounted, the root has the generator, and
    /// the ESP is on the root's disk; /boot when it is an empty, unmounted
    /// directory and the disk has no XBOOTLDR, else /efi on the same terms.
    fn gpt_auto_esp(&self, esps: &[Dev]) -> Option<(usize, String)> {
        if !self.root_has(&GPT_AUTO) {
            return None;
        }
        let any_esp_mounted = self.devs.iter().any(|d| d.is_esp() && self.in_tree(d));
        if any_esp_mounted {
            return None;
        }
        let root = self.root_at()?;
        let disks = self.root_disks(&root);
        let i = esps
            .iter()
            .position(|d| disks.iter().any(|k| self.on_disk(d, k)))?;
        let xbootldr = self.devs.iter().any(|x| {
            x.parttype == crate::parttable::XBOOTLDR && disks.iter().any(|k| self.on_disk(x, k))
        });
        if !xbootldr && self.empty_dir("/boot") {
            return Some((i, "/boot".into()));
        }
        self.empty_dir("/efi").then(|| (i, "/efi".into()))
    }

    /// The options the installed systemd's gpt-auto generator mounts an ESP
    /// with: newer ones `fmask=0177,dmask=0077` (files 0600, directories
    /// 0700), older ones `umask=0077`; the generator's own text says which,
    /// so the backup records the modes the running system shows.
    fn gpt_auto_options(&self) -> &'static str {
        let alt = self.o.altroot.clone();
        let newer = GPT_AUTO.iter().any(|rel| {
            self.in_root(&alt, rel).is_some_and(|p| {
                self.h.lexists(&p)
                    && self
                        .cmd(&["grep", "-a", "-q", "-F", "fmask=0177", &p])
                        .code
                        == Some(0)
            })
        });
        if newer {
            "fmask=0177,dmask=0077,noexec,nosuid,nodev"
        } else {
            "umask=0077,noexec,nosuid,nodev"
        }
    }

    /// D mounted read-only at AT (a path in the tree, a real directory),
    /// vfat with fstab-like OPTIONS (the installed kernel's FAT defaults
    /// added), and listed in the document's `extra`.
    fn extra_mount(&mut self, d: &Dev, at: &str, kind: &str, why: &str, options: &str) -> R<()> {
        let alt = self.o.altroot.clone();
        let fat = self.fat_defaults(&alt);
        let o = parse::fs_options_fat("vfat", options, fat.as_ref());
        let target = format!("{alt}{at}");
        self.mount_with_fstab(&d.name, &target, "vfat", &o)?;
        let used = self
            .mounts
            .last()
            .and_then(|m| m.get_str("options"))
            .unwrap_or(&o)
            .to_string();
        self.note(format!(
            "{}: {why}; mounted at {at} and backed up (D9)",
            d.name
        ));
        self.extra.push(
            Obj::new()
                .set("kind", kind)
                .set("dev", d.name.as_str())
                .set("target", at)
                .set("fstype", "vfat")
                .set("options", used.as_str())
                .set("why", why)
                .build(),
        );
        Ok(())
    }

    /// `ABRoot`'s init LV at /boot/init, when the tree has that directory.
    fn abroot_init(&mut self, root: &Root) -> R<()> {
        if root.abroot.is_none() {
            return Ok(());
        }
        let alt = self.o.altroot.clone();
        let files: Vec<Option<String>> = crate::abroot::CONFIGS
            .iter()
            .map(|c| self.read_in(&alt, c.trim_start_matches('/')))
            .collect();
        let Some(label) = abroot_init_label(&files) else {
            return Ok(());
        };
        let Some(d) = self
            .devs
            .iter()
            .find(|d| d.label == label && !self.in_tree(d))
            .cloned()
        else {
            return Ok(());
        };
        let at = crate::abroot::INIT_AT;
        if !MOUNTABLE.contains(&d.fstype.as_str()) || !self.empty_dir(at) {
            self.note(format!(
                "ABRoot: its init LV {} ({}) can't be mounted at {at} here (no such empty, unmounted directory in the tree: a mount would hide what the root has there; or a type with no proven read-only mount)",
                d.name, d.fstype
            ));
            return Ok(());
        }
        let opts = parse::clean_options(&d.fstype);
        let target = format!("{alt}{at}");
        self.mount_at(
            "mount_failed",
            &d.name,
            &target,
            &["mount", "-t", &d.fstype, "-o", opts, &d.name, &target],
            &d.fstype,
            opts,
        )?;
        let why = "ABRoot's init LV (both roots' kernels, initramfs and abroot.cfg), which ABRoot mounts itself";
        self.note(format!(
            "{}: {why}; mounted at {at} and backed up (D9)",
            d.name
        ));
        self.extra.push(
            Obj::new()
                .set("kind", "abroot_init")
                .set("dev", d.name.as_str())
                .set("target", at)
                .set("fstype", d.fstype.as_str())
                .set("options", opts)
                .set("why", why)
                .build(),
        );
        Ok(())
    }

    /// The ESPs nothing mounts, under `TREE_ESP_DIR` on a tmpfs over the
    /// root's /run that keeps its metadata.  Without a /run directory in
    /// the root, they are left to `coverage`.
    fn tree_esps(&mut self, esps: &[Dev]) -> R<()> {
        let alt = self.o.altroot.clone();
        let run = format!("{alt}/run");
        // The tmpfs would hide whatever the root keeps in /run, or has
        // mounted under it, from the backup: only over an empty one.
        if !self.empty_dir("/run") {
            self.note(format!(
                "{}: no ESP nothing mounts can go in the tree (its /run isn't an empty, unmounted real directory: a tmpfs there would hide what the root has in it from the backup)",
                esps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")
            ));
            return Ok(());
        }
        // The root's /run, read before the tmpfs hides it.
        let line = self.must(
            "command_failed",
            &["stat", "-c", "%a %u %g %.9X %.9Y", &run],
        )?;
        let Some(mut meta) = parse_stat(line.trim()) else {
            return refuse_dev(
                "command_failed",
                &run,
                format!(
                    "stat {run} printed {:?}, not its mode, owner and times",
                    line.trim()
                ),
            );
        };
        let x = self.cmd(&[
            "getfattr",
            "-h",
            "-d",
            "-m",
            "-",
            "-e",
            "hex",
            "--absolute-names",
            &run,
        ]);
        match (x.code, parse_getfattr(&x.stdout)) {
            (Some(0), Some(v)) => meta.xattrs = v,
            (None, _) => self.note(
                "WARNING: getfattr can't be run here: the tree's /run (a tmpfs for the ESPs nothing mounts) carries the root's mode, owner and times but not its extended attributes",
            ),
            _ => {
                return refuse_dev(
                    "command_failed",
                    &run,
                    format!("getfattr of {run} failed or printed what isn't name=0x... lines: {}", x.why()),
                );
            }
        }
        let opts = format!(
            "{RUN_TMPFS_OPTS},mode={},uid={},gid={}",
            meta.mode, meta.uid, meta.gid
        );
        if let Err(o) = self.act(
            super::Step::Mount {
                target: run.clone(),
            },
            &["mount", "-t", "tmpfs", "-o", &opts, "bko-tree-run", &run],
        )? {
            return refuse_dev(
                "mount_failed",
                &run,
                format!("a tmpfs won't mount at {run}: {}", o.why()),
            );
        }
        // The fstab ESP's options, so the copies read as the ESP does.
        let fstab_opts = self.fstab_esp_options();
        let mut made: Vec<crate::sys::TreeEsp> = Vec::new();
        for d in esps {
            let path = format!("{}/{}", crate::boot::TREE_ESP_DIR, esp_key(d));
            let dir = format!("{alt}{path}");
            self.h.mkdir(&dir).map_err(|e| super::Refusal {
                code: "state_unwritable",
                text: format!("can't make {dir}: {e}"),
                dev: Some(d.name.clone()),
            })?;
            let why = "an ESP the installed system never mounts (a copy kept beside the RAID's, or proxmox-boot-tool's)";
            self.extra_mount(d, &path, "esp_copy", why, &fstab_opts)?;
            let options = self
                .extra
                .last()
                .and_then(|e| e.get_str("options"))
                .unwrap_or("ro")
                .to_string();
            made.push(crate::sys::TreeEsp {
                dev: d.kname.clone(),
                path,
                options,
            });
        }
        self.state.tree_esps = made;
        self.save()?;
        // The tmpfs's root as the root's /run: xattrs, then the times
        // (every directory is made by now).
        for (k, v) in &meta.xattrs {
            self.must(
                "command_failed",
                &["setfattr", "-h", "-n", k, "-v", v, &run],
            )?;
        }
        let a = format!("@{}", meta.atime);
        let m = format!("@{}", meta.mtime);
        self.must(
            "command_failed",
            &["touch", "-h", "-c", "-a", "-d", &a, &run],
        )?;
        self.must(
            "command_failed",
            &["touch", "-h", "-c", "-m", "-d", &m, &run],
        )?;
        Ok(())
    }

    /// The options fstab mounts the system's ESP with (its /boot/efi, /efi
    /// or /boot vfat line), "" when none.
    fn fstab_esp_options(&self) -> String {
        let alt = self.o.altroot.clone();
        let rel = "etc/fstab";
        let lines = crate::mounts::parse_fstab(&self.read_in(&alt, rel).unwrap_or_default());
        ["/boot/efi", "/efi", "/boot"]
            .iter()
            .find_map(|at| {
                lines
                    .iter()
                    .find(|e| e.file.trim_end_matches('/') == *at && e.vfstype == "vfat")
                    .map(|e| e.options.clone())
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_lines() {
        let m = parse_stat("755 0 0 1765000000.123456789 1765000001.5").unwrap();
        assert_eq!(
            (
                m.mode.as_str(),
                m.uid.as_str(),
                m.atime.as_str(),
                m.mtime.as_str()
            ),
            ("755", "0", "1765000000.123456789", "1765000001.5")
        );
        assert!(parse_stat("755 0 0 1765000000").is_none());
        assert!(parse_stat("u=rwx 0 0 1 2").is_none());
        assert!(parse_stat("755 0 0 1.x 2").is_none());
        assert!(parse_stat("1755 0 0 1 2").is_some());
        assert!(parse_stat("8755 0 0 1 2").is_none());
    }

    #[test]
    fn getfattr_lines() {
        let v = parse_getfattr(
            "# file: /mnt/bko-src/run\nsecurity.selinux=0x73797374656d5f753a00\nuser.x=0x\n\n",
        )
        .unwrap();
        assert_eq!(
            v,
            vec![
                (
                    "security.selinux".to_string(),
                    "0x73797374656d5f753a00".to_string()
                ),
                ("user.x".to_string(), "0x".to_string())
            ]
        );
        assert_eq!(parse_getfattr("").unwrap(), vec![]);
        assert!(parse_getfattr("user.x=\"text\"\n").is_none());
        assert!(parse_getfattr("user.x=0x123\n").is_none());
        assert!(parse_getfattr("nodot=0x00\n").is_none());
    }

    #[test]
    fn keys_and_labels() {
        let d = Dev {
            kname: "vdb1".into(),
            partuuid: "AB12CD34-0000-4000-8000-00000000000F".into(),
            ..Dev::default()
        };
        assert_eq!(esp_key(&d), "ab12cd34-0000-4000-8000-00000000000f");
        let d = Dev {
            kname: "sdb1".into(),
            partuuid: "../x".into(),
            ..Dev::default()
        };
        assert_eq!(esp_key(&d), "sdb1");
        assert_eq!(
            abroot_init_label(&[
                Some(r#"{"thinInitVolume": "vos-init", "partLabelA": "vos-a"}"#.into()),
                Some(r#"{"thininitvolume": "my-init"}"#.into()),
            ])
            .as_deref(),
            Some("my-init")
        );
        assert_eq!(abroot_init_label(&[None, Some("not json".into())]), None);
    }
}
