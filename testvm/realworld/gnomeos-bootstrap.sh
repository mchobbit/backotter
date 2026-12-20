#!/usr/bin/env bash
# Install GNOME OS 51.1 on a real machine from the BackOtter rescue stick,
# hands-free, for BackShot1 (docs/design/gnome-os.md, "GN11 bootstrap"):
# upstream's raw pre-install (R2's path 1, as testvm/make-gnomeos.sh builds
# the guests), run by GNOME OS's own systemd-repart (262, from the ISO's
# /usr: the stick has none, and Debian's 257 can't do CopyBlocks=auto), then
# the first boot's initrd repart makes slot B and the btrfs root (LUKS2 +
# TPM2 when the machine has a TPM2: enable-encryption.service).  Two stages:
#
#   1. on the stick, as root:
#        gnomeos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#   2. on the installed system's first boot, as root (over SSH, as the
#      stage-1 credentials allow; the drive mounted there):
#        gnomeos-bootstrap.sh --stage2 KEYS_DIR HOSTNAME
#
#   SERIAL     the one disk to ERASE, by serial number (lsblk -dno SERIAL;
#              x13's Micron NVMe: 214532A60C34, backshot1/x13.conf's
#              INTERNAL_SERIAL).  Refused: no disk or more than one with it,
#              a USB disk, the disk holding ISO or KEYS_DIR or the stick
#              (/cdrom), a disk anything of which is mounted or used as swap,
#              one under 40 GiB.  Nothing is written before those checks and
#              the ISO's SHA-256 pass.
#   ISO        gnome_os_51.1-x86_64.iso, checked against the SHA-256 pinned
#              below (GNOME publishes none; make-gnomeos.sh pins the same).
#              On x13: /mnt/bs1-backup/backshot1/gnomeos/ on the drive
#              (bs1-x13, the ext4 partition 4 of x13's own stick).
#   KEYS_DIR   BackShot1's keys/ on the drive: authorized_keys (root's
#              login), ssh_host_ed25519_key{,.pub} (the fixed host key).
#              Stage 2 writes disk-passphrase there (below).
#   HOSTNAME   the installed system's host name (x13).
#
# repart.raw.d: upstream's definitions (testvm/gnomeos/repart.raw.d, copied
# from gnome-build-meta gnome-51's utils/repart.raw.d), beside this script
# on the drive (backshot1/gnomeos/repart.raw.d/) or in the checkout.
#
# Stage 1, on the stick.  Secure Boot must be off (checked: GNOME's shim is
# signed by GNOME's key, not Microsoft's, and the credentials below are
# accepted only with Secure Boot off when a TPM2 is present).  The disk:
# its LUKS mappings closed, swap off, old signatures wiped, its first 4 MiB
# and last 1 MiB zeroed.  Then, in a chroot whose /usr is the ISO's erofs
# (partition 3, read-only, no verity) and /dev, /proc and /sys the stick's:
#   systemd-repart --dry-run=no --image=ISO --definitions=repart.raw.d
#                  --empty=force DISK
# which writes p1 the ESP (vfat, 1 GiB: /usr/share/factory/efi and the
# UKI EFI/Linux/gnomeos_51.1.efi), p2 usr-verity A (gnomeos_usr_v_51.1)
# and p3 usr A (gnomeos_usr_51.1), copied block for block from the ISO's,
# their PARTUUIDs the ISO's (the root hash's halves the UKI's usrhash=
# names): checked, with the bytes.  repart discards the rest of the disk
# (its default --discard=yes), where the first boot puts B and the root.
# Then the first boot's means of reaching it, as system credentials on the
# ESP (loader/credentials/NAME.cred: systemd-stub hands them to the
# initrd, PID 1 imports them as encrypted credentials; made with the ISO's
# systemd-creds --with-key=null, so plain text: a testbed's keys only):
#   ssh.authorized_keys.root   root's authorized_keys (tmpfiles' provision.conf)
#   system.hostname            HOSTNAME at the first boot
#   systemd.unit-dropin.multi-user.target
#                              Wants=sshd.service (systemd-debug-generator)
#   systemd.unit-dropin.systemd-sysupdate-update.service
#                              a condition never met: 51.1's base confext
#                              wants systemd-sysupdate-update.timer, which
#                              fires once timesyncd sets the clock and claims
#                              slot B from the CDN (GN1's race)
#   tmpfiles.extra             the fixed host key (f~, base64), and lasting
#                              links: sshd wanted by multi-user.target, the
#                              update timer masked
# That is make-gnomeos.sh's SMBIOS recipe (systemd.wants=sshd.service,
# root's key by credential) by the means a real machine has: no SMBIOS, and
# no kernel command line to add to a signed UKI.  Last, the NVRAM entry
# shim's fallback would make (EFI/org.gnome.os/BOOTX64.CSV's label,
# org.gnome.os, for \EFI\org.gnome.os\shimx64.efi), first in BootOrder,
# after deleting entries with that label or naming the erased disk's old
# partitions.  Prints BKO-GNOMEOS-STAGE1-OK.  Its log is
# /var/log/bko-gnomeos-bootstrap.log on the stick.
#
# The first boot (from the disk, the stick still in: the drive is on it):
# the initrd's repart adds B (gnomeos_usr{,_v}_empty) and the root, LUKS2
# with keyslot 0 the literal password "ihavenotsetarecoverykey"
# (gen-recovery-key.sh) and a systemd-tpm2 token; sshd answers as root with
# the fixed host key (by HOSTNAME.local too, as avahi ships enabled: not
# tried in the rehearsal, whose user network has no mDNS).  The screen
# shows gnome-initial-setup; leave it.
#
# Stage 2, on that system: as GNOME's manual-dual-boot recipe and
# make-gnomeos.sh do for gnomeos51-tpm, and makes the stage-1 setup lasting:
#   - root's authorized_keys and the host key are KEYS_DIR's; sshd enabled,
#     the update timer masked, the host name set (hostnamectl);
#   - the user "tester" (wheel, /bin/bash: AccountsService counts no user
#     whose shell /etc/shells lacks), a random password in
#     /root/tester-password (600, printed nowhere), cached by AccountsService's
#     CacheUser: gdm runs gnome-initial-setup while its ListCachedUsers is
#     empty, and shows its greeter once it isn't; ~tester/.config/
#     gnome-initial-setup-done, so the first login has no setup either;
#   - the LUKS root: systemd-cryptenroll --recovery-key --wipe-slot=password
#     unlocked by the literal password: a real recovery key replaces it
#     (GNOME's documented way).  The key goes to KEYS_DIR/disk-passphrase
#     (printf '%s', no final newline, 600; an older file there is kept as
#     disk-passphrase.before-gnomeos-DATE), and is never printed or logged;
#     it must open the root (cryptsetup --test-passphrase --key-file) and
#     the literal password must not.  Then GNOME's three commands with
#     51's PCRs: systemd-pcrlock remove-policy; make-policy --location=770
#     --pcr=0+1+2+3+4+5+7+11+14+15; systemd-cryptenroll --wipe-slot=tpm2
#     --tpm2-device=auto --tpm2-pcrs="" (the recovery key unlocking): the
#     token then has tpm2-pcrlock true, as a real install's;
#   - the stage-1 credentials are deleted from the ESP (pcrlock's own
#     loader/credentials/pcrlock.*.cred stays).
# Re-entrant: what is done already is checked and kept (the literal password
# gone and KEYS_DIR/disk-passphrase opening the root; a token with pcrlock).
# A run that fails between enrolling the recovery key and the drive having
# it keeps the key in /run/bko-gnomeos-stage2 (tmpfs, 700) and says so; the
# next run refuses until that is dealt with.  Any other failure: run it again.
# Without a TPM2 the root is plain btrfs: the LUKS steps are skipped, said so.
# Prints BKO-GNOMEOS-STAGE2-OK.  Log: /var/log/bko-gnomeos-stage2.log there.
#
# UNCONFIRMED (gnomeos-bootstrap-qemu.sh rehearses everything else in QEMU;
# only x13 settles these): that x13's firmware with Secure Boot off boots
# GNOME's shim from the entry made here; that its systemd-stub passes the
# ESP credentials and PID 1 takes null-key ones with a real TPM2 present
# (systemd accepts them only when Secure Boot is off); that
# systemd-analyze has-tpm2 passes on x13, so the root is encrypted at all;
# which PCRs pcrlock keeps on x13's event log (on OVMF: PCR 3 alone; PCR 5,
# the GPT, which the first boot's repart changes, is the one to watch);
# that the stick's kernel mounts the ISO's erofs (it did in QEMU, the same
# image).
#
# x13's commands: testvm/realworld/backshot1/README.md, "Installing GNOME OS
# from the stick (gnomeos-bootstrap.sh)".

