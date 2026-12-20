#!/bin/bash
# Install deepin 25.3.0 (community, immutable "deepin-immutable") on a real
# machine from another running Linux (the BackOtter rescue stick), with
# deepin's own installer backend in a chroot of the ISO's live root:
# deepin-installer-config, deepin-installer-parted and the installer's hook
# jobs (/usr/share/deepin-installer/tools/hooks), run in the order the GUI's
# HooksManager runs them.  Groundwork for BackShot1 on the A100;
# docs/design/deepin.md has the research.  Rehearsed to a PASS by
# deepin-bootstrap-qemu.sh (run 6, b6d24066, 2026-12-13), started under umask
# 077.  On real hardware, x13: the first install (2026-12-13), from a caller
# with umask 077, was unusable, which is why the caller's umask and environment
# are no longer used (below); reinstalled the same day with b6d24066, and both
# typed boots on 2026-12-14 were good (the second: systemd "running", no failed
# unit).
# As root, on the rescue:
#
#   deepin-bootstrap.sh [--luks] SERIAL ISO KEYS_DIR [HOSTNAME [TIMEZONE]]
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL)
#   ISO       deepin-desktop-community-25.3.0-amd64.iso (its SHA-256 is
#             checked against the one pinned here, from SHA256SUMS beside it
#             on cdimage.deepin.com; deepin publishes no signature there), on
#             a disk that isn't SERIAL
#   KEYS_DIR  authorized_keys (root's login) and ssh_host_ed25519_key{,.pub}
#             (the fixed host key), BackShot1's keys/ on the backup drive; the
#             desktop user's password is kept there too, in deepin-password
#             (made on the first run, 0600)
#   HOSTNAME  default a100: on another testbed give its name (x13), which
#             BackShot1 then looks for; TIMEZONE default Europe/Paris
#   --luks    the installer's "full disk encryption" (DI_PARTITION_TYPE 2),
#             its passphrase KEYS_DIR/disk-passphrase's bytes (printf '%s', no
#             final newline; printable ASCII without ', below)
#
# What the installer makes (docs/design/deepin.md, "The layout"): GPT; p1
# vfat "EFI" 300 MiB at /boot/efi; p2 ext4 "Boot" 4096 MiB at /boot; then
# SWAP (MemTotal MiB + sqrt(MemTotal MiB x 1024), at most 16 GiB), Roota
# (ext4, 23552 MiB, the physical root: /ostree/repo and the base deployment)
# and _dde_data (ext4, the rest, /persistent: the extension layer, the
# overlay upper dirs of /usr, /etc and /opt, /var, /home, /root).  Without
# --luks those three are partitions p3-p5.  With --luks they are LVs (in that
# order) of one VG "vg<seconds>" on one PV, p3 "System", a LUKS2 volume
# (cryptsetup's defaults but --pbkdf pbkdf2 --pbkdf-memory 512000 --key-size
# 256, so aes-xts-plain64 with two 128-bit keys; LUKS label System; a token 0
# "usec-full-crypt" naming keyslot 0) opened as luks_crypt0; /etc/crypttab
# "luks_crypt0 UUID=... none luks,initramfs,keyscript=/lib/usec-crypt-kit/
# usec-askpass" (deepin's own askpass, which asks through Plymouth at boot).
# GRUB with shim in EFI/deepin, the NVRAM entry "deepin"
# (\EFI\deepin\shimx64.efi), shim also as EFI/boot/bootx64.efi; grub.cfg
# written by deepin-immutable-ctl admin deploy, with root=UUID= (Roota);
# _dde_data's UUID is in the initrd, not on the command line (from
# /usr/share/initramfs-tools/conf.d/persistent_uuid.conf); the 6.18 kernel
# (the ISO's default "Install Deepin 25 with kernel 6.18" entry: its oem hook
# 04_set_kernel purges the 6.6 one); the desktop user bko.  Then only: root's authorized_keys (in
# /persistent/root, where fstab binds /root from; root's password stays
# locked), the fixed host key, openssh-server (deepin's desktop has none: its
# debs go in through the installer's own oem/deb mechanism, below), ssh
# enabled, avahi-daemon enabled if it isn't.  No secret reaches the
# installed system's files or its ostree repos: the installer copies its whole
# config into the target (before_chroot/15) and commits the target into
# ostree (the ostree step's deploy and "First backup" snapshot) before its
# own clean_password (user_config/14), so the LUKS passphrase is cleared from
# the config right after deepin-installer-parted used it (the job
# before_chroot/02_zz_bko_scrub), and the user's password enters the target's
# config only in user_config (the job user_config/01_bko_password, from a
# file in the run's /run), after the ostree step; a grep checks both.
#
# Where this stands in for deepin's GUI (docs/design/deepin.md, "What the
# bootstrap does"): the GUI's unattended mode (DI_INSTALL_MODE
# auto-no-first-boot) computes the partition plan (PartitionAutoManager) and
# writes it to /etc/deepin-installer/partition_policy.json, which the hook
# 02_parted_manager hands to deepin-installer-parted; partition_policy below
# writes that file by the same rules.  Settings the GUI's pages would set are
# set with installer_set (installer_settings).  Departures, each for the
# machine's sake, not the result's: DI_USE_RTC_TIME_CONFIG false (true shifts
# the rescue's clock by -8 h and back, runs hwclock --hctosys on it and keeps
# the RTC in local time), DI_IS_SAVE_AUTHORIZED_DATA_CONFIG false (UOS
# licence data stashed in sectors 64-2047 of the disk), and
# DI_PASSWORD_ENCRYPTION_CONFIG false (the user's password is given plain,
# not encrypted by the GUI).  Three jobs of this run's own join the
# installer's hooks (written after init_workspace; the installed system keeps
# copies of the installer's tools, these three with them, no secret in them):
# before_chroot/02_zz_bko_scrub and user_config/01_bko_password (above), and
# before_chroot/14_zz_bko_target, which binds the chroot's fake /proc/cmdline
# (the ISO's 6.18 install entry's, not the rescue's) over the target's fresh
# /proc/cmdline, for in_chroot/04_setup_bootloader's nomodeset test, and
# writes /etc/default/grub.d/99-bko-no-os-prober.cfg (GRUB_DISABLE_OS_PROBER
# =true) into the target, so the grub.cfg deepin-immutable-ctl writes names
# no OS os-prober finds on the rescue stick or the backup drive; it is
# removed after the hooks (the "First backup" snapshot keeps it).  One place
# the fake command line can't reach: the ostree step's delete_boot_1 mounts
# /target and a fresh /proc again before "deepin-immutable-ctl admin undeploy
# 1", which reads the rescue's own; the installed /etc/default/grub is
# checked for nomodeset.
#
# The installer's own side effects on the machine that runs it, which this
# can't avoid (they are in its hook functions): deleting the NVRAM's dump-* variables before grub-install, and
# the LUKS passphrase on a "bash -c" command line while
# deepin-installer-parted formats and opens the volume (echo '...' |
# cryptsetup).  Two it would have, which this prevents: setup_swap (after a
# swapoff -a) turns on every swap partition of every disk, and genfstab
# writes them into the installed fstab; and where no swap is on (--luks:
# setup_swap leaves LVs alone), generate_fstab writes the first swap lsblk
# shows, of any kind.  So a swap on any disk but SERIAL's stops this before
# the erase, and the rescue's own (zram0, which lsblk lists before an NVMe
# disk) is off, and gone from udev's database, from just before the erase to
# the end.  lsblk takes a device's type and UUID from that database, also in
# the chroot, where udevadm settle does nothing: a wrapper around
# deepin-installer-parted (in the chroot's /run) has udev read the new
# partitions and LVs again before the installer looks at them.  Everything
# this mounts is in a mount namespace of its own, so nothing of the chroot
# outlives the run.
#
# The kernel that runs is the rescue's, whose modules the live root doesn't
# have, and the installer's deepin-immutable-mount-root stops unless
# "modprobe overlay" succeeds: the rescue's /lib/modules/$(uname -r) is bound
# read-only into the live root.  Not into /target: nothing the hooks run there
# calls modprobe, and update-initramfs -k all and the ostree commits would
# pick the directory up.  A check after the hooks looks for that kernel's name
# in the installed system.
#
# Nothing of the caller's reaches the installer but the arguments: umask 022
# (deepin's installer makes the installed system's own directories with mkdir
# -p), and a fixed environment, stdin and SIGPIPE (the re-exec below).  What is
# secret is made private where it is written, and the last check looks at the
# installed system as a user who isn't root.
#
# If the hooks fail, the log has where (BKO-ERR lines: each command that
# failed in a job, as written, its variables not expanded) and, before
# everything is unmounted, the mounts, the disk and the kernel's last
# messages (evidence).
#
# openssh-server's debs: from ISO's name with .debs for .iso beside it, if
# its SHA256SUMS checks; otherwise downloaded once (this needs the network)
# by the live root's apt from DI_APT_SOURCE_DEB (the ISO's oem/settings.ini:
# deepin's community repository), into lists and caches of its own in the
# chroot's /run, and kept there for the next run.
#
# Prints BKO-DEEPIN-INSTALL-OK.

