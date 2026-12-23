#!/bin/bash
# Install TUXEDO OS (TUXEDO-OS-202610191505.iso: Ubuntu 24.04 "noble" base,
# kernel 7.0.0-113038-tuxedo) on a real machine from another running Linux
# (the BackOtter rescue stick), the way its own installer does the encrypted
# install on a whole disk, for BackShot1 (docs/design/tuxedo.md).  That
# installer is not Calamares's partition module: the desktop's "Install"
# runs tux-install.sh, which (after "Yes" to the encrypted install, the disk
# picked, "Use whole disk", "Accept and continue" for ext4 and the
# passphrase twice) partitions with parted, makes LUKS and LVM with
# cryptsetup and lvm2, copies the running live system with rsync, then
# chroots into the copy and runs Calamares 3.3.14 there in OEM mode
# (/usr/share/tuxedo/calamares-oem: dont-chroot, no partition, mount or
# bootloader module), whose last module, fllcleanup, writes fstab and
# crypttab, the initramfs and GRUB (/usr/sbin/fllclean).  This script
# replays that sequence step by step from those scripts' text, with the live
# system's own tools: the ISO's squashfs under a tmpfs overlay, chrooted
# into, first brought to the state its boot leaves it in (the
# fll-live-initscripts and tuxedo-*-livesettings units), since the copy is
# of the running live system.  As root, on the rescue:
#
#   tuxedo-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       TUXEDO-OS-202610191505.iso, its signature already checked
#             (gpg, on the build hosts); its sha256 is checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volume's passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's two password dialogs and at each boot until
#             bs1-adopt)
#
# The disk, as tux-install.sh's prepare_disk_full makes it (GPT, parted's
# own alignment):
#   p1  1 MiB to 2049 MiB, GPT name BOOT, ext3 (mkfs.ext3 -L BOOT), /boot,
#       not encrypted
#   p2  2049 MiB to 2561 MiB, GPT name EFI, the ESP flag, FAT
#       (mkfs.vfat -n EFI), /boot/efi
#   p3  2561 MiB to the end, GPT name CRYPT: LUKS2 with cryptsetup 2.7.0's
#       defaults (luksFormat -q, no options), opened as crypt_dev_<p3's
#       name>, one LVM PV holding the volume group "system" with one logical
#       volume "root", all of it, ext4 (mkfs.ext4, mke2fs.conf's defaults), /
# fstab (fllclean's printf lines, by UUID): / ext4 defaults,noatime 0 1,
# /boot ext3 defaults,noatime 0 2, /boot/efi vfat umask=007 0 0; no header,
# no swap, no /tmp line.  crypttab: "crypt_dev_<p3>\t\tUUID=<LUKS
# UUID>\t\tnone    luks,discard", no header.  GRUB keeps the image's
# GRUB_CMDLINE_LINUX_DEFAULT="quiet splash" (initramfs-tools' cryptroot
# finds the volume from crypttab; no cryptdevice=); grub-install
# --boot-directory=/boot --efi-directory=/boot/efi (Ubuntu's: shim and
# signed GRUB in EFI/<id>, <id> from GRUB_DISTRIBUTOR "TUXEDO OS" in
# grub.d/90-tuxedo.cfg; the script reads it from the ESP after) and its
# NVRAM entry, and (Ubuntu 2.12's default) the fallback EFI/BOOT/BOOTX64.EFI
# (shim) with fbx64.efi and mmx64.efi; fllclean's second grub-install
# (--removable ... --b, cut short in the file) is run as it is and fails
# ("option '--b' is ambiguous"; the QEMU rehearsal's bootstrap.log).
# tuxedo-webfai-grub then adds EFI/BOOT/iPXE.efi and its NVRAM entry.
#
# A stock installer-made system: unlocked at boot by the typed passphrase
# (cryptroot asks through the image's Plymouth, a graphical box "Please
# unlock disk crypt_dev_<p3>", US layout; typing it blind works too), no key
# file, no BackShot1 hook (bs1-adopt's family D adds its keyscript
# afterwards, testvm/realworld/backshot1/bs1-luks).  What a person picks,
# besides the installer's defaults: the live system booted with "lang=en-us
# tz=Europe/Paris" added to the ISO's GRUB line (its menu has no language
# entry; without them the live system is German, Europe/Berlin, de
# keyboard), so en_US.utf8, the US keyboard and Europe/Paris, as the other
# bootstraps; the user "tester" (full name tester) on Calamares's users
# page, a random password in /root/tester-password (mode 600, printed
# nowhere); root's password stays locked (setRootPassword false: usermod -p
# '!' root); the session page left at its default, Plasma on Wayland.  Then,
# for BackShot1 only: openssh-server from the online archive (the image has
# avahi-daemon, not sshd), root by key only, the fixed host key, sshd and
# avahi enabled (HOSTNAME.local).  Needs the stick's wired network (the
# archive).  The passphrase is read only by cryptsetup, from KEYS_DIR on its
# stdin, as the installer's echo gives it (the passphrase and a newline):
# never printed, logged, copied or put on a command line, and checked to be
# in no file of the new system.  Prints BKO-TUXEDO-INSTALL-OK.
#
# Where this is not the installer: the disk is wiped first (the installer's
# whole-disk path only relabels it); the live system's boot is replayed in
# the chroot, not booted: its /proc/cmdline is a file (the ISO's GRUB line
# and the cheat codes above), its hwclock calls and its udevadm trigger are
# not run and setupcon --save is --save-only (they would set the rescue's
# own clock and console), set_hidpi reads the rescue's framebuffer, and the
# KDE session's own files (the session's writes in /home/tux, the journal,
# NetworkManager's state) are not there; the commands run with the live
# system's host name (TUXEDO-LIVE, in a UTS namespace) but not under its
# systemd, so maintainer scripts start and stop no service (policy-rc.d,
# both in the live root and in the target); Calamares's modules run through
# a stand-in for its Python API (libcalamares: dont-chroot, so each command
# runs directly in the target), and its three C++ modules (removeuser,
# machineid, users) as the commands they run; DEBIAN_FRONTEND=noninteractive
# in the target; os-prober is off while building (a grub.d drop-in, removed
# after), so the stick and the backup drive aren't listed in grub.cfg; the
# installer's logs (/var/log/tux-install-log's dialog-free lines, Calamares's
# session.log) are as noted where written; udevadm settle waits between the
# installer's disk commands.

