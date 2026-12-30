//! Gentoo's systemd-boot layouts in load's initramfs step
//! (docs/design/gentoo-finish.md GF5 and GF8; the dump's side is
//! boot/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: kernel-install puts each kernel and its
//! dracut image on the ESP, as ESP/TOKEN/KVER/linux and initrd, and a
//! systemd-boot entry names them.  Each image is remade there, by
//! `DRACUT_ONE_IMAGE` (or its `_TAB` for a source with a crypttab, as
//! everywhere); not by its `_KEEP_MODE`, since on the vfat ESP every file has
//! the mount's mode and owner.  Only the kernels in this machine's own
//! TOKEN directory are remade, the one kernel-install will use on the
//! restored system: named by its entry token, else by /etc/machine-id.
//! Another system's entry, or a hand-written one, stays as it was.  A source
//! whose entries are all of other directories (a reinstalled ESP) is refused,
//! not given a new directory.
//!
//! installkernel's `uki` layout: only the distribution kernel's prebuilt
//! `generic-uki`, with nothing made on the machine (D7); UKIs that dracut or
//! ukify made are refused.  The restored ESP/EFI/Linux/*.efi, where
//! systemd-boot finds them, are kept as they were, and only their sizes are
//! checked: they are what boots, so one missing or of another size
//! fails the step.  The package's install also leaves the UKI's initramfs at
//! /lib/modules/KVER/initrd.  It comes back from the backup; an image there
//! that the dump can't tie to a kept generic UKI is refused
//! (`gentoo_uki_initrd_kept`).
//!
//! The boot stage then installs systemd-boot and makes its NVRAM entry, as
//! for any source with systemd-boot, except that for these two layouts
//! `bootctl install` runs in `BOOTCTL_KEEP_ETC`, which keeps
//! /etc/kernel/entry-token as the source had it.

use super::commands::{Builder, Cmd, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB};
use crate::boot::split_pf;
use crate::json::Value;

/// The text at key `k` of the dump's object `v`.
fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// Whether `p` is a path as the dump has them, from the ESP's root or the
/// system's: absolute, with no empty, `.` or `..` component.
fn plain(p: &str) -> bool {
    p.strip_prefix('/')
        .is_some_and(|rest| rest.split('/').all(|c| !matches!(c, "" | "." | "..")))
}

/// Whether kernel `k` is the distribution kernel package `pf`'s
/// (gentoo-kernel-bin-6.18.70_p1-r1).  The ebuilds' KV_FULL is the version
/// without its revision, `_p` as `-p`, then `-gentoo-dist`, then perhaps
/// `-bin` or what the owner's configuration adds.
fn dist_kernel_is(pf: &str, k: &str) -> bool {
    let Some((_, version)) = split_pf(pf) else {
        return false;
    };
    let (release, _revision) = version.split_once("-r").unwrap_or((version, ""));
    k.strip_prefix(&release.replacen("_p", "-p", 1))
        .and_then(|rest| rest.strip_prefix("-gentoo-dist"))
        .is_some_and(|added| added.is_empty() || added.starts_with(['-', '+']))
}

/// Whether the UKI at `path` is kernel `k`'s, by the name kernel-install
/// gives it: TOKEN-K.efi, or TOKEN-K+LEFT[-DONE].efi with boot counting
/// (systemd's 90-uki-copy.install and systemd-boot).  In any case of
/// letters, as vfat compares names.
fn uki_is_for(path: &str, k: &str) -> bool {
    // autorewritten
    let name = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".efi") else {
        return false;
    };
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let uncounted = match stem.rsplit_once('+') {
        Some((start, tries)) if tries.splitn(2, '-').all(number) => start,
        _ => stem,
    };
    // As it is too: K itself may end in what looks like a counter.
    let end = format!("-{}", k.to_ascii_lowercase());
    stem.ends_with(&end) || uncounted.ends_with(&end)
}