set -Eeuo pipefail
trap 'echo "gnomeos-bootstrap: failed at line $LINENO: $BASH_COMMAND$(erased_note)" >&2' ERR
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ISO_NAME=gnome_os_51.1-x86_64.iso
ISO_SHA256=a94c7be758b185c169dc6db707fabebd69e12dfff439294891870fa96b30fd15
ISO_VERSION=51.1
LITERAL_KEY=ihavenotsetarecoverykey
MIN_GIB=40
SECUREBOOT=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_USR_VERITY=77FF5F63-E7B6-4633-ACF4-1565B864C0E6
GUID_USR=8484680C-9521-48C6-9C11-B0720656F69E
SHIM='\EFI\org.gnome.os\shimx64.efi'
# The credentials stage 1 puts on the ESP, and stage 2 deletes.
CREDS="ssh.authorized_keys.root system.hostname systemd.unit-dropin.multi-user.target systemd.unit-dropin.systemd-sysupdate-update.service tmpfiles.extra"
PCRS=0+1+2+3+4+5+7+11+14+15
USAGE="usage: gnomeos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME (stage 1, on the stick)
       gnomeos-bootstrap.sh --stage2 KEYS_DIR HOSTNAME (stage 2, on the installed system)"

# erased_note: once stage 1 has started erasing, every failure says so.
erased_note() { [[ -z ${ERASED:-} ]] || printf ' (%s is erased now: fix the cause, then run stage 1 again)' "$DISK"; }
die() { echo "gnomeos-bootstrap: $*$(erased_note)" >&2; exit 1; }

