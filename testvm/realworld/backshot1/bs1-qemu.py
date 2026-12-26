#!/usr/bin/env python3
"""Rehearse BackShot1 in QEMU: the real scripts, the way the laptop will run them.

Usage: bs1-qemu.py TEST_IMG GUEST_DIR TOOLS_DIR WORK_DIR [--port N] [--nic-slot2] [--reformat MOUNT=TYPE]... [--load-wipes] [--bystander] [--rolog DIR]
                   [--rest-repo URL [--rest-password FILE]] [--detach [--ssh-drop]] [--adopted] [--luks-grub] [--source-probe FILE]

TEST_IMG is an image from "make-img.sh --test".  GUEST_DIR is a UEFI test guest
(vms/ubuntu26-uefi), attached as NVMe with its writes in WORK_DIR.  TOOLS_DIR has
bko-holt and rustic-bko.  Three boots, all over SSH with the guest's key:

  source    the running guest: format the USB drive, stage, bs1-backup
  rescue    the stick, its key added by add-ssh-key.sh: wrong serial refused,
            --plan-only changes nothing, then bs1-restore
  restored  the internal disk and the drive, with the NVRAM the run left: bs1-verify
            (which checks GRUB's embedded lvmid where it has one: gentoo)

The three share one NVRAM, as a laptop's: WORK_DIR/vars.fd, a fresh store, or a
copy of GUEST_DIR/uefi-vars.fd when the guest has one and boots with Secure Boot
off (its install's: cachyos-zfs's has Limine's entry).  The source then boots
through its boot loader's own entry, as the A100 does, and bs1-restore's
load recreates that entry for the restored boot.  A source that booted
through the firmware's own entry for the disk instead (a fresh store, and
no entry of its own on a partition: manjaro) has none to recreate, so its
restored boot is given the disk first as the source's was (bootindex): it
then goes through the ESP's removable-media loader, which load renews.
Without that, OVMF's shell, ahead of the disk's entry it makes anew at
that boot, would take the boot.

With --rest-repo URL (rest:http://bs1@192.168.68.197:8432/bs1, Bigfoot's
rest-server: README.md, "Network repository") the run's repository goes to
the REST server, not the drive: the conf gets BACKUP_REPO=URL, the drive
keys/rest-password (--rest-password FILE, ~/.ssh/backshot1/rest-password
by default), and the guests reach it through slirp.  Each run makes a
repository there (URL/RUN) that nothing deletes.

The internal disk is the guest's own size.  The backup is checked to be named
/mnt/bs1-src (the tree is mounted elsewhere: --as-path) and to keep a file's
real access time (a probe in /var/tmp, looked for where the preflight's
"would back up" lines put it in the tree: KDE Linux's /var/tmp is
/@system/var/tmp there).  An ostree guest (kinoite44: docs/design/bazzite.md) then
boots its restored rollback and its default again, each checked by
"bs1-verify --boot": GRUB is pointed at the rollback by a `default` in
grubenv, since bootupd's grub.cfg never reads next_entry (grub2-reboot), and
grubenv is put back as it was.  An ABRoot guest (vanilla3:
docs/design/vanillaos.md) boots its restored other root the same way, its
master grub.cfg entry picked on GRUB's serial menu by console-keys.py (as
ht1.sh's GRUB_PICK: that grub.cfg reads `set default=N` literally), then its
default again; skipped when the baseline's other root is empty (a fresh
install never upgraded).  A SteamOS guest (steamos3: docs/design/steamos.md)
boots its restored other slot by its own holo-reboot --reboot-other, then
its default by a second one, each checked by "bs1-verify --boot".  A
systemd-sysupdate guest (gnomeos51, gnomeos51-tpm: docs/design/gnome-os.md)
boots its restored other /usr slot by `bootctl set-oneshot` (its UKI, from
the baseline's sysupdate.txt), then its default by a plain reboot, each
checked the same way.  A deepin guest (deepin-bootstrap-qemu.sh's GUEST_OUT;
docs/design/deepin.md: no ostree guest here, though /run/ostree-booted is
there) boots its restored "Rollback to ..." entry by `grub-reboot` (one shot:
GRUB clears next_entry as it reads it, as deepin's own "admin rollback" has
it), then its default, each from power off and checked the same way.  The
rollback's boot asks, in place of the login screen, whether to keep it, with
Confirm focused, and waits: so nothing is typed once the guest's sshd answers
(ssh_banner; in c4 the passphrase's next round confirmed it).  Last of all,
on overlays of the disks, that entry is booted again and confirmed by an
Enter, and the rollback must be the default after it (deepin_confirm).
It needs --luks-typed --luks-monitor (it asks through Plymouth), and is
attended: bs1-adopt gets BS1_DEEPIN_UNLOCK=no (bs1-luks, "deepin").
--deepin-unlock leaves bs1-adopt its default instead: the hands-free run,
family D, with those two options still, for the boots without the drive and
for the rollback entry, whose initrd keeps deepin's own prompt.  A guest
without encryption (deepin-bootstrap-qemu.sh --plain: its folder has no
passphrase) takes none of the three: the same boots, and nothing typed at any
but the Enter that confirms.  Deepin's graphics card is virtio-vga, the one
it was installed on (guest_vga; --vga MODEL for another): on QEMU's standard
one its desktop finds a better screen mode for GRUB, and writes grub.cfg and
its themes again at two boots, the source's and then the restored system's
(run c3).

The firmware as vm-run would give the guest (its vm-run-options): a guest
with --guest-vars FILE and Secure Boot on (no --no-secure-boot) boots with
OVMF's Secure Boot code (OVMF_CODE_4M.secboot.fd, q35 with SMM) on a copy
of its own store, the one its keys are enrolled in; and a guest with
--guest-tpm DIR gets a TPM 2.0, an swtpm on a copy of GUEST_DIR/DIR in
WORK_DIR, started for every boot (source, rescue, restored: one machine's
TPM, as the laptop's) and stopped by its PID.  A guest whose LUKS root
unlocks by that TPM (gnomeos51-tpm: bs1-adopt records it own by its TPM2
token, R12) must say UNLOCK=own at the preflight and at the restored boot,
with no recovery key prompt on the console.

A LUKS guest's passphrase (the first of GUEST_DIR's luks-keyfile,
console-passphrase, luks-passphrase, zfs-passphrase and recovery-key (GNOME
OS's), without a final newline) goes into keys/disk-passphrase.  When bs1-adopt sets the guest to
unlock from the drive (docs/design/bs1-luks-unattended.md: families S, D, E
and B; Z, ZFSBootMenu's hooks for ZFS native encryption: void-zbm-enc; S's
Ubuntu ZFS keystore, dracut hooks around the zfs module's: ubuntu2610-zfsenc;
G, Guix's GRUB and initrd: guix15-luks, with --virtio; P, booster's FIFO
key file from BackShot1's preinit: pikaos4-luks, with --virtio; R, dracut
without systemd reading rd.luks.key from GRUB's command line: gentoo-luks,
with --strip-embedded-key),
the source also:
  (a) runs bs1-adopt again, which must change nothing and remake nothing;
  (b) boots with the drive and nothing typed: "bs1-verify --unlock" must say
      UNLOCK=drive;
  (c) boots without the drive: the prompt must come (after the wait), and,
      answered, --unlock must say typed;
  (d) then boots with the drive again for the backup, whose preflight must say
      UNLOCK=drive.
The restored system boots with the drive and nothing typed, and bs1-verify
checks the unlock too; after the last restore it boots once without the
drive, which must again reach the prompt.  --luks-typed answers the source's
own first boot (and an attended run's restored boots) on the serial console
(console-boot.py), or with --luks-monitor through QEMU's monitor
(omarchy/type-luks-passphrase.py: Plymouth asks on the screen), at 25, 50
and 80 s or --luks-type-at's seconds (KDE Linux's rehearsal: none during
systemd-boot's menu, whose keys are hot keys).
--luks-grub, for GRUB that opens /boot from LUKS and asks first, on the
serial console (MocaccinoOS: docs/design/mocaccino.md): console-boot.py
answers GRUB there, and with --luks-monitor the keyboard's rounds start
only once GRUB's console says a key slot opened ("Slot N opened"), for an
initramfs that may ask again behind Plymouth; the source's first boot and
the restored boots are waited for 900 s, not 420.
--strip-embedded-key first takes a guest's own key file out of crypttab and
the initramfs (gentoo-systemd, chimera-uefi), so it asks like the A100.
--luks-delays S,S,... are the seconds after power-on at which --luks-monitor
types (default 25,50,80), until the guest's sshd answers.
--luks-off runs "bs1-adopt --luks-off" once after (a): the files must be as
before bs1-adopt, then it adopts again.
Family U (KDE Linux's global addon: kdelinux-bootstrap-qemu.sh, with
--luks-typed --luks-monitor) goes through (a)-(d) as the others; a second
bs1-adopt finds the addon with its command line already.  An attended
run's restored sysupdate boots (the other version by set-oneshot, then the
default) are each a new QEMU that types the passphrase.
--adopted: GUEST_DIR's system was adopted already, from a drive labelled
as this run's (BKOBACKUPA) with the same keys/disk-passphrase, as the
A100's KDE Linux run adopts right after V1's first boot
(kdelinux-bootstrap-qemu.sh).  The drive is made with
backshot1/keys/disk-passphrase on it, so the source's first boot opens
from it with nothing typed (--luks-typed then answers only (c) and an
attended run's restored boots); this run's first bs1-adopt is a second
one, which must change none of the LUKS files, and the source's boot must
say UNLOCK=drive.

--source-probe FILE: a shell script, run as root on the source before
"bs1-backup --preflight" and again after bs1-backup; each line it prints
goes into the log as "probe before: LINE" or "probe after: LINE", for the
caller to compare (mocaccino-bootstrap-qemu.sh: luet's database untouched
by the dump, no copy of it left in /run/bko-holt).

--nic-slot2 puts the network card in PCI slot 2, ahead of the USB controller,
where vm-run puts it (enp0s2, not enp0s4), for a guest whose firewall names
its card: mageia10's shorewall (docs/design/mageia.md, Rehearsed).

--reformat goes to bs1-restore, and so to bko-holt load: the restore makes
that filesystem as TYPE, and bs1-verify checks it is.

--load-wipes goes to bs1-restore (its --plan-only and its restore): the
script's own release and wipe are skipped and bko-holt load --erase does
them (docs/design/bs1-all.md, piece c); each restore's attempt must then
have its load-wipes file and plan.json.

--bystander attaches one more USB disk (usb-storage, serial BKOBYSTANDER)
at each rescue boot, as the Thinkpad had a second stick: WORK_DIR/
bystander.raw, 2 GiB, raw and attached as it is, its GPT holding a btrfs
labelled BKOBACKUP, an ext4, and an LVM PV of the group bkobystander (an
ext4 LV), each with a few files; made by the user (mkfs.btrfs --rootdir,
mkfs.ext4 -d, the PV written by lvm_pv).  Its sha256 is taken before the
first rescue boot; each rescue must see all of it, bs1-restore's log must
name it a bystander with its serial, neither the plan nor the log may make
it a target, bko-holt's plan must name it in a comment, its LV must be as
active after the restore as before, and after the rescue powers off the
file must have the same sha256.

--rolog DIR (docs/design/rolog.md, R4; an ABRoot guest): GUEST_DIR's qcow2
is testvm/rolog/make-dirty's overlay and DIR its records (targets.tsv: the
future root and the init LV, not cleanly unmounted, each with a marker only
its log holds).  Also checked: in the source, each target is unmounted,
still dirty and of the recorded sha256 before the preflight, after it and
after bs1-backup; no dm snapshot, loop device, COW file or mount of
bko-holt's is left after either; the dump read both with no fs_log;
bs1-backup's log shows ro-mount replaying each into a throwaway snapshot;
the snapshot holds the markers; the source's disk still passes "make-dirty
--check" once it is off (sudo); and the restored filesystems hold the
markers, the future root's also read as / of its own boot.

--detach runs phase 1 as "backshot1 phase1 --detach" does (GF3,
docs/design/gentoo-finish.md): "bs1-backup --detach", then its exit file
/run/backotter/phase1.exit polled, and RUN= read from the end of
phase1.out.  --ssh-drop also starts it through a connection that stays open,
and once phase 1 is backing up ("==== backing up" in phase1.out, before
phase1.exit) kills that connection's sshd on the guest (SIGKILL: as a
dropped link leaves it); phase 1 must still pass.

Exits 0 if all of that held.  Nothing outside WORK_DIR is written.
"""

import argparse
import base64
import datetime
import glob
import json
import importlib.util
import os
import random
import re
import shutil
import socket
import string
import struct
import subprocess
import sys
import threading
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("rw1a", os.path.join(HERE, "..", "rw1a-qemu.py"))
rw1a = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rw1a)

# The harness's drive is ext4 (mkfs.ext4 -L LABEL, below), mounted as ext4 by name:
# BusyBox's mount (EasyOS) guesses a type from the first bytes it reads
# (the A100's hybrid-ISO drive came up as iso9660, 2026-12-12).
SERIAL, LABEL = "BKOINTERNAL", "BKOBACKUPA"


def mount_drive_cmd(label=LABEL, at="/mnt/bs1-backup"):
    """The guest's shell command that has the drive at AT: mounted, tried
    for up to 30 s (a USB drive shows late), only if nothing is mounted
    there yet.  A second mount would stack on the first (the --adopted
    path's unlock() mounted it in the boot where it was mounted already,
    and bs1-luks's findmnt --target then gave two sources: KDE rehearsal,
    2026-12-13), and one umount would leave the other."""
    return (f"mkdir -p {at}; mountpoint -q {at} || "
            f"for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do mount -t ext4 LABEL={label} {at} 2>/dev/null && break; sleep 2; done; "
            f"mountpoint -q {at}")


