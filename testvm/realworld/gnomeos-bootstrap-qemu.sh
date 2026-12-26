#!/usr/bin/env bash
# Rehearse gnomeos-bootstrap.sh end to end in QEMU, as x13 will run it
# (docs/design/gnome-os.md, "GN11 bootstrap"): the rescue stick installs
# GNOME OS 51.1 onto a blank NVMe disk with x13's serial from the ISO on a
# fake bs1-x13 drive (stage 1); the disk's first boot, nothing typed, makes B
# and the root (LUKS2 + TPM2: an swtpm) and answers SSH as root with the
# fixed host key by the stage-1 credentials alone; stage 2 there (a real
# recovery key, pcrlock, the user, sshd lasting); then two more boots,
# unattended.  On a KVM host with OVMF and swtpm:
#
#   gnomeos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO gnome_os_51.1-x86_64.iso (its SHA-256 is checked by
# gnomeos-bootstrap.sh).  Give them as absolute paths: cmp-run.sh runs CMD
# from ~/backotter-work.  Everything is written in WORK_DIR: the stick's copy
# (stick/add-ssh-key.sh adds a fresh key and the fixed host key), a 64 GiB
# NVMe disk with x13's serial 214532A60C34 behind a PCIe root port, the
# drive (USB, serial BKOBS1X13: one ext4 file system labelled bs1-x13, as
# x13's stick's partition 4, with backshot1/gnomeos/ (the ISO, the script,
# repart.raw.d) and backshot1/keys/ (authorized_keys, the fixed host key)),
# attached at every boot as x13's stick stays in, an swtpm's state (tpm/),
# OVMF's variables, keys, logs, screenshots.  The firmware is OVMF_CODE_4M.fd
# (no Secure Boot, so no setup mode: systemd-boot enrols no keys), as x13
# runs with Secure Boot off; Microsoft's or GNOME's keys would turn it on and
# then systemd refuses the null-key credentials (and x13's firmware would
# refuse GNOME's shim without GNOME's keys).  8 GiB of RAM.  The boots:
#
#   rescue   the stick: gnomeos-bootstrap.sh refuses a serial no disk has
#            and the drive's (a USB disk), each before writing anything (the
#            NVMe's first MiB still zeros); then stage 1: BKO-GNOMEOS-STAGE1-OK,
#            nothing of /run/bko-gnomeos left mounted, no loop device on the
#            ISO, the NVRAM entry org.gnome.os for \EFI\org.gnome.os\shimx64.efi,
#            the ESP's five credentials, the host key in neither log, the drive
#            unmounts
#   first    the disk's first boot, from NVRAM, nothing typed: root's SSH with
#            the fixed host key; IMAGE_VERSION 51.1; the root LUKS2 with a
#            systemd-tpm2 token, the literal password still opening it; the
#            host name x13; sshd active; the update service never ran, slot B
#            still empty.  Then stage 2 from the drive mounted there:
#            BKO-GNOMEOS-STAGE2-OK, the drive's keys/disk-passphrase (71
#            bytes, no newline, 600) opens the root and the literal password
#            doesn't, one systemd-tpm2 token with pcrlock, one
#            systemd-recovery token, no password keyslot, the ESP's
#            credentials gone, tester made; stage 2 again changes nothing;
#            the recovery key in no log
#   second, third
#            the disk and the drive, nothing typed: root's SSH with the fixed
#            host key; systemd-cryptsetup's "TPM2 token unlocks volume" in the
#            journal; no credential of stage 1's left (ESP or
#            /run/credentials); sshd enabled and active, the timer masked,
#            the update service never ran; the host name; no
#            gnome-initial-setup session; the recovery key still opens the
#            root, the literal password still doesn't.  Two boots: GN1 saw a
#            policy change strand the ESP's pcrlock copy only at the second.
#
# DISK_DIR=DIR puts the NVMe disk's image in DIR.  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.  The recovery key is
# copied to WORK_DIR/keys/recovery-key (600) for the leak checks, and shredded
# at the end.  Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
USAGE="usage: gnomeos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]"
IMG=${1:?$USAGE}
ISO=${2:?$USAGE}
W=${3:?$USAGE}
PORT=${4:-2963}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=214532A60C34 HOST=x13 LABEL=bs1-x13 DRIVE_SERIAL=BKOBS1X13
SIZE=64G
LITERAL=ihavenotsetarecoverykey
B=/mnt/bs1-backup                 # where the stick and the installed system mount the drive
P=$B/backshot1/gnomeos
KD=$B/backshot1/keys
ISO_BASE=$(basename "$ISO")
SHIM='org.gnome.os.shimx64.efi'   # \EFI\org.gnome.os\shimx64.efi as efibootmgr -v prints it (grep -i)
CREDS="ssh.authorized_keys.root system.hostname systemd.unit-dropin.multi-user.target systemd.unit-dropin.systemd-sysupdate-update.service tmpfiles.extra"
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "gnomeos-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
for t in qemu-system-x86_64 qemu-img swtpm mkfs.ext4 debugfs ssh-keygen python3; do command -v $t >/dev/null || die "needs $t"; done
for f in "$OVMF/OVMF_CODE_4M.fd" "$OVMF/OVMF_VARS_4M.fd"; do [[ -f $f ]] || die "no $f"; done

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C gnomeos-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@gnomeos-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'gnomeos-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
RK=$K/recovery-key
printf '%s' "$LITERAL" >"$K/literal"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
rm -rf "$W/tpm"; mkdir -m 700 "$W/tpm"
# The drive: one ext4 labelled bs1-x13 on the whole USB disk (x13's is a
# partition; nothing here tells), the ISO written in by debugfs.
rm -f "$W/drive.raw"
truncate -s 8G "$W/drive.raw"
mkfs.ext4 -q -L "$LABEL" -E root_owner=0:0 "$W/drive.raw"
printf 'mkdir backshot1\nmkdir backshot1/gnomeos\ncd backshot1/gnomeos\nwrite %s %s\n' "$ISO" "$ISO_BASE" >"$W/debugfs.cmd"
debugfs -w -f "$W/debugfs.cmd" "$W/drive.raw" >"$W/debugfs.log" 2>&1 || die "debugfs could not write the ISO onto the drive ($W/debugfs.log)"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=gnomeos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid="" swtpm_pid=""
vm() {      # vm NAME [rescue]: starts swtpm and QEMU in the background; the drive always
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL"
             -device "pcie-root-port,id=diskport,bus=pcie.0,addr=0x10,chassis=1,slot=1"
             -device "nvme,drive=internal,serial=$SERIAL,bus=diskport,addr=0x0"
             -drive "if=none,id=big,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=big,serial=$DRIVE_SERIAL")
    [[ ${2:-} != rescue ]] ||
        d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1")
    rm -f "$W/swtpm.sock" "$W/swtpm.pid" "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    swtpm socket --tpm2 --tpmstate "dir=$W/tpm" --ctrl "type=unixio,path=$W/swtpm.sock" \
        --terminate --daemon --pid "file=$W/swtpm.pid" || die "swtpm didn't start"
    swtpm_pid=$(<"$W/swtpm.pid")
    # hpet=off: kaos-bootstrap-qemu.sh's reason (a real RTC ticks).
    # shellcheck disable=SC2054  # QEMU's own commas
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        -machine q35,hpet=off -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -chardev "socket,id=chrtpm,path=$W/swtpm.sock" -tpmdev emulator,id=tpm0,chardev=chrtpm -device tpm-tis,tpmdev=tpm0 \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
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
    shots_stop
    if [[ -n $qemu_pid ]]; then
        if kill -0 "$qemu_pid" 2>/dev/null; then
            kill "$qemu_pid" 2>/dev/null || true
            for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
            kill -9 "$qemu_pid" 2>/dev/null || true
        fi
        wait "$qemu_pid" 2>/dev/null || true
        qemu_pid=
    fi
    if [[ -n $swtpm_pid ]]; then kill "$swtpm_pid" 2>/dev/null || true; swtpm_pid=; fi
}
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
finish() {
    vm_kill
    [[ ! -f $RK ]] || shred -u "$RK"
}
trap finish EXIT

