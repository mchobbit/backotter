//! Gentoo's systemd-boot layouts in load's initramfs step
//! (docs/design/gentoo-finish.md GF5 and GF8; the dump's side is
//! boot/gentoo_bls.rs).
//!
//! installkernel's `bls` layout: kernel-install puts each kernel and its
//! dracut image on the ESP, as ESP/TOKEN/KVER/linux and initrd, and a
//! systemd-boot entry names them.  Each image is remade there, by
//! `DRACUT_ONE_IMAGE` (or its `_TAB` for a source with a crypttab, as
//! everywhere); not by its `_KEEP_MODE`, since on the vfat ESP every file has
//! the mount's mode and owner.  With an XBOOTLDR at /boot they are all there
//! instead (`esp` in the dump is then /boot, which is no ESP); that may be an
//! ext4, so there it is the `_KEEP_MODE` one.  Only the kernels in this
//! machine's own TOKEN directory are remade, the one kernel-install will use
//! on the restored system: named by its entry token, else by /etc/machine-id.
//! Another system's entry, or a hand-written one, stays as it was.  A source
//! whose entries are all of other directories (a reinstalled ESP) is refused,
//! not given a new directory.
//!
//! installkernel's `uki` layout: only the distribution kernel's prebuilt
//! `generic-uki`, with nothing made on the machine (D7); UKIs that dracut or
//! ukify made are refused.  The restored ESP/EFI/Linux/*.efi, where
//! systemd-boot finds them, are kept as they were, and only their sizes are
//! checked: they are what boots, so one missing or of another size
//! fails the step.  One whose size the dump lacks is only noted.  The
//! package's install also leaves the UKI's initramfs at
//! /lib/modules/KVER/initrd.  It comes back from the backup; an image there
//! that the dump can't tie to a kept generic UKI is refused
//! (`gentoo_uki_initrd_kept`).
//!
//! The boot stage then installs systemd-boot and makes its NVRAM entry, as
//! for any source with systemd-boot, except that for these two layouts
//! `bootctl install` runs in `BOOTCTL_KEEP_ETC`, which keeps
//! /etc/kernel/entry-token as the source had it.

use super::commands::{
    Builder, Cmd, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
    DRACUT_ONE_IMAGE_TAB,
};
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
/// status is bootctl's, or 1, with a message, when any other step fails.
///
/// bootctl writes the entry token to that file (systemd's bootctl-install.c,
/// install_entry_token) whenever the token isn't the machine ID or the entry
/// directory is made.  With installkernel's bls layout (BLS type #1) the
/// automatic --make-entry-directory is on unless /etc/machine-id is on a
/// tmpfs, so a source without the file would gain one.  A token that bootctl
/// read from the file, or from /usr/lib/kernel's, is written again,
/// atomically, as a new inode.
///
/// So the source's file is kept by a hard link, `.bko-entry-token`, and
/// renamed back: its inode, mode, owner, times and xattrs stay.  A file the
/// source lacked is removed, and so is an /etc/kernel that bootctl made.  The
/// directory that changes (/etc/kernel, or /etc without one) gets its mtime
/// back.
///
/// A step that was stopped anywhere, by a kill (there is no trap) or a power
/// cut, or that failed can be run again (audit mut-8).  What the source had
/// stands in a symlink in the directory that changes,
/// `.bko-entry-token.ref`, made in one step before anything is changed and
/// removed when all is back.  Its text is "HAD MTIME": HAD is 1 if the source
/// has a token, else 0, and MTIME is the directory's.  A run that finds it
/// goes by it.  With HAD 1 the hard link is the source's token; without the
/// link, the token itself is (not linked yet, or already back).  With HAD 0 a
/// token there is bootctl's.
///
/// - A hard link without a .ref is a leftover, and is removed.  An older
///   bko-holt that couldn't put the token back may have left the source's
///   there, which can't be told from a stale one.
/// - A .ref that is a file is an older bko-holt's, with the mtime as its own
///   and no HAD.  In /etc it says that the source had no /etc/kernel.  In
///   /etc/kernel, a token without a hard link may be anyone's: the step fails
///   and changes nothing.
/// - The mtime is lost by a stop between the last two steps, the .ref's
///   removal and the `touch`, or between a leftover's removal and the .ref.
pub(crate) const BOOTCTL_KEEP_ETC: &str = concat!(
    // f: the token; k: the link that keeps the source's; p: the directory
    // whose mtime (m) is kept, in p/n; h: HAD.
    "t=$1; d=$t/etc/kernel; f=$d/entry-token; ",
    "k=$d/.bko-entry-token; n=.bko-entry-token.ref; ",
    r#"is() { [ -e "$1" ] || [ -L "$1" ]; }; "#,
    r#"fail() { echo "gentoo: $1" >&2; exit 1; }; "#,
    // Where an earlier run left its .ref, that directory is p.
    r#"p=; if is "$d/$n"; then p=$d; elif is "$t/etc/$n"; then p=$t/etc; fi; "#,
    // The first run.  /etc/kernel may be a link to a directory: `touch`
    // sets the directory's mtime, so that is the one to read.
    r#"if [ -z "$p" ]; then p=$d; [ -d "$d" ] || p=$t/etc; h=0; ! is "$f" || h=1; "#,
    r#"m=$(stat -L -c %.9Y "$p") || fail "the mtime of $p can't be read"; "#,
    r#"! is "$k" || rm -f "$k" || fail "$k, a leftover, can't be removed"; "#,
    r#"ln -s "$h $m" "$p/$n" || fail "$p/$n can't be made"; "#,
    r#"elif [ -L "$p/$n" ]; then "#,
    r#"m=$(readlink "$p/$n") || fail "$p/$n can't be read"; h=${m%% *}; m=${m#* }; "#,
    // An older bko-holt's.
    r#"else m=$(stat -c %.9Y "$p/$n") || fail "the mtime of $p/$n can't be read"; "#,
    r#"h=0; if is "$k"; then h=1; elif [ "$p" = "$d" ] && is "$f"; then "#,
    r#"fail "$f may be the source's or bootctl's: an older bko-holt's run stopped here and left $p/$n, "#,
    r#"which doesn't say; remove that file if the token is right, or both if the source had none"; fi; fi; "#,
    r#"case $h in 0 | 1) ;; *) fail "$p/$n isn't one that bko-holt made" ;; esac; "#,
    r#"if [ "$h" = 1 ] && ! is "$k"; then is "$f" || fail "$f, which the source had, is gone"; "#,
    r#"ln "$f" "$k" || fail "$f can't be kept by a link"; fi; "#,
    // bootctl goes by the token, which a stop below may have left only as k.
    r#"[ "$h" = 0 ] || is "$f" || ln "$k" "$f" || "#,
    r#"fail "$f can't be put back for bootctl; the source's is $k, for a run again"; "#,
    r#"chroot "$t" bootctl install --no-variables; r=$?; "#,
    r#"if [ "$h" = 1 ]; then "#,
    // The token goes first: if bootctl wrote nothing, both names are one
    // file, and mv refuses that for a link that leads nowhere.
    r#"{ rm -f "$f" && mv -f "$k" "$f"; } || "#,
    r#"fail "$f can't be put back as the source had it; the source's is $k, for a run again"; "#,
    r#"else rm -f "$f" || fail "$f, which the source hadn't, can't be removed"; "#,
    // An /etc/kernel in which bootctl made more than the token stays.
    r#"[ "$p" = "$d" ] || [ ! -d "$d" ] || rmdir --ignore-fail-on-non-empty "$d" || "#,
    r#"fail "$d, which the source hadn't, can't be removed"; fi; "#,
    // The .ref leaves the directory before the mtime is put back.
    r#"rm -f "$p/$n" || fail "$p/$n can't be removed"; "#,
    r#"touch -d "@$m" "$p" || { ln -s "$h $m" "$p/$n"; fail "the mtime of $p can't be put back"; }; "#,
    r#"exit "$r""#,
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

/// Where the bls layout's kernels are, in words.
const THE_ESP: &str = "the ESP";
/// The same, for a /boot that isn't an ESP.
const XBOOTLDR: &str = "/boot";

/// The bls layout's kernels, as `boot.gentoo.bls` has them.
struct BlsKernels<'a> {
    /// The mount point of the ESP, or of the XBOOTLDR (/boot), without a
    /// slash at its end.
    esp: &'a str,
    /// Which of the two, in words: `THE_ESP` or `XBOOTLDR`.
    place: &'static str,
    /// The name of this machine's directory there.
    token: &'a str,
    /// The kernels in that directory: at least one.
    own: Vec<&'a Value>,
    /// Another system's on a shared ESP (/OTHER-TOKEN/KVER/linux), or a
    /// hand-written entry's (/EFI/gentoo/vmlinuz).
    others: Vec<&'a Value>,
}