# vm-run's Secure Boot code (secure_boot).
SECBOOT_CODE = "OVMF_CODE_4M.secboot.fd"
# Guix System (Shepherd) has neither systemctl nor poweroff: its own reboot,
# and halt, which powers off.  systemctl only where systemd is PID 1
# (bs1-common's is_systemd_booted): Nitrux's OpenRC has a stand-in.
REBOOT = "if [ \"$(cat /proc/1/comm 2>/dev/null)\" = systemd ] && command -v systemctl >/dev/null; then systemctl reboot; else reboot; fi"
POWEROFF = "if command -v poweroff >/dev/null; then poweroff; else halt; fi"
# SteamOS: the other slot's boot, by its own tool (holo-reboot on 3.9,
# steamos-reboot on 3.8), which marks the conf and reboots.
STEAMOS_OTHER = 'r=$(command -v holo-reboot || command -v steamos-reboot) && "$r" --reboot-other'
# A file whose access time the backup must keep (rustic-bko's --set-atime yes,
# with --as-path): written before bs1-backup, found in the snapshot after.
PROBE, PROBE_ATIME = "var/tmp/bs1-atime-probe", "2001-02-03 04:05:06"     # UTC
# In the guest, after PROBE_DIR=$d: when $d's mount is a bind of a
# subdirectory (FSROOT r) of a filesystem that is also mounted whole (FSROOT /)
# at m, the probe's directory under m, as PROBE_ALT.  When $d is on an overlay
# whose upper is on a disk (EasyOS's /: its session's .session/session1, which
# the tree has, not the merged /), the probe's directory under the upper.
PROBE_ALT = ('{ t=$(findmnt -no TARGET --target "$d"); s=$(findmnt -vno SOURCE --target "$d"); r=$(findmnt -no FSROOT --target "$d"); '
             'm=$(findmnt -rvno TARGET,FSROOT -S "$s" | awk -v r="$r" \'$2 == "/" && r != "/" { print $1; exit }\'); '
             '[ -z "$m" ] || echo "PROBE_ALT=${m%/}$r${d#"${t%/}"}"; '
             '[ -n "$m" ] || { o=$(findmnt -rno FSTYPE,OPTIONS --target "$d" | awk \'$1 == "overlay" { n = split($2, a, ","); '
             'for (i = 1; i <= n; i++) if (a[i] ~ /^upperdir=/) print substr(a[i], 10) }\'); '
             '[ -z "$o" ] || echo "PROBE_ALT=${o%/}${d#"${t%/}"}"; }; true; }')
# bs1-backup --preflight's "would back up (path in the backup, from):" lines
# (internal_mounts): "  TREE  <-  FROM (FSTYPE)".  The tree isn't always the
# running system's paths: KDE Linux's / is its btrfs top level, mounted at
# /system (docs/design/kde-linux.md, "One tree convention"), so its
# /var/tmp, a subvolume in @system, is /@system/var/tmp in the backup, and
# PROBE_ALT finds it at /system/@system/var/tmp.
TREE_LINE = re.compile(r"^  (/.*?)  <-  (/.*) \([^()]*\)$")


def tree_map(preflight):
    """[(path in the backup, where the running system has it)] from bs1-backup
    --preflight's output."""
    return [m.groups() for m in map(TREE_LINE.match, preflight.splitlines()) if m]


def tree_path(d, pairs):
    """D, a directory on the running system (no leading slash), as a path in
    the backup's tree (no leading slash), by the longest FROM in PAIRS that
    holds it; None if none does."""
    best = None
    for to, frm in pairs:
        f = frm.rstrip("/")
        if f"/{d}/".startswith(f + "/"):
            if best is None or len(f) > len(best[1]):
                best = (to.rstrip("/"), f)
    if best is None:
        return None
    rest = ("/" + d)[len(best[1]):]
    return (best[0] + rest).strip("/")


def probe_places(dirs, pairs):
    """Where in the snapshot to look for the probe, in order: each of DIRS
    (the probe's directory, then PROBE_ALT's) as the tree has it
    (tree_path), then as it is (the tree's paths are the running system's
    but on KDE Linux and ostree)."""
    out = []
    for d in dirs:
        for c in (tree_path(d, pairs), d):
            if c is not None and c not in out:
                out.append(c)
    return out
# EasyOS (docs/design/easyos.md; bs1-common's is_easyos): prints
# easyos-system.  Its image has no avahi-daemon (BackShot1 reaches it by its
# address, BS1_HOST), and its / is an overlay (easy.sfs under the session),
# whose disk is the working partition's, at /mnt/WKG_DEV (EASYOS_ROOT sets r
# to it, from the initrd's PUPSTATE).
EASYOS_PROBE = r"""grep -qsE "^DISTRO_NAME_NORMAL=[\"']?EasyOS[\"']?[[:space:]]*$" /etc/DISTRO_SPECS && echo easyos-system"""
EASYOS_ROOT = (r"""if grep -qsE "^DISTRO_NAME_NORMAL=[\"']?EasyOS[\"']?[[:space:]]*$" /etc/DISTRO_SPECS; then """
               r"""r=/mnt/$(sed -n "s/^WKG_DEV=[\"']\{0,1\}\([^\"'; ]*\).*/\1/p" /etc/rc.d/PUPSTATE | tail -n 1); fi; """)
# deepin 25, immutable (docs/design/deepin.md; bs1-common's is_deepin): prints
# deepin-system.  Its initramfs leaves /run/ostree-booted, but / is Roota
# itself, an ext4, not a composefs overlay over /sysroot.
DEEPIN_STATUS = "/persistent/ostree/data/status.list"
DEEPIN_PROBE = f"[ -e {DEEPIN_STATUS} ] && grep -qx ID=deepin /etc/os-release && echo deepin-system"
# Before a deepin is powered off: deepin-immutable-cleanup.service, which
# starts 5 minutes after the kernel and may be merging layers, has ended.
DEEPIN_IDLE = "for i in $(seq 120); do systemctl is-active -q deepin-immutable-cleanup.service || systemctl show -P ActiveState deepin-immutable-cleanup.service | grep -qx activating || break; sleep 5; done"
# "INDEX ID" of the entry "Rollback to ..." in deepin's grub.cfg: its place
# among the entries before the first submenu (grub-reboot's number), and the
# deployment its kernel is under (/boot/immutable/ID).
DEEPIN_ROLLBACK = r"""awk 'BEGIN { n = -1 } /^submenu / { exit }
/^menuentry / { n++; r = (index($0, "Rollback to ") > 0) }
r && /^[ \t]*linux[ \t]/ { split($2, a, "/"); if (a[3] == "immutable") print n, a[4]; exit }' /boot/grub/grub.cfg"""
# A systemd-sysupdate image (GNOME OS, KDE Linux) with no avahi-daemon,
# which bs1-adopt can't install there: prints no-avahi.
NO_AVAHI_PROBE = ("ls /usr/lib/sysupdate.d/*.transfer >/dev/null 2>&1 && ! command -v avahi-daemon >/dev/null && "
                  "! test -x /usr/sbin/avahi-daemon && echo no-avahi")
# Points GRUB at the one BLS entry whose ostree= leads to a deployment other
# than the booted one, by grubenv's `default`, and prints the entry's ID
# (ht1.sh's OSTREE_OTHER, docs/design/bazzite.md B6).
OSTREE_OTHER = r'''b=$(readlink -f "$(tr " " "\n" </proc/cmdline | sed -n "s/^ostree=//p")"); n=0; id=""
for e in /boot/loader/entries/ostree-*.conf; do
    [ -f "$e" ] || continue
    o=$(sed -n "s/^options[ \t]*//p" "$e" | tr " " "\n" | sed -n "s/^ostree=//p")
    [ -n "$o" ] && [ "$(readlink -f "$o")" != "$b" ] && { id=$(basename "$e" .conf); n=$((n + 1)); }
done
[ "$n" = 1 ] || { echo "$n BLS entries lead to a deployment other than the booted $b" >&2; exit 1; }
grub2-editenv /boot/grub2/grubenv set default="$id" && echo "$id"'''
SSH = rw1a.SSH + ["-o", "ServerAliveInterval=30"]
CONSOLE_BOOT = os.path.join(HERE, "..", "..", "console-boot.py")
# An ABRoot guest's other root (vanilla3: docs/design/vanillaos.md): its
# master grub.cfg reads `set default=N` literally, so grub-reboot can't pick
# the other entry; console-keys.py types it on GRUB's serial menu, as
# ht1.sh's GRUB_PICK does.  ABROOT_MENU: the default, then each entry's title.
CONSOLE_KEYS = os.path.join(HERE, "..", "..", "vanilla", "console-keys.py")
ABROOT_MENU = r'''sed -n "s/^set default=//p" /boot/grub/grub.cfg | head -1; sed -n "s/^menuentry \"\([^\"]*\)\".*/\1/p" /boot/grub/grub.cfg'''


def abroot_pick(menu):
    """(title, pattern, keys) for the master grub.cfg's other entry, from
    ABROOT_MENU's output, as ht1.sh's abroot_pick: its title as a regular
    expression, GRUB's one-byte Up (^) or Down (v) toward it twice (two
    entries: the second press stays there), then Enter.  Not the arrows:
    with terminal_input console serial under UEFI, OVMF's TerminalDxe and
    GRUB's serial driver both read COM1, either can take an arrow's ESC,
    and GRUB waits 100 ms for the rest (guix15, 33ff371).  None unless the
    default is 0 or 1 and there are two entries."""
    lines = [ln.strip() for ln in menu.strip().splitlines()]
    if len(lines) != 3 or lines[0].strip("\"'") not in ("0", "1"):
        return None
    d = int(lines[0].strip("\"'"))
    o = 1 - d
    keys = r"^|^|\r" if o < d else r"v|v|\r"
    return lines[1 + o], re.escape(lines[1 + o]), keys
# The entry the firmware booted through, from efivarfs (no efibootmgr needed).
NVBOOT = os.path.join(HERE, "..", "..", "holttest1d", "nvboot-efivars.sh")
TYPE_LUKS = os.path.join(HERE, "..", "..", "omarchy", "type-luks-passphrase.py")
# --luks-grub with --luks-monitor: the keyboard typer (the rest of the
# arguments) waits, up to 300 s, for GRUB's console ($1) to say a key slot
# opened, so no key lands in GRUB's own prompt; then its rounds, after these
# delays, for an initramfs that asks behind Plymouth (mocaccino-bootstrap-
# qemu.sh's typer_after_grub).
AFTER_GRUB = (r'end=$(($(date +%s) + 300)); '
              r"""until grep -qaE 'Slot [0-9]+ opened' "$1" 2>/dev/null || [ "$(date +%s)" -ge "$end" ]; do sleep 2; done; """
              r'shift; exec "$@"')
GRUB_KEYS_DELAYS = (10, 20, 30, 45, 60, 90, 120, 160)
# --strip-embedded-key: crypttab's key files become none, and leave the
# initramfs (dracut's install_items, cryptsetup-initramfs's KEYFILE_PATTERN)
# and the disk; the initramfs is remade as bko-holt load would.  Plain sh, and
# no sed -i: Chimera's is FreeBSD's.
STRIP_KEY = r'''set -e
t=/etc/crypttab
keys=$(awk '!/^[[:space:]]*#/ && NF >= 3 && $3 != "none" && $3 != "-" && $3 !~ /:/ { print $3 }' $t)
[ -n "$keys" ] || { echo "no key file in $t"; exit 1; }
awk 'BEGIN { OFS = "\t" } !/^[[:space:]]*#/ && NF >= 3 && $3 != "none" && $3 != "-" && $3 !~ /:/ { $3 = "none" } { print }' $t >$t.bs1
cat $t.bs1 >$t; rm $t.bs1
for k in $keys; do
    for f in /etc/dracut.conf.d/*.conf; do
        [ -f "$f" ] || continue
        grep -v -F "$k" "$f" >"$f.bs1" || true
        cat "$f.bs1" >"$f"; rm "$f.bs1"
    done
    rm -f "$k"
done
f=/etc/cryptsetup-initramfs/conf-hook
if [ -f $f ]; then grep -v '^KEYFILE_PATTERN=' $f >$f.bs1 || true; cat $f.bs1 >$f; rm $f.bs1; fi
if command -v mkinitcpio >/dev/null; then mkinitcpio -P
elif command -v dracut >/dev/null; then
    if [ -e /etc/gentoo-release ]; then
        for i in /boot/initramfs-*.img; do k=${i#/boot/initramfs-}; k=${k%.img}; [ ! -d /lib/modules/$k ] || dracut --force $i $k; done
    else
        for k in /lib/modules/*; do [ ! -d $k/kernel ] || dracut --force --kver ${k##*/}; done
    fi
elif command -v update-initramfs >/dev/null; then update-initramfs -u -k all
fi
cat $t'''
# What bs1-adopt's LUKS step writes, for "a second run changes nothing" and
# "--luks-off puts it back".
# Family Z's are on the ESP: ZFSBootMenu's image and the hooks beside it;
# the Ubuntu ZFS keystore's, BackShot1's dracut module.
LUKS_FILES = ("find /etc/backshot1 /etc/crypttab /etc/crypttab.initramfs /etc/dracut.conf.d /etc/mkinitcpio.conf.d /etc/default/grub "
              "/etc/initcpio /etc/initramfs-tools/hooks /etc/kernel/cmdline.d /usr/local/lib/backshot1 "
              "/usr/lib/dracut/modules.d/99backshot1 /etc/booster.yaml /boot/refind_linux.conf "
              "/boot/efi/EFI/ZBM /efi/EFI/ZBM -type f 2>/dev/null | LC_ALL=C sort | "
              "while read -r f; do echo \"$f $(sha256sum <\"$f\" | cut -c1-16)\"; done")
# The families that unlock from the drive (bs1-luks).
DRIVE_FAMILIES = ("S", "D", "E", "B", "Z", "G", "P", "R")
# --rolog (docs/design/rolog.md, R4): the dirty maker, and where bs1-backup's
# tree has each of its ABRoot targets.
MAKE_DIRTY = os.path.join(HERE, "..", "..", "rolog", "make-dirty")
ROLOG_AT = {"future": "part-future", "init": "boot/init"}
# Family U (KDE Linux: kdelinux-bootstrap-qemu.sh) unlocks from the drive
# too, by bs1-luks's global addon on the ESP, which is what a second
# bs1-adopt must leave as it is; with no initramfs to remake, it says so
# with U_UNCHANGED.
DRIVE_FAMILIES += ("U",)
U_ADDON = "/boot/loader/addons/bs1-luks.addon.efi"
LUKS_FILES = LUKS_FILES.replace(" -type f ", f" {U_ADDON} -type f ", 1)
U_UNCHANGED = "has the command line already"
# In the running guest, a line per filesystem UUID: "STATE UUID DEVICE
# MOUNTED-AT LOG SHA256", the sha256 over the whole device, as make-dirty's.
ROLOG_STATE = r'''for u in %s; do
    d=$(blkid -U "$u") || { echo "STATE $u - - nodevice -"; continue; }
    m=$(findmnt -rno TARGET -S "$d" | tr '\n' ',')
    case $(blkid -p -o value -s TYPE "$d") in
        btrfs) l=$(btrfs inspect-internal dump-super "$d" | awk '$1 == "log_root" { print ($2 != 0 ? "dirty" : "clean"); exit }') ;;
        ext*) l=$(dumpe2fs -h "$d" 2>/dev/null | grep -q '^Filesystem features:.* needs_recovery' && echo dirty || echo clean) ;;
        *) l=unknown ;;
    esac
    echo "STATE $u $d ${m:--} ${l:-unknown} $(dd if="$d" iflag=direct bs=4M status=none | sha256sum | cut -d' ' -f1)"
done'''
# What a read of a dirty log could leave behind.
ROLOG_LEFT = r'''echo "dm-snapshot: $(dmsetup ls --target snapshot | grep -v '^No devices' | awk '{ print $1 }' | tr '\n' ' ')"
echo "dm-bko: $(dmsetup ls | awk '$1 ~ /^bko/ { print $1 }' | tr '\n' ' ')"
echo "cow: $(find /run/bko-holt -name '*.cow' 2>/dev/null | tr '\n' ' ')"
echo "mounts: $(findmnt -rno TARGET,SOURCE | grep -E '^/run/(bs1-ro|bko-holt)/|/dev/mapper/bko' | tr '\n' ' ')"
echo "loop: $(losetup -a | tr '\n' ' ')"'''
# --bystander: one more USB disk at the rescue boots, which bs1-restore must
# leave alone.  As the second stick on the Thinkpad was: a btrfs labelled
# BKOBACKUP (bko-stick-backup's), and also an ext4 and an LVM PV of a group no
# guest has, with an ext4 LV, for an unscoped vgchange, mount or wipe to touch.
BYSTANDER_SERIAL, BYSTANDER_LABEL, BYSTANDER_VG = "BKOBYSTANDER", "BKOBACKUP", "bkobystander"
GUID_LINUX, GUID_LVM = "0FC63DAF-8483-4772-8E79-3D69D8477DE4", "E6D6D379-F507-44C2-A23C-238F2A3DF928"
fails = []