set -euo pipefail
USAGE="usage: tuxedo-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA256=25d5db9daceea96d332fea826f166890615abfd5f93b943019330e911bd19f26
# The live root's installer scripts, as read for this replay.
TUX_INSTALL_SHA256=7a2cd1ce8c2bf3d92a3b71e973416029c47e66765990f73c16a5705b15729f3e
FLLCLEAN_SHA256=41521eaae09d316e8e0ade15962860db6e5b7fcb38b99c3344d3493d9e07c933
FLLREMOVEVIRT_SHA256=950eeacbd2be1130efe9d1776e47dec361a4ae67bcee0cf5bc68b4e5c37b3243
CALAMARES_WRAPPER_SHA256=494052d26f7d30547b3b91f0563e54f00ea5a455538da580370a756d25b45306
FLL_LOCALES_SHA256=614b610d52f5afeb88db955a9b51b567297c4ced32f7465a2a2ed9131e580e69
OEM_SETTINGS_SHA256=e4ece2a509294121a44063416759a52fefb2f3150e318c78e4f58ff26c7298e1
KVER=7.0.0-113038-tuxedo
# The installer's layout (prepare_disk_full; info_1's default file system).
VG=system
LV=root
FS=ext4
# The live system: its host name, and its kernel command line as the ISO's
# GRUB gives it (kernels.cfg's first entry) with the cheat codes a person
# adds for English, the US keyboard and Paris.
LIVE_HOST=TUXEDO-LIVE
LIVE_CMDLINE="BOOT_IMAGE=/boot/vmlinuz-$KVER boot=fll rootwait quiet splash loglevel=3 rd.loglevel=3 systemd.show_status=false modprobe.blacklist=nouveau,nvidiafb,nv lang=en-us tz=Europe/Paris"
# What a person picks in Calamares's pages (users, packagechooserq@session).
USERNAME=tester
SESSION=kwin-wayland
# calamares-oem's settings.conf: its exec sequence, and users.conf's groups.
EXEC_MODULES="fllexclusions fllfixetc fllfixhome removeuser machineid users displaymanager networkcfg hwclock services-systemd fllremovevirt packages session fllcleanup"
USER_GROUPS=adm,audio,bluetooth,cdrom,dip,kvm,lpadmin,netdev,plugdev,sudo,systemd-journal,vboxusers,video
W=/run/bko-tuxedo
umask 022    # the installer's: the files written below get its modes

die() { echo "tuxedo-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at the boot prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    [[ $(LC_ALL=C tr -d ' -~' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a character that isn't printable ASCII: it must be typeable at the boot prompt"
}

# tux_part DEVICE N: partition N of DEVICE (a name under /dev) as
# tux-install.sh names it: "p" between when the name has "nvm" in it.
tux_part() { if [[ $1 == *nvm* ]]; then echo "${1}p$2"; else echo "$1$2"; fi; }

# parted_args: prepare_disk_full's parted --script words (pnum 1, 2, 3).
parted_args() {
    printf '%s\n' mklabel gpt mkpart primary ext3 1MiB 2049MiB mkpart primary fat32 2049MiB 2561MiB \
        mkpart primary 2561MiB 100% name 1 BOOT name 2 EFI name 3 CRYPT set 2 esp on print quit
}

# rsync_args: rsync_task's words (bash's brace expansion of its --exclude).
rsync_args() {
    printf '%s\n' -aAXv / '--exclude=/dev/*' '--exclude=/proc/*' '--exclude=/sys/*' '--exclude=/tmp/*' \
        '--exclude=/run/*' '--exclude=/mnt/*' '--exclude=/media/*' --exclude=/lost+found --exclude=/boot/efi \
        --exclude=/fll /mnt
}

# fstab_text SYSID BOOTID EFIID FS: /etc/fstab as fllclean's printf lines
# write it (not btrfs).
fstab_text() {
    printf 'UUID=%s         /               %s            defaults,noatime        0  1\n' "$1" "$4"
    printf 'UUID=%s                /boot           ext3            defaults,noatime        0  2\n' "$2"
    printf 'UUID=%s                 /boot/efi       vfat            umask=007               0  0\n' "$3"
}

