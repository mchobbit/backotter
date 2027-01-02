#!/usr/bin/env python3
"""Rehearse bko-stick-backup and bko-stick-restore in QEMU: cases Q1-Q50 of docs/design/stick-backup.md.

Usage: stick-backup-qemu.py TEST_IMG GUEST_DIR LUKS_GUEST_DIR WORK_DIR [--port N] [--cases Q1,Q2,...]
                            [--other-img IMG2] [--old-img OLD_IMG] [--holt BKO_HOLT] [--keep-failed [--keep-max GIB]]
                            [--work-max GIB]
                            [--vms DIR] [--stack-guests G1,G2,...] [--roundtrip-guests G1,G2,...]
       stick-backup-qemu.py --room [--cases ...] [--roundtrip-guests ...] [--keep-failed [--keep-max GIB]]

TEST_IMG is an image from "make-img.sh --test".  GUEST_DIR is a plain UEFI test
guest (vms/ubuntu26-uefi), LUKS_GUEST_DIR one with LUKS or LVM
(vms/ubuntu26-luks); each GUEST_DIR/*.qcow2 is an internal disk, attached as
NVMe, its writes going to an overlay in WORK_DIR.  The stick is a USB disk: a
copy of TEST_IMG with an SSH key on it (stick/add-ssh-key.sh), grown to a
256 GiB sparse qcow2.  This checkout's bko-stick-lib, bko-stick-backup,
bko-stick-restore and bko-stick-stacks are copied into each boot's /usr/local/bin over SSH (the
stick's root is in RAM; not in Q25 and Q26, whose restore the image's console
started), and every run is driven over SSH with --password-file in the
stick's RAM, or typed on the serial console (Q21-Q26).

  Q6  a 4 GiB stick: refused as too small, nothing written
  Q7  a foreign partition 4 on the stick: refused, nothing written
  Q5  the LUKS guest (LUKS_GUEST_DIR, its disks as stacks-spike.py attaches them): its
      passphrase typed at the prompt (stdin piped from its file in the stick's RAM),
      PASS; the disks hash the same, everything closed, no passphrase in any log, the
      LUKS2 header in the snapshot, the disk's byte for byte (docs/design/stick-stacks.md)
  Q1  first run (after a --dry-run and a "no"): partition 4 made, PASS
  Q2  the grown stick boots under SeaBIOS, and (with Q3) under OVMF
  Q8  a wrong password on a later run: refused before any backup
  Q3  second run: same repository, a second snapshot
  Q9  QEMU killed mid-backup ("stick pulled"), then a rerun: PASS
  Q4  restore onto a blank disk from partition 4 (bko-holt load), compare, boot it
  Q10 a stick too small for the guest with its /home: --exclude /home passes,
      the restored guest has its /home/<user> folders, empty, owner and mode kept
  Q11-Q15: see docs/design/stick-backup.md
  Q16 an identical copy of the stick plugged in too: refused, nothing written;
      the stick that isn't /cdrom unplugged then (from Linux's view): still
      refused for the rest of the boot
  Q17 a stick of OLD_IMG (an image from before the two-stick fix: no
      live-media=) booted, with a TEST_IMG stick plugged in: refused, nothing
      written
  Q18 a stick of IMG2 (another make-img.sh build: another image_id) plugged in
      too: a boot faked to name IMG2's partition is refused; then a run passes,
      and only the booted stick grows (IMG2's overlay holds no writes)
  Q19 two sticks of TEST_IMG, one grown by a first run (which gave it its own
      GUIDs), the other not: each, booted beside the other, backs up to
      itself (the grown one beside the other both ungrown and grown), the
      boot's live-media= names its partition 1, and the other holds no writes
  Q20 a used stick with the image written over it again, the image's tail over
      the old partition 4's first superblock (zeros added up to it when this
      image's tail stops short): refused, naming the superblock's mirror; the
      copy-off command it prints, run as printed, copies the repository onto
      another disk, where it checks clean (--read-data); nothing written to the
      stick; --wipe-old-backups passes
  Q21 the GRUB entry Other Options > "Back up this PC (serial console ttyS0)": the
      console starts bko-stick-backup at boot; a first run, the password typed
      twice and YES over the serial console, PASS, and Enter powers the VM off;
      Q1's checks, exactly one run (one log dir) though tty1 ran the console
      too, then a restore onto a blank disk, booted
  Q22 a later run from the console's menu item 5 after a rescue-entry boot
      (Q21's stick): a snapshot added; "m" on the result screen returns to the
      menu; then a --dry-run on tty3 (a VT): the keyboard note is the line
      right before its password prompt (on ttyS0, in Q21, Q22 and Q24, none)
  Q23 an 8 GiB stick booted from the backup entry: "It may not fit", Stop on
      its list, before any password; the result screen, Enter shows the menu;
      nothing written
  Q24 "no" at the confirm screen of the run at boot: "YES wasn't typed",
      Enter shows the menu; the console ended (^D) and started again by
      systemd starts no second run; nothing written

The restore from the stick (docs/design/stick-restore-boot.md), from a 32 GiB
copy of the image (r-stick0) and a first run's backup of the plain guest on it
(r-base, case R), each case over overlays of them:
  Q32 always offered (docs/design/boot-menu.md: GRUB's top item and console item 6
      restore from this stick or any other disk): GRUB's menu read off the serial
      console (under SeaBIOS too: GRUB's own serial terminal, and graphics=off
      copies its screen there) shows "Restore this PC" first, and the console's
      menu has item 6, [1-6], on a fresh stick (OVMF, SeaBIOS), where item 6 says
      "No backups found on this stick or any other disk" and m goes back to the
      menu; after the first run's PASS (OVMF, SeaBIOS); after a first run killed in
      its backup step, where bko-stick-restore (this stick only) refuses ("This
      stick holds no backups"); and with restorable.json and README.txt's checked
      snapshot deleted (an older stick), where a --dry-run says the newest
      backup's check can't be confirmed
  Q25 the GRUB entry Other Options > "Restore this PC (serial console ttyS0)" (bko.restore) onto a
      blank disk of the guest's serial: started at boot, the backup named, the
      password and ERASE typed on the serial console, PASS; D8's compare and
      Q4's (bko-stick-restore stopped by SIGSTOP at its D8 step, the tree
      mounted) find 0 unexpected differences; partition 4's sha256 the same
      before and after; one run though tty1 ran the console; the stick pulled
      (QMP device_del), Enter reboots by sysrq, and the same VM boots the
      restored guest
  Q26 menu item 6 over the guest's own disk: two wrong passwords, the right one,
      the OS named on the confirm screen, "no": nothing changed, Enter shows the
      menu, ^D's getty restart starts no run; the disk byte-identical
  Q27 a second guest (its own install-id and hostname, disk serial BKOSECOND)
      backed up to the same stick: each guest's restore finds its own folder by
      its disk's serial, without a list
  Q28 a larger replacement disk of another serial: the list, the disk asked for,
      "This backup was made on another disk", load with --map and --fit-largest;
      it boots, its largest partition grown
  Q29 a second snapshot (a marker file added), then o picks the older: PASS,
      RESULT names it, the marker isn't there
  Q30 refusals, nothing written: an identical copy of the stick plugged in; a
      stick with no partition 4; a 2 GiB target (load's plan refuses); three
      wrong passwords
  Q31 a backup with --exclude /home: the confirm screen says /home comes back
      empty; the restored /home/<user> is empty, owner and mode kept
  Q33 a later backup frozen in its read-back check and killed: the default is
      still the checked snapshot, the newer only under o, marked "not checked"
  Q34 an old stick's folder (backups/machines/ID, its README.txt naming no checked
      snapshot) moves to the one layout at the next run (docs/design/backup-store.md):
      the newest old snapshot tagged bko-unchecked first, no old or .moving folder left

Stacked disks (docs/design/stick-stacks.md, S4), run only when named in --cases (each
needs its guests in --vms, ~/backotter-work/vms by default, and a bko-holt with
`source open`: the image's, or --holt's).  Each guest disk is an overlay attached as NVMe
with serial BKOS1D<N> (stacks-spike.py's order and serials); the guest's passphrase files
(console-, zfs-, luks-passphrase, luks-keyfile) go into the stick's /run/sbk-keys through
ssh's stdin.  Every run hashes the attached disks in the stick before and after, checks
that nothing stays open, that each disk's read-only flag is back as it was, that no
passphrase is in the stick's logs or RAM files (by grep -F -f on the stick: the text is
never printed) nor in what the run printed, and that each run overlay holds no writes:
  Q35 a first backup of each stacks guest (STACKS, or --stack-guests), each passphrase
      file given with --key-file: PASS; checked, the opener's document, the LUKS2
      headers (each the disk's byte for byte) and D9's filesystems in the snapshot
      (ubuntu26-raid and proxmox9: esp_copy, vanilla3: abroot_init, solus49: esp_cbm, its
      ESP nothing mounts backed up from plain disks (E6), arch-gptauto: esp_gpt_auto);
      proxmox9, which has a virtual machine's ZFS volume, and vanilla3, whose other
      root isn't saved, end PARTIAL (LACKING_GUESTS)
  Q36 D2, degraded: ubuntu26-raid and ubuntu26-zfsmirror with disk 1 left out: PASS,
      the warning before and after, tagged degraded:NAME, in RESULT and restorable.json
  Q37 D2, PARTIAL: rocky10-lvm's disks as raw copies, the one holding a file's data under
      QEMU's blkdebug (EIO on one sector of the file, found by a preparing boot: filefrag,
      the LV's mapping, the partition's start): exit 3, RESULT PARTIAL listing the file,
      the backup checked and tagged partial:N, the file not in it; a restore's --dry-run
      marks it PARTIAL (the newest backup's line, the confirm screen); the copies hash the
      same on the host
  Q38 refusals, the disks and the stick unchanged: a dirty XFS log (rocky10-lvm, mounted
      read-write by a preparing boot and QEMU killed), a btrfs log tree (fedora44, the
      same after an fsync), every keyslot bound to a TPM2 token (LUKS_GUEST_DIR; a
      stand-in token imported by a preparing boot), three wrong passphrases
      (LUKS_GUEST_DIR), an md RAID5 that won't start without --force (rocky10-raid5,
      disks 0 and 1 left out), an ext4 nothing mounts (an extra disk beside LUKS_GUEST_DIR),
      ESP copies with nowhere to go (ubuntu26-raid, its root given its own /run/bko-esp by
      a preparing boot: the copies left to coverage); and one PASS beside them: a file in
      the root's own /run (ubuntu26-raid; E2's copies come from the stick, nothing is
      mounted over the root's /run), the file in the snapshot with the copies
  Q39 the passphrase on the serial console: menu item 5 (this checkout's scripts put in
      first), the passphrase asked before the password with no keyboard note on ttyS0,
      PASS; then a --dry-run on tty3: the keyboard note right before the passphrase
      prompt; stopped there, it leaves nothing open

Stacked restores (docs/design/stick-stacks.md, S5/S6), the same way, each on a 64 GiB
stick (rt-stick0): boot A is stack_run's backup; boot B, under the guest's own firmware
(OVMF with --uefi in its vm-run-options, else SeaBIOS), restores onto blank disks of the
guest's disks' sizes and serials with bko-stick-restore --passphrase-file (the guest's
first typable passphrase file, else its luks-keyfile, in the stick's RAM), after a
--dry-run that leaves them hashing the same; boot C boots the restored disks (OVMF on B's
variable store; SeaBIOS at 2 GiB, which reads NVMe where 6 GiB can't; on NVMe, as the stick
sees them: the Alpine guests too, whose initramfs gets its nvme feature from load), the passphrase
typed on the serial console by testvm/console-boot.py (a luks-keyfile guest's initramfs
unlocks by itself: nothing typed), root over SSH with the guest's id_ed25519; boot D
opens them read-only on the stick again:
  Q40 each ROUNDTRIP guest (or --roundtrip-guests): bs1-manifest of the source (boot A,
      bko-holt source open) and of the restored system after its first boot (boot D),
      --compare finds nothing unexpected; the restore PASSes with D8's compare 0
      unexpected, partition 4 hashes the same, nothing is left open, no passphrase
      printed, logged or left in RAM (the run's keys and luks-headers dirs gone); the
      root directory's own metadata (B1: mode, owner, atime, mtime, every xattr with the
      SELinux label and ACLs, flags, project ID; bko-store root-meta, boot A) is the
      restored /'s exactly, read in boot B before it boots, and the restore's own
      root-compare says so (rocky10-lvm and fedora44: SELinux enforcing); the backup's D9
      filesystems as Q35's (solus49's ESP nothing mounts, arch-gptauto's gpt-auto ESP:
      in the snapshot, and the manifests, which source open makes with them mounted,
      compare them)
  Q41 D2's restore: ubuntu26-raid and ubuntu26-zfsmirror backed up with disk 1 left out;
      onto all their disks ("degraded source" in the list; disk 1 asked for, menu 1):
      restored whole, booted with every member (/proc/mdstat, zpool status; zfsmirror's
      pool comes back as one disk, not a mirror, and the restore says so), a SeaBIOS
      guest (zfsmirror) with GRUB in every disk's MBR and booted again with the last disk
      first; onto the disks the backup has: DEGRADED typed, built degraded, booted; both
      again with disk 0 left out, the one a UEFI guest's fstab has /boot/efi on (raid):
      /boot/efi mounted each time, and no unit failed after the degraded one, whose
      restore made a boot entry for the stand-in ESP, first in BootOrder; each
      restore's disks deleted when it ends, the backup's after its last restore (N5)
  Q42 LUKS_GUEST_DIR with a stand-in systemd-tpm2 token on a keyslot of its own beside
      the passphrase's (TPM_BESIDE): the backup passes; the restore names the TPM2
      enrolment to make again (confirm screen, result screen)
  Q43 raw volumes (stick-backup.md, "Raw volumes"): LUKS_GUEST_DIR with a second disk
      whose volume group holds an LV of random bytes and one with a GPT (RAW_LVS): the
      backup passes, both images in the snapshot
  Q44 the same disk with a thin volume and its snapshot, which LVM doesn't start
      (RAW_SNAP): refused, nothing written; with --leave-out it ends PARTIAL
  Q45 ZFS volumes: ubuntu26-zfs with a volume of random bytes and one for swap that
      nothing uses (ZVOLS): PARTIAL for the first alone, by its name; restored as Q40's
      are, both are there again, of their size and empty
  Q46 a boot environment that isn't saved: void-zbm-enc with its other one hidden from
      the boot menu, and a dataset with files that nothing mounts (HIDE_BE): PARTIAL for
      both, by their names; restored as Q40's are, both are there again, empty
  Q47 btrfs subvolumes that nothing mounts: fedora44 (Q35 and Q40: PASS as it is) with one
      that has files, an empty one in it and a read-only snapshot of it, two that were
      received, and one with a file where /home is mounted (OLD_SUBVOL): PARTIAL for the
      first, the received ones and the last; restored as Q40's are, they are there, empty
  Q48 a volume that LVM doesn't start by itself: rocky10-lvm (Q35 and Q40: PASS as it is)
      with one in its own group, an ext4 with a file in it (SKIPPED_LV): refused, nothing
      written; with --leave-out PARTIAL; restored as Q40's are, it is there again, empty
  Q49 a ZFS dataset that fstab mounts something over: void-zbm with one at /boot/efi/data,
      below the EFI partition (HIDDEN_SET): PARTIAL for it alone (not restored)
  Q50 openSUSE's @ with one more file than its installer leaves there: leap16 (Q35 and Q40:
      PASS as it is, @ named as no fault): PARTIAL for it (not restored)
  Q43r Q43's backup restored as Q40's are (rt_restore, on a 64 GiB stick, rt-stick0),
      onto blank disks of the guest's and a blank second disk of the same size and serial:
      each rawvg LV (RAW_HASH: sha256, size) as the preparing boot hashed it on the
      source, and judge.py of bko-holt's dump of the restored disks (made in boot B,
      before their first boot) against its dump of the source (in the preparing boot,
      HOLT_DUMP: the same chrooted dump, each disk an --only-disk) exits 0
  Q44r the backup Q44 made with --leave-out restored the same way, the missing volume
      answered y: rawvg/snap comes back all zeros, its size kept, and every other LV
      (thin) hashes as the source's
  Q43r and Q44r need Q43 and Q44 in --cases (their backups are those cases' own), and
  then make Q43's and Q44's sticks on rt-stick0 too.

In Q21-Q26 the entry is picked by docs/design/stick-backup-boot.md's hook:
'set bko_entry="PATH"' and "export bko_entry" at the top of the stick copy's EFI
partition boot/grub/grub.cfg (partition 2, through qemu-img convert, mtools and
qemu-io), PATH the entry's id path in the menu's submenus (docs/design/boot-menu.md:
other>bko-backup-serial, other>bko-rescue-serial), in a base of the case's own under its boot's overlay, so that the
overlay still shows what the boot wrote.  What the person types goes in over
the serial console (QEMU's -serial stdio), the password too: it is never
written to any disk, the stick's included, nor to the logs.

In Q16-Q19 both sticks are on USB, the other on the port before the booted
one's, with boot index 3 (so that OVMF connects it, and GRUB sees it); which
one Linux numbers first is a race, and the log says.  Q17 and Q18 run only
when their image is given; without it a default run says SKIP for them.

"Nothing written" is checked twice: in the guest, by sha256 of the stick's
first 2 MiB, BACKOTTER, its last 2 MiB and the 1 GiB after the image (and of
every internal disk in Q5 and Q35-Q38); on the host, by the overlays holding no data
of their own after the boot.  Nothing outside WORK_DIR is written.  Exits 0 if
every case asked for passed.

--holt BKO_HOLT puts that bko-holt on the stick, in place of the image's: in
BACKOTTER's backotter/bin (where the tools take it from) on the stick copy,
before the first boot, and in /usr/local/bin over SSH at each boot (for the
restores, which run bko-holt as the README says).  Q1 checks that the run used
it, and that README.txt has --only-disk exactly when its load takes it.

Each case's disk images and overlays are deleted as soon as it ends, pass or
fail, and the shared bases (the stick copies) once their last case has run;
its logs (*.out, console-*.log, ssh-*.log, results.txt) stay.  --keep-failed
keeps a failed case's files (in Q35, Q36, Q40 and Q41, a failed guest's
only: a guest that passes after one that failed is freed), and then every
base too (its overlays need them).  What it keeps adds up over the run:
--keep-max GIB bounds it (a failure that would take it past GIB is freed as a
pass is, with a "not kept" line).  The run's peak use of WORK_DIR (allocated
bytes, sampled every 2 s) is logged at the end: a full run peaked at 15.3
GiB, in Q10 (2026-12-06), so run it under `cmp-run.sh --reserve 17 8`
(docs/design/stick-backup.md, "RAM disk").  A run of only the cases that use
neither (each base is made only for the cases that use it) needs less:
Q21,Q22 peaked at 10.0 GiB and Q23,Q24 at 2.9 GiB (2026-12-06).  The stacks
cases (Q5, Q35-Q50) hold one guest's files at a time, and in Q40 and Q41 one
backup and one restore of it at most: a restore's disks go when it ends, a
backup's after its last restore (N5).  Each guest's peak is logged when it
ends ("WORK_DIR's peak since the mark").  Measured with the bases and nothing
kept (2026-12-10 to 12-14, chopin and cinqcent): Q5/Q35 6.0 GiB, Q36-Q39 4.4
at most, Q42 10.0; Q40 solus49 16.3 (on both hosts), ubuntu26-zfsmirror 13.6,
ubuntu26-raid 12.5, ubuntu26-luks 10.0, every other guest 8.3 at most; Q41
13.8 (ubuntu26-zfsmirror, ubuntu26-raid 12.6; 15.4 with 1.7 GiB of an earlier
failure kept).
These figures are in Q40_PEAK_GIB and CASE_PEAK_GIB, and the run sizes its
own room from them: `--room` prints the D M of the `cmp-run.sh --reserve` the
chosen --cases need (with Q40, its --roundtrip-guests; with --keep-failed,
--keep-max), and how on stderr, and needs no other argument.  D is the
largest part's peak plus ~10%, up to a whole GiB (room_of: 15.3 -> 17, the
full run's), with --keep-max GiB kept under every part but the run's first;
M is 8.  Q40 runs its guests the largest first (q40_order), so a kept failure
sits only under smaller guests: Q40 alone needs 18 (solus49's 16.3; the
second, ubuntu26-zfsmirror, 13.6 + 2 kept, 18 too), without solus49 16 with
--keep-max 2, 15 without --keep-failed; the stacks cases together with
--keep-max 2 need 21 (solus49 after Q35-Q39, a failure kept before it).
Give --work-max the same D: a --work-max under what the cases need is
refused at once, rather than stopped hours in (a fixed `--reserve 17 8` held
solus49's 16.3 with 0.7 to spare and no room for anything kept).  So:

    R=$(python3 stick-backup-qemu.py --room --cases Q40 --keep-failed --keep-max 2)   # "18 8"
    H=$(testvm/pick-host --reserve $R --guest solus49,ubuntu26-zfsmirror,...)
    on H: cmp-run.sh --reserve $R python3 /abs/stick-backup-qemu.py ... --cases Q40
          --work-max ${R% *} --keep-failed --keep-max 2       (one line)

--keep-max counts inside --work-max: kept files stay in WORK_DIR while later
guests run, and a STOP deletes what was kept too.  pick-host and cmp-run.sh
keep the reservation within each host's ceiling (a whole Q40's is over the
small hosts' 9 GiB RAM disks): a D no host holds is refused there, never
routed around; choose fewer guests then.

--work-max GIB bounds the run: give it the D of its `cmp-run.sh --reserve D M`
(cmp-run.sh doesn't pass its figures on).  Once WORK_DIR holds more than that,
or its filesystem (the RAM disk other jobs share) has under 1 GiB free
(MIN_FREE_BYTES), every guest is killed, no VM starts again, and the run ends
with every disk image deleted, --keep-failed or not: it stops rather than
outgrow its reservation or fill the RAM disk.  WORK_DIR is sampled every
second, so a fast writer may pass the bound by what it writes in one.

Give cmp-run.sh this script by its absolute path: `cmp-run.sh --reserve` runs
CMD in ~/backotter-work, so a relative path runs that tree's copy (the
farm's sync), not the checkout meant.  The run logs which checkout it is.
"""

from __future__ import annotations

import argparse
import glob
import gzip
import json
import math
import os
import re
import shlex
import shutil
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
STICK_BIN = os.path.join(REPO, "stick", "layer", "usr", "local", "bin")
ADD_KEY = os.path.join(REPO, "stick", "add-ssh-key.sh")
OVMF = "/usr/share/OVMF"
CODE = "OVMF_CODE_4M.fd"
VARS = "OVMF_VARS_4M.fd"
SGDISK = shutil.which("sgdisk") or "/sbin/sgdisk"
SSH_OPTS = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"]
PW = "correct horse battery staple 7"
ALL = ["Q6", "Q23", "Q7", "Q5", "Q21", "Q22", "Q24", "Q32", "Q25", "Q26", "Q27", "Q28", "Q29", "Q30", "Q31", "Q33", "Q34", "Q13", "Q16", "Q17", "Q18", "Q19", "Q1", "Q2", "Q8", "Q3",
       "Q14", "Q9", "Q4", "Q11", "Q12", "Q20", "Q15", "Q10"]
# bko-stick-backup's last line, after a PASS and a PARTIAL.
DONE = "You can turn this PC off now, and then take the stick out."
# After a bko-stick-backup over SSH: its exit status, then its log (the copy in RAM), which has
# all that the screen doesn't: each command with its output, the steps' names, the estimate.
RC_LOG = ("rc=$?; echo; echo '### the log'; cat \"$(ls -1td /run/backotter/stick-backup/*/run.log 2>/dev/null | head -n 1)\" "
          "2>/dev/null; echo; echo rc=$rc")
# bko-stick-backup's prompt for a password it knows (bko-stick-restore's: "The backup's password: ").
OLD_PW = r"The password of this PC's backups on the stick: "
# The console's screens (stick/layer/usr/lib/backotter/console, docs/design/stick-backup-boot.md).
# [1-6]: item 6, "Restore this PC", is always shown since docs/design/boot-menu.md (OQ3; [1-5]
# on a stick from before, when it held no backup); group 1 is the last item.  Since RT13 the
# console runs bko-rescue, and the menu is a command in its shell: MENU matches bko-rescue's
# first screen too (stick/boot-test.py's RESCUE_FIRST: group 2 its key line up to Shell), and
# VM.expect takes that on to the menu (VM.to_menu), so group 1 is the last item again.
OLD_MENU = r"Choose \[1-([56])\]: "
MENU = OLD_MENU + r"|([^\x1b\r\n]*)\| s: shell \|(?:[^\x1b\r\n]*\|)? L: lines \| C: colour \| P: plain"
ITEM6 = re.compile(r"6\) Restore this PC\b")
# The GRUB entries the cases boot, by their id paths (docs/design/boot-menu.md, "Entry ids").
ENTRY_BACKUP_SERIAL = "other>bko-backup-serial"
ENTRY_RESTORE_SERIAL = "other>bko-restore-serial"
ENTRY_RESCUE_SERIAL = "other>bko-rescue-serial"
# bko-stick-restore --any-disk's (item 6, bko.restore) screens: no backup anywhere, and its list.
NO_BACKUPS = "No backups found on this stick or any other disk."
CHOOSER = r"Choose 1-\d+(?: \[\d+\])?: "
PASS_SCREEN = r"Enter: power off   r: reboot   m: menu "
# bko-stick-backup's note before a password prompt, on a Linux VT only (stick-backup-boot.md, D5).
KEYBOARD = "The keyboard is the US layout (type the password with it)."
FAIL_SCREEN = r"Enter: menu   r: reboot   p: power off "
# The stick's device, its regions the tool may write, and their hashes.
STICK_DEV = "s=/dev/$(lsblk -no PKNAME $(findmnt -nro SOURCE /cdrom) | head -n 1)"
FINGERPRINT = (STICK_DEV + "; n=$(blockdev --getsz $s); { dd if=$s bs=512 count=4096 status=none; "
               "dd if=${s}3 bs=1M status=none; dd if=$s bs=512 skip=$((n - 4096)) status=none; "
               "dd if=$s bs=1M skip=1200 count=1024 status=none; } | sha256sum; "
               "sfdisk -d $s 2>/dev/null | sha256sum")


def log(msg: str) -> None:
    print(time.strftime("%H:%M:%S ") + msg, flush=True)


# The stick copies the cases' overlays are made over; each is deleted once the
# last case that uses it has run (Janitor.bases_done).
BASES = ("stick.raw", "image-sector0", "small-base.qcow2", "q10-base.qcow2", "foreign-base.qcow2",
         "stick-base.qcow2", "old-base.qcow2", "other-base.qcow2", "r-stick0.qcow2", "r-base.qcow2",
         "rt-stick0.qcow2")


# The least room WORK_DIR's filesystem (the shared RAM disk) may have left: below it the
# run stops (Janitor.measure), before another session's job hits ENOSPC (N5, 2026-12-10).
MIN_FREE_BYTES = 1 << 30


class WorkFull(RuntimeError):
    """WORK_DIR went over its bound (Janitor.over): no VM starts again, the run ends."""


class Janitor:
    """Frees each case's big files when it ends, and measures WORK_DIR's peak use.

    A case's files are its disk images and overlays (never its logs).  With
    --keep-failed a failed case keeps them, and then no base is deleted: the
    kept overlays are made over them.

    The bound (N5): once WORK_DIR holds more than --work-max GiB, or its filesystem
    has under MIN_FREE_BYTES free, every guest is killed, no VM starts again (WorkFull)
    and the run ends with every disk image deleted, --keep-failed or not."""

    def __init__(self, a: argparse.Namespace, res: "Results"):
        self.a, self.res = a, res
        self.kept: list[str] = []
        self.case = "setup"
        self.peak, self.peak_at, self.peak_case = 0, "", ""
        self.peaks: dict[int, int] = {}     # an open mark's peak, by its "peak" key
        self.lock = threading.Lock()
        wm = getattr(a, "work_max", None)
        self.limit = int(wm * 2**30) if wm else None
        self.over = ""
        self.stop = threading.Event()
        threading.Thread(target=self._sample, daemon=True).start()

    def used(self) -> int:
        """Bytes WORK_DIR's files take (allocated: sparse files count what they hold)."""
        n = 0
        for d, _, files in os.walk(self.a.work):
            for f in files:
                try:
                    n += os.lstat(os.path.join(d, f)).st_blocks * 512
                except OSError:
                    pass
        return n

    def _sample(self) -> None:
        while not self.stop.wait(1):
            self.measure()

    def over_bound(self, n: int) -> str:
        """Why WORK_DIR, holding N bytes, is over its bound; "" when it isn't."""
        if self.limit is not None and n > self.limit:
            return f"WORK_DIR holds {n / 2**30:.1f} GiB, over --work-max {self.a.work_max:g} GiB"
        try:
            st = os.statvfs(self.a.work)
        except OSError:
            return ""
        free = st.f_bavail * st.f_frsize
        if free < MIN_FREE_BYTES:
            return f"{self.a.work}'s filesystem has {free / 2**30:.1f} GiB free, under {MIN_FREE_BYTES / 2**30:g} GiB"
        return ""

    def measure(self) -> int:
        """WORK_DIR's use now, into the peaks; over the bound, every guest killed."""
        n = self.used()
        if n > self.peak:
            self.peak, self.peak_at, self.peak_case = n, time.strftime("%H:%M:%S"), self.case
        with self.lock:
            for k, v in self.peaks.items():
                self.peaks[k] = max(v, n)
        why = "" if self.over else self.over_bound(n)
        if why:
            self.over = why
            log(f"STOP ({self.case}): {why}: every guest killed, no VM starts again, the run ends")
            for v in list(VM.running):
                v.kill()
        return n

    def _rm(self, paths: list[str]) -> None:
        freed, gone = 0, []
        for p in paths:
            try:
                n = os.lstat(p).st_blocks * 512
                os.remove(p)
            except FileNotFoundError:
                continue
            freed += n
            gone.append(os.path.basename(p))
        if gone:
            log(f"   freed {freed / 2**30:.1f} GiB: {' '.join(gone)}")

    def mark(self, *cases: str) -> dict[str, int]:
        """The failures CASES have so far: done's SINCE, for a part of a case (one guest
        of Q35-Q41), so that only that part's own failures keep its files.  Starts the
        part's peak of WORK_DIR's use (its "peak" key; logged by done)."""
        n = self.used()
        with self.lock:
            k = max(self.peaks, default=0) + 1
            self.peaks[k] = n
        return {c: len(self.res.fails.get(c, [])) for c in cases} | {"peak": k}

    def _bytes(self, paths: list[str]) -> int:
        n = 0
        for p in paths:
            try:
                n += os.lstat(p).st_blocks * 512
            except OSError:
                pass
        return n

    def done(self, cases: tuple[str, ...], *patterns: str, since: dict[str, int] | None = None) -> None:
        """CASES (or, with SINCE from mark(), the part of them since the mark) have ended:
        deletes WORK_DIR's files matching PATTERNS (never a base, nor a file an earlier
        part kept), unless --keep-failed and one of CASES failed (since the mark).
        --keep-max: files that would take what is kept past it are deleted all the same."""
        kept = set(self.kept)
        paths = sorted({p for pat in patterns for p in glob.glob(os.path.join(self.a.work, pat))
                        if os.path.basename(p) not in BASES and p not in kept})
        failed = [c for c in cases if len(self.res.fails.get(c, [])) > (since or {}).get(c, 0)]
        if since is not None and "peak" in since:
            with self.lock:
                peak = self.peaks.pop(since["peak"], 0)
            peak = max(peak, self.used())
            log(f"   WORK_DIR's peak since the mark: {peak / 2**30:.1f} GiB")
        if failed and self.a.keep_failed and paths and not self.over:
            limit = getattr(self.a, "keep_max", None)
            if limit is not None and self._bytes(self.kept + paths) > limit * 2**30:
                log(f"   not kept for {','.join(failed)}: over --keep-max {limit:g} GiB "
                    f"({self._bytes(self.kept) / 2**30:.1f} GiB kept already)")
            else:
                log(f"   kept for {','.join(failed)} (--keep-failed): {' '.join(os.path.basename(p) for p in paths)}")
                self.kept += paths
                return
        self._rm(paths)

    def bases_done(self, *names: str) -> None:
        """No case left uses the bases NAMES: deleted, unless a kept overlay may need them."""
        if not self.kept:
            self._rm([os.path.join(self.a.work, n) for n in names])

    def finish(self, crashed: bool = False) -> None:
        """The run's end: the bases left go too, and the peak is logged.  CRASHED: every
        disk image goes, unless --keep-failed."""
        self.stop.set()
        n = self.used()
        if n > self.peak:
            self.peak, self.peak_at, self.peak_case = n, time.strftime("%H:%M:%S"), self.case
        if crashed and self.a.keep_failed and not self.over:
            log("   the run crashed: every file kept (--keep-failed)")
        elif crashed:
            if self.over and self.a.keep_failed:
                log("   over its bound: every disk image deleted, --keep-failed or not")
            self._rm(sorted(set(glob.glob(os.path.join(self.a.work, "*.qcow2")) + glob.glob(os.path.join(self.a.work, "*.raw"))
                                + [os.path.join(self.a.work, b) for b in BASES])))
        else:
            self.bases_done(*BASES, "vars.fd")
        log(f"peak use of WORK_DIR: {self.peak / 2**30:.1f} GiB at {self.peak_at} (during {self.peak_case}); "
            f"{self.used() / 2**30:.1f} GiB left now" + (f", {len(self.kept)} files kept (--keep-failed)" if self.kept else ""))


JANITOR: Janitor | None = None


# ---- Room: the run's cmp-run.sh --reserve D M (--room) ------------------------------
# Each Q40 guest's peak use of WORK_DIR in GiB, the stick's bases included and nothing kept:
# the run.log line "WORK_DIR's peak since the mark" of a Q40 run that had kept nothing, the
# larger of chopin's and cinqcent's (stickstacks 20261210b, 20261211h3, 20261211zm and
# 20261214og1*: ubuntu26-zfsmirror 13.5 and 13.6, ubuntu26-raid 12.2-12.5, leap16 7.4-8.1).
Q40_PEAK_GIB = {
    "ubuntu26-luks": 10.0, "alpine324-luks": 3.7, "rocky10-lvm": 5.2, "alpine324-lvm": 3.5,
    "fedora44": 7.0, "leap16": 8.1, "ubuntu26-raid": 12.5, "rocky10-raid5": 5.9,
    "debian13-stack": 6.0, "ubuntu26-zfs": 8.3, "ubuntu26-zfsmirror": 13.6, "void-zbm-enc": 6.9,
    "solus49": 16.3, "arch-gptauto": 4.8,
}
# The other cases' peaks, the same way (the docstring's figures): Q5 and Q35 6.0, Q36-Q39 4.4,
# Q41 13.8 (chopin 20261214og1h, its largest part ubuntu26-zfsmirror), Q42 10.0; Q43, Q44: a
# guess, Q35's and their second disk (not run yet); Q43r, Q44r: a guess too, the part that
# holds Q43's (Q44's) backup and its restore at once, Q42's 10.0 (the same guest's backup
# and restore) and the two 512 MiB second disks; Q45 8.5: Q40's ubuntu26-zfs and its
# volume's 64 MiB; Q46 7.0: Q40's void-zbm-enc; Q47 7.1, Q48 6.5:
# Q40's fedora44 and rocky10-lvm with a little more; Q49 5.0: a guess; Q50 5.0: Q35's leap16; Q21,Q22 10.0
# and Q23,Q24 2.9 (2026-12-06).  Any other case: a full run's 15.3 (in Q10, 2026-12-06), the
# figure the full run's `--reserve 17 8` came from.
CASE_PEAK_GIB = {"Q5": 6.0, "Q35": 6.0, "Q36": 4.4, "Q37": 4.4, "Q38": 4.4, "Q39": 4.4, "Q41": 13.8,
                 "Q42": 10.0, "Q43": 7.0, "Q44": 7.0, "Q43r": 10.5, "Q44r": 10.5, "Q45": 8.5, "Q46": 7.0,
                 "Q47": 7.1, "Q48": 6.5, "Q49": 5.0, "Q50": 5.0,
                 "Q21": 10.0, "Q22": 10.0, "Q23": 2.9, "Q24": 2.9}
OTHER_PEAK_GIB = 15.3
# Cases of several parts (guests, or Q41's drops) that free each part as it ends: with
# --keep-failed an earlier part's kept files sit under a later part's peak.
MULTIPART = ("Q35", "Q36", "Q37", "Q38", "Q39", "Q41")
# M of the --reserve: a guest at -m 6144 and QEMU's own (every stacks run so far: 8).
ROOM_MEM_GIB = 8


def room_of(peak_gib: float) -> int:
    """A --reserve's D for a peak: the peak plus ~10%, up to a whole GiB (stick-backup.md's
    `--reserve 17 8` for the full run's 15.3).  Rounded to a millionth first, so that
    1.10 x 10.0 is 11, not 12."""
    return math.ceil(round(1.10 * peak_gib, 6))


def q40_order(guests: list[str]) -> list[str]:
    """Q40's guests, the largest peak first (Q40_PEAK_GIB; an unmeasured guest as the largest),
    the given order kept among equals: a failure kept by --keep-failed then sits only under
    smaller guests, so the run needs its largest guest's room, or the second's plus
    --keep-max, not the largest's plus --keep-max."""
    top = max(Q40_PEAK_GIB.values())
    return sorted(guests, key=lambda g: -Q40_PEAK_GIB.get(g, top))


def q40_guests(a: argparse.Namespace) -> list[str]:
    """Q40's guests as it runs them: --roundtrip-guests (else ROUNDTRIP), q40_order's order."""
    return q40_order(a.roundtrip_guests.split(",") if a.roundtrip_guests else list(ROUNDTRIP))


def room_needed(a: argparse.Namespace, cases: list[str]) -> tuple[int, list[str]]:
    """The D of the cmp-run.sh --reserve D ROOM_MEM_GIB that CASES (and Q40's guests, from A)
    need, and how: one line per part, "PART: PEAK [+ KEPT] -> D".  Each case frees its own
    files before the next (Q40 and Q41 each guest's), so D is the largest part's room, with
    --keep-max GiB kept under every part but the run's first (and under a MULTIPART case's
    parts).  --keep-failed without --keep-max keeps without a bound: counted as 0, said so.
    An unmeasured Q40 guest counts as the largest measured one."""
    keep = (a.keep_max or 0.0) if a.keep_failed else 0.0
    top = max(Q40_PEAK_GIB.values())
    parts: list[tuple[str, float, bool]] = []      # (name, peak, may sit over kept files)
    order = [c for c in ALL if c in cases] + [c for c in cases if c not in ALL]
    for c in order:
        if c == "Q40":
            for g in q40_guests(a):
                parts.append((f"Q40 {g}" + ("" if g in Q40_PEAK_GIB else " (unmeasured)"),
                              Q40_PEAK_GIB.get(g, top), bool(parts)))
        else:
            parts.append((c, CASE_PEAK_GIB.get(c, OTHER_PEAK_GIB), bool(parts) or c in MULTIPART))
    d, how = 0, []
    for name, peak, over_kept in parts:
        k = keep if over_kept else 0.0
        need = room_of(peak + k)
        d = max(d, need)
        how.append(f"{name}: {peak:g}" + (f" + {k:g} kept" if k else "") + f" -> {need}")
    if a.keep_failed and a.keep_max is None and len(parts) > 1:
        how.append("--keep-failed without --keep-max: what is kept has no bound, counted as 0")
    return d, how