def rolog_targets(path):
    """make-dirty's targets.tsv: a dict per target."""
    names = ("target", "fstype", "uuid", "file", "token", "log", "bytes", "sha256", "before", "after")
    with open(path) as f:
        return [dict(zip(names, ln.rstrip("\n").split("\t"))) for ln in f if ln.strip()]


def rolog_state(sh, targets, when):
    """Each target is unmounted, still dirty and byte for byte as recorded."""
    _, out = sh.run(ROLOG_STATE % " ".join(t["uuid"] for t in targets), 900)
    got = {w[1]: w[2:] for w in (ln.split() for ln in out.splitlines()) if len(w) == 6 and w[0] == "STATE"}
    for t in targets:
        dev, at, log, sha = got.get(t["uuid"], ["?", "?", "?", "?"])
        check((at, log, sha) == ("-", "dirty", t["sha256"]),
              f"{when}: {t['target']} ({dev}) is unmounted, its log dirty, sha256 as recorded: mounted at {at}, {log}, {sha}")


def rolog_left(sh, loops=None):
    """No snapshot, COW file or mount of bko-holt's is left, and the loop
    devices are LOOPS (None: the first look).  Returns the loop devices."""
    _, out = sh.run(ROLOG_LEFT, 120)
    got = dict((ln.split(":", 1) + [""])[:2] for ln in out.splitlines() if ln.split(":", 1)[0] in ("dm-snapshot", "dm-bko", "cow", "mounts", "loop"))
    got = {k: v.strip() for k, v in got.items()}
    now = got.get("loop", "?")
    left = {k: got.get(k, "?") for k in ("dm-snapshot", "dm-bko", "cow", "mounts")}
    check(not any(left.values()) and (loops is None or now == loops) and ".cow" not in now,
          f"no dm snapshot, COW file, mount or loop device is left: {left}, loop devices: {now or 'none'}")
    return now


def lvm_crc(data):
    """LVM2's calc_crc from INITIAL_CRC: CRC-32's table, no inversions."""
    return ~zlib.crc32(data, 0xf597a6cf ^ 0xffffffff) & 0xffffffff


def lvm_uuid(rng):
    return "".join(rng.choice(string.ascii_letters + string.digits) for _ in range(32))


def lvm_dashed(u):
    return "-".join((u[:6], u[6:10], u[10:14], u[14:18], u[18:22], u[22:26], u[26:]))


def lvm_pv(img, off, size, vg, lv, rng):
    """Writes an LVM2 PV at OFF (SIZE bytes) of IMG, as pvcreate and vgcreate
    and lvcreate would leave it, without root or a loop device: the label in
    sector 1, one metadata area from 4 KiB to 1 MiB with VG's text, the
    extents from 1 MiB, 4 MiB each, all of them LV.  (LVM2's format_text
    layout.h.)  Returns the LV's (offset, size) in IMG."""
    pe_start, mda_start, extent = 1 << 20, 4096, 4 << 20
    pe_count = (size - pe_start) // extent
    pv_id, vg_id, lv_id = lvm_uuid(rng), lvm_uuid(rng), lvm_uuid(rng)
    now = int(time.time())
    text = f'''{vg} {{
id = "{lvm_dashed(vg_id)}"
seqno = 1
format = "lvm2"
status = ["RESIZEABLE", "READ", "WRITE"]
flags = []
extent_size = {extent // 512}
max_lv = 0
max_pv = 0
metadata_copies = 0

physical_volumes {{

pv0 {{
id = "{lvm_dashed(pv_id)}"
device = "/dev/bystander3"
status = ["ALLOCATABLE"]
flags = []
dev_size = {size // 512}
pe_start = {pe_start // 512}
pe_count = {pe_count}
}}
}}

logical_volumes {{

{lv} {{
id = "{lvm_dashed(lv_id)}"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = {now}
creation_host = "bs1-qemu"
segment_count = 1

segment1 {{
start_extent = 0
extent_count = {pe_count}
type = "striped"
stripe_count = 1

stripes = [
"pv0", 0
]
}}
}}
}}

}}
# Generated by bs1-qemu.py --bystander

contents = "Text Format Volume Group"
version = 1

description = ""

creation_host = "bs1-qemu"
creation_time = {now}
'''.encode() + b"\0"
    label = bytearray(512)
    label[0:8] = b"LABELONE"
    struct.pack_into("<Q", label, 8, 1)                 # this sector
    struct.pack_into("<I", label, 20, 32)               # the PV header's offset
    label[24:32] = b"LVM2 001"
    pvh = pv_id.encode() + struct.pack("<Q", size)
    pvh += struct.pack("<QQQQ", pe_start, 0, 0, 0)      # the data area, to the end
    pvh += struct.pack("<QQQQ", mda_start, pe_start - mda_start, 0, 0)
    pvh += struct.pack("<IIQQ", 2, 1, 0, 0)             # extension 2, PV_EXT_USED
    label[32:32 + len(pvh)] = pvh
    struct.pack_into("<I", label, 16, lvm_crc(bytes(label[20:])))
    mda = bytearray(512)
    mda[4:20] = b" LVM2 x[5A%r0N*>"
    struct.pack_into("<IQQ", mda, 20, 1, mda_start, pe_start - mda_start)
    struct.pack_into("<QQII", mda, 40, 512, len(text), lvm_crc(text), 0)
    struct.pack_into("<I", mda, 0, lvm_crc(bytes(mda[4:])))
    with open(img, "r+b") as f:
        f.seek(off + 512)
        f.write(label)
        f.seek(off + mda_start)
        f.write(mda)
        f.write(text)
    return off + pe_start, pe_count * extent


def make_bystander(path, env):
    """The --bystander disk: 2 GiB, raw, GPT: 1 a btrfs labelled
    BYSTANDER_LABEL, 2 an ext4, 3 an LVM PV of BYSTANDER_VG with an ext4 LV;
    each with a few files.  Made by the user, in its own directory beside
    PATH (removed after)."""
    rng = random.Random()
    tmp = path + ".d"
    shutil.rmtree(tmp, ignore_errors=True)
    files = os.path.join(tmp, "files")
    os.makedirs(os.path.join(files, "backup"))
    with open(os.path.join(files, "README"), "w") as f:
        f.write("bs1-qemu.py --bystander: bs1-restore must leave this disk byte for byte as it was.\n")
    with open(os.path.join(files, "backup", "data.bin"), "wb") as f:
        f.write(os.urandom(4 << 20))
    subprocess.run(["truncate", "-s", "2G", path], check=True)
    subprocess.run(["sfdisk", "-q", path], text=True, check=True, env=env, input=(
        "label: gpt\n"
        f"size=512MiB, type={GUID_LINUX}, name=bystander-btrfs\n"
        f"size=512MiB, type={GUID_LINUX}, name=bystander-ext4\n"
        f"type={GUID_LVM}, name=bystander-lvm\n"))
    table = json.loads(subprocess.run(["sfdisk", "-J", path], capture_output=True, text=True, check=True, env=env).stdout)
    parts = [(p["start"] * 512, p["size"] * 512) for p in table["partitiontable"]["partitions"]]
    part = os.path.join(tmp, "btrfs.img")
    subprocess.run(["truncate", "-s", str(parts[0][1]), part], check=True)
    subprocess.run(["mkfs.btrfs", "-q", "-f", "-L", BYSTANDER_LABEL, "--rootdir", files, part], check=True, env=env)
    with open(part, "rb") as src, open(path, "r+b") as dst:
        dst.seek(parts[0][0])
        shutil.copyfileobj(src, dst, 1 << 20)
    os.remove(part)
    subprocess.run(["mkfs.ext4", "-q", "-F", "-L", "bystander-ext4", "-d", files, "-E", f"offset={parts[1][0]},nodiscard",
                    path, f"{parts[1][1] // 1024}k"], check=True, env=env)
    lv_off, lv_size = lvm_pv(path, parts[2][0], parts[2][1], BYSTANDER_VG, "data", rng)
    subprocess.run(["mkfs.ext4", "-q", "-F", "-L", "bystander-lv", "-d", files, "-E", f"offset={lv_off},nodiscard",
                    path, f"{lv_size // 1024}k"], check=True, env=env)
    shutil.rmtree(tmp)


def bystander_seen(rescue):
    """At a rescue boot with --bystander: its kernel name (by its serial) and
    its LV's activation state, after checking the rescue system sees all it
    holds.  (None, None) if it isn't there."""
    _, out = rescue.run(f"lsblk -dnro NAME,SERIAL | awk '$2 == \"{BYSTANDER_SERIAL}\" {{ print $1 }}'", 30)
    names = out.split()
    check(len(names) == 1, f"the rescue system has the bystander, serial {BYSTANDER_SERIAL}: {' '.join(names) or 'none'}")
    if len(names) != 1:
        return None, None
    n = names[0]
    _, out = rescue.run(f"sudo -n sh -c 'blkid -p -o value -s LABEL /dev/{n}1; blkid -p -o value -s TYPE /dev/{n}2; "
                        f"vgs --noheadings -o vg_name,pv_count,lv_count {BYSTANDER_VG} 2>/dev/null'", 60)
    seen = out.split()
    check(seen[:5] == [BYSTANDER_LABEL, "ext4", BYSTANDER_VG, "1", "1"],
          f"the rescue system sees the bystander's btrfs {BYSTANDER_LABEL}, ext4 and VG {BYSTANDER_VG}: {' '.join(seen)}")
    _, active = rescue.run(f"sudo -n lvs --noheadings -o lv_name,lv_active {BYSTANDER_VG} 2>/dev/null", 60)
    print(f"  (the bystander is {n}; its LV: {' '.join(active.split()) or 'not listed'})", flush=True)
    return n, active.split()


def bystander_left_alone(rescue, name, active, restores):
    """After the restore: the newest attempt's log names the bystander as one,
    and neither its plan nor its log makes it a target; its LV is as active
    as before (no vgchange -an of every group)."""
    newest = f"$(ls -d {restores}/*[0-9] | tail -n 1)"
    _, log = rescue.run(f"sudo -n sh -c 'cat {newest}/restore.log'", 60)
    _, plan = rescue.run(f"sudo -n sh -c 'cat {newest}/plan.txt'", 60)
    named = re.search(rf"^[0-9:]+ bystander, left alone: {name}, .*, serial {BYSTANDER_SERIAL}$", log, re.M)
    check(named is not None, f"bs1-restore's log names {name} a bystander, with its serial: {named.group(0) if named else 'no such line'}")
    dev = rf"/dev/{name}(?:[0-9]+)?(?![a-z0-9])"     # the disk or a partition
    # Mapped to, named to load as a target, or in a command line run ("HH:MM:SS
    # $ ..." for bs1-restore's, "$ " or "+ " for load's).
    as_target = re.compile(rf"-> {dev}|--map \S*={dev}|--erase {dev}|--only-disk (/dev/)?{name}(?![a-z0-9])|"
                           rf"^(?:[0-9:]+ )?(?:[$+] )?(?:wipefs|sfdisk|sgdisk|parted|mkfs\S*|mke2fs|mkswap|dd|pvcreate|vgcreate|"
                           rf"vgchange|cryptsetup|blkdiscard|mount|zpool)\b.*{dev}", re.M)
    hits = [ln for ln in log.splitlines() if as_target.search(ln)]
    # The plan's commands and its disk lines; its notes may name it.
    hits += [ln for ln in plan.splitlines() if re.search(dev, ln) and (not ln.startswith("#") or " -> /dev/" in ln)]
    check(not hits, f"neither the plan nor the log makes {name} a target: {hits[:3] or 'none'}")
    note = [ln for ln in plan.splitlines() if ln.startswith("#") and " -> " not in ln and re.search(rf"\b{name}(?![a-z0-9])|{BYSTANDER_SERIAL}", ln)]
    check(bool(note), f"bko-holt's plan lists {name} as left alone: {note[0].strip() if note else 'no comment names it'}")
    _, now = rescue.run(f"sudo -n lvs --noheadings -o lv_name,lv_active {BYSTANDER_VG} 2>/dev/null", 60)
    check(now.split() == active, f"the bystander's LV is as active as before the restore: {' '.join(now.split()) or 'not listed'}")


def sha256_of(path):
    r = subprocess.run(["sha256sum", path], capture_output=True, text=True, check=True)
    return r.stdout.split()[0]


def check(ok, what):
    rw1a.check(ok, what, fails)


def ssh_banner(port):
    """Whether an sshd answers at PORT.  QEMU's user networking accepts
    before the guest is up, so only the banner counts."""
    try:
        with socket.create_connection(("127.0.0.1", port), 2) as s:
            s.settimeout(2)
            return s.recv(8).startswith(b"SSH-")
    except OSError:
        return False


def monitor_key(sock, key):
    """KEY pressed on the guest's keyboard, through QEMU's monitor at SOCK."""
    with socket.socket(socket.AF_UNIX) as mon:
        mon.settimeout(10)
        mon.connect(sock)
        mon.recv(4096)      # its greeting
        mon.sendall(f"sendkey {key}\n".encode())
        time.sleep(1)