/// `sh -c UKI_SIZES sh [PATH SIZE]...`: checks that each restored UKI is
/// there with as many bytes as the dump's.  Names every one that isn't, then
/// fails.  Only `ls` looks at them, so no image is read.  Runs outside the
/// chroot, on the target's paths.
pub(crate) const UKI_SIZES: &str = concat!(
    "r=0; while [ $# -ge 2 ]; do ",
    // ls -l's fifth word is the size; without the file there is none.
    r#"n=$(set -- $(ls -ln "$1" 2>/dev/null); echo "${5:-}"); "#,
    r#"[ "$n" = "$2" ] || "#,
    r#"{ echo "gentoo: $1 is ${n:-missing}, the dump's UKI had $2 bytes" >&2; r=1; }; "#,
    r#"shift 2; done; exit "$r""#,
);

/// `sh -c BOOTCTL_KEEP_ETC sh TARGET`: `bootctl install --no-variables` in
/// TARGET, with /etc/kernel/entry-token left as the source had it.  Its
/// status is bootctl's, or 1 when the token or the mtime can't be kept
/// (bootctl isn't run then) or the token can't be put back.
///
/// bootctl writes the entry token to that file (systemd's bootctl-install.c,
/// install_entry_token) whenever the token isn't the machine ID or the entry
/// directory is made.  With installkernel's bls layout (BLS type #1) the
/// automatic --make-entry-directory is on unless /etc/machine-id is on a
/// tmpfs, so a source without the file would gain one.  A token that bootctl
/// read from the file, or from /usr/lib/kernel's, is written again,
/// atomically, as a new inode.
///
/// So the source's file is kept by a hard link and renamed back: its inode,
/// mode, owner, times and xattrs stay.  A file the source lacked is removed,
/// and so is an /etc/kernel that bootctl made.  The directory that changes
/// (/etc/kernel, or /etc without one) gets its mtime back.
///
/// A step stopped while bootctl runs (there is no trap) or by a power cut
/// can be run again (audit mut-8).  The directory's mtime is kept in the
/// directory itself, by the file `.bko-entry-token.ref`, which is put there
/// after the link and taken away last.  So where a .ref is found, the link
/// beside /etc/kernel/entry-token (or its absence, for a source without the
/// file) and the .ref's mtime are the source's, kept by the first run, and
/// nothing is kept anew.  One case isn't covered: the source's file is back
/// and the link gone, but the .ref is still there, by a stop just then or
/// because the second `mktemp` or the `mv` after it failed.  A run again finds
/// no link then, takes the file for bootctl's and removes it.
pub(crate) const BOOTCTL_KEEP_ETC: &str = concat!(
    // f: the token; k: the link that keeps the source's; p: the directory
    // whose mtime is kept, in p/n.
    "t=$1; d=$t/etc/kernel; f=$d/entry-token; ",
    "k=$d/.bko-entry-token; n=.bko-entry-token.ref; ",
    // Where an earlier run left its .ref, that directory is p.
    r#"if [ -e "$d/$n" ]; then p=$d; elif [ -e "$t/etc/$n" ]; then p=$t/etc; else "#,
    // The first run: keep the mtime, then the file, then put the .ref there.
    // It is made in /tmp: a new file in p would move the mtime to keep.
    r#"p=$d; [ -d "$d" ] || p=$t/etc; "#,
    r#"ref=$(mktemp) || exit 1; touch -r "$p" "$ref" || { rm -f "$ref"; exit 1; }; "#,
    r#"rm -f "$k"; if [ -e "$f" ] || [ -L "$f" ]; then ln "$f" "$k" || { rm -f "$ref"; exit 1; }; fi; "#,
    r#"mv -f "$ref" "$p/$n" || { rm -f "$ref"; exit 1; }; fi; "#,
    r#"had=0; [ ! -e "$k" ] && [ ! -L "$k" ] || had=1; "#,
    r#"chroot "$t" bootctl install --no-variables; r=$?; "#,
    // If bootctl wrote nothing, both names are one file, and rename(2) would
    // keep both: only the link goes.
    r#"if [ "$had" = 1 ]; then "#,
    r#"if [ "$f" -ef "$k" ]; then rm -f "$k"; else mv -f "$k" "$f" || r=1; fi; "#,
    r#"else rm -f "$f"; [ "$p" = "$d" ] || rmdir "$d" 2>/dev/null; fi; "#,
    // The .ref leaves the directory before the mtime is put back.
    r#"ref=$(mktemp) && mv -f "$p/$n" "$ref" && touch -r "$ref" "$p"; rm -f "$ref"; exit "$r""#,
);

