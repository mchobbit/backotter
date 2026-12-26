#!/usr/bin/env bash
# Rehearse kdelinux-bootstrap.sh, and BackShot1 on what it makes, end to end
# in QEMU, as the A100 will run them (docs/design/kde-linux.md, "BackShot1",
# K10, and its A100 runbook): the rescue stick installs KDE Linux V1 onto a
# blank NVMe disk with the A100's serial; V1's first boot (the passphrase
# typed: the only typed boot), testvm/kdelinux/steps.sh, then BackShot1's
# stage and bs1-adopt (family U: the drive's key by the global addon); then,
# nothing typed, V2 by systemd-sysupdate from the pinned set, each version
# booted; then bs1-qemu.py runs BackShot1 on that disk: a second adopt that
# changes nothing, the boots with and without the drive, the backup (to a
# throwaway REST server here, as the A100's goes to Bigfoot's), the restore,
# bs1-verify, and the restored older version by bootctl set-oneshot, then the
# default again.  On a KVM host with OVMF:
#
#   REST_SERVER=FILE|none kdelinux-bootstrap-qemu.sh [--luks [--untyped]] TEST_IMG SET_DIR TOOLS_DIR WORK_DIR [PORT]
#
# --untyped (with --luks): the bootstrap's --unlock-from BKOBACKUPA, so V1's
# first boot too opens the root from the drive: no typer is started at it,
# and its own journal must show the drive's key opened the root (what
# bs1-verify --unlock asks, before anything is staged).  The rescue step
# also has the bootstrap refuse a label no device has; the one-off addon
# (loader/addons/bs1-firstboot.addon.efi) must be on the ESP at the first
# boot and gone after adopt, and every boot after must have one rd.luks.key
# on its command line.  Without it the first boot is typed, as below.
#
# REST_SERVER (required, so that leaving it out is never a silent drive
# repository): restic's rest-server binary (Bigfoot runs Debian's
# restic-rest-server 0.13.0; upstream calls it rest-server), started here on
# 127.0.0.1 at a free port with --private-repos, its data in DISK_DIR's
# rest/, a fresh bcrypt login for user bs1 (WORK_DIR/keys/rest-password,
# rest.htpasswd: python3's bcrypt), and stopped by its PID; the guests reach
# it through slirp as rest:http://bs1@10.0.2.2:PORT/bs1, bs1-qemu.py's
# --rest-repo, with --rest-password the fresh one (never Bigfoot's store,
# never ~/.ssh/backshot1/rest-password).  none: the repository on
# bs1-qemu.py's drive, as before 2026-12-13.
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); SET_DIR the mirror of the two pinned builds' sysupdate sets
# (testvm/kdelinux/pins.sh; Chopin's /bkoscratch/rebuild-inputs/kdelinux/
# sysupdate, as make-kdelinux.sh reads it); TOOLS_DIR bko-holt and
# rustic-bko for bs1-qemu.py (built from the commit under test).  Give them
# as absolute paths: cmp-run.sh runs CMD from ~/backotter-work.  --luks is
# the A100's run: the root LUKS2, the passphrase a fresh one in
# WORK_DIR/keys/disk-passphrase (lower-case letters and digits, which QEMU's
# sendkey types as themselves; no final newline, as BackShot1 keeps it),
# typed on the keyboard through QEMU's monitor at Plymouth's prompt
# (omarchy/type-luks-passphrase.py, blind, more than once: K5 found the
# prompt on the screen only), as a person types it on the A100, at V1's
# first boot alone: every later boot starts no typer, so one that asked
# would never answer SSH, and each must say UNLOCK=drive (bs1-verify
# --unlock: its journal shows the drive's key opened the root).
#
# Everything is written in WORK_DIR: the stick's copy (stick/add-ssh-key.sh
# adds a fresh key and the fixed host key), a 64 GiB NVMe disk with the
# A100's serial S7XMNF0Y787118, a USB drive (ext4, label BKOBACKUPA: the
# label of bs1-qemu.py's drive, which family U's addon names, so that
# drive opens the root later as this one does) laid out as the A100's
# partition 4 bs1-a100 (backshot1/kdelinux/: the bootstrap, install.sh,
# pins.sh, steps.sh; backshot1/keys/; iso/kdelinux/sysupdate/: SHA256SUMS
# and its .gpg) and attached at every boot, as the A100's stick stays in;
# V1's erofs as a read-only virtio disk (serial BKOKDLV1: the drive
# needn't hold 8 GB; the bootstrap's --image), two 64 MiB scratch disks
# sharing the serial BKODUPSERIAL, OVMF's variables, keys, console logs
# (the installed system gets a console=ttyS0 addon: --serial-console; the
# A100 doesn't), and bs1/ for bs1-qemu.py.  Steps:
#
#   rescue   the stick: kdelinux-bootstrap.sh refuses a serial no disk has,
#            one two disks share, the drive's (a USB disk), and after the
#            install the target with its ESP mounted, each before writing
#            anything (the two scratch disks' bytes unchanged); then
#            "kdelinux-bootstrap.sh [--luks] --serial-console --image ...
#            S7XMNF0Y787118 SET_DIR KEYS_DIR kdltest": BKO-KDELINUX-INSTALL-OK,
#            nothing of the disk mounted or open (no mapping root or
#            bko-kdl-check, no /run/bko-kdelinux.*), "Linux Boot Manager"
#            first in BootOrder, the drive unmounts; --luks: LUKS2, and the
#            passphrase in no process's command line or environment while it
#            ran and in neither log
#   first    V1's first boot, from NVRAM (typed): SSH as root with the fixed
#            host key, the boot up (running or degraded), IMAGE_VERSION V1,
#            /usr V1's image file, root on LUKS2 opened as root (--luks);
#            steps.sh first-boot --keep-target (graphical stays), user-files,
#            transfers; 30 s on, V1's UKI blessed (no counter); then
#            "backshot1 stage"'s files put on the drive mounted on V1 (its
#            scripts, bs1.conf, TOOLS_DIR's two, keys/, and with a REST
#            server BACKUP_REPO and keys/rest-password; the tools run) and
#            "backshot1 adopt"'s bs1-adopt from it: it passes, --luks: family
#            U recorded and the addon on the ESP; adopt's files (/etc/
#            backshot1, the sleep and sshd drop-ins, the host key, the host
#            name, the ESP's addons) by SHA-256 in adopt-files.txt
#   update   V1 again, nothing typed (so every boot after): UNLOCK=drive
#            (--luks), adopt's files as adopt left them; steps.sh update
#            from SET_DIR's V2 files, served on the host (10.0.2.2) as
#            make-kdelinux.sh does: V2's UKI and image file there
#   v2       the default: V2, its first boot; UNLOCK=drive, and adopt's files
#            the same in V2's own /etc layer, carried from V1's by the
#            update, with no second adopt; steps.sh version, user-files,
#            then oneshot V1; V2 blessed 30 s on
#   v1       V1, by the one-shot: UNLOCK=drive, adopt's files; its own /etc
#            (bko-version V1); user-files
#   v2again  V2, the default again: UNLOCK=drive, adopt's files; bko-version
#            V2; the layout (two image files and UKIs, uncounted; etc_V1 and
#            etc_V2 mstacks; tester's home a subvolume with snapper's
#            snapshot 1; simple quotas; no one-shot left); --luks: the
#            passphrase in no file of /etc, /root, /var/log or /boot
#   bs1      the disk as a guest dir (WORK_DIR/guest: the disk, root's key,
#            the NVRAM with bootctl's entry, --uefi --no-secure-boot, the
#            passphrase as luks-passphrase) for bs1-qemu.py --adopted (its
#            drive starts with keys/disk-passphrase, its source boots with
#            nothing typed and says UNLOCK=drive, its first bs1-adopt must
#            change no LUKS file; --luks: --luks-typed --luks-monitor, typed
#            at TYPE_AT's seconds, for the boot without the drive), with
#            --rest-repo and --rest-password (REST_SERVER), whose own checks
#            must PASS
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image, the REST server's
# data and bs1-qemu.py's work (its overlay of the disk, which the restore
# fills, and its drive) in DIR instead: a cool disk.  PORT (default 3031;
# bs1-qemu.py takes PORT+1; no other rehearsal takes either) must be free on
# 127.0.0.1.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh, where it isn't
# ../../stick's.
#
# Run it under `cmp-run.sh --reserve 8 10` with WEAR_TAG=kdelinux:rehearse,
# WORK_DIR /mnt/bko-ram/kde-wt and DISK_DIR=/bkoscratch/kde-wt (never
# /bkoscratch itself), from the ~/backotter-work/kde-wt copy of this branch
# (rsync'd there: never sync-hosts), on a host that has SET_DIR (Chopin) and
# that `testvm/pick-host --reserve 8 10` gives, e.g.:
#   cd /mnt/bko-ram && WEAR_TAG=kdelinux:rehearse DISK_DIR=/bkoscratch/kde-wt \
#     REST_SERVER=$HOME/backotter-work/kde-wt/tools/rest-server \
#     ~/backotter-work/cmp-run.sh --reserve 8 10 \
#     $HOME/backotter-work/kde-wt/testvm/realworld/kdelinux-bootstrap-qemu.sh --luks \
#     "$(ls -t $HOME/backotter-work/images/linux/test/*.img | head -n 1)" \
#     /bkoscratch/rebuild-inputs/kdelinux/sysupdate $HOME/backotter-work/kde-wt/tools \
#     /mnt/bko-ram/kde-wt
# (TOOLS_DIR: bko-holt and rustic-bko, and rest-server (amd64), copied there
# by hand.)  "--luks --untyped" there is the A100's default way, nothing
# typed at V1's first boot either.  Estimates: memory, QEMU's 6 GiB and its overhead; in WORK_DIR
# the stick's copy and overlay (a few GiB), the logs; in DISK_DIR ~20 GB of
# disk (two versions, encrypted: no sparse blocks), the REST server's
# repository (~10 GB: what the drive held before) and bs1/'s ~20 GB overlay,
# its drive and the stick's copy.  This script can't tell whether it runs
# under a reservation.  The update reads ~8 GB from SET_DIR.
#
# Prints PASS and exits 0 if all of that held, after deleting the bulk (the
# stick's copies, the drives, the NVMe disk, the REST server's data;
# bs1-qemu.py --discard-on-pass its own); logs and keys stay.  On a failure
# all of it stays: move WORK_DIR to /bkoscratch/kde-wt (DISK_DIR is there
# already).

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
LUKS=no UNTYPED=no
[[ ${1:-} != --luks ]] || { LUKS=yes; shift; }
if [[ ${1:-} == --untyped ]]; then
    [[ $LUKS == yes ]] || { echo "kdelinux-bootstrap-qemu: --untyped goes after --luks" >&2; exit 1; }
    UNTYPED=yes
    shift
