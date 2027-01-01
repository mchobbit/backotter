//! The fixed shell texts of the boot stage's longer steps (`Cmd::script`):
//! dracut's, initramfs-tools' and GRUB's.

/// HUP, INT and TERM end the shell with 129, 130 and 143, and so by its EXIT
/// trap: dash runs none on a fatal signal.
macro_rules! exit_on_signals {
    () => {
        "trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; "
    };
}

/// A loop over the kernels with modules in the tree, `k` each one's
/// directory: BODY makes its image and leaves its status in `s`.  The first
/// failure ends the script, and no kernel at all is one.
macro_rules! each_kernel {
    ($($body:expr),+ $(,)?) => {
        concat!(
            "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; ",
            $($body,)+
            "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
        )
    };
}

/// `dracut_keep_read`!'s first part: `l` and `m`.
macro_rules! dracut_keep_mods {
    ($ls:literal) => {
        concat!(
            "l=$(lsinitrd ",
            $ls,
            " 2>/dev/null); m=; ",
            "for p in $(printf '%s\\n' \"$l\" | sed -n 's|^.* \\(\\(usr/\\)*lib/modules/[^ ]*\\.ko[.a-z0-9]*\\)$|\\1|p'); do [ -e \"/$p\" ] && b=${p##*/} && m=\"$m ${b%%.ko*}\"; done; "
        )
    };
}

/// What `DRACUT_EACH_KERNEL` and `DRACUT_ONE_IMAGE` read from the restored
/// image, as sh, one copy for both (`RustAudit1` XH3-01): `l` lsinitrd's
/// listing of the image `lsinitrd LS` names, `m` its kernel modules still
/// in the tree, and with dracut's resume module `a=resume` and `f` a
/// temporary copy of its 95resume.conf (`lsinitrd LSF`), for
/// `dracut_keep_args`! and `dracut_keep_done`!.  With `LS` alone, `l`,
/// `m` and `a` only: no 95resume.conf read, no temporary file
/// (`KAOS_DRACUT`, whose dracut is --no-hostonly-cmdline).
macro_rules! dracut_keep_read {
    ($ls:literal) => {
        concat!(
            dracut_keep_mods!($ls),
            "a=; if printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=resume; fi; "
        )
    };
    ($ls:literal, $lsf:literal) => {
        concat!(
            dracut_keep_mods!($ls),
            "a=; f=; if printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=resume; r=$(lsinitrd ",
            $lsf,
            " 2>/dev/null); ",
            "[ -z \"$r\" ] || { f=$(mktemp) && printf '%s\\n' \"$r\" > \"$f\"; } || exit; fi; "
        )
    };
}

/// dracut's arguments for what `dracut_keep_read`! found.
macro_rules! dracut_keep_args {
    () => {
        "${m:+--add-drivers \"$m\"} ${a:+--add \"$a\"} ${f:+--include \"$f\" /etc/cmdline.d/95resume.conf}"
    };
}

/// Right after dracut: `s` its status, and `dracut_keep_read`!'s temporary
/// file removed.
macro_rules! dracut_keep_done {
    () => {
        "s=$?; [ -z \"$f\" ] || rm -f \"$f\"; "
    };
}

/// `dracut_keep_tab`!'s sh functions.
///
/// `t` reads a crypttab and prints each line as `ID NAME DEV`: DEV its
/// device (UUID= and the like as their /dev/disk link), ID that device's
/// MAJ:MIN, or DEV again when it isn't a block device that is there.
///
/// `h` reads such lines and prints dracut's --add-device for each device
/// there and those under it.  Only a device named in a way that stays the
/// same: a kernel name (/dev/sda3, /dev/dm-1) may be another device's in the
/// rescue system, and dracut would take it as this machine's.  Any other
/// name of a device-mapper device stays: /dev/VG/LV.
///
/// `u MAJ:MIN` prints a block device and those under it (a partition's
/// disk, an LV's PVs, an array's members), as dracut's
/// `check_block_and_slaves_all` follows them: `..` only when it is a block
/// device.  An `NVMe` disk's is its controller's character device, and
/// /dev/block/MAJ:MIN of that number is another device or none.
macro_rules! dracut_tab_fns {
    () => {
        "t() { while read -r x d _ || [ -n \"$x\" ]; do case $x in ''|\\#*) continue ;; esac; \
case $d in UUID=*) d=/dev/disk/by-uuid/${d#*=} ;; PARTUUID=*) d=/dev/disk/by-partuuid/${d#*=} ;; ID=*) d=/dev/disk/by-id/${d#*=} ;; \
LABEL=*) d=/dev/disk/by-label/${d#*=} ;; PARTLABEL=*) d=/dev/disk/by-partlabel/${d#*=} ;; '') continue ;; esac; \
set -- $(stat -L -c '%f %t %T' \"$d\" 2>/dev/null); case ${1-} in 6???) set -- \"$(printf '%d:%d' \"0x$2\" \"0x$3\")\" ;; *) set -- \"$d\" ;; esac; \
printf '%s %s %s\\n' \"$1\" \"$x\" \"$d\"; done; }; \
u() { echo \"$1\"; for y in \"/sys/dev/block/$1/slaves/\"* \"/sys/dev/block/$1/..\"; do \
[ ! -e \"$y/dev\" ] || [ ! \"$y/subsystem\" -ef /sys/class/block ] || u \"$(cat \"$y/dev\")\"; done; }; \
h() { while read -r d v p; do case $d:$p in [0-9]*:/dev/disk/*|[0-9]*:/dev/mapper/*|[0-9]*:/dev/md*) u \"$d\" ;; \
[0-9]*:/dev/dm-*) ;; [0-9]*) [ ! -e \"/sys/dev/block/$d/dm\" ] || u \"$d\" ;; esac; done | sort -u | sed 's/^/--add-device /'; }; "
    };
}

/// Before dracut: `c`, the restored image's own crypttab (`lsinitrd LSF`);
/// empty when its listing `l` names none.
macro_rules! dracut_tab_read {
    ($lsf:literal) => {
        concat!(
            "c=; case $l in *etc/crypttab*) c=$(lsinitrd ",
            $lsf,
            " 2>/dev/null) ;; esac; "
        )
    };
}

/// dracut with `dracut_keep_args`! and `$to`, its image arguments, run so
/// that the remade image keeps the crypttab lines the restored one had
/// (docs/design/centos.md, "The swap's crypttab line").  Host-only, dracut
/// takes a line of /etc/crypttab only for a device it counts as the
/// host's (or with `force` or `x-initrd.attach`), and a swap counts only
/// when it is on, which the rescue system's never is.  So a LUKS swap of
/// its own lost its line, and with it its key, and the boot asked for its
/// passphrase.
///
/// dracut runs as it always did.  `g` then prints the lines the restored
/// image had and the remade one lacks (`$lsf` reads both), by their device,
/// of those still in /etc/crypttab.  Only when there are any whose device
/// `h` gives --add-device for does it run again, with that: dracut then
/// writes the line itself, and the rd.luks.uuid= the source's image had
/// where it writes a host-only command line.  Any other system's image is
/// the first run's.  The second run failing (a dracut without the option),
/// the first is run once more, and its status is the step's.  `w` is what
/// is lost after the last run, for `dracut_tab_warn`!.
///
/// A device goes as MAJ:MIN, a form `_get_fs_type` takes (dracut 049 to
/// 109) and 99base doesn't: by its /dev name, a host-only command line
/// would also make the boot wait for the device with no time limit, which
/// the source's, where it was a swap, didn't.  `x` is digits, colons and
/// the option alone, so it goes unquoted.  Each device once: dracut's
/// `push_user_devs` stops at the first it already has.
macro_rules! dracut_keep_tab {
    ($opts:literal, $to:literal, $lsf:literal) => {
        concat!(
            "g() { j=\" $(lsinitrd ", $lsf, " 2>/dev/null | t | tr '\\n' ' ') \"; ",
            "e=\" $(t 2>/dev/null </etc/crypttab | tr '\\n' ' ') \"; ",
            "printf '%s\\n' \"$c\" | t | while read -r d v p; do case $j in *\" $d \"*) continue ;; esac; ",
            "case $e in *\" $d \"*) printf '%s %s %s\\n' \"$d\" \"$v\" \"$p\" ;; esac; done; }; w=; ",
            "dracut --force ", $opts, dracut_keep_args!(), $to,
            " && { [ -z \"$c\" ] || w=$(g); x=$(printf '%s\\n' \"$w\" | h); ",
            "[ -z \"$x\" ] || { { dracut --force ", $opts, dracut_keep_args!(), " $x", $to,
            " || dracut --force ", $opts, dracut_keep_args!(), $to, "; } && { w=$(g); :; }; }; }; "
        )
    };
}

