//! D9 (docs/design/stick-stacks.md, the user 2026-12-08): the filesystems
//! the installed system never mounts but boots from are mounted read-only
//! too, so the backup holds them, load recreates and fills them, and the
//! restored machine boots from any disk.  After fstab's and the pools'
//! mounts (`Opener::mount_rest`), before `coverage`.
//!
//! In the tree, where the installed system would have them:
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
//!   on the root's disk; with the masks the root's systemd uses (its
//!   generator's or its libsystemd-shared's text, H3).
//!
//! On the stick, outside the tree, so nothing is mounted over the root's
//! /run: whatever it holds is backed up as it is.  Each kind has a small
//! tmpfs of our own under the opener's work directory, which
//! bko-stick-backup backs up as a directory of the root's /run
//! (`--as-path`), into the same snapshot as the tree (rustic-bko's merge):
//!
//! - every other ESP nothing mounts (the copies of a RAID's ESP that
//!   grub-multi-install keeps, proxmox-boot-tool's; E2, the user
//!   2026-12-10): `ESP_COPIES`, one directory each (`esp_key`), backed up as
//!   `crate::boot::TREE_ESP_DIR`.  The document's `extra` and the state
//!   file (`tree_esps`) name each by its path in the backup and where it is
//!   (`at`); a dump chrooted into the tree lists them from the state;
//! - every inactive ZFS boot environment (F6, the user 2026-12-16), those
//!   the dump lists as backup sources (`crate::zfs_be::list`, worked out
//!   here from the same `zfs list`): `BE_COPIES`, each dataset at its path,
//!   backed up as `crate::zfs_be::BE_DIR`, where load mounts the restored
//!   ones to fill them.  The state's `tree_bes` names them, so a dump
//!   chrooted into the tree takes them for unmounted, as the running
//!   system has them.
//!
//! Every mount is read-only, as fstab's (vfat `ro`, S1).  `ABRoot`'s other
//! root, D8's subvolumes and swap keep their treatment (`coverage` lists
//! them); what isn't saved of a boot environment is listed as `partial`
//! (`unsaved_datasets`); anything else nothing mounts still stops the run.

use super::{HiddenSet, MOUNTABLE, Opener, R, Refusal, Root, RootAt, Step, ZfsSet, refuse_dev};
use crate::json::{Obj, Value};
use crate::source::parse::{self, Dev};
use crate::sys::{TreeBe, TreeEsp};
use crate::zfs_be::{self, BootEnv};
use std::collections::BTreeMap;

/// Our tmpfs for the mounts on the stick (`ESP_COPIES`, `BE_COPIES`):
/// small, it holds directories only; 0700, as a directory of our own.
const COPIES_TMPFS_OPTS: &str = "size=1m,nr_inodes=4096,mode=0700";

/// Where the ESP copies are mounted on the stick, under the opener's work
/// directory (`super::WORK`): one directory each (`esp_key`).
const ESP_COPIES: &str = "esp";

/// Where the inactive ZFS boot environments are mounted on the stick, under
/// the opener's work directory: the backup's `crate::zfs_be::BE_DIR`, each
/// dataset at its path below it (F6).
const BE_COPIES: &str = "be";

/// systemd's gpt-auto generator, where the root keeps it.
const GPT_AUTO: [&str; 2] = [
    "usr/lib/systemd/system-generators/systemd-gpt-auto-generator",
    "lib/systemd/system-generators/systemd-gpt-auto-generator",
];

/// Where a root keeps libsystemd-shared, the library the generator links
/// (its RUNPATH): Arch's and older Debian's, Fedora's, a /lib of its own;
/// Debian's multiarch usr/lib/TRIPLET/systemd is found by listing usr/lib.
const SHARED_DIRS: [&str; 3] = ["usr/lib/systemd", "usr/lib64/systemd", "lib/systemd"];

/// `grep -o -E` for the library's name in the generator (its `DT_NEEDED`):
/// libsystemd-shared-262-1.so (Arch), libsystemd-shared-257.so (Debian).
pub(in crate::source) const SHARED_NAME_RE: &str = r"libsystemd-shared-[0-9A-Za-z._+~-]+\.so";

/// `grep -o -E` for the ESP mount options systemd's text holds: the newer
/// pair (systemd 262 has it in libsystemd-shared's
/// `esp_or_xbootldr_options`), the older umask (in the generator itself on
/// old releases, in the library on Debian's 257).
pub(in crate::source) const MASK_RE: &str = "fmask=0[0-7]{3},dmask=0[0-7]{3}|umask=0[0-7]{3}";

/// The masks systemd has used for an ESP: preferred when the files hold
/// more than one value of a kind.
const SYSTEMD_FMASK: &str = "fmask=0177,dmask=0077";
const SYSTEMD_UMASK: &str = "umask=0077";

/// Options gpt-auto adds to the masks (vfat has nothing to execute).
const GPT_AUTO_REST: &str = "noexec,nosuid,nodev";

/// clr-boot-manager, where Solus keeps it.
const CBM: [&str; 2] = ["usr/bin/clr-boot-manager", "usr/sbin/clr-boot-manager"];

/// ITEMS in their order, each once.
fn distinct(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen
}

/// Whether NAME is one a libsystemd-shared has.
fn is_shared_lib(name: &str) -> bool {
    name.starts_with("libsystemd-shared-")
        && std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e == "so")
}

/// The library names in `grep -o` output (`SHARED_NAME_RE`'s), deduplicated,
/// in order; a name with a slash is no file name and is dropped.
pub(in crate::source) fn shared_lib_names(grep_out: &str) -> Vec<String> {
    let names = grep_out.lines().map(str::trim);
    distinct(
        names
            .filter(|n| is_shared_lib(n) && !n.contains('/'))
            .map(str::to_string),
    )
}

/// The ESP masks in `grep -o` outputs of `MASK_RE`, one per file searched:
/// the fmask/dmask pair when any file holds one (only a systemd that mounts
/// an ESP with it has the string), else the umask; of several values of
/// the kind found, systemd's own, else the only one.  None: no mask, or
/// several that aren't systemd's (ambiguous).
pub(in crate::source) fn esp_masks(outs: &[&str]) -> Option<String> {
    // autorewritten
    let is_pair = |text: &str| {
        text.split_once(',')
            .is_some_and(|(files, dirs)| is_mask(files, "fmask=0") && is_mask(dirs, "dmask=0"))
    };
    let lines = || outs.iter().flat_map(|out| out.lines()).map(str::trim);
    let pairs: Vec<&str> = lines().filter(|l| is_pair(l)).collect();
    if pairs.is_empty() {
        let umasks: Vec<&str> = lines().filter(|l| is_mask(l, "umask=0")).collect();
        the_mask(&umasks, SYSTEMD_UMASK)
    } else {
        the_mask(&pairs, SYSTEMD_FMASK)
    }
}

/// Whether TEXT is KEY and three octal digits.
fn is_mask(text: &str, key: &str) -> bool {
    text.strip_prefix(key)
        .is_some_and(|digits| digits.len() == 3 && digits.bytes().all(|b| matches!(b, b'0'..=b'7')))
}

/// Of the masks FOUND, SYSTEMDS when it is there, else the only one.
fn the_mask(found: &[&str], systemds: &str) -> Option<String> {
    let first = *found.first()?;
    if found.contains(&systemds) {
        return Some(systemds.to_string());
    }
    found.iter().all(|m| *m == first).then(|| first.to_string())
}

/// The directory name that D, one of the ESPs ESPS, gets under
/// `TREE_ESP_DIR`: its PARTUUID (lower case), else its kernel name.  Where
/// another of ESPS has that PARTUUID too (cloned disks), one mounted at it
/// would hide the other: then its volume ID, if no other has that, else its
/// kernel name.
pub(super) fn esp_key(d: &Dev, esps: &[Dev]) -> String {
    let plain = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    let others = || esps.iter().filter(|x| x.kname != d.kname);
    let partuuid_of_another = |id: &str| others().any(|x| x.partuuid.eq_ignore_ascii_case(id));
    let volume_of_another = |id: &str| others().any(|x| x.uuid.eq_ignore_ascii_case(id));
    let (partuuid, volume) = (d.partuuid.to_ascii_lowercase(), &d.uuid);
    if !plain(&partuuid) {
        d.kname.clone()
    } else if !partuuid_of_another(&partuuid) {
        partuuid
    } else if plain(volume) && !volume_of_another(volume) && !partuuid_of_another(volume) {
        volume.clone()
    } else {
        d.kname.clone()
    }
}

/// abroot.json's thinInitVolume: the image's file, then /etc's (the later
/// wins, viper's `MergeInConfig`), keys in any case.  An empty one doesn't
/// count, nor does a file that isn't a JSON object.
pub(super) fn abroot_init_label(files: &[Option<String>]) -> Option<String> {
    // autorewritten
    files
        .iter()
        .flatten()
        .filter_map(|text| match crate::json::parse(text) {
            Ok(Value::Obj(members)) => Some(members),
            _ => None,
        })
        .flatten()
        .filter(|(key, _)| key.eq_ignore_ascii_case("thinInitVolume"))
        .filter_map(|(_, label)| label.as_str().map(str::to_string))
        .rfind(|label| !label.is_empty())
}

/// One of D9's mounts, as the notes and the document's `extra` have it.
struct ExtraMount<'a> {
    kind: &'a str,
    dev: &'a str,
    /// Its path in the installed system, and in the backup.
    target: &'a str,
    /// Where it is mounted on the stick, when that is outside the tree.
    at: Option<&'a str>,
    fstype: &'a str,
    options: &'a str,
    why: &'a str,
}