class Vm:
    """A QEMU, and TYPER, which types the passphrase on its keyboard again and
    again: killed as soon as ANSWERED() says the guest is past its prompt, or
    the keys, Enter last, go to whatever has the focus by then (deepin's
    question whether to confirm a rollback: run c4)."""

    def __init__(self, cmd, log, typer=None, answered=None):
        self.out = open(log, "ab")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=self.out, stderr=subprocess.STDOUT)
        self.typer = subprocess.Popen(typer) if typer else None
        if typer and answered:
            threading.Thread(target=self.hush, args=(answered,), daemon=True).start()

    def hush(self, answered):
        while self.typer.poll() is None:
            if answered():
                self.typer.kill()
                self.typer.wait()
                return
            time.sleep(0.5)

    def stop(self):
        """TERM first: console-boot.py passes it on to its QEMU, which a KILL
        of console-boot.py would leave running."""
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=90)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        if self.typer and self.typer.poll() is None:
            self.typer.kill()
            self.typer.wait()

    def wait_off(self, timeout=180):
        try:
            self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            print("  (had to stop QEMU)", flush=True)
        self.stop()
        self.out.close()


class Ssh:
    def __init__(self, key, port, user):
        self.base = ["ssh", *SSH, "-i", key, "-p", str(port), f"{user}@127.0.0.1"]

    def run(self, command, timeout=3600):
        r = subprocess.run(["timeout", str(timeout), *self.base, command], capture_output=True, text=True, errors="replace")
        return r.returncode, r.stdout + r.stderr

    def up(self, proc, probe="true", timeout=420):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if proc.poll() is not None:
                return False
            # QEMU's user networking accepts before the guest is up: the timeout matters.
            r = subprocess.run(["timeout", "15", *self.base, probe], capture_output=True, text=True)
            if r.returncode == 0:
                return True
            time.sleep(5)
        return False

    def show(self, command, timeout=3600):
        rc, out = self.run(command, timeout)
        print(out[-6000:], flush=True)
        return rc, out

    def reboot(self, proc, timeout=420, command=REBOOT):
        """Reboots the guest (by COMMAND) and waits for its next boot: a new
        boot ID, since sshd answers for a while after `systemctl reboot`."""
        rc, old = self.run("cat /proc/sys/kernel/random/boot_id", 30)
        if rc != 0:
            return False
        self.run(command, 30)
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if proc.poll() is not None:
                return False
            rc, now = self.run("cat /proc/sys/kernel/random/boot_id", 15)
            if rc == 0 and now.strip() and now.strip() != old.strip():
                return True
            time.sleep(5)
        return False


def rollback_boots(root, vm, run, restores, host_key_is_pinned):
    """The restored ostree system's rollback booted once, then its default
    again, each checked by bs1-verify --boot against the baseline.  False if
    the guest stopped answering."""
    drive = f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"
    _, grubenv = root.run("sha256sum </boot/grub2/grubenv", 30)
    rc, out = root.run(OSTREE_OTHER, 60)
    entry = out.strip().splitlines()[-1] if out.strip() else ""
    check(rc == 0, f"GRUB is pointed at the restored rollback, entry {entry or out.strip()}")
    if rc != 0:
        return True
    root.run("umount /mnt/bs1-backup", 60)
    up = root.reboot(vm.proc)
    check(up, "the restored rollback boots and answers")
    if not up:
        return False
    # Informational: bs1-adopt writes the fixed host key into the booted
    # deployment's etc only, so the rollback may present the old one.
    print(f"  (the rollback presents the fixed host key: {'yes' if host_key_is_pinned() else 'no'})", flush=True)
    rc, out = root.show(f"{drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}")
    check(rc == 0 and "BOOT: rollback: PASS" in out, "bs1-verify --boot: the rollback is the source's")
    rc, _ = root.run("grub2-editenv /boot/grub2/grubenv unset default", 30)
    _, after = root.run("sha256sum </boot/grub2/grubenv", 30)
    check(rc == 0 and after == grubenv, "grubenv is as it was again")
    root.run("umount /mnt/bs1-backup", 60)
    up = root.reboot(vm.proc)
    check(up, "the restored default boots again")
    if not up:
        return False
    rc, out = root.show(f"{drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}; cat $(ls -d {restores}/*[0-9] | tail -n 1)/BOOTS")
    check(rc == 0 and "BOOT: default: PASS" in out, "bs1-verify --boot: then the default is the source's again")
    return True


def steamos_boots(root, vm, run, restores):
    """The restored SteamOS system's other slot booted once, by its own
    holo-reboot --reboot-other (steamos-reboot on 3.8), then its default
    again by a second one (the flag is sticky: docs/design/steamos.md,
    "Both slots bootable after a restore"), each checked by bs1-verify
    --boot against the baseline's slots.txt.  False if the guest stopped
    answering."""
    drive = f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"
    for which, said in (("other", "the restored other slot"), ("default", "then the restored default slot")):
        root.run("umount /mnt/bs1-backup", 60)
        up = root.reboot(vm.proc, command=STEAMOS_OTHER)
        check(up, f"{said} boots by reboot-other and answers")
        if not up:
            return False
        rc, out = root.show(f"{drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}"
                            + (f"; cat $(ls -d {restores}/*[0-9] | tail -n 1)/BOOTS" if which == "default" else ""))
        check(rc == 0 and f"BOOT: {which}: PASS" in out, f"bs1-verify --boot: {said} is the source's")
    return True


def sysupdate_boots(root, vm, run, restores, fresh=None):
    """The restored sysupdate image's other /usr slot booted once, by
    `bootctl set-oneshot` of its UKI (the baseline's other uki line), then
    its default again by a plain reboot (the one-shot is spent), each
    checked by bs1-verify --boot against the baseline's sysupdate.txt.
    FRESH(vm, command, name) -> (vm, up), for a restored system whose
    passphrase is typed (an attended run: KDE Linux's when family U can't
    be had): COMMAND, its reboot a power-off, and a new QEMU NAME that
    types it, since nobody types at a reboot inside the same QEMU (the
    one-shot is an EFI variable: the NVRAM file keeps it).  (vm, False if
    the guest stopped answering)."""
    drive = f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"
    rec = f"/mnt/bs1-backup/backshot1/runs/{run}/baseline/sysupdate.txt"
    _, out = root.run(f"awk '$1 == \"uki\" && / selected=no/ {{ for (i = 3; i <= NF; i++) if ($i ~ /^base=/) print substr($i, 6) }}' {rec}", 60)
    other = [x for x in out.split() if x.endswith(".efi")]
    check(len(other) == 1, f"the baseline names one other slot's UKI: {other}")
    if len(other) != 1:
        return vm, True
    for which, said, cmd in (("other", f"the restored other slot ({other[0]}, by bootctl set-oneshot)", f"bootctl set-oneshot {other[0]} && {REBOOT}"),
                             ("default", "then the restored default slot", REBOOT)):
        root.run("umount /mnt/bs1-backup", 60)
        if fresh:
            vm, up = fresh(vm, cmd.replace(REBOOT, POWEROFF), f"restored-{which}")
        else:
            up = root.reboot(vm.proc, command=cmd)
        check(up, f"{said} boots and answers")
        if not up:
            return vm, False
        rc, out = root.show(f"{drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}"
                            + (f"; cat $(ls -d {restores}/*[0-9] | tail -n 1)/BOOTS" if which == "default" else ""))
        check(rc == 0 and f"BOOT: {which}: PASS" in out, f"bs1-verify --boot: {said} is the source's")
    return vm, True


def deepin_boots(root, vm, run, restores, off, boot, typed, pinned=None, luks=True):
    """The restored deepin's "Rollback to ..." entry booted once, by
    grub-reboot, then its default again (next_entry is spent), each checked
    by bs1-verify --boot against the baseline.  Each is a power-off and
    BOOT(NAME, TYPED), not a reboot, since the passphrase is typed from
    there: always at the rollback's, whose initrd bs1-adopt doesn't remake,
    and at the default's if TYPED (an attended run); at neither without LUKS,
    where nothing asks.  PINNED() says whether the fixed host key is
    presented.  (The VM running at the end, whether it answered.)"""
    drive = f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"
    _, out = root.run(DEEPIN_ROLLBACK, 60)
    m = re.fullmatch(r"(\d+) ([0-9a-f]{64}\.\d+)", out.strip())
    check(m is not None, f"the restored grub.cfg has a rollback entry of a deployment: {out.strip() or 'none'}")
    if m is None:
        return vm, True
    n, dep = m.groups()
    rc, out = root.run(f"grub-reboot {n} && grub-editenv /boot/grub/grubenv list | grep -x next_entry={n}", 30)
    check(rc == 0, f"GRUB is pointed at the restored rollback, entry {n} ({dep}): {out.strip()}")
    if rc != 0:
        return vm, True
    for which, said, image in (("rollback", "the restored rollback", f"/boot/immutable/{dep}/vmlinuz-"), ("default", "then the restored default", "/boot/vmlinuz-")):
        off(vm, root)
        vm = boot(f"restored-{which}", luks and (typed or which == "rollback"))
        up = root.up(vm.proc)
        check(up, f"{said} boots and answers")
        if not up:
            return vm, False
        _, out = root.run("cat /proc/cmdline", 30)
        check(out.startswith(f"BOOT_IMAGE={image}"), f"GRUB booted {said}'s kernel, {image}*: {out[:140].strip()}")
        if which == "rollback" and pinned:
            print(f"  (the rollback presents the fixed host key: {'yes' if pinned() else 'no'})", flush=True)
        rc, out = root.show(f"{drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}"
                            + (f"; cat $(ls -d {restores}/*[0-9] | tail -n 1)/BOOTS" if which == "default" else ""))
        check(rc == 0 and f"BOOT: {which}: PASS" in out, f"bs1-verify --boot: {said} is the source's")
    return vm, True


# deepin's question whether to keep a rollback (dde-rollback, in place of the
# login screen) is up; then nothing answers it for WAIT s.
DEEPIN_ASKS = "for i in $(seq 60); do for c in /proc/[0-9]*/comm; do [ \"$(cat $c 2>/dev/null)\" != dde-rollback ] || exit 0; done; sleep 2; done; exit 1"
DEEPIN_ASKS_S = 60


def deepin_confirm(root, run, boot, off, typed, press, luks=True):
    """The restored deepin's rollback entry booted once more and confirmed, as
    a person would who means it: deepin waits for that for ever (its question
    has no countdown), so nothing is pressed for DEEPIN_ASKS_S s, which must
    change nothing, then PRESS() is Enter on its focused Confirm.  deepin
    reboots, and the rollback must be the default: status.list and grub.cfg
    agree, the cleanup job has run and no unit fails that didn't before the
    backup.  BOOT(NAME, TYPED, STAY): STAY ends QEMU at the guest's reboot,
    so that the next boot's passphrase can be typed: always, as the new
    default's initrd and crypttab are from before bs1-adopt, and with nothing
    typed it never answered (run c5, hands-free); without LUKS nothing asks,
    and nothing is typed.  It runs last and on overlays of its own,
    as the disks before it are the earlier checks'."""
    tools = "/mnt/bs1-backup/backshot1"
    base = f"{tools}/runs/{run}/baseline"
    drive = f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"
    vm = boot("confirm-default", luks and typed, False)
    up = root.up(vm.proc)
    check(up, "the restored default boots, before a rollback is confirmed")
    if not up:
        return vm
    _, out = root.run(DEEPIN_ROLLBACK, 60)
    m = re.fullmatch(r"(\d+) ([0-9a-f]{64}\.\d+)", out.strip())
    rc = root.run(f"grub-reboot {m.group(1)}", 30)[0] if m else 1
    check(rc == 0, f"GRUB is pointed at the rollback entry again: {out.strip() or 'none'}")
    if rc != 0:
        return vm
    off(vm, root)
    vm = boot("confirm-rollback", luks, True)
    up = root.up(vm.proc)
    check(up, "the rollback entry boots again")
    if not up:
        return vm
    rc, _ = root.run(DEEPIN_ASKS, 300)
    check(rc == 0, "deepin asks whether to keep the rollback (dde-rollback)")
    rc2, out = root.run(f"{drive} && sleep {DEEPIN_ASKS_S} && python3 {tools}/bs1-deepin visit {base}/deepin.txt; rc=$?; umount /mnt/bs1-backup; exit $rc", DEEPIN_ASKS_S + 120)
    waits = rc2 == 0 and out.strip() == "rollback"
    check(waits, f"unanswered for {DEEPIN_ASKS_S} s, it confirms nothing by itself: {out.strip()[:200]}")
    if rc != 0 or not waits:
        return vm
    press()
    try:
        vm.proc.wait(timeout=900)
        ended = True
    except subprocess.TimeoutExpired:
        ended = False
    check(ended, "Enter confirms the rollback, and deepin reboots")
    if not ended:
        return vm
    vm.wait_off()
    vm = boot("confirmed", luks, False)
    up = root.up(vm.proc)
    check(up, "the system boots after the confirmed rollback")
    if not up:
        return vm
    _, out = root.run("cat /proc/cmdline", 30)
    check(out.startswith("BOOT_IMAGE=/boot/vmlinuz-"), f"GRUB booted its default entry: {out[:140].strip()}")
    rc, _ = root.show(f"{drive} && bash -c '. {tools}/bs1-common && deepin_settle'", 1800)
    check(rc == 0, "deepin's cleanup job runs and ends there too")
    rc, _ = root.show(f"python3 {tools}/bs1-deepin confirmed-check {base}/deepin.txt", 300)
    check(rc == 0, "bs1-deepin confirmed-check: the rollback is the default now, as status.list and grub.cfg have it")
    rc, out = root.run(f"bash -c '. {tools}/bs1-common && system_settled >/dev/null 2>&1; failed_units | comm -13 {base}/failed-units.txt -'", 400)
    check(rc == 0 and not out.strip(), f"no unit fails there that didn't before the backup: {' '.join(out.split()) or 'none'}")
    rc, out = root.show(f"bash {tools}/bs1-verify --unlock", 120)
    if not luks:      # with LUKS said, not checked: whose initrd the default has now
        check(rc == 0 and "UNLOCK=none" in out, "bs1-verify --unlock: there is no LUKS volume (UNLOCK=none)")
    off(vm, root)
    return vm


P1 = "/run/backotter"


