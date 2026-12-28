#!/usr/bin/env bash
# Build a RakuOS 45 test guest for BackOtter (docs/design/rakuos-support.md,
# section 9) from the real KDE ISO with RakuOS's own installer, unattended:
# the installer's command, given a recipe, run by a systemd unit handed to the
# live system as an SMBIOS credential, so nothing is written into the ISO.
# Then the preparation, offline, from the same VM; two small packages by rum
# (so that the package layers have an older generation); a second deployment.
# And the facts step: the evidence for that document's section 10.
#
# Usage: ./make-rakuos.sh [--port N] [--no-plymouth] [--second-image IMAGE] FLAVOR ISO WORK_DIR
#        ./make-rakuos.sh [--port N] facts FLAVOR WORK_DIR
#   e.g. cd ~/backotter-work && WEAR_TAG=rakuos:guest ./cmp-run.sh --reserve D M \
#          rakuos-wt/testvm/make-rakuos.sh rakuos45-luks \
#          ~/backotter-work/rakuos-wt/iso/rakuos-kde-2026.12.23-amd64.iso VMS/rakuos45-luks
#
# FLAVOR is the guest: rakuos45-luks (LUKS2 opened by a typed passphrase;
# build it first) or rakuos45.  WORK_DIR's last part is FLAVOR, as ht1.sh's
# HT_GUEST_DIR wants.  The guests are private: never registered or published.
#
#   --no-plymouth         plymouth.enable=0 on the kernel's words, should the
#                         passphrase prompt not reach the serial console (A14)
#   --second-image IMAGE  make the second deployment by a real "bootc switch
#                         IMAGE", which downloads several GB: only when the
#                         ostree one below was refused for its layers (choice 5)
#
# ISO is rakuos-kde-2026.12.23-amd64.iso, checked against its size, the MD5
# the project publishes, and our own SHA-256, ISO_SHA256 below.  Nothing is
# downloaded here but what the guest fetches from RakuOS's and Fedora's
# servers: two packages (and IMAGE).
#
# The steps:
#   1. The install VM: q35, OVMF without Secure Boot (OVMF_CODE_4M.fd, the
#      variable store uefi-vars.fd), the ISO as a USB stick (as a CD-ROM its
#      shim can't read GRUB: "Device Error"), the guest's qcow2 as
#      a virtio disk with the serial backotter0, no network; a vfat disk
#      BKOINST holds rakuos/install.sh, filled in.  The credentials:
#      systemd.extra-unit.bko-install.service and
#      systemd.unit-dropin.multi-user.target.  install.sh runs the installer
#      and the preparation (its header); the unit powers off.  The installer's
#      NVRAM entry "RakuOS" lands in uefi-vars.fd.
#   2. Boots 1 and 2: one package by rum in each (rum keeps an older layer
#      generation only for a deployment that has booted before).  Boot 3: a
#      second deployment of the same commit, its kernel words plus
#      bko.rollback=1, staged by "ostree admin deploy".  Boot 4: the second
#      deployment, checked: two deployments, the layered packages there and
#      running; /etc/bko-deployment names it.  Each boot is vm-run's, in place,
#      and in each one rakuos/guest.sh waits for RakuOS's own jobs
#      that write /boot or the EFI partition and for layers-boot-check to go
#      (waits.txt); in boots 1 and 2 that is before rum, whose own mark only the
#      next boot takes away.
#   3. The qcow2 snapshot "fresh-install".
#
# The facts step boots the guest with --snapshot (its disk and variables are
# never written; rakuos45-luks with a software TPM), collects what the running
# system shows, then what needs a change (M1's mount, kernel-select, the TPM2
# tokens) in that throwaway copy, then reads the powered-off disk through
# vm-mount --ro.  Each part of facts.txt is headed by its row, A1 to A15.  The
# parts of A7, A10 and A15 that need bko-holt's own dump are for R4.
#
# Results, in WORK_DIR:
#   FLAVOR.qcow2          the guest's 40 GiB disk (sparse), snapshot "fresh-install"
#   uefi-vars.fd          the install's OVMF variables (the RakuOS entry)
#   vm-run-options        how vm-run boots it
#   root-password         the password of root and tester (mode 600)
#   console-passphrase    rakuos45-luks: the LUKS passphrase (mode 600, no newline)
#   id_ed25519, .pub      SSH key that logs in as root and tester
#   iso-sha256            the ISO's SHA-256, as computed
#   install.log           install.sh's output (the second serial port)
#   install-serial.log, boot1-serial.log ... boot4-serial.log  the serial consoles
#   steps.log             what guest.sh's steps said
#   waits.txt             the jobs waited for, before each power-off
#   first-boot.txt        the probes, and the build's time
#   facts.txt, facts-serial.log  the facts step's
#
# Needs: qemu-system-x86_64 with KVM, OVMF, qemu-img, mkfs.vfat and mtools,
# openssl, python3, ssh, and the network for the guest; for facts also swtpm
# and sudo without a password (vm-mount), with cryptsetup and btrfs-progs.
# The build itself runs as an ordinary user in the kvm group.