/// `bls` (`boot.gentoo.bls`), at `place`, sorted into this machine's kernels
/// and others; Err is the refusal of a dump that doesn't say which are the
/// machine's, or has none of them.
fn bls_kernels<'a>(bls: &'a Value, place: &'static str) -> Result<BlsKernels<'a>, String> {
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
            return Err(format!(
                "Gentoo: installkernel's layout=bls, but the source has no /etc/machine-id (nor \
                 an entry token in /etc/kernel or /usr/lib/kernel): kernel-install on the \
                 restored system couldn't name {place}'s kernel directories; bko-holt load \
                 refuses it"
            ));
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
             would put the next kernel in another directory (was {place} made anew?); bko-holt \
             load refuses a source whose kernel directory isn't the machine's",
            bls_dirs(esp, &others)
        ));
    }
    Ok(BlsKernels {
        esp,
        place,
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

/// KVER of a kernel's path, from the ESP's root, as kernel-install makes it,
/// /TOKEN/KVER/linux.
fn path_version(linux: &str) -> Option<&str> {
    match linux.split('/').collect::<Vec<_>>()[..] {
        ["", _token, version, _linux] => Some(version),
        _ => None,
    }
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

    /// Where `bls` (`boot.gentoo.bls`) has its kernels: `XBOOTLDR` for a
    /// /boot where the dump has no ESP, else `THE_ESP`.
    fn bls_place(&self, bls: &Value) -> &'static str {
        let trimmed = |v: &Value, key: &str| {
            v.get_str(key)
                .map(|at| at.trim_end_matches('/').to_string())
        };
        let is_boot = |at: Option<String>| at.as_deref() == Some("/boot");
        let mut esps = self.layout.arr(&["boot", "esps"]).iter();
        if is_boot(trimmed(bls, "esp")) && !esps.any(|e| is_boot(trimmed(e, "mounted_at"))) {
            XBOOTLDR
        } else {
            THE_ESP
        }
    }

    /// `layout=bls`: dracut's image of each of the machine's own kernels,
    /// remade on the ESP, or on an XBOOTLDR /boot.
    fn gentoo_bls(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let bls = self.layout.v.at(&["boot", "gentoo", "bls"]);
        let Some(bls) = bls.filter(|bls| !bls.is_null()) else {
            self.problems.push(
                "Gentoo: installkernel's layout=bls, but the dump found no systemd-boot entry \
                 naming a kernel under /TOKEN/KVER/ on the ESP or /boot (no boot.gentoo.bls): \
                 bko-holt load can't tell which images to remake; dump the source again with this \
                 bko-holt"
                    .into(),
            );
            return Vec::new();
        };
        let kernels = match bls_kernels(bls, self.bls_place(bls)) {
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
        let BlsKernels {
            esp, place, token, ..
        } = kernels;
        for kernel in &kernels.others {
            let entry = bls_entry(kernel);
            let linux = s(kernel, "linux").unwrap_or_default();
            self.notes.push(format!(
                "Gentoo: systemd-boot's entry {entry} (linux {linux}) isn't under this machine's \
                 {esp}/{token}/ (another system's, or hand-written): it comes back with \
                 {place} as it was, and nothing of it is remade"
            ));
        }
    }

    /// The steps that remake the images of the machine's own kernels; none
    /// when an entry names an initrd whose path isn't a plain one.
    fn bls_images(&mut self, t: &str, kernels: &BlsKernels<'_>) -> Vec<Cmd> {
        // autorewritten
        let BlsKernels {
            esp, place, token, ..
        } = kernels;
        let (images, unplain): (Vec<_>, Vec<_>) = kernels
            .own
            .iter()
            .filter_map(|kernel| Some((*kernel, kernel.get_str("initrd")?)))
            .partition(|(_, initrd)| plain(initrd));
        for (kernel, initrd) in &unplain {
            self.problems.push(format!(
                "Gentoo: systemd-boot's entry {} names initrd {initrd:?}, not a plain path on \
                 {place}",
                bls_entry(kernel)
            ));
        }
        let generator = self.layout.str_at(&["boot", "initramfs", "generator"]);
        // Made even when a path above is refused, and only then dropped: the
        // notes on kernels without modules are wanted all the same.
        let mut cmds = Vec::new();
        if generator == Some("dracut") {
            cmds = self.bls_dracut(t, kernels, &images);
        }
        if !unplain.is_empty() {
            return Vec::new();
        }
        self.bls_generator(generator, !images.is_empty(), place);
        if !cmds.is_empty() {
            self.notes.push(format!(
                "Gentoo: installkernel's bls layout: the kernels and their entries on {place} \
                 ({esp}/{token}/) came back as they were; dracut remakes each initramfs there"
            ));
        }
        cmds
    }

    /// dracut's step for each image of `images`, entries with their initrds:
    /// one for an image that several entries name, for the first that has the
    /// modules.  A note, once, on an image that none has them for.
    fn bls_dracut(&mut self, t: &str, all: &BlsKernels<'_>, images: &[(&Value, &str)]) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        let mut remade = Vec::new();
        let mut stay = Vec::new();
        for (kernel, initrd) in images {
            match self.bls_image(t, kernel, all, initrd) {
                Ok(_) if remade.contains(initrd) => {}
                Ok(cmd) => {
                    remade.push(*initrd);
                    cmds.push(cmd);
                }
                Err(note) => stay.push((*initrd, note)),
            }
        }
        for (initrd, note) in stay {
            if !remade.contains(&initrd) && !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
        cmds
    }

    /// dracut's step for `kernel`'s image, `initrd` from the ESP's root; Err
    /// is the note on a kernel whose restored image stays: one without
    /// modules, or one of an older dump that looked only for the modules of the entry's
    /// own `version`, where that isn't its directory's name.  (A dump that has
    /// the entry's because only that has modules says `version_by_entry`.)
    fn bls_image(
        &self,
        t: &str,
        kernel: &Value,
        all: &BlsKernels<'_>,
        initrd: &str,
    ) -> Result<Cmd, String> {
        // autorewritten
        let BlsKernels { esp, place, .. } = all;
        let said = s(kernel, "version").unwrap_or_default();
        let linux = kernel.get_str("linux").unwrap_or_default();
        let version = if kernel.get_bool("version_by_entry") == Some(true) {
            &said
        } else {
            path_version(linux).unwrap_or(&said)
        };
        let image = format!("{esp}{initrd}");
        if version != said {
            return Err(format!(
                "Gentoo: the dump has systemd-boot's entry {} under its own version, {said}, not its \
                 directory's name, {version}, so it doesn't say whether the kernel's modules are \
                 there: the restored {image} stays; dump the source again with this bko-holt, \
                 which looks for them",
                bls_entry(kernel)
            ));
        }
        if kernel.get_bool("modules_installed") != Some(true) {
            return Err(format!(
                "Gentoo: kernel {version} has no /lib/modules/{version}, so dracut can't remake \
                 its initramfs; the restored {image} stays"
            ));
        }
        // The vfat ESP's files have the mount's mode; an XBOOTLDR may be ext4.
        let (plain, tab, kept) = if *place == XBOOTLDR {
            (
                DRACUT_ONE_IMAGE_KEEP_MODE,
                DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
                "modules, resume, mode and owner",
            )
        } else {
            (DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB, "modules and resume")
        };
        let dracut = self.dracut_one(t, plain, tab, version, &image);
        Ok(dracut.why(format!(
            "kernel {version}'s initramfs on {place}, where installkernel's bls layout put it and \
             systemd-boot's entry {} names it, with the restored image's {kept}",
            bls_entry(kernel)
        )))
    }

    /// What there is to say of the initramfs generator (none for dracut with
    /// images to remake).  `images`: whether the machine's own entries name
    /// any on `place`.
    fn bls_generator(&mut self, generator: Option<&str>, images: bool, place: &str) {
        // autorewritten
        match (generator, images) {
            (Some("dracut"), true) => {}
            (Some("dracut"), false) => self.problems.push(format!(
                "Gentoo: the initramfs generator is dracut, but no systemd-boot entry names an \
                 initramfs on {place} to remake"
            )),
            (Some("none"), true) => self.notes.push(format!(
                "Gentoo: installkernel's initrd_generator=none, but systemd-boot's entries still \
                 name an initramfs on {place}: nothing is made, and the restored images stay as \
                 they were"
            )),
            (Some("none"), false) => self.notes.push(format!(
                "Gentoo: no initramfs generator (installkernel's initrd_generator=none): nothing \
                 is made, and the kernels boot from {place} without one, as on the source"
            )),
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

/// The kernels an earlier bls layout left on the ESP or an XBOOTLDR /boot, as
/// systemd-boot's entries in `bls` (`boot.gentoo.bls`) name them: their paths
/// in the restored system.
fn bls_kernels_left(bls: &Value) -> Vec<String> {
    let esp = bls.get_str("esp").unwrap_or_default().trim_end_matches('/');
    bls.arr_at(&["kernels"])
        .iter()
        .filter_map(|kernel| kernel.get_str("linux"))
        .map(|linux| format!("{esp}{linux}"))
        .collect()
}

/// A UKI in an ESP's EFI/Linux, as the dump has it: its path in the restored
/// system and its size, None where the dump has none.
type Uki = (String, Option<u64>);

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
                Some((format!("{mount}/{path}"), file.get_u64("size")))
            }));
        }
        Ok(ukis)
    }

    /// Whether the source's UKIs are kept, and an ESP has one named for kernel
    /// `k`, with a size in the dump or without.  No ESP has one when `esp_ukis`
    /// refuses.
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

    /// The notes on what the uki layout keeps: the generic UKI, where just
    /// one of `ukis` is named as it; then the other UKIs and the kernels of
    /// an earlier bls layout, whose maker the dump doesn't tell.
    fn kept_notes(&self, ukis: &[Uki]) -> Vec<String> {
        // autorewritten
        let unknown = |place: &str| {
            format!(
                "came back with {place} as they were, and nothing is remade; bko-holt can't tell \
                 what made them, and one made on the source machine may hold only that machine's \
                 drivers, so it may not boot on other hardware"
            )
        };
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
                "Gentoo: {the} in EFI/Linux ({}) {}",
                others.join(", "),
                unknown(THE_ESP)
            ));
        }
        let bls = self.layout.v.at(&["boot", "gentoo", "bls"]);
        let left = bls.map(bls_kernels_left).unwrap_or_default();
        if let Some(bls) = bls.filter(|_| !left.is_empty()) {
            notes.push(format!(
                "Gentoo: the kernels systemd-boot's own entries name ({}), with any initramfs of \
                 theirs, {}",
                left.join(", "),
                unknown(self.bls_place(bls))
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
    /// restored UKIs' sizes.  A note names those whose size the dump lacks.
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
        let unsized_ukis: Vec<&str> = ukis
            .iter()
            .filter(|(_, size)| size.is_none())
            .map(|(path, _)| path.as_str())
            .collect();
        if !unsized_ukis.is_empty() {
            self.notes.push(format!(
                "Gentoo: the dump has no size for {}: bko-holt can't check that what came back is \
                 whole",
                unsized_ukis.join(", ")
            ));
        }
        let args: Vec<String> = ukis
            .iter()
            .filter_map(|(path, size)| Some([format!("{t}{path}"), size.as_ref()?.to_string()]))
            .flatten()
            .collect();
        if args.is_empty() {
            return Vec::new();
        }
        vec![Cmd::script(UKI_SIZES, &args).why("the restored UKIs, each with the dump's size")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::commands::build;
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::testutil::{TempDir, executable};
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, SystemTime};

    const TARGET: &str = "/mnt/t";

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// The `base` dump with each value at PATH (its keys joined by `/`) set.
    fn changed(base: &str, changes: &[(&str, &str)]) -> Value {
        // autorewritten
        let mut dump = json(base);
        dump.put("format", crate::report::FORMAT);
        dump.put("schema", 1);
        for (path, value) in changes {
            let keys: Vec<&str> = path.split('/').collect();
            let (key, parents) = keys.split_last().unwrap();
            dump.at_mut(parents).expect(path).put(key, json(value));
        }
        dump
    }

    /// Gentoo's part of the plan: its problems, its notes, and the boot
    /// stage's commands from the initramfs step to the boot loader's.
    #[derive(Debug, PartialEq)]
    struct Plan {
        problems: Vec<String>,
        notes: Vec<String>,
        cmds: Vec<Cmd>,
    }

    /// The plan to load `dump` on `TARGET`.
    fn plan(dump: Value) -> Plan {
        // autorewritten
        let layout = Layout::from_json(dump).unwrap();
        let args = ["l.json", "--target", TARGET].map(String::from);
        let Ok(Parsed::Run(options)) = parse_args(&args) else {
            panic!("{args:?}");
        };
        let built = build(&layout, &options, &Mapping::default());
        let gentoo = |texts: &[String]| {
            let of_it = texts.iter().filter(|text| text.starts_with("Gentoo"));
            of_it.cloned().collect()
        };
        let stage = built.stage(Stage::Boot);
        let has = |c: &Cmd, word: &str| c.argv.iter().any(|a| a == word);
        let start = stage.iter().rposition(|c| has(c, "--rbind")).unwrap() + 1;
        let len = stage[start..].iter().position(|c| has(c, "log-copy"));
        Plan {
            problems: gentoo(&built.problems),
            notes: gentoo(&built.notes),
            cmds: stage[start..start + len.unwrap()].to_vec(),
        }
    }

    fn keep_etc() -> Cmd {
        Cmd::new(&["sh", "-c", BOOTCTL_KEEP_ETC, "sh", TARGET])
            .why("bootctl install, with /etc/kernel/entry-token as the source had it (bootctl writes the entry token there)")
    }

    /// The plan with these problems, notes and commands of the initramfs
    /// step, and systemd-boot's install after them.
    fn sd_plan<S: ToString>(problems: &[S], notes: &[S], mut cmds: Vec<Cmd>) -> Plan {
        cmds.push(keep_etc());
        Plan {
            problems: problems.iter().map(S::to_string).collect(),
            notes: notes.iter().map(S::to_string).collect(),
            cmds,
        }
    }

    // ---- names

    #[test]
    fn s_is_the_text_of_a_string() {
        let v = json(r#"{"a":"x","empty":"","n":1,"null":null}"#);
        assert_eq!(s(&v, "a").as_deref(), Some("x"));
        assert_eq!(s(&v, "empty").as_deref(), Some(""));
        for none in ["n", "null", "missing"] {
            assert_eq!(s(&v, none), None, "{none}");
        }
        assert_eq!(s(&json("[]"), "a"), None);
    }

    #[test]
    fn plain_paths() {
        for p in ["/efi", "/a/b.c/d", "/...", "/.a/a..", "/a b"] {
            assert!(plain(p), "{p}");
        }
        for p in [
            "", "/", "efi", "a/b", "//a", "/a/", "/a//b", "/.", "/a/./b", "/..", "/a/../b",
        ] {
            assert!(!plain(p), "{p}");
        }
    }

    #[test]
    fn dist_kernels_versions() {
        // autorewritten
        for (pf, k) in [
            ("gentoo-kernel-6.18.7", "6.18.7-gentoo-dist"),
            ("gentoo-kernel-bin-6.18.7", "6.18.7-gentoo-dist-bin"),
            ("gentoo-kernel-6.18.7", "6.18.7-gentoo-dist+mine"),
            ("gentoo-kernel-6.18.7-r12", "6.18.7-gentoo-dist"),
            ("gentoo-kernel-bin-6.18.7_p1-r1", "6.18.7-p1-gentoo-dist"),
            ("gentoo-kernel-6.18_rc2_p3", "6.18_rc2-p3-gentoo-dist"),
        ] {
            assert!(dist_kernel_is(pf, k), "{pf} {k}");
        }
        for (pf, k) in [
            ("gentoo-kernel-6.18.7", "6.18.70-gentoo-dist"),
            ("gentoo-kernel-6.18.70", "6.18.7-gentoo-dist"),
            ("gentoo-kernel-6.18.7", "6.18.7-gentoo"),
            ("gentoo-kernel-6.18.7", "6.18.7-gentoo-distant"),
            ("gentoo-kernel-6.18.7", "x6.18.7-gentoo-dist"),
            ("gentoo-kernel-6.18.7-r1", "6.18.7-r1-gentoo-dist"),
            ("gentoo-kernel-6.18.7_p1", "6.18.7_p1-gentoo-dist"),
            ("gentoo-kernel-6.18.7_p1", "6.18.7-gentoo-dist"),
            ("gentoo-kernel-6.18_p1_p2", "6.18-p1-p2-gentoo-dist"),
            ("gentoo-kernel", "-gentoo-dist"),
            // Not a version that Portage has.
            ("gentoo-kernel-bin-6.18.70-rc1", "6.18.70-gentoo-dist"),
        ] {
            assert!(!dist_kernel_is(pf, k), "{pf} {k}");
        }
    }

    #[test]
    fn ukis_names() {
        // autorewritten
        for (path, k) in [
            ("/efi/EFI/Linux/mid-6.1.efi", "6.1"),
            ("mid-6.1.efi", "6.1"),
            ("/efi/MID-6.1-RC1.EFI", "6.1-rc1"),
            ("/efi/mid-6.1-rc1.efi", "6.1-RC1"),
            ("/efi/mid-6.1+3.efi", "6.1"),
            ("/efi/mid-6.1+10-12.efi", "6.1"),
            ("/efi/mid-6.1+3.efi", "6.1+3"),
            ("/efi/mid-6.1+3+2.efi", "6.1+3"),
            ("/efi/mid-6.1+mine.efi", "6.1+mine"),
        ] {
            assert!(uki_is_for(path, k), "{path} {k}");
        }
        for (path, k) in [
            ("/efi/mid-6.1", "6.1"),
            ("/efi/mid-6.1.efi.old", "6.1"),
            ("/efi/mid-6.1.efi", "6.2"),
            ("/efi/mid-16.1.efi", "6.1"),
            ("/efi/6.1.efi", "6.1"),
            ("/efi/mid-6.1.efi/other.efi", "6.1"),
            ("/efi/mid-6.1+.efi", "6.1"),
            ("/efi/mid-6.1+3-.efi", "6.1"),
            ("/efi/mid-6.1+-3.efi", "6.1"),
            ("/efi/mid-6.1+3-2-1.efi", "6.1"),
            ("/efi/mid-6.1+x.efi", "6.1"),
            ("/efi/mid-6.1+3-x.efi", "6.1"),
            ("/efi/mid-6.1+3+2.efi", "6.1"),
            ("/efi/a-b/c.efi", "b/c"),
        ] {
            assert!(!uki_is_for(path, k), "{path} {k}");
        }
    }

    /// `BOOTCTL_KEEP_ETC` is for Gentoo's bls and uki layouts alone.
    #[test]
    fn bootctl_keeps_etc_for_the_sd_layouts() {
        // autorewritten
        let bootctl = |os: &str, layout: &str| {
            let to = [
                ("os/id", os),
                ("boot/initramfs/installkernel/layout", layout),
            ];
            let cmds = plan(changed(BLS, &to)).cmds;
            let install = |c: &Cmd| c.argv.iter().any(|a| a.contains("bootctl"));
            cmds.into_iter().filter(install).collect::<Vec<Cmd>>()
        };
        let plain = [Cmd::new(&[
            "chroot",
            TARGET,
            "bootctl",
            "install",
            "--no-variables",
        ])];
        assert_eq!(bootctl(r#""gentoo""#, r#""bls""#), [keep_etc()]);
        assert_eq!(bootctl(r#""gentoo""#, r#""uki""#), [keep_etc()]);
        for (os, layout) in [
            (r#""gentoo""#, r#""grub""#),
            (r#""gentoo""#, "null"),
            (r#""arch""#, r#""bls""#),
            (r#""arch""#, r#""uki""#),
        ] {
            assert_eq!(bootctl(os, layout), plain, "{os} {layout}");
        }
    }

    // ---- the scripts

    /// A folder with a target (a space in its name), a `$TMPDIR` and
    /// stand-ins for programs, which note their calls in `log`.
    struct Bench {
        dir: TempDir,
    }

    impl Bench {
        /// `tools` do what the real ones do, but their `$FAIL`th call in all
        /// fails instead.  chroot runs `$BOOTCTL`, on the target `$t`.  For
        /// `stopped`, the `$STOP`th call says so when it is done and waits.
        fn new(tools: &[&str]) -> Self {
            // autorewritten
            const STAND_IN: &str = r#"#!/bin/sh
                log=${0%/*}/../log; name=${0##*/}; echo "$name $*" >>"$log"; PATH=/usr/bin:/bin
                n=0; while read -r _; do n=$((n + 1)); done <"$log"
                stop() { [ "$1" != "$STOP" ] || { echo stopped >&2; read -r _; exit; }; }
                [ "$n" != 1 ] || stop 0; [ "$FAIL" != "$n" ] || exit 9
                if [ "$name" = chroot ]; then t=$1; (eval "$BOOTCTL"); else "$name" "$@"; fi
                s=$?; stop "$n"; exit "$s""#;
            let dir = TempDir::new("load-gentoo-bls");
            let bin = dir.path().join("bin");
            for d in ["bin", "a tmp", "the target/etc"] {
                std::fs::create_dir_all(dir.path().join(d)).unwrap();
            }
            std::fs::write(bin.join("stand-in"), STAND_IN).unwrap();
            executable(bin.join("stand-in"));
            for tool in tools {
                symlink("stand-in", bin.join(tool)).unwrap();
            }
            Self { dir }
        }

        fn target(&self) -> PathBuf {
            self.dir.path().join("the target")
        }

        fn etc(&self, name: &str) -> PathBuf {
            self.target().join("etc").join(name)
        }

        fn command(&self, script: &str, args: &[&str], env: &[(&str, &str)]) -> Command {
            let mut sh = Command::new("sh");
            sh.args(["-c", script, "sh"])
                .args(args)
                .env(
                    "PATH",
                    format!("{}/bin:/usr/bin:/bin", self.dir.path().display()),
                )
                .env("TMPDIR", self.dir.path().join("a tmp"))
                .envs(env.iter().copied());
            sh
        }

        fn sh(&self, script: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
            // autorewritten
            self.command(script, args, env).output().unwrap()
        }

        /// `sh`, killed (SIGKILL) when the stand-ins' call `stop` of this run
        /// is done (0: before the first); false if it ended without one.
        fn stopped(&self, stop: usize, script: &str, args: &[&str], env: &[(&str, &str)]) -> bool {
            let _ = std::fs::remove_file(self.dir.path().join("log"));
            let mut sh = self
                .command(script, args, env)
                .env("STOP", stop.to_string())
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stderr = BufReader::new(sh.stderr.take().unwrap());
            let mut said = String::new();
            stderr.read_line(&mut said).unwrap();
            let stopped = said == "stopped\n";
            if stopped {
                sh.kill().unwrap();
            }
            // This closes its stdin, for which the stand-in waits.
            sh.wait().unwrap();
            // To the end: until the stand-in is gone too.
            stderr.read_to_string(&mut said).unwrap();
            stopped
        }

        /// The stand-ins' calls, one a line, the target as T and any file of
        /// `$TMPDIR` as TMP.
        fn log(&self) -> Vec<String> {
            // autorewritten
            let log = std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default();
            let tmp = format!("{}/", self.dir.path().join("a tmp").display());
            let short = |line: &str| {
                let line = line.replace(self.target().to_str().unwrap(), "T");
                let mut parts = line.split(&tmp);
                let first = parts.next().unwrap().to_string();
                parts.fold(first, |line, part| {
                    let name = part.find(' ').unwrap_or(part.len());
                    line + "TMP" + &part[name..]
                })
            };
            log.lines().map(|line| short(line.trim_end())).collect()
        }
    }

    /// What is below `dir`: `NAME/`, `NAME -> LINK` or `NAME: TEXT`.
    fn listing(dir: &Path) -> Vec<String> {
        // autorewritten
        let mut found = Vec::new();
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .collect();
        names.sort_by_key(std::fs::DirEntry::file_name);
        for entry in names {
            let (path, name) = (entry.path(), entry.file_name().into_string().unwrap());
            if let Ok(to) = std::fs::read_link(&path) {
                found.push(format!("{name} -> {}", to.display()));
            } else if path.is_dir() {
                found.push(format!("{name}/"));
                found.extend(listing(&path).iter().map(|below| format!("{name}/{below}")));
            } else {
                found.push(format!(
                    "{name}: {}",
                    std::fs::read_to_string(&path).unwrap()
                ));
            }
        }
        found
    }

    /// The mtimes `keep` gives the target: its directories', and that of a
    /// .ref, a stopped run's copy of the source's.
    const OLD: u64 = 1_600_000_000;
    const KEPT: u64 = 1_500_000_000;

    fn set_mtime(path: &Path, secs: u64) {
        let to = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::open(path).unwrap().set_modified(to).unwrap();
    }

    /// `dir`'s mtime, by name; "-" for no directory.
    fn mtime(dir: &Path) -> &'static str {
        let Ok(found) = std::fs::metadata(dir) else {
            return "-";
        };
        match u64::try_from(found.mtime()).unwrap() {
            OLD => "old",
            KEPT => "kept",
            _ => "new",
        }
    }

    /// bootctl's own way: the token in a new file, renamed into place.
    const WRITES: &str = r#"mkdir -p "$t/etc/kernel" && printf new >"$t/etc/kernel/.new" && mv "$t/etc/kernel/.new" "$t/etc/kernel/entry-token""#;

    /// A target whose /etc has `items` (as `listing` says them).
    fn keep_bench(items: &[&str]) -> Bench {
        // autorewritten
        let tools = [
            "chroot", "ln", "mktemp", "mv", "readlink", "rm", "rmdir", "stat", "touch",
        ];
        let b = Bench::new(&tools);
        for item in items {
            if let Some((name, text)) = item.split_once(": ") {
                std::fs::write(b.etc(name), text).unwrap();
                set_mtime(&b.etc(name), KEPT);
            } else if let Some((name, to)) = item.split_once(" -> ") {
                symlink(to, b.etc(name)).unwrap();
            } else {
                std::fs::create_dir(b.etc(item)).unwrap();
            }
        }
        for dir in ["kernel", ""].map(|name| b.etc(name)) {
            if dir.is_dir() {
                set_mtime(&dir, OLD);
            }
        }
        b
    }

    /// Runs `BOOTCTL_KEEP_ETC` there: its status, the mtimes of /etc and
    /// /etc/kernel, what /etc has then, and what it said.
    fn keep_said(b: &Bench, bootctl: &str, fail: &str) -> (Kept, String) {
        let target = b.target();
        let env = [("BOOTCTL", bootctl), ("FAIL", fail)];
        let out = b.sh(BOOTCTL_KEEP_ETC, &[target.to_str().unwrap()], &env);
        assert!(out.stdout.is_empty(), "{out:?}");
        assert_eq!(listing(&b.dir.path().join("a tmp")), [""; 0], "{out:?}");
        let mtimes = ["", "kernel"].map(|dir| mtime(&b.etc(dir)));
        let kept = (out.status.code().unwrap(), mtimes, listing(&b.etc("")));
        let said = String::from_utf8(out.stderr).unwrap();
        (kept, said.replace(target.to_str().unwrap(), "T"))
    }

    type Kept = (i32, [&'static str; 2], Vec<String>);

    /// `keep_said` of a run that has nothing to say.
    fn keep(b: &Bench, bootctl: &str) -> Kept {
        let (kept, said) = keep_said(b, bootctl, "");
        assert_eq!(said, "", "{:#?}", b.log());
        kept
    }

    /// The source's entry token, or its absence, outlasts what bootctl
    /// writes, and so does the mtime of the directory that bootctl changes.
    #[test]
    fn bootctl_leaves_etc_as_it_was() {
        // autorewritten
        type Items = &'static [&'static str];
        const OWN: Items = &["kernel/", "kernel/cmdline: ro", "kernel/entry-token: mine"];
        const LACKING: Items = &["kernel/", "kernel/cmdline: ro"];
        const STALE: Items = &[
            "kernel/",
            "kernel/.bko-entry-token: stale",
            "kernel/entry-token: mine",
        ];
        const LINK: Items = &["kernel/", "kernel/entry-token -> gone"];
        let write_and_fail = format!("{WRITES}; exit 4");
        let makes_more = r#"mkdir "$t/etc/kernel" && printf x >"$t/etc/kernel/more""#;
        let same = ["old", "old"];
        for (before, bootctl, status, mtimes, after) in [
            (OWN, WRITES, 0, same, OWN),
            (OWN, "exit 3", 3, same, OWN),
            (OWN, &write_and_fail, 4, same, OWN),
            (OWN, r#"rm "$t/etc/kernel/entry-token""#, 0, same, OWN),
            (LINK, WRITES, 0, same, LINK),
            (LACKING, WRITES, 0, same, LACKING),
            (LACKING, &write_and_fail, 4, same, LACKING),
            (&["kernel/"], WRITES, 0, same, &["kernel/"]),
            (&[], WRITES, 0, ["old", "-"], &[]),
            (&[], &write_and_fail, 4, ["old", "-"], &[]),
            (&["x: y"], "", 0, ["old", "-"], &["x: y"]),
            // A file by the directory's name stays.
            (&["kernel: x"], "", 0, ["old", "kept"], &["kernel: x"]),
            (
                &[],
                makes_more,
                0,
                ["old", "new"],
                &["kernel/", "kernel/more: x"],
            ),
            // A link without a .ref is of a run that didn't get to bootctl.
            (
                STALE,
                WRITES,
                0,
                same,
                &["kernel/", "kernel/entry-token: mine"],
            ),
            (&STALE[..2], WRITES, 0, same, &["kernel/"]),
        ] {
            let b = keep_bench(before);
            let got = keep(&b, bootctl);
            let want = (
                status,
                mtimes,
                after.iter().map(ToString::to_string).collect(),
            );
            assert_eq!(got, want, "{before:?} {bootctl}: {:#?}", b.log());
        }
    }

    /// The token stays the same file, with no link of it left, whether
    /// bootctl replaced it or not.
    #[test]
    fn bootctl_leaves_the_tokens_inode() {
        for bootctl in [WRITES, "", "exit 1"] {
            let b = keep_bench(&["kernel/", "kernel/entry-token: mine"]);
            let file = || std::fs::metadata(b.etc("kernel/entry-token")).unwrap();
            let inode = file().ino();
            keep(&b, bootctl);
            assert_eq!((file().ino(), file().nlink()), (inode, 1), "{bootctl}");
        }
    }

    /// Everything of the target's /etc: each name with its contents, inode,
    /// links, mode and mtime, then the user xattrs; without the directories'
    /// mtimes if `!mtimes`.
    fn state(b: &Bench, mtimes: bool) -> Vec<String> {
        let whole = |entry: String| {
            let name = entry.split([':', ' ']).next().unwrap();
            let m = std::fs::symlink_metadata(b.etc(name)).unwrap();
            let time = (mtimes || !m.is_dir()).then(|| (m.mtime(), m.mtime_nsec()));
            let links = if m.is_dir() { 0 } else { m.nlink() };
            format!("{entry} {} {links} {:o} {time:?}", m.ino(), m.mode())
        };
        let names = [vec![".".to_string()], listing(&b.etc(""))].concat();
        let mut all: Vec<String> = names.into_iter().map(whole).collect();
        let xattrs = Command::new("getfattr")
            .args(["-Rhd", "--absolute-names"])
            .arg(b.etc(""))
            .output();
        // Nothing without the program.
        all.extend(xattrs.map(|out| String::from_utf8(out.stdout).unwrap()));
        all
    }

    /// `keep_bench` with a token of an odd mode and with an xattr (where the
    /// file system has them).
    fn odd_bench(items: &[&str]) -> Bench {
        let b = keep_bench(items);
        let token = b.etc("kernel/entry-token");
        if token.is_file() && !token.is_symlink() {
            let mode = std::fs::Permissions::from_mode(0o604);
            std::fs::set_permissions(&token, mode).unwrap();
            let _ = Command::new("setfattr")
                .args(["-n", "user.bko", "-v", "x"])
                .arg(&token)
                .output();
        }
        b
    }

    /// The sources that the tests of a stop and of a failure start from.
    const SOURCES: [&[&str]; 7] = [
        &["kernel/", "kernel/cmdline: ro", "kernel/entry-token: mine"],
        &["kernel/", "kernel/entry-token -> gone"],
        &[
            "kernel/",
            "kernel/cmdline: ro",
            "kernel/entry-token -> cmdline",
        ],
        &["kernel/", "kernel/cmdline: ro"],
        &["kernel/"],
        &["real/", "real/entry-token: mine", "kernel -> real"],
        &[],
    ];

    /// The source's `items`, the step killed at the calls `stops` of one run
    /// after another, and then run to its end: all is as the source had it, and
    /// bootctl found the source's token, or one it wrote, every time.
    /// False if a run ended before its stop.
    ///
    /// One stop loses the directory's mtime: that between the last two steps,
    /// when the .ref is gone and the mtime not yet put back.
    fn outlasts(items: &[&str], bootctl: &str, stops: &[usize]) -> bool {
        let b = odd_bench(items);
        let source = [false, true].map(|mtimes| state(&b, mtimes));
        let target = b.target();
        let args = [target.to_str().unwrap()];
        let bootctl_looks = format!(
            r#"[ -e "$t/etc/kernel/entry-token" ] || [ -L "$t/etc/kernel/entry-token" ] || : >"$t/../unseen"; {bootctl}"#
        );
        let mut mtime_kept = true;
        let mut calls = Vec::new();
        for stop in stops {
            if !b.stopped(
                *stop,
                BOOTCTL_KEEP_ETC,
                &args,
                &[("BOOTCTL", &bootctl_looks)],
            ) {
                return false;
            }
            calls.push(b.log());
            let last = b.log().pop().unwrap();
            let no_ref = last.starts_with("rm ") && last.ends_with("-token.ref");
            mtime_kept &= *stop == 0 || !no_ref;
        }
        let ((status, ..), said) = keep_said(&b, &bootctl_looks, "");
        let of_bootctl = if bootctl.ends_with("exit 4") { 4 } else { 0 };
        assert_eq!((status, &*said), (of_bootctl, ""), "{calls:#?}");
        assert_eq!(
            state(&b, mtime_kept),
            source[usize::from(mtime_kept)],
            "{bootctl}, stopped after {calls:#?}"
        );
        let has_token = items.iter().any(|item| item.contains("entry-token"));
        let unseen = b.dir.path().join("unseen").exists();
        assert_eq!(unseen, !has_token, "{bootctl}, stopped after {calls:#?}");
        true
    }

    /// Killed after any of its commands, or before the first, the step run
    /// again leaves the source's token, the same file, or none.
    #[test]
    fn bootctl_stopped_anywhere() {
        let write_and_fail = format!("{WRITES}; exit 4");
        // bootctl may also have made only the directory when it stops.
        let bootctls = [WRITES, "", &write_and_fail, r#"mkdir -p "$t/etc/kernel""#];
        each_at_once(&SOURCES, |items| {
            for bootctl in bootctls {
                let stops = (0..).take_while(|stop| outlasts(items, bootctl, &[*stop]));
                assert!(stops.count() >= 6, "{items:?} {bootctl}");
            }
        });
    }

    /// The second run killed anywhere too, and then a third.
    #[test]
    fn bootctl_stopped_twice() {
        each_at_once(&[SOURCES[0], &[]], |items| {
            for first in (0..).take_while(|first| outlasts(items, WRITES, &[*first])) {
                let both = |second: &usize| outlasts(items, WRITES, &[first, *second]);
                assert!((0..100).take_while(both).count() >= 6, "{items:?} {first}");
            }
        });
    }

    /// `test` of every source, each in a thread of its own.
    fn each_at_once(sources: &[&[&str]], test: impl Fn(&[&str]) + Sync) {
        std::thread::scope(|threads| {
            for items in sources {
                threads.spawn(|| test(items));
            }
        });
    }

    /// Run again after a stop: what the first run kept is the source's, not
    /// what is there now, and /etc/kernel's .ref counts before /etc's.  A
    /// .ref that is a file is an older bko-holt's, with the mtime as its own.
    #[test]
    fn bootctl_keeps_nothing_anew_after_a_stop() {
        // autorewritten
        const LINK: &str = "kernel/.bko-entry-token: mine";
        const NEW: &str = "kernel/entry-token: new";
        const MINE: &str = "kernel/entry-token: mine";
        const HAD: &str = "kernel/.bko-entry-token.ref -> 1 1500000000.000000000";
        const HAD_NONE: &str = "kernel/.bko-entry-token.ref -> 0 1500000000.000000000";
        const IN_ETC: &str = ".bko-entry-token.ref -> 0 1500000000.000000000";
        const KERNEL_FILE: &str = "kernel/.bko-entry-token.ref: ";
        const ETC_FILE: &str = ".bko-entry-token.ref: ";
        let to_gone = [
            "kernel/.bko-entry-token -> gone",
            "kernel/entry-token -> gone",
        ];
        let (in_kernel, in_etc) = (["old", "kept"], ["kept", "-"]);
        let mine = &["kernel/", MINE][..];
        for (before, mtimes, after) in [
            (&["kernel/", LINK, HAD, NEW][..], in_kernel, mine),
            (&["kernel/", LINK, HAD], in_kernel, mine),
            (&["kernel/", HAD, MINE], in_kernel, mine),
            (&["kernel/", HAD_NONE, NEW], in_kernel, &["kernel/"]),
            (&["kernel/", HAD_NONE], in_kernel, &["kernel/"]),
            (&[IN_ETC, "kernel/", NEW], in_etc, &[]),
            (&[IN_ETC], in_etc, &[]),
            (
                &[ETC_FILE, "kernel/", HAD, MINE],
                in_kernel,
                &[ETC_FILE, "kernel/", MINE],
            ),
            // The older bko-holt's.
            (&["kernel/", LINK, KERNEL_FILE, NEW], in_kernel, mine),
            (&["kernel/", LINK, KERNEL_FILE], in_kernel, mine),
            (
                &["kernel/", to_gone[0], KERNEL_FILE, NEW],
                in_kernel,
                &["kernel/", to_gone[1]],
            ),
            (&["kernel/", KERNEL_FILE], in_kernel, &["kernel/"]),
            (&[ETC_FILE, "kernel/", NEW], in_etc, &[]),
            (&[ETC_FILE], in_etc, &[]),
        ] {
            let b = keep_bench(before);
            let want = (0, mtimes, after.iter().map(ToString::to_string).collect());
            assert_eq!(keep(&b, WRITES), want, "{before:?} {:#?}", b.log());
        }
    }

    /// A token that is only under its kept name, and can't be put back for
    /// bootctl: bootctl isn't run, and a run again repairs it.
    #[test]
    fn bootctl_needs_the_token() {
        let b = keep_bench(&[
            "kernel/",
            "kernel/.bko-entry-token: mine",
            "kernel/.bko-entry-token.ref -> 1 1500000000.000000000",
        ]);
        let source = state(&b, true);
        // readlink, then ln.
        let ((status, ..), said) = keep_said(&b, WRITES, "2");
        let says = "gentoo: T/etc/kernel/entry-token can't be put back for bootctl; the source's is T/etc/kernel/.bko-entry-token, for a run again\n";
        assert_eq!((status, &*said), (1, says), "{:#?}", b.log());
        assert_eq!(state(&b, true), source);
        let after = ["kernel/", "kernel/entry-token: mine"].map(String::from);
        assert_eq!(keep(&b, WRITES), (0, ["old", "kept"], after.to_vec()));
    }

    /// Where a .ref doesn't say whose the token is, nothing is touched.
    #[test]
    fn bootctl_ref_that_says_too_little() {
        const NEW: &str = "kernel/entry-token: new";
        let unclear = "gentoo: T/etc/kernel/entry-token may be the source's or bootctl's: an older bko-holt's run stopped here and left T/etc/kernel/.bko-entry-token.ref, which doesn't say; remove that file if the token is right, or both if the source had none\n";
        let gone = "gentoo: T/etc/kernel/entry-token, which the source had, is gone\n";
        let odd = "gentoo: T/etc/kernel/.bko-entry-token.ref isn't one that bko-holt made\n";
        for (before, says) in [
            (
                &["kernel/", "kernel/.bko-entry-token.ref: ", NEW][..],
                unclear,
            ),
            (
                &["kernel/", "kernel/.bko-entry-token.ref -> 1 1500000000.0"],
                gone,
            ),
            (&["kernel/", "kernel/.bko-entry-token.ref -> x", NEW], odd),
            (&["kernel/", "kernel/.bko-entry-token.ref -> 2 1", NEW], odd),
        ] {
            let b = keep_bench(before);
            let source = state(&b, true);
            let ((status, ..), said) = keep_said(&b, WRITES, "");
            assert_eq!((status, &*said), (1, says), "{before:?}");
            assert_eq!(state(&b, true), source, "{before:?}");
        }
    }

    /// The .ref is there before anything is changed, and goes last.
    #[test]
    fn bootctl_steps_in_order() {
        // autorewritten
        let calls = |items: &[&str]| {
            let b = keep_bench(items);
            keep(&b, WRITES);
            b.log()
        };
        let own = [
            "stat -L -c %.9Y T/etc/kernel",
            "ln -s 1 1600000000.000000000 T/etc/kernel/.bko-entry-token.ref",
            "ln T/etc/kernel/entry-token T/etc/kernel/.bko-entry-token",
            "chroot T bootctl install --no-variables",
            "rm -f T/etc/kernel/entry-token",
            "mv -f T/etc/kernel/.bko-entry-token T/etc/kernel/entry-token",
            "rm -f T/etc/kernel/.bko-entry-token.ref",
            "touch -d @1600000000.000000000 T/etc/kernel",
        ];
        assert_eq!(calls(&["kernel/", "kernel/entry-token: mine"]), own);
        let no_directory = [
            "stat -L -c %.9Y T/etc",
            "ln -s 0 1600000000.000000000 T/etc/.bko-entry-token.ref",
            "chroot T bootctl install --no-variables",
            "rm -f T/etc/kernel/entry-token",
            "rmdir --ignore-fail-on-non-empty T/etc/kernel",
            "rm -f T/etc/.bko-entry-token.ref",
            "touch -d @1600000000.000000000 T/etc",
        ];
        assert_eq!(calls(&[]), no_directory);
        let lacking = [
            "stat -L -c %.9Y T/etc/kernel",
            "ln -s 0 1600000000.000000000 T/etc/kernel/.bko-entry-token.ref",
            "chroot T bootctl install --no-variables",
            "rm -f T/etc/kernel/entry-token",
            "rm -f T/etc/kernel/.bko-entry-token.ref",
            "touch -d @1600000000.000000000 T/etc/kernel",
        ];
        assert_eq!(calls(&["kernel/"]), lacking);
    }

    /// Whichever command fails, the step says so and fails, with the source's
    /// token still there under one of its names, and run again it leaves
    /// everything as the source had it.
    #[test]
    fn bootctl_failures() {
        // autorewritten
        each_at_once(&SOURCES, |items| {
            for fail in 1.. {
                let b = odd_bench(items);
                let source = state(&b, true);
                let inode = |name: &str| {
                    let found = std::fs::symlink_metadata(b.etc(name));
                    found.map(|m| m.ino()).ok()
                };
                let token = inode("kernel/entry-token");
                let ((status, ..), said) = keep_said(&b, WRITES, &fail.to_string());
                let calls = b.log();
                if calls.len() < fail {
                    assert!(fail > 6, "{calls:#?}");
                    break;
                }
                if calls[fail - 1].starts_with("chroot ") {
                    assert_eq!((status, &*said), (9, ""), "{calls:#?}");
                } else {
                    assert_eq!(status, 1, "{calls:#?}");
                    assert!(said.starts_with("gentoo: "), "{said} {calls:#?}");
                    let names = ["kernel/entry-token", "kernel/.bko-entry-token"].map(inode);
                    assert!(token.is_none() || names.contains(&token), "{calls:#?}");
                }
                std::fs::remove_file(b.dir.path().join("log")).unwrap();
                assert_eq!(keep(&b, WRITES).0, 0, "{calls:#?}");
                assert_eq!(state(&b, true), source, "{calls:#?}");
            }
        });
    }

    /// `UKI_SIZES` names every file that is missing or has another size, and
    /// then fails.
    #[test]
    fn uki_sizes_are_checked() {
        // autorewritten
        let b = Bench::new(&[]);
        for (name, size) in [("a.efi", 10), ("b c.efi", 200), ("empty.efi", 0)] {
            std::fs::write(b.etc(name), vec![0; size]).unwrap();
        }
        let path = |name: &str| b.etc(name).to_str().unwrap().to_string();
        let (a, bc, empty, gone) = (
            path("a.efi"),
            path("b c.efi"),
            path("empty.efi"),
            path("gone.efi"),
        );
        let says = |file: &str, is: &str, was: &str| {
            format!("gentoo: {file} is {is}, the dump's UKI had {was} bytes\n")
        };
        for (args, said) in [
            (vec![], String::new()),
            (vec![&*a, "10", &bc, "200", &empty, "0"], String::new()),
            (vec![&a, "9"], says(&a, "10", "9")),
            (vec![&a, "11", &bc, "200"], says(&a, "10", "11")),
            // Only pairs are looked at.
            (vec![&a, "10", &gone], String::new()),
            (
                vec![&a, "10", &gone, "0", &bc, "20"],
                says(&gone, "missing", "0") + &says(&bc, "200", "20"),
            ),
        ] {
            let out = b.sh(UKI_SIZES, &args, &[]);
            assert_eq!(String::from_utf8_lossy(&out.stderr), said, "{args:?}");
            assert_eq!(
                out.status.code(),
                Some(i32::from(!said.is_empty())),
                "{args:?}"
            );
            assert!(out.stdout.is_empty(), "{args:?}");
        }
    }

    // ---- bls

    /// Gentoo on systemd-boot with the bls layout and dracut: two kernels of
    /// its own on the ESP at /efi.
    const BLS: &str = r#"{
        "os": {"id": "gentoo"},
        "boot": {
            "loader": {"name": "systemd-boot", "firmware": "uefi"},
            "initramfs": {"generator": "dracut", "installkernel": {"layout": "bls"}},
            "gentoo": {"bls": {"esp": "/efi", "machine_id": "mid", "entry_token": null, "kernels": [
                {"entry": "new.conf", "version": "6.2", "token": "mid", "linux": "/mid/6.2/linux",
                 "initrd": "/mid/6.2/initrd", "modules_installed": true},
                {"entry": "old.conf", "version": "6.1", "token": "mid", "linux": "/mid/6.1/linux",
                 "initrd": "/mid/6.1/initrd", "modules_installed": true}
            ]}}
        }
    }"#;
    const KERNELS: &str = "boot/gentoo/bls/kernels";
    const GENERATOR: &str = "boot/initramfs/generator";
    const LOADER: &str = "boot/loader/name";

    /// The dracut command for `version`'s `image`, by systemd-boot's `entry`.
    fn dracut(script: &str, version: &str, image: &str, entry: &str) -> Cmd {
        Cmd::new(&["chroot", TARGET, "sh", "-c", script, "sh", version, image])
            .why(format!("kernel {version}'s initramfs on the ESP, where installkernel's bls layout put it and systemd-boot's entry {entry} names it, with the restored image's modules and resume"))
    }

    fn both_images(esp: &str) -> Vec<Cmd> {
        [("6.2", "new.conf"), ("6.1", "old.conf")]
            .map(|(k, entry)| dracut(DRACUT_ONE_IMAGE, k, &format!("{esp}/mid/{k}/initrd"), entry))
            .to_vec()
    }

    fn remakes(dir: &str) -> String {
        format!(
            "Gentoo: installkernel's bls layout: the kernels and their entries on the ESP ({dir}) came back as they were; dracut remakes each initramfs there"
        )
    }

    fn no_modules(version: &str, image: &str) -> String {
        format!(
            "Gentoo: kernel {version} has no /lib/modules/{version}, so dracut can't remake its initramfs; the restored {image} stays"
        )
    }

    fn not_own(entry: &str, linux: &str, dir: &str) -> String {
        format!(
            "Gentoo: systemd-boot's entry {entry} (linux {linux}) isn't under this machine's {dir} (another system's, or hand-written): it comes back with the ESP as it was, and nothing of it is remade"
        )
    }

    fn no_own(dir: &str, by: &str, dirs: &str) -> String {
        format!(
            "Gentoo: no systemd-boot entry keeps a kernel under {dir}, the directory the source's {by} names; the entries' kernels are under {dirs}: kernel-install would put the next kernel in another directory (was the ESP made anew?); bko-holt load refuses a source whose kernel directory isn't the machine's"
        )
    }

    const NO_ID: &str = "Gentoo: installkernel's layout=bls, but the source has no /etc/machine-id (nor an entry token in /etc/kernel or /usr/lib/kernel): kernel-install on the restored system couldn't name the ESP's kernel directories; bko-holt load refuses it";

    fn bls(changes: &[(&str, &str)]) -> Plan {
        plan(changed(BLS, changes))
    }

    /// dracut remakes each image where the entry names it, with a crypttab
    /// by the script for one, whose warnings are shown.
    #[test]
    fn bls_remakes_each_image() {
        // autorewritten
        let none: [String; 0] = [];
        let want = sd_plan(&none, &[remakes("/efi/mid/")], both_images("/efi"));
        assert_eq!(bls(&[]), want);
        let tab = [("new.conf", "6.2"), ("old.conf", "6.1")].map(|(entry, k)| {
            dracut(
                DRACUT_ONE_IMAGE_TAB,
                k,
                &format!("/efi/mid/{k}/initrd"),
                entry,
            )
            .warns()
        });
        let crypttab = r#"{"crypttab": [{"name": "swap", "device": "UUID=1", "key_file": "none", "options": []}]}"#;
        let got = bls(&[("storage", crypttab)]);
        assert_eq!(got, sd_plan(&none, &[remakes("/efi/mid/")], tab.to_vec()));
    }

    #[test]
    fn bls_mount_point() {
        // autorewritten
        for (esp, at) in [
            (r#""/efi//""#, "/efi"),
            (r#""/boot/efi""#, "/boot/efi"),
            (r#""/""#, ""),
            (r#""""#, ""),
            ("null", ""),
        ] {
            let want = sd_plan(
                &[""; 0],
                &[&remakes(&format!("{at}/mid/"))],
                both_images(at),
            );
            assert_eq!(bls(&[("boot/gentoo/bls/esp", esp)]), want, "{esp}");
        }
        for (esp, shown) in [
            ("efi/", "efi"),
            ("/efi/../x", "/efi/../x"),
            ("//efi", "//efi"),
        ] {
            let problem =
                format!("Gentoo: the dump's systemd-boot ESP {shown:?} isn't a plain path");
            let got = bls(&[("boot/gentoo/bls/esp", &format!("{esp:?}"))]);
            assert_eq!(got, sd_plan(&[problem], &[], vec![]), "{esp}");
        }
    }

    /// The kernels on a /boot that isn't an ESP: each message says /boot, and
    /// each image keeps its mode and owner.  A /boot that is the ESP is one.
    #[test]
    fn bls_on_an_xbootldr() {
        const ESP: (&str, &str) = ("boot/gentoo/bls/esp", r#""/boot/""#);
        const ESPS: &str = "boot/esps";
        let at_boot = |text: String| text.replace("the ESP", "/boot");
        let on_boot = |plan: Plan| Plan {
            problems: plan.problems.into_iter().map(at_boot).collect(),
            notes: plan.notes.into_iter().map(at_boot).collect(),
            cmds: plan.cmds,
        };
        let images = |plain: &str| {
            [("6.2", "new.conf"), ("6.1", "old.conf")].map(|(k, entry)| {
                let image = format!("/boot/mid/{k}/initrd");
                let step = dracut(plain, k, &image, entry);
                let why = at_boot(step.why.clone().unwrap().to_string());
                step.why(why.replace("modules and resume", "modules, resume, mode and owner"))
            })
        };
        let none: [String; 0] = [];
        let efi = r#"[{"device": "vda1", "mounted_at": "/efi"}]"#;
        let want = |cmds| on_boot(sd_plan(&none, &[remakes("/boot/mid/")], cmds));
        let cmds = images(DRACUT_ONE_IMAGE_KEEP_MODE).to_vec();
        assert_eq!(bls(&[ESP, (ESPS, efi)]), want(cmds));
        let crypttab = r#"{"crypttab": [{"name": "swap", "device": "UUID=1", "key_file": "none", "options": []}]}"#;
        let cmds = images(DRACUT_ONE_IMAGE_KEEP_MODE_TAB).map(Cmd::warns);
        let got = bls(&[ESP, (ESPS, efi), ("storage", crypttab)]);
        assert_eq!(got, want(cmds.to_vec()));
        // The ESP itself at /boot.
        let esp = r#"[{"device": "vda1", "mounted_at": "/boot"}]"#;
        let want = sd_plan(&none, &[remakes("/boot/mid/")], both_images("/boot"));
        assert_eq!(bls(&[ESP, (ESPS, esp)]), want);

        // What else is said of it: nothing that names the ESP.
        let other = r#"[{"entry": "z.conf", "token": "z", "linux": "/z/1/linux"}]"#;
        let bare = r#"[{"token": "mid", "version": "6.2", "modules_installed": true}]"#;
        let bad = r#"[{"token": "mid", "version": "6.2", "initrd": "/mid/../x"}]"#;
        let no_id = ("boot/gentoo/bls/machine_id", "null");
        for changes in [
            vec![no_id],
            vec![(KERNELS, other)],
            vec![(KERNELS, bad)],
            vec![(KERNELS, bare)],
            vec![(KERNELS, bare), (GENERATOR, r#""none""#)],
            vec![(GENERATOR, r#""none""#)],
        ] {
            let got = bls(&[&[ESP, (ESPS, efi)], &changes[..]].concat());
            let said = [got.problems, got.notes].concat();
            assert!(!said.is_empty(), "{changes:?}");
            let on_boot = |text: &String| text.contains("/boot") && !text.contains("ESP");
            assert!(said.iter().all(on_boot), "{said:?}");
        }
    }

    /// The entry token names this machine's directory, else the machine ID.
    #[test]
    fn bls_directory_is_the_machines() {
        // autorewritten
        const ID: &str = "boot/gentoo/bls/machine_id";
        const TOKEN: &str = "boot/gentoo/bls/entry_token";
        let good = sd_plan(&[""; 0], &[&*remakes("/efi/mid/")], both_images("/efi"));
        for changes in [
            [(ID, r#""other""#), (TOKEN, r#""mid""#)],
            [(ID, "null"), (TOKEN, r#""mid""#)],
            [(ID, r#""mid""#), (TOKEN, r#""""#)],
        ] {
            assert_eq!(bls(&changes), good, "{changes:?}");
        }
        for (id, token, problem) in [
            ("null", "null", NO_ID.to_string()),
            (r#""""#, r#""""#, NO_ID.to_string()),
            (
                r#""x""#,
                "null",
                no_own("/efi/x/", "/etc/machine-id (x)", "/efi/mid/"),
            ),
            (
                r#""mid""#,
                r#""x""#,
                no_own("/efi/x/", "entry token (x)", "/efi/mid/"),
            ),
        ] {
            let got = bls(&[(ID, id), (TOKEN, token)]);
            assert_eq!(got, sd_plan(&[problem], &[], vec![]), "{id} {token}");
        }
    }

    /// Kernels in other directories are noted and left alone; with none in
    /// the machine's own, their directories are named once each, in order.
    #[test]
    fn bls_other_kernels() {
        // autorewritten
        let own = r#"{"entry": "new.conf", "version": "6.2", "token": "mid", "initrd": "/mid/6.2/initrd", "modules_installed": true}"#;
        let others = r#"{"entry": "z.conf", "version": "1", "token": "z", "linux": "/z/1/linux", "initrd": "/../bad", "modules_installed": true},
            {"version": "2", "token": "EFI", "initrd": "/EFI/2/initrd"},
            {"entry": "z2.conf", "token": "z", "linux": "/z/2/linux"},
            {"entry": "none.conf", "linux": "/l"}"#;
        let notes = [
            not_own("z.conf", "/z/1/linux", "/efi/mid/"),
            not_own("?", "", "/efi/mid/"),
            not_own("z2.conf", "/z/2/linux", "/efi/mid/"),
            not_own("none.conf", "/l", "/efi/mid/"),
            remakes("/efi/mid/"),
        ];
        let got = bls(&[(KERNELS, &format!("[{others}, {own}]"))]);
        let cmds = both_images("/efi")[..1].to_vec();
        assert_eq!(got, sd_plan(&[], &notes, cmds));
        let id = "/etc/machine-id (mid)";
        let got = bls(&[(KERNELS, &format!("[{others}]"))]);
        let dirs = "/efi//, /efi/EFI/, /efi/z/";
        assert_eq!(got, sd_plan(&[no_own("/efi/mid/", id, dirs)], &[], vec![]));
        for none in ["[]", "null"] {
            let got = bls(&[(KERNELS, none)]);
            assert_eq!(
                got,
                sd_plan(&[no_own("/efi/mid/", id, "")], &[], vec![]),
                "{none}"
            );
        }
    }

    /// Without its modules a kernel keeps its image; without an image there
    /// is nothing to say of it.
    #[test]
    fn bls_kernels_not_remade() {
        // autorewritten
        let new = |key: &str| format!("{KERNELS}/0/{key}");
        for modules in ["false", "null", r#""true""#] {
            let notes = [
                no_modules("6.2", "/efi/mid/6.2/initrd"),
                remakes("/efi/mid/"),
            ];
            let want = sd_plan(&[], &notes, both_images("/efi")[1..].to_vec());
            assert_eq!(
                bls(&[(&new("modules_installed"), modules)]),
                want,
                "{modules}"
            );
        }
        let want = sd_plan(
            &[],
            &[remakes("/efi/mid/")],
            both_images("/efi")[1..].to_vec(),
        );
        assert_eq!(bls(&[(&new("initrd"), "null")]), want);
        // None remade: nothing is said of dracut.
        let gone = format!("{KERNELS}/1/modules_installed");
        let got = bls(&[(&new("modules_installed"), "false"), (&gone, "false")]);
        let notes = ["6.2", "6.1"].map(|k| no_modules(k, &format!("/efi/mid/{k}/initrd")));
        assert_eq!(got, sd_plan(&[], &notes, vec![]));
        // What the dump lacks: the version and the entry's file.
        let bare = r#"[{"token": "mid", "initrd": "/i", "modules_installed": true}]"#;
        let want = sd_plan(
            &[],
            &[remakes("/efi/mid/")],
            vec![dracut(DRACUT_ONE_IMAGE, "", "/efi/i", "?")],
        );
        assert_eq!(bls(&[(KERNELS, bare)]), want);
    }

    /// An image that several entries name is remade once, for the first of
    /// them, and one that stays is noted once.
    #[test]
    fn bls_entries_with_one_image() {
        let entries = |modules: [bool; 3]| {
            let entry = |(name, modules)| {
                format!(
                    r#"{{"entry": "{name}.conf", "version": "6.2", "token": "mid", "linux": "/mid/6.2/linux", "initrd": "/mid/6.2/initrd", "modules_installed": {modules}}}"#
                )
            };
            let kernels: Vec<String> = ["b", "a", "c"]
                .into_iter()
                .zip(modules)
                .map(entry)
                .collect();
            bls(&[(KERNELS, &format!("[{}]", kernels.join(", ")))])
        };
        let image = "/efi/mid/6.2/initrd";
        let of = |entry: &str| vec![dracut(DRACUT_ONE_IMAGE, "6.2", image, entry)];
        let remade = [remakes("/efi/mid/")];
        assert_eq!(entries([true; 3]), sd_plan(&[], &remade, of("b.conf")));
        let stays = [no_modules("6.2", image)];
        assert_eq!(entries([false; 3]), sd_plan(&[], &stays, vec![]));
        // Nothing says that an image stays which another entry has remade.
        let last = entries([false, false, true]);
        assert_eq!(last, sd_plan(&[], &remade, of("c.conf")));
    }

    /// A dump whose version isn't the kernel directory's name looked for the
    /// modules of another one: the image stays, unless another entry says the
    /// right one.
    #[test]
    fn bls_version_of_the_entry_alone() {
        let entry = |name: &str, version: &str| {
            format!(
                r#"{{"entry": "{name}.conf", "version": "{version}", "token": "mid", "linux": "/mid/6.2/linux", "initrd": "/mid/6.2/initrd", "modules_installed": true}}"#
            )
        };
        let (named, plain) = (entry("named", "My kernel"), entry("plain", "6.2"));
        let stays = "Gentoo: the dump has systemd-boot's entry named.conf under its own version, My kernel, not its directory's name, 6.2, so it doesn't say whether the kernel's modules are there: the restored /efi/mid/6.2/initrd stays; dump the source again with this bko-holt, which looks for them";
        let got = bls(&[(KERNELS, &format!("[{named}]"))]);
        assert_eq!(got, sd_plan(&[], &[stays], vec![]));
        let cmds = vec![dracut(
            DRACUT_ONE_IMAGE,
            "6.2",
            "/efi/mid/6.2/initrd",
            "plain.conf",
        )];
        let want = sd_plan(&[], &[remakes("/efi/mid/")], cmds);
        for both in [format!("[{named}, {plain}]"), format!("[{plain}, {named}]")] {
            assert_eq!(bls(&[(KERNELS, &both)]), want, "{both}");
        }
    }

    /// Where the dump says that the version is the entry's own, it is the
    /// kernel's.
    #[test]
    fn bls_version_by_entry() {
        let with = |key: &str| {
            let kernel = format!(
                r#"[{{"entry": "s.conf", "version": "6.6.30-gentoo", "token": "mid", "linux": "/mid/stable/linux", "initrd": "/mid/stable/initrd", "modules_installed": true{key}}}]"#
            );
            bls(&[(KERNELS, &kernel)])
        };
        let image = "/efi/mid/stable/initrd";
        let cmds = vec![dracut(DRACUT_ONE_IMAGE, "6.6.30-gentoo", image, "s.conf")];
        let want = sd_plan(&[], &[remakes("/efi/mid/")], cmds);
        assert_eq!(with(r#", "version_by_entry": true"#), want);
        for key in ["", r#", "version_by_entry": false"#] {
            let got = with(key);
            assert_eq!((got.cmds, got.notes.len()), (vec![keep_etc()], 1), "{key}");
            assert!(got.notes[0].contains("not its directory's name, stable,"));
        }
    }

    #[test]
    fn versions_of_kernel_paths() {
        for (linux, version) in [
            ("/mid/6.2/linux", Some("6.2")),
            ("/mid/6.2-x+y/vmlinuz", Some("6.2-x+y")),
            ("/mid/linux", None),
            ("/a/mid/6.2/linux", None),
            ("mid/6.2/linux", None),
            ("", None),
        ] {
            assert_eq!(path_version(linux), version, "{linux}");
        }
    }

    /// Each initrd path that leaves the ESP is refused, whatever makes the
    /// images, and then none is remade.
    #[test]
    fn bls_unplain_images() {
        // autorewritten
        let kernels = r#"[
            {"entry": "a.conf", "version": "1", "token": "mid", "initrd": "/mid/../x", "modules_installed": true},
            {"entry": "b.conf", "version": "2", "token": "mid", "initrd": "/mid/2/initrd", "modules_installed": false},
            {"version": "3", "token": "mid", "initrd": "initrd"},
            {"entry": "c.conf", "version": "4", "token": "mid", "initrd": "/mid/4/initrd", "modules_installed": true}
        ]"#;
        let problems = [("a.conf", "/mid/../x"), ("?", "initrd")].map(|(entry, initrd)| {
            format!("Gentoo: systemd-boot's entry {entry} names initrd {initrd:?}, not a plain path on the ESP")
        });
        let notes = [no_modules("2", "/efi/mid/2/initrd")];
        assert_eq!(
            bls(&[(KERNELS, kernels)]),
            sd_plan(&problems, &notes, vec![])
        );
        for generator in [r#""none""#, r#""ugrd""#, "null"] {
            let got = bls(&[(KERNELS, kernels), (GENERATOR, generator)]);
            assert_eq!(got, sd_plan(&problems, &[], vec![]), "{generator}");
        }
    }

    /// Only dracut's images are remade; none is a generator too.
    #[test]
    fn bls_generators() {
        // autorewritten
        let bare = r#"[{"token": "mid", "version": "6.2", "modules_installed": true}]"#;
        let with = |generator: &str, bare_kernel: bool| {
            let mut changes = vec![(GENERATOR, generator)];
            changes.extend(bare_kernel.then_some((KERNELS, bare)));
            bls(&changes)
        };
        let problem = |text: &str| sd_plan(&[text], &[], vec![]);
        let note = |text: &str| sd_plan(&[], &[text], vec![]);
        assert_eq!(
            with(r#""dracut""#, true),
            problem(
                "Gentoo: the initramfs generator is dracut, but no systemd-boot entry names an initramfs on the ESP to remake"
            )
        );
        assert_eq!(
            with(r#""none""#, true),
            note(
                "Gentoo: no initramfs generator (installkernel's initrd_generator=none): nothing is made, and the kernels boot from the ESP without one, as on the source"
            )
        );
        assert_eq!(
            with(r#""none""#, false),
            note(
                "Gentoo: installkernel's initrd_generator=none, but systemd-boot's entries still name an initramfs on the ESP: nothing is made, and the restored images stay as they were"
            )
        );
        for bare_kernel in [false, true] {
            assert_eq!(
                with("null", bare_kernel),
                problem(
                    "Gentoo: the dump records no initramfs generator (no boot.initramfs.generator); dump the source again with this bko-holt"
                )
            );
            assert_eq!(
                with(r#""ugrd""#, bare_kernel),
                problem(
                    "Gentoo: with installkernel's bls layout, bko-holt load remakes only dracut's initramfs (or none), not ugrd's"
                )
            );
        }
    }

    #[test]
    fn bls_missing_from_the_dump() {
        // autorewritten
        let problem = "Gentoo: installkernel's layout=bls, but the dump found no systemd-boot entry naming a kernel under /TOKEN/KVER/ on the ESP or /boot (no boot.gentoo.bls): bko-holt load can't tell which images to remake; dump the source again with this bko-holt";
        for change in [("boot/gentoo/bls", "null"), ("boot/gentoo", "{}")] {
            assert_eq!(
                bls(&[change]),
                sd_plan(&[problem], &[], vec![]),
                "{change:?}"
            );
        }
        assert_eq!(
            bls(&[("boot/gentoo/bls", "{}")]),
            sd_plan(&[NO_ID], &[], vec![])
        );
    }

    /// Both layouts are for systemd-boot on UEFI alone.
    #[test]
    fn sd_layouts_need_systemd_boot() {
        // autorewritten
        for (base, layout) in [(BLS, "bls"), (UKI, "uki")] {
            for (change, loader) in [
                ((LOADER, r#""grub""#), "grub"),
                ((LOADER, "null"), "unknown"),
                (("boot/loader/firmware", r#""bios""#), "systemd-boot"),
            ] {
                let got = plan(changed(base, &[change]));
                let problem = format!(
                    "Gentoo: installkernel's layout={layout} with boot loader {loader}: bko-holt load supports that layout only with systemd-boot on UEFI"
                );
                let initrd = (layout == "uki").then(|| initrd_refused(K));
                let problems: Vec<String> = initrd.into_iter().chain([problem]).collect();
                assert_eq!(got.problems, problems, "{change:?}");
                assert_eq!(got.notes, [""; 0], "{change:?}");
                let ours = [DRACUT_ONE_IMAGE, UKI_SIZES];
                let made = |c: &Cmd| c.argv.iter().any(|a| ours.contains(&a.as_str()));
                assert!(!got.cmds.iter().any(made), "{got:?}");
            }
        }
    }

    // ---- uki

    /// Gentoo on systemd-boot with the uki layout and one distribution
    /// kernel, whose generic UKI is on the ESP at /efi and whose initramfs
    /// is in /lib/modules.
    const UKI: &str = r#"{
        "os": {"id": "gentoo"},
        "boot": {
            "loader": {"name": "systemd-boot", "firmware": "uefi"},
            "initramfs": {
                "generator": "none",
                "installkernel": {"layout": "uki", "uki_generator": "none"},
                "evidence": ["install.conf says x", "gentoo-kernel-bin-6.2 is built without USE=initramfs", 7],
                "lib_modules_initrd": ["6.2-gentoo-dist"]
            },
            "gentoo": {"generic_uki": true},
            "esps": [{"mounted_at": "/efi", "contents": {"files": [
                {"path": "EFI/Linux/mid-6.2-gentoo-dist.efi", "size": 4096}
            ]}}]
        }
    }"#;
    const K: &str = "6.2-gentoo-dist";
    const EVIDENCE: &str = "boot/initramfs/evidence";
    const FILES: &str = "boot/esps/0/contents/files";
    const GENERIC: &str = "/efi/EFI/Linux/mid-6.2-gentoo-dist.efi";
    const TWO_KERNELS: &str = r#"["gentoo-kernel-bin-6.2 is built without USE=initramfs", "gentoo-kernel-6.1-r1 is built with USE=initramfs"]"#;

    fn uki(changes: &[(&str, &str)]) -> Plan {
        plan(changed(UKI, changes))
    }

    /// What the plan says of /lib/modules/`k`/initrd.
    fn initrd_kept(k: &str) -> String {
        format!(
            "Gentoo: kernel {k}'s initramfs at /lib/modules/{k}/initrd is what Gentoo's kernel install puts there with a prebuilt generic UKI: it came back from the backup as it was, and nothing is remade"
        )
    }

    fn initrd_refused(k: &str) -> String {
        format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"
        )
    }

    fn initrd_unclear(k: &str, count: usize, kernels: &str) -> String {
        format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, and {count} distribution kernels are installed ({kernels}): the dump doesn't say which of them has the prebuilt generic UKI, so bko-holt load can't tell whether that initramfs belongs to it; remove the older kernel on the source (emerge --depclean) and dump again, or dump again with a bko-holt whose dump tells them apart (this one's doesn't)"
        )
    }

    fn generic_note(path: &str) -> String {
        format!(
            "Gentoo: the prebuilt generic UKI ({path}) came back with the ESP as it was; nothing is remade, and systemd-boot finds it in EFI/Linux"
        )
    }

    /// The note on `what`, kept without knowing what made it.
    fn unknown(what: &str) -> String {
        format!(
            "Gentoo: {what} came back with the ESP as they were, and nothing is remade; bko-holt can't tell what made them, and one made on the source machine may hold only that machine's drivers, so it may not boot on other hardware"
        )
    }

    fn no_size(paths: &str) -> String {
        format!(
            "Gentoo: the dump has no size for {paths}: bko-holt can't check that what came back is whole"
        )
    }

    fn sizes(ukis: &[(&str, &str)]) -> Vec<Cmd> {
        // autorewritten
        let paths: Vec<String> = ukis
            .iter()
            .map(|(path, _)| format!("{TARGET}{path}"))
            .collect();
        let mut argv = vec!["sh", "-c", UKI_SIZES, "sh"];
        for (path, (_, size)) in paths.iter().zip(ukis) {
            argv.extend([path.as_str(), size]);
        }
        vec![Cmd::new(&argv).why("the restored UKIs, each with the dump's size")]
    }

    #[test]
    fn uki_generic_is_kept() {
        // autorewritten
        let want = sd_plan(
            &[],
            &[initrd_kept(K), generic_note(GENERIC)],
            sizes(&[(GENERIC, "4096")]),
        );
        assert_eq!(uki(&[]), want);
        for change in [
            ("boot/initramfs/installkernel/uki_generator", "null"),
            ("boot/initramfs/installkernel/uki_generator", r#""""#),
            (
                EVIDENCE,
                r#"["gentoo-kernel-bin-6.2 is built with USE=initramfs"]"#,
            ),
        ] {
            assert_eq!(uki(&[change]), want, "{change:?}");
        }
    }

    /// Every EFI/Linux/*.efi of every mounted ESP is checked, in the dump's
    /// order, and nothing else.
    #[test]
    fn uki_finds_those_of_every_esp() {
        // autorewritten
        let esps = r#"[
            {"mounted_at": "/", "contents": {"files": [
                {"path": "efi/LINUX/B.EFI", "size": 1},
                {"path": "EFI/Linux/a.efi", "size": 0},
                {"path": "EFI/Linux/sub/c.efi", "size": 2},
                {"path": "EFI/Linux/a.efi.extra.d", "size": 2},
                {"path": "EFI/Linux/nosize.efi"},
                {"path": "EFI/Linux/negative.efi", "size": -1},
                {"path": "/EFI/Linux/absolute.efi", "size": 2},
                {"path": "EFI/BOOT/BOOTX64.EFI", "size": 2},
                {"path": "x/EFI/Linux/deep.efi", "size": 2},
                {"size": 2}
            ]}},
            {"mounted_at": null, "contents": {"files": [{"path": "EFI/Linux/unmounted.efi", "size": 3}]}},
            {"contents": {"files": [{"path": "EFI/Linux/unmounted.efi", "size": 3}]}},
            {"mounted_at": "/no/contents"},
            {"mounted_at": "/boot/efi//", "contents": {"files": [{"path": "EFI/Linux/a.efi", "size": 18446744073709551615}]}}
        ]"#;
        let found = [
            ("/efi/LINUX/B.EFI", "1"),
            ("/EFI/Linux/a.efi", "0"),
            ("/boot/efi/EFI/Linux/a.efi", "18446744073709551615"),
        ];
        let notes = [
            unknown(
                "the UKIs in EFI/Linux (/efi/LINUX/B.EFI, /EFI/Linux/a.efi, /EFI/Linux/nosize.efi, /EFI/Linux/negative.efi, /boot/efi/EFI/Linux/a.efi)",
            ),
            no_size("/EFI/Linux/nosize.efi, /EFI/Linux/negative.efi"),
        ];
        let got = uki(&[("boot/esps", esps)]);
        assert_eq!(got, sd_plan(&[initrd_refused(K)], &notes, sizes(&found)));
    }

    /// A UKI whose size the dump lacks is a UKI all the same: kept and noted,
    /// with nothing to check when it is the only one.
    #[test]
    fn uki_without_a_size() {
        let only = r#"[{"path": "EFI/Linux/mid-6.2-gentoo-dist.efi"}]"#;
        let notes = [initrd_kept(K), generic_note(GENERIC), no_size(GENERIC)];
        assert_eq!(uki(&[(FILES, only)]), sd_plan(&[], &notes, vec![]));
    }

    /// Why the uki layout is refused, the first reason alone; the initramfs
    /// in /lib/modules is refused then too.
    #[test]
    fn uki_refusals() {
        // autorewritten
        let made = |generator: &str| {
            format!(
                "Gentoo: installkernel's uki layout with initrd_generator={generator}: a UKI made on the machine is host-only, and bko-holt load keeps only the dist-kernel's prebuilt generic-uki"
            )
        };
        let not_generic = "Gentoo: installkernel's uki layout, but no distribution kernel is built with USE=generic-uki: bko-holt load keeps only the prebuilt generic UKI".to_string();
        let no_uki =
            "Gentoo: installkernel's uki layout, but the dump found no UKI in an ESP's EFI/Linux"
                .to_string();
        let unplain = |mount: &str| {
            format!("Gentoo: the dump's ESP mount point {mount:?} isn't a plain path")
        };
        let generic = "boot/gentoo/generic_uki";
        let mount = "boot/esps/0/mounted_at";
        for (changes, problem) in [
            (
                &[(GENERATOR, r#""dracut""#), (generic, "false")][..],
                made("dracut"),
            ),
            (&[(GENERATOR, "null")], made("")),
            (
                &[(generic, "false"), (mount, r#""efi""#)],
                not_generic.clone(),
            ),
            (&[(generic, "null")], not_generic.clone()),
            (&[(generic, r#""true""#)], not_generic),
            (&[(mount, r#""efi/""#)], unplain("efi")),
            (
                &[(mount, r#""/efi/../x""#), (FILES, "[]")],
                unplain("/efi/../x"),
            ),
            (&[(FILES, "[]")], no_uki.clone()),
            (&[("boot/esps", "null")], no_uki),
        ] {
            let got = uki(changes);
            assert_eq!(
                got,
                sd_plan(&[initrd_refused(K), problem], &[], vec![]),
                "{changes:?}"
            );
        }
    }

    /// One UKI named for the one distribution kernel is the generic one;
    /// what made any other, or a kernel of a bls layout, isn't known.
    #[test]
    fn uki_notes_on_what_is_kept() {
        // autorewritten
        let files = r#"[{"path": "EFI/Linux/mine.efi", "size": 1}, {"path": "EFI/Linux/mid-6.2-gentoo-dist.efi", "size": 4096}, {"path": "EFI/Linux/b.efi", "size": 2}]"#;
        let (mine, b) = ("/efi/EFI/Linux/mine.efi", "/efi/EFI/Linux/b.efi");
        let checks = sizes(&[(mine, "1"), (GENERIC, "4096"), (b, "2")]);
        let others = unknown(&format!("the other UKIs in EFI/Linux ({mine}, {b})"));
        let notes = [initrd_kept(K), generic_note(GENERIC), others];
        assert_eq!(uki(&[(FILES, files)]), sd_plan(&[], &notes, checks.clone()));

        // Two of that name: neither is said to be it.
        let twice = files.replace("mine", "x-6.2-gentoo-dist");
        let x = "/efi/EFI/Linux/x-6.2-gentoo-dist.efi";
        let all = unknown(&format!("the UKIs in EFI/Linux ({x}, {GENERIC}, {b})"));
        let checks_twice = sizes(&[(x, "1"), (GENERIC, "4096"), (b, "2")]);
        assert_eq!(
            uki(&[(FILES, &twice)]),
            sd_plan(&[], &[initrd_kept(K), all], checks_twice)
        );

        // Two distribution kernels: whose the generic UKI is isn't known.
        let all = unknown(&format!("the UKIs in EFI/Linux ({mine}, {GENERIC}, {b})"));
        let unclear = initrd_unclear(K, 2, "gentoo-kernel-bin-6.2, gentoo-kernel-6.1-r1");
        let got = uki(&[(FILES, files), (EVIDENCE, TWO_KERNELS)]);
        assert_eq!(got, sd_plan(&[unclear], &[all], checks));

        // Kernels of an earlier bls layout, on that layout's ESP or a /boot
        // that isn't one.
        for (esp, at) in [(r#""/boot/""#, "/boot"), ("null", "")] {
            let kernels = format!(
                r#"{{"esp": {esp}, "kernels": [{{"linux": "/mid/6.1/linux"}}, {{"entry": "e"}}, {{"linux": "/l"}}]}}"#
            );
            let left = unknown(&format!(
                "the kernels systemd-boot's own entries name ({at}/mid/6.1/linux, {at}/l), with any initramfs of theirs,"
            ));
            let left = if at == "/boot" {
                left.replace("the ESP", "/boot")
            } else {
                left
            };
            let notes = [initrd_kept(K), generic_note(GENERIC), left];
            let got = uki(&[("boot/gentoo/bls", &kernels)]);
            assert_eq!(
                got,
                sd_plan(&[], &notes, sizes(&[(GENERIC, "4096")])),
                "{esp}"
            );
        }
    }

    /// The generic UKI's kernel is one with an initramfs in /lib/modules, or
    /// the running one, and of the installed package's version.
    #[test]
    fn uki_generic_by_the_kernels_named() {
        // autorewritten
        const INITRDS: &str = "boot/initramfs/lib_modules_initrd";
        let running = |k: &str| format!(r#"{{"id": "gentoo", "kernel_release": "{k}"}}"#);
        let is_generic = |os: &str, evidence: &str| {
            let got = uki(&[(INITRDS, "[]"), ("os", os), (EVIDENCE, evidence)]);
            assert_eq!(got.problems, [""; 0]);
            assert_eq!(
                got.cmds,
                sd_plan(&[""; 0], &[], sizes(&[(GENERIC, "4096")])).cmds
            );
            let all = unknown(&format!("the UKIs in EFI/Linux ({GENERIC})"));
            let generic = got.notes == [generic_note(GENERIC)];
            assert!(generic || got.notes == [all], "{got:?}");
            generic
        };
        // Any of the list in /lib/modules, not just the first.
        let got = uki(&[(INITRDS, &format!(r#"[7, "6.1-mine", "{K}"]"#))]);
        let notes = [initrd_kept(K), generic_note(GENERIC)];
        let checks = sizes(&[(GENERIC, "4096")]);
        let refused = ["", "6.1-mine"].map(initrd_refused);
        assert_eq!(got, sd_plan(&refused, &notes, checks));

        let one = r#"["gentoo-kernel-bin-6.2 is built without USE=initramfs"]"#;
        assert!(is_generic(&running(K), one));
        assert!(!is_generic(r#"{"id": "gentoo"}"#, one));
        assert!(!is_generic(&running("6.2-gentoo-dist-other"), one));
        assert!(!is_generic(&running(K), &one.replace("6.2", "6.1")));
        assert!(!is_generic(&running(K), TWO_KERNELS));
        assert!(!is_generic(&running(K), "[]"));
        assert!(!is_generic(
            &running(K),
            &one.replace("=initramfs", "=initramfs!")
        ));
    }

    /// /lib/modules/K/initrd is let through only for the one distribution
    /// kernel with its UKI on the ESP; with several, for a kernel that is one
    /// of them, the refusal says why.  In any other case it is refused as an
    /// initramfs that load doesn't make.
    #[test]
    fn uki_initrd_in_lib_modules() {
        // autorewritten
        // What the plan says of K's.
        let said = |changes: &[(&str, &str)]| {
            let got = uki(changes);
            let of_it = |text: &&String| text.contains("/lib/modules/");
            let kept: Vec<&String> = got.notes.iter().filter(of_it).collect();
            let refused: Vec<&String> = got.problems.iter().filter(of_it).collect();
            assert_eq!(kept.len() + refused.len(), 1, "{got:?}");
            if kept == [&initrd_kept(K)] {
                "kept"
            } else if refused == [&initrd_refused(K)] {
                "refused"
            } else {
                let unclear = initrd_unclear(K, 2, "gentoo-kernel-bin-6.2, gentoo-kernel-6.1-r1");
                assert_eq!(refused, [&unclear]);
                "unclear"
            }
        };
        let two = (EVIDENCE, TWO_KERNELS);
        assert_eq!(said(&[]), "kept");
        assert_eq!(said(&[two]), "unclear");
        // One reason each, with one kernel or two.
        for change in [
            ("boot/initramfs/installkernel/layout", r#""bls""#),
            ("boot/initramfs/installkernel/layout", "null"),
            ("boot/initramfs/installkernel/uki_generator", r#""ukify""#),
            (GENERATOR, r#""dracut""#),
            ("boot/gentoo/generic_uki", "false"),
            (LOADER, r#""grub""#),
            ("boot/loader/firmware", r#""bios""#),
            (
                FILES,
                r#"[{"path": "EFI/Linux/mid-6.1-gentoo-dist.efi", "size": 1}]"#,
            ),
            ("boot/esps/0/mounted_at", r#""efi""#),
        ] {
            assert_eq!(said(&[change]), "refused", "{change:?}");
            assert_eq!(said(&[change, two]), "refused", "{change:?} of two");
        }
        // K isn't of a package's version, or no package is known.
        for evidence in [
            r#"["gentoo-kernel-6.1 is built with USE=initramfs"]"#,
            r#"["gentoo-kernel-6.1 is built with USE=initramfs", "gentoo-kernel-bin-6.0 is built with USE=initramfs"]"#,
            "[]",
            "null",
        ] {
            assert_eq!(said(&[(EVIDENCE, evidence)]), "refused", "{evidence}");
        }
    }
}
