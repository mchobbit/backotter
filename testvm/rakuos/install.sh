#!/bin/bash
# RakuOS 45: a test guest for BackOtter, installed by RakuOS's own installer
# (/usr/libexec/rakuos/rakuos-bootc-installer RECIPE) unattended, then
# prepared offline.  Run by make-rakuos.sh as root in the ISO's live system,
# by the unit bko-install.service that make-rakuos.sh hands its systemd as an
# SMBIOS credential, from a small vfat disk labelled BKOINST (this script,
# filled in).  Its output goes to the second serial port (make-rakuos.sh's
# install.log).  Prints BACKOTTER-INSTALL-OK or -FAILED; the unit then powers
# the VM off.
#
# 1. The install, onto the disk with the serial backotter0 and no other.  The
#    recipe is the one the installer's own window writes for "erase disk":
#    btrfs with subvolumes (the command's own default is XFS), GRUB, the
#    image and digest from the ISO's install-payload.json, encryption @ENCRYPTION@.
# 2. The preparation, in the installed deployment's /etc and on /boot:
#      sshd enabled, root by key only, keys also read from
#        /etc/ssh/bko_authorized_keys/%u (root's home is in /var);
#      root's password (the user tester's too, for the console);
#      rakuos-updater.timer masked, so no update changes the guest;
#      console=ttyS0 (and @EXTRA_WORDS@, if any) on the boot entries.
#
# Settings, filled in by make-rakuos.sh: @HOSTNAME@, @ENCRYPTION@ (none or
# luks-passphrase), @PASSPHRASE@ (empty for none), @PASSWORD@,
# @ROOT_PASSWORD_HASH@, @AUTHORIZED_KEY@ (one line), @EXTRA_WORDS@.

set -uo pipefail
GUEST_NAME='@HOSTNAME@'
ENCRYPTION='@ENCRYPTION@'
PASSPHRASE='@PASSPHRASE@'
PASSWORD='@PASSWORD@'
ROOT_PASSWORD_HASH='@ROOT_PASSWORD_HASH@'
AUTHORIZED_KEY='@AUTHORIZED_KEY@'
EXTRA_WORDS='@EXTRA_WORDS@'
INSTALLER=/usr/libexec/rakuos/rakuos-bootc-installer
INSTALL_TIMEOUT=5400
fail() { echo "BACKOTTER-INSTALL-FAILED: $*"; exit 1; }
x() { echo "+ $*"; "$@" 2>&1; }

echo "BACKOTTER-INSTALL-START ($GUEST_NAME)"
date -u
x cat /etc/os-release
x systemctl --version
x uname -r
x cat /proc/cmdline
x ls -la /run/credentials/@system
udevadm settle
DISK=$(readlink -f /dev/disk/by-id/virtio-backotter0)
x lsblk -o NAME,SERIAL,SIZE,TYPE,FSTYPE,LABEL,MOUNTPOINTS
[[ -b $DISK ]] || fail "no disk with the serial backotter0"
[[ $(lsblk -nro NAME "$DISK" | wc -l) == 1 ]] || fail "$DISK isn't blank"
[[ -x $INSTALLER ]] || fail "no $INSTALLER"
payload=/run/initramfs/live/LiveOS/install-payload.json
[[ -f $payload ]] || payload=/usr/share/rakuos/install-payload.json
[[ -f $payload ]] || fail "the live system has no install-payload.json"
x cat "$payload"; echo

# --- 1. RakuOS's installer -------------------------------------------------------
recipe=/run/bko-recipe.json
(umask 077; PASSPHRASE=$PASSPHRASE PASSWORD=$PASSWORD python3 - "$payload" "$DISK" "$GUEST_NAME" "$ENCRYPTION" >$recipe <<'PY'
import json, os, sys
payload, disk, hostname, encryption = sys.argv[1:]
with open(payload) as f:
    p = json.load(f)
print(json.dumps({
    "disk": disk, "filesystem": "btrfs", "btrfsSubvolumes": True,
    "encryption": {"type": encryption, "passphrase": os.environ["PASSPHRASE"]},
    "image": p["imgref"], "imageDigest": p["digest"], "targetImgref": p["imgref"],
    "allowNetworkSource": False, "selinuxDisabled": True, "unifiedStorage": True,
    "composeFsBackend": False, "bootloader": "grub2", "distroId": "rakuos",
    "hostname": hostname, "flatpaks": [],
    "user": {"username": "tester", "fullname": "BackOtter tester",
             "password": os.environ["PASSWORD"], "groups": ["wheel"]},
    "secureBoot": {"keyPath": "/usr/share/rakuos/sb_pubkey.der", "extraKeyPaths": [],
                   "enrollPassword": "rakuos"},
}, indent=1))
PY
) || fail "could not write the recipe from $payload"
echo "=== $INSTALLER ($ENCRYPTION)"
t0=$(date +%s)
systemd-inhibit --what=sleep:idle:shutdown timeout "$INSTALL_TIMEOUT" "$INSTALLER" "$recipe" 2>&1
rc=$?
rm -f "$recipe"
echo "BKO install_rc=$rc install_seconds=$(($(date +%s) - t0))"
[[ $rc == 0 ]] || fail "$INSTALLER exited $rc"
sync
udevadm settle
x sfdisk -d "$DISK"
x lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL,PARTTYPE,UUID,PARTUUID,MOUNTPOINTS "$DISK"
x efibootmgr -v