fi
IMG=${1:?usage: kdelinux-bootstrap-qemu.sh [--luks [--untyped]] TEST_IMG SET_DIR TOOLS_DIR WORK_DIR [PORT]}
SET=${2:?}
TOOLS=${3:?}
W=${4:?}
PORT=${5:-3031}
HERE=$(cd "$(dirname "$0")" && pwd)
KDL=$HERE/../kdelinux
OVMF=/usr/share/OVMF
# LABEL: bs1-qemu.py's drive's (its LABEL), which the addon adopt writes
# here names: that drive must open the root as this one does.
SERIAL=S7XMNF0Y787118 LABEL=BKOBACKUPA HOST=kdltest DUP=BKODUPSERIAL
MEMORY=6144
# Typed at Plymouth's prompt, blind: after systemd-boot's menu (its keys are
# hot keys there), then again for a slow boot (seconds after power-on).
# Only until adopt: ADOPTED=yes boots start no typer (--untyped: none does).
TYPE_AT=(30 50 75 105 140 180 230)
ADOPTED=no
# The files bs1-adopt writes, which a later boot must have as it left them
# (V2's /etc layer is started from V1's by the update): a line each, by
# SHA-256.  Its own files alone, not the image's (V2's may differ from V1's
# in /etc's lower layer).  ls first: the ESP is gpt-auto's automount at /boot.
ADOPT_FILES='ls /boot/loader >/dev/null 2>&1; find /etc/backshot1 /etc/systemd/sleep.conf.d/90-backshot1.conf /etc/ssh/sshd_config.d/00-backshot1.conf /etc/ssh/ssh_host_ed25519_key /etc/ssh/ssh_host_ed25519_key.pub /etc/hostname /boot/loader/addons -type f 2>/dev/null | LC_ALL=C sort | while read -r f; do echo "$f $(sha256sum <"$f" | cut -c1-16)"; done'
BS=$HERE/backshot1
# kdelinux-bootstrap.sh --unlock-from's one-off addon, at /boot.
FIRST_ADDON=/boot/loader/addons/bs1-firstboot.addon.efi
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "kdelinux-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG ]] || die "no $IMG"
[[ -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ]] || die "no $TOOLS/bko-holt or $TOOLS/rustic-bko"
# shellcheck source=../kdelinux/pins.sh
. "$KDL/pins.sh"
for b in SHA256SUMS SHA256SUMS.gpg kde-linux_${V1}_root-x86-64.erofs kde-linux_${V2}.efi kde-linux_${V2}_root-x86-64.erofs kde-linux_${V2}_root-x86-64.caibx; do
    [[ -s $SET/$b ]] || die "no $SET/$b"