/// After dracut's last run and `dracut_keep_done`!: a warning naming the
/// crypttab lines that image (`$what`) still lacks, and one for those whose
/// device isn't there.  The step's status stays dracut's.  Its command needs
/// `Cmd::warns`, or only load.log has them.
macro_rules! dracut_tab_warn {
    ($what:literal) => {
        concat!(
            "[ \"$s\" -ne 0 ] || [ -z \"$w\" ] || printf '%s\\n' \"$w\" | { r=; y=; while read -r d v p; do ",
            "if stat -L -c '%f %t %T' \"$p\" >/dev/null 2>&1; then r=\"$r${r:+, }$v ($p)\"; else y=\"$y${y:+, }$v ($p)\"; fi; done; ",
            "q='warning: the remade initramfs %s lacks crypttab lines the restored one had: %s; %s\\n'; ",
            "[ -z \"$r\" ] || printf \"$q\" \"", $what, "\" \"$r\" 'the boot may ask for their passphrases' >&2; ",
            "[ -z \"$y\" ] || printf \"$q\" \"", $what, "\" \"$y\" 'device not found' >&2; }; "
        )
    };
}

/// The boot stage's dracut, in the restored system's chroot: each installed
/// kernel's initramfs remade (not --regenerate-all: it takes every
/// directory in /lib/modules, and a removed kernel can leave one behind
/// with only depmod's indexes), with every kernel module the restored image
/// for that kernel had (lsinitrd -k, those still in the tree) as
/// --add-drivers.  Host-only dracut (the default on Fedora, openSUSE and
/// others) takes the modules loaded on the machine it runs on, and that is
/// the rescue system: what its kernel has built in, the source's kernel may
/// have as a module, which host-only then leaves out.  efivarfs is one
/// (built into Ubuntu's kernel, a module in openSUSE Leap 16's): without it
/// in the initramfs, systemd mounts no /sys/firmware/efi/efivars, and the
/// restored machine boots with no UEFI variable readable (mokutil, the
/// boot entries, shim's MOK lists; t2h-20261118T2037-e7d1).  The image
/// still gets the drivers this machine needs.
///
/// The list is all the restored image's modules, not only the ones the
/// rescue system hides: which those are (built into its kernel, or not
/// loaded in it) can't be told from the chroot, and naming them by kind
/// (file systems, efivarfs, crypto) would miss the next one.  It is no
/// longer than what the source's own image had: a host-only image's tens
/// of modules, or a generic one's few thousand, which dracut takes anyway
/// (well under the kernel's 128 KiB for one argument).  The remade image is
/// the source's and this machine's together; the next dracut run on the
/// restored machine makes it host-only for that machine alone.
///
/// So with dracut's resume module: host-only takes it only when this
/// machine has swap on (and the rescue system has none), so an image that
/// had it gets it by --add, and the resume= its host-only command line
/// had (etc/cmdline.d/95resume.conf, from the source's swap) by
/// --include.  Without them the restored machine can't resume from
/// hibernation (docs/design/leap16.md).
pub(crate) const DRACUT_EACH_KERNEL: &str = each_kernel!(
    dracut_keep_read!(
        "-k \"${k##*/}\"",
        "-k \"${k##*/}\" -f etc/cmdline.d/95resume.conf"
    ),
    "dracut --force --kver \"${k##*/}\" ",
    dracut_keep_args!(),
    "; ",
    dracut_keep_done!(),
);

/// `DRACUT_EACH_KERNEL` for a source with a crypttab: each remade image also
/// keeps the crypttab lines the restored one had (`dracut_keep_tab`!).
pub(crate) const DRACUT_EACH_KERNEL_TAB: &str = concat!(
    dracut_tab_fns!(),
    each_kernel!(
        dracut_keep_read!(
            "-k \"${k##*/}\"",
            "-k \"${k##*/}\" -f etc/cmdline.d/95resume.conf"
        ),
        dracut_tab_read!("-k \"${k##*/}\" -f etc/crypttab"),
        dracut_keep_tab!(
            "--kver \"${k##*/}\" ",
            "",
            "-k \"${k##*/}\" -f etc/crypttab"
        ),
        dracut_keep_done!(),
        dracut_tab_warn!("of kernel ${k##*/}"),
    )
);

/// openmamba's (docs/design/openmamba.md, "Kernel and initramfs"):
/// `DRACUT_EACH_KERNEL` with `--hostonly` (dracut's -H) and each kernel's
/// image named, /boot/initramfs-K.img (`i`).  openmamba's dracut (113) has
/// no host-only default (no configuration file sets `hostonly`: the
/// subdirectories of /usr/lib/dracut/dracut.conf.d it ships aren't read),
/// and every image the system makes is host-only by its command line: the
/// installer's (Calamares's dracut module, `dracut -f -H`) and each kernel
/// package's %posttrans (`dracut -H -f -q /boot/initramfs-K.img K`).
/// Without it the boot stage would make a generic image, every module and
/// firmware in it, which GRUB then reads through the LUKS1 root at every
/// boot.  The image is named as %posttrans names it, where grub.cfg loads
/// it: left to itself, dracut could pick /boot/efi/MACHINE-ID/K/initrd or
/// /lib/modules/K/initrd (as for Gentoo, `DRACUT_ONE_IMAGE`), and GRUB would
/// go on loading the restored image, not the remade one.  lsinitrd
/// reads that same file, so the remade image keeps the restored one's
/// modules and resume, as `DRACUT_EACH_KERNEL`'s do.  Only the option and
/// the image's name differ (a unit test holds it to that).
pub(crate) const OPENMAMBA_DRACUT_EACH_KERNEL: &str = each_kernel!(
    "i=\"/boot/initramfs-${k##*/}.img\"; ",
    dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
    "dracut --force --hostonly ",
    dracut_keep_args!(),
    " \"$i\" \"${k##*/}\"; ",
    dracut_keep_done!(),
);

/// `OPENMAMBA_DRACUT_EACH_KERNEL` for a source with a crypttab (its
/// "Encrypt system" install): `DRACUT_EACH_KERNEL_TAB` with `--hostonly`
/// on each of its dracut runs, each kernel's image named and read as there.
pub(crate) const OPENMAMBA_DRACUT_EACH_KERNEL_TAB: &str = concat!(
    dracut_tab_fns!(),
    each_kernel!(
        "i=\"/boot/initramfs-${k##*/}.img\"; ",
        dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
        dracut_tab_read!("-f etc/crypttab \"$i\""),
        dracut_keep_tab!(
            "--hostonly ",
            " \"$i\" \"${k##*/}\"",
            "-f etc/crypttab \"$i\""
        ),
        dracut_keep_done!(),
        dracut_tab_warn!("of kernel ${k##*/}"),
    )
);

/// `DRACUT_ONE_IMAGE`'s script, with PRE before what it reads and POST
/// after dracut (`s` its status), before its exit.  With `tab`, for a source
/// with a crypttab: the crypttab lines kept too (`dracut_keep_tab`!), so PRE
/// is before its first dracut and POST after its last.
macro_rules! dracut_one_image {
    ($pre:expr, $post:expr) => {
        dracut_one_image!(
            @ "",
            $pre,
            "",
            concat!("dracut --force ", dracut_keep_args!(), " \"$i\" \"$k\"; "),
            $post
        )
    };
    (tab, $pre:expr, $post:expr) => {
        dracut_one_image!(
            @ dracut_tab_fns!(),
            $pre,
            dracut_tab_read!("-f etc/crypttab \"$i\""),
            dracut_keep_tab!("", " \"$i\" \"$k\"", "-f etc/crypttab \"$i\""),
            concat!($post, dracut_tab_warn!("$i"))
        )
    };
    (@ $fns:expr, $pre:expr, $read:expr, $run:expr, $post:expr) => {
        concat!(
            $fns,
            "k=$1; i=$2; ",
            $pre,
            dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
            $read,
            $run,
            dracut_keep_done!(),
            $post,
            "exit \"$s\""
        )
    };
}