set -euo pipefail

ISO_NAME=rakuos-kde-2026.12.23-amd64.iso
ISO_BYTES=6775093248
ISO_MD5=fe6e7732e83910cedc37b7d4dda9fb66
ISO_SHA256=b12c0885e71f301be8116921f011375922810fde583d4a43f8ffa63402b4f861
DISK_SIZE=40G
MEMORY=8192
OVMF_CODE=/usr/share/OVMF/OVMF_CODE_4M.fd
OVMF_VARS=/usr/share/OVMF/OVMF_VARS_4M.fd
INSTALL_TIMEOUT=6000
BOOT_TIMEOUT=900
STEP_TIMEOUT=3000
SWITCH_TIMEOUT=10800

here=$(dirname "$(realpath "$0")")
die() { echo "make-rakuos: $*" >&2; exit 1; }
usage="usage: $0 [--port N] [--no-plymouth] [--second-image IMAGE] FLAVOR ISO WORK_DIR | $0 [--port N] facts FLAVOR WORK_DIR"

port="" extra_words="" second_image=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --port) port=$2; shift 2 ;;
        --no-plymouth) extra_words=plymouth.enable=0; shift ;;
        --second-image) second_image=$2; shift 2 ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
done
[[ $# -eq 3 ]] || die "$usage"
facts=no iso=""
if [[ $1 == facts ]]; then facts=yes flavor=$2; else flavor=$1 iso=$(realpath "$2"); fi
out=$3
case $flavor in
    rakuos45-luks) encryption=luks-passphrase ;;
    rakuos45) encryption=none ;;
    *) die "FLAVOR is rakuos45-luks or rakuos45, not '$flavor'" ;;
esac
[[ $(basename "$(realpath -m "$out")") == "$flavor" ]] || die "WORK_DIR's last part must be $flavor (ht1.sh's HT_GUEST_DIR)"
DISK=$flavor.qcow2
for t in qemu-system-x86_64 qemu-img mcopy openssl python3 ssh ssh-keygen setsid; do command -v $t >/dev/null || die "needs $t"; done

work=$(mktemp -d)
vm_pid="" mounted=""
cleanup() {
    # vm-run and console-boot.py pass TERM on to their QEMU
    if [[ -n $vm_pid ]]; then kill "$vm_pid" 2>/dev/null || true; wait "$vm_pid" 2>/dev/null || true; fi
    if [[ -n $mounted ]]; then sudo -n "$here/vm-umount" "$mounted" || true; fi
    rm -rf "$work"
}
trap cleanup EXIT

[[ -n $port ]] || port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
ssh_root=(ssh -q -i id_ed25519 -p "$port" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
    -o ConnectTimeout=5 -o ServerAliveInterval=30 -o ServerAliveCountMax=10 root@127.0.0.1)
