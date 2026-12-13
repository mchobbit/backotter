#!/usr/bin/env bash
# Rehearse deepin-bootstrap.sh end to end in QEMU: the rescue stick installs
# deepin 25.3.0 onto a blank NVMe disk with deepin's own installer backend
# and its "full disk encryption" (--luks), from the ISO on a fake mybig512;
# then that disk boots GRUB (shim) by the NVRAM entry the installer made, the
# passphrase typed blind on the keyboard for usec-askpass's Plymouth prompt.
# PASSed on 2026-12-13 (docs/design/deepin.md; before umask 077, the checks of
# the desktop's services and the script's fixed environment, which haven't run
# yet).  On a KVM host, through QEMU's user
# network (the bootstrap downloads openssh-server's debs once, into the
# drive, beside the ISO):
#
#   deepin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO deepin-desktop-community-25.3.0-amd64.iso (its sha256 is
# checked by deepin-bootstrap.sh).  Everything is written in WORK_DIR: the
# stick's copy (with a fresh key added by stick/add-ssh-key.sh), an 80 GiB
# NVMe disk (serial BKODEEPINTEST; deepin's installer wants 64 GiB), a fake
# mybig512 (USB, GPT, one 16 GiB XFS partition labelled mybig512, as the
# A100's), OVMF's variables, keys, console logs, screendumps.  The drive
# is staged over SSH as mybig512 is: the ISO and the script in
# backshot1/deepin/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the A100.  8 GiB of RAM, as the A100 has
# (the installer sizes swap from it).  Four boots:
#
#   rescue  the stick, the blank disk and the drive: deepin-bootstrap.sh
#           --luks, under umask 077 (as x13's caller had, whose install was
#           unusable); then nothing of the disk or /run/bko-deepin still mounted
#           in any process's mount namespace, no LUKS mapping or VG left
#           active, no loop device the stick didn't have before, the
#           stick's own swap on again, an NVRAM entry for
#           \EFI\deepin\shimx64.efi, the passphrase in none of the logs
#           (bootstrap.log, which after a failed hook also has the mounts and
#           the disk as they were; the console's; the stick's journal,
#           journal-rescue.log), and the drive unmounts
#   deepin  the disk and the drive, from NVRAM, the passphrase typed on the
#           keyboard (omarchy/type-luks-passphrase.py) until root's SSH
#           answers with the fixed host key.  Then: the installer's first
#           boot work ended (deepin-installer-extra.service), the boot
#           finished with no failed unit (but the one deepin's own deploy
#           leaves, only_deepins_mask below), dbus, NetworkManager, logind and
#           the display manager (lightdm) active, programs run as uid 65534,
#           the firmware booted
#           \EFI\deepin\shimx64.efi,
#           os-release ID=deepin, the host name, /run/ostree-booted (the
#           marker bko-holt's ostree::detect reads), the layout (p3 LUKS2
#           labelled System with the usec-full-crypt token, luks_crypt0, one
#           VG on luks_crypt0 with the LVs SWAP, Roota and _dde_data in that
#           order, root=UUID= on the command line Roota's and Roota mounted
#           at /, persistent_uuid.conf's UUID _dde_data's and /persistent
#           mounted from it),
#           crypttab's one line, sshd and avahi enabled, the installer's
#           services off, the passphrase in no file of /etc, /root, /var/log,
#           /boot, /persistent/overlay or the ostree repos, and what
#           BackShot1's bs1-verify --unlock and the journal's lines about
#           usec-askpass and luks_crypt0 say (written down, not checked:
#           bs1-luks has no deepin family yet, see the design note)
#   settled the same again, typed: every check once more, and no failed unit
#           at all.  This is the system a backup would see: the first boot
#           wrote the initrds again, purged the installer and deployed
#   locked  the same disk again, nothing typed: no SSH while QEMU runs for
#           the typed boots' time to SSH plus 2 minutes (at least 240 s), so
#           the disk waits for its passphrase and the typed boots'
#           unlock came from the typing (the screens show the prompt).  Last,
#           as QEMU is killed there.
#
# The last two run whenever the first typed boot answered on SSH, whatever
# its checks said.  Of each typed boot, facts-NAME.log has the facts read there
# and journal-NAME.log its journal.  All that is read-only on the system.
#
# An install-and-boot rehearsal only: no backup, restore or verify.  A
# BackShot1 rehearsal of deepin needs bko-holt's and BackShot1's deepin work
# first (bko-holt dump refuses ID=deepin; bs1-backup's ostree preflight needs
# rpm-ostree; backshot1 refuses attended and ostree cycles: the design note's
# "What bko-holt and BackShot1 are missing").  No bs1-adopt either: it was
# never tried on deepin.  Its ostree refusal is in pkg_install, which runs
# only for a missing sshd, python3, findmnt/lsblk or avahi-daemon, so what it
# does here is unknown (design note, item 10).
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR (a cool disk) where a small
# host's RAM disk can't hold it.  ADD_SSH_KEY=FILE is stick/add-ssh-key.sh,
# where it isn't ../../stick's.  PORT (default 3013, which no other bootstrap
# rehearsal takes) must be free on 127.0.0.1; vm() checks it.
#
# Run it under `cmp-run.sh --reserve 10 16` with WEAR_TAG=deepin:rehearse,
# WORK_DIR /mnt/bko-ram/deepin-rehearse and DISK_DIR=/bkoscratch/deepin-rehearse,
# on a host `testvm/pick-host --reserve 10 16` gives (estimates: QEMU's 8 GiB
# and its overhead; in WORK_DIR the stick's copy and the fake mybig512
# holding the 7 GiB ISO; the 80G qcow2, which the install grows by some 15
# GiB, in DISK_DIR).  This script can't tell whether it runs under a
# reservation.  A pass deletes the bulk (the fake drive with the ISO and the
# keys' copies, the NVMe image, the stick's copy); a failure keeps it all for
# a look, and no janitor rule covers those two dirs yet: delete them, or move
# a failure's state to /bkoscratch, by hand.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: deepin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-3013}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKODEEPINTEST HOST=deepintest
TDEV=nvme0n1 SIZE=80G
BIG=mybig512
B=/mnt/bs1-backup
P=$B/backshot1/deepin
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "deepin-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# want_crypttab: the line generate_cryttab writes (deepin-bootstrap.sh's
# crypttab_ok has the same pattern).
want_crypttab() { echo '^luks_crypt0 UUID=[0-9a-f-]{36} +none +luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass$'; }

