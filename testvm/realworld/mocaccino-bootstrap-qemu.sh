#!/usr/bin/env bash
# Rehearse mocaccino-bootstrap.sh end to end in QEMU: the rescue stick
# installs MocaccinoOS v26.12 (KDE) onto a blank NVMe disk the way its
# Calamares does "Erase disk" with "Encrypt system", from the ISO on a fake
# mybig512; then that disk boots GRUB by the NVRAM entry grub-install made,
# the passphrase typed at GRUB's prompt and at the initramfs's; then
# BackShot1's bs1-adopt, which can only record this install as attended
# (family A, for GRUB opening /boot inside LUKS: bs1-luks's reason is
# grub_luks_reason's; docs/design/mocaccino.md).  On a KVM host,
# through QEMU's user network (the install needs no network):
#
#   mocaccino-bootstrap-qemu.sh TEST_IMG ISO [TOOLS_DIR] WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (copied, never
# written); ISO MocaccinoOS-KDE-0.20261201.iso (its sha256 is checked by
# mocaccino-bootstrap.sh).  TOOLS_DIR (bko-holt and rustic-bko, x86_64)
# adds the restore round below; without it (the old form, TEST_IMG ISO
# WORK_DIR [PORT]) the three boots are all.  It is TOOLS_DIR when a fifth
# argument follows, or when a fourth does that isn't a port number.
# Everything is written in WORK_DIR: the stick's
# copy (with a fresh key added by stick/add-ssh-key.sh), a 40 GiB NVMe disk
# (serial BKOMOCTEST), a fake mybig512 (USB, GPT, one 12 GiB XFS partition
# labelled mybig512, as the A100's), OVMF's variables, keys, console
# logs.  The drive is staged over SSH as mybig512 is: the ISO and the script
# in backshot1/mocaccino/, the keys in backshot1/keys/ with a fresh
# disk-passphrase (24 lower-case letters and digits, which QEMU's sendkey
# names as themselves; no final newline, as BackShot1 keeps it).  The
# firmware is OVMF's Secure Boot build with an empty store, so Secure Boot is
# off but supported, as on the A100.  8 GiB of RAM, as the A100 has.
# Three boots:
#
#   rescue     the stick, the blank disk and the drive: mocaccino-bootstrap.sh;
#              then the teardown: nothing of the disk or /run/bko-mocaccino
#              still mounted, in any process's mount namespace, no LUKS
#              mapping left open, no loop device left on the ISO or its
#              squashfs, an NVRAM entry for \EFI\Mocaccino_Linux\grubx64.efi,
#              and the drive unmounts
#   mocaccino  the disk and the drive, from NVRAM.  GRUB's prompt is on
#              OVMF's console, which QEMU's serial carries: console-boot.py
#              types the passphrase there.  Once GRUB says a key slot
#              opened, the passphrase is typed blind on the keyboard too
#              (omarchy/type-luks-passphrase.py: dracut's crypt module asks
#              behind Plymouth's splash, if it asks), until root's SSH
#              answers with the fixed host key.  Then the boot finished with
#              no failed unit, the firmware booted
#              \EFI\Mocaccino_Linux\grubx64.efi, and the installer's layout:
#              / ext4 on /dev/mapper/luks-<UUID> (LUKS1, GPT name root, two
#              key slots: the passphrase and /crypto_keyfile.bin), the ESP
#              vfat at /boot/efi, /tmp a tmpfs, /swapfile the swap; fstab's
#              and crypttab's lines; dracutlukscfg's file; GRUB's command
#              line with rd.luks.uuid=, GRUB_ENABLE_CRYPTODISK=y,
#              GRUB_DISTRIBUTOR 'Mocaccino Linux'; EFI/Mocaccino_Linux's GRUB
#              and EFI/boot/bootx64.efi the same; no installer left; the user
#              tester; sshd and avahi enabled.  Whether the initramfs asked
#              too is written down (mocaccino-facts.txt), not checked, and
#              the root container's key slots (luks-source.txt: luksDump,
#              the slot the passphrase and the key file each open).  Then
#              BackShot1's scripts staged on the drive as `backshot1 stage`
#              does (bs1.conf: moctest, BKOMOCTEST, mybig512); bs1-adopt
#              (sshd -T lets root in by key; the record family A, dracut, GRUB's reason;
#              crypttab as the installer left it); bs1-adopt again (nothing
#              changed); the passphrase in neither log
#   mocaccino-nodrive  the disk alone, typed as above: it answers, and
#              bs1-verify --unlock says UNLOCK=attended; the passphrase in
#              no file of /etc, /root, /var/log or /boot
#
# No drive boot: with family A the drive unlocks nothing (backshot1's cycle
# refuses an attended run; the restore is done by hand, as Manjaro's GRUB
# cryptodisk was).  Keys typed after the volume opened land in SDDM's
# password field (a failed login for tester, logged without the text).
#
# With TOOLS_DIR, the restore round, MocaccinoOS's own bko-holt restore
# (docs/design/mocaccino.md, "What HoltTest and the judge comparison must
# show"), attended as the real one will be:
#
#   bs1        bs1-qemu.py --luks-typed --luks-monitor --luks-grub on the
#              installed disk (GUEST_DIR WORK_DIR/bs1-guest: the disk, the
#              client key, this NVRAM, console-passphrase, vm-run-options
#              --uefi --no-secure-boot; its WORK_DIR DISK_DIR/bs1; its port
#              BS1_PORT, default 3096): the source boots, GRUB answered on
#              the console and the keyboard typing after GRUB's "Slot N
#              opened"; bs1-adopt (family A), the preflight (UNLOCK=attended),
#              bs1-backup, the rescue's bs1-restore onto the same disk (bko-holt
#              load, the passphrase its --key-file), the restored boot typed
#              the same way, bs1-verify.  It must pass, with the record family
#              A and UNLOCK=attended.  Its --source-probe (SOURCE_PROBE) reads
#              the source before the preflight and after bs1-backup.  Then:
#              the dump's boot.initramfs.dracut_key.opens true for the root's
#              LUKS UUID and boot.packages filled (luet ran on its copy);
#              /var/luet/db/luet.db's sha256 and mtime the same before and
#              after (bko-holt's dump and bs1-common's package list each run
#              luet on a copy), and no /run/bko-holt/luet-db.* or
#              /run/bs1-luet.* left; bs1-backup's packages.txt listed by
#              luet; the restored system's luet.db the source's, after
#              bs1-verify's package list; the plan without
#              problems, its boot stage in order: the key file's luksAddKey,
#              MOCACCINO_DRACUT (mocaccino-dracut --rebuild-all, /etc/crypttab
#              /crypto_keyfile.bin), grub-install --bootloader-id=Mocaccino_Linux,
#              the fallback's cp, grub-mkconfig, efibootmgr's Mocaccino_Linux,
#              no --force; GRUB asked on the restored boot's console;
#              bs1-verify's files compared, 0 unexpected
#   restored-check  the restored disk and bs1's drive, from the NVRAM the
#              run left (bs1-qemu.py's firmware: OVMF without Secure Boot),
#              GRUB answered on the console and nothing typed on the
#              keyboard: if root's SSH doesn't answer within 420 s of GRUB's
#              "Slot N opened", the screen is dumped and the keyboard types,
#              and whether the initramfs asked is written down (not checked),
#              and the key slots as for the source (luks-restored.txt).
#              Then: / on luks-<the source's UUID>, LUKS1, two key slots,
#              the passphrase and /crypto_keyfile.bin each open it; /boot's
#              initramfs-* the source's names, each remade (newer), with
#              dracut's crypt module, no systemd, etc/crypttab and
#              crypto_keyfile.bin; /boot/Initrd and bzImage the source's
#              links; /etc/dracut.conf.d without zz-bko-holt-keep.conf, its
#              mtime the source's; the passphrase in no file of /etc,
#              /root, /var/log or /boot, nor in bs1-qemu.py's logs
#
# bko-holt in TOOLS_DIR must be os/mocaccino's (it is refused unless its
# MOCACCINO_DRACUT step, "mocaccino-dracut --rebuild-all", is in it).  On an
# amd64 farm host, from the branch's copy in ~/backotter-work/mocaccino-wt
# (rsynced there, never sync-hosts), with rustup's Rust 1.94.1 and its
# x86_64-unknown-linux-gnu target, as holt-bin's are built (static,
# +crt-static: build-holt.sh linux):
#
#   mkdir -p /mnt/bko-ram/mocaccino-wt/holt-build /bkoscratch/mocaccino-wt/tools
#   cd /mnt/bko-ram && WEAR_TAG=mocaccino:build-holt ~/backotter-work/cmp-run.sh --reserve 3 4 \
#     env TMPDIR=/mnt/bko-ram/mocaccino-wt/holt-build HOLT_SRC=$HOME/backotter-work/mocaccino-wt/holt \
#     HOLT_OUT=/bkoscratch/mocaccino-wt/tools HOLT_LOGS=/bkoscratch/mocaccino-wt/build-holt \
#     $HOME/backotter-work/mocaccino-wt/testvm/holttest1d/build-holt.sh linux
#   rm -rf /mnt/bko-ram/mocaccino-wt/holt-build
#   cp ~/backotter-work/bko-bin/linux/rustic-bko /bkoscratch/mocaccino-wt/tools/
#
# DISK_DIR=DIR (the run's own) puts the NVMe disk's image in DIR instead: a
# cool disk, as cmp-run.sh's "!" does, where a small host's RAM disk can't
# hold the install.  The restore round needs it (it refuses to start
# without): bs1-qemu.py's WORK_DIR is DISK_DIR/bs1.  ADD_SSH_KEY=FILE is
# stick/add-ssh-key.sh, where it isn't ../../stick's.  PORT (default 2996,
# which no other bootstrap rehearsal takes) must be free on 127.0.0.1; vm()
# checks it.
#
# Run it under `cmp-run.sh --reserve 8 12` with WEAR_TAG=mocaccino:rehearse
# and DISK_DIR on /bkoscratch, on a host `pick-host --reserve 8 12` gives
# (estimates, as alma's and centos's 8 GiB guests: QEMU's 8 GiB and its
# overhead; in WORK_DIR the stick's copy and the fake mybig512 holding a copy
# of the ISO; the 40G qcow2, which a full KDE install grows, on DISK_DIR).
# The restore round needs no more of either: bs1-qemu.py's guests have 6
# GiB and this script's 8, one at a time, and all its bulk is on DISK_DIR
# (bs1/: the stick's copy, the restored disk's overlay, the drive with the
# backup; ~20 GiB more there, docs/design/mocaccino.md).
# This script can't tell whether it runs under a reservation.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
USAGE="usage: mocaccino-bootstrap-qemu.sh TEST_IMG ISO [TOOLS_DIR] WORK_DIR [PORT]"
# TOOLS_DIR: a fifth argument, or a fourth that isn't a port number; then
# the old form's arguments follow it.
TOOLS=
(($# <= 5)) || { echo "$USAGE" >&2; exit 2; }
if (($# == 5)) || { (($# == 4)) && [[ ! $4 =~ ^[0-9]+$ ]]; }; then TOOLS=$3; set -- "$1" "$2" "${@:4}"; fi
IMG=${1:?$USAGE}
ISO=${2:?$USAGE}
W=${3:?$USAGE}
PORT=${4:-2996}                  # a default no other bootstrap rehearsal uses; vm() checks it is free
BS1_PORT=${BS1_PORT:-3096}       # bs1-qemu.py's, the restore round's: none of the rehearsals' defaults
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOMOCTEST HOST=moctest
TDEV=nvme0n1 SIZE=40G           # the target disk
BIG=mybig512                   # bs1.conf's BACKUP_LABEL, as the A100's was
B=/mnt/bs1-backup               # where the stick has it, as backshot1's $DRIVE
P=$B/backshot1/mocaccino
KD=$B/backshot1/keys
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "mocaccino-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
# What `backshot1 stage` copies of BackShot1's onto the drive (its scp line,
# but the binaries: bs1-adopt and bs1-verify --unlock need none).
BS1_SCRIPTS="common backup restore verify manifest ostree abroot steamos sysupdate adopt luks unlock-key list to-stick efi hold xcheck zimaos"
# The record's fields as the rehearsal prints them (REC_FIELDS, run on the
# guest after sourcing /etc/backshot1/luks-unlock), and what bs1-adopt must
# have written (want_family_a, a pattern): family A, dracut, GRUB's reason
# first (lk_grub_luks puts it first, whatever else follows it).
REC_FIELDS='echo "family=$family generator=$generator volumes=$volumes reason=$reason"'
want_family_a() { echo '^family=A generator=dracut volumes= reason=GRUB asks for the passphrase of [^ ]+ before Linux: /boot is inside LUKS'; }
# want_crypttab UUID: crypttab's line as the installer wrote it, which
# family A leaves alone.
want_crypttab() { printf 'luks-%s +UUID=%s +none luks$\n' "$1" "$1"; }
# port_free PORT: nothing listens on 127.0.0.1:PORT (vm()'s probe).
port_free() {
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$1" 2>/dev/null
}

# The restore round's facts of a system, as "KEY VALUE..." lines: bs1-qemu.py's
# --source-probe runs it on the source before the preflight and after
# bs1-backup, and restored-check on the restored system.  luet's database
# (sha256, mtime) and any copy of it left in /run (bko-holt's dump's
# /run/bko-holt/luet-db.PID, bs1-common's luet_packages' /run/bs1-luet.*); /boot's
# initramfs-* (mtime) and its Initrd and bzImage links; /etc/dracut.conf.d's
# mtime, and how many zz-bko-holt-keep.conf it has.  Plain sh.
SOURCE_PROBE='for f in /var/luet/db/luet.db /var/cache/luet/luet.db; do
    [ -f "$f" ] && echo "luetdb $f $(sha256sum <"$f" | cut -d" " -f1) $(stat -c %y "$f" | tr " " _)"
done
echo "luetcopies $(ls -d /run/bko-holt/luet-db.* /run/bs1-luet.* 2>/dev/null | tr "\n" " ")"
for f in /boot/initramfs-*; do [ -e "$f" ] && echo "initramfs ${f#/boot/} $(stat -c %Y "$f")"; done
for l in Initrd bzImage; do echo "link $l $(readlink "/boot/$l" || echo -)"; done
echo "dracutconfd $(stat -c %y /etc/dracut.conf.d | tr " " _)"
echo "keepconf $(ls -A /etc/dracut.conf.d | grep -c "^zz-bko-holt-keep\.conf$")"
true'
# fields KEY FILE: FILE's KEY lines (SOURCE_PROBE's), the key cut off, sorted.
fields() { sed -n "s/^$1 //p" "$2" | LC_ALL=C sort; }
# same KEY A B: A's KEY lines are there, and B's are the same.
same() { local a; a=$(fields "$1" "$2"); [[ -n $a && $a == "$(fields "$1" "$3")" ]]; }
# remade A B: B's initramfs-* are A's names, each newer than A's (mtimes).
remade() {
    local a b
    a=$(fields initramfs "$1") b=$(fields initramfs "$2")
    [[ -n $a && $(cut -d' ' -f1 <<<"$a") == "$(cut -d' ' -f1 <<<"$b")" ]] || return 1
    paste -d' ' <(cut -d' ' -f2 <<<"$a") <(cut -d' ' -f2 <<<"$b") | awk '!($2 > $1) { bad = 1 } END { exit bad }'
}
# dracut_key_opens LAYOUT UUID: the dump's boot.initramfs.dracut_key.opens
# says the key file opened UUID's container.
dracut_key_opens() {
    python3 -I -c 'import json, sys
k = ((json.load(open(sys.argv[1])).get("boot") or {}).get("initramfs") or {}).get("dracut_key") or {}
print("dracut_key:", json.dumps(k, sort_keys=True))
sys.exit(0 if isinstance(k.get("opens"), dict) and k["opens"].get(sys.argv[2]) is True else 1)' "$1" "$2"
}
# packages_filled LAYOUT: boot.packages has entries (luet ran on its copy).
packages_filled() {
    python3 -I -c 'import json, sys
p = (json.load(open(sys.argv[1])).get("boot") or {}).get("packages") or {}
print("boot.packages:", len(p), "entries")
sys.exit(0 if p else 1)' "$1"
}
# boot_stage PLAN: bko-holt load's plan, its boot stage only.
boot_stage() { awk '/^# ---- .* ----$/ { on = ($0 == "# ---- boot ----"); next } on' "$1"; }
# plan_boot_in_order PLAN: the boot stage's commands, each there, in this
# order: the key file's luksAddKey, MOCACCINO_DRACUT (mocaccino-dracut
# --rebuild-all, given /etc/crypttab and /crypto_keyfile.bin to check),
# grub-install for Mocaccino_Linux, the fallback loader's cp, grub-mkconfig,
# efibootmgr's Mocaccino_Linux entry; and no --force in any command.
plan_boot_in_order() {
    boot_stage "$1" | awk '
        /^#/ { next }
        { l = tolower($0) }
        !a && /cryptsetup luksAddKey .*\/crypto_keyfile\.bin/ { a = NR }
        !m && /mocaccino-dracut --rebuild-all/ && /\/etc\/crypttab \/crypto_keyfile\.bin/ { m = NR }
        !g && /grub-install .*--bootloader-id=Mocaccino_Linux( |$)/ { g = NR }
        !c && /^cp .*\/EFI\/Mocaccino_Linux\/grubx64\.efi / && l ~ /\/efi\/boot\/bootx64\.efi/ { c = NR }
        !k && /grub-mkconfig -o \/boot\/grub\/grub\.cfg/ { k = NR }
        !e && /efibootmgr .*--create .*--label Mocaccino_Linux / && /Mocaccino_Linux.grubx64\.efi/ { e = NR }
        /--force/ { f = 1 }
        END {
            printf "luksAddKey %d, mocaccino-dracut %d, grub-install %d, cp %d, grub-mkconfig %d, efibootmgr %d%s\n", a, m, g, c, k, e, f ? ", --force" : ""
            exit !(a && a < m && m < g && g < c && c < k && k < e && !f)
        }'
}
# The root container's key slots, for luks_keys (plain sh, $d the device):
# which slot the passphrase opens (on stdin, never a command line), which
# /crypto_keyfile.bin opens, then the whole luksDump (salts, no key
# material).  Each part after a "== NAME" line, then "rc N".
LUKS_KEYS='echo "== passphrase"; cryptsetup open --test-passphrase --verbose --key-file=- "$d" 2>&1; echo "rc $?"
echo "== keyfile"; cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin "$d" </dev/null 2>&1; echo "rc $?"
echo "== luksDump"; cryptsetup luksDump "$d" </dev/null 2>&1; echo "rc $?"'
# luks_summary: LUKS_KEYS's output (stdin) as "version V", one "slot N:
# enabled|disabled iterations=I|- opens=passphrase|keyfile|passphrase+keyfile|-"
# per slot (LUKS1's eight; LUKS2's used ones), then "passphrase: rc=R
# slot=N|-" and "keyfile: rc=R slot=N|-".
luks_summary() {
    awk '
        function add(s, st) { if (!(s in state)) order[++n] = s; state[s] = st; it[s] = "-" }
        /^== / { sec = $2; cur = ""; k2 = 0; next }
        sec == "luksDump" && /^Version:/ { ver = $2 }
        sec == "luksDump" && /^Keyslots:/ { k2 = 1; cur = ""; next }
        sec == "luksDump" && /^[A-Za-z]/ && !/^Key Slot / { cur = ""; k2 = 0 }
        sec == "luksDump" && /^Key Slot [0-9]+: / { s = $3; sub(/:$/, "", s); add(s, tolower($4)); cur = s; next }
        sec == "luksDump" && k2 && /^  [0-9]+: / { s = $1; sub(/:$/, "", s); add(s, "enabled"); cur = s; next }
        sec == "luksDump" && cur != "" && $1 == "Iterations:" { it[cur] = $2 }
        (sec == "passphrase" || sec == "keyfile") && /^Key slot [0-9]+ unlocked/ { slot[sec] = $3; op[$3] = (op[$3] == "" ? "" : op[$3] "+") sec }
        (sec == "passphrase" || sec == "keyfile") && /^rc [0-9]+$/ { rc[sec] = $2 }
        END {
            print "version " (ver == "" ? "-" : ver)
            for (i = 1; i <= n; i++) { s = order[i]; printf "slot %s: %s iterations=%s opens=%s\n", s, state[s], it[s], (op[s] == "" ? "-" : op[s]) }
            printf "passphrase: rc=%s slot=%s\n", (("passphrase" in rc) ? rc["passphrase"] : "-"), (("passphrase" in slot) ? slot["passphrase"] : "-")
            printf "keyfile: rc=%s slot=%s\n", (("keyfile" in rc) ? rc["keyfile"] : "-"), (("keyfile" in slot) ? slot["keyfile"] : "-")
        }'
}

mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG && -s $ISO ]] || die "no $IMG or $ISO"
if [[ -n $TOOLS ]]; then
    # bs1-qemu.py's ~20 GiB (its WORK_DIR, DISK_DIR/bs1) don't belong in the
    # RAM disk's reservation.
    [[ -n ${DISK_DIR:-} ]] || die "the restore round (TOOLS_DIR) needs DISK_DIR, on /bkoscratch: bs1-qemu.py's disks go there"
    TOOLS=$(cd "$TOOLS" && pwd) || die "no TOOLS_DIR $TOOLS"
    [[ -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ]] || die "no $TOOLS/bko-holt or $TOOLS/rustic-bko"
    # os/mocaccino's bko-holt: its MOCACCINO_DRACUT step is in the binary.
    grep -qaF 'mocaccino-dracut --rebuild-all' "$TOOLS/bko-holt" ||
        die "$TOOLS/bko-holt has no MocaccinoOS initramfs step (mocaccino-dracut --rebuild-all): build it from os/mocaccino (this script's header)"
    port_free "$BS1_PORT" || die "127.0.0.1:$BS1_PORT is taken (another session's VM?): give another BS1_PORT"
    echo "== the restore round's tools: bko-holt $("$TOOLS/bko-holt" --version 2>&1 | head -n 1) ($(sha256sum "$TOOLS/bko-holt" | cut -c1-16)), rustic-bko $("$TOOLS/rustic-bko" --version 2>&1 | head -n 1)"
fi
K=$W/keys
rm -rf "$K"; mkdir -p -m 700 "$K"
ssh-keygen -q -t ed25519 -N '' -C mocaccino-bootstrap-qemu -f "$K/id_ed25519"
ssh-keygen -q -t ed25519 -N '' -C root@mocaccino-bootstrap-qemu -f "$K/ssh_host_ed25519_key"
cp "$K/id_ed25519.pub" "$K/authorized_keys"
printf 'mocaccino-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$K/known_hosts"
PASS=$K/disk-passphrase
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$PASS")
[[ $(wc -c <"$PASS") -eq 24 ]] || die "a short passphrase came out of openssl; run again"

cp "$IMG" "$W/stick.img"
"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
INTERNAL=$D/internal.qcow2
RD=$D/bs1                       # bs1-qemu.py's WORK_DIR, the restore round's
rm -f "$INTERNAL"
qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"
# The fake mybig512: GPT, one 12 GiB XFS partition labelled mybig512 at 1
# MiB (made apart and copied in: mkfs.xfs has no offset), empty until staged
# over SSH (the rescue boot, below).
rm -rf "$W/$BIG.raw" "$W/$BIG.part"
truncate -s 12G "$W/$BIG.part"
mkfs.xfs -q -L "$BIG" "$W/$BIG.part"
truncate -s 12290M "$W/$BIG.raw"
sfdisk -q --label gpt "$W/$BIG.raw" <<<"start=2048,size=25165824,type=L"
dd if="$W/$BIG.part" of="$W/$BIG.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/$BIG.part"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=mocaccino-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
SCP_OPTS=(-q -o BatchMode=yes -i "$K/id_ed25519" -o IdentitiesOnly=yes
          -o HostKeyAlias=mocaccino-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -P "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# put FILE PATH MODE: FILE onto the stick at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 on backotter "sudo -n sh -c 'umask 077 && mkdir -p \"\$(dirname $2)\" && cat >$2 && chmod $3 $2'" <"$1"; }

qemu_pid=
vm() {      # vm NAME [rescue|drive|-|restored] [typed]: starts QEMU in the background
    local disk=$INTERNAL serial=$SERIAL vars=$W/vars.fd
    # restored: bs1-qemu.py's restored disk and its drive, on the NVRAM its
    # run left, as it boots them (its rw1a's serials and firmware).
    [[ ${2:-} != restored ]] || disk=$RD/internal.qcow2 serial=BKOINTERNAL vars=$RD/vars.fd
    local d=(-drive "if=none,id=internal,format=qcow2,file=$disk" -device "nvme,drive=internal,serial=$serial")
    local big=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512")
    # Secure Boot's firmware with an empty store (off, but supported, as on
    # the A100).
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    case ${2:-} in
    rescue) d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1" "${big[@]}") ;;
    drive) d+=("${big[@]}") ;;
    restored) d+=(-drive "if=none,id=bs1drive,format=qcow2,file=$RD/drive.qcow2" -device "usb-storage,bus=usb.0,drive=bs1drive,serial=BKOBACKUPA")
              fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd") ;;
    esac
    # typed: the installed disk, GRUB's prompt on the serial console, where
    # console-boot.py types the passphrase and logs the console.
    local serial=(-serial "file:$W/console-$1.log") wrap=()
    if [[ ${3:-} == typed ]]; then
        serial=(-serial stdio)
        wrap=(python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$PASS" --)
    fi
    # The monitor, for the keyboard (type-luks-passphrase.py), and QMP, for
    # screendumps.
    rm -f "$W/monitor-$1.sock" "$W/qmp-$1.sock"
    # The port free, so another session's VM on this host is never reached.
    # SO_REUSEADDR: the last boot's TIME_WAIT sockets on the port (its ssh
    # sessions through the forward) are no conflict, as they are none to
    # QEMU's forward; a listening socket (another VM's forward) still is.
    python3 -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()' "$PORT" 2>/dev/null ||
        die "127.0.0.1:$PORT is taken (another session's VM?): give another PORT"
    ${wrap[@]+"${wrap[@]}"} qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -monitor "unix:$W/monitor-$1.sock,server,nowait" -qmp "unix:$W/qmp-$1.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$vars" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        "${serial[@]}" </dev/null >"$W/qemu-$1.log" 2>&1 &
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
# vm_kill: this QEMU (or console-boot.py, which passes TERM on to it) surely
# gone and reaped, the typer and the screendumps stopped.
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
# typer_after_grub NAME DELAY...: once GRUB's console says a key slot opened
# (or after 300 s), the passphrase and Enter typed on the keyboard after each
# DELAY s, for the initramfs's prompt behind Plymouth; typer_stop ends it.
typer_pid=
typer_after_grub() {
    local n=$1; shift
    ( end=$((SECONDS + 300))
      until grep -qaE 'Slot [0-9]+ opened' "$W/console-$n.log" 2>/dev/null || ((SECONDS >= end)); do sleep 2; done
      exec python3 "$HERE/../omarchy/type-luks-passphrase.py" "$W/monitor-$n.sock" "$PASS" "$@" ) >"$W/typer-$n.log" 2>&1 &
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
# no_leak DIR...: the passphrase (sent on ssh's stdin, never a command
# line) in no file under the installed system's DIRs.
no_leak() {
    local out
    out=$(on root "grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS" || true)
    [[ -z $out ]] || echo "        in: $out"
    [[ -z $out ]]
}
# luks_keys FILE DEV WHAT: DEV's key slots written down in FILE, not checked
# (an OLD and a NEW round's slots may differ): a "# WHAT: ..." line,
# luks_summary's block, a blank line, then LUKS_KEYS's output as it came.
# The passphrase goes on ssh's stdin; only that it is not in FILE is checked.
luks_keys() {
    local raw sum lines
    raw=$(on root "d='$2'; $LUKS_KEYS" <"$PASS" 2>&1 || true)
    sum=$(luks_summary <<<"$raw")
    printf '# %s: %s, cryptsetup luksDump and the slot each key opens (open --test-passphrase --verbose)\n%s\n\n%s\n' \
        "$3" "$2" "$sum" "$raw" >"$1"
    echo "  $3's LUKS key slots (written down, not checked; $(basename "$1")):"
    mapfile -t lines <<<"$sum"
    printf '        %s\n' "${lines[@]}"
    check "the passphrase is not in $(basename "$1")" sh -c "! grep -qaF -f '$PASS' '$1'"
}
# unpass: the passphrase out of the console logs (console-boot.py doesn't
# echo it, but a stray echo would put it there).
# The passphrase is read from its file, never put on a command line.
unpass() {
    python3 -I -c 'import sys
p = open(sys.argv[1], "rb").read()
for f in sys.argv[2:]:
    try:
        b = open(f, "rb").read()
    except OSError:
        continue
    if p and p in b:
        open(f, "wb").write(b.replace(p, b"<disk-passphrase>"))' "$PASS" "$W"/console-*.log 2>/dev/null || true
}
trap 'vm_kill' EXIT

echo "== rescue: the stick, a blank $SERIAL and $BIG"
vm rescue rescue
wait_ssh backotter 400 || die "the stick never answered on SSH (console-rescue.log)"
on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
# The drive staged as mybig512 is (backshot1/README.md; docs/design/mocaccino.md,
# "Real run"): the script and the ISO in backshot1/mocaccino/, the keys in
# backshot1/keys/.
on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $P && install -d -m 700 $KD'" ||
    die "couldn't mount the fake $BIG on the stick"
t0=$SECONDS
put "$HERE/mocaccino-bootstrap.sh" "$P/mocaccino-bootstrap.sh" 755
put "$ISO" "$P/$(basename "$ISO")" 644
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put "$K/$f" "$KD/$f" 600; done
on backotter 'sudo -n sync'
echo "  staged in $((SECONDS - t0)) s"
t0=$SECONDS
set +e
ON_TIMEOUT=7200 on backotter "sudo -n bash -c 'cd / && bash $P/mocaccino-bootstrap.sh $SERIAL $P/$(basename "$ISO") $KD $HOST'" >"$W/bootstrap.log" 2>&1
rc=$?
set -e
echo "  mocaccino-bootstrap.sh: exit $rc after $((SECONDS - t0)) s (bootstrap.log)"
grep -E '^copy took|^GRUB.s image|^initramfs ' "$W/bootstrap.log" || true
tail -n 3 "$W/bootstrap.log"
check "mocaccino-bootstrap.sh ran to the end" grep -qx BKO-MOCACCINO-INSTALL-OK "$W/bootstrap.log"
check "GRUB's image opens the volume itself (cryptomount -u in grubx64.efi)" grep -qE "^GRUB's image: cryptomount -u [0-9a-f-]+$" "$W/bootstrap.log"
check "the passphrase is in neither log" sh -c "! grep -qaF -f '$PASS' '$W/bootstrap.log' '$W/console-rescue.log'"
check "nothing of the target is still mounted" on backotter "! findmnt -rn -o SOURCE | grep -qE '$TDEV|/dev/mapper/luks-'"
check "no LUKS mapping is left open" on backotter "! ls /dev/mapper | grep -q '^luks-'"
check "nothing of the bootstrap's /run/bko-mocaccino is left" on backotter "! findmnt -rn -o TARGET | grep -q '^/run/bko-mocaccino' && ! test -e /run/bko-mocaccino"
check "no process's mount namespace still holds the target" on backotter "sudo -n sh -c '! grep -qs /run/bko-mocaccino /proc/[0-9]*/mountinfo'"
check "no loop device is left on the ISO or its squashfs" on backotter "sudo -n sh -c 'test -z \"\$(losetup -nO BACK-FILE | grep -E \"bs1-backup|bko-mocaccino|rootfs.squashfs\")\"'"
on backotter 'sudo -n efibootmgr -v' >"$W/efibootmgr-rescue.txt" 2>&1 || true
check "grub-install made an NVRAM entry for \\EFI\\Mocaccino_Linux\\grubx64.efi" grep -qi 'EFI.Mocaccino_Linux.grubx64.efi' "$W/efibootmgr-rescue.txt"
check "the drive unmounts (the ISO isn't busy)" on backotter "sudo -n umount $B"
vm_off backotter 'sudo -n systemctl poweroff'

BS1=$B/backshot1
MOUNT_BIG="mkdir -p $B; for i in \$(seq 15); do mount LABEL=$BIG $B 2>/dev/null && break; sleep 2; done; mountpoint -q $B"
ADOPT_FILES='sha256sum /etc/hostname /etc/crypttab /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/systemd/sleep.conf.d/* /root/.ssh/authorized_keys /etc/backshot1/luks-unlock /boot/initramfs-* 2>&1'
uuid=
# adopt NAME: BackShot1 staged on the drive, as `backshot1 stage` does on
# mybig512 (the keys are there already, from the rescue boot), then
# bs1-adopt twice.  Sets uuid, the root volume's LUKS UUID.
adopt() {
    local n=$1 names=() rc x f0=${#fails[@]}
    uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
    on root 'cat /etc/crypttab' >"$W/crypttab.installed" 2>&1 || true
    check "the drive mounts on the installed system" on root "$MOUNT_BIG && mkdir -p $BS1/bin $BS1/runs"
    printf 'SOURCE_HOST=%s\nINTERNAL_SERIAL=%s\nBACKUP_LABEL=%s\n' "$HOST" "$SERIAL" "$BIG" >"$W/bs1.conf"
    for x in $BS1_SCRIPTS; do names+=("$HERE/backshot1/bs1-$x"); done
    check "BackShot1's scripts staged on the drive" timeout --foreground 600 scp "${SCP_OPTS[@]}" "${names[@]}" "$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"
    ((${#fails[@]} == f0)) || return 0
    on root "chmod 755 $BS1/bs1-*; chmod 700 $BS1/keys; chmod 600 $BS1/keys/*"
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt.log" 2>&1
    rc=$?
    set -e
    echo "  bs1-adopt: exit $rc (adopt.log)"
    grep -E '^luks: |^bs1-adopt: ' "$W/adopt.log" | tail -n 12 || true
    check "bs1-adopt passes" test "$rc" = 0
    on root 'sshd -T | grep -i "^permitrootlogin"' >"$W/$n-sshd.txt" 2>&1 || true
    # Case-blind keyword: MocaccinoOS 26.12's sshd -T prints "PermitRootLogin"
    # (rehearsal), older OpenSSH lower-cases it; still whole-line.
    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"
    on root ". /etc/backshot1/luks-unlock && $REC_FIELDS" >"$W/luks-record.txt" 2>&1 || true
    cat "$W/luks-record.txt"
    check "the record: family A (attended), dracut, GRUB's reason first" grep -qE "$(want_family_a)" "$W/luks-record.txt"
    on root 'cat /etc/crypttab' >"$W/crypttab.adopted" 2>&1 || true
    check "crypttab as the installer wrote it: luks-<UUID> UUID=<UUID> none luks, its only line" \
        sh -c 'cmp -s "$1" "$2" && test "$(grep -cv "^#" "$2")" = 1 && grep -v "^#" "$2" | grep -qE "$3"' sh \
            "$W/crypttab.installed" "$W/crypttab.adopted" "$(want_crypttab "$uuid")"
    on root "$ADOPT_FILES" >"$W/adopt-files.txt" || true
    set +e
    on root "sh $BS1/bs1-adopt" >"$W/adopt-2.log" 2>&1
    rc=$?
    set -e
    on root "$ADOPT_FILES" >"$W/adopt-files-2.txt" || true
    check "a second bs1-adopt passes and changes nothing" sh -c "test $rc = 0 && cmp -s '$W/adopt-files.txt' '$W/adopt-files-2.txt'"
    check "the passphrase is in neither adopt log" sh -c "! grep -qaF -f '$PASS' '$W/adopt.log' '$W/adopt-2.log'"
}

# booted NAME: a boot's checks (facts in WORK_DIR/NAME-facts.txt).
booted() {
    local n=$1 cur
    ON_TIMEOUT=300 on root 'systemctl is-system-running --wait' >"$W/$n-state.txt" 2>&1 || true
    on root 'systemctl --failed --no-legend --plain' >"$W/$n-failed.txt" 2>&1 || true
    on root 'efibootmgr -v | grep -Ev "^ +(dp|data):"; findmnt -R /; cat /etc/crypttab /proc/cmdline;
             journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile" | head -n 20' >"$W/$n-facts.txt" 2>&1 || true
    check "the boot finished: $(cat "$W/$n-state.txt")" grep -qxE 'running|degraded' "$W/$n-state.txt"
    check "no unit failed: $(tr '\n' ' ' <"$W/$n-failed.txt")" test ! -s "$W/$n-failed.txt"
    check "/ is on /dev/mapper/luks-$uuid" on root "findmnt -no SOURCE / | grep -qx '/dev/mapper/luks-$uuid'"
    check "GRUB asked for the passphrase on the console" grep -qaiE 'enter passphrase for' "$W/console-$n.log"
    cur=$(on root "efibootmgr | sed -n 's/^BootCurrent: //p'" || true)
    check "the firmware booted Boot$cur, \\EFI\\Mocaccino_Linux\\grubx64.efi" sh -c "test -n '$cur' && grep -E '^Boot$cur' '$W/$n-facts.txt' | grep -qi 'EFI.Mocaccino_Linux.grubx64.efi'"
}

if ((${#fails[@]} == 0)); then
    t0=$SECONDS
    echo "== mocaccino: the disk and $BIG, from NVRAM, the passphrase typed at GRUB and on the keyboard"
    vm mocaccino drive typed
    typer_after_grub mocaccino 10 20 30 45 60 90 120 160
    shots mocaccino 30 60 90 150
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
        uuid=$(on root 'cryptsetup luksUUID /dev/nvme0n1p2' || true)
        booted mocaccino
        on root 'cat /etc/os-release; hostname; systemctl is-enabled sshd.service avahi-daemon.service;
                 findmnt -R /; lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE; swapon --show; cat /etc/fstab /etc/crypttab;
                 cryptsetup luksDump /dev/nvme0n1p2 | grep -E "^(Version|Cipher|Hash|MK bits)|^Key Slot"; ls -la /boot /crypto_keyfile.bin;
                 find /boot/efi -type f | sort; grep -E "^GRUB_" /etc/default/grub; grep -E "^\s*(menuentry|submenu|cryptomount) " /boot/grub/grub.cfg;
                 cat /proc/cmdline; lsinitrd -m /boot/initramfs-*-mocaccino | tail -n 40; id tester' >"$W/mocaccino-facts-2.txt" 2>&1 || true
        cat "$W/mocaccino-facts-2.txt" >>"$W/mocaccino-facts.txt"
        luks_keys "$W/luks-source.txt" /dev/nvme0n1p2 source
        check "os-release says MocaccinoOS" grep -qx 'ID=mocaccinoos' "$W/mocaccino-facts.txt"
        check "hostname is $HOST" test "$(on root cat /proc/sys/kernel/hostname)" = "$HOST"
        check "sshd and avahi are enabled" on root 'systemctl is-enabled -q sshd.service && systemctl is-enabled -q avahi-daemon.service'
        check "/ is ext4 on luks-<UUID>: LUKS1, GPT name root, no file system label, two key slots" \
            on root 'test "$(findmnt -no FSTYPE /)" = ext4 && d=/dev/nvme0n1p2 && test "$(lsblk -dno PARTLABEL $d)" = root &&
                     test "$(cryptsetup luksDump $d | sed -n "s/^Version:\s*//p")" = 1 && test -z "$(blkid -s LABEL -o value "$(findmnt -no SOURCE /)")" &&
                     test "$(cryptsetup luksDump $d | grep -c "^Key Slot [0-7]: ENABLED")" = 2 &&
                     cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $d'
        check "the ESP is vfat at /boot/efi (GPT p1, 300 MiB at 2 MiB), /tmp a tmpfs, /swapfile the swap (512 MiB, 600)" \
            on root 'test "$(findmnt -no FSTYPE /boot/efi)" = vfat && test "$(findmnt -no SOURCE /boot/efi)" = /dev/nvme0n1p1 &&
                     test "$(cat /sys/class/block/nvme0n1p1/start)" = 4096 && test "$(cat /sys/class/block/nvme0n1p1/size)" = 614400 &&
                     test "$(findmnt -no FSTYPE /tmp)" = tmpfs && test "$(swapon --show=NAME,TYPE --noheadings --raw)" = "/swapfile file" &&
                     test "$(stat -c %s.%a /swapfile)" = 536870912.600'
        check "fstab: defaults everywhere, / check 1, the ESP 2, /swapfile, /tmp tmpfs (NVMe: an SSD)" \
            on root 'grep -qE "^UUID=\S+ +/boot/efi +vfat +defaults +0 2$" /etc/fstab &&
                     grep -qE "^/dev/mapper/luks-\S+ +/ +ext4 +defaults +0 1$" /etc/fstab &&
                     grep -qE "^/swapfile +swap +swap +defaults +0 0$" /etc/fstab &&
                     grep -qE "^tmpfs +/tmp +tmpfs +defaults,noatime,mode=1777 +0 0$" /etc/fstab'
        check "crypttab: luks-<UUID> UUID=<UUID> none luks; /crypto_keyfile.bin 600; dracutlukscfg's file" \
            on root "test \"\$(grep -cv '^#' /etc/crypttab)\" = 1 && grep -v '^#' /etc/crypttab | grep -qE '$(want_crypttab "$uuid")' &&
                     test \"\$(stat -c %a.%s /crypto_keyfile.bin)\" = 600.2048 &&
                     grep -qx 'install_items+=\" /etc/crypttab /crypto_keyfile.bin \"' /etc/dracut.conf.d/calamares-luks.conf"
        check "GRUB: rd.luks.uuid= on the command line, GRUB_ENABLE_CRYPTODISK=y, GRUB_DISTRIBUTOR 'Mocaccino Linux'" \
            on root "grep -qE \"^GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=$uuid( splash)?( |')\" /etc/default/grub &&
                     grep -qx GRUB_ENABLE_CRYPTODISK=y /etc/default/grub && grep -qx \"GRUB_DISTRIBUTOR='Mocaccino Linux'\" /etc/default/grub &&
                     grep -qE '^\s*cryptomount -u ' /boot/grub/grub.cfg && ! grep -q '(on /dev/' /boot/grub/grub.cfg && test -x /etc/grub.d/30_os-prober"
        check "the ESP: EFI/Mocaccino_Linux/grubx64.efi, and EFI/boot/bootx64.efi the same (installEFIFallback)" \
            on root 'e=/boot/efi/EFI; test -s $e/Mocaccino_Linux/grubx64.efi &&
                     f=$(find $e -maxdepth 2 -iname bootx64.efi | head -n 1) && test -n "$f" && cmp -s $e/Mocaccino_Linux/grubx64.efi "$f"'
        # The live initramfs had this very name (the ISO's /boot/Initrd links
        # to it, and may stay if no package owns the link): the rebuilt one is
        # told by its crypttab, which the live system hasn't.
        check "the initramfs: dracut's own (mocaccino-dracut), its crypt module and /etc/crypttab, not the live one" \
            on root 'i=$(ls /boot/initramfs-vanilla-x86_64-*-mocaccino) && test "$(echo "$i" | wc -l)" = 1 && lsinitrd -m "$i" | grep -qx crypt &&
                     lsinitrd "$i" | grep -qE "(^|[[:space:]])etc/crypttab$"'
        check "no installer left: no calamares, no /etc/calamares, no Installer.desktop for tester" \
            on root '! command -v calamares >/dev/null && test ! -e /etc/calamares &&
                     for f in /home/tester/Desktop/Installer.desktop /etc/skel/Desktop/Installer.desktop; do test ! -e $f && test ! -L $f || exit 1; done'
        check "the user tester (wheel), its password in /root/tester-password (600); root's and its hashes yescrypt" \
            on root 'id -nG tester | tr " " "\n" | grep -qx wheel && test "$(stat -c %a /root/tester-password)" = 600 &&
                     for u in tester root; do case $(getent shadow $u | cut -d: -f2) in "\$y\$"*) ;; *) exit 1 ;; esac; done'
        check "the passphrase is in no file of /etc, /root or /boot" no_leak /etc /root /boot
        echo "  the initramfs's prompt (not checked): $(grep -ciE 'passphrase' "$W/mocaccino-facts.txt" || true) journal lines about a passphrase; typer: $(tr '\n' ' ' <"$W/typer-mocaccino.log")"
        echo "== mocaccino: BackShot1's bs1-adopt, twice"
        adopt mocaccino
        on root "umount $B" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the installed disk never answered on SSH (console-mocaccino.log, screen-mocaccino-*.png, typer-mocaccino.log)"
        fails+=(mocaccino-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]} == 0)); then
    echo "== mocaccino-nodrive: the disk alone, the passphrase typed at GRUB and on the keyboard"
    t0=$SECONDS
    vm mocaccino-nodrive - typed
    typer_after_grub mocaccino-nodrive 10 20 30 45 60 90 120 160
    shots mocaccino-nodrive 30 60 90 150
    if wait_ssh root 900; then
        typer_stop
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on, the passphrase typed"
        booted mocaccino-nodrive
        on root 'mkdir -p -m 700 /run/bs1-check' || true
        timeout --foreground 600 scp "${SCP_OPTS[@]}" "$HERE/backshot1/bs1-common" "$HERE/backshot1/bs1-verify" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/ || true
        on root 'bash /run/bs1-check/bs1-verify --unlock' >"$W/unlock-nodrive.txt" 2>&1 || true
        cat "$W/unlock-nodrive.txt"
        check "bs1-verify --unlock: UNLOCK=attended" grep -qx UNLOCK=attended "$W/unlock-nodrive.txt"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the disk alone never answered on SSH with the passphrase typed (console-mocaccino-nodrive.log, screen-mocaccino-nodrive-*.png)"
        fails+=(mocaccino-nodrive-boot)
    fi
    vm_kill
    unpass
fi

# The restore round (TOOLS_DIR): bs1-qemu.py's backup and restore, attended,
# then restored-check.
if [[ -n $TOOLS ]] && ((${#fails[@]} == 0)); then
    echo "== bs1: bs1-qemu.py on the installed disk, attended: backup, restore, verify (bs1-qemu.log)"
    G=$W/bs1-guest
    rm -rf "$G"; mkdir -m 700 "$G"
    ln -s "$INTERNAL" "$G/mocaccino.qcow2"
    cp "$K/id_ed25519" "$G/id_ed25519"
    cp "$W/vars.fd" "$G/uefi-vars.fd"
    cp "$PASS" "$G/console-passphrase"
    echo "--uefi --no-secure-boot" >"$G/vm-run-options"
    printf '%s\n' "$SOURCE_PROBE" >"$W/source-probe.sh"
    port_free "$BS1_PORT" || die "127.0.0.1:$BS1_PORT is taken (another session's VM?): give another BS1_PORT"
    rm -rf "$RD"
    t0=$SECONDS
    set +e
    python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$RD" --port "$BS1_PORT" --luks-typed --luks-monitor --luks-grub \
        --source-probe "$W/source-probe.sh" >"$W/bs1-qemu.log" 2>&1
    rc=$?
    set -e
    bs1_rc=$rc
    echo "  bs1-qemu.py: exit $rc after $((SECONDS - t0)) s"
    grep -E '^(==|  FAIL|  \(LUKS|UNLOCK=|files compared: |.*of which unexpected: |PASS|FAILED)' "$W/bs1-qemu.log" | tail -n 50 || true
    check "bs1-qemu.py passes (exit $rc; bs1-qemu.log)" test "$rc" = 0
    check "its bs1-adopt recorded family A" grep -qx '  (LUKS: A)' "$W/bs1-qemu.log"
    check "its preflight said UNLOCK=attended" grep -qx 'UNLOCK=attended' "$W/bs1-qemu.log"
    check "bs1-verify: $(grep -m 1 '^files compared: ' "$W/bs1-qemu.log" || echo 'no files compared'), none unexpected" \
        sh -c "grep -q '^files compared: [1-9]' '$W/bs1-qemu.log' && ! grep -qE 'of which unexpected: [1-9]' '$W/bs1-qemu.log'"
    check "GRUB asked for the passphrase on the restored boot's console" grep -qaiE 'enter passphrase for' "$RD/console-restored1.log"
    sed -n 's/^probe before: //p' "$W/bs1-qemu.log" >"$W/probe-before.txt"
    sed -n 's/^probe after: //p' "$W/bs1-qemu.log" >"$W/probe-after.txt"
    cat "$W/probe-before.txt"
    check "luet's database, untouched by bs1-backup (the dump and its package list read copies): sha256 and mtime as before the preflight" \
        same luetdb "$W/probe-before.txt" "$W/probe-after.txt"
    check "no copy of luet's database left in /run after bs1-backup ($(fields luetcopies "$W/probe-after.txt"))" \
        sh -c "grep -q '^luetcopies' '$W/probe-after.txt' && ! grep -q '^luetcopies .*[^ ]' '$W/probe-after.txt'"
    check "the passphrase is in none of bs1-qemu.py's logs" sh -c "! grep -qaF -f '$PASS' '$W/bs1-qemu.log' '$RD'/*.log"
fi

# After bs1-qemu.py passed, whatever its log's checks found.
if [[ -n $TOOLS && ${bs1_rc:-1} == 0 ]]; then
    echo "== restored-check: the restored disk and bs1's drive, GRUB answered on the console, nothing typed on the keyboard"
    # The restored system has bs1-qemu.py's fixed host key; root's
    # authorized_keys has this rehearsal's key still (bs1-adopt adds keys).
    printf 'mocaccino-bootstrap-qemu %s\n' "$(cut -d' ' -f1,2 "$RD/keys/ssh_host_ed25519_key.pub")" >>"$K/known_hosts"
    t0=$SECONDS
    vm restored-check restored typed
    shots restored-check 60 120 240 400
    until grep -qaE 'Slot [0-9]+ opened' "$W/console-restored-check.log" 2>/dev/null || ((SECONDS - t0 >= 600)) || ! kill -0 "$qemu_pid" 2>/dev/null; do sleep 2; done
    check "GRUB asked on the console and opened the restored volume ($((SECONDS - t0)) s)" grep -qaE 'Slot [0-9]+ opened' "$W/console-restored-check.log"
    asked=unknown up=no
    if wait_ssh root 420; then
        asked="no: root's SSH answered with nothing typed on the keyboard"
        up=yes
    else
        shot restored-check unanswered
        typer_after_grub restored-check 1 15 30 50 75 105 140
        if wait_ssh root 600; then
            asked="yes, it seems: root's SSH answered only after the keyboard typed (screen-restored-check-unanswered.png)"
            up=yes
        fi
        typer_stop
    fi
    echo "  the restored initramfs asked for the passphrase: $asked"
    echo "initramfs-asked: $asked" >"$W/restored-check-facts.txt"
    if [[ $up == yes ]]; then
        echo "  ok    root's SSH, $((SECONDS - t0)) s after power-on"
        on root "$SOURCE_PROBE" >"$W/probe-restored.txt" 2>&1 || true
        on root 'u=$(findmnt -no SOURCE / | sed -n "s|^/dev/mapper/luks-||p"); echo "uuid $u";
                 echo "dev $(cryptsetup status "luks-$u" | sed -n "s/^ *device: *//p")"; cat /proc/cmdline; ls -la /boot;
                 cryptsetup luksDump "$(cryptsetup status "luks-$u" | sed -n "s/^ *device: *//p")" | grep -E "^(Version|UUID)|^Key Slot";
                 for i in /boot/initramfs-*; do echo "== $i"; lsinitrd -m "$i" | tail -n 30; done; ls -la --time-style=full-iso /etc/dracut.conf.d;
                 journalctl -b -o cat | grep -iE "passphrase|cryptsetup|crypto_keyfile|crypt" | head -n 20' >>"$W/restored-check-facts.txt" 2>&1 || true
        dev=$(sed -n 's/^dev //p' "$W/restored-check-facts.txt")
        luks_keys "$W/luks-restored.txt" "$dev" restored
        check "/ is on luks-$uuid, the source's UUID, with rd.luks.uuid=$uuid on the command line" \
            sh -c "test -n '$uuid' && grep -qx 'uuid $uuid' '$W/restored-check-facts.txt' && grep -qw 'rd.luks.uuid=$uuid' '$W/restored-check-facts.txt'"
        check "luksDump: LUKS1, two key slots enabled (the passphrase's and the key file's)" \
            on root "test \"\$(cryptsetup luksDump $dev | sed -n 's/^Version:\s*//p')\" = 1 && test \"\$(cryptsetup luksDump $dev | grep -c '^Key Slot [0-7]: ENABLED')\" = 2"
        check "the passphrase opens the restored volume" on root "cryptsetup open --test-passphrase --key-file=- $dev" <"$PASS"
        check "/crypto_keyfile.bin opens it too" on root "cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin $dev </dev/null"
        cat "$W/probe-restored.txt"
        check "/boot's initramfs-* are the source's, no new one, each remade (newer than the source's)" remade "$W/probe-before.txt" "$W/probe-restored.txt"
        check "each image: dracut's crypt module, no systemd, etc/crypttab and crypto_keyfile.bin" \
            on root 'n=0; for i in /boot/initramfs-*; do [ -e "$i" ] || continue; n=$((n + 1)); m=$(lsinitrd -m "$i"); f=$(lsinitrd "$i");
                     grep -qx crypt <<<"$m" && ! grep -qx systemd <<<"$m" && grep -qE "(^|[[:space:]])etc/crypttab$" <<<"$f" &&
                     grep -qE "(^|[[:space:]])crypto_keyfile\.bin$" <<<"$f" || exit 1; done; test $n -ge 1'
        check "/boot/Initrd and /boot/bzImage: the source's links ($(fields link "$W/probe-before.txt" | tr '\n' ' '))" same link "$W/probe-before.txt" "$W/probe-restored.txt"
        check "/etc/dracut.conf.d has no zz-bko-holt-keep.conf" test "$(fields keepconf "$W/probe-restored.txt")" = 0
        check "/etc/dracut.conf.d's mtime is the source's ($(fields dracutconfd "$W/probe-before.txt"))" same dracutconfd "$W/probe-before.txt" "$W/probe-restored.txt"
        check "luet's database is the source's (sha256 and mtime), after bs1-verify listed its packages from a copy" same luetdb "$W/probe-before.txt" "$W/probe-restored.txt"
        check "no copy of luet's database left in /run on the restored system ($(fields luetcopies "$W/probe-restored.txt"))" \
            sh -c "grep -q '^luetcopies' '$W/probe-restored.txt' && ! grep -q '^luetcopies .*[^ ]' '$W/probe-restored.txt'"
        check "the passphrase is in no file of /etc, /root, /var/log or /boot" no_leak /etc /root /var/log /boot
        # The run's dump and plan, from bs1's drive.
        on root "mkdir -p /mnt/bs1-backup && mount LABEL=BKOBACKUPA /mnt/bs1-backup" || true
        on root 'cat /mnt/bs1-backup/backshot1/runs/*/layout.json' >"$W/bs1-layout.json" 2>/dev/null || true
        on root 'cat "$(ls -d /mnt/bs1-backup/backshot1/runs/*/restores/*[0-9] | tail -n 1)/plan.txt"' >"$W/bs1-plan.txt" 2>/dev/null || true
        on root 'cat /mnt/bs1-backup/backshot1/runs/*/baseline/packages.txt' >"$W/bs1-packages.txt" 2>/dev/null || true
        check "the dump: boot.initramfs.dracut_key.opens true for the root's LUKS UUID ($uuid)" dracut_key_opens "$W/bs1-layout.json" "$uuid"
        check "the dump: boot.packages filled (luet ran on its copy)" packages_filled "$W/bs1-layout.json"
        check "bs1-backup's package list: luet's, from its copy ($(grep -cE '^[^[:space:]/]+/[^[:space:]]+$' "$W/bs1-packages.txt" || true) packages)" \
            grep -qE '^[^[:space:]/]+/[^[:space:]]+$' "$W/bs1-packages.txt"
        check "the plan has no problems" sh -c "test -s '$W/bs1-plan.txt' && ! grep -q '^# Problems' '$W/bs1-plan.txt'"
        check "the plan's boot stage, in order: $(plan_boot_in_order "$W/bs1-plan.txt" || true)" plan_boot_in_order "$W/bs1-plan.txt"
        on root "umount /mnt/bs1-backup" || true
        vm_off root 'systemctl poweroff'
    else
        echo "  FAIL  the restored disk never answered on SSH (console-restored-check.log, screen-restored-check-*.png, typer-restored-check.log)"
        fails+=(restored-check-boot)
    fi
    vm_kill
    unpass
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