/// `o`, the mode and owner of the image `i`; empty unless it is a regular
/// file, not a link.
macro_rules! image_mode {
    () => {
        "o=; if [ -f \"$i\" ] && [ ! -h \"$i\" ]; then o=$(stat -c '%a %u:%g' \"$i\") || exit; fi; "
    };
}

/// `image_mode`!'s `o` given back to `i`, when dracut's status `s` is 0.
macro_rules! image_mode_back {
    () => {
        "[ \"$s\" -ne 0 ] || [ -z \"$o\" ] || { chown \"${o#* }\" \"$i\" && chmod \"${o%% *}\" \"$i\"; } || s=$?; "
    };
}

/// sh functions that read a dracut image where lsinitrd can't
/// (docs/design/openmandriva.md, "The initramfs and bsdcpio"): `bko_skip
/// IMAGE` finds what reads past an early cpio (uncompressed, with
/// `early_cpio` or microcode in it), dracut's skipcpio, in `bko_y` (empty
/// when there is none to read past), and is 2, with a message, when there
/// is one and no skipcpio; `bko_main IMAGE`, the image's main archive,
/// still compressed; `bko_ls IMAGE`, its names (no leading ./), by
/// libarchive's bsdtar, which takes any compression.  `bko_ls` is 2 when a
/// tool is missing (no bsdtar, or `bko_skip`'s 2), 1 when bsdtar fails,
/// even after some names (a partial listing is no listing: its status is
/// taken before sed's).  `OpenMandriva`'s cpio is bsdcpio, which has no
/// --to-stdout: there lsinitrd lists an image but reads no file of it, so
/// its "dracut modules:" section is empty and -f prints nothing, and it
/// exits non-zero.  The same reading as openmandriva-bootstrap.sh's
/// `initrd_read`, which its rehearsal ran.  POSIX sh (no pipefail): the
/// scripts run as `chroot T sh -c`.
macro_rules! dracut_bsdtar_read {
    () => {
        concat!(
            "bko_skip() { bko_y=; case $(head -c 6 \"$1\" | tr -d '\\000') in 07070[12]) ",
            "if bsdtar -tf \"$1\" | grep -Eqx '(\\./)?(early_cpio|kernel/[^/]+/microcode/[^/]+\\.bin)'; then ",
            "for y in /usr/lib/dracut/skipcpio /usr/lib/dracut/src/skipcpio/skipcpio; do [ -x \"$y\" ] && { bko_y=$y; return 0; }; done; ",
            "echo \"$1 starts with an early cpio, but there's no /usr/lib/dracut/skipcpio to read past it\" >&2; return 2; fi ;; esac; }; ",
            "bko_main() { bko_skip \"$1\" || return; if [ -n \"$bko_y\" ]; then \"$bko_y\" \"$1\"; else cat \"$1\"; fi; }; ",
            "bko_ls() { command -v bsdtar >/dev/null || { echo \"there's no bsdtar to read $1 with\" >&2; return 2; }; bko_skip \"$1\" || return; ",
            "bko_t=$(bko_main \"$1\" | bsdtar -tf -) || return 1; printf '%s\\n' \"$bko_t\" | sed 's|^\\./||'; }; "
        )
    };
}

/// `dracut_bsdtar_read`!, for rewrite.rs's image check.
pub(crate) const DRACUT_BSDTAR_READ: &str = dracut_bsdtar_read!();

/// `OpenMandriva`'s `DRACUT_EACH_KERNEL` (docs/design/openmandriva.md): the
/// same dracut for each kernel, with what it keeps of the restored image
/// read by `dracut_bsdtar_read`! instead of lsinitrd: the kernel modules
/// still in the tree from the names, the resume module from the image's
/// `modules.txt` (lsinitrd's own places, in its order) and its
/// `95resume.conf`.  dracut is still `--force --kver`, so its configuration
/// is the restored system's: `calamares-luks.conf`'s `install_items` (the
/// key file and crypttab) go in as on the source.
///
/// The image is `/boot/initrd-K.img`, where `OpenMandriva`'s dracut writes.
/// When that isn't there, a line says so, and the image read is the one
/// dracut 112's `lsinitrd -k K` would find (its
/// `find_initrd_for_kernel_version`, in its order: `{/efi,/boot,/boot/efi}/
/// ID/K/initrd` with ID `Default` or the machine-id, `/lib/modules/K/initrd`
/// and `initramfs.img`, `/boot/initramfs-K.img`,
/// `/usr/lib/modules/K/initramfs.img`, then the first of
/// `/boot/initr*K*`); with none, dracut makes one with nothing kept, as
/// `DRACUT_EACH_KERNEL` does where lsinitrd finds no image.
///
/// An image that is there but can't be read (bsdtar fails, even after some
/// names, or lists nothing) says so and is made again without them, as
/// `DRACUT_EACH_KERNEL` does with one lsinitrd can't read.  A missing tool
/// is not that: with no bsdtar, or an early cpio and no skipcpio, the step
/// stops (2) before dracut, with a message, since remaking a host-only
/// image here would drop the source's storage drivers and resume.
pub(crate) const DRACUT_EACH_KERNEL_BSDTAR: &str = concat!(
    dracut_bsdtar_read!(),
    each_kernel!(
        "i=\"/boot/initrd-${k##*/}.img\"; l=; m=; a=; f=; ",
        "if [ ! -f \"$i\" ]; then if [ -d \"/efi/Default\" ] || [ -d \"/boot/Default\" ] || [ -d \"/boot/efi/Default\" ]; then u=Default; ",
        "elif [ -s \"/etc/machine-id\" ]; then read -r u < \"/etc/machine-id\"; [ \"$u\" != uninitialized ] || u=Default; else u=Default; fi; ",
        "j=; for g in \"/efi/$u/${k##*/}/initrd\" \"/boot/$u/${k##*/}/initrd\" \"/boot/efi/$u/${k##*/}/initrd\" \"$k/initrd\" \"$k/initramfs.img\" \"/boot/initramfs-${k##*/}.img\" \"/usr/lib/modules/${k##*/}/initramfs.img\"; do [ -f \"$g\" ] && { j=$g; break; }; done; ",
        "[ -n \"$j\" ] || for g in \"/boot/\"initr*\"${k##*/}\"*; do [ -f \"$g\" ] && j=$g; break; done; ",
        "if [ -n \"$j\" ]; then echo \"${k##*/} has no $i: read $j instead, the image lsinitrd -k finds\" >&2; i=$j; ",
        "else echo \"${k##*/} has no $i, nor an image where lsinitrd -k looks: dracut makes one with no kernel modules or resume kept\" >&2; fi; fi; ",
        "if [ -f \"$i\" ]; then l=$(bko_ls \"$i\"); e=$?; ",
        "[ \"$e\" -ne 2 ] || { echo \"$i: not read, for want of the tool above: stopped before dracut, which would make it again without its kernel modules and resume\" >&2; exit 2; }; ",
        "[ \"$e\" -eq 0 ] && [ -n \"$l\" ] || { l=; echo \"$i: bsdtar can't read it: made again without its kernel modules and resume kept\" >&2; }; fi; ",
        "for p in $(printf '%s\\n' \"$l\" | sed -n 's|^\\(\\(usr/\\)*lib/modules/[^ ]*\\.ko[.a-z0-9]*\\)$|\\1|p'); do [ -e \"/$p\" ] && b=${p##*/} && m=\"$m ${b%%.ko*}\"; done; ",
        "for d in lib64/dracut lib/dracut usr/lib64/dracut usr/lib/dracut; do printf '%s\\n' \"$l\" | grep -qxF \"$d/modules.txt\" || continue; ",
        "if bko_main \"$i\" 2>/dev/null | bsdtar -xOf - \"$d/modules.txt\" 2>/dev/null | grep -qx resume; then a=resume; ",
        "r=$(bko_main \"$i\" 2>/dev/null | bsdtar -xOf - etc/cmdline.d/95resume.conf 2>/dev/null); ",
        "[ -z \"$r\" ] || { f=$(mktemp) && printf '%s\\n' \"$r\" > \"$f\"; } || exit; fi; break; done; ",
        "dracut --force --kver \"${k##*/}\" ",
        dracut_keep_args!(),
        "; ",
        dracut_keep_done!(),
    )
);