# new_loops BEFORE: the loop devices (stdin: losetup --raw -nO NAME,BACK-FILE)
# that aren't in the list BEFORE.  By comparison, not by name: the stick's
# root is itself squashfs files on loop devices, and a loop left on a layer
# whose mount is gone shows only the path inside the ISO.
new_loops() { grep -vxF -f "$1" || true; }
# no_new_loops BEFORE: none of them within 20 s (a loop device goes a moment
# after its umount, when udev lets go of it); prints those left.
no_new_loops() {
    local now left=
    for _ in $(seq 10); do
        now=$(on backotter 'sudo -n losetup --raw -nO NAME,BACK-FILE') || return 1
        left=$(new_loops "$1" <<<"$now")
        [[ -n $left ]] || return 0
        sleep 2
    done
    echo "        left: $left"
    return 1
}
# first_boot_done: waits (30 minutes at most) for the end of the installer's
# deepin-installer-extra.service on the installed system (Type=simple, so no
# boot waits for it): it writes the initrds again, purges deepin-installer
# and deploys a first backup, and a poweroff in the middle could break the
# boot entry that the locked boot tests.
first_boot_done() {
    local s=
    for _ in $(seq 180); do
        s=$(ON_TIMEOUT=30 on root 'systemctl is-active deepin-installer-extra.service' 2>/dev/null || true)
        case $s in
        inactive) return 0 ;;
        failed) break ;;
        esac
        sleep 10
    done
    echo "        it is \"$s\""
    return 1
}

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C deepin-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@deepin-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'deepin-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one 16 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged.
rm -rf "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 16G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 16386M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=33554432,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=deepin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=deepin-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
boot_s=0
vm() {      # vm NAME [rescue|drive|-]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    esac
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device qemu-xhci,id=usb -device virtio-rng-pci -device virtio-vga "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$1.log" </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        ON_TIMEOUT=30 on "$1" true 2>/dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_TIMEOUT=60 on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
    vm_kill
}
vm_kill() {
    typer_stop
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 70); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# typer NAME DELAY...: the passphrase and Enter typed on the keyboard after
# each DELAY s (usec-askpass asks through Plymouth; nothing says when).
typer_pid=
typer() {
    local n=$1; shift
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" "$@" >"$W/typer-$n.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).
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
shots() {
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
# no_leak DIR...: the passphrase (sent on ssh's stdin) in no file under DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# only_deepins_mask FILE: FILE ("systemctl --failed --plain --no-legend") has
# no failed unit, or only deepin-immutable-cleanup.timer, masked.  That one is
# deepin's own: every "deepin-immutable-ctl admin deploy --backup", which
# deepin-installer-extra ends with on any install, first runs "systemctl mask
# --runtime deepin-immutable-cleanup.timer" and never unmasks it, and the
# running timer then counts as failed.  The mask is in /run, so the next boot
# has neither (the settled boot's check).
only_deepins_mask() {
    ! awk '{ $1 = $1 } NF && $0 !~ /^deepin-immutable-cleanup\.timer masked failed failed( |$)/' "$1" | grep -q .
}
# facts: what the booted system shows, for the design note's unknowns.  It only
# reads: no touch, no apt-get (deepin's is a wrapper that enters
# deepin-immutable-ctl; apt-get.real -s, with no cache written, isn't), and
# access(2) says whether /usr can be written.
FACTS='r() { echo "--- $*"; "$@" 2>&1; }
r cat /usr/lib/os-release; r cat /proc/cmdline; r cat /etc/fstab; r cat /etc/crypttab; r hostname
echo "--- efibootmgr"; efibootmgr -v | grep -Ev "^ +(dp|data):"
r findmnt -R / -o TARGET,SOURCE,FSTYPE,OPTIONS
r lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,UUID
echo "--- luksDump"; cryptsetup luksDump /dev/nvme0n1p3 | grep -E "^(Version|Label)|cipher:|PBKDF:|usec"
r lvs --units m; r swapon --show
r cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf
r cat /persistent/ostree/data/status.list; r deepin-immutable-ctl admin status; r deepin-immutable-ctl --immutable-status
r ls -la /boot /boot/immutable /boot/usec-crypt /run/ostree-booted /persistent /persistent/overlay/data
echo "--- grub.cfg"; grep -E "^\s*(menuentry|submenu|linux|initrd)\s" /boot/grub/grub.cfg | cut -c1-400
r ls /etc/default/grub.d
for d in / /usr /etc /opt /var /usr/local /boot; do [ -w "$d" ] && echo "--- $d: writable" || echo "--- $d: read-only"; done
r stat -c "%a %U:%G %n" / /dev /etc /home /mnt /opt /proc /run /srv /sys /sysroot /tmp /usr /usr/bin /usr/local /var /var/lib /ostree /ostree/deploy/deepin/deploy /ostree/deploy/deepin/deploy/* /ostree/deploy/deepin/deploy/*/* /persistent/ostree/data /persistent/ostree/data/* /persistent/overlay/data /persistent/overlay/data/* /persistent/overlay/data/*/*
r systemctl show -p Id,ActiveState,SubState dbus.service NetworkManager.service systemd-logind.service display-manager.service
r grep -H . /sys/module/overlay/parameters/index /sys/module/overlay/parameters/metacopy /sys/module/overlay/parameters/redirect_dir
r ls -ld /var/lib/dpkg /usr/lib/dpkg/var /usr/bin/apt-get /usr/bin/apt-get.real; r readlink -f /var/lib/dpkg/status; r dpkg-query -W openssh-server deepin-immutable-ctl
echo "--- apt-get.real -s"; apt-get.real -s -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache= install --reinstall openssh-server 2>&1 | tail -n 8
r systemctl list-unit-files --no-pager --no-legend "lastore*" "deepin-immutable*" "deepin-installer*" "apt-daily*" ssh.service avahi-daemon.service
r systemctl list-timers --all --no-pager
r ls -la /run/systemd/system/deepin-immutable-cleanup.timer
echo "--- mount-root in the initramfs"; journalctl -b -k -o cat --no-pager | grep deepin-immutable-mount-root | cut -c1-400 | head -n 40
echo "--- the initrd"; lsinitramfs "/boot/initrd.img-$(uname -r)" | grep -E "persistent_uuid|usec|deepin-immutable|cryptroot|overlay\.ko|conf/conf\.d"
echo "--- deepin-installer-extra.log"; base64 -d /var/log/deepin-installer/deepin-installer-extra.log 2>/dev/null | grep -aiE "update-initramfs|first backup|finalize|warning|error" | cut -c1-300 | head -n 40
echo "--- TPM"; ls /dev | grep -E "tpm|tcm" || echo none
echo "--- files under /persistent written since this boot"; find /persistent -xdev -type f -newermt "@$(sed -n "s/^btime //p" /proc/stat)" 2>/dev/null | cut -d/ -f1-6 | sort | uniq -c | sort -rn | head -n 40'

# system_checks NAME: the checks of the booted system, its facts and its
# journal, as facts-NAME.log and journal-NAME.log.
system_checks() {
    local n=$1 state cur
    state=$(ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' 2>/dev/null || true)
    on root 'systemctl --failed --no-legend --plain' >"$W/failed-$n.log" 2>&1 || echo "systemctl --failed didn't run" >>"$W/failed-$n.log"
    on root "$FACTS" >"$W/facts-$n.log" 2>&1 || true
    on root 'journalctl -b -o short-precise --no-pager' >"$W/journal-$n.log" 2>&1 || true
    check "$n: the boot finished: $state" grep -qxE 'running|degraded' <<<"$state"
    if [[ $n == deepin ]]; then
        check "$n: no unit failed but deepin's own masked timer: $(tr '\n' ' ' <"$W/failed-$n.log")" only_deepins_mask "$W/failed-$n.log"
        if [[ -s $W/failed-$n.log ]]; then
            check "$n: that mask is in /run only, gone with this boot" \
                on root 'u=deepin-immutable-cleanup.timer; test "$(readlink /run/systemd/system/$u)" = /dev/null && ! test -e /etc/systemd/system/$u && ! test -L /etc/systemd/system/$u'
        fi
    else
        check "$n: no unit failed: $(tr '\n' ' ' <"$W/failed-$n.log")" test ! -s "$W/failed-$n.log"
    fi
    # What umask 077 broke on x13.  display-manager.service is a link to
    # lightdm.service (the ISO's /etc; ddm is installed too).
    check "$n: dbus, NetworkManager, logind and the display manager are active" \
        on root 'r=0; for u in dbus NetworkManager systemd-logind display-manager; do s=$(systemctl is-active $u.service); [ "$s" = active ] || { echo "        $u.service: $s"; r=1; }; done; exit $r'
    check "$n: the display manager is lightdm" on root 'test "$(systemctl show -p Id --value display-manager.service)" = lightdm.service'
    check "$n: uid 65534 can run programs" \
        on root 'setpriv --reuid=65534 --regid=65534 --clear-groups /usr/bin/dbus-daemon --version >/dev/null'
    check "$n: the host key, root's authorized_keys and the kept hooks' log are 0600" \
        on root 'test "$(stat -c %a /etc/ssh/ssh_host_ed25519_key /root/.ssh/authorized_keys /var/log/bko-deepin-install/hooks.log | sort -u)" = 600'
    check "$n: os-release says ID=deepin" grep -qx 'ID=deepin' "$W/facts-$n.log"
    check "$n: hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
    check "$n: /run/ostree-booted is there (what ostree::detect reads)" on root 'test -e /run/ostree-booted'
    check "$n: p3 is LUKS2 labelled System with a usec-full-crypt token, open as luks_crypt0" \
        on root 'd=/dev/nvme0n1p3; test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 2 &&
                 test "$(cryptsetup luksDump $d | sed -n "s/^Label:\s*//p")" = System &&
                 cryptsetup luksDump $d | grep -q usec-full-crypt && test -e /dev/mapper/luks_crypt0'
    check "$n: one VG on luks_crypt0 holds the LVs SWAP, Roota and _dde_data, in that order" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 test "$(lvs --noheadings -o lv_name,seg_start_pe --sort seg_start_pe "$vg" | awk "{print \$1}" | tr "\n" " ")" = "SWAP Roota _dde_data "'
    check "$n: root=UUID= is Roota's, mounted at /" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 r=$(blkid -o value -s UUID "/dev/$vg/Roota") && test -n "$r" && grep -qE "(^| )root=UUID=$r( |\$)" /proc/cmdline &&
                 test "$(findmnt -nro UUID,FSROOT -M /)" = "$r /"'
    # deepin-immutable-grub-generate writes no persistent= (its line is "linux
    # %s/vmlinuz-%s root=%s %s"): the installer puts the UUID in this file, the
    # initramfs-tools copy it into the initrd, and scripts/ostree there takes
    # it before any persistent= of the command line.
    check "$n: persistent_uuid.conf names _dde_data, mounted whole at /persistent" \
        on root 'vg=$(pvs --noheadings -o vg_name /dev/mapper/luks_crypt0 | tr -d " ") && test -n "$vg" &&
                 p=$(blkid -o value -s UUID "/dev/$vg/_dde_data") && test -n "$p" &&
                 test "$(cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf)" = "PERSISTENT=UUID=$p" &&
                 test "$(findmnt -nro UUID,FSROOT -M /persistent)" = "$p /"'
    on root 'cat /etc/crypttab' >"$W/crypttab.txt" 2>&1 || true
    check "$n: crypttab is luks_crypt0 UUID=... none luks,initramfs,keyscript=usec-askpass, its only line" \
        sh -c 'test "$(grep -cvE "^\s*(#|$)" "$1")" = 1 && grep -vE "^\s*(#|$)" "$1" | grep -qE "$2"' sh "$W/crypttab.txt" "$(want_crypttab)"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "$n: the firmware booted Boot$cur, \\EFI\\deepin\\shimx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/facts-$n.log' | grep -qi 'EFI.deepin.shimx64.efi'"
    check "$n: sshd and avahi are enabled, the installer's services aren't" \
        on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service &&
                 ! systemctl is-enabled -q deepin-installer.service 2>/dev/null && ! systemctl is-enabled -q deepin-installer-first-boot.service 2>/dev/null &&
                 ! systemctl is-enabled -q deepin-installer-extra.service 2>/dev/null'
    check "$n: the installed config holds no DI_CRYPT_PASSWORD" on root '! grep -qE "^DI_CRYPT_PASSWORD *= *\"?[^\" ]" /etc/deepin-installer/deepin-installer.conf'
    check "$n: the passphrase is in no file of /etc, /root, /var/log, /boot, /persistent/overlay or the ostree repos" \
        no_leak /etc /root /var/log /boot /persistent/overlay /ostree /persistent/ostree
}
# typed_boot NAME: the disk and the drive from NVRAM, the passphrase typed;
# fails if root's SSH doesn't answer.
typed_boot() {
    local n=$1 t=$SECONDS
    vm "$n" drive
    typer "$n" 20 30 40 55 70 90 120 160 200
    shots "$n" 20 45 90 150 240
    if ! wait_ssh root 900; then
        echo "  FAIL  $n: the installed disk never answered on SSH (console-$n.log, screen-$n-*.png, typer-$n.log)"
        fails+=("$n-boot")
        return 1
    fi
    typer_stop
    t=$((SECONDS - t))
    ((t <= boot_s)) || boot_s=$t
    echo "  ok    $n: root's SSH, with the fixed host key, $t s after power-on"
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/deepin-bootstrap.sh" "$P/deepin-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
on backotter 'sudo -n losetup --raw -nO NAME,BACK-FILE' >"$W/loops-before.txt" || die "no losetup on the stick"
on backotter 'cat /proc/swaps' >"$W/swaps-before.txt"
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
# umask 077: the caller's must not matter (it did on x13).
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'umask 077 && cd / && bash $P/deepin-bootstrap.sh --luks $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  deepin-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
# The whole journal of the stick, with the kernel's messages (udev, device
# mapper, overlayfs, AppArmor): the poweroff below ends it.
on backotter 'sudo -n journalctl -b -o short-precise --no-pager' >"$W/journal-rescue.log" 2>&1 || true
grep -E '^the hooks took|^BKO-HOOK-FAILED|^NVRAM:' "$W/bootstrap.log" || true
if ((rc)); then grep -E '^BKO-ERR ' "$W/bootstrap.log" | tail -n 5 || true; fi
grep -E '^deepin-bootstrap: ' "$W/bootstrap.log" | tail -n 1 || true
tail -n 3 "$W/bootstrap.log"
check "deepin-bootstrap.sh ran to the end" grep -qx BKO-DEEPIN-INSTALL-OK "$W/bootstrap.log"
check "every hook job ran (BKO-HOOKS-OK)" grep -qx BKO-HOOKS-OK "$W/bootstrap.log"
check "the passphrase is in none of the three logs" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log' '$W/journal-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/(luks_crypt|vg)'"
check "no LUKS mapping or LV is left open" on backotter "! ls /dev/mapper | grep -qE '^(luks_crypt|vg[0-9])'"
check "no process's mount namespace holds /run/bko-deepin" on backotter "sudo -n sh -c '! grep -qs /run/bko-deepin /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" no_new_loops "$W/loops-before.txt"
on backotter 'cat /proc/swaps' >"$W/swaps-after.txt" || true
check "the stick's own swap is on again" test "$(awk '{ print $1, $5 }' "$W/swaps-after.txt")" = "$(awk '{ print $1, $5 }' "$W/swaps-before.txt")"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\deepin\\shimx64.efi" grep -qi 'EFI.deepin.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "openssh-server's debs were kept beside the ISO" on backotter "sudo -n test -s $P/$(basename "$ISO" .iso).debs/SHA256SUMS"
check "bko's password on $BIG and the hooks' log on the stick are 0600" \
    on backotter "test \"\$(sudo -n stat -c %a $KD/deepin-password /var/log/bko-deepin-install.log | sort -u)\" = 600"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

reached=no
if ((${#fails[@]} == 0)); then
    echo "== deepin: the disk and $BIG, from NVRAM, the passphrase typed on the keyboard"
    if typed_boot deepin; then
        reached=yes
        t1=$SECONDS
        check "the installer's first boot work ended (deepin-installer-extra.service)" first_boot_done
        echo "  it took $((SECONDS - t1)) s"
        system_checks deepin
        on root 'journalctl -b -o cat --no-pager | grep -iE "usec-askpass|luks_crypt0|ask-password|cryptsetup" | head -n 20' >"$W/unlock-journal.txt" 2>&1 || true
        echo "  the journal on the unlock (not checked): $(tr '\n' ' ' <"$W/unlock-journal.txt" | cut -c1-600)"
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock.txt" 2>&1 || true
        echo "  bs1-verify --unlock (not checked): $(tr '\n' ' ' <"$W/unlock.txt")"
        vm_off root 'systemctl poweroff'
    fi
    vm_kill
fi

# The boots below don't wait for the checks above: a failed one must not hide
# their results.
if [[ $reached == yes ]]; then
    echo "== settled: the same again, after the installer's first boot work"
    if typed_boot settled; then
        # Within 5 minutes of the boot: then deepin-immutable-cleanup.timer
        # may start a deploy, which masks it (only_deepins_mask).
        system_checks settled
        vm_off root 'systemctl poweroff'
    fi
    vm_kill
fi

# The control: nothing typed, the same disk must not come up.  Last, since
# QEMU is killed at the prompt (a boot after that one might find GRUB's
# record of a failed boot).
if [[ $reached == yes ]]; then
    echo "== locked: the disk and $BIG, nothing typed"
    # Long enough for the slower typed boot's time to SSH and two minutes more.
    wait_s=$((boot_s + 120 > 240 ? boot_s + 120 : 240))
    vm locked drive
    shots locked 60 150 $((wait_s - 10))
    locked=no
    if ! wait_ssh root "$wait_s" && kill -0 "$qemu_pid" 2>/dev/null; then locked=yes; fi
    shot locked end
    vm_kill
    check "untyped, the disk waits for its passphrase: no SSH in $wait_s s, QEMU up (screen-locked-*.png)" test "$locked" = yes
fi
check "the passphrase is in none of the logs kept" sh -c "! grep -qaF -f '$PASS' '$W'/*.log"

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
# A pass deletes the bulk (and the copies of the keys on the fake drive).
rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"
echo PASS
