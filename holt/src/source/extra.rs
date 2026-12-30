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
//!   2026-12-10): `ESP_COPIES`, one directory per PARTUUID, backed up as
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
//! them), and so does a boot environment that can't be read (its key not
//! loaded) or mounted; anything else nothing mounts still stops the run.

use super::{MOUNTABLE, Opener, R, Refusal, Root, RootAt, Step, refuse_dev};
use crate::json::{Obj, Value};
use crate::source::parse::{self, Dev};
use crate::sys::TreeEsp;

/// Our tmpfs for the mounts on the stick (`ESP_COPIES`, `BE_COPIES`):
/// small, it holds directories only; 0700, as a directory of our own.
const COPIES_TMPFS_OPTS: &str = "size=1m,nr_inodes=4096,mode=0700";

/// Where the ESP copies are mounted on the stick, under the opener's work
/// directory (`super::WORK`): one directory per PARTUUID (`esp_key`).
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

/// The directory name an ESP gets under `TREE_ESP_DIR`: its PARTUUID
/// (lower case), else its kernel name.
pub(super) fn esp_key(d: &Dev) -> String {
    let partuuid = d.partuuid.to_ascii_lowercase();
    let plain = |b: u8| b.is_ascii_hexdigit() || b == b'-';
    if !partuuid.is_empty() && partuuid.bytes().all(plain) {
        partuuid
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
            let key = esp_key(d);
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

    /// The imported pools' filesystems as the dump's `storage.zfs.tools`
    /// has them, as far as `crate::zfs_be::list` reads them: name,
    /// mountpoint (the altroot taken off, as the dump does), canmount,
    /// mounted, keystatus, ZFSBootMenu's `active` property; each pool's
    /// bootfs.
    fn zfs_tools(&self) -> Result<Value, String> {
        let alt = self.o.altroot.trim_end_matches('/').to_string();
        let rows = self
            .zfs_rows(
                &["canmount", "mounted", "keystatus"],
                &["mountpoint", crate::zfs_be::ZBM_ACTIVE],
            )
            .map_err(|e| e.text)?;
        let mut datasets = Vec::new();
        for r in &rows {
            let [name, cm, mounted, ks, mp, active] = r.as_slice() else {
                continue;
            };
            let mp = match mp.strip_prefix(&alt) {
                Some("") => "/",
                Some(rest) if rest.starts_with('/') && !alt.is_empty() => rest,
                _ => mp.as_str(),
            };
            let mut props = Obj::new();
            if active != "-" {
                props.put(
                    crate::zfs_be::ZBM_ACTIVE,
                    Obj::new().set("value", active.as_str()).build(),
                );
            }
            datasets.push(
                Obj::new()
                    .set("name", name.as_str())
                    .set("type", "filesystem")
                    .set("mountpoint", mp)
                    .set("canmount", cm.as_str())
                    .set("mounted", mounted.as_str())
                    .set("keystatus", ks.as_str())
                    .set("properties", props.build())
                    .build(),
            );
        }
        let mut imported = Vec::new();
        for p in &self.pools {
            let o = self.cmd(&["zpool", "get", "-H", "-o", "value", "bootfs", p]);
            let b = o.stdout.trim_end_matches('\n');
            let mut props = Obj::new();
            if o.ok() && !b.is_empty() && b != "-" {
                props.put("bootfs", b);
            }
            imported.push(
                Obj::new()
                    .set("name", p.as_str())
                    .set("properties", props.build())
                    .build(),
            );
        }
        Ok(Obj::new()
            .set("imported_pools", imported)
            .set("datasets", datasets)
            .build())
    }

    /// F6 (the user 2026-12-16): each inactive ZFS boot environment's
    /// datasets, mounted read-only on the stick under `BE_COPIES` at their
    /// paths below `crate::zfs_be::BE_DIR` (the backup puts the directory
    /// there).  Without a /run directory in the root (the backup would make
    /// one it never had), or with a /run/bko-be of the root's own (they
    /// would mix with it), none is; nor one that can't be read (its key not
    /// loaded) or mounted, nor a dataset of one whose mount point isn't a
    /// directory in it.  Those stay in `unmounted`, as before.
    #[allow(clippy::too_many_lines)]
    fn inactive_bes(&mut self) -> R<()> {
        if self.pools.is_empty() {
            return Ok(());
        }
        let tools = match self.zfs_tools() {
            Ok(t) => t,
            Err(e) => {
                self.note(format!(
                    "the pools' boot environments can't be listed ({e}): an inactive one isn't backed up"
                ));
                return Ok(());
            }
        };
        // DECISION(inactive-boot-environments): ZFS boot environments that aren't booted are backed
        // up and restored too, as full copies. Alternative: only the booted one, as
        // --no-inactive-bes does at the restore. User, 2026-12-16.
        let bes: Vec<crate::zfs_be::BootEnv> = crate::zfs_be::list(&tools)
            .into_iter()
            .filter(crate::zfs_be::BootEnv::inactive)
            .collect();
        if bes.is_empty() {
            return Ok(());
        }
        let alt = self.o.altroot.clone();
        let be_dir = crate::zfs_be::BE_DIR;
        let names = bes.iter().map(|b| b.dataset.as_str()).collect::<Vec<_>>().join(", ");
        if !self.safe_target("/run") {
            self.note(format!(
                "{names}: no inactive boot environment can be backed up with the tree (the root has no /run that is a real directory to keep them under: the backup would make one it never had)"
            ));
            return Ok(());
        }
        if self.h.lexists(&format!("{alt}{be_dir}")) {
            self.note(format!(
                "{names}: no inactive boot environment can be backed up with the tree (the root has its own {be_dir}, which the backup's would mix with)"
            ));
            return Ok(());
        }
        let dir = format!("{}/{BE_COPIES}", self.o.work);
        self.h.mkdir(&dir).map_err(|e| Refusal {
            code: "state_unwritable",
            text: format!("can't make {dir}: {e}"),
            dev: None,
        })?;
        if let Err(o) = self.act(
            Step::Mount {
                target: dir.clone(),
            },
            &["mount", "-t", "tmpfs", "-o", COPIES_TMPFS_OPTS, "bko-be", &dir],
        )? {
            return refuse_dev(
                "mount_failed",
                &dir,
                format!("a tmpfs won't mount at {dir}: {}", o.why()),
            );
        }
        let mut made: Vec<crate::sys::TreeBe> = Vec::new();
        // (No two BEs' places nest: `zfs_be::build` gives every BE its
        // whole name where two short ones would.)
        for be in &bes {
            if be.locked {
                self.note(format!(
                    "ZFS boot environment {}: its key isn't loaded, so it can't be read: not backed up",
                    be.dataset
                ));
                continue;
            }
            // A descendant another one is mounted on top of (one path):
            // the backup holds the top one's files, as it would have.
            let shadowed = crate::zfs_be::shadowed(be);
            // Its children by path, parents first, as load mounts them
            // (`find_be_mounts`): one at /var after one at /var/lib would
            // hide it.
            let mut kids: Vec<(String, String, bool)> = be
                .children
                .iter()
                .filter_map(|c| c.path.clone().map(|p| (c.dataset.clone(), p, c.legacy())))
                .collect();
            kids.sort_by(|a, b| a.1.cmp(&b.1));
            let all = std::iter::once((be.dataset.clone(), be.path.clone(), be.legacy())).chain(kids);
            for (i, (ds, path, legacy)) in all.enumerate() {
                let Some(rel) = path
                    .strip_prefix(be_dir)
                    .and_then(|r| r.strip_prefix('/'))
                    .filter(|r| r.split('/').all(|c| !matches!(c, "" | "." | "..")))
                else {
                    continue;
                };
                let at = format!("{dir}/{rel}");
                if let Some((_, top)) = shadowed.iter().find(|(d, _)| *d == ds) {
                    self.note(format!(
                        "ZFS {ds}: {top} is mounted at its place ({path}) on top of it, so its files can't be reached: not backed up"
                    ));
                    continue;
                }
                // The state keeps only what it can read back (`tree_bes_of`),
                // its name, path and place alike.
                if !crate::source::state::tree_be_kept(&ds, &path, &at) {
                    self.note(format!(
                        "ZFS {ds}: its name or mount point ({path}) has a space, comma, backslash or a byte outside printable ASCII, which the backup's state can't keep: not backed up"
                    ));
                    if i == 0 {
                        break;
                    }
                    continue;
                }
                if i == 0 {
                    self.h.mkdir(&at).map_err(|e| Refusal {
                        code: "state_unwritable",
                        text: format!("can't make {at}: {e}"),
                        dev: Some(ds.clone()),
                    })?;
                } else if !self.h.is_real_dir(&at) {
                    self.note(format!(
                        "ZFS {ds}: its mount point {path} isn't a directory in boot environment {}: not backed up",
                        be.dataset
                    ));
                    continue;
                }
                let opts = crate::zfs_be::ro_options(legacy);
                if let Err(o) = self.act(
                    Step::Mount { target: at.clone() },
                    &["mount", "-t", "zfs", "-o", &opts, &ds, &at],
                )? {
                    self.note(format!(
                        "ZFS {ds} won't mount read-only at {at} ({}): not backed up",
                        o.why()
                    ));
                    if i == 0 {
                        break;
                    }
                    continue;
                }
                let why = "an inactive ZFS boot environment (not booted, mounted by nothing), which the boot menu can boot";
                self.note(format!(
                    "ZFS {ds}: {why}; mounted at {at} on the stick and backed up as {path} (F6)"
                ));
                self.extra.push(
                    Obj::new()
                        .set("kind", "zfs_be")
                        .set("dev", ds.as_str())
                        .set("target", path.as_str())
                        .set("at", at.as_str())
                        .set("fstype", "zfs")
                        .set("options", opts.as_str())
                        .set("why", why)
                        .build(),
                );
                made.push(crate::sys::TreeBe {
                    dataset: ds,
                    path,
                    options: opts,
                    at,
                });
            }
        }
        self.unmounted.retain(|u| {
            u.get_str("kind") != Some("dataset")
                || !made.iter().any(|m| u.get_str("name") == Some(m.dataset.as_str()))
        });
        self.state.tree_bes = made;
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