/// `DRACUT_EACH_KERNEL`'s dracut for one kernel and one image, both named:
/// `sh -c DRACUT_ONE_IMAGE sh KVER IMAGE`.  Gentoo's (`gentoo_initramfs)`:
/// its 01-gentoo.conf is host-only too, so the image IMAGE was (read by
/// lsinitrd before dracut replaces it) gives the remade one its kernel
/// modules still in the tree, its resume module and its 95resume.conf, as
/// `DRACUT_EACH_KERNEL`'s restored images do.  With no image lsinitrd can
/// read, it is plain `dracut --force IMAGE KVER`.
pub(crate) const DRACUT_ONE_IMAGE: &str = dracut_one_image!("", "");

/// `DRACUT_ONE_IMAGE`, with IMAGE's mode and owner as they were before
/// dracut put back after it (docs/design/gentoo-finish.md, GF1 and D2):
/// dracut writes its image under its umask 077, so it comes out 0600 where
/// the restored one (installkernel's) was 0644.  Only a regular file IMAGE
/// (not a link) is read; with none, dracut's mode stays.  A failed chown or
/// chmod is the script's failure.  Gentoo's alone: `gentoo_initramfs`, and
/// the bls layout's kernels on a /boot that isn't the ESP
/// (`load/gentoo_bls.rs`); the other users of `DRACUT_ONE_IMAGE` keep it as
/// it is.
pub(crate) const DRACUT_ONE_IMAGE_KEEP_MODE: &str =
    dracut_one_image!(image_mode!(), image_mode_back!());

/// `DRACUT_ONE_IMAGE_KEEP_MODE` for a source with a crypttab: the mode and
/// owner IMAGE had before the first dracut, put back after the last (user,
/// 2026-12-14).
pub(crate) const DRACUT_ONE_IMAGE_KEEP_MODE_TAB: &str =
    dracut_one_image!(tab, image_mode!(), image_mode_back!());

/// `DRACUT_ONE_IMAGE` for a source with a crypttab (`dracut_keep_tab`!).
pub(crate) const DRACUT_ONE_IMAGE_TAB: &str = dracut_one_image!(tab, "", "");

/// `EndeavourOS`'s and Garuda's dracut-rebuild (host-only images, then
/// non-host-only fallbacks), with dracut's resume module kept as
/// `DRACUT_EACH_KERNEL` keeps it: when a restored host-only image had it, a
/// dracut.conf.d drop-in adds it while dracut-rebuild runs, and is removed
/// after, and dracut.conf.d gets back the mtime it had (a file made and
/// removed in it changes it, and the restored tree is the source's).
/// (Their dracut-rebuild passes --no-hostonly-cmdline: resume= is the
/// kernel command line's.)  The drop-in goes, and the mtime comes back, on
/// every exit, a signal's too (an EXIT trap, run once; HUP, INT and TERM
/// exit 129, 130 and 143, as dash runs no EXIT trap on a fatal signal).
/// The cleanup ignores those three from its start, so that one arriving
/// while it runs can't cut it short.
///
/// A SIGKILL (bko-holt's, `TERM_GRACE` after a stop) or a power cut runs no
/// trap (audit mut-7): so dracut.conf.d's mtime is kept in a file there,
/// `.bko-holt-resume` (dracut reads only `*.conf`), made before the drop-in
/// (in /tmp, then renamed in) and removed after it.  While it is there the
/// drop-in is this script's: a run again removes it first, keeps the mtime
/// the first run kept, and makes the drop-in again only if it is wanted.
pub(crate) const DRACUT_REBUILD_RESUME: &str = "c=/etc/dracut.conf.d/zz-bko-holt-resume.conf; k=${c%/*}/.bko-holt-resume; a=; w=; g=; \
u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; rm -f \"$c\" && mv -f \"$k\" \"$w\" && touch -r \"$w\" \"${c%/*}\"; }; \
trap 'u; [ -z \"$w\" ] || rm -f \"$w\"' EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; \
if [ -e \"$k\" ]; then w=$(mktemp) && g=1 && rm -f \"$c\" || exit; fi; \
for i in /boot/initramfs-*.img; do case $i in *-fallback.img) continue ;; esac; \
if lsinitrd \"$i\" 2>/dev/null | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=1; fi; done; \
if [ -n \"$a\" ] && [ ! -e \"$c\" ]; then if [ -z \"$g\" ]; then w=$(mktemp) && touch -r \"${c%/*}\" \"$w\" && mv -f \"$w\" \"$k\" && w=$(mktemp) && g=1 || exit; fi; \
printf 'add_dracutmodules+=\" resume \"\\n' > \"$c\" || exit; fi; dracut-rebuild; s=$?; \
u || [ \"$s\" -ne 0 ] || s=1; exit \"$s\"";

/// The dracut drop-in `c` in `d` (/etc/dracut.conf.d) that `KAOS_DRACUT` and
/// `MOCACCINO_DRACUT` make while the system's own tool runs.  Its cleanup, the
/// function `u`, run at most once: while `g` is set, `c` goes, and `d` gets
/// back the mtime `e` keeps, or, made for the drop-in (`o`), is removed and
/// /etc gets its own back, as `DRACUT_REBUILD_RESUME` does.  HUP, INT and
/// TERM are ignored from its start.
macro_rules! drop_in_away {
    () => {
        "u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; rm -f \"$c\" || return; if [ -n \"$o\" ]; then rmdir \"$d\" && touch -r \"$e\" /etc; else touch -r \"$e\" \"$d\"; fi; }; "
    };
}

/// Whether the drop-in can be made: a file of its name already there (a
/// dangling symlink too) is left alone, and so is a `d` that is there but
/// not a directory.
macro_rules! drop_in_free {
    () => {
        "[ ! -e \"$c\" ] && [ ! -L \"$c\" ] && { [ -d \"$d\" ] || { [ ! -e \"$d\" ] && [ ! -L \"$d\" ]; }; }"
    };
}

/// The drop-in's directory, made if need be, and what `u` needs to undo it.
/// The signals are ignored while `d` is made until `u` knows to remove it,
/// then trapped again, before the tool runs, which would inherit an ignored
/// signal.
macro_rules! drop_in_place {
    () => {
        concat!(
            "e=$(mktemp) || exit; ",
            "if [ -d \"$d\" ]; then touch -r \"$d\" \"$e\" && g=1 || exit; ",
            "else trap '' HUP INT TERM; touch -r /etc \"$e\" && mkdir \"$d\" && o=1 && g=1 || exit; ",
            exit_on_signals!(),
            "fi; "
        )
    };
}