impl Builder<'_> {
    /// The boot stage's systemd-boot install for Gentoo's bls and uki
    /// layouts, `BOOTCTL_KEEP_ETC` on the target `t`.  None for any other
    /// source, which gets the plain `bootctl install --no-variables`.
    pub(super) fn gentoo_bootctl(&self, t: &str) -> Option<Cmd> {
        // autorewritten
        let gentoo = self.layout.str_at(&["os", "id"]) == Some("gentoo");
        let layout = self
            .layout
            .str_at(&["boot", "initramfs", "installkernel", "layout"]);
        (gentoo && matches!(layout, Some("bls" | "uki"))).then(|| {
            Cmd::script(BOOTCTL_KEEP_ETC, &[t]).why(
                "bootctl install, with /etc/kernel/entry-token as the source had it (bootctl \
                 writes the entry token there)",
            )
        })
    }
}

/// The bls layout's kernels, as `boot.gentoo.bls` has them.
struct BlsKernels<'a> {
    /// The ESP's mount point, without a slash at its end.
    esp: &'a str,
    /// The name of this machine's directory on the ESP.
    token: &'a str,
    /// The kernels in that directory: at least one.
    own: Vec<&'a Value>,
    /// Another system's on a shared ESP (/OTHER-TOKEN/KVER/linux), or a
    /// hand-written entry's (/EFI/gentoo/vmlinuz).
    others: Vec<&'a Value>,
}

/// `bls` (`boot.gentoo.bls`) sorted into this machine's kernels and others;
/// Err is the refusal of a dump that doesn't say which are the machine's, or
/// has none of them.
fn bls_kernels(bls: &Value) -> Result<BlsKernels<'_>, String> {
    // autorewritten
    let text = |key: &str| bls.get_str(key).filter(|text| !text.is_empty());
    let esp = text("esp").unwrap_or_default().trim_end_matches('/');
    if !esp.is_empty() && !plain(esp) {
        return Err(format!(
            "Gentoo: the dump's systemd-boot ESP {esp:?} isn't a plain path"
        ));
    }
    // As kernel-install on the restored system will choose.
    let (token, source) = match (text("entry_token"), text("machine_id")) {
        (Some(token), _) => (token, "entry token"),
        (None, Some(id)) => (id, "/etc/machine-id"),
        (None, None) => {
            return Err(
                "Gentoo: installkernel's layout=bls, but the source has no /etc/machine-id (nor \
                 an entry token in /etc/kernel or /usr/lib/kernel): kernel-install on the \
                 restored system couldn't name the ESP's kernel directories; bko-holt load \
                 refuses it"
                    .into(),
            );
        }
    };
    let (own, others): (Vec<&Value>, Vec<&Value>) = bls
        .arr_at(&["kernels"])
        .iter()
        .partition(|kernel| kernel.get_str("token") == Some(token));
    if own.is_empty() {
        return Err(format!(
            "Gentoo: no systemd-boot entry keeps a kernel under {esp}/{token}/, the directory the \
             source's {source} ({token}) names; the entries' kernels are under {}: kernel-install \
             would put the next kernel in another directory (a reinstalled ESP?); bko-holt load \
             refuses an ESP whose kernel directory isn't the machine's",
            bls_dirs(esp, &others)
        ));
    }
    Ok(BlsKernels {
        esp,
        token,
        own,
        others,
    })
}

/// The directories `kernels` are in, each once.
fn bls_dirs(esp: &str, kernels: &[&Value]) -> String {
    let mut dirs: Vec<String> = kernels
        .iter()
        .map(|kernel| format!("{esp}/{}/", s(kernel, "token").unwrap_or_default()))
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs.join(", ")
}

/// The file name of the loader entry that names `kernel`.
fn bls_entry(kernel: &Value) -> &str {
    kernel.get_str("entry").unwrap_or("?")
}