impl Opener<'_> {
    /// D9's mounts (the module's comment).
    pub(super) fn extra_filesystems(&mut self, root: &Root) -> R<()> {
        // autorewritten
        self.abroot_init(root)?;
        self.inactive_bes()?;
        self.unsaved_datasets(root)?;
        // DECISION(unmounted-boot-filesystems): an ESP that the system never mounts but starts from
        // is backed up. Alternative: leave it out, and say so. User, 2026-12-08.
        let mut esps = self.unmounted_esps();
        if !esps.is_empty() {
            self.systems_own_esp(&mut esps)?;
        }
        if !esps.is_empty() {
            self.tree_esps(&esps)?;
        }
        Ok(())
    }

    /// The one of ESPS that the installed system mounts without fstab, if
    /// it does: mounted where it would, and taken off ESPS.
    fn systems_own_esp(&mut self, esps: &mut Vec<Dev>) -> R<()> {
        // autorewritten
        if let Some(i) = self.cbm_esp(esps) {
            let d = esps.remove(i);
            return self.extra_mount(
                &d,
                "/boot",
                "esp_cbm",
                "Solus keeps its ESP out of fstab; clr-boot-manager mounts it at /boot",
                "",
            );
        }
        let Some((i, at)) = self.gpt_auto_esp(esps) else {
            return Ok(());
        };
        let d = esps.remove(i);
        // gpt-auto's own options for an ESP, as the installed systemd has them.
        let options = self.gpt_auto_options(&d);
        self.extra_mount(
            &d,
            at,
            "esp_gpt_auto",
            "no fstab line: systemd's gpt-auto mounts the root disk's ESP here",
            &options,
        )
    }

    /// The ESPs on the internal disks nothing in the tree mounts, by
    /// kernel name.
    fn unmounted_esps(&self) -> Vec<Dev> {
        let unmounted = |d: &&Dev| d.is_esp() && !self.in_tree(d);
        let mut esps: Vec<Dev> = self.devs.iter().filter(unmounted).cloned().collect();
        esps.sort_by(|a, b| crate::sys::natural_cmp(&a.kname, &b.kname));
        esps
    }

    /// Whether D is mounted somewhere in the tree: by the name, the number
    /// or, where both differ, the link that mountinfo has for it.
    fn in_tree(&self, d: &Dev) -> bool {
        // autorewritten
        let kernel_path = format!("/dev/{}", d.kname);
        let is_d = |m: &crate::mounts::Mount| {
            m.source == d.name
                || (!d.majmin.is_empty() && m.devno == d.majmin)
                || self.h.realpath(&m.source).as_ref() == Some(&kernel_path)
        };
        let mountinfo = self.h.read("/proc/self/mountinfo").unwrap_or_default();
        crate::mounts::parse_mountinfo(&mountinfo)
            .iter()
            .filter(|m| {
                m.target
                    .strip_prefix(&self.o.altroot)
                    .is_some_and(|below| below.is_empty() || below.starts_with('/'))
            })
            .any(is_d)
    }

    /// The whole disks under the root's device (none for a ZFS root).
    pub(super) fn root_disks(&self, root: &Root) -> Vec<String> {
        match &root.at {
            RootAt::Dev { dev, .. } | RootAt::Btrfs { dev, .. } => self.disks_of(dev),
            RootAt::Zfs { .. } => Vec::new(),
        }
    }

    /// The whole disks under what is mounted as the tree's root (none for a
    /// ZFS root).
    fn mounted_root_disks(&self) -> Vec<String> {
        let root = self
            .mounts
            .iter()
            .find(|m| m.get_str("target") == Some("/"));
        match root.and_then(|m| m.get_str("source")) {
            Some(dev) if dev.starts_with("/dev/") => self.disks_of(dev),
            _ => Vec::new(),
        }
    }

    /// The whole disks under DEV (none where lsblk can't say).
    pub(super) fn disks_of(&self, dev: &str) -> Vec<String> {
        let o = self.cmd(&["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", dev]);
        if !o.ok() {
            return Vec::new();
        }
        parse::disks_under(&o.stdout).unwrap_or_default()
    }

    /// Whether the partition D is on one of the whole disks DISKS (kernel
    /// names).
    fn on_one_of(&self, d: &Dev, disks: &[String]) -> bool {
        disks
            .iter()
            .filter_map(|disk| self.devs.iter().find(|x| x.kname == *disk))
            .any(|x| x.children.contains(&d.name))
    }

    /// Whether the root has one of the files RELS.
    fn root_has(&self, rels: &[&str]) -> bool {
        rels.iter().any(|rel| self.root_file(rel).is_some())
    }

    /// Where the root's REL is, its links followed, when it is there.
    fn root_file(&self, rel: &str) -> Option<String> {
        self.in_root(&self.o.altroot, rel)
            .filter(|p| self.h.lexists(p))
    }

    /// Whether REL (/boot, /efi) is a real empty directory of the tree,
    /// with nothing mounted on it.  One that can't be listed isn't: an ESP
    /// over it would hide its files.
    fn empty_dir(&self, rel: &str) -> bool {
        let p = format!("{}{rel}", self.o.altroot);
        self.safe_target(rel) && !super::is_mounted(self.h, &p) && self.h.empty(&p) == Some(true)
    }

    /// clr-boot-manager's ESP, as `cbm_esps` in the dump finds it: the one
    /// named ESP, else the first on the root's disk.
    fn cbm_esp(&self, esps: &[Dev]) -> Option<usize> {
        // autorewritten
        // A /boot of the root that holds files keeps them: the ESP goes
        // where it hides nothing (gpt-auto's /efi, or on the stick).
        if !self.root_has(&CBM) || !self.empty_dir("/boot") {
            return None;
        }
        let named = esps.iter().position(|d| d.partlabel == "ESP");
        named.or_else(|| {
            let disks = self.mounted_root_disks();
            esps.iter().position(|d| self.on_one_of(d, &disks))
        })
    }

    /// systemd's gpt-auto ESP and where its generator would mount it: only
    /// when the tree has no ESP mounted, the root has the generator, and
    /// the ESP is on the root's disk; /boot when it is an empty, unmounted
    /// directory and the disk has no XBOOTLDR, else /efi on the same terms.
    fn gpt_auto_esp(&self, esps: &[Dev]) -> Option<(usize, &'static str)> {
        // autorewritten
        if !self.root_has(&GPT_AUTO) || self.devs.iter().any(|d| d.is_esp() && self.in_tree(d)) {
            return None;
        }
        let disks = self.mounted_root_disks();
        let i = esps.iter().position(|d| self.on_one_of(d, &disks))?;
        let xbootldr = self
            .devs
            .iter()
            .any(|d| d.parttype == crate::parttable::XBOOTLDR && self.on_one_of(d, &disks));
        let places: &[&str] = if xbootldr {
            &["/efi"]
        } else {
            &["/boot", "/efi"]
        };
        let at = places.iter().find(|at| self.empty_dir(at))?;
        Some((i, at))
    }

    /// The options the installed systemd's gpt-auto generator mounts the
    /// ESP D with, so the backup records (and load restores) the modes the
    /// running system shows: newer ones `fmask=0177,dmask=0077` (files
    /// 0600, directories 0700), older ones `umask=0077`.  The text of the
    /// root's own generator and of the libsystemd-shared it links says
    /// which (systemd 262 keeps the string in the library only), never the
    /// stick's.  Not the version: which release changed it, and what a
    /// distribution patched, would be a table to keep; the binaries' text
    /// is what runs.  Nothing found: `umask=0077`, as before, with a note.
    fn gpt_auto_options(&mut self, d: &Dev) -> String {
        // autorewritten
        let mut files = distinct(GPT_AUTO.iter().filter_map(|rel| self.root_file(rel)));
        files.extend(self.systemd_shared(&files));
        let texts: Vec<String> = files.iter().map(|f| self.grep(MASK_RE, f)).collect();
        let found = esp_masks(&texts.iter().map(String::as_str).collect::<Vec<_>>());
        let alt = self.o.altroot.as_str();
        let searched = files
            .iter()
            .map(|f| f.strip_prefix(alt).unwrap_or(f))
            .collect::<Vec<_>>()
            .join(", ");
        let masks = if let Some(masks) = found {
            self.note(format!(
                "{}: gpt-auto's options {masks} (from the installed systemd's {searched})",
                d.name
            ));
            masks
        } else {
            self.note(format!(
                "{}: no ESP mask found in the installed systemd's {searched} (or several that aren't systemd's); {SYSTEMD_UMASK} assumed, an older gpt-auto's: the backed-up ESP's modes may differ from the running system's",
                d.name
            ));
            SYSTEMD_UMASK.to_string()
        };
        format!("{masks},{GPT_AUTO_REST}")
    }

    /// The root's libsystemd-shared that the generators GENS link: the
    /// file of the name they hold (`DT_NEEDED`) in one of `shared_dirs`;
    /// with no name found, the one such library there is (none when there
    /// are several).
    fn systemd_shared(&self, gens: &[String]) -> Option<String> {
        // autorewritten
        let names = distinct(
            gens.iter()
                .flat_map(|g| shared_lib_names(&self.grep(SHARED_NAME_RE, g))),
        );
        let libs = self.shared_libs(&names);
        if names.is_empty() && libs.len() != 1 {
            return None;
        }
        libs.into_iter().next()
    }

    /// The root's libsystemd-shared files that have one of NAMES (every
    /// one with no NAMES), each once whatever links lead to it.
    fn shared_libs(&self, names: &[String]) -> Vec<String> {
        // autorewritten
        let wanted = |name: &String| {
            if names.is_empty() {
                is_shared_lib(name)
            } else {
                names.contains(name)
            }
        };
        let mut libs = Vec::new();
        for dir in self.shared_dirs() {
            let path = self.in_root(&self.o.altroot, &dir);
            let Some(path) = path.filter(|p| self.h.is_real_dir(p)) else {
                continue;
            };
            for name in self.h.list(&path).iter().filter(|n| wanted(n)) {
                libs.extend(self.root_file(&format!("{dir}/{name}")));
            }
        }
        distinct(libs)
    }

    /// `SHARED_DIRS`, then each usr/lib/TRIPLET/systemd there may be.
    fn shared_dirs(&self) -> Vec<String> {
        // autorewritten
        let in_lib = self
            .in_root(&self.o.altroot, "usr/lib")
            .map_or_else(Vec::new, |lib| self.h.list(&lib));
        let multiarch = in_lib
            .iter()
            .filter(|name| name.contains("-linux-") && !name.contains('/'))
            .map(|triplet| format!("usr/lib/{triplet}/systemd"));
        SHARED_DIRS
            .iter()
            .map(ToString::to_string)
            .chain(multiarch)
            .collect()
    }

    /// What the regular expression RE matches in FILE, a line each.
    fn grep(&self, re: &str, file: &str) -> String {
        self.cmd(&["grep", "-a", "-o", "-E", re, file]).stdout
    }

    /// D mounted read-only at AT (a path in the tree, a real directory),
    /// vfat with fstab-like OPTIONS, and listed in the document's `extra`.
    fn extra_mount(&mut self, d: &Dev, at: &str, kind: &str, why: &str, options: &str) -> R<()> {
        // autorewritten
        let target = format!("{}{at}", self.o.altroot);
        let used = self.mount_esp(d, &target, options)?;
        self.list_extra(&ExtraMount {
            kind,
            dev: &d.name,
            target: at,
            at: None,
            fstype: "vfat",
            options: &used,
            why,
        });
        Ok(())
    }

    /// The ESP D mounted read-only at TARGET with fstab-like OPTIONS, the
    /// installed kernel's FAT defaults added.  The options it was mounted
    /// with.
    fn mount_esp(&mut self, d: &Dev, target: &str, options: &str) -> R<String> {
        let fat = self.fat_defaults(&self.o.altroot);
        let options = parse::fs_options_fat("vfat", options, fat.as_ref());
        self.mount_with_fstab(&d.name, target, "vfat", &options)
    }

    /// Says that X is mounted, and lists it in the document's `extra`.
    fn list_extra(&mut self, x: &ExtraMount<'_>) {
        // autorewritten
        let place = match x.at {
            Some(at) => format!("{at} on the stick and backed up as {}", x.target),
            None => format!("{} and backed up", x.target),
        };
        self.note(format!("{}: {}; mounted at {place} (D9)", x.dev, x.why));
        self.extra.push(
            Obj::new()
                .set("kind", x.kind)
                .set("dev", x.dev)
                .set("target", x.target)
                .set_some("at", x.at)
                .set("fstype", x.fstype)
                .set("options", x.options)
                .set("why", x.why)
                .build(),
        );
    }

    /// `ABRoot`'s init LV at /boot/init, when the tree has that directory.
    fn abroot_init(&mut self, root: &Root) -> R<()> {
        // autorewritten
        if root.abroot.is_none() {
            return Ok(());
        }
        let Some(d) = self.abroot_init_lv() else {
            return Ok(());
        };
        let (dev, fstype) = (d.name.as_str(), d.fstype.as_str());
        let at = crate::abroot::INIT_AT;
        if !MOUNTABLE.contains(&fstype) || !self.empty_dir(at) {
            self.note(format!(
                "ABRoot: its init LV {dev} ({fstype}) can't be mounted at {at} here (no such empty, unmounted directory in the tree: a mount would hide what the root has there; or a type with no proven read-only mount)"
            ));
            return Ok(());
        }
        let options = parse::clean_options(fstype);
        let target = format!("{}{at}", self.o.altroot);
        let argv = ["mount", "-t", fstype, "-o", options, dev, &target];
        self.mount_at("mount_failed", dev, &target, &argv, fstype, options)?;
        self.list_extra(&ExtraMount {
            kind: "abroot_init",
            dev,
            target: at,
            at: None,
            fstype,
            options,
            why: "ABRoot's init LV (both roots' kernels, initramfs and abroot.cfg), which ABRoot mounts itself",
        });
        Ok(())
    }

    /// The unmounted device with the label that the root's abroot.json
    /// files give the init LV.
    fn abroot_init_lv(&self) -> Option<Dev> {
        let files = crate::abroot::CONFIGS.map(|path| self.read_in(&self.o.altroot, path));
        let label = abroot_init_label(&files)?;
        self.devs
            .iter()
            .find(|d| d.label == label && !self.in_tree(d))
            .cloned()
    }

    /// The ESPs nothing mounts, read-only on the stick under
    /// `ESP_COPIES` (E2), which the backup has as `TREE_ESP_DIR`.  Where it
    /// can't have that (`no_place_in_run`), they are left to `coverage`.
    fn tree_esps(&mut self, esps: &[Dev]) -> R<()> {
        // autorewritten
        let in_backup = crate::boot::TREE_ESP_DIR;
        if let Some(why) = self.no_place_in_run(in_backup, "the backup's copies") {
            let names: Vec<&str> = esps.iter().map(|d| d.name.as_str()).collect();
            self.note(format!(
                "{}: no ESP nothing mounts can be backed up with the tree ({why})",
                names.join(", ")
            ));
            return Ok(());
        }
        let dir = self.copies_dir(ESP_COPIES)?;
        // The fstab ESP's options, so the copies read as the ESP does.
        let fstab_options = self.fstab_esp_options();
        let mut made = Vec::new();
        for d in esps {
            let key = esp_key(d, esps);
            let path = format!("{in_backup}/{key}");
            let at = format!("{dir}/{key}");
            self.make_dir(&at, Some(&d.name))?;
            let options = self.mount_esp(d, &at, &fstab_options)?;
            self.list_extra(&ExtraMount {
                kind: "esp_copy",
                dev: &d.name,
                target: &path,
                at: Some(&at),
                fstype: "vfat",
                options: &options,
                why: "an ESP the installed system never mounts (a copy kept beside the RAID's, or proxmox-boot-tool's)",
            });
            made.push(TreeEsp {
                dev: d.kname.clone(),
                path,
                options,
                at,
            });
        }
        self.state.tree_esps = made;
        self.save()
    }

    /// Why the backup can't have a directory DIR, one in /run, beside the
    /// root's own files; None when it can.  CONTENTS: what it would hold.
    fn no_place_in_run(&self, dir: &str, contents: &str) -> Option<String> {
        if !self.safe_target("/run") {
            return Some("the root has no /run that is a real directory to keep them under: the backup would make one it never had".into());
        }
        self.h
            .lexists(&format!("{}{dir}", self.o.altroot))
            .then(|| format!("the root has its own {dir}, which {contents} would mix with"))
    }

    /// The directory NAME (`ESP_COPIES`, `BE_COPIES`) made under the
    /// opener's work directory, a small tmpfs of ours mounted on it.
    fn copies_dir(&mut self, name: &str) -> R<String> {
        // autorewritten
        let dir = format!("{}/{name}", self.o.work);
        self.make_dir(&dir, None)?;
        let source = format!("bko-{name}");
        let step = Step::Mount {
            target: dir.clone(),
        };
        let argv = [
            "mount",
            "-t",
            "tmpfs",
            "-o",
            COPIES_TMPFS_OPTS,
            &source,
            &dir,
        ];
        match self.act(step, &argv)? {
            Ok(_) => Ok(dir),
            Err(o) => refuse_dev(
                "mount_failed",
                &dir,
                format!("a tmpfs won't mount at {dir}: {}", o.why()),
            ),
        }
    }

    /// The directory PATH of our own, made to mount DEV on.
    fn make_dir(&self, path: &str, dev: Option<&str>) -> R<()> {
        self.h.mkdir(path).map_err(|e| Refusal {
            code: "state_unwritable",
            text: format!("can't make {path}: {e}"),
            dev: dev.map(str::to_string),
        })
    }

    /// The options fstab mounts the system's ESP with (its /boot/efi, /efi
    /// or /boot vfat line), "" when none.
    fn fstab_esp_options(&self) -> String {
        let fstab = self.read_in(&self.o.altroot, "etc/fstab");
        let lines = crate::mounts::parse_fstab(&fstab.unwrap_or_default());
        ["/boot/efi", "/efi", "/boot"]
            .iter()
            .find_map(|at| lines.iter().find(|l| l.file == *at && l.vfstype == "vfat"))
            .map(|l| l.options.clone())
            .unwrap_or_default()
    }

    /// F6 (the user 2026-12-16): each inactive ZFS boot environment's
    /// datasets, mounted read-only on the stick under `BE_COPIES` at their
    /// paths below `crate::zfs_be::BE_DIR`, the directory the backup has them
    /// in.  Where it can't have that (`no_place_in_run`), none is; nor one that
    /// can't be read (its key not loaded) or mounted, nor a dataset of one
    /// whose mount point isn't a directory in it: `be_left` has why, and
    /// `unsaved_datasets` lists them.
    fn inactive_bes(&mut self) -> R<()> {
        // autorewritten
        if self.pools.is_empty() {
            return Ok(());
        }
        let tools = match self.zfs_tools() {
            Ok(tools) => tools,
            Err(e) => {
                self.unlisted("boot_environment", &e.text);
                return Ok(());
            }
        };
        // DECISION(inactive-boot-environments): ZFS boot environments that aren't booted are backed
        // up and restored too, as full copies. Alternative: only the booted one, as
        // --no-inactive-bes does at the restore. User, 2026-12-16.
        let mut bes = zfs_be::list(&tools);
        for ds in std::mem::take(&mut self.other_bes) {
            // (Of those at `/`, `list` passes over only what the property hides.)
            if !bes.iter().any(|be| be.holds(&ds)) {
                let why = format!("{}=off hides it from the boot menu", zfs_be::ZBM_ACTIVE);
                self.be_left(&ds, why);
            }
            self.other_bes.push(ds);
        }
        bes.retain(BootEnv::inactive);
        self.other_bes
            .extend(bes.iter().map(|be| be.dataset.clone()));
        if bes.is_empty() {
            return Ok(());
        }
        if let Some(why) = self.no_place_in_run(zfs_be::BE_DIR, "the backup's") {
            for be in &bes {
                self.be_left(&be.dataset, why.clone());
            }
            return Ok(());
        }
        let dir = self.copies_dir(BE_COPIES)?;
        let mut made = Vec::new();
        // (No two BEs' places nest: `zfs_be::build` gives every BE its
        // whole name where two short ones would.)
        for be in &bes {
            made.extend(self.mount_be(be, &dir)?);
        }
        self.state.tree_bes = made;
        self.save()
    }

    /// DS, a boot environment's dataset, isn't mounted for the backup: WHY.
    fn be_left(&mut self, ds: &str, why: String) {
        self.h.log(&format!("ZFS {ds}: not backed up: {why}"));
        self.bes_left.push((ds.to_string(), why));
    }

    /// The datasets that nothing mounted, so that the backup hasn't their
    /// files: each listed in `unmounted`, as `partial` unless it is known to
    /// hold none (the user, 2027-01-02).  Those of another boot environment go
    /// with it, but where its own files are saved, or it has none.
    fn unsaved_datasets(&mut self, root: &Root) -> R<()> {
        if self.pools.is_empty() {
            return Ok(());
        }
        let root_ds = match &root.at {
            RootAt::Zfs { dataset, .. } => dataset.as_str(),
            _ => "",
        };
        let sets = self.zfs_sets.clone();
        let bes = self.other_be_roots(root_ds, &sets);
        let sizes = self.referenced();
        let mut others = Vec::new();
        for be in &bes {
            let mut lacking = Vec::new();
            for set in &sets {
                if be_of(&set.name, &bes, root_ds) == Some(be) && !self.saved(&set.name) {
                    let files = self.holds_files(set)?;
                    if files != Some(false) {
                        lacking.push((set, files));
                    }
                }
            }
            if !lacking.iter().any(|(set, _)| set.name == *be) {
                others.extend(
                    lacking
                        .into_iter()
                        .map(|(set, files)| (set, files, Some(be))),
                );
                continue;
            }
            let names: Vec<&str> = lacking.iter().map(|(set, _)| set.name.as_str()).collect();
            let size: Option<u64> = names.iter().map(|ds| sizes.get(*ds)).sum();
            let why = format!("its files aren't saved ({})", self.why_left(lacking[0].0));
            let datasets: Vec<Value> = names.into_iter().map(Value::from).collect();
            self.unmounted.push(
                Obj::new()
                    .set("kind", "boot_environment")
                    .set("name", be.as_str())
                    .set("datasets", datasets)
                    .set_some("size_bytes", size)
                    .set("why", why)
                    .set("partial", true)
                    .build(),
            );
        }
        for set in &sets {
            if set.name != root_ds
                && be_of(&set.name, &bes, root_ds).is_none()
                && !self.saved(&set.name)
            {
                let files = match self.hidden_set(&set.name) {
                    Some(hidden) => hidden.files,
                    None => self.holds_files(set)?,
                };
                others.push((set, files, None));
            }
        }
        for (set, files, be) in others {
            let says = match files {
                Some(true) => "its files aren't saved",
                Some(false) => "it holds no files",
                None if set.locked => "its key isn't loaded, so it can't be looked into, and isn't saved",
                None => "it can't be looked into, and isn't saved",
            };
            let how = self.why_left(set);
            let why = if let Some(hidden) = self.hidden_set(&set.name) {
                format!("this PC mounts {} over it: {says}", hidden.under)
            } else if be.is_some() {
                format!("{says} ({how})")
            } else if set.canmount == "on" && set.mountpoint == "legacy" {
                format!("nothing here says where this PC mounts it ({how}): {says}")
            } else {
                format!("this PC doesn't mount it at its start ({how}): {says}")
            };
            self.unmounted.push(
                Obj::new()
                    .set("kind", "dataset")
                    .set("name", set.name.as_str())
                    .set_some("boot_environment", be.map(String::as_str))
                    .set_some("size_bytes", sizes.get(&set.name).copied())
                    .set("holds_files", files)
                    .set("why", why)
                    .set("partial", files != Some(false))
                    .build(),
            );
        }
        Ok(())
    }

    /// The boot environments of SETS beside the root, `ROOT_DS`: those that
    /// are known, and each dataset beside the root's in its ROOT that isn't
    /// mounted in the tree.  Sorted, and none inside another.
    fn other_be_roots(&self, root_ds: &str, sets: &[ZfsSet]) -> Vec<String> {
        let container = root_ds
            .rsplit_once('/')
            .map(|(container, _)| container)
            .filter(|container| container.ends_with("/ROOT"));
        let beside = |set: &&ZfsSet| {
            container.is_some()
                && set.name.rsplit_once('/').map(|(above, _)| above) == container
                && set.name != root_ds
                && set.canmount != "off"
                && !self.saved(&set.name)
        };
        let mut all = self.other_bes.clone();
        all.extend(sets.iter().filter(beside).map(|set| set.name.clone()));
        all.sort();
        all.dedup();
        let nested = |be: &String| be_of(be, &all, root_ds) != Some(be);
        all.iter().filter(|be| !nested(be)).cloned().collect()
    }

    /// The dataset DS, if fstab mounts something over it.
    fn hidden_set(&self, ds: &str) -> Option<&HiddenSet> {
        self.hidden_sets.iter().find(|hidden| hidden.dataset == ds)
    }

    /// Whether the dataset DS is mounted for the backup, where its files show.
    fn saved(&self, ds: &str) -> bool {
        if self.hidden_set(ds).is_some() {
            return false;
        }
        self.state.tree_bes.iter().any(|m| m.dataset == ds)
            || self.mounts.iter().any(|m| m.get_str("source") == Some(ds))
    }

    /// Whether SET holds files, looked into read-only at the probe directory;
    /// None when that can't be told.  Directories alone are none: one is left
    /// where a dataset in it was mounted.
    fn holds_files(&mut self, set: &ZfsSet) -> R<Option<bool>> {
        if set.locked {
            return Ok(None);
        }
        let probe = self.probe_dir();
        self.make_dir(&probe, Some(&set.name))?;
        let opts = if set.mountpoint == "legacy" {
            "ro"
        } else {
            "ro,zfsutil"
        };
        let argv = ["mount", "-t", "zfs", "-o", opts, &set.name, &probe];
        let files = self.probe(&argv, &probe, |s| s.h.has_files(&probe, &[]))?;
        Ok(files.flatten())
    }

    /// The bytes that each of the pools' filesystems refers to, as far as ZFS
    /// says it.
    fn referenced(&self) -> BTreeMap<String, u64> {
        let mut argv = vec![
            "zfs",
            "list",
            "-r",
            "-H",
            "-p",
            "-o",
            "name,referenced",
            "-t",
            "filesystem",
        ];
        argv.extend(self.pools.iter().map(String::as_str));
        parse::tab_rows(&self.cmd(&argv).stdout)
            .iter()
            .filter_map(|r| Some((r.first()?.clone(), r.get(1)?.parse().ok()?)))
            .collect()
    }

    /// Why SET isn't saved.
    fn why_left(&self, set: &ZfsSet) -> String {
        if let Some((_, why)) = self.bes_left.iter().find(|(ds, _)| *ds == set.name) {
            return why.clone();
        }
        let alt = self.o.altroot.trim_end_matches('/');
        let at = match set.mountpoint.strip_prefix(alt) {
            Some("") => "/",
            Some(at) if at.starts_with('/') => at,
            _ => &set.mountpoint,
        };
        match (set.canmount.as_str(), at) {
            ("on", "legacy") => "mountpoint=legacy, and no fstab line".to_string(),
            ("on", _) => format!("mountpoint={at}"),
            (canmount, _) => format!("canmount={canmount}, mountpoint={at}"),
        }
    }

    /// The imported pools' filesystems as the dump's `storage.zfs.tools`
    /// has them, as far as `crate::zfs_be::list` reads them: name,
    /// mountpoint (the altroot taken off, as the dump does), canmount,
    /// mounted, keystatus, `ZFSBootMenu`'s `active` property; each pool's
    /// bootfs.
    fn zfs_tools(&self) -> R<Value> {
        // autorewritten
        let rows = self.zfs_rows(
            &["canmount", "mounted", "keystatus"],
            &["mountpoint", zfs_be::ZBM_ACTIVE],
        )?;
        let alt = self.o.altroot.trim_end_matches('/');
        let datasets: Vec<Value> = rows.iter().filter_map(|r| dataset_json(r, alt)).collect();
        let pools: Vec<Value> = self.pools.iter().map(|p| self.pool_json(p)).collect();
        Ok(Obj::new()
            .set("imported_pools", pools)
            .set("datasets", datasets)
            .build())
    }

    /// The pool POOL and its bootfs, as the dump has them.
    fn pool_json(&self, pool: &str) -> Value {
        // autorewritten
        let o = self.cmd(&["zpool", "get", "-H", "-o", "value", "bootfs", pool]);
        // (Only the line's end goes: a dataset's name can end in a space.)
        let bootfs = o.stdout.trim_end_matches('\n');
        let known = o.ok() && !matches!(bootfs, "" | "-");
        let properties = Obj::new().set_some("bootfs", known.then_some(bootfs));
        Obj::new()
            .set("name", pool)
            .set("properties", properties.build())
            .build()
    }

    /// The boot environment BE's datasets mounted under DIR, on the stick:
    /// those that were.  None of it when its key isn't loaded or its root
    /// can't be mounted (the others' mount points are in it).  Why each is
    /// left out: `be_left`.
    fn mount_be(&mut self, be: &BootEnv, dir: &str) -> R<Vec<TreeBe>> {
        // autorewritten
        let mut made = Vec::new();
        if be.locked {
            self.be_left(
                &be.dataset,
                "its key, or that of a dataset in it, isn't loaded".into(),
            );
            return Ok(made);
        }
        // A descendant another one is mounted on top of (one path):
        // the backup holds the top one's files, as it would have.
        let shadowed = zfs_be::shadowed(be);
        for m in be_mounts(be, dir) {
            if let Some((_, top)) = shadowed.iter().find(|(hidden, _)| *hidden == m.dataset) {
                self.be_left(
                    &m.dataset,
                    format!("{top} is mounted at its place, on top of it"),
                );
            } else if self.mount_be_dataset(be, &m)? {
                made.push(m);
            } else if m.dataset == be.dataset {
                // Without its root there is nothing to mount the rest on.
                break;
            }
        }
        Ok(made)
    }

    /// M, one of BE's datasets, mounted read-only on the stick and listed in
    /// the document's `extra`; false, with why in `be_left`, when it can't be.
    fn mount_be_dataset(&mut self, be: &BootEnv, m: &TreeBe) -> R<bool> {
        // autorewritten
        let TreeBe {
            dataset,
            path,
            options,
            at,
        } = m;
        // The state keeps only what it can read back (`tree_bes_of`),
        // its name, path and place alike.
        if !crate::source::state::tree_be_kept(dataset, path, at) {
            self.be_left(
                dataset,
                "its name or mount point has a space, a comma, a backslash or a byte that isn't printable ASCII, which the backup can't keep".into(),
            );
            return Ok(false);
        }
        if *dataset == be.dataset {
            self.make_dir(at, Some(dataset))?;
        } else if !self.h.is_real_dir(at) {
            self.be_left(
                dataset,
                format!("its mount point isn't a directory in {}", be.dataset),
            );
            return Ok(false);
        }
        let step = Step::Mount { target: at.clone() };
        let argv = ["mount", "-t", "zfs", "-o", options, dataset, at];
        if let Err(o) = self.act(step, &argv)? {
            self.be_left(dataset, format!("it won't mount: {}", o.why()));
            return Ok(false);
        }
        let why = "an inactive ZFS boot environment (not booted, mounted by nothing), which the boot menu can boot";
        self.note(format!(
            "ZFS {dataset}: {why}; mounted at {at} on the stick and backed up as {path} (F6)"
        ));
        self.extra.push(
            Obj::new()
                .set("kind", "zfs_be")
                .set("dev", dataset)
                .set("target", path)
                .set("at", at)
                .set("fstype", "zfs")
                .set("options", options)
                .set("why", why)
                .build(),
        );
        Ok(true)
    }
}