/// `KaOS` (docs/design/kaos.md): the images Limine's two entries boot,
/// `/boot/initramfs-linux.img` and `/boot/initramfs-linux-fallback.img`,
/// remade as on the source, by linux's pacman hook (99-linux.hook's
/// `/usr/share/libalpm/scripts/dracut-install`, which builds both for the
/// kernel its package was built with: `dracut -f --no-hostonly-cmdline` for
/// the first, with `--no-hostonly` for the fallback; mkinitcpio -p linux
/// where /usr/bin/dracut is missing).  dracut's own choice of path
/// (`DRACUT_EACH_KERNEL`'s --kver) would write an image nothing boots.
///
/// Without the hook script: the same two dracut commands, for the one
/// kernel with modules in /lib/modules (`KaOS` isn't usr-merged); more than
/// one, and which goes with vmlinuz-linux can't be told.  Only where linux's
/// files are all there already (both images and /boot/vmlinuz-linux):
/// otherwise the names are wrong for this system, and the step fails rather
/// than leave new files in the restored tree.
///
/// What `DRACUT_EACH_KERNEL` keeps, kept here too (t2h-20261118T2037-e7d1):
/// a host-only dracut in the rescue system's chroot takes the rescue
/// kernel's loaded modules, and what that kernel has built in `KaOS`'s may
/// have as a module.  The hook takes no arguments, so the restored
/// `/boot/initramfs-linux.img`'s kernel modules still in the tree
/// (`dracut_keep_read`!) and its resume module go into a drop-in,
/// `/etc/dracut.conf.d/zz-bko-holt-keep.conf` (`add_drivers`,
/// `add_dracutmodules`), while the images are made, and it is removed after
/// (`drop_in_away`!).  Not the
/// image's 95resume.conf (not even read: `dracut_keep_read`! with one
/// argument): both commands are --no-hostonly-cmdline, so resume= is
/// Limine's command line's, as on the source.  dracut sources the drop-in
/// as bash, so a module name outside [A-Za-z0-9_-] fails the step before
/// anything is written.
///
/// The hook's script returns only its last command's status, so either way
/// both images must be newer than a mark made before (dated 2 s back, past
/// the coarse clock that stamps files), or the step fails.  The drop-in
/// (with the mtimes put back), the mark and the other temporary file go on
/// every exit, a signal's too (an EXIT trap).
pub(crate) const KAOS_DRACUT: &str = concat!(
    "h=/usr/share/libalpm/scripts/dracut-install; i=/boot/initramfs-linux.img; j=/boot/initramfs-linux-fallback.img; z=/boot/vmlinuz-linux; ",
    "d=/etc/dracut.conf.d; c=$d/zz-bko-holt-keep.conf; w=; e=; g=; o=; ",
    drop_in_away!(),
    "trap 'u || echo \"KaOS: $c not taken away again\" >&2; rm -f \"$w\" \"$e\"' EXIT; ",
    exit_on_signals!(),
    "w=$(mktemp) && touch -d \"@$(($(date +%s) - 2))\" \"$w\" || exit; ",
    "if [ ! -x \"$h\" ]; then for x in \"$i\" \"$j\" \"$z\"; do [ -e \"$x\" ] || { echo \"KaOS: no $h, and no $x: not linux's images to remake\" >&2; exit 1; }; done; ",
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; n=$((n + 1)); v=${k##*/}; done; ",
    "[ \"$n\" -eq 1 ] || { echo \"KaOS: no $h, and $n kernels with modules in /lib/modules, where $i is one kernel's\" >&2; exit 1; }; fi; ",
    dracut_keep_read!("\"$i\""),
    "if [ -n \"$m$a\" ] && ",
    drop_in_free!(),
    "; then ",
    "case $m in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_\\ -]*) echo \"KaOS: a kernel module in $i has a name outside [A-Za-z0-9_-], not for $c\" >&2; exit 1 ;; esac; ",
    drop_in_place!(),
    "{ [ -z \"$m\" ] || printf 'add_drivers+=\" %s \"\\n' \"${m# }\"; [ -z \"$a\" ] || printf 'add_dracutmodules+=\" %s \"\\n' \"$a\"; } > \"$c\" || exit 1; fi; ",
    "if [ -x \"$h\" ]; then \"$h\" </dev/null; s=$?; ",
    "else dracut -f --no-hostonly-cmdline \"$i\" --kver \"$v\" && dracut -f --no-hostonly --no-hostonly-cmdline \"$j\" --kver \"$v\"; s=$?; fi; ",
    "u || { echo \"KaOS: $c not taken away again\" >&2; [ \"$s\" -ne 0 ] || s=1; }; ",
    "if [ \"$s\" -eq 0 ]; then for x in \"$i\" \"$j\"; do [ -s \"$x\" ] && [ \"$x\" -nt \"$w\" ] || { echo \"KaOS: $x wasn't remade\" >&2; s=1; }; done; fi; ",
    "exit \"$s\""
);

/// `MocaccinoOS` (docs/design/mocaccino.md, load/mocaccino.rs): each
/// kernel's image `/boot/initramfs-TYPE-ARCH-K` (its kernel
/// `/boot/kernel-TYPE-ARCH-K`, K ending in `-mocaccino`) remade as its
/// installer and kernel packages make it, by `mocaccino-dracut
/// --rebuild-all` (host-only dracut without its systemd modules, under
/// that name; /etc/mocaccino-dracut.conf read if there, the plan refusing
/// one that renames or moves the images), never dracut's own choice of
/// path (`DRACUT_EACH_KERNEL`'s /boot/initramfs-K.img, which
/// `MocaccinoOS`'s GRUB `10_linux` wouldn't pick).  Not `--force`: that
/// makes an image (of type `vanilla`) for a kernel that had none, a file
/// the source hadn't; without it mocaccino-dracut rebuilds only the
/// kernels that have an image, each under its own type, and says "No
/// image ... found" of the others.
///
/// What `KAOS_DRACUT` keeps, kept the same way, since mocaccino-dracut takes
/// no dracut arguments: every restored image's kernel modules still in the
/// tree (`dracut_keep_read`!) and its resume module go into the drop-in
/// `/etc/dracut.conf.d/zz-bko-holt-keep.conf` while it runs (with more than
/// one kernel, only the modules every one of them has, by `modinfo -k`, so
/// none makes dracut fail), removed after with dracut.conf.d's mtime put
/// back.  So does an image's etc/cmdline.d/95resume.conf (host-only
/// dracut's `resume=`, from the source's swap), as `kernel_cmdline+=`
/// (dracut writes it to etc/cmdline.d/01-default.conf): the images must
/// agree on it, and it must be letters, digits, spaces and `=/:._,+-`.
///
/// mocaccino-dracut swallows each kernel's dracut failure and exits 0, so
/// the checks after are the only guard: each image must be newer than a
/// mark made before (2 s back), and hold what the restored one held of
/// dracut's crypt module and each PATH (`sh -c MOCACCINO_DRACUT sh
/// PATH...`: /etc/crypttab, the key file `install_items` carries;
/// lsinitrd lists them without the /) and each word of its 95resume.conf
/// (in 95resume.conf or 01-default.conf); and /boot must have no
/// `initramfs-*` it hadn't before.  Else the step fails.
/// Only kernels with an image are looked at; none is a failure.  The
/// drop-in and the temporary files go on every exit, a signal's too, as in
/// `KAOS_DRACUT`.
pub(crate) const MOCACCINO_DRACUT: &str = concat!(
    "d=/etc/dracut.conf.d; c=$d/zz-bko-holt-keep.conf; w=; e=; x=; g=; o=; B=; ",
    drop_in_away!(),
    "trap 'u || echo \"MocaccinoOS: $c not taken away again\" >&2; rm -f \"$w\" \"$e\" \"$x\" \"$B\"' EXIT; ",
    exit_on_signals!(),
    "command -v mocaccino-dracut >/dev/null || { echo \"MocaccinoOS: no mocaccino-dracut in the restored system\" >&2; exit 1; }; ",
    "h() { r=; printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx crypt && r=crypt; for p in \"$@\"; do p=${p#/}; printf '%s\\n' \"$l\" | awk -v f=\"$p\" '$NF == f { y = 1 } END { exit !y }' && r=\"$r $p\"; done; printf '%s\\n' \"$r\"; }; ",
    "w=$(mktemp) && x=$(mktemp) && B=$(mktemp) && touch -d \"@$(($(date +%s) - 2))\" \"$w\" || exit; ",
    "for F in /boot/initramfs-*; do [ -e \"$F\" ] || [ -L \"$F\" ] || continue; printf '%s\\n' \"$F\"; done > \"$B\" || exit; ",
    "M=; A=; K=; P=; n=0; ",
    "for z in /boot/kernel-*-mocaccino; do [ -f \"$z\" ] || continue; i=/boot/initramfs-${z#/boot/kernel-}; [ -f \"$i\" ] || continue; ",
    "k=${z#/boot/kernel-}; k=${k#*-}; k=${k#*-}; ",
    dracut_keep_read!("\"$i\""),
    "v=; [ -z \"$a\" ] || v=$(lsinitrd -f etc/cmdline.d/95resume.conf \"$i\" 2>/dev/null | tr -s ' \\t\\n' '   '); v=${v# }; v=${v% }; ",
    "case $v in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789=/:._,+\\ -]*) echo \"MocaccinoOS: $i's etc/cmdline.d/95resume.conf has more than letters, digits, spaces and =/:._,+-, not for $c\" >&2; exit 1 ;; esac; ",
    "if [ -n \"$v\" ]; then if [ -z \"$P\" ]; then P=$v; elif [ \"$P\" != \"$v\" ]; then echo \"MocaccinoOS: the restored images' etc/cmdline.d/95resume.conf differ ($P; $v): one drop-in can't keep both\" >&2; exit 1; fi; fi; ",
    "M=\"$M $m\"; [ -z \"$a\" ] || A=resume; K=\"$K $k\"; n=$((n + 1)); printf '%s|%s|%s\\n' \"$i\" \"$(h \"$@\")\" \"$v\" >> \"$x\" || exit; done; ",
    "[ \"$n\" -gt 0 ] || { echo \"MocaccinoOS: no /boot/kernel-*-mocaccino with its /boot/initramfs-*: no image of mocaccino-dracut's to remake\" >&2; exit 1; }; ",
    "m=; for b in $(printf '%s\\n' $M | sort -u); do y=1; if [ \"$n\" -gt 1 ]; then for k in $K; do modinfo -k \"$k\" \"$b\" >/dev/null 2>&1 || { y=; break; }; done; fi; [ -z \"$y\" ] || m=\"$m $b\"; done; ",
    "if [ -n \"$m$A$P\" ] && ",
    drop_in_free!(),
    "; then ",
    "case $m in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_\\ -]*) echo \"MocaccinoOS: a kernel module in a restored image has a name outside [A-Za-z0-9_-], not for $c\" >&2; exit 1 ;; esac; ",
    drop_in_place!(),
    "{ [ -z \"$m\" ] || printf 'add_drivers+=\" %s \"\\n' \"${m# }\"; [ -z \"$A\" ] || printf 'add_dracutmodules+=\" %s \"\\n' \"$A\"; [ -z \"$P\" ] || printf 'kernel_cmdline+=\" %s \"\\n' \"$P\"; } > \"$c\" || exit 1; fi; ",
    "mocaccino-dracut --rebuild-all </dev/null; s=$?; ",
    "u || { echo \"MocaccinoOS: $c not taken away again\" >&2; [ \"$s\" -ne 0 ] || s=1; }; ",
    "if [ \"$s\" -eq 0 ]; then while IFS='|' read -r i r v; do ",
    "[ -s \"$i\" ] && [ \"$i\" -nt \"$w\" ] || { echo \"MocaccinoOS: $i wasn't remade\" >&2; s=1; continue; }; ",
    "l=$(lsinitrd \"$i\" 2>/dev/null); q=\" $(h \"$@\") \"; ",
    "for p in $r; do case $q in *\" $p \"*) ;; *) echo \"MocaccinoOS: the remade $i has no $p, which the restored one had\" >&2; s=1 ;; esac; done; ",
    "[ -z \"$v\" ] || { q=\" $( { lsinitrd -f etc/cmdline.d/95resume.conf \"$i\"; lsinitrd -f etc/cmdline.d/01-default.conf \"$i\"; } 2>/dev/null | tr -s ' \\t\\n' '   ') \"; ",
    "for p in $v; do case $q in *\" $p \"*) ;; *) echo \"MocaccinoOS: the remade $i has no $p on its command line (etc/cmdline.d), which the restored one had\" >&2; s=1 ;; esac; done; }; done < \"$x\"; fi; ",
    "for F in /boot/initramfs-*; do [ -e \"$F\" ] || [ -L \"$F\" ] || continue; grep -Fqx -e \"$F\" \"$B\" || { echo \"MocaccinoOS: $F is new: mocaccino-dracut made an image the restored system hadn't\" >&2; s=1; }; done; ",
    "exit \"$s\""
);

/// initramfs-tools' update-initramfs, with the resume device kept.  With
/// RESUME unset (or auto), its resume hook picks the largest swap in
/// /proc/swaps, and writes it into the image (conf/conf.d/zz-resume-auto),
/// but not in a chroot (ischroot), and the rescue system has no swap on:
/// the remade image would have no resume device.  So the one a restored
/// image had (unmkinitramfs) goes in /etc/initramfs-tools/conf.d under
/// that name while update-initramfs runs, which copies it into each image
/// as it was, and is removed after; conf.d then gets back the mtime it had,
/// as the restored tree is the source's (in t2h-20261118T2305-edbb,
/// mint22's and pop24's conf.d mtime differed).  A RESUME in the
/// environment wouldn't do: what the image gets is conf.d's files.
///
/// A stop while update-initramfs runs (no trap here) or a power cut leaves
/// that file (audit mut-6): so conf.d's mtime is kept in a file there,
/// `.bko-holt-resume` (conf.d/* skips it, so it is neither read nor copied
/// into an image), made before the conf (in /tmp, then renamed in) and
/// removed after it.  While it is there the conf is this script's: a run
/// again removes it first, keeps the mtime the first run kept, and writes
/// the conf again from a restored image's as a first run does.
pub(crate) const UPDATE_INITRAMFS_RESUME: &str = "c=/etc/initramfs-tools/conf.d/zz-resume-auto; k=${c%/*}/.bko-holt-resume; r=; w=; g=; \
if [ -e \"$k\" ]; then rm -f \"$c\" || exit; g=1; fi; \
if [ ! -e \"$c\" ] && command -v unmkinitramfs >/dev/null; then for i in /boot/initrd.img-*; do [ -f \"$i\" ] || continue; d=$(mktemp -d) || exit; \
unmkinitramfs \"$i\" \"$d\" 2>/dev/null; r=$(cat \"$d/conf/conf.d/zz-resume-auto\" \"$d/main/conf/conf.d/zz-resume-auto\" 2>/dev/null | sed -n 's/^RESUME=//p' | head -n 1); rm -rf \"$d\"; [ -z \"$r\" ] || break; done; fi; \
[ -z \"$r\" ] || { { [ -n \"$g\" ] || { w=$(mktemp) && touch -r \"${c%/*}\" \"$w\" && mv -f \"$w\" \"$k\" && g=1; }; } && printf 'RESUME=%s\\n' \"$r\" > \"$c\"; } || exit; update-initramfs -u -k all; s=$?; \
[ -z \"$g\" ] || { rm -f \"$c\" && w=$(mktemp) && mv -f \"$k\" \"$w\" && touch -r \"$w\" \"${c%/*}\" && rm -f \"$w\"; } || [ \"$s\" -ne 0 ] || s=1; exit \"$s\"";

/// initramfs-tools' update-initramfs, with the LUKS swaps a restored image
/// unlocked kept in the image it remakes: `sh -c CRYPT_SWAPS_VIEW sh T
/// NAME... -- COMMAND...` runs COMMAND (the chroot's update-initramfs, or
/// `UPDATE_INITRAMFS_RESUME`'s script) with the target's /proc/swaps showing
/// those of NAME's mappings whose line the restored images'
/// cryptroot/crypttab has.
///
/// cryptsetup-initramfs's cryptroot hook writes cryptroot/crypttab: the
/// lines for / and /usr's devices, crypttab's `initramfs` ones, and the
/// resume device's (its `get_resume_devno`).  That last one is RESUME when
/// it is set (conf.d, `UPDATE_INITRAMFS_RESUME`'s zz-resume-auto), else
/// /proc/swaps' biggest /dev entry: on the source, update-initramfs ran with
/// the encrypted swap on (Calamares's installs do; so does a running
/// system), so the image unlocks it; in the chroot no swap is on, the line
/// is gone, and the restored system never opens its swap (Linux Lite 8.2
/// on g3, 2026-12-19: swap.target failed, verify's "the same swap is in
/// use" with it).  So for each NAME (load: a LUKS container in crypttab
/// that holds a swap) whose line a restored /boot/initrd.img-* has
/// (unmkinitramfs, in the chroot), its open mapping (`/dev/dm-N`, opened by
/// assemble and still open: its key isn't needed) goes in a file of the
/// rescue system's that is bound over T/proc/swaps while COMMAND runs,
/// its line as the kernel's `swap_show` writes it: the path padded with
/// spaces to column 40 (at least one), then `partition` and tabs.  The
/// hook reads the device with `grep ^/dev/ /proc/swaps | sort -rnk3 |
/// head -n 1 | cut -d " " -f 1` (initramfs-tools' resume hook too), so a
/// tab right after the path would give it the whole line, no device.
/// Nothing is turned on or written on the target, and the hook sees what
/// it saw at the source's build: the mapping by its /dev path.  T/proc is
/// an rbind made rslave, so the rescue's own /proc/swaps is untouched.  No
/// such line (or no unmkinitramfs): COMMAND as it is, no mount.  The view
/// and the file go on every exit, a signal's too (an EXIT trap; HUP, INT
/// and TERM exit 129, 130 and 143, ignored while the bind is made and
/// while it is taken away, and caught again for the check after); a view
/// not taken away fails the step.  unmkinitramfs unpacks into the
/// target's /tmp (the rescue's /run may be too small for an image's
/// firmware); its dir goes on the chroot shell's every exit, and
/// T/tmp's atime and mtime, kept in a rescue-side file first, are put
/// back on every exit (not put back: the step fails).  After a COMMAND
/// that succeeded, a remade image set without a NAME's line is a
/// `warning:` (the restored system wouldn't unlock it, but boots).
pub(crate) const CRYPT_SWAPS_VIEW: &str = concat!(
    "set -f; t=$1; shift; n=; while [ $# -gt 0 ] && [ \"$1\" != -- ]; do n=\"$n $1\"; shift; done; [ $# -gt 1 ] || exit 2; shift; ",
    "v=$t/proc/swaps; f=; g=; k=; m=; h=; ",
    "a() { ",
    exit_on_signals!(),
    "}; ",
    "u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; umount \"$v\" || { echo \"$v: the view of the swaps not taken away\" >&2; return 1; }; }; ",
    "b() { [ -z \"$h\" ] || { h=; touch -r \"$m\" \"$t/tmp\" || { echo \"$t/tmp: its times not put back\" >&2; return 1; }; }; [ -z \"$m\" ] || rm -f \"$m\"; m=; }; ",
    "trap 'u; rm -f \"$f\"; b' EXIT; a; ",
    "if [ -d \"$t/tmp\" ] && [ ! -L \"$t/tmp\" ]; then m=$(mktemp) && touch -r \"$t/tmp\" \"$m\" && h=1 || exit; fi; ",
    "r() { chroot \"$t\" sh -c 'command -v unmkinitramfs >/dev/null || exit 0; d=; c() { [ -z \"$d\" ] || rm -rf \"$d\"; }; trap c EXIT; trap \"exit 1\" HUP INT TERM; ",
    "for i in /boot/initrd.img-*; do [ -f \"$i\" ] || continue; d=$(mktemp -d) || exit; ",
    "unmkinitramfs \"$i\" \"$d\" 2>/dev/null; cat \"$d/cryptroot/crypttab\" \"$d/main/cryptroot/crypttab\" 2>/dev/null; rm -rf \"$d\"; d=; done' | awk '$1 !~ /^#/ { print $1 }'; }; ",
    "o=$(r); for x in $n; do printf '%s\\n' \"$o\" | grep -qxF -e \"$x\" || continue; ",
    "if d=$(readlink -f \"/dev/mapper/$x\") && z=$(blockdev --getsize64 \"$d\"); then ",
    "if [ -z \"$f\" ]; then f=$(mktemp) && printf 'Filename\\t\\t\\t\\tType\\t\\tSize\\t\\tUsed\\t\\tPriority\\n' > \"$f\" || exit; fi; ",
    "z=$((z / 1024)); { printf '%-39s partition\\t%s\\t' \"$d\" \"$z\"; [ \"$z\" -ge 10000000 ] || printf '\\t'; printf '0\\t\\t-2\\n'; } >> \"$f\" || exit; k=\"$k $x\"; ",
    "echo \"$x: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows $d while the initramfs is remade\"; ",
    "else echo \"warning: $x: a restored initramfs unlocks it, but /dev/mapper/$x isn't open: the remade one won't\" >&2; fi; done; ",
    "if [ -n \"$f\" ]; then [ -f \"$v\" ] || { echo \"$v: not there (the target's /proc isn't mounted)\" >&2; exit 1; }; ",
    "trap '' HUP INT TERM; mount --bind \"$f\" \"$v\" && g=1 || exit; a; fi; ",
    "\"$@\"; s=$?; u || { [ \"$s\" -ne 0 ] || s=1; }; a; ",
    "if [ \"$s\" -eq 0 ] && [ -n \"$k\" ]; then o=$(r); for x in $k; do printf '%s\\n' \"$o\" | grep -qxF -e \"$x\" || ",
    "echo \"warning: $x: no remade initramfs's cryptroot/crypttab has its line, which the restored one had: the restored system won't unlock it at boot\" >&2; done; fi; ",
    "b || { [ \"$s\" -ne 0 ] || s=1; }; exit \"$s\""
);

/// BIOS grub-install onto a disk that may end in a NILFS2 partition: `sh -c
/// GRUB_BIOS_NILFS2 sh DISK COMMAND...` runs COMMAND with the disk's last
/// 4 KiB not looking like a NILFS2 superblock.  grub-bios-setup won't embed
/// core.img in a disk where it finds a filesystem besides the partition
/// table ("multiple partition labels", then "will not proceed with
/// blocklists"), and GRUB's NILFS2 driver finds one on the whole disk when
/// the last partition is NILFS2 and runs to the disk's end (an MBR disk's
/// last partition filled to it, as zorin18's /): with no superblock at the
/// disk's byte 1024, it takes the secondary one, at the device's last 4 KiB,
/// which is then the partition's own.  What it reads next is the
/// partition's blocks at the whole disk's offsets, and whether that makes a
/// directory GRUB can list is down to what the restore wrote, so
/// grub-install failed now and then (t2h-20261119T1959-f82c, zorin18: the
/// first 1 MiB a clean MBR, that superblock in the disk's last 4 KiB).  The
/// source's own grub-install is as lucky.  So the superblock's magic
/// (0x3434, at byte 6) is cleared through the whole disk while COMMAND
/// runs, then put back.  The mounted NILFS2 keeps its superblocks in
/// memory, magic and all, and writes them through the partition, the two
/// in turn: a commit (`sync`, or its periodic one once the last is 10 s
/// old) can write the secondary one back while COMMAND runs, and GRUB,
/// which flushes the whole disk's cache before it reads, sees it again
/// (holt:zorin18 on clementi, t2h-20261209T0427-7ba7: cleared, and refused
/// all the same).  So a `sync` goes first, leaving NILFS2 nothing to commit
/// for a while, and when COMMAND fails with the magic back on the disk, it
/// is cleared and COMMAND run again, three runs at most; a failed
/// grub-install that refused blocklists wrote nothing a later run doesn't
/// write again.  Each read of the magic drops the disk's cache first, so it
/// is the disk's and not the zeros the partition stage wrote there through
/// it (which, cached, hid the superblock from GRUB too, until the restore's
/// reads pushed them out), nor a copy older than what NILFS2 wrote since.
/// Each write of it does too: dd's 2 bytes are a read-modify-write of the
/// whole disk's cached block, and NILFS2 writes through the partition,
/// whose cache is another, so a block cached by the last read (the `sync`
/// that follows it commits a superblock) would put an older superblock
/// back over NILFS2's.  When NILFS2 put the magic back itself, its
/// superblock is left as it wrote it.
pub(crate) const GRUB_BIOS_NILFS2: &str = "d=$1; shift; n=$(blockdev --getsize64 \"$d\") || exit; o=$(( (n / 4096 - 1) * 4096 + 6 )); \
get() { blockdev --flushbufs \"$d\" && m=$(dd if=\"$d\" bs=1 skip=\"$o\" count=2 status=none | od -An -tx1 | tr -d ' \\n'); }; get || exit; [ \"$m\" = 3434 ] || exec \"$@\"; \
put() { blockdev --flushbufs \"$d\" && printf \"$1\" | dd of=\"$d\" bs=1 seek=\"$o\" count=2 conv=notrunc,fsync status=none; }; back() { get && [ \"$m\" = 3434 ] || put 44; }; \
echo \"$d: its last 4 KiB is a NILFS2 superblock (the last partition's, which ends at the disk's end): its magic cleared while GRUB looks at the whole disk\"; \
i=1; while :; do sync; put '\\000\\000' || exit; trap 'back; exit 1' HUP INT TERM; \"$@\"; r=$?; trap - HUP INT TERM; \
get || { put 44; exit 1; }; [ \"$m\" = 3434 ] || { put 44 || r=1; break; }; [ \"$r\" -ne 0 ] && [ \"$i\" -lt 3 ] || break; i=$((i + 1)); \
echo \"$d: GRUB exited $r with that superblock back on the disk (NILFS2 wrote it while GRUB ran): its magic cleared again, run $i of 3\"; done; exit \"$r\"";

/// Ubuntu's UEFI grub-install with the fallback path (EFI/BOOT) kept as it
/// is: `chroot T sh -c GRUB_KEEP_FALLBACK sh COMMAND...` runs COMMAND
/// (grub-install and its arguments) with --no-extra-removable after them
/// when its own --help lists that option, else as given.  In the chroot, and
/// COMMAND in the argv, so that the step is grub-install's as a bare `chroot
/// T grub-install ...` is (`jsonout::program_of`, exec.rs's
/// `writes_efi_vars`).
pub(crate) const GRUB_KEEP_FALLBACK: &str = "case \"$(\"$1\" --help 2>&1)\" in *--no-extra-removable*) set -- \"$@\" --no-extra-removable ;; esac; exec \"$@\"";

/// EFI/debian/grub.cfg of a shared ESP given the content of EFI/ID/grub.cfg,
/// which grub-install just wrote for MX or antiX, where the menu that it leads
/// to isn't restored (`Builder::gazelle_stub`; docs/design/mx.md).  Run as
/// `sh -c GRUB_DEBIAN_STUB sh ESP ID [UUID DEVICE]...`: the ESP here, their
/// directory, and each filesystem that load made with nothing in it, by its
/// UUID and its device here; so too each LUKS container that was closed when the
/// dump was made, but with `-` for its device: load makes nothing in it, so one
/// that has its header still is the old one, maybe with all that was in it (on
/// an LV, which comes back at the same extents on the source's own disk).
///
/// It goes by the restored file.  Only one with nothing but what grub-install
/// writes is understood: `cryptomount -u`, `search` by a UUID in the usual
/// form, `set prefix`, `configfile`.  It is replaced if none of its UUIDs is on
/// a disk of the machine now, those that load made empty aside.  Anything else
/// leaves it byte for byte, with a `warning:` where that is because it can't be
/// told: another file, a symbolic link, no blkid, or an array or volumes that
/// aren't all active and readable, by sysfs and by LVM's own word (an array can
/// be assembled and give nothing).  So too where the filesystem that load made
/// empty is on another disk as well: the source's old one, still attached.  A
/// LUKS container holds the file back only while it is closed; in an open one
/// blkid sees.  EFI/ID/grub.cfg must lead to a filesystem that blkid finds, or
/// blkid's word is worth nothing.
///
/// The new file is made in EFI/ID and renamed over the old one, so that a run
/// that is killed leaves the old one or the new one, never a part, and nothing
/// else in EFI/debian; run again, it comes to the same.
pub(crate) const GRUB_DEBIAN_STUB: &str = r#"e=$1/EFI id=$2; shift 2
f=$e/debian/grub.cfg own=EFI/$id/grub.cfg mine=$e/$id/grub.cfg; new=$mine.bko-new
left() {
  how=; [ ! -f "$mine" ] || how=". If it leads to no system that this machine keeps, run in the ESP's directory: cp $own EFI/debian/grub.cfg"
  echo "warning: EFI/debian/grub.cfg is left as restored: $1$how" >&2
  exit 0
}
ids() {
  tr -d '\r' <"$1" | awk '
    function id(u) {
      u = tolower(u)
      if (u ~ /^[0-9a-f]+-[0-9a-f]+-[0-9a-f]+-[0-9a-f]+-[0-9a-f]+$/ && length(u) == 36) return u
      bad = 1
    }
    function hex(u) {
      gsub(/-/, "", u)
      return id(substr(u, 1, 8) "-" substr(u, 9, 4) "-" substr(u, 13, 4) "-" substr(u, 17, 4) "-" substr(u, 21))
    }
    NF == 0 || /^[ \t]*#/ { next }
    $1 == "search.fs_uuid" && $3 == "root" { all = all " " id($2); n++; next }
    $1 == "search" && / --fs-uuid / && / --set=root / { all = all " " id($NF); n++; next }
    $1 == "cryptomount" && $2 == "-u" && NF == 3 { all = all " luks:" hex($3); next }
    $1 == "set" && $2 ~ /^prefix=/ || $1 == "insmod" && NF == 2 { next }
    $1 == "configfile" { menu = 1; next }
    { bad = 1 }
    END { if (bad || !n || !menu) exit 1; print substr(all, 2) }'
}
at() { blkid -c /dev/null -o device -t "UUID=$1"; }
made() {
  u=$1 w=$(readlink -f "$2"); shift 2
  while [ $# -ge 2 ]; do
    [ "$1" != "$u" ] || [ "$(readlink -f "$2")" != "$w" ] || return 0
    shift 2
  done
  return 1
}
live() {
  b=/sys/class/block/$1
  size=$(cat "$b/size" 2>/dev/null); [ "${size:-0}" -gt 0 ] || return 1
  case $1 in
    md*) state=$(cat "$b/md/array_state" 2>/dev/null)
      case $state in clean | active | active-idle | readonly | read-auto | write-pending) ;; *) return 1 ;; esac ;;
  esac
  [ "$(cat "$b/dm/suspended" 2>/dev/null)" != 1 ] || return 1
  dd if="/dev/$1" of=/dev/null bs=4096 count=1 2>/dev/null
}
opened() {
  h=$(readlink -f "$1"); h=$(ls -A "/sys/class/block/${h##*/}/holders" 2>/dev/null); [ -n "$h" ] || return 1
  for n in $h; do live "$n" || return 1; done
}
volumes() {
  g=$(pvs --devicesfile "" --noheadings -o vg_name "$1" 2>/dev/null | tr -d ' '); [ -n "$g" ] || return 1
  lvs --devicesfile "" --noheadings -o lv_name,lv_active "$g" 2>/dev/null | awk '$2 != "active" { bad = 1 } END { exit bad || !NR }'
}
if [ ! -e "$f" ] && [ ! -L "$f" ]; then echo "no EFI/debian/grub.cfg on the ESP, and none is made"; exit 0; fi
for x in "$e" "$e/debian" "$f" "$e/$id" "$mine"; do
  if [ -L "$x" ]; then left "$x is a symbolic link"; fi