# --- 2. The preparation, offline --------------------------------------------------
# The installer leaves its root mounted at /run/bootc/storage, and a LUKS one
# open as rakuos-root: let go of the disk first.
of_disk() {   # the mount points of the disk's file systems, the newest first
    findmnt -rno SOURCE,TARGET | awk -v d="$(lsblk -nrpo NAME "$DISK" | tr '\n' ' ')" '
        BEGIN { n = split(d, a, " "); for (i = 1; i <= n; i++) dev[a[i]] = 1 }
        { sub(/\[.*/, "", $1) } $1 in dev { print $2 }' | tac
}
echo "BKO left mounted by the installer: $(of_disk | tr '\n' ' ')"
while t=$(of_disk | head -n 1); [[ -n $t ]]; do umount -R "$t" || fail "umount $t"; done
for m in $(lsblk -nrpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do
    echo "BKO left open by the installer: $m"
    cryptsetup close "$m" || fail "cryptsetup close $m"
done
esp=${DISK}1 boot=${DISK}2 root=${DISK}3
[[ $(blkid -s TYPE -o value "$esp") == vfat ]] || fail "$esp isn't the EFI partition"
[[ $(blkid -s TYPE -o value "$boot") == ext4 ]] || fail "$boot isn't /boot"
if [[ $ENCRYPTION != none ]]; then
    cryptsetup isLuks "$root" || fail "$root isn't LUKS"
    printf '%s' "$PASSPHRASE" | cryptsetup open --key-file=- "$root" bko-root || fail "the passphrase doesn't open $root"
    root=/dev/mapper/bko-root
fi
[[ $(blkid -s TYPE -o value "$root") == btrfs ]] || fail "$root holds no btrfs"
M=/run/bko-target
mkdir -p $M
mount -o subvol=@ "$root" $M || fail "mount $root's subvolume @"
mount "$boot" $M/boot || fail "mount $boot"
x btrfs subvolume list $M
x ls -la $M $M/boot $M/boot/efi
deps=("$M"/ostree/deploy/default/deploy/*.[0-9]*/)
[[ ${#deps[@]} == 1 && -d ${deps[0]}etc ]] || fail "not one deployment: ${deps[*]}"
E=${deps[0]}etc
echo "BKO deployment=$(basename "${deps[0]}")"
x cat "$E/fstab"

install -d -m 755 "$E/systemd/system/multi-user.target.wants" "$E/ssh/sshd_config.d" "$E/ssh/bko_authorized_keys"
[[ -e ${deps[0]}usr/lib/systemd/system/sshd.service ]] || fail "no sshd.service in the image"
ln -sfn /usr/lib/systemd/system/sshd.service "$E/systemd/system/multi-user.target.wants/sshd.service"
grep -nE '^[[:space:]]*Include' "$E/ssh/sshd_config" || echo "BKO note: the image's sshd_config has no Include"
cat >"$E/ssh/sshd_config.d/10-bko.conf" <<'CONF'
# BackOtter test guest (make-rakuos.sh)
PermitRootLogin prohibit-password
AuthorizedKeysFile .ssh/authorized_keys /etc/ssh/bko_authorized_keys/%u
CONF
for u in root tester; do printf '%s\n' "$AUTHORIZED_KEY" >"$E/ssh/bko_authorized_keys/$u"; done
chmod 644 "$E"/ssh/bko_authorized_keys/* "$E/ssh/sshd_config.d/10-bko.conf"

grep -q '^root:' "$E/shadow" && grep -q '^tester:' "$E/shadow" || fail "no root or tester in the installed shadow"
new=$(awk -F: -v OFS=: -v h="$ROOT_PASSWORD_HASH" '$1 == "root" { $2 = h } { print }' "$E/shadow") || fail "shadow"
printf '%s\n' "$new" >"$E/shadow"   # in place: its owner and mode stay

[[ -e ${deps[0]}usr/lib/systemd/system/rakuos-updater.timer ]] || fail "no rakuos-updater.timer in the image: what updates this one?"
ln -sfn /dev/null "$E/systemd/system/rakuos-updater.timer"

words="console=tty0 console=ttyS0,115200${EXTRA_WORDS:+ $EXTRA_WORDS}"
n=0
for f in "$M"/boot/loader/entries/*.conf; do
    [[ -f $f ]] || continue
    [[ $(grep -c '^options ' "$f") == 1 ]] || fail "$f: not one options line"
    sed -i "/^options / s|\$| $words|" "$f"
    n=$((n + 1))
    x cat "$f"
done
[[ $n -ge 1 ]] || fail "no boot entries in /boot/loader/entries"
if [[ -n $PASSPHRASE ]] && grep -rqF -- "$PASSPHRASE" "$M/ostree/deploy/default/var/log"; then
    echo "BKO note: the installer's log in the installed /var/log holds the passphrase"
fi
sync
umount $M/boot $M || fail "umount"
[[ $ENCRYPTION == none ]] || cryptsetup close bko-root || fail "cryptsetup close"
sync
echo BACKOTTER-INSTALL-OK