/// The boot environment of BES that the dataset DS belongs to, the outermost;
/// the root's own, `ROOT_DS`, and what is in it belong to none outside it,
/// and one that the root is in has only itself.
fn be_of<'b>(ds: &str, bes: &'b [String], root_ds: &str) -> Option<&'b String> {
    let inside = |ds: &str, be: &str| {
        ds.strip_prefix(be)
            .is_some_and(|below| below.is_empty() || below.starts_with('/'))
    };
    bes.iter()
        .filter(|be| inside(ds, be))
        .filter(|be| root_ds.is_empty() || !inside(root_ds, be) || ds == **be)
        .min_by_key(|be| be.len())
}

/// A filesystem as the dump has it, from its ROW of `zfs_tools`' columns;
/// ALT: the altroot, with no slash at its end.
fn dataset_json(row: &[String], alt: &str) -> Option<Value> {
    // autorewritten
    let [name, canmount, mounted, keystatus, mountpoint, active] = row else {
        return None;
    };
    let mountpoint = match mountpoint.strip_prefix(alt) {
        Some("") => "/",
        Some(rest) if rest.starts_with('/') && !alt.is_empty() => rest,
        _ => mountpoint,
    };
    let active = (active != "-").then(|| Obj::new().set("value", active).build());
    let properties = Obj::new().set_some(zfs_be::ZBM_ACTIVE, active);
    let dataset = Obj::new()
        .set("name", name)
        .set("type", "filesystem")
        .set("mountpoint", mountpoint)
        .set("canmount", canmount)
        .set("mounted", mounted)
        .set("keystatus", keystatus)
        .set("properties", properties.build());
    Some(dataset.build())
}