set -euo pipefail
# Before anything is made, and for everything this starts.  With the caller's
# 077 deepin's installer left /usr, /etc, /var and the overlays' upper dirs
# 0700, and no service of the installed system that isn't root's could start
# (x13).  Each secret below has a umask 077 of its own.
umask 022
ARGS=("$@")
LUKS=no
if [[ ${1:-} == --luks ]]; then LUKS=yes; shift; fi
USAGE="usage: deepin-bootstrap.sh [--luks] SERIAL ISO KEYS_DIR [HOSTNAME [TIMEZONE]]"
if (($# < 3 || $# > 5)); then echo "$USAGE" >&2; exit 1; fi
SERIAL=$1
ISO=$2
KEYS=$3
HOST=${4:-a100}
TZONE=${5:-Europe/Paris}
ISO_SHA256=580b40c25ab5c437581db27dbd0fa3157499145e76dfcfefa0ec3c69ff3fe4ef
ISO_NAME=deepin-desktop-community-25.3.0-amd64.iso
KERNEL_SERIES=6.18
USERNAME=bko
SSH_PACKAGES="openssh-server"
W=/run/bko-deepin
LIVE=/usr/lib/live/mount/medium          # the installer's DI_LIVE_DIR_ENV
CONF=/etc/deepin-installer/deepin-installer.conf
TOOLS=/usr/share/deepin-installer/tools
CRYPT_MAP=luks_crypt0
SYS_BLOCK=/sys/block
# The ISO's grub.cfg, "Install Deepin 25 with kernel 6.18 desktop", as GRUB
# hands it to the kernel.
LIVE_CMDLINE="BOOT_IMAGE=/live/vmlinuz.efi boot=live union=overlay livecd-installer locales=zh_CN.UTF-8 console=tty splash --"
# The installer's sizes (default_settings.ini, configs/os/Desktop/x86.ini,
# the ISO's oem/settings.ini), MiB; install checks them against the chroot's
# merged config before it uses them.
EFI_MIB=300
BOOT_MIB=4096
ROOTA_MIB=23552
SWAP_MAX_MIB=16384

die() { echo "deepin-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# check_passphrase FILE: BackShot1's disk-passphrase as deepin can take it:
# no final newline, printable ASCII (typed at usec-askpass's prompt), no '
# (deepin-installer-parted puts it between ' ' in a shell line).
check_passphrase() {
    local f=$1
    [[ -s $f ]] || die "--luks needs the passphrase in $f (printf '%s' PASSPHRASE, no final newline)"
    [[ $(tail -c 1 "$f" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$f ends with a newline: BackShot1's passphrase file has none (printf '%s')"
    [[ $(LC_ALL=C tr -d ' -~' <"$f" | wc -c | tr -d ' ') == 0 ]] || die "$f has a character that isn't printable ASCII: usec-askpass's prompt couldn't take it typed"
    ! grep -q "'" "$f" || die "$f has a ': deepin-installer-parted runs echo '<passphrase>' | cryptsetup, which a ' breaks"
}

# swap_mib MEMTOTAL_KB MAX_MIB: CommonFunc::getSwapSize: MemTotal in MiB,
# plus the square root of (that x 1024), rounded, at most MAX_MIB.
swap_mib() {
    awk -v kb="$1" -v max="$2" 'BEGIN { m = int(kb / 1024); s = m + int(sqrt(m * 1024) + 0.5); print (s < max ? s : max) }'
}

# partition_policy MODE DISK SECTORS SECTOR_SIZE EFI BOOT SWAP ROOTA VG:
# the operation list deepin's GUI writes to DI_PARTITION_CONFIG for a full
# disk install (MODE 0) or a full disk encryption install (MODE 2) of an
# empty GPT disk of SECTORS logical sectors, as JSON (PartitionAutoManager,
# PartitionFullDiskManager::getSystemPartitionConfig and addFullDiskLVM,
# PartitionSeniorManager::newPartition, PartitionOperateManager's
# getOperateJsonObject): partitions from 1 MiB, each aligned to 1 MiB, the
# last to the last usable sector; sizes in MiB.  No passphrase in it:
# deepin-installer-parted reads DI_CRYPT_PASSWORD from the config.
partition_policy() {
    python3 -I - "$@" <<'PY'
import json, sys, uuid
mode, disk, sectors, ss, efi, boot, swap, roota, vg = sys.argv[1:]
sectors, ss, efi, boot, swap, roota = int(sectors), int(ss), int(efi), int(boot), int(swap), int(roota)
if mode not in ("0", "2"):
    sys.exit("partition_policy: MODE is 0 or 2")
mib = 1024 * 1024 // ss
last = sectors - 1 - (1 + (16384 + ss - 1) // ss)      # the backup GPT's header and entries
dev_mib = sectors * ss // (1024 * 1024)
def uid():
    return "{%s}" % uuid.uuid4()
ops = [{"type": "disk", "operate": "edit", "device": disk, "diskType": "gpt", "ptuuid": ""}]
start = mib
def part(label, fs, mountpoint, size):
    global start
    s = (start + mib - 1) // mib * mib
    e = last if size is None else s + size * mib - 1
    if e > last:
        sys.exit(f"partition_policy: {disk} is too small for {label}")
    start = e + 1
    p = {"id": uid(), "type": "partition", "operate": "new", "device": disk, "filesystem": fs,
         "mountPoint": mountpoint, "label": label, "startPoint": s, "endPoint": e,
         "size": (e + 1 - s) * ss // (1024 * 1024), "index": -1, "isstartpoint": True,
         "partType": "primary", "sectorSize": ss, "deviceSize": dev_mib, "path": "",
         "isneedformat": True, "isCrypt": False, "cryptPassword": "", "isCryptHeader": False,
         "isNeedCryptHeader": False, "partUuid": ""}
    ops.append(p)
    return p
part("EFI", "vfat", "/boot/efi", efi)
part("Boot", "ext4", "/boot", boot)
if mode == "0":
    part("SWAP", "linux-swap", "swap", swap)
    part("Roota", "ext4", "/", roota)
    part("_dde_data", "ext4", "/persistent", None)
else:
    pv = part("System", "crypto_luks", "", None)
    ops.append({"type": "VG", "operate": "new", "id": uid(), "size": pv["size"], "name": vg,
                "pv": [pv["id"]], "isCryptHeader": False})
    rest = pv["size"] - swap - roota
    if rest <= 0:
        sys.exit(f"partition_policy: {disk} is too small for _dde_data")
    for label, fs, mountpoint, size in (("SWAP", "linux-swap", "swap", swap), ("Roota", "ext4", "/", roota),
                                        ("_dde_data", "ext4", "/persistent", rest)):
        ops.append({"type": "LVM", "operate": "new", "id": uid(), "size": size, "name": label, "label": label,
                    "path": "", "vg": vg, "filesystem": fs, "mountPoint": mountpoint, "isneedformat": True,
                    "isCrypt": False, "cryptPassword": "", "isCryptHeader": False})
print(json.dumps(ops, indent=4))
PY
}

# installer_settings MODE DISK HOST TIMEZONE USER: KEY<TAB>VALUE lines, the
# settings the GUI's pages (and its unattended mode) would set, in the order
# they are set; no secrets (install adds DI_CRYPT_PASSWORD; DI_PASSWORD comes
# in user_config, from user_config/01_bko_password).
installer_settings() {
    printf '%s\t%s\n' \
        DI_INSTALL_MODE auto-no-first-boot \
        DI_PARTITION_TYPE "$1" \
        DI_DEVICE_LIST "$2" \
        DI_HOSTNAME "$3" \
        DI_TIMEZONE "$4" \
        DI_USERNAME "$5" \
        DI_LOCALE en_US \
        DI_LAYOUT us \
        DI_LAYOUT_VARIANT "" \
        DI_BOOTLOADER_IS_EFI true \
        DI_IMMUTABLE_SYSTEM true \
        DI_IS_INIT_RECOVERY true \
        DI_IS_AUTO_DECRYPT false \
        DI_USER_EXPERIENCE false \
        DI_INSTALL_NVIDIA_DRIVER false \
        DI_REBOOT_AFTER_SETUP false \
        DI_USE_RTC_TIME_CONFIG false \
        DI_IS_SAVE_AUTHORIZED_DATA_CONFIG false \
        DI_PASSWORD_ENCRYPTION_CONFIG false
}

# set_kernel_rewrite KVER: the ISO's oem hook in_chroot/04_set_kernel.job
# (stdin) with `uname -r`, which in this chroot is the rescue's kernel,
# replaced by KVER, the kernel the ISO's default install entry boots.
set_kernel_rewrite() {
    local text
    text=$(cat)
    grep -qx 'kernel=`uname -r`' <<<"$text" || die "04_set_kernel.job has no line kernel=\`uname -r\`: not the ISO's"
    sed "s/^kernel=\`uname -r\`\$/kernel=$1/" <<<"$text"
}

# root_home: where root's home is on the installed system, from its fstab
# (stdin): the source of the bind at /root (the installer's
# "/persistent/root /root none defaults,bind 0 0"), or /root.
root_home() {
    awk '$2 == "/root" && $4 ~ /(^|,)bind(,|$)/ { print $1; found = 1; exit } END { if (!found) print "/root" }'
}

# crypttab_ok MAP: the installed crypttab (stdin) is exactly the line
# generate_cryttab writes for one full-disk volume.
crypttab_ok() {
    grep -v '^\s*#' | grep -v '^\s*$' | grep -qxE "$1 UUID=[0-9a-f-]{36} +none +luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass"
}

# serial_disks SERIAL: the disks (stdin: lsblk -dnrpo NAME,SERIAL) whose
# whole serial is SERIAL.  Raw output escapes a blank in a serial as \x20,
# so a serial with blanks never equals one of its words.
serial_disks() {
    awk -v s="$1" 'NF == 2 && $2 == s { print $1 }'
}

# swaps_outside NODES: the swaps of any type, zram too (stdin: lsblk -rnpo
# NAME,FSTYPE,TYPE), that aren't among NODES (one per line: the disk to
# erase and everything on it).  The installer's setup_swap turns on every
# swap partition lsblk shows and genfstab writes each into the installed
# fstab; with none on, generate_fstab writes the first swap lsblk shows,
# whatever device it is.
swaps_outside() {
    BKO_NODES=$1 awk 'BEGIN { n = split(ENVIRON["BKO_NODES"], a, "\n"); for (i = 1; i <= n; i++) skip[a[i]] = 1 }
        $2 == "swap" && !($1 in skip) { print $1 }'
}

# swap_unit DEV: the active systemd swap unit that has DEV on (the rescue's
# zram0 is systemd-zram-generator's dev-zram0.swap), or nothing.
swap_unit() {
    local u
    u=$(systemd-escape -p --suffix=swap "$1" 2>/dev/null) || return 1
    [[ $(systemctl show --property=ActiveState --value "$u" 2>/dev/null) == active ]] || return 1
    printf '%s\n' "$u"
}
# zram_forget DEV: DEV (/dev/zramN, its swap unit stopped) emptied, and udev
# told.  Stopping its setup service (BindsTo= the swap unit, so it was going
# down anyway) resets it to 0 bytes, but the kernel sends no uevent for a
# change to size 0: udev's database would say ID_FS_TYPE=swap until the next
# boot, and lsblk (2.40 and 2.41: it hides no empty device but a loop)
# would show it.
zram_forget() {
    local z=${1#/dev/}
    systemctl stop "systemd-zram-setup@$z.service" || true
    for _ in $(seq 20); do
        [[ $(cat "$SYS_BLOCK/$z/size") != 0 ]] || break
        echo 1 2>/dev/null >"$SYS_BLOCK/$z/reset" || true
        sleep 0.5
    done
    [[ $(cat "$SYS_BLOCK/$z/size") == 0 ]] || die "the rescue's $1 didn't reset"
    timeout 60 udevadm trigger --action=change --settle "$1" || die "udev didn't look at $1 again"
}
# host_swaps_off SWAPS: every swap in SWAPS (/proc/swaps) off until the end,
# each recorded in HOST_SWAPS as "DEV PRIORITY UNIT" (UNIT - for none) before
# it is touched, so cleanup brings it back whatever fails here.  A unit's goes
# off through systemctl, and a zram device with it (zram_forget).
host_swaps_off() {
    local s prio u
    while read -r s _ _ _ prio; do
        [[ $s == /* ]] || continue
        u=$(swap_unit "$s") || u=-
        HOST_SWAPS+=("$s $prio $u")
        if [[ $u == - ]]; then
            swapoff "$s" || die "couldn't turn the rescue's swap $s off"
        else
            systemctl stop "$u" || die "couldn't stop the rescue's swap $s ($u)"
            case $s in /dev/zram*) zram_forget "$s" ;; esac
        fi
        echo "the rescue's swap $s is off until the end (priority $prio$([[ $u == - ]] || echo ", $u"))"
    done < <(tail -n +2 "$1")
}
# host_swaps_back: those swaps on again.  Only warns.
host_swaps_back() {
    local r s prio u
    for r in ${HOST_SWAPS[@]+"${HOST_SWAPS[@]}"}; do
        read -r s prio u <<<"$r"
        if [[ $u != - ]]; then systemctl start "$u" || echo "couldn't start $u ($s) again" >&2
        elif (( prio >= 0 )); then swapon -p "$prio" "$s" || echo "couldn't turn $s on again" >&2
        else swapon "$s" || echo "couldn't turn $s on again" >&2
        fi
    done
    HOST_SWAPS=()
}

# fstab_swaps: the source of each swap line of an fstab (stdin).
fstab_swaps() {
    awk '$1 !~ /^#/ && $3 == "swap" { print $1 }'
}

# has_step LIST STEP: DI_HOOKS_LIST (LIST, ;-separated directories) has the
# step STEP.  init_hookslist joins its paths with a double slash
# (.../tools/hooks//before_chroot), so each run of slashes counts as one.
has_step() {
    [[ ";$(tr -s / <<<"$1");" == *"/hooks/$2;"* ]]
}

# kernel_traces TARGET RELEASE: what in the installed system at TARGET is
# named after the kernel RELEASE (the rescue's): a modules directory, an
# initrd, in /boot, the deployments or the overlay layers, or a grub.cfg that
# names it.
kernel_traces() {
    local d
    for d in "$1/usr/lib/modules" "$1/boot" "$1/ostree/deploy" "$1/persistent/ostree/data" "$1/persistent/overlay"; do
        [[ ! -d $d ]] || find "$d" -name "*$2*" -prune -print
    done
    [[ ! -f $1/boot/grub/grub.cfg ]] || grep -lF -- "$2" "$1/boot/grub/grub.cfg" || true
}

# evidence: what a failed run leaves, printed before cleanup unmounts it.  No
# process list (the LUKS passphrase is on deepin-installer-parted's command
# lines), and of the installer's config and logs only what holds no secret.
evidence() {
    set +e
    echo "== $(date +%T) what the failed run left, before the clean-up"
    echo "-- mounts in the live root's chroot"
    awk -v r="$R/" 'index($5, r) == 1' /proc/self/mountinfo | cut -c1-700
    echo "-- the disk and the swaps"
    lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,UUID,MOUNTPOINTS "$DISK"
    cat /proc/swaps
    echo "-- space"
    df -h "$W" "$R/target" "$R/target/boot" "$R/target/boot/efi" "$R/target/persistent" 2>/dev/null
    echo "-- the installer's devices"
    grep -hE '^DI_(MOUNTS_POINTS|BOOTLOADER|(ROOT|BOOT|DATA)_DEVICE_CONFIG) *=' "$R$CONF"
    echo "-- kernels, deployments and boot files in the target"
    ls -la "$R/target/boot" "$R/target/usr/lib/modules" "$R/target/ostree/deploy/deepin/deploy" "$R/target/persistent/ostree/data" 2>&1
    echo "-- the end of unsquashfs.log"
    tail -c 500 "$R/var/log/deepin-installer/unsquashfs.log" 2>/dev/null | tr '\r' '\n' | tail -n 5
    echo "-- the kernel's last messages"
    dmesg | tail -n 60
    echo "== end of what the failed run left"
}

# take_apart DISK: the swaps on DISK off, its VGs deactivated and its LUKS
# mappings closed.  Twice, as each can hold the other open (LVM on LUKS,
# deepin's own layout, needs the VG down first; LUKS on an LV the mapping
# closed first).  Failures are left to the caller's look at what still is on
# DISK.
take_apart() {
    local n vg
    for n in $(lsblk -lnpo NAME "$1"); do swapoff "$n" 2>/dev/null || true; done
    for _ in 1 2; do
        # shellcheck disable=SC2046
        for vg in $(pvs --noheadings -o vg_name $(lsblk -lnpo NAME "$1") 2>/dev/null | sort -u); do vgchange -an "$vg" || true; done
        for n in $(lsblk -lnpo NAME,TYPE "$1" | awk '$2 == "crypt" { print $1 }' | sort -u); do cryptsetup close "$n" || true; done
    done
}

# closed_dirs DIR...: those of the directories that a user who isn't root
# can't list and enter (no r and x for others), as "MODE DIR", and those that
# aren't there (a pattern that matched nothing).
closed_dirs() {
    local d m
    for d in "$@"; do
        if [[ ! -d $d ]]; then echo "missing $d"; continue; fi
        m=$(ls -ld "$d/.")
        m=${m:0:10}
        [[ ${m:7:1} == r && ${m:9:1} == [xt] ]] || echo "$m $d"
    done
}
# open_dirs TARGET ROOTA DATA: the directories that have to be open to
# everyone: in the mounted TARGET, on ROOTA (its own ones, under TARGET's
# mounts) and on DATA (_dde_data).  All 0755 (/tmp 1777) where umask 022 made
# them, as far as run 5 shows them.  Left out: /boot and /root (0700 in run 5
# too), and what run 5 doesn't show and no one enters by its path (the
# overlays' work dirs, the deployments' own top directories).
open_dirs() {
    local t=$1 r=$2 p=$3
    printf '%s\n' "$t" "$t"/{usr,usr/bin,usr/sbin,usr/lib,usr/lib/systemd,usr/local,etc,opt,var,var/lib,home} \
        "$r" "$r"/{dev,etc,home,media,mnt,opt,persistent,proc,run,srv,sys,sysroot,tmp,usr,var} \
        "$r"/ostree{,/deploy,/deploy/deepin,/deploy/deepin/deploy} "$r"/ostree/deploy/deepin/deploy/*/{usr,etc} \
        "$p" "$p"/{home,var,ostree,ostree/data,overlay,overlay/data} \
        "$p"/overlay/data/*.[0-9]* "$p"/overlay/data/*.[0-9]*/*-upper "$p"/overlay/data/layer-* "$p"/overlay/data/layer-*/{usr,etc,opt}
}

# nvram_entry: the number of the first deepin entry that boots shim, from
# "efibootmgr -v" (stdin).  It reads to the end: leaving at the match would
# kill efibootmgr by SIGPIPE where the list is long, and pipefail the script.
nvram_entry() {
    awk '!found && tolower($0) ~ /deepin/ && tolower($0) ~ /shimx64.efi/ { sub(/^Boot/, "", $1); sub(/\*.*/, "", $1); print $1; found = 1 }'
}

[[ $HOST =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $TZONE =~ ^[A-Za-z_]+(/[A-Za-z0-9_+-]+)*$ ]] || die "TIMEZONE \"$TZONE\" isn't a time zone's name"
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a disk serial"
[[ $(basename "$ISO") == "$ISO_NAME" ]] || die "ISO is $(basename "$ISO"), not $ISO_NAME"
[[ $EUID -eq 0 ]] || die "run it as root"
# A mount namespace of its own: the installer mounts and unmounts freely
# (umount -Rlf /target, binds of /run and /dev), and none of it may reach
# the rescue's own mounts; whatever is left goes with the namespace.
# And nothing of the caller's, so that an ssh session, a systemd unit and a
# console give the same install: the environment is this list (in_r gives the
# chroot its own; here LC_ALL, LVM's, BASH_ENV or TMPDIR would change what the
# rescue's tools print and do), stdin is /dev/null (ssh's is a pipe, a unit's
# /dev/null), and SIGPIPE kills again (systemd starts a unit with it ignored,
# a shell can't undo that and every child inherits it: python3 does).
if [[ ${BKO_DEEPIN_NS:-} != 1 ]]; then
    command -v python3 >/dev/null || die "this system has no python3"
    exec unshare --mount --propagation private \
        env -i BKO_DEEPIN_NS=1 PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root TERM=dumb LANG=C.UTF-8 \
        python3 -I -c 'import os, signal, sys
for s in (signal.SIGPIPE, signal.SIGXFSZ):    # python itself ignores both
    signal.signal(s, signal.SIG_DFL)
os.execvp(sys.argv[1], sys.argv[1:])' bash "$0" "${ARGS[@]}" </dev/null
fi
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $ISO ]] || die "no $ISO"
ISO=$(readlink -f "$ISO")
DEBS=${ISO%.iso}.debs
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do [[ -s $KEYS/$f ]] || die "no $KEYS/$f"; done
KEY=$KEYS/disk-passphrase
[[ $LUKS == no ]] || check_passphrase "$KEY"
for t in sha256sum wipefs blockdev chroot lsblk findmnt mountpoint efibootmgr systemctl systemd-escape udevadm python3 awk \
         cryptsetup vgchange pvs lvs blkid sfdisk dd swapon swapoff base64 unshare; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw overlay /proc/filesystems || modprobe overlay || die "no overlayfs"
grep -qw squashfs /proc/filesystems || modprobe squashfs || die "no squashfs"
KREL=$(uname -r)
[[ -s /lib/modules/$KREL/modules.dep ]] || die "this system has no /lib/modules/$KREL: the installer's modprobe needs it"
! findmnt -rn "$W" >/dev/null || die "$W is mounted already"
! [[ -e /dev/mapper/$CRYPT_MAP ]] || die "/dev/mapper/$CRYPT_MAP is open already: an earlier run's? cryptsetup close $CRYPT_MAP"

# The disk, by serial and nothing else.
mapfile -t disks < <(lsblk -dnrpo NAME,SERIAL | serial_disks "$SERIAL")
[[ ${#disks[@]} -eq 1 ]] || die "${#disks[@]} disks have serial $SERIAL"
DISK=${disks[0]}
[[ $(lsblk -dno TRAN "$DISK") != usb ]] || die "$DISK is a USB disk"
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
iso_src=$(findmnt -nvo SOURCE -T "$ISO")
iso_disk=$(lsblk -no PKNAME "$iso_src" 2>/dev/null | head -n 1)
[[ /dev/$iso_disk != "$DISK" ]] || die "$ISO is on $DISK, the disk to erase"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
# No swap on any other disk: the installer would write it into the installed
# fstab (swaps_outside).  The rescue's own zram is turned off before the
# erase.
foreign=$(lsblk -rnpo NAME,FSTYPE,TYPE | swaps_outside "$(lsblk -lnpo NAME "$DISK")" | sed '\|^/dev/zram|d')
[[ -z $foreign ]] || die "swap on other disks: $(echo $foreign); the installer would write it into the installed fstab"

step "the ISO's SHA-256"
sum=$(sha256sum "$ISO" | cut -d' ' -f1)
[[ $sum == "$ISO_SHA256" ]] || die "$ISO's SHA-256 is $sum, not $ISO_SHA256"

mkdir -p "$W"
mount -t tmpfs -o size=3G,mode=0700 bko-deepin "$W"
mkdir -p "$W"/{iso,base,extra,upper,work,root,oem,roota,data}
R=$W/root
VG=
HOOKS_BEGUN=
HOST_SWAPS=()
cleanup() {
    set +e
    rm -f "$R/run/bko-deepin-password"
    for m in "$W/roota" "$W/data"; do mountpoint -q "$m" && umount "$m"; done
    findmnt -rn "$R/target" >/dev/null && umount -R "$R/target" 2>/dev/null || umount -Rl "$R/target" 2>/dev/null
    for s in $(lsblk -lnpo NAME "$DISK" 2>/dev/null); do swapoff "$s" 2>/dev/null; done
    [[ -z $VG ]] || vgchange -an "$VG" >/dev/null 2>&1
    [[ ! -e /dev/mapper/$CRYPT_MAP ]] || cryptsetup close "$CRYPT_MAP"
    findmnt -rn "$R" >/dev/null && umount -R "$R"
    for m in "$W/extra" "$W/base" "$W/iso"; do mountpoint -q "$m" && umount "$m"; done
    mountpoint -q "$W" && umount "$W"
    rmdir "$W" 2>/dev/null
    host_swaps_back
    return 0
}
trap 'st=$?; ((st == 0)) || [[ -z $HOOKS_BEGUN ]] || evidence; cleanup' EXIT

step "the live root's chroot (filesystem-extra over filesystem, as filesystem.module stacks them)"
mount -o loop,ro "$ISO" "$W/iso"
[[ $(cat "$W/iso/live/filesystem.module" 2>/dev/null | tr '\n' ' ') == "filesystem.squashfs filesystem-extra.squashfs " ]] ||
    die "the ISO's live/filesystem.module isn't filesystem.squashfs then filesystem-extra.squashfs"
mount -o loop,ro -t squashfs "$W/iso/live/filesystem.squashfs" "$W/base"
mount -o loop,ro -t squashfs "$W/iso/live/filesystem-extra.squashfs" "$W/extra"
mount -t overlay overlay -o "lowerdir=$W/extra:$W/base,upperdir=$W/upper,workdir=$W/work" "$R"
grep -qx 'ID=deepin' "$R/usr/lib/os-release" || die "the ISO's live root isn't deepin"
[[ -x $R/usr/bin/deepin-installer-parted && -x $R/usr/bin/deepin-installer-config && -s $R$TOOLS/scripts/hook_manager.sh ]] ||
    die "the live root has no deepin-installer (deepin-installer-parted, -config, tools/)"
[[ -f $R/usr/share/zoneinfo/$TZONE ]] || die "the live root has no time zone $TZONE"
KVER=$(cd "$R/usr/lib/modules" && ls -d "$KERNEL_SERIES".* 2>/dev/null | head -n 1)
[[ -n $KVER && -s $R/boot/vmlinuz-$KVER ]] || die "the live root has no $KERNEL_SERIES kernel in /usr/lib/modules and /boot"
# The live medium where the installer looks for it, read-only, with an oem/
# of this run's own: the ISO's, plus deb/ (openssh-server's debs, for the
# hook in_chroot/08_setup_system_package's install_oem_deb_package).
mkdir -p "$R$LIVE"
mount --bind "$W/iso" "$R$LIVE"
cp -a "$W/iso/oem/." "$W/oem/"
mkdir -p "$W/oem/deb"
mount --bind "$W/oem" "$R$LIVE/oem"
mount --rbind /dev "$R/dev"; mount --make-rslave "$R/dev"
mount -t proc proc "$R/proc"
printf '%s\n' "$LIVE_CMDLINE" >"$W/cmdline"
mount --bind "$W/cmdline" "$R/proc/cmdline"
mount --rbind /sys "$R/sys"; mount --make-rslave "$R/sys"
findmnt -rn "$R/sys/firmware/efi/efivars" >/dev/null || mount -t efivarfs efivarfs "$R/sys/firmware/efi/efivars"
mount -t tmpfs -o mode=0755 run "$R/run"
if [[ -d /run/udev ]]; then mkdir -p "$R/run/udev"; mount --bind /run/udev "$R/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$R/tmp"
mkdir -p "$R/tmp/.X11-unix"          # setup_mountpoint binds it into the target
# The running kernel's modules (the header says why); the mount point is made
# in the overlay's upper layer, in RAM.
mkdir -p "$R/usr/lib/modules/$KREL"
mount --bind "/lib/modules/$KREL" "$R/usr/lib/modules/$KREL"
mount -o remount,bind,ro "$R/usr/lib/modules/$KREL"
in_r() {
    chroot "$R" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root TERM=dumb LANG=C.UTF-8 "$@"
}
deepin_sh() {        # deepin_sh SCRIPT: bash in the chroot, the installer's environment and functions loaded
    in_r bash -c "set -e; source $TOOLS/scripts/init_environment.sh >/dev/null; source \$DI_INSTALL_TOOLS_DIR_ENV/scripts/function_include.sh; $1"
}
in_r modprobe overlay || die "the live root's modprobe doesn't find overlay for the running kernel $KREL: deepin-immutable-mount-root would stop"
# other_swaps: the swaps off DISK, as this system's lsblk shows them, then as
# the live root's (the installer's) does.  && keeps a failed lsblk a failure.
other_swaps() {
    lsblk -rnpo NAME,FSTYPE,TYPE | swaps_outside "$(lsblk -lnpo NAME "$DISK")" &&
        in_r lsblk -rnpo NAME,FSTYPE,TYPE | swaps_outside "$(in_r lsblk -lnpo NAME "$DISK")"
}
echo "live root: $(sed -n 's/^PRETTY_NAME=//p' "$R/usr/lib/os-release"), immutable base $(cat "$R/etc/immutable.conf/base-name"), kernel $KVER"

step "the installer's config (deepin-installer-config init, then the GUI's settings)"
deepin_sh "init_config $CONF"
for k in DI_EFI_SIZE_CONFIG:$EFI_MIB DI_BOOT_SIZE_CONFIG:$BOOT_MIB DI_ROOTA_SIZE_CONFIG:$ROOTA_MIB DI_SWAP_MAX_SIZE_CONFIG:$SWAP_MAX_MIB \
         DI_BOOTLOADER_OPTION_CONFIG:deepin "DI_DISK_CRYPT_ALGORITHM_CONFIG:--pbkdf-memory 512000 --pbkdf pbkdf2 --key-size 256"; do
    v=$(deepin_sh "installer_get ${k%%:*}")
    [[ $v == "${k#*:}" ]] || die "the merged config's ${k%%:*} is \"$v\", not \"${k#*:}\": not the ISO this was written for"
done
pwfile=$KEYS/deepin-password
if [[ ! -s $pwfile ]]; then
    rm -f "$pwfile"      # an empty one would keep its mode
    (umask 077; head -c 18 /dev/urandom | base64 | tr -d '/+=\n' >"$pwfile")
    echo "made $USERNAME's password: $pwfile"
fi
MODE=0
[[ $LUKS == no ]] || MODE=2
# KEY<TAB>VALUE on stdin, so no value is on a command line of this script's
# (installer_set puts it on deepin-installer-config's, as the installer does).
# The user's password isn't among them: user_config/01_bko_password (below)
# sets it from this file, in the chroot's own RAM /run, which the installer
# binds at /target/run (setup_mountpoint).
(umask 077; cat "$pwfile" >"$R/run/bko-deepin-password")
{
    installer_settings "$MODE" "$DISK" "$HOST" "$TZONE" "$USERNAME"
    [[ $LUKS == no ]] || printf 'DI_CRYPT_PASSWORD\t%s\n' "$(base64 -w 0 <"$KEY")"
} | deepin_sh 'while IFS=$(printf "\t") read -r k v; do installer_set "$k" "$v"; done'
deepin_sh 'init_workspace; init_hookslist'
job=$R$TOOLS/hooks/in_chroot/04_set_kernel.job
[[ -s $job ]] || die "init_workspace copied no oem hook in_chroot/04_set_kernel.job"
set_kernel_rewrite "$KVER" <"$job" >"$job.bko" && mv "$job.bko" "$job"
hooks=$(deepin_sh 'installer_get DI_HOOKS_LIST')
echo "hooks: $hooks"
for s in before_chroot ostree user_config; do
    has_step "$hooks" "$s" || die "DI_HOOKS_LIST has no $s step: the jobs below need before_chroot, ostree and user_config"
done
# This run's three jobs (the header says why), in the places the hooks'
# order (by name, case ignored) gives them: after 02_parted_manager, after
# 14_mount_bind_device, before 02_setup_user_info.
cat >"$R$TOOLS/hooks/before_chroot/02_zz_bko_scrub.job" <<'EOF'
#!/bin/bash
# BackOtter (deepin-bootstrap.sh): the LUKS passphrase out of the config once
# deepin-installer-parted has used it, before before_chroot/15 copies the
# config into the target.  (Nothing after reads it: DI_IS_AUTO_DECRYPT is
# false.)
source $DI_INSTALL_TOOLS_DIR_ENV/scripts/function_include.sh
installer_set DI_CRYPT_PASSWORD ""
EOF
cat >"$R$TOOLS/hooks/before_chroot/14_zz_bko_target.job" <<'EOF'
#!/bin/bash
# BackOtter (deepin-bootstrap.sh): the install entry's command line in the
# target's fresh /proc too, and no os-prober while the installer writes
# grub.cfg (deepin-bootstrap.sh removes the file after the hooks).
source $DI_INSTALL_TOOLS_DIR_ENV/scripts/function_include.sh
mount --bind /proc/cmdline /target/proc/cmdline || error "binding the install entry's command line in /target failed"
mkdir -p /target/etc/default/grub.d || error "mkdir /target/etc/default/grub.d failed"
echo GRUB_DISABLE_OS_PROBER=true >/target/etc/default/grub.d/99-bko-no-os-prober.cfg || error "writing 99-bko-no-os-prober.cfg failed"
EOF
cat >"$R$TOOLS/hooks/user_config/01_bko_password.job" <<'EOF'
#!/bin/bash
# BackOtter (deepin-bootstrap.sh): the user's password into the config only
# now, after the ostree step's commits, for 02_setup_user_info;
# 14_cleanup_system's clean_password clears it again.
source $DI_INSTALL_TOOLS_DIR_ENV/scripts/function_include.sh
[ -s /run/bko-deepin-password ] || error "no /run/bko-deepin-password"
installer_set DI_PASSWORD "$(cat /run/bko-deepin-password)"
rm -f /run/bko-deepin-password
EOF

step "the partition plan, as the GUI's unattended mode writes it"
ss=$(blockdev --getss "$DISK")
sectors=$(( $(blockdev --getsize64 "$DISK") / ss ))
swap=$(swap_mib "$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo)" "$SWAP_MAX_MIB")
[[ $LUKS == no ]] || VG=vg$(date +%s)
policy=$(deepin_sh 'installer_get DI_PARTITION_CONFIG')
[[ $policy == /etc/deepin-installer/* ]] || die "DI_PARTITION_CONFIG is \"$policy\""
partition_policy "$MODE" "$DISK" "$sectors" "$ss" "$EFI_MIB" "$BOOT_MIB" "$swap" "$ROOTA_MIB" "${VG:-none}" >"$R$policy"
python3 -I -c 'import json, sys
for o in json.load(open(sys.argv[1])):
    print("  ", o["type"], o.get("label", o.get("name", o.get("device"))), o.get("filesystem", ""), o.get("mountPoint", ""), o.get("size", ""), "MiB" if "size" in o else "")' "$R$policy"

step "openssh-server's debs"
if [[ -s $DEBS/SHA256SUMS ]] && (cd "$DEBS" && sha256sum -c --quiet SHA256SUMS); then
    echo "from $DEBS"
else
    src=$(deepin_sh 'installer_get DI_APT_SOURCE_DEB')
    [[ $src == "deb https://community-packages.deepin.com/"* ]] || die "the ISO's DI_APT_SOURCE_DEB is \"$src\""
    echo "downloading from $src"
    mkdir -p "$R/run/bko-apt/lists/partial" "$R/run/bko-apt/archives/partial"
    printf '%s\n' "$src" >"$R/run/bko-apt/sources.list"
    rm -f "$R/etc/resolv.conf"
    cat /etc/resolv.conf >"$R/etc/resolv.conf"
    apt_o=(-o Dir::Etc::SourceList=/run/bko-apt/sources.list -o Dir::Etc::SourceParts=/nonexistent
           -o Dir::State::Lists=/run/bko-apt/lists -o Dir::Cache::Archives=/run/bko-apt/archives
           -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache=)
    in_r apt-get "${apt_o[@]}" update
    # shellcheck disable=SC2086
    in_r apt-get "${apt_o[@]}" -y --no-install-recommends install --download-only $SSH_PACKAGES
    rm -rf "$DEBS.part"
    mkdir -p "$DEBS.part"
    cp "$R"/run/bko-apt/archives/*.deb "$DEBS.part/"
    (cd "$DEBS.part" && sha256sum -- *.deb >SHA256SUMS)
    rm -rf "$DEBS"
    mv "$DEBS.part" "$DEBS"
    sync
fi
cp "$DEBS"/*.deb "$W/oem/deb/"
sed 's/^/  /' "$DEBS/SHA256SUMS"

# The rescue's own swap off, and out of lsblk's sight, or generate_fstab could
# write it into the installed fstab.
step "the rescue's own swap off"
host_swaps_off /proc/swaps
foreign=$(other_swaps) || die "couldn't list the swaps with lsblk, here or in the live root"
[[ -z $foreign ]] || die "lsblk still shows swap off $DISK: $(echo $foreign); the installer would write it into the installed fstab"

# The erase comes only now, after every check of the ISO, its installer and
# the merged config, and after the debs.
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK"))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
take_apart "$DISK"
# Only the disk and its partitions are left to wipe: an md, bcache or other
# device stacked on it (and perhaps on another disk), or a mapping that
# didn't close, is the person's to take apart, not wipefs's (which would
# write through it to its other members).
stacked=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { print $1 }')
[[ -z $stacked ]] || die "$DISK still has $(echo $stacked) on it (md, bcache, a mapping in use or another stacked device): take it apart first"
wipefs -a $(lsblk -lnpo NAME "$DISK" | sort -r) >/dev/null
sectors512=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors512 - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK"
udevadm settle

step "the installer's hooks, in DI_HOOKS_LIST's order (HooksManagerPrivate::install)"
mkdir -p "$R/run/bko-bin"
cat >"$R/run/bko-bin/deepin-installer-parted" <<'EOF'
#!/bin/bash
# BackOtter (deepin-bootstrap.sh): deepin-installer-parted, then udev's view
# of the disk made fresh.  The hooks read types and UUIDs with lsblk, from
# udev's database (shrink_filesystem at once, the fstab and crypttab later),
# and the installer's udevadm settle does nothing in a chroot: a filesystem
# made before udev watched its device would stay unknown.  BKO_DISK is the
# disk.
set -e -o pipefail
/usr/bin/deepin-installer-parted "$@"
for n in $(lsblk -lno KNAME "$BKO_DISK" | sort -u); do echo change >"/sys/class/block/$n/uevent"; done
for _ in $(seq 120); do
    sleep 0.5
    blank=$(lsblk -rno KNAME,TYPE,FSTYPE "$BKO_DISK" | awk '$2 != "disk" && $3 == "" { print $1 }')
    [ -n "$blank" ] || [ -e /run/udev/queue ] || break
done
if [ -n "$blank" ]; then echo "deepin-bootstrap: lsblk shows no filesystem type on" $blank >&2; exit 1; fi
if [ -e /run/udev/queue ]; then echo "deepin-bootstrap: udev is still busy after a minute" >&2; exit 1; fi
# Still no swap but the disk's (generate_fstab takes the first lsblk shows).
nodes=$(lsblk -lnpo NAME "$BKO_DISK")
other=$(lsblk -rnpo NAME,FSTYPE | awk '$2 == "swap" { print $1 }' | { grep -vxF "$nodes" || true; })
if [ -n "$other" ]; then echo "deepin-bootstrap: lsblk shows swap off $BKO_DISK:" $other >&2; exit 1; fi
EOF
chmod 755 "$R/run/bko-bin/deepin-installer-parted"
# Read by every bash the hooks start (BASH_ENV), also in /target, where /run
# is bound: the jobs run under bash -e, which says nothing about the command
# it stopped at.  Only for hook_manager.sh and the jobs, by their names.
cat >"$R/run/bko-hook-env" <<'EOF'
case $0 in
*/hook_manager.sh|*.job)
    bko_err() { echo "BKO-ERR $1 $2:$3: ${4%%$'\n'*}" >&2; }
    set -E
    trap 'bko_err $? "${BASH_SOURCE[0]}" $LINENO "$BASH_COMMAND"' ERR ;;
esac
EOF
cat >"$R/run/bko-run-hooks.sh" <<'EOF'
set -e
source /usr/share/deepin-installer/tools/scripts/init_environment.sh >/dev/null
source "$DI_INSTALL_TOOLS_DIR_ENV/scripts/function_include.sh"
mkdir -p /var/log/deepin-installer
export BKO_DISK=$1 PATH=/run/bko-bin:$PATH
export BASH_ENV=/run/bko-hook-env
IFS=';' read -ra steps <<<"$(installer_get DI_HOOKS_LIST)"
for d in "${steps[@]}"; do
    [ -d "$d" ] || continue
    # QDir::entryInfoList's default order: by name, case ignored (Qt folds to
    # lower case, so _ sorts before letters; sort -f folds to upper), no
    # hidden files.
    while IFS= read -r job; do
        echo "BKO-HOOK ${job#$DI_INSTALL_TOOLS_DIR_ENV/}"
        # Its stdin is /dev/null, not the rest of this loop's list.
        bash "$DI_INSTALL_TOOLS_DIR_ENV/scripts/hook_manager.sh" "$job" </dev/null || { echo "BKO-HOOK-FAILED $job"; exit 1; }
    done < <(find "$d" -mindepth 1 -maxdepth 1 ! -name '.*' | awk '{ print tolower($0) "\t" $0 }' | LC_ALL=C sort | cut -f2-)
done
echo BKO-HOOKS-OK
EOF
t0=$(date +%s)
rc=0
HOOKS_BEGUN=yes
in_r bash /run/bko-run-hooks.sh "$DISK" 2>&1 | tee "$W/hooks.log" || rc=$?
echo "the hooks took $(( $(date +%s) - t0 )) s"
grep -qx BKO-HOOKS-OK "$W/hooks.log" || die "the installer's hooks didn't finish (exit $rc): $(grep -m1 BKO-HOOK-FAILED "$W/hooks.log" || tail -n 3 "$W/hooks.log")"

step "the installed system as the installer left it mounted"
T=$R/target
findmnt -rn "$T" >/dev/null && findmnt -rn "$T/persistent" >/dev/null && findmnt -rn "$T/etc" >/dev/null ||
    die "the installer left no /target with /persistent and /etc mounted"
grep -qx 'ID=deepin' "$T/usr/lib/os-release" || die "/target isn't deepin"
[[ ! -e $R/run/bko-deepin-password ]] || die "user_config/01_bko_password didn't take the user's password"
if [[ $LUKS == yes ]]; then
    [[ $(blkid -o value -s TYPE "$(part 3)") == crypto_LUKS ]] || die "$(part 3) isn't LUKS"
    cryptsetup open --test-passphrase --key-file "$KEY" "$(part 3)" || die "$KEY doesn't open $(part 3)"
    crypttab_ok "$CRYPT_MAP" <"$T/etc/crypttab" || die "crypttab isn't the installer's one line: $(cat "$T/etc/crypttab")"
    # before_chroot/02_zz_bko_scrub cleared it before the config was copied;
    # once more here, in case anything wrote it back.
    in_r deepin-installer-config set "/target$CONF" "" DI_CRYPT_PASSWORD ""
fi
# Every swap of the installed fstab is on DISK (the guard before the erase).
disk_nodes=$(lsblk -lnpo NAME "$DISK" | xargs -r -n 1 readlink -f)
for spec in $(fstab_swaps <"$T/etc/fstab"); do
    case $spec in
    UUID=*) dev=$(blkid -U "${spec#UUID=}" 2>/dev/null || true) ;;
    LABEL=*) dev=$(blkid -L "${spec#LABEL=}" 2>/dev/null || true) ;;
    *) dev=$spec ;;
    esac
    [[ -n $dev ]] && grep -qxF "$(readlink -f "$dev")" <<<"$disk_nodes" || die "the installed fstab's swap $spec isn't on $DISK"
done
# Nothing of the rescue's kernel (its modules are bound into the live root).
traces=$(kernel_traces "$T" "$KREL")
[[ -z $traces ]] || die "the installed system has traces of the rescue's kernel $KREL: $(echo $traces)"
# 14_zz_bko_target's file goes (the GUI's install has none), and the
# rescue's own command line (delete_boot_1's fresh /proc) left no nomodeset.
rm -f "$T/etc/default/grub.d/99-bko-no-os-prober.cfg"
! grep -qw nomodeset "$T/etc/default/grub" || die "the installed /etc/default/grub has nomodeset, from the rescue's command line"
rh=$(root_home <"$T/etc/fstab")
install -d -m 700 "$T$rh/.ssh"
# umask 077 too: not every install(1) creates the file with -m's mode.
(umask 077
 install -m 600 "$KEYS/authorized_keys" "$T$rh/.ssh/authorized_keys"
 install -m 600 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key")
install -m 644 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
[[ -x $T/usr/sbin/sshd ]] || die "openssh-server isn't installed in the target"
systemctl --root="$T" enable ssh.service
avahi=$(systemctl --root="$T" is-enabled avahi-daemon.service 2>&1 || true)
[[ $avahi == enabled ]] || systemctl --root="$T" enable avahi-daemon.service
install -d -m 700 "$T/var/log/bko-deepin-install"
(umask 077; install -m 600 "$W/hooks.log" "$T/var/log/bko-deepin-install/hooks.log")
# The user's password, and with --luks the passphrase (and the base64 the
# config held), in no file of the installed system's /etc, logs, /boot,
# root's home, overlay layers or ostree repos (bare repos keep file objects
# as plain files; the ostree step commits the target before user_config).
(umask 077; {
    tr -d '\n' <"$pwfile"; echo
    if [[ $LUKS == yes ]]; then cat "$KEY"; echo; base64 -w 0 <"$KEY"; echo; fi
} >"$W/leak")
leaks=$(grep -rlaF -f "$W/leak" "$T/etc" "$T/var/log" "$T/boot" "$T$rh" "$T/persistent/overlay" \
    "$T/ostree" "$T/persistent/ostree" 2>/dev/null || true)
rm -f "$W/leak"
[[ -z $leaks ]] || die "a secret (the user's password or the LUKS passphrase) is in: $leaks"

step "facts"
sed -n 's/^PRETTY_NAME=//p' "$T/usr/lib/os-release"
echo "hostname: $(cat "$T/etc/hostname"); root's home: $rh; kernel: $(ls "$T/usr/lib/modules" | tr '\n' ' ')"
sfdisk -d "$DISK"
lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,MOUNTPOINTS "$DISK"
if [[ $LUKS == yes ]]; then
    cryptsetup luksDump "$(part 3)" | grep -E '^(Version|Label|UUID)|cipher:|PBKDF:|Memory:|Iterations:|^Tokens:|usec|^\s+[0-9]+: (luks2|pbkdf2|usec)' || true
    lvs -o lv_name,vg_name,lv_size,lv_uuid --units m "$VG" || true
fi
cat "$T/etc/fstab"
[[ ! -s $T/etc/crypttab ]] || cat "$T/etc/crypttab"
grep -E '^\s*linux\s' "$T/boot/grub/grub.cfg" | head -n 4 || true
grep -oE "^\s*(menuentry|submenu) '[^']*'" "$T/boot/grub/grub.cfg" || true
grep -E '^GRUB_CMDLINE_LINUX' "$T/etc/default/grub" || true
cat "$T/usr/share/initramfs-tools/conf.d/persistent_uuid.conf" 2>/dev/null || true
cat "$T/persistent/ostree/data/status.list" 2>/dev/null || true
chroot "$T" deepin-immutable-ctl admin status 2>&1 | head -n 30 || true
(cd "$T/boot/efi" && find . -type f | sort | xargs -d '\n' sha256sum)
for u in ssh.service avahi-daemon.service deepin-installer.service deepin-installer-first-boot.service deepin-installer-extra.service; do
    echo "$u: $(systemctl --root="$T" is-enabled "$u" 2>&1 || true)"
done
efibootmgr -v | grep -Ev '^ +(dp|data):' | grep -iE '^Boot(Current|Next|Order)|deepin'
order=$(efibootmgr | sed -n 's/^BootOrder: //p')
entry=$(efibootmgr -v | nvram_entry)
[[ -n $entry ]] || die "grub-install made no NVRAM entry for \\EFI\\deepin\\shimx64.efi"
[[ ${order%%,*} == "$entry" ]] || die "Boot$entry (deepin) isn't first in BootOrder: $order"
echo "NVRAM: Boot$entry deepin, first in BootOrder"

# The last check.  /target is mounted as the next boot mounts it: delete_boot_1
# ran deepin-immutable-mount-root, the initramfs's own script, for the
# deployment that boots (in run 5 the same base, layer and upper dirs as on
# the booted system).  The directories under its mounts are seen through plain
# binds of Roota and _dde_data.
step "the installed system as a user who isn't root sees it"
mount --bind "$T" "$W/roota"
mount --bind "$T/persistent" "$W/data"
mapfile -t dirs < <(open_dirs "$T" "$W/roota" "$W/data")
closed=$(closed_dirs "${dirs[@]}")
umount "$W/roota"
umount "$W/data"
[[ -z $closed ]] || die "only root can enter these directories of the installed system, or they aren't there:
$closed"
# What failed on x13: dbus-daemon, started by a user who isn't root.
chroot "$T" /usr/bin/setpriv --reuid=65534 --regid=65534 --clear-groups /bin/sh -ec \
    '/usr/bin/true; /usr/bin/dbus-daemon --version >/dev/null; test -r /etc/passwd; ls /usr/bin /etc /opt /var/lib >/dev/null' ||
    die "a user who isn't root (uid 65534) can't run programs in the installed system"
echo "${#dirs[@]} directories are open to everyone, and uid 65534 runs dbus-daemon --version"

step "taking the chroot away"
(umask 077; install -m 600 "$W/hooks.log" /var/log/bko-deepin-install.log 2>/dev/null) || true
cleanup
trap - EXIT
[[ ! -e /dev/mapper/$CRYPT_MAP ]] || die "$CRYPT_MAP is still open"
sync
echo BKO-DEEPIN-INSTALL-OK