impl Builder<'_> {
    /// installkernel's `bls` or `uki` layout (`layout`), which bko-holt takes
    /// only with systemd-boot on UEFI.
    pub(super) fn gentoo_sd_layouts(&mut self, t: &str, layout: &str) -> Vec<Cmd> {
        // autorewritten
        let loader = self
            .layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("unknown");
        if loader != "systemd-boot" || !self.layout.uefi() {
            self.problems.push(format!(
                "Gentoo: installkernel's layout={layout} with boot loader {loader}: bko-holt load \
                 supports that layout only with systemd-boot on UEFI"
            ));
            return Vec::new();
        }
        if layout == "uki" {
            self.gentoo_generic_uki(t)
        } else {
            self.gentoo_bls(t)
        }
    }

    /// `layout=bls`: dracut's image of each of the machine's own kernels,
    /// remade on the ESP.
    fn gentoo_bls(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let bls = self.layout.v.at(&["boot", "gentoo", "bls"]);
        let Some(bls) = bls.filter(|bls| !bls.is_null()) else {
            self.problems.push(
                "Gentoo: installkernel's layout=bls, but the dump found no systemd-boot entry \
                 naming a kernel under /TOKEN/KVER/ on the ESP (no boot.gentoo.bls): bko-holt \
                 load can't tell which images to remake; dump the source again with this bko-holt"
                    .into(),
            );
            return Vec::new();
        };
        let kernels = match bls_kernels(bls) {
            Ok(kernels) => kernels,
            Err(refusal) => {
                self.problems.push(refusal);
                return Vec::new();
            }
        };
        self.bls_others_kept(&kernels);
        self.bls_images(t, &kernels)
    }

    /// A note for each entry whose kernel isn't this machine's.
    fn bls_others_kept(&mut self, kernels: &BlsKernels<'_>) {
        // autorewritten
        let BlsKernels { esp, token, .. } = kernels;
        for kernel in &kernels.others {
            let entry = bls_entry(kernel);
            let linux = s(kernel, "linux").unwrap_or_default();
            self.notes.push(format!(
                "Gentoo: systemd-boot's entry {entry} (linux {linux}) isn't under this machine's \
                 {esp}/{token}/ (another system's, or hand-written): it comes back with the ESP \
                 as it was, and nothing of it is remade"
            ));
        }
    }

    /// The steps that remake the images of the machine's own kernels; none
    /// when an entry names an initrd whose path isn't a plain one.
    fn bls_images(&mut self, t: &str, kernels: &BlsKernels<'_>) -> Vec<Cmd> {
        // autorewritten
        let BlsKernels { esp, token, .. } = kernels;
        let (images, unplain): (Vec<_>, Vec<_>) = kernels
            .own
            .iter()
            .filter_map(|kernel| Some((*kernel, kernel.get_str("initrd")?)))
            .partition(|(_, initrd)| plain(initrd));
        for (kernel, initrd) in &unplain {
            self.problems.push(format!(
                "Gentoo: systemd-boot's entry {} names initrd {initrd:?}, not a plain path on the \
                 ESP",
                bls_entry(kernel)
            ));
        }
        let generator = self.layout.str_at(&["boot", "initramfs", "generator"]);
        // Made even when a path above is refused, and only then dropped: the
        // notes on kernels without modules are wanted all the same.
        let mut cmds = Vec::new();
        if generator == Some("dracut") {
            for (kernel, initrd) in &images {
                cmds.extend(self.bls_image(t, kernel, esp, initrd));
            }
        }
        if !unplain.is_empty() {
            return Vec::new();
        }
        self.bls_generator(generator, !images.is_empty());
        if !cmds.is_empty() {
            self.notes.push(format!(
                "Gentoo: installkernel's bls layout: the kernels and their entries on the ESP \
                 ({esp}/{token}/) came back as they were; dracut remakes each initramfs there"
            ));
        }
        cmds
    }

    /// dracut's step for `kernel`'s image, `initrd` on the ESP; None, with a
    /// note, for a kernel without modules, whose restored image stays.
    fn bls_image(&mut self, t: &str, kernel: &Value, esp: &str, initrd: &str) -> Option<Cmd> {
        // autorewritten
        let version = s(kernel, "version").unwrap_or_default();
        let image = format!("{esp}{initrd}");
        if kernel.get_bool("modules_installed") != Some(true) {
            self.notes.push(format!(
                "Gentoo: kernel {version} has no /lib/modules/{version}, so dracut can't remake \
                 its initramfs; the restored {image} stays"
            ));
            return None;
        }
        let dracut = self.dracut_one(t, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB, &version, &image);
        Some(dracut.why(format!(
            "kernel {version}'s initramfs on the ESP, where installkernel's bls layout put it and \
             systemd-boot's entry {} names it, with the restored image's modules and resume",
            bls_entry(kernel)
        )))
    }

    /// What there is to say of the initramfs generator (none for dracut with
    /// images to remake).  `images`: whether the machine's own entries name
    /// any on the ESP.
    fn bls_generator(&mut self, generator: Option<&str>, images: bool) {
        // autorewritten
        match (generator, images) {
            (Some("dracut"), true) => {}
            (Some("dracut"), false) => self.problems.push(
                "Gentoo: the initramfs generator is dracut, but no systemd-boot entry names an \
                 initramfs on the ESP to remake"
                    .into(),
            ),
            (Some("none"), true) => self.notes.push(
                "Gentoo: installkernel's initrd_generator=none, but systemd-boot's entries still \
                 name an initramfs on the ESP: nothing is made, and the restored images stay as \
                 they were"
                    .into(),
            ),
            (Some("none"), false) => self.notes.push(
                "Gentoo: no initramfs generator (installkernel's initrd_generator=none): nothing \
                 is made, and the kernels boot from the ESP without one, as on the source"
                    .into(),
            ),
            (Some(other), _) => self.problems.push(format!(
                "Gentoo: with installkernel's bls layout, bko-holt load remakes only dracut's \
                 initramfs (or none), not {other}'s"
            )),
            (None, _) => self.problems.push(
                "Gentoo: the dump records no initramfs generator (no boot.initramfs.generator); \
                 dump the source again with this bko-holt"
                    .into(),
            ),
        }
    }
}