/// The mounts of BE's datasets that hold files, under DIR: its root, then
/// its children by path, parents first, as load mounts them
/// (`find_be_mounts`): one at /var after one at /var/lib would hide it.
fn be_mounts(be: &BootEnv, dir: &str) -> Vec<TreeBe> {
    // autorewritten
    let mut children: Vec<TreeBe> = be
        .children
        .iter()
        .filter_map(|c| be_mount(dir, &c.dataset, c.path.as_deref()?, c.legacy()))
        .collect();
    children.sort_by(|a, b| a.path.cmp(&b.path));
    let root = be_mount(dir, &be.dataset, &be.path, be.legacy());
    root.into_iter().chain(children).collect()
}

/// The mount of DATASET, which the backup has at PATH, under DIR; None when
/// PATH doesn't lie below `crate::zfs_be::BE_DIR` by plain names.  LEGACY:
/// whether its mountpoint is `legacy`.
fn be_mount(dir: &str, dataset: &str, path: &str, legacy: bool) -> Option<TreeBe> {
    // autorewritten
    let rel = path.strip_prefix(zfs_be::BE_DIR)?.strip_prefix('/')?;
    if rel.split('/').any(|c| matches!(c, "" | "." | "..")) {
        return None;
    }
    Some(TreeBe {
        dataset: dataset.to_string(),
        path: path.to_string(),
        options: zfs_be::ro_options(legacy),
        at: format!("{dir}/{rel}"),
    })
}