# secure_boot_on VAR: whether efivarfs's SecureBoot variable VAR (the EFI
# global variable GUID's) says on: its value, the byte after the four of
# attributes, is 1.  No variable: off; 0: off.  Fails closed: a variable
# that is there but can't be read, isn't four bytes of attributes and one
# of value, or holds anything else dies rather than passing for off.  od
# reads the whole variable, no -j or -N: the rescue's od (Ubuntu 26.10's
# uutils 0.12) fails "cannot skip past end of combined input" on an
# efivarfs file it is asked to skip in, where GNU od reads it.
secure_boot_on() {
    local out b=() x
    [[ -e $1 || -L $1 ]] || return 1
    out=$(od -An -t u1 -v "$1" 2>&1) || die "can't read $1 (${out//$'\n'/ }): whether Secure Boot is on can't be told"
    read -r -d '' -a b <<<"$out" || true
    for x in ${b[@]+"${b[@]}"}; do
        [[ $x =~ ^[0-9]+$ ]] || die "can't read $1 (od said: ${out//$'\n'/ }): whether Secure Boot is on can't be told"
    done
    (( ${#b[@]} == 5 )) || die "can't read $1: ${#b[@]} bytes, not four of attributes and one of value, so whether Secure Boot is on can't be told"
    case ${b[4]} in
        1) return 0 ;;
        0) return 1 ;;
        *) die "$1's value is ${b[4]}, not 0 or 1: whether Secure Boot is on can't be told" ;;
    esac
}

step() { echo "== $(date +%T) $*"; }
plain_host() { [[ $1 =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]]; }

# still_mounted DEV...: the mount points, in any process's mount namespace,
# of the block devices DEV (by MAJ:MIN in /proc/*/mountinfo).
still_mounted() {
    local d mm
    for d in "$@"; do
        [[ -b $d ]] || continue
        mm=$(lsblk -dnro MAJ:MIN "$d" 2>/dev/null | tr -d ' ')
        [[ -n $mm ]] || continue
        cat /proc/[0-9]*/mountinfo 2>/dev/null | awk -v m="$mm" '$3 == m { print $5 }'
    done | sort -u
}

# stale_entries LABEL PARTUUID...: from efibootmgr -v on stdin,
# "NUM<tab>LABEL" for each Boot#### labelled exactly LABEL or naming one of
# the PARTUUIDs (any case).  (kaos-bootstrap.sh's.)
stale_entries() {
    local want=$1
    shift
    awk -v want="$want" -v uu="$(printf '%s ' "$@" | tr 'A-F' 'a-f')" '
        BEGIN { n = split(uu, u, " ") }
        /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]/ {
            num = substr($1, 5, 4); line = $0
            sub(/^Boot[0-9A-Fa-f]+\*? ?/, "", line)
            t = index(line, "\t"); lbl = t ? substr(line, 1, t - 1) : line
            del = (lbl == want || index(line, want " HD(") == 1)
            low = tolower(line)
            for (i = 1; i <= n; i++) if (index(low, u[i])) del = 1
            if (del) printf "%s\t%s\n", num, lbl
        }'
}

# gpt_line DUMP N: partition N's line of sfdisk --dump's output DUMP.
gpt_line() { grep -E "^[^ ]*[^0-9]$2 : " <<<"$1" || true; }
# gpt_field LINE KEY: KEY's value (type, uuid, name, start, size) in LINE.
gpt_field() { sed -nE "s/.*[ ,]$2=\"?([^\",]*)\"?.*/\\1/p" <<<"$1" | head -1 | tr -d ' '; }

# repart_dir: upstream's repart.raw.d, beside this script or in the checkout.
repart_dir() {
    local d
    for d in "$HERE/repart.raw.d" "$HERE/../gnomeos/repart.raw.d"; do
        [[ -f $d/10-efi.conf && -f $d/20-usr-verity-A.conf && -f $d/21-usr-A.conf ]] && { echo "$d"; return 0; }
    done
    die "no repart.raw.d (10-efi, 20-usr-verity-A, 21-usr-A) beside $0 or in ../gnomeos"
}