# The root's LUKS partition on the installed system, and the guest-side checks.
ROOTDEV='$(cryptsetup status "$(findmnt -no SOURCE / | sed "s/\[.*//")" | sed -n "s/^ *device: *//p")'
OPENS='cryptsetup open --test-passphrase --disable-external-tokens --key-file'
FACTS='cryptsetup luksDump --dump-json-metadata '"$ROOTDEV"' | python3 -I -c "
import json, sys
m = json.load(sys.stdin)
toks = list(m.get(\"tokens\", {}).values())
tpm = [t for t in toks if t.get(\"type\") == \"systemd-tpm2\"]
used = {str(k) for t in toks for k in t.get(\"keyslots\", [])}
print(len(tpm), len([t for t in tpm if t.get(\"tpm2_pcrlock\") is True]), len([t for t in toks if t.get(\"type\") == \"systemd-recovery\"]), len([k for k in m.get(\"keyslots\", {}) if k not in used]))"'
MOUNT_DRIVE="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$LABEL $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"

echo "== rescue: the stick, a blank NVMe ($SERIAL) and the drive ($LABEL)"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B && mkdir -p $P/repart.raw.d && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $LABEL on the stick"
put "$HERE/gnomeos-bootstrap.sh" "$P/gnomeos-bootstrap.sh" 755
for f in "$HERE"/../gnomeos/repart.raw.d/*.conf; do put "$f" "$P/repart.raw.d/$(basename "$f")" 644; done
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
on backotter 'sudo -n efibootmgr; sudo -n lsblk -o NAME,SIZE,SERIAL,TRAN,LABEL' >"$W/rescue-before.txt" 2>&1 || true
RUN1="sudo -n bash -c 'cd / && bash $P/gnomeos-bootstrap.sh"
set +e
on backotter "$RUN1 NOSUCHSERIAL $P/$ISO_BASE $KD $HOST'" >"$W/refuse-noserial.log" 2>&1; rc1=$?
on backotter "$RUN1 $DRIVE_SERIAL $P/$ISO_BASE $KD $HOST'" >"$W/refuse-usb.log" 2>&1; rc2=$?
set -e
check "a serial no disk has is refused" sh -c "test $rc1 != 0 && grep -q 'not exactly one disk has serial NOSUCHSERIAL' '$W/refuse-noserial.log'"
check "the drive's serial (a USB disk) is refused" sh -c "test $rc2 != 0 && grep -q 'is a USB disk' '$W/refuse-usb.log'"
check "nothing was written to the NVMe: its first MiB is zeros" on backotter 'sudo -n cmp -s -n 1048576 /dev/nvme0n1 /dev/zero'
t0=$SECONDS
set +e
ON_TIMEOUT=3600 on backotter "$RUN1 $SERIAL $P/$ISO_BASE $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  gnomeos-bootstrap.sh (stage 1): exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
tail -n 4 "$W/bootstrap.log"
check "stage 1 ran to the end" grep -qx BKO-GNOMEOS-STAGE1-OK "$W/bootstrap.log"
check "the host key is in neither log" sh -c "! grep -qaF \"\$(sed -n 2p '$K/ssh_host_ed25519_key')\" '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of /run/bko-gnomeos is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-gnomeos' && ! test -e /run/bko-gnomeos"
check "no process's mount namespace still holds it" on backotter "sudo -n sh -c '! grep -qs /run/bko-gnomeos /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -F $ISO_BASE)\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "the NVRAM entry org.gnome.os for \\EFI\\org.gnome.os\\shimx64.efi, first in BootOrder" \
    sh -c "n=\$(grep -E '^Boot[0-9A-F]{4}\\*? org\\.gnome\\.os' '$W/efibootmgr-rescue.txt' | grep -i '$SHIM' | head -1 | cut -c5-8) &&
           test -n \"\$n\" && grep -qE \"^BootOrder: \$n\" '$W/efibootmgr-rescue.txt'"
on backotter "sudo -n sh -c 'mkdir -p /run/bko-q-esp && mount -o ro /dev/nvme0n1p1 /run/bko-q-esp && ls /run/bko-q-esp/loader/credentials; umount /run/bko-q-esp; rmdir /run/bko-q-esp'" >"$W/esp-creds-rescue.txt" 2>&1 || true
check "the ESP holds the five credentials" sh -c "for n in $CREDS; do grep -qx \"\$n.cred\" '$W/esp-creds-rescue.txt' || exit 1; done"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

# booted NAME: the checks of every boot after stage 2 (facts in NAME-facts.txt).
booted() {
    local n=$1
    on root 'cat /usr/lib/os-release; hostname; systemctl is-enabled sshd.service systemd-sysupdate-update.timer; systemctl is-active sshd.service;
             ls -la /boot/loader/credentials /run/credentials/@encrypted 2>&1; journalctl -b -o cat | grep -E "TPM2 token unlocks volume|recovery key|Credential uses fixed key" | head;
             journalctl -b -u systemd-sysupdate-update.service -o short-monotonic --no-pager | tail -5; ps -eo user= | sort | uniq -c; loginctl list-sessions --no-legend' \
        >"$W/$n-facts.txt" 2>&1 || true
    check "$n: systemd-cryptsetup's TPM2 token opened the root (journal)" on root 'journalctl -b -o cat | grep -q "TPM2 token unlocks volume"'
    check "$n: no recovery key was asked for (journal)" on root '! journalctl -b -o cat | grep -qi "enter recovery key"'
    check "$n: none of stage 1's credentials is left (ESP, /run/credentials)" \
        on root "for c in $CREDS; do test ! -e /boot/loader/credentials/\$c.cred && test ! -e /run/credentials/@encrypted/\$c && test ! -e /run/credentials/@system/\$c || exit 1; done"
    check "$n: sshd enabled and active, the update timer masked" \
        on root 'test "$(systemctl is-enabled sshd.service)" = enabled && systemctl is-active -q sshd.service && test "$(systemctl is-enabled systemd-sysupdate-update.timer)" = masked'
    check "$n: the update service never ran, slot B still empty" \
        on root '! journalctl -b -u systemd-sysupdate-update.service -o cat | grep -q "^Start" && sfdisk --dump /dev/nvme0n1 | grep -q "name=\"gnomeos_usr_empty\""'
    check "$n: host name $HOST, IMAGE_VERSION 51.1" on root "test \"\$(hostname)\" = $HOST && grep -qx 'IMAGE_VERSION=\"\\{0,1\\}51.1\"\\{0,1\\}' /usr/lib/os-release"
    # gdm starts after SSH answers: wait for seat0's session, then ask whose.
    on root 'for i in $(seq 60); do loginctl list-sessions --no-legend | grep -q seat0 && break; sleep 3; done; loginctl list-sessions --no-legend' \
        >"$W/$n-sessions.txt" 2>&1 || true
    check "$n: gdm's greeter on seat0, not gnome-initial-setup" \
        sh -c "grep -q seat0 '$W/$n-sessions.txt' && ! grep -q gnome-initial-setup '$W/$n-sessions.txt'"
    check "$n: the recovery key opens the root, the literal password doesn't" \
        on root "$MOUNT_DRIVE && $OPENS $KD/disk-passphrase $ROOTDEV && printf %s $LITERAL >/run/bko-lit && ! $OPENS /run/bko-lit $ROOTDEV; r=\$?; rm -f /run/bko-lit; umount $B; exit \$r"
    check "$n: one TPM2 token with pcrlock, one recovery token, no password keyslot" test "$(on root "$FACTS")" = "1 1 1 0"
}

if ((${#fails[@]} == 0)); then
    echo "== first: the disk's first boot, from NVRAM, nothing typed"
    t0=$SECONDS
    vm first
    shots first 60 120 240 400 600
    if wait_ssh root 1500; then
        echo "  ok    root's SSH with the fixed host key, $((SECONDS - t0)) s after power-on (the stage-1 credentials)"
        on root 'cat /usr/lib/os-release /proc/cmdline; hostname; lsblk -o NAME,SIZE,FSTYPE,PARTLABEL,MOUNTPOINTS; sfdisk --dump /dev/nvme0n1;
                 ls -la /run/credentials/@encrypted /run/credentials/@system /boot/loader/credentials 2>&1; systemctl is-active sshd.service;
                 journalctl -b -o cat | grep -E "Credential uses fixed key|from credential|TPM2 token|enable-encryption|repart" | head -40;
                 systemd-cryptenroll '"$ROOTDEV"'; /usr/lib/systemd/systemd-pcrlock is-supported; systemd-analyze has-tpm2' >"$W/first-facts.txt" 2>&1 || true
        check "first: GNOME OS 51.1 (IMAGE_VERSION)" grep -qE '^IMAGE_VERSION="?51\.1"?$' "$W/first-facts.txt"
        check "first: the root is LUKS2 with a systemd-tpm2 token (enable-encryption)" \
            on root "cryptsetup luksDump $ROOTDEV | grep -q '^Version:.*2' && cryptsetup luksDump $ROOTDEV | grep -q 'systemd-tpm2'"
        check "first: the literal password opens it (the first boot's keyslot 0)" \
            on root "printf %s $LITERAL >/run/bko-lit; $OPENS /run/bko-lit $ROOTDEV; r=\$?; rm -f /run/bko-lit; exit \$r"
        check "first: the host name is $HOST (system.hostname)" test "$(on root hostname)" = "$HOST"
        check "first: sshd active" on root 'systemctl is-active -q sshd.service'
        check "first: the update service never ran, slot B empty" \
            on root '! journalctl -b -u systemd-sysupdate-update.service -o cat | grep -q "^Start" && sfdisk --dump /dev/nvme0n1 | grep -q "name=\"gnomeos_usr_empty\""'
        check "first: the drive mounts" on root "$MOUNT_DRIVE"
        STAGE2="bash $P/gnomeos-bootstrap.sh --stage2 $KD $HOST"
        set +e
        ON_TIMEOUT=1800 on root "$STAGE2" >"$W/stage2.log" 2>&1
        rc=$?
        set -e
        echo "  gnomeos-bootstrap.sh --stage2: exit $rc (stage2.log)"
        grep -E '^(== |after:|tpm2 tokens|NOTE|gnomeos-bootstrap:)' "$W/stage2.log" | tail -n 14 || true
        check "stage 2 ran to the end" grep -qx BKO-GNOMEOS-STAGE2-OK "$W/stage2.log"
        (umask 077; on root "cat $KD/disk-passphrase" >"$RK" 2>/dev/null) || true
        mode=$(on root "stat -c %a $KD/disk-passphrase" 2>/dev/null || true)
        check "the drive's keys/disk-passphrase: 71 bytes, a recovery key, no newline, mode 600 ($mode)" \
            sh -c "test \"\$(wc -c <'$RK')\" = 71 && test \"\$(tr -d '\\n' <'$RK' | wc -c)\" = 71 &&
                   grep -qxE '[cbdefghijklnrtuv]{8}(-[cbdefghijklnrtuv]{8}){7}' '$RK' && test '$mode' = 600"
        check "the recovery key opens the root; the literal password doesn't" \
            on root "$OPENS $KD/disk-passphrase $ROOTDEV && printf %s $LITERAL >/run/bko-lit && ! $OPENS /run/bko-lit $ROOTDEV; r=\$?; rm -f /run/bko-lit; exit \$r"
        check "one TPM2 token with pcrlock, one recovery token, no password keyslot" test "$(on root "$FACTS")" = "1 1 1 0"
        check "tester is made, its password in /root/tester-password (600)" on root 'id tester && test "$(stat -c %a /root/tester-password)" = 600'
        check "AccountsService lists tester (so gdm skips gnome-initial-setup)" \
            on root 'busctl call org.freedesktop.Accounts /org/freedesktop/Accounts org.freedesktop.Accounts ListCachedUsers | grep -q "^ao [1-9]"'
        check "stage 2 left nothing in /run/bko-gnomeos-stage2" on root 'test ! -e /run/bko-gnomeos-stage2'
        check "the ESP's stage-1 credentials are gone" on root "for c in $CREDS; do test ! -e /boot/loader/credentials/\$c.cred || exit 1; done"
        sum1=$(sha256sum <"$RK")
        set +e
        ON_TIMEOUT=900 on root "$STAGE2" >"$W/stage2-again.log" 2>&1
        rc=$?
        set -e
        sum2=$(on root "sha256sum <$KD/disk-passphrase" || true)
        olds=$(on root "ls $KD | grep -c before-gnomeos" || true)
        check "stage 2 again passes and keeps the same key (no second set-aside file)" \
            sh -c "test $rc = 0 && grep -qx BKO-GNOMEOS-STAGE2-OK '$W/stage2-again.log' && test '$sum2' = '$sum1' && test '${olds:-0}' -le 1"
        check "the recovery key is in no log" sh -c "! grep -qaF -f '$RK' '$W/stage2.log' '$W/stage2-again.log' '$W/bootstrap.log' '$W'/console-*.log"
        leaks=$(on root "grep -rlaF -f $KD/disk-passphrase /etc /root /var/log /boot 2>/dev/null" || true)
        check "the recovery key is in no file of /etc, /root, /var/log or the ESP${leaks:+ (in: $leaks)}" test -z "$leaks"
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (screen-first-*.png, console-first.log)"
        fails+=(first-boot)
        vm_kill
    fi
fi

for n in second third; do
    ((${#fails[@]} == 0)) || break
    echo "== $n: the disk and the drive, nothing typed"
    t0=$SECONDS
    vm "$n"
    shots "$n" 30 90 180
    if wait_ssh root 900; then
        echo "  ok    root's SSH with the fixed host key, $((SECONDS - t0)) s after power-on"
        booted "$n"
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk never answered on SSH with nothing typed (screen-$n-*.png)"
        fails+=("$n-boot")
        vm_kill
    fi
done

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