# crypttab_text CRYPTDEV LUKS_UUID: fllclean's /etc/crypttab.
crypttab_text() { printf 'crypt_dev_%s\t\tUUID=%s\t\tnone    luks,discard\n' "$1" "$2"; }

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# env_file_vars FILE: FILE's NAME=VALUE lines as systemd's EnvironmentFile=
# reads them (the quotes dropped, nothing expanded), one per line.
env_file_vars() {
    sed -n -e 's/^\([A-Za-z_][A-Za-z0-9_]*\)="\(.*\)"$/\1=\2/p' -e t -e 's/^\([A-Za-z_][A-Za-z0-9_]*\)=\([^"]*\)$/\1=\2/p' "$1"
}

# fll_locales_patch FILE: fll_locales with what would act on the running
# system (the rescue's) turned off: its two hwclock calls and its udevadm
# trigger made no-ops, setupcon --save made --save-only.  Fails unless each
# is there as often as in the image's file.
fll_locales_patch() {
    awk '
        /^[ \t]*\/sbin\/hwclock --rtc=\/dev\/rtc0 --(systz|hctosys)$/ { sub(/\/sbin\/hwclock/, ": &"); h++ }
        /^[ \t]*setupcon --save$/ { sub(/--save$/, "--save-only"); s++ }
        /^[ \t]*udevadm trigger --property-match=ID_INPUT_KEYBOARD=1$/ { sub(/udevadm/, ": &"); u++ }
        { print }
        END { if (h != 2 || s != 1 || u != 1) { printf "fll_locales: hwclock %d, setupcon %d, udevadm %d\n", h, s, u > "/dev/stderr"; exit 1 } }' "$1"
}