class VM:
    running: list["VM"] = []

    def __init__(self, a: argparse.Namespace, name: str, disks: list[list[str]], uefi: bool = True,
                 vars_file: str | None = None, port: int | None = None, extra: list[str] | None = None,
                 serial: bool = False, wrap: list[str] | None = None, memory: int = 6144,
                 nic_addr: int | None = None):
        """SERIAL: the serial console takes input (type) and is watched (expect).  A BIOS
        boot (not UEFI) runs with graphics=off, so that SeaBIOS copies the screen (GRUB's
        menu) to the serial console, as OVMF does.  WRAP: a command QEMU's runs under
        (testvm/console-boot.py LOG KEY --, which owns the serial console then: not SERIAL).
        MEMORY: the VM's RAM in MiB (restored_memory: a SeaBIOS boot from NVMe needs less).
        NIC_ADDR: the network card's PCI slot (vmrun_nic_addr: where vm-run puts it, so that
        a restored system's interface name, enp0sN, matches its network config); else it
        takes the first slot free after the other devices.
        Raises WorkFull once WORK_DIR is over its bound (Janitor.over)."""
        if JANITOR is not None and JANITOR.over:
            raise WorkFull(JANITOR.over)
        self.a, self.name, self.port = a, name, port or a.port
        # The serial console's output (all of it), and how far expect has read.
        self.out, self.seen, self.eof = b"", 0, False
        self.cond = threading.Condition()
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", str(memory),
               "-display", "none", "-serial", "stdio", "-monitor", "none",
               "-machine", "q35" if uefi else "q35,graphics=off"]
        if uefi:
            cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/{CODE}",
                    "-drive", f"if=pflash,format=raw,unit=1,file={vars_file or a.vars}"]
        nic = ["-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{self.port}-:22", "-device", "virtio-net-pci,netdev=n"]
        if nic_addr is not None:
            # Before every other PCI device: QEMU gives one without addr= the next free
            # slot in command-line order, so qemu-xhci or a disk ahead would take NIC_ADDR.
            nic[-1] += f",addr={nic_addr:#x}"
            cmd += nic
        cmd += ["-device", "qemu-xhci,id=usb"]
        for d in disks:
            cmd += d
        cmd += extra or []
        if nic_addr is None:
            cmd += nic
        # QMP, for VM.qmp (device_del: a stick pulled out).
        self.qmp_path = f"{a.work}/qmp-{name}.sock"
        if os.path.exists(self.qmp_path):
            os.remove(self.qmp_path)
        cmd += ["-qmp", f"unix:{self.qmp_path},server=on,wait=off"]
        cmd = (wrap or []) + cmd
        self.wrapped = bool(wrap)
        log(f"== boot {name}: {' '.join(cmd)}")
        self.console = open(f"{a.work}/console-{name}.log", "ab")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE if serial else subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        VM.running.append(self)
        threading.Thread(target=self._drain, daemon=True).start()

    def _drain(self) -> None:
        # Always read, so that QEMU (and the guest's tty) never waits on a full pipe.
        while chunk := os.read(self.proc.stdout.fileno(), 65536):
            self.console.write(chunk)
            self.console.flush()
            with self.cond:
                self.out += chunk
                self.cond.notify_all()
        with self.cond:
            self.eof = True
            self.cond.notify_all()

    def expect(self, *patterns: str, timeout: float) -> tuple[int, re.Match[bytes]]:
        """Waits until one of the regexes PATTERNS matches the serial console's output after
        what the last expect took (the earliest match wins); returns its index and match."""
        pats = [re.compile(p.encode()) for p in patterns]
        end = time.monotonic() + timeout
        with self.cond:
            while True:
                found = [(m.start(), i, m) for i, p in enumerate(pats) if (m := p.search(self.out, self.seen))]
                if found:
                    _, i, m = min(found, key=lambda f: (f[0], f[1]))
                    self.seen = m.end()
                    break
                if self.eof:
                    raise EOFError(f"{self.name}: QEMU exited waiting for {patterns}")
                left = end - time.monotonic()
                if left <= 0:
                    raise TimeoutError(f"{self.name}: no {patterns} in {timeout:g} s")
                self.cond.wait(min(left, 5))
        if patterns[i] == MENU and m[1] is None:
            m = self.to_menu(m, max(60.0, end - time.monotonic()))
        return i, m

    def to_menu(self, m: re.Match[bytes], timeout: float) -> re.Match[bytes]:
        """MENU matched bko-rescue's first screen, M: its shell (s, after a Tab when no list has
        the focus, as boot-test.py's Console.to_menu), and there the console's menu
        (exec $BKO_MENU); that menu's match, OLD_MENU's."""
        self.type("s" if b"Arrows" in m[2] else "\ts")
        self.expect(r"[$#] $", timeout=60)
        self.type("exec $BKO_MENU\n")
        return self.expect(OLD_MENU, timeout=timeout)[1]

    def qmp(self, command: str, **arguments) -> dict:
        """One QMP command; its answer (events before it skipped)."""
        import socket
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(30)
            s.connect(self.qmp_path)
            f = s.makefile("rw")
            f.readline()
            for c in ({"execute": "qmp_capabilities"}, {"execute": command, "arguments": arguments}):
                f.write(json.dumps(c) + "\n")
                f.flush()
                while True:
                    r = json.loads(f.readline())
                    if "return" in r or "error" in r:
                        break
            return r

    def since(self, at: int) -> str:
        """The serial console's output from byte AT to what expect last took."""
        return self.out[at:self.seen].decode(errors="replace")

    def type(self, text: str) -> None:
        """TEXT on the serial console, 16 bytes at a time, paced as stick/boot-test.py's Console
        does for a slow console (the tty drops what its buffer can't hold).  Never logged: it
        may be the password."""
        data = text.encode()
        for i in range(0, len(data), 16):
            self.proc.stdin.write(data[i:i + 16])
            self.proc.stdin.flush()
            time.sleep(0.05)

    def ssh(self, command: str, timeout: int = 300, user: str = "backotter", key: str | None = None,
            check: bool = False, input: str | None = None) -> subprocess.CompletedProcess:
        # QEMU's user networking accepts before sshd is up: timeout matters.
        r = subprocess.run(["timeout", str(timeout), "ssh", *SSH_OPTS, "-i", key or self.a.key, "-p", str(self.port),
                            f"{user}@127.0.0.1", command], capture_output=True, text=True,
                           input=input if input is not None else "")
        with open(f"{self.a.work}/ssh-{self.name}.log", "a") as f:
            f.write(f"$ {command}\n{r.stdout}{r.stderr}[exit {r.returncode}]\n")
        if check and r.returncode != 0:
            raise RuntimeError(f"{self.name}: {command}: exit {r.returncode}\n{r.stdout[-2000:]}{r.stderr[-2000:]}")
        return r

    def root(self, command: str, timeout: int = 300, check: bool = False) -> subprocess.CompletedProcess:
        return self.ssh("sudo bash -c " + sh_quote(command), timeout, check=check)

    def wait_ssh(self, timeout: int = 420, user: str = "backotter", key: str | None = None) -> bool:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.proc.poll() is not None:
                return False
            if self.ssh("true", 15, user, key).returncode == 0:
                return True
            time.sleep(5)
        return False

    def inject(self, scripts: bool = True) -> None:
        """This checkout's stick scripts into /usr/local/bin (SCRIPTS; not while one of them
        runs: bash reads a script as it goes), the --holt bko-holt, and the password files."""
        if scripts:
            # bko-store too: the scripts call the one beside them (system.json, root-compare).
            files = [os.path.join(STICK_BIN, f) for f in ("bko-stick-lib", "bko-stick-backup", "bko-stick-restore",
                                                          "bko-stick-stacks", "bko-store")]
            subprocess.run(["timeout", "60", "scp", *SSH_OPTS, "-i", self.a.key, "-P", str(self.port), *files,
                            "backotter@127.0.0.1:/tmp/"], check=True, capture_output=True)
            self.root("install -m 644 /tmp/bko-stick-lib /usr/local/bin/ && "
                      "install -m 755 /tmp/bko-stick-backup /tmp/bko-stick-restore /tmp/bko-stick-stacks /tmp/bko-store "
                      "/usr/local/bin/", check=True)
        if self.a.holt:
            subprocess.run(["timeout", "120", "scp", *SSH_OPTS, "-i", self.a.key, "-P", str(self.port), self.a.holt,
                            "backotter@127.0.0.1:/tmp/bko-holt"], check=True, capture_output=True)
            self.root("install -m 755 /tmp/bko-holt /usr/local/bin/bko-holt && rm /tmp/bko-holt", check=True)
        # On stdin: sudo logs its command lines, and the journal goes to the stick.
        for f, pw in (("/run/sbk-pw", PW), ("/run/sbk-wrong", "wrong-password")):
            self.ssh(f"sudo sh -c 'umask 077; cat >{f}'", 30, check=True, input=pw)

    def tool(self, case: str, args: str, answer: str = "YES", timeout: int = 3600, env: str = "") -> tuple[int, str]:
        r = self.root(f"printf '%s\\n' {sh_quote(answer)} | {env} bko-stick-backup {args}; {RC_LOG}", timeout)
        out = r.stdout + r.stderr
        with open(f"{self.a.work}/{case}.out", "a") as f:
            f.write(f"### bko-stick-backup {args} (answer {answer})\n{out}\n")
        m = re.search(r"^rc=(\d+)\s*$", r.stdout, re.M)
        return (int(m.group(1)) if m else -1), out

    def restore_tool(self, case: str, args: str = "--password-file /run/sbk-pw", answers: str = "",
                     timeout: int = 3600) -> tuple[int, str]:
        """bko-stick-restore ARGS over SSH, ANSWERS (its lines: never the real password) on
        its stdin; its exit status and what it printed."""
        r = self.root(f"printf '%s' {sh_quote(answers)} | bko-stick-restore {args}; echo rc=$?", timeout)
        out = r.stdout + r.stderr
        with open(f"{self.a.work}/{case}.out", "a") as f:
            f.write(f"### bko-stick-restore {args} (answers {answers!r})\n{out}\n")
        m = re.search(r"^rc=(\d+)\s*$", r.stdout, re.M)
        return (int(m.group(1)) if m else -1), out

    def stop(self, timeout: int = 120) -> None:
        if self.proc.poll() is None:
            self.ssh("sudo systemctl poweroff", 20)
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.kill()
        self.console.close()

    def cut(self) -> None:
        """A power cut after what the guest wrote reached its disks: the guest paused, then
        QEMU quit, which closes its images and so writes a qcow2's cached metadata.  A KILL
        loses the L2 entries of clusters first written since the guest's last flush (N1,
        2026-12-10: btrfs's FUA superblock write with log_root, gone on both hosts)."""
        if self.proc.poll() is None:
            for c in ("stop", "quit"):
                try:
                    self.qmp(c)
                except (OSError, ValueError):
                    break
            try:
                self.proc.wait(timeout=90)
            except subprocess.TimeoutExpired:
                pass
        self.kill()

    def kill(self) -> None:
        if self.proc.poll() is None:
            if self.wrapped:
                # console-boot.py passes TERM on to QEMU; KILL would leave QEMU running.
                self.proc.terminate()
                try:
                    self.proc.wait(timeout=90)
                    return
                except subprocess.TimeoutExpired:
                    pass
            self.proc.kill()
            self.proc.wait()


def sh_quote(s: str) -> str:
    return "'" + s.replace("'", "'\\''") + "'"


def qimg(*args: str) -> None:
    subprocess.run(["qemu-img", *args], check=True, capture_output=True)


def put_holt(raw: str, holt: str) -> None:
    """HOLT as the bko-holt in RAW's BACKOTTER (partition 3), where copy_tools takes it
    from; as stick/add-ssh-key.sh writes its keys there."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    start = next(p["start"] for p in j["partitiontable"]["partitions"] if p["node"].endswith("3"))
    target = f"{raw}@@{start * 512}"
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    subprocess.run(["mdir", "-i", target, "::/backotter/bin/bko-holt"], check=True, capture_output=True, env=env)
    subprocess.run(["mcopy", "-o", "-i", target, holt, "::/backotter/bin/bko-holt"], check=True, capture_output=True, env=env)


def set_entry(a: argparse.Namespace, disk: str, entry: str | None) -> None:
    """Picks DISK's GRUB entry by its id path (docs/design/stick-backup-boot.md and boot-menu.md:
    other>bko-backup-serial): 'set bko_entry="ENTRY"' and "export bko_entry" at the top of its EFI partition's
    boot/grub/grub.cfg (partition 2), which then sources the menu, whose hook makes ENTRY
    the default with a 1 s timeout.  UEFI only.  None: no bko_entry, the menu's own
    default.  DISK is a qcow2 (an overlay of the stick); partition 2 is where stick.raw
    has it (a first run's GPT keeps it there).  Only the EFI partition changes: read
    through the raw driver's offset and size, written back with qemu-io."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", f"{a.work}/stick.raw"], capture_output=True, text=True,
                                  check=True).stdout)
    p2 = next(p for p in j["partitiontable"]["partitions"] if p["node"].endswith("2"))
    start, size = p2["start"], p2["size"]
    esp, cfg = f"{disk}.esp", f"{disk}.grub.cfg"
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    for f in (esp, cfg):
        if os.path.exists(f):
            os.remove(f)
    try:
        # (qemu-img dd can't skip that far: "cannot skip to specified offset".)
        subprocess.run(["qemu-img", "convert", "--image-opts", "-O", "raw",
                        f"driver=raw,offset={start * 512},size={size * 512},file.driver=qcow2,"
                        f"file.file.filename={disk.replace(',', ',,')}", esp], check=True, capture_output=True)
        old = subprocess.run(["mtype", "-i", esp, "::/boot/grub/grub.cfg"], check=True, capture_output=True,
                             text=True, env=env).stdout
        kept = [ln for ln in old.splitlines(True) if not ln.startswith(("set bko_entry=", "export bko_entry"))]
        with open(cfg, "w") as f:
            f.write((f'set bko_entry="{entry}"\nexport bko_entry\n' if entry else "") + "".join(kept))
        subprocess.run(["mcopy", "-o", "-i", esp, cfg, "::/boot/grub/grub.cfg"], check=True, capture_output=True, env=env)
        subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {esp} {start * 512} {size * 512}", disk],
                       check=True, capture_output=True)
    finally:
        for f in (esp, cfg):
            if os.path.exists(f):
                os.remove(f)
    log(f"   {os.path.basename(disk)}: GRUB entry {entry or '(the default)'}")


def overlay(path: str, backing: str, size: str | None = None) -> str:
    if os.path.exists(path):
        os.remove(path)
    qimg("create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", os.path.abspath(backing), path, *([size] if size else []))
    return path


def own_data(path: str) -> int:
    """Bytes of data an overlay holds itself: what a boot wrote to it."""
    r = subprocess.run(["qemu-img", "map", "--output=json", path], capture_output=True, text=True, check=True)
    return sum(e["length"] for e in json.loads(r.stdout) if e.get("depth") == 0 and e.get("data"))


def usb(name: str, path: str, serial: str = "BKOSTICK") -> list[str]:
    """A USB stick; its device's id is dev-NAME (VM.qmp's device_del unplugs it)."""
    return ["-drive", f"if=none,id={name},format=qcow2,file={path}",
            "-device", f"usb-storage,bus=usb.0,drive={name},serial={serial},bootindex=1,id=dev-{name}"]


def two_sticks(stick: str, other: str) -> list[list[str]]:
    """STICK, the one booted (serial BKOSTICK), on USB root port 2, and OTHER (BKOOTHER),
    boot index 3 (the internal disk has 2), on port 1.  Both on USB, as real sticks, so that OTHER is an external
    disk to the tools; OTHER's boot index makes OVMF connect it, so that GRUB sees it.  Which one Linux numbers first is a race (usb-storage
    scans each a second after it enumerates); stick/boot-test.py --other-stick puts the
    other one on SATA to make it first every time, and behind a hub OVMF would ignore
    STICK's boot index."""
    return [["-drive", f"if=none,id=other,format=qcow2,file={other}",
             "-device", "usb-storage,bus=usb.0,port=1,drive=other,serial=BKOOTHER,bootindex=3"],
            ["-drive", f"if=none,id=stick,format=qcow2,file={stick}",
             "-device", "usb-storage,bus=usb.0,port=2,drive=stick,serial=BKOSTICK,bootindex=1"]]


# The sticks as the guest sees them: "SERIAL NAME" a line, in /sys/block order.
STICKS = "lsblk -dnro SERIAL,NAME | awk '$1 ~ /^BKO(STICK|OTHER)$/'"


def nvme2(path: str, serial: str = "BKODATA") -> list[str]:
    return ["-drive", f"if=none,id=data,format=qcow2,file={path}", "-device", f"nvme,drive=data,serial={serial}"]


def nvme(path: str, boot: bool = False, serial: str = "BKOINTERNAL") -> list[str]:
    return ["-drive", f"if=none,id=internal,format=qcow2,file={path}",
            "-device", f"nvme,drive=internal,serial={serial}" + (",bootindex=2" if not boot else ",bootindex=1")]


class Results:
    def __init__(self, work: str):
        self.path = f"{work}/results.txt"
        self.fails: dict[str, list[str]] = {}

    def check(self, case: str, ok: bool, what: str) -> bool:
        line = f"{case} {'ok  ' if ok else 'FAIL'} {what}"
        log("  " + line)
        with open(self.path, "a") as f:
            f.write(line + "\n")
        self.fails.setdefault(case, [])
        if not ok:
            self.fails[case].append(what)
        return ok


def snapshots(vm: VM, booted: bool = False) -> int:
    """Snapshots on partition 4, by its label; BOOTED: the booted stick's (two sticks may
    both have a BKOBACKUP)."""
    dev = STICK_DEV + "; mount -o ro ${s}4" if booted else "mount -o ro LABEL=BKOBACKUP"
    r = vm.root(f"mkdir -p /mnt/sc && {dev} /mnt/sc && ls /mnt/sc/backotter/machines/*/repo/snapshots | grep -c '^[0-9a-f]'; umount /mnt/sc")
    try:
        return int(r.stdout.strip().splitlines()[0])
    except (ValueError, IndexError):
        return -1