/// A UKI in an ESP's EFI/Linux, as the dump has it: its path in the restored
/// system and its size.
type Uki = (String, u64);

/// Whether `path`, from an ESP's root, is EFI/Linux/NAME.efi, in any case of
/// letters (vfat): what systemd-boot takes for a UKI.
fn is_uki_path(path: &str) -> bool {
    path.to_ascii_lowercase()
        .strip_prefix("efi/linux/")
        .and_then(|name| name.strip_suffix(".efi"))
        .is_some_and(|stem| !stem.contains('/'))
}

impl Builder<'_> {
    /// The UKIs of the ESPs that were mounted.  Err is the refusal of an ESP
    /// whose mount point isn't a plain path.
    fn esp_ukis(&self) -> Result<Vec<Uki>, String> {
        // autorewritten
        let mut ukis = Vec::new();
        for esp in self.layout.arr(&["boot", "esps"]) {
            let Some(mount) = esp.get_str("mounted_at") else {
                continue;
            };
            let mount = mount.trim_end_matches('/');
            if !mount.is_empty() && !plain(mount) {
                return Err(format!(
                    "Gentoo: the dump's ESP mount point {mount:?} isn't a plain path"
                ));
            }
            let files = esp.arr_at(&["contents", "files"]).iter();
            ukis.extend(files.filter_map(|file| {
                let path = file.get_str("path").filter(|path| is_uki_path(path))?;
                Some((format!("{mount}/{path}"), file.get_u64("size")?))
            }));
        }
        Ok(ukis)
    }

    /// Whether the source's UKIs are kept, and an ESP has one named for kernel
    /// `k`.  No ESP has one when `esp_ukis` refuses.
    fn keeps_uki_of(&self, k: &str) -> bool {
        self.gentoo_keeps_ukis()
            && self
                .esp_ukis()
                .is_ok_and(|ukis| ukis.iter().any(|(path, _)| uki_is_for(path, k)))
    }

    /// Whether /lib/modules/`k`/initrd is the initramfs of `k`'s prebuilt
    /// generic UKI, and that UKI is one that `gentoo_generic_uki` keeps.
    /// Then the file in the backup is right as it is, and nothing need make it:
    /// Portage's kernel-install.eclass (kernel-install_install_all, on every
    /// install and `emerge --config`) takes the UKI's .initrd section out
    /// into /usr/src/linux-K and links /lib/modules/K/initrd to it.
    ///
    /// The dump's `boot.gentoo.generic_uki` says only that some distribution
    /// kernel is built so.  It is `k` when just one is installed and `k` is
    /// its version; with several, the dump can't tell which it is: false.
    pub(super) fn gentoo_uki_initrd_kept(&self, k: &str) -> bool {
        self.only_dist_kernel()
            .is_some_and(|pf| dist_kernel_is(pf, k))
            && self.keeps_uki_of(k)
    }

    /// The refusal of /lib/modules/`k`/initrd when the only reason for it is
    /// that several distribution kernels are installed: `k` is one of them
    /// and has its UKI on the ESP, but the dump doesn't say which of them has
    /// the generic UKI.  None when it is refused for another reason.
    pub(super) fn gentoo_uki_initrd_unclear(&self, k: &str) -> Option<String> {
        // autorewritten
        let dist = self.dist_kernels();
        let is_one_of_several = dist.len() > 1 && dist.iter().any(|pf| dist_kernel_is(pf, k));
        (is_one_of_several && self.keeps_uki_of(k)).then(|| {
            format!(
                "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, and {} \
                 distribution kernels are installed ({}): the dump doesn't say which of them has \
                 the prebuilt generic UKI, so bko-holt load can't tell whether that initramfs \
                 belongs to it; remove the older kernel on the source (emerge --depclean) and \
                 dump again, or dump again with a bko-holt whose dump tells them apart (this \
                 one's doesn't)",
                dist.len(),
                dist.join(", ")
            )
        })
    }

    /// The packages (PF) of the installed distribution kernels: the dump's
    /// evidence has a line on each one's USE=initramfs.
    fn dist_kernels(&self) -> Vec<&str> {
        // autorewritten
        self.layout
            .arr(&["boot", "initramfs", "evidence"])
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|line| {
                line.strip_suffix(" is built with USE=initramfs")
                    .or_else(|| line.strip_suffix(" is built without USE=initramfs"))
            })
            .collect()
    }

    /// The installed distribution kernel's package, when there is just one.
    fn only_dist_kernel(&self) -> Option<&str> {
        match self.dist_kernels()[..] {
            [pf] => Some(pf),
            _ => None,
        }
    }

    /// Whether some distribution kernel is built with USE=generic-uki.
    fn has_generic_uki(&self) -> bool {
        self.layout.v.bool_at(&["boot", "gentoo", "generic_uki"]) == Some(true)
    }

    /// Whether the source is one whose UKIs are kept: the uki layout, on
    /// systemd-boot, with the generic UKI and nothing made on the machine.
    fn gentoo_keeps_ukis(&self) -> bool {
        let text = |path: &[&str]| self.layout.str_at(path);
        let uki_generator = text(&["boot", "initramfs", "installkernel", "uki_generator"]);
        text(&["boot", "initramfs", "installkernel", "layout"]) == Some("uki")
            && matches!(uki_generator, None | Some("" | "none"))
            && text(&["boot", "initramfs", "generator"]) == Some("none")
            && self.has_generic_uki()
            && text(&["boot", "loader", "name"]) == Some("systemd-boot")
            && self.layout.uefi()
    }

    /// Whether the UKI at `path` is named for the one installed distribution
    /// kernel, by a version the dump has of it: that of an initramfs in
    /// /lib/modules, or the running kernel's.
    fn is_named_generic(&self, path: &str) -> bool {
        // autorewritten
        let Some(pf) = self.only_dist_kernel() else {
            return false;
        };
        self.layout
            .arr(&["boot", "initramfs", "lib_modules_initrd"])
            .iter()
            .filter_map(Value::as_str)
            .chain(self.layout.str_at(&["os", "kernel_release"]))
            .any(|k| dist_kernel_is(pf, k) && uki_is_for(path, k))
    }

    /// The kernels an earlier bls layout left on the ESP, as systemd-boot's
    /// entries name them: their paths in the restored system.
    fn bls_kernels_left(&self) -> Vec<String> {
        // autorewritten
        let Some(bls) = self.layout.v.at(&["boot", "gentoo", "bls"]) else {
            return Vec::new();
        };
        let esp = bls.get_str("esp").unwrap_or_default().trim_end_matches('/');
        bls.arr_at(&["kernels"])
            .iter()
            .filter_map(|kernel| kernel.get_str("linux"))
            .map(|linux| format!("{esp}{linux}"))
            .collect()
    }

    /// The notes on what the uki layout keeps: the generic UKI, where just
    /// one of `ukis` is named as it; then the other UKIs and the kernels of
    /// an earlier bls layout, whose maker the dump doesn't tell.
    fn kept_notes(&self, ukis: &[Uki]) -> Vec<String> {
        // autorewritten
        const UNKNOWN: &str = "came back with the ESP as they were, and nothing is remade; \
            bko-holt can't tell what made them, and one made on the source machine may hold only \
            that machine's drivers, so it may not boot on other hardware";
        let paths: Vec<&str> = ukis.iter().map(|(path, _)| path.as_str()).collect();
        let (named, unnamed): (Vec<&str>, Vec<&str>) =
            paths.iter().partition(|path| self.is_named_generic(path));
        let mut notes = Vec::new();
        let (the, others) = if let [generic] = named[..] {
            notes.push(format!(
                "Gentoo: the prebuilt generic UKI ({generic}) came back with the ESP as it was; \
                 nothing is remade, and systemd-boot finds it in EFI/Linux"
            ));
            ("the other UKIs", unnamed)
        } else {
            ("the UKIs", paths)
        };
        if !others.is_empty() {
            notes.push(format!(
                "Gentoo: {the} in EFI/Linux ({}) {UNKNOWN}",
                others.join(", ")
            ));
        }
        let left = self.bls_kernels_left();
        if !left.is_empty() {
            notes.push(format!(
                "Gentoo: the kernels systemd-boot's own entries name ({}), with any initramfs of \
                 theirs, {UNKNOWN}",
                left.join(", ")
            ));
        }
        notes
    }

    /// The UKIs that `layout=uki` keeps, at least one.  Err is the refusal of
    /// a source without the prebuilt generic UKI.
    fn kept_ukis(&self) -> Result<Vec<Uki>, String> {
        // autorewritten
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .unwrap_or_default();
        if generator != "none" {
            return Err(format!(
                "Gentoo: installkernel's uki layout with initrd_generator={generator}: a UKI made \
                 on the machine is host-only, and bko-holt load keeps only the dist-kernel's \
                 prebuilt generic-uki"
            ));
        }
        if !self.has_generic_uki() {
            return Err(
                "Gentoo: installkernel's uki layout, but no distribution kernel is built with \
                 USE=generic-uki: bko-holt load keeps only the prebuilt generic UKI"
                    .into(),
            );
        }
        let ukis = self.esp_ukis()?;
        if ukis.is_empty() {
            return Err(
                "Gentoo: installkernel's uki layout, but the dump found no UKI in an ESP's \
                 EFI/Linux"
                    .into(),
            );
        }
        Ok(ukis)
    }

    /// `layout=uki` with the prebuilt `generic-uki` (D7): the check of the
    /// restored UKIs' sizes.
    fn gentoo_generic_uki(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let ukis = match self.kept_ukis() {
            Ok(ukis) => ukis,
            Err(refusal) => {
                self.problems.push(refusal);
                return Vec::new();
            }
        };
        self.notes.extend(self.kept_notes(&ukis));
        let args: Vec<String> = ukis
            .iter()
            .flat_map(|(path, size)| [format!("{t}{path}"), size.to_string()])
            .collect();
        vec![Cmd::script(UKI_SIZES, &args).why("the restored UKIs, each with the dump's size")]
    }
}
