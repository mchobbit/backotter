#!/usr/bin/env bash
# Rehearse centos-bootstrap.sh end to end in QEMU (first run 2026-12-12 on
# copland: docs/design/centos.md "First rehearsal").  The rescue system, booted from a
# fake mybig512 (the rescue image's partitions 1-3 and an XFS partition 4
# labelled mybig512 at 16 GiB, as the A100's drive is since 2026-12-06,
# so its disk reads as ISO 9660 as a whole), kexecs CentOS Stream 10's
# Anaconda with the kickstart, which installs onto a blank NVMe disk from the
# DVD ISO on that drive, "Standard Partition" with "Encrypt my data": three
# LUKS2 volumes (/ and /home xfs, swap) with one passphrase; the disk then
# boots from NVRAM, its passphrase typed; then BackShot1's bs1-adopt (family
# S: crypttab's key field the drive's key, for all three volumes), a boot
# with nothing typed, and one without the drive.  On a KVM host, as an
# ordinary user, under testvm's cmp-run.sh --reserve (CLAUDE.md's farm
# rules; no network needed past QEMU's user network: the DVD has it all):
#
#   centos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO CentOS-Stream-10-20261207.0-x86_64-dvd1.iso (its size and
# sha256 are checked by centos-bootstrap.sh).  WORK_DIR gets the keys (a
# fresh disk-passphrase: 24 lower-case letters and digits, which QEMU's
# sendkey names as themselves, no final newline), OVMF's variables, console
# and installer logs, screendumps.  DISK_DIR=DIR (default WORK_DIR) gets the
# big files: the NVMe disk (80 GiB sparse, serial BKOCENTEST: past the 50
# GiB Anaconda's automatic partitioning wants before it makes /home) and the
# fake mybig512 (32 GiB sparse, serial BKOMYBIG512; ~11 GiB written: the
# ISO).  The firmware is OVMF's Secure Boot build with an empty store, so
# Secure Boot is off but supported, as on the A100.  8 GiB of RAM, as
# the A100 has; -cpu host (CentOS Stream 10 needs x86-64-v3).  Four
# boots:
#
#   rescue  the fake mybig512 (booted) and the blank disk: the drive mounted
#           and staged over SSH as mybig512 is (the script and the ISO in
#           backshot1/centos/, the keys in backshot1/keys/); a wrong serial
#           and the drive's own serial refused; --dry-run (loads the
#           installer's kernel and unloads it: BKO-CENTOS-KEXEC-DRY, the
#           disk still blank); then the real run (BKO-CENTOS-KEXEC), and the
#           installer, watched through Anaconda's virtio log port
#           (anaconda-rescue.log), until it reboots (QEMU -no-reboot: QEMU
#           exits).  On a timeout, the installer's /tmp logs over its sshd
#           (root, the client key) into installer-*.txt: every run here
#           passes --installer-sshd, which the A100's run never does
#           (the installer's root has an empty password; QEMU forwards the
#           port on the host's loopback only).  Lines of the installer's log
#           that name the drive's disk with an error go to
#           installer-drive-errors.txt (the stage2 blivet risk of a hybrid-ISO
#           drive, docs/design/centos.md).
#   centos  the disk and the drive, from NVRAM, the passphrase typed on the
#           keyboard (Plymouth) until root's SSH answers with the fixed host
#           key; then: the boot finished with no failed unit (two stock
#           failures excused, each on its own evidence: no_failed_unit);
#           CentOS Stream 10; the host name; getenforce Enforcing and no
#           AVC, USER_AVC or SELINUX_ERR this boot; Anaconda's layout (GPT;
#           a vfat ESP of 500 to 600 MiB at /boot/efi and an xfs /boot of 2
#           GiB, neither encrypted; /, /home and the swap each on its own
#           LUKS2 partition of the disk, opened as luks-<its UUID> (/home
#           may be gpt-auto's "home"), / and /home xfs, the swap in use;
#           five partitions, no LVM); crypttab EL10's three lines exactly
#           (tab_installed: discard, and on the root's line Anaconda's
#           x-initrd.attach and kdump's link-volume-key);
#           systemd-gpt-auto-generator's systemd-cryptsetup@home.service for
#           /home's partition (generator.late) beside crypttab's, and which
#           of the two names /home is open as (home-race.txt: the race,
#           docs/design/centos.md "Rehearsal 2"); BLS entries and
#           rd.luks.uuid=luks-<the root's UUID> on the command line;
#           dracut's systemd and crypt modules in the running initramfs; the
#           ESP's EFI/centos shim, GRUB and grub.cfg and EFI/BOOT/BOOTX64.EFI;
#           the firmware booted \EFI\centos\shimx64.efi; graphical.target and
#           gdm; sshd, avahi-daemon and firewalld (ssh and mdns) running;
#           root's password locked; tester in wheel, /root/tester-password
#           600; /root/anaconda-ks.cfg with autopart --type=plain
#           --encrypted and no passphrase; no /root/original-ks.cfg; the
#           SELinux labels of BackShot1's files as the policy has them; the
#           passphrase in no file of /etc, /root, /boot or /var/log; the
#           drive's install-*/RESULT BKO-CENTOS-INSTALL-OK, the %post's
#           BKO-CENTOS-POST-OK in its logs, the passphrase not in them;
#           every RPM on the ISO (BaseOS and AppStream: ISO_RPMS) signed by
#           the CentOS Official key (fingerprint pinned below: CentOS
#           publishes no signature for the ISO itself; a count that isn't
#           ISO_RPMS is a HARNESS line, not a pass).  Then BackShot1's scripts staged on the drive as
#           `backshot1 stage` does (bs1.conf: centest, BKOCENTEST, mybig512);
#           bs1-adopt (sshd -T lets root in by key; the record family S,
#           dracut, the volumes luks-<UUID>:<UUID>:S for / and the swap and
#           home:<UUID>:S for /home, renamed=home:<UUID>:luks-<UUID>, the
#           key on mybig512's XFS; each crypttab line the drive's key, its
#           options kept and keyfile-timeout=30s added, /home's renamed
#           home, gpt-auto's name, so that crypttab's unit replaces
#           gpt-auto's; the remade initramfs's crypttab gives the
#           root's and the swap's volumes the drive's key, and under SELinux
#           it makes /run/systemd/cryptsetup/keydev-home, /home's key drive
#           directory, which the booted system's generator may not make);
#           bs1-adopt again
#           (nothing changed or remade); the passphrase in neither log
#   centos-drive    the disk and the drive, nothing typed: it answers; /home
#                   open as home, by crypttab's systemd-cryptsetup@home
#                   (/run/systemd/generator), with its keydev; bs1-verify
#                   --unlock says UNLOCK=drive, each volume (home for
#                   /home) drive
#   centos-nodrive  the disk alone: the passphrase typed after the 30 s
#                   keyfile-timeout, bs1-verify --unlock (from a copy in
#                   /run) says each volume (home for /home) was typed; the
#                   passphrase in no file of /etc, /root, /var/log or /boot;
#                   then bs1-adopt --luks-off (from /run too): crypttab as
#                   the installer left it, no /etc/backshot1 and no
#                   98backshot1-keydev dracut module
#
# The drive and nodrive boots check again that the boot finished with no
# failed unit (mcelog excused as above, gpt-auto's race no more), / on
# /dev/mapper/luks-<UUID>, /home on /dev/mapper/home, and the firmware booted
# \EFI\centos\shimx64.efi.  Keys typed after the volumes opened land in
# GDM (a failed login, logged without the text).
#
# A boot whose SSH never answers (rescue aside) leaves its probe's ssh
# errors in ssh-probe-NAME.log, a last screendump screen-NAME-timeout.png,
# QEMU's slirp table in usernet-NAME.txt (does the guest hold its lease?),
# and screen-NAME-details.png: Plymouth's details view after an Esc, with
# systemd's status lines (what the boot waits for).
#
# TARGET_BUS=virtio puts the internal disk on virtio-blk (serial BKOCENTEST
# still, /dev/vda: partitions vda1 to vda5) instead of NVMe; the install is
# the same.
#
# KEEP_SCREEN_ON=CONNECTOR[,CONNECTOR] passes --keep-screen-on to
# centos-bootstrap.sh (each of its runs here), and boot 2 then checks what it
# leaves on the installed system (screen-on.txt): each video= argument and
# consoleblank=0 once in /proc/cmdline and in the running kernel's BLS entry,
# and no other; idle-delay 0 and sleep-inactive-ac-type 'nothing' for the
# running greeter (its processes have the gdm database open, and gsettings in
# their environment says so) and for tester; /etc/dconf labelled as the
# policy has it.  QEMU has no HDMI-A-1: the kernel ignores a video=
# for a connector that isn't there, and the picture is not tested.  Not with
# GUEST_OUT, whose guest is the plain install.
#
# BS1_KEXEC=1 rehearses BackShot1's driver for an installer started by kexec:
# the install is made by the real `backshot1` of this tree, run on this host,
# as BackShot1All's row bs-centos has it (rows.json's script, arguments,
# markers and limits; only --input is ISO's path here, not HOST:/PATH), and
# the VM restarts from the installer into the installed system by itself.
# BS1_KEXEC=only stops after that part.  The boots are then:
#
#   rescue  staged as above, but in the row's backshot1/bootstrap/bs-centos/
#           (so the driver finds the ISO there by its SHA-256, and doesn't
#           copy it); the refusals and --dry-run as above.  No run here has
#           --installer-sshd: BackShot1All's hasn't, and the installer's only
#           way out is the virtio log port.  Then, by the driver:
#           - wait-install before any bootstrap, and a bootstrap with another
#             disk's serial: refused, the disk still blank;
#           - an older install-*/RESULT that passed is put on the drive, and
#             a BootNext naming the stick in the NVRAM: both must not count;
#           - bootstrap --kexec: exit 0, KEXEC=seen, BootNext deleted, the
#             script's last line BKO-CENTOS-KEXEC;
#           - wait-install, started at once: the installer runs, QEMU says
#             RESET (resets-rescue.log), and only then the passphrase is
#             typed; exit 0, the one new install-*, RESULT
#             BKO-CENTOS-INSTALL-OK.  Nothing else of this script asks the VM
#             over SSH meanwhile.  BootCurrent is Anaconda's entry, first in
#             BootOrder;
#           - wait-install again: the same; with another --result: refused;
#             bootstrap again: refused (exit 3), as the installed system is up.
#           In this boot the stick has no bootindex, so the firmware goes by
#           its NVRAM at each start: the stick while the disk is blank, then
#           Anaconda's entry, with the stick still in.  With a bootindex OVMF
#           would put the stick first again after the install
#   stick   the stick put first by a bootindex, on a copy of the NVRAM:
#           wait-install's other ending.  It must say that the installer
#           passed but the machine is on its stick again, and exit 1
#   centos, centos-drive, centos-nodrive as above (not with "only")
#
# The driver's output is in WORK_DIR/driver/logs/bs-centos/NN-STEP.log, as
# BackShot1All names it.  It reaches this run's VM and nothing else: its
# environment is made anew (env -i) with a state, locks, home and keys of its
# own in WORK_DIR/driver; BS1_HOST, so no name is looked up and no sweep for
# the installed system made; the conf's disk is BKOCENTEST, which every step
# checks first; the keys are this run's, the host key pinned.  Its ssh is a
# wrapper that takes root@ and backotter@127.0.0.1 alone (ssh-calls.log) and
# adds the port; its ping sends nothing, and its arp knows one machine, the VM.
# NOT rehearsed: g3's STICK_SWITCH.  QEMU's stick has no switch, and OVMF
# follows the NVRAM with the stick in, which g3's firmware doesn't; the conf
# leaves it unset.  Not with GUEST_OUT.  KEEP_SCREEN_ON is the row's.
#
# GUEST_OUT=DIR (TARGET_BUS virtio, its default then) builds HoltTest1's
# guest instead: DIR is ~/backotter-work/vms/centos on the one host that has
# it (the user's OS-branch exception, as AlmaLinux's: not in the vm-store,
# docs/design/centos.md "HoltTest guest").  On virtio because EL's dracut is
# host-only: an NVMe install's images have no virtio_blk, and ht1.sh's boots
# are virtio.  The firmware is vm-run --uefi --no-secure-boot's
# (OVMF_CODE_4M.fd on a plain q35, no SMM), so Anaconda's NVRAM entry is
# made in the variable store that ht1.sh boots the guest on.  The NIC is
# vm-run's too, in every boot: QEMU's -nic (the board places it, behind the
# VGA, whatever devices follow), not NIC_SLOT's -device, because Anaconda's
# connection is bound to the installer's name for the NIC (see NIC_SLOT).
# The boots: rescue as above; centos without the drive, with the guest's 4
# GiB (vm-run-options' --memory: GNOME, and kdump's reservation), the
# passphrase typed, with boot 2's checks but the drive's (its
# install-*/RESULT and the ISO's RPM signatures: the %post's --erroronfail
# stops the install without BKO-CENTOS-POST-OK anyway) and BackShot1's
# (HoltTest restores the installer's system), and Anaconda's connection
# checked to be bound to the NIC this boot has; no centos-drive or
# centos-nodrive boot.  Then the store read back (the "CentOS Stream" entry
# for \EFI\centos\shimx64.efi, ht1.sh's GV_ENTRY) and a clean power-off,
# and DIR gets, as ht1.sh reads a guest's folder (DIR's name is the guest's):
#   NAME.qcow2       the installed disk, after that one boot
#   uefi-vars.fd     OVMF's variables, with "CentOS Stream"
#                    (EFI/BOOT/BOOTX64.EFI, shim's fallback, is on the ESP too)
#   vm-run-options   --uefi --no-secure-boot --memory 4096
#   id_ed25519{,.pub}  root's login key (the kickstart's authorized_keys)
#   luks-passphrase  the volumes' passphrase, as typed (no final newline)
# DIR must not exist; it is made as DIR.part and renamed at the end.
#
# Prints PASS and exits 0 if all of that held.  A HARNESS line is the
# rehearsal's own fault (a check that couldn't run), and fails it too.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: centos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2994}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOCENTEST HOST=centest
SIZE=80G                        # the target disk
BIG=mybig512 BIG_SERIAL=BKOMYBIG512 BIG_GIB=16
INSTALL_TIMEOUT=${INSTALL_TIMEOUT:-5400}
# The CentOS Official key (centos.org/keys), which signs CentOS Stream 10's
# packages, and the ISO's RPMs (BaseOS/Packages 964, AppStream/Packages
# 4739: counted on the pinned ISO, 2026-12-12; every RPM it has is there).
CENTOS_KEY_FPR=99DB70FAE1D7CE227FB6488205B555B38483C65D
ISO_RPMS=5703
B=/mnt/bs1-backup               # where the rescue has the drive, as backshot1's $DRIVE
P=$B/backshot1/centos
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "centos-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
harness() { echo "  HARNESS  $1"; fails+=("HARNESS: $1"); }
GUEST_OUT=${GUEST_OUT:-}
TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}
GUEST_MEM=4096                  # the guest's memory under vm-run (vm-run-options' --memory), in MiB
# target_dev BUS: "TDEV PP" for the internal disk on BUS: its name, and its
# partitions' prefix (PP1 the ESP, PP2 /boot, PP3 to PP5 the LUKS2
# volumes), as the rescue, the installer and the installed system all name
# it (the drive is USB).
target_dev() {
    case $1 in
    nvme) echo "nvme0n1 /dev/nvme0n1p" ;;
    virtio) echo "vda /dev/vda" ;;
    *) return 1 ;;
    esac
}
# guest_out_ok DIR: DIR can be made a guest's folder: a plain guest name,
# and neither DIR nor DIR.part there yet.
guest_out_ok() {
    [[ $(basename "$1") =~ ^[a-z0-9][a-z0-9._-]*$ ]] || { echo "GUEST_OUT $1: its name isn't a plain guest name" >&2; return 1; }
    [[ ! -e $1 && ! -L $1 ]] || { echo "GUEST_OUT $1 exists already: move it away first" >&2; return 1; }
    [[ ! -e $1.part && ! -L $1.part ]] || { echo "GUEST_OUT: $1.part is left from an earlier run: remove it first" >&2; return 1; }
}
# guest_dir DISK VARS KEYS PASS DIR: ht1.sh's guest folder DIR (NAME, DIR's
# name): NAME.qcow2 from DISK, uefi-vars.fd from VARS, vm-run-options, root's
# key KEYS/id_ed25519{,.pub}, luks-passphrase from PASS; made in DIR.part,
# then renamed.
guest_dir() {
    local disk=$1 vars=$2 keys=$3 pass=$4 out=$5 tmp name
    name=$(basename "$out") tmp=$out.part
    guest_out_ok "$out" || return 1
    mkdir -p "$(dirname "$out")" && mkdir -m 755 "$tmp" || return 1
    qemu-img convert -O qcow2 "$disk" "$tmp/$name.qcow2" &&
        install -m 644 "$vars" "$tmp/uefi-vars.fd" &&
        echo "--uefi --no-secure-boot --memory $GUEST_MEM" >"$tmp/vm-run-options" &&
        install -m 600 "$keys/id_ed25519" "$tmp/id_ed25519" &&
        install -m 644 "$keys/id_ed25519.pub" "$tmp/id_ed25519.pub" &&
        install -m 600 "$pass" "$tmp/luks-passphrase" &&
        mv "$tmp" "$out"
}
tdev=$(target_dev "$TARGET_BUS") || die "TARGET_BUS=$TARGET_BUS: nvme or virtio"
read -r TDEV PP <<<"$tdev"
if [[ -n $GUEST_OUT ]]; then
    [[ $TARGET_BUS == virtio ]] || die "GUEST_OUT needs TARGET_BUS=virtio: EL's dracut is host-only, so an NVMe install boots on NVMe only"
    [[ $GUEST_OUT == /* ]] || GUEST_OUT=$PWD/$GUEST_OUT
    guest_out_ok "$GUEST_OUT" || exit 1
fi
# BS1_KEXEC: BackShot1All's row, run by the real driver (the header).
BS1_KEXEC=${BS1_KEXEC:-}
ROW=bs-centos
# row_args WHAT: from rows.json's ROW, one a line: the arguments of
# `backshot1 bootstrap` (WHAT bootstrap) and of `wait-install` (wait) as
# bs1-all's half_I and wait_install make them, with ISO for the input; or the
# script's last line and the installer's RESULT (markers), or
# --keep-screen-on's connectors (screen).
row_args() {
    python3 -B -c 'import json, os, sys
what, rows, rid, serial, iso = sys.argv[1:]
r = next(x for x in json.load(open(rows))["rows"] if x["id"] == rid)
b, limit = r["bootstrap"], r["bootstrap"].get("limit_min", 120)
if what == "bootstrap":
    if [i["name"] for i in b["inputs"]] != [os.path.basename(iso)]:
        sys.exit("%s has other inputs than %s" % (rid, iso))
    out = [rid, b["script"], "--erase-serial", serial]
    for w in b.get("with", []):
        out += ["--with", w]
    out += ["--input", iso, "--ok", b["ok"], "--kexec", "--limit", str(limit), "--", *b["args"]]
elif what == "wait":
    out = [rid, "--result", b["kexec_result"], "--limit", str(limit + (90 if r.get("first_boot_typed") else 10))]
elif what == "markers":
    out = [b["ok"], b["kexec_result"]]
else:
    a = b["args"]
    out = [a[a.index("--keep-screen-on") + 1]] if "--keep-screen-on" in a else []
print("\n".join(out))' "$1" "$HERE/backshot1/bs1-all/rows.json" "$ROW" "$SERIAL" "$ISO"
}
case $BS1_KEXEC in
'') ;;
1 | only)
    [[ -z $GUEST_OUT ]] || die "BS1_KEXEC isn't for GUEST_OUT: HoltTest's guest is the plain install"
    P=$B/backshot1/bootstrap/$ROW
    [[ $ISO == /* ]] || ISO=$PWD/$ISO
    { row=$(row_args bootstrap) && mapfile -t BOOT_ARGS <<<"$row" && row=$(row_args wait) && mapfile -t WAIT_ARGS <<<"$row" &&
        row=$(row_args markers) && mapfile -t MARKS <<<"$row" && row=$(row_args screen); } || die "can't read $ROW in bs1-all's rows.json"
    [[ -z ${KEEP_SCREEN_ON:-} || $KEEP_SCREEN_ON == "$row" ]] || die "KEEP_SCREEN_ON=$KEEP_SCREEN_ON: with BS1_KEXEC it is the row's, \"$row\""
    KEEP_SCREEN_ON=$row
    ;;
*) die "BS1_KEXEC=$BS1_KEXEC: 1 or only" ;;
esac
# KEEP_SCREEN_ON, checked by centos-bootstrap.sh's own rule before anything
# is made (it ends up in a command line on the rescue).
KEEP_SCREEN_ON=${KEEP_SCREEN_ON:-}
screen_want=()                  # the kernel arguments it must leave
if [[ -n $KEEP_SCREEN_ON ]]; then
    [[ -z $GUEST_OUT ]] || die "KEEP_SCREEN_ON isn't for GUEST_OUT: HoltTest's guest is the plain install"
    rule=$(sed -n '/^check_connectors() {/,/^}/p' "$HERE/centos-bootstrap.sh")
    [[ -n $rule ]] || die "centos-bootstrap.sh has no check_connectors"
    eval "$rule"
    check_connectors "$KEEP_SCREEN_ON"
    for c in ${KEEP_SCREEN_ON//,/ }; do screen_want+=("video=$c:1920x1080@60e"); done
    screen_want+=(consoleblank=0)
fi
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
KEYSPEC=/backshot1/keys/disk-passphrase:LABEL=$BIG
# The record's fields as the rehearsal prints them (run on the guest after
# sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must have written
# (want_record ROOT HOME SWAP, the three volumes' UUIDs): family S, dracut,
# the key on the drive's XFS; the volumes in the record's (disk) order, so
# compared as a set (rec_volumes).
# /home's volume is named home, gpt-auto's name for it (bs1-luks
# lk_ga_volume), and the record's renamed says so.
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes label=$label path=$path fstype=$fstype renamed=${renamed:-}"'
want_record() {
    local v
    v=$(for u in "$@"; do if [[ $u == "$2" ]]; then echo "home:$u:S"; else echo "luks-$u:$u:S"; fi; done | LC_ALL=C sort | paste -sd ' ' -)
    echo "family=S generator=dracut volumes=$v label=$BIG path=/backshot1/keys/disk-passphrase fstype=xfs renamed=home:$2:luks-$2"
}
# rec_sorted LINE: the record line with its volumes sorted.
rec_sorted() {
    local line=$1 v
    v=${line#*volumes=}; v=${v%% label=*}
    printf '%s\n' "${line%%volumes=*}volumes=$(tr ' ' '\n' <<<"$v" | LC_ALL=C sort | paste -sd ' ' -) label=${line#* label=}"
}
# tab_opts UUID ROOT_UUID: the options EL10's installer leaves on a volume's
# crypttab line (rehearsal 2): Anaconda's discard; on the root's line also
# Anaconda's x-initrd.attach (its storage module adds it to the volume
# holding /) and kdump-utils' link-volume-key (the kdump addon runs
# `kdumpctl setup-crypttab` before %post, so that kdump.service finds the
# root's volume key in root's keyring).
tab_opts() {
    if [[ $1 == "$2" ]]; then echo "discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-$1"
    else echo discard
    fi
}
# tab_installed FILE ROOT HOME SWAP: crypttab FILE (the three volumes' LUKS
# UUIDs) is EL10's three lines, "luks-U UUID=U none OPTIONS", in any order,
# and nothing else but comments.
tab_installed() {
    local f=$1 u want=''
    for u in "${@:2}"; do want+="luks-$u UUID=$u none $(tab_opts "$u" "$2")"$'\n'; done
    [[ "$(grep -v -e '^#' -e '^[[:space:]]*$' "$f" | LC_ALL=C sort)" == "$(printf '%s' "$want" | LC_ALL=C sort)" ]]
}
# want_crypttab_line UUID ROOT_UUID [NAME]: crypttab's line for the volume
# after bs1-adopt: named NAME (luks-UUID; /home's: home), the drive's key, the
# installer's options kept, keyfile-timeout=30s last; tab-separated as
# bs1-luks's lk_tab_edit writes it.
want_crypttab_line() { printf '%s\tUUID=%s\t%s\t%s,keyfile-timeout=30s' "${3:-luks-$1}" "$1" "$KEYSPEC" "$(tab_opts "$1" "$2")"; }
# vols_plain FILE: VOLS_SH's output is Anaconda's plain layout: three lines,
# /, /home and swap, each on its own partition of the internal disk (PP), LUKS2,
# opened as luks-<its UUID>; / and /home xfs, the swap swap.  /home may be
# open as "home" instead: systemd-gpt-auto-generator's name for a LUKS
# partition of the Linux /home type, which blivet gives /home's; before
# bs1-adopt, its unit and crypttab's race for the partition at each boot
# (docs/design/centos.md, "Rehearsal 2").
vols_plain() {
    [[ $(wc -l <"$1" | tr -d ' ') == 3 ]] || return 1
    [[ $(awk '{ print $4 }' "$1" | sort -u | grep -c "^${PP}[0-9]*\$") == 3 ]] || return 1
    awk 'BEGIN { want["/"] = "xfs"; want["/home"] = "xfs"; want["swap"] = "swap" }
         !($1 in want) || $3 !~ /^[0-9a-f-]+$/ || ($2 != "luks-" $3 && !($1 == "/home" && $2 == "home")) || $5 != want[$1] || $6 != 2 { bad = 1 }
         { seen[$1] = 1 }
         END { exit bad || !(("/" in seen) && ("/home" in seen) && ("swap" in seen)) }' "$1"
}
# no_failed_unit FILE [HOME_UUID HOME_MAP]: the check that no unit failed
# (FILE: systemctl --failed's lines), with two stock failures excused, each
# only on its own evidence (the A100 has neither):
# - mcelog.service, where QEMU's -cpu host passes an AMD CPU and its journal
#   says mcelog refuses it.  EL's mcelog decodes Intel machine checks only:
#   on AMD family 0x17 and later it exits 1 ("AMD Processor family 25:
#   mcelog does not support this processor.  Please use the edac_mce_amd
#   module instead.", rehearsal 2 on copland's Ryzen 7 255).  On AMD
#   hardware its unit is skipped (ConditionPathExists=!/sys/module/
#   edac_mce_amd/initstate), but a VM loads no edac_mce_amd.  The A100's
#   Intel N100 runs it, so there it must not fail.
# - in boot 2 only, before bs1-adopt (HOME_UUID and HOME_MAP: /home's LUKS
#   UUID and the name it is open as; booted, for the later boots, passes
#   neither), the loser of the race for /home's partition between
#   crypttab's luks-<UUID> and gpt-auto's "home", when its journal says the
#   device was in use.  bs1-adopt names crypttab's line home, so from the
#   next boot one unit opens it.
no_failed_unit() {
    local f=$1 hu=${2:-} hmap=${3:-} vendor why lose u ex=() excused=''
    if cut -d' ' -f1 "$f" | grep -qxF mcelog.service; then
        vendor=$(on root "sed -n 's/^vendor_id[[:space:]]*:[[:space:]]*//p' /proc/cpuinfo | head -n 1" 2>/dev/null || true)
        why=$(on root 'journalctl -b -u mcelog.service --no-pager -o cat' 2>/dev/null || true)
        if [[ $vendor == AuthenticAMD && $why == *"mcelog does not support this processor"* ]]; then
            ex+=(mcelog.service)
            excused+=" (mcelog.service excused: the CPU is AuthenticAMD, which mcelog refuses)"
        fi
    fi
    lose=
    if [[ -n $hu && $hmap == home ]]; then lose=luks-$hu
    elif [[ -n $hu && $hmap == "luks-$hu" ]]; then lose=home
    fi
    u=systemd-cryptsetup@${lose//-/\\x2d}.service
    if [[ -n $lose ]] && cut -d' ' -f1 "$f" | grep -qxF "$u"; then
        why=$(on root "journalctl -b -u '$u' --no-pager -o cat" 2>/dev/null || true)
        if [[ $why == *"which is in use (already mapped or mounted)"* ]]; then
            ex+=("$u")
            excused+=" ($u excused: it lost /home's partition to $hmap, gpt-auto's and crypttab's race)"
        fi
    fi
    if ((${#ex[@]})); then
        EXCUSED="${ex[*]}" awk 'BEGIN { n = split(ENVIRON["EXCUSED"], e, " "); for (i = 1; i <= n; i++) x[e[i]] = 1 } !($1 in x)' "$f" >"${f%.txt}-unexcused.txt"
        f=${f%.txt}-unexcused.txt
    fi
    check "no unit failed: $(tr '\n' ' ' <"$f")$excused" test ! -s "$f"
}
# RPM_SIG_SH ISO FPR (as root on the installed system): every RPM in the
# ISO's BaseOS and AppStream checked against the key file of
# /etc/pki/rpm-gpg that holds the one key FPR, in a keyring of its own:
# "rpms=N ok=M" (M: those rpmkeys says "digests signatures OK" for, which
# with that key alone in the keyring means it signed them), then the first
# that aren't.  Not `rpmdb --initdb`: /usr/bin/rpmdb is rpmdb_exec_t, so
# root's unconfined_t enters the confined rpmdb_t, which may not write the
# user_tmp_t directory mktemp makes ("can't create transaction lock ...
# (Permission denied)", rehearsal 2, with no AVC: none is audited).
# rpmkeys is bin_t, so stays unconfined, and its first --import makes the
# database itself (tried on the image's rpm 4.19.1.1: 5703 of 5703 OK).
read -r -d '' RPM_SIG_SH <<'SH' || true
set -euo pipefail
iso=$1 fpr=$2
m=$(mktemp -d) r=$(mktemp -d) g=$(mktemp -d)
trap '{ umount "$m" && rmdir "$m"; } 2>/dev/null || true; rm -rf "$r" "$g"' EXIT
id=$(tr 'A-F' 'a-f' <<<"${fpr: -8}")
k=
for f in /etc/pki/rpm-gpg/RPM-GPG-KEY-centosofficial*; do
    [[ -z $k ]] || break
    [[ $(gpg --homedir "$g" --show-keys --with-colons "$f" 2>/dev/null | awk -F: '/^pub/ { n++ } /^fpr/ && !p { p = $10 } END { print n + 0, p }') == "1 $fpr" ]] && k=$f
done
[[ -n $k ]] || { echo "no key file holds the one key $fpr"; exit 1; }
echo "key: $k"
mount -o loop,ro "$iso" "$m"
rpmkeys --root "$r" --import "$k"
keys=$(rpmkeys --root "$r" --list | cut -d: -f1)
[[ $keys == "$id"-* && $keys != *$'\n'* ]] || { echo "the check's keyring holds ${keys:-nothing}, not $id alone"; exit 1; }
find "$m/BaseOS/Packages" "$m/AppStream/Packages" -name '*.rpm' | LC_ALL=C sort >"$r/all"
tr '\n' '\0' <"$r/all" | xargs -0 -n 256 rpmkeys --root "$r" --checksig >"$r/out" 2>&1 || true
sed -n 's/: digests signatures OK$//p' "$r/out" | LC_ALL=C sort -u >"$r/ok"
echo "rpms=$(wc -l <"$r/all" | tr -d ' ') ok=$(LC_ALL=C comm -12 "$r/all" "$r/ok" | wc -l | tr -d ' ')"
LC_ALL=C comm -23 "$r/all" "$r/ok" | head -n 5 | sed 's/^/not OK: /'
grep -v ': digests signatures OK$' "$r/out" | head -n 20 || true
SH
# rpm_check FILE: RPM_SIG_SH's output (FILE) checked: every RPM the ISO has
# signed.  A count that isn't ISO_RPMS (none: the check itself broke) is a
# HARNESS line, never a pass.
rpm_check() {
    local rpms='' ok=''
    read -r rpms ok < <(sed -n 's/^rpms=\([0-9][0-9]*\) ok=\([0-9][0-9]*\)$/\1 \2/p' "$1" | tail -n 1) || true
    if [[ $rpms != "$ISO_RPMS" ]]; then
        harness "the RPM check counted ${rpms:-no} RPMs on the ISO, not its $ISO_RPMS ($(grep -v '^key: ' "$1" | head -n 2 | tr '\n' ' '))"
    else
        check "every RPM on the ISO ($rpms, BaseOS and AppStream) is signed by the CentOS Official key: $ok OK" test "$ok" = "$rpms"
    fi
}
# SCREEN_SH ARG... (as root on the installed system): what --keep-screen-on
# left there, one fact a line: how often each ARG is in /proc/cmdline and in
# the running kernel's BLS entry, and how many video= and consoleblank= there
# are in all; whether the running greeter's gnome-shell and gsd-power have the
# gdm database open; the two settings as gsettings reads them in gsd-power's
# own environment, and as tester; what restorecon would relabel in /etc/dconf.
# Never in root's environment: its XDG_DATA_DIRS starts with root's own
# flatpak directory (/root/.local/share/flatpak/exports/share), where gdm may
# not look, and dconf then gives up on the profile ("Permission denied ...
# using the null configuration") and gsettings prints the schema's defaults.
read -r -d '' SCREEN_SH <<'SH' || true
set -uo pipefail
bls=$(ls /boot/loader/entries/*"$(uname -r)".conf)
words() { tr -s '[:space:]' '\n'; }
for a in "$@"; do
    echo "cmdline $a: $(words </proc/cmdline | grep -cxF -- "$a")"
    echo "bls $a: $(grep '^options[[:space:]]' "$bls" | words | grep -cxF -- "$a")"
done
echo "cmdline all: $(words </proc/cmdline | grep -cE '^(video|consoleblank)=')"
echo "bls all: $(grep '^options[[:space:]]' "$bls" | words | grep -cE '^(video|consoleblank)=')"
proc() { ps -u gdm -o pid=,comm= | awk -v n="$1" '$2 == n { print $1; exit }'; }
for _ in $(seq 60); do [[ -z $(proc gnome-shell) || -z $(proc gsd-power) ]] || break; sleep 1; done
genv=()
for n in gnome-shell gsd-power; do
    p=$(proc $n)
    echo "greeter $n: $([[ -n $p ]] && grep -q ' /etc/dconf/db/gdm$' "/proc/$p/maps" && echo "has the gdm database open" || echo "pid ${p:-none}, the gdm database not open")"
    [[ -z $p ]] || mapfile -d '' -t genv <"/proc/$p/environ"
done
# get USER KEY VAR=VALUE...: gsettings as USER with that environment alone
get() {
    local u=$1 k=$2
    shift 2
    echo "$u ${k##* }: $(cd / && runuser -u "$u" -- env -i "$@" gsettings get $k </dev/null 2>&1 | tail -n 1)"
}
for k in 'org.gnome.desktop.session idle-delay' 'org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type'; do
    if ((${#genv[@]})); then get gdm "$k" "${genv[@]}"; fi
    get tester "$k" HOME=/home/tester PATH="$PATH"
done
echo "relabel: $(restorecon -nRv /etc/dconf 2>&1 | tr '\n' ' ')"
SH
# screen_check FILE ARG...: SCREEN_SH's output (FILE) is as it must be.
screen_check() {
    local f=$1 a w u
    shift
    for a in "$@"; do
        check "$a once in /proc/cmdline and in the BLS entry" sh -c 'grep -qxF "cmdline $2: 1" "$1" && grep -qxF "bls $2: 1" "$1"' x "$f" "$a"
    done
    check "no other video= or consoleblank= in either" sh -c 'grep -qxF "cmdline all: $2" "$1" && grep -qxF "bls all: $2" "$1"' x "$f" "$#"
    for a in gnome-shell gsd-power; do
        check "the running greeter's $a has the gdm dconf database open" grep -qxF "greeter $a: has the gdm database open" "$f"
    done
    for u in gdm tester; do
        for w in "idle-delay: uint32 0" "sleep-inactive-ac-type: 'nothing'"; do
            check "$u's ${w/:/ is} ($(grep "^$u ${w%%:*}: " "$f" | head -n 1 | cut -c 1-120))" grep -qxF "$u $w" "$f"
        done
    done
    check "/etc/dconf is labelled as the policy has it ($(grep '^relabel: ' "$f" | cut -c 1-200))" grep -qxF "relabel: " "$f"
}
# VOLS_SH: on the installed system, one line per volume (/, /home, swap):
# MOUNT MAPPING LUKS_UUID PARTITION FSTYPE LUKS_VERSION.
VOLS_SH='for m in / /home swap; do
    if [ $m = swap ]; then s=$(swapon --show=NAME --noheadings --raw | head -n 1); else s=$(findmnt -nro SOURCE $m); fi
    s=$(readlink -f "$s"); p=$(lsblk -nrpso NAME,TYPE "$s" | awk "\$2 == \"part\" { print \$1; exit }")
    echo "$m $(lsblk -dnro NAME "$s") $(cryptsetup luksUUID "$p" 2>/dev/null) $p $(lsblk -dnro FSTYPE "$s") $(cryptsetup luksDump "$p" 2>/dev/null | sed -n "s/^Version:\s*//p")"
done'

mkdir -p "$W"
W=$(cd "$W" && pwd)
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
for t in qemu-system-x86_64 qemu-img sgdisk mkfs.xfs ssh-keygen openssl python3; do command -v $t >/dev/null || die "no $t"; done
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C centos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@centos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'centos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

# The fake mybig512: the rescue image (its key added) at the start, then, as
# docs/design/rescue-disk.md R4 made the real one, GPT's backup header moved
# to the end, partition 4 from 16 GiB (bko-backups) and new GUIDs in one
# sgdisk call, the image's hybrid MBR put back, and an XFS labelled mybig512
# in partition 4 (made apart and copied in: mkfs.xfs has no offset).
BIGRAW=$D/$BIG.raw
rm -f "$BIGRAW" "$D/$BIG.part" "$W/sector0"
cp --sparse=always "$IMG" "$BIGRAW"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$BIGRAW" "$K/id_ed25519.pub" >/dev/null
(( $(stat -c %s "$BIGRAW") < BIG_GIB * 1073741824 )) || die "$IMG is bigger than $BIG_GIB GiB"
truncate -s $((BIG_GIB * 2))G "$BIGRAW"
dd if="$BIGRAW" of="$W/sector0" bs=512 count=1 status=none
sgdisk -e -a 2048 -n 4:$((BIG_GIB * 2097152)):0 -t 4:8300 -c 4:bko-backups -G "$BIGRAW" >/dev/null
dd if="$W/sector0" of="$BIGRAW" bs=512 count=1 conv=notrunc status=none
truncate -s $((BIG_GIB * 1024 - 1))M "$D/$BIG.part"
mkfs.xfs -q -L "$BIG" "$D/$BIG.part"
dd if="$D/$BIG.part" of="$BIGRAW" bs=1M seek=$((BIG_GIB * 1024)) conv=notrunc,sparse status=none
rm -f "$D/$BIG.part"
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=centos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=centos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# The installer's sshd has a host key of its own, made at its boot.
IOPTS=(-o BatchMode=yes -o ConnectTimeout=10 -i "$K/id_ed25519" -o IdentitiesOnly=yes
       -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o LogLevel=ERROR -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the rescue at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
# The NIC at one PCI slot in every boot.  Anaconda's connection is bound to
# the installer's interface name (interface-name=enp0sN), and "Server with
# GUI" brings NetworkManager-config-server (no-auto-default=*), so a NIC that
# comes up under another name gets no connection and no address.  Left to
# QEMU, the rescue boot's virtio-serial-pci (Anaconda's log port) takes the
# slot before the NIC: enp0s6 in the installer, enp0s5 in the later boots
# (the first rehearsal's boot 2: GDM up, sshd listening, no IP).
NIC_SLOT=0x10
vm() {      # vm NAME [rescue|kexec|stick|drive]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL")
    case $TARGET_BUS in
    nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;
    virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;
    esac
    local big=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL")
    local more=() mem=8192
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    local nic=(-netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device "virtio-net-pci,netdev=n,addr=$NIC_SLOT")
    # The guest's: vm-run --uefi --no-secure-boot's firmware, whose store
    # uefi-vars.fd is (OVMF_CODE_4M.fd: no SMM, so no secure flash), vm-run's
    # NIC (-nic, as vm-run gives it), and, but for the rescue's (the
    # installer's) boot, the guest's memory.
    if [[ -n $GUEST_OUT ]]; then
        fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")
        nic=(-nic "user,ipv6=off,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$PORT-:22")
        [[ ${2:-} == rescue ]] || mem=$GUEST_MEM
    fi
    case ${2:-} in
    # The rescue boots from the drive; the installer's log port; its reboot
    # at the end ends QEMU.
    rescue) d+=(-drive "if=none,id=big,format=raw,file=$BIGRAW" -device "usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL,bootindex=1")
            more=(-no-reboot -device virtio-serial-pci -chardev "file,id=alog,path=$W/anaconda-$1.log"
                  -device "virtserialport,chardev=alog,name=org.fedoraproject.anaconda.log.0") ;;
    # BS1_KEXEC's: the same, but the firmware chooses by its NVRAM (no
    # bootindex) and the installer's reboot is a real one, which the QMP
    # socket of its own tells (events); then the stick put first again.
    kexec) d+=("${big[@]}")
           more=(-device virtio-serial-pci -chardev "file,id=alog,path=$W/anaconda-$1.log"
                 -device "virtserialport,chardev=alog,name=org.fedoraproject.anaconda.log.0"
                 -qmp "unix:$W/events-$1.sock,server,nowait") ;;
    stick) big[3]+=,bootindex=1; d+=("${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock" "$W/events-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$mem" -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" "${more[@]}" "${nic[@]}" \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
# wait_ssh USER SECONDS [NAME]: with NAME, each failed probe's last line of
# ssh's stderr (seconds since the wait began) in WORK_DIR/ssh-probe-NAME.log.
wait_ssh() {
    local end=$((SECONDS + $2)) t0=$SECONDS log=/dev/null err
    [[ -z ${3:-} ]] || { log=$W/ssh-probe-$3.log; : >"$log"; }
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || { echo "$((SECONDS - t0)) s: QEMU is gone" >>"$log"; return 1; }
        if err=$(ON_TIMEOUT=30 on "$1" true 2>&1 >/dev/null); then return 0; fi
        echo "$((SECONDS - t0)) s: $(tail -n 1 <<<"${err:-ssh failed, no message}" | cut -c 1-200)" >>"$log"
        sleep 5
    done
    return 1
}
off_clean=0
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU (off_clean=1: it went by itself)
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    off_clean=0
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }; sleep 1; done
    vm_kill
}
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped; only then is qemu_pid cleared.
vm_kill() {
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s
# (Plymouth asks on the screen); typer_stop ends it.
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP.
shot() {
    python3 - "$W/qmp-$1.sock" "$W/screen-$1-$2.png" <<'PY' >/dev/null 2>&1 || true
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(20)
s.connect(sys.argv[1])
f = s.makefile("rw")
def cmd(c, **a):
    f.write(json.dumps({"execute": c, **({"arguments": a} if a else {})}) + "\n")
    f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r:
            return r
f.readline()
cmd("qmp_capabilities")
r = cmd("screendump", filename=sys.argv[2], format="png")
sys.exit("error" in r)
PY
}
shots_pid=
shots() {       # shots NAME SECONDS...: one screendump after each, in the background
    local n=$1 t0=$SECONDS t s; shift
    shots_stop
    ( trap '[[ -z ${s:-} ]] || kill "$s" 2>/dev/null; exit 0' TERM
      for t in "$@"; do
          sleep $((t0 + t - SECONDS > 0 ? t0 + t - SECONDS : 0)) & s=$!; wait "$s" || true; s=
          shot "$n" "${t}s"
      done ) </dev/null >/dev/null 2>&1 &
    shots_pid=$!
}
shots_stop() { [[ -z $shots_pid ]] || kill "$shots_pid" 2>/dev/null || true; shots_pid=; }
# hmp NAME CMD: a monitor command's output, through QMP (the HMP socket is
# the typer's).
hmp() {
    python3 - "$W/qmp-$1.sock" "$2" <<'PY' 2>/dev/null || true
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(20)
s.connect(sys.argv[1])
f = s.makefile("rw")
def cmd(c, **a):
    f.write(json.dumps({"execute": c, **({"arguments": a} if a else {})}) + "\n")
    f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r:
            return r
f.readline()
cmd("qmp_capabilities")
r = cmd("human-monitor-command", **{"command-line": sys.argv[2]})
sys.stdout.write(r.get("return", "") if isinstance(r.get("return"), str) else json.dumps(r) + "\n")
PY
}
# no_ssh NAME: what a boot whose SSH never answered leaves for its cause:
# a last screendump, QEMU's slirp table (ssh-probe-NAME.log has the probe's
# errors).
no_ssh() {
    typer_stop
    shots_stop
    shot "$1" timeout
    hmp "$1" "info usernet" >"$W/usernet-$1.txt"
    # Esc turns Plymouth's splash into its details view: systemd's status
    # lines ("A start job is running for ...", a passphrase prompt), which
    # rhgb quiet hide and the serial console never gets.  Typed only now,
    # the boot having failed; the installed system's config is untouched.
    hmp "$1" "sendkey esc" >/dev/null
    sleep 3
    shot "$1" details
}
# no_leak DIR...: the passphrase (on ssh's stdin, never a command line) in
# no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}

# --- BS1_KEXEC: BackShot1's driver (the header) --------------------------------------
DRV=$W/driver
DRV_CONF=$DRV/$HOST.conf
VM_MAC=52:54:00:12:34:56        # QEMU's first NIC
OLD_INSTALL=install-20200101-000000     # put on the drive before the install: it must not count
DRV_ENV=()
# drv_setup: the driver's own world in WORK_DIR/driver, nothing of it from an
# earlier run; dies unless its ssh refuses every other machine.
drv_setup() {
    local ssh rc=0
    ssh=$(command -v ssh)
    rm -rf "${DRV:?}"
    mkdir -p "$DRV"/{bin,home,tmp,state,locks,runs,"logs/$ROW"}
    mkdir -m 700 "$DRV/keys"
    cp -p "$K"/id_ed25519{,.pub} "$K"/ssh_host_ed25519_key{,.pub} "$DRV/keys/"
    BS1_KEYS=$DRV/keys "$HERE/backshot1/make-keys" >/dev/null       # known_hosts, as the driver wants it
    cat >"$DRV_CONF" <<CONF
# centos-bootstrap-qemu.sh's VM (BS1_KEXEC).  No STICK_SWITCH: QEMU has none.
TESTBED_READY=yes
SOURCE_HOST=$HOST
INTERNAL_SERIAL=$SERIAL
ONBOARD_MACS=$VM_MAC
BACKUP_LABEL=$BIG
BACKUP_FSTYPE=xfs
CONF
    cat >"$DRV/ssh_config" <<CONF
Host 127.0.0.1
    Port $PORT
    ProxyCommand none
Host *
    ProxyCommand false
CONF
    cat >"$DRV/bin/ssh" <<SH
#!/bin/bash
# centos-bootstrap-qemu.sh's ssh for backshot1: to this run's VM alone.
a=("\$@") i=0
while [[ \${a[i]:-} == -[oiE] ]]; do i=\$((i + 2)); done
case \${a[i]:-} in
root@127.0.0.1 | backotter@127.0.0.1) echo "\${a[i]}" >>"$DRV/ssh-calls.log"; exec "$ssh" -F "$DRV/ssh_config" "\$@" ;;
esac
echo "REFUSED \${a[i]:-}" >>"$DRV/ssh-calls.log"
echo "centos-bootstrap-qemu: \"\${a[i]:-}\" isn't this run's VM: refused" >&2
exit 255
SH
    printf '#!/bin/sh\necho "centos-bootstrap-qemu: no scp here" >&2\nexit 255\n' >"$DRV/bin/scp"
    printf '#!/bin/sh\n# Sends nothing.\nexit 1\n' >"$DRV/bin/ping"
    printf '#!/bin/sh\necho "? (127.0.0.1) at %s [ether] on lo"\n' "$VM_MAC" >"$DRV/bin/arp"
    chmod 755 "$DRV"/bin/*
    # As to-stick leaves it: the testbed's network is known.
    echo 127.0.0.1/24 >"$DRV/state/net"
    DRV_ENV=(PATH="$DRV/bin:$PATH" HOME="$DRV/home" TMPDIR="$DRV/tmp" LANG=C.UTF-8 BS1_HOST=127.0.0.1 BS1_PREFIX=127.0.0
             BS1_KEYS="$DRV/keys" BS1_STATE="$DRV/state" BS1_LOCK_DIR="$DRV/locks" BS1_RUNS_DIR="$DRV/runs"
             BS1_HOSTS_JSON=/dev/null BS1_RESTORE_LIMIT=90
             FARM_CLAIM_HOST=local FARM_CLAIM_ID=qemu TESTBED_CLAIM_DIR="$DRV/claims")    # never Chopin's
    timeout 20 env -i "${DRV_ENV[@]}" ssh -o BatchMode=yes root@192.0.2.1 true 2>/dev/null || rc=$?
    [[ $rc == 255 && $(cat "$DRV/ssh-calls.log") == "REFUSED root@192.0.2.1" ]] || die "the driver's ssh doesn't refuse another machine: not started"
    rm "$DRV/ssh-calls.log"
}
# drv_start SECONDS STEP ARGS...: `backshot1 --on CONF STEP ARGS` in the
# background, cut off after SECONDS; its output in drv_log.  drv_wait: its
# end, the exit status in drv_rc.  drv: both.  drv_stop: end it now (timeout
# passes the TERM to the driver and its children, its own process group).
drv_pid='' drv_rc='' drv_log='' drv_n=0
drv_start() {
    local limit=$1; shift
    drv_n=$((drv_n + 1))
    drv_log=$(printf '%s/logs/%s/%02d-%s.log' "$DRV" "$ROW" "$drv_n" "$1")
    echo "# $(date -u +%FT%TZ) $HERE/backshot1/backshot1 --on $DRV_CONF $*" >"$drv_log"
    timeout -k 15 "$limit" env -i "${DRV_ENV[@]}" "$HERE/backshot1/backshot1" --on "$DRV_CONF" "$@" </dev/null >>"$drv_log" 2>&1 &
    drv_pid=$!
}
drv_wait() { drv_rc=0; wait "$drv_pid" || drv_rc=$?; drv_pid=; }
drv() {
    drv_start "$@"
    drv_wait
    echo "  backshot1 $2: exit $drv_rc (${drv_log#"$W/"}): $(tail -n 1 "$drv_log" | cut -c 1-200)"
}
drv_stop() {
    [[ -n $drv_pid ]] || return 0
    kill "$drv_pid" 2>/dev/null || true
    wait "$drv_pid" 2>/dev/null || true
    drv_pid=
}
# drv_said RC TEXT...: the last step ended with RC and said each TEXT.
drv_said() {
    local t
    [[ $drv_rc == "$1" ]] || return 1
    for t in "${@:2}"; do grep -qF -- "$t" "$drv_log" || return 1; done
}
# events NAME: QEMU's RESET and SHUTDOWN events, "SECONDS EVENT guest|host
# REASON" a line, in WORK_DIR/resets-NAME.log.  A kexec is no RESET: the first
# one after it is the installer's reboot.
ev_pid=
events() {
    : >"$W/resets-$1.log"
    python3 - "$W/events-$1.sock" "$W/resets-$1.log" <<'PY' >/dev/null 2>&1 &
import json, socket, sys, time
s = socket.socket(socket.AF_UNIX)
for _ in range(300):
    try:
        s.connect(sys.argv[1])
        break
    except OSError:
        time.sleep(0.2)
f, out = s.makefile("rw"), open(sys.argv[2], "a", buffering=1)
f.readline()
f.write('{"execute": "qmp_capabilities"}\n')
f.flush()
for line in f:
    e = json.loads(line)
    if "return" in e:
        out.write("watching\n")
    elif e.get("event") in ("RESET", "SHUTDOWN"):
        d = e.get("data", {})
        out.write("%d %s %s %s\n" % (e["timestamp"]["seconds"], e["event"], "guest" if d.get("guest") else "host", d.get("reason", "?")))
PY
    ev_pid=$!
}
events_stop() { [[ -z $ev_pid ]] || kill "$ev_pid" 2>/dev/null || true; ev_pid=; }
resets_n() { grep -c ' RESET guest ' "$W/resets-$1.log" || true; }

# new_result: the last step named one new install-* (not OLD_INSTALL) and the
# marker as its RESULT, each once.
new_result() {
    local d
    d=$(sed -n "s#^INSTALL_DIR=backshot1/bootstrap/$ROW/##p" "$drv_log")
    [[ $d =~ ^install-[0-9]{8}-[0-9]{6}$ && $d != "$OLD_INSTALL" && $(grep '^RESULT=' "$drv_log") == "RESULT=${MARKS[1]}" ]]
}
# nvram_ok FILE: efibootmgr -v's output (FILE): BootCurrent is the first of
# BootOrder, Anaconda's entry, and no BootNext is left.
nvram_ok() {
    local cur
    cur=$(sed -n 's/^BootCurrent: *//p' "$1")
    [[ -n $cur && $(sed -n 's/^BootOrder: *\([0-9A-Fa-f]*\).*/\1/p' "$1") == "$cur" ]] || return 1
    ! grep -q '^BootNext' "$1" || return 1
    grep "^Boot$cur" "$1" | grep -qi 'EFI.centos.shimx64.efi'
}

# drv_refusals: what the driver must refuse before any install.
drv_refusals() {
    local a=("${BOOT_ARGS[@]}")
    echo "== driver: what it refuses before the install"
    drv 120 wait-install "${WAIT_ARGS[@]}"
    check "wait-install with no bootstrap recorded is refused" drv_said 1 "no bootstrap --kexec of $ROW recorded here"
    a[3]=NOSUCHSERIAL           # --erase-serial's
    drv 120 bootstrap "${a[@]}"
    check "bootstrap with another serial than the conf's is refused" drv_said 1 "name it, --erase-serial $SERIAL"
    check "the disk is still blank, nothing loaded" \
        on backotter "d=\$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$SERIAL\" { print \$1 }'); test -n \"\$d\" &&
                      test \"\$(lsblk -nro TYPE \$d | grep -c part)\" = 0 && test \"\$(cat /sys/kernel/kexec_loaded)\" = 0"
}

# drv_install: the install, from bootstrap --kexec to wait-install's answer.
drv_install() {
    local t0 next treset='' why='' r0
    check "an older install of the row that passed is on the drive ($OLD_INSTALL)" \
        on backotter "sudo -n sh -c 'mkdir -p $P/$OLD_INSTALL && echo ${MARKS[1]} >$P/$OLD_INSTALL/RESULT && sync'"
    check "a BootNext naming the stick is pending" \
        on backotter "sudo -n sh -c 'c=\$(efibootmgr | sed -n \"s/^BootCurrent: *//p\"); test -n \"\$c\" && efibootmgr -q -n \"\$c\" && efibootmgr | grep -q \"^BootNext: *\$c\"'"
    check "QEMU's events are watched, no restart so far" sh -c "grep -qx watching '$W/resets-rescue.log' && ! grep -q RESET '$W/resets-rescue.log'"
    ((${#fails[@]} == 0)) || return 0
    echo "== driver: backshot1 bootstrap $ROW ... --kexec, then wait-install"
    t0=$SECONDS
    drv 1800 bootstrap "${BOOT_ARGS[@]}"
    r0=$(resets_n rescue)
    cp "$DRV/state/bootstrap-$ROW.log" "$W/bootstrap.log" 2>/dev/null || : >"$W/bootstrap.log"
    check "bootstrap --kexec exits 0 (after $((SECONDS - t0)) s)" test "$drv_rc" = 0
    if [[ $drv_rc != 0 ]]; then
        no_ssh rescue
        return 0
    fi
    check "it saw the script's end before the stick went: KEXEC=seen" grep -qx KEXEC=seen "$drv_log"
    check "it named this testbed: $HOST, disk $SERIAL" grep -qF "testbed $HOST, internal disk $SERIAL ($HOST.conf): bootstrap" "$drv_log"
    check "it found the ISO on the drive by its SHA-256" grep -qF "$(basename "$ISO") is on the drive already" "$drv_log"
    check "it deleted the pending BootNext" grep -qF "deleted a BootNext still pending" "$drv_log"
    check "the script's last line is ${MARKS[0]}" test "$(awk 'NF { l = $0 } END { print l }' "$W/bootstrap.log")" = "${MARKS[0]}"
    check "its record for wait-install has $OLD_INSTALL as an older one" grep -qxF "DIR=$OLD_INSTALL" "$DRV/state/kexec-$ROW"
    check "no restart of the VM up to there" test "$r0" = 0

    echo "  the installer: waiting up to $INSTALL_TIMEOUT s for its restart (resets-rescue.log, anaconda-rescue.log)"
    shots rescue 120 600 1200 2400
    t0=$SECONDS next=$((SECONDS + 300))
    drv_start $((INSTALL_TIMEOUT + 1200)) wait-install "${WAIT_ARGS[@]}"
    while kill -0 "$drv_pid" 2>/dev/null; do
        if ! kill -0 "$qemu_pid" 2>/dev/null; then why="QEMU is gone (qemu-rescue.log)"; break; fi
        if [[ -z $treset ]]; then
            if (($(resets_n rescue) > 0)); then
                treset=$SECONDS
                echo "  the VM restarted $((SECONDS - t0)) s after the hand-over; the passphrase is typed from here on"
                typer rescue 30 45 60 80 100 130 160 200 240
                shots rescue 20 40 70 150 300 450
            elif ((SECONDS - t0 >= INSTALL_TIMEOUT)); then
                why="the installer hasn't restarted the VM within $INSTALL_TIMEOUT s"
                break
            fi
        elif ((SECONDS - treset >= 900)); then
            why="wait-install has no answer 900 s after the installer's restart"
            break
        fi
        if ((SECONDS >= next)); then
            echo "    $((SECONDS - t0)) s: $(grep -aE 'INFO (anaconda|program)' "$W/anaconda-rescue.log" 2>/dev/null | tail -n 1 | cut -c 1-150)"
            next=$((SECONDS + 300))
        fi
        sleep 2
    done
    if [[ -n $why ]]; then drv_stop; drv_rc="none: $why"; else drv_wait; fi
    typer_stop
    shots_stop
    echo "  backshot1 wait-install: exit $drv_rc (${drv_log#"$W/"}), $((SECONDS - t0)) s after the hand-over${treset:+, $((SECONDS - treset)) s after the restart}"
    tail -n 5 "$drv_log"
    check "the installer ran after the kexec (anaconda-rescue.log), then restarted the VM: $(resets_n rescue) restart(s)" \
        sh -c "test -s '$W/anaconda-rescue.log' && grep -q ' RESET guest ' '$W/resets-rescue.log'"
    check "wait-install passes: exit $drv_rc" test "$drv_rc" = 0
    if [[ $drv_rc != 0 ]]; then
        no_ssh rescue
        return 0
    fi
    check "it took the one new install-*, RESULT=${MARKS[1]}" new_result
    check "it saw the installed system: $HOST, CentOS Stream 10" \
        sh -c "grep -qx '$HOST' '$drv_log' && grep -q '^CentOS Stream 10' '$drv_log' && grep -qF 'its system is up at 127.0.0.1' '$drv_log'"
}

# drv_after: the installed system is up: its firmware's choice, wait-install
# again, and what must be refused now; then a clean power-off.
drv_after() {
    local first
    first=$(grep '^INSTALL_DIR=' "$drv_log")
    on root 'efibootmgr -v' >"$W/kexec-nvram.txt" 2>&1 || true
    check "the firmware booted Anaconda's entry (\\EFI\\centos\\shimx64.efi), first in BootOrder, with the stick in; no BootNext (kexec-nvram.txt)" \
        nvram_ok "$W/kexec-nvram.txt"
    drv 300 wait-install "${WAIT_ARGS[@]}"
    check "wait-install again: the same answer" drv_said 0 "$first" "RESULT=${MARKS[1]}"
    drv 300 wait-install "$ROW" --result "${MARKS[1]}-NOT" --limit 5
    check "wait-install with another --result is refused" drv_said 1 "the installer didn't pass" "not \"${MARKS[1]}-NOT\""
    drv 300 bootstrap "${BOOT_ARGS[@]}"
    check "bootstrap is refused while the installed system is up (exit 3)" drv_said 3 "installed system is up"
    vm_off root 'systemctl poweroff'
    check "the installed system powered itself off" test "$off_clean" = 1
}

# drv_stick: wait-install's other ending, the stick up again after the
# installer passed.  On a copy of the NVRAM: with a bootindex OVMF drops the
# entries its boot order doesn't name (bs1-qemu-bsd.py), Anaconda's too.
drv_stick() {
    echo "== stick: the stick boots again instead: wait-install says so"
    cp "$W/vars.fd" "$W/vars-installed.fd"
    vm stick stick
    shots stick 20 40 70 150 300
    drv 900 wait-install "${WAIT_ARGS[@]}"
    check "wait-install finds the stick, reads RESULT there, and is refused: not in the installed system" \
        drv_said 1 "RESULT=${MARKS[1]}" "the installer passed" "came up on its stick again"
    if [[ $drv_rc == 124 || $drv_rc == 137 ]]; then no_ssh stick; fi
    vm_off backotter 'sudo -n systemctl poweroff'
    cp "$W/vars-installed.fd" "$W/vars.fd"
}
# drv_clean: the driver talked to this VM alone, and wrote no passphrase.
drv_clean() {
    check "the driver's ssh went to this run's VM alone (driver/ssh-calls.log)" \
        sh -c "test -s '$DRV/ssh-calls.log' && ! grep -qvxE '(root|backotter)@127\.0\.0\.1' '$DRV/ssh-calls.log'"
    check "the passphrase is in none of the driver's files" sh -c "test -z \"\$(grep -rlaF -f '$PASS' '$DRV')\""
}
trap 'typer_stop; drv_stop; events_stop; vm_kill' EXIT

echo "== rescue: the fake $BIG (booted) and a blank $SERIAL ($TARGET_BUS, $TDEV)"
if [[ -n $BS1_KEXEC ]]; then
    echo "  BS1_KEXEC=$BS1_KEXEC: the install by the real backshot1, as BackShot1All's $ROW has it (driver/)"
    drv_setup
    vm rescue kexec
    events rescue
    wait_ssh backotter 400 rescue || { shot rescue timeout; die "the rescue never answered on SSH (console-rescue.log, ssh-probe-rescue.log, screen-rescue-timeout.png; it has no bootindex)"; }
else
    vm rescue rescue
    wait_ssh backotter 400 || die "the rescue never answered on SSH (console-rescue.log)"
fi
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue system"
check "the drive's disk reads as ISO 9660 as a whole (as mybig512 does)" \
    on backotter "test \"\$(sudo -n blkid -p -s TYPE -o value \$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$BIG_SERIAL\" { print \$1 }'))\" = iso9660"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG's partition 4 on the rescue"
t0=$SECONDS
put "$HERE/centos-bootstrap.sh" "$P/centos-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
RUN="cd / && bash $P/centos-bootstrap.sh --installer-sshd${KEEP_SCREEN_ON:+ --keep-screen-on $KEEP_SCREEN_ON}"
[[ -z $BS1_KEXEC ]] || RUN=${RUN/ --installer-sshd/}
ARGS="$P/$(basename "$ISO") $KD $HOST"
set +e
out=$(on backotter "sudo -n bash -c '$RUN NOSUCHSERIAL $ARGS'" 2>&1)
check "a serial no disk has is refused: $(tail -n 1 <<<"$out")" grep -q 'not exactly one disk has serial NOSUCHSERIAL' <<<"$out"
out=$(on backotter "sudo -n bash -c '$RUN $BIG_SERIAL $ARGS'" 2>&1)
check "the drive's own serial is refused: $(tail -n 1 <<<"$out")" grep -q 'is a USB disk' <<<"$out"
ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$RUN --dry-run $SERIAL $ARGS'" >"$W/bootstrap-dry.log" 2>&1
rc=$?
set -e
echo "  --dry-run: exit $rc (bootstrap-dry.log)"
check "--dry-run loads the installer and unloads it" grep -qx BKO-CENTOS-KEXEC-DRY "$W/bootstrap-dry.log"
check "the disk is still blank after it, nothing loaded, /run/bko-centos gone" \
    on backotter "d=\$(lsblk -dnrpo NAME,SERIAL | awk '\$2 == \"$SERIAL\" { print \$1 }'); test -n \"\$d\" &&
                  test \"\$(lsblk -nro TYPE \$d | grep -c part)\" = 0 && ! test -e /run/bko-centos && test \"\$(cat /sys/kernel/kexec_loaded)\" = 0"
((${#fails[@]} == 0)) || { echo "FAILED: ${fails[*]}"; exit 1; }

if [[ -n $BS1_KEXEC ]]; then
    drv_refusals
    ((${#fails[@]} > 0)) || drv_install
    ((${#fails[@]} > 0)) || drv_after
    vm_kill
    events_stop
    ((${#fails[@]} > 0)) || drv_stick
    vm_kill
    drv_clean
else
    t0=$SECONDS
    set +e
    ON_TIMEOUT=1800 on backotter "sudo -n bash -c '$RUN $SERIAL $ARGS'" >"$W/bootstrap.log" 2>&1
    rc=$?
    set -e
    echo "  centos-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
    tail -n 4 "$W/bootstrap.log"
    check "centos-bootstrap.sh hands over to the installer" grep -qx BKO-CENTOS-KEXEC "$W/bootstrap.log"
    echo "  the installer: waiting up to $INSTALL_TIMEOUT s for it to finish and reboot (anaconda-rescue.log)"
    shots rescue 120 600 1200 2400
    t0=$SECONDS next=$((SECONDS + 300)) done=no
    while ((SECONDS - t0 < INSTALL_TIMEOUT)); do
        if ! kill -0 "$qemu_pid" 2>/dev/null; then done=yes; break; fi
        if ((SECONDS >= next)); then
            echo "    $((SECONDS - t0)) s: $(grep -aE 'INFO (anaconda|program)' "$W/anaconda-rescue.log" 2>/dev/null | tail -n 1 | cut -c 1-150)"
            next=$((SECONDS + 300))
        fi
        sleep 10
    done
    if [[ $done == no ]]; then
        echo "  the installer hasn't finished: its logs over its sshd (installer-*.txt)"
        for f in anaconda program storage packaging; do
            timeout 60 ssh "${IOPTS[@]}" root@127.0.0.1 "tail -n 200 /tmp/$f.log" >"$W/installer-$f.txt" 2>&1 || true
        done
        shot rescue timeout
        vm_kill
    fi
    qemu_pid=
    check "the installer finished and rebooted within $INSTALL_TIMEOUT s (took $((SECONDS - t0)) s)" test "$done" = yes
fi
check "the passphrase is in none of the rescue's and the installer's logs" \
    sh -c "! grep -qaF -f '$PASS' '$W/bootstrap-dry.log' '$W/bootstrap.log' '$W/console-rescue.log' '$W/anaconda-rescue.log'"
check "no traceback in the installer's log" sh -c "! grep -qa 'Traceback' '$W/anaconda-rescue.log'"
# The stage2 blivet risk (anaconda-diskroot's bug 1878784 comment): errors
# naming the drive's disk, its ISO or its mount, set apart for a failure's
# cause (a diagnostic, not a check: the checks above already fail it).
grep -aE 'ERR|ERROR|Traceback|[Ee]xception|failed' "$W/anaconda-rescue.log" 2>/dev/null |
    grep -aE 'iso9660|isodir|/run/install/repo|sd[a-z]|BKOMYBIG512|mybig512|mounted' >"$W/installer-drive-errors.txt" || true
[[ ! -s $W/installer-drive-errors.txt ]] ||
    echo "  NOTE  the installer's log has errors about the drive's disk: installer-drive-errors.txt ($(wc -l <"$W/installer-drive-errors.txt") lines)"
if [[ $BS1_KEXEC == only ]]; then
    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
    echo "PASS (BS1_KEXEC=only: the driver's part; not the installed system's checks, bs1-adopt or the later boots)"
    exit 0
fi

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys 2>&1'
LUKS_FILES='sha256sum /etc/crypttab /etc/dracut.conf.d/* /boot/initramfs-*.img /etc/backshot1/luks-unlock /etc/backshot1/orig/* /usr/local/lib/backshot1/* /usr/lib/dracut/modules.d/98backshot1-keydev/* 2>&1'
ru='' hu='' su='' hmap='' # the root's, /home's and the swap's LUKS UUIDs; the name /home is open as
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.
adopt() {
    local n=$1 names=() rc x u f0=${#fails[@]}
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
    check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
    ((${#fails[@]} == f0)) || return 0
    on root "chmod 755 $BS1/bs1-*; chmod 700 $BS1/keys; chmod 600 $BS1/keys/*"
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-0.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: $(want_record "$ru" "$hu" "$su")" test "$(rec_sorted "$(head -n 1 "$W/luks-record.txt")")" = "$(want_record "$ru" "$hu" "$su")"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    for u in "$ru" "$su"; do
        check "crypttab: luks-$u's key the drive's, the installer's options ($(tab_opts "$u" "$ru")) kept, keyfile-timeout=30s" \
            grep -qxF "$(want_crypttab_line "$u" "$ru")" "$W/crypttab.adopted"
    done
    check "crypttab: /home's line (luks-$hu) renamed home, gpt-auto's name, the drive's key, discard kept, keyfile-timeout=30s" \
        grep -qxF "$(want_crypttab_line "$hu" "$ru" home)" "$W/crypttab.adopted"
    check "bs1-adopt says /home's line is named home, systemd-gpt-auto-generator's name" \
        grep -qF "is named home, systemd-gpt-auto-generator's name for it (it was luks-$hu)" "$W/adopt.log"
    check "crypttab has three lines, as Anaconda's had" test "$(grep -cv '^#' "$W/crypttab.adopted")" = 3
    on root 'lsinitrd -f etc/crypttab /boot/initramfs-$(uname -r).img' >"$W/initramfs-crypttab.txt" 2>&1 || true
    for u in "$ru" "$su"; do
        check "the remade initramfs's crypttab gives luks-$u (opened there) the drive's key" \
            grep -qE "^luks-$u[[:space:]]+(UUID=|/dev/disk/by-uuid/)$u[[:space:]]+$KEYSPEC[[:space:]]" "$W/initramfs-crypttab.txt"
    done
    # Rehearsal 3: under SELinux the booted system's
    # systemd-cryptsetup-generator can't make /home's key drive directory;
    # the initramfs makes it (bs1-luks, lk_kd_setup).
    check "bs1-adopt says the initramfs makes /run/systemd/cryptsetup/keydev-home (SELinux)" \
        grep -qF "SELinux: the initramfs makes /run/systemd/cryptsetup/keydev-home," "$W/adopt.log"
    on root 'lsinitrd -f usr/lib/tmpfiles.d/backshot1-keydev.conf /boot/initramfs-$(uname -r).img' >"$W/initramfs-keydev.txt" 2>&1 || true
    check "the remade initramfs makes /run/systemd/cryptsetup/keydev-home (/usr/lib/tmpfiles.d/backshot1-keydev.conf), and no other volume's" \
        sh -c "grep -qxF 'd /run/systemd/cryptsetup/keydev-home 0700 root root -' '$W/initramfs-keydev.txt' &&
               test \"\$(grep -c keydev- '$W/initramfs-keydev.txt')\" = 1"
    on root 'lsinitrd /boot/initramfs-$(uname -r).img' 2>&1 | grep -E 'systemd-tmpfiles' >"$W/initramfs-tmpfiles.txt" || true
    check "the remade initramfs runs it: systemd-tmpfiles, and systemd-tmpfiles-setup.service in sysinit.target.wants (initramfs-tmpfiles.txt)" \
        sh -c "grep -Eq '(^|/)bin/systemd-tmpfiles\$' '$W/initramfs-tmpfiles.txt' &&
               grep -Eq '/systemd/system/sysinit\.target\.wants/systemd-tmpfiles-setup\.service( -> |\$)' '$W/initramfs-tmpfiles.txt'"
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES; $LUKS_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt changes nothing and remakes nothing" \
        sh -c "test $rc = 0 && grep -q \"unchanged; the initramfs isn't remade\" '$W/adopt-2.log' && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a later boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    no_failed_unit "$W/$n-failed.txt"
    check "SELinux is enforcing" test "$(on root getenforce)" = Enforcing
    check "/ is on /dev/mapper/luks-$ru" on root "test \"\$(findmnt -nro SOURCE /)\" = /dev/mapper/luks-$ru"
    check "/home is on /dev/mapper/home (crypttab's name for it since bs1-adopt)" on root 'test "$(findmnt -nro SOURCE /home)" = /dev/mapper/home'
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\centos\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.centos.shimx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    if [[ -n $GUEST_OUT ]]; then
        echo "== centos: the disk alone (HoltTest's guest), from NVRAM, the passphrase typed"
        vm centos
    else
        echo "== centos: the disk and $BIG, from NVRAM, the passphrase typed"
        vm centos drive
    fi
    typer centos 30 45 60 80 100 130 160 200 240
    shots centos 20 40 70 150 300 450
    if wait_ssh root 600 centos; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /etc/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; getenforce; findmnt -R /;
                 lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE,MOUNTPOINTS; swapon --show; cat /etc/fstab /etc/crypttab;
                 ls -la /boot /boot/loader/entries; cat /boot/loader/entries/*.conf; find /boot/efi -type f | sort; cat /proc/cmdline;
                 systemctl get-default; firewall-cmd --list-all; id tester; ls -la /root' >"$W/centos-facts.txt" 2>&1 || true
        on root 'ausearch --input-logs -m AVC,USER_AVC,SELINUX_ERR -ts boot 2>&1' >"$W/centos-avc.txt" || true
        on root "$VOLS_SH" >"$W/vols.txt" 2>&1 || true
        cat "$W/vols.txt"
        ru=$(awk '$1 == "/" { print $3 }' "$W/vols.txt") hu=$(awk '$1 == "/home" { print $3 }' "$W/vols.txt")
        su=$(awk '$1 == "swap" { print $3 }' "$W/vols.txt") hmap=$(awk '$1 == "/home" { print $2 }' "$W/vols.txt")
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        no_failed_unit "$W/failed.txt" "$hu" "$hmap"
        check "os-release says CentOS Stream 10" sh -c "grep -qxE 'ID=\"?centos\"?' '$W/centos-facts.txt' && grep -qxE 'VERSION_ID=\"?10\"?' '$W/centos-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "getenforce: Enforcing" test "$(on root getenforce)" = Enforcing
        check "no AVC, USER_AVC or SELINUX_ERR this boot ($(head -c 200 "$W/centos-avc.txt" | tr '\n' ' '))" grep -q '<no matches>' "$W/centos-avc.txt"
        check "Anaconda's plain layout: /, /home and the swap each on its own LUKS2 partition of the disk, opened as luks-<its UUID> (/home: or gpt-auto's home); / and /home xfs" \
            vols_plain "$W/vols.txt"
        # Stock EL10 (rehearsal 2): blivet gives /home's partition the
        # Discoverable Partitions type Linux /home (933ac7e1-...), so
        # systemd-gpt-auto-generator makes systemd-cryptsetup@home.service
        # for it beside crypttab's luks-<UUID>, and the two race for it at
        # each boot.  bs1-adopt renames crypttab's line home (the user's
        # option A, 2026-12-12), so that crypttab's unit replaces gpt-auto's;
        # here, before it, gpt-auto's unit is in effect, and which name won
        # this boot is recorded.
        echo "/home ($hu) is open as ${hmap:-nothing} this boot: $([[ $hmap == home ]] && echo "gpt-auto's unit" || echo "crypttab's unit") won the race" | tee "$W/home-race.txt" | sed 's/^/  NOTE  /'
        check "systemd-gpt-auto-generator's systemd-cryptsetup@home.service is in effect for /home's partition ($(on root 'systemctl show -P FragmentPath systemd-cryptsetup@home.service' 2>&1 | head -n 1))" \
            on root 'test "$(systemctl show -P FragmentPath systemd-cryptsetup@home.service)" = /run/systemd/generator.late/systemd-cryptsetup@home.service'
        check "the ESP vfat (500-600 MiB) at /boot/efi and /boot xfs (2 GiB) on plain partitions of the disk; five partitions, GPT, no LVM" \
            on root "p=$PP d=/dev/$TDEV; "'e=$(findmnt -nro SOURCE /boot/efi) b=$(findmnt -nro SOURCE /boot);
                     test "$(lsblk -dno FSTYPE $e)" = vfat && s=$(lsblk -bdno SIZE $e) && test $s -ge 524288000 && test $s -le 629145600 &&
                     test "$(lsblk -dno FSTYPE $b)" = xfs && s=$(lsblk -bdno SIZE $b) && test $s -ge 2146435072 && test $s -le 2148532224 &&
                     case $e$b in "$p"*"$p"*) ;; *) exit 1 ;; esac &&
                     test "$(lsblk -dno PTTYPE $d)" = gpt && test "$(lsblk -nro TYPE $d | grep -c part)" = 5 &&
                     ! lsblk -nro TYPE | grep -qx lvm'
        check "the swap is in use" on root 'test -n "$(swapon --show=NAME --noheadings)"'
        on root 'cat /etc/crypttab' >"$W/crypttab.installed" 2>&1 || true
        check "crypttab: EL10's three lines, luks-<UUID> UUID=<UUID> none discard, the root's with x-initrd.attach and kdump's link-volume-key (crypttab.installed)" \
            tab_installed "$W/crypttab.installed" "$ru" "$hu" "$su"
        check "BLS entries; rd.luks.uuid=luks-<the root's UUID> on the command line" \
            on root "ls /boot/loader/entries/*.conf >/dev/null && grep -qw 'rd.luks.uuid=luks-$ru' /proc/cmdline"
        check "the running initramfs has dracut's systemd and crypt modules, and crypttab" \
            on root 'i=/boot/initramfs-$(uname -r).img; m=$(lsinitrd -m $i); for x in systemd crypt; do grep -qx $x <<<"$m" || exit 1; done;
                     lsinitrd -f etc/crypttab $i | grep -q "^luks-"'
        check "the ESP: EFI/centos's shim, GRUB and grub.cfg, EFI/BOOT/BOOTX64.EFI" \
            on root 'for f in centos/shimx64.efi centos/grubx64.efi centos/grub.cfg BOOT/BOOTX64.EFI; do test -s /boot/efi/EFI/$f || exit 1; done'
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
        check "the firmware booted Boot$cur, \\EFI\\centos\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/centos-facts.txt' | grep -qi 'EFI.centos.shimx64.efi'"
        check "graphical.target, gdm enabled" on root 'test "$(systemctl get-default)" = graphical.target && systemctl is-enabled -q gdm.service'
        check "sshd, avahi-daemon and firewalld running; firewalld lets ssh and mdns in" \
            on root 'systemctl is-active -q sshd.service avahi-daemon.service firewalld.service &&
                     s=" $(firewall-cmd --list-services) "; [[ $s == *" ssh "* && $s == *" mdns "* ]]'
        check "sshd -T: permitrootlogin prohibit-password (root by key only); root's password locked" \
            on root 'sshd -T | grep -qixE "permitrootlogin (prohibit-password|without-password)" && getent shadow root | cut -d: -f2 | grep -q "^!"'
        check "tester in wheel, /root/tester-password 600; no /root/original-ks.cfg" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 && test ! -e /root/original-ks.cfg'
        # Only the autopart line: anaconda-ks.cfg carries the input's %pre
        # and %post bodies too, which name the passphrase's file (no_leak
        # below looks for the passphrase itself in /root).
        check "/root/anaconda-ks.cfg: autopart --type=plain --encrypted --luks-version=luks2, no --passphrase" \
            on root 'a=$(grep "^autopart" /root/anaconda-ks.cfg) && [[ " $a " == *" --type=plain "* && " $a " == *" --encrypted "* && " $a " == *" --luks-version=luks2 "* ]] &&
                     ! grep -qE "^autopart .*--passphrase" /root/anaconda-ks.cfg'
        check "the SELinux labels of root's keys, the host key and the sshd drop-in are the policy's" \
            on root 'test -z "$(restorecon -nvR /root/.ssh /root/tester-password /etc/ssh 2>&1)"'
        check "the passphrase is in no file of /etc, /root, /boot or /var/log" no_leak /etc /root /boot /var/log
        if [[ -n $KEEP_SCREEN_ON ]]; then
            on root "bash -s -- ${screen_want[*]}" >"$W/screen-on.txt" 2>&1 <<<"$SCREEN_SH" || true
            screen_check "$W/screen-on.txt" "${screen_want[@]}"
        fi
        if [[ -n $GUEST_OUT ]]; then
            # ht1.sh's boots have this NIC (vm-run's -nic): the connection
            # Anaconda bound to the installer's name for it must be this
            # boot's (no-auto-default=*: no other connection comes up).
            on root 'ip route show default | sed -n "s/.* dev \([^ ]*\).*/\1/p" | head -n 1; grep -h "^interface-name=" /etc/NetworkManager/system-connections/*.nmconnection' >"$W/centos-nic.txt" 2>&1 || true
            check "Anaconda's connection is bound to this boot's NIC, vm-run's ($(tr '\n' ' ' <"$W/centos-nic.txt"))" \
                sh -c "n=\$(head -n 1 '$W/centos-nic.txt'); test -n \"\$n\" && grep -qxF \"interface-name=\$n\" '$W/centos-nic.txt'"
            vm_off root 'systemctl poweroff'
        else
            on root "$MOUNT_BIG && ls -d $P/install-*" >"$W/drive-install.txt" 2>&1 || true
            idir=$(tail -n 1 "$W/drive-install.txt")
            check "the drive's ${idir#"$B"/}/RESULT: BKO-CENTOS-INSTALL-OK; the %post's BKO-CENTOS-POST-OK in its logs" \
                on root "test \"\$(cat $idir/RESULT)\" = BKO-CENTOS-INSTALL-OK && grep -q BKO-CENTOS-POST-OK $idir/ks-script-*.log && test ! -e $idir/SKIPPED"
            check "the passphrase isn't in the drive's install logs" no_leak "$idir"
            echo "== centos: the ISO's RPMs against the CentOS Official key (rpm-signatures.txt)"
            ON_TIMEOUT=3600 on root "bash -s -- $P/$(basename "$ISO") $CENTOS_KEY_FPR" >"$W/rpm-signatures.txt" 2>&1 <<<"$RPM_SIG_SH" || true
            tail -n 3 "$W/rpm-signatures.txt"
            rpm_check "$W/rpm-signatures.txt"
            on root "umount $B" || true
            echo "== centos: BackShot1's bs1-adopt, twice"
            if ((${#fails[@]} == 0)); then adopt centos; fi
            on root "umount $B" || true
            vm_off root 'systemctl poweroff'
        fi
    else
        no_ssh centos
        echo "  FAIL  the installed disk never answered on SSH (ssh-probe-centos.log, usernet-centos.txt, screen-centos-*.png)"
        tail -n 3 "$W/ssh-probe-centos.log"
        fails+=(centos-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then
    # HoltTest's guest: the disk as that boot left it (powered off by
    # systemd), and the store it booted from.
    echo "== guest: $GUEST_OUT"
    check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1
    if command -v virt-fw-vars >/dev/null; then
        check "the store has \"CentOS Stream\" for \\EFI\\centos\\shimx64.efi on a partition (ht1.sh's GV_ENTRY)" \
            sh -c "virt-fw-vars -i '$W/vars.fd' --print 2>/dev/null | grep -E '^Boot[0-9A-F]{4} ' | grep -F 'title=\"CentOS Stream\"' | grep -qi 'devpath=Partition(.*EFI.centos.shimx64.efi'"
    else
        echo "  note  no virt-fw-vars here: the store's entry not read back (the boot above came through it)"
    fi
    ((${#fails[@]})) ||
        check "the guest's folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519, luks-passphrase)" \
            guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== centos-drive: the disk and $BIG, nothing typed"
    t0=$SECONDS
    vm centos-drive drive
    shots centos-drive 20 35 50 80 120 240
    if wait_ssh root 400 centos-drive; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, nothing typed"
        booted centos-drive
        check "/home opened as home by crypttab's systemd-cryptsetup@home.service (/run/systemd/generator, not gpt-auto's), with its key device keydev-home" \
            on root 'test "$(systemctl show -P FragmentPath systemd-cryptsetup@home.service)" = /run/systemd/generator/systemd-cryptsetup@home.service &&
                     systemctl is-active -q systemd-cryptsetup@home.service &&
                     journalctl -b -o cat --no-pager | grep -qE "^Mounted .*/run/systemd/cryptsetup/keydev-home([ .]|\$)"'
        on root "$MOUNT_BIG && bash $BS1/bs1-verify --unlock" >"$W/unlock-drive.txt" 2>&1 || true
        cat "$W/unlock-drive.txt"
        check "bs1-verify --unlock: UNLOCK=drive, each volume drive (/home's as home)" \
            sh -c "grep -qx UNLOCK=drive '$W/unlock-drive.txt' && grep -qx '  luks-$ru drive' '$W/unlock-drive.txt' &&
                   grep -qx '  home drive' '$W/unlock-drive.txt' && grep -qx '  luks-$su drive' '$W/unlock-drive.txt'"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        no_ssh centos-drive
        echo "  FAIL  the disk never answered on SSH with $BIG and nothing typed (ssh-probe-centos-drive.log, usernet-centos-drive.txt, screen-centos-drive-*.png)"
        tail -n 3 "$W/ssh-probe-centos-drive.log"
        fails+=(centos-drive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then
    echo "== centos-nodrive: the disk alone, the passphrase typed after the 30 s keyfile-timeout"
    t0=$SECONDS
    vm centos-nodrive
    typer centos-nodrive 60 75 90 110 140 170 210 250 290
    shots centos-nodrive 20 45 70 100 140 300 450
    if wait_ssh root 600 centos-nodrive; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted centos-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$HERE/backshot1/bs1-adopt" \
            "$HERE/backshot1/bs1-luks" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: typed, not the drive, after the 30 s keyfile-timeout (UNLOCK=attended, each volume typed, /home's as home)" \
            sh -c "grep -qx UNLOCK=attended '$W/unlock-nodrive.txt' && grep -qx '  luks-$ru typed' '$W/unlock-nodrive.txt' &&
                   grep -qx '  home typed' '$W/unlock-nodrive.txt' && grep -qx '  luks-$su typed' '$W/unlock-nodrive.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        # Last, as no boot follows: --luks-off puts crypttab back as EL10
        # wrote it (/home's line luks-<UUID> again), removes the record, and
        # remakes the initramfs; no reboot.
        set +e
        on root 'bash /run/bs1-check/bs1-adopt --luks-off' >"$W/luks-off.log" 2>&1
        rc=$?
        set -e
        on root 'cat /etc/crypttab' >"$W/crypttab.luks-off" 2>&1 || true
        check "bs1-adopt --luks-off: crypttab as the installer left it (/home's line luks-$hu again), no /etc/backshot1, the initramfs remade (luks-off.log)" \
            sh -c "test $rc = 0 && cmp -s '$W/crypttab.installed' '$W/crypttab.luks-off' && grep -q 'put back /etc/crypttab' '$W/luks-off.log' &&
                   grep -q 'remaking the initramfs' '$W/luks-off.log'"
        check "no /etc/backshot1, no BackShot1 dracut module after --luks-off" \
            on root 'test ! -e /etc/backshot1 && test ! -e /usr/lib/dracut/modules.d/98backshot1-keydev'
        vm_off root 'systemctl poweroff'
    else
        no_ssh centos-nodrive
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (ssh-probe-centos-nodrive.log, usernet-centos-nodrive.txt, screen-centos-nodrive-*.png)"
        tail -n 3 "$W/ssh-probe-centos-nodrive.log"
        fails+=(centos-nodrive-boot)
    fi
    vm_kill
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
