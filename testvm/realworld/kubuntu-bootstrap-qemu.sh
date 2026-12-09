#!/usr/bin/env bash
# Rehearse kubuntu-bootstrap.sh end to end in QEMU: the rescue stick installs
# Kubuntu 26.04.1 onto a blank NVMe disk the way Kubuntu's Calamares does
# "Erase disk" with "Encrypt system" and btrfs, from the ISO on a USB drive,
# then that disk alone boots shim by the NVRAM entry grub-install made, its
# passphrase typed on the keyboard.  On a KVM host with a route to the Ubuntu
# archive (the installer's apt-get update, openssh-server), through QEMU's
# user network:
#
#   kubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO kubuntu-26.04.1-desktop-amd64.iso (in
# /bkoscratch/rebuild-inputs/kubuntu2604/ on Chopin; its sha256 is checked by
# kubuntu-bootstrap.sh).  Everything is written in WORK_DIR: the stick's copy
# (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOKUBTEST), a USB drive (ext4, label BKOKUBDRIVE) holding the ISO,
# the script and the keys in backshot1/'s places (the ISO beside the script
# in backshot1/kubuntu/, the keys in backshot1/keys/ with a fresh
# disk-passphrase: 24 lower-case letters and digits, which QEMU's sendkey
# names as themselves), OVMF's variables, keys, console logs.  The firmware
# is OVMF's Secure Boot build with an empty store, so Secure Boot is off but
# supported, as on the Thinkpad.  8 GiB of RAM, as the Thinkpad has.  Two
# boots:
#
#   rescue   the stick, the blank disk and the drive: kubuntu-bootstrap.sh;
#            then the teardown: nothing of the disk or /run/bko-kubuntu
#            still mounted, in any process's mount namespace, no LUKS
#            mapping left open, no loop device left on the ISO or its
#            squashfs, an NVRAM entry for \EFI\ubuntu\shimx64.efi, and the
#            drive unmounts
#   kubuntu  the disk alone, from NVRAM, the passphrase typed blind
#            (omarchy/type-luks-passphrase.py: initramfs-tools' cryptroot
#            asks behind Plymouth's splash) until root's SSH answers with the
#            fixed host key; then the boot finished with no failed unit, the
#            firmware booted \EFI\ubuntu\shimx64.efi, and the installer's
#            layout: / btrfs subvol=/@, /home @home, /swap @swap holding the
#            swap file in use, all on /dev/mapper/luks-<UUID> (LUKS2, GPT
#            name kubuntu_2604), /boot ext4 kubuntu_boot, the ESP vfat at
#            /boot/efi, /tmp a tmpfs; the mount module's options for an NVMe
#            (no discard, no compress); crypttab's line with none and no
#            options, no /crypto_keyfile.bin, the encrypt_hook; GRUB's
#            command line with cryptdevice= and no GRUB_ENABLE_CRYPTODISK;
#            EFI/ubuntu's shim and GRUB, EFI/BOOT/BOOTX64.EFI GRUB; no
#            installer package, no /cdrom, automirror's ubuntu.sources; the
#            user tester; sshd and avahi enabled; the os-prober drop-in gone
#
# Keys typed after the volume opened land in SDDM's password field (a
# failed login for tester, logged without the text).
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.
#
# Prints PASS and exits 0 if all of that held.

set -euo pipefail
IMG=${1:?usage: kubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]}
ISO=${2:?}
W=${3:?}
PORT=${4:-2991}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOKUBTEST LABEL=BKOKUBDRIVE HOST=kubtest
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "kubuntu-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C kubuntu-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@kubuntu-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'kubuntu-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

cp "$IMG" "$W/stick.img"
"$HERE/../../stick/add-ssh-key.sh" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" 40G
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The drive: one ext4 partition with the ISO, the script and the keys in
# backshot1/'s places.
rm -rf "$W/drive.d" "$W/drive.raw"
mkdir -p "$W/drive.d/backshot1/kubuntu" "$W/drive.d/backshot1/keys"
cp "$ISO" "$HERE/kubuntu-bootstrap.sh" "$W/drive.d/backshot1/kubuntu/"
cp "$K/authorized_keys" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$PASS" "$W/drive.d/backshot1/keys/"
truncate -s 12G "$W/drive.raw"
sfdisk -q --label gpt "$W/drive.raw" <<<",,L"
mkfs.ext4 -q -F -L "$LABEL" -E offset=1048576 -d "$W/drive.d" "$W/drive.raw" 12000M
rm -rf "$W/drive.d"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=kubuntu-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
on() { local who=$1; shift; ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }

qemu_pid=
vm() {      # vm NAME [rescue]: starts QEMU in the background
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL" -device "nvme,drive=internal,serial=$SERIAL")
    [[ ${2:-} != rescue ]] || d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1"
                                  -drive "if=none,id=drive,format=raw,file=$W/drive.raw" -device "usb-storage,bus=usb.0,drive=drive,serial=$LABEL")
    rm -f "$W/monitor-$1.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" \
        -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd" \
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
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    on "$1" "$2" >/dev/null 2>&1 || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || return 0; sleep 1; done
    kill "$qemu_pid" 2>/dev/null; sleep 3; kill -9 "$qemu_pid" 2>/dev/null || true
}
# typer NAME DELAY...: the passphrase and Enter typed after each DELAY s;
# typer_stop ends it (once SSH answers).
typer_pid=
typer() {
    python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$1.sock" "$PASS" "${@:2}" >"$W/typer-$1.log" 2>&1 &
    typer_pid=$!
}
typer_stop() { [[ -z $typer_pid ]] || kill "$typer_pid" 2>/dev/null || true; typer_pid=; }
# no_leak: the passphrase (sent on ssh's stdin, never a command line) in no
# file of the installed system's /etc, /root or /boot.
no_leak() {
    local out
    out=$(on root 'grep -rlaF -f /dev/stdin /etc /root /boot 2>/dev/null' <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
trap 'typer_stop; [[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true' EXIT

echo "== rescue: the stick, a blank $SERIAL and the drive"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
B=/mnt/bs1-backup P=/mnt/bs1-backup/backshot1/kubuntu
t0=$SECONDS
set +e
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$LABEL $B && cd / && bash $P/kubuntu-bootstrap.sh $SERIAL $P/$(basename "$ISO") $B/backshot1/keys $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  kubuntu-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "kubuntu-bootstrap.sh ran to the end" grep -qx BKO-KUBUNTU-INSTALL-OK "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE 'nvme0n1|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-kubuntu is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-kubuntu' && ! test -e /run/bko-kubuntu"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-kubuntu /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-kubuntu|filesystem.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\ubuntu\\shimx64.efi" grep -qi 'EFI.ubuntu.shimx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
on backotter "sudo -n systemctl poweroff" >/dev/null 2>&1 || true
for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
kill "$qemu_pid" 2>/dev/null || true
qemu_pid=

if ((${#fails[@]} == 0)); then
    echo "== kubuntu: the disk alone, from NVRAM, the passphrase typed"
    t0=$SECONDS
    vm kubuntu
    typer kubuntu 30 45 60 80 100 130 160 200 240
    if wait_ssh root 500; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        on root 'systemctl is-system-running --wait' >"$W/state.txt" 2>&1 || true
        on root 'systemctl --failed --no-legend --plain' >"$W/failed.txt" 2>&1 || true
        on root 'cat /usr/lib/os-release; hostname; efibootmgr -v | grep -Ev "^ +(dp|data):"; systemctl is-enabled ssh.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab; ls -la /boot;
                 find /boot/efi -type f | sort; ls -la /etc/default/grub.d; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; btrfs subvolume list /; mokutil --sb-state; id tester' >"$W/kubuntu-facts.txt" 2>&1 || true
        check "the boot finished: $(cat "$W/state.txt")" grep -qxE 'running|degraded' "$W/state.txt"
        check "no unit failed: $(tr '\n' ' ' <"$W/failed.txt")" test ! -s "$W/failed.txt"
        check "os-release says Ubuntu 26.04" sh -c "grep -qx 'ID=ubuntu' '$W/kubuntu-facts.txt' && grep -qx 'VERSION_ID=\"26.04\"' '$W/kubuntu-facts.txt'"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q ssh.service && systemctl is-enabled -q avahi-daemon.service'
        check "/, /home and /swap are the btrfs subvolumes @, @home and @swap on /dev/mapper/luks-<UUID>" \
            on root 'for m in /:/@ /home:/@home /swap:/@swap; do
                         test "$(findmnt -no FSTYPE ${m%%:*})" = btrfs || exit 1
                         findmnt -no OPTIONS ${m%%:*} | tr , "\n" | grep -qx "subvol=${m#*:}" || exit 1
                         findmnt -no SOURCE ${m%%:*} | grep -qE "^/dev/mapper/luks-[0-9a-f-]{36}\[" || exit 1
                     done'
        check "the LUKS2 volume is GPT kubuntu_2604, the btrfs in it labelled kubuntu_2604" \
            on root 'map=$(findmnt -no SOURCE / | sed "s/\[.*//"); dev=$(cryptsetup status "${map##*/}" | sed -n "s/^ *device: *//p");
                     test -b "$dev" || dev=/dev/$(ls "/sys/block/$(basename "$(readlink -f "$map")")/slaves");
                     test -b "$dev" && test "$(lsblk -dno PARTLABEL "$dev")" = kubuntu_2604 && test "$(cryptsetup luksDump "$dev" | sed -n "s/^Version:\s*//p")" = 2 &&
                     test "$(blkid -s LABEL -o value "$map")" = kubuntu_2604 && test "${map#/dev/mapper/luks-}" = "$(cryptsetup luksUUID "$dev")"'
        check "/boot is ext4 kubuntu_boot (label and GPT name), /boot/efi vfat, /tmp a tmpfs" \
            on root 'b=$(findmnt -no SOURCE /boot); test "$(findmnt -no FSTYPE /boot)" = ext4 &&
                     test "$(lsblk -no LABEL "$b")" = kubuntu_boot && test "$(lsblk -no PARTLABEL "$b")" = kubuntu_boot &&
                     test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no FSTYPE /tmp)" = tmpfs'
        check "fstab has the mount module's options on an NVMe (no discard, no compress=lzo)" \
            on root 'grep -qE "^/dev/mapper/luks-\S+ +/ +btrfs +subvol=/@,defaults,noatime,autodefrag +0 0$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/swap +btrfs +subvol=/@swap,defaults +0 0$" /etc/fstab &&
                     grep -qE "^/swap/swapfile +swap +swap +defaults +0 0$" /etc/fstab && ! grep -q discard /etc/fstab'
        check "/swap/swapfile is the swap, 512 MiB, no copy-on-write" \
            on root 'test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swap/swapfile file" &&
                     test "$(stat -c %s /swap/swapfile)" = 536870912 && lsattr /swap/swapfile | cut -d" " -f1 | grep -q C'
        check "crypttab: luks-<UUID> UUID=<UUID> none, no options; no /crypto_keyfile.bin; the encrypt_hook" \
            on root 'test "$(grep -cv "^#" /etc/crypttab)" = 1 && grep -v "^#" /etc/crypttab | grep -qE "^luks-([0-9a-f-]{36}) +UUID=\1 +none $" &&
                     test ! -e /crypto_keyfile.bin && test -x /usr/share/initramfs-tools/hooks/encrypt_hook'
        check "GRUB: cryptdevice= on the command line, no GRUB_ENABLE_CRYPTODISK, GRUB_DISTRIBUTOR Kubuntu" \
            on root 'grep -qE "^GRUB_CMDLINE_LINUX_DEFAULT=.quiet cryptdevice=UUID=[0-9a-f-]{36}:luks-[0-9a-f-]{36} root=/dev/mapper/luks-[0-9a-f-]{36} splash.$" /etc/default/grub &&
                     ! grep -q ENABLE_CRYPTODISK /etc/default/grub && grep -qx "GRUB_DISTRIBUTOR=.Kubuntu." /etc/default/grub'
        check "the ESP: EFI/ubuntu's shim, GRUB and grub.cfg; EFI/BOOT/BOOTX64.EFI is GRUB (installEFIFallback)" \
            on root 'e=/boot/efi/EFI; for f in ubuntu/shimx64.efi ubuntu/grubx64.efi ubuntu/grub.cfg; do test -s $e/$f || exit 1; done;
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1); test -n "$f" && cmp -s $e/ubuntu/grubx64.efi "$f"'
        check "no installer package, no /cdrom, automirror's ubuntu.sources and no sources.list" \
            on root '! dpkg-query -W -f "\${db:Status-Status} \${Package}\n" calamares calamares-settings-kubuntu kubuntu-installer-prompt cifs-utils 2>/dev/null | grep -q "^installed " &&
                     test ! -e /cdrom && test ! -e /etc/apt/sources.list.d/cdrom.sources && test ! -e /etc/apt/sources.list &&
                     grep -q "Automatically generated by Calamares" /etc/apt/sources.list.d/ubuntu.sources'
        check "the build's os-prober drop-in is gone" on root 'test ! -e /etc/default/grub.d/zz-bko-build-no-os-prober.cfg'
        check "the user tester (sudo, sambashare), its password in /root/tester-password (600)" \
            on root 'id -nG tester | tr " " "\n" | grep -qx sudo && id -nG tester | tr " " "\n" | grep -qx sambashare &&
                     test "$(stat -c %a /root/tester-password)" = 600'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak
        cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'")
        check "the firmware booted Boot$cur, \\EFI\\ubuntu\\shimx64.efi" sh -c "grep -E '^Boot$cur' '$W/kubuntu-facts.txt' | grep -qi 'EFI.ubuntu.shimx64.efi'"
        vm_off root 'systemctl poweroff'
    else
        typer_stop
        echo "  FAIL  the installed disk never answered on SSH (console-kubuntu.log, typer-kubuntu.log)"
        fails+=(kubuntu-boot)
    fi
    qemu_pid=
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