boot_guest() {  # LOG [VM-RUN OPTION...]: as ht1.sh boots it; in place unless --snapshot is given
    local log=$1 opts _; shift
    read -ra opts <vm-run-options
    if [[ $encryption != none ]]; then
        SSH_PORT=$port setsid python3 "$here/console-boot.py" "$log" console-passphrase -- \
            "$here/vm-run" "${opts[@]}" --cpus 4 "$@" "$DISK" </dev/null 2>"$work/vm-run.log" &
    else
        SSH_PORT=$port setsid "$here/vm-run" "${opts[@]}" --cpus 4 "$@" --serial-log "$log" "$DISK" \
            </dev/null >"$work/vm-run.log" 2>&1 &
    fi
    vm_pid=$!
    for _ in $(seq $((BOOT_TIMEOUT / 5))); do
        kill -0 "$vm_pid" 2>/dev/null || { cat "$work/vm-run.log" >&2; die "the VM ended before SSH answered; see $log"; }
        if [[ $(timeout 20 "${ssh_root[@]}" cat /etc/hostname </dev/null 2>/dev/null) == "$flavor" ]]; then
            timeout 60 "${ssh_root[@]}" 'cat >/run/bko-guest.sh' <"$here/rakuos/guest.sh" || die "could not copy guest.sh in"
            return 0
        fi
        sleep 5
    done
    if [[ $encryption != none ]] && ! grep -aqi 'passphrase' "$log"; then
        die "no passphrase prompt on the serial console (A14); see $log, and build again with --no-plymouth"
    fi
    die "the guest never answered on SSH; see $log"
}
guest() { timeout "$STEP_TIMEOUT" "${ssh_root[@]}" "bash /run/bko-guest.sh $*"; }   # STEP...: stdin passes through
step() {  # STEP...: logged; its exit status
    echo "=== boot $boot: $*" >>steps.log
    guest "$@" </dev/null >>steps.log 2>&1
}
settle() {  # RakuOS's own jobs that write /boot or the EFI partition have ended, and layers-boot-check is gone
    echo "=== boot $boot" >>waits.txt
    guest wait </dev/null >>waits.txt 2>&1 || { tail -n 20 waits.txt >&2; die "RakuOS's own jobs didn't finish; see waits.txt"; }
}
power_off() {  # never killed: a staged deployment is written while the guest shuts down
    local _
    timeout 60 "${ssh_root[@]}" 'sync; systemctl poweroff' </dev/null 2>/dev/null || true
    for _ in $(seq 300); do kill -0 "$vm_pid" 2>/dev/null || break; sleep 2; done
    if kill -0 "$vm_pid" 2>/dev/null; then die "the guest did not power off"; fi
    wait "$vm_pid" 2>/dev/null || true
    vm_pid=""
}
check_leaks() {  # the two secrets are in their own files only
    local s f
    for s in root-password console-passphrase; do
        [[ -f $s ]] || continue
        printf '%s\n' "$(<"$s")" >"$work/secret"
        f=$(grep -laF -f "$work/secret" ./*.log ./*.txt || true)
        rm -f "$work/secret"
        [[ -z $f ]] || die "$s is in $f"
    done
}

# --- facts -------------------------------------------------------------------------
if [[ $facts == yes ]]; then
    cd "$out"
    for f in "$DISK" vm-run-options uefi-vars.fd id_ed25519 install.log boot1-serial.log; do [[ -f $f ]] || die "no $out/$f: build the guest first"; done
    sudo -n true || die "the facts step needs sudo without a password (vm-mount)"
    copy=() key=() boot=facts
    if [[ $encryption != none ]]; then
        command -v swtpm >/dev/null || die "needs swtpm"
        copy=(--tpm "$work/tpm") key=(--key "$PWD/console-passphrase")
    fi
    : >facts.txt
    { echo "RakuOS facts, $flavor, $(date -u)"
      echo; echo "=== A13 the live system reads systemd credentials"
      grep -aE '^BACKOTTER-INSTALL|^systemd [0-9]' install.log
      grep -aA8 '^+ ls -la /run/credentials/@system' install.log
      echo; echo "=== A14 the passphrase prompt on the serial console, first start"
      if [[ $encryption == none ]]; then echo "no LUKS in this guest"
      else grep -aom10 -iE '[^[:cntrl:]]*(passphrase|password)[^[:cntrl:]]*' boot1-serial.log || echo "NONE"; fi
    } >>facts.txt || true
    boot_guest facts-serial.log --snapshot "${copy[@]}"
    { echo; echo "######## the running guest"; guest wait </dev/null || echo "NOT FINISHED"; guest facts </dev/null || echo "FAILED: facts"; } >>facts.txt 2>&1
    echo $'\n######## the running guest, after changes in this throwaway copy' >>facts.txt
    if [[ $encryption != none ]]; then guest facts-copy luks <console-passphrase >>facts.txt 2>&1 || echo "FAILED: facts-copy" >>facts.txt
    else guest facts-copy </dev/null >>facts.txt 2>&1 || echo "FAILED: facts-copy" >>facts.txt; fi
    timeout 60 "${ssh_root[@]}" 'systemctl poweroff' </dev/null 2>/dev/null || true
    for _ in $(seq 150); do kill -0 "$vm_pid" 2>/dev/null || break; sleep 2; done
    kill "$vm_pid" 2>/dev/null || true
    wait "$vm_pid" 2>/dev/null || true
    vm_pid=""
    echo $'\n######## the powered-off disk (vm-mount --ro)' >>facts.txt
    mkdir "$work/mnt"
    if sudo -n "$here/vm-mount" --ro "${key[@]}" "$PWD/$DISK" "$work/mnt" >>facts.txt 2>&1; then
        mounted=$work/mnt
        sudo -n bash "$here/rakuos/guest.sh" offline "$mounted" >>facts.txt 2>&1 || echo "FAILED: offline" >>facts.txt
        sudo -n "$here/vm-umount" "$mounted" >&2 || die "vm-umount $mounted failed"
        mounted=""
    else
        echo "FAILED: vm-mount" >>facts.txt
    fi
    check_leaks
    for r in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
        [[ $r != 11 || $encryption != none ]] || continue
        grep -q "^=== A$r " facts.txt || echo "make-rakuos: facts.txt has nothing for A$r" >&2
    done
    if grep -n '^FAILED\|^NOT FINISHED' facts.txt >&2; then die "facts.txt is incomplete"; fi
    echo "Done: $out/facts.txt"
    exit 0
fi

# --- The build ----------------------------------------------------------------------
[[ -f $iso ]] || die "no $iso"
[[ ${iso##*/} == "$ISO_NAME" ]] || die "ISO is $ISO_NAME, not ${iso##*/}"
mkfs_vfat=$(command -v mkfs.vfat || echo /usr/sbin/mkfs.vfat); [[ -x $mkfs_vfat ]] || die "needs mkfs.vfat"
for f in "$OVMF_CODE" "$OVMF_VARS"; do [[ -f $f ]] || die "no $f"; done
mkdir -p "$out"
cd "$out"
[[ -e $DISK ]] && die "$out/$DISK already exists; move it away to rebuild"
t_start=$(date +%s)