# ======================================================================================
# Stage 2: on the installed system
# ======================================================================================
# tokens_json DEV: the LUKS2 header's tokens and keyslots, as JSON.
tokens_json() { cryptsetup luksDump --dump-json-metadata "$1"; }
# luks_facts DEV: "TPM2 PCRLOCK RECOVERY BARE": systemd-tpm2 tokens, how many
# of them have tpm2_pcrlock true, systemd-recovery tokens, keyslots no token
# names (passwords).
luks_facts() {
    tokens_json "$1" | python3 -I -c '
import json, sys
m = json.load(sys.stdin)
toks = list(m.get("tokens", {}).values())
tpm = [t for t in toks if t.get("type") == "systemd-tpm2"]
lock = [t for t in tpm if t.get("tpm2_pcrlock") is True]
rec = [t for t in toks if t.get("type") == "systemd-recovery"]
used = {str(k) for t in toks for k in t.get("keyslots", [])}
bare = [k for k in m.get("keyslots", {}) if k not in used]
print(len(tpm), len(lock), len(rec), len(bare))'
}
# opens DEV KEYFILE: the key file's bytes open a keyslot (no token tried).
opens() { cryptsetup open --test-passphrase --disable-external-tokens --key-file "$2" "$1" >/dev/null 2>&1; }
# stage2_exit: shreds $W's files and removes it, unless KEEP_W says it holds the
# only copy of a new recovery key (then it stays: a tmpfs, 700, gone at reboot).
stage2_exit() {
    local f
    if [[ -n ${KEEP_W:-} ]]; then
        echo "gnomeos-bootstrap: $W is KEPT: it holds the only copy of the new recovery key (recovery, or the key line of rk.out). Copy it into KEYS_DIR/disk-passphrase (printf '%s', 600) before a reboot, then shred -u $W/*" >&2
        return 0
    fi
    for f in "$W"/*; do [[ -f $f ]] && shred -u "$f" 2>/dev/null; done
    rm -rf "$W"
}

stage2() {
    [[ $# -eq 2 ]] || die "$USAGE"
    local KEYS=$1 HOST=$2 LOG=/var/log/bko-gnomeos-stage2.log
    W=/run/bko-gnomeos-stage2    # global: the EXIT trap shreds what is in it
    local f ID="" IMAGE_VERSION="" VERSION_ID="" rootsrc dev="" esp n
    plain_host "$HOST" || die "HOSTNAME \"$HOST\" isn't a plain host name"
    [[ $KEYS == /* ]] || die "KEYS_DIR takes an absolute path"
    [[ $EUID -eq 0 ]] || die "run it as root"
    for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
        [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
    done
    # shellcheck disable=SC1091
    . /usr/lib/os-release
    [[ $ID == org.gnome.os && $VERSION_ID == 51 ]] || die "this isn't GNOME OS 51 (ID=$ID VERSION_ID=$VERSION_ID)"
    [[ $(findmnt -no FSTYPE /) == btrfs ]] || die "/ isn't btrfs"
    exec > >(tee -a "$LOG") 2>&1
    step "stage 2 on $(hostname) (GNOME OS $IMAGE_VERSION), $(date -u +%FT%TZ)"
    umask 077
    # A run that died while $W held the only copy of a new recovery key kept
    # it (stage2_exit): never deleted here.
    [[ ! -s $W/rk.out && ! -s $W/recovery ]] ||
        die "$W is kept from a failed run and may hold the only copy of the recovery key (recovery, or rk.out's key line): put it in $KEYS/disk-passphrase (printf '%s', 600) if it opens the root, then shred -u $W/* and run stage 2 again"
    if [[ -e $W ]]; then
        for f in "$W"/*; do [[ -f $f ]] && shred -u "$f"; done
        rm -rf "$W"
    fi
    mkdir -m 700 "$W"
    KEEP_W=""    # global: set while $W holds the only copy of a new recovery key
    trap stage2_exit EXIT

    step "root's key, the host key, sshd, the update timer, the host name"
    install -d -m 700 /root/.ssh
    if ! cmp -s "$KEYS/authorized_keys" /root/.ssh/authorized_keys; then
        install -m 600 "$KEYS/authorized_keys" /root/.ssh/authorized_keys
        echo "root's authorized_keys written from $KEYS"
    fi
    if ! cmp -s "$KEYS/ssh_host_ed25519_key" /etc/ssh/ssh_host_ed25519_key ||
        ! cmp -s "$KEYS/ssh_host_ed25519_key.pub" /etc/ssh/ssh_host_ed25519_key.pub; then
        install -m 600 "$KEYS/ssh_host_ed25519_key" /etc/ssh/ssh_host_ed25519_key
        install -m 644 "$KEYS/ssh_host_ed25519_key.pub" /etc/ssh/ssh_host_ed25519_key.pub
        systemctl reload-or-restart sshd.service
        echo "the fixed host key installed, sshd reloaded"
    fi
    systemctl enable sshd.service 2>&1
    systemctl mask systemd-sysupdate-update.timer 2>&1
    hostnamectl set-hostname "$HOST"
    [[ $(systemctl is-enabled sshd.service) == enabled ]] || die "sshd.service isn't enabled"
    [[ $(systemctl is-enabled systemd-sysupdate-update.timer) == masked ]] || die "systemd-sysupdate-update.timer isn't masked"

    step "the user tester"
    if id tester >/dev/null 2>&1; then
        echo "tester is there already ($(id tester))"
    else
        local groups=() pw sh=/bin/sh
        getent group wheel >/dev/null && groups=(-G wheel)
        # A shell /etc/shells lists (51.1's: /bin/sh, /bin/bash, /usr/bin/fish):
        # AccountsService counts no user whose shell it doesn't list.
        grep -qx /bin/bash /etc/shells && sh=/bin/bash
        useradd -m "${groups[@]}" -s "$sh" -c tester tester
        pw=$(head -c 64 /dev/urandom | base64 -w0 | tr -dc 'A-Za-z0-9' | head -c 20)
        [[ ${#pw} -eq 20 ]] || die "no random password came out"
        printf 'tester:%s\n' "$pw" | chpasswd
        printf '%s\n' "$pw" >/root/tester-password
        chmod 600 /root/tester-password
        echo "tester made ($(id tester)), its password in /root/tester-password"
    fi
    # gdm runs gnome-initial-setup instead of its greeter while AccountsService's
    # ListCachedUsers is empty (seen on 51.1: a user useradd made isn't cached
    # until it logs in), so tester is cached by AccountsService's own call.
    busctl call org.freedesktop.Accounts /org/freedesktop/Accounts org.freedesktop.Accounts CacheUser s tester >/dev/null ||
        die "AccountsService's CacheUser tester failed"
    local cached
    cached=$(busctl call org.freedesktop.Accounts /org/freedesktop/Accounts org.freedesktop.Accounts ListCachedUsers)
    [[ $cached =~ ^ao\ [1-9] ]] || die "AccountsService lists no user after CacheUser ($cached): gdm would run gnome-initial-setup"
    echo "AccountsService: $cached"
    # Its first login shows no first-login setup either.
    local home
    home=$(getent passwd tester | cut -d: -f6)
    if [[ -d $home && ! -e $home/.config/gnome-initial-setup-done ]]; then
        install -d -o tester -g tester -m 700 "$home/.config"
        printf 'yes' >"$home/.config/gnome-initial-setup-done"
        chown tester:tester "$home/.config/gnome-initial-setup-done"
    fi

    # The stage-1 credentials: gone from the ESP (gpt-auto's /boot automount).
    step "the stage-1 credentials off the ESP"
    esp=/boot/loader/credentials
    ls /boot/ >/dev/null 2>&1 || true
    [[ -d /boot/EFI/org.gnome.os ]] || die "the ESP isn't at /boot (no /boot/EFI/org.gnome.os)"
    for n in $CREDS; do
        if [[ -e $esp/$n.cred ]]; then rm -f "$esp/$n.cred"; echo "deleted $esp/$n.cred"; fi
    done
    sync -f /boot/EFI 2>/dev/null || sync
    ls -la "$esp" 2>/dev/null || true

    rootsrc=$(findmnt -no SOURCE /)
    rootsrc=${rootsrc%%\[*}
    if [[ $(lsblk -dno TYPE "$rootsrc" 2>/dev/null) == crypt ]]; then
        dev=$(cryptsetup status "$rootsrc" | sed -n 's/^ *device: *//p')
        [[ -b $dev && $(blkid -p -o value -s TYPE "$dev") == crypto_LUKS ]] || die "the root's LUKS partition ($dev) isn't LUKS"
        [[ $(lsblk -dno PARTLABEL "$dev") == root ]] || die "the root's LUKS partition $dev isn't GPT name root"
    fi
    if [[ -z $dev ]]; then
        echo "NOTE the root is not encrypted (no TPM2 at the first boot: disable-encryption.service): no recovery key, no TPM2 token"
        step "done"
        echo BKO-GNOMEOS-STAGE2-OK
        return 0
    fi

    local lit=$W/literal rk=$W/recovery out=$KEYS/disk-passphrase facts
    printf '%s' "$LITERAL_KEY" >"$lit"
    step "the recovery key ($dev)"
    echo "tokens before: $(tokens_json "$dev" | python3 -I -c 'import json,sys; print(" ".join(sorted(t["type"] for t in json.load(sys.stdin)["tokens"].values())))')"
    if opens "$dev" "$lit"; then
        # The key goes to $rk (this tmpfs, 600), never to the screen: cryptenroll
        # prints it on stdout, its notes on stderr.  From here until the drive
        # has it, a failure keeps $W (stage2_exit) instead of shredding it.
        KEEP_W=1
        systemd-cryptenroll --unlock-key-file="$lit" --recovery-key --wipe-slot=password "$dev" >"$W/rk.out" 2>"$W/rk.err" ||
            die "systemd-cryptenroll --recovery-key failed: $(grep -vE '[cbdefghijklnrtuv]{8}(-[cbdefghijklnrtuv]{8}){7}' "$W/rk.err" | tr '\n' ' ')"
        cat "$W/rk.out" "$W/rk.err" | grep -Eo '[cbdefghijklnrtuv]{8}(-[cbdefghijklnrtuv]{8}){7}' | head -1 | tr -d '\n' >"$rk"
        echo "systemd-cryptenroll: $(sed -E 's/[cbdefghijklnrtuv]{8}(-[cbdefghijklnrtuv]{8}){7}/<KEY>/g' "$W/rk.err" | tr '\n' ' ' | cut -c1-300)"
        [[ $(wc -c <"$rk") -eq 71 ]] || die "no recovery key found in systemd-cryptenroll's output, and the literal password slot may be gone: its output is kept in $W/rk.out and rk.err (not logged)"
        # On the drive at once: until then this tmpfs holds the only copy.
        if [[ -e $out ]]; then
            mv "$out" "$out.before-gnomeos-$(date -u +%Y%m%dT%H%M%SZ)"
            echo "the drive's earlier disk-passphrase kept as $(basename "$out").before-gnomeos-*"
        fi
        install -m 600 "$rk" "$out.new" && mv "$out.new" "$out" && sync -f "$out" ||
            die "could not write $out: the recovery key is only in $rk (kept)"
        echo "the recovery key written to $out (71 bytes, no newline, sha256 $(sha256sum <"$out" | cut -c1-12))"
    elif [[ -s $out ]] && opens "$dev" "$out"; then
        echo "the literal password opens nothing; $out opens the root: the recovery key was enrolled before"
        cp "$out" "$rk"
    else
        die "neither the literal password nor $out opens $dev (if the TPM2 token still does, systemd-cryptenroll --unlock-tpm2-device=auto --recovery-key --wipe-slot=recovery $dev makes a new key; put it in $out by hand, printf '%s', 600)"
    fi
    opens "$dev" "$out" || die "$out does not open $dev"
    KEEP_W=""
    echo "$out opens $dev"
    if opens "$dev" "$lit"; then die "the literal password still opens $dev"; fi
    echo "the literal password no longer opens $dev"

    step "TPM2: pcrlock and the token (GNOME's three commands)"
    facts=$(luks_facts "$dev")
    echo "tpm2 tokens, with pcrlock, recovery tokens, bare keyslots: $facts"
    read -r ntpm nlock _ _ <<<"$facts"
    if [[ $ntpm -eq 1 && $nlock -eq 1 ]]; then
        echo "the TPM2 token has pcrlock already; nothing re-enrolled"
    else
        /usr/lib/systemd/systemd-pcrlock is-supported || echo "systemd-pcrlock is-supported: $?"
        /usr/lib/systemd/systemd-pcrlock remove-policy || echo "remove-policy: $? (none there)"
        /usr/lib/systemd/systemd-pcrlock make-policy --location=770 --pcr="$PCRS" || die "systemd-pcrlock make-policy failed"
        systemd-cryptenroll --unlock-key-file="$rk" --wipe-slot=tpm2 --tpm2-device=auto --tpm2-pcrs="" "$dev" ||
            die "systemd-cryptenroll --wipe-slot=tpm2 --tpm2-device=auto failed"
    fi
    facts=$(luks_facts "$dev")
    read -r ntpm nlock nrec nbare <<<"$facts"
    echo "after: tpm2 tokens $ntpm, with pcrlock $nlock, recovery tokens $nrec, bare keyslots $nbare"
    [[ $ntpm -eq 1 && $nlock -eq 1 ]] || die "not one systemd-tpm2 token with pcrlock"
    [[ $nrec -eq 1 && $nbare -eq 0 ]] || die "not one systemd-recovery token and no password keyslot"
    /usr/lib/systemd/systemd-pcrlock predict 2>&1 | tail -n 25 || true
    step "done"
    echo BKO-GNOMEOS-STAGE2-OK
}