# cala_runner: a stand-in for Calamares 3.3's Python job runner and its
# libcalamares API, as this OEM configuration uses them (dont-chroot: true,
# so rootMountPoint is "/" and each target_env_call runs directly; the
# command's stdout and stderr merged, stdin closed).  Run in the target:
# python3 -I runmod.py MODULE STATE; STATE (JSON) holds the modules'
# configurations and the global storage, written back after.  A module's
# error return or exception stops the install, as in Calamares.
cala_runner() {
    cat <<'PY'
import json, os, subprocess, sys, types

name, state = sys.argv[1], sys.argv[2]
moddir = "/usr/lib/x86_64-linux-gnu/calamares/modules/" + name
with open(state) as f:
    st = json.load(f)
gsd = st["globalstorage"]
# The children get this environment, without Python's C-locale coercion.
env = {k: v for k, v in os.environ.items() if k != "LC_CTYPE"}


def log(level, msg):
    print("[%s] %s: %s" % (name, level, msg), flush=True)


def _argv(args):
    return [args] if isinstance(args, str) else [str(a) for a in args]


def _run(args, stdin=None, timeout=0):
    argv = _argv(args)
    log("run", " ".join(argv))
    try:
        p = subprocess.run(argv, input=stdin.encode() if stdin else None,
                           stdin=None if stdin else subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, env=env, timeout=timeout or None)
    except OSError as e:
        log("warning", "could not start: %s" % e)
        return -1, ""
    except subprocess.TimeoutExpired:
        log("warning", "timed out")
        return -4, ""
    out = p.stdout.decode("utf-8", "replace")
    sys.stdout.write(out)
    sys.stdout.flush()
    return p.returncode, out


def target_env_call(args, stdin=None, timeout=0):
    return _run(args, stdin, timeout)[0]


def check_target_env_call(args, stdin=None, timeout=0):
    rc, out = _run(args, stdin, timeout)
    if rc:
        raise subprocess.CalledProcessError(rc, _argv(args), out)
    return 0


def check_target_env_output(args, stdin=None, timeout=0):
    rc, out = _run(args, stdin, timeout)
    if rc:
        raise subprocess.CalledProcessError(rc, _argv(args), out)
    return out.rstrip("\n")


def target_env_process_output(args, callback=None, stdin=None, timeout=0):
    rc, out = _run(args, stdin, timeout)
    for line in out.splitlines():
        if callable(callback):
            callback(line)
        elif isinstance(callback, list):
            callback.append(line)
    if rc:
        raise subprocess.CalledProcessError(rc, _argv(args), out)
    return 0


def mount(device, mountpoint, fstype=None, options=None):
    argv = ["mount"] + (["-t", fstype] if fstype else []) + (["-o", options] if options else []) + [device, mountpoint]
    return target_env_call(argv)


class GlobalStorage:
    def value(self, k):
        return gsd.get(k)

    def contains(self, k):
        return k in gsd

    def insert(self, k, v):
        gsd[k] = v

    def remove(self, k):
        return gsd.pop(k, None) is not None

    def keys(self):
        return list(gsd)

    def count(self):
        return len(gsd)


utils = types.ModuleType("libcalamares.utils")
for f in (target_env_call, check_target_env_call, check_target_env_output, target_env_process_output, mount):
    setattr(utils, f.__name__, f)
utils.host_env_process_output = target_env_process_output
utils.debug = lambda m: log("debug", m)
utils.warning = lambda m: log("warning", m)
utils.error = lambda m: log("error", m)
utils.gettext_path = lambda: None
utils.gettext_languages = lambda: []
utils.obscure = lambda s: s
lib = types.ModuleType("libcalamares")
lib.utils = utils
lib.globalstorage = GlobalStorage()
lib.job = types.SimpleNamespace(configuration=st["config"].get(name, {}), pretty_name=name, module_name=name,
                                working_path=moddir, setprogress=lambda p: None)
sys.modules["libcalamares"] = lib
sys.modules["libcalamares.utils"] = utils

# PythonJob: the module's directory is the working directory and on sys.path.
sys.path.insert(0, moddir)
os.chdir(moddir)
main = os.path.join(moddir, "main.py")
ns = {"__name__": "__main__", "__file__": main}
with open(main) as f:
    exec(compile(f.read(), main, "exec"), ns)
r = ns["run"]()
with open(state, "w") as f:
    json.dump(st, f)
if r is not None:
    log("error", repr(r))
    sys.exit(1)
PY
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup cryptsetup dmsetup find realpath cmp od unshare awk; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true
# The rest in a UTS namespace with the live system's host name (LVM's
# creation_host, make-ssl-cert's snakeoil certificate); the rescue's own
# stays as it is.
if [[ ${BKO_TUXEDO_UTS:-} != 1 ]]; then
    exec env BKO_TUXEDO_UTS=1 unshare --uts -- bash "$0" "$@"
fi
echo "$LIVE_HOST" >/proc/sys/kernel/hostname

step "checking $(basename "$ISO")"
sum=$(sha256sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 (TUXEDO-OS-202610191505.iso)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
BOOTP=$(part 1) EFIP=$(part 2) CRYPTP=$(part 3)
# The installer's names for them (its /root/disk, boot, efi and crypt files,
# and the LUKS mapping's name), which must be those partitions.
DEV=${DISK#/dev/}
for n in 1 2 3; do
    [[ /dev/$(tux_part "$DEV" $n) == "$(part $n)" ]] || die "the installer would name $DISK's partition $n $(tux_part "$DEV" $n), not $(part $n)"
done
CRYPTN=$(tux_part "$DEV" 3)
MAP=crypt_dev_$CRYPTN

# --- The live system: the ISO's squashfs under a tmpfs, chrooted into -----------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted at the live root's /mnt, as the
# installer's.
OPEN=""
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
stop_chroot_procs() {
    local pids
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroots"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
}
teardown() {
    findmnt -rn "$W" >/dev/null || return 0
    stop_chroot_procs
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    set +e
    teardown
    if [[ -n $OPEN ]]; then
        [[ ! -e /dev/mapper/$VG-$LV ]] || dmsetup remove "$VG-$LV"
        [[ ! -e /dev/mapper/$MAP ]] || cryptsetup close "$MAP"
    fi
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "tuxedo-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=3G,mode=0700 bko-tuxedo "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/tuxedo/tuxedo.amd64
[[ -f $SQFS && -f $W/iso/boot/vmlinuz-$KVER ]] || die "$ISO has no tuxedo/tuxedo.amd64 or boot/vmlinuz-$KVER"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
L=$W/live
mount -t overlay overlay -o "lowerdir=$W/lower,upperdir=$W/upper,workdir=$W/work" "$L"
if ! grep -qx 'ID=tuxedo' "$L/usr/lib/os-release" || ! grep -qx 'VERSION_CODENAME=noble' "$L/usr/lib/os-release"; then
    die "the ISO's live root isn't TUXEDO OS on noble"
fi
for pin in "usr/bin/tux-install.sh $TUX_INSTALL_SHA256" "usr/sbin/fllclean $FLLCLEAN_SHA256" \
    "usr/sbin/fllremovevirt $FLLREMOVEVIRT_SHA256" "usr/bin/calamares $CALAMARES_WRAPPER_SHA256" \
    "usr/share/fll-live-initscripts/fll_locales $FLL_LOCALES_SHA256" \
    "usr/share/tuxedo/calamares-oem/settings.conf $OEM_SETTINGS_SHA256"; do
    [[ $(sha256sum "$L/${pin% *}" 2>/dev/null | awk '{ print $1 }') == "${pin#* }" ]] ||
        die "the live root's /${pin% *} isn't the one this script replays"
done
# shellcheck disable=SC1091
echo "image: $(. "$L/usr/lib/os-release" && echo "$PRETTY_NAME $VERSION"), $(basename "$ISO")"
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# The live medium at FLL_MOUNTPOINT (/etc/default/distro: the live scripts
# take the system for a live one when it is there); the kernel command line.
mkdir -p "$L/fll/tuxedo"; mount --bind "$W/iso" "$L/fll/tuxedo"
printf '%s\n' "$LIVE_CMDLINE" >"$W/cmdline"
mount --bind "$W/cmdline" "$L/proc/cmdline"
# The live session's resolver (/etc/resolv.conf links to systemd-resolved's
# stub): a copy of the stick's.
mkdir -p "$L/run/systemd/resolve"
cp -L /etc/resolv.conf "$L/run/systemd/resolve/stub-resolv.conf"
cp -L /etc/resolv.conf "$L/run/systemd/resolve/resolv.conf"
# Files written below from outside the chroots: none may be a link out of
# it (an absolute link would land on the stick's own file).
for f in usr/sbin/policy-rc.d var/log/tux-install-log root/disk root/boot root/efi root/crypt; do
    [[ ! -L $L/$f || $(readlink "$L/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$L/$f")"
done
# tux-install.sh runs under sudo -H with LANG=C (its English branch).
live() { chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LANG=C "$@"; }
for t in parted cryptsetup pvcreate vgcreate lvcreate vgchange vgs mkfs.ext4 mkfs.ext3 mkfs.vfat rsync lsblk lspci dash python3; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
if live lspci 2>/dev/null | grep -Ei 'vga|display|3d' | grep -qi nvidia; then
    die "this machine has an NVIDIA GPU: the live system would set up NVIDIA's driver (fll_locales' nvidia_switch, fllremovevirt's), which this script doesn't replay"
fi

# --- The live system's boot -----------------------------------------------------------
# Its units in an order systemd may take: fll-cmdline, fll-snakeoil-cert,
# fll-adduser, fll-locales, tuxedo-common-livesettings, fll-xdm,
# tuxedo-kde-livesettings, each as its unit runs it (EnvironmentFile=
# /etc/default/distro where the unit has it; stdin /dev/null); a failure is
# logged and the boot goes on, as systemd's.
step "the live system's boot, with \"${LIVE_CMDLINE##*nv }\" on its command line"
printf '#!/bin/sh\nexit 101\n' >"$L/usr/sbin/policy-rc.d"
chmod 755 "$L/usr/sbin/policy-rc.d"
mapfile -t distro_env < <(env_file_vars "$L/etc/default/distro")
boot_unit() {
    local rc=0
    chroot "$L" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin "$@" </dev/null || rc=$?
    [[ $rc -eq 0 ]] || echo "  (exit $rc: ${*: -2})"
}
live test -d /fll/tuxedo || die "fll-live: no FLL_MOUNTPOINT"
boot_unit "${distro_env[@]}" /usr/share/fll-live-initscripts/fll_live_cmdline
boot_unit DEBIAN_FRONTEND=noninteractive /usr/sbin/make-ssl-cert generate-default-snakeoil --force-overwrite
boot_unit "${distro_env[@]}" /usr/share/fll-live-initscripts/fll_live_adduser
fll_locales_patch "$L/usr/share/fll-live-initscripts/fll_locales" >"$L/tmp/bko-fll_locales"
chmod 755 "$L/tmp/bko-fll_locales"
boot_unit /tmp/bko-fll_locales start
rm -f "$L/tmp/bko-fll_locales"
boot_unit /usr/share/tuxedo-common-livesettings/common-cheatcodes start
boot_unit "${distro_env[@]}" /usr/share/fll-live-initscripts/fll_xdm
boot_unit /usr/share/tuxedo-kde-settings/kde-cheatcodes start
rm -f "$L/usr/sbin/policy-rc.d"
grep -qx 'LANG=en_US.utf8' "$L/etc/default/locale" 2>/dev/null || die "fll_locales left /etc/default/locale without LANG=en_US.utf8"
[[ $(readlink "$L/etc/localtime") == /usr/share/zoneinfo/Europe/Paris ]] || die "fll_locales left /etc/localtime at $(readlink "$L/etc/localtime")"
grep -qx 'XKBLAYOUT="us"' "$L/etc/default/keyboard" || die "fll_locales left /etc/default/keyboard without the US layout"
! live sh -c 'dpkg -l | grep -q nvidia-kernel' || die "nvidia-kernel is still installed: fllremovevirt would set up NVIDIA's driver"
echo "live: $(grep -h '^LANG=' "$L/etc/default/locale"), $(cat "$L/etc/timezone"), $(grep -h '^XKB\(LAYOUT\|OPTIONS\)=' "$L/etc/default/keyboard" | paste -sd ' ' -)"

# --- tux-install.sh: check_crypt ... prepare_disk_full --------------------------------
LOG=$L/var/log/tux-install-log
rm -f "$LOG"
rm -f "$L/root/crypt" "$L/root/boot" "$L/root/efi" "$L/root/disk"
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "lvm" { print $1 }' | sort -u); do dmsetup remove "${m##*/}"; done
for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle
# vgcreate needs the name free.
! live vgs "$VG" >/dev/null 2>&1 || die "this machine has a volume group named $VG already: the installer's vgcreate would fail"
# The log's lines before the passphrase dialog, as the functions print them
# to it (check_crypt's "crypt", find_device's list of disks of 16 GB or
# less, check_free on a disk without a partition table).
size=$(( $(blockdev --getsize64 "$DISK") / 1024 / 1024 ))
(( size >= 16000 )) || die "$DISK has $size MiB: the installer wants 16000 at least"
{
    echo crypt
    live lsblk -ldb -o NAME,SIZE | awk '$2 <= 16000000000 {print $1}'
    echo "INFO: Keine Partitionstabelle gefunden – gesamte Platte frei (${size} MiB)."
    echo "$size"
    echo "Genug Platz"
} >>"$LOG"
echo "$DEV" >"$L/root/disk"

step "prepare_disk_full: parted, LUKS2 (cryptsetup's defaults), LVM $VG/$LV, mkfs.$FS, mkfs.ext3, mkfs.vfat"
mapfile -t pargs < <(parted_args)
settle_parts() {
    local _
    udevadm settle
    for _ in $(seq 20); do [[ -b $BOOTP && -b $EFIP && -b $CRYPTP ]] && return 0; sleep 1; udevadm settle; done
    die "no $BOOTP, $EFIP and $CRYPTP after parted"
}
OPEN=1
{
    live parted --script "$DISK" "${pargs[@]}"
    settle_parts
    # echo "$lukspw" | cryptsetup ...: the passphrase and a newline on stdin.
    { cat "$KEY"; echo; } | live cryptsetup -q luksFormat "$CRYPTP"
    { cat "$KEY"; echo; } | live cryptsetup -q luksOpen "$CRYPTP" "$MAP"
    udevadm settle
    live pvcreate "/dev/mapper/$MAP"
    live vgcreate "$VG" "/dev/mapper/$MAP"
    live lvcreate -n "$LV" -l 100%FREE "$VG"
    tux_part "$DEV" 1 >"$L/root/boot"
    tux_part "$DEV" 2 >"$L/root/efi"
    echo "$CRYPTN" >"$L/root/crypt"
    udevadm settle
    [[ -e /dev/$VG/$LV ]] || die "no /dev/$VG/$LV after lvcreate (the rescue's udev has no LVM rules?)"
    live "mkfs.$FS" "/dev/$VG/$LV"
    live mkfs.ext3 "$BOOTP" -L BOOT <<<y
    live mkfs.vfat "$EFIP" -n EFI
} | tee -a "$LOG"
udevadm settle
LUKS_UUID=$(live cryptsetup luksUUID "$CRYPTP")
[[ $LUKS_UUID =~ ^[0-9a-f-]{36}$ ]] || die "$CRYPTP's LUKS UUID is \"$LUKS_UUID\""
live cryptsetup luksDump "$CRYPTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash):' | sort -u || true

# --- prepare_target, check_mounts, rsync_task ------------------------------------------
T=$L/mnt
step "prepare_target: /dev/$VG/$LV at /mnt, $BOOTP at /mnt/boot"
mount -t "$FS" "/dev/$VG/$LV" "$T"
mkdir -p "$T/boot"
mount "$BOOTP" "$T/boot"
findmnt -rno SOURCE "$T" | grep -q "$VG-$LV" || die "check_mounts: system-root isn't mounted"
step "rsync_task: the running live system to /mnt"
mapfile -t rargs < <(rsync_args)
t0=$(date +%s)
set +e
live rsync "${rargs[@]}" >/dev/null
rc=$?
set -e
# Under set -e and pipefail, any rsync failure ends tux-install.sh.
[[ $rc -eq 0 ]] || die "rsync failed with $rc: tux-install.sh stops there too"
echo "copy took $(( $(date +%s) - t0 )) s, $(du -sh -x "$T" | cut -f1) in /"

# --- calamares_task -------------------------------------------------------------------
step "calamares_task: the ESP at /mnt/boot/efi, the binds, Calamares (calamares-oem) in the copy"
mkdir -p "$T/boot/efi"
mount "$EFIP" "$T/boot/efi"
for d in /dev /dev/pts /proc /sys /sys/firmware/efi/efivars /run; do mount -B "$L$d" "$T$d"; done
# Separate mounts here that the live system's /run and /proc have in them:
# udev's database (lsblk's UUIDs for fllclean) and the command line.
if [[ -d $L/run/udev ]]; then mkdir -p "$T/run/udev"; mount --bind "$L/run/udev" "$T/run/udev"; fi
mount --bind "$W/cmdline" "$T/proc/cmdline"
for f in etc/default/grub.d/zz-bko-build-no-os-prober.cfg usr/sbin/policy-rc.d root/tester-password etc/sudoers.d/10-installer \
    etc/hostname etc/hosts root/.cache/calamares/session.log; do
    [[ ! -L $T/$f || $(readlink "$T/$f") != /* ]] || die "the image's /$f is a link to $(readlink "$T/$f")"
done
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin \
    HOME=/root LANG=C DEBIAN_FRONTEND=noninteractive "$@"; }
kvers=("$T"/usr/lib/modules/*/)
[[ ${#kvers[@]} -eq 1 && $(basename "${kvers[0]}") == "$KVER" ]] || die "the copy's /usr/lib/modules isn't $KVER alone"
# No os-prober while building (update-grub, in fllclean and in the packages'
# scripts, would list the stick and the backup drive); after 90-tuxedo.cfg,
# which turns it on; gone again below.
no_prober=$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg
[[ -f $T/etc/default/grub.d/90-tuxedo.cfg ]] || die "the copy has no /etc/default/grub.d/90-tuxedo.cfg"
echo 'GRUB_DISABLE_OS_PROBER=true' >"$no_prober"
printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"
chmod 755 "$T/usr/sbin/policy-rc.d"
in_root rm -r /etc/calamares
in_root ln -s /usr/share/tuxedo/calamares-oem /etc/calamares
# /usr/bin/calamares, the wrapper: its cp finds no .orig on this ISO (so the
# packages module is the image's).
in_root cp -af /usr/share/tuxedo/conf/pkgs-main.py.orig /lib/x86_64-linux-gnu/calamares/modules/packages/main.py 2>/dev/null ||
    echo "the wrapper's cp: no pkgs-main.py.orig (as on the ISO)"
# Calamares's own log (sudo -H: root's home); a note stands in for it.
install -d -m 700 "$T/root/.cache" "$T/root/.cache/calamares"
echo "tuxedo-bootstrap.sh (BackOtter) installed this system from the rescue stick" >"$T/root/.cache/calamares/session.log"
# The modules' configurations (read at start-up, as Calamares does, while
# python3-yaml is there) and the global storage the show pages leave.
install -d -m 700 "$T/run/bko-cala"
cala_runner >"$T/run/bko-cala/runmod.py"
in_root python3 -I - "$EXEC_MODULES" "$HOST" "$USERNAME" "$SESSION" "$USER_GROUPS" >"$T/run/bko-cala/state.json" <<'PY'
import json, os, sys, yaml
names, host, user, session, groups = sys.argv[1].split(), sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5]
s = yaml.safe_load(open("/etc/calamares/settings.conf"))
seq = [m for st in s["sequence"] for k, v in st.items() if k == "exec" for m in v]
if seq != names or s.get("dont-chroot") is not True:
    sys.exit("settings.conf: exec %s, dont-chroot %s" % (seq, s.get("dont-chroot")))
conf = {}
for n in names:
    p = "/etc/calamares/modules/%s.conf" % n
    if os.path.exists(p):
        conf[n] = yaml.safe_load(open(p)) or {}
u = conf.get("users", {})
if (",".join(u.get("defaultGroups", [])) != groups or u.get("setRootPassword") is not False
        or u.get("doAutologin") is not False or u.get("sudoersGroup") != "sudo"
        or conf.get("removeuser", {}).get("username") != "tux"):
    sys.exit("users.conf or removeuser.conf isn't the one this script replays")
gs = {"rootMountPoint": "/", "username": user, "fullname": user, "hostname": host,
      "packagechooser_session": session, "hasInternet": True}
json.dump({"config": conf, "globalstorage": gs}, sys.stdout)
PY
cala() {
    step "module $1"
    in_root python3 -I /run/bko-cala/runmod.py "$1" /run/bko-cala/state.json </dev/null ||
        die "the module $1 failed: Calamares stops the install there"
}

for m in fllexclusions fllfixetc fllfixhome; do cala $m; done
# removeuser: userdel -f -r on the conf's user; a failure only warns.
step "module removeuser"
in_root userdel -f -r tux || echo "  userdel: exit $? (the module warns and goes on)"
# machineid: systemd and dbus, the dbus id a link to systemd's.
step "module machineid"
rm -f "$T/etc/machine-id" "$T/var/lib/dbus/machine-id"
in_root systemd-machine-id-setup >/dev/null
in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id
[[ -s $T/etc/machine-id ]] || die "systemd-machine-id-setup made no /etc/machine-id"
# users: its jobs in Config::createJobs's order: sudoers, the groups
# (groupadd for each missing one), useradd (fllfixhome's /home/tester is
# there: no skeleton), usermod -aG, chown -R, the password (usermod -p with
# a SHA-512 crypt), root's ("!": setRootPassword false), the host name.
step "module users: $USERNAME, host name $HOST"
printf '%%sudo ALL=(ALL) ALL\n' >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
for g in ${USER_GROUPS//,/ }; do
    in_root getent group "$g" >/dev/null || in_root groupadd "$g"
done
in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$USER_GROUPS" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
umask 077
pw=$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | cut -c 1-20)
printf '%s\n' "$pw" >"$T/root/tester-password"
umask 022
chmod 600 "$T/root/tester-password"
printf '%s:%s\n' "$USERNAME" "$pw" | in_root chpasswd -c SHA512
unset pw
in_root usermod -p '!' root
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"
for m in displaymanager networkcfg hwclock services-systemd fllremovevirt packages session fllcleanup; do cala $m; done
# The wrapper after Calamares: its lvm2 package went with fllclean's rm.
in_root sh -c 'dpkg -i /usr/share/tuxedo/packages/lvm2*.deb' >/dev/null 2>&1 ||
    echo "the wrapper's dpkg -i lvm2*.deb: nothing there (fllclean removed /usr/share/tuxedo/packages)"
in_root pvscan --cache -aay

# --- What the installer made ------------------------------------------------------------
step "checks"
SYS_UUID=$(blkid -s UUID -o value "/dev/mapper/$VG-$LV") BOOT_UUID=$(blkid -s UUID -o value "$BOOTP") EFI_UUID=$(blkid -s UUID -o value "$EFIP")
[[ -n $SYS_UUID && -n $BOOT_UUID && -n $EFI_UUID ]] || die "no UUID for /dev/mapper/$VG-$LV, $BOOTP or $EFIP"
fstab_text "$SYS_UUID" "$BOOT_UUID" "$EFI_UUID" "$FS" >"$W/fstab"
crypttab_text "$CRYPTN" "$LUKS_UUID" >"$W/crypttab"
cmp -s "$W/fstab" "$T/etc/fstab" || { cat -A "$T/etc/fstab" >&2; die "fllclean's /etc/fstab isn't the one expected"; }
cmp -s "$W/crypttab" "$T/etc/crypttab" || { cat -A "$T/etc/crypttab" >&2; die "fllclean's /etc/crypttab isn't the one expected"; }
[[ -s $T/boot/initrd.img-$KVER && -s $T/boot/vmlinuz-$KVER ]] || die "no /boot/initrd.img-$KVER or vmlinuz-$KVER"
initrd_list=$(in_root lsinitramfs "/boot/initrd.img-$KVER")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't unlock the root"
grep -qE '^(\./)?(usr/)?s?bin/lvm$' <<<"$initrd_list" || die "the initramfs has no lvm: it couldn't find the root"
grep -q '^[[:space:]]*linux[[:space:]].*/vmlinuz-' "$T/boot/grub/grub.cfg" || die "/boot/grub/grub.cfg boots no kernel"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$T/boot/grub/grub.cfg" ||
    die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
# grub-install's directory: the one holding shim, outside EFI/BOOT.
efi=$T/boot/efi
mapfile -t shims < <(find "$efi" -mindepth 3 -maxdepth 3 -iname shimx64.efi ! -ipath "$efi/efi/boot/*" | sort)
[[ ${#shims[@]} -eq 1 ]] || die "the ESP has ${#shims[@]} shimx64.efi outside EFI/BOOT: ${shims[*]}"
efi_dir=$(dirname "${shims[0]}")
EFI_ID=$(basename "$efi_dir")
[[ -s $efi_dir/grubx64.efi ]] || die "grub-install put no grubx64.efi beside ${shims[0]#"$T"}"
partuuid=$(blkid -s PARTUUID -o value "$EFIP")
in_root efibootmgr -v | grep -iF "\\EFI\\$EFI_ID\\shimx64.efi" | grep -qi "$partuuid" ||
    die "grub-install made no NVRAM entry for EFI/$EFI_ID/shimx64.efi on $EFIP ($partuuid)"
echo "efi-id: $EFI_ID"

# --- BackShot1's SSH ---------------------------------------------------------------------
step "SSH for BackShot1: openssh-server, root by key only, the fixed host key"
extra=()
for p in openssh-server avahi-daemon; do
    # shellcheck disable=SC2016  # dpkg-query's format
    [[ $(in_root dpkg-query -W -f '${db:Status-Status}' "$p" 2>/dev/null) == installed ]] || extra+=("$p")
done
if [[ ${#extra[@]} -gt 0 ]]; then
    echo "installing ${extra[*]}"
    in_root apt-get update >/dev/null
    in_root apt-get -y -q install "${extra[@]}" >/dev/null
fi
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (tuxedo-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root ssh-keygen -A >/dev/null
in_root systemctl enable ssh >/dev/null 2>&1 || true
in_root systemctl enable avahi-daemon >/dev/null 2>&1 || true

step "tidying the build's own files"
rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"
rm -f "$T"/var/cache/apt/archives/*.deb
[[ -L $T/etc/resolv.conf && $(readlink "$T/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] ||
    die "/etc/resolv.conf isn't the image's link to ../run/systemd/resolve/stub-resolv.conf"
if ! cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||
    ! cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"; then
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
fi
# The passphrase in no file of the new system's /etc, /root, /boot or
# /var/log (read by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" "$T/var/log" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL,PARTTYPE "$DISK"
live cryptsetup luksDump "$CRYPTP" | grep -E '^(Version|UUID):|^\s+(cipher|PBKDF|Hash|Key):' | sort -u
live lvs -o vg_name,lv_name,lv_size,devices "$VG"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
cat -A "$T/etc/fstab" "$T/etc/crypttab"
grep -hE '^GRUB_(DISTRIBUTOR|CMDLINE_LINUX_DEFAULT|CMDLINE_LINUX|DISABLE_OS_PROBER|THEME)=' "$T"/etc/default/grub "$T"/etc/default/grub.d/*.cfg || true
grep -m 2 -E '^\s*(linux|initrd)\s' "$T/boot/grub/grub.cfg"
find "$T/boot/efi" -type f | sed "s|^$T||" | sort
in_root efibootmgr -v | grep -Ev '^ +(dp|data):' || true
# shellcheck disable=SC2016  # dpkg-query's format
echo "installer packages left: $(in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' 2>/dev/null |
    awk '$1 == "installed" && $2 ~ /calamares|^fll-|-livesettings$|^virt-what$|^setpassword$|^tuxedo-repair$/ { print $2 }' | paste -sd ' ' -)"
echo "sddm: $(grep -h '^Session=' "$T/etc/sddm.conf" 2>/dev/null | paste -sd ' ' -); state.conf $([[ -e $T/var/lib/sddm/state.conf ]] && echo there || echo gone)"
echo "sudoers.d: $(find "$T/etc/sudoers.d" -mindepth 1 -maxdepth 1 -printf '%f\n' | sort | paste -sd ' ' -)"
echo "default target: $(in_root systemctl get-default 2>&1 || true)"
for u in ssh avahi-daemon NetworkManager sddm; do echo "$u: $(in_root systemctl is-enabled "$u" 2>&1 || true)"; done
in_root id "$USERNAME"
in_root passwd -S root || true
ls -l "$T/root/tester-password"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/boot" "$T/boot/efi"

# --- finished_task, as its "No": umount -R /mnt, vgchange -a n, luksClose -----------------
step "unmounting"
sync
stop_chroot_procs
umount -R "$T"
live vgchange -a n "$VG"
live cryptsetup luksClose "$MAP"
OPEN=""
trap - EXIT
teardown
rmdir "$W"
sync
echo BKO-TUXEDO-INSTALL-OK