echo "Checking $ISO_NAME"
[[ $(stat -c %s "$iso") == "$ISO_BYTES" ]] || die "$iso has $(stat -c %s "$iso") bytes, not $ISO_BYTES (still downloading?)"
[[ $(md5sum <"$iso" | cut -d' ' -f1) == "$ISO_MD5" ]] || die "$iso's MD5 isn't the published $ISO_MD5"
sha=$(sha256sum <"$iso" | cut -d' ' -f1)
echo "$sha  $ISO_NAME" >iso-sha256
if [[ -z $ISO_SHA256 ]]; then echo "make-rakuos: ISO_SHA256 isn't set: put $sha in $0" >&2
else [[ $sha == "$ISO_SHA256" ]] || die "$iso's SHA-256 isn't the pinned $ISO_SHA256"; fi

umask 077
password=$(openssl rand -base64 18)
printf '%s\n' "$password" >root-password
hash=$(printf '%s' "$password" | openssl passwd -6 -stdin)
passphrase=""
if [[ $encryption != none ]]; then
    passphrase=$(openssl rand -base64 18)
    printf '%s' "$passphrase" >console-passphrase
fi
[[ -e id_ed25519 ]] || ssh-keygen -q -t ed25519 -N '' -C "root@$flavor test guest" -f id_ed25519
sed -e "s|@HOSTNAME@|$flavor|" -e "s|@ENCRYPTION@|$encryption|" -e "s|@PASSPHRASE@|$passphrase|" \
    -e "s|@PASSWORD@|$password|" -e "s|@ROOT_PASSWORD_HASH@|$hash|" -e "s|@EXTRA_WORDS@|$extra_words|" \
    -e "s|@AUTHORIZED_KEY@|$(cat id_ed25519.pub)|" "$here/rakuos/install.sh" >"$work/install.sh"
if grep -n '@[A-Z_0-9]\+@' "$work/install.sh"; then die "install.sh placeholders left unfilled"; fi
"$mkfs_vfat" -C -n BKOINST "$work/bkoinst.img" 8192 >/dev/null
mcopy -i "$work/bkoinst.img" "$work/install.sh" ::install.sh
rm -f "$work/install.sh"
umask 022

# The unit, as a systemd credential (systemd expands $$ to $), pulled in by a
# drop-in for multi-user.target, the second credential.
cat >"$work/bko-install.service" <<'UNIT'
[Unit]
Description=BackOtter: unattended RakuOS install (make-rakuos.sh)
After=local-fs.target

[Service]
Type=oneshot
TimeoutStartSec=infinity
StandardOutput=journal+console
StandardError=journal+console
ExecStart=/bin/bash -c 'mkdir -p /run/bko-cd; for i in $$(seq 60); do mount -o ro /dev/disk/by-label/BKOINST /run/bko-cd 2>/dev/null && break; sleep 2; done; /bin/bash /run/bko-cd/install.sh 2>&1 | tee /dev/ttyS1'
ExecStopPost=/bin/sh -c 'sync; systemctl poweroff -ff'
UNIT
printf '[Unit]\nWants=bko-install.service\n' >"$work/dropin.conf"