done
[ -f "$f" ] || left "it is no ordinary file"
rm -f "$new"
if cmp -s "$mine" "$f"; then echo "EFI/debian/grub.cfg is the same as $own"; exit 0; fi
command -v blkid >/dev/null || left "blkid isn't installed here, to look for what it leads to"
to=$(ids "$f") || left "where it leads can't be told, as it isn't as grub-install writes it"
all=$to; empty=; to=$(echo "$all" | sed 's/luks://g')
for x in $to; do
  case " $* " in *" $x "*) empty=1 ;; esac
done
for y in $all; do
  x=${y#luks:} on=$(at "${y#luks:}")
  case $? in 0 | 2) ;; *) left "blkid can't say whether $x is on a disk here" ;; esac
  for d in $on; do
    if made "$x" "$d" "$@"; then continue; fi
    if [ "$x" != "$y" ] && opened "$d"; then continue; fi
    [ -z "$empty" ] || left "it leads to $x, which is on $d, and not only in what load made empty (is the source's old disk still attached, or is it an old container that the restore didn't clear?)"
    echo "EFI/debian/grub.cfg leads to $x, which is on $d: left as restored"
    exit 0
  done
done
[ -f "$mine" ] || left "it leads to $to, which isn't restored, but there is no $own to put there"
for x in $(ids "$mine" || echo none); do
  [ -n "$(at "${x#luks:}")" ] || left "blkid doesn't find the filesystem that $own leads to"
done
for y in $(blkid -c /dev/null -s TYPE | sed -n '/"zfs_member"/d; s/^\(.*\): TYPE="\([^"]*_member\)".*/\2:\1/p; s/^\(.*\): TYPE="bcache".*/bcache:\1/p'); do
  d=${y#*:}
  if opened "$d"; then
    if [ "${y%%:*}" != LVM2_member ] || volumes "$d"; then continue; fi
  fi
  left "it leads to $to, which may be in the volumes or the array on $d, which aren't all open"
done
if cp "$mine" "$new" && sync "$new" && cmp -s "$mine" "$new" && mv -f "$new" "$f"; then
  sync -f "$f" || sync
  echo "warning: EFI/debian/grub.cfg led to $to, which isn't restored: it now has the content of $own, and starts this system" >&2
else
  rm -f "$new"
  left "it couldn't be written"
fi"#;