# ======================================================================================
# Stage 1: on the stick
# ======================================================================================
stage1() {
    [[ $# -eq 4 ]] || die "$USAGE"
    SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
    [[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
    plain_host "$HOST" || die "HOSTNAME \"$HOST\" isn't a plain host name"
    [[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
    [[ $EUID -eq 0 ]] || die "run it as root"
    [[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
    ! secure_boot_on "$SECUREBOOT" || die "Secure Boot is on: GNOME's shim isn't signed by Microsoft, and the first boot's credentials need it off (turn it off in the firmware)"
    [[ -s $ISO ]] || die "no $ISO"
    local f
    for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
        [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
    done
    ssh-keygen -l -f "$KEYS/ssh_host_ed25519_key.pub" >/dev/null 2>&1 || die "$KEYS/ssh_host_ed25519_key.pub isn't an SSH public key"
    for f in lsblk findmnt blkid blockdev wipefs udevadm sha256sum chroot losetup sfdisk efibootmgr iconv base64 cmp modprobe; do
        command -v $f >/dev/null || die "this system has no $f"
    done
    DEFS=$(repart_dir)
    LOG=/var/log/bko-gnomeos-bootstrap.log
    exec > >(tee -a "$LOG") 2>&1
    step "stage 1 on $(hostname): GNOME OS $ISO_VERSION onto the disk with serial $SERIAL, host name $HOST"

    step "checking $(basename "$ISO")"
    local sum
    sum=$(sha256sum "$ISO" | awk '{ print $1 }')
    [[ $sum == "$ISO_SHA256" ]] || die "$ISO's sha256 is $sum, not $ISO_SHA256 ($ISO_NAME)"
    local isodump
    isodump=$(sfdisk --dump "$ISO") || die "sfdisk can't read $ISO's GPT"
    local iso_v iso_u
    iso_v=$(gpt_line "$isodump" 2) iso_u=$(gpt_line "$isodump" 3)
    [[ $(gpt_field "$iso_v" name) == "gnomeos_usr_v_$ISO_VERSION" && $(gpt_field "$iso_u" name) == "gnomeos_usr_$ISO_VERSION" ]] ||
        die "$ISO's partitions 2 and 3 aren't gnomeos_usr_v_$ISO_VERSION and gnomeos_usr_$ISO_VERSION"

    # The disk, by serial and nothing else: not USB, nor the one holding the ISO
    # or the keys (the drive), nor the stick's.
    holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
    local disks
    disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
    [[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
    DISK=$disks
    [[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
    local p src
    for p in "$ISO" "$KEYS"; do
        [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
    done
    if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
        [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
    fi
    if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
    if awk 'NR > 1 { print $1 }' /proc/swaps | while read -r s; do holder "$s"; done | grep -qxF "$DISK"; then
        die "swap is on $DISK"
    fi
    local bytes
    bytes=$(blockdev --getsize64 "$DISK")
    ((bytes >= MIN_GIB * 1024 * 1024 * 1024)) || die "$DISK is under $MIN_GIB GiB"
    part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }

    # --- The ISO's /usr, chrooted into ----------------------------------------------
    W=/run/bko-gnomeos
    L=""
    [[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
    trap cleanup1 EXIT
    mkdir -m 700 "$W"
    mount -t tmpfs -o size=256M,mode=0700 bko-gnomeos "$W"
    mount --make-private "$W"
    grep -qw erofs /proc/filesystems || modprobe erofs || die "this kernel can't mount erofs"
    L=$(losetup -f --show -r -P "$ISO") || die "losetup of $ISO failed"
    udevadm settle
    [[ -b ${L}p3 ]] || die "no ${L}p3 (the ISO's usr)"
    # The chroot's / is a mount of its own: repart --image detaches a mount
    # namespace (MS_SLAVE|MS_REC on /), which a plain directory refuses (EINVAL).
    R=$W/root
    mkdir -p "$R" "$W/esp"
    mount -t tmpfs -o size=64M,mode=0755 bko-gnomeos-root "$R"
    mkdir -p "$R"/{usr,dev,proc,sys,run,tmp,etc,var/tmp}
    mount -t erofs -o ro "${L}p3" "$R/usr"
    for f in bin sbin lib lib64; do [[ -e $R/usr/$f ]] && ln -s "usr/$f" "$R/$f"; done
    cp -a "$R/usr/share/factory/etc/." "$R/etc/"
    printf 'root:x:0:0:root:/root:/bin/sh\n' >"$R/etc/passwd"
    printf 'root:x:0:\n' >"$R/etc/group"
    mount --bind /dev "$R/dev"
    mount --make-rslave "$R/dev"
    mount -t proc proc "$R/proc"
    mount -t sysfs sysfs "$R/sys"
    mount -t tmpfs -o mode=0755 tmpfs "$R/run"
    mount -t tmpfs tmpfs "$R/tmp"
    mkdir -m 700 "$R/run/bko" "$R/run/bko/in" "$R/run/bko/out"
    : >"$R/run/bko/gnome_os.iso"
    mount --bind "$ISO" "$R/run/bko/gnome_os.iso"
    mount -o remount,bind,ro "$R/run/bko/gnome_os.iso"
    cp -r "$DEFS" "$R/run/bko/repart.raw.d"
    local iv
    iv=$(sed -n 's/^IMAGE_VERSION="\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$R/usr/lib/os-release")
    [[ $iv == "$ISO_VERSION" ]] || die "the ISO's /usr says IMAGE_VERSION $iv, not $ISO_VERSION"
    echo "the ISO's /usr: GNOME OS $iv, $(chroot "$R" /usr/bin/systemd-repart --version | head -1)"

    # --- Erase ---------------------------------------------------------------------
    local old_partuuids sectors m n
    old_partuuids=$(lsblk -rno PARTUUID "$DISK" 2>/dev/null | tr 'A-F' 'a-f' | grep -E '^[0-9a-f-]+$' | sort -u | paste -sd ' ' - || true)
    step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
    lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL "$DISK"
    ERASED=1
    for m in $(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 == "crypt" { print $1 }'); do cryptsetup close "$m"; done
    for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
    lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
    sectors=$(blockdev --getsz "$DISK")
    dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
    dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
    blockdev --rereadpt "$DISK" 2>/dev/null || true
    udevadm settle

    # --- Upstream's raw pre-install ------------------------------------------------------
    step "systemd-repart --image=$(basename "$ISO") --definitions=repart.raw.d --empty=force $DISK (GNOME OS's own)"
    chroot "$R" /usr/bin/systemd-repart --dry-run=no --image=/run/bko/gnome_os.iso \
        --definitions=/run/bko/repart.raw.d --empty=force "$DISK" ||
        die "systemd-repart failed"
    blockdev --rereadpt "$DISK" 2>/dev/null || true
    udevadm settle
    local dump l1 l2 l3
    dump=$(sfdisk --dump "$DISK")
    echo "$dump"
    l1=$(gpt_line "$dump" 1) l2=$(gpt_line "$dump" 2) l3=$(gpt_line "$dump" 3)
    [[ -n $l1 && -n $l2 && -n $l3 && -z $(gpt_line "$dump" 4) ]] || die "$DISK hasn't exactly partitions 1-3"
    [[ $(gpt_field "$l1" type) == "$GUID_ESP" ]] || die "partition 1 isn't an ESP"
    [[ $(gpt_field "$l2" type) == "$GUID_USR_VERITY" && $(gpt_field "$l2" name) == "gnomeos_usr_v_$ISO_VERSION" ]] ||
        die "partition 2 isn't usr-verity gnomeos_usr_v_$ISO_VERSION"
    [[ $(gpt_field "$l3" type) == "$GUID_USR" && $(gpt_field "$l3" name) == "gnomeos_usr_$ISO_VERSION" ]] ||
        die "partition 3 isn't usr gnomeos_usr_$ISO_VERSION"
    [[ $(gpt_field "$l2" uuid) == "$(gpt_field "$iso_v" uuid)" && $(gpt_field "$l3" uuid) == "$(gpt_field "$iso_u" uuid)" ]] ||
        die "partitions 2 and 3 haven't the ISO's PARTUUIDs (usrhash= would find nothing)"
    local i ib
    for i in 2 3; do
        ib=$(($(gpt_field "$(gpt_line "$isodump" $i)" size) * 512))
        cmp -n "$ib" "${L}p$i" "$(part $i)" || die "partition $i's first $ib bytes aren't the ISO's partition $i"
    done
    echo "p2 and p3: the ISO's usr-verity and usr, byte for byte, with their PARTUUIDs"

    # --- The first boot's credentials -----------------------------------------------
    local ESP uki
    ESP=$(part 1)
    mount -t vfat "$ESP" "$W/esp"
    for f in EFI/org.gnome.os/shimx64.efi EFI/org.gnome.os/BOOTX64.CSV EFI/BOOT/BOOTX64.EFI EFI/BOOT/fbx64.efi EFI/systemd/systemd-bootx64.efi; do
        [[ -s $W/esp/$f ]] || die "the ESP has no $f"
    done
    uki=$(cd "$W/esp" && ls EFI/Linux/gnomeos_"$ISO_VERSION"*.efi 2>/dev/null | head -1)
    [[ -n $uki ]] || die "the ESP has no EFI/Linux/gnomeos_$ISO_VERSION*.efi"
    step "credentials for the first boot: $W/esp/loader/credentials"
    local hk hp
    hk=$(base64 -w0 <"$KEYS/ssh_host_ed25519_key") hp=$(base64 -w0 <"$KEYS/ssh_host_ed25519_key.pub")
    (
        umask 077
        cat "$KEYS/authorized_keys" >"$R/run/bko/in/ssh.authorized_keys.root"
        printf '%s' "$HOST" >"$R/run/bko/in/system.hostname"
        printf '[Unit]\nWants=sshd.service\n' >"$R/run/bko/in/systemd.unit-dropin.multi-user.target"
        printf '[Unit]\n# gnomeos-bootstrap.sh: no update from the CDN at the first boot\nConditionPathExists=/run/bko-gnomeos-updates-allowed\n' \
            >"$R/run/bko/in/systemd.unit-dropin.systemd-sysupdate-update.service"
        printf 'f~ /etc/ssh/ssh_host_ed25519_key 0600 root root - %s\nf~ /etc/ssh/ssh_host_ed25519_key.pub 0644 root root - %s\nL /etc/systemd/system/multi-user.target.wants/sshd.service - - - - /usr/lib/systemd/system/sshd.service\nL /etc/systemd/system/systemd-sysupdate-update.timer - - - - /dev/null\n' \
            "$hk" "$hp" >"$R/run/bko/in/tmpfiles.extra"
    )
    unset hk
    mkdir -p "$W/esp/loader/credentials"
    for n in $CREDS; do
        chroot "$R" /usr/bin/systemd-creds encrypt --with-key=null --name="$n" "/run/bko/in/$n" "/run/bko/out/$n.cred" 2>&1 |
            grep -v '^$' || true
        [[ -s $R/run/bko/out/$n.cred ]] || die "systemd-creds made no $n.cred"
        cp "$R/run/bko/out/$n.cred" "$W/esp/loader/credentials/$n.cred"
    done
    for f in "$R"/run/bko/in/* "$R"/run/bko/out/*; do shred -u "$f"; done
    ls -l "$W/esp/loader/credentials"
    sync -f "$W/esp/EFI"
    local label
    label=$(iconv -f UTF-16 -t UTF-8 <"$W/esp/EFI/org.gnome.os/BOOTX64.CSV" | tr -d '\r' | head -1 | cut -d, -f2)
    [[ $label == org.gnome.os ]] || die "BOOTX64.CSV's label is \"$label\", not org.gnome.os"
    umount "$W/esp"

    # --- The NVRAM entry shim's fallback would make ------------------------------------
    step "NVRAM: \"$label\" for $SHIM on $ESP, first in BootOrder"
    local nvram partuuid
    partuuid=$(blkid -p -s PART_ENTRY_UUID -o value "$ESP" | tr 'A-F' 'a-f')
    nvram=$(efibootmgr -v) || die "efibootmgr -v failed"
    # shellcheck disable=SC2086  # old_partuuids' words
    while IFS=$'\t' read -r n l; do
        echo "deleting Boot$n ($l)"
        efibootmgr -q -b "$n" -B || die "can't delete Boot$n"
    done < <(stale_entries "$label" $old_partuuids <<<"$nvram")
    efibootmgr --create --disk "$DISK" --part 1 --label "$label" --loader "$SHIM" >/dev/null || die "efibootmgr --create failed"
    nvram=$(efibootmgr -v)
    grep -E "^Boot[0-9A-F]{4}\*? $label\b" <<<"$nvram" | grep -qi "$partuuid" ||
        die "efibootmgr made no entry \"$label\" on $ESP ($partuuid)"
    efibootmgr | grep -E '^(BootOrder|Boot[0-9A-F]{4})' || true

    teardown1
    [[ -z $(still_mounted "$ESP" "$(part 2)" "$(part 3)") ]] || die "a partition of $DISK is still mounted"
    step "done: reboot into the disk; its first boot makes slot B and the root (LUKS2 + TPM2 with a TPM2), then SSH as root, the fixed host key, $HOST.local; then stage 2 there"
    echo BKO-GNOMEOS-STAGE1-OK
}

teardown1() {
    [[ -n ${W:-} ]] || return 0
    if findmnt -rn "$W" >/dev/null; then
        umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
    fi
    if [[ -n ${L:-} ]]; then losetup -d "$L" 2>/dev/null || true; L=""; fi
    rmdir "$W" 2>/dev/null || true
}
cleanup1() {
    set +e
    [[ -n ${R:-} ]] && for f in "$R"/run/bko/in/* "$R"/run/bko/out/*; do [[ -f $f ]] && shred -u "$f"; done 2>/dev/null
    teardown1
}

if [[ ${1:-} == --stage2 ]]; then
    shift
    stage2 "$@"
else
    stage1 "$@"
fi