def phase1_detached(root, drop):
    """Phase 1 by "bs1-backup --detach", polled as backshot1 phase1 --detach
    polls it (GF3); with DROP, started through a connection that stays open
    and is killed on the guest (its sshd, SIGKILL) once phase 1 is backing
    up.  (exit status, the end of phase1.out)."""
    start = "bash /mnt/bs1-backup/backshot1/bs1-backup --detach"
    holder = None
    if drop:
        # $PPID: this connection's sshd on the guest.
        holder = subprocess.Popen(["timeout", "7200", *root.base, f"{start} && echo $PPID >{P1}/ssh.pid && exec sleep 7200"],
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        end = time.monotonic() + 120
        rc, pid = 1, ""
        while time.monotonic() < end and holder.poll() is None:
            time.sleep(3)
            rc, pid = root.run(f"cat {P1}/ssh.pid", 30)
            if rc == 0 and pid.strip().isdigit():
                break
        started = rc == 0 and pid.strip().isdigit()
        check(started, f"the detached phase 1 starts through a connection that stays open (its sshd {pid.strip() or 'unknown'})")
        if not started:
            if holder.poll() is None:
                holder.kill()
            print(holder.communicate()[0][-3000:], flush=True)
            return 1, ""
    else:
        rc, said = root.show(start, 120)
        check(rc == 0, "the detached phase 1 starts")
        if rc != 0:
            return rc, said
    status, dropped = "", False
    end = time.monotonic() + 5400
    while not status and time.monotonic() < end:
        time.sleep(15)
        if holder is not None and not dropped:
            _, said = root.run(f"grep -c '==== backing up' {P1}/phase1.out 2>/dev/null; test -e {P1}/phase1.exit && echo ended", 30)
            n = (said.split() or [""])[0]
            if "ended" in said:
                check(False, "the SSH drop came while phase 1 ran (it ended first)")
                dropped = True
            elif n.isdigit() and int(n) > 0:
                rc, _ = root.run(f"kill -KILL $(cat {P1}/ssh.pid)", 30)
                try:
                    holder.wait(timeout=60)
                except subprocess.TimeoutExpired:
                    holder.kill()
                    holder.wait()
                check(rc == 0 and holder.returncode != 0, f"the connection that started phase 1 is dropped while it backs up (ssh exit {holder.returncode})")
                dropped = True
        rc, out = root.run(f"cat {P1}/phase1.exit", 30)
        status = out.strip() if rc == 0 else ""
    if holder is not None:
        if holder.poll() is None:
            holder.kill()
            holder.wait()
        check(dropped, "the SSH drop happened")
    _, out = root.show(f"tail -n 40 {P1}/phase1.out", 60)
    check(status.isdigit(), f"phase1.exit says how phase 1 ended: {status or 'nothing within 90 min'}")
    return (int(status) if status.isdigit() else 1), out


def vm_run_options(guest_dir):
    """The guest's vm-run-options, as words."""
    try:
        with open(os.path.join(guest_dir, "vm-run-options")) as f:
            return f.read().split()
    except OSError:
        return []


def guest_vga(guest_dir):
    """The graphics card (QEMU's -vga) GUEST_DIR's system needs, or None for
    the default.  deepin-bootstrap-qemu.sh installs deepin on virtio-vga, and
    dde-daemon takes another card's modes for a new screen: the source's login
    then starts a search for GRUB's mode, which the restored system's first
    login ends, so grub.cfg and its themes change there with nothing wrong."""
    return "virtio" if os.path.basename(os.path.abspath(guest_dir)).startswith("deepin") else None


def option(opts, name):
    """The value of NAME in OPTS (vm-run's --guest-vars FILE), or None."""
    return opts[opts.index(name) + 1] if name in opts and opts.index(name) + 1 < len(opts) else None


def secure_boot(guest_dir):
    """Whether the guest boots with Secure Boot on its own store, as vm-run
    gives it: --guest-vars FILE, and no --no-secure-boot.  Other guests keep
    the plain code, as they always did here."""
    opts = vm_run_options(guest_dir)
    return "--uefi" in opts and "--no-secure-boot" not in opts and option(opts, "--guest-vars") is not None


def guest_passphrase(guest_dir):
    """A LUKS guest's passphrase, as the person writes theirs (no final
    newline): the first of GUEST_DIR's luks-keyfile, console-passphrase,
    luks-passphrase, zfs-passphrase and recovery-key; None without one."""
    for n in ("luks-keyfile", "console-passphrase", "luks-passphrase", "zfs-passphrase", "recovery-key"):
        src = os.path.join(guest_dir, n)
        if os.path.isfile(src):
            with open(src, "rb") as f:
                return f.read().rstrip(b"\n")
    return None


def own_nvram(guest_dir):
    """The store the source starts on: the guest's own (uefi-vars.fd, or
    --guest-vars' FILE) when it has one and boots with Secure Boot off
    (vm-run-options' --no-secure-boot: the store is OVMF_CODE_4M.fd's, as
    this one boots) or on its own store (secure_boot), else a fresh one."""
    opts = vm_run_options(guest_dir)
    own = os.path.join(guest_dir, option(opts, "--guest-vars") or "uefi-vars.fd")
    insecure = "--no-secure-boot" in opts
    return own if (insecure or secure_boot(guest_dir)) and os.path.isfile(own) else f"{rw1a.OVMF}/{rw1a.VARS}"


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img")
    ap.add_argument("guest_dir")
    ap.add_argument("tools")
    ap.add_argument("work")
    ap.add_argument("--port", type=int, default=2977)
    ap.add_argument("--virtio", action="store_true", help="the internal disk is virtio, for a guest whose initramfs has no NVMe driver")
    ap.add_argument("--bios", action="store_true", help="SeaBIOS, not OVMF")
    ap.add_argument("--nic-slot2", action="store_true", help="the network card in PCI slot 2 (enp0s2), as vm-run puts it, for a guest whose firewall names its card (mageia10's shorewall)")
    ap.add_argument("--vga", choices=("std", "virtio"), help="the graphics card, in every boot (default: virtio for a GUEST_DIR named deepin*, else QEMU's own)")
    ap.add_argument("--smaller", action="store_true", help="restore onto a blank disk 1 GiB smaller, with --fit-largest 10%%")
    ap.add_argument("--discard-on-pass", action="store_true", help="delete the disk images if it passes")
    ap.add_argument("--restores", type=int, default=1, help="how many times to restore the one backup")
    ap.add_argument("--earlier-restore", action="store_true", help="back up a system that shows it was restored once before (its /var/log/bko-holt)")
    ap.add_argument("--luks-typed", action="store_true", help="the guest asks for its LUKS passphrase at boot: answer its first boot")
    ap.add_argument("--luks-monitor", action="store_true", help="with --luks-typed: type it on the keyboard through QEMU's monitor (Plymouth: omarchy)")
    ap.add_argument("--luks-grub", action="store_true", help="with --luks-typed: GRUB asks first on the serial console (console-boot.py); with --luks-monitor the keyboard waits for GRUB's \"Slot N opened\" (mocaccino)")
    ap.add_argument("--source-probe", metavar="FILE", help="a shell script run as root on the source before the preflight and after bs1-backup; its lines logged as 'probe before: ' and 'probe after: '")
    ap.add_argument("--luks-delays", metavar="S,S,...", default="25,50,80", help="with --luks-monitor: when to type, in seconds after power-on (default 25,50,80)")
    ap.add_argument("--deepin-unlock", action="store_true", help="deepin: bs1-adopt as by default, so that the drive's key unlocks it (hands-free), not with BS1_DEEPIN_UNLOCK=no; needs --luks-typed --luks-monitor too")
    ap.add_argument("--luks-type-at", type=lambda s: tuple(float(x) for x in s.replace(",", " ").split()), metavar="'S S ...'",
                    help="with --luks-monitor: the seconds after power-on to type it at, for a boot that asks at the first prompt "
                         "(over --luks-delays when given): KDE Linux's, after systemd-boot's menu, whose keys are hot keys")
    ap.add_argument("--strip-embedded-key", action="store_true", help="first take the guest's own LUKS key file out of crypttab and its initramfs, so it asks")
    ap.add_argument("--luks-off", action="store_true", help="also check bs1-adopt --luks-off, once")
    ap.add_argument("--reformat", action="append", default=[], metavar="MOUNT=TYPE", help="restore the filesystem at MOUNT as TYPE (bko-holt load --reformat)")
    ap.add_argument("--load-wipes", action="store_true", help="bs1-restore --load-wipes: bko-holt load --erase releases and wipes the disk, not the script")
    ap.add_argument("--bystander", action="store_true", help="at each rescue boot, one more USB disk that bs1-restore must leave byte for byte as it was")
    ap.add_argument("--detach", action="store_true", help="phase 1 by bs1-backup --detach, polled, as backshot1 phase1 --detach (GF3)")
    ap.add_argument("--ssh-drop", action="store_true", help="with --detach: kill the connection that started phase 1 while it backs up")
    ap.add_argument("--rolog", metavar="DIR", help="testvm/rolog/make-dirty's records of GUEST_DIR's overlay: also check its dirty ABRoot filesystems (rolog.md R4)")
    ap.add_argument("--rest-repo", metavar="URL", help="the repository on a REST server: bs1.conf's BACKUP_REPO (rest:http(s)://USER@HOST:PORT/PATH)")
    ap.add_argument("--rest-password", metavar="FILE", default=os.path.expanduser("~/.ssh/backshot1/rest-password"),
                    help="with --rest-repo: the REST login's password, staged as keys/rest-password")
    ap.add_argument("--adopted", action="store_true",
                    help="the guest was adopted already from a drive like this run's (kdelinux-bootstrap-qemu.sh): "
                         "the drive starts with its keys/disk-passphrase, the source boots with nothing typed, "
                         "and this run's first bs1-adopt must change no LUKS file")
    a = ap.parse_args()
    if a.adopted and a.strip_embedded_key:
        ap.error("--adopted and --strip-embedded-key: an adopted guest has had its key file taken out already")
    if a.rest_repo and not (re.match(r"^rest:https?://[^/@:]+@[^/@\s]+/\S*[^/\s]$", a.rest_repo) and os.path.isfile(a.rest_password) and os.path.getsize(a.rest_password) > 0):
        sys.exit("--rest-repo: rest:http(s)://USER@HOST[:PORT]/PATH, no password and no / at its end, with the password in --rest-password FILE")
    if a.ssh_drop and not a.detach:
        ap.error("--ssh-drop needs --detach")
    if a.deepin_unlock and not (a.luks_typed and a.luks_monitor):
        ap.error("--deepin-unlock needs --luks-typed --luks-monitor")
    if not re.fullmatch(r"\d+(,\d+)*", a.luks_delays):
        ap.error("--luks-delays: seconds, like 25,50,80")
    typed_at = tuple(int(x) for x in a.luks_delays.split(","))
    os.makedirs(a.work, exist_ok=True)
    # GRUB's own unlock (its software PBKDF2 and AES) before Linux even
    # starts: a first answer takes longer.
    up_s = 900 if a.luks_grub else 420
    probe_script = None
    if a.source_probe:
        with open(a.source_probe) as f:
            probe_script = f.read()
    dirty = rolog_targets(os.path.join(a.rolog, "targets.tsv")) if a.rolog else []
    if a.rolog and sorted(t["target"] for t in dirty) != sorted(ROLOG_AT):
        sys.exit(f"--rolog: want the targets {' '.join(ROLOG_AT)} in {a.rolog}/targets.tsv")
    dev, parts = ("vda", "/dev/vda[0-9]*") if a.virtio else ("nvme0n1", "/dev/nvme0n1p*")

    def internal_disk(path, boot=False):
        if not a.virtio:
            return rw1a.nvme(path, boot)
        return ["-drive", f"if=none,id=internal,format=qcow2,file={path}",
                "-device", f"virtio-blk-pci,drive=internal,serial={SERIAL}" + (",bootindex=1" if boot else "")]

    # Family G (Guix): GRUB reads the key from the drive, through the
    # firmware's block devices.  OVMF connects only the devices QEMU's
    # bootorder names when there is one (ConnectDevicesFromQemu), so a boot
    # that gives the internal disk a bootindex gives the drive the last one
    # too, as a laptop's firmware connects its USB disks; a boot with none
    # (by the NVRAM's entry) has OVMF connect every device as it was.
    drive_bootindex = {"on": False}

    def machine(name, disks):
        if drive_bootindex["on"] and any("bootindex=" in x for d in disks for x in d):
            disks = [[x + ",bootindex=9" if x.startswith("usb-storage,") and f"serial={LABEL}" in x and "bootindex=" not in x else x for x in d]
                     for d in disks]
        cmd = rw1a.qemu(a.work, name, f"{a.work}/vars.fd", disks, a.port)
        vga = a.vga or guest_vga(a.guest_dir)
        if vga:
            # -vga, not -device: the card stays in the default one's slot,
            # and so does every device after it.
            cmd += ["-vga", vga]
        if sb and not a.bios:
            # vm-run's Secure Boot: the secboot code, which needs SMM and
            # its flash marked secure.
            i = cmd.index("-machine")
            cmd[i + 1] = "q35,smm=on"
            cmd = [x.replace(f"file={rw1a.OVMF}/{rw1a.CODE}", f"file={rw1a.OVMF}/{SECBOOT_CODE}") for x in cmd]
            cmd[i + 2:i + 2] = ["-global", "driver=cfi.pflash01,property=secure,value=on"]
        if tpm_dir:
            cmd += tpm_start(name)
        if a.nic_slot2:
            # The card in slot 2, ahead of the USB controller, as vm-run has
            # it (enp0s2, not enp0s4): mageia10's shorewall names its card
            # in interfaces, and any other card is in no zone (SSH refused).
            i = cmd.index("-netdev")
            nic = cmd[i:i + 4]
            del cmd[i:i + 4]
            nic[3] += ",addr=0x2"
            j = cmd.index("qemu-xhci,id=usb") - 1
            cmd[j:j] = nic
        if not a.bios:
            return cmd
        out, i = [], 0
        while i < len(cmd):
            if i + 1 < len(cmd) and cmd[i] in ("-drive", "-global") and "pflash" in cmd[i + 1]:
                i += 2
                continue
            out.append(cmd[i])
            i += 1
        return out

    # vm-run's firmware for the guest: Secure Boot on its own store, a TPM.
    sb = secure_boot(a.guest_dir)
    tpm_dir = None
    swtpm = {"pid": None}
    if option(vm_run_options(a.guest_dir), "--guest-tpm"):
        src = os.path.join(a.guest_dir, option(vm_run_options(a.guest_dir), "--guest-tpm"))
        if not os.path.isdir(src):
            sys.exit(f"{a.guest_dir}'s vm-run-options names the TPM state {src}, and it isn't there")
        tpm_dir = os.path.join(a.work, "tpm")
        shutil.rmtree(tpm_dir, ignore_errors=True)
        shutil.copytree(src, tpm_dir)
        print(f"  (a TPM 2.0: swtpm on a copy of {src})" + ("; Secure Boot on the guest's own store" if sb else ""), flush=True)
    elif sb:
        print("  (Secure Boot on the guest's own store)", flush=True)

    def tpm_stop():
        """The swtpm this started, by its PID (--terminate ends it when its
        QEMU disconnects; this is for one that didn't)."""
        pid, swtpm["pid"] = swtpm["pid"], None
        if pid:
            try:
                os.kill(pid, 15)
            except (ProcessLookupError, PermissionError):
                pass

    def tpm_start(name):
        """An swtpm for the next QEMU, as vm-run starts it, and its options."""
        tpm_stop()
        sock, pidf = os.path.join(a.work, "swtpm.sock"), os.path.join(a.work, "swtpm.pid")
        for f in (sock, pidf):
            if os.path.exists(f):
                os.remove(f)
        subprocess.run(["swtpm", "socket", "--tpm2", "--tpmstate", f"dir={tpm_dir}", "--ctrl", f"type=unixio,path={sock}",
                        "--terminate", "--daemon", "--pid", f"file={pidf}", "--log", f"file={a.work}/swtpm-{name}.log"], check=True)
        with open(pidf) as f:
            swtpm["pid"] = int(f.read().strip())
        return ["-chardev", f"socket,id=chrtpm,path={sock}", "-tpmdev", "emulator,id=tpm0,chardev=chrtpm", "-device", "tpm-tis,tpmdev=tpm0"]

    guest = [g for g in glob.glob(os.path.join(a.guest_dir, "*.qcow2")) if "overlay" not in os.path.basename(g)]
    if len(guest) != 1:
        sys.exit(f"want one qcow2 in {a.guest_dir}, found {guest}")
    key = os.path.join(a.guest_dir, "id_ed25519")
    w = a.work
    internal, drive_raw, drive, stick_raw, stick, vars_file = (f"{w}/internal.qcow2", f"{w}/drive.raw", f"{w}/drive.qcow2", f"{w}/stick.img", f"{w}/stick.qcow2", f"{w}/vars.fd")
    shutil.copy(own_nvram(a.guest_dir) if not a.bios else f"{rw1a.OVMF}/{rw1a.VARS}", vars_file)
    # The source's real size: the dump and the restore see the disk the guest
    # has (and with --smaller, losing 1 GiB takes more than slack).
    guest_size = json.loads(subprocess.run(["qemu-img", "info", "--output=json", guest[0]], capture_output=True, text=True, check=True).stdout)["virtual-size"]
    rw1a.overlay(internal, guest[0], str(guest_size))
    # Partitioned and formatted here: a guest fresh from its installer may have
    # neither sfdisk (Alpine) nor mkfs.ext4 (AerynOS).
    env = {**os.environ, "PATH": os.environ["PATH"] + ":/usr/sbin:/sbin"}
    subprocess.run(["truncate", "-s", "40G", drive_raw], check=True)
    subprocess.run(["sfdisk", "-q", "--label", "gpt", drive_raw], input=",,L\n", text=True, check=True, env=env)
    # --adopted: the drive the guest was adopted from had its passphrase at
    # backshot1/keys/disk-passphrase (family U's addon names that path and
    # LABEL): this one has it too from the start, as the A100's drive keeps it.
    populate = []
    if a.adopted:
        pw = guest_passphrase(a.guest_dir)
        if pw is not None:
            tree = f"{w}/drive.d"
            shutil.rmtree(tree, ignore_errors=True)
            os.makedirs(f"{tree}/backshot1/keys")
            os.chmod(tree, 0o755)
            os.chmod(f"{tree}/backshot1", 0o755)
            os.chmod(f"{tree}/backshot1/keys", 0o700)
            fd = os.open(f"{tree}/backshot1/keys/disk-passphrase", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(fd, "wb") as out:
                out.write(pw)
            populate = ["-d", tree]
    subprocess.run(["mkfs.ext4", "-q", "-F", "-L", LABEL, "-E", "offset=1048576", *populate, drive_raw, "39G"], check=True, env=env)
    if populate:
        shutil.rmtree(populate[1])
    rw1a.overlay(drive, drive_raw, "40G", "raw")
    # Raw and attached as it is, no overlay: any write the rescue makes to it
    # changes the file.  Made first, so a host without mkfs.btrfs fails now.
    bystander = f"{w}/bystander.raw"
    if a.bystander:
        make_bystander(bystander, env)
    usb_bystander = ["-drive", f"if=none,id=bystander,format=raw,file={bystander}",
                     "-device", f"usb-storage,bus=usb.0,drive=bystander,serial={BYSTANDER_SERIAL}"] if a.bystander else None
    shutil.copy(a.img, stick_raw)
    keys = f"{w}/keys"
    os.makedirs(keys, exist_ok=True)
    subprocess.run([os.path.join(HERE, "make-keys")], check=True, env={**os.environ, "BS1_KEYS": keys})
    client, host_key = f"{keys}/id_ed25519", f"{keys}/ssh_host_ed25519_key"
    with open(f"{host_key}.pub") as f:
        host_blob = f.read().split()[1]
    subprocess.run([os.path.join(HERE, "..", "..", "..", "stick", "add-ssh-key.sh"), "--host-key", host_key, stick_raw, f"{client}.pub"], check=True)
    rw1a.overlay(stick, stick_raw, "16G", "raw")
    usb_drive = rw1a.usb("drive", drive, LABEL)

    def host_key_is_pinned():
        r = subprocess.run(["ssh-keyscan", "-T", "10", "-t", "ed25519", "-p", str(a.port), "127.0.0.1"], capture_output=True, text=True)
        return host_blob in r.stdout

    # The guest's LUKS passphrase, as the person writes theirs: no final newline.
    passfile = None
    pw = guest_passphrase(a.guest_dir)
    if pw is not None:
        passfile = f"{w}/disk-passphrase"
        with open(passfile, "wb") as out:
            out.write(pw)
        os.chmod(passfile, 0o600)
    if (a.luks_typed or a.strip_embedded_key) and not passfile:
        sys.exit(f"{a.guest_dir} has no luks-keyfile, console-passphrase, luks-passphrase, zfs-passphrase or recovery-key")
    mount_drive = mount_drive_cmd()

    def boot(name, disks, typed=False, delays=None, pick=None, stay=False):
        """A QEMU of the guest; typed: its LUKS prompt is answered, on the
        serial console or (--luks-monitor) on the keyboard after DELAYS s
        (--luks-type-at's, else --luks-delays').
        pick: (PATTERN, KEYS), typed on the serial console when PATTERN shows
        (console-keys.py: an ABRoot guest's other GRUB entry).
        stay: QEMU ends at the guest's reboot, and has its monitor at
        monitor-NAME.sock, typed or not."""
        cmd, log = machine(name, disks), f"{w}/console-{name}.log"
        sock = f"{w}/monitor-{name}.sock"
        if stay or (typed and a.luks_monitor):
            cmd[cmd.index("-monitor") + 1] = f"unix:{sock},server,nowait"
        if stay:
            cmd.append("-no-reboot")
        if pick:
            pw = ["--passphrase", passfile] if typed and passfile and not a.luks_monitor else []
            return Vm([sys.executable, CONSOLE_KEYS, *pw, log, pick[0], pick[1], "--", *cmd], f"{w}/console-{name}.wrapper.log")
        if not typed:
            return Vm(cmd, log)
        print(f"  ({name}: the passphrase is typed when asked)", flush=True)
        if a.luks_monitor:
            if a.luks_grub:
                # GRUB on the serial console first, then the keyboard.
                typer = ["sh", "-c", AFTER_GRUB, "sh", log, sys.executable, TYPE_LUKS, sock, passfile, *map(str, GRUB_KEYS_DELAYS)]
                return Vm([sys.executable, CONSOLE_BOOT, log, passfile, "--", *cmd], f"{w}/console-{name}.wrapper.log", typer, lambda: ssh_banner(a.port))
            delays = delays or a.luks_type_at or typed_at
            return Vm(cmd, log, [sys.executable, TYPE_LUKS, sock, passfile, *map(str, delays)], lambda: ssh_banner(a.port))
        return Vm([sys.executable, CONSOLE_BOOT, log, passfile, "--", *cmd], f"{w}/console-{name}.wrapper.log")

    deepin = False

    def off(vm, sh):
        if deepin:
            sh.run(DEEPIN_IDLE, 700)
        sh.run("umount /mnt/bs1-backup 2>/dev/null; " + POWEROFF, 60)
        vm.wait_off()

    def failed(vm):
        vm.stop()
        tpm_stop()
        print("FAILED: " + "; ".join(fails), flush=True)
        return 1

    def recovery_prompted(name):
        """Whether a boot's console shows systemd's LUKS prompt (GNOME OS:
        "Please enter recovery key for disk root:"; a passphrase's too)."""
        try:
            with open(f"{w}/console-{name}.log", "rb") as f:
                t = f.read().decode(errors="replace")
        except OSError:
            return False
        return re.search(r"Please enter (recovery key|passphrase) for disk", t) is not None

    def typed_boot(vm, command, name):
        """COMMAND (which powers the restored system off), then NAME booted
        anew from the disk and the drive, its passphrase typed: (vm, up)
        (sysupdate_boots' FRESH)."""
        root.run(command, 60)
        vm.wait_off()
        vm = boot(name, [internal_disk(internal, a.bios or by_firmware), usb_drive], True)
        return vm, root.up(vm.proc)

    def abroot_boots(vm, disks, run, restores, typed):
        """The restored ABRoot system's other root, its master grub.cfg
        entry picked on GRUB's serial menu, then its default again, each
        checked by bs1-verify --boot against the baseline's abroot.txt.
        (The VM running at the end, whether it answered.)"""
        rc, out = root.run(f"grep -c '^root .* empty=yes ' /mnt/bs1-backup/backshot1/runs/{run}/baseline/abroot.txt", 30)
        if out.strip().splitlines()[-1:] != ["0"]:
            print(f"  (the other root is empty or unrecorded ({out.strip()}): not booted)", flush=True)
            if dirty:
                check(False, "--rolog needs the other root booted")
            return vm, True
        _, menu = root.run(ABROOT_MENU, 30)
        pick = abroot_pick(menu)
        check(pick is not None, f"the restored master grub.cfg has a default of 0 or 1 and two entries: {' | '.join(menu.split(chr(10)))}")
        if pick is None:
            return vm, True
        title = pick[0]
        off(vm, root)
        vm = boot("restored-other", disks, typed, pick=pick[1:])
        up = root.up(vm.proc)
        check(up, f"the restored \"{title}\" boots, picked on GRUB's serial menu, and answers")
        if not up:
            return vm, False
        try:
            with open(f"{w}/console-restored-other.log", errors="replace") as f:
                typed_it = "console-keys.py: typed" in f.read()
        except OSError:
            typed_it = False
        check(typed_it, f"GRUB's menu showed \"{title}\" on the serial console, and it was picked")
        rc, out = root.show(f"{mount_drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}")
        check(rc == 0 and "BOOT: other: PASS" in out, f"bs1-verify --boot: the restored \"{title}\" is the source's other root")
        for t in (t for t in dirty if t["target"] == "future"):
            _, out = root.run(f"findmnt -vno UUID /; cat /{t['file']}", 60)
            check(out.split() == [t["uuid"], t["token"]], f"the restored other root, booted as /, holds /{t['file']} with its token: {' '.join(out.split())}")
        off(vm, root)
        vm = boot("restored-default", disks, typed)
        up = root.up(vm.proc)
        check(up, "the restored default root boots again")
        if not up:
            return vm, False
        rc, out = root.show(f"{mount_drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --boot {run}; cat $(ls -d {restores}/*[0-9] | tail -n 1)/BOOTS")
        check(rc == 0 and "BOOT: default: PASS" in out, "bs1-verify --boot: then the default root is the source's again")
        return vm, True

    print("== source: the running guest", flush=True)
    # --adopted: the drive opens it, nothing typed (checked below: UNLOCK=drive).
    vm = boot("source", [internal_disk(internal, True), usb_drive], a.luks_typed and not a.adopted)
    root = Ssh(key, a.port, "root")
    if not root.up(vm.proc, timeout=up_s):
        vm.stop()
        sys.exit("the source guest never answered")
    if a.strip_embedded_key:
        print("== the guest's own LUKS key file out, so it asks as the A100 does", flush=True)
        rc, _ = root.show(STRIP_KEY, 1800)
        check(rc == 0, "the guest's key file is out of crypttab and the initramfs")
        if fails:
            return failed(vm)
        off(vm, root)
        vm = boot("source-typed", [internal_disk(internal, True), usb_drive], True)
        if not root.up(vm.proc):
            vm.stop()
            sys.exit("the source guest, its key file out, never answered with the passphrase typed")
    _, host = root.run("cat /proc/sys/kernel/hostname")
    # Up to the first dot, as bs1-common's this_host reads it: Slackware's
    # rc.M gives the kernel /etc/HOSTNAME's fully qualified name.
    host = host.strip().splitlines()[-1].split(".")[0]
    _, out = root.run(DEEPIN_PROBE, 30)
    deepin = "deepin-system" in out
    rc, _ = root.show(f"{mount_drive} && mkdir -p /mnt/bs1-backup/backshot1/bin /mnt/bs1-backup/backshot1/runs; rc=$?; . /etc/os-release; echo $PRETTY_NAME; exit $rc")
    check(rc == 0, "the source guest mounts the backup drive")
    if fails:
        return failed(vm)
    conf = f"{w}/bs1.conf"
    with open(conf, "w") as f:
        f.write(f"SOURCE_HOST={host}\nINTERNAL_SERIAL={SERIAL}\nBACKUP_LABEL={LABEL}\n")
        if a.rest_repo:
            f.write(f"BACKUP_REPO={a.rest_repo}\n")
    scp = ["scp", "-q", *SSH, "-i", key, "-P", str(a.port)]
    names = [os.path.join(HERE, f"bs1-{n}") for n in ("common", "backup", "restore", "verify", "manifest", "ostree", "abroot", "steamos", "sysupdate", "adopt", "luks", "unlock-key", "list", "efi", "rustic")]
    names.append(os.path.join(HERE, "bs1-deepin"))
    names.append(os.path.join(HERE, "bs1-layout"))
    names.append(os.path.join(HERE, "..", "..", "ostree_paths.py"))      # bs1-manifest's and bs1-ostree's
    names.append(os.path.join(HERE, "..", "..", "holttest1d", "judge.py"))  # bs1-layout's; and bs1-manifest's, on KDE Linux
    subprocess.run([*scp, *names, conf, f"root@127.0.0.1:/mnt/bs1-backup/backshot1/"], check=True)
    subprocess.run([*scp, f"{a.tools}/bko-holt", f"{a.tools}/rustic-bko", "root@127.0.0.1:/mnt/bs1-backup/backshot1/bin/"], check=True)
    root.run("mkdir -m 700 /mnt/bs1-backup/backshot1/keys; chmod 755 /mnt/bs1-backup/backshot1/bs1-* /mnt/bs1-backup/backshot1/bin/*")
    subprocess.run([*scp, f"{client}.pub", "root@127.0.0.1:/mnt/bs1-backup/backshot1/keys/authorized_keys"], check=True)
    subprocess.run([*scp, host_key, f"{host_key}.pub", "root@127.0.0.1:/mnt/bs1-backup/backshot1/keys/"], check=True)
    # A LUKS guest: its passphrase is what load formats with, and what the
    # restored system unlocks with from the drive.
    if passfile:
        subprocess.run([*scp, passfile, "root@127.0.0.1:/mnt/bs1-backup/backshot1/keys/disk-passphrase"], check=True)
    # A network repository: the REST login's password, 600 before a byte
    # is in it, over SSH's stdin.
    if a.rest_repo:
        with open(a.rest_password, "rb") as pw:
            r_ = subprocess.run(["ssh", *SSH, "-i", key, "-p", str(a.port), "root@127.0.0.1",
                                 "umask 077 && cat >/mnt/bs1-backup/backshot1/keys/rest-password && chmod 600 /mnt/bs1-backup/backshot1/keys/rest-password"],
                                stdin=pw)
        check(r_.returncode == 0, "the REST login's password is on the drive (keys/rest-password)")
    adopt = ("BS1_DEEPIN_UNLOCK=no " if deepin and not a.deepin_unlock else "") + "sh /mnt/bs1-backup/backshot1/bs1-adopt"
    _, luks_before = root.run(LUKS_FILES, 60)
    rc, adopt_out = root.show(adopt, 3600)
    check(rc == 0, "bs1-adopt passes")
    _, luks_after_first = root.run(LUKS_FILES, 60)
    check(host_key_is_pinned(), "the installed system presents the fixed host key")
    root = Ssh(client, a.port, "root")
    check(root.run("true", 30)[0] == 0, "the BackShot1 key logs in as root")
    _, family = root.run(". /etc/backshot1/luks-unlock 2>/dev/null && echo \"$family\"", 30)
    family = family.strip()
    print(f"  (LUKS: {family or 'not adopted, or no LUKS'})", flush=True)
    drive_bootindex["on"] = family == "G"
    if deepin and passfile:
        check(family == ("D" if a.deepin_unlock else "A"), f"bs1-adopt leaves deepin {'to the drive (D)' if a.deepin_unlock else 'attended (A)'}: {family}")
        if fails:
            return failed(vm)

    def volumes(out):
        """bs1-verify --unlock's volume lines: {NAME: HOW}."""
        return dict(m.groups() for m in re.finditer(r"^  (\S+) (\S+)$", out, re.M))

    def unlock(sh, local=False):
        """bs1-verify --unlock's output; local: from a copy of the scripts in
        /run, for a boot without the drive."""
        if local:
            sh.run("mkdir -p /run/bs1-check", 30)
            subprocess.run(["scp", "-q", *SSH, "-i", client, "-P", str(a.port), *[os.path.join(HERE, f"bs1-{n}") for n in ("common", "verify")],
                            conf, "root@127.0.0.1:/run/bs1-check/"], check=True)
            return sh.show("bash /run/bs1-check/bs1-verify --unlock", 120)
        return sh.show(f"{mount_drive} && bash /mnt/bs1-backup/backshot1/bs1-verify --unlock", 120)

    if a.adopted and passfile:
        # Adopted before this run (kdelinux-bootstrap-qemu.sh, on V1, before
        # the update): this boot's /etc (V2's layer, there by the update)
        # has the record, the ESP the addon, so the bs1-adopt above was a
        # second one, and the drive opened this boot.
        print("== adopted before: this run's bs1-adopt was a second one", flush=True)
        unchanged = "unchanged; the initramfs isn't remade" in adopt_out or (family == "U" and U_UNCHANGED in adopt_out)
        check(family in DRIVE_FAMILIES and unchanged and luks_after_first == luks_before,
              f"bs1-adopt found the guest adopted (family {family or 'none'}) and changed no LUKS file")
        if luks_after_first != luks_before:
            print(f"  before:\n{luks_before}\n  after:\n{luks_after_first}", flush=True)
        rc, out = unlock(root)
        check(rc == 0 and "UNLOCK=drive" in out, "the source's boot, nothing typed: bs1-verify --unlock says UNLOCK=drive")
        if fails:
            return failed(vm)

    if family in DRIVE_FAMILIES:
        print("== LUKS (a): bs1-adopt again changes nothing", flush=True)
        _, sums = root.run(LUKS_FILES, 60)
        rc, out = root.show(adopt, 3600)
        _, sums2 = root.run(LUKS_FILES, 60)
        unchanged = "unchanged; the initramfs isn't remade" in out or (family == "U" and U_UNCHANGED in out)
        check(rc == 0 and unchanged and sums == sums2, "a second bs1-adopt changes nothing and remakes nothing")
        if a.luks_off:
            rc, _ = root.show("sh /mnt/bs1-backup/backshot1/bs1-adopt --luks-off", 3600)
            _, now = root.run(LUKS_FILES, 60)
            check(rc == 0 and now == luks_before, "bs1-adopt --luks-off puts back the files as they were before bs1-adopt")
            if now != luks_before:
                print(f"  before:\n{luks_before}\n  after --luks-off:\n{now}", flush=True)
            rc, _ = root.show(adopt, 3600)
            check(rc == 0, "bs1-adopt again, after --luks-off")
        if fails:
            return failed(vm)
        off(vm, root)
        print("== LUKS (b): a boot with the drive, nothing typed", flush=True)
        vm = boot("source-drive", [internal_disk(internal, True), usb_drive])
        up = root.up(vm.proc, timeout=300)
        check(up, "the source boots with the drive, unlocked by its key, and answers within 5 min")
        if up:
            rc, out = unlock(root)
            check(rc == 0 and "UNLOCK=drive" in out, "bs1-verify --unlock: UNLOCK=drive")
        if fails:
            return failed(vm)
        off(vm, root)
        print("== LUKS (c): a boot without the drive asks, after the wait", flush=True)
        vm = boot("source-nodrive", [internal_disk(internal, True)], True, (75, 105, 135))
        up = root.up(vm.proc, timeout=600)
        check(up, "the source boots without the drive, its passphrase typed at the prompt")
        if up:
            rc, out = unlock(root, local=True)
            v = volumes(out)
            check("UNLOCK=attended" in out and v and "drive" not in v.values(), f"bs1-verify --unlock: typed, not the drive: {v}")
        if fails:
            return failed(vm)
        root.run(POWEROFF, 60)
        vm.wait_off()
        print("== LUKS (d): with the drive again, for the backup", flush=True)
        vm = boot("source-backup", [internal_disk(internal, True), usb_drive])
        up = root.up(vm.proc, timeout=300)
        check(up, "the source boots with the drive again")
        if up:
            rc, _ = root.show(mount_drive, 60)
            check(rc == 0, "the source guest mounts the backup drive again")
        if fails:
            return failed(vm)

    def source_probe(when):
        """--source-probe's script on the source, its lines logged."""
        if probe_script is None:
            return
        _, out = root.run(probe_script, 300)
        for ln in out.splitlines():
            print(f"probe {when}: {ln}", flush=True)

    def mdns_up():
        end = time.monotonic() + 60
        while time.monotonic() < end:
            if root.run("cat /proc/[0-9]*/comm 2>/dev/null | grep -q '^avahi-daemon'", 30)[0] == 0:
                return True
            time.sleep(3)
        print(root.run("for p in /proc/[0-9]*; do echo \"$(cat $p/comm 2>/dev/null): $(tr '\\0' ' ' <$p/cmdline 2>/dev/null)\"; done | grep -iE 'avahi|dbus'", 30)[1], flush=True)
        return False

    _, easyos = root.run(EASYOS_PROBE, 30)
    easyos = "easyos-system" in easyos
    # A sysupdate image with no avahi-daemon (bs1-adopt: "mDNS skipped"):
    # reached by its address, as EasyOS.  KDE Linux's image has avahi-daemon,
    # enabled by its preset (00-kde-linux.preset): it is checked as elsewhere.
    _, no_avahi = root.run(NO_AVAHI_PROBE, 30)
    no_avahi = "no-avahi" in no_avahi
    if easyos:
        print("  (no mDNS: EasyOS has no avahi-daemon; BackShot1 reaches it by its address, BS1_HOST, as this run does by 127.0.0.1)", flush=True)
    elif no_avahi:
        print("  (no mDNS: this sysupdate image has no avahi-daemon; BackShot1 reaches it by its address, as this run does by 127.0.0.1)", flush=True)
    else:
        check(mdns_up(), "avahi-daemon is running")
    if fails:
        return failed(vm)
    # Whether the source booted through an entry of its own (one on a
    # partition: HD()), which the restore recreates, or the firmware's.
    by_firmware = False
    if not a.bios:
        with open(NVBOOT, "rb") as f:
            script = base64.b64encode(f.read()).decode()
        _, nv = root.run(f"echo {script} | base64 -d | sh", 60)
        nv = nv.strip().splitlines()[-1] if nv.strip() else ""
        by_firmware = nv.startswith("Boot") and "HD(" not in nv
        print(f"the source booted through {nv or '(unknown)'}" + ("; the firmware's own entry, so the restored boot gets the disk first too" if by_firmware else ""), flush=True)
    if a.earlier_restore:
        root.run("mkdir -p /var/log/bko-holt; echo '==== stage boot done' >/var/log/bko-holt/load.log")
    _, ostree = root.run("test -e /run/ostree-booted && echo ostree-booted", 30)
    ostree = "ostree-booted" in ostree and not deepin
    _, abroot = root.run("test -e /usr/share/abroot/abroot.json && echo abroot-system", 30)
    abroot = "abroot-system" in abroot
    _, steamos = root.run("grep -qx ID=steamos /etc/os-release && echo steamos-system", 30)
    steamos = "steamos-system" in steamos
    _, sysupdate = root.run("grep -q '^IMAGE_VERSION=' /etc/os-release && ls /usr/lib/sysupdate.d/*.transfer >/dev/null 2>&1 && echo sysupdate-system", 30)
    sysupdate = "sysupdate-system" in sysupdate
    # Not on a /var/tmp in RAM, which isn't in the backup.
    # By its real directory: PCLinuxOS's /var/tmp is a link to /tmp, on /.
    # A directory bound from a subdirectory of a filesystem mounted elsewhere
    # whole (SteamOS: /var/tmp from home's .steamos/offload/var/tmp) is an
    # empty mount point in the tree, which binds each filesystem alone: the
    # probe is then also looked for at that path (PROBE_ALT), under the whole
    # filesystem's mount point.
    rc, out = root.run(f"d=$(readlink -f /{os.path.dirname(PROBE)}) && p=$d/{os.path.basename(PROBE)} && findmnt -no FSTYPE --target $d | grep -qvx tmpfs && "
                       f"echo probe >$p && TZ=UTC touch -a -d '{PROBE_ATIME}' $p && echo PROBE_DIR=$d && " + PROBE_ALT, 30)
    probe_dir = next((ln[10:].strip().strip("/") for ln in out.splitlines() if ln.startswith("PROBE_DIR=")), None)
    probe_alt = next((ln[10:].strip().strip("/") for ln in out.splitlines() if ln.startswith("PROBE_ALT=")), None)
    probe = rc == 0 and probe_dir is not None
    loops = None
    if dirty:
        print("== rolog: the dirty filesystems, before the preflight", flush=True)
        rolog_state(root, dirty, "before the preflight")
        loops = rolog_left(root)
    source_probe("before")
    rc, out = root.show("bash /mnt/bs1-backup/backshot1/bs1-backup --preflight")
    check(rc == 0, "bs1-backup --preflight passes")
    if dirty:
        rolog_state(root, dirty, "after the preflight")
        rolog_left(root, loops)
    mode = next((ln[7:].strip() for ln in out.splitlines() if ln.startswith("UNLOCK=")), None)
    tree = tree_map(out)
    if family in DRIVE_FAMILIES:
        check(mode == "drive", f"the preflight says UNLOCK=drive: {mode}")
    elif family == "own":
        check(mode == "own", f"the preflight says UNLOCK=own: {mode}")
    elif deepin and passfile:
        check(mode == "attended", f"the preflight says UNLOCK=attended: {mode}")
    # Own by a TPM2 token: this boot's journal said so (unlock_mode), and
    # nothing asked on the console.
    _, own_rec = root.run(". /etc/backshot1/luks-unlock 2>/dev/null && echo \"$own\"", 30)
    tpm_own = ":tpm2" in own_rec
    if tpm_own:
        check("TPM2 token at this boot" in out, "the preflight's unlock line says the TPM2 token opened the root at this boot")
        check(not recovery_prompted("source"), "no recovery key prompt on the source's console: the TPM unsealed")
    # An attended run's restored boots need the passphrase typed.
    typed_restore = mode == "attended" and a.luks_typed
    if a.detach:
        rc, out = phase1_detached(root, a.ssh_drop)
    else:
        rc, out = root.show("bash /mnt/bs1-backup/backshot1/bs1-backup")
    check(rc == 0, "bs1-backup passes")
    run = next((ln[4:].strip() for ln in out.splitlines() if ln.startswith("RUN=")), None)
    check(run is not None, "bs1-backup names its run")
    if run:
        r = f"/mnt/bs1-backup/backshot1/runs/{run}"
        # The run's repository, on the drive or the REST server (repo-url),
        # by bs1-rustic, which adds the REST login's password.
        rustic = (f"/mnt/bs1-backup/backshot1/bs1-rustic -r \"$(head -n 1 {r}/repo-url 2>/dev/null || echo {r}/repo)\""
                  f" --password-file {r}/repo-password --no-progress --no-cache")
        rc, out = root.run(f"{rustic} snapshots --json 2>/dev/null", 300)
        try:
            # Grouped ({"group_key", "snapshots"}) unless nothing groups them.
            items = json.loads(out)
            paths = [p for g in items for sn in (g["snapshots"] if "snapshots" in g else [g]) for p in sn.get("paths", [])]
        except (ValueError, TypeError, AttributeError, IndexError, KeyError):
            paths = out.strip().splitlines()[-3:]
        # Raw volumes' images (rawvol_merge) add their own paths to it.
        check(paths[:1] == ["/mnt/bs1-src"] and all(p.startswith("/mnt/bs1-src/.bko-holt/raw/") for p in paths[1:]),
              f"the snapshot is named /mnt/bs1-src, not where the tree is mounted: {paths}")
        if probe:
            where, missed = "", []
            places = probe_places([probe_dir] + ([probe_alt] if probe_alt else []), tree)
            for d in places:
                rc, out = root.run(f"{rustic} cat tree latest:/mnt/bs1-src/{d} 2>/dev/null", 300)
                try:
                    node = next(n for n in json.loads(out)["nodes"] if n["name"] == os.path.basename(PROBE))
                    atime = node.get("atime") or ""
                    if d != probe_dir:
                        where = f" (at /{d} in the backup: /{probe_dir} here)"
                    break
                except (ValueError, StopIteration, KeyError, TypeError):
                    missed.append(f"/{d}: {out.strip()[-120:] or 'nothing'}")
                    atime = f"(no node at {'; '.join(missed)})"
            want = datetime.datetime.fromisoformat(PROBE_ATIME).replace(tzinfo=datetime.timezone.utc)
            try:
                # Whole seconds: the fraction may have more digits than Python reads.
                kept = datetime.datetime.fromisoformat(re.sub(r"\.[0-9]+", "", atime).replace("Z", "+00:00")) == want
            except ValueError:
                kept = False
            check(kept, f"the backup keeps a file's real access time (--set-atime yes): {atime}{where}")
        else:
            print("  (no access-time probe: /var/tmp is in RAM)", flush=True)
        if dirty:
            print("== rolog: what bs1-backup did with the dirty filesystems", flush=True)
            _, out = root.run(f"grep -E 'bko-holt ro-mount|replayed into|/run/bs1-ro/' {r}/run.log", 120)
            print(out, flush=True)
            for t in dirty:
                at = f"/run/bs1-ro/{ROLOG_AT[t['target']]}"
                said = [ln for ln in out.splitlines() if ln.startswith("bko-holt ro-mount: ") and f" at {at}: " in ln]
                check(len(said) == 1 and "replayed into a throwaway snapshot" in said[0] and "not written" in said[0],
                      f"bs1-backup's ro-mount replayed {t['target']} into a throwaway snapshot: {said or 'no line'}")
            _, out = root.run(f"cat {r}/layout.json", 120)
            try:
                ab = json.loads(out)["boot"]["abroot"]
                read = [x.get("read") for x in ab["roots"]] + [ab["init"]["read"]]
                codes = ab["warning_codes"]
            except (ValueError, KeyError, TypeError) as e:
                read, codes = [], [f"unreadable: {e}"]
            check(read == [True, True, True] and codes == [], f"the layout read both roots and init, with no warning: read {read}, warning_codes {codes}")
            for t in dirty:
                _, out = root.run(f"{rustic} dump latest:/mnt/bs1-src/{ROLOG_AT[t['target']]}/{t['file']} 2>/dev/null", 300)
                check(out.strip() == t["token"], f"the snapshot holds {ROLOG_AT[t['target']]}/{t['file']} with its token: {out.strip()[:80] or 'nothing'}")
            rolog_state(root, dirty, "after bs1-backup")
            rolog_left(root, loops)
    source_probe("after")
    root.run("umount /mnt/bs1-backup; " + POWEROFF)
    vm.wait_off()
    if dirty:
        r_ = subprocess.run([MAKE_DIRTY, "--check", os.path.abspath(a.rolog), "--image", os.path.abspath(internal)], capture_output=True, text=True)
        print(r_.stdout + r_.stderr, flush=True)
        check(r_.returncode == 0, "make-dirty --check on the source's disk, off: both logs still dirty, sha256 and views as recorded")
    if fails:
        print("FAILED: " + "; ".join(fails), flush=True)
        return 1

    fp = f"sudo -n sh -c 'sfdisk -d /dev/{dev} | sha256sum; blkid -p {parts} | sha256sum'"
    bs1 = "sudo -n bash /mnt/bs1-backup/backshot1/"
    restores = f"/mnt/bs1-backup/backshot1/runs/{run}/restores"
    distro = run.rsplit("-", 2)[0]
    # bs1-restore's own options: --fit-largest for --smaller, --reformat and --load-wipes.
    restore_opts = (" --fit-largest 10" if a.smaller else "") + "".join(f" --reformat {r}" for r in a.reformat) + (" --load-wipes" if a.load_wipes else "")
    if a.smaller:
        print("== the internal disk is replaced by a blank one 1 GiB smaller", flush=True)
        os.remove(internal)
        rw1a.overlay(internal, None, str(guest_size - (1 << 30)))
    if a.bystander:
        bystander_sum = sha256_of(bystander)
        print(f"  (the bystander's sha256 before the rescue: {bystander_sum})", flush=True)
    for attempt in range(1, a.restores + 1):
        print(f"== rescue {attempt}: the stick" + (", and the bystander" if a.bystander else ""), flush=True)
        vm = Vm(machine(f"rescue{attempt}", [rw1a.usb("stick", stick, "BKOSTICK", True), internal_disk(internal), usb_drive]
                        + ([usb_bystander] if a.bystander else [])), f"{w}/console-rescue{attempt}.log")
        rescue = Ssh(client, a.port, "backotter")
        up = rescue.up(vm.proc, "sudo -n true")
        check(up, "the stick starts SSH by itself and the key gets sudo")
        if not up:
            vm.stop()
            return 1
        check(host_key_is_pinned(), "the stick presents the fixed host key")
        rescue.run(f"sudo -n sh -c 'mkdir -p /mnt/bs1-backup; mount -t ext4 LABEL={LABEL} /mnt/bs1-backup'")
        by_name = by_active = None
        if a.bystander:
            by_name, by_active = bystander_seen(rescue)
        rc, out = rescue.run(f"{bs1}bs1-list --resolve {distro}")
        check(rc == 0 and out.strip() == run, f"\"{distro}\" finds its backup")
        rc, _ = rescue.run(f"{bs1}bs1-list --resolve nosuchdistro")
        check(rc != 0, "an unknown name is refused")
        if attempt == 1:
            _, before = rescue.run(fp)
            rc, out = rescue.run(f"{bs1}bs1-restore --erase-serial WRONGSERIAL {run}")
            check(rc != 0 and "isn't this machine's internal disk" in out, "a wrong serial is refused")
            rc, out = rescue.show(f"{bs1}bs1-restore --erase-serial {SERIAL} --plan-only{restore_opts} {run}")
            check(rc == 0, "--plan-only passes")
            check(rescue.run(fp)[1] == before, "--plan-only changes nothing")
        rc, _ = rescue.show(f"{bs1}bs1-restore --erase-serial {SERIAL} --detach{restore_opts} {run}")
        check(rc == 0, "the detached restore starts")
        status = ""
        end = time.monotonic() + 3000
        while not status and time.monotonic() < end:
            time.sleep(15)
            rc, out = rescue.run("sudo -n cat /run/backotter/restore.exit", 30)
            status = out.strip() if rc == 0 else ""
        rescue.show("sudo -n tail -n 12 /run/backotter/restore.out")
        # How long the boot stage took, and how many atimes it had to put back.
        # (atimes-back's own count line; the before list is gzipped, and
        # the after list was never a file.)
        rescue.show("sudo -n sh -c 'grep -A200 \"==== redoing the boot loader\" /run/backotter/restore.out | grep -m1 -E \"exit [0-9]+ after\"; "
                    "grep -a -h -m1 \"atimes-back: \" /run/bko-holt/log/load.log /run/backotter/restore.out | head -n 1; "
                    "echo atimes listed: $(gzip -dc /run/bko-holt/atimes.before.gz | tr -cd \"\\0\" | wc -c)'")
        check(status == "0", f"restore {attempt} passes")
        if a.load_wipes:
            rc, _ = rescue.run(f"sudo -n sh -c 'a=$(ls -d {restores}/*[0-9] | tail -n 1); test -s $a/load-wipes && test -s $a/plan.json'")
            check(rc == 0, f"restore {attempt} ran with --load-wipes (its attempt's load-wipes and plan.json)")
        if by_name:
            bystander_left_alone(rescue, by_name, by_active, restores)
        rescue.run("sudo -n sh -c 'umount /mnt/bs1-backup; systemctl poweroff'")
        vm.wait_off()
        if a.bystander:
            now = sha256_of(bystander)
            check(now == bystander_sum, f"the bystander is byte for byte as it was before rescue {attempt} (sha256 {now})")
        if fails:
            print("FAILED: " + "; ".join(fails), flush=True)
            return 1

        print(f"== restored {attempt}: the internal disk, " + ("first (BIOS)" if a.bios else "first, as the source booted it" if by_firmware else "by the NVRAM the run left"), flush=True)
        # BIOS has no NVRAM to go by; nor had a source the firmware booted by its own entry.
        vm = boot(f"restored{attempt}", [internal_disk(internal, a.bios or by_firmware), usb_drive], typed_restore)
        # A ZFS root is a dataset, which lsblk can't follow; bs1-verify checks its
        # pool.  On ostree / is a composefs overlay, and the disk is /sysroot's
        # (not on deepin, whose / is the disk's).
        # On EasyOS / is an overlay: the working partition's (EASYOS_ROOT).
        up = root.up(vm.proc, f"r=/; [ -e /run/ostree-booted ] && [ ! -e {DEEPIN_STATUS} ] && r=/sysroot; {EASYOS_ROOT}findmnt -no FSTYPE $r | grep -qx zfs || lsblk -snlo NAME \"$(findmnt -n -o SOURCE $r | sed 's/\\[.*//')\" | grep -qx {dev}", up_s)
        check(up, "the restored system boots " + ("by itself" if a.bios else "from the disk's removable-media loader, as the source did," if by_firmware else "from NVRAM") + " and answers")
        if up:
            check(host_key_is_pinned(), "the restored system presents the fixed host key")
            # Started by its boot this time, so it's enabled, not just running.
            if easyos or no_avahi:
                print("  (no mDNS here: reached by its address, as the source was)", flush=True)
            else:
                check(mdns_up(), "avahi-daemon comes up at boot")
            rc, out = root.show(f"mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL={LABEL} /mnt/bs1-backup && bash /mnt/bs1-backup/backshot1/bs1-verify {run}; rc=$?; a=$(ls -d {restores}/*[0-9] | tail -n 1); head -n 40 $a/compare.txt; grep -h . $a/lvmid-after.txt 2>/dev/null; exit $rc")
            check(rc == 0, "bs1-verify passes")
            if rc != 0:
                root.show(f"tail -n 60 $(ls -d {restores}/*[0-9] | tail -n 1)/verify.log")
            for t in dirty:
                d = f"/run/rolog-{t['target']}"
                _, out = root.run(f"mkdir -p {d} && mount -o ro UUID={t['uuid']} {d} && cat {d}/{t['file']}; umount {d}; rmdir {d}", 120)
                check(out.strip() == t["token"], f"the restored {t['target']} filesystem holds /{t['file']} with its token: {out.strip()[:80] or 'nothing'}")
            if mode == "drive":
                rc, out = unlock(root)
                check(rc == 0 and "UNLOCK=drive" in out, "the restored system was unlocked by the drive's key, nothing typed: UNLOCK=drive")
            if tpm_own:
                rc_u, out = unlock(root)
                check(rc_u == 0 and "UNLOCK=own" in out and "TPM2 token at this boot" in out,
                      "the restored system was unlocked by its TPM2 token, nothing typed: UNLOCK=own (systemd-cryptsetup's journal)")
                check(not recovery_prompted(f"restored{attempt}"), "no recovery key prompt on the restored system's console")
            if rc == 0 and ostree and attempt == a.restores:
                up = rollback_boots(root, vm, run, restores, host_key_is_pinned)
            if rc == 0 and abroot and attempt == a.restores:
                vm, up = abroot_boots(vm, [internal_disk(internal, a.bios or by_firmware), usb_drive], run, restores, typed_restore)
            if rc == 0 and steamos and attempt == a.restores:
                up = steamos_boots(root, vm, run, restores)
            if rc == 0 and sysupdate and attempt == a.restores:
                vm, up = sysupdate_boots(root, vm, run, restores, typed_boot if typed_restore else None)
            if rc == 0 and deepin and attempt == a.restores:
                vm, up = deepin_boots(root, vm, run, restores, off,
                                      lambda name, typed: boot(name, [internal_disk(internal, a.bios or by_firmware), usb_drive], typed),
                                      typed_restore, host_key_is_pinned, luks=passfile is not None)
            if up and attempt == a.restores:
                _, out = root.run(f"ls -d {restores}/*[0-9] | wc -l; cat {restores}/*[0-9]/RESULT | grep -c PASS")
                check(out.split() == [str(a.restores), str(a.restores)], f"each of the {a.restores} restores kept its own PASS")
                root.run(f"mkdir {restores}/99990101-000000")
                rc, out = root.run(f"bash /mnt/bs1-backup/backshot1/bs1-verify {run}")
                check(rc == 2 and "didn't finish" in out, "bs1-verify refuses when the newest restore didn't finish")
                root.run(f"rmdir {restores}/99990101-000000")
                root.show("bash /mnt/bs1-backup/backshot1/bs1-list")
            root.run("umount /mnt/bs1-backup; " + POWEROFF)
        vm.wait_off()
        if fails:
            break
        if mode == "drive" and attempt == a.restores:
            print("== LUKS (f): the restored system without the drive asks, after the wait", flush=True)
            vm = boot(f"restored{attempt}-nodrive", [internal_disk(internal, a.bios or by_firmware)], True, (75, 105, 135))
            up = root.up(vm.proc, timeout=600)
            check(up, "the restored system boots without the drive, its passphrase typed at the prompt")
            if up:
                rc, out = unlock(root, local=True)
                v = volumes(out)
                check("UNLOCK=attended" in out and v and "drive" not in v.values(), f"bs1-verify --unlock: typed, not the drive: {v}")
                root.run(POWEROFF, 60)
            vm.wait_off()
    if deepin and not fails:
        print("== deepin: the restored rollback confirmed, on overlays of the disks", flush=True)
        internal2, drive2 = f"{w}/confirm-internal.qcow2", f"{w}/confirm-drive.qcow2"
        rw1a.overlay(internal2, internal, str(guest_size - ((1 << 30) if a.smaller else 0)))
        rw1a.overlay(drive2, drive, "40G")
        shutil.copy(vars_file, f"{w}/confirm-vars-before.fd")
        disks2 = [internal_disk(internal2, a.bios or by_firmware), rw1a.usb("drive", drive2, LABEL)]
        vm = deepin_confirm(root, run, lambda name, typed, stay: boot(name, disks2, typed, stay=stay), off, typed_restore,
                            lambda: monitor_key(f"{w}/monitor-confirm-rollback.sock", "ret"), luks=passfile is not None)
        vm.stop()
        shutil.move(f"{w}/confirm-vars-before.fd", vars_file)
        if a.discard_on_pass and not fails:
            os.remove(internal2)
            os.remove(drive2)
    tpm_stop()
    print("FAILED: " + "; ".join(fails) if fails else "PASS", flush=True)
    if a.discard_on_pass and not fails:
        for f in (internal, drive, drive_raw, stick, stick_raw, vars_file) + ((bystander,) if a.bystander else ()):
            os.remove(f)
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