/// What `source/tests.rs`, which opens whole machines, doesn't see: the
/// rarer ways through each decision, and what fails on the way.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::host::{Host, Out};
    use crate::source::open::Opts;
    use crate::sys::TreeBe;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::LazyLock;

    static OPTS: LazyLock<Opts> = LazyLock::new(|| Opts {
        altroot: "/mnt/t".into(),
        work: "/run/w".into(),
        state_path: "/run/state".into(),
        ..Opts::default()
    });

    const MOUNTINFO: &str = "/proc/self/mountinfo";
    const GENERATOR: &str = "systemd/system-generators/systemd-gpt-auto-generator";

    /// A machine that answers from tables.
    #[derive(Default)]
    struct Stand {
        /// What is there, by path: a file with its text, a directory with a
        /// slash at its end, a link with `-> TARGET` for a text.
        there: BTreeMap<String, String>,
        /// The commands that don't just succeed, saying nothing; and the
        /// directories that can't be made or listed.
        answers: BTreeMap<String, Out>,
        /// The commands run and directories made, in order.
        did: RefCell<Vec<String>>,
        /// The state file as last written.
        saved: RefCell<String>,
    }

    impl Stand {
        /// A machine with the files that WORDS stand for (`file_of`) and
        /// MOUNTS in mountinfo.  The tree's root is on vdb.
        fn new(words: &str, mounts: &str) -> Self {
            // autorewritten
            let there = words.split_whitespace().map(file_of).collect();
            let host = Self {
                there,
                ..Self::default()
            };
            host.with(MOUNTINFO, mounts).answer(
                "lsblk -J -s -p -o NAME,KNAME,TYPE /dev/vdb2",
                Out::text(
                    r#"{"blockdevices":[{"name":"/dev/vdb2","kname":"/dev/vdb2","type":"part","children":[{"name":"/dev/vdb","kname":"/dev/vdb","type":"disk"}]}]}"#,
                ),
            )
        }

        fn with(mut self, path: &str, text: &str) -> Self {
            self.there.insert(path.to_string(), text.to_string());
            self
        }

        fn answer(mut self, command: &str, out: Out) -> Self {
            self.answers.insert(command.to_string(), out);
            self
        }

        /// WHAT, a command or a directory, fails.
        fn fails(self, what: &str) -> Self {
            self.answer(what, Out::fail(32, "no luck"))
        }

        /// The names in directory PATH; None when it is none.
        fn names(&self, path: &str) -> Option<BTreeSet<&str>> {
            // autorewritten
            let below = format!("{path}/");
            let inside: Vec<&str> = self
                .there
                .keys()
                .filter_map(|p| p.strip_prefix(&below))
                .collect();
            let names = inside.iter().filter_map(|p| p.split('/').next());
            (!inside.is_empty()).then(|| names.filter(|name| !name.is_empty()).collect())
        }
    }

    impl Host for Stand {
        fn run(&self, argv: &[&str]) -> Out {
            let command = argv.join(" ");
            let out = self.answers.get(&command).cloned();
            self.did.borrow_mut().push(command);
            out.unwrap_or(Out::text(""))
        }
        fn read(&self, path: &str) -> Option<String> {
            self.there.get(path).cloned()
        }
        fn read_dev(&self, _: &str, _: usize) -> Option<Vec<u8>> {
            unreachable!()
        }
        fn direct(&self, _: &str) -> Option<Box<dyn crate::bytes::ByteSource>> {
            unreachable!()
        }
        fn lexists(&self, path: &str) -> bool {
            self.there.contains_key(path) || self.is_real_dir(path)
        }
        fn is_real_dir(&self, path: &str) -> bool {
            self.names(path).is_some()
        }
        fn readlink(&self, path: &str) -> Option<String> {
            Some(self.there.get(path)?.strip_prefix("-> ")?.to_string())
        }
        fn realpath(&self, path: &str) -> Option<String> {
            self.readlink(path)
        }
        fn list(&self, path: &str) -> Vec<String> {
            let names = self.names(path).unwrap_or_default();
            names.into_iter().map(str::to_string).collect()
        }
        fn empty(&self, path: &str) -> Option<bool> {
            let names = self.names(path)?;
            (!self.answers.contains_key(path)).then_some(names.is_empty())
        }
        fn mkdir(&self, path: &str) -> Result<(), String> {
            self.did.borrow_mut().push(format!("mkdir {path}"));
            if self.answers.contains_key(path) {
                return Err("disk full".into());
            }
            Ok(())
        }
        fn write_private(&self, _: &str, text: &str, _: bool) -> Result<(), String> {
            *self.saved.borrow_mut() = text.to_string();
            Ok(())
        }
        fn remove(&self, _: &str) {
            unreachable!()
        }
        fn lock(&self, _: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
            unreachable!()
        }
        fn key_problem(&self, _: &str) -> Option<String> {
            unreachable!()
        }
        fn sleep(&self, _: u64) {
            unreachable!()
        }
        fn log(&self, _: &str) {}
    }

    /// An opener on HOST that has mounted /dev/vdb2 as the tree's root and
    /// has seen PARTS, each a partition of the disk its name says.
    fn opener<'a>(host: &'a Stand, parts: &[Dev]) -> Opener<'a> {
        // autorewritten
        let mut op = Opener::new(host, &OPTS);
        for disk in ["vda", "vdb", "vdc"] {
            let on_it = |p: &&Dev| p.kname.starts_with(disk);
            op.devs.push(Dev {
                name: format!("/dev/{disk}"),
                kname: disk.into(),
                ty: "disk".into(),
                children: parts.iter().filter(on_it).map(|p| p.name.clone()).collect(),
                ..Dev::default()
            });
        }
        op.devs.extend_from_slice(parts);
        op.mounts = vec![root_mount("/dev/vdb2")];
        op
    }

    fn root_mount(source: &str) -> Value {
        Obj::new().set("target", "/").set("source", source).build()
    }

    fn part(kname: &str, fstype: &str, label: &str) -> Dev {
        // autorewritten
        Dev {
            name: format!("/dev/{kname}"),
            kname: kname.into(),
            ty: "part".into(),
            fstype: fstype.into(),
            label: label.into(),
            partlabel: label.into(),
            ..Dev::default()
        }
    }

    /// An ESP with no PARTUUID, so its copy goes by its kernel name.
    fn esp(kname: &str, label: &str) -> Dev {
        Dev {
            parttype: crate::parttable::ESP.into(),
            ..part(kname, "vfat", label)
        }
    }

    /// The root on /dev/vdb2, an `ABRoot` one or not.
    fn plain_root(abroot: Option<&str>) -> Root {
        Root {
            at: RootAt::Dev {
                dev: "/dev/vdb2".into(),
                fstype: "ext4".into(),
            },
            abroot: abroot.map(str::to_string),
            deepin: false,
        }
    }

    /// The line mountinfo has for SOURCE (number DEVNO) at TARGET.
    fn mounted(devno: &str, source: &str, target: &str) -> String {
        format!("1 0 {devno} / {target} rw - x {source} rw\n")
    }

    /// The file a WORD of the tables stands for: a program's short name, or
    /// a path of the tree (one that begins with a slash: of the machine;
    /// GEN: `GENERATOR`; `#`: systemd/libsystemd-shared-), with `->TARGET` for a link.
    fn file_of(word: &str) -> (String, String) {
        // autorewritten
        let (path, text) = match word.split_once("->") {
            Some((path, target)) => (path, format!("-> {target}")),
            None => (word, String::new()),
        };
        let path = match path {
            "cbm" => "usr/bin/clr-boot-manager".into(),
            "gen" => format!("usr/lib/{GENERATOR}"),
            _ => path
                .replace("GEN", GENERATOR)
                .replace('#', "systemd/libsystemd-shared-"),
        };
        let path = if path.starts_with('/') {
            path
        } else {
            format!("/mnt/t/{path}")
        };
        (path, text)
    }

    // ---- the texts ----

    #[test]
    fn library_names_are_plain_file_names() {
        let found = "libsystemd-core-5.so\nlibsystemd-shared-a/b.so\n libsystemd-shared-5.so \nlibsystemd-shared-6.so\n";
        let want = ["libsystemd-shared-5.so", "libsystemd-shared-6.so"];
        assert_eq!(shared_lib_names(found), want);
    }

    #[test]
    fn what_is_no_mask() {
        // autorewritten
        for wrong in [
            "umask=0\u{e9}7",
            "fmask=017\u{e9},dmask=007",
            "fmask=0177,dmask=00777",
            "umask=077",
            "fmask=0177;dmask=0077",
            "fmask=0177,umask=0077",
            "fmask=0177,dmask=0087",
            "dmask=0077,fmask=0177",
        ] {
            assert_eq!(esp_masks(&[wrong]), None, "{wrong}");
            let after = [wrong, " umask=0027 "].join("\n");
            let found = esp_masks(&[&after, " umask=0027"]);
            assert_eq!(found.as_deref(), Some("umask=0027"), "{wrong}");
        }
    }

    #[test]
    fn an_esps_key_is_its_partuuid_where_that_is_a_plain_one() {
        // autorewritten
        for (partuuid, want) in [
            ("AB12CD34-0000-4000-8000-0F", "ab12cd34-0000-4000-8000-0f"),
            ("", "sdb1"),
            ("../x", "sdb1"),
            ("12g4", "sdb1"),
        ] {
            let d = Dev {
                partuuid: partuuid.into(),
                ..esp("sdb1", "")
            };
            assert_eq!(
                esp_key(&d, &[esp("sda1", ""), d.clone()]),
                want,
                "{partuuid}"
            );
        }
    }

    /// The ESPs sda1, sdb1, ... with their PARTUUIDs and volume IDs, and the
    /// place that each gets.
    #[test]
    fn no_two_esps_have_one_key() {
        for (ids, want) in [
            // Not alike: the PARTUUID, whatever the volume IDs.
            ("0a/1F-A 0b/1F-A", "0a 0b"),
            ("0A/1F-A 0a/1F-B", "1F-A 1F-B"),
            ("0a/1F-A 0a/1F-A", "sda1 sdb1"),
            ("0a/1F-A 0a/1f-a", "sda1 sdb1"),
            ("0a/1F-A 0a/", "1F-A sdb1"),
            ("0a/x 0a/1F-B", "sda1 1F-B"),
            ("0a/1F-A 0a/1F-B 0a/1F-B 0b/1F-C", "1F-A sdb1 sdc1 0b"),
            // Its volume ID is another's too, or another's PARTUUID.
            ("0a/1F-A 0a/1F-B 0b/1F-A", "sda1 1F-B 0b"),
            ("0a/0b 0a/1F-B 0b/1F-C", "sda1 1F-B 0b"),
            // None at all isn't one that they share.
            ("/1F-A /1F-B", "sda1 sdb1"),
        ] {
            let esps: Vec<Dev> = ids
                .split(' ')
                .zip('a'..)
                .map(|(ids, disk)| {
                    let (partuuid, uuid) = ids.split_once('/').unwrap();
                    Dev {
                        partuuid: partuuid.into(),
                        uuid: uuid.into(),
                        ..esp(&format!("sd{disk}1"), "")
                    }
                })
                .collect();
            let keys: Vec<String> = esps.iter().map(|d| esp_key(d, &esps)).collect();
            assert_eq!(keys.join(" "), want, "{ids}");
        }
    }

    #[test]
    fn the_init_label_is_the_last_one_said() {
        // autorewritten
        let image = r#"{"thinInitVolume": "vos-init", "partLabelA": "vos-a"}"#;
        for (etc, want) in [
            (r#"{"thininitvolume": "mine"}"#, "mine"),
            (
                r#"{"thinInitVolume": "one", "THININITVOLUME": "two"}"#,
                "two",
            ),
            (r#"{"thinInitVolume": ""}"#, "vos-init"),
            (r#"["thinInitVolume"]"#, "vos-init"),
            ("not json", "vos-init"),
        ] {
            let files = [Some(image.to_string()), Some(etc.to_string())];
            assert_eq!(abroot_init_label(&files).as_deref(), Some(want), "{etc}");
        }
        assert_eq!(abroot_init_label(&[None, Some("{}".into())]), None);
    }

    // ---- which ESP goes where ----

    /// Only what is mounted at the altroot or below it counts.
    #[test]
    fn in_the_tree_by_name_number_or_link() {
        // autorewritten
        let link = "/dev/disk/by-label/E";
        for (devno, source, target, majmin, want) in [
            ("9:9", "/dev/vda1", "/mnt/t", "", true),
            ("9:9", "/dev/vda1", "/mnt/t/boot", "", true),
            ("9:9", "/dev/vda1", "/mnt/tx", "", false),
            ("9:9", "/dev/vda1", "/mnt", "", false),
            ("9:9", "/dev/root", "/mnt/t/boot", "9:9", true),
            ("9:9", "/dev/root", "/mnt/t/boot", "9:8", false),
            ("9:9", "/dev/root", "/boot", "9:9", false),
            // No number is nobody's number.
            ("", "/dev/root", "/mnt/t/boot", "", false),
            ("9:9", link, "/mnt/t/boot", "", true),
            ("9:9", "/dev/disk/by-label/F", "/mnt/t/boot", "", false),
        ] {
            let links = "/dev/disk/by-label/E->/dev/vda1 /dev/disk/by-label/F->/dev/vda11";
            let host = Stand::new(links, &mounted(devno, source, target));
            let d = Dev {
                majmin: majmin.into(),
                ..esp("vda1", "")
            };
            let what = format!("{devno} {source} at {target}, {majmin}");
            assert_eq!(opener(&host, &[]).in_tree(&d), want, "{what}");
        }
    }

    /// The files of the root (`file_of`), the partitions (`=NAME`: with that
    /// label) and where each ESP goes, in short (`placed`).  The root is on
    /// vdb; vdc1 is mounted in the tree.
    #[test]
    fn each_esp_goes_where_the_system_would_have_it() {
        // autorewritten
        let table = "
            no tool                       | boot/ efi/                      | vda1 vdb1                | vda1 copied, vdb1 copied
            Solus: the named one          | cbm boot/                       | vda1=ESP vdb1            | vda1 /boot esp_cbm, vdb1 copied
            the first named               | cbm boot/                       | vda1=ESP vdb1=ESP        | vda1 /boot esp_cbm, vdb1 copied
            none named so                 | cbm boot/                       | vda1=esp vdb1            | vdb1 /boot esp_cbm, vda1 copied
            cbm in sbin                   | usr/sbin/clr-boot-manager boot/ | vda1 vdb1                | vdb1 /boot esp_cbm, vda1 copied
            on another disk               | cbm boot/                       | vda1                     | vda1 copied
            cbm, a full /boot             | cbm boot/x                      | vda1 vdb1                | vda1 copied, vdb1 copied
            both tools                    | cbm gen boot/                   | vda1=ESP vdb1            | vda1 /boot esp_cbm, vdb1 copied
            both, a full /boot            | cbm gen boot/x efi/             | vda1=ESP vdb1            | vdb1 /efi esp_gpt_auto, vda1 copied
            gpt-auto: the root disk's     | gen boot/ efi/                  | vda1=ESP vdb1            | vdb1 /boot esp_gpt_auto, vda1 copied
            generator in /lib             | lib/GEN boot/                   | vda1 vdb1                | vdb1 /boot esp_gpt_auto, vda1 copied
            on another disk               | gen boot/                       | vda1                     | vda1 copied
            no other ESP                  | gen boot/                       | vdb1                     | vdb1 /boot esp_gpt_auto
            a full /boot                  | gen boot/x efi/                 | vda1 vdb1                | vdb1 /efi esp_gpt_auto, vda1 copied
            a link for /boot              | gen boot->efi efi/              | vda1 vdb1                | vdb1 /efi esp_gpt_auto, vda1 copied
            both full                     | gen boot/x efi/x                | vda1 vdb1                | vda1 copied, vdb1 copied
            XBOOTLDR                      | gen boot/ efi/                  | vda1 vdb1 vdb3=XBOOTLDR  | vdb1 /efi esp_gpt_auto, vda1 copied
            XBOOTLDR, no /efi             | gen boot/                       | vda1 vdb1 vdb3=XBOOTLDR  | vda1 copied, vdb1 copied
            another disk's                | gen boot/ efi/                  | vda1 vdb1 vda3=XBOOTLDR  | vdb1 /boot esp_gpt_auto, vda1 copied
            an ESP in the tree            | gen boot/ efi/                  | vda1 vdb1 vdc1           | vda1 copied, vdb1 copied
            in the order of their numbers | cbm boot/                       | vdb10 vdb2 vda2 vda1=ESP | vda1 /boot esp_cbm, vda2 copied, vdb2 copied, vdb10 copied
            no ESP                        | gen cbm boot/                   | vdb3=XBOOTLDR            |
        ";
        let mounts = mounted("9:9", "/dev/vdc1", "/mnt/t/x");
        for row in table.trim().lines() {
            let columns: Vec<&str> = row.split('|').map(str::trim).collect();
            let [what, files, parts, want] = columns[..] else {
                panic!("{row}");
            };
            let host = Stand::new(&format!("run/ {files}"), &mounts);
            let mut op = opener(&host, &parts_of(parts));
            assert_eq!(op.extra_filesystems(&plain_root(None)), Ok(()), "{what}");
            assert_eq!(placed(&op), want, "{what}: {files}, {parts}");
            if want.contains("esp_cbm") {
                assert_eq!(op.extra[0].get_str("options"), Some("ro,utf8"));
            }
            let tmpfs = host.did.borrow().iter().any(|c| c.contains("bko-esp"));
            assert_eq!(tmpfs, want.contains("copied"), "{what}");
        }
    }

    fn parts_of(words: &str) -> Vec<Dev> {
        // autorewritten
        let part_of = |word: &str| match word.split_once('=') {
            None => esp(word, ""),
            Some((kname, "XBOOTLDR")) => Dev {
                parttype: crate::parttable::XBOOTLDR.into(),
                ..part(kname, "vfat", "")
            },
            Some((kname, label)) => esp(kname, label),
        };
        words.split(' ').map(part_of).collect()
    }

    /// The extra mounts of OP, short: each one's device, place and kind, or
    /// that it is copied where the copies go.
    fn placed(op: &Opener<'_>) -> String {
        // autorewritten
        let line = |e: &Value| {
            let field = |k| e.get_str(k).unwrap();
            let dev = field("dev").trim_start_matches("/dev/");
            match (field("target"), field("kind")) {
                (at, "esp_copy") if at == format!("/run/bko-esp/{dev}") => format!("{dev} copied"),
                (at, kind) => format!("{dev} {at} {kind}"),
            }
        };
        op.extra.iter().map(line).collect::<Vec<_>>().join(", ")
    }

    /// Nothing is mounted over a /boot that something is mounted on.
    #[test]
    fn a_mounted_boot_isnt_an_empty_one() {
        let host = Stand::new(
            "gen boot/ efi/ run/",
            &mounted("9:9", "tmpfs", "/mnt/t/boot"),
        );
        let mut op = opener(&host, &[esp("vdb1", "")]);
        assert_eq!(op.extra_filesystems(&plain_root(None)), Ok(()));
        assert_eq!(placed(&op), "vdb1 /efi esp_gpt_auto");
    }

    /// No root mounted, one on ZFS, and one that lsblk can't place.
    #[test]
    fn no_esp_is_on_the_disk_of_a_root_without_one() {
        // autorewritten
        for source in [None, Some("rpool/ROOT/x"), Some("/dev/vdx2")] {
            let host = Stand::new("cbm gen boot/ run/", "")
                .fails("lsblk -J -s -p -o NAME,KNAME,TYPE /dev/vdx2");
            let mut op = opener(&host, &[esp("vdb1", "")]);
            op.mounts = source.map(root_mount).into_iter().collect();
            assert_eq!(op.extra_filesystems(&plain_root(None)), Ok(()));
            assert_eq!(placed(&op), "vdb1 copied", "{source:?}");
        }
    }

    #[test]
    fn all_the_disks_under_a_btrfs_root() {
        // autorewritten
        let md = r#"{"blockdevices":[{"name":"/dev/md0","kname":"/dev/md0","type":"raid1","children":[{"name":"/dev/vda","kname":"/dev/vda","type":"disk"},{"name":"/dev/vdb","kname":"/dev/vdb","type":"disk"}]}]}"#;
        let lsblk = "lsblk -J -s -p -o NAME,KNAME,TYPE /dev/md0";
        let host = Stand::new("", "").answer(lsblk, Out::text(md));
        let at = RootAt::Btrfs {
            dev: "/dev/md0".into(),
            uuid: String::new(),
            id: 5,
            path: String::new(),
        };
        let root = Root {
            at,
            ..plain_root(None)
        };
        assert_eq!(opener(&host, &[]).root_disks(&root), ["vda", "vdb"]);
    }

    // ---- gpt-auto's options ----

    /// The root's files, the library its generator names, and which files
    /// are searched for the masks (`gen` has some, the others none).
    #[test]
    fn the_masks_come_from_the_roots_own_systemd() {
        // autorewritten
        let grep_names = r"grep -a -o -E libsystemd-shared-[0-9A-Za-z._+~-]+\.so ";
        let grep_masks = "grep -a -o -E fmask=0[0-7]{3},dmask=0[0-7]{3}|umask=0[0-7]{3} ";
        let generator = file_of("gen").0;
        let ours = "fmask=0133,dmask=0022";
        for (files, named, searched) in [
            ("gen lib/GEN", "", "gen lib/GEN"),
            ("usr->sys sys/lib/GEN", "", "sys/lib/GEN"),
            // No name in the generator: the only library there is.
            ("usr/lib/#5.so", "", "usr/lib/#5.so"),
            ("usr/lib/#5.so usr/lib/#6.so", "", ""),
            ("usr/lib/systemd/x.so usr/lib/#5.so.1", "", ""),
            // One library by two paths (a merged /usr) is still the only one.
            ("gen lib->usr/lib usr/lib/#5.so", "", "gen usr/lib/#5.so"),
            // The one named, in the first directory that has it.
            ("gen usr/lib/#5.so usr/lib/#6.so", "6", "gen usr/lib/#6.so"),
            ("gen usr/lib/#5.so", "6", "gen"),
            ("gen usr/lib/#5.so->gone", "5", "gen"),
            ("gen usr/lib/#5.so.1", "5", "gen"),
            (
                "gen lib/#5.so usr/lib/a-linux-b/#5.so",
                "5",
                "gen lib/#5.so",
            ),
            ("gen usr/lib64/#5.so lib/#5.so", "5", "gen usr/lib64/#5.so"),
            // (/lib, a link to itself, is no end of the search.)
            (
                "gen lib->lib usr/lib/a-linux-b/#5.so",
                "5",
                "gen usr/lib/a-linux-b/#5.so",
            ),
        ] {
            let names = match named {
                "" => String::new(),
                n => format!("libsystemd-shared-{n}.so"),
            };
            let host = Stand::new(files, "")
                .answer(&[grep_names, &generator].concat(), Out::text(&names))
                .answer(&[grep_masks, &generator].concat(), Out::text(ours));
            let mut op = opener(&host, &[]);
            let options = op.gpt_auto_options(&esp("vda1", ""));
            let masks = if files.starts_with("gen") {
                ours
            } else {
                "umask=0077"
            };
            let want = format!("{masks},noexec,nosuid,nodev");
            assert_eq!(options, want, "{files}");
            let searched: Vec<String> = searched
                .split_whitespace()
                .map(|word| file_of(word).0)
                .collect();
            let shown = searched.join(", ").replace("/mnt/t", "");
            assert!(
                op.notes[0].contains(&format!("systemd's {shown}")),
                "{:?}",
                op.notes
            );
            let mut did = host.did.take();
            did.retain(|command| command.starts_with(grep_masks));
            let want: Vec<String> = searched
                .iter()
                .map(|path| [grep_masks, path].concat())
                .collect();
            assert_eq!(did, want, "{files}, {named}");
        }
    }

    // ---- the mounts ----

    /// Without the options the stick's kernel doesn't take, which `extra`
    /// then doesn't name either.
    #[test]
    fn an_extra_mount_has_the_options_really_used() {
        // autorewritten
        let config = "CONFIG_VFAT_FS=m\nCONFIG_FAT_DEFAULT_IOCHARSET=\"ascii\"\n";
        let full = "ro,umask=0077,iocharset=ascii";
        let command = format!("mount -t vfat -o {full} /dev/vda1 /mnt/t/efi");
        let host = || Stand::new("", "").with("/mnt/t/boot/config-7.0", config);
        for (host, used) in [(host(), full), (host().fails(&command), "ro")] {
            let mut op = opener(&host, &[]);
            let done = op.extra_mount(&esp("vda1", ""), "/efi", "a_kind", "why", "umask=0077");
            assert_eq!(done, Ok(()));
            let entry = format!(
                r#"{{"kind":"a_kind","dev":"/dev/vda1","target":"/efi","fstype":"vfat","options":"{used}","why":"why"}}"#
            );
            assert_eq!(op.extra[0].compact(), entry);
            let note = "/dev/vda1: why; mounted at /efi and backed up (D9)";
            assert_eq!(op.notes.last().unwrap(), note);
        }
    }

    /// The init LV (vda2; vda1 has its label too, but is mounted already),
    /// by its type and the directory there is for it.
    #[test]
    fn when_the_init_lv_is_mounted() {
        // autorewritten
        let label = r#"{"thinInitVolume": "init"}"#;
        let mount = "vda2 /boot/init abroot_init";
        for (abroot, json, place, fstype, want, notes) in [
            (Some("a"), label, "boot/init/", "xfs", mount, 1),
            (None, label, "boot/init/", "xfs", "", 0),
            (Some("a"), "{}", "boot/init/", "xfs", "", 0),
            (Some("a"), label, "boot/init/x", "xfs", "", 1),
            (Some("a"), label, "boot/", "xfs", "", 1),
            (Some("a"), label, "boot/init/", "f2fs", "", 1),
        ] {
            let mounts = mounted("9:9", "/dev/vda1", "/mnt/t/x");
            let host = Stand::new(place, &mounts).with("/mnt/t/usr/share/abroot/abroot.json", json);
            let parts = ["vda1", "vda2"].map(|kname| part(kname, fstype, "init"));
            let mut op = opener(&host, &parts);
            assert_eq!(op.abroot_init(&plain_root(abroot)), Ok(()));
            assert_eq!(placed(&op), want, "{json} {place} {fstype}");
            assert_eq!(op.notes.len(), notes, "{json} {place} {fstype}");
            let types = op.extra.iter().map(|e| e.get_str("fstype"));
            let sources = op.mounts[1..].iter().map(|m| m.get_str("source"));
            for (fstype, source) in types.zip(sources) {
                assert_eq!((fstype, source), (Some("xfs"), Some("/dev/vda2")));
            }
        }
    }

    #[test]
    fn copies_have_the_options_of_fstabs_esp() {
        // autorewritten
        let (boot, efi, boot_efi) = (
            "a /boot vfat umask=0001 0 0\n",
            "a /efi/ vfat umask=0002 0 0\n",
            "a /boot/efi vfat umask=0003 0 0\n",
        );
        for (fstab, want) in [
            (vec![], "ro,utf8"),
            (vec![boot], "ro,umask=0001,utf8"),
            (vec![boot, efi], "ro,umask=0002,utf8"),
            (vec![boot, efi, boot_efi], "ro,umask=0003,utf8"),
            (vec!["a /boot ext4 noatime 0 0\n"], "ro,utf8"),
        ] {
            let host = Stand::new("run/", "").with("/mnt/t/etc/fstab", &fstab.concat());
            let mut op = opener(&host, &[]);
            assert_eq!(op.tree_esps(&[esp("vda1", "")]), Ok(()));
            assert_eq!(op.state.tree_esps[0].options, want, "{fstab:?}");
            let place =
                "mounted at /run/w/esp/vda1 on the stick and backed up as /run/bko-esp/vda1 (D9)";
            assert!(op.notes[0].ends_with(place), "{:?}", op.notes);
            assert!(host.saved.borrow().contains("/run/bko-esp/vda1"));
        }
    }

    /// The copies' directories, tmpfs and mounts, and the boot environments'.
    #[test]
    fn copies_that_cant_be_made_stop_the_run() {
        // autorewritten
        let tmpfs = "mount -t tmpfs -o size=1m,nr_inodes=4096,mode=0700";
        let be_tmpfs = format!("{tmpfs} bko-be /run/w/be");
        let esp_tmpfs = format!("{tmpfs} bko-esp /run/w/esp");
        let copy = "mount -t vfat -o ro,utf8 /dev/vda1 /run/w/esp/vda1";
        for (what, code, dev) in [
            ("/run/w/be", "state_unwritable", None),
            (&be_tmpfs, "mount_failed", Some("/run/w/be")),
            ("/run/w/be/a", "state_unwritable", Some("rpool/a")),
            ("/run/w/esp", "state_unwritable", None),
            (&esp_tmpfs, "mount_failed", Some("/run/w/esp")),
            ("/run/w/esp/vda1", "state_unwritable", Some("/dev/vda1")),
            (copy, "mount_failed", Some("/dev/vda1")),
        ] {
            let host = with_zfs(
                Stand::new("run/", ""),
                "rpool",
                &["rpool/a on no - /mnt/t -"],
            );
            let host = host.fails(what);
            let mut op = opener(&host, &[esp("vda1", ""), esp("vdc1", "")]);
            op.pools = vec!["rpool".into()];
            let refused = op.extra_filesystems(&plain_root(None)).unwrap_err();
            assert_eq!(
                (refused.code, refused.dev.as_deref()),
                (code, dev),
                "{what}"
            );
            let last = host.did.take().pop().unwrap();
            assert_eq!(last.trim_start_matches("mkdir "), what);
        }
    }

    /// The root's files: no /run, or something of its own where the copies
    /// or the boot environments go in the backup, if only a link.
    #[test]
    fn copies_the_backup_has_no_place_for() {
        // autorewritten
        let be = "rpool/a /run/bko-be/a zfs_be";
        for (files, want) in [
            ("run->var/run var/run/", ""),
            ("run/ run/bko-esp->x", be),
            ("run/ run/bko-be->x", "vda1 copied"),
        ] {
            let rows = ["rpool/a on no - /mnt/t -"];
            let host = with_zfs(Stand::new(files, ""), "rpool", &rows);
            let mut op = opener(&host, &[esp("vda1", "")]);
            op.pools = vec!["rpool".into()];
            assert_eq!(op.extra_filesystems(&plain_root(None)), Ok(()));
            assert_eq!(placed(&op), want, "{files}");
            // One for each kind, copied or not.
            assert_eq!(
                op.notes.len() + op.bes_left.len(),
                2,
                "{files}: {:?}",
                op.notes
            );
        }
    }

    // ---- the boot environments ----

    const LIST_PLAIN: &str = "zfs list -r -H -o name,canmount,mounted,keystatus -t filesystem";
    const LIST_FREE: &str =
        "zfs list -r -H -o name,mountpoint,org.zfsbootmenu:active -t filesystem";

    /// HOST with POOLS that hold the filesystems ROWS: name, canmount,
    /// mounted, keystatus, mountpoint and `ZFSBootMenu`'s property.
    fn with_zfs(host: Stand, pools: &str, rows: &[&str]) -> Stand {
        // autorewritten
        let columns = |which: &[usize]| {
            let line = |row: &&str| {
                let fields: Vec<&str> = row.split(' ').collect();
                which
                    .iter()
                    .map(|i| fields[*i])
                    .collect::<Vec<_>>()
                    .join("\t")
                    + "\n"
            };
            Out::text(&rows.iter().map(line).collect::<String>())
        };
        host.answer(&format!("{LIST_PLAIN} {pools}"), columns(&[0, 1, 2, 3]))
            .answer(&format!("{LIST_FREE} {pools}"), columns(&[0, 4, 5]))
    }

    /// The datasets that `inactive_bes` mounts for an opener with OPTS and
    /// POOLS on HOST, and what it notes.
    fn mounted_bes(host: &Stand, opts: &Opts, pools: &str) -> (Vec<TreeBe>, Vec<String>) {
        let op = opened_bes(host, opts, pools);
        (op.state.tree_bes, op.notes)
    }

    /// The opener of `mounted_bes`.
    fn opened_bes<'a>(host: &'a Stand, opts: &'a Opts, pools: &str) -> Opener<'a> {
        let mut op = Opener::new(host, opts);
        op.pools = pools.split(' ').map(str::to_string).collect();
        assert_eq!(op.inactive_bes(), Ok(()));
        for be in &op.state.tree_bes {
            assert!(host.saved.borrow().contains(&be.path), "{be:?}");
        }
        op
    }

    fn names(bes: &[TreeBe]) -> Vec<&str> {
        bes.iter().map(|be| be.dataset.as_str()).collect()
    }

    /// Each dataset that can't be mounted is passed over, with why, and
    /// the rest goes on; a boot environment whose root can't be is left whole.
    #[test]
    fn datasets_that_arent_mounted() {
        // autorewritten
        let dirs = [
            "a/lib", "a/lib/x", "a/opt", "a/usr", "a/var", "b/usr", "z/usr",
        ];
        let dirs = dirs.map(|dir| format!("/run/w/be/{dir}/")).join(" ");
        let mount = "mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec";
        let host = with_zfs(
            Stand::new(&format!("run/ {dirs}"), ""),
            "rpool",
            &[
                "rpool/a noauto no - /mnt/t -",
                "rpool/a/0 on no - none -",
                // By path, not by name: /lib before /lib/x.
                "rpool/a/1 on no - /mnt/t/lib/x -",
                "rpool/a/2 on no - /mnt/t/lib -",
                "rpool/a/3 on no - /mnt/t/none -",
                "rpool/a/4 on no - /mnt/t/opt -",
                "rpool/a/5 on no - /mnt/t/opt -",
                "rpool/a/6 on no - /mnt/t/usr -",
                "rpool/a/7 on no - /mnt/t/l,w -",
                "rpool/a/8 on no - /mnt/t/lib/../y -",
                "rpool/a/9 on no - /mnt/t/var -",
                "rpool/b noauto no - /mnt/t -",
                "rpool/b/usr on no - /mnt/t/usr -",
                "rpool/c,d noauto no - /mnt/t -",
                "rpool/c,d/usr on no - /mnt/t/usr -",
                "rpool/k noauto no unavailable /mnt/t -",
                "rpool/z noauto no - /mnt/t -",
                "rpool/z/usr on no - legacy -",
            ],
        )
        .fails(&format!("{mount} rpool/a/6 /run/w/be/a/usr"))
        .fails(&format!("{mount} rpool/b /run/w/be/b"));
        let op = opened_bes(&host, &OPTS, "rpool");
        let (bes, notes, whys) = (op.state.tree_bes, op.notes, op.bes_left);
        let want = ["a", "a/2", "a/1", "a/5", "a/9", "z", "z/usr"].map(|ds| format!("rpool/{ds}"));
        assert_eq!(names(&bes), want);
        // (Only a legacy one goes without zfsutil.)
        assert_eq!(bes[5].options, "ro,zfsutil,nodev,nosuid,noexec");
        assert_eq!(bes[6].options, "ro,nodev,nosuid,noexec");
        assert!(notes.len() == bes.len() && notes.iter().all(|note| note.ends_with("(F6)")));
        let left = [
            ("rpool/a/7", "the backup can't keep"),
            ("rpool/a/3", "isn't a directory in rpool/a"),
            ("rpool/a/4", "rpool/a/5 is mounted at its place"),
            ("rpool/a/6", "exit 32: no luck"),
            ("rpool/b", "exit 32: no luck"),
            ("rpool/c,d", "the backup can't keep"),
            ("rpool/k", "isn't loaded"),
        ];
        assert_eq!(whys.len(), left.len(), "{whys:#?}");
        for ((of, why), (dataset, has)) in whys.iter().zip(left) {
            assert!(of == dataset && why.contains(has), "{of}: {why}");
        }
    }

    /// The altroot is taken off a mountpoint, and only the altroot;
    /// `ZFSBootMenu`'s property is heeded as in the dump.
    #[test]
    fn which_datasets_are_inactive_boot_environments() {
        // autorewritten
        let alt = "/mnt/t";
        for (what, altroot, rows, want) in [
            ("at the altroot", alt, "a on no - /mnt/t -", "a"),
            ("a slash more", "/mnt/t/", "a on no - /mnt/t -", "a"),
            ("no altroot", "/", "a on no - / -", "a"),
            ("beside it", alt, "a on no - /mnt/tx -", ""),
            (
                "a child",
                alt,
                "a on no - /mnt/t -, a/1 on no - /mnt/tx -",
                "a a/mnt/tx",
            ),
            ("legacy", alt, "a on no - legacy -", ""),
            ("legacy, on", alt, "a on no - legacy on", "a"),
            ("off", alt, "a on no - /mnt/t off", ""),
            // (`-` is no value: the parent's is inherited.)
            (
                "parent on",
                alt,
                "p on no - none on, p/a on no - legacy -",
                "a",
            ),
            ("a container", alt, "a off no - /mnt/t -", ""),
            ("mounted", alt, "a on yes - /mnt/t -", ""),
        ] {
            let opts = Opts {
                altroot: altroot.into(),
                ..OPTS.clone()
            };
            // (An altroot with a slash at its end makes two of it.)
            let dirs = "run/ /mnt/t//run/ //run/ /run/w/be/a/mnt/tx/";
            let rows: Vec<String> = rows.split(", ").map(|row| format!("r/{row}")).collect();
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let host = with_zfs(Stand::new(dirs, ""), "r", &rows);
            let (bes, _) = mounted_bes(&host, &opts, "r");
            let at: Vec<&str> = bes
                .iter()
                .filter_map(|be| be.path.strip_prefix("/run/bko-be/"))
                .collect();
            assert_eq!(at.join(" "), want, "{what}");
            let made = host.did.borrow().iter().any(|c| c.starts_with("mkdir"));
            assert_eq!(made, !want.is_empty(), "{what}");
        }
    }

    /// `TrueNAS`: the pool's bootfs is the booted one, though nothing mounts
    /// it; each pool is asked for its own.
    #[test]
    fn a_truenas_bootfs_isnt_inactive() {
        // autorewritten
        let failed = Out {
            code: Some(1),
            ..Out::text("boot-pool/ROOT/a\n")
        };
        for (bootfs, want) in [
            (Out::text("boot-pool/ROOT/a\n"), &["boot-pool/ROOT/b"][..]),
            (Out::text("-\n"), &["boot-pool/ROOT/a", "boot-pool/ROOT/b"]),
            (failed, &["boot-pool/ROOT/a", "boot-pool/ROOT/b"]),
        ] {
            let rows = [
                "boot-pool/ROOT/a on no - legacy -",
                "boot-pool/ROOT/b on no - legacy -",
            ];
            let host = with_zfs(Stand::new("run/", ""), "tank boot-pool", &rows)
                .answer("zpool get -H -o value bootfs boot-pool", bootfs);
            let (bes, _) = mounted_bes(&host, &OPTS, "tank boot-pool");
            assert_eq!(names(&bes), want);
            let legacy = "ro,nodev,nosuid,noexec";
            assert!(bes.iter().all(|be| be.options == legacy), "{bes:?}");
        }
    }

    #[test]
    fn pools_that_cant_be_listed_dont_stop_the_run() {
        let host = Stand::new("run/", "").fails(&format!("{LIST_PLAIN} rpool"));
        let op = opened_bes(&host, &OPTS, "rpool");
        assert!(op.state.tree_bes.is_empty());
        let row = op.unmounted[0].compact();
        assert!(
            row.contains(r#""kind":"boot_environment","name":"rpool","unlisted":true,"why":"they can't be listed (zfs list"#),
            "{row}"
        );
    }
}