done
# The small one here; the rest by the sums the bootstrap pins, which
# install.sh and sysupdate check the bytes against.
[[ $(sha256sum <"$SET/kde-linux_${V2}_root-x86-64.caibx" | cut -d' ' -f1) == "${PIN[kde-linux_${V2}_root-x86-64.caibx]}" ]] ||
    die "kde-linux_${V2}_root-x86-64.caibx's SHA-256 isn't the pinned one"
for c in qemu-system-x86_64 qemu-img ssh-keygen openssl sfdisk mkfs.ext4 python3; do command -v $c >/dev/null || die "no $c"; done
REST_SERVER=${REST_SERVER:-}
case $REST_SERVER in
'') die "REST_SERVER=FILE (restic's rest-server, for a throwaway network repository as the A100's) or REST_SERVER=none (the repository on bs1-qemu.py's drive)" ;;
none) REST_SERVER= ;;
*) if [[ ! -x $REST_SERVER ]] || ! "$REST_SERVER" --version >/dev/null 2>&1; then
       die "REST_SERVER $REST_SERVER doesn't run here (restic's rest-server, built for this host)"
   fi
   python3 -c 'import bcrypt' 2>/dev/null || die "no python3 bcrypt module, for the REST server's htpasswd" ;;
esac

K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
rm -f "$W/typer-first.log"      # (an earlier run's in WORK_DIR)
ssh-keygen -q -t ed25519 -N '' -C kdelinux-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@kdelinux-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'kdelinux-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
(umask 077; openssl rand -base64 18 >"$K/tester-password")
HASH=$(openssl passwd -6 -stdin <"$K/tester-password")
PASS=$K/disk-passphrase
if [[ $LUKS == yes ]]; then
    (umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
    [[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"
fi

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
INTERNAL=$D/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" 64G
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The two scratch disks with one serial (the ambiguous refusal).
for n in 1 2; do rm -f "$W/dup$n.raw"; truncate -s 64M "$W/dup$n.raw"; done
dup_sums() { sha256sum "$W/dup1.raw" "$W/dup2.raw" | cut -d' ' -f1 | paste -sd ' ' -; }
dups_before=$(dup_sums)
# The drive: one ext4 partition laid out as the A100's bs1-a100 is by hand
# before its bootstrap (docs/design/kde-linux.md, "The A100 runbook").
rm -rf "$W/drive.d" "$W/drive.raw"
mkdir -p "$W/drive.d/backshot1/kdelinux" "$W/drive.d/backshot1/keys" "$W/drive.d/iso/kdelinux/sysupdate"
cp "$HERE/kdelinux-bootstrap.sh" "$KDL/install.sh" "$KDL/pins.sh" "$KDL/steps.sh" "$W/drive.d/backshot1/kdelinux/"
cp "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$W/drive.d/backshot1/keys/"
[[ $LUKS == no ]] || cp -p "$PASS" "$W/drive.d/backshot1/keys/"
cp "$SET/SHA256SUMS" "$SET/SHA256SUMS.gpg" "$W/drive.d/iso/kdelinux/sysupdate/"
# --luks: the watcher, for any process whose command line or environment
# holds the passphrase while the bootstrap runs (five times a second).
cat >"$W/drive.d/backshot1/kdelinux/pw-watch.sh" <<'SH'
#!/bin/sh
# pw-watch.sh KEY_FILE HITS STOP: until STOP exists.
while [ ! -e "$3" ]; do
    grep -laF -f "$1" /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null |
        while read -r f; do p=${f%/*}; echo "${p#/proc/} $(cat "$p/comm" 2>/dev/null) ${f##*/}"; done >>"$2"
    sleep 0.2
done
SH
truncate -s 1G "$W/drive.raw"
sfdisk -q --label gpt "$W/drive.raw" <<<",,L"
mkfs.ext4 -q -F -L "$LABEL" -E offset=1048576 -d "$W/drive.d" "$W/drive.raw" 1000M
rm -rf "$W/drive.d"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=kdelinux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=kdelinux-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on_t SECONDS USER CMD...; on USER CMD... (120 s): CMD over ssh, stdin as given.
on_t() { local t=$1 who=$2; shift 2; timeout --foreground "$t" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
on() { on_t 120 "$@" </dev/null; }
# steps USER-less: steps.sh STEP ARGS as root, read over SSH (as on the A100).
steps() { on_t "${STEPS_TIMEOUT:-600}" root "bash -s -- $*" <"$KDL/steps.sh"; }

port_free() {
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$1" 2>/dev/null
}
port_free "$((PORT + 1))" || die "127.0.0.1:$((PORT + 1)) (bs1-qemu.py's) is taken: give another PORT"

qemu_pid="" typer_pid="" http_pid="" rest_pid=""
vm() {      # vm NAME [rescue]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    if [[ ${2:-} == rescue ]]; then
        d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
            -drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL"
            -drive "if=none,id=v1,format=raw,readonly=on,file=$SET/kde-linux_${V1}_root-x86-64.erofs" -device "virtio-blk-pci,drive=v1,serial=BKOKDLV1"
            -drive "if=none,id=dup1,format=raw,file=$W/dup1.raw" -device "virtio-blk-pci,drive=dup1,serial=$DUP"
            -drive "if=none,id=dup2,format=raw,file=$W/dup2.raw" -device "virtio-blk-pci,drive=dup2,serial=$DUP")
    else
        # The installed disk's boots: the drive too, as the A100's stick
        # (its partition 4) stays in; boot order by NVRAM alone.
        d+=(-drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL")
    fi
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict; a listener (another
    # VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    rm -f "$W/monitor-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$MEMORY" -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -machine q35 \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        on "$1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
vm_kill() {     # this script's QEMU (by its pid), if it still runs
    typer_stop
    [[ -n $qemu_pid ]] || return 0
    if kill "$qemu_pid" 2>/dev/null; then sleep 3; kill -9 "$qemu_pid" 2>/dev/null || true; fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    typer_stop
    [[ -n $qemu_pid ]] || return 0
    on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 180); do kill -0 "$qemu_pid" 2>/dev/null || { wait "$qemu_pid" 2>/dev/null || true; qemu_pid=; return 0; }; sleep 1; done
    echo "  (QEMU didn't power off in 180 s: killed)"
    vm_kill
}
trap 'typer_stop; [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true; [[ -z $http_pid ]] || kill "$http_pid" 2>/dev/null || true; [[ -z $rest_pid ]] || kill "$rest_pid" 2>/dev/null || true' EXIT

# rest_code URL [PASSWORD_FILE]: the HTTP status of a HEAD of URL, with user
# bs1's login from the file (read inside Python, never an argument); 0 if
# nothing answers.
rest_code() {
    python3 - "$@" <<'PY'
import base64, sys, urllib.error, urllib.request
req = urllib.request.Request(sys.argv[1], method="HEAD")
if len(sys.argv) > 2:
    with open(sys.argv[2], "rb") as f:
        req.add_header("Authorization", "Basic " + base64.b64encode(b"bs1:" + f.read()).decode())
try:
    urllib.request.urlopen(req, timeout=5)
    print(200)
except urllib.error.HTTPError as e:
    print(e.code)
except Exception:
    print(0)
PY
}

# The throwaway REST server (REST_SERVER): a fresh login, its data in
# DISK_DIR's rest/, on 127.0.0.1 (the guests' 10.0.2.2).
REST_URL=""
if [[ -n $REST_SERVER ]]; then
    (umask 077; openssl rand -hex 24 | tr -d '\n' >"$K/rest-password")
    (umask 077; python3 -c 'import bcrypt, sys; print("bs1:" + bcrypt.hashpw(open(sys.argv[1], "rb").read(), bcrypt.gensalt()).decode())' \
        "$K/rest-password" >"$K/rest.htpasswd")
    rport=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    rm -rf "$D/rest"; mkdir -p "$D/rest"
    "$REST_SERVER" --listen "127.0.0.1:$rport" --path "$D/rest" --private-repos --htpasswd-file "$K/rest.htpasswd" \
        --log "$W/rest-access.log" >"$W/rest-server.log" 2>&1 &
    rest_pid=$!
    for _ in $(seq 30); do [[ $(rest_code "http://127.0.0.1:$rport/") == 0 ]] || break; sleep 1; done
    # 404: the login is taken and there is no repository yet; 401 without it.
    check "the throwaway REST server ($REST_SERVER, 127.0.0.1:$rport) takes bs1's login and refuses none" \
        test "$(rest_code "http://127.0.0.1:$rport/bs1/probe/config" "$K/rest-password") $(rest_code "http://127.0.0.1:$rport/bs1/probe/config")" = "404 401"
    ((${#fails[@]} == 0)) || die "the REST server isn't right (rest-server.log)"
    REST_URL=rest:http://bs1@10.0.2.2:$rport/bs1
fi

# disk_boot NAME: the installed disk from NVRAM, with the drive; the
# passphrase typed (--luks) until adopt, never after (ADOPTED=yes: then a
# boot that asked would never answer), nor with --untyped; false if root's
# SSH never answers (its QEMU killed).
disk_boot() {
    local t0=$SECONDS how="nothing typed"
    vm "$1"
    if [[ $LUKS == yes && $ADOPTED == no && $UNTYPED == no ]]; then
        python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${TYPE_AT[@]}" >"$W/typer-$1.log" 2>&1 &
        typer_pid=$!
        how="the passphrase typed"
    fi
    if wait_ssh root 600; then
        typer_stop
        echo "  ok    $1: root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on ($how)"
        return 0
    fi
    echo "  FAIL  $1: the installed disk never answered on SSH (console-$1.log)"
    fails+=("$1: boot")
    vm_kill
    return 1
}
# booted NAME V: the checks of every boot of the installed disk (facts in
# WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 v=$2
    on_t 300 root 'systemctl is-system-running --wait' </dev/null >"$W/$n-state.txt" 2>&1 || true
    # KDE Linux has no hostname command.  findmnt -v: /usr's source is the
    # image file, mounted with X-mount.subdir=usr (without -v FILE[/usr]).
    on root '. /usr/lib/os-release; echo "IMAGE_VERSION=$IMAGE_VERSION"; cat /etc/bko-version 2>/dev/null; cat /proc/sys/kernel/hostname; cat /proc/cmdline
             findmnt -vno SOURCE,FSTYPE /usr; findmnt -no SOURCE,FSTYPE,OPTIONS /; findmnt -no SOURCE,FSTYPE /system
             cryptsetup status root 2>&1; lsblk -o NAME,TYPE,FSTYPE,PARTLABEL,MOUNTPOINTS; ls /boot >/dev/null; ls -la /boot/EFI/Linux /boot/loader/addons
             bootctl status 2>/dev/null | grep -E "Current Entry|Default Entry|Boot counting"; efibootmgr; systemctl --failed --no-legend --plain' >"$W/$n-facts.txt" 2>&1 || true
    check "$n: the boot is up: $(tr '\n' ' ' <"$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "$n: IMAGE_VERSION is $v" grep -qx "IMAGE_VERSION=$v" "$W/$n-facts.txt"
    check "$n: /usr is kde-linux_$v.erofs" grep -qxE "(/sysroot)?/system/kde-linux_$v\.erofs +erofs" "$W/$n-facts.txt"
    check "$n: the host name is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
    if [[ $LUKS == yes ]]; then
        check "$n: / is on LUKS2 opened as root, on nvme0n1p2" on root 'cryptsetup status root | grep -qE "^ *type: +LUKS2$" &&
            cryptsetup status root | grep -qE "^ *device: +/dev/nvme0n1p2$"'
    fi
}

# first_untyped: --untyped's first boot, before anything is staged on it: no
# typer ran, the one-off addon is on the ESP, and bs1-common's own
# unlock_how (family U, what bs1-verify --unlock asks), read over SSH, says
# this boot's journal shows the drive's key opened root by one unit.
first_untyped() {
    local how
    how=$( { sed -n '/^unlock_how() {/,/^}/p; /^cryptsetup_units() {/,/^}/p' "$BS/bs1-common"; echo 'unlock_how root U'; } |
        on_t 120 root 'bash -s' 2>"$W/first-unlock.txt") || true
    echo "unlock_how root U: $how" >>"$W/first-unlock.txt"
    check "first: no typer was started" test ! -e "$W/typer-first.log"
    check "first: nothing typed, and the drive's key opened the root (this boot's journal: ${how:-no answer, first-unlock.txt})" test "$how" = drive
    check "first: the bootstrap's one-off addon is on the ESP" on root "ls /boot/loader >/dev/null 2>&1; test -s $FIRST_ADDON"
    one_key first
}
# one_key NAME: --untyped: one rd.luks.key on this boot's command line.
one_key() {
    check "$1: one rd.luks.key on the kernel's command line" test "$(on root 'grep -o "rd\.luks\.key=" /proc/cmdline | wc -l' | tr -d '[:space:]')" = 1
}

# stage_adopt: right after V1's first boot, what the A100's run does then
# (docs/design/kde-linux.md, "The A100 runbook"): "backshot1 stage TOOLS_DIR"
# (the same files, by scp, onto the drive mounted on the installed system),
# then "backshot1 adopt" (sh bs1-adopt from the drive).  adopt.log; the
# drive unmounted after.
stage_adopt() {
    local bs=$B/backshot1 conf=$W/bs1.conf rc=0
    { echo "SOURCE_HOST=$HOST"; echo "INTERNAL_SERIAL=$SERIAL"; echo "BACKUP_LABEL=$LABEL"; echo "BACKUP_FSTYPE=ext4"
      [[ -z $REST_URL ]] || echo "BACKUP_REPO=$REST_URL"; } >"$conf"
    on root "mkdir -p $B && mount -t ext4 LABEL=$LABEL $B && mkdir -p $bs/bin $bs/runs $bs/keys && chmod 700 $bs/keys" &&
        scp "${SCP_OPTS[@]}" "$BS"/bs1-{common,backup,restore,verify,manifest,ostree,abroot,steamos,sysupdate,adopt,luks,unlock-key,list,to-stick,efi,hold,xcheck,zimaos} \
            "$BS/bs1-rustic" "$HERE/../ostree_paths.py" "$HERE/../holttest1d/judge.py" root@127.0.0.1:$bs/ &&
        scp "${SCP_OPTS[@]}" "$conf" root@127.0.0.1:$bs/bs1.conf &&
        scp "${SCP_OPTS[@]}" "$TOOLS/bko-holt" "$TOOLS/rustic-bko" root@127.0.0.1:$bs/bin/ &&
        scp "${SCP_OPTS[@]}" "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" root@127.0.0.1:$bs/keys/ &&
        { [[ -z $REST_URL ]] || on_t 60 root "umask 077 && cat >$bs/keys/rest-password && chmod 600 $bs/keys/rest-password" <"$K/rest-password"; } &&
        on root "chmod 755 $bs/bs1-* $bs/bin/* && chmod 600 $bs/keys/ssh_host_ed25519_key && { [ ! -e $bs/keys/disk-passphrase ] || chmod 600 $bs/keys/disk-passphrase; } &&
                 $bs/bin/bko-holt --version && $bs/bin/rustic-bko --version" >"$W/stage.log" 2>&1 || rc=$?
    check "staged on the drive as backshot1 stage does, and the tools run on V1 (stage.log)" test "$rc" = 0
    ((rc == 0)) || return 1
    on_t 1800 root "sh $bs/bs1-adopt" </dev/null >"$W/adopt.log" 2>&1 && rc=0 || rc=$?
    check "bs1-adopt passes on V1 (adopt.log)" test "$rc" = 0
    if [[ $LUKS == yes ]]; then
        check "family U is recorded, and the addon is on the ESP" on root '. /etc/backshot1/luks-unlock && test "$family" = U &&
            { ls /boot/loader >/dev/null 2>&1; test -s /boot/loader/addons/bs1-luks.addon.efi; }'
    fi
    [[ $UNTYPED == no ]] || check "the bootstrap's one-off addon is gone from the ESP after adopt" \
        on root "ls /boot/loader/addons/bs1-luks.addon.efi >/dev/null && test ! -e $FIRST_ADDON && ! grep -rqsF bs1-firstboot /etc/backshot1"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" 2>&1 || true
    check "adopt's files are listed (adopt-files.txt), its sleep drop-in among them" \
        grep -q "^/etc/systemd/sleep.conf.d/90-backshot1.conf " "$W/adopt-files.txt"
    [[ $LUKS == no ]] || check "adopt's files have its LUKS record and the addon" \
        sh -c 'grep -q "^/etc/backshot1/luks-unlock " "$1" && grep -q "^/boot/loader/addons/bs1-luks.addon.efi " "$1"' _ "$W/adopt-files.txt"
    on root "umount $B" || true
}

# adopted NAME V: a boot after adopt, nothing typed (disk_boot started no
# typer): --luks, bs1-verify --unlock from the drive says UNLOCK=drive (this
# boot's journal: the drive's key opened the root, one cryptsetup unit);
# and adopt's files are as adopt left them on V1, in V's own /etc layer.
adopted() {
    local n=$1 v=$2
    if [[ $LUKS == yes ]]; then
        on_t 300 root "mkdir -p $B && mount -t ext4 LABEL=$LABEL $B && bash $B/backshot1/bs1-verify --unlock; rc=\$?; umount $B; exit \$rc" \
            </dev/null >"$W/$n-unlock.txt" 2>&1 || true
        check "$n: nothing typed, and the drive's key opened the root: $(grep -m1 '^UNLOCK=' "$W/$n-unlock.txt" || echo "no UNLOCK= ($n-unlock.txt)")" \
            grep -qx UNLOCK=drive "$W/$n-unlock.txt"
        [[ $UNTYPED == no ]] || one_key "$n"
    fi
    on root "$ADOPT_FILES" >"$W/$n-adopt-files.txt" 2>&1 || true
    check "$n: adopt's files in $v's /etc and the ESP are as adopt left them on V1 (no second adopt)" cmp -s "$W/adopt-files.txt" "$W/$n-adopt-files.txt"
}

echo "== rescue: the stick, a blank $SERIAL, the drive, V1's erofs, two disks sharing $DUP"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
B=/mnt/bs1-backup P=/mnt/bs1-backup/backshot1/kdelinux
KD=$B/backshot1/keys S=$B/iso/kdelinux/sysupdate
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B'" || die "the stick can't mount the drive"
OPTS_LUKS=""
[[ $LUKS == no ]] || OPTS_LUKS=--luks
[[ $UNTYPED == no ]] || OPTS_LUKS+=" --unlock-from $LABEL"
BOOT_ARGS="$OPTS_LUKS --serial-console --image /dev/disk/by-id/virtio-BKOKDLV1"
# refused WHAT SERIAL PATTERN: the bootstrap stops, saying PATTERN, before writing anything.
refused() {
    local out rc=0
    out=$(on_t 300 backotter "sudo -n bash $P/kdelinux-bootstrap.sh $BOOT_ARGS $2 $S $KD $HOST" </dev/null 2>&1) || rc=$?
    printf '%s\n' "$out" >>"$W/refusals.log"
    check "a serial $1 is refused ($2: $(tail -n 1 <<<"$out"))" sh -c "test $rc -ne 0 && printf '%s' \"\$1\" | grep -qE \"\$2\"" _ "$out" "$3"
}
refused "no disk has" NOSUCHSERIAL0 "no disk has serial NOSUCHSERIAL0"
refused "two disks share" "$DUP" "2 disks have serial $DUP"
drive_serial=$(on backotter "lsblk -dno SERIAL \"/dev/\$(lsblk -no PKNAME \"\$(findmnt -no SOURCE $B)\")\"" | tr -d '[:space:]') || drive_serial=""
if [[ -n $drive_serial ]]; then
    refused "of a USB disk (the drive's)" "$drive_serial" "is a USB disk"
else
    echo "  note  lsblk gives the drive no serial: the USB refusal not tried"
fi
if [[ $UNTYPED == yes ]]; then
    # The target itself, a drive label no device has: refused (after the
    # disk's own checks), the disk still blank.
    rc=0
    out=$(on_t 300 backotter "sudo -n bash $P/kdelinux-bootstrap.sh --luks --unlock-from BKONOSUCH --serial-console --image /dev/disk/by-id/virtio-BKOKDLV1 $SERIAL $S $KD $HOST" </dev/null 2>&1) || rc=$?
    printf '%s\n' "$out" >>"$W/refusals.log"
    check "a drive label no device has is refused (BKONOSUCH: $(tail -n 1 <<<"$out"))" \
        sh -c 'test "$1" -ne 0 && printf "%s" "$2" | grep -q "no device has that file system label"' _ "$rc" "$out"
    check "the target has no partition after it" on backotter '! ls /dev/nvme0n1p* 2>/dev/null | grep -q .'
fi
t0=$SECONDS
set +e
if [[ $LUKS == yes ]]; then
    on_t 3600 backotter "sudo -n bash -c 'rm -f /run/bko-pw-hits /run/bko-pw-stop && setsid -f sh $P/pw-watch.sh $KD/disk-passphrase /run/bko-pw-hits /run/bko-pw-stop </dev/null >/dev/null 2>&1 && cd / && bash $P/kdelinux-bootstrap.sh $BOOT_ARGS $SERIAL $S $KD $HOST'" </dev/null >"$W/bootstrap.log" 2>&1
    rc=$?
    on backotter 'sudo -n touch /run/bko-pw-stop; sleep 2' || true
else
    on_t 3600 backotter "sudo -n bash -c 'cd / && bash $P/kdelinux-bootstrap.sh $BOOT_ARGS $SERIAL $S $KD $HOST'" </dev/null >"$W/bootstrap.log" 2>&1
    rc=$?
fi
set -e
echo "  kdelinux-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^install.sh: exit' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "kdelinux-bootstrap.sh ran to the end" grep -qx BKO-KDELINUX-INSTALL-OK "$W/bootstrap.log"
check "it installed $V1" grep -q "KDE Linux $V1 from" "$W/bootstrap.log"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE 'nvme0n1|/dev/mapper/(root|bko-kdl-check)'"
check "nothing of it is left open (no mapping root or bko-kdl-check)" on backotter '! ls /dev/mapper | grep -qxE "root|bko-kdl-check"'
check "no work directory is left (/run/bko-kdelinux.*, /run/bko-kdl-*)" on backotter '! ls -d /run/bko-kdelinux.* /run/bko-kdl-* 2>/dev/null | grep -q .'
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
entry=$(awk '/^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\*? Linux Boot Manager/ { print substr($1, 5, 4); exit }' "$W/efibootmgr-rescue.txt")
check "bootctl's NVRAM entry \"Linux Boot Manager\" is first in BootOrder" grep -qE "^BootOrder: ${entry:-none}" "$W/efibootmgr-rescue.txt"
if [[ $LUKS == yes ]]; then
    check "the root volume is LUKS2" grep -qE '^Version:[[:space:]]+2$' "$W/bootstrap.log"
    on backotter 'cat /run/bko-pw-hits 2>/dev/null' >"$W/pw-hits.txt" || true
    check "no process had the passphrase in its command line or environment: $(tr '\n' ' ' <"$W/pw-hits.txt")" test ! -s "$W/pw-hits.txt"
    unlogged() { ! grep -qaF -f "$PASS" "$W/bootstrap.log" &&
                 on backotter "sudo -n sh -c '! grep -qaF -f $KD/disk-passphrase /var/log/bko-kdelinux-bootstrap.log'"; }
    check "the passphrase is in neither log (here, the stick's /var/log)" unlogged
fi
if ((${#fails[@]} == 0)); then
    # The target, its ESP mounted: refused, and the ESP's files unchanged.
    on backotter 'sudo -n sh -c "mkdir -p /run/kdl-esp && mount -o ro /dev/nvme0n1p1 /run/kdl-esp"' || true
    refused "of a disk with something mounted (the target, its ESP)" "$SERIAL" "is in use: /dev/nvme0n1p1 mounted at /run/kdl-esp"
    check "the ESP is still there after the refusal" on backotter 'test -d /run/kdl-esp/EFI/Linux'
    on backotter 'sudo -n sh -c "umount /run/kdl-esp; rmdir /run/kdl-esp"' || true
fi
check "the drive unmounts" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'
check "the refusals wrote nothing on the two disks sharing $DUP" test "$(dup_sums)" = "$dups_before"

if ((${#fails[@]} == 0)) && disk_boot first; then
    booted first "$V1"
    [[ $UNTYPED == no ]] || first_untyped
    STEPS_TIMEOUT=300 steps first-boot --keep-target --by kdelinux-bootstrap-qemu --password-hash "'$HASH'" "$V1" >"$W/steps-first.log" 2>&1 &&
        STEPS_TIMEOUT=120 steps user-files "$V1" >>"$W/steps-first.log" 2>&1 &&
        STEPS_TIMEOUT=60 steps transfers >>"$W/steps-first.log" 2>&1 && rc=0 || rc=$?
    check "steps.sh first-boot, user-files and transfers (steps-first.log)" test "$rc" = 0
    check "tester's home is a subvolume with snapper's snapshot 1" on root 'btrfs subvolume show /home/tester >/dev/null && test -d /home/tester/.snapshots/1/snapshot'
    sleep 30
    check "V1's UKI is blessed (no counter left)" on root "ls /boot/EFI/Linux/kde-linux_$V1.efi"
    # The A100's order: BackShot1's stage and adopt now, so the first boot
    # is the only one anyone types at.
    if ((${#fails[@]} == 0)); then
        echo "== adopt: backshot1 stage and adopt on V1, after its first boot"
        stage_adopt || true
    fi
    vm_off root 'systemctl poweroff'
    ((${#fails[@]})) || ADOPTED=yes
fi

if ((${#fails[@]} == 0)); then
    # The mirror: SHA256SUMS(.gpg) and V2's three files, served on the host.
    rm -rf "$W/mirror"; mkdir -p "$W/mirror"
    for b in SHA256SUMS SHA256SUMS.gpg kde-linux_${V2}.efi kde-linux_${V2}_root-x86-64.erofs kde-linux_${V2}_root-x86-64.caibx; do
        ln -s "$SET/$b" "$W/mirror/$b"
    done
    hport=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    python3 -m http.server --bind 127.0.0.1 --directory "$W/mirror" "$hport" >"$W/http.log" 2>&1 &
    http_pid=$!
    echo "== update: V2 ($V2) by systemd-sysupdate from the mirror at 10.0.2.2:$hport (update.log)"
    if disk_boot update; then
        adopted update "$V1"
        t1=$SECONDS
        STEPS_TIMEOUT=3600 steps update "http://10.0.2.2:$hport/" >"$W/update.log" 2>&1 && rc=0 || rc=$?
        echo "  steps.sh update: exit $rc after $((SECONDS - t1)) s"
        check "steps.sh update exits 0" test "$rc" = 0
        check "V2's UKI and image file are there" on root "ls /boot/EFI/Linux/kde-linux_$V2*.efi /system/kde-linux_$V2.erofs"
        vm_off root 'systemctl poweroff'
    fi
    kill "$http_pid" 2>/dev/null || true; http_pid=
fi

if ((${#fails[@]} == 0)) && disk_boot v2; then
    booted v2 "$V2"
    adopted v2 "$V2"
    { steps version "$V2" && steps user-files "$V2"; } >"$W/steps-v2.log" 2>&1 && rc=0 || rc=$?
    check "steps.sh version and user-files on V2" test "$rc" = 0
    sleep 30
    check "V2's UKI is blessed (no counter left)" on root "ls /boot/EFI/Linux/kde-linux_$V2.efi"
    oneshot=$(steps oneshot "$V1" 2>>"$W/steps-v2.log" | tail -n 1) || oneshot=""
    check "steps.sh oneshot $V1: $oneshot" test -n "$oneshot"
    vm_off root 'systemctl poweroff'
fi

if ((${#fails[@]} == 0)) && disk_boot v1; then
    booted v1 "$V1"
    adopted v1 "$V1"
    check "V1's own /etc: bko-version $V1" test "$(on root cat /etc/bko-version)" = "$V1"
    steps user-files "$V1" >"$W/steps-v1.log" 2>&1 && rc=0 || rc=$?
    check "steps.sh user-files on V1" test "$rc" = 0
    vm_off root 'systemctl poweroff'
fi

if ((${#fails[@]} == 0)) && disk_boot v2again; then
    booted v2again "$V2"
    adopted v2again "$V2"
    check "V2's own /etc: bko-version $V2" test "$(on root cat /etc/bko-version)" = "$V2"
    on root "set -x; ls -la /system /system/etc.mstack.v /boot/EFI/Linux; btrfs subvolume list -p /system; cat /sys/fs/btrfs/\$(findmnt -no UUID /system)/qgroups/mode
             bootctl status 2>/dev/null | grep -iE 'one.?shot|Default Entry'; ls -la /home/tester/bko-files; cat /etc/bko-changes" >"$W/layout.txt" 2>&1 || true
    check "two image files and two uncounted UKIs" on root "test -s /system/kde-linux_$V1.erofs -a -s /system/kde-linux_$V2.erofs -a -s /boot/EFI/Linux/kde-linux_$V1.efi -a -s /boot/EFI/Linux/kde-linux_$V2.efi &&
        ! ls /boot/EFI/Linux | grep -qE '\\+[0-9]'"
    check "an /etc layer per version (etc_$V1.mstack, etc_$V2.mstack)" on root "test -d /system/etc.mstack.v/etc_$V1.mstack -a -d /system/etc.mstack.v/etc_$V2.mstack"
    check "simple quotas on the top level" on root 'test "$(cat /sys/fs/btrfs/$(findmnt -no UUID /system)/qgroups/mode)" = squota'
    check "no one-shot entry is left (LoaderEntryOneShot unset)" on root '! test -e /sys/firmware/efi/efivars/LoaderEntryOneShot-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f'
    check "tester's files, from both versions" on root "test -s /home/tester/bko-files/from-$V1.txt -a -s /home/tester/bko-files/from-$V2.txt -a -L /home/tester/bko-files/link-to-notes"
    if [[ $LUKS == yes ]]; then
        on root 'mkdir -p -m 700 /run/kdl-check' || true
        scp "${SCP_OPTS[@]}" "$PASS" root@127.0.0.1:/run/kdl-check/pw
        on_t 600 root 'grep -rlaF -f /run/kdl-check/pw /etc /root /var/log /boot 2>/dev/null; rm -rf /run/kdl-check' </dev/null >"$W/pw-files.txt" 2>&1 || true
        check "the passphrase is in no file of /etc, /root, /var/log or /boot: $(tr '\n' ' ' <"$W/pw-files.txt")" test ! -s "$W/pw-files.txt"
        leaks=$(grep -laF -f "$PASS" -- "$W"/*.log "$W"/*.txt 2>/dev/null | grep -v '/typer-' || true)
        check "the passphrase is in no log or facts file here: $leaks" test -z "$leaks"
    fi
    vm_off root 'systemctl poweroff'
fi

if ((${#fails[@]} == 0)); then
    echo "== bs1: bs1-qemu.py on the installed disk"
    G=$W/guest
    rm -rf "$G"; mkdir -p "$G"
    ln -s "$INTERNAL" "$G/kdelinux-a100.qcow2"
    cp "$K/id_ed25519" "$G/id_ed25519"
    cp "$W/vars.fd" "$G/uefi-vars.fd"
    echo "--uefi --no-secure-boot --memory $MEMORY" >"$G/vm-run-options"
    # --adopted: adopted on V1 above; its first adopt is a second one.
    bs1_opts=(--port "$((PORT + 1))" --discard-on-pass --adopted)
    if [[ $LUKS == yes ]]; then
        (umask 077; cp "$PASS" "$G/luks-passphrase")
        # Typed only at the boot without the drive, (c).
        bs1_opts+=(--luks-typed --luks-monitor --luks-type-at "${TYPE_AT[*]}")
    fi
    [[ -z $REST_URL ]] || bs1_opts+=(--rest-repo "$REST_URL" --rest-password "$K/rest-password")
    BS1_W=${DISK_DIR:+$D/bs1}
    BS1_W=${BS1_W:-$W/bs1}
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$BS1_W" "${bs1_opts[@]}" >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|PASS|FAILED|  \(LUKS)' "$W/bs1-qemu.log" | tail -n 60
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log, $BS1_W)" test "$rc" = 0
    rm -f "$G/luks-passphrase"
fi

if [[ -n $rest_pid ]]; then kill "$rest_pid" 2>/dev/null || true; wait "$rest_pid" 2>/dev/null || true; rest_pid=; fi
if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
rm -f "$W/stick.img" "$W/stick.qcow2" "$W/drive.raw" "$W/dup1.raw" "$W/dup2.raw" "$INTERNAL"
[[ -z $REST_URL ]] || rm -rf "$D/rest"
echo PASS