def refused_case(a: argparse.Namespace, res: Results, case: str, stick: str, internal: str, expect: str) -> None:
    vm = VM(a, case, [usb("stick", stick), nvme(internal)])
    try:
        if not res.check(case, vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool(case, "--password-file /run/sbk-pw")
        res.check(case, rc == 1 and re.search(expect, out) is not None, f"refused ({expect!r}), exit {rc}")
        res.check(case, "Nothing was written" in out, "says nothing was written")
        res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions byte-identical (sha256 in the guest)")
    finally:
        vm.stop()
    res.check(case, own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check(case, own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


# Q4's compare: the unexpected changes in a `rustic-bko diff` of the snapshot with the
# restored tree, its output in the file named after this.
# The snapshot's /.bko-holt (system.json; LUKS headers) is never restored
# (backup-store.md): its "-" lines are taken off again.
CHANGES = r"""awk '
    /^-    "\/?\.bko-holt(\/[^"]*)?"$/ { n-- }
    /^(Files|Dirs|Symlinks|Others) *:/ {
        n += $7
        if ($1 == "Dirs") { n += ($5 > 1 ? $5 - 1 : 0) } else { n += $5 }
        if ($1 != "Others") { n += $9 }
    }
    /^T[[:space:]]/ { n++ }
    END { print n + 0 }'"""


def restore(vm: VM, res: Results, case: str, home_check: str | None = None) -> None:
    """Restores the blank internal disk from partition 4 as bko-realworld-1a does."""
    script = r"""
set -u
mkdir -p /mnt/q4 && mount -o ro LABEL=BKOBACKUP /mnt/q4 || exit 9
M=$(ls -d /mnt/q4/backotter/machines/*/ | head -n 1); M=${M%/}
# As README.txt has it (backup-store.md): the layout from the snapshot's own system.json.
mkdir -p -m 700 /run/q4l
bko-holt snapshot-layout /run/q4l/layout.json --repo "$M/repo" --password-file /run/sbk-pw --snapshot latest \
    --archiver /usr/local/bin/rustic-bko >/run/q4-snaplayout.txt 2>&1; echo "snaplayout=$?"; tail -n 5 /run/q4-snaplayout.txt
L=(bko-holt load /run/q4l/layout.json --map nvme0n1=/dev/nvme0n1 --erase /dev/nvme0n1 --repo "$M/repo"
   --password-file /run/sbk-pw --snapshot latest --archiver /usr/local/bin/rustic-bko)
# As README.txt has it: --only-disk when this bko-holt's load takes it.
h=$(bko-holt load --help 2>&1)
if grep -qE '^ +--only-disk[ =]' <<<"$h"; then L+=(--only-disk nvme0n1); echo "only-disk=yes"; else echo "only-disk=no"; fi
export RUSTIC_STRICT_EXIT=true
"${L[@]}" >/run/q4-plan.txt 2>&1; echo "plan=$?"; tail -n 30 /run/q4-plan.txt
"${L[@]}" --through restore --commit >/run/q4-restore.txt 2>&1; echo "restore=$?"; tail -n 30 /run/q4-restore.txt
rustic-bko -r "$M/repo" --password-file /run/sbk-pw --no-cache --no-progress diff latest:/ /mnt/bko-target >/run/q4-diff.txt 2>&1
echo "diff=$?"; tail -n 12 /run/q4-diff.txt
echo "changes=$(CHANGES /run/q4-diff.txt)"
HOMECHECK
"${L[@]}" --through close --commit >/run/q4-close.txt 2>&1; echo "close=$?"; tail -n 20 /run/q4-close.txt
"${L[@]}" --only status 2>&1 | tail -n 5
umount /mnt/q4
""".replace("HOMECHECK", home_check or "").replace("CHANGES", CHANGES)
    r = vm.root(script, 3600)
    out = r.stdout + r.stderr
    with open(f"{vm.a.work}/{case}.out", "a") as f:
        f.write("### restore\n" + out + "\n")
    for step in ("snaplayout", "plan", "restore", "diff", "close"):
        res.check(case, f"{step}=0" in out, f"bko-holt load / rustic {step} exit 0")
    if vm.a.holt:
        res.check(case, f"only-disk={'yes' if vm.a.holt_only_disk else 'no'}" in out,
                  f"load {'with' if vm.a.holt_only_disk else 'without'} --only-disk, as --holt's bko-holt takes it")
    m = re.search(r"changes=(\d+)", out)
    res.check(case, m is not None and m.group(1) == "0", f"compare: {m.group(1) if m else '?'} unexpected differences")
    vm.root("cat /run/q4-diff.txt", 60)


def restored_boot(a: argparse.Namespace, res: Results, case: str, disk: str, extra: str = "") -> str:
    vm = VM(a, case + "-restored", [nvme(disk, True)])
    out = ""
    try:
        up = vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("findmnt -n -o SOURCE /; systemctl is-system-running; " + extra, 60, "root", a.guest_key)
        out = r.stdout
        res.check(case, up and "/dev/nvme0n1" in r.stdout, "the restored guest boots and answers over SSH")
        log(r.stdout.strip())
        vm.ssh("poweroff", 20, "root", a.guest_key)
        try:
            vm.proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            vm.kill()
    finally:
        vm.kill()
        vm.console.close()
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    # Optional only for --room, which needs none of them.
    ap.add_argument("img", nargs="?")
    ap.add_argument("guest_dir", nargs="?")
    ap.add_argument("luks_dir", nargs="?")
    ap.add_argument("work", nargs="?")
    ap.add_argument("--port", type=int, default=2691)
    ap.add_argument("--cases")
    ap.add_argument("--other-img", help="another make-img.sh --test build, for Q18")
    ap.add_argument("--old-img", help="an image from before the two-stick fix (no live-media=), for Q17")
    ap.add_argument("--holt", help="a bko-holt for the stick, in place of the image's")
    ap.add_argument("--vms", default=os.path.join(os.path.expanduser("~"), "backotter-work", "vms"),
                    help="the guests' directories, for Q35-Q38 and Q40-Q50 (default ~/backotter-work/vms)")
    ap.add_argument("--stack-guests", help="Q35's guests, comma-separated (default: every one in STACKS)")
    ap.add_argument("--roundtrip-guests", help="Q40's guests, comma-separated (default: every one in ROUNDTRIP)")
    ap.add_argument("--save-repos", help="after each PASS or PARTIAL of Q5 and Q35-Q37, copy the machine folder "
                    "(its repo) and the test password to SAVE_REPOS/<guest> (stacks-d11-compare.py's --stick)")
    ap.add_argument("--keep-failed", action="store_true",
                    help="keep a failed case's disk images and overlays (and the bases) for debugging; "
                    "in Q35-Q41 only the failed guest's")
    ap.add_argument("--keep-max", type=float, metavar="GIB",
                    help="with --keep-failed, keep no more than GIB of failed files in all (the rest are "
                    "deleted as if passed): bounds WORK_DIR's use under a cmp-run.sh --reserve; "
                    "kept files count inside --work-max, and in what --room prints")
    ap.add_argument("--work-max", type=float, metavar="GIB",
                    help="stop the run (every guest killed, every disk image deleted) once WORK_DIR holds "
                    "more than GIB: the D of its cmp-run.sh --reserve D M; under what the cases "
                    "need (--room) the run is refused at once")
    ap.add_argument("--room", action="store_true",
                    help="print the D M of the cmp-run.sh --reserve these --cases (and --roundtrip-guests, "
                    "--keep-failed, --keep-max) need, and how on stderr, then exit: no other argument needed")
    a = ap.parse_args()
    if a.keep_max is not None and not a.keep_failed:
        ap.error("--keep-max needs --keep-failed")
    known = [*ALL, *STACK_CASES, "Q43r", "Q44r"]
    unknown = [c for c in (a.cases.split(",") if a.cases else []) if c not in known]
    if unknown:
        ap.error(f"--cases: no such case: {', '.join(c or repr(c) for c in unknown)}")
    if a.room:
        d, how = room_needed(a, a.cases.split(",") if a.cases else list(ALL))
        for line in how:
            print(line, file=sys.stderr)
        print(f"{d} {ROOM_MEM_GIB}")
        return 0
    if not a.work:
        ap.error("TEST_IMG GUEST_DIR LUKS_GUEST_DIR WORK_DIR are needed (all but --room)")
    log(f"this checkout: {REPO}")
    if a.work_max is not None and a.keep_max is not None and a.keep_max >= a.work_max:
        ap.error("--keep-max must be under --work-max")
    a.holt_only_disk = False
    if a.holt:
        a.holt = os.path.abspath(a.holt)
        h = subprocess.run([a.holt, "load", "--help"], capture_output=True, text=True)
        a.holt_only_disk = re.search(r"^ +--only-disk[ =]", h.stdout + h.stderr, re.M) is not None
        a.holt_sha = subprocess.run(["sha256sum", a.holt], capture_output=True, text=True, check=True).stdout.split()[0]
        log(f"--holt {a.holt}: sha256 {a.holt_sha}, load {'takes' if a.holt_only_disk else 'has no'} --only-disk")
    skipped: list[str] = []
    if a.cases:
        cases = a.cases.split(",")
        for c, opt, img in (("Q17", "--old-img", a.old_img), ("Q18", "--other-img", a.other_img)):
            if c in cases and not img:
                ap.error(f"{c} needs {opt}")
        if "Q22" in cases and "Q21" not in cases:
            ap.error("Q22 needs Q21 (its stick is Q21's)")
        for c in ("Q43", "Q44"):
            if f"{c}r" in cases and c not in cases:
                ap.error(f"{c}r needs {c} (the backup it restores is {c}'s)")
    else:
        cases = [c for c in ALL if not (c == "Q17" and not a.old_img or c == "Q18" and not a.other_img)]
        for c, opt in (("Q17", "--old-img"), ("Q18", "--other-img")):
            if c not in cases:
                log(f"SKIP {c}: no {opt} given; {c} isn't run")
                skipped.append(c)
    # The room these cases need (--room's D): refused at once under --work-max, rather than a
    # STOP hours in; logged without it.
    need, how = room_needed(a, cases)
    if "Q40" in cases:
        log(f"Q40's guests, the largest first (room): {','.join(q40_guests(a))}")
    if a.work_max is not None and a.work_max < need:
        for line in how:
            log(f"   room: {line}")
        ap.error(f"--work-max {a.work_max:g} is under the {need} GiB these cases need: run under "
                 f"cmp-run.sh --reserve {need} {ROOM_MEM_GIB} with --work-max {need} (--room prints it), "
                 "or with fewer --cases or --roundtrip-guests, or a smaller --keep-max")
    log(f"room: these cases need cmp-run.sh --reserve {need} {ROOM_MEM_GIB}"
        + (f", --work-max {a.work_max:g}" if a.work_max is not None else ", no --work-max given"))
    a.work = os.path.abspath(a.work)
    os.makedirs(a.work, exist_ok=True)

    def disk_of(d: str) -> str:
        g = [x for x in glob.glob(os.path.join(d, "*.qcow2")) if "overlay" not in os.path.basename(x)]
        if len(g) != 1:
            sys.exit(f"want one qcow2 in {d}, found {g}")
        return g[0]
    guest = disk_of(a.guest_dir)
    a.vms = os.path.abspath(a.vms)
    if a.save_repos:
        a.save_repos = os.path.abspath(a.save_repos)
    a.guest = guest
    a.guest_key = os.path.join(a.guest_dir, "id_ed25519")
    a.key = f"{a.work}/stick_key"
    a.vars = f"{a.work}/vars.fd"
    res = Results(a.work)
    w = a.work
    global JANITOR
    JANITOR = jan = Janitor(a, res)

    def case(c: str) -> bool:
        if c in cases:
            jan.case = c
        return c in cases

    # ---- The sticks --------------------------------------------------------------
    # Only the bases the cases asked for use (each is a copy of the image, ~1.3 GiB).
    need = {"stick.raw", "image-sector0", "stick-base.qcow2"}
    if any(c in cases for c in ("Q6", "Q23", "Q10", "Q15")):
        need.add("small-base.qcow2")
    if any(c in cases for c in ("Q10", "Q15")):
        need.add("q10-base.qcow2")
    if "Q7" in cases:
        need.add("foreign-base.qcow2")
    if not all(os.path.exists(f"{w}/{b}") for b in need):
        log("== making the sticks")
        if not os.path.exists(a.key):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
        raw = f"{w}/stick.raw"
        subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
        subprocess.run([ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
        if a.holt:
            put_holt(raw, a.holt)
        with open(raw, "rb") as f:
            open(f"{w}/image-sector0", "wb").write(f.read(512))
        if "small-base.qcow2" in need:
            qimg("convert", "-O", "qcow2", raw, f"{w}/small-base.qcow2")
            qimg("resize", "-q", f"{w}/small-base.qcow2", "4G")
        if "q10-base.qcow2" in need:
            # Q10's: the image, and room for the guest without its /home only.
            shutil.copy(f"{w}/small-base.qcow2", f"{w}/q10-base.qcow2")
        if "foreign-base.qcow2" in need:
            # A partition 4 that isn't ours: sgdisk on the raw file, sector 0 kept.
            foreign = f"{w}/foreign.raw"
            subprocess.run(["cp", "--sparse=always", raw, foreign], check=True)
            os.truncate(foreign, 256 << 30)
            subprocess.run([SGDISK, "-e", foreign], check=True, capture_output=True)
            subprocess.run([SGDISK, "-a", "2048", "-n", "4:0:+2G", "-t", "4:8300", "-c", "4:DATA", foreign], check=True, capture_output=True)
            with open(foreign, "r+b") as f:
                f.write(open(f"{w}/image-sector0", "rb").read())
            qimg("convert", "-O", "qcow2", foreign, f"{w}/foreign-base.qcow2")
            os.remove(foreign)
        qimg("convert", "-O", "qcow2", raw, f"{w}/stick-base.qcow2")
        qimg("resize", "-q", f"{w}/stick-base.qcow2", "256G")
        # Kept: Q12 and Q20 write the image over a used stick again.
    # Q17's and Q18's other sticks: OLD_IMG's booted (an SSH key on it), IMG2's not.
    for c, img, base, key in (("Q17", a.old_img, "old-base.qcow2", True), ("Q18", a.other_img, "other-base.qcow2", False)):
        if c in cases and not os.path.exists(f"{w}/{base}"):
            raw = f"{w}/{base}.raw"
            subprocess.run(["cp", "--sparse=always", img, raw], check=True)
            if key:
                subprocess.run([ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
            qimg("convert", "-O", "qcow2", raw, f"{w}/{base}")
            qimg("resize", "-q", f"{w}/{base}", "256G")
            os.remove(raw)
    if not os.path.exists(a.vars):
        shutil.copy(f"{OVMF}/{VARS}", a.vars)
    stick = f"{w}/stick.qcow2"
    internal = f"{w}/internal.qcow2"

    # ---- Refusals ----------------------------------------------------------------
    # Each case's files go as it ends (jan.done), each base after its last case.
    if case("Q6"):
        refused_case(a, res, "Q6", overlay(f"{w}/q6-stick.qcow2", f"{w}/small-base.qcow2"),
                     overlay(f"{w}/q6-internal.qcow2", guest), r"this stick is too small for backups: it is 4\.0 GiB")
        jan.done(("Q6",), "q6-*.qcow2")
    if case("Q23"):
        q23(a, res, guest)
        jan.done(("Q23",), "q23-*.qcow2")
    jan.bases_done("small-base.qcow2")
    if case("Q7"):
        refused_case(a, res, "Q7", overlay(f"{w}/q7-stick.qcow2", f"{w}/foreign-base.qcow2"),
                     overlay(f"{w}/q7-internal.qcow2", guest), r"partition 4 is named 'DATA'")
        jan.done(("Q7",), "q7-*.qcow2")
    jan.bases_done("foreign-base.qcow2")
    # ---- Stacked disks (docs/design/stick-stacks.md) ------------------------------
    if case("Q5"):
        q5(a, res)
        jan.done(("Q5",), "q5-*.qcow2")
    for c, fn in (("Q35", q35), ("Q36", q36), ("Q37", q37), ("Q38", q38), ("Q39", q39), ("Q40", q40), ("Q41", q41),
                  ("Q42", q42), ("Q45", q45), ("Q46", q46), ("Q47", q47), ("Q48", q48), ("Q49", q49), ("Q50", q50)):
        if case(c):
            fn(a, res)
            jan.done((c,), f"{c.lower()}-*.qcow2", f"{c.lower()}-*.raw", f"{c.lower()}-*.fd")
    # Q43r and Q44r restore Q43's and Q44's backups, in the same part: their files are those
    # cases' (q43-*, q44-*), and go when both have ended.
    for c, fn in (("Q43", q43), ("Q44", q44)):
        if case(c):
            fn(a, res, f"{c}r" in cases and case(f"{c}r"))
            jan.done((c, f"{c}r"), f"{c.lower()}-*.qcow2", f"{c.lower()}-*.raw", f"{c.lower()}-*.fd")
    jan.bases_done("rt-stick0.qcow2")

    # ---- The backup at boot (docs/design/stick-backup-boot.md) --------------------
    if case("Q21"):
        q21(a, res, guest, "Q22" in cases and case("Q22"))
        jan.done(("Q21", "Q22"), "q21-*.qcow2", "q22-*.qcow2")
    if case("Q24"):
        q24(a, res, guest)
        jan.done(("Q24",), "q24-*.qcow2")

    # ---- The restore from the stick (docs/design/stick-restore-boot.md) ----------
    if any(c in cases for c in RCASES):
        jan.case = "R"
        if make_rbase(a, res, guest):
            for c, fn in (("Q32", q32), ("Q25", q25), ("Q26", q26), ("Q27", q27), ("Q28", q28), ("Q29", q29),
                          ("Q30", q30), ("Q31", q31), ("Q33", q33), ("Q34", q34)):
                if case(c):
                    fn(a, res)
                    jan.done((c,), f"{c.lower()}-*.qcow2")
        else:
            for c in RCASES:
                if c in cases:
                    res.check(c, False, "the restore cases' stick (case R, its first run) failed")
        jan.bases_done("r-base.qcow2", "r-stick0.qcow2")

    for c, fn in (("Q13", q13), ("Q16", q16), ("Q17", q17), ("Q18", q18), ("Q19", q19)):
        if case(c):
            fn(a, res, guest)
            jan.done((c,), f"{c.lower()}-*.qcow2")
        if c in ("Q17", "Q18"):
            jan.bases_done({"Q17": "old-base.qcow2", "Q18": "other-base.qcow2"}[c])

    # ---- Q1: the first run -------------------------------------------------------
    if case("Q1"):
        overlay(stick, f"{w}/stick-base.qcow2")
        overlay(internal, guest)
        vm = VM(a, "Q1", [usb("stick", stick), nvme(internal)])
        try:
            res.check("Q1", vm.wait_ssh(), "the stick boots and answers over SSH")
            vm.inject()
            before = vm.root(FINGERPRINT).stdout
            rc, out = vm.tool("Q1", "--dry-run --password-file /run/sbk-pw")
            res.check("Q1", rc == 0 and "DRY RUN: every check is made." in out and "Partition 4 will be added to the stick" in out,
                      f"--dry-run says what it would do, exit {rc}")
            rc, out = vm.tool("Q1", "--password-file /run/sbk-pw", answer="no")
            res.check("Q1", rc == 1 and "YES wasn't typed" in out, f"answering no stops, exit {rc}")
            res.check("Q1", vm.root(FINGERPRINT).stdout == before, "--dry-run and no wrote nothing (sha256)")
            rc, out = vm.tool("Q1", "--password-file /run/sbk-pw")
            res.check("Q1", rc == 0 and "RESULT: PASS" in out, f"first run PASS, exit {rc}")
            res.check("Q1", out.rstrip().splitlines()[-2:-1] == [DONE] or DONE in out, "its last line says to turn the PC off, and then take the stick out")
            first_run_checks(vm, res, "Q1", out)
        finally:
            vm.stop()

    # ---- Q2: BIOS boot of the grown stick ---------------------------------------
    if case("Q2"):
        vm = VM(a, "Q2-bios", [usb("stick", stick), nvme(internal)], uefi=False)
        try:
            ok = vm.wait_ssh()
            r = vm.root(STICK_DEV + "; lsblk -no NAME,PARTLABEL $s; test -d /sys/firmware/efi && echo EFI || echo BIOS")
            res.check("Q2", ok and "BIOS" in r.stdout and "BKOBACKUP" in r.stdout, "the grown stick boots under SeaBIOS")
        finally:
            vm.stop()

    # ---- Q2 (UEFI), Q8, Q3 -------------------------------------------------------
    if any(case(c) for c in ("Q2", "Q8", "Q3")):
        vm = VM(a, "Q3", [usb("stick", stick), nvme(internal)])
        try:
            ok = vm.wait_ssh()
            r = vm.root("test -d /sys/firmware/efi && echo EFI")
            res.check("Q2", ok and "EFI" in r.stdout, "the grown stick boots under OVMF")
            vm.inject()
            n0 = snapshots(vm)
            if "Q8" in cases:
                rc, out = vm.tool("Q8", "--password-file /run/sbk-wrong")
                res.check("Q8", rc == 1 and "password doesn't open" in out, f"wrong password refused, exit {rc}")
                res.check("Q8", "backing up" not in out and "Type YES" not in out, "refused before the confirmation and any backup")
                res.check("Q8", snapshots(vm) == n0, f"no new snapshot ({n0})")
            if "Q3" in cases:
                rc, out = vm.tool("Q3", "--password-file /run/sbk-pw")
                res.check("Q3", rc == 0 and "RESULT: PASS" in out and DONE in out, f"second run PASS, exit {rc}")
                res.check("Q3", "is this stick's.  The backups on it are kept." in out and re.search(r"rustic-bko .* init$", out, re.M) is None,
                          "reuses partition 4 and the repository (no init)")
                n1 = snapshots(vm)
                res.check("Q3", n1 == n0 + 1, f"snapshots {n0} -> {n1}")
        finally:
            vm.stop()

    if case("Q14"):
        q14(a, res, stick, internal)

    # ---- Q9: killed mid-backup, then a rerun ------------------------------------
    if case("Q9"):
        vm = VM(a, "Q9-kill", [usb("stick", stick), nvme(internal)])
        killed = False
        try:
            vm.wait_ssh()
            vm.inject()
            n0 = snapshots(vm)
            vm.root("printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q9.out 2>&1 &", 30)
            end = time.monotonic() + 900
            while time.monotonic() < end:
                if "Saving this PC's files" in vm.root("cat /run/q9.out", 30).stdout:
                    time.sleep(2)
                    out = vm.root("cat /run/q9.out", 30).stdout
                    killed = "Checking the backup" not in out
                    vm.kill()
                    with open(f"{w}/Q9.out", "a") as f:
                        f.write("### the killed run, as far as it got\n" + out)
                    break
                time.sleep(2)
        finally:
            vm.kill()
            vm.console.close()
        res.check("Q9", killed, "QEMU killed during the backup step")
        vm = VM(a, "Q9-rerun", [usb("stick", stick), nvme(internal)])
        try:
            vm.wait_ssh()
            vm.inject()
            r = vm.root("mkdir -p /mnt/p && mount LABEL=BKOBACKUP /mnt/p && M=$(ls -d /mnt/p/backotter/machines/*/ | head -n 1) && "
                        "rustic-bko -r $M/repo --password-file /run/sbk-pw --no-cache --no-progress check; echo check=$?; umount /mnt/p", 1800)
            with open(f"{w}/Q9.out", "a") as f:
                f.write("### rustic-bko check after the kill\n" + r.stdout + r.stderr)
            res.check("Q9", "check=0" in r.stdout, "the repository checks clean after the kill")
            rc, out = vm.tool("Q9", "--password-file /run/sbk-pw")
            res.check("Q9", rc == 0 and DONE in out, f"the rerun PASSes, exit {rc}")
            res.check("Q9", snapshots(vm) == n0 + 1, "one new snapshot")
        finally:
            vm.stop()

    # Q4 needs the stick only.
    jan.done(("Q1", "Q2", "Q8", "Q3", "Q14", "Q9"), "internal.qcow2")

    # ---- Q4: restore from partition 4, and boot it ------------------------------
    if case("Q4"):
        blank = f"{w}/q4-internal.qcow2"
        qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
        vm = VM(a, "Q4", [usb("stick", stick), nvme(blank)])
        try:
            vm.wait_ssh()
            vm.inject()
            restore(vm, res, "Q4")
        finally:
            vm.stop()
        restored_boot(a, res, "Q4", blank)
    jan.done(("Q1", "Q2", "Q8", "Q3", "Q14", "Q9", "Q4"), "stick.qcow2", "q4-*.qcow2")

    for c, fn in (("Q11", q11), ("Q12", q12), ("Q20", q20), ("Q15", q15), ("Q10", q10)):
        if case(c):
            fn(a, res, guest)
            jan.done((c,), f"{c.lower()}-*.qcow2")
        if c == "Q20":
            # Q15's and Q10's sticks are made over q10-base.
            jan.bases_done("stick-base.qcow2", "stick.raw", "image-sector0")
        elif c == "Q10":
            jan.bases_done("q10-base.qcow2")

    jan.case = "the end"
    jan.finish()
    log("== results")
    bad = {c: f for c, f in res.fails.items() if f}
    for c in cases:
        log(f"{c}: {'FAIL: ' + '; '.join(bad[c]) if c in bad else ('PASS' if c in res.fails else 'not run')}")
    for c in skipped:
        log(f"{c}: SKIP (its image wasn't given)")
    # A case without a result never ran: no pass.
    return 1 if bad or any(c not in res.fails for c in cases) else 0


def virtual_size(path: str) -> int:
    r = subprocess.run(["qemu-img", "info", "--output=json", path], capture_output=True, text=True, check=True)
    return json.loads(r.stdout)["virtual-size"]


def q10(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with room for the guest without its /home, which gets ~6 GiB of
    data in a user's folder first.  --exclude /home must pass, and the restore
    keep /home/<user> (empty, owner and mode as they were)."""
    w = a.work
    internal = overlay(f"{w}/q10-internal.qcow2", guest)
    # Seed /home/q10user in the guest itself, as root over its own SSH.
    vm = VM(a, "Q10-seed", [nvme(internal, True)])
    try:
        vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("set -e; id q10user >/dev/null 2>&1 || useradd -m -s /bin/bash q10user; chmod 0710 /home/q10user; "
                   "head -c 6G /dev/urandom >/home/q10user/big.bin; chown q10user: /home/q10user/big.bin; "
                   "stat -c '%n %U %G %a' /home/q10user /home/*; df -B1 --output=used / | tail -n 1; sync; echo seeded",
                   900, "root", a.guest_key)
        res.check("Q10", "seeded" in r.stdout, "seeded 6 GiB in /home/q10user")
        homes = r.stdout
        vm.ssh("poweroff", 20, "root", a.guest_key)
        vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()
    # Room: the image's ~1.2 GiB, plus what the system uses without /home,
    # plus the margin; not enough with /home.
    used = int(re.findall(r"^(\d+)$", homes, re.M)[-1])
    without = used - (6 << 30)
    need_without = without + without // 10 + (4 << 30)
    size = ((1300 << 20) + need_without + (3 << 30)) >> 20 << 20   # qemu-img wants whole sectors
    stick = overlay(f"{w}/q10-stick.qcow2", f"{w}/q10-base.qcow2")
    qimg("resize", "-q", stick, str(size))
    log(f"Q10: guest uses {used >> 20} MiB, {without >> 20} without /home; stick {size >> 20} MiB")
    vm = VM(a, "Q10", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        rc, out = vm.tool("Q10", "--password-file /run/sbk-pw", answer="")
        res.check("Q10", rc == 1 and "it may not fit: " in out and "/home" in out, f"without --exclude: refused, /home offered, exit {rc}")
        rc, out = vm.tool("Q10", "--password-file /run/sbk-pw --exclude /home")
        res.check("Q10", rc == 3 and "RESULT: PARTIAL.  " in out and "RESULT: PASS" not in out, f"--exclude /home: PARTIAL, exit {rc}")
        res.check("Q10", re.search(r"^  what is in /home \([^)]*\): you left it out$", out, re.M) is not None,
                  "the result names /home as left out by choice")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && M=$(ls -d /mnt/p/backotter/machines/*/ | head -n 1) && "
                    "grep -i 'you left it out' $M/README.txt; rustic-bko -r $M/repo --password-file /run/sbk-pw --no-cache --no-progress snapshots; umount /mnt/p", 300)
        res.check("Q10", "excluded:/home" in r.stdout, "snapshot tagged excluded:/home")
        res.check("Q10", re.search(r"what is in /home .*: you left it out", r.stdout) is not None, "README.txt says so")
    finally:
        vm.stop()
    blank = f"{w}/q10-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
    vm = VM(a, "Q10-restore", [usb("stick", stick), nvme(blank)])
    try:
        vm.wait_ssh()
        vm.inject()
        restore(vm, res, "Q10")
    finally:
        vm.stop()
    out = restored_boot(a, res, "Q10", blank, "stat -c '%n %U %G %a' /home/q10user /home/*; ls -A /home/q10user | wc -l")
    want = re.search(r"^/home/q10user \S+ \S+ \d+$", homes, re.M)
    res.check("Q10", want is not None and want.group(0) in out, f"/home/q10user restored with its owner and mode ({want.group(0) if want else '?'})")
    res.check("Q10", re.search(r"^0$", out, re.M) is not None, "/home/q10user restored empty")


def first_run_checks(vm: VM, res: Results, case: str, out: str) -> None:
    """Q1's checks of a stick after its first run PASSed (OUT: what the run printed): its GPT,
    sector 0, stick.json, partition 4's marker, README.txt and RESULT."""
    a, w = vm.a, vm.a.work
    r = vm.root(STICK_DEV + "; sgdisk -p $s; sgdisk -v $s; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL $s; "
                "dd if=$s bs=512 count=1 status=none | sha256sum; "
                "mkdir -p /mnt/c && mount -o ro ${s}3 /mnt/c && cat /mnt/c/backotter/stick.json; "
                "cp /mnt/c/backotter/bin/bko-holt /root/q1-holt; umount /mnt/c; chmod 700 /root/q1-holt; "
                "h=$(/root/q1-holt load --help 2>&1); rm -f /root/q1-holt; echo \"holt-only-disk=$(grep -cE '^ +--only-disk[ =]' <<<\"$h\")\"; "
                "mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && cat /mnt/p/backotter-backup.json && "
                "btrfs subvolume list /mnt/p && find /mnt/p/backotter -maxdepth 4 | head -n 40 && "
                "cat /mnt/p/backotter/store.json /mnt/p/backotter/README.txt && "
                "cat /mnt/p/backotter/machines/*/README.txt && cat /mnt/p/backotter/machines/*/backups.txt && "
                "cat /mnt/p/backotter/machines/*/logs/*/RESULT; "
                "echo old-folder=$(ls -d /mnt/p/backups/machines/*/ 2>/dev/null | wc -l); "
                "M=$(ls -d /mnt/p/backotter/machines/*/ | head -n 1) && "
                "rustic-bko -r ${M}repo --password-file /run/sbk-pw --no-cache --no-progress dump latest:/.bko-holt/system.json "
                "| python3 -c 'import json,sys; d=json.load(sys.stdin); print(\"system-json=\" + d[\"format\"], bool(d.get(\"layout\")))'; "
                "btrfs filesystem df /mnt/p; umount /mnt/p")
    log(r.stdout)
    sec0 = subprocess.run(["sha256sum", f"{w}/image-sector0"], capture_output=True, text=True).stdout.split()[0]
    res.check(case, sec0 in r.stdout, "sector 0 is the image's, byte for byte")
    res.check(case, re.search(r"^\s*4\s.*BKOBACKUP", r.stdout, re.M) is not None, "partition 4 BKOBACKUP in the GPT")
    res.check(case, "No problems found" in r.stdout, "sgdisk -v finds no problems")
    sid = re.search(r'"stick_id": "([0-9a-f-]{36})"', r.stdout)
    res.check(case, sid is not None and r.stdout.count(sid.group(1)) >= 2, "stick_id in stick.json and backotter-backup.json")
    res.check(case, re.search(r"^PASS", r.stdout, re.M) is not None, "RESULT PASS saved on partition 4")
    # The one layout (backup-store.md): store.json, backups.txt, and the snapshot's own system.json.
    res.check(case, '"backotter-store"' in r.stdout and "old-folder=0" in r.stdout,
              "backotter/store.json at partition 4's top; no backups/machines folder")
    res.check(case, re.search(r"^bko\d{10}\s+checked\s", r.stdout, re.M) is not None, "backups.txt lists a checked backup")
    res.check(case, "system-json=backotter-system True" in r.stdout, "the snapshot carries /.bko-holt/system.json with its layout")
    # README.txt's restore command: --only-disk exactly when the stick's bko-holt load takes it.
    m = re.search(r"^holt-only-disk=(\d+)$", r.stdout, re.M)
    takes = m is not None and m.group(1) != "0"
    # The disk by its /dev/disk/by-id name, or nvme0n1 where udev gave it none (F9).
    readme = re.search(r"--only-disk (?:nvme0n1|/dev/disk/by-id/\S+) ", r.stdout) is not None
    res.check(case, re.search(r"^ +--map nvme0n1=(?:/dev/disk/by-id/\S+|/dev/nvme0n1) --erase ", r.stdout, re.M)
              is not None and re.search(r"^ +nvme0n1, serial ", r.stdout, re.M) is not None,
              "README.txt's load names the disk by its by-id name, its serial beside it")
    res.check(case, m is not None and readme == takes,
              f"README.txt {'has' if readme else 'has no'} --only-disk; the stick's bko-holt load "
              f"{'takes' if takes else 'has no'} it")
    if a.holt:
        res.check(case, a.holt_sha in out, "the run used --holt's bko-holt (its sha256 in the log)")


def first_run(vm: VM, res: Results, case: str, what: str = "first run", args: str = "",
              lacks: str = "") -> str:
    """A run that must PASS; LACKS, a line of what it was told to leave out: be PARTIAL, naming it."""
    rc, out = vm.tool(case, "--password-file /run/sbk-pw " + args)
    want = "PARTIAL" if lacks else "PASS"
    res.check(case, rc == (3 if lacks else 0) and f"RESULT: {want}." in out and lacks in out and DONE in out, f"{what} {want}, exit {rc}")
    return out


def q11(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A first run stopped right after adding partition 4 (the test hook);
    the rerun finishes the partition and passes."""
    w = a.work
    stick = overlay(f"{w}/q11-stick.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q11", [usb("stick", stick), nvme(overlay(f"{w}/q11-internal.qcow2", guest))])
    try:
        res.check("Q11", vm.wait_ssh(), "the stick boots and answers over SSH")
        vm.inject()
        rc, out = vm.tool("Q11", "--password-file /run/sbk-pw", env="BKO_STICK_BACKUP_TEST_STOP=after-partition")
        res.check("Q11", rc == 1 and "test hook: stopping after adding partition 4" in out, f"first run stopped by the hook, exit {rc}")
        r = vm.root(STICK_DEV + "; dd if=$s bs=512 count=1 status=none | sha256sum; blkid -p ${s}4; "
                    "mkdir -p /mnt/c && mount -o ro ${s}3 /mnt/c && ls -R /mnt/c/backotter/stick-backup; umount /mnt/c")
        sec0 = subprocess.run(["sha256sum", f"{w}/image-sector0"], capture_output=True, text=True).stdout.split()[0]
        res.check("Q11", sec0 in r.stdout, "sector 0 is the image's after the stop")
        res.check("Q11", "sector0" in r.stdout and "gpt-before.sgdisk" in r.stdout, "the old GPT and sector 0 saved on BACKOTTER")
        out = first_run(vm, res, "Q11", "the rerun")
        res.check("Q11", "was left unfinished by a run that was stopped." in out, "the confirm screen names the unfinished partition")
    finally:
        vm.stop()
    vm = VM(a, "Q11-bios", [usb("stick", stick)], uefi=False)
    try:
        res.check("Q11", vm.wait_ssh(), "the stick still boots under SeaBIOS")
    finally:
        vm.stop()


def q12(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with an old BKOBACKUP, the image written over it again: refused,
    nothing written, the old backups named; --wipe-old-backups passes."""
    w = a.work
    used = overlay(f"{w}/q12-used.qcow2", f"{w}/stick-base.qcow2")
    internal = overlay(f"{w}/q12-internal.qcow2", guest)
    vm = VM(a, "Q12-first", [usb("stick", used), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q12", "the stick's first run")
    finally:
        vm.stop()
    raw = f"{w}/stick.raw"
    subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {raw} 0 {os.path.getsize(raw)}", used],
                   check=True, capture_output=True)
    stick = overlay(f"{w}/q12-stick.qcow2", used)
    vm = VM(a, "Q12", [usb("stick", stick), nvme(internal)])
    try:
        res.check("Q12", vm.wait_ssh(), "the rewritten stick boots")
        vm.inject()
        r = vm.root(STICK_DEV + "; sfdisk -d $s | grep -c '^/dev'")
        res.check("Q12", r.stdout.strip() == "3", f"the rewritten stick's GPT has 3 partitions ({r.stdout.strip()})")
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q12", "--password-file /run/sbk-pw")
        res.check("Q12", rc == 1 and "OLD BACKUPS ARE STILL ON THE STICK" in out and "--wipe-old-backups" in out,
                  f"refused, naming the old backups, exit {rc}")
        res.check("Q12", "Nothing was written" in out and vm.root(FINGERPRINT).stdout == before, "nothing written (sha256)")
    finally:
        vm.stop()
    res.check("Q12", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    vm = VM(a, "Q12-wipe", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        out = first_run(vm, res, "Q12", "--wipe-old-backups", "--wipe-old-backups")
        res.check("Q12", "the stick holds OLD BACKUPS where partition 4 goes.  It will be LOST." in out, "the confirm screen names the wipe")
    finally:
        vm.stop()


def q20(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A used stick with the image written over it again, over the old partition
    4's first superblock: the 2026-12-06 image's tail (xorriso's padding and the
    backup GPT) runs 0.19 MiB past the MiB where partition 4 starts, so it takes
    the superblock 64 KiB in, and only its mirror (64 MiB in) is left.  Refused,
    naming the mirror; the copy-off command the refusal prints copies the
    repository onto another disk, where it checks clean; nothing written to the
    stick; --wipe-old-backups passes."""
    w = a.work
    used = overlay(f"{w}/q20-used.qcow2", f"{w}/stick-base.qcow2")
    internal = overlay(f"{w}/q20-internal.qcow2", guest)
    vm = VM(a, "Q20-first", [usb("stick", used), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q20", "the stick's first run")
    finally:
        vm.stop()
    raw = f"{w}/stick.raw"
    size = os.path.getsize(raw)
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    end = max(p["start"] + p["size"] for p in j["partitiontable"]["partitions"]) * 512
    p4 = (end + (1 << 20) - 1) >> 20 << 20
    sb_end = p4 + (64 << 10) + 4096
    subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {raw} 0 {size}", used], check=True, capture_output=True)
    if size < sb_end:
        subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -z {size} {sb_end - size}", used], check=True, capture_output=True)
    log(f"   the image ({size} bytes) written over the used stick; partition 4 was at {p4}, its first superblock ends at "
        f"{sb_end}: " + (f"zeros from {size} to there" if size < sb_end else "the image's tail covers it"))
    stick = overlay(f"{w}/q20-stick.qcow2", used)
    data = f"{w}/q20-data.qcow2"
    qimg("create", "-q", "-f", "qcow2", data, "16G")
    vm = VM(a, "Q20", [usb("stick", stick), nvme(internal), nvme2(data)])
    try:
        res.check("Q20", vm.wait_ssh(), "the rewritten stick boots")
        vm.inject()
        r = vm.root(STICK_DEV + "; sfdisk -d $s | grep -c '^/dev'; blkid -p -O " + str(p4) + " $s; echo blkid=$?")
        res.check("Q20", r.stdout.split()[:1] == ["3"] and "blkid=2" in r.stdout,
                  f"the rewritten stick's GPT has 3 partitions, and blkid finds nothing where partition 4 was ({r.stdout.split()})")
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q20", "--password-file /run/sbk-pw")
        res.check("Q20", rc == 1 and "OLD BACKUPS ARE STILL ON THE STICK" in out and "superblock's mirror" in out
                  and "--wipe-old-backups" in out and f"at byte {p4}," in out,
                  f"refused, naming the old backups at byte {p4} and the superblock's mirror, exit {rc}")
        res.check("Q20", "Nothing was written" in out, "says nothing was written")
        m = re.search(r"To copy its files off first \(this writes nothing to the stick\): (.+?) DIR, with DIR", out)
        res.check("Q20", m is not None, "the refusal gives a copy-off command")
        if m:
            log(f"   the copy-off command: {m.group(1)} DIR")
            r = vm.root("set -u; d=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKODATA\" { print $2 }'); "
                        "mkfs.ext4 -q $d && mkdir -p /mnt/q20 && mount $d /mnt/q20 || exit 9; "
                        + re.sub(r"\bDIR\b", "/mnt/q20/copy", m.group(1)) + " /mnt/q20/copy; echo restore=$?; losetup -d $l; "
                        "M=$(ls -d /mnt/q20/copy/backotter/machines/*/repo /mnt/q20/copy/backups/machines/*/repo 2>/dev/null | head -n 1); du -sh $M; "
                        "rustic-bko -r $M --password-file /run/sbk-pw --no-cache --no-progress snapshots; "
                        "rustic-bko -r $M --password-file /run/sbk-pw --no-cache --no-progress check --read-data; echo check=$?; "
                        "umount /mnt/q20", 3600)
            with open(f"{w}/Q20.out", "a") as f:
                f.write("### the copy-off command, then rustic-bko check --read-data of the copy\n" + r.stdout + r.stderr + "\n")
            res.check("Q20", "restore=0" in r.stdout and "check=0" in r.stdout and re.search(r"^1 snapshot", r.stdout, re.M) is not None,
                      "the copy-off command copies the repository: one snapshot, check --read-data exit 0")
        res.check("Q20", vm.root(FINGERPRINT).stdout == before, "nothing written to the stick, by the run or the copy (sha256)")
    finally:
        vm.stop()
    res.check("Q20", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    vm = VM(a, "Q20-wipe", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        out = first_run(vm, res, "Q20", "--wipe-old-backups", "--wipe-old-backups")
        res.check("Q20", "the stick holds OLD BACKUPS where partition 4 goes.  It will be LOST." in out, "the confirm screen names the wipe")
    finally:
        vm.stop()


def q13(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A second disk with an ext4 in fstab whose journal needs replaying (not
    the root): refused, nothing written.  The journal is left dirty before
    the stick boots, as a crash would leave it: the seed boot shuts the data
    file system down (FS_IOC_SHUTDOWN) with a write in its journal, and
    powers off normally, so the root, which bko-stick-backup checks first,
    stays clean.  The stick's boot must not replay it (docs/design/ro-boot.md:
    casper used to probe-mount every partition, and a read-only ext4 mount
    replays its journal), so nothing on the stick writes the data disk."""
    w = a.work
    internal = overlay(f"{w}/q13-internal.qcow2", guest)
    data = f"{w}/q13-data.qcow2"
    qimg("create", "-q", "-f", "qcow2", data, "2G")
    vm = VM(a, "Q13-seed", [nvme(internal, True), nvme2(data)])
    # EXT4_IOC_SHUTDOWN (_IOR('X', 125, __u32)) with EXT4_GOING_FLAGS_LOGFLUSH:
    # what xfs_io's "shutdown -f" asks, for a guest without xfsprogs.
    py_shutdown = ("import fcntl, os, struct; fd = os.open('/data', os.O_RDONLY); "
                   "fcntl.ioctl(fd, 0x8004587D, struct.pack('I', 1))")
    try:
        vm.wait_ssh(480, "root", a.guest_key)
        # After the sync, one more write, so the journal holds a transaction
        # that isn't checkpointed when the file system goes down.
        r = vm.ssh("set -e; d=/dev/$(lsblk -dno NAME,SERIAL | awk '$2 == \"BKODATA\" { print $1 }'); "
                   "echo ',,L' | sfdisk -q --label gpt $d; udevadm settle; p=$(lsblk -lnpo NAME,TYPE $d | awk '$2 == \"part\" { print $1 }'); "
                   "mkfs.ext4 -q -F $p; mkdir -p /data; echo \"UUID=$(blkid -s UUID -o value $p) /data ext4 defaults 0 2\" >>/etc/fstab; "
                   "mount /data; head -c 10M /dev/urandom >/data/f; sync; echo dirty >/data/g; "
                   "if command -v xfs_io >/dev/null; then xfs_io -x -c 'shutdown -f' /data; "
                   f"else echo 'no xfs_io: the ioctl from python3'; python3 -c {sh_quote(py_shutdown)}; fi; "
                   "umount /data; echo $p; echo needs_recovery=$(dumpe2fs -h $p 2>/dev/null | grep -c needs_recovery || true); "
                   "sync; echo seeded", 300, "root", a.guest_key)
        res.check("Q13", "seeded" in r.stdout, "a data ext4 in fstab, shut down with its journal dirty")
        res.check("Q13", "needs_recovery=1" in r.stdout, "the data partition needs recovery before the stick boots (dumpe2fs -h)")
        log(r.stdout + r.stderr)
        vm.ssh("poweroff", 20, "root", a.guest_key)
        vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()
    data2 = overlay(f"{w}/q13-data2.qcow2", data)
    stick = overlay(f"{w}/q13-stick.qcow2", f"{w}/stick-base.qcow2")
    internal2 = overlay(f"{w}/q13-internal2.qcow2", internal)
    # The console log is appended to: only this boot's part counts.
    console = f"{w}/console-Q13.log"
    console_at = os.path.getsize(console) if os.path.exists(console) else 0
    vm = VM(a, "Q13", [usb("stick", stick), nvme(internal2), nvme2(data2)])
    try:
        res.check("Q13", vm.wait_ssh(), "the stick boots")
        vm.inject()
        # Read-only: dumpe2fs -h, dmesg and the console say whether the boot
        # replayed the journal ("recovery required on readonly filesystem").
        part = "$(lsblk -lnpo NAME,TYPE /dev/$(lsblk -dno NAME,SERIAL | awk '$2 == \"BKODATA\" { print $1 }') | awk '$2 == \"part\" { print $1 }')"
        r = vm.root(f"p={part}; echo needs_recovery=$(dumpe2fs -h $p 2>/dev/null | grep -c needs_recovery); "
                    "echo replayed=$(dmesg | grep -c 'recovery required'); sha256sum $p", 60)
        res.check("Q13", "needs_recovery=1" in r.stdout, "the data partition still needs recovery after the stick booted (dumpe2fs -h)")
        with open(console, "rb") as f:
            f.seek(console_at)
            replayed = b"recovery required" in f.read()
        res.check("Q13", "replayed=0" in r.stdout and not replayed,
                  "the boot replayed no journal (no \"recovery required\" in dmesg or on the console)")
        before = r.stdout.split()[-2] if r.stdout.split() else ""
        rc, out = vm.tool("Q13", "--password-file /run/sbk-pw")
        res.check("Q13", rc == 1 and re.search(r"the file system on /dev/nvme\dn1p1 wasn't shut down properly", out) is not None,
                  f"refused, naming the data partition, exit {rc}")
        res.check("Q13", "Nothing was written" in out, "says nothing was written")
        after = vm.root(f"sha256sum {part}", 60).stdout.split()
        res.check("Q13", bool(before) and after[:1] == [before], "the data partition byte-identical across the run (sha256)")
    finally:
        vm.stop()
    # The data disk too: with the journal left alone, nothing writes it at all.
    for f in (stick, internal2, data2):
        res.check("Q13", own_data(f) == 0, f"{os.path.basename(f)} holds no writes")


def two_stick_refusal(a: argparse.Namespace, res: Results, case: str, stick: str, other: str, internal: str,
                      expect: str, unplug: bool = False) -> None:
    """Boots STICK with OTHER plugged in too; bko-stick-backup must refuse (EXPECT) and
    write nothing, to either stick or the internal disk.  UNPLUG: then the stick that
    isn't /cdrom is taken away (deleted from Linux's view, as an unplug does), and a
    second run must still refuse: which stick the system came up from is the same."""
    vm = VM(a, case, two_sticks(stick, other) + [nvme(internal)])
    try:
        if not res.check(case, vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        r = vm.root(f"{STICKS}; cat /proc/cmdline; findmnt -nro SOURCE /cdrom", 60)
        log(r.stdout.strip())
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool(case, "--password-file /run/sbk-pw")
        res.check(case, rc == 1 and re.search(expect, out) is not None, f"refused ({expect!r}), exit {rc}")
        res.check(case, "Nothing was written" in out, "says nothing was written")
        res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions byte-identical (sha256 in the guest)")
        if unplug:
            r = vm.root(STICK_DEV + "; for d in $(lsblk -dnro SERIAL,NAME | awk '$1 ~ /^BKO(STICK|OTHER)$/ { print $2 }'); do "
                        "[ /dev/$d = $s ] || { echo \"unplugging $d\"; echo 1 >/sys/block/$d/device/delete; }; done; "
                        "sleep 2; lsblk -dnro SERIAL,NAME", 60)
            log(r.stdout.strip())
            res.check(case, "unplugging " in r.stdout and len(re.findall(r"^BKO(?:STICK|OTHER) ", r.stdout, re.M)) == 1,
                      "the stick that isn't /cdrom is gone from Linux's view")
            rc, out = vm.tool(case, "--password-file /run/sbk-pw")
            res.check(case, rc == 1 and "an earlier run in this boot stopped because of another BackOtter stick" in out,
                      f"with it unplugged, the next run is still refused, exit {rc}")
            res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions still byte-identical")
    finally:
        vm.stop()
    for f in (stick, other, internal):
        res.check(case, own_data(f) == 0, f"{os.path.basename(f)} holds no writes ({own_data(f)} bytes)")


def q16(a: argparse.Namespace, res: Results, guest: str) -> None:
    """An identical copy of the stick plugged in too: which one /cdrom is can't be
    told, so the run is refused; and still refused once the stick that isn't /cdrom is
    unplugged."""
    w = a.work
    two_stick_refusal(a, res, "Q16", overlay(f"{w}/q16-stick.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q16-copy.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q16-internal.qcow2", guest), r"an identical copy of this stick is plugged in",
                      unplug=True)


def q17(a: argparse.Namespace, res: Results, guest: str) -> None:
    """An older stick (no live-media=) booted, with a stick of this build plugged in:
    the system may be running from either, so the run is refused."""
    w = a.work
    two_stick_refusal(a, res, "Q17", overlay(f"{w}/q17-stick.qcow2", f"{w}/old-base.qcow2"),
                      overlay(f"{w}/q17-other.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q17-internal.qcow2", guest), r"another BackOtter stick is plugged in")


def q18(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick of another build plugged in too.  A boot that named the other stick's
    partition (live-media=, faked by a bind mount over /proc/cmdline) is refused;
    then a run passes, and only the booted stick grows."""
    w = a.work
    stick = overlay(f"{w}/q18-stick.qcow2", f"{w}/stick-base.qcow2")
    other = overlay(f"{w}/q18-other.qcow2", f"{w}/other-base.qcow2")
    internal = overlay(f"{w}/q18-internal.qcow2", guest)
    vm = VM(a, "Q18", two_sticks(stick, other) + [nvme(internal)])
    other_dev = "o=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKOOTHER\" { print $2 }')"
    try:
        if not res.check("Q18", vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        r = vm.root(f"{STICKS}; cat /proc/cmdline; " + STICK_DEV + "; lsblk -dno SERIAL $s", 60)
        log(r.stdout.strip())
        res.check("Q18", r.stdout.strip().splitlines()[-1:] == ["BKOSTICK"], "/cdrom is on the booted stick")
        res.check("Q18", "live-media=/dev/disk/by-partuuid/" in r.stdout, "the boot named its partition (live-media=)")
        sticks = [ln.split()[0] for ln in r.stdout.splitlines() if ln.startswith("BKO") and len(ln.split()) == 2]
        log(f"Q18: Linux numbered the sticks {sticks}" + ("" if sticks[:1] == ["BKOOTHER"] else " (the booted one first)"))
        # A boot that named the other stick's partition 1.
        vm.root(f"{other_dev}; u=$(sfdisk --part-uuid $o 1); "
                "sed \"s|live-media=[^ ]*|live-media=/dev/disk/by-partuuid/$u|\" /proc/cmdline >/run/fake-cmdline && "
                "mount --bind /run/fake-cmdline /proc/cmdline && cat /proc/cmdline", 60, check=True)
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q18", "--password-file /run/sbk-pw")
        vm.root("umount /proc/cmdline", 60, check=True)
        res.check("Q18", rc == 1 and "came up from another stick than the one the computer booted" in out,
                  f"a boot naming the other stick's partition is refused, exit {rc}")
        res.check("Q18", "Nothing was written" in out and vm.root(FINGERPRINT).stdout == before, "nothing written (sha256)")
        # The refusal stands for the rest of the boot; this boot's was faked, so it goes.
        r = vm.root("cat /run/backotter/refused-two-sticks && rm /run/backotter/refused-two-sticks", 60)
        res.check("Q18", r.returncode == 0 and "came up from another stick" in r.stdout,
                  "the refusal is noted for the rest of the boot (removed: the boot was faked)")
        first_run(vm, res, "Q18", "with the other stick plugged in, the run")
        r = vm.root(STICK_DEV + f"; lsblk -no NAME,PARTLABEL $s; {other_dev}; echo other; sfdisk -d $o | grep -c '^/dev'", 60)
        log(r.stdout.strip())
        res.check("Q18", "BKOBACKUP" in r.stdout.split("other")[0], "partition 4 BKOBACKUP on the booted stick")
        res.check("Q18", r.stdout.strip().splitlines()[-1:] == ["3"], "the other stick still has 3 partitions")
    finally:
        vm.stop()
    res.check("Q18", own_data(other) == 0, f"the other stick's overlay holds no writes ({own_data(other)} bytes)")


def q19(a: argparse.Namespace, res: Results, guest: str) -> None:
    """Two sticks of one image: S grown by a first run alone (sgdisk -G gave it its own
    GUIDs), T not.  S booted beside an ungrown T: the run passes on S, a second snapshot.
    T booted beside S: the run passes and grows T; then S booted beside that grown T: the
    run passes on S, a second snapshot.  Each time the other stick holds no writes (a
    fresh overlay over it), /cdrom is the booted one, and the boot's live-media= names
    the booted stick's partition 1 by its PARTUUID now."""
    w = a.work
    s1 = overlay(f"{w}/q19-s1.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q19-grow", [usb("stick", s1), nvme(overlay(f"{w}/q19-internal.qcow2", guest))])
    try:
        if not res.check("Q19", vm.wait_ssh(), "S boots alone and answers over SSH"):
            return
        vm.inject()
        before = vm.root(STICK_DEV + "; sfdisk --part-uuid $s 1", 60).stdout.strip()
        first_run(vm, res, "Q19", "S's first run, alone,")
        r = vm.root(STICK_DEV + "; sfdisk --part-uuid $s 1; ls -l /dev/disk/by-partuuid/; cat /run/backotter/moved-partuuids", 60)
        log(r.stdout.strip())
        after = r.stdout.split()[0] if r.stdout.split() else ""
        res.check("Q19", bool(before) and bool(after) and before.lower() != after.lower(),
                  f"the first run gave S's partition 1 a new PARTUUID ({before} -> {after})")
        # The same boot: one_stick takes this boot's live-media=, the old PARTUUID.
        rc, out = vm.tool("Q19", "--dry-run --password-file /run/sbk-pw")
        res.check("Q19", rc == 0 and "became" in out, f"a later run in the same boot isn't refused, exit {rc}")
    finally:
        vm.stop()

    def beside(name: str, booted: str, other: str, want_snapshots: int) -> None:
        internal = overlay(f"{w}/q19-internal-{name}.qcow2", guest)
        vm = VM(a, f"Q19-{name}", two_sticks(booted, other) + [nvme(internal)])
        try:
            if not res.check("Q19", vm.wait_ssh(), f"{name}: the stick boots and answers over SSH"):
                return
            vm.inject()
            r = vm.root(f"{STICKS}; cat /proc/cmdline; " + STICK_DEV + "; lsblk -dno SERIAL $s", 60)
            log(r.stdout.strip())
            res.check("Q19", r.stdout.strip().splitlines()[-1:] == ["BKOSTICK"], f"{name}: /cdrom is on the booted stick")
            # As Q18: the boot named the booted stick's partition 1, by its PARTUUID now.
            r = vm.root("b=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKOSTICK\" { print $2 }'); "
                        "echo \"booted $(sfdisk --part-uuid $b 1)\"; "
                        "echo \"named $(tr ' ' '\\n' </proc/cmdline | sed -n 's|^live-media=/dev/disk/by-partuuid/||p')\"", 60)
            log(r.stdout.strip())
            got = dict(ln.split(" ", 1) for ln in r.stdout.strip().splitlines() if ln.startswith(("booted ", "named ")))
            booted, named = got.get("booted", "").strip().lower(), got.get("named", "").strip().lower()
            res.check("Q19", bool(named) and named == booted,
                      f"{name}: live-media= names the booted stick's partition 1 ({named or 'none'}; it is {booted or '?'})")
            first_run(vm, res, "Q19", f"{name}: the run")
            res.check("Q19", snapshots(vm, booted=True) == want_snapshots, f"{name}: {want_snapshots} snapshot(s) on the booted stick")
        finally:
            vm.stop()
        res.check("Q19", own_data(other) == 0, f"{name}: the other stick holds no writes ({own_data(other)} bytes)")

    beside("grown-S-beside-ungrown-T", overlay(f"{w}/q19-s1b.qcow2", s1),
           overlay(f"{w}/q19-t0.qcow2", f"{w}/stick-base.qcow2"), 2)
    t1 = overlay(f"{w}/q19-t1.qcow2", f"{w}/stick-base.qcow2")
    beside("T-beside-grown-S", t1, overlay(f"{w}/q19-s2.qcow2", s1), 1)
    beside("grown-S-beside-T", overlay(f"{w}/q19-s3.qcow2", f"{w}/q19-s2.qcow2"),
           overlay(f"{w}/q19-t2.qcow2", t1), 2)


def serial_vm(a: argparse.Namespace, case: str, name: str, base: str, stick_base: str, entry: str,
              internal: str, size: str = "") -> tuple[VM, str]:
    """BASE, an overlay of STICK_BASE whose GRUB entry is ENTRY, and the stick, an overlay of
    BASE, booted with INTERNAL, the serial console watched and typed on.  Returns the VM and
    the stick.  SIZE: the stick's, when larger than STICK_BASE."""
    set_entry(a, overlay(base, stick_base), entry)
    if size:
        qimg("resize", "-q", base, size)
    stick = overlay(base.replace("-base.qcow2", "-stick.qcow2"), base)
    return VM(a, name, [usb("stick", stick), nvme(internal)], serial=True), stick


def to_yes(vm: VM, timeout: float) -> None:
    """On the serial console: to the confirm screen's question, with Enter at each page before it."""
    while vm.expect(r"Type YES to start: ", r"-- Enter: go on --", timeout=timeout)[0] == 1:
        vm.type("\n")


def type_password(vm: VM, twice: bool) -> None:
    """The password at bko-stick-backup's prompts, over the serial console."""
    vm.expect(r"New password: " if twice else OLD_PW, timeout=600)
    vm.type(PW + "\n")
    if twice:
        vm.expect(r"The same again: ", timeout=60)
        vm.type(PW + "\n")


def save_out(a: argparse.Namespace, case: str, what: str, text: str) -> None:
    with open(f"{a.work}/{case}.out", "a") as f:
        f.write(f"### {what}\n{text}\n")


def q21(a: argparse.Namespace, res: Results, guest: str, q22: bool) -> None:
    """Q21: the backup entry, a first run typed at the serial console; Q22 (Q22): a later run
    from the console's menu item 5, booted from the rescue entry."""
    w = a.work
    internal = overlay(f"{w}/q21-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q21", "Q21", f"{w}/q21-base.qcow2", f"{w}/stick-base.qcow2", ENTRY_BACKUP_SERIAL, internal)
    try:
        i, _ = vm.expect(r"New password: ", MENU, FAIL_SCREEN, timeout=900)
        if not res.check("Q21", i == 0, "the backup entry starts bko-stick-backup at boot, before any menu"):
            save_out(a, "Q21", "the serial console", vm.since(0))
            return
        vm.seen = 0     # type_password waits for that prompt itself
        type_password(vm, twice=True)
        to_yes(vm, timeout=600)
        vm.type("YES\n")
        i, _ = vm.expect(PASS_SCREEN, FAIL_SCREEN, MENU, timeout=3600)
        out = vm.since(0)
        save_out(a, "Q21", "the serial console, boot to the result screen", out)
        res.check("Q21", i == 0 and "RESULT: PASS" in out and DONE in out,
                  "PASS, then the result screen \"Enter: power off   r: reboot   m: menu\"")
        res.check("Q21", KEYBOARD not in out, "no keyboard note on ttyS0 (the far terminal sends the characters)")
        res.check("Q21", vm.wait_ssh(), "the stick answers over SSH")
        r = vm.root("echo cmdline=$(cat /proc/cmdline); echo active=$(cat /sys/class/tty/console/active); "
                    "ls -d /run/backotter/boot-backup /run/backotter/boot-backup/ended; "
                    "echo runs=$(ls /run/backotter/stick-backup | wc -l); "
                    "echo tty1=$(systemctl is-active getty@tty1.service); "
                    "grep -aqF 'The backup is running on ttyS0.' /dev/vcs1 && echo tty1-says-running; "
                    "mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && "
                    "echo logdirs=$(ls -d /mnt/p/backotter/machines/*/logs/*/ | wc -l); umount /mnt/p")
        log(r.stdout.strip())
        res.check("Q21", "bko.stick-backup" in r.stdout and "active=tty0 ttyS0" in r.stdout,
                  "bko.stick-backup on the command line; the primary console ttyS0")
        res.check("Q21", "runs=1" in r.stdout and "logdirs=1" in r.stdout and "/run/backotter/boot-backup/ended" in r.stdout,
                  "exactly one run (one log dir in RAM and one on partition 4)")
        res.check("Q21", "tty1=active" in r.stdout and "tty1-says-running" in r.stdout,
                  "tty1 ran the console too, which says \"The backup is running on ttyS0.\"")
        # The password files only (the run has ended): first_run_checks reads the snapshot's
        # system.json with /run/sbk-pw, which the typed run never wrote.
        vm.inject(scripts=False)
        first_run_checks(vm, res, "Q21", out)
        vm.type("\n")
        try:
            vm.proc.wait(timeout=180)
            off = True
        except subprocess.TimeoutExpired:
            off = False
        res.check("Q21", off, "Enter on the result screen powers the VM off")
    finally:
        vm.kill()
        vm.console.close()
    # The restore, from a boot of the plain rescue entry (the menu's default).
    rstick = overlay(f"{w}/q21-rstick.qcow2", stick)
    set_entry(a, rstick, None)
    blank = f"{w}/q21-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
    vm = VM(a, "Q21-restore", [usb("stick", rstick), nvme(blank)])
    try:
        res.check("Q21", vm.wait_ssh(), "the rescue entry boots the grown stick")
        r = vm.root("test -e /run/backotter/boot-backup && echo started || echo none")
        res.check("Q21", "none" in r.stdout, "no run at boot from the rescue entry")
        vm.inject()
        restore(vm, res, "Q21")
    finally:
        vm.stop()
    restored_boot(a, res, "Q21", blank)
    if not q22:
        return

    # ---- Q22: a later run from menu item 5 --------------------------------------
    q22stick = overlay(f"{w}/q22-stick.qcow2", stick)
    set_entry(a, q22stick, ENTRY_RESCUE_SERIAL)
    vm = VM(a, "Q22", [usb("stick", q22stick), nvme(internal)], serial=True)
    try:
        i, m = vm.expect(MENU, r"New password: |" + OLD_PW, timeout=900)
        if not res.check("Q22", i == 0, "the rescue entry shows the menu and starts no run"):
            return
        res.check("Q22", "5) Back up this PC to this stick" in vm.since(0), "item 5 is on the menu")
        res.check("Q22", m.group(1) == b"6" and ITEM6.search(vm.since(0)) is not None,
                  "item 6 too, \"Restore this PC\", [1-6]")
        vm.wait_ssh()
        n0 = snapshots(vm)
        mark = vm.seen
        vm.type("5\n")
        type_password(vm, twice=False)
        to_yes(vm, timeout=600)
        vm.type("YES\n")
        i, _ = vm.expect(PASS_SCREEN, FAIL_SCREEN, MENU, timeout=3600)
        out = vm.since(mark)
        save_out(a, "Q22", "the serial console, item 5 to the result screen", out)
        res.check("Q22", i == 0 and "RESULT: PASS" in out and DONE in out, "item 5's run PASSes, then the result screen")
        res.check("Q22", "is this stick's.  The backups on it are kept." in out, "it adds a snapshot to partition 4")
        res.check("Q22", KEYBOARD not in out, "no keyboard note on ttyS0")
        n1 = snapshots(vm)
        res.check("Q22", n0 >= 1 and n1 == n0 + 1, f"snapshots {n0} -> {n1}")
        vm.type("m\n")
        i, _ = vm.expect(MENU, PASS_SCREEN, timeout=60)
        res.check("Q22", i == 0, "\"m\" returns to the menu")
        # On a VT the note comes right before the prompt: a --dry-run with tty3 as its
        # terminal (no one logs in there), its screen read from /dev/vcs3, then stopped.
        r = vm.root("setsid bash -c 'exec </dev/tty3 >/dev/tty3 2>&1; exec bko-stick-backup --dry-run' & p=$!; "
                    "for i in $(seq 120); do grep -aqF \"The password of this PC's backups\" /dev/vcs3 2>/dev/null && break; "
                    "sleep 1; done; tr -s ' ' </dev/vcs3; echo; kill $p; wait $p; echo stopped=$?", 300)
        screen = r.stdout
        k, pw = screen.find(KEYBOARD), screen.find("The password of this PC's backups")
        res.check("Q22", 0 <= k < pw and not screen[k + len(KEYBOARD):pw].strip(),
                  "on tty3 (a VT) the keyboard note is the line right before the password prompt")
    finally:
        vm.stop()


def q23(a: argparse.Namespace, res: Results, guest: str) -> None:
    """An 8 GiB stick from the backup entry: the room refusal, at a terminal (where
    bko-stick-backup asks what to leave out: Stop), then the menu; nothing written."""
    w = a.work
    internal = overlay(f"{w}/q23-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q23", "Q23", f"{w}/q23-base.qcow2", f"{w}/small-base.qcow2", ENTRY_BACKUP_SERIAL, internal,
                          size="8G")
    try:
        i, _ = vm.expect(r"It may not fit: ", MENU, FAIL_SCREEN, timeout=900)
        if not res.check("Q23", i == 0, "started at boot, it finds the stick hasn't room, and asks before anything else"):
            save_out(a, "Q23", "the serial console", vm.since(0))
            return
        _, m = vm.expect(r"  (\d+)\. Stop\r?\n", timeout=600)
        vm.expect(r"Choose 1-\d+: ", timeout=60)
        vm.type(m.group(1).decode() + "\n")
        i, _ = vm.expect(FAIL_SCREEN, PASS_SCREEN, MENU, timeout=600)
        out = vm.since(0)
        save_out(a, "Q23", "the serial console, boot to the result screen", out)
        res.check("Q23", i == 0 and "STOPPED: you chose to stop" in out
                  and "Nothing was written: the stick and this PC's disks are as they were." in out,
                  "the reason, \"nothing was written\", then \"Enter: menu   r: reboot   p: power off\"")
        vm.type("\n")
        i, _ = vm.expect(MENU, r"New password: ", timeout=60)
        res.check("Q23", i == 0, "Enter shows the menu")
    finally:
        vm.stop()
    res.check("Q23", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check("Q23", own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


def q24(a: argparse.Namespace, res: Results, guest: str) -> None:
    """"no" at the confirm screen of the run at boot; then the console ended and started
    again (^D at the menu: systemd restarts its getty) starts no second run."""
    w = a.work
    internal = overlay(f"{w}/q24-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q24", "Q24", f"{w}/q24-base.qcow2", f"{w}/stick-base.qcow2", ENTRY_BACKUP_SERIAL, internal)
    try:
        type_password(vm, twice=True)
        to_yes(vm, timeout=600)
        vm.type("no\n")
        i, _ = vm.expect(FAIL_SCREEN, PASS_SCREEN, MENU, timeout=600)
        out = vm.since(0)
        save_out(a, "Q24", "the serial console, boot to the result screen", out)
        res.check("Q24", i == 0 and "YES wasn't typed" in out,
                  "\"YES wasn't typed\", then the failure's result screen")
        res.check("Q24", KEYBOARD not in out, "no keyboard note on ttyS0")
        vm.type("\n")
        i, m = vm.expect(MENU, r"New password: ", timeout=60)
        res.check("Q24", i == 0, "Enter shows the menu")
        res.check("Q24", i == 0 and m.group(1) == b"6" and ITEM6.search(vm.since(0)) is not None,
                  "no backup on the stick, and item 6 all the same (boot-menu.md, OQ3): [1-6]")
        res.check("Q24", vm.wait_ssh(), "the stick answers over SSH")
        restarts = "systemctl show -p NRestarts --value serial-getty@ttyS0.service"
        r0 = vm.root(restarts).stdout.strip()
        vm.type("\x04")
        i, _ = vm.expect(MENU, r"New password: ", timeout=120)
        time.sleep(10)
        later = vm.out[vm.seen:].decode(errors="replace")
        r = vm.root(f"echo restarts=$({restarts}); echo runs=$(ls /run/backotter/stick-backup | wc -l)")
        log(f"   NRestarts {r0} -> {r.stdout.strip()}")
        res.check("Q24", i == 0 and "New password" not in later, "after ^D the console starts again with the menu")
        m = re.search(r"restarts=(\d+)", r.stdout)
        res.check("Q24", m is not None and r0.isdigit() and int(m.group(1)) > int(r0),
                  f"systemd restarted the serial getty (NRestarts {r0} -> {m.group(1) if m else '?'})")
        res.check("Q24", "runs=1" in r.stdout, "exactly one run in this boot")
    finally:
        vm.stop()
    res.check("Q24", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check("Q24", own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


# ---- The restore from the stick (docs/design/stick-restore-boot.md) ---------------

RCASES = ("Q32", "Q25", "Q26", "Q27", "Q28", "Q29", "Q30", "Q31", "Q33", "Q34")
# bko-stick-restore's screens and lines (stick/layer/usr/local/bin/bko-stick-restore, console).
RPASS_SCREEN = r"p: power off   m: menu "
ERASE_PROMPT = r"Type ERASE to go on: "
IGNORED = "From here on Ctrl-C and hangups are ignored: a half-restored disk won't boot."
NOTHING = "Nothing was changed: the disks are as they were."
COMPARED = r"compared (\d+) entries: (\d+) unexpected differences, (\d+) expected"
# GRUB's top level (docs/design/boot-menu.md, LR3, "Automatic low-RAM mode"): the restore and
# backup run from RAM, then the submenu "Other Options..." (GRUB draws only the top level before
# the default's path enters the submenu with timeout 0).
GRUB_TOP = ("Restore this PC", "Back up this PC", "Other Options...")
# The restore runs of this boot: their log folders, by their UTC stamps.
RUNS = "ls /run/backotter/stick-restore 2>/dev/null | grep -cE '^[0-9]{8}-[0-9]{6}$'"
# The newest run's RESULT file.
RESULT_FILE = "cat \"$(ls -d /run/backotter/stick-restore/2*/ | tail -n 1)RESULT\""
# Mounts the restored root of /dev/nvme0n1 read-only at /mnt/rr (the partition with an
# os-release), without replaying a journal.
ROOT_MOUNT = ("mkdir -p /mnt/rr; for p in $(lsblk -lnpo NAME,TYPE /dev/nvme0n1 | awk '$2 == \"part\" { print $1 }'); do "
              "mount -o ro,noload $p /mnt/rr 2>/dev/null || mount -o ro $p /mnt/rr 2>/dev/null || continue; "
              "[ -e /mnt/rr/etc/os-release ] && { echo \"root=$p\"; break; }; umount /mnt/rr; done; ")
# The booted stick's partition 4, hashed.
P4_SHA = STICK_DEV + "; sha256sum ${s}4"


def sha_of(text: str) -> str:
    m = re.search(r"^([0-9a-f]{64}) ", text, re.M)
    return m.group(1) if m else ""


def largest_part(a: argparse.Namespace, path: str) -> int:
    """The largest partition's size in bytes in qcow2 PATH's GPT (512-byte sectors), read
    on the host from its first MiB (copied into WORK_DIR)."""
    tmp = f"{a.work}/gpt.raw"
    subprocess.run(["qemu-img", "convert", "--image-opts", "-O", "raw",
                    f"driver=raw,offset=0,size=1048576,file.driver=qcow2,file.file.filename={path.replace(',', ',,')}",
                    tmp], check=True, capture_output=True)
    try:
        with open(tmp, "rb") as f:
            d = f.read()
    finally:
        os.remove(tmp)
    if d[512:520] != b"EFI PART":
        return 0
    lba, n, size = int.from_bytes(d[584:592], "little"), int.from_bytes(d[592:596], "little"), int.from_bytes(d[596:600], "little")
    best = 0
    for i in range(n):
        e = d[lba * 512 + i * size:lba * 512 + (i + 1) * size]
        if len(e) < 48 or e[:16] == bytes(16):
            continue
        first, last = int.from_bytes(e[32:40], "little"), int.from_bytes(e[40:48], "little")
        best = max(best, (last - first + 1) * 512)
    return best


def make_rbase(a: argparse.Namespace, res: Results, guest: str) -> bool:
    """The restore cases' sticks: r-stick0.qcow2, a 32 GiB stick of the image never run on (no
    partition 4; small, so that partition 4 hashes in a minute), and r-base.qcow2 over it, a
    first run's backup of the plain guest (its folder named by its root's UUID), over SSH.
    Recorded as case "R"; False if it failed."""
    w = a.work
    if os.path.exists(f"{w}/r-base.qcow2"):
        return True
    log("== the restore cases' stick: a first run")
    qimg("convert", "-O", "qcow2", f"{w}/stick.raw", f"{w}/r-stick0.qcow2")
    qimg("resize", "-q", f"{w}/r-stick0.qcow2", "32G")
    base = overlay(f"{w}/r-base.qcow2", f"{w}/r-stick0.qcow2")
    internal = overlay(f"{w}/r-internal.qcow2", guest)
    vm = VM(a, "R-backup", [usb("stick", base), nvme(internal)])
    ok = False
    try:
        if res.check("R", vm.wait_ssh(), "the stick boots and answers over SSH"):
            vm.inject()
            first_run(vm, res, "R", "the restore cases' first run")
            r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && cat /mnt/p/restorable.json; "
                        "ls /mnt/p/backotter/machines; grep '^Checked snapshot:' /mnt/p/backotter/machines/*/README.txt; "
                        "umount /mnt/p")
            log(r.stdout.strip())
            ok = res.check("R", '"backotter-stick-restorable"' in r.stdout,
                           "restorable.json at partition 4's top after the PASS")
            m = re.search(r'"snapshot": "([0-9a-f]{64})"', r.stdout)
            res.check("R", m is not None and f"Checked snapshot: {m.group(1)}" in r.stdout,
                      "restorable.json and README.txt name the checked snapshot")
    finally:
        vm.stop()
    os.remove(internal)
    return ok and not res.fails.get("R")


def grub_menu(vm: VM) -> tuple[bool, bool]:
    """Whether GRUB's menu came by on the serial console (its three top items,
    docs/design/boot-menu.md), and whether "Restore this PC" is its first item."""
    text = vm.out.decode(errors="replace")
    # GRUB's part: up to the kernel's first line (the console's menu has an item 6 too).
    text = text[:text.find("Linux version ")] if "Linux version " in text else text
    text = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", text)
    seen = "GNU GRUB" in text and all(t in text for t in GRUB_TOP)
    first = seen and text.find(GRUB_TOP[0]) < text.find(GRUB_TOP[1]) < text.find(GRUB_TOP[2])
    return seen, first


def pick_backup(vm: VM, timeout: float = 600) -> bool:
    """bko-stick-restore --any-disk's list of the backups found (item 6 and the restore
    entries, bko.restore: docs/design/boot-menu.md): Enter takes its default, this stick's
    backup, listed first.  Whether the list came; when the password prompt came first, it is
    left for the caller's expect."""
    at = vm.seen
    i, _ = vm.expect(CHOOSER, r"The backup's password: ", timeout=timeout)
    if i == 0:
        vm.type("\n")
        return True
    vm.seen = at
    return False


def menu_boot(a: argparse.Namespace, res: Results, case: str, name: str, stick: str, uefi: bool,
              backups: bool, after=None) -> None:
    """Boots STICK (the menu's default entry: the test image's serial one), reads GRUB's
    menu and the console's off the serial console: "Restore this PC" GRUB's first item, and
    item 6, [1-6], on every stick (docs/design/boot-menu.md, D2 and OQ3).  Without BACKUPS
    (none on the stick nor the internal disk) item 6 must say "No backups found ...", and m
    go back to the menu.  AFTER(vm), if given, runs over SSH before the VM is stopped."""
    fw = "OVMF" if uefi else "SeaBIOS"
    internal = overlay(f"{a.work}/{name.lower()}-internal.qcow2", a.guest)
    vm = VM(a, name, [usb("stick", stick), nvme(internal)], uefi=uefi, serial=True)
    try:
        i, m = vm.expect(MENU, r"The backup's password: |New password: ", timeout=900)
        seen, first = grub_menu(vm)
        save_out(a, case, f"{name}: the serial console to the menu", vm.since(0))
        res.check(case, seen, f"{name} ({fw}): GRUB's menu on the serial console (its three top items)")
        res.check(case, first, f"{name} ({fw}): \"Restore this PC\" is GRUB's first item, shown on any stick")
        last = m.group(1).decode() if i == 0 else "?"
        res.check(case, i == 0 and ITEM6.search(vm.since(0)) is not None and last == "6",
                  f"{name}: the console's menu has item 6, [1-{last}]")
        if not backups and i == 0:
            mark = vm.seen
            vm.type("6\n")
            j, _ = vm.expect(re.escape(NO_BACKUPS), CHOOSER, r"The backup's password: ", FAIL_SCREEN, timeout=600)
            res.check(case, j == 0, f"{name}: item 6 says \"{NO_BACKUPS}\"")
            if j == 0:
                vm.expect(r"m: menu ", timeout=60)
                vm.type("m\n")
                k, _ = vm.expect(MENU, FAIL_SCREEN, timeout=120)
                res.check(case, k == 0, f"{name}: m goes back to the menu")
            save_out(a, case, f"{name}: item 6", vm.since(mark))
        if after is not None:
            res.check(case, vm.wait_ssh(), f"{name}: the stick answers over SSH")
            after(vm)
    finally:
        vm.stop()
    os.remove(internal)


def q32(a: argparse.Namespace, res: Results) -> None:
    """Restore always offered (docs/design/boot-menu.md): GRUB's top item (read off the serial
    console, under OVMF and SeaBIOS) and the console's item 6, on a fresh stick (item 6 then
    says no backup is found), after a first run, after a killed one, and on an older stick."""
    w = a.work
    # 1. A fresh stick: no partition 4.
    menu_boot(a, res, "Q32", "Q32-fresh-uefi", overlay(f"{w}/q32-fresh.qcow2", f"{w}/r-stick0.qcow2"), True, False)
    menu_boot(a, res, "Q32", "Q32-fresh-bios", overlay(f"{w}/q32-fresh.qcow2", f"{w}/r-stick0.qcow2"), False, False)
    # 2. After a first run's PASS.
    menu_boot(a, res, "Q32", "Q32-backup-uefi", overlay(f"{w}/q32-backup.qcow2", f"{w}/r-base.qcow2"), True, True)
    menu_boot(a, res, "Q32", "Q32-backup-bios", overlay(f"{w}/q32-backup.qcow2", f"{w}/r-base.qcow2"), False, True)
    # 3. A partition 4 left half-made by a first run whose stick was pulled (Q9's kill).
    half = overlay(f"{w}/q32-half.qcow2", f"{w}/r-stick0.qcow2")
    internal = overlay(f"{w}/q32-internal.qcow2", a.guest)
    vm = VM(a, "Q32-pull", [usb("stick", half), nvme(internal)])
    killed = False
    try:
        vm.wait_ssh()
        vm.inject()
        vm.root("printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q32.out 2>&1 &", 30)
        end = time.monotonic() + 900
        while time.monotonic() < end:
            if "Saving this PC's files" in vm.root("cat /run/q32.out", 30).stdout:
                time.sleep(5)
                out = vm.root("cat /run/q32.out", 30).stdout
                killed = "RESULT" not in out
                vm.kill()
                save_out(a, "Q32", "the first run, killed", out)
                break
            time.sleep(2)
    finally:
        vm.kill()
        vm.console.close()
    os.remove(internal)
    res.check("Q32", killed, "a first run killed during its backup step")

    def refused(vm: VM) -> None:
        vm.inject()
        rc, out = vm.restore_tool("Q32")
        res.check("Q32", rc == 1 and "This stick holds no backups" in out and NOTHING in out,
                  f"bko-stick-restore refuses: \"This stick holds no backups\", nothing changed, exit {rc}")
    # (Whether the chooser lists a half-made partition 4 is its own business: item 6 isn't opened.)
    menu_boot(a, res, "Q32", "Q32-half-uefi", overlay(f"{w}/q32-half2.qcow2", half), True, True, refused)
    # 4. A stick whose backups none passed its read-back check: in the one layout
    #    (backup-store.md) the tag says, so the snapshot is tagged bko-unchecked;
    #    restorable.json deleted, README.txt's "Checked snapshot:" line too.
    old = overlay(f"{w}/q32-old.qcow2", f"{w}/r-base.qcow2")
    internal = overlay(f"{w}/q32-internal.qcow2", a.guest)
    vm = VM(a, "Q32-rm", [usb("stick", old), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        r = vm.root(STICK_DEV + "; mkdir -p /mnt/p && mount ${s}4 /mnt/p && rm -v /mnt/p/restorable.json && "
                    "sed -i '/^Checked snapshot:/d' /mnt/p/backotter/machines/*/README.txt && "
                    "! grep -q '^Checked snapshot:' /mnt/p/backotter/machines/*/README.txt && "
                    "M=$(ls -d /mnt/p/backotter/machines/*/ | head -n 1) && "
                    "rustic-bko -r ${M}repo --password-file /run/sbk-pw --no-cache --no-progress tag --add bko-unchecked latest && "
                    "ls /mnt/p/backotter/machines/*/README.txt; umount /mnt/p && sync && echo removed")
        res.check("Q32", "removed" in r.stdout, "restorable.json deleted, README.txt's checked snapshot too (README.txt kept), the snapshot tagged bko-unchecked")
    finally:
        vm.stop()
    os.remove(internal)

    def unconfirmed(vm: VM) -> None:
        vm.inject()
        rc, out = vm.restore_tool("Q32", "--password-file /run/sbk-pw --dry-run")
        res.check("Q32", rc == 0 and "The newest backup:" in out and "None of this machine's backups passed its read-back check" in out,
                  f"no checked snapshot: the newest is the default, \"None of this machine's backups passed\", exit {rc}")
    menu_boot(a, res, "Q32", "Q32-old-uefi", overlay(f"{w}/q32-old2.qcow2", old), True, True, unconfirmed)


def q4_watch(vm: VM) -> None:
    """Q4's compare of the restored tree, at the point where Q4 makes it: bko-stick-restore
    (and its subshells) stopped once its D8 check starts, while the tree is mounted and
    before the boot loader stage; then let go.  Started in the background; it writes
    /run/q4w.txt.  The password comes from /run/sbk-pw (inject)."""
    script = r"""
set -u
L=
for i in $(seq 18000); do
    L=$(ls -1 /run/backotter/stick-restore/2*/run.log 2>/dev/null | tail -n 1)
    [ -n "$L" ] && grep -q '==== checking the restored files' "$L" && break
    sleep 0.2
done
pids=$(ps -eo pid=,args= | awk '$3 == "/usr/local/bin/bko-stick-restore" { print $1 }')
kill -STOP $pids
echo "stopped: $pids"
if grep -q '==== setting up the boot loader' "$L"; then
    echo "too late: the boot loader stage had begun"
else
    M=$(ls -d /run/backotter/stick-restore/bk/backotter/machines/*/ | head -n 1)
    findmnt -R /mnt/bko-target
    rustic-bko -r "${M}repo" --password-file /run/sbk-pw --no-cache --no-progress diff latest:/ /mnt/bko-target >/run/q4w-diff.txt 2>&1
    echo "diff=$?"; tail -n 12 /run/q4w-diff.txt
    echo "changes=$(CHANGES /run/q4w-diff.txt)"
fi
kill -CONT $pids
echo "let go"
""".replace("CHANGES", CHANGES)
    vm.ssh("sudo sh -c 'cat >/run/q4w.sh'", 30, check=True, input=script)
    vm.root("setsid nohup bash /run/q4w.sh >/run/q4w.txt 2>&1 </dev/null &", 30)


def q25(a: argparse.Namespace, res: Results) -> None:
    """The GRUB entry Other Options > "Restore this PC (serial console ttyS0)" (bko.restore, any disk:
    docs/design/boot-menu.md): the restore starts at boot, its list of the backups found
    answered with Enter (this stick's, first), typed over the serial console, onto a blank
    disk with the guest's serial; PASS; Enter reboots; the restored guest boots."""
    w = a.work
    blank = f"{w}/q25-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(a.guest)))
    vm, stick = serial_vm(a, "Q25", "Q25", f"{w}/q25-base.qcow2", f"{w}/r-base.qcow2", ENTRY_RESTORE_SERIAL, blank)
    rebooted = False
    try:
        i, _ = vm.expect(r"The backup's password: ", MENU, FAIL_SCREEN, CHOOSER, timeout=900)
        if i == 3:
            vm.type("\n")   # the list of the backups found: Enter takes this stick's
            i, _ = vm.expect(r"The backup's password: ", MENU, FAIL_SCREEN, timeout=600)
        found = vm.since(0)
        if not res.check("Q25", i == 0, "the restore entry starts bko-stick-restore at boot, before any menu"):
            save_out(a, "Q25", "the serial console", found)
            return
        m = re.search(r"The backup of (.+?) \((.+?)\) on this stick: newest backup ([^;]+);", found)
        res.check("Q25", m is not None and m.group(1) != "backotter" and re.match(r"\d{4}-\d\d-\d\d \d\d:\d\d UTC$", m.group(3)),
                  f"the found backup is named: the guest's hostname (not the stick's), OS, date ({m.group(0) if m else '?'})")
        res.check("Q25", "The backups on this stick:" not in found, "found by the disk's serial, without a list")
        res.check("Q25", vm.wait_ssh(), "the stick answers over SSH")
        vm.inject(scripts=False)
        before = sha_of(vm.root(P4_SHA, 1800).stdout)
        vm.type(PW + "\n")
        vm.expect(ERASE_PROMPT, timeout=900)
        confirm = vm.since(0)
        res.check("Q25", "THESE DISKS WILL BE ERASED" in confirm and "/dev/nvme0n1: " in confirm
                  and "serial BKOINTERNAL" in confirm, "the confirm screen names /dev/nvme0n1, its serial")
        q4_watch(vm)
        vm.type("ERASE\n")
        i, _ = vm.expect(RPASS_SCREEN, FAIL_SCREEN, MENU, timeout=3600)
        out = vm.since(0)
        save_out(a, "Q25", "the serial console, boot to the result screen", out)
        res.check("Q25", i == 0 and "RESULT: PASS" in out and "Take the stick out, then press Enter" in out,
                  "PASS, then \"Take the stick out, then press Enter ...  p: power off   m: menu\"")
        res.check("Q25", IGNORED in out, "says Ctrl-C and hangups are ignored from the first write on")
        m = re.search(COMPARED, out)
        res.check("Q25", m is not None and m.group(2) == "0",
                  f"D8's compare: {m.group(0) if m else 'no compare line'}")
        res.check("Q25", KEYBOARD not in out, "no keyboard note on ttyS0")
        w4 = vm.root("cat /run/q4w.txt", 60).stdout
        save_out(a, "Q25", "Q4's compare, bko-stick-restore stopped at its D8 check", w4)
        m = re.search(r"changes=(\d+)", w4)
        res.check("Q25", "diff=0" in w4 and m is not None and m.group(1) == "0" and "let go" in w4,
                  f"Q4's compare at the same point: {m.group(1) if m else '?'} unexpected differences")
        after = sha_of(vm.root(P4_SHA, 1800).stdout)
        res.check("Q25", bool(before) and before == after, f"partition 4 byte-identical (sha256 {before[:16]}.. -> {after[:16]}..)")
        r = vm.root("echo cmdline=$(cat /proc/cmdline); echo active=$(cat /sys/class/tty/console/active); "
                    f"ls -d /run/backotter/boot-backup/ended; echo runs=$({RUNS}); {RESULT_FILE}; "
                    "echo tty1=$(systemctl is-active getty@tty1.service); "
                    "grep -aqF 'The restore is running on ttyS0.' /dev/vcs1 && echo tty1-says-running")
        log(r.stdout.strip())
        res.check("Q25", re.search(r"\bbko\.restore\b", r.stdout) is not None and "active=tty0 ttyS0" in r.stdout,
                  "bko.restore on the command line; the primary console ttyS0")
        res.check("Q25", "runs=1" in r.stdout and "/run/backotter/boot-backup/ended" in r.stdout,
                  "exactly one run (one log folder)")
        res.check("Q25", "tty1=active" in r.stdout and "tty1-says-running" in r.stdout,
                  "tty1 ran the console too, which says \"The restore is running on ttyS0.\"")
        res.check("Q25", re.search(r"^PASS$", r.stdout, re.M) is not None and "targets: nvme0n1" in r.stdout,
                  "RESULT says PASS, onto nvme0n1")
        # The stick taken out, as the screen says, before Enter: the reboot must read
        # nothing from it (stick-restore-boot.md; the review's finding 2).
        r = vm.qmp("device_del", id="dev-stick")
        time.sleep(5)
        gone = vm.root("lsblk -dnro SERIAL; echo listed", 60).stdout
        res.check("Q25", "error" not in r and "BKOSTICK" not in gone and "listed" in gone,
                  f"the stick unplugged (QMP device_del) before Enter: {r}")
        vm.type("\n")
        try:
            i, _ = vm.expect(r"sysrq: Resetting", r"reboot: Restarting system", timeout=180)
            rebooted = i == 0
        except (TimeoutError, EOFError):
            pass
        res.check("Q25", rebooted, "Enter on the result screen reboots, by sysrq (\"sysrq: Resetting\")")
        # The firmware then finds the restored disk alone.
        up = rebooted and vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("findmnt -n -o SOURCE /; systemctl is-system-running", 60, "root", a.guest_key) if up else None
        res.check("Q25", up and r is not None and "/dev/nvme0n1" in r.stdout,
                  "the restored guest boots (the same VM, the stick gone) and answers over SSH")
        if up:
            log(r.stdout.strip())
            vm.ssh("poweroff", 20, "root", a.guest_key)
            try:
                vm.proc.wait(timeout=120)
            except subprocess.TimeoutExpired:
                pass
    finally:
        vm.kill()
        vm.console.close()
    res.check("Q25", own_data(stick) == 0, f"the stick's overlay holds no writes ({own_data(stick)} bytes)")


def q26(a: argparse.Namespace, res: Results) -> None:
    """Menu item 6 after a rescue-entry boot, over the guest's own disk: two wrong passwords,
    the right one, "no" at the confirm screen; nothing changed, the menu; ^D's restart of the
    getty starts no run."""
    w = a.work
    internal = overlay(f"{w}/q26-internal.qcow2", a.guest)
    vm, stick = serial_vm(a, "Q26", "Q26", f"{w}/q26-base.qcow2", f"{w}/r-base.qcow2", ENTRY_RESCUE_SERIAL, internal)
    try:
        i, m = vm.expect(MENU, r"The backup's password: ", timeout=900)
        if not res.check("Q26", i == 0 and m.group(1) == b"6" and ITEM6.search(vm.since(0)) is not None,
                         "the rescue entry shows the menu with item 6, [1-6], and starts no run"):
            save_out(a, "Q26", "the serial console", vm.since(0))
            return
        res.check("Q26", vm.wait_ssh(), "the stick answers over SSH")
        vm.inject(scripts=False)
        before = sha_of(vm.root("sha256sum /dev/nvme0n1", 900).stdout)
        mark = vm.seen
        vm.type("6\n")
        pick_backup(vm)
        for n in (2, 1):
            vm.expect(r"The backup's password: ", timeout=600)
            vm.type(f"wrong-{n}\n")
            vm.expect(re.escape(f"That password doesn't open this backup.  Try again ({n} left)."), timeout=300)
        vm.expect(r"The backup's password: ", timeout=60)
        vm.type(PW + "\n")
        vm.expect(ERASE_PROMPT, timeout=900)
        confirm = vm.since(mark)
        res.check("Q26", "Try again (2 left)" in confirm and "Try again (1 left)" in confirm,
                  "two wrong passwords asked again, the right one taken")
        res.check("Q26", re.search(r"nvme0n1p\d+ holds Ubuntu", confirm) is not None,
                  "the confirm screen names the OS on the disk (from os-release)")
        vm.type("no\n")
        i, _ = vm.expect(FAIL_SCREEN, RPASS_SCREEN, MENU, timeout=300)
        out = vm.since(mark)
        save_out(a, "Q26", "the serial console, item 6 to the result screen", out)
        res.check("Q26", i == 0 and "not confirmed; nothing was changed" in out and NOTHING in out,
                  "\"not confirmed; nothing was changed\", \"Nothing was changed\", then \"Enter: menu ...\"")
        vm.type("\n")
        i, _ = vm.expect(MENU, r"The backup's password: ", timeout=60)
        res.check("Q26", i == 0, "Enter shows the menu")
        restarts = "systemctl show -p NRestarts --value serial-getty@ttyS0.service"
        r0 = vm.root(restarts).stdout.strip()
        vm.type("\x04")
        i, _ = vm.expect(MENU, r"The backup's password: ", timeout=120)
        time.sleep(10)
        later = vm.out[vm.seen:].decode(errors="replace")
        r = vm.root(f"echo restarts=$({restarts}); echo runs=$({RUNS}); {RESULT_FILE}; sha256sum /dev/nvme0n1", 900)
        log(f"   NRestarts {r0} -> {r.stdout.strip()}")
        m = re.search(r"restarts=(\d+)", r.stdout)
        res.check("Q26", i == 0 and "The backup's password" not in later and m is not None and r0.isdigit()
                  and int(m.group(1)) > int(r0), "after ^D the getty restarts with the menu, and no run")
        res.check("Q26", "runs=1" in r.stdout and "erased: no" in r.stdout, "exactly one run in this boot, which erased nothing")
        after = sha_of(r.stdout)
        res.check("Q26", bool(before) and before == after, f"the guest's disk byte-identical (sha256 {before[:16]}..)")
    finally:
        vm.stop()
    res.check("Q26", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check("Q26", own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


def seed_guest(a: argparse.Namespace, res: Results, case: str, disk: str, script: str) -> str:
    """Runs SCRIPT as root in the guest booted from DISK; its output."""
    vm = VM(a, case + "-seed", [nvme(disk, True)])
    try:
        vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("set -e; " + script + "; sync; echo seeded", 900, "root", a.guest_key)
        res.check(case, "seeded" in r.stdout, "the guest seeded")
        log((r.stdout + r.stderr).strip())
        vm.ssh("poweroff", 20, "root", a.guest_key)
        vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()
    return r.stdout


def restored_root(vm: VM, command: str) -> str:
    """COMMAND in the restored root, mounted read-only at /mnt/rr."""
    return vm.root(ROOT_MOUNT + command + "; umount /mnt/rr", 120).stdout


def q27(a: argparse.Namespace, res: Results) -> None:
    """Two guests backed up to one stick (the second with an install-id and hostname of its
    own, on a disk with another serial): each one's restore finds its own folder by the
    disk's serial, without a list."""
    w = a.work
    second = overlay(f"{w}/q27-second.qcow2", a.guest)
    seed_guest(a, res, "Q27", second, "mkdir -p /var/lib/backotter; echo q27-second >/var/lib/backotter/install-id; "
               "echo q27second >/etc/hostname")
    stick = overlay(f"{w}/q27-stick.qcow2", f"{w}/r-base.qcow2")
    vm = VM(a, "Q27-backup", [usb("stick", stick), nvme(second, serial="BKOSECOND")])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q27", "the second guest's backup")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && ls /mnt/p/backotter/machines; umount /mnt/p")
        res.check("Q27", "q27-second" in r.stdout and len(r.stdout.split()) == 2, f"two machines on the stick: {r.stdout.split()}")
    finally:
        vm.stop()
    os.remove(second)
    for name, serial, host in (("first", "BKOINTERNAL", None), ("second", "BKOSECOND", "q27second")):
        blank = f"{w}/q27-{name}-restored.qcow2"
        qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(a.guest)))
        vm = VM(a, f"Q27-{name}", [usb("stick", overlay(f"{w}/q27-{name}-stick.qcow2", stick)), nvme(blank, serial=serial)])
        try:
            vm.wait_ssh()
            vm.inject()
            rc, out = vm.restore_tool("Q27", answers="ERASE\n")
            folder = re.search(r"the backup: folder (\S+):", out)
            want = "q27-second" if name == "second" else "root-"
            res.check("Q27", rc == 0 and "RESULT: PASS" in out and "The backups on this stick:" not in out
                      and folder is not None and folder.group(1).startswith(want),
                      f"the {name} guest's restore (disk serial {serial}): its folder "
                      f"{folder.group(1) if folder else '?'}, without a list, PASS, exit {rc}")
            h = restored_root(vm, "cat /mnt/rr/etc/hostname; cat /mnt/rr/var/lib/backotter/install-id 2>/dev/null")
            if host:
                res.check("Q27", host in h and "q27-second" in h, f"the restored system is the {name} guest ({h.split()})")
            else:
                res.check("Q27", "q27second" not in h and "q27-second" not in h, f"the restored system is the {name} guest ({h.split()})")
        finally:
            vm.stop()
        os.remove(blank)


def q34(a: argparse.Namespace, res: Results) -> None:
    """An old stick's folder moves to the one layout at its next run (backup-store.md, open
    questions 2 and 46): R's folder put back at backups/machines/ID, its README.txt with no
    "Checked snapshot:" (so the newest is tagged bko-unchecked first); the rerun moves it,
    tags, backs up, and leaves no old folder."""
    w = a.work
    stick = overlay(f"{w}/q34-stick.qcow2", f"{w}/r-base.qcow2")
    internal = overlay(f"{w}/q34-internal.qcow2", a.guest)
    vm = VM(a, "Q34", [usb("stick", stick), nvme(internal)])
    try:
        if not res.check("Q34", vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        r = vm.root(STICK_DEV + "; set -e; mkdir -p /mnt/p && mount ${s}4 /mnt/p; M=$(ls -d /mnt/p/backotter/machines/*/ | head -n 1); "
                    "M=${M%/}; id=${M##*/}; btrfs subvolume create /mnt/p/backups >/dev/null; mkdir -p /mnt/p/backups/machines; "
                    "cp -a --reflink=always $M /mnt/p/backups/machines/; rm -rf /mnt/p/backotter; "
                    "rm -f /mnt/p/backups/machines/$id/backups.txt; "
                    "sed -i '/^Checked snapshot:/d' /mnt/p/backups/machines/$id/README.txt; "
                    "ls /mnt/p/backups/machines/$id/repo/snapshots | wc -l; umount /mnt/p; sync; echo old-layout=$id")
        m = re.search(r"^old-layout=(\S+)$", r.stdout, re.M)
        if not res.check("Q34", m is not None, "R's folder put back at backups/machines (no backotter/ store)"):
            return
        mid = m.group(1)
        rc, out = vm.tool("Q34", "--password-file /run/sbk-pw")
        res.check("Q34", rc == 0 and "RESULT: PASS" in out and DONE in out, f"the run after the old layout PASSes, exit {rc}")
        res.check("Q34", "old layout" in out and "moving this machine's folder to the new layout" in out, "the run says it moves the folder")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && "
                    f"echo old=$(ls -d /mnt/p/backups/machines/{mid} 2>/dev/null | wc -l); "
                    "echo moving=$(ls -a /mnt/p/backotter/machines | grep -c '^\\.'); "
                    f"cat /mnt/p/backotter/store.json; cat /mnt/p/backotter/machines/{mid}/backups.txt; "
                    f"ls /mnt/p/backotter/machines/{mid}/logs/*/; "
                    f"rustic-bko -r /mnt/p/backotter/machines/{mid}/repo --password-file /run/sbk-pw --no-cache --no-progress "
                    "snapshots --json | python3 -c 'import json,sys; s=[x for g in json.load(sys.stdin) for x in g[\"snapshots\"]]; "
                    "s.sort(key=lambda x: x[\"time\"]); print(\"tags=\" + \"|\".join(\",\".join(x.get(\"tags\") or []) for x in s))'; "
                    "umount /mnt/p", 600)
        with open(f"{w}/Q34.out", "a") as f:
            f.write("### the stick after the move\n" + r.stdout + r.stderr + "\n")
        res.check("Q34", "old=0" in r.stdout and "moving=2" in r.stdout and '"backotter-store"' in r.stdout,
                  "the folder is at backotter/machines/ID; no old folder, no .moving folder left")
        t = re.search(r"^tags=(.*)$", r.stdout, re.M)
        tags = t.group(1).split("|") if t else []
        res.check("Q34", len(tags) == 2 and "bko-unchecked" in tags[0].split(",") and "bko-unchecked" not in tags[1].split(","),
                  f"the old snapshot tagged bko-unchecked (README.txt named none), the new one checked: {tags}")
        res.check("Q34", re.search(r"^bko\d{10}\s+unchecked\s", r.stdout, re.M) is not None
                  and re.search(r"^bko\d{10}\s+checked\s", r.stdout, re.M) is not None, "backups.txt lists both, one unchecked")
    finally:
        vm.stop()
    os.remove(internal)


def q28(a: argparse.Namespace, res: Results) -> None:
    """A replacement disk, larger, of another serial: no backup matches, so the list; the
    disk is asked for; the confirm screen says the backup was made on another disk; load
    maps it and fits it (--fit-largest); it boots, its largest partition grown (D4)."""
    w = a.work
    size = virtual_size(a.guest) + (8 << 30)
    blank = f"{w}/q28-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(size))
    vm = VM(a, "Q28", [usb("stick", overlay(f"{w}/q28-stick.qcow2", f"{w}/r-base.qcow2")), nvme(blank, serial="BKONEWDISK")])
    try:
        vm.wait_ssh()
        vm.inject()
        rc, out = vm.restore_tool("Q28", answers="1\n1\nERASE\n")
        res.check("Q28", "None of the backups on this stick was made on this PC's disks" in out
                  and "The backups on this stick:" in out, "no match by serial: the list of the stick's backups")
        res.check("Q28", "isn't in this PC" in out and "Restore it onto which disk?" in out, "the target disk asked for")
        res.check("Q28", "This backup was made on another disk: nvme0n1" in out and "serial BKOINTERNAL" in out,
                  "the confirm screen: \"This backup was made on another disk\" (its serial)")
        r = vm.root("grep -m 1 -E 'bko-holt load .*--map nvme0n1=/dev/nvme0n1' \"$(ls -d /run/backotter/stick-restore/2*/ | tail -n 1)run.log\"")
        res.check("Q28", "--fit-largest" in r.stdout and "--erase /dev/nvme0n1" in r.stdout, "load with --map and --fit-largest")
        m = re.search(COMPARED, out)
        res.check("Q28", rc == 0 and "RESULT: PASS" in out and m is not None and m.group(2) == "0",
                  f"PASS, D8's compare {m.group(0) if m else '?'}, exit {rc}")
    finally:
        vm.stop()
    out = restored_boot(a, res, "Q28", blank, "lsblk -bnro NAME,SIZE,TYPE /dev/nvme0n1")
    parts = [int(x) for x in re.findall(r"^nvme0n1p\d+ (\d+) part$", out, re.M)]
    was = largest_part(a, a.guest)
    res.check("Q28", bool(parts) and max(parts) > was,
              f"its largest partition grew: {was} -> {max(parts) if parts else '?'} bytes")


def q29(a: argparse.Namespace, res: Results) -> None:
    """An older snapshot picked with o: the restored files are that snapshot's."""
    w = a.work
    internal = overlay(f"{w}/q29-internal.qcow2", a.guest)
    seed_guest(a, res, "Q29", internal, "echo newest >/root/q29-marker")
    vm = VM(a, "Q29", [usb("stick", overlay(f"{w}/q29-stick.qcow2", f"{w}/r-base.qcow2")), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q29", "a second snapshot, with /root/q29-marker")
        res.check("Q29", snapshots(vm) == 2, "two snapshots")
        # Over the very disk just backed up: it holds the marker.
        rc, out = vm.restore_tool("Q29", answers="o\n1\nERASE\n")
        snaps = re.findall(r"snapshot: ([0-9a-f]{64}) ", out)
        r = vm.root(RESULT_FILE)
        res.check("Q29", "The newest backup:" in out and len(snaps) == 2, f"the newest named, and o offers the older ({len(snaps)} snapshots)")
        res.check("Q29", rc == 0 and "RESULT: PASS" in out, f"the older snapshot restored, PASS, exit {rc}")
        res.check("Q29", len(snaps) == 2 and f"snapshot: {snaps[1]}" in r.stdout, "RESULT names the older snapshot")
        m = re.search(COMPARED, out)
        res.check("Q29", m is not None and m.group(2) == "0", f"D8's compare against it: {m.group(0) if m else '?'}")
        h = restored_root(vm, "test -e /mnt/rr/root/q29-marker && echo marker-there || echo marker-gone")
        res.check("Q29", "marker-gone" in h, "the restored tree is the older snapshot's: no /root/q29-marker")
    finally:
        vm.stop()


def q30(a: argparse.Namespace, res: Results) -> None:
    """Refusals, each with nothing written: an identical copy of the stick plugged in; a
    stick with no partition 4; a target disk too small for the data; three wrong passwords."""
    w = a.work

    def refused(vm: VM, what: str, expect: str, args: str = "--password-file /run/sbk-pw", answers: str = "") -> None:
        rc, out = vm.restore_tool("Q30", args, answers)
        res.check("Q30", rc == 1 and re.search(expect, out) is not None and NOTHING in out,
                  f"{what}: refused ({expect!r}), \"Nothing was changed\", exit {rc}")
        res.check("Q30", "unbound variable" not in out and "command not found" not in out, f"{what}: no shell error")

    def boot(name: str, disks: list[list[str]], fn) -> None:
        vm = VM(a, name, disks)
        try:
            if res.check("Q30", vm.wait_ssh(), f"{name}: the stick boots and answers over SSH"):
                vm.inject()
                fn(vm)
        finally:
            vm.stop()

    copy = [overlay(f"{w}/q30-a.qcow2", f"{w}/r-base.qcow2"), overlay(f"{w}/q30-b.qcow2", f"{w}/r-base.qcow2"),
            overlay(f"{w}/q30-internal.qcow2", a.guest)]
    boot("Q30-copy", two_sticks(copy[0], copy[1]) + [nvme(copy[2])],
         lambda vm: refused(vm, "an identical copy of the stick plugged in", r"an identical copy of this stick is plugged in"))
    nop4 = [overlay(f"{w}/q30-nop4.qcow2", f"{w}/r-stick0.qcow2"), overlay(f"{w}/q30-internal2.qcow2", a.guest)]
    boot("Q30-nop4", [usb("stick", nop4[0]), nvme(nop4[1])],
         lambda vm: refused(vm, "a stick with no partition 4", r"This stick holds no backups: the stick has no partition 4"))
    small = [overlay(f"{w}/q30-small-stick.qcow2", f"{w}/r-base.qcow2"), f"{w}/q30-small.qcow2"]
    qimg("create", "-q", "-f", "qcow2", small[1], "2G")

    def small_and_passwords(vm: VM) -> None:
        refused(vm, "a target disk too small for the data", r"bko-holt load's plan refuses")
        refused(vm, "three wrong passwords", r"the password doesn't open this backup \(3 tries\)",
                args="", answers="wrong-1\nwrong-2\nwrong-3\n")
    boot("Q30-small", [usb("stick", small[0]), nvme(small[1])], small_and_passwords)
    for f in copy + nop4 + small:
        res.check("Q30", own_data(f) == 0, f"{os.path.basename(f)} holds no writes ({own_data(f)} bytes)")


def q31(a: argparse.Namespace, res: Results) -> None:
    """A backup tagged excluded:/home: the confirm screen says so, and the restored
    /home/<user> is empty, its owner and mode kept."""
    w = a.work
    internal = overlay(f"{w}/q31-internal.qcow2", a.guest)
    homes = seed_guest(a, res, "Q31", internal,
                       "id q31user >/dev/null 2>&1 || useradd -m -s /bin/bash q31user; chmod 0710 /home/q31user; "
                       "head -c 1M /dev/urandom >/home/q31user/f; chown q31user: /home/q31user/f; "
                       "stat -c '%n %u %g %a' /home/q31user")
    vm = VM(a, "Q31", [usb("stick", overlay(f"{w}/q31-stick.qcow2", f"{w}/r-base.qcow2")), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q31", "a backup with --exclude /home", "--exclude /home",
                  lacks="  what is in /home (1 MiB): you left it out")
        rc, out = vm.restore_tool("Q31", answers="\nERASE\n")
        res.check("Q31", "This backup left out the contents of /home: it comes back as an empty folder." in out
                  and "left out: /home" in out, "the newest backup and the confirm screen say /home was left out")
        m = re.search(COMPARED, out)
        res.check("Q31", rc == 0 and "RESULT: PASS" in out and m is not None and m.group(2) == "0",
                  f"PASS, D8's compare {m.group(0) if m else '?'}, exit {rc}")
        # Numeric owners: the stick's /etc/passwd has no q31user.
        h = restored_root(vm, "stat -c '%n %u %g %a' /mnt/rr/home/q31user; ls -A /mnt/rr/home/q31user | wc -l")
        log(h)
        want = re.search(r"^/home/q31user (\S+ \S+ \d+)$", homes, re.M)
        res.check("Q31", want is not None and f"/mnt/rr/home/q31user {want.group(1)}" in h,
                  f"/home/q31user restored with its owner and mode ({want.group(1) if want else '?'})")
        res.check("Q31", re.search(r"^0$", h, re.M) is not None, "/home/q31user restored empty")
    finally:
        vm.stop()


def q33(a: argparse.Namespace, res: Results) -> None:
    """A later backup stopped during its read-back check (frozen there, then QEMU killed: a
    stick pulled): its snapshot stays in the repository, unchecked.  The restore's default
    is still the last checked one; the newer is offered only under o, marked "not
    checked" (the review's finding 1)."""
    w = a.work
    stick = overlay(f"{w}/q33-stick.qcow2", f"{w}/r-base.qcow2")
    internal = overlay(f"{w}/q33-internal.qcow2", a.guest)
    freeze = r"""
for i in $(seq 9000); do
    grep -q 'Checking the backup' /run/q33.out 2>/dev/null && break
    sleep 0.1
done
kill -STOP $(ps -eo pid=,args= | awk '$3 == "/usr/local/bin/bko-stick-backup" || $2 ~ /rustic-bko$/ { print $1 }')
echo frozen >/run/q33.frozen
"""
    vm = VM(a, "Q33-kill", [usb("stick", stick), nvme(internal)])
    killed = False
    try:
        vm.wait_ssh()
        vm.inject()
        vm.ssh("sudo sh -c 'cat >/run/q33-freeze.sh'", 30, check=True, input=freeze)
        vm.root("setsid nohup bash /run/q33-freeze.sh >/dev/null 2>&1 </dev/null & "
                "printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q33.out 2>&1 &", 30)
        end = time.monotonic() + 1800
        while time.monotonic() < end:
            r = vm.root("cat /run/q33.frozen 2>/dev/null; cat /run/q33.out", 30).stdout
            if r.startswith("frozen") or "RESULT" in r:
                killed = r.startswith("frozen") and "RESULT" not in r
                vm.kill()
                save_out(a, "Q33", "the later run, frozen in its check and killed", r)
                break
            time.sleep(2)
    finally:
        vm.kill()
        vm.console.close()
    os.remove(internal)
    res.check("Q33", killed, "a later run's QEMU killed during its read-back check")
    blank = f"{w}/q33-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(a.guest)))
    vm = VM(a, "Q33", [usb("stick", overlay(f"{w}/q33-stick2.qcow2", stick)), nvme(blank)])
    try:
        vm.wait_ssh()
        vm.inject()
        res.check("Q33", snapshots(vm) == 2, "two snapshots in the repository, the newer unchecked")
        rc, out = vm.restore_tool("Q33", "--password-file /run/sbk-pw --dry-run", "o\n")
        res.check("Q33", "The newest checked backup:" in out and "1 newer backup(s) didn't pass their read-back check" in out
                  and re.search(r"^  1\. .*, not checked\)?$", out, re.M) is not None,
                  "the default is the checked one; the newer is listed under o, marked \"not checked\"")
        rc, out = vm.restore_tool("Q33", answers="\nERASE\n")
        snaps = re.findall(r"snapshot: ([0-9a-f]{64}) ", out)
        r = vm.root(RESULT_FILE)
        res.check("Q33", rc == 0 and "RESULT: PASS" in out and len(snaps) == 2 and f"snapshot: {snaps[1]}" in r.stdout,
                  f"Enter restores the older, checked snapshot, PASS, exit {rc}")
    finally:
        vm.stop()


def q14(a: argparse.Namespace, res: Results, stick: str, internal: str) -> None:
    """A second run while one is going: refused; the first still passes."""
    vm = VM(a, "Q14", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        vm.root("printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q14.out 2>&1 &", 30)
        end = time.monotonic() + 900
        while time.monotonic() < end and "Saving this PC's files" not in vm.root("cat /run/q14.out", 30).stdout:
            time.sleep(2)
        rc, out = vm.tool("Q14", "--dry-run --password-file /run/sbk-pw")
        res.check("Q14", rc == 2 and "another run of bko-stick-backup, bko-stick-restore or bko-realworld-1a is going" in out,
                  f"a second run (--dry-run) is refused, exit {rc}")
        end = time.monotonic() + 1800
        while time.monotonic() < end:
            first = vm.root("cat /run/q14.out", 30).stdout
            if "RESULT:" in first and (DONE in first or "FAIL" in first):
                break
            time.sleep(5)
        with open(f"{a.work}/Q14.out", "a") as f:
            f.write("### the first run\n" + first)
        res.check("Q14", "RESULT: PASS" in first and DONE in first, "the first run still passes")
    finally:
        vm.stop()


def q15(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with room for the first run and little more: the system uses
    more than half the free space left, and the second run still passes."""
    w = a.work
    internal = overlay(f"{w}/q15-internal.qcow2", guest)
    stick = overlay(f"{w}/q15-stick.qcow2", f"{w}/q10-base.qcow2")
    vm = VM(a, "Q15-size", [usb("stick", f"{w}/q15-stick.qcow2"), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        rc, out = vm.tool("Q15", "--dry-run --password-file /run/sbk-pw")
        m = re.search(r"the system uses \((\d+) MiB\)|estimate: what the system uses \((\d+) MiB", out)
        used = int(next(g for g in m.groups() if g)) << 20 if m else 6 << 30
    finally:
        vm.stop()
    size = ((1300 << 20) + used + used // 10 + (4 << 30) + (512 << 20)) >> 20 << 20
    qimg("resize", "-q", stick, str(size))
    log(f"Q15: guest uses {used >> 20} MiB; stick {size >> 20} MiB")
    vm = VM(a, "Q15", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q15", "the first run")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && df -B1 --output=avail /mnt/p | tail -n 1; umount /mnt/p")
        free = int(r.stdout.split()[0]) if r.stdout.split() else 0
        res.check("Q15", used * 2 > free > 0, f"the system uses {used >> 20} MiB, over half the {free >> 20} MiB free")
        out = first_run(vm, res, "Q15", "the second run")
        res.check("Q15", "may not fit" not in out and "estimate: 4 GiB + what grew" in out, "no menu, the later-run estimate in the log")
    finally:
        vm.stop()


# ---- Stacked disks (docs/design/stick-stacks.md, S4) ------------------------------
# The guests are the stacks guests in --vms (stacks-spike.py's: their disks in
# order, the passphrase files their builders left), each disk an overlay in
# WORK_DIR attached as NVMe with serial BKOS1D<N>, as stacks-spike.py does.
# Every run hashes the attached disks in the stick before and after (sha256),
# and on the host each run overlay must hold no data of its own.

# The stacks guest whose ESP only systemd's gpt-auto generator mounts (E7: Arch with
# systemd-boot, no ESP line in fstab; testvm/make-arch.sh).
GPTAUTO_GUEST = "arch-gptauto"
# Each guest and the D9 filesystems source open must mount for it (Q35, Q40).  solus49 (the
# farm's Solus 4.9) is on plain disks: its ESP nothing mounts is backed up all the same (E6).
# void-zbm-enc's inactive boot environment (zroot/ROOT/void-6.18) is mounted on the stick and
# backed up as /run/bko-be (F6, the user 2026-12-16).
STACKS = (("ubuntu26-luks", ()), ("alpine324-luks", ()), ("rocky10-lvm", ()), ("alpine324-lvm", ()),
          ("fedora44", ()), ("leap16", ()), ("ubuntu26-raid", ("esp_copy",)), ("rocky10-raid5", ()),
          ("debian13-stack", ()), ("ubuntu26-zfs", ()), ("ubuntu26-zfsmirror", ()), ("void-zbm-enc", ("zfs_be",)),
          ("vanilla3", ("abroot_init",)), ("solus49", ("esp_cbm",)), ("proxmox9", ("esp_copy",)),
          (GPTAUTO_GUEST, ("esp_gpt_auto",)))
STACK_CASES = ("Q35", "Q36", "Q37", "Q38", "Q39", "Q40", "Q41", "Q42", "Q43", "Q44", "Q45", "Q46", "Q47",
               "Q48", "Q49", "Q50")
# Those of STACKS with what no backup has, a ZFS volume's content or ABRoot's other root: theirs
# is PARTIAL (the user, 2027-01-02).
LACKING_GUESTS = ("proxmox9", "vanilla3")
# Those in whose @, which nothing mounts, the installer left a file of snapper's: no fault
# (the user, 2027-01-02).
OPENSUSE = ("leap16", "tumbleweed")
_SPIKE = None


def spike():
    """stacks-spike.py (guest_disks, KEY_FILES, hash_all), loaded as it loads this file."""
    global _SPIKE
    if _SPIKE is None:
        import importlib.util
        spec = importlib.util.spec_from_file_location("stacks_spike", os.path.join(HERE, "stacks-spike.py"))
        _SPIKE = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(_SPIKE)
    return _SPIKE


def bkos(i: int, path: str, fmt: str = "qcow2") -> list[str]:
    """Guest disk I as an NVMe disk with serial BKOS1D<I> (stacks-spike.py's)."""
    return ["-drive", f"if=none,id=d{i},format={fmt},file={path}", "-device", f"nvme,drive=d{i},serial=BKOS1D{i}"]


def put_secret(vm: VM, data: bytes, dest: str) -> None:
    """DATA into the stick's DEST (mode 600, /run: RAM) through ssh's stdin: never on a
    command line, never logged."""
    r = subprocess.run(["timeout", "30", "ssh", *SSH_OPTS, "-i", vm.a.key, "-p", str(vm.port), "backotter@127.0.0.1",
                        f"sudo sh -c 'umask 077; mkdir -p {os.path.dirname(dest)}; cat >{dest}'"],
                       input=data, capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(f"{vm.name}: can't put {dest} on the stick: exit {r.returncode}")


def guest_secrets(gdir: str) -> list[tuple[str, bytes]]:
    """The guest's passphrase files (stacks-spike.py's KEY_FILES), as the stick gets them:
    the *-passphrase ones without their final newline, luks-keyfile byte for byte."""
    out = []
    for k in spike().KEY_FILES:
        p = os.path.join(gdir, k)
        if os.path.exists(p):
            data = open(p, "rb").read()
            out.append((k, data if k == "luks-keyfile" else data.rstrip(b"\n")))
    return out


def put_keys(vm: VM, gdir: str) -> list[str]:
    """The guest's passphrase files into the stick's /run/sbk-keys/NAME; their NAMEs."""
    names = []
    for k, data in guest_secrets(gdir):
        put_secret(vm, data, f"/run/sbk-keys/{k}")
        names.append(k)
    return names


def typed_secret(gdir: str) -> tuple[str, str] | None:
    """The guest's first typable passphrase file (console-, zfs-, luks-passphrase): NAME, text."""
    for k, data in guest_secrets(gdir):
        if k != "luks-keyfile":
            return k, data.decode()
    return None


def restore_key_args(gdir: str) -> str:
    """bko-stick-restore's --passphrase-file for the guest's restore (Q40, Q41): its first
    typable passphrase file (typed_secret: the one boot C types on the console), else its
    luks-keyfile (make-bootstrap.sh's LUKS guests, alpine324-luks: printable, no newline,
    the bytes its kept LUKS2 header opens with; its initramfs unlocks the restored root
    with its own copy, so nothing is typed).  Without either: none (N4, 2026-12-10)."""
    t = typed_secret(gdir)
    if t is None:
        t = next(((k, "") for k, _ in guest_secrets(gdir) if k == "luks-keyfile"), None)
    return f" --passphrase-file /run/sbk-keys/{t[0]}" if t else ""


def feed_tool(vm: VM, case: str, who: str, args: str, feed: str, timeout: int = 7200) -> tuple[int, str]:
    """FEED (a shell command: its output is bko-stick-backup's stdin; file paths only, never
    a passphrase) | bko-stick-backup ARGS, as root over SSH; its exit status and output."""
    r = vm.root(f"{feed} | bko-stick-backup {args}; {RC_LOG}", timeout)
    out = r.stdout + r.stderr
    with open(f"{vm.a.work}/{case}.out", "a") as f:
        f.write(f"### {who}: {feed} | bko-stick-backup {args}\n{out}\n")
    m = re.search(r"^rc=(\d+)\s*$", r.stdout, re.M)
    return (int(m.group(1)) if m else -1), out


# The BKOS disks' hashes, by serial.
HASHES = ("lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/' | sort -k2 | "
          "while read -r n s; do echo \"$s $(sha256sum </dev/$n | cut -d' ' -f1)\"; done")
# What the stick has open on the BKOS disks ("open ..."), each disk's read-only flag
# ("ro NAME 0|1"), and the passphrase files' contents found anywhere in the stick's logs or
# RAM files ("leak NAME FILE": names, never the text), and the run's RAM copies of typed
# passphrases and LUKS2 headers left behind, by a backup or a restore ("left DIR").
CLOSED = r"""for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do
    echo "ro $n $(blockdev --getro /dev/$n)"
    lsblk -nro NAME,TYPE /dev/$n | awk '$2 != "disk" && $2 != "part" { print "open " $1 " " $2 }'
done
[ ! -e /run/bko-holt/source.json ] || echo "open /run/bko-holt/source.json"
zpool list -H -o name 2>/dev/null | sed 's/^/open pool /'
findmnt -rno TARGET | grep -E '^/mnt/bko-src(/|$)' | sed 's/^/open mount /'
mkdir -p /mnt/pl; mounted=; mount -o ro LABEL=BKOBACKUP /mnt/pl 2>/dev/null && mounted=1
for k in /run/sbk-keys/*; do
    case ${k##*/} in luks-keyfile) continue ;; esac
    [ -s "$k" ] || continue
    for d in /run/backotter /run/bko-holt /run/log /var/log /mnt/pl/backotter; do
        [ -d "$d" ] || continue
        find "$d" -type f ! -path '*/repo/*' 2>/dev/null | while read -r f; do
            case $f in
                *.gz) zcat "$f" 2>/dev/null | grep -qaF -f "$k" ;;
                *) grep -qaF -f "$k" "$f" ;;
            esac && echo "leak ${k##*/} $f"
        done
    done
done
ls -d /run/backotter/stick-backup/*/keys /run/backotter/stick-backup/*/luks-headers \
    /run/backotter/stick-restore/*/keys /run/backotter/stick-restore/*/luks-headers 2>/dev/null | sed 's/^/left /'
[ -z "$mounted" ] || umount /mnt/pl"""
# Partition 4's newest backup, as one JSON line FACTS={...}: its tags, the opener's
# document in the snapshot, the kept LUKS2 headers (each against the bytes at the start of
# the device of its UUID, where that device exists now), D9's filesystems in the snapshot,
# the run's RESULT and unreadable.txt, its layout's NVRAM (boot.efi), restorable.json,
# backups.txt; ABSENT: whether that path is missing from the snapshot.
FACTS = r"""mkdir -p /mnt/pf && mount -o ro LABEL=BKOBACKUP /mnt/pf || { echo 'FACTS={}'; exit 0; }
python3 - "$(ls -d /mnt/pf/backotter/machines/*/ | head -n 1)" $ABSENT <<'EOF'
import glob, json, os, subprocess, sys
m, absent = sys.argv[1], sys.argv[2]
r = ["rustic-bko", "-r", m + "repo", "--password-file", "/run/sbk-pw", "--no-cache", "--no-progress"]
def run(*a):
    p = subprocess.run(r + list(a), capture_output=True, text=True)
    return p.stdout if p.returncode == 0 else None
def rd(p):
    try:
        return open(p).read()
    except OSError:
        return None
snaps = []
def walk(v):
    if isinstance(v, dict):
        if "time" in v and "tree" in v and "id" in v:
            snaps.append(v)
            return
        for x in v.values():
            walk(x)
    elif isinstance(v, list):
        for x in v:
            walk(x)
walk(json.loads(run("snapshots", "--json") or "[]"))
f = {"snapshots": len(snaps)}
if snaps:
    s = max(snaps, key=lambda x: x["time"])
    sid = f["id"] = s["id"]
    f["tags"] = s.get("tags") or []
    doc = run("dump", sid + ":/.bko-holt/source-open.json")
    try:
        f["source"] = json.loads(doc) if doc else None
    except ValueError:
        f["source"] = None
    names = sorted({os.path.basename(l.strip()) for l in (run("ls", sid + ":/.bko-holt/luks-headers") or "").splitlines()
                    if l.strip().endswith(".img")})
    f["headers"] = []
    for h in names:
        data = subprocess.run(r + ["dump", sid + ":/.bko-holt/luks-headers/" + h], capture_output=True).stdout
        uuid = h[len("luks2-header-"):-len(".img")]
        dev = subprocess.run(["blkid", "-U", uuid], capture_output=True, text=True).stdout.strip()
        same = None
        if dev:
            with open(dev, "rb") as d:
                same = len(data) > 0 and d.read(len(data)) == data
        f["headers"].append({"file": h, "bytes": len(data), "dev": dev, "same": same})
    f["extra"] = {}
    for e in (f["source"] or {}).get("extra") or []:
        t = e.get("target") or ""
        f["extra"][t] = len((run("ls", sid + ":" + t) or "").splitlines())
    if absent:
        f["absent"] = not (run("ls", sid + ":" + absent) or "").strip()
logs = sorted(glob.glob(m + "logs/*/"))
if logs:
    f["result"] = rd(logs[-1] + "RESULT")
    f["unreadable"] = rd(logs[-1] + "unreadable.txt")
    f["logfiles"] = sorted(os.listdir(logs[-1]))
    f["efi"] = (json.loads(rd(logs[-1] + "layout.json") or "{}").get("boot") or {}).get("efi")
f["restorable"] = json.loads(rd("/mnt/pf/restorable.json") or "null")
f["backups"] = rd(m + "backups.txt")
print("FACTS=" + json.dumps(f))
EOF
umount /mnt/pf"""
# A --dry-run on tty3 (a VT: no one logs in there), its screen read from /dev/vcs3 once it
# asks for a passphrase, then stopped (TERM: its trap closes what it opened).
VT_DRY = ("setsid bash -c 'exec </dev/tty3 >/dev/tty3 2>&1; exec bko-stick-backup --dry-run' & p=$!; "
          "for i in $(seq 600); do grep -aqF 'Passphrase for' /dev/vcs3 2>/dev/null && break; sleep 1; done; "
          "tr -s ' ' </dev/vcs3; echo; kill $p; wait $p; echo stopped=$?")


def save_repo(vm: VM, who: str) -> None:
    """--save-repos: partition 4's machine folder (repo, README.txt, logs) to SAVE_REPOS/WHO,
    a tar through ssh's stdout, and the test password beside it (mode 600)."""
    if not vm.a.save_repos:
        return
    dest = os.path.join(vm.a.save_repos, who)
    shutil.rmtree(dest, ignore_errors=True)
    os.makedirs(dest, mode=0o700)
    tar = subprocess.run(["timeout", "3600", "ssh", *SSH_OPTS, "-i", vm.a.key, "-p", str(vm.port), "backotter@127.0.0.1",
                          "sudo sh -c 'mkdir -p /mnt/ps && mount -o ro LABEL=BKOBACKUP /mnt/ps && "
                          "cd /mnt/ps/backotter/machines/* && tar -cf - .; rc=$?; cd /; umount /mnt/ps; exit $rc'"],
                         capture_output=True)
    x = subprocess.run(["tar", "-x", "-C", dest], input=tar.stdout, capture_output=True)
    fd = os.open(os.path.join(dest, "password"), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(PW)
    log(f"   --save-repos: {who}'s machine folder to {dest} (tar exit {tar.returncode}, {x.returncode})")


def closed_state(vm: VM) -> list[str]:
    return vm.root(CLOSED, 3600).stdout.splitlines()


def closed_checks(vm: VM, res: Results, case: str, who: str, before: list[str] | None = None) -> None:
    """Everything bko-holt opened is closed (no dm, md, LVM or pool on the BKOS disks, no state
    file, no mount), each disk's read-only flag as BEFORE had it (else 0); no passphrase in
    the stick's logs or RAM files; the run's RAM copies gone."""
    lines = closed_state(vm)
    opened = [ln for ln in lines if ln.startswith("open ")]
    ro = sorted(ln for ln in lines if ln.startswith("ro "))
    ro0 = sorted(ln for ln in before if ln.startswith("ro ")) if before is not None else \
        [" ".join(ln.split()[:2] + ["0"]) for ln in ro]
    res.check(case, bool(ro) and not opened and ro == ro0,
              f"{who}: everything closed, each disk's read-only flag as it was ({'; '.join(opened) or 'nothing open'}; "
              f"{', '.join(ro)})")
    leaks = [ln for ln in lines if ln.startswith("leak ")]
    res.check(case, not leaks, f"{who}: no passphrase in the stick's logs or RAM files"
              + (f" (FOUND in: {'; '.join(ln.split(' ', 2)[2] for ln in leaks)})" if leaks else ""))
    left = [ln for ln in lines if ln.startswith("left ")]
    res.check(case, not left, f"{who}: the typed passphrases and the headers' copies gone from RAM ({' '.join(left) or 'none left'})")


def expect_checks(res: Results, case: str, who: str, rc: int, out: str, expect: str, refusal: str | None,
                  secrets: list[tuple[str, bytes]]) -> None:
    if expect == "PASS":
        res.check(case, rc == 0 and "RESULT: PASS" in out and DONE in out, f"{who}: PASS, exit {rc}")
    elif expect == "PARTIAL":
        res.check(case, rc == 3 and "RESULT: PARTIAL.  " in out and "but it lacks:" in out and "RESULT: PASS" not in out,
                  f"{who}: PARTIAL, exit {rc} (3)")
    else:
        res.check(case, rc == 1 and refusal is not None and re.search(refusal, out) is not None,
                  f"{who}: refused ({refusal!r}), exit {rc}")
        res.check(case, "Nothing was written" in out, f"{who}: says nothing was written")
    raw = out.encode(errors="replace")
    leaked = [k for k, s in secrets if len(s) >= 4 and s in raw]
    res.check(case, not leaked, f"{who}: no passphrase in what the run printed" + (f" (FOUND: {', '.join(leaked)})" if leaked else ""))


def get_facts(vm: VM, case: str, who: str, absent: str = "") -> dict:
    r = vm.root(FACTS.replace("$ABSENT", sh_quote(absent)), 3600)
    m = re.search(r"^FACTS=(.*)$", r.stdout, re.M)
    facts = json.loads(m.group(1)) if m else {}
    with open(f"{vm.a.work}/{case}.facts.json", "a") as f:
        f.write(json.dumps({"who": who, **facts}) + "\n")
    return facts


def facts_checks(res: Results, case: str, who: str, f: dict, expect: str, want_extra: tuple[str, ...] = ()) -> None:
    """Partition 4's newest backup after a PASS or PARTIAL run (FACTS)."""
    if not res.check(case, f.get("snapshots", 0) >= 1 and "id" in f, f"{who}: partition 4 holds the backup"):
        return
    tags, doc = f.get("tags") or [], f.get("source") or {}
    rest = f.get("restorable") or {}
    res.check(case, doc.get("format") == "bko-holt-source" and doc.get("ok") is True,
              f"{who}: the snapshot carries the opener's document, /.bko-holt/source-open.json")
    res.check(case, "bko-unchecked" not in tags and re.search(r"^bko\d{10}\s+checked\s", f.get("backups") or "", re.M) is not None,
              f"{who}: checked (no bko-unchecked tag; backups.txt says checked)")
    first = (f.get("result") or "").split("\n", 1)[0]
    res.check(case, first == expect, f"{who}: RESULT {first!r} on partition 4")
    res.check(case, rest.get("snapshot") == f.get("id"), f"{who}: restorable.json names this backup")
    deg = sorted(t for t in tags if t.startswith("degraded:"))
    res.check(case, len(deg) == len(doc.get("degraded") or []) and sorted(rest.get("degraded") or []) == deg
              and all(t in (f.get("result") or "") for t in deg),
              f"{who}: one degraded:NAME tag per degraded array or pool ({deg or 'none'}), in restorable.json and RESULT")
    part = [t for t in tags if t.startswith("partial:")]
    # A volume left out (excluded:VG/LV) is PARTIAL too, with no path unread, and a file system
    # that isn't open, here one on a lost disk (not-open:PATH beside its excluded:PATH), and a
    # ZFS volume, a dataset or a btrfs subvolume (excluded:NAME alone).  (A tag has a blank in a
    # name as fstab does, \040.)
    volume = [t for t in tags if t.startswith("excluded:") and (not t.startswith("excluded:/") or "not-open:" + t[9:] in tags)]
    if expect == "PARTIAL" and volume and not part:
        names = [re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), t.split(":", 1)[1]) for t in volume]
        res.check(case, all(n in (f.get("result") or "") for n in names), f"{who}: RESULT names {volume}")
    elif expect == "PARTIAL":
        n = int(part[0].split(":", 1)[1]) if len(part) == 1 and part[0].split(":", 1)[1].isdigit() else -1
        res.check(case, n >= 1 and rest.get("partial") == n and bool(f.get("unreadable")),
                  f"{who}: tagged {part}, restorable.json's partial {rest.get('partial')}, unreadable.txt in the log dir")
    else:
        res.check(case, not part and "partial" not in rest, f"{who}: no partial tag")
    # Ubuntu's ZFS keystore (POOL/keystore, a zvol) is a LUKS volume too, and the dump
    # (--keep-luks-header all) keeps its header; the opener's "keystore" entry carries no
    # version, and Ubuntu's installers make it LUKS2 (a 16 MiB header).
    luks2 = [o for o in doc.get("opened") or []
             if (o.get("kind") == "luks" and str(o.get("version")) == "2")
             or (o.get("kind") == "keystore" and str(o.get("version") or "2") == "2")]
    hs = f.get("headers") or []
    res.check(case, len(hs) == len(luks2), f"{who}: {len(hs)} LUKS2 header(s) in the snapshot for {len(luks2)} LUKS2 volume(s) (D4)")
    bad = [h["file"] for h in hs if h.get("same") is False]
    res.check(case, not bad, f"{who}: each kept header is the disk's, byte for byte "
              f"({sum(h.get('same') is True for h in hs)} compared, {sum(h.get('same') is None for h in hs)} "
              "on a device closed now (an md, a pool's zvol): not compared)")
    ex = f.get("extra") or {}
    res.check(case, all(n > 0 for n in ex.values()), f"{who}: each filesystem D9 mounted is in the snapshot ({ex or 'none'})")
    kinds = {e.get("kind") for e in doc.get("extra") or []}
    for k in want_extra:
        res.check(case, k in kinds, f"{who}: source open mounted a {k} (D9)")


def nvram_check(res: Results, case: str, who: str, f: dict) -> None:
    """After a boot A on the guest's own NVRAM: the backup's layout has a boot entry of the
    guest's, its loader on one of the guest's partitions (what load makes again).  Without
    it the VM's firmware dropped them before the backup ran, and the restore can't."""
    es = (f.get("efi") or {}).get("entries") or []
    own = [f"{e.get('description')} ({e['partition']['device']}, {e['file']})" for e in es
           if e.get("file") and (e.get("partition") or {}).get("device")]
    res.check(case, bool(own), f"{who}: the backup's layout has the guest's own boot entries "
              f"({'; '.join(own) or 'none, only: ' + ', '.join(str(e.get('description')) for e in es)})")


def prep_boot(a: argparse.Namespace, res: Results, case: str, who: str, base: dict[int, str], script: str,
              ok: str, cut: bool, keys_from: str | None = None, landed=None,
              extra: list[list[str]] | None = None, after=None) -> bool:
    """A boot of a fresh stick with BASE (overlays of the guest's disks, written to here) and
    SCRIPT run as root; then QEMU stopped at once (CUT: a power cut, VM.cut, what the guest
    wrote kept) or powered off.  True when SCRIPT printed a line starting OK and, if given,
    LANDED(BASE, its output) finds on the host that the disks hold what it made.
    KEYS_FROM: a guest directory whose passphrase files go into /run/sbk-keys first.
    EXTRA: more QEMU devices, written to too.  AFTER(vm), once SCRIPT has printed OK, before
    the boot ends: a record of what it made (Q43r's and Q44r's source side); its False
    makes the preparation fail."""
    stick = overlay(f"{a.work}/{case.lower()}-{who}-prep-stick.qcow2", f"{a.work}/stick-base.qcow2")
    vm = VM(a, f"{case}-{who}-prep", [usb("stick", stick)] + [bkos(i, p) for i, p in base.items()] + (extra or []))
    done, out = False, ""
    try:
        if res.check(case, vm.wait_ssh(), f"{who}: the preparing boot answers over SSH"):
            vm.inject()
            if keys_from:
                put_keys(vm, keys_from)
            r = vm.root(script, 1800)
            out = r.stdout
            save_out(a, case, f"{who}: the preparing boot", r.stdout + r.stderr)
            done = re.search(rf"^{re.escape(ok)}\b", r.stdout, re.M) is not None
            res.check(case, done, f"{who}: prepared ({ok!r} in its output)")
            if done and after is not None:
                done = after(vm) is not False
    finally:
        if cut:
            vm.cut()
            vm.console.close()
        else:
            vm.stop()
    if done and landed is not None:
        why = landed(base, out)
        done = res.check(case, why is None, f"{who}: the disk holds what the preparing boot made (read on the host): {why or 'yes'}")
    return done


def logtree_landed(base: dict[int, str], out: str) -> str | None:
    """N1: the btrfs superblock's log_root as the disk holds it (BTRFS_LOGTREE's "sb" line:
    the disk's serial and the partition's start sector), read on the host from BASE's overlay
    with qemu-io; None when it isn't 0, else what was found."""
    m = re.search(r"^sb BKOS1D(\d+) (\d+)$", out, re.M)
    if not m or int(m.group(1)) not in base:
        return "no \"sb\" line naming a disk of the run"
    off = int(m.group(2)) * 512 + 65536 + 96  # the primary superblock's log_root
    r = subprocess.run(["qemu-io", "-r", "-f", "qcow2", "-c", f"read -v {off} 8", base[int(m.group(1))]],
                       capture_output=True, text=True)
    row = re.search(r"^[0-9a-f]+:\s+((?:[0-9a-f]{2} ){8})", r.stdout, re.M)
    if r.returncode != 0 or not row:
        return f"qemu-io read nothing (exit {r.returncode})"
    lr = int.from_bytes(bytes.fromhex(row.group(1).replace(" ", "")), "little")
    return None if lr else "log_root 0 on the disk"


def stack_who(guest: str, drop: tuple[int, ...] = (), label: str | None = None) -> str:
    """A stack_run's name: its files are WORK_DIR/<case>-<who>-*."""
    return (label or guest) + (f"-drop{''.join(map(str, drop))}" if drop else "")


def boot_a_vars(gdir: str, tag: str) -> str | None:
    """Boot A's UEFI variable store for the guest in GDIR: a copy (TAG-vars.fd) of the
    guest's own, the store its vm-run-options names with --guest-vars, when it boots on it
    with Secure Boot off (--no-secure-boot: the plain OVMF code every VM here runs), as
    BackShot1's source boots (bs1-qemu.py's own_nvram).  The stick then reads the
    machine's own NVRAM, as on real hardware, so the dump records the guest's boot entries
    (void-zbm-enc's ZFSBootMenu ones: it has no EFI/BOOT fallback, docs/design/
    zfsbootmenu.md Decision 7) and load makes them on the restored disks (HN3, Q2-F2,
    2026-12-10: on a fresh store there were none, and boot C ended in the UEFI Shell).
    stack_run then gives the guest's disks a bootindex too: with the stick's alone, OVMF
    deletes the guest's entries from this copy before the stick's system starts.
    None for any other guest (VM's default, a.vars).  Boot B stays on a fresh store, a new
    machine's (rt_restore), so the restored disks boot on the entries load made, never on
    the source's (compare.py's rule)."""
    path = os.path.join(gdir, "vm-run-options")
    if not os.path.exists(path):
        return None
    opts = shlex.split(open(path).read())
    if "--uefi" not in opts or "--no-secure-boot" not in opts or "--guest-vars" not in opts:
        return None
    i = opts.index("--guest-vars") + 1
    own = os.path.join(gdir, opts[i]) if i < len(opts) else ""
    if not os.path.isfile(own):
        return None
    dest = f"{tag}-vars.fd"
    shutil.copy(own, dest)
    return dest


def stack_run(a: argparse.Namespace, res: Results, case: str, guest: str, *, gdir: str | None = None,
              drop: tuple[int, ...] = (), keys: str = "file", feed: str = "printf 'YES\\n'", expect: str = "PASS",
              refusal: str | None = None, prep=None, extra: list[list[str]] | None = None, label: str | None = None,
              want_extra: tuple[str, ...] = (), secrets: list[tuple[str, bytes]] | None = None,
              during=None, stick_base: str | None = None, absent: str = "", more: str = "") -> tuple[dict, str]:
    """One bko-stick-backup run (a first run, on a fresh stick) over GUEST's disks (DROP: left
    out of the VM), its expected end EXPECT (PASS, PARTIAL or REFUSED, then REFUSAL's regex in
    what it printed).  KEYS: "file" (each passphrase file as --key-file NAME=/run/sbk-keys/NAME),
    "put" (the files in /run/sbk-keys, not named: FEED types one) or "none".  PREP(base) may
    write to the disks' base overlays first; the run's own overlays are over those.  EXTRA:
    more QEMU devices.  SECRETS: more (NAME, bytes) for /run/sbk-keys/NAME, looked for in
    the logs as the guest's passphrases are.  DURING(vm, names), if given, runs before the
    backup, after the disks are hashed (Q40's baseline).  STICK_BASE: the stick's base
    (default stick-base.qcow2); the stick's overlay is TAG-stick.qcow2 (stack_tag), kept
    until the case's files go.  ABSENT: a path FACTS looks for in the snapshot (its "absent").
    MORE: more of bko-stick-backup's options.
    Returns partition 4's FACTS (empty after a refusal) and the output."""
    w = a.work
    gdir = gdir or os.path.join(a.vms, guest)
    who = stack_who(guest, drop, label)
    if not res.check(case, os.path.isdir(gdir), f"{who}: the guest is there ({gdir})"):
        return {}, ""
    disks = spike().guest_disks(gdir, guest)
    tag = f"{w}/{case.lower()}-{who}"
    base = {i: overlay(f"{tag}-d{i}.qcow2", d) for i, d in enumerate(disks) if i not in drop}
    if prep is not None and not prep(base):
        return {}, ""
    run = {i: overlay(f"{tag}-d{i}-run.qcow2", p) for i, p in base.items()}
    stick = overlay(f"{tag}-stick.qcow2", stick_base or f"{w}/stick-base.qcow2")
    own = boot_a_vars(gdir, tag)
    # On the guest's own NVRAM each disk has a bootindex, after the stick's: at a boot with
    # any bootindex, OVMF deletes the entries of the disks QEMU's boot order doesn't name.
    vm = VM(a, f"{case}-{who}", [usb("stick", stick)] + [(bkos_boot if own else bkos)(i, p) for i, p in run.items()]
            + (extra or []), vars_file=own)
    facts, out = {}, ""
    try:
        if not res.check(case, vm.wait_ssh(), f"{who}: the stick boots and answers over SSH"):
            return {}, ""
        vm.inject()
        names = put_keys(vm, gdir) if keys != "none" else []
        for k, data in secrets or []:
            put_secret(vm, data, f"/run/sbk-keys/{k}")
        before = vm.root(HASHES, 3600).stdout
        state = closed_state(vm)
        if during is not None:
            during(vm, names)
        args = "--password-file /run/sbk-pw" + ("".join(f" --key-file {k}=/run/sbk-keys/{k}" for k in names)
                                                if keys == "file" else "") + more
        rc, out = feed_tool(vm, case, who, args, feed)
        expect_checks(res, case, who, rc, out, expect, refusal, guest_secrets(gdir) + (secrets or []))
        after = vm.root(HASHES, 3600).stdout
        res.check(case, before.count("BKOS1D") == len(run) + sum(any("serial=BKOS1D" in x for x in d) for d in extra or [])
                  and after == before, f"{who}: every attached disk hashes the same before and after (sha256 in the stick)")
        closed_checks(vm, res, case, who, state)
        if expect != "REFUSED":
            facts = get_facts(vm, case, who, absent=absent)
            facts_checks(res, case, who, facts, expect, want_extra)
            if own:
                nvram_check(res, case, who, facts)
            save_repo(vm, who)
    finally:
        vm.stop()
    for i, p in run.items():
        n = own_data(p)
        res.check(case, n == 0, f"{who}: disk {i}'s overlay holds no writes ({n} bytes)")
    if expect == "REFUSED":
        n = own_data(stick)
        res.check(case, n == 0, f"{who}: the stick's overlay holds no writes ({n} bytes)")
    return facts, out


def q5(a: argparse.Namespace, res: Results) -> None:
    """Q5: the LUKS guest (LUKS_GUEST_DIR) backed up: its passphrase typed at the prompt, the
    stdin piped from its file in the stick's RAM; PASS, the disk unchanged, the LUKS2
    header kept in the snapshot, byte for byte."""
    gdir = os.path.abspath(a.luks_dir)
    guest = os.path.basename(gdir.rstrip("/"))
    t = typed_secret(gdir)
    if not res.check("Q5", t is not None, f"{guest}: a passphrase file in {gdir}"):
        return
    facts, out = stack_run(a, res, "Q5", guest, gdir=gdir, keys="put",
                           feed=f"{{ cat /run/sbk-keys/{t[0]}; echo; echo YES; }}")
    # (read -p prints no prompt when stdin isn't a terminal: ask_passphrase's line says it.)
    res.check("Q5", re.search(r"The encrypted volume /dev/\S+ \(LUKS\) is locked", out) is not None,
              "the LUKS volume's passphrase asked for")
    res.check("Q5", KEYBOARD not in out, "no keyboard note over SSH")
    res.check("Q5", len(facts.get("headers") or []) >= 1 and all(h.get("same") for h in facts.get("headers") or []),
              "the LUKS2 header in the snapshot, the disk's byte for byte")


def q35(a: argparse.Namespace, res: Results) -> None:
    """Q35: a first backup of each stacks guest (--stack-guests, else STACKS), each key file
    given with --key-file: PASS, the disks unchanged, everything closed, the opener's
    document, LUKS2 headers and D9's filesystems in the snapshot."""
    want = dict(STACKS)
    for g in (a.stack_guests.split(",") if a.stack_guests else [g for g, _ in STACKS]):
        m = JANITOR.mark("Q35")
        facts, out = stack_run(a, res, "Q35", g, want_extra=want.get(g, ()), expect="PARTIAL" if g in LACKING_GUESTS else "PASS")
        if g in OPENSUSE:
            res.check("Q35", re.search(r"^Never saved, and that is no fault:\n(  .*\n)*  @ \(subvolume\): this PC doesn't mount it: it holds only "
                                       r"etc/snapper/configs/root, and the running system has its own copy of that file\n", out, re.M) is not None
                      and not lack_tags(facts), f"{g}: @ is named as no fault, and not tagged ({lack_tags(facts)})")
        JANITOR.done(("Q35",), f"q35-{g}-*.qcow2", since=m)


def q36(a: argparse.Namespace, res: Results) -> None:
    """Q36: D2, degraded: ubuntu26-raid and ubuntu26-zfsmirror with their second disk left
    out: PASS; then with their first, the one the UEFI guest's (raid) fstab mounts /boot/efi
    from: PARTIAL, naming it.  The warning, the degraded:NAME tag, the disks unchanged."""
    for g, words, drop in (
            ("ubuntu26-raid", r"WARNING: the RAID array \S+ \(\S+\) is degraded", (1,)),
            ("ubuntu26-zfsmirror", r"WARNING: the ZFS pool \S+ is (DEGRADED|degraded)", (1,)),
            ("ubuntu26-raid", r"WARNING: the RAID array \S+ \(\S+\) is degraded", (0,)),
            ("ubuntu26-zfsmirror", r"WARNING: the ZFS pool \S+ is (DEGRADED|degraded)", (0,))):
        m = JANITOR.mark("Q36")
        lost = drop == (0,) and guest_uefi(os.path.join(a.vms, g))
        facts, out = stack_run(a, res, "Q36", g, drop=drop, expect="PARTIAL" if lost else "PASS")
        who = f"{g}-drop{drop[0]}"
        res.check("Q36", ("  what is in /boot/efi (" in out) == lost, f"{who}: /boot/efi is named only when its disk is the lost one")
        res.check("Q36", re.search(words, out) is not None, f"{who}: the warning before the backup ({words!r})")
        res.check("Q36", "backed up from a DEGRADED array or pool" in out, f"{who}: the warning again after the result")
        res.check("Q36", any(t.startswith("degraded:") for t in facts.get("tags") or []), f"{who}: tagged degraded:NAME")
        JANITOR.done(("Q36",), f"q36-{stack_who(g, drop)}-*.qcow2", since=m)


# Q37: which disk sector holds a file's data.  The opener mounts rocky10-lvm's root; the
# first file over 2 MiB under /usr, its first extent (filefrag, 512-byte units) through its
# LV's linear mapping (dmsetup table) and its partition's start, 8 sectors in.
Q37_FIND = r"""set -u
disks=; for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do disks="$disks --disk /dev/$n"; done
bko-holt source open $disks --altroot /mnt/bko-src --json >/run/q37-open.json || { echo "open failed"; head -c 4000 /run/q37-open.json; exit 1; }
f=$(find /mnt/bko-src/usr -xdev -type f -size +2M -size -64M 2>/dev/null | sort | head -n 1)
src=$(findmnt -nro SOURCE --target "$f")
mm=$(lsblk -dno MAJ:MIN "$src" | tr -d ' ')
ext=$(filefrag -v -b512 "$f" | awk '$1 == "0:" { sub(/\.\.$/, "", $4); sub(/:$/, "", $6); print $4 + 0, $6 + 0; exit }')
read -r phys len <<<"$ext"
echo "file $f on $src ($mm): first extent at $phys, $len sectors"
fs=$((phys + 8))
read -r dev off < <(dmsetup table -j "${mm%:*}" -m "${mm#*:}" | awk -v s="$fs" '$3 == "linear" && s >= $1 && s < $1 + $2 { print $4, $5 + (s - $1); exit }')
if [ -n "${dev:-}" ] && [ "${len:-0}" -gt 16 ]; then
    if [ -e /sys/dev/block/$dev/partition ]; then
        start=$(cat /sys/dev/block/$dev/start); disk=$(basename "$(readlink -f /sys/dev/block/$dev/..)")
    else
        start=0; disk=$(basename "$(readlink -f /sys/dev/block/$dev)")
    fi
    echo "Q37 disk=$(lsblk -dno SERIAL /dev/$disk) sector=$((start + off)) file=${f#/mnt/bko-src}"
else
    dmsetup table -j "${mm%:*}" -m "${mm#*:}"
fi
bko-holt source close --json >/run/q37-close.json || echo "close failed"
"""


def q37(a: argparse.Namespace, res: Results) -> None:
    """Q37: D2, PARTIAL: rocky10-lvm's disks as raw copies, the one holding a file's data under
    QEMU's blkdebug driver, which fails every read of one of its sectors (EIO): rustic-bko
    leaves the file out (exit 3), the run ends PARTIAL (exit 3) listing it, the backup kept,
    checked and tagged partial:N.  The copies hash the same on the host before and after."""
    case, g, w = "Q37", "rocky10-lvm", a.work
    gdir = os.path.join(a.vms, g)
    if not res.check(case, os.path.isdir(gdir), f"{g}: the guest is there ({gdir})"):
        return
    disks = spike().guest_disks(gdir, g)
    raws = [f"{w}/q37-d{i}.raw" for i in range(len(disks))]
    for d, r in zip(disks, raws):
        subprocess.run(["qemu-img", "convert", "-O", "raw", d, r], check=True, capture_output=True)
    before = spike().hash_all(raws)
    stick = overlay(f"{w}/q37-prep-stick.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q37-prep", [usb("stick", stick)] + [bkos(i, r, "raw") for i, r in enumerate(raws)])
    m = None
    try:
        if res.check(case, vm.wait_ssh(), f"{g}: the preparing boot answers over SSH"):
            vm.inject()
            r = vm.root(Q37_FIND, 1800)
            save_out(a, case, f"{g}: finding a file's sector", r.stdout + r.stderr)
            m = re.search(r"^Q37 disk=BKOS1D(\d+) sector=(\d+) file=(/\S+)$", r.stdout, re.M)
    finally:
        vm.stop()
    if not res.check(case, m is not None, f"{g}: a file's data sector found ({m.group(0) if m else 'none'})"):
        return
    n, sector, path = int(m.group(1)), int(m.group(2)), m.group(3)
    conf = f"{w}/q37-blkdebug.conf"
    with open(conf, "w") as f:
        f.write(f'[inject-error]\nevent = "read_aio"\nerrno = "5"\nsector = "{sector}"\nonce = "off"\n')
    devs = []
    for i, r in enumerate(raws):
        if i == n:
            devs.append(["-drive", f"if=none,id=d{i},driver=raw,file.driver=blkdebug,file.config={conf},"
                                   f"file.image.driver=file,file.image.filename={r}",
                         "-device", f"nvme,drive=d{i},serial=BKOS1D{i}"])
        else:
            devs.append(bkos(i, r, "raw"))
    stick = overlay(f"{w}/q37-stick.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q37", [usb("stick", stick)] + devs)
    try:
        if not res.check(case, vm.wait_ssh(), f"{g}: the stick boots and answers over SSH"):
            return
        vm.inject()
        # No sha256 in the stick: a whole-disk read meets the error too.
        state = closed_state(vm)
        rc, out = feed_tool(vm, case, g, "--password-file /run/sbk-pw", "printf 'YES\\n'")
        expect_checks(res, case, g, rc, out, "PARTIAL", None, [])
        res.check(case, f"  {path}: I/O error (os error 5)\n" in out, f"{g}: the result lists {path}, and why")
        closed_checks(vm, res, case, g, state)
        facts = get_facts(vm, case, g, absent=path)
        facts_checks(res, case, g, facts, "PARTIAL")
        res.check(case, path in (facts.get("unreadable") or ""), f"{g}: unreadable.txt on partition 4 lists {path}")
        res.check(case, facts.get("absent") is True, f"{g}: {path} isn't in the snapshot")
        # S5: the restore marks it PARTIAL, in its list and on its confirm screen (a dry run).
        rc, rout = vm.restore_tool(case, "--password-file /run/sbk-pw --dry-run")
        res.check(case, rc == 0 and re.search(r"^The newest backup: .*PARTIAL: \d+ path\(s\) not backed up whole", rout, re.M) is not None
                  and "This backup is PARTIAL:" in rout and "Dry run: nothing was written." in rout,
                  f"{g}: a restore's dry run marks the backup PARTIAL (the newest backup's line, the confirm screen), exit {rc}")
        save_repo(vm, g)
    finally:
        vm.stop()
    after = spike().hash_all(raws)
    res.check(case, after == before, f"{g}: the raw copies hash the same on the host before and after")


DIRTY_XFS = r"""vgchange -ay --devicesfile "" >/dev/null 2>&1
lv=$(lsblk -lnpo NAME,FSTYPE,TYPE | awk '$2 == "xfs" && $3 == "lvm" { print $1; exit }')
[ -n "$lv" ] || { echo "no XFS LV"; lsblk -f; exit 1; }
mkdir -p /mnt/q38 && mount -t xfs "$lv" /mnt/q38 || exit 1
dd if=/dev/urandom of=/mnt/q38/bko-q38-dirty bs=64K count=16 conv=fsync status=none && echo "dirty $lv"
"""
BTRFS_LOGTREE = r"""d=
for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do
    d=$(lsblk -lnpo NAME,FSTYPE /dev/$n | awk '$2 == "btrfs" { print $1; exit }'); [ -z "$d" ] || break
done
[ -n "$d" ] || { echo "no btrfs"; lsblk -f; exit 1; }
mkdir -p /mnt/q38 && mount -o commit=300 "$d" /mnt/q38 || exit 1
sync
dd if=/dev/urandom of=/mnt/q38/bko-q38-logtree bs=64K count=4 conv=fsync status=none
# No blockdev --flushbufs here: on a mounted btrfs it syncs the filesystem, a commit
# that drops the log tree (log_root 0).  btrfs writes its superblock through the
# device's page cache, so dump-super's plain read sees the log tree.
lr=$(btrfs inspect-internal dump-super "$d" | awk '$1 == "log_root" { print $2 }')
echo "log_root ${lr:-?}"
# Where its superblock is, for logtree_landed's read on the host (VM.cut keeps the write).
echo "sb $(lsblk -dnro SERIAL /dev/$n) $(cat /sys/class/block/${d#/dev/}/start)"
[ "${lr:-0}" != 0 ] && echo "logtree $d"
"""
# A file in the root filesystem's own /run (under the tmpfs a running system mounts
# there): ubuntu26-raid's root LV mounted read-write on a stick, a file written ($MORE: and
# more), unmounted cleanly.  Since E2 the ESP copies are mounted on the stick and backed up
# as /run/bko-esp/PARTUUID, nothing over the root's /run: backed up, the file with it.  With
# MORE making the root's own /run/bko-esp (the copies would mix with it), source open leaves
# the copies to coverage: refused, nothing written (E2's fallback; a root with no /run the
# same, holt's esp_copies_without_run_or_beside_the_roots_own_bko_esp).
ROOT_RUN_FILE = r"""mdadm --assemble --scan >/dev/null 2>&1
vgchange -ay --devicesfile "" >/dev/null 2>&1
r=
mkdir -p /mnt/q38
for lv in $(lsblk -lnpo NAME,FSTYPE,TYPE | awk '$2 == "ext4" && $3 == "lvm" { print $1 }'); do
    mount -t ext4 "$lv" /mnt/q38 || continue
    if [ -f /mnt/q38/etc/fstab ] && [ -d /mnt/q38/run ]; then r=$lv; break; fi
    umount /mnt/q38
done
[ -n "$r" ] || { echo "no root LV"; lsblk -f; exit 1; }
echo bko-q38 >/mnt/q38/run/bko-q38-onrun $MORE && sync && umount /mnt/q38 || exit 1
vgchange -an --devicesfile "" >/dev/null 2>&1; mdadm --stop --scan >/dev/null 2>&1
echo "onrun $r"
"""
ROOT_RUN_ESP = "&& mkdir /mnt/q38/run/bko-esp && echo bko-q38 >/mnt/q38/run/bko-esp/bko-q38-own"
# D5: every keyslot bound to a TPM2 token (systemd-cryptenroll's kind), the passphrase
# keyslots too: no keyslot a passphrase may open, by the opener's rule.  The token is a
# stand-in (no TPM sealed it); imported with the external token plugins off, so that
# nothing validates it.
TPM_ONLY = r"""n=0
for k in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do
    for d in $(lsblk -lnpo NAME,FSTYPE /dev/$k | awk '$2 == "crypto_LUKS" { print $1 }'); do
        ks=$(cryptsetup luksDump --dump-json-metadata "$d" | python3 -c 'import json, sys; print(json.dumps(sorted(json.load(sys.stdin)["keyslots"])))') || exit 1
        printf '{"type":"systemd-tpm2","keyslots":%s,"tpm2-blob":"","tpm2-pcrs":[7],"tpm2-pcr-bank":"sha256","tpm2-primary-alg":"ecc","tpm2-pin":false}' "$ks" |
            cryptsetup token import --disable-external-tokens "$d" && n=$((n + 1)) && echo "token on $d for keyslots $ks"
    done
done
sync
[ $n -gt 0 ] && echo "tpm-only $n"
"""


def q38(a: argparse.Namespace, res: Results) -> None:
    """Q38: refusals, each with the disks and the stick unchanged (D3, D5, D8): a dirty XFS
    log (rocky10-lvm, its root mounted read-write on a stick and QEMU killed); a btrfs log
    tree (fedora44, the same after an fsync); every keyslot TPM-bound (LUKS_GUEST_DIR); three
    wrong passphrases (LUKS_GUEST_DIR); an md RAID5 that won't start without --force
    (rocky10-raid5, disks 0 and 1 left out); a filesystem nothing mounts (LUKS_GUEST_DIR with
    an ext4 disk beside it); ESP copies with nowhere to go, the root having its own
    /run/bko-esp (ubuntu26-raid, E2's fallback).  And a PASS: a file in the root's own /run
    (ubuntu26-raid), in the snapshot with the ESP copies (E2: nothing over the root's /run)."""
    case, w = "Q38", a.work
    luks = os.path.abspath(a.luks_dir)
    lg = os.path.basename(luks.rstrip("/"))
    stack_run(a, res, case, "rocky10-lvm", label="rocky10-lvm-dirtylog", expect="REFUSED",
              refusal=r"wasn't shut down properly \(its journal or log needs replaying\)",
              prep=lambda b: prep_boot(a, res, case, "rocky10-lvm-dirtylog", b, DIRTY_XFS, "dirty", cut=True))
    stack_run(a, res, case, "fedora44", label="fedora44-logtree", expect="REFUSED",
              refusal=r"wasn't shut down properly \(its journal or log needs replaying\)",
              prep=lambda b: prep_boot(a, res, case, "fedora44-logtree", b, BTRFS_LOGTREE, "logtree", cut=True,
                                       landed=logtree_landed))
    stack_run(a, res, case, lg, gdir=luks, label=f"{lg}-tpmonly", expect="REFUSED",
              refusal=r"opens only with this machine's own key",
              prep=lambda b: prep_boot(a, res, case, f"{lg}-tpmonly", b, TPM_ONLY, "tpm-only", cut=False))
    # Three wrong passphrases, typed from files in the stick's RAM (the leak check looks
    # for them too); the guest's own passphrase isn't on the stick.
    wrong = [(f"wrong-{i}", f"not the passphrase {i} {os.getpid()}".encode()) for i in (1, 2, 3)]
    stack_run(a, res, case, lg, gdir=luks, label=f"{lg}-wrong3", keys="none", secrets=wrong, expect="REFUSED",
              feed="{ " + " ".join(f"cat /run/sbk-keys/{k}; echo;" for k, _ in wrong) + " echo YES; }",
              refusal=r"three passphrases were typed for /dev/\S+, and none of them opens it")
    stack_run(a, res, case, "rocky10-raid5", drop=(0, 1), expect="REFUSED", refusal=r"won't start without forcing it")
    # An ext4 that nothing mounts: a GPT disk of its own, serial BKOS1D9.
    ext = f"{w}/q38-uncovered.raw"
    with open(ext, "wb") as f:  # a fresh sparse file (os.truncate alone never creates one)
        f.truncate(256 << 20)
    subprocess.run([SGDISK, "-n", "1:2048:0", "-t", "1:8300", ext], check=True, capture_output=True)
    subprocess.run([shutil.which("mkfs.ext4") or "/sbin/mkfs.ext4", "-q", "-F", "-L", "bko-q38", "-E",
                    "offset=1048576", ext, "200M"], check=True, capture_output=True)
    ext_before = spike().sha256(ext)
    stack_run(a, res, case, lg, gdir=luks, label=f"{lg}-uncovered", expect="REFUSED",
              refusal=r"the installed system doesn't mount /dev/.*?, so it wouldn't be backed up; "
                      r"bko-stick-backup backs up only what the installed system mounts",
              extra=[bkos(9, ext, "raw")])
    res.check(case, spike().sha256(ext) == ext_before, f"{lg}-uncovered: the ext4 disk hashes the same on the host")
    JANITOR.done((case,), "q38-*.raw")
    # E2's fallback: the root's own /run/bko-esp, so the ESP copies (vfat) have nowhere to go.
    # The refusal lists each of them (three here: one ESP is /boot/efi), and nothing else.
    stack_run(a, res, case, "ubuntu26-raid", label="ubuntu26-raid-ownesp", expect="REFUSED",
              refusal=r"the installed system doesn't mount /dev/\S+ \(vfat\)(?:, /dev/\S+ \(vfat\))*, so it wouldn't be backed up; "
                      r"bko-stick-backup backs up only what the installed system mounts",
              prep=lambda b: prep_boot(a, res, case, "ubuntu26-raid-ownesp", b,
                                       ROOT_RUN_FILE.replace("$MORE", ROOT_RUN_ESP), "onrun", cut=False))
    # E2: a file in the root's own /run is backed up, the ESP copies beside it.
    facts, out = stack_run(a, res, case, "ubuntu26-raid", label="ubuntu26-raid-onrun", want_extra=("esp_copy",),
                           absent="/run/bko-q38-onrun",
                           prep=lambda b: prep_boot(a, res, case, "ubuntu26-raid-onrun", b,
                                                    ROOT_RUN_FILE.replace("$MORE", ""), "onrun", cut=False))
    if out:
        res.check(case, facts.get("absent") is False, "ubuntu26-raid-onrun: the root's /run/bko-q38-onrun is in the snapshot")
        res.check(case, re.search(r"^  /dev/\S+ at /run/bko-esp/", out, re.M)
                  is not None, "ubuntu26-raid-onrun: the ESP copies backed up at /run/bko-esp")


def q39(a: argparse.Namespace, res: Results) -> None:
    """Q39: the passphrase typed on the serial console: LUKS_GUEST_DIR's disks, the stick
    booted from its rescue entry (serial), this checkout's scripts put in, menu item 5: the
    passphrase asked first (no keyboard note on ttyS0), then the password twice and YES,
    PASS; then a --dry-run on tty3 (a VT): the keyboard note is the line right before the
    passphrase prompt; stopped there, it leaves nothing open."""
    case, w = "Q39", a.work
    gdir = os.path.abspath(a.luks_dir)
    g = os.path.basename(gdir.rstrip("/"))
    t = typed_secret(gdir)
    if not res.check(case, t is not None, f"{g}: a passphrase file in {gdir}"):
        return
    run = {i: overlay(f"{w}/q39-d{i}.qcow2", d) for i, d in enumerate(spike().guest_disks(gdir, g))}
    base = overlay(f"{w}/q39-base.qcow2", f"{w}/stick-base.qcow2")
    set_entry(a, base, ENTRY_RESCUE_SERIAL)
    stick = overlay(f"{w}/q39-stick.qcow2", base)
    vm = VM(a, case, [usb("stick", stick)] + [bkos(i, p) for i, p in run.items()], serial=True)
    try:
        i, _ = vm.expect(MENU, r"New password: |" + OLD_PW + r"|Passphrase for ", timeout=900)
        if not res.check(case, i == 0, "the rescue entry shows the menu and starts no run"):
            return
        if not res.check(case, vm.wait_ssh(), "the stick answers over SSH"):
            return
        vm.inject()
        state = closed_state(vm)
        mark = vm.seen
        vm.type("5\n")
        i, _ = vm.expect(r"Passphrase for /dev/\S+: ", r"New password: ", FAIL_SCREEN, timeout=1800)
        if not res.check(case, i == 0, "item 5 asks for the LUKS volume's passphrase first, on ttyS0"):
            save_out(a, case, "the serial console", vm.since(mark))
            return
        res.check(case, KEYBOARD not in vm.since(mark), "no keyboard note on ttyS0")
        vm.type(t[1] + "\n")
        type_password(vm, twice=True)
        to_yes(vm, timeout=1800)
        vm.type("YES\n")
        i, _ = vm.expect(PASS_SCREEN, FAIL_SCREEN, MENU, timeout=7200)
        out = vm.since(mark)
        save_out(a, case, "the serial console, item 5 to the result screen", out)
        res.check(case, i == 0 and "RESULT: PASS" in out and DONE in out, "PASS, the result screen")
        res.check(case, t[1] not in out, "the passphrase isn't echoed or printed")
        closed_checks(vm, res, case, g, state)
        facts_checks(res, case, g, get_facts(vm, case, g), "PASS")
        r = vm.root(VT_DRY, 900)
        screen = r.stdout
        k, p = screen.find(KEYBOARD), screen.find("Passphrase for ")
        res.check(case, 0 <= k < p and not screen[k + len(KEYBOARD):p].strip(),
                  "on tty3 (a VT) the keyboard note is the line right before the passphrase prompt")
        closed_checks(vm, res, case, f"{g} (the --dry-run stopped at its prompt)", state)
    finally:
        vm.stop()
    for i, p in run.items():
        n = own_data(p)
        res.check(case, n == 0, f"{g}: disk {i}'s overlay holds no writes ({n} bytes)")


# ---- Stacked restores (docs/design/stick-stacks.md, S5/S6) -------------------------
# A stacks guest backed up (stack_run: boot A), restored by bko-stick-restore onto blank
# disks of the same serials and sizes in a stick booted as the guest is (OVMF or SeaBIOS,
# by its vm-run-options: boot B), the restored disks booted with their passphrase typed
# on the serial console by testvm/console-boot.py (boot C), and the restored system's
# files compared with the source's (bs1-manifest, BackShot1's: boot D).

ROUNDTRIP = ("ubuntu26-luks", "alpine324-luks", "rocky10-lvm", "alpine324-lvm", "fedora44", "leap16", "ubuntu26-raid",
             "rocky10-raid5", "debian13-stack", "ubuntu26-zfs", "ubuntu26-zfsmirror", "void-zbm-enc", "solus49",
             GPTAUTO_GUEST)
CONSOLE_BOOT = os.path.join(REPO, "testvm", "console-boot.py")
BS1_MANIFEST = os.path.join(HERE, "backshot1", "bs1-manifest")
OSTREE_PATHS = os.path.join(REPO, "testvm", "ostree_paths.py")
# The installed system opened read-only (bko-holt source open, every passphrase file of the
# stick's /run/sbk-keys offered), its manifest written to /run/bs1m/OUT.tsv, closed again.
MANIFEST = r"""set -u
disks=; for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do disks="$disks --disk /dev/$n"; done
keys=; for k in /run/sbk-keys/*; do [ -f "$k" ] && keys="$keys --key-file ${k##*/}=$k"; done
bko-holt source open $disks $keys --altroot /mnt/bko-src --json >/run/bs1m/open.json; rc=$?
echo "open=$rc"
if [ $rc -eq 0 ]; then
    python3 /run/bs1m/bs1-manifest /mnt/bko-src /run/bs1m/OUT.tsv >/run/bs1m/OUT.log 2>&1; echo "manifest=$?"
    tail -n 3 /run/bs1m/OUT.log
else
    head -c 3000 /run/bs1m/open.json
fi
bko-holt source close --json >/run/bs1m/close.json; echo "close=$?"
"""
# The root directory's own metadata (stick-backup.md, B1) of the installed system on the
# BKOS disks, opened read-only as MANIFEST opens it (no atime moves), by the stick's
# bko-store (this checkout's: inject), to /run/bs1m/OUT.json.
ROOTMETA = r"""set -u
mkdir -p -m 700 /run/bs1m
disks=; for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do disks="$disks --disk /dev/$n"; done
keys=; for k in /run/sbk-keys/*; do [ -f "$k" ] && keys="$keys --key-file ${k##*/}=$k"; done
bko-holt source open $disks $keys --altroot /mnt/bko-src --json >/run/bs1m/open.json; rc=$?
echo "open=$rc"
if [ $rc -eq 0 ]; then
    /usr/local/bin/bko-store root-meta /mnt/bko-src >/run/bs1m/OUT.json 2>/run/bs1m/OUT.err; echo "rootmeta=$?"
    head -c 2000 /run/bs1m/OUT.err
else
    head -c 3000 /run/bs1m/open.json
fi
bko-holt source close --json >/run/bs1m/close.json; echo "close=$?"
"""
# The ESPs on the BKOS disks, a line each: "esp SERIAL UUID".  -r alone: it is a list
# already, and lsblk refuses -l with it ("mutually exclusive"), which read no ESP at all.
ESP_LINES = (r"""for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1"="$2}'); do """
             r"""lsblk -nro FSTYPE,UUID "/dev/${n%%=*}" | awk -v s="${n#*=}" '$1 == "vfat" {print "esp", s, $2}'; done""")
# Those, and the installed system's fstab (its hash, what it mounts at /boot/efi), opened
# read-only as ROOTMETA opens it.
ESPS = r"""set -u
mkdir -p -m 700 /run/bs1m
disks=; for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do disks="$disks --disk /dev/$n"; done
keys=; for k in /run/sbk-keys/*; do [ -f "$k" ] && keys="$keys --key-file ${k##*/}=$k"; done
bko-holt source open $disks $keys --altroot /mnt/bko-src --json >/run/bs1m/open.json; rc=$?
echo "open=$rc"
if [ $rc -eq 0 ]; then
    echo "fstab $(sha256sum </mnt/bko-src/etc/fstab | cut -d' ' -f1)"
    awk '$1 !~ /^#/ && $2 == "/boot/efi" {print "spec", $1}' /mnt/bko-src/etc/fstab
else
    head -c 3000 /run/bs1m/open.json
fi
bko-holt source close --json >/run/bs1m/close.json; echo "close=$?"
""" + ESP_LINES + "\n"
# The same of the booted guest, and the disk and UUID /boot/efi is mounted from.
BOOTED_ESPS = ("; echo \"fstab $(sha256sum </etc/fstab | cut -d' ' -f1)\"; " + ESP_LINES
               + "; d=$(findmnt -no SOURCE /boot/efi) && echo \"bootefi $(lsblk -dno SERIAL \"/dev/$(lsblk -dno PKNAME \"$d\")\") "
               "$(lsblk -dno UUID \"$d\")\"; true")
# What fsmeta.py compares for a directory, of / (its "." entry): all of it, the atime too
# (load's boot stage puts the restore's back; the restored disks are read before they boot).
ROOT_FIELDS = ("mode", "uid", "gid", "atime_ns", "mtime_ns", "xattrs", "flags", "projid")
# What of a root rustic-bko's restore of a whole snapshot leaves (no node for it): a
# record without the check here would pass with 0775 and the restore's time.


def root_record(vm: VM, res: Results, case: str, who: str, dest: str) -> dict | None:
    """The installed system's / on the BKOS disks: its own metadata (bko-store root-meta,
    as the backup keeps it) to DEST on the host, everything closed again."""
    stem = os.path.basename(dest).removesuffix(".json")
    r = vm.root(ROOTMETA.replace("OUT", stem), 600)
    save_out(vm.a, case, f"{who}: the root's own metadata {stem}.json", r.stdout + r.stderr)
    ok = all(f"{s}=0" in r.stdout for s in ("open", "rootmeta", "close"))
    if not res.check(case, ok, f"{who}: / opened read-only, its own metadata read ({stem}.json), closed again"):
        return None
    if not res.check(case, fetch(vm, f"/run/bs1m/{stem}.json", dest), f"{who}: {stem}.json fetched"):
        return None
    with open(dest) as f:
        return json.load(f)


def esp_facts(text: str) -> dict:
    """ESPS' and BOOTED_ESPS' lines: {"fstab": its hash, "spec": /boot/efi's, "bootefi":
    [SERIAL, UUID], "esps": {SERIAL: UUID}}, only what TEXT has."""
    out: dict = {"esps": {}}
    for w in (ln.split() for ln in text.splitlines()):
        if len(w) == 2 and w[0] in ("fstab", "spec"):
            out.setdefault(w[0], w[1])
        elif len(w) == 3 and w[0] == "esp":
            out["esps"][w[1]] = w[2]
        elif len(w) == 3 and w[0] == "bootefi":
            out["bootefi"] = w[1:]
    return out


def esp_record(vm: VM, res: Results, case: str, who: str) -> dict:
    """The BKOS disks' ESPs and the installed system's fstab (ESPS), everything closed again."""
    r = vm.root(ESPS, 600)
    save_out(vm.a, case, f"{who}: the ESPs and fstab", r.stdout + r.stderr)
    got = esp_facts(r.stdout)
    res.check(case, "open=0" in r.stdout and "close=0" in r.stdout and "fstab" in got and bool(got["esps"]),
              f"{who}: its ESPs' UUIDs and its fstab read ({len(got['esps'])} ESPs)")
    return got


def esp_problems(src: dict, got: dict, stand_in: bool) -> list[str]:
    """What differs in GOT, a degraded build's ESPs and fstab, from what it must have: SRC's,
    but with STAND_IN the first disk's ESP, and only it, has the UUID fstab names for
    /boot/efi (A1), and a booted guest's /boot/efi is mounted from it."""
    want = dict(src.get("esps") or {})
    first = min(want, default="")
    uuid = re.sub(r"^(UUID=|/dev/disk/by-uuid/)", "", src.get("spec", "")).strip('"')
    out = [] if want and got["esps"] else ["no ESP read" + ("" if want else " from the source")]
    if uuid in want.values():
        out.append(f"the source has an ESP with fstab's UUID {uuid} (its disk isn't left out)")
    if stand_in and want:
        want[first] = uuid
    if not src.get("fstab") or got.get("fstab") != src["fstab"]:
        out.append(f"/etc/fstab's hash is {got.get('fstab')}, the source's {src.get('fstab')}")
    out += [f"{s}'s ESP has the UUID {got['esps'].get(s)}, not {want.get(s)}"
            for s in sorted(set(want) | set(got["esps"])) if got["esps"].get(s) != want.get(s)]
    if stand_in and "bootefi" in got and got["bootefi"] != [first, uuid]:
        out.append(f"/boot/efi is mounted from {' '.join(got['bootefi'])}, not {first} {uuid}")
    return out


# The NVRAM entries for the ESP with the vfat UUID @ESPUUID@ on a BKOS disk (A1's stand-in;
# the user, 2026-12-16), read in the stick after the restore: "partuuid P", "order
# BootOrder", and efibootmgr -v's lines that name P, each as "entry ...".
NVRAM_ENTRY = r"""u=@ESPUUID@ p=
for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do
    [ -n "$p" ] || p=$(lsblk -nro FSTYPE,UUID,PARTUUID "/dev/$n" | awk -v u="$u" '$1 == "vfat" && $2 == u {print $3; exit}')
done
echo "partuuid $p"
efibootmgr | sed -n 's/^BootOrder: */order /p'
[ -z "$p" ] || efibootmgr -v | grep -i -- "$p" | sed 's/^/entry /'
"""


def nvram_entry_problems(text: str) -> list[str]:
    """What is wrong with NVRAM_ENTRY's TEXT: the ESP's partition found, a boot entry naming
    it and a loader (.efi), the first of BootOrder among them."""
    pu = re.search(r"^partuuid (\S+)$", text, re.M)
    if not pu:
        return ["no vfat with fstab's UUID on the restored disks"]
    entries = re.findall(r"^entry Boot([0-9A-Fa-f]{4})\*? (.*)$", text, re.M)
    if not entries:
        return [f"no NVRAM boot entry names its partition {pu.group(1)}"]
    out = [f"Boot{n} names no loader: {rest}" for n, rest in entries if not re.search(r"\.efi\b", rest, re.I)]
    order = re.search(r"^order (\S+)$", text, re.M)
    first = order.group(1).split(",")[0].upper() if order else ""
    if first not in [n.upper() for n, _ in entries]:
        out.append(f"BootOrder ({order.group(1) if order else 'none'}) doesn't start with its entry "
                   f"({', '.join('Boot' + n for n, _ in entries)})")
    return out


def keep_manifests(*paths: str) -> None:
    """A gzip copy of each manifest beside it, PATH.gz: JANITOR's patterns take the .tsv
    files with the case's disks, and a failed compare can't be looked into without them."""
    for p in paths:
        with open(p, "rb") as f, gzip.open(p + ".gz", "wb") as g:
            shutil.copyfileobj(f, g)


def root_differences(before: dict, after: dict) -> list[str]:
    """ROOT_FIELDS of / that differ between the source's record and the restored one's."""
    out = []
    for k in ROOT_FIELDS:
        b, a = before.get(k), after.get(k)
        if k == "xattrs":
            b = {x["name"]: x["hex"] for x in b or []}
            a = {x["name"]: x["hex"] for x in a or []}
            for n in sorted(set(a) | set(b)):
                if a.get(n) != b.get(n):
                    out.append(f"xattr {n}: {a.get(n, 'none')}, the source's {b.get(n, 'none')}")
            continue
        if k == "flags":
            b, a = b or 0, a or 0
        if b != a:
            out.append(f"mode: {a:04o}, the source's {b:04o}" if k == "mode" and isinstance(a, int) and isinstance(b, int)
                       else f"{k}: {a}, the source's {b}")
    return out


# What the restored guest says about itself (boot C).
BOOTED = ("findmnt -no SOURCE /; cat /proc/mdstat 2>/dev/null; zpool status 2>/dev/null; "
          "lsblk -o NAME,TYPE,FSTYPE,MOUNTPOINT 2>/dev/null; systemctl is-system-running 2>/dev/null; true")
# Appended to it for UNITS: the units that failed, once the boot has settled (a minute at
# most), a line each, then UNITS_LISTED (so an empty list isn't a systemctl that didn't run).
UNITS_LISTED = "failed units listed"
FAILED_UNITS = ("; timeout 60 systemctl is-system-running --wait >/dev/null 2>&1; "
                "f=$(systemctl list-units --failed --plain --no-legend --no-pager) && "
                f"{{ [ -z \"$f\" ] || echo \"$f\" | sed 's/^/failed unit: /'; echo '{UNITS_LISTED}'; }}; true")


EMERGENCY = "You are in emergency mode"


def stopped_problems(text: str, spec: str) -> list[str]:
    """What is wrong with TEXT, the console of a boot that must end in emergency mode for
    want of /boot/efi alone (SPEC, its fstab line's): not in emergency mode, /boot/efi's mount
    and device not among what failed, or another mount among it."""
    # systemd's status lines: coloured, with a unit's "-" as \\x2d, the middle of a long one cut.
    text = re.sub(r"\x1b\[[0-9;]*m", "", text).replace("\\x2d", "-")
    uuid = re.sub(r"^(UUID=|/dev/disk/by-uuid/)", "", spec).strip('"')
    ours = re.compile(r"/boot/efi(?![\w/-])|\bboot-efi\.mount" + (f"|{re.escape(uuid)}" if uuid else ""))
    failed = [m.group(0).strip() for m in
              re.finditer(r"(Timed out waiting for device|Dependency failed for|Failed to mount) [^\r\n]*", text)]
    out = [] if EMERGENCY in text else ["no emergency mode"]
    if not any(ours.search(x) for x in failed):
        out.append("/boot/efi isn't among what failed")
    out += [f"another mount failed: {x}" for x in failed if not ours.search(x)
            and (x.startswith("Failed to mount") or re.search(r"\.mount\b| for /| - /(?!dev/)", x))]
    return out


# Test only, once every check of the restore is done: nofail on /boot/efi's line in the fstab
# of the restored system (an ext4 root, on md, LUKS and LVM as they come), from the stick.
ADD_NOFAIL = r"""set -u
kf=; for f in /run/sbk-keys/console-passphrase /run/sbk-keys/luks-passphrase; do [ -s "$f" ] && { kf=$f; break; }; done
disks=$(lsblk -dnpro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}')
of() { lsblk -lnpo NAME,FSTYPE $disks | awk -v t="$1" '$2 == t {print $1}' | sort -u; }
mdadm --assemble --scan --run --config=partitions
for m in /sys/block/md*; do [ "$(cat "$m/md/array_state" 2>/dev/null)" != inactive ] || mdadm --run "/dev/${m##*/}"; done
udevadm settle; n=0
for d in $(of crypto_LUKS); do n=$((n + 1)); cryptsetup open --key-file "$kf" "$d" "q41nofail$n"; done
udevadm settle; vgs=$(vgs --noheadings -o vg_name); vgchange -ay $vgs; udevadm settle
mkdir -p /mnt/q41nofail
for d in $(of ext4); do
    mount -t ext4 "$d" /mnt/q41nofail || continue
    f=/mnt/q41nofail/etc/fstab
    if [ -f $f ]; then
        # -i.q41 and its rm, not a bare -i: the form GNU and BSD sed both read (its test runs it on a Mac too).
        sed -i.q41 -E 's#^([^\#[:space:]]+[[:space:]]+/boot/efi[[:space:]]+[^[:space:]]+[[:space:]]+)([^[:space:]]+)#\1\2,nofail#' $f && rm -f $f.q41
        awk '$2 == "/boot/efi" && $4 ~ /,nofail$/ {print "nofail: " $0}' $f
    fi
    umount /mnt/q41nofail
done
vgchange -an $vgs
while [ $n -gt 0 ]; do cryptsetup close "q41nofail$n"; n=$((n - 1)); done
mdadm --stop --scan; sync
"""


def wait_console(vm: VM, path: str, word: str, timeout: int) -> str:
    """The console log PATH once it has WORD, or after TIMEOUT s or the guest's end."""
    end = time.time() + timeout
    while True:
        try:
            with open(path, errors="replace") as f:
                text = f.read()
        except OSError:
            text = ""
        if word in text or time.time() > end or vm.proc.poll() is not None:
            return text
        time.sleep(2)


def guest_uefi(gdir: str) -> bool:
    """Whether the guest boots with OVMF (vm-run-options' --uefi); else SeaBIOS."""
    opts = os.path.join(gdir, "vm-run-options")
    return os.path.exists(opts) and "--uefi" in shlex.split(open(opts).read())


def vmrun_nic_addr(gdir: str) -> int:
    """The PCI slot vm-run gives the guest's network card (vm-run's -nic, made with the
    machine, before any -device): 2 on q35 (--uefi or --q35: 1 is the VGA), 3 on vm-run's PC
    machine (1 is the PIIX3, 2 the VGA).  A guest installed under vm-run may name its
    interface in its network config: leap16's only NetworkManager profile has
    interface-name=enp0s2, so boot C's card at 00:04 (after qemu-xhci and the NVMe disks)
    stayed disconnected and SSH timed out (HN5, Q2-H3, 2026-12-10).  On q35 here, slot N
    names the interface enp0sN too.  (vm-run-options' --qemu-options devices come before
    vm-run's own; no ROUNDTRIP guest has any.)"""
    opts = os.path.join(gdir, "vm-run-options")
    words = shlex.split(open(opts).read()) if os.path.exists(opts) else []
    return 2 if "--uefi" in words or "--q35" in words else 3


def restored_memory(uefi: bool) -> int:
    """The RAM (MiB) of boot C, the restored disks booted from NVMe: SeaBIOS 1.17 can't read
    an NVMe boot disk in a 6 GiB q35 VM ("Boot failed: could not read the boot disk"; HN1,
    2026-12-10), at 2 or 3 GiB it can.  A non-UEFI guest gets vm-run's 2048, what the guests
    run with anyway; OVMF keeps 6144."""
    return 6144 if uefi else 2048


def guest_disk_bus(gdir: str) -> str:
    """The bus the guest's disks are on: vm-run-options' --disk-bus, else vm-run's default
    (virtio: virtio-blk)."""
    opts = os.path.join(gdir, "vm-run-options")
    words = shlex.split(open(opts).read()) if os.path.exists(opts) else []
    return next((words[i + 1] for i, w in enumerate(words) if w == "--disk-bus" and i + 1 < len(words)), "virtio")


# Guests boot C boots on their own bus, not on NVMe, as the stick sees the disks: none.  The
# Alpine guests were (HN2, 2026-12-10: their mkinitfs features name no nvme, so on NVMe their
# initramfs found no root) until load adds that feature when a disk restored onto is NVMe
# (holt/src/load/mkinitfs.rs; the user's decision, 2026-12-14): Q40 tests it.
OWN_BUS_BOOT_PREFIXES: tuple[str, ...] = ()


def boot_c_bus(gdir: str, g: str) -> str:
    """The bus boot C attaches G's restored disks on (OWN_BUS_BOOT_PREFIXES)."""
    return guest_disk_bus(gdir) if g.startswith(OWN_BUS_BOOT_PREFIXES) else "nvme"


def bkos_boot(i: int, path: str, bus: str = "nvme", rank: int | None = None) -> list[str]:
    """bkos(I, PATH) on BUS (nvme or virtio: virtio-blk, the same serial), booted from in
    index order (SeaBIOS takes the first; OVMF its entries), or RANK's place in it."""
    d = bkos(i, path)
    if bus == "virtio":
        d[-1] = f"virtio-blk-pci,drive=d{i},serial=BKOS1D{i}"
    elif bus != "nvme":
        raise SystemExit(f"stick-backup-qemu: boot C can't attach disks on bus {bus!r} (nvme or virtio)")
    d[-1] += f",bootindex={2 + (i if rank is None else rank)}"
    return d


def mbr_boot_code(path: str, dest: str) -> bytes:
    """The first 440 bytes (the MBR's boot code) of qcow2 disk PATH, through DEST."""
    qimg("dd", "-f", "qcow2", "-O", "raw", "bs=512", "count=1", f"if={path}", f"of={dest}")
    with open(dest, "rb") as f:
        code = f.read(440)
    os.unlink(dest)
    return code


def fetch(vm: VM, remote: str, dest: str) -> bool:
    """The stick's REMOTE (as root) to DEST on the host, through ssh's stdout (never logged)."""
    with open(dest, "wb") as f:
        r = subprocess.run(["timeout", "600", "ssh", *SSH_OPTS, "-i", vm.a.key, "-p", str(vm.port), "backotter@127.0.0.1",
                            f"sudo cat {remote}"], stdout=f, stderr=subprocess.PIPE)
    return r.returncode == 0 and os.path.getsize(dest) > 0


def manifest(vm: VM, res: Results, case: str, who: str, dest: str) -> bool:
    """The installed system on the BKOS disks opened read-only and its bs1-manifest written
    to DEST on the host; everything closed again."""
    subprocess.run(["timeout", "60", "scp", *SSH_OPTS, "-i", vm.a.key, "-P", str(vm.port), BS1_MANIFEST, OSTREE_PATHS,
                    "backotter@127.0.0.1:/tmp/"], check=True, capture_output=True)
    vm.root("mkdir -p -m 700 /run/bs1m && install -m 755 /tmp/bs1-manifest /run/bs1m/ && "
            "install -m 644 /tmp/ostree_paths.py /run/bs1m/", check=True)
    stem = os.path.basename(dest).removesuffix(".tsv")
    r = vm.root(MANIFEST.replace("OUT", stem), 3600)
    save_out(vm.a, case, f"{who}: the manifest {stem}.tsv", r.stdout + r.stderr)
    ok = all(f"{s}=0" in r.stdout for s in ("open", "manifest", "close"))
    ok = res.check(case, ok, f"{who}: the installed system opened read-only, its manifest made ({stem}.tsv), closed again")
    return ok and res.check(case, fetch(vm, f"/run/bs1m/{stem}.tsv", dest), f"{who}: {stem}.tsv fetched")


def rt_restore(a: argparse.Namespace, res: Results, case: str, g: str, *, drop: tuple[int, ...] = (),
               onto: tuple[int, ...] | None = None, pre: str = "", want: tuple[str, ...] = (),
               booted=None, before_tsv: str | None = None, before_root: str | None = None,
               both_orders: bool = False, units: bool = False, esps: dict | None = None,
               stand_in: bool = True, stops: bool = False, nvram: bool = False, label: str | None = None,
               stick_case: str | None = None, extra_blank: dict[int, int] | None = None,
               after=None) -> str:
    """Boots B, C and D over the stick stack_run left for (CASE, G, DROP): the restore onto
    blank disks ONTO (indexes of the guest's disks, each of its disk's size and serial;
    default all), a --dry-run first (the blank disks hash the same after it); PRE: the
    answers before ERASE (a disk menu's, DEGRADED); WANT: words the restore must print.
    The restored disks booted, their passphrase typed by console-boot.py; BOOTED(text)
    checks what BOOTED printed there.  BEFORE_TSV: boot A's manifest, compared with the
    restored system's after its first boot.  BEFORE_ROOT: boot A's record of the source's /
    own metadata (root_record), compared field by field (ROOT_FIELDS) with the restored /,
    read in boot B once the restore has passed, before anything boots the restored disks
    (stick-backup.md, B1).  BOTH_ORDERS (a SeaBIOS guest on several disks): every restored
    disk's MBR boot code is GRUB's (read on the host), and boot C runs again with the disks'
    boot order reversed, so the system boots whichever disk is first (Q41 zfsmirror,
    2026-12-11: GRUB went only on the disk the heal added).  UNITS: the booted guest, a
    systemd one, lists its failed units too (FAILED_UNITS).  ESPS: the source's esp_record;
    the restored disks' ESPs and fstab are checked against it (esp_problems, STAND_IN) before
    their first boot, and with STAND_IN in the booted guest too.  STOPS: the guest's fstab
    waits for an ESP that isn't there, so boot C must start the system and end in emergency
    mode for that mount alone (stopped_problems, on the serial console); then, a test-only
    edit, that line gets nofail (ADD_NOFAIL), and the system must boot and answer over SSH.  NVRAM:
    after the restore, B's NVRAM (the OVMF variables C boots on) has a boot entry for the ESP
    with the UUID fstab names for /boot/efi (ESPS' spec), first in BootOrder (A1's stand-in
    ESP; the user, 2026-12-16), read in the stick (NVRAM_ENTRY).  LABEL: stack_run's (the
    backup's files are WORK_DIR/<case>-<label>-*), and STICK_CASE the case whose stack_run
    made the backup, when it isn't CASE (Q43r restores Q43's): the restore's files are named
    after it too, so that its case's patterns free them.  EXTRA_BLANK: {I: BYTES}, more blank
    disks (qcow2, serial BKOS1D<I>, BYTES long) for disks of the backup that aren't the
    guest's (stack_run's EXTRA: Q43's second disk), restored onto with the others and attached
    in boots C and D too.  AFTER(vm, rwho): run in boot B once the restore has passed and its
    own checks are done, before the restored disks first boot (Q43r's LV hashes and dump).
    Returns the restore's output."""
    w = a.work
    gdir = os.path.join(a.vms, g)
    who = stack_who(g, drop, label)
    tag = f"{w}/{(stick_case or case).lower()}-{who}"
    disks = spike().guest_disks(gdir, g)
    onto = tuple(range(len(disks))) if onto is None else onto
    sizes = {i: virtual_size(disks[i]) for i in onto} | dict(sorted((extra_blank or {}).items()))
    rtag = f"{tag}-onto{''.join(map(str, sizes))}"
    rwho = f"{who} onto {','.join(map(str, sizes))}"
    uefi = guest_uefi(gdir)
    # B and C: the card at vm-run's slot (vmrun_nic_addr), in both, so that they keep one PCI
    # layout (the boot entries load makes in B name the disks' PCI paths).
    nic_addr = vmrun_nic_addr(gdir)
    secrets = guest_secrets(gdir)
    typed = typed_secret(gdir)
    blanks = {}
    for i, n in sizes.items():
        blanks[i] = f"{rtag}-r{i}.qcow2"
        qimg("create", "-q", "-f", "qcow2", blanks[i], str(n))
    vars_fd = f"{rtag}-vars.fd"
    shutil.copy(f"{OVMF}/{VARS}", vars_fd)
    ppf = restore_key_args(gdir)
    out = ""
    # B: the restore.
    vm = VM(a, f"{case}-{who}-restore", [usb("stick", overlay(f"{rtag}-stick.qcow2", f"{tag}-stick.qcow2"))]
            + [bkos(i, p) for i, p in blanks.items()], uefi=uefi, vars_file=vars_fd, nic_addr=nic_addr)
    try:
        if not res.check(case, vm.wait_ssh(), f"{rwho}: the stick boots ({'OVMF' if uefi else 'SeaBIOS'}) and answers over SSH"):
            return ""
        vm.inject()
        put_keys(vm, gdir)
        p4 = sha_of(vm.root(P4_SHA, 3600).stdout)
        hb = vm.root(HASHES, 3600).stdout
        rc, dout = vm.restore_tool(case, "--password-file /run/sbk-pw --dry-run" + ppf, pre)
        res.check(case, rc == 0 and "Dry run: nothing was written." in dout, f"{rwho}: the dry run ends, exit {rc}")
        res.check(case, hb.count("BKOS1D") == len(blanks) and vm.root(HASHES, 3600).stdout == hb,
                  f"{rwho}: the dry run writes nothing (the blank disks hash the same, sha256 in the stick)")
        state = closed_state(vm)
        rc, out = vm.restore_tool(case, "--password-file /run/sbk-pw" + ppf, pre + "ERASE\n", 14400)
        m = re.search(COMPARED, out)
        res.check(case, rc == 0 and "RESULT: PASS" in out and m is not None and m.group(2) == "0",
                  f"{rwho}: PASS, D8's compare {m.group(0) if m else '?'}, exit {rc}")
        for x in want:
            res.check(case, x in out, f"{rwho}: it says {x!r}")
        raw = (dout + out).encode(errors="replace")
        leaked = [k for k, s in secrets if len(s) >= 4 and s in raw]
        res.check(case, not leaked, f"{rwho}: no passphrase in what it printed" + (f" (FOUND: {leaked})" if leaked else ""))
        closed_checks(vm, res, case, rwho, state)
        res.check(case, p4 != "" and sha_of(vm.root(P4_SHA, 3600).stdout) == p4,
                  f"{rwho}: partition 4 hashes the same before and after (sha256)")
        save_out(a, case, f"{rwho}: RESULT", vm.root(RESULT_FILE).stdout)
        if rc == 0:
            res.check(case, "root: its own metadata (mode, owner, mtime, extended attributes, flags, project ID) "
                      "is the backup's" in out, f"{rwho}: the restore's own check finds the restored / as the backup kept it")
        if rc == 0 and before_root is not None and os.path.exists(before_root):
            with open(before_root) as f:
                src_root = json.load(f)
            got = root_record(vm, res, case, f"{rwho} restored", f"{rtag}-root-after.json")
            if got is not None:
                diffs = root_differences(src_root, got)
                save_out(a, case, f"{rwho}: / against the source's", "\n".join(diffs) or "the same")
                res.check(case, not diffs, f"{rwho}: the restored / has the source's own metadata exactly "
                          f"({', '.join(ROOT_FIELDS)})" + (f": {'; '.join(diffs)}" if diffs else ""))
        if rc == 0 and esps is not None:
            bad = esp_problems(esps, esp_record(vm, res, case, f"{rwho} restored"), stand_in)
            res.check(case, not bad, f"{rwho}: "
                      + ("the first disk's ESP has the UUID fstab names for /boot/efi, each other ESP its own"
                         if stand_in else "each ESP has its own UUID") + ", fstab is the source's" + (f" (FOUND: {'; '.join(bad)})" if bad else ""))
        if rc == 0 and nvram:
            u = re.sub(r"^(UUID=|/dev/disk/by-uuid/)", "", (esps or {}).get("spec", "")).strip('"')
            r = vm.root(NVRAM_ENTRY.replace("@ESPUUID@", shlex.quote(u)), 120)
            save_out(a, case, f"{rwho}: the boot entry for the stand-in ESP", r.stdout + r.stderr)
            bad = nvram_entry_problems(r.stdout) if re.fullmatch(r"[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}", u) else [
                f"fstab's /boot/efi spec {u!r} isn't a vfat UUID"]
            res.check(case, not bad, f"{rwho}: NVRAM has a boot entry for the ESP with fstab's UUID {u}, its loader, "
                      "first in BootOrder" + (f" (FOUND: {'; '.join(bad)})" if bad else ""))
            res.check(case, "No UEFI boot entry is made" not in out, f"{rwho}: no \"No UEFI boot entry is made\" note")
        if rc == 0 and after is not None:
            after(vm, rwho)
    finally:
        vm.stop()
    if rc != 0:
        return out
    # C: the restored disks booted, the passphrase typed on the serial console; with
    # BOTH_ORDERS again with the boot order reversed (the last disk first).
    key = os.path.join(gdir, "id_ed25519")
    bus = boot_c_bus(gdir, g)
    orders = [list(blanks)]
    if both_orders and not uefi and len(blanks) > 1:
        for i, p in blanks.items():
            code = mbr_boot_code(p, f"{rtag}-mbr{i}.raw")
            res.check(case, any(code) and b"GRUB" in code,
                      f"{rwho}: restored disk {i}'s MBR boot code is GRUB's"
                      + ("" if any(code) else " (FOUND: zeros)"))
        orders.append(list(reversed(blanks)))

    def booted_vm(sfx: str, order: list[int]) -> VM:
        wrap = (["python3", CONSOLE_BOOT, f"{w}/console-{case}-{who}-booted{sfx}-typed.log", os.path.join(gdir, typed[0]), "--"]
                if typed else None)
        return VM(a, f"{case}-{who}-booted{sfx}", [bkos_boot(i, blanks[i], bus, rank) for rank, i in enumerate(order)],
                  uefi=uefi, vars_file=vars_fd, wrap=wrap, memory=restored_memory(uefi), nic_addr=nic_addr)

    if stops:
        vm = booted_vm("", orders[0])
        try:
            text = wait_console(vm, f"{w}/console-{case}-{who}-booted" + ("-typed.log" if typed else ".log"), EMERGENCY, 600)
        finally:
            vm.kill()
            vm.console.close()
        bad = stopped_problems(text, (esps or {}).get("spec", ""))
        if not res.check(case, not bad, f"{rwho}: the restored system starts, and stops for the /boot/efi it hasn't and no "
                         "other mount, as the restore said" + (f" (FOUND: {'; '.join(bad)})" if bad else "")):
            return out
        vm = VM(a, f"{case}-{who}-nofail", [usb("stick", overlay(f"{rtag}-nstick.qcow2", f"{tag}-stick.qcow2"))]
                + [bkos(i, p) for i, p in blanks.items()], uefi=uefi, vars_file=vars_fd, nic_addr=nic_addr)
        try:
            if not res.check(case, vm.wait_ssh(), f"{rwho}: the stick boots beside the restored disks"):
                return out
            put_keys(vm, gdir)
            r = vm.root(ADD_NOFAIL, 600)
            save_out(a, case, f"{rwho}: nofail added by the test", r.stdout + r.stderr)
            if not res.check(case, len(re.findall(r"^nofail: ", r.stdout, re.M)) == 1,
                             f"{rwho}: the test adds nofail to the restored fstab's /boot/efi"):
                return out
        finally:
            vm.stop()
        vm = booted_vm("-nofail", orders[0])
        try:
            up = vm.wait_ssh(900, "root", key)
            r = vm.ssh(BOOTED, 120, "root", key)
            save_out(a, case, f"{rwho}: the restored guest, with nofail", r.stdout + r.stderr)
            res.check(case, up and r.returncode == 0, f"{rwho}: with nofail there, the restored guest boots and answers over SSH")
            vm.ssh("poweroff", 20, "root", key)
            try:
                vm.proc.wait(timeout=180)
            except subprocess.TimeoutExpired:
                pass
        finally:
            vm.kill()
            vm.console.close()
        return out
    for n, order in enumerate(orders):
        sfx = "" if n == 0 else "-rev"
        owho = rwho if len(orders) == 1 else f"{rwho} (disk {order[0]} first)"
        vm = booted_vm(sfx, order)
        try:
            up = vm.wait_ssh(900, "root", key)
            r = vm.ssh(BOOTED + (FAILED_UNITS if units else "") + (BOOTED_ESPS if esps is not None else ""), 120, "root", key)
            save_out(a, case, f"{owho}: the restored guest", r.stdout + r.stderr)
            if res.check(case, up and r.returncode == 0, f"{owho}: the restored guest boots"
                         + (" (its passphrase typed on the serial console)" if typed else "") + " and answers over SSH"):
                if booted is not None:
                    booted(r.stdout)
                if esps is not None:
                    got = esp_facts(r.stdout)
                    bad = esp_problems(esps, got, stand_in) + ([] if "bootefi" in got else ["nothing is mounted at /boot/efi"])
                    res.check(case, not bad, f"{owho}: booted, /boot/efi is mounted from the first disk's ESP, and the ESPs' "
                              "UUIDs and fstab are as restored" + (f" (FOUND: {'; '.join(bad)})" if bad else ""))
            vm.ssh("poweroff", 20, "root", key)
            try:
                vm.proc.wait(timeout=180)
            except subprocess.TimeoutExpired:
                pass
        finally:
            vm.kill()
            vm.console.close()
    if before_tsv is None:
        return out
    # D: the restored system's files after its first boot, against the source's.
    after_tsv = f"{rtag}-after.tsv"
    vm = VM(a, f"{case}-{who}-after", [usb("stick", overlay(f"{rtag}-dstick.qcow2", f"{tag}-stick.qcow2"))]
            + [bkos(i, p) for i, p in blanks.items()], uefi=uefi, vars_file=vars_fd)
    ok = False
    try:
        if res.check(case, vm.wait_ssh(), f"{rwho}: the stick boots beside the restored disks"):
            vm.inject()
            put_keys(vm, gdir)
            state = closed_state(vm)
            ok = manifest(vm, res, case, f"{rwho} after its first boot", after_tsv)
            closed_checks(vm, res, case, f"{rwho} after its first boot", state)
    finally:
        vm.stop()
    if ok:
        r = subprocess.run(["python3", BS1_MANIFEST, "--compare", before_tsv, after_tsv], capture_output=True, text=True)
        save_out(a, case, f"{rwho}: bs1-manifest --compare", r.stdout + r.stderr)
        if not res.check(case, r.returncode == 0, f"{rwho}: bs1-manifest --compare finds nothing unexpected (exit {r.returncode})"):
            keep_manifests(before_tsv, after_tsv)
    return out


def rt_backup(a: argparse.Namespace, res: Results, case: str, g: str, drop: tuple[int, ...] = (),
              baseline: bool = False, esps: dict | None = None) -> tuple[dict, str]:
    """Boot A: stack_run's first backup of G (DROP left out) on a 64 GiB stick (rt-stick0:
    partition 4 hashes in minutes), BASELINE: the source's manifest first, to
    WORK_DIR/<case>-<who>-before.tsv.  ESPS: filled with the source's esp_record.  The D9 filesystems STACKS names for G are checked in
    the snapshot, as Q35 checks them."""
    w = a.work
    if not os.path.exists(f"{w}/rt-stick0.qcow2"):
        qimg("convert", "-O", "qcow2", f"{w}/stick.raw", f"{w}/rt-stick0.qcow2")
        qimg("resize", "-q", f"{w}/rt-stick0.qcow2", "64G")
    who = stack_who(g, drop)
    during = None
    if baseline:
        def during(vm: VM, names: list[str]) -> None:
            manifest(vm, res, case, f"{who} (the source)", f"{w}/{case.lower()}-{who}-before.tsv")
            root_record(vm, res, case, f"{who} (the source)", f"{w}/{case.lower()}-{who}-root-before.json")
    elif esps is not None:
        def during(vm: VM, names: list[str]) -> None:
            esps.update(esp_record(vm, res, case, f"{who} (the source)"))
    return stack_run(a, res, case, g, drop=drop, during=during, stick_base=f"{w}/rt-stick0.qcow2",
                     want_extra=dict(STACKS).get(g, ()),
                     # (fstab's /boot/efi is on the first disk.)
                     expect="PARTIAL" if g in LACKING_GUESTS or 0 in drop and guest_uefi(os.path.join(a.vms, g)) else "PASS")


def q40(a: argparse.Namespace, res: Results) -> None:
    """Q40: each round-trip guest (--roundtrip-guests, else ROUNDTRIP) backed up, restored
    onto blank disks of the same serials and sizes (a --dry-run first: they hash the same
    after it), its passphrases from a --passphrase-file (kept LUKS2 headers checked against
    it, new volumes given it), PASS with D8's compare 0 unexpected, partition 4 unchanged,
    nothing open, no passphrase printed or left in RAM; the restored disks booted (the
    passphrase typed on the serial console) and their files compared with the source's
    (bs1-manifest --compare: nothing unexpected)."""
    case, w = "Q40", a.work
    for g in q40_guests(a):
        if not res.check(case, os.path.isdir(os.path.join(a.vms, g)), f"{g}: the guest is there"):
            continue
        m = JANITOR.mark(case)
        facts, _ = rt_backup(a, res, case, g, baseline=True)
        before = f"{w}/q40-{g}-before.tsv"
        if facts.get("id"):
            rt_restore(a, res, case, g, before_tsv=before if os.path.exists(before) else None,
                       before_root=f"{w}/q40-{g}-root-before.json")
        JANITOR.done((case,), f"q40-{g}-*.qcow2", f"q40-{g}-*.fd", f"q40-{g}-*.tsv", f"q40-{g}-root-*.json",
                     since=m)


def q41_guest(a: argparse.Namespace, res: Results, case: str, g: str, whole: tuple[str, ...],
              part: tuple[str, ...], part0: tuple[str, ...], says: tuple[str, ...]) -> None:
    """Q41 for guest G: its backups and restores (q41's docstring).  Each restore's files go
    when it ends, and a backup's once its last restore has run (pass or fail, as JANITOR.done
    decides), so the guest holds one backup and one restore at most (N5, 2026-12-10:
    everything stayed until the guest ended, 30.0 GiB for ubuntu26-zfsmirror).  SAYS: what the
    restore onto a disk for each member says on its confirm screen and with its result."""
    gdir = os.path.join(a.vms, g)
    n = len(spike().guest_disks(gdir, g))

    def restore(drop: tuple[int, ...], onto: tuple[int, ...] | None = None, **kw) -> str:
        m = JANITOR.mark(case)
        try:
            return rt_restore(a, res, case, g, drop=drop, onto=onto, **kw)
        finally:
            digits = "".join(map(str, range(n) if onto is None else onto))
            stem = f"{case.lower()}-{stack_who(g, drop)}-onto{digits}"
            JANITOR.done((case,), f"{stem}-*.qcow2", f"{stem}-*.fd", since=m)

    def backup_done(drop: tuple[int, ...], m: dict[str, int]) -> None:
        # The backup's stick and disk overlays (a kept restore's stick overlays need them:
        # a failed restore since M keeps them too, with --keep-failed).
        stem = f"{case.lower()}-{stack_who(g, drop)}"
        JANITOR.done((case,), f"{stem}-*.qcow2", f"{stem}-*.fd", since=m)

    def checks(pats: tuple[str, ...], degraded: bool, who: str, units: bool = False):
        def f(text: str) -> None:
            for p in pats:
                res.check(case, re.search(p, text) is not None, f"{who}: the restored guest shows {p!r}")
            if not degraded:
                res.check(case, "DEGRADED" not in text and "_" not in "".join(re.findall(r"\[[U_]+\]", text)),
                          f"{who}: nothing degraded in /proc/mdstat or zpool status")
            if units:
                # It answers over SSH, so it isn't in emergency mode.
                bad = re.findall(r"^failed unit: (.*)", text, re.M)
                res.check(case, UNITS_LISTED in text and not bad, f"{who}: no unit failed at its boot"
                          + (f" (FOUND: {'; '.join(bad)})" if bad else ""))
        return f
    m = JANITOR.mark(case)
    try:
        facts, _ = rt_backup(a, res, case, g, drop=(1,))
        if not facts.get("id"):
            return
        out = restore((1,), pre="1\n",
                      want=("degraded source: ", "missing when the backup was made", *says),
                      booted=checks(whole, False, f"{g} whole"), both_orders=True)
        res.check(case, "Type DEGRADED" not in out, f"{g} whole: no DEGRADED question with a disk for each member")
        restore((1,), onto=tuple(i for i in range(n) if i != 1), pre="DEGRADED\n",
                want=("Restored from what the backup has, it is built DEGRADED", "Built DEGRADED"),
                booted=checks(part, True, f"{g} degraded"))
    finally:
        backup_done((1,), m)
    # Disk 0 left out, the one a UEFI guest's fstab has /boot/efi on: restored whole, the
    # added disk's ESP takes the UUID fstab names (bko-stick-stacks heal), so the guest
    # boots with /boot/efi mounted.  Then onto the disks the backup has, built degraded: the
    # ESP copy on the first of them takes that UUID, and load installs GRUB on it (A1, the
    # user, 2026-12-14), and the restore makes a boot entry for it (2026-12-16).  A SeaBIOS
    # guest (zfsmirror) has no ESP to mount.
    esp = (r"/boot/efi",) if guest_uefi(gdir) else ()
    m = JANITOR.mark(case)
    try:
        src: dict | None = {} if esp else None
        facts, _ = rt_backup(a, res, case, g, drop=(0,), esps=src)
        if facts.get("id"):
            restore((0,), pre="1\n",
                    want=("degraded source: ", "missing when the backup was made", *says),
                    booted=checks(whole + esp, False, f"{g} whole, disk 0 left out"), both_orders=True)
            # The stand-in ESP gets a boot entry (the user, 2026-12-16), in B's NVRAM.
            restore((0,), onto=tuple(range(1, n)), pre="DEGRADED\n",
                    want=("Restored from what the backup has, it is built DEGRADED", "Built DEGRADED")
                    + (("Don't connect the old missing disk to this PC again", " made for it, on /dev/") if esp else ()),
                    booted=checks(part0 + esp, True, f"{g} degraded, disk 0 left out", units=True), units=True,
                    esps=src, nvram=bool(esp))
    finally:
        backup_done((0,), m)


def q41_other_esp(a: argparse.Namespace, res: Results, case: str, g: str) -> None:
    """Q41 for G, whose fstab mounts the second disk's ESP too, at /boot/efi2: disk 0 left
    out, restored DEGRADED onto the other.  GRUB goes on /boot/efi2's, no ESP takes another's
    UUID, and the restore says so and that the first boot may stop; it does (fstab's
    /boot/efi has no nofail), and boots once the test has added that."""
    m = JANITOR.mark(case)
    src: dict = {}
    try:
        facts, _ = rt_backup(a, res, case, g, drop=(0,), esps=src)
        if facts.get("id"):
            out = rt_restore(a, res, case, g, drop=(0,), onto=(1,), pre="DEGRADED\n",
                             want=("Built DEGRADED", "the boot loader is on the other one, /boot/efi2",
                                   "Its first boot may stop there"), esps=src, stand_in=False, stops=True)
            res.check(case, "Don't connect the old missing disk" not in out, f"{g} degraded: no ESP takes the missing one's UUID")
    finally:
        stem = f"{case.lower()}-{stack_who(g, (0,))}"
        JANITOR.done((case,), f"{stem}*.qcow2", f"{stem}*.fd", since=m)


def q41(a: argparse.Namespace, res: Results) -> None:
    """Q41: D2's restore: ubuntu26-raid and ubuntu26-zfsmirror backed up with disk 1 left out
    (degraded:NAME), then restored (1) onto blank disks for all of them: "degraded source"
    in its list, the healthy layout (disk 1 asked for: menu 1), restored whole, booted with
    a healthy array and pool (the pool on one disk, not a mirror, as load makes it without the
    missing disk; the restore says so); (2) onto the disks the backup has: DEGRADED typed, built
    degraded, booted.  Then both with disk 0 left out instead, the one fstab's /boot/efi is
    on (raid): mounted after either, and after the degraded one no unit failed, the first
    disk's ESP alone has the UUID fstab names, and fstab is the source's.  Last,
    debian13-stack with disk 0 left out, built degraded (q41_other_esp)."""
    case = "Q41"
    for g, whole, part, part0, says in (
            ("ubuntu26-raid", (r"\[4/4\] \[UUUU\]",), (r"\[4/3\] \[U_UU\]",), (r"\[4/3\] \[_UUU\]",),
             ("It is restored whole", "came back whole")),
            ("ubuntu26-zfsmirror", (r"\[2/2\] \[UU\]", r"(?s)rpool\s+ONLINE(?!.*mirror-0)"),
             (r"\[2/1\] \[U_\]", r"state: ONLINE"), (r"\[2/1\] \[_U\]", r"state: ONLINE"),
             ("rpool comes back without its missing disk: one disk, not a mirror", "What else was degraded is restored whole",
              "rpool came back without its missing disk: one disk, not a mirror"))):
        if not res.check(case, os.path.isdir(os.path.join(a.vms, g)), f"{g}: the guest is there"):
            continue
        m = JANITOR.mark(case)
        q41_guest(a, res, case, g, whole, part, part0, says)
        # (Its files go even when its first backup gave no id.)
        JANITOR.done((case,), f"q41-{g}-*.qcow2", f"q41-{g}-*.fd", since=m)
    g = "debian13-stack"
    if res.check(case, os.path.isdir(os.path.join(a.vms, g)), f"{g}: the guest is there"):
        q41_other_esp(a, res, case, g)


# A systemd-tpm2 token on a keyslot of its own beside the passphrase's (a new random key
# added with the passphrase, then a stand-in token bound to it): the backup passes (D5:
# a passphrase still opens it); the restore names the enrolment to make again.
TPM_BESIDE = r"""n=0
kf=
for f in /run/sbk-keys/console-passphrase /run/sbk-keys/luks-passphrase; do [ -s "$f" ] && { kf=$f; break; }; done
[ -n "$kf" ] || { echo "no passphrase file"; exit 1; }
for k in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do
    for d in $(lsblk -lnpo NAME,FSTYPE /dev/$k | awk '$2 == "crypto_LUKS" { print $1 }'); do
        slots() { cryptsetup luksDump --dump-json-metadata "$d" | python3 -c 'import json, sys; print(" ".join(sorted(json.load(sys.stdin)["keyslots"])))'; }
        old=$(slots) || exit 1
        (umask 077; head -c 64 /dev/urandom >/run/q42-tpm.key)
        cryptsetup luksAddKey --batch-mode --key-file "$kf" "$d" /run/q42-tpm.key || exit 1
        rm -f /run/q42-tpm.key
        new=$(for s in $(slots); do case " $old " in *" $s "*) ;; *) echo "$s" ;; esac; done)
        printf '{"type":"systemd-tpm2","keyslots":["%s"],"tpm2-blob":"","tpm2-pcrs":[7],"tpm2-pcr-bank":"sha256","tpm2-primary-alg":"ecc","tpm2-pin":false}' "$new" |
            cryptsetup token import --disable-external-tokens "$d" && n=$((n + 1)) && echo "token on $d for keyslot $new"
    done
done
sync
[ $n -gt 0 ] && echo "tpm-beside $n"
"""


def q42(a: argparse.Namespace, res: Results) -> None:
    """Q42: LUKS_GUEST_DIR with a systemd-tpm2 token on a keyslot of its own beside the
    passphrase (TPM_BESIDE, by a preparing boot): the backup passes; the restore (its kept
    header, the old passphrase from a --passphrase-file) names the volume's TPM2 enrolment
    to make again, on its confirm screen, its result screen and in RESULT."""
    case = "Q42"
    gdir = os.path.abspath(a.luks_dir)
    g = os.path.basename(gdir.rstrip("/"))
    t = typed_secret(gdir)
    if not res.check(case, t is not None, f"{g}: a passphrase file in {gdir}"):
        return
    w = a.work
    if not os.path.exists(f"{w}/rt-stick0.qcow2"):
        qimg("convert", "-O", "qcow2", f"{w}/stick.raw", f"{w}/rt-stick0.qcow2")
        qimg("resize", "-q", f"{w}/rt-stick0.qcow2", "64G")
    facts, _ = stack_run(a, res, case, g, gdir=gdir, stick_base=f"{w}/rt-stick0.qcow2",
                         prep=lambda b: prep_boot(a, res, case, g, b, TPM_BESIDE, "tpm-beside", cut=False, keys_from=gdir))
    if not facts.get("id"):
        return
    # rt_restore takes the guest from --vms: LUKS_GUEST_DIR's parent here.
    sub = argparse.Namespace(**vars(a))
    sub.vms = os.path.dirname(gdir.rstrip("/"))
    out = rt_restore(sub, res, case, g, want=("After the restore: ", "Enrol again: ", "systemd-tpm2",
                                              "--tpm2-device=auto"))
    res.check(case, names_tpm2_reenrol(out), f"{g}: the result screen names the TPM2 enrolment to make again")


# The guest's pool, $p, imported under the hostid that its label has, the guest's: under the
# stick's, the restored pool and zpool.cache have that too, as the source did, and the guest's
# first boot finds no pool.
GUEST_POOL = r"""set -e
udevadm settle
p=$(zpool import 2>/dev/null | awk '$1 == "pool:" && $2 != "bpool" { print $2; exit }')
h=$(zdb -l "$(blkid -t LABEL="$p" -o device | head -n 1)" | awk '$1 == "hostid:" { print $2; exit }')
[ -n "$h" ]
echo "$h" >/sys/module/spl/parameters/spl_hostid
zpool import -f -N -R /run/q45 "$p"
"""
# Q45: in the guest's pool, a volume of random bytes and one with a swap area.
ZVOLS = GUEST_POOL + r"""zfs create -V 64M "$p/vm-100"
zfs create -V 64M "$p/swap"
for i in $(seq 30); do [ -b "/dev/zvol/$p/vm-100" ] && [ -b "/dev/zvol/$p/swap" ] && break; udevadm settle; sleep 1; done
dd if=/dev/urandom of="/dev/zvol/$p/vm-100" bs=1M count=64 conv=fsync status=none
mkswap "/dev/zvol/$p/swap" >/dev/null
sync
udevadm settle
zpool export "$p"
echo "zvols in $p"
"""
# Q46: the guest's other boot environment hidden from ZFSBootMenu, with a dataset in it that is
# never mounted and holds no files; and one outside it, as Docker has them, with 4 MiB in it.
HIDE_BE = GUEST_POOL + r"""be=$p/ROOT/void-6.18
for k in /run/sbk-keys/*; do zfs load-key -L "file://$k" "$(zfs get -H -o value encryptionroot "$be")" && break; done
zfs create -o canmount=off -o mountpoint=none "$be/none"
zfs set org.zfsbootmenu:active=off "$be"
zfs create -o mountpoint=legacy "$p/docker"
mkdir -p /run/q46d
mount -t zfs "$p/docker" /run/q46d
dd if=/dev/urandom of=/run/q46d/layer bs=1M count=4 conv=fsync status=none
umount /run/q46d
sync
zpool export "$p"
echo "hidden $be"
"""
# The restored ones, which need no key: "be REFERENCED ACTIVE", "docker REFERENCED MOUNTPOINT".
HIDDEN_READ = r"""p=$(zpool import 2>/dev/null | awk '$1 == "pool:" { print $2; exit }')
zpool import -f -N -o readonly=on -R /run/q46 "$p" || exit 1
echo "be $(zfs get -H -p -o value referenced,org.zfsbootmenu:active "$p/ROOT/void-6.18" | tr '\n' ' ')"
echo "docker $(zfs get -H -p -o value referenced,mountpoint "$p/docker" | tr '\n' ' ')"
zpool export "$p"
"""
# The restored pool's volumes, read-only: "zvol NAME BYTES data|zeros".
ZVOLS_READ = r"""p=$(zpool import 2>/dev/null | awk '$1 == "pool:" && $2 != "bpool" { print $2; exit }')
zpool import -f -N -o readonly=on -R /run/q45 "$p" || exit 1
udevadm settle
for v in vm-100 swap; do
    for i in $(seq 30); do [ -b "/dev/zvol/$p/$v" ] && break; sleep 1; done
    n=$(blockdev --getsize64 "/dev/zvol/$p/$v") || continue
    cmp -s -n "$n" "/dev/zvol/$p/$v" /dev/zero && w=zeros || w=data
    echo "zvol $v $n $w"
done
zpool export "$p"
"""


def q45(a: argparse.Namespace, res: Results) -> None:
    """Q45: ubuntu26-zfs with a ZFS volume of random bytes and one for swap that nothing uses
    (ZVOLS): the backup is PARTIAL for the first, and names the second as no fault; its
    restore says that the volume comes back empty, and makes both again."""
    case, g = "Q45", "ubuntu26-zfs"
    facts, out = stack_run(a, res, case, g, expect="PARTIAL", stick_base=rt_stick0(a),
                           prep=lambda b: prep_boot(a, res, case, g, b, ZVOLS, "zvols in", cut=False))
    lack = (r"\n  the content of the ZFS volume \S+/vm-100 \(64 MiB\): a ZFS volume \(a virtual machine's disk, say\): "
            r"its content isn't saved, and a restore makes it again, empty\n")
    res.check(case, re.search(r"NOT saved, so this backup will be PARTIAL:" + lack + r"\n", out) is not None,
              f"{g}: the confirm screen names the volume, and it alone")
    res.check(case, re.search(r"but it lacks:" + lack, out) is not None, f"{g}: the result names the volume")
    res.check(case, re.search(r"Never saved, and that is no fault:\n(  .*\n)*  \S+/swap \(volume\): a ZFS volume for swap: nothing to back up\n",
                              out) is not None, f"{g}: the swap volume is no fault")
    tags = sorted(t for t in facts.get("tags") or [] if re.match("excluded:|chosen:|not-open:|partial:", t))
    res.check(case, len(tags) == 1 and re.fullmatch(r"excluded:\S+/vm-100", tags[0]) is not None, f"{g}: tagged {tags}")
    if not facts.get("id") or not tags:
        return

    def volumes(vm: VM, rwho: str) -> None:
        r = vm.root(ZVOLS_READ, 600)
        save_out(a, case, f"{rwho}: the volumes", r.stdout + r.stderr)
        got = sorted(re.findall(r"^zvol (\S+) (\d+) (\w+)$", r.stdout, re.M))
        res.check(case, got == [("swap", str(64 << 20), "zeros"), ("vm-100", str(64 << 20), "zeros")],
                  f"{rwho}: both volumes are there again, of their size and empty ({got})")

    name = tags[0].split(":", 1)[1]
    rt_restore(a, res, case, g, want=(f"This backup doesn't have what is in {name}: it comes back EMPTY.",), after=volumes)


def q46(a: argparse.Namespace, res: Results) -> None:
    """Q46: void-zbm-enc with its other boot environment hidden from the boot menu (HIDE_BE), so
    that it isn't saved (Q35 and Q40 have it saved, and PASS), and a dataset with files that
    nothing mounts: the backup is PARTIAL for these two alone; its restore says that they come
    back empty, and makes them again."""
    case, g, be, ds = "Q46", "void-zbm-enc", "zroot/ROOT/void-6.18", "zroot/docker"
    facts, out = stack_run(a, res, case, g, expect="PARTIAL", stick_base=rt_stick0(a),
                           prep=lambda b: prep_boot(a, res, case, g, b, HIDE_BE, "hidden", cut=False,
                                                    keys_from=os.path.join(a.vms, g)))
    lack = (rf"\n  the boot environment {re.escape(be)} \([^)]*\): its files aren't saved "
            r"\(org\.zfsbootmenu:active=off hides it from the boot menu\), and a restore makes it again, empty\n"
            rf"  the ZFS dataset {ds} \([^)]*\): nothing here says where this PC mounts it \(mountpoint=legacy, and no "
            r"fstab line\): its files aren't saved, and a restore makes it again, empty\n")
    res.check(case, re.search(r"NOT saved, so this backup will be PARTIAL:" + lack + r"\n", out) is not None,
              f"{g}: the confirm screen names the boot environment and the dataset, and nothing else")
    res.check(case, re.search(r"but it lacks:" + lack, out) is not None, f"{g}: the result names them")
    tags = sorted(t for t in facts.get("tags") or [] if re.match("excluded:|unlisted:|chosen:|not-open:|partial:", t))
    res.check(case, tags == [f"excluded:{be}", f"excluded:{ds}"], f"{g}: tagged {tags}")
    rows = [u for u in (facts.get("source") or {}).get("unmounted") or [] if u.get("partial")]
    res.check(case, [u.get("datasets") for u in rows] == [[be], None], f"{g}: a dataset without files is no lack ({rows})")
    if not facts.get("id"):
        return

    def hidden(vm: VM, rwho: str) -> None:
        r = vm.root(HIDDEN_READ, 600)
        save_out(a, case, f"{rwho}: the boot environment", r.stdout + r.stderr)
        m = re.search(r"^be (\d+) off\b", r.stdout, re.M)
        res.check(case, m is not None and int(m.group(1)) < 1 << 20,
                  f"{rwho}: it is there again, hidden and empty ({m.group(0) if m else r.stdout[-200:]!r})")
        m = re.search(r"^docker (\d+) legacy\b", r.stdout, re.M)
        res.check(case, m is not None and int(m.group(1)) < 1 << 20,
                  f"{rwho}: so is the dataset ({m.group(0) if m else r.stdout[-200:]!r})")

    rt_restore(a, res, case, g, after=hidden,
               want=tuple(f"This backup doesn't have what is in {x}: it comes back EMPTY." for x in (be, ds)))


# Q47: beside the guest's subvolumes, one with 4 MiB in it, an empty one in that, and a read-only
# snapshot of the first; two backups of another PC as btrbk leaves them (btrfs receive), the second
# received on top of the first, so btrfs knows its parent; and one with a file at the root's /home,
# which fstab mounts the home subvolume over.
OLD_SUBVOL = r"""set -e
udevadm settle
mkdir -p /run/q47
mount -o subvolid=5 "$(blkid -t TYPE=btrfs -o device | head -n 1)" /run/q47
btrfs subvolume create /run/q47/old-data
dd if=/dev/urandom of="/run/q47/old-data/f" bs=1M count=4 conv=fsync status=none
btrfs subvolume create /run/q47/old-data/empty
btrfs subvolume snapshot -r /run/q47/old-data /run/q47/old-snapshot
cd /run/q47
btrfs subvolume create work
echo 1 >work/one
btrfs subvolume snapshot -r work first
echo 2 >work/two
btrfs subvolume snapshot -r work second
mkdir backups
btrfs send first | btrfs receive backups
btrfs send -p first second | btrfs receive backups
btrfs subvolume delete work first second
mv root/home was
btrfs subvolume create root/home
python3 -c 'import os; k = "security.selinux"; os.setxattr("root/home", k, os.getxattr("was", k))'
rmdir was
echo hidden >root/home/f
btrfs subvolume list -qR .
cd /
umount /run/q47
echo "old-data in"
"""
OLD_SUBVOL_READ = r"""mkdir -p /run/q47
mount -o ro,subvolid=5 "$(blkid -t TYPE=btrfs -o device | head -n 1)" /run/q47 || exit 1
btrfs subvolume list /run/q47 | sed 's/.* path /subvolume /'
echo "files $(find /run/q47/old-data /run/q47/backups /run/q47/root/home ! -type d | wc -l)"
umount /run/q47
"""


def lack_tags(facts: dict) -> list[str]:
    """What the backup's tags say that it lacks."""
    return sorted(t for t in facts.get("tags") or [] if re.match("excluded:|unlisted:|chosen:|not-open:|partial:", t))


def q47(a: argparse.Namespace, res: Results) -> None:
    """Q47: fedora44 with btrfs subvolumes that hold files and that nothing mounts, two of them
    received, or that /home hides (OLD_SUBVOL): the backup is PARTIAL for them alone, not for an
    empty one or a snapshot; its restore says that they come back empty, and makes them again."""
    case, g = "Q47", "fedora44"
    lost = ("old-data", "backups/first", "backups/second", "root/home")
    facts, out = stack_run(a, res, case, g, expect="PARTIAL", stick_base=rt_stick0(a),
                           prep=lambda b: prep_boot(a, res, case, g, b, OLD_SUBVOL, "old-data in", cut=False))
    def named(head: str) -> list[str]:
        m = re.search(re.escape(head) + r"\n((?:  .*\n)*)", out)
        return sorted(m.group(1).splitlines()) if m else []

    lack = sorted(f"  the btrfs subvolume {x}: this PC {'mounts /home over it' if x == 'root/home' else 'doesn' + chr(39) + 't mount it'}"
                  ": its files aren't saved, and a restore makes it again, empty" for x in lost)
    res.check(case, named("NOT saved, so this backup will be PARTIAL:") == lack,
              f"{g}: the confirm screen names the subvolumes, and them alone")
    res.check(case, named("but it lacks:") == lack, f"{g}: the result names them")
    never = r"Never saved, and that is no fault:\n(  .*\n)*  "
    res.check(case, re.search(never + r"old-data/empty \(subvolume\): this PC doesn't mount it: it holds no files\n", out)
              and re.search(never + r"old-snapshot \(subvolume\): a snapshot that this PC doesn't mount: not backed up\n", out),
              f"{g}: the empty one and the snapshot are no fault")
    res.check(case, lack_tags(facts) == sorted(f"excluded:{x}" for x in lost), f"{g}: tagged {lack_tags(facts)}")
    if not facts.get("id"):
        return

    def again(vm: VM, rwho: str) -> None:
        r = vm.root(OLD_SUBVOL_READ, 600)
        save_out(a, case, f"{rwho}: the subvolumes", r.stdout + r.stderr)
        res.check(case, all(f"subvolume {x}\n" in r.stdout for x in lost) and re.search(r"^files 0$", r.stdout, re.M),
                  f"{rwho}: they are there again, empty")

    rt_restore(a, res, case, g, after=again,
               want=tuple(f"This backup doesn't have what is in {x}: it comes back EMPTY." for x in lost))


# Q48: in the guest's volume group (its swap made smaller for it), an ext4 with a file in a volume
# that LVM doesn't start by itself.
SKIPPED_LV = r"""set -e
l() { "$@" --devicesfile "" >/dev/null; }
vg=$(lvs --devicesfile "" --noheadings -o vg_name,lv_name | awk '$2 == "swap" { print $1; exit }')
l vgchange -ay "$vg"
u=$(blkid -s UUID -o value "/dev/$vg/swap")
l lvreduce --fs ignore -f -y -L -128M "$vg/swap"
mkswap -U "$u" "/dev/$vg/swap" >/dev/null
l lvcreate -y -L 64M -n old "$vg"
mkfs.ext4 -q "/dev/$vg/old"
mkdir -p /run/q48
mount "/dev/$vg/old" /run/q48
dd if=/dev/urandom of=/run/q48/f bs=1M count=4 conv=fsync status=none
umount /run/q48
l lvchange -k y "$vg/old"
sync
l vgchange -an "$vg"
echo "skipped $vg/old"
"""
SKIPPED_LV_READ = r"""vg=$(lvs --devicesfile "" --noheadings -o vg_name,lv_name | awk '$2 == "old" { print $1; exit }')
echo "attr $(lvs --devicesfile "" --noheadings -o lv_attr "$vg/old" | tr -d ' ')"
lvchange --devicesfile "" -ay -K "$vg/old" || exit 1
udevadm settle
n=$(blockdev --getsize64 "/dev/$vg/old")
cmp -s -n "$n" "/dev/$vg/old" /dev/zero && w=zeros || w=data
echo "old $n $w"
lvchange --devicesfile "" -an "$vg/old"
"""


def q48(a: argparse.Namespace, res: Results) -> None:
    """Q48: rocky10-lvm with a volume in its group that LVM doesn't start by itself and that has
    a file in it (SKIPPED_LV): refused before the first write, naming it and --leave-out; with
    that, PARTIAL for it alone; its restore says that it comes back empty, and makes it again."""
    case, g, lv = "Q48", "rocky10-lvm", "rl_rocky10-lvm/old"

    def prep(b: dict[int, str]) -> bool:
        return prep_boot(a, res, case, g, b, SKIPPED_LV, "skipped " + lv, cut=False)

    stack_run(a, res, case, g, expect="REFUSED", stick_base=rt_stick0(a), prep=prep,
              refusal=rf"{re.escape(lv)} can't be stored.*bko-stick-backup --leave-out {re.escape(lv)}")
    facts, out = stack_run(a, res, case, g, label=f"{g}-leftout", expect="PARTIAL", more=f" --leave-out {lv}",
                           stick_base=rt_stick0(a), prep=prep)
    lack = rf"\n  the volume {re.escape(lv)} \(64 MiB\): you left it out, and a restore gives it back EMPTY\n"
    res.check(case, re.search(r"NOT saved, so this backup will be PARTIAL:" + lack + r"\n", out) is not None,
              f"{g}: the confirm screen names the volume, and it alone")
    res.check(case, f"{lv} (lv)" not in out.split("### the log")[0], f"{g}: the volume isn't called no fault too")
    res.check(case, re.search(r"but it lacks:" + lack, out) is not None, f"{g}: the result names it")
    res.check(case, lack_tags(facts) == [f"chosen:{lv}", f"excluded:{lv}"], f"{g}: tagged {lack_tags(facts)}")
    if not facts.get("id"):
        return

    def again(vm: VM, rwho: str) -> None:
        r = vm.root(SKIPPED_LV_READ, 600)
        save_out(a, case, f"{rwho}: the volume", r.stdout + r.stderr)
        res.check(case, re.search(r"^attr \S{9}k$", r.stdout, re.M) and re.search(rf"^old {64 << 20} zeros$", r.stdout, re.M),
                  f"{rwho}: it is there again, of its size and empty, and LVM doesn't start it ({r.stdout[-200:]!r})")

    rt_restore(a, res, case, g, label=f"{g}-leftout", pre="y\n", after=again,
               want=(f"This backup doesn't have what is in {lv}: it comes back EMPTY.",))


# Q49: a dataset with 4 MiB at /boot/efi/data, mounted on the root's own file system before fstab
# mounts the EFI partition over it.
HIDDEN_SET = GUEST_POOL + r"""root=$(zpool get -H -o value bootfs "$p")
mkdir -p /run/q49
mount -t zfs -o zfsutil "$root" /run/q49
mkdir -p /run/q49/boot/efi/data
umount /run/q49
zfs create -o mountpoint=/boot/efi/data "$p/data"
d=$(zfs get -H -o value mountpoint "$p/data")
mountpoint -q "$d" || zfs mount "$p/data"
dd if=/dev/urandom of="$d/f" bs=1M count=4 conv=fsync status=none
sync
zpool export "$p"
echo "data in $p"
"""


def q49(a: argparse.Namespace, res: Results) -> None:
    """Q49: void-zbm with a dataset that the EFI partition is mounted over (HIDDEN_SET): the
    backup is PARTIAL for it alone.  Not restored: load makes it again, empty, and leaves its
    mount point's directory on the EFI partition, which D8's compare calls a difference (the
    restore's RESULT is FAIL, 2027-01-02)."""
    case, g, ds = "Q49", "void-zbm", "zroot/data"
    facts, out = stack_run(a, res, case, g, expect="PARTIAL", stick_base=rt_stick0(a),
                           prep=lambda b: prep_boot(a, res, case, g, b, HIDDEN_SET, "data in", cut=False))
    lack = (rf"\n  the ZFS dataset {ds} \([^)]*\): this PC mounts /boot/efi over it: its files aren't saved, "
            r"and a restore makes it again, empty\n")
    res.check(case, re.search(r"NOT saved, so this backup will be PARTIAL:" + lack + r"\n", out) is not None,
              f"{g}: the confirm screen names the dataset, and it alone")
    res.check(case, re.search(r"but it lacks:" + lack, out) is not None, f"{g}: the result names it")
    res.check(case, lack_tags(facts) == [f"excluded:{ds}"], f"{g}: tagged {lack_tags(facts)}")


# Q50: one more file in @, beside snapper's.
ONE_MORE = r"""set -e
udevadm settle
mkdir -p /run/q50
mount -o subvolid=5 "$(blkid -t TYPE=btrfs -o device | head -n 1)" /run/q50
echo more >/run/q50/@/etc/snapper/more
umount /run/q50
echo "one more in"
"""


def q50(a: argparse.Namespace, res: Results) -> None:
    """Q50: leap16 with one more file in @ (ONE_MORE): the backup is PARTIAL for it alone."""
    case, g = "Q50", "leap16"
    facts, out = stack_run(a, res, case, g, expect="PARTIAL", stick_base=rt_stick0(a),
                           prep=lambda b: prep_boot(a, res, case, g, b, ONE_MORE, "one more in", cut=False))
    lack = r"\n  the btrfs subvolume @: this PC doesn't mount it: its files aren't saved, and a restore makes it again, empty\n"
    res.check(case, re.search(r"NOT saved, so this backup will be PARTIAL:" + lack + r"\n", out) is not None,
              f"{g}: the confirm screen names @, and it alone")
    res.check(case, re.search(r"but it lacks:" + lack, out) is not None, f"{g}: the result names it")
    res.check(case, lack_tags(facts) == ["excluded:@"], f"{g}: tagged {lack_tags(facts)}")


# Q43, Q44: a volume group on the second disk, BKOS1D9, that nothing of the guest's knows.
RAW_VG = r"""d=/dev/$(lsblk -dnro NAME,SERIAL | awk '$2 == "BKOS1D9" {print $1}')
[ -b "$d" ] || { echo "no BKOS1D9"; exit 1; }
l() { "$@" --devicesfile "" >/dev/null; }
l pvcreate "$d" && l vgcreate rawvg "$d" || exit 1
"""
RAW_LVS = RAW_VG + r"""l lvcreate -y -L 200M -n rand rawvg && l lvcreate -y -L 64M -n table rawvg || exit 1
dd if=/dev/urandom of=/dev/rawvg/rand bs=1M count=200 conv=fsync status=none || exit 1
sgdisk -n 1:2048:0 /dev/rawvg/table >/dev/null && sync && l vgchange -an rawvg && echo "raw rand table"
"""
RAW_SNAP = RAW_VG + r"""l lvcreate -y -L 200M -T rawvg/pool && l lvcreate -y -V 100M -T rawvg/pool -n thin || exit 1
dd if=/dev/urandom of=/dev/rawvg/thin bs=1M count=20 conv=fsync status=none || exit 1
l lvcreate -y -s rawvg/thin -n snap && sync && l vgchange -an rawvg && echo "raw thin snap"
"""


RAW_BYTES = 512 << 20     # the second disk's size


def raw_disk(a: argparse.Namespace, case: str) -> str:
    p = f"{a.work}/{case.lower()}-raw.raw"
    with open(p, "wb") as f:
        f.truncate(RAW_BYTES)
    return p


# Q43r, Q44r: each LV of rawvg but its thin pool, started (-K: a thin snapshot has
# activation skip) and stopped again: "lvhash NAME SHA256 BYTES zeros|data", then "rawhash
# done".  Run on the source in the preparing boot, and on the restored disks in boot B.
RAW_HASH = r"""l() { "$@" --devicesfile ""; }
l vgchange -ay -K rawvg >/dev/null || { echo "rawhash: rawvg doesn't start"; exit 1; }
udevadm settle
l lvs --noheadings -o lv_name,segtype rawvg | while read -r n t; do
    [ "$t" = thin-pool ] && continue
    p=/dev/rawvg/$n
    [ -e "$p" ] || { echo "rawhash: no $p"; exit 1; }
    s=$(blockdev --getsize64 "$p") && h=$(sha256sum <"$p" | cut -d' ' -f1) && [ ${#h} -eq 64 ] || exit 1
    if cmp -s -n "$s" /dev/zero "$p"; then z=zeros; else z=data; fi
    echo "lvhash $n $h $s $z"
done || exit 1
l vgchange -an rawvg >/dev/null && echo "rawhash done"
"""

# Q43r: bko-holt's own view of the BKOS disks, made the same way on the source (the
# preparing boot) and on the restored disks (boot B): source open over each of them, the
# guest's key files from /run/sbk-keys, its dump chrooted there as bko-stick-lib's
# chroot_dump runs it (each disk an --only-disk; no --keep-luks-header, which only the
# backup needs), source close.  The dump in /run/bko-cmp/dump.json; "open=N", "dumped=N",
# "closed=N" lines.  bko-holt runs from a tmpfs of its own (/run is noexec).
HOLT_DUMP = r"""set -u
alt=/mnt/bko-cmp stage=/run/bko-cmp
mkdir -p -m 700 $alt $stage
findmnt -rn $stage >/dev/null || mount -t tmpfs -o mode=700,size=128M tmpfs $stage || exit 1
rm -f $stage/dump.json
install -m 755 "$(command -v bko-holt)" $stage/bko-holt || exit 1
open= only=
for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do open="$open --disk /dev/$n"; only="$only --only-disk $n"; done
for k in /run/sbk-keys/*; do [ -f "$k" ] && open="$open --key-file ${k##*/}=$k"; done
bko-holt source open $open --altroot $alt --json >$stage/open.json 2>$stage/open.err
rc=$?
echo "open=$rc"
[ $rc -eq 0 ] || { tail -n 5 $stage/open.err; head -c 4000 $stage/open.json; echo; }
if [ $rc -eq 0 ]; then
    b=
    for d in dev proc sys run; do mount --rbind --make-rslave /$d $alt/$d && b="$d $b"; done
    env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chroot $alt $stage/bko-holt dump $only >$stage/dump.json 2>$stage/dump.err
    echo "dumped=$?"
    tail -n 5 $stage/dump.err
    for d in $b; do umount --recursive $alt/$d; done
fi
bko-holt source close --json >$stage/close.json 2>&1
echo "closed=$?"
"""
JUDGE = os.path.join(REPO, "testvm", "holttest1d", "judge.py")


def lv_hashes_of(text: str) -> dict[str, tuple[str, int, str]] | None:
    """RAW_HASH's lines: {NAME: (SHA256, BYTES, "zeros" or "data")}; None without its
    "rawhash done" line."""
    if not re.search(r"^rawhash done$", text, re.M):
        return None
    return {m.group(1): (m.group(2), int(m.group(3)), m.group(4))
            for m in re.finditer(r"^lvhash (\S+) ([0-9a-f]{64}) (\d+) (zeros|data)$", text, re.M)}


def lv_hashes(vm: VM, res: Results, case: str, who: str) -> dict[str, tuple[str, int, str]] | None:
    """RAW_HASH in VM, its output saved; the LVs (lv_hashes_of), None when it didn't end."""
    r = vm.root(RAW_HASH, 1800)
    save_out(vm.a, case, f"{who}: rawvg's LVs (sha256)", r.stdout + r.stderr)
    got = lv_hashes_of(r.stdout)
    res.check(case, bool(got), f"{who}: rawvg started, each LV hashed (sha256), stopped again"
              + (f": {', '.join(sorted(got))}" if got else ""))
    return got or None


def raw_lv_problems(src: dict[str, tuple[str, int, str]], got: dict[str, tuple[str, int, str]],
                    empty: tuple[str, ...] = ()) -> list[str]:
    """The restored rawvg's LVs (lv_hashes) against the source's: each there, the same size
    and SHA-256, but EMPTY's, which must be all zeros (and the same size)."""
    bad = []
    for n in sorted(set(src) | set(got)):
        if n not in got:
            bad.append(f"{n} isn't restored")
            continue
        if n not in src:
            bad.append(f"{n} is new (not in the source)")
            continue
        (ssha, ssize, _), (gsha, gsize, gzero) = src[n], got[n]
        if gsize != ssize:
            bad.append(f"{n} is {gsize} bytes, the source's {ssize}")
        if n in empty:
            if gzero != "zeros":
                bad.append(f"{n} isn't all zeros")
        elif gsha != ssha:
            bad.append(f"{n} sha256 {gsha[:16]}, the source's {ssha[:16]}")
    return bad


def holt_dump(vm: VM, res: Results, case: str, who: str, dest: str) -> bool:
    """HOLT_DUMP in VM, the dump fetched to DEST on the host."""
    r = vm.root(HOLT_DUMP, 1800)
    save_out(vm.a, case, f"{who}: bko-holt's dump of the BKOS disks", r.stdout + r.stderr)
    ok = all(re.search(rf"^{k}=0$", r.stdout, re.M) for k in ("open", "dumped", "closed"))
    ok = res.check(case, ok, f"{who}: the disks opened read-only, bko-holt's dump made, closed again")
    return ok and res.check(case, fetch(vm, "/run/bko-cmp/dump.json", dest), f"{who}: {os.path.basename(dest)} fetched")


def rt_stick0(a: argparse.Namespace) -> str:
    """rt-stick0.qcow2, the 64 GiB stick the stacked restores' backups are made on, made once."""
    p = f"{a.work}/rt-stick0.qcow2"
    if not os.path.exists(p):
        qimg("convert", "-O", "qcow2", f"{a.work}/stick.raw", p)
        qimg("resize", "-q", p, "64G")
    return p


def raw_restore(a: argparse.Namespace, res: Results, case: str, g: str, gdir: str, src: dict | None,
                *, label: str | None = None, empty: tuple[str, ...] = (), pre: str = "",
                want: tuple[str, ...] = (), src_dump: str | None = None) -> None:
    """Q43r, Q44r: the backup stack_run made for CASE[:-1] (LABEL) restored by rt_restore onto
    blank disks of the guest's and a blank second disk (RAW_BYTES, BKOS1D9); in boot B, the
    restored rawvg's LVs against SRC, the source's (raw_lv_problems, EMPTY all zeros); with
    SRC_DUMP (the source's HOLT_DUMP), the restored disks' dump too, and judge.py of the two."""
    if not res.check(case, src is not None, f"{g}: the source's rawvg LVs were hashed in the preparing boot"):
        return
    w = a.work
    rtag = f"{case.lower()}-{stack_who(g, (), label)}"

    def after(vm: VM, rwho: str) -> None:
        got = lv_hashes(vm, res, case, f"{rwho} restored")
        if got is not None:
            bad = raw_lv_problems(src, got, empty)
            res.check(case, not bad, f"{rwho}: every rawvg LV ({', '.join(sorted(src))}) hashes as the source's"
                      + (f", {', '.join(empty)} all zeros" if empty else "") + (f" (FOUND: {'; '.join(bad)})" if bad else ""))
        if src_dump is None:
            return
        dst = f"{w}/{rtag}-dst-dump.json"
        if holt_dump(vm, res, case, f"{rwho} restored", dst) and res.check(
                case, os.path.exists(src_dump), f"{g}: the source's dump is there ({os.path.basename(src_dump)})"):
            r = subprocess.run([sys.executable, JUDGE, src_dump, dst], capture_output=True, text=True)
            save_out(a, case, f"{rwho}: judge.py SRC DST", r.stdout + r.stderr)
            n = re.search(r"^(\d+) differences", r.stdout, re.M)
            res.check(case, r.returncode == 0, f"{rwho}: judge.py finds nothing outside IGNORED, the restored disks' dump "
                      f"against the source's (exit {r.returncode}{', ' + n.group(1) + ' differences' if n else ''})")

    # rt_restore takes the guest from --vms: LUKS_GUEST_DIR's parent here.
    sub = argparse.Namespace(**vars(a))
    sub.vms = os.path.dirname(gdir.rstrip("/"))
    rt_restore(sub, res, case, g, label=label, stick_case=case[:-1], extra_blank={9: RAW_BYTES}, pre=pre,
               want=want, after=after)


def q43(a: argparse.Namespace, res: Results, restore: bool = False) -> None:
    """Q43: raw volumes: LUKS_GUEST_DIR with a second disk whose volume group holds an LV of
    random bytes and one with a GPT: PASS, the disks unchanged, both images stored whole and
    found in the one snapshot.  RESTORE (Q43r): the preparing boot hashes the LVs and dumps
    the disks (HOLT_DUMP, the guest's key files given), the backup goes on rt-stick0, and
    raw_restore restores it: each LV as the source's, judge.py 0."""
    case = "Q43"
    gdir = os.path.abspath(a.luks_dir)
    g = os.path.basename(gdir.rstrip("/"))
    extra = [bkos(9, raw_disk(a, case), "raw")]
    src: dict = {}
    src_dump = f"{a.work}/q43r-{g}-src-dump.json"

    def record(vm: VM) -> bool:
        got = lv_hashes(vm, res, "Q43r", f"{g} (the source)")
        if got is not None:
            src.update(got)
        res.check("Q43r", set(src) == {"rand", "table"} and src["rand"][2] == "data",
                  f"{g} (the source): rawvg holds rand (random bytes) and table ({sorted(src)})")
        holt_dump(vm, res, "Q43r", f"{g} (the source)", src_dump)
        return True

    facts, out = stack_run(a, res, case, g, gdir=gdir, extra=extra, absent="/.bko-holt/raw/rawvg/rand.img",
                           stick_base=rt_stick0(a) if restore else None,
                           prep=lambda b: prep_boot(a, res, case, g, b, RAW_LVS, "raw", cut=False, extra=extra,
                                                    keys_from=gdir if restore else None,
                                                    after=record if restore else None))
    if facts:
        res.check(case, facts.get("absent") is False, f"{g}: rawvg/rand's image is in the snapshot")
        res.check(case, facts.get("snapshots") == 1, f"{g}: one snapshot, the images' merged into it ({facts.get('snapshots')})")
        res.check(case, "the 2 raw image(s) are in the snapshot, each of its volume's size" in out, f"{g}: both images checked")
    if not restore:
        return
    if not res.check("Q43r", bool(facts.get("id")), f"{g}: Q43's backup passed, so there is one to restore"):
        return
    raw_restore(a, res, "Q43r", g, gdir, src or None, src_dump=src_dump)


def q44(a: argparse.Namespace, res: Results, restore: bool = False) -> None:
    """Q44: the second disk with a thin volume and its snapshot, which LVM doesn't start by
    itself: refused before the first write, naming it and --leave-out; with that, PARTIAL.
    RESTORE (Q44r): the preparing boot hashes the LVs, both backups go on rt-stick0, and
    raw_restore restores the PARTIAL one, the missing volume answered y: rawvg/snap all
    zeros, thin as the source's."""
    case = "Q44"
    gdir = os.path.abspath(a.luks_dir)
    g = os.path.basename(gdir.rstrip("/"))
    extra = [bkos(9, raw_disk(a, case), "raw")]
    src: dict = {}
    base = rt_stick0(a) if restore else None

    def record(vm: VM) -> bool:
        got = lv_hashes(vm, res, "Q44r", f"{g} (the source)")
        if got is not None:
            src.update(got)
        res.check("Q44r", set(src) == {"thin", "snap"} and src["snap"][2] == "data",
                  f"{g} (the source): rawvg holds thin and its snapshot snap, with data ({sorted(src)})")
        return True

    stack_run(a, res, case, g, gdir=gdir, extra=extra, expect="REFUSED", stick_base=base,
              refusal=r"rawvg/snap can't be stored.*bko-stick-backup --leave-out rawvg/snap",
              prep=lambda b: prep_boot(a, res, case, g, b, RAW_SNAP, "raw", cut=False, extra=extra,
                                       after=record if restore else None))
    facts, out = stack_run(a, res, case, g, gdir=gdir, label=f"{g}-leftout", extra=extra, expect="PARTIAL",
                           more=" --leave-out rawvg/snap", stick_base=base)
    if facts:
        res.check(case, "excluded:rawvg/snap" in (facts.get("tags") or []), f"{g}: tagged excluded:rawvg/snap")
        res.check(case, re.search(r"the volume rawvg/snap .*: you left it out, and a restore gives it back EMPTY", out) is not None,
                  f"{g}: the last line names it")
    if not restore:
        return
    if not res.check("Q44r", bool(facts.get("id")), f"{g}: Q44's --leave-out backup ended PARTIAL, so there is one to restore"):
        return
    # bko-stick-restore asks about the volume the backup hasn't (volumes_missing), after its
    # confirm screen and before ERASE: y.
    raw_restore(a, res, "Q44r", g, gdir, src or None, label=f"{g}-leftout", empty=("snap",), pre="y\n",
                want=("This backup doesn't have what is in rawvg/snap: it comes back EMPTY.",
                      "--accept-empty: rawvg/snap come back empty"))


def names_tpm2_reenrol(out):
    """The result screen's "Enrol again:" line for a kept systemd-tpm2 enrolment.  Its lines
    carry an HH:MM:SS prefix ("03:16:01 Enrol again: dm_crypt-0: ..."), so it is optional."""
    return re.search(r"^(?:\d\d:\d\d:\d\d )?Enrol again: \S+: its systemd-tpm2 enrolment came back "
                     r"with its kept header", out, re.M) is not None


if __name__ == "__main__":
    # Started in the background, SIGINT is ignored: SIGTERM stops it, guests too.
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        sys.exit(main())
    except WorkFull as e:
        log(f"STOPPED: {e}")
        sys.exit(1)
    finally:
        # A crash mustn't leave a guest running.
        for v in VM.running:
            if v.proc.poll() is None:
                v.proc.kill()
                v.proc.wait()
        # Nor its disk images (unless --keep-failed).
        if JANITOR is not None and not JANITOR.stop.is_set():
            JANITOR.finish(crashed=True)