cp "$OVMF_VARS" uefi-vars.fd
qemu-img create -q -f qcow2 "$DISK" "$DISK_SIZE"
rm -f install.log install-serial.log steps.log waits.txt first-boot.txt
echo "Installing; install.sh's output goes to $out/install.log"
qemu-system-x86_64 \
    -enable-kvm -cpu host -smp 4 -m "$MEMORY" -machine q35 \
    -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF_CODE" -drive "if=pflash,format=raw,unit=1,file=uefi-vars.fd" \
    -device qemu-xhci,id=xhci -drive "file=$iso,if=none,id=stick,format=raw,readonly=on" -device usb-storage,bus=xhci.0,drive=stick,bootindex=0 \
    -drive "file=$DISK,if=none,id=disk0,format=qcow2,discard=unmap" -device "virtio-blk-pci,drive=disk0,serial=backotter0" \
    -drive "file=$work/bkoinst.img,if=none,id=inst,format=raw,readonly=on" -device "virtio-blk-pci,drive=inst" \
    -nic none -vga std \
    -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.bko-install.service=$(base64 -w0 "$work/bko-install.service")" \
    -smbios "type=11,value=io.systemd.credential.binary:systemd.unit-dropin.multi-user.target~bko=$(base64 -w0 "$work/dropin.conf")" \
    -display none -serial file:install-serial.log -serial file:install.log -monitor none -no-reboot &
vm_pid=$!
for ((i = 0; i < INSTALL_TIMEOUT / 10; i++)); do
    kill -0 "$vm_pid" 2>/dev/null || break
    # Ten minutes without the unit's first line: the credentials weren't read (A13).
    [[ $i -lt 60 ]] || grep -aq '^BACKOTTER-INSTALL-START' install.log ||
        die "the unit never ran (does the live system read systemd credentials, A13?); see install-serial.log, and section 9 step 2 for the other ways"
    sleep 10
done
if kill -0 "$vm_pid" 2>/dev/null; then die "the install didn't finish in $INSTALL_TIMEOUT s; see install.log"; fi
wait "$vm_pid" 2>/dev/null || true; vm_pid=""
rm -f "$work/bkoinst.img"
sed -i -E 's/\r$//; s/\x1b(\[[0-9;=?]*[A-Za-z]|c)//g' install.log
grep -q '^BACKOTTER-INSTALL-START' install.log || die "the VM ended before the unit ran (A13); see install-serial.log"
grep -q '^BACKOTTER-INSTALL-OK' install.log || { tail -n 40 install.log >&2; die "the install did not finish; see install.log"; }
t_install=$(date +%s)
echo "--uefi --no-secure-boot --guest-vars uefi-vars.fd --memory 4096" >vm-run-options

for boot in 1 2; do
    echo "Boot $boot: a package by rum"
    boot_guest "boot$boot-serial.log"
    if [[ $boot == 1 ]]; then
        { echo "=== boot 1"; guest probe </dev/null; } >>first-boot.txt 2>&1 || die "the probe failed; see first-boot.txt"
    fi
    # Before rum, not after: rum writes layers-boot-check, which the next boot takes away.
    settle
    step package || { tail -n 20 steps.log >&2; die "rum installed no package; see steps.log"; }
    power_off
done

boot=3
echo "Boot 3: the second deployment"
boot_guest boot3-serial.log
settle
if [[ -z $second_image ]]; then
    step deploy || { tail -n 20 steps.log >&2; die "ostree staged no second deployment; see steps.log"; }
else
    echo "bootc switch $second_image: several GB"
    STEP_TIMEOUT=$SWITCH_TIMEOUT
    step switch "$second_image" || { tail -n 20 steps.log >&2; die "bootc switch $second_image failed; see steps.log"; }
fi
power_off

boot=4
echo "Boot 4: the second deployment, checked"
boot_guest boot4-serial.log
settle
rc=0
step second ${second_image:+switched} || rc=$?
if [[ $rc != 0 ]]; then
    tail -n 20 steps.log >&2
    [[ $rc != 3 || -n $second_image ]] || die "the package layers didn't follow the ostree deployment: build again with --second-image IMAGE (several GB; choice 5)"
    die "the second deployment isn't right; see steps.log"
fi
{ echo "=== boot 4"; guest probe </dev/null; } >>first-boot.txt 2>&1 || die "the probe failed; see first-boot.txt"
power_off

check_leaks
qemu-img snapshot -c fresh-install "$DISK"
t_end=$(date +%s)
{ echo "=== build: $((t_end - t_start)) s (install $((t_install - t_start)) s, boots $((t_end - t_install)) s)"
  echo "=== $DISK: $(du -h "$DISK" | cut -f1) on disk"; } >>first-boot.txt
echo "Done: $out/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\""
