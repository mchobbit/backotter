#!/usr/bin/env bash
# Rehearse a ZimaOS 1.8.1 backup and restore with this branch's bko-holt in
# QEMU (docs/design/zimaos.md, plan "Tests"): a ZimaOS disk made by
# zimaos-bootstrap-qemu.sh and booted twice is backed up and restored onto a
# second blank NVMe disk twice, once offline (dump --disk from the rescue
# stick: p1-p7 raw) and once live (dump on the running ZimaOS: p1-p6 raw, p7
# and p8 as files); each restored disk then boots alone from NVRAM.  First
# run 2026-12-12 (chopin): bootstrap and offline PASS; live stopped, as
# ZimaOS's kernel has no XFS (docs/design/zimaos.md, "Restore rehearsal"),
# so BackShot1 backs ZimaOS up offline only and live runs only when named.
# Then BackShot1's own ZimaOS lane (bs1, below: docs/design/zimaos.md,
# "BackShot1, offline only"), by its driver, end to end on one machine.
# On a KVM host, through QEMU's user network, as an ordinary user:
#
#   zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]
#
# TEST_IMG is a rescue image from "make-img.sh --test" (read, never
# written: the bootstrap's stick-key.qcow2 is an overlay over it, so it stays
# where it is, unchanged, for the whole run and any resumed one); IMAGE zimaos-x86_64-1.8.1_installer.img, for the bootstrap phase
# ("-" when that phase is left out); HOLT this branch's bko-holt, a static
# x86_64 Linux build (the stick's own is never run).  Build it on the host
# from the worktree copy as HoltTest's linux build does (build-holt.sh
# linux: Rust 1.95.0, +crt-static, cargo's target/ in the RAM disk under a
# reservation), e.g. in ~/backotter-work/zimaos-wt:
#
#   mkdir -p /mnt/bko-ram/zimaos-holt && WEAR_TAG=zimaos:holt-build ~/backotter-work/cmp-run.sh \
#       --reserve 3 4 env TMPDIR=/mnt/bko-ram/zimaos-holt HOLT_SRC=$HOME/backotter-work/zimaos-wt/holt \
#       HOLT_OUT=$HOME/backotter-work/zimaos-wt/holt-out HOLT_LOGS=$HOME/backotter-work/zimaos-wt/holt-out/logs \
#       $HOME/backotter-work/zimaos-wt/testvm/holttest1d/build-holt.sh linux; rm -rf /mnt/bko-ram/zimaos-holt
#
# which leaves HOLT in ~/backotter-work/zimaos-wt/holt-out/bko-holt.  The
# rehearsal copies it onto the fake mybig512 (backshot1/zimaos-restore/bin/,
# as BackShot1 stages its tools in backshot1/bin/), beside rustic-bko (the
# stick's own, or RUSTIC=FILE) and testvm/compare/fsmeta.py, and runs every
# bko-holt command from there, on the stick and on ZimaOS alike: load's boot
# stage runs its zimaos-check by its own path, so that is this one too.
#
# Then, all under cmp-run.sh in the RAM disk (WORK_DIR there):
#
#   cd /mnt/bko-ram && WEAR_TAG=zimaos:restore1 ~/backotter-work/cmp-run.sh --reserve 20 10 \
#       ~/backotter-work/zimaos-wt/testvm/realworld/zimaos-restore-qemu.sh TEST_IMG \
#       ~/backotter-work/zimaos-wt/dl/zimaos-x86_64-1.8.1_installer.img \
#       ~/backotter-work/zimaos-wt/holt-out/bko-holt /mnt/bko-ram/zimaos-restore1
#
# The bs1 phase also needs libarchive's tar on this host (the driver's stage
# sends the drive's tree by it): bsdtar, from libarchive-tools.
#
# The reserve, 20 GiB of RAM disk and 10 of memory (one 8 GiB guest at a
# time).  Every disk is attached with discard=unmap and detect-zeroes=unmap
# (the bootstrap's too), so zeroes written allocate nothing: the zeroing of
# p4-p6, mkfs's and ext4's inode tables, load's raw writes.  The most each
# file should hold at the end, in MiB (the early check's estimate, by phase):
#   bootstrap  the stick's overlays over TEST_IMG 512 (no copy of it);
#              internal.qcow2 3072 (p1's FAT 128, p2 24, p3's squashfs
#              ~1640, p7, p8 and what ZimaOS's boots write there, the old
#              disk's metadata); mybig512.raw IMAGE's size + 512 (XFS's own,
#              the keys, the logs); records 256
#   offline    stick-restore.qcow2 512 (all four rescue boots) and the tools
#              staged on the drive at each boot 512 (bko-holt, rustic-bko:
#              rewritten, new blocks each time); target.qcow2
#              3072 (as internal's); on the drive the raw stage 2048 (p1-p7
#              sparse: p3's squashfs ~1640, p1, p2, p7) and the repository
#              2048 (p3's squashfs barely compresses); records 128
#   live       the stage again 2048 (deleted after each backup, but inside the
#              drive's XFS: the raw file keeps the blocks, as no discard
#              reaches it through USB); the live backup into the same
#              repository 512 (p1-p6 deduplicated, p7 and p8 as files); the
#              source's boot and the target's second restore over the first
#              1024; records 128
#   bs1        on the drive BackShot1's run: the raw stage 2048 and its own
#              repository 2048; the drive's backshot1/ (stage --rescue: the
#              tools, the scripts) 256; the stick's overlay, three more boots
#              256; records 128; bs1-internal.qcow2, the source's overlay
#              (two restores in place) 3072, in the room of target.qcow2,
#              which bs1 deletes first when the offline phase is in PHASES
#              and passed (not with KEEP_DISKS=1)
# With IMAGE ~1.9 GiB, about 17.9 GiB for the first three phases (10.9 of
# them WORK_DIR's, 7 the NVMe disks', DISK_DIR's when given), about 18.9
# GiB for the default "bootstrap offline bs1", about 22.5 GiB for all four
# (--reserve 24 10 then).  Before anything is written the run stops (exit
# 2) when WORK_DIR's filesystem (and DISK_DIR's) has less free than its
# phases' share; the files a phase replaces count as free.
# The drive is the bootstrap's sparse 40 GiB (BIG_GIB): bs1-zimaos backup
# asks for p1-p7 at their full size twice (staged, then in the repository:
# 2 x 12568 MiB, as p5 could hold anything on a real disk) and p8's in use
# (~2.9 GiB): ~28 GiB free, which the A100's 512 GB mybig512 has and a 12
# GiB one hadn't (rehearsal 3).  What lands is what isn't zero: the stage
# sparse (4 KiB holes; p5 is all zeros here, p3 6 GiB around its squashfs),
# the repository deduplicated (rehearsal 3, the offline phase: the stage 2.2G
# by du, the repository 1.8G), so the drive's file grows by ~4 GiB a backup,
# never toward its 40.  With bs1 in PHASES, a smaller drive (an earlier
# bootstrap's: run that phase again) stops the run (exit 2) before the
# phases after the bootstrap boot anything.  Measured there (cinqcent), after
# bootstrap and offline: internal.qcow2 2.0 GiB, the drive 5.4, target.qcow2
# ~2.1 (deleted by bs1); so bs1's peak, its stage and repository counted
# whole (XFS reusing none of offline's freed blocks), the overlay at its
# 3072: 2.0 + 5.4 + 4.0 + 3.0 + the stick's and the records ~0.9, ~15.3
# GiB, within --reserve 20 (the estimate above, 18.9, over it).
#
# The phases (PHASES, default "bootstrap offline bs1"; live only when named:
# PHASES="bootstrap offline live bs1", or "live" alone; they run in that
# order; a later phase reads the earlier ones' records and disks in
# WORK_DIR, so a run can go on from where one stopped):
#
#   bootstrap  zimaos-bootstrap-qemu.sh TEST_IMG IMAGE WORK_DIR PORT, unchanged
#              (its own three boots: the install, then two ZimaOS boots); it
#              must PASS.  Its disk (internal.qcow2, serial BKOZIMATEST), its
#              NVRAM (vars.fd), keys, stick and drive are this run's source
#              machine.  DISK_DIR goes through to it.
#   offline    rescue-offline: the stick, the source, the target (blank, 32
#              GiB, serial BKOZIMARESTORE) and the drive: the branch's
#              bko-holt staged; `bko-holt dump --disk` of the source (no
#              refusal, offline, the eight partitions, p1-p7 raw); the backup
#              as BackShot1's (the dump's backup_sources mounted at a tree by
#              their hints, `bko-holt rawpart-stage` onto the drive bound at
#              .bko-holt/rawpart, `rustic-bko backup --set-atime yes
#              --as-path /mnt/bko-zr-src` into the drive's repository, made
#              anew, `check --read-data`; load restores each run's own
#              snapshot, by its ID); the source
#              recorded (p1-p7 SHA-256, GPT, grubenv, fsmeta of p7 and p8
#              read-only, .etc-state's generations, the host name, the
#              first-boot hostname helper's log); then load's plan with the
#              source still attached must refuse (exit 4: the source isn't a
#              target and carries ZimaOS's fixed PARTUUIDs, holt's
#              host_problems), the target left blank.
#              rescue-restore-offline: the stick, the target and the drive,
#              the source detached as that refusal says: load's plan (exit
#              0, touching neither the stick nor the drive), then `load
#              --through close --commit`; then, before the restored disk's
#              first boot: p1-p7 byte for byte the source's (SHA-256: p1 and
#              p7 raw offline), the GPT the source's, fsmeta of p7 and p8
#              held to the source's by `zimaos-judge.py fs` (only work_etc's
#              contents and load's log on p8 may differ), one NVRAM entry
#              ZimaOS, first in BootOrder.
#              restored-offline: the target alone, from NVRAM (restored_checks
#              below), no /etc rebuild (.etc-state's generations the source's).
#   live       source-live: the source and the drive (ZimaOS mounts it at
#              /run/bko-zr/drive): once slot A is marked good, /etc recorded
#              (fsmeta through a read-only bind); then zr.sh live: /mnt/boot
#              remounted read-only, `bko-holt dump --only-disk` (live, no
#              refusal), the backup into the offline run's repository (p7
#              and p8 bound read-only from where ZimaOS mounts them, p1-p6
#              staged raw), the tree recorded by
#              fsmeta right before and right after it, p1-p6's SHA-256 while
#              /mnt/boot is read-only, /mnt/boot read-write again.
#              rescue-restore-live: the stick, the target (holding the
#              offline restore: --erase) and the drive: plan, `load --through
#              close --commit`, p1-p6 the source's, the GPT, fsmeta of p7 and
#              p8 held to the source's by `zimaos-judge.py fs --churn`
#              (what changed on the running source during the backup
#              excused), the NVRAM entry.
#              restored-live: the target alone (restored_checks), with one
#              /etc rebuild expected: .etc-state has a generation the
#              source's hadn't (the upper adopted as a legacy one), and /etc's
#              content held to the source's by `zimaos-judge.py etc`, what
#              a boot itself changes in /etc (restored-offline's /etc against
#              source-live's) excused.
#
#   bs1        BackShot1's ZimaOS lane, by this checkout's driver
#              (backshot1/backshot1) and its scripts, unchanged, as on the
#              A100: one QEMU for the whole phase, ZimaOS (bs1-internal.qcow2
#              over the source, serial BKOZIMATEST, the NVRAM a copy of
#              vars.fd), the stick (no bootindex: the firmware boots NVRAM's
#              BootOrder, and BootNext alone takes it to the stick) and the
#              drive; every reboot is the driver's, hands-free.
#              ZimaOS's first boot (findmnt: does it mount the stick or the
#              drive?  mounts-NAME.txt at each ZimaOS boot); `to-stick
#              --no-drive`, `stage --rescue TOOLS` (HOLT, rustic-bko),
#              `reboot`, `wait-host`; `phase1-offline` (bs1-zimaos live
#              pushed, to-stick, bs1-zimaos backup on the stick, back to
#              ZimaOS by BootNext); round 1, cycle-offline's words one by
#              one: to-stick --no-drive, plan (bs1-restore --plan-only),
#              phase2 (in place, --erase-serial BKOZIMATEST), verify-disk,
#              reboot, wait-host, boot-check, then restored_checks against
#              the run's baseline (zimaos.txt, as verify-disk kept it); round
#              2: `cycle-offline RUN 1 --erase-serial BKOZIMATEST`, the same
#              run again, restored_checks; then the NVRAM's Boot#### count and
#              grubenv's slot keys (A_TRY doesn't build up) as after round 1.
#              What QEMU can't be, faked around the driver only: its ssh and
#              scp go to QEMU's port on 127.0.0.1 (shims in bs1/bin, under
#              timeout), ZimaOS and the stick alike (BS1_HOST=127.0.0.1), so
#              ssh's shim tries no root login while the stick answers there
#              (bs1_setup: on the A100 root@a100.local never reaches the
#              stick, and here each try would count toward its sshd's
#              invalid-user penalty, which shuts every login out); the
#              stick's sweep (find-rescue) pings nothing (ping is true) and
#              reads an ARP table of one line, 127.0.0.1 at the driver's first
#              MAC (BS1_PREFIX=127.0.0); the keys are the bootstrap's
#              (HostKeyAlias bs1-thinkpad), the conf bs1/qemu.conf (host name
#              zimatest, BKOZIMATEST, mybig512).  A driver word that fails is
#              a FAIL; its output is in bs1/NN-WORD.log, its state in
#              bs1/state (BS1_STATE).
#
# restored_checks, on each restored boot: root's SSH by key with the fixed
# host key (the bootstrap's); slot A booted (rauc.slot=A, casaos-system0's
# PARTUUID); no first boot (no systemd.condition-first-boot on the command
# line, casaos-first-boot.service's condition false, the hostname helper's
# log as the source's); the source's host name; grubenv's MACHINE_ID the
# source's, A_OK=1, A_TRY=0 once zimaos-mark-good ran; the firmware booted the
# NVRAM entry load made (BootCurrent, read through efivarfs); sshd enabled
# and active.
#
# Records in WORK_DIR, beside the bootstrap's: offline/, live/ and bs1/ (the dumps,
# plans, load's output, SHA-256s, GPTs, grubenvs, fsmeta records, the
# judges' output), facts-NAME.txt for each ZimaOS boot, console-NAME.log (QEMU's
# serial), screen-NAME-*.png (QMP screendumps: ZimaOS prints nothing on
# serial), qemu-NAME.log, efibootmgr-NAME.txt.  A harness failure (a guest
# that never answers, a stage that couldn't be done) stops the run at once
# (exit 2, "HARNESS:"); a check that fails is a FAIL (exit 1) and the run
# goes on to what still makes sense.  A PASS deletes the disk images (the
# stick's copy, the NVMe disks and bs1's overlay and NVRAM, the drive, the
# bootstrap's decoy) unless KEEP_DISKS=1, and keeps the records; a failure
# keeps everything, for /bkoscratch.  Every ssh to a guest runs under
# timeout; QEMU is waited on by its own PID, never by name.
#
# PORT defaults to 2973, which nothing else uses (the bootstrap phase runs
# on it too).  RUSTIC=FILE: the rustic-bko to stage (default: the stick's).
# DISK_DIR=DIR: the NVMe disks' images there (a cool disk).
# BS1_STEP_LIMIT: seconds for each driver word in bs1 (default 10800).
# ADD_SSH_KEY goes through to the bootstrap.
#
# G3=1: the testbed g3 (GMKtec NucBox G3 Pro) rehearsed, not the A100's
# layout; unset, nothing of this.  PHASES then defaults to "bootstrap bs1"
# (offline and live are refused), both with G3=1; the space is the same
# estimate (256, the bootstrap's and bs1's shares: about 14.6 GiB with that
# IMAGE, the network repository in the place of the drive's), so --reserve
# 20 10:
#
#   cd /mnt/bko-ram && WEAR_TAG=zimaos:g3reh1 ~/backotter-work/cmp-run.sh --reserve 20 10 \
#       env G3=1 ~/backotter-work/zimaos-wt/testvm/realworld/zimaos-restore-qemu.sh TEST_IMG \
#       ~/backotter-work/zimaos-wt/dl/zimaos-x86_64-1.8.1_installer.img \
#       ~/backotter-work/zimaos-wt/holt-out/bko-holt /mnt/bko-ram/zimaos-g3reh1
#
# The machine: the internal disk on SATA (AHCI), serial BKOZIMATEST; one USB
# stick, serial BKOSTICK, whose own partition 4 (ext4, bs1-g3test) is the
# drive; that stick started first at every boot (zimaos-bootstrap-qemu.sh's
# header says how), so each way back to ZimaOS goes through its GRUB, as
# g3.conf's STICK_SWITCH has it.  The conf is g3.conf's keys with these
# values.  The network repository: this host's restic-rest-server (Debian's
# package; needed for G3=1 alone) on 127.0.0.1:REST_PORT (default PORT +
# 10000), which the guest reaches as 10.0.2.2, its data, its login (bs1) and
# a random password in WORK_DIR/rest; started by this run, stopped by its PID
# when this script ends, however it does (and by the kernel, setpriv
# --pdeathsig, should this script be killed).
#
# The steps (g3_run): ZimaOS up; to-stick --no-drive, stage --rescue with a
# wrong rest-password, reboot; phase1-offline, which must stop at its check
# of the server's login with nothing made; stage again with the right one;
# phase1-offline; a plain `systemctl reboot` on ZimaOS; round 1 word by word,
# round 2 by cycle-offline, as bs1's; the stick once more; ZimaOS a last time,
# where partition 4, brought back by hand, must go away again unmounted, and
# drive-guard must fail once it is mounted by hand.  What fails it
# (exit 1), beside all bs1's checks:
#   - at any ZimaOS boot (the bootstrap's two as well), partition 4 in the
#     kernel at any look, or not in the stick's own table; mounted in any
#     process's mount namespace, or even for a moment by the kernel's log (the
#     driver's drive-guard would have unmounted it); or a look that read no
#     kernel log or no mounts.  Looked at every 5 s from the end of startup
#     until the machine is up G3_WATCH s (default 120): rehearsal 5
#     (2026-12-13, nothing hidden) had partitions 1-3 mounted by the end of
#     startup at all its five boots, ~30-40 s after the restart: three times
#     that.  Partitions 1-3 are mounted by ZimaOS, and only listed;
#   - at any of them, the seed's helper not having taken partition 4 away, or
#     one of the automounter's two units not active or without its drop-in;
#   - partition 4 added back to the kernel (partx -a, partprobe) staying
#     there, or mounted by then, however shortly (g3_readd);
#   - the stick's GRUB not seen leaving for the internal disk (the serial
#     console) at any ZimaOS boot, which would mean the switch wasn't tried;
#   - the sentinel run on partition 4 (planted by the bootstrap, before
#     ZimaOS first ran) other than g3-sentinel.txt, at round 1 and at the end;
#   - the run's repository not on the REST server, a repo directory on the
#     drive, repo-url other than BACKUP_REPO/RUN;
#   - no whole copy of the run on the controller (its password, repo-url and
#     PHASE1_OK) at the moment the driver restarts the stick after phase 1
#     (the ssh shim notes it: bs1/g3-restarts.txt);
#   - ZimaOS not back after its own plain restart;
#   - the driver's guard passing without having shown partition 4 hidden,
#     passing with it mounted, or passing later in that boot;
#   - the REST password or a run's in any log or record here (but for rest/,
#     the keys/ and the runs' repo-password), or in the run's own directory
#     on partition 4.
# Facts only, no check: ZimaOS's lsblk serial of the SATA disk and its
# vpd_pg80, avahi-daemon, the host name, the automounter's state
# (bs1/g3-facts-NAME.txt).
#
# What it can't show: g3's own firmware (OVMF runs the stick as a SysPrep
# entry, so BootCurrent isn't set on the stick, and after GRUB's exit it goes
# to BootNext, then BootOrder; g3's firmware has the stick first in its own
# order and entries of its own), g3's disk, stick, network and mDNS, and the
# real REST server.
#
# Prints PASS and exits 0 if all of that held.

# shellcheck disable=SC2016,SC2029  # strings expanded on the guest, by design
set -euo pipefail
IMG=${1:?usage: zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]}
IMAGE=${2:?usage: zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]}
HOLT=${3:?usage: zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]}
W=${4:?usage: zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]}
PORT=${5:-2973}
G3=${G3:-}
[[ -z $G3 ]] || PHASES=${PHASES:-bootstrap bs1}
PHASES=${PHASES:-bootstrap offline bs1}
HERE=$(cd "$(dirname "$0")" && pwd)
TESTVM=$(dirname "$HERE")
FSMETA=$TESTVM/compare/fsmeta.py
ZJUDGE=$HERE/zimaos-judge.py      # this rehearsal's judges (not judge.py: a HoltTest key input)
OVMF=/usr/share/OVMF
SERIAL=BKOZIMATEST TSERIAL=BKOZIMARESTORE SIZE=32G
SYSTEM0=8d3d53e3-6d49-4c38-8349-aff6859e82fd    # casaos-system0's fixed partition GUID
BIG=mybig512 BIG_GIB=40            # the bootstrap's fake mybig512: its XFS partition's size (GiB)
B=/mnt/bs1-backup                 # where the stick has the drive, as the bootstrap's
ZD=/run/bko-zr/drive              # where ZimaOS has it (its / is a read-only squashfs)
SUB=backshot1/zimaos-restore      # this rehearsal's directory on the drive
DRIVER=$HERE/backshot1/backshot1  # BackShot1's driver (the bs1 phase), this checkout's
ZHOST=zimatest                    # zimaos-bootstrap-qemu.sh's HOST: bs1.conf's SOURCE_HOST
STICK_SERIAL=BKOSTICK              # G3: the stick's (the conf's STICK_SERIAL)
G3_STICK_GIB=40                   # G3: its size, as the bootstrap's
G3_RUN=sentinel-1.0-20260101-000000    # G3: the bootstrap's planted run
G3_WATCH=${G3_WATCH:-120}         # G3: ZimaOS's mounts are watched until it is up this long
if [[ -n $G3 ]]; then
    BIG=bs1-g3test
    REST_PORT=${REST_PORT:-$((PORT + 10000))}       # the REST server's
    REST_URL=http://bs1@10.0.2.2:$REST_PORT/bs1     # it, from the guest (slirp's name for this host)
fi
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "zimaos-restore-qemu: HARNESS: $*" >&2; exit 2; }
# room DIR MIB WHAT [FILE...]: DIR's filesystem has MIB free, or a harness
# stop; the FILEs there (an earlier run's, which this one replaces) count as free.
room() {
    local free old=0
    free=$(df -Pk "$1" | awk 'NR == 2 { print int($4 / 1024) }')
    [[ $free =~ ^[0-9]+$ ]] || die "can't read df of $1"
    if (($# > 3)); then old=$(du -ck "${@:4}" 2>/dev/null | awk 'END { print int($1 / 1024) }') || true; fi
    ((free + ${old:-0} >= $2)) || die "$1's filesystem has $free MiB free (+${old:-0} of an earlier run's), and $3 needs $2 MiB (the header's estimate)"
}
# mib FILE: FILE's size in MiB, rounded up.
mib() { echo $(( ($(stat -Lc %s "$1") + 1048575) / 1048576 )); }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
has() { [[ " $PHASES " == *" $1 "* ]]; }

for p in $PHASES; do
    case $p in bootstrap|offline|live|bs1) ;; *) echo "PHASES: bootstrap, offline, live and bs1, not $p" >&2; exit 2 ;; esac
done
case $G3 in ''|1) ;; *) die "G3 is 1 or unset, not \"$G3\"" ;; esac
if [[ -n $G3 ]]; then
    if has offline || has live; then die "G3=1 has the phases bootstrap and bs1 only, not PHASES=\"$PHASES\""; fi
    [[ $G3_WATCH =~ ^[1-9][0-9]*$ && $REST_PORT =~ ^[1-9][0-9]*$ ]] || die "G3_WATCH and REST_PORT are numbers, not \"$G3_WATCH\" and \"$REST_PORT\""
fi
mkdir -p "$W"
W=$(cd "$W" && pwd)
[[ -s $IMG ]] || die "no $IMG"
[[ -f $HOLT && -x $HOLT ]] || die "no bko-holt at $HOLT (the header says how to build it)"
[[ -z ${RUSTIC:-} || -x $RUSTIC ]] || die "RUSTIC=$RUSTIC isn't an executable file"
[[ -r $FSMETA && -r $ZJUDGE && -r $TESTVM/holttest1d/judge.py ]] || die "no $FSMETA, $ZJUDGE or $TESTVM/holttest1d/judge.py (whose helpers it reads)"
D=${DISK_DIR:-$W}
mkdir -p "$D"
D=$(cd "$D" && pwd)
INTERNAL=$D/internal.qcow2 TARGET=$D/target.qcow2 STICK=$W/stick-restore.qcow2
BS1SRC=$D/bs1-internal.qcow2 BS1VARS=$W/bs1-vars.fd VARS=$W/vars.fd
K=$W/keys
IMG=$(realpath "$IMG")
[[ "$IMG$W$D" != *,* ]] || die "a comma in $IMG, $W or $D (QEMU's option syntax)"
# bs1: the driver, libarchive's tar for its stage (tar_tree), and the MAC
# its find-rescue looks for (the first of its USB_MACS), for the ARP shim.
if has bs1; then
    [[ -x $DRIVER ]] || die "no BackShot1 driver at $DRIVER"
    tar --version 2>/dev/null | grep -q bsdtar || command -v bsdtar >/dev/null ||
        die "the bs1 phase needs libarchive's tar (bsdtar) here, for the driver's stage: apt-get install -y libarchive-tools"
    MAC=$(sed -n 's/^USB_MACS="\([0-9a-f:]\{17\}\)[ "].*/\1/p' "$DRIVER")
    [[ -n $MAC ]] || die "can't read the driver's first MAC (USB_MACS=) in $DRIVER"
fi
if [[ -n $G3 ]] && has bs1; then
    for t in restic-rest-server setpriv; do type -P "$t" >/dev/null || die "G3=1 needs $t here"; done
    python3 -I -c 'import socket, sys; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1])))' "$REST_PORT" 2>/dev/null ||
        die "port $REST_PORT on 127.0.0.1 is taken (REST_PORT=, the REST server's)"
fi
# The header's estimate (MiB) for the phases run: WORK_DIR's and the NVMe
# disks', and the files they replace.
need_w=256 need_d=0 old_w=("$STICK") old_d=()
if has bootstrap; then
    [[ -s $IMAGE ]] || die "no $IMAGE (the bootstrap phase needs the installer image)"
    need_w=$((need_w + 512 + $(mib "$IMAGE") + 512)) need_d=$((need_d + 3072))
    old_w+=("$W/stick.img" "$W/stick-key.qcow2" "$W/stick.qcow2" "$W/$BIG.raw" "$W/decoy.raw") old_d+=("$INTERNAL")
fi
if has offline || has live || has bs1; then need_w=$((need_w + 512 + 512)); fi
if has offline; then need_w=$((need_w + 2048 + 2048 + 128)) need_d=$((need_d + 3072)) old_d+=("$TARGET"); fi
if has live; then need_w=$((need_w + 2048 + 512 + 128)) need_d=$((need_d + 1024)); fi
# bs1's overlay takes the target's room when bs1 deletes it (the offline
# phase's, passed; never with KEEP_DISKS=1).
if has bs1; then
    need_w=$((need_w + 2048 + 2048 + 256 + 256 + 128)) old_w+=("$BS1VARS") old_d+=("$BS1SRC")
    if [[ ${KEEP_DISKS:-} == 1 ]] || ! has offline; then need_d=$((need_d + 3072)); fi
    if [[ ${KEEP_DISKS:-} != 1 ]] && ! has offline; then old_d+=("$TARGET"); fi
fi
if [[ $(stat -c %d "$W") == "$(stat -c %d "$D")" ]]; then
    room "$W" $((need_w + need_d)) "PHASES=\"$PHASES\"" "${old_w[@]}" ${old_d[@]+"${old_d[@]}"}
else
    room "$W" "$need_w" "PHASES=\"$PHASES\" in WORK_DIR" "${old_w[@]}"
    room "$D" "$need_d" "PHASES=\"$PHASES\"'s NVMe disks (DISK_DIR)" ${old_d[@]+"${old_d[@]}"}
fi

if has bootstrap; then
    echo "== bootstrap: zimaos-bootstrap-qemu.sh (bootstrap-qemu.log)"
    set +e
    G3=$G3 DISK_DIR=$D bash "$HERE/zimaos-bootstrap-qemu.sh" "$IMG" "$IMAGE" "$W" "$PORT" >"$W/bootstrap-qemu.log" 2>&1
    rc=$?
    set -e
    grep -E '^(==|  FAIL|PASS|FAILED)' "$W/bootstrap-qemu.log" | tail -n 20 || true
    [[ $rc == 0 && $(tail -n 1 "$W/bootstrap-qemu.log") == PASS ]] ||
        { echo "FAILED: the bootstrap rehearsal (exit $rc; bootstrap-qemu.log)"; exit 1; }
fi
BIG_IMG=$W/$BIG.raw
[[ -z $G3 ]] || BIG_IMG=$W/stick.qcow2    # the drive is on the stick
for f in "$INTERNAL" "$W/vars.fd" "$W/stick-key.qcow2" "$BIG_IMG" "$K/id_ed25519" "$K/known_hosts" "$K/ssh_host_ed25519_key.pub"; do
    [[ -s $f ]] || die "no $f: run the bootstrap phase first (PHASES)"
done
if [[ -n $G3 ]]; then
    [[ -s $W/g3-sentinel.txt && $(qemu-img info -U --output=json "$W/stick.qcow2" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["virtual-size"])') == $((G3_STICK_GIB << 30)) ]] ||
        die "$W/stick.qcow2 isn't a G3=1 bootstrap's: run that phase again (PHASES) with G3=1"
fi
if has bs1; then
    for f in "$K/id_ed25519.pub" "$K/ssh_host_ed25519_key"; do [[ -s $f ]] || die "no $f: run the bootstrap phase first (PHASES)"; done
    # The header's drive: bs1-zimaos backup asks for ~28 GiB free on it.
    big=$(stat -c %s "$W/$BIG.raw" 2>/dev/null) || true
    [[ -n $G3 ]] || ((big >= BIG_GIB << 30)) ||
        die "the fake $BIG is $((big >> 20)) MiB, and bs1-zimaos backup asks for ~28 GiB free on it (p1-p7 twice at their full size, and p8's in use): run the bootstrap phase again (PHASES), which makes it $BIG_GIB GiB, sparse"
fi
# The bootstrap's stick (its key, over TEST_IMG), under an overlay of this run's own.
[[ $(qemu-img info -U --output=json "$W/stick-key.qcow2" | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("full-backing-filename", ""))') == "$IMG" ]] ||
    die "$W/stick-key.qcow2 isn't over $IMG: give the TEST_IMG the bootstrap phase had, or run it again (PHASES)"
rm -f "$STICK"
qemu-img create -q -f qcow2 -F qcow2 -b "$W/stick-key.qcow2" "$STICK" 16G
# G3: over the bootstrap's own stick, which has partition 4 and the switch.
[[ -z $G3 ]] || { rm -f "$STICK"; qemu-img create -q -f qcow2 -F qcow2 -b "$W/stick.qcow2" "$STICK"; }
mkdir -p "$W/offline" "$W/live"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=zimaos-bootstrap-qemu -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
# on USER CMD...: CMD over ssh, cut off after ON_TIMEOUT s (default 900;
# ssh to a slirp guest always goes under timeout).
on() { local who=$1; shift; timeout --foreground "${ON_TIMEOUT:-900}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }
# as USER CMD: CMD as root (sudo -n on the stick, as backotter; ZimaOS's root as it is).
as() { if [[ $1 == backotter ]]; then on backotter "sudo -n bash -c $(printf %q "$2")"; else on root "$2"; fi; }
# put USER FILE PATH MODE: FILE at PATH (root's), through ssh's stdin.
put() { ON_TIMEOUT=3600 as "$1" "umask 077 && mkdir -p \"\$(dirname $3)\" && cat >$3 && chmod $4 $3" <"$2"; }
# pull USER PATH FILE: PATH (as root) into FILE.
pull() { as "$1" "cat $2" >"$3"; }

qemu_pid=
vm() {      # vm NAME ATTACH...: QEMU in the background; ATTACH: stick, src, tgt, drive, bs1src, g3src (on SATA), bs1stick
    # Zeroes written allocate nothing (the header): every disk with these.
    local n=$1 a d=() z=discard=unmap,detect-zeroes=unmap
    shift
    for a in "$@"; do
        case $a in
        stick) d+=(-drive "if=none,id=stick,format=qcow2,file=$STICK,$z" -device "usb-storage,bus=usb.0,drive=stick,bootindex=1") ;;
        src) d+=(-drive "if=none,id=src,format=qcow2,file=$INTERNAL,$z" -device "nvme,drive=src,serial=$SERIAL") ;;
        tgt) d+=(-drive "if=none,id=tgt,format=qcow2,file=$TARGET,$z" -device "nvme,drive=tgt,serial=$TSERIAL") ;;
        drive) d+=(-drive "if=none,id=big,format=raw,file=$W/$BIG.raw,$z" -device "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512") ;;
        # bs1: the source's overlay, and the stick plugged in but not first
        # to boot (BootNext takes the machine there, as on the A100).
        bs1src) d+=(-drive "if=none,id=src,format=qcow2,file=$BS1SRC,$z" -device "nvme,drive=src,serial=$SERIAL") ;;
        g3src) d+=(-drive "if=none,id=src,format=qcow2,file=$BS1SRC,$z" -device "ide-hd,bus=ide.0,drive=src,serial=$SERIAL") ;;
        bs1stick) d+=(-drive "if=none,id=stick,format=qcow2,file=$STICK,$z" -device "usb-storage,bus=usb.0,drive=stick,serial=BKOSTICK") ;;
        *) die "vm: no attachment $a" ;;
        esac
    done
    # Secure Boot's firmware with an empty store (off, but supported), and
    # the bootstrap's NVRAM (VARS; bs1's copy of it in bs1): one machine throughout.
    # shellcheck disable=SC2054  # QEMU's own commas
    local fw=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.secboot.fd")
    rm -f "$W/qmp-$n.sock"
    qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 8192 -display none \
        -qmp "unix:$W/qmp-$n.sock,server,nowait" \
        "${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$VARS" \
        -device qemu-xhci,id=usb -device virtio-rng-pci "${d[@]}" \
        -netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device virtio-net-pci,netdev=n \
        -serial "file:$W/console-$n.log" </dev/null >"$W/qemu-$n.log" 2>&1 &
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
# vm_kill: this QEMU surely gone (TERM, then KILL) and reaped, its
# screendumps stopped.
vm_kill() {
    shots_stop
    [[ -n $qemu_pid ]] || return 0
    if kill -0 "$qemu_pid" 2>/dev/null; then
        kill "$qemu_pid" 2>/dev/null || true
        for _ in $(seq 10); do kill -0 "$qemu_pid" 2>/dev/null || break; sleep 1; done
        kill -9 "$qemu_pid" 2>/dev/null || true
    fi
    wait "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
# shot NAME TAG: the screen as WORK_DIR/screen-NAME-TAG.png, through QMP;
# shots NAME SECONDS...: one after each (in the background).
shot() {
    python3 -I - "$W/qmp-$1.sock" "$W/screen-$1-$2.png" <<'PY' >/dev/null 2>&1 || true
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
trap 'vm_kill' EXIT

# ZR: zr.sh, the guest side (bash, as root, on the stick or on ZimaOS), put
# on the drive at $SUB/zr.sh and run as ZR_DRIVE=MOUNT bash .../zr.sh STEP
# ARGS.  Every bko-holt it runs is $BIN's, the branch's; each step prints
# ZR- lines the host checks, and leaves its records in the run's directory
# (RUN: $SUB/offline or $SUB/live).
ZR=$(cat <<'EOS'
set -uo pipefail
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
D=${ZR_DRIVE:?ZR_DRIVE: where the drive is mounted}
X=$D/backshot1/zimaos-restore
BIN=$X/bin
SNAP=/mnt/bko-zr-src
Z=/run/bko-zr
TREE=$Z/tree
REC=$Z/rec
die() { echo "zr: $*" >&2; exit 1; }
must() { "$@" || die "failed ($?): $*"; }
# disk SERIAL: the kernel name of the one whole disk with that serial.
disk() {
    local n
    n=$(lsblk -dnro NAME,SERIAL | awk -v s="$1" '$2 == s { print $1 }')
    [[ -n $n && $(grep -c . <<<"$n") == 1 ]] || die "not exactly one disk with serial $1: ${n:-none}"
    echo "$n"
}
part() { case $1 in *[0-9]) echo "/dev/${1}p$2" ;; *) echo "/dev/$1$2" ;; esac; }
# The drive's one repository, $X/repo: the offline run makes it, the live
# run backs up into it too (p1-p6, the same bytes, stored once), each run's
# own snapshot named by its ID (RUN/snapshot-id).
rustic() { "$BIN/rustic-bko" -r "$X/repo" --password-file "$X/repo-password" --no-progress --no-cache "$@"; }
summary() {     # summary LAYOUT: the dump's ZimaOS facts, one ZR-DUMP line
    python3 -I - "$1" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
z = (d.get("boot") or {}).get("zimaos") or {}
src = d.get("storage", {}).get("backup_sources") or []
raw = [s for s in src if s.get("fstype") == "raw"]
print("ZR-DUMP live=%s refusals=%d warnings=%s disk=%s slot=%s parts=%d raw=%d sources=%s" % (
    str(z.get("live")).lower(), len(z.get("refusals") or []), ",".join(z.get("warning_codes") or []) or "-",
    z.get("disk"), z.get("slot"), len(z.get("partitions") or []), len(raw),
    ",".join(s.get("path", "?") for s in src if s.get("fstype") != "raw") or "-"))
for r in z.get("refusals") or []:
    print("ZR-REFUSAL " + r)
PY
}
# sources LAYOUT: storage.backup_sources, one per line: PATH FROM DEVICE
# FSTYPE OPTIONS MID (tab-separated; FROM "-" for none; MID the hint's
# command's words between "bko-holt" and its mount point, \x1f-joined, or "-").
sources() {
    python3 -I - "$1" <<'PY'
import json, sys
for s in json.load(open(sys.argv[1]))["storage"].get("backup_sources") or []:
    if s.get("fstype") == "raw":
        continue
    m = s.get("mount") or {}
    c = m.get("command")
    if c is not None and not (isinstance(c, list) and len(c) >= 3 and c[0] == "bko-holt"):
        sys.exit("%s: a mount command this rehearsal can't run: %r" % (s["path"], c))
    print("\t".join([s["path"], s.get("from") or "-", m.get("device") or s.get("source") or "-",
                     m.get("fstype") or s.get("fstype") or "-", m.get("options") or "ro",
                     "\x1f".join(c[1:-1]) if c else "-"]))
PY
}
# tree LAYOUT: the backup's tree at $TREE, read-only throughout (a tmpfs, the
# dump's sources each bound read-only from where ZimaOS has it, or mounted
# by its hint: bko-holt ro-mount), each mount private, as bs1-common's
# make_tree; nothing read through it moves an atime.
tree() {
    local list path from dev fs opts mid w
    list=$(sources "$1") || die "can't read the backup sources in $1"
    [[ -n $list ]] || die "the dump has no backup sources"
    mkdir -p "$TREE"
    must mount -t tmpfs -o mode=755 bko-zr-tree "$TREE"
    must mount --make-private "$TREE"
    while IFS=$'\t' read -r path from dev fs opts mid; do
        [[ -n $path ]] || continue
        mkdir -p "$TREE$path" || die "can't make $TREE$path"
        if [[ $from != - ]]; then
            must mount --bind "$from" "$TREE$path"
            must mount --make-private "$TREE$path"
            must mount -o remount,bind,ro "$TREE$path"
        elif [[ $mid != - ]]; then
            IFS=$'\x1f' read -ra w <<<"$mid"
            must "$BIN/bko-holt" "${w[@]}" "$TREE$path"
        else
            must mount -t "$fs" -o "$opts" "$dev" "$TREE$path"
        fi
        echo "ZR-TREE $path $(findmnt -no SOURCE,FSTYPE,OPTIONS "$TREE$path" | tr ' ' ',')"
    done <<<"$list"
}
drop_tree() {
    if findmnt -rn "$TREE" >/dev/null; then umount -R "$TREE" || umount -R -l "$TREE"; fi
    rmdir "$TREE" 2>/dev/null
    rm -rf "$RUN/stage"
    sync
}
# stage LAYOUT: bko-holt rawpart-stage onto the drive, bound read-only at
# $TREE/.bko-holt/rawpart (bs1-common's rawpart_stage).
stage() {
    rm -rf "$RUN/stage"
    "$BIN/bko-holt" rawpart-stage "$1" "$RUN/stage" >"$RUN/rawpart-stage.txt" 2>"$RUN/rawpart-stage.err" ||
        die "bko-holt rawpart-stage: $(tail -n 1 "$RUN/rawpart-stage.err")"
    echo "ZR-STAGED $(grep -c . "$RUN/rawpart-stage.txt") $(du -sh "$RUN/stage" | cut -f1)"
    mkdir -p "$TREE/.bko-holt/rawpart"
    must mount --bind "$RUN/stage" "$TREE/.bko-holt/rawpart"
    must mount --make-private "$TREE/.bko-holt/rawpart"
    must mount -o remount,bind,ro "$TREE/.bko-holt/rawpart"
}
# backup new|add: the tree into the repository, made anew (new: the
# offline run) or as it is (add: the live run; made if there is none), the
# snapshot's ID into RUN/snapshot-id.
backup() {
    local id
    rm -f "$RUN/snapshot-id"
    : >"$RUN/backup.log"
    if [[ $1 == new || ! -d $X/repo || ! -s $X/repo-password ]]; then
        rm -rf "$X/repo"
        (umask 077; head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$X/repo-password") || die "can't write the password"
        must rustic init >>"$RUN/backup.log" 2>&1
    fi
    rustic backup --json --set-atime yes --as-path "$SNAP" "$TREE" >"$RUN/backup.json" 2>>"$RUN/backup.log" || die "rustic-bko backup ($RUN/backup.log)"
    id=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["id"])' "$RUN/backup.json" 2>>"$RUN/backup.log")
    [[ $id =~ ^[0-9a-f]{64}$ ]] || die "no snapshot ID in $RUN/backup.json"
    echo "$id" >"$RUN/snapshot-id"
    rustic snapshots >>"$RUN/backup.log" 2>&1
    echo "ZR-BACKUP ${id:0:8} $(du -sh "$X/repo" | cut -f1)"
}
# record_disk NAME DISK: RUN/NAME-sha.txt (p1-p7's SHA-256, read before
# anything mounts them) and RUN/NAME-gpt.txt (sgdisk -i of each of the eight).
record_disk() {
    local i
    for i in 1 2 3 4 5 6 7; do
        echo "p$i $(sha256sum <"$(part "$2" $i)" | cut -d' ' -f1)"
    done >"$RUN/$1-sha.txt" || die "can't hash $2's partitions"
    for i in 1 2 3 4 5 6 7 8; do
        sgdisk -i "$i" "/dev/$2" | grep -E '^(Partition GUID code|Partition unique GUID|First sector|Last sector|Partition name):' |
            sed -e 's/ (.*//' -e "s/^/p$i /"
    done >"$RUN/$1-gpt.txt" || die "can't read $2's GPT"
}
# state NAME OVERLAY DATA: zimaos-etc-overlay's generations and state.json,
# the host name and the hostname helper's log, from p7 at OVERLAY and p8 at
# DATA.
state() {
    { ls -1 "$2/.etc-state/generations" 2>/dev/null || true; } >"$RUN/$1-generations.txt"
    cat "$2/.etc-state/state.json" >"$RUN/$1-state.json" 2>/dev/null
    cat "$2/upper_etc/hostname" >"$RUN/$1-hostname.txt" 2>/dev/null
    grep -c 'BackShot1: hostname set' "$3/.log/icewhale/first-boot-hostname.log" >"$RUN/$1-helper.txt" 2>/dev/null
    echo "ZR-STATE $1 generations=$(grep -c . "$RUN/$1-generations.txt") host=$(cat "$RUN/$1-hostname.txt" 2>/dev/null) helper=$(cat "$RUN/$1-helper.txt" 2>/dev/null)"
}
# record NAME DISK: DISK (not mounted, ZimaOS off) as the rescue sees it:
# record_disk, grubenv (p1 mounted read-only), then p7 and p8 by bko-holt
# ro-mount at $REC/mnt/overlay and $REC/var/lib/casaos_data, fsmeta's
# record of them (RUN/NAME-fsmeta.json) and state; all unmounted after.
record() {
    local n=$1 d=$2
    ! findmnt -rno SOURCE | grep -q "^/dev/$d" || die "something of /dev/$d is mounted"
    record_disk "$n" "$d"
    mkdir -p "$Z/p1"
    must mount -t vfat -o ro "$(part "$d" 1)" "$Z/p1"
    grep -a -E '^[A-Z_]+=' "$Z/p1/EFI/BOOT/grubenv" >"$RUN/$n-grubenv.txt"
    umount "$Z/p1"; rmdir "$Z/p1"
    mkdir -p "$REC"
    must mount -t tmpfs -o mode=755 bko-zr-rec "$REC"
    must mount --make-private "$REC"
    mkdir -p "$REC/mnt/overlay" "$REC/var/lib/casaos_data"
    must "$BIN/bko-holt" ro-mount -t ext4 "$(part "$d" 7)" "$REC/mnt/overlay"
    must "$BIN/bko-holt" ro-mount -t ext4 "$(part "$d" 8)" "$REC/var/lib/casaos_data"
    python3 -I "$BIN/fsmeta.py" record "$REC" "$RUN/$n-fsmeta.json" >"$RUN/$n-fsmeta.log" 2>&1 || { umount -R "$REC"; die "fsmeta.py record ($RUN/$n-fsmeta.log)"; }
    state "$n" "$REC/mnt/overlay" "$REC/var/lib/casaos_data"
    umount -R "$REC" || umount -R -l "$REC"
    rmdir "$REC"
    echo "ZR-RECORDED $n $d"
}
loadcmd() {     # loadcmd SRCNAME TGT: the load command line, as bs1-restore's (its latest: this run's snapshot)
    local id
    id=$(cat "$RUN/snapshot-id" 2>/dev/null)
    [[ $id =~ ^[0-9a-f]{64}$ ]] || die "no snapshot ID in $RUN/snapshot-id (the run's backup)"
    LOAD=("$BIN/bko-holt" load "$RUN/layout.json" --map "$1=/dev/$2" --erase "/dev/$2" --only-disk "$2"
          --repo "$X/repo" --password-file "$X/repo-password" --snapshot "$id:$SNAP" --archiver "$BIN/rustic-bko")
}

STEP=${1:?step}; shift
RUN=$X/${1:?run}; shift
case $STEP in
disks)      # disks RUN SERIAL...: each one's kernel name
    for s in "$@"; do n=$(disk "$s") || exit 1; echo "ZR-DISK $s $n"; done ;;
offline)    # offline RUN SERIAL: dump --disk of that disk, then the backup
    src=$(disk "$1") || exit 1
    mkdir -p "$RUN"
    "$BIN/bko-holt" --version >"$RUN/holt-version.txt" 2>&1
    rc=0; "$BIN/bko-holt" dump --disk "/dev/$src" >"$RUN/layout.json" 2>"$RUN/dump.err" || rc=$?
    echo "ZR-DUMP-EXIT $rc"
    [[ $rc == 0 ]] || die "bko-holt dump --disk /dev/$src: exit $rc ($(tail -n 1 "$RUN/dump.err"))"
    summary "$RUN/layout.json"
    trap drop_tree EXIT
    tree "$RUN/layout.json"
    stage "$RUN/layout.json"
    backup new
    drop_tree; trap - EXIT
    must rustic check --read-data >"$RUN/check.log" 2>&1
    echo "ZR-OFFLINE-OK $src" ;;
live)       # live RUN DISK: on the running ZimaOS: dump, records, backup
    d=$1
    mkdir -p "$RUN"
    "$BIN/bko-holt" --version >"$RUN/holt-version.txt" 2>&1
    # /mnt/boot (p1) read-only for the run, back after (decision 3).
    findmnt -no OPTIONS /mnt/boot >"$RUN/boot-options.txt"
    must mount -o remount,ro /mnt/boot
    trap 'drop_tree; mount -o remount,rw /mnt/boot' EXIT
    rc=0; "$BIN/bko-holt" dump --only-disk "$d" >"$RUN/layout.json" 2>"$RUN/dump.err" || rc=$?
    echo "ZR-DUMP-EXIT $rc"
    [[ $rc == 0 ]] || die "bko-holt dump --only-disk $d: exit $rc ($(tail -n 1 "$RUN/dump.err"))"
    summary "$RUN/layout.json"
    record_disk src "$d"
    grep -a -E '^[A-Z_]+=' /mnt/boot/EFI/BOOT/grubenv >"$RUN/src-grubenv.txt"
    state src /mnt/overlay /var/lib/casaos_data
    tree "$RUN/layout.json"
    stage "$RUN/layout.json"
    python3 -I "$BIN/fsmeta.py" record "$TREE" "$RUN/src-fsmeta.json" --skip .bko-holt >"$RUN/src-fsmeta.log" 2>&1 || die "fsmeta.py record ($RUN/src-fsmeta.log)"
    backup add
    python3 -I "$BIN/fsmeta.py" record "$TREE" "$RUN/src-fsmeta-after.json" --skip .bko-holt >>"$RUN/src-fsmeta.log" 2>&1 || die "fsmeta.py record, after ($RUN/src-fsmeta.log)"
    drop_tree
    must mount -o remount,rw /mnt/boot
    trap - EXIT
    must rustic check --read-data >"$RUN/check.log" 2>&1
    echo "ZR-LIVE-OK $d" ;;
record)     # record RUN NAME SERIAL
    mkdir -p "$RUN"
    d=$(disk "$2") || exit 1
    record "$1" "$d" ;;
blank)      # blank RUN SERIAL: whether that disk is blank (no table, its first MiB zeros)
    t=$(disk "$1") || exit 1
    if [[ -z $(blkid -p -o value -s PTTYPE "/dev/$t" 2>/dev/null) ]] && cmp -s -n 1048576 /dev/zero "/dev/$t"; then
        echo "ZR-BLANK $t yes"
    else
        echo "ZR-BLANK $t no"
    fi ;;
load)       # load RUN SRCNAME SERIAL MODE NAME: MODE plan, commit or status, into RUN/load-NAME.txt
    tgt=$(disk "$2") || exit 1
    loadcmd "$1" "$tgt"
    case $3 in
    plan) "${LOAD[@]}" >"$RUN/load-$4.txt" 2>&1 ;;
    commit) "${LOAD[@]}" --through close --commit >"$RUN/load-$4.txt" 2>&1 ;;
    status) "${LOAD[@]}" --only status >"$RUN/load-$4.txt" 2>&1 ;;
    *) die "load: plan, commit or status" ;;
    esac
    echo "ZR-LOAD $3 $? $tgt" ;;
*) die "no step $STEP" ;;
esac
EOS
)
# zr USER RUN STEP ARGS...: zr.sh's STEP on the guest, the drive at the
# stick's or ZimaOS's mount point; its output on standard output.
zr() {
    local who=$1 run=$2 step=$3 at=$B
    shift 3
    [[ $who == backotter ]] || at=$ZD
    ON_TIMEOUT=${ZR_TIMEOUT:-7200} as "$who" "ZR_DRIVE=$at bash $at/$SUB/zr.sh $step $run $*"
}
# stage_tools USER: the branch's bko-holt, fsmeta.py, zr.sh and rustic-bko
# (RUSTIC's, else the stick's; on ZimaOS, the one an earlier boot staged)
# on the drive, mounted where USER's system has it.
stage_tools() {
    local who=$1 at=$B
    [[ $who == backotter ]] || at=$ZD
    put "$who" "$HOLT" "$at/$SUB/bin/bko-holt" 755
    put "$who" "$FSMETA" "$at/$SUB/bin/fsmeta.py" 644
    put "$who" <(printf '%s\n' "$ZR") "$at/$SUB/zr.sh" 644
    if [[ -n ${RUSTIC:-} ]]; then
        put "$who" "$RUSTIC" "$at/$SUB/bin/rustic-bko" 755
    elif [[ $who == backotter ]]; then
        on backotter "r=\$(command -v rustic-bko) && sudo -n install -m 755 \"\$r\" $at/$SUB/bin/rustic-bko" ||
            die "the stick has no rustic-bko (give RUSTIC=FILE)"
    else
        as "$who" "test -x $at/$SUB/bin/rustic-bko" || die "no rustic-bko on the drive (give RUSTIC=FILE)"
    fi
    as "$who" "sync; cd $at/$SUB/bin && sha256sum bko-holt rustic-bko fsmeta.py && ./bko-holt --version && ./rustic-bko --version" >>"$W/tools.txt" 2>&1 ||
        die "the staged tools don't run (tools.txt)"
    # The branch's bko-holt, not an older one: it knows zimaos-check.
    as "$who" "$at/$SUB/bin/bko-holt zimaos-check 2>&1 | grep -q 'usage: bko-holt zimaos-check'" ||
        die "$HOLT has no zimaos-check: not this branch's bko-holt"
}
# rescue NAME ATTACH...: the stick booted with ATTACH, the drive mounted at $B.
rescue() {
    local n=$1; shift
    echo "== $n: the stick, $*"
    vm "$n" stick "$@"
    shots "$n" 20 60 120
    wait_ssh backotter 400 || die "the stick never answered on SSH (console-$n.log)"
    on backotter 'test -f /cdrom/.disk/backotter.json' || die "that isn't the rescue stick"
    on backotter "sudo -n bash -c 'mkdir -p $B && mount LABEL=$BIG $B && mkdir -p $B/$SUB'" || die "couldn't mount the fake $BIG on the stick"
}
rescue_off() {
    as backotter "sync; umount $B" || echo "  (the drive didn't unmount on the stick)"
    vm_off backotter 'sudo -n systemctl poweroff'
}
# has_text FILE TEXT: FILE says TEXT (its lines joined, should one be wrapped).
has_text() { tr -s '\n' ' ' <"$1" | grep -qF -- "$2"; }
# plan_clean PLAN: the plan names no USB disk of the stick's (the stick, the
# drive) but in its comments, bs1-restore's rule: a disk or partition it maps
# to ("# ... -> /dev/X") or a command names.
plan_clean() {
    local d usb
    usb=$(as backotter "lsblk -dnro NAME,TRAN" | awk '$2 == "usb" { print $1 }') || return 1
    [[ -n $usb ]] || return 1
    for d in $usb; do
        ! awk -v re="/dev/$d([0-9]+)?([^a-z0-9]|\$)" '(!/^#/ || /^#   .* -> \/dev\//) && $0 ~ re { f = 1 } END { exit !f }' "$1" || return 1
    done
}
# zr_line FILE KEY: the rest of FILE's first "KEY ..." line.
zr_line() { sed -n "s/^$2 //p" "$1" | head -n 1; }
# efi_entry NAME: efibootmgr -v on the stick into efibootmgr-NAME.txt; the
# number of its ZimaOS entry (the first).
efi_entry() {
    as backotter 'efibootmgr -v' >"$W/efibootmgr-$1.txt" 2>&1 || true
    awk '/^Boot[0-9A-F][0-9A-F][0-9A-F][0-9A-F]\*? ZimaOS[[:space:]]/ { print substr($1, 5, 4); exit }' "$W/efibootmgr-$1.txt"
}
nvram_checks() {     # nvram_checks NAME ENTRY
    check "$1: one NVRAM entry ZimaOS, for \\EFI\\BOOT\\BOOTX64.EFI (Boot${2:-none})" sh -c "test \"\$(grep -cE '^Boot[0-9A-F]{4}\*? ZimaOS' '$W/efibootmgr-$1.txt')\" = 1 && grep -E '^Boot[0-9A-F]{4}\*? ZimaOS' '$W/efibootmgr-$1.txt' | grep -qi 'EFI.BOOT.BOOTX64.EFI'"
    check "$1: the ZimaOS entry is first in BootOrder" grep -q "^BootOrder: ${2:-none}" "$W/efibootmgr-$1.txt"
}
# same_lines A B PATTERN: the lines of files A and B matching PATTERN (ERE) equal, and some.
same_lines() { local a b; a=$(grep -E "$3" "$1" 2>/dev/null) && b=$(grep -E "$3" "$2" 2>/dev/null) && [[ -n $a && $a == "$b" ]]; }
# judge_fs RUN NAME ARGS...: zimaos-judge.py fs on RUN's src and dst records, into RUN/judge-NAME.txt.
judge_fs() {
    local r=$1 n=$2; shift 2
    python3 -I "$ZJUDGE" fs "$FSMETA" "$W/$r/src-fsmeta.json" "$W/$r/dst-fsmeta.json" "$@" >"$W/$r/judge-$n.txt" 2>&1
}

# EFIVARS: sh for ZimaOS, as the bootstrap rehearsal's (it has efibootmgr,
# but efivarfs isn't mounted at boot): efi_mount, and efi_words NAME, the
# global variable NAME's 2-byte words as upper-case hex, one a line.
EFIVARS=$(cat <<'EOF'
efi_mount() {
    if [ -d /sys/firmware/efi ] && ! grep -q '^[^ ]* /sys/firmware/efi/efivars efivarfs ' /proc/mounts; then
        mount -t efivarfs efivarfs /sys/firmware/efi/efivars
    fi
}
efi_bytes() {
    od -An -v -tu1 "$1" 2>/dev/null ||
        LC_ALL=C bash -c "while IFS= read -r -d '' -n 1 c; do printf '%d\n' \"'\$c\"; done" <"$1"
}
efi_words() {
    efi_f=/sys/firmware/efi/efivars/$1-8be4df61-93ca-11d2-aa0d-00e098032b8c
    [ -r "$efi_f" ] || { echo "efi_words: no $efi_f" >&2; return 1; }
    efi_i=0 efi_lo=
    for efi_b in $(efi_bytes "$efi_f"); do
        efi_i=$((efi_i + 1))
        [ "$efi_i" -gt 4 ] || continue
        if [ -z "$efi_lo" ]; then efi_lo=$efi_b; else printf '%02X%02X\n' "$efi_b" "$efi_lo"; efi_lo=; fi
    done
}
EOF
)
GRUBENV=/mnt/boot/EFI/BOOT/grubenv
# facts NAME: what a ZimaOS boot shows, into WORK_DIR/facts-NAME.txt (no check reads it).
facts() {
    on root "$EFIVARS"'
             cat /proc/cmdline; hostname; cat /etc/hostname; grep -E "^(ID|VERSION_ID)=" /etc/os-release
             findmnt -no FSTYPE,OPTIONS /etc; systemctl is-system-running; systemctl --failed --no-legend
             grep -a -E "^[A-Z_]+=" '"$GRUBENV"'; rauc status 2>&1
             systemctl show -p ConditionResult -p ActiveState -p ExecMainStartTimestamp casaos-first-boot.service
             systemctl status --no-pager casaos-first-boot.service casaos-installer.service zimaos-mark-good.service 2>&1 | grep -E "^(●|  *(Loaded|Active):)"
             cat /var/log/icewhale/first-boot-hostname.log 2>&1
             efi_mount; echo "BootCurrent (efivarfs):" $(efi_words BootCurrent); echo "BootOrder (efivarfs):" $(efi_words BootOrder)
             echo "## .etc-state"; ls -la /mnt/overlay /mnt/overlay/.etc-state /mnt/overlay/.etc-state/generations 2>&1
             stat -c "%i %d %n" /mnt/overlay/upper_etc 2>&1; cat /mnt/overlay/.etc-state/state.json 2>&1
             echo "## findmnt"; findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS 2>&1
             echo "## lsblk"; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL,PARTUUID,MOUNTPOINTS 2>&1
             echo "## journal: zimaos-etc-overlay, mark-good"; journalctl -b --no-pager 2>/dev/null | grep -iE "etc-overlay|etc_overlay|legacy|generation|mark-good|mark_good" | tail -n 60' \
        >"$W/facts-$1.txt" 2>&1 || true
}
wait_boot() {     # wait_boot NAME: until systemd's startup is done (the bootstrap's)
    ON_TIMEOUT=900 on root 'systemctl is-system-running --wait' >"$W/boot-$1.txt" 2>&1 || true
    echo "  systemd's startup: $(tail -n 1 "$W/boot-$1.txt")"
}
# marked_good: zimaos-mark-good's mark in grubenv (A_OK=1, A_TRY=0), waited
# for up to 600 s after startup.
marked_good() {
    local end=$((SECONDS + 600))
    while ((SECONDS < end)); do
        on root "grep -aqx A_OK=1 $GRUBENV && grep -aqx A_TRY=0 $GRUBENV" 2>/dev/null && return 0
        sleep 10
    done
    return 1
}
# etc_record FILE: the running ZimaOS's /etc (the merged overlay) by
# fsmeta.py, through a read-only bind, into FILE (the guest's /run only).
etc_record() {
    on root 'cat >/run/bko-zr-fsmeta.py' <"$FSMETA" &&
        on root 'd=/run/bko-zr-etc; mkdir -p $d && mount --bind /etc $d && mount --make-private $d && mount -o remount,bind,ro $d || exit 1
                 rc=0; python3 -I /run/bko-zr-fsmeta.py record $d /run/bko-zr-etc.json >/dev/null || rc=$?
                 umount $d; rmdir $d; exit $rc' &&
        on root 'cat /run/bko-zr-etc.json' >"$1"
}
# restored_checks NAME RUN ENTRY: a restored disk's boot (restored_checks in
# the header), held to RUN's source records.
restored_checks() {
    local n=$1 r=$W/$2 e=$3 mid host helper
    facts "$n"
    mid=$(sed -n 's/^MACHINE_ID=//p' "$r/src-grubenv.txt" 2>/dev/null)
    host=$(cat "$r/src-hostname.txt" 2>/dev/null)
    helper=$(cat "$r/src-helper.txt" 2>/dev/null)
    check "$n: slot A booted (rauc.slot=A, casaos-system0)" on root "grep -qw rauc.slot=A /proc/cmdline && grep -qi 'root=PARTUUID=$SYSTEM0' /proc/cmdline"
    check "$n: no first boot: no systemd.condition-first-boot on the command line" on root "! grep -q systemd.condition-first-boot /proc/cmdline"
    check "$n: no first boot: casaos-first-boot.service's condition false" on root "test \"\$(systemctl show -p ConditionResult --value casaos-first-boot.service)\" = no"
    check "$n: no first boot: the hostname helper logged as on the source (${helper:-?} times)" on root "test \"\$(grep -c 'BackShot1: hostname set' /var/log/icewhale/first-boot-hostname.log)\" = '${helper:-none}'"
    check "$n: the source's host name (${host:-?})" on root "test -n '$host' && test \"\$(hostname)\" = '$host' && test \"\$(cat /etc/hostname)\" = '$host'"
    check "$n: the fixed host key" on root "cmp -s /etc/ssh/ssh_host_ed25519_key.pub - " <"$K/ssh_host_ed25519_key.pub"
    check "$n: sshd enabled and active" on root "systemctl is-enabled -q sshd.service && systemctl is-active -q sshd.service"
    check "$n: grubenv's MACHINE_ID the source's (${mid:0:8}...)" on root "test -n '$mid' && grep -aqx 'MACHINE_ID=$mid' $GRUBENV"
    check "$n: slot A marked good (A_OK=1, A_TRY=0)" marked_good
    check "$n: the firmware booted the entry load made (BootCurrent ${e:-none}, from efivarfs)" on root "$EFIVARS
        efi_mount && test \"\$(efi_words BootCurrent)\" = '${e:-none}'"
    on root 'ls -1 /mnt/overlay/.etc-state/generations' >"$r/restored-generations.txt" 2>&1 || true
    on root 'cat /mnt/overlay/.etc-state/state.json' >"$r/restored-state.json" 2>&1 || true
    on root "grep -a -E '^[A-Z_]+=' $GRUBENV" >"$r/restored-grubenv.txt" 2>&1 || true
    check "$n: B_OK as on the source" same_lines "$r/src-grubenv.txt" "$r/restored-grubenv.txt" '^B_OK='
}

# --- offline ---------------------------------------------------------------
if has offline; then
    rm -f "$TARGET"
    qemu-img create -q -f qcow2 "$TARGET" "$SIZE"
    rescue rescue-offline src tgt drive
    stage_tools backotter
    zr backotter offline disks "$SERIAL" "$TSERIAL" >"$W/offline/disks.txt" 2>&1 || die "couldn't tell the disks apart (offline/disks.txt)"
    src=$(zr_line "$W/offline/disks.txt" "ZR-DISK $SERIAL")
    [[ -n $src ]] || die "no source disk (offline/disks.txt)"
    echo "  source /dev/$src, target /dev/$(zr_line "$W/offline/disks.txt" "ZR-DISK $TSERIAL")"
    t0=$SECONDS
    zr backotter offline offline "$SERIAL" >"$W/offline/offline.txt" 2>&1 || true
    echo "  dump --disk and the backup: $((SECONDS - t0)) s (offline/offline.txt)"
    grep -E '^ZR-|^zr:' "$W/offline/offline.txt" | sed 's/^/    /'
    for f in layout.json dump.err holt-version.txt rawpart-stage.txt backup.log check.log; do pull backotter "$B/$SUB/offline/$f" "$W/offline/$f" 2>/dev/null || true; done
    check "offline: bko-holt dump --disk exits 0" grep -qx 'ZR-DUMP-EXIT 0' "$W/offline/offline.txt"
    check "offline: the dump is offline, refuses nothing, sees eight partitions, slot A, p1-p7 raw" grep -qE '^ZR-DUMP live=false refusals=0 .* slot=A parts=8 raw=7 ' "$W/offline/offline.txt"
    check "offline: its tree is p8 only (/var/lib/casaos_data)" grep -qE '^ZR-DUMP .* sources=/var/lib/casaos_data$' "$W/offline/offline.txt"
    check "offline: rawpart-stage staged p1-p7 (7 images)" grep -qE '^ZR-STAGED 7 ' "$W/offline/offline.txt"
    check "offline: backed up and read back (rustic-bko check --read-data)" grep -q '^ZR-OFFLINE-OK ' "$W/offline/offline.txt"
    grep -q '^ZR-OFFLINE-OK ' "$W/offline/offline.txt" || die "the offline backup didn't finish (offline/offline.txt): nothing to restore"
    zr backotter offline record src "$SERIAL" >"$W/offline/record-src.txt" 2>&1 || die "couldn't record the source (offline/record-src.txt)"
    for f in src-sha.txt src-gpt.txt src-grubenv.txt src-fsmeta.json src-generations.txt src-state.json src-hostname.txt src-helper.txt; do
        pull backotter "$B/$SUB/offline/$f" "$W/offline/$f" || die "couldn't fetch offline/$f"
    done
    grep '^ZR-STATE' "$W/offline/record-src.txt" | sed 's/^/    /'
    # The refusal: the source still attached carries the fixed PARTUUIDs.
    zr backotter offline load "$src" "$TSERIAL" plan refused >"$W/offline/load-refused.out" 2>&1 || true
    pull backotter "$B/$SUB/offline/load-refused.txt" "$W/offline/load-refused.txt" || true
    check "offline: with the source attached, load's plan refuses (exit 4)" grep -qE '^ZR-LOAD plan 4 ' "$W/offline/load-refused.out"
    check "offline: ... because the source carries ZimaOS's fixed PARTUUIDs and isn't a target" has_text "$W/offline/load-refused.txt" "isn't a target, and it carries ZimaOS's fixed PARTUUIDs too"
    zr backotter offline blank "$TSERIAL" >"$W/offline/blank.txt" 2>&1 || true
    check "offline: the refusal left the target blank (no table, its first MiB zeros)" grep -qE '^ZR-BLANK [^ ]+ yes$' "$W/offline/blank.txt"
    rescue_off

    # The restore, the source detached as the refusal says.
    rescue rescue-restore-offline tgt drive
    as backotter "! lsblk -dnro SERIAL | grep -qx $SERIAL" || die "the source is still attached"
    zr backotter offline load "$src" "$TSERIAL" plan plan >"$W/offline/load-plan.out" 2>&1 || true
    pull backotter "$B/$SUB/offline/load-plan.txt" "$W/offline/load-plan.txt" || true
    check "offline: with the source detached, load's plan has no problem (exit 0)" grep -qE '^ZR-LOAD plan 0 ' "$W/offline/load-plan.out"
    check "offline: the plan touches neither the stick nor the drive" plan_clean "$W/offline/load-plan.txt"
    if grep -qE '^ZR-LOAD plan 0 ' "$W/offline/load-plan.out"; then
        t0=$SECONDS
        zr backotter offline load "$src" "$TSERIAL" commit commit >"$W/offline/load-commit.out" 2>&1 || true
        pull backotter "$B/$SUB/offline/load-commit.txt" "$W/offline/load-commit.txt" || true
        echo "  load --through close --commit: $((SECONDS - t0)) s (offline/load-commit.txt)"
        tail -n 3 "$W/offline/load-commit.txt" | sed 's/^/    /'
        check "offline: load --through close --commit exits 0" grep -qE '^ZR-LOAD commit 0 ' "$W/offline/load-commit.out"
        zr backotter offline load "$src" "$TSERIAL" status status >/dev/null 2>&1 || true
        pull backotter "$B/$SUB/offline/load-status.txt" "$W/offline/load-status.txt" || true
        zr backotter offline record dst "$TSERIAL" >"$W/offline/record-dst.txt" 2>&1 || die "couldn't record the restored disk (offline/record-dst.txt)"
        for f in dst-sha.txt dst-gpt.txt dst-grubenv.txt dst-fsmeta.json dst-generations.txt dst-hostname.txt dst-helper.txt; do
            pull backotter "$B/$SUB/offline/$f" "$W/offline/$f" || die "couldn't fetch offline/$f"
        done
        check "offline: p1-p7 byte for byte the source's (SHA-256; p1 and p7 raw)" same_lines "$W/offline/src-sha.txt" "$W/offline/dst-sha.txt" '^p[1-7] '
        check "offline: the GPT the source's (names, types, PARTUUIDs, starts, ends)" same_lines "$W/offline/src-gpt.txt" "$W/offline/dst-gpt.txt" '^p'
        check "offline: grubenv the source's (MACHINE_ID, the slots' state)" same_lines "$W/offline/src-grubenv.txt" "$W/offline/dst-grubenv.txt" '^[A-Z_]+='
        check "offline: fsmeta of p7 and p8: zimaos-judge.py fs (offline/judge-fs.txt)" judge_fs offline fs
        sed -n '/^DIFF\|differences/p' "$W/offline/judge-fs.txt" | sed 's/^/    /'
        entry_off=$(efi_entry rescue-restore-offline)
        nvram_checks rescue-restore-offline "$entry_off"
        rescue_off

        echo "== restored-offline: the restored disk alone, from NVRAM"
        vm restored-offline tgt
        shots restored-offline 20 40 60 90 120 180 240 300
        if wait_ssh root 900; then
            echo "  root's SSH answered (the fixed host key)"
            wait_boot restored-offline
            restored_checks restored-offline offline "$entry_off"
            check "restored-offline: no /etc rebuild (.etc-state's generations the source's)" cmp -s "$W/offline/src-generations.txt" "$W/offline/restored-generations.txt"
            etc_record "$W/offline/restored-etc.json" || echo "  (couldn't record /etc: the live phase's /etc check goes without its churn baseline)"
            vm_off root 'systemctl poweroff'
        else
            echo "  FAIL  root's SSH never answered on the restored disk (screen-restored-offline-*.png)"
            fails+=(restored-offline-boot)
        fi
        vm_kill
    else
        rescue_off
    fi
fi

# --- live ------------------------------------------------------------------
if has live; then
    [[ -s $TARGET ]] || { rm -f "$TARGET"; qemu-img create -q -f qcow2 "$TARGET" "$SIZE"; }
    echo "== source-live: the source and the drive, from NVRAM"
    vm source-live src drive
    shots source-live 20 40 60 90 120 180 240
    wait_ssh root 900 || die "the source's SSH never answered (screen-source-live-*.png)"
    wait_boot source-live
    marked_good || die "the source's slot A wasn't marked good in 600 s: /mnt/boot can't be made read-only under zimaos-mark-good"
    facts source-live
    as root "mkdir -p $ZD && mount /dev/disk/by-label/$BIG $ZD && mkdir -p $ZD/$SUB" || die "ZimaOS couldn't mount the fake $BIG (an XFS) at $ZD (facts-source-live.txt)"
    stage_tools root
    zr root live disks "$SERIAL" >"$W/live/disks.txt" 2>&1 || die "couldn't find the source on ZimaOS (live/disks.txt)"
    src=$(zr_line "$W/live/disks.txt" "ZR-DISK $SERIAL")
    [[ -n $src ]] || die "no source disk on ZimaOS (live/disks.txt)"
    etc_record "$W/live/src-etc.json" || die "couldn't record the source's /etc"
    t0=$SECONDS
    zr root live live "$src" >"$W/live/live.txt" 2>&1 || true
    echo "  dump, records and the backup on ZimaOS: $((SECONDS - t0)) s (live/live.txt)"
    grep -E '^ZR-|^zr:' "$W/live/live.txt" | sed 's/^/    /'
    for f in layout.json dump.err holt-version.txt boot-options.txt rawpart-stage.txt backup.log check.log src-sha.txt src-gpt.txt src-grubenv.txt \
             src-fsmeta.json src-fsmeta-after.json src-generations.txt src-state.json src-hostname.txt src-helper.txt; do
        pull root "$ZD/$SUB/live/$f" "$W/live/$f" 2>/dev/null || true
    done
    check "live: bko-holt dump exits 0" grep -qx 'ZR-DUMP-EXIT 0' "$W/live/live.txt"
    check "live: the dump is live, refuses nothing, sees eight partitions, slot A, p1-p6 raw" grep -qE '^ZR-DUMP live=true refusals=0 .* slot=A parts=8 raw=6 ' "$W/live/live.txt"
    check "live: its tree is p7 and p8 (/mnt/overlay, /var/lib/casaos_data)" grep -qE '^ZR-DUMP .* sources=/mnt/overlay,/var/lib/casaos_data$' "$W/live/live.txt"
    check "live: rawpart-stage staged p1-p6 (6 images)" grep -qE '^ZR-STAGED 6 ' "$W/live/live.txt"
    check "live: backed up and read back (rustic-bko check --read-data)" grep -q '^ZR-LIVE-OK ' "$W/live/live.txt"
    check "live: /mnt/boot read-write again" on root "findmnt -no OPTIONS /mnt/boot | grep -qw rw"
    grep -q '^ZR-LIVE-OK ' "$W/live/live.txt" || die "the live backup didn't finish (live/live.txt): nothing to restore"
    as root "sync; umount $ZD" || echo "  (the drive didn't unmount on ZimaOS)"
    vm_off root 'systemctl poweroff'

    rescue rescue-restore-live tgt drive
    as backotter "! lsblk -dnro SERIAL | grep -qx $SERIAL" || die "the source is still attached"
    zr backotter live load "$src" "$TSERIAL" plan plan >"$W/live/load-plan.out" 2>&1 || true
    pull backotter "$B/$SUB/live/load-plan.txt" "$W/live/load-plan.txt" || true
    check "live: load's plan has no problem (exit 0)" grep -qE '^ZR-LOAD plan 0 ' "$W/live/load-plan.out"
    if grep -qE '^ZR-LOAD plan 0 ' "$W/live/load-plan.out"; then
        t0=$SECONDS
        zr backotter live load "$src" "$TSERIAL" commit commit >"$W/live/load-commit.out" 2>&1 || true
        pull backotter "$B/$SUB/live/load-commit.txt" "$W/live/load-commit.txt" || true
        echo "  load --through close --commit: $((SECONDS - t0)) s (live/load-commit.txt)"
        tail -n 3 "$W/live/load-commit.txt" | sed 's/^/    /'
        check "live: load --through close --commit exits 0" grep -qE '^ZR-LOAD commit 0 ' "$W/live/load-commit.out"
        zr backotter live load "$src" "$TSERIAL" status status >/dev/null 2>&1 || true
        pull backotter "$B/$SUB/live/load-status.txt" "$W/live/load-status.txt" || true
        zr backotter live record dst "$TSERIAL" >"$W/live/record-dst.txt" 2>&1 || die "couldn't record the restored disk (live/record-dst.txt)"
        for f in dst-sha.txt dst-gpt.txt dst-grubenv.txt dst-fsmeta.json dst-generations.txt dst-hostname.txt dst-helper.txt; do
            pull backotter "$B/$SUB/live/$f" "$W/live/$f" || die "couldn't fetch live/$f"
        done
        check "live: p1-p6 byte for byte the source's at its backup (SHA-256)" same_lines "$W/live/src-sha.txt" "$W/live/dst-sha.txt" '^p[1-6] '
        check "live: the GPT the source's" same_lines "$W/live/src-gpt.txt" "$W/live/dst-gpt.txt" '^p'
        check "live: grubenv the source's at its backup" same_lines "$W/live/src-grubenv.txt" "$W/live/dst-grubenv.txt" '^[A-Z_]+='
        check "live: fsmeta of p7 and p8: zimaos-judge.py fs --churn (live/judge-fs.txt)" \
            judge_fs live fs --churn "$W/live/src-fsmeta-after.json"
        sed -n '/^DIFF\|differences\|ZimaOS:/p' "$W/live/judge-fs.txt" | sed 's/^/    /'
        entry_live=$(efi_entry rescue-restore-live)
        nvram_checks rescue-restore-live "$entry_live"
        rescue_off

        echo "== restored-live: the restored disk alone, from NVRAM (one /etc rebuild expected)"
        vm restored-live tgt
        shots restored-live 20 40 60 90 120 180 240 300
        if wait_ssh root 900; then
            echo "  root's SSH answered (the fixed host key)"
            wait_boot restored-live
            restored_checks restored-live live "$entry_live"
            check "restored-live: /etc rebuilt once: .etc-state has a generation the source's hadn't" \
                sh -c "test -s '$W/live/restored-generations.txt' && test -n \"\$(comm -13 <(LC_ALL=C sort '$W/live/src-generations.txt') <(LC_ALL=C sort '$W/live/restored-generations.txt'))\""
            if etc_record "$W/live/restored-etc.json"; then
                churn=()
                [[ -s $W/offline/restored-etc.json ]] && churn=(--churn "$W/offline/restored-etc.json" "$W/live/src-etc.json")
                check "restored-live: /etc's content the source's: zimaos-judge.py etc (live/judge-etc.txt)" \
                    sh -c 'python3 -I "$@" >"$0" 2>&1' "$W/live/judge-etc.txt" "$ZJUDGE" etc "$FSMETA" "$W/live/src-etc.json" "$W/live/restored-etc.json" ${churn[@]+"${churn[@]}"}
                sed -n '/^DIFF\|differences/p' "$W/live/judge-etc.txt" | sed 's/^/    /'
            else
                echo "  FAIL  couldn't record the restored /etc"
                fails+=(restored-live-etc)
            fi
            vm_off root 'systemctl poweroff'
        else
            echo "  FAIL  root's SSH never answered on the restored disk (screen-restored-live-*.png)"
            fails+=(restored-live-boot)
        fi
        vm_kill
    else
        rescue_off
    fi
fi

# --- g3 --------------------------------------------------------------------
# G3=1 (the header): bs1's section on the testbed g3's layout, by its
# functions.  From here to g3_left's end as zimaos-bootstrap-qemu.sh has it.
# G3_SENTINEL: sh for the stick, as root: each path of the planted run $1
# (mode, owner, size, times but the atime, link target), then each file's
# SHA-256.
G3_SENTINEL=$(cat <<'EOS'
cd "$1" || exit 1
find . -printf '%P %y %m %U:%G %s %T@ %C@ %n %l\n' | LC_ALL=C sort
find . -type f -exec sha256sum {} + | LC_ALL=C sort -k 2
EOS
)
# G3_MOUNTS: sh for ZimaOS, as root: the disk with serial $1 (STICK); the
# partitions of it the kernel has (PARTS); the one of its own table, on disk,
# whose ext4 is labelled $2, the drive (ONDISK NUMBER UUID); each mount of any
# of it in any process's mount namespace, by device number, or at any .../$2
# (MOUNTED NAME TARGET FSTYPE OPTIONS); what this boot's kernel said of its
# file systems, by name or the drive's UUID (KERNEL ...: an ext4 mount that is
# gone again still shows there).  And that it looked at all: SCANNED, the
# mountinfo lines read and the stick's devices looked for; KLOG, the kernel
# log's ext4 mounts, ZimaOS's own p7 and p8 among them.
G3_MOUNTS=$(cat <<'EOS'
PATH=$PATH:/usr/sbin:/sbin
d=$(lsblk -dnro NAME,SERIAL 2>/dev/null | awk -v s="$1" '$2 == s { print $1 }')
echo "UPTIME $(cut -d. -f1 /proc/uptime)"
echo "STICK ${d:-none}"
[ -n "$d" ] || exit 0
echo "PARTS" $(lsblk -lno NAME "/dev/$d" | grep -vxF "$d")
u=$(sfdisk --dump "/dev/$d" 2>/dev/null | sed -n 's|^/dev/[a-z]*\([0-9]*\) : start= *\([0-9]*\), size= *\([0-9]*\),.*|\1 \2 \3|p' |
    while read -r n s z; do
        o=$(blkid -p -n ext4 -O $((s * 512)) -S $((z * 512)) -o export "/dev/$d" 2>/dev/null)
        [ "$(printf '%s\n' "$o" | sed -n 's/^LABEL=//p')" != "$2" ] || echo "$n $(printf '%s\n' "$o" | sed -n 's/^UUID=//p')"
    done)
echo "ONDISK ${u:-none}"
u=${u#* }
devs=$(lsblk -lno MAJ:MIN,NAME "/dev/$d" | tr '\n' ' ')
cat /proc/[0-9]*/mountinfo 2>/dev/null | awk -v devs="$devs" -v label="$2" '
    BEGIN { n = split(devs, w, " "); for (i = 1; i < n; i += 2) dev[w[i]] = w[i + 1] }
    $3 in dev || $5 ~ ("/" label "$") {
        for (i = 7; i <= NF; i++) if ($i == "-") break
        print "MOUNTED " ($3 in dev ? dev[$3] : $(i + 2)) " " $5 " " $(i + 1) " " $6
    }
    END { print "SCANNED " NR " " int(n / 2) }' | sort -u
k=$({ journalctl -k -b --no-pager -o cat; dmesg; } 2>/dev/null | sed 's/^\[[^]]*\] *//')
echo "KLOG $(printf '%s\n' "$k" | grep -c 'EXT4-fs ([^)]*): mounted')"
printf '%s\n' "$k" | grep -E "fs \($d[0-9]*\)|${u:-fs \($d\)}" | sort -u | sed 's/^/KERNEL /'
EOS
)
# g3_verdict NAME FILE: FILE (G3_MOUNTS's output, once or more) held to what
# g3 needs: the drive with the keys is on the stick, ZimaOS's kernel hasn't
# it, and nothing has or had it mounted.  A look that read no kernel log or no
# mounts is a FAIL.  The stick's other partitions, which ZimaOS mounts and
# bs1-to-stick needs, are only listed.
g3_verdict() {
    local n=$1 f=$2 d p k s u
    d=$(sed -n 's/^STICK //p' "$f" | tail -n 1)
    p=$(sed -n 's/^PARTS //p' "$f" | tail -n 1)
    read -r _ _ u < <(grep '^ONDISK ' "$f" | tail -n 1) || true
    k=$(sed -n 's/^KLOG //p' "$f" | tail -n 1)
    s=$(sed -n 's/^SCANNED //p' "$f" | tail -n 1)
    check "$n: ZimaOS sees the stick ($STICK_SERIAL: ${p:-unread}), and $BIG is partition 4 of its own table" \
        bash -c '[[ $1 =~ ^sd[a-z]+$ && " $2 " == *" ${1}2 ${1}3 "* && $3 =~ ^[0-9a-f-]{36}$ ]] && grep -qx "ONDISK 4 $3" "$4" && ! grep -qE "^(STICK|ONDISK) none" "$4"' bash "$d" "$p" "$u" "$f"
    check "$n: $BIG, the drive with the keys, isn't in ZimaOS's kernel, at any look" \
        bash -c 'grep -q "^PARTS ." "$2" && ! grep -qE "^PARTS (.* )?${1}4( |$)" "$2"' bash "${d:-none}" "$f"
    check "$n: nothing on ZimaOS has it mounted, and this boot's kernel never mounted it (${k:-0} ext4 mounts in its log; mounts read, the stick's devices: ${s:-none})" \
        bash -c '[[ $4 -gt 0 && $5 =~ ^[1-9][0-9]*\ ([2-9]|[1-9][0-9]+)$ && -n $3 ]] &&
            ! grep -qE "^MOUNTED (/dev/)?${2}4 |^MOUNTED [^ ]+ [^ ]*/$6 |^KERNEL (EXT4|XFS)[^(]*\(${2}4\)|^KERNEL .*$3" "$1"' bash "$f" "${d:-none}" "$u" "${k:-0}" "$s" "$BIG"
    echo "    mounted of the stick's other partitions (recorded only):"
    grep '^MOUNTED ' "$f" | cut -d' ' -f2-4 | sort -u | sed 's/^/    /' || true
}
# g3_seed NAME FILE: what the seed did in this ZimaOS boot, into FILE: its
# helper took partition 4 out of the kernel, and both units of the automounter
# started with its drop-in.
g3_seed() {
    on root 'echo "## /run/bs1-drive-hidden"; cat /run/bs1-drive-hidden
             echo "## journal"; journalctl -b -t bs1-hide-drive -o short-monotonic --no-pager
             for u in zimaos-local-storage-first zimaos-local-storage; do
                 echo "UNIT $u $(systemctl is-active $u.service) $(systemctl show -p DropInPaths --value $u.service)"
             done' >"$2" 2>&1 || true
    check "$1: the seed's helper took partition 4 out of the kernel (${2##*/})" grep -qE '^sd[a-z]+4 partition 4 of sd[a-z]+$' "$2"
    check "$1: both units of zimaos-local-storage started, with the seed's drop-in" \
        bash -c '[[ $(grep -cE "^UNIT [a-z-]+ active .*/50-bs1-hide-drive\.conf" "$1") == 2 ]]' bash "$2"
}
# g3_left CONSOLE: how many times the stick's GRUB said there that it leaves
# for the internal disk (bs1-stick-switch's words; OVMF's console is the
# serial port too).
g3_left() {
    LC_ALL=C tr -d '\000\r\n' <"$1" | LC_ALL=C sed 's/\x1b\[[0-9;=?]*[A-Za-z]//g' |
        { LC_ALL=C grep -ao 'leaving the stick for the internal disk' || true; } | wc -l
}
# g3_rest_code PASSWORD_FILE: what the REST server says to bs1's login with that password.
g3_rest_code() {
    python3 -I - "$REST_PORT" "$1" <<'EOS'
import base64, sys, urllib.error, urllib.request
pw = open(sys.argv[2]).read()
r = urllib.request.Request(f"http://127.0.0.1:{sys.argv[1]}/bs1/none/config",
                           headers={"Authorization": "Basic " + base64.b64encode(f"bs1:{pw}".encode()).decode()})
try:
    print(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r, timeout=10).status)
except urllib.error.HTTPError as e:
    print(e.code)
except OSError:
    print("none")
EOS
}
REST=$W/rest rest_pid=
# g3_rest_start: the REST server with a login of its own, up and ours: it
# takes this run's password (404, no such repository) and no other (401).
g3_rest_start() {
    local c=
    rm -rf "$REST"
    (umask 077
     mkdir -p "$REST/data"
     head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$REST/password"
     head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$REST/wrong-password"
     python3 -I - "$REST" <<'EOS'
import base64, hashlib, sys
d = sys.argv[1]
h = hashlib.sha1(open(d + "/password", "rb").read()).digest()
open(d + "/htpasswd", "w").write("bs1:{SHA}" + base64.b64encode(h).decode() + "\n")
EOS
    ) || die "can't make the REST server's login"
    trap 'vm_kill; g3_rest_stop' EXIT
    setpriv --pdeathsig TERM "$(type -P restic-rest-server)" --path "$REST/data" --listen "127.0.0.1:$REST_PORT" \
        --private-repos --htpasswd-file "$REST/htpasswd" </dev/null >"$BS1/rest-server.log" 2>&1 &
    rest_pid=$!
    for _ in $(seq 30); do
        kill -0 "$rest_pid" 2>/dev/null || die "the REST server didn't start (bs1/rest-server.log)"
        c=$(g3_rest_code "$REST/password")
        [[ $c == none ]] || break
        sleep 1
    done
    [[ $c == 404 && $(g3_rest_code "$REST/wrong-password") == 401 ]] || die "the REST server on 127.0.0.1:$REST_PORT doesn't take this run's login alone (HTTP $c)"
    echo "  the REST server: 127.0.0.1:$REST_PORT, PID $rest_pid (bs1/rest-server.log)"
}
# g3_rest_stop: this run's REST server gone, by its PID.
g3_rest_stop() {
    [[ -n $rest_pid ]] || return 0
    kill "$rest_pid" 2>/dev/null || true
    for _ in $(seq 10); do kill -0 "$rest_pid" 2>/dev/null || break; sleep 1; done
    kill -9 "$rest_pid" 2>/dev/null || true
    wait "$rest_pid" 2>/dev/null || true
    rest_pid=
}
# g3_setup: after bs1_setup: the conf as g3's, and the ssh shim noting, when
# the driver restarts the stick, which runs the controller has whole copies of.
g3_setup() {
    local note
    printf '%s\n' "# BackShot1's machine in zimaos-restore-qemu.sh with G3=1 (g3.conf's keys)" "TESTBED_READY=yes" \
        "SOURCE_HOST=$ZHOST" "INTERNAL_SERIAL=$SERIAL" "BACKUP_LABEL=$BIG" "BACKUP_FSTYPE=ext4" "BACKUP_REPO=rest:$REST_URL" \
        "STICK_SWITCH=yes" "STICK_SERIAL=$STICK_SERIAL" >"$BS1/qemu.conf"
    : >"$BS1/g3-restarts.txt"
    note=$(cat <<'EOS'
case "$*" in *"sudo -n systemctl reboot"*)
    {
        echo "RESTART $(date -u +%FT%TZ)"
        for r in "$saved"/*/*/; do
            if [[ -s $r/repo-password && -s $r/repo-url && -s $r/PHASE1_OK ]]; then echo "SAVED $(basename "$r")"; fi
        done
    } >>"$notes" ;;
esac
EOS
)
    python3 -I - "$BS1/bin/ssh" "saved=$(printf %q "$BS1/saved") notes=$(printf %q "$BS1/g3-restarts.txt")"$'\n'"$note" <<'EOS' || die "can't add to the ssh shim"
import sys
t = open(sys.argv[1]).read()
at = t.index("exec timeout --foreground")
open(sys.argv[1], "w").write(t[:at] + sys.argv[2] + "\n" + t[at:])
EOS
}
# g3_password NAME: rest/NAME as the controller's rest-password, which stage
# puts on the drive.
g3_password() { (umask 077; cp "$REST/$1" "$BS1/keys/rest-password") && chmod 600 "$BS1/keys/rest-password"; }
# g3_on_drive SH: SH as root on the stick, $d being where its partition 4 is
# mounted; where nothing has it, mounted read-only for this alone (the
# driver writes there, and takes a mount it finds).
g3_on_drive() {
    as backotter "d=\$(findmnt -nro TARGET -S LABEL=$BIG | head -n 1)
        if [[ -z \$d ]]; then
            d=/run/bko-g3-drive
            mkdir -p \$d && mount -o ro LABEL=$BIG \$d || exit 1
            trap 'cd / && umount /run/bko-g3-drive' EXIT
        fi
        $1"
}
# g3_sentinel WHEN: the planted run, read on the stick, as the bootstrap left it.
g3_sentinel() {
    g3_on_drive "set -- \"\$d/backshot1/runs/$G3_RUN\"
$G3_SENTINEL" >"$BS1/g3-sentinel-$1.txt" 2>&1 || true
    check "g3: the sentinel run on $BIG is as planted before ZimaOS first ran ($1; bs1/g3-sentinel-$1.txt)" cmp -s "$W/g3-sentinel.txt" "$BS1/g3-sentinel-$1.txt"
}
# g3_boot NAME: a ZimaOS boot (up): startup done, the facts, its mounts
# watched, the stick's GRUB seen leaving once more.
left_before=0
g3_boot() {
    local n=$1 f=$BS1/g3-mounts-$1.txt end=$((SECONDS + G3_WATCH + 60)) up=0 left
    wait_boot "$n"
    facts "$n"
    : >"$f"
    while :; do
        on root "sh -s -- $STICK_SERIAL $BIG" <<<"$G3_MOUNTS" >>"$f" 2>&1 || true
        up=$(sed -n 's/^UPTIME //p' "$f" | tail -n 1)
        ((${up:-0} < G3_WATCH && SECONDS < end)) || break
        sleep 5
    done
    check "$n: its mounts watched until it was up ${up:-0} s (bs1/g3-mounts-$n.txt)" test "${up:-0}" -ge "$G3_WATCH"
    g3_verdict "$n" "$f"
    g3_seed "$n" "$BS1/g3-hide-$n.txt"
    left=$(g3_left "$W/console-bs1.log")
    check "$n: the stick's GRUB started first and left for the internal disk ($left_before times before, $left now; console-bs1.log)" test "$left" -gt "$left_before"
    left_before=$left
    on root 'echo "## lsblk"; lsblk -dno NAME,TRAN,SERIAL,MODEL; lsblk -dnro NAME,TRAN,SERIAL | sed "s/^/DISK /"
             for d in /sys/block/sd*; do echo "## $d vpd_pg80: $(tail -c +5 "$d/device/vpd_pg80" 2>&1 | tr -c " -~" "?")"; done
             echo "avahi-daemon: $(systemctl is-active avahi-daemon) $(systemctl is-enabled avahi-daemon 2>&1)"
             echo "host name: $(hostname)"
             echo "zimaos-local-storage: $(systemctl is-active zimaos-local-storage)"' >"$BS1/g3-facts-$n.txt" 2>&1 || true
    echo "  $n: lsblk's serial of the SATA disk: $(awk '$1 == "DISK" && $2 ~ /^sd/ && $3 != "usb" { print ($4 == "" ? "none" : $4); exit }' "$BS1/g3-facts-$n.txt"); $(grep -E '^(avahi-daemon|host name|zimaos-local-storage): ' "$BS1/g3-facts-$n.txt" | paste -sd ';' -) (bs1/g3-facts-$n.txt)"
}
# g3_guarded N LOG: the driver's LOG has the guard's own word, N times, that
# partition 4 is on the stick and hidden: without STICK_SWITCH it passes for
# other reasons too.
g3_guarded() {
    check "g3: the guard showed $BIG hidden ($1 times; bs1/$2)" \
        bash -c '[[ $(grep -cE "the drive $3 is hidden: /dev/sd[a-z]+4 is on the stick, not in the kernel; nothing has it mounted" "$1") == "$2" ]]' bash "$BS1/$2" "$1" "$BIG"
}
# G3_READD: sh for ZimaOS, as root: partition 4 of the disk with serial $1
# back into the kernel by $2 (partx, partprobe: what a tool that re-reads the
# table does), its exit (EXIT), then whether the kernel still has it once udev
# is done, 10 s more at most (GONE or THERE), and how many times the seed's
# helper had taken it away before and after (HIDDEN).
G3_READD=$(cat <<'EOS'
PATH=$PATH:/usr/sbin:/sbin
d=$(lsblk -dnro NAME,SERIAL | awk -v s="$1" '$2 == s { print $1 }')
[ -n "$d" ] || { echo "no stick"; exit 1; }
a=$(grep -c . /run/bs1-drive-hidden)
case $2 in partx) partx -a --nr 4 "/dev/$d" ;; partprobe) partprobe "/dev/$d" ;; esac
echo "EXIT $?"
udevadm settle --timeout=30
i=0
while [ -e "/sys/class/block/${d}4" ] && [ "$i" -lt 20 ]; do sleep 0.5; i=$((i + 1)); done
if [ -e "/sys/class/block/${d}4" ]; then echo THERE; else echo GONE; fi
echo "HIDDEN $a $(grep -c . /run/bs1-drive-hidden)"
EOS
)
# g3_readd: partition 4 brought back by hand, twice: the seed's rule must take
# it away again, and the automounter, which sees the kernel's events too, must
# not have mounted it, then or in the next 30 s.  partx -a must really have
# brought it back (the helper counts once more); partprobe may not have, and
# then says nothing about the rule.
g3_readd() {
    local how f back
    for how in partx partprobe; do
        f=$BS1/g3-readd-$how.txt
        on root "sh -s -- $STICK_SERIAL $how" <<<"$G3_READD" >"$f" 2>&1 || true
        back=no
        ! awk '/^HIDDEN / && $2 + 0 > 0 && $3 + 0 > $2 + 0 { ok = 1 } END { exit !ok }' "$f" || back=yes
        if [[ $how == partprobe && $back == no ]]; then
            echo "    recorded only: partprobe gave the seed's rule no partition 4 to take away ($(paste -sd ' ' "$f")): this says nothing about the rule"
            check "g3: partition 4 isn't in the kernel after partprobe" grep -qx GONE "$f"
        else
            check "g3: $how brings partition 4 back, and the seed takes it away again ($(paste -sd ' ' "$f"))" \
                bash -c 'grep -qx GONE "$1" && [[ $3 == yes ]] && { [[ $2 == partprobe ]] || grep -qx "EXIT 0" "$1"; }' bash "$f" "$how" "$back"
        fi
        f=$BS1/g3-mounts-readd-$how.txt
        : >"$f"
        for _ in 1 2 3 4 5 6; do
            on root "sh -s -- $STICK_SERIAL $BIG" <<<"$G3_MOUNTS" >>"$f" 2>&1 || true
            sleep 5
        done
        g3_verdict "g3: after $how" "$f"
    done
}
# G3_MOUNT_DRIVE: sh for ZimaOS, as root: partition 4 of the disk with serial
# $1 back into the kernel and mounted at $2, read-only and not replayed, with
# udev's queue stopped meanwhile: its rule then finds it mounted.
G3_MOUNT_DRIVE=$(cat <<'EOS'
PATH=$PATH:/usr/sbin:/sbin
d=$(lsblk -dnro NAME,SERIAL | awk -v s="$1" '$2 == s { print $1 }')
[ -n "$d" ] && mkdir -p "$2" || exit 1
trap 'udevadm control --start-exec-queue' EXIT
udevadm control --stop-exec-queue && partx -a --nr 4 "/dev/$d" && mount -t ext4 -o ro,noload "/dev/${d}4" "$2"
EOS
)
# g3_guard_mounted: on ZimaOS, with partition 4 mounted by hand: the guard
# must fail, name the mount and take it away, and fail again in the same boot.
g3_guard_mounted() {
    local at=/run/bko-g3-mounted
    if ! on root "sh -s -- $STICK_SERIAL $at" <<<"$G3_MOUNT_DRIVE" >"$BS1/g3-mount-drive.txt" 2>&1; then
        echo "  FAIL  g3: can't mount $BIG on ZimaOS for the guard to find (bs1/g3-mount-drive.txt)"
        fails+=(g3:guard-mount)
        return 0
    fi
    if drv g25-drive-guard-mounted drive-guard; then
        echo "  FAIL  g3: drive-guard passed with $BIG mounted (bs1/g25-drive-guard-mounted.log)"
        fails+=(g3:guard-mounted)
    fi
    check "g3: drive-guard, $BIG mounted by hand: it says so, with the mount" \
        bash -c 'grep -q "ZimaOS HAS THE DRIVE $2 MOUNTED" "$1" && grep -qE "!!!!   /dev/sd[a-z]+4 $3 " "$1"' bash "$BS1/g25-drive-guard-mounted.log" "$BIG" "$at"
    check "g3: and it is unmounted" on root "! grep -q ' $at ' /proc/self/mountinfo"
    if drv g26-drive-guard-again drive-guard; then
        echo "  FAIL  g3: drive-guard passed later in a boot it had failed (bs1/g26-drive-guard-again.log)"
        fails+=(g3:guard-again)
    fi
    check "g3: drive-guard again in that boot: still a failure, for the mount it found" grep -q "isn't mounted now, but: " "$BS1/g26-drive-guard-again.log"
}
# g3_repos: the repositories on the REST server, by name.
g3_repos() { (cd "$REST/data" && find . -name config -printf '%h\n' | sed 's|^\./||' | LC_ALL=C sort | paste -sd ' ' -); }
# g3_restart: a plain restart of ZimaOS by itself; it must come back (another
# boot, and not the stick).
g3_restart() {
    local a b='' end
    a=$(on root 'cat /proc/sys/kernel/random/boot_id') || true
    ON_TIMEOUT=60 on root 'systemctl reboot' >/dev/null 2>&1 || true
    end=$((SECONDS + 900))
    sleep 20
    while ((SECONDS < end)); do
        # The stick first: bs1_off says why.
        if ON_TIMEOUT=30 on backotter true 2>/dev/null; then b=stick; break; fi
        b=$(ON_TIMEOUT=30 on root 'cat /proc/sys/kernel/random/boot_id' 2>/dev/null) || true
        [[ -z $b || $b == "$a" ]] || break
        sleep 5
    done
    [[ -n $a && $b =~ ^[0-9a-f-]{36}$ && $b != "$a" ]]
}
# g3_secret_list: what no log or record may have, in rest/secrets: the REST
# password (as it is, and as HTTP's login has it) and the runs' passwords.
g3_secret_list() {
    (umask 077; { cat "$REST/password"; echo; { printf 'bs1:'; cat "$REST/password"; } | base64 -w 0; echo
        find "$BS1/saved" -name repo-password -exec cat {} \; -exec echo \;; } 2>/dev/null | sed '/^$/d' >"$REST/secrets")
}
# g3_drive_secrets RUN: RUN's directory on the stick's partition 4 (its
# record, logs and restores) has none of them but in its repo-password.  The
# list goes over ssh's stdin, never as an argument.
g3_drive_secrets() {
    local out
    g3_secret_list
    out=$(g3_on_drive "cd \"\$d/backshot1/runs/$1\" && echo FILES \$(find . -type f | wc -l) && { grep -rlaF -f - --exclude=repo-password . || [[ \$? == 1 ]]; }" <"$REST/secrets") || out=unread
    check "g3: no password in $1's logs and records on the drive ($(paste -sd ' ' - <<<"$out"))" \
        bash -c '[[ $1 =~ ^FILES\ [1-9][0-9]*$ && $2 -ge 3 ]]' bash "$out" "$(grep -c . "$REST/secrets")"
}
# g3_secrets: nor any log or record of this run here, the controller's copy
# of the run's record (bs1/saved) but for its repo-password among them.
g3_secrets() {
    local hits
    g3_secret_list
    hits=$(grep -rlaF -f "$REST/secrets" --exclude-dir=rest --exclude-dir=keys --exclude=repo-password --exclude='*.qcow2' --exclude='*.raw' --exclude='*.fd' "$W") || true
    check "g3: no password in a log or record${hits:+: $(paste -sd ' ' - <<<"$hits")}" test -z "$hits" -a -s "$REST/secrets"
}
# g3_run: the steps (the header); a word that fails ends them (a FAIL).
g3_run() {
    local run h n
    vm bs1 g3src bs1stick
    shots bs1 20 40 60 90 120 180 240 300
    echo "== g3-zimaos1: ZimaOS, through the stick's GRUB"
    wait_ssh root 900 || die "ZimaOS never answered with the stick first (screen-bs1-*.png, console-bs1.log): is the stick's switch at \"internal\"?"
    h=$(on root 'cat /proc/sys/kernel/hostname') || die "can't read ZimaOS's host name"
    [[ $h == "$ZHOST" ]] || die "ZimaOS's host name is $h, not the bootstrap's $ZHOST (bs1.conf's SOURCE_HOST)"
    g3_boot g3-zimaos1
    bs1_step g01-drive-guard drive-guard || return 0
    g3_guarded 1 g01-drive-guard.log

    echo "== g3: the drive staged with a wrong REST password"
    g3_password wrong-password
    bs1_step g02-to-stick to-stick --no-drive || return 0
    bs1_rustic
    bs1_step g03-stage stage --rescue "$BS1/tools" || return 0
    h=$(g3_on_drive 'sha256sum "$d/backshot1/bin/bko-holt"' | cut -d' ' -f1) || true
    check "g3: the drive's backshot1/bin/bko-holt is HOLT (SHA-256)" test "${h:-none}" = "$(sha256sum <"$HOLT" | cut -d' ' -f1)"
    bs1_step g04-reboot reboot || return 0
    bs1_wait_host g05-wait-host || return 0
    g3_boot g3-zimaos2
    bs1_step g06-drive-guard drive-guard || return 0
    g3_guarded 1 g06-drive-guard.log

    echo "== g3: phase 1 with the wrong REST password must stop at its check"
    if drv g07-phase1-wrong phase1-offline; then
        echo "  FAIL  g3: phase 1 passed with a wrong REST password (bs1/g07-phase1-wrong.log)"
        fails+=(g3:wrong-password)
        return 0
    fi
    check "g3: it was refused by the REST server's login (HTTP 401)" grep -q 'refused the login of bs1.*HTTP 401' "$BS1/g07-phase1-wrong.log"
    check "g3: no PHASE 1 OK and no run named" bash -c '! grep -qE "PHASE 1 OK|^RUN=" "$1"' bash "$BS1/g07-phase1-wrong.log"
    h=$(g3_on_drive 'ls -A "$d/backshot1/runs"' | paste -sd ' ' -) || true
    check "g3: it made no run on the drive (${h:-unread})" test "$h" = "$G3_RUN"
    check "g3: and nothing on the REST server" test -z "$(g3_repos)"

    echo "== g3: staged again with the right password; phase 1"
    g3_password password
    bs1_step g08-stage stage --rescue "$BS1/tools" || return 0
    bs1_step g09-reboot reboot || return 0
    bs1_wait_host g10-wait-host || return 0
    g3_boot g3-zimaos3
    n=$(grep -c '^RESTART ' "$BS1/g3-restarts.txt") || true
    bs1_step g11-phase1-offline phase1-offline || return 0
    g3_guarded 3 g11-phase1-offline.log    # live's start and end, and back in ZimaOS
    run=$(sed -n 's/^RUN=//p' "$BS1/g11-phase1-offline.log" | tail -n 1)
    check "g3: phase1-offline: the live gate passed (LIVE OK)" grep -q 'LIVE OK: ZimaOS 1\.8' "$BS1/g11-phase1-offline.log"
    check "g3: phase1-offline: the backup passed (PHASE 1 OK), its run named from the layout (${run:-none})" \
        bash -c 'grep -q "PHASE 1 OK: " "$1" && [[ $2 =~ ^zimaos-1\.8\.1-[0-9]{8}-[0-9]{6}$ ]]' bash "$BS1/g11-phase1-offline.log" "$run"
    [[ $run =~ ^[A-Za-z0-9._-]+$ ]] || { echo "  FAIL  g3: no run to restore"; fails+=(g3-run); return 0; }
    check "g3: the controller had $run's whole record before it restarted the stick (bs1/g3-restarts.txt)" \
        g3_saved "$BS1/g3-restarts.txt" "$n" "$run"
    h=$(cat "$BS1/saved/$SERIAL/$run/repo-url" 2>/dev/null) || true
    check "g3: the record's repo-url is the conf's BACKUP_REPO/RUN (${h:-none})" test "$h" = "rest:$REST_URL/$run"
    h=$(g3_repos)
    check "g3: the repository, and no other, is on the REST server (${h:-none})" test "$h" = "bs1/$run"
    check "g3: it has a snapshot and data there ($(du -sm "$REST/data" | cut -f1) MiB)" \
        bash -c '[[ -n $(find "$1/snapshots" -type f -size +0) && -n $(find "$1/data" -type f -size +0 | head -n 1) ]]' bash "$REST/data/bs1/$run"
    g3_boot g3-source

    echo "== g3: a plain restart on ZimaOS"
    if ! g3_restart; then
        echo "  FAIL  g3: ZimaOS didn't come back after its own systemctl reboot (console-bs1.log)"
        fails+=(g3:plain-restart)
        return 0
    fi
    echo "  ok    g3: ZimaOS came back after its own systemctl reboot"
    g3_boot g3-restarted

    echo "== g3-round1: $run in place, cycle-offline's words one by one"
    bs1_step g12-to-stick to-stick --no-drive || return 0
    h=$(g3_on_drive "cat \"\$d/backshot1/runs/$run/repo-url\"") || true
    check "g3: repo-url on the drive the same (${h:-none})" test "$h" = "rest:$REST_URL/$run"
    h=$(g3_on_drive 'cd "$d/backshot1/runs" && echo found: && find . -mindepth 2 -maxdepth 2 -name repo') || true
    check "g3: no run has a repository on the drive" test "$h" = found:
    g3_sentinel round1
    bs1_step g13-plan plan "$run" || return 0
    bs1_step g14-phase2 phase2 "$run" || return 0
    bs1_step g15-verify-disk verify-disk "$run" || return 0
    bs1_step g16-reboot reboot || return 0
    bs1_wait_host g17-wait-host || return 0
    bs1_step g18-drive-guard drive-guard || true
    g3_guarded 1 g18-drive-guard.log
    bs1_step g19-boot-check boot-check "$run" || true
    g3_guarded 1 g19-boot-check.log
    bs1_round 1 "$run" g19-boot-check.log
    g3_boot g3-round1

    echo "== g3-round2: $run again, by cycle-offline"
    bs1_step g20-cycle-offline cycle-offline "$run" 1 --erase-serial "$SERIAL" || return 0
    g3_guarded 2 g20-cycle-offline.log    # its drive-guard and boot-check
    bs1_round 2 "$run" g20-cycle-offline.log
    g3_boot g3-round2
    check "g3: the NVRAM's Boot#### count holds ($(head -n 1 "$BS1/entries-round1.txt"), then $(head -n 1 "$BS1/entries-round2.txt"))" \
        bash -c '[[ $(head -n 1 "$1") =~ ^[0-9]+$ ]] && cmp -s "$1" "$2"' bash "$BS1/entries-round1.txt" "$BS1/entries-round2.txt"
    check "g3: A_TRY doesn't build up: grubenv's slot keys after round 2 are round 1's" \
        same_lines "$BS1/round1-grubenv.txt" "$BS1/round2-grubenv.txt" '^(ORDER|A_OK|A_TRY|B_OK|B_TRY)='

    echo "== g3: the stick once more, for the sentinel"
    bs1_step g21-to-stick to-stick --no-drive || return 0
    g3_sentinel end
    g3_drive_secrets "$run"
    check "g3: the repository is still the only one on the REST server" test "$(g3_repos)" = "bs1/$run"

    echo "== g3: the seed's rule and the guard, on ZimaOS: $BIG brought back by hand, then mounted"
    bs1_step g22-reboot reboot || return 0
    bs1_wait_host g23-wait-host || return 0
    g3_boot g3-guard
    g3_readd
    bs1_step g24-drive-guard drive-guard || return 0
    g3_guarded 1 g24-drive-guard.log
    g3_guard_mounted
}
# g3_saved FILE N RUN: in FILE (g3_setup's notes) the last restart of the
# stick is after its Nth, and the controller had RUN whole then.
g3_saved() {
    [[ $(grep -c '^RESTART ' "$1") -gt $2 ]] && awk '/^RESTART /{ s = "" } { s = s $0 "\n" } END { printf "%s", s }' "$1" | grep -qx "SAVED $3"
}

# --- bs1 -------------------------------------------------------------------
# BackShot1's ZimaOS lane by its driver (the header's bs1).  BS1: the
# phase's directory (records, the driver's conf, keys, state and shims).
BS1=$W/bs1
# bs1_setup: the driver's conf, keys and shims, and the tools stage sends.
bs1_setup() {
    local real
    rm -rf "$BS1"
    mkdir -p "$BS1/bin" "$BS1/keys" "$BS1/state" "$BS1/tmp" "$BS1/tools"
    # The machine: the bootstrap's ZimaOS, its disk, the fake mybig512.
    printf '%s\n' "# BackShot1's machine in zimaos-restore-qemu.sh's bs1 phase (a100.conf's keys, but its repository on the drive, an XFS)" \
        "SOURCE_HOST=$ZHOST" "INTERNAL_SERIAL=$SERIAL" "BACKUP_LABEL=$BIG" "BACKUP_FSTYPE=xfs" >"$BS1/qemu.conf"
    # The bootstrap's keys, where the driver looks (BS1_KEYS): ZimaOS and
    # the stick present its host key, pinned under the driver's alias.
    cp "$K/id_ed25519" "$K/id_ed25519.pub" "$K/ssh_host_ed25519_key" "$K/ssh_host_ed25519_key.pub" "$BS1/keys/"
    chmod 600 "$BS1/keys/id_ed25519" "$BS1/keys/ssh_host_ed25519_key"
    printf 'bs1-thinkpad %s\n' "$(cut -d' ' -f1,2 "$K/ssh_host_ed25519_key.pub")" >"$BS1/keys/known_hosts"
    # ssh and scp to QEMU's port, under timeout (ZimaOS and the stick are
    # both 127.0.0.1 there); find-rescue's ping and ARP table (the stick at
    # the driver's first MAC).  On the driver's PATH only.
    for real in ssh scp; do
        printf '%s\n' '#!/bin/bash' "# The driver's $real, to QEMU's port $PORT, under timeout (zimaos-restore-qemu.sh, bs1)." \
            "real=$(printf %q "$(type -P "$real")") port=$PORT" >"$BS1/bin/$real"
        [[ $real == scp ]] || cat >>"$BS1/bin/$real" <<'EOF'
# No root login while the stick answers at the port.  The driver tries
# root@HOST before each word it runs on the stick (resolve_run and
# run_on_drive's on_host, find-rescue's net_cidr).  On the A100 those never
# reach the stick: a100.local isn't its name, and it runs no mDNS.  Here
# HOST is the stick too, and its sshd (OpenSSH 10.5p1: PerSourcePenalties
# invaliduser:5 min:15) counts each root try against slirp's one source
# for every connection: the 5th within a few seconds shut every login out
# for ~18 s, and phase2's bs1-restore got "Connection closed" (rehearsal 4,
# 2026-12-13).  Root never gets into the stick (PermitRootLogin no,
# AllowUsers backotter), so a backotter login that finds the stick's
# marker answers for it: ssh's 255, as a refused login.  While ZimaOS is
# up that login fails (no such user; the seed has PerSourcePenalties no)
# and root's goes ahead.  The destination: the first word that is neither
# an option nor an option's value.
i=1
while ((i <= $#)); do
    case ${!i} in
        -[BbcDEeFIiJLlmOoPpQRSWw]) i=$((i + 2)) ;;
        -*) i=$((i + 1)) ;;
        *) break ;;
    esac
done
if [[ ${!i-} == root@127.0.0.1 ]] &&
    timeout 60 "$real" -o Port="$port" "${@:1:i-1}" backotter@127.0.0.1 'test -e /cdrom/.disk/backotter.json' </dev/null >/dev/null 2>&1; then
    echo "root@127.0.0.1: Permission denied (the rescue stick answers at QEMU's port: no root login tried, zimaos-restore-qemu.sh's shim)" >&2
    exit 255
fi
EOF
        # shellcheck disable=SC2016
        echo 'exec timeout --foreground "${BS1_QEMU_SSH_TIMEOUT:-7200}" "$real" -o Port="$port" "$@"' >>"$BS1/bin/$real"
        chmod 755 "$BS1/bin/$real"
    done
    ln -s "$(type -P true)" "$BS1/bin/ping"
    printf '%s\n' '#!/bin/sh' "# find-rescue's ARP table in QEMU: the stick, behind the port on 127.0.0.1 (zimaos-restore-qemu.sh, bs1)." \
        "echo '? (127.0.0.1) at $MAC [ether] on lo'" >"$BS1/bin/arp"
    chmod 755 "$BS1/bin/arp"
    # What stage --rescue sends: this branch's bko-holt, rustic-bko (RUSTIC's,
    # else the stick's: bs1_rustic).
    ln -s "$(realpath "$HOLT")" "$BS1/tools/bko-holt"
    [[ -z ${RUSTIC:-} ]] || ln -s "$(realpath "$RUSTIC")" "$BS1/tools/rustic-bko"
}
# bs1_rustic: the stick's rustic-bko into the tools, unless RUSTIC gave one.
bs1_rustic() {
    [[ ! -e $BS1/tools/rustic-bko ]] || return 0
    if ! on backotter 'cat "$(command -v rustic-bko)"' >"$BS1/tools/rustic-bko" || [[ ! -s $BS1/tools/rustic-bko ]]; then
        die "the stick has no rustic-bko (give RUSTIC=FILE)"
    fi
    chmod 755 "$BS1/tools/rustic-bko"
}
# drv NAME WORD ARGS...: the driver's WORD, as the controller runs it, with
# the phase's conf, keys, state, lock, claim (here, never on Chopin) and
# shims; its output in bs1/NAME.log.
drv() {
    local n=$1 rc=0 t0=$SECONDS
    shift
    env PATH="$BS1/bin:$PATH" BS1_CONF="$BS1/qemu.conf" BS1_KEYS="$BS1/keys" BS1_STATE="$BS1/state" \
        BS1_LOCK_DIR="$BS1/lock" BS1_RUNS_DIR="$BS1/saved" \
        FARM_CLAIM_HOST=local FARM_CLAIM_ID=qemu TESTBED_CLAIM_DIR="$BS1/claims" \
        BS1_HOST=127.0.0.1 BS1_PREFIX=127.0.0 TMPDIR="$BS1/tmp" \
        timeout -k 60 "${BS1_STEP_LIMIT:-10800}" "$DRIVER" "$@" </dev/null >"$BS1/$n.log" 2>&1 || rc=$?
    echo "  backshot1 $*: exit $rc, $((SECONDS - t0)) s (bs1/$n.log)"
    grep -E '^(RUN=|ENTRY=|backshot1:|=== |.*(PHASE 1 OK|VERIFY-DISK:|BOOT:|LIVE OK))' "$BS1/$n.log" | tail -n 8 | sed 's/^/    /' || true
    shot bs1 "$n"
    return "$rc"
}
# bs1_step NAME WORD ARGS...: drv, and a FAIL (false) if the word fails.
bs1_step() {
    if drv "$@"; then echo "  ok    bs1: backshot1 ${*:2}"; return 0; fi
    echo "  FAIL  bs1: backshot1 ${*:2} (bs1/$1.log)"
    fails+=("bs1:$1")
    return 1
}
# bs1_wait_host NAME: the driver's wait-host; when its 630 s weren't
# enough, that is a FAIL, and up to 600 s more so the rest can go on.
bs1_wait_host() {
    bs1_step "$1" wait-host && return 0
    echo "    waiting up to 600 s more for ZimaOS, so the rest can go on"
    wait_ssh root 600
}
# USBMOUNTS: sh for ZimaOS: the USB disks' partitions, and which are mounted.
USBMOUNTS=$(cat <<'EOF'
for d in $(lsblk -dnro NAME,TRAN | awk '$2 == "usb" { print $1 }'); do
    lsblk -rno NAME,FSTYPE,LABEL "/dev/$d" | sed "s|^|usb $d: |"
    findmnt -rno SOURCE,TARGET,FSTYPE,OPTIONS | awk -v d="/dev/$d" 'index($1, d) == 1 { print "MOUNTED " $0 }'
done
EOF
)
# bs1_mounts NAME: whether this ZimaOS boot mounted anything of the stick
# or the drive (bs1/mounts-NAME.txt).
bs1_mounts() {
    on root "$USBMOUNTS" >"$BS1/mounts-$1.txt" 2>&1 || true
    if grep -q '^MOUNTED ' "$BS1/mounts-$1.txt"; then
        echo "  $1: ZimaOS has mounted these of the USB disks (bs1/mounts-$1.txt):"
        sed -n 's/^MOUNTED /    /p' "$BS1/mounts-$1.txt"
    else
        echo "  $1: ZimaOS mounted nothing of the stick or the drive (bs1/mounts-$1.txt)"
    fi
}
# bs1_boot NAME: a ZimaOS boot recorded: startup done, facts, bs1_mounts.
bs1_boot() { wait_boot "$1"; facts "$1"; bs1_mounts "$1"; }
# bs1_baseline RUN: restored_checks' source records (bs1/src-*.txt) from
# the run's baseline, zimaos.txt as verify-disk kept it in the driver's state.
bs1_baseline() {
    local z=$BS1/state/zimaos/runs/$1/zimaos.txt
    [[ -s $z ]] || return 1
    sed -n 's/^grubenv //p' "$z" >"$BS1/src-grubenv.txt"
    sed -n 's/^hostname //p' "$z" >"$BS1/src-hostname.txt"
    sed -n 's/^helper //p' "$z" >"$BS1/src-helper.txt"
    sed -n 's/^generation //p' "$z" | LC_ALL=C sort >"$BS1/src-generations.txt"
}
# EFICOUNT: sh for ZimaOS: the firmware's Boot#### entries in efivarfs (cycle's count).
EFICOUNT='efi_mount; ls /sys/firmware/efi/efivars | grep -c "^Boot[0-9A-F][0-9A-F][0-9A-F][0-9A-F]-8be4df61-93ca-11d2-aa0d-00e098032b8c$"'
# bs1_round N RUN LOG: round N's restored ZimaOS (up), against the run's
# baseline: the boot check's verdict in LOG, restored_checks, the NVRAM.
bs1_round() {
    local n=bs1-round$1 e f
    check "$n: the driver's boot-check said BOOT: PASS (bs1/$3)" grep -q 'BOOT: PASS' "$BS1/$3"
    if ! bs1_baseline "$2" || [[ ! -s $BS1/state/zimaos/runs/$2/entry ]]; then
        echo "  FAIL  $n: no baseline and entry in the driver's state (verify-disk keeps them)"
        fails+=("$n-state")
        return 0
    fi
    e=$(tr 'a-f' 'A-F' <"$BS1/state/zimaos/runs/$2/entry")
    wait_boot "$n"
    bs1_mounts "$n"
    restored_checks "$n" bs1 "$e"
    { on root 'ls -1A /mnt/overlay/.etc-state/generations' 2>/dev/null || true; } | LC_ALL=C sort >"$BS1/round$1-generations-all.txt"
    check "$n: no /etc rebuild (.etc-state's generations the baseline's)" cmp -s "$BS1/src-generations.txt" "$BS1/round$1-generations-all.txt"
    for f in restored-generations.txt restored-state.json restored-grubenv.txt; do
        mv -f "$BS1/$f" "$BS1/round$1-${f#restored-}" 2>/dev/null || true
    done
    on root "$EFIVARS"'
             efi_mount; efibootmgr -v' >"$W/efibootmgr-$n.txt" 2>&1 || true
    nvram_checks "$n" "$e"
    check "$n: one BKO rescue entry at most (to-stick replaces the stick's)" \
        test "$(grep -cE '^Boot[0-9A-F]{4}\*? BKO rescue' "$W/efibootmgr-$n.txt")" -le 1
    on root "$EFIVARS
             $EFICOUNT" >"$BS1/entries-round$1.txt" 2>&1 || true
    echo "  $n: $(head -n 1 "$BS1/entries-round$1.txt") Boot#### entries in the NVRAM"
}
# bs1_off: the machine off, whichever system is up; then this QEMU gone.
# The stick's login first: a root try there counts toward its sshd's
# invalid-user penalty (bs1_setup's ssh shim), a backotter try on ZimaOS
# toward nothing (the seed's PerSourcePenalties no).
bs1_off() {
    if ON_TIMEOUT=30 on backotter true 2>/dev/null; then vm_off backotter 'sync; sudo -n systemctl poweroff'
    elif ON_TIMEOUT=30 on root true 2>/dev/null; then vm_off root 'systemctl poweroff'
    fi
    vm_kill
}
# bs1_run: the phase on its machine; a word that fails ends it (a FAIL).
bs1_run() {
    local run h
    if [[ -n $G3 ]]; then g3_run; return; fi
    vm bs1 bs1src bs1stick drive
    shots bs1 20 40 60 90 120 180 240 300
    echo "== bs1-zimaos1: ZimaOS from NVRAM, the stick and the drive plugged in"
    wait_ssh root 900 || die "ZimaOS never answered with the stick and the drive plugged in (screen-bs1-*.png): did the firmware boot the stick?"
    h=$(on root 'cat /proc/sys/kernel/hostname') || die "can't read ZimaOS's host name"
    [[ $h == "$ZHOST" ]] || die "ZimaOS's host name is $h, not the bootstrap's $ZHOST (bs1.conf's SOURCE_HOST)"
    bs1_boot bs1-zimaos1

    echo "== bs1: the drive staged from the stick (ZimaOS can't mount it)"
    bs1_step 01-to-stick to-stick --no-drive || return 0
    bs1_rustic
    bs1_step 02-stage stage --rescue "$BS1/tools" || return 0
    h=$(as backotter "d=\$(findmnt -nro TARGET -S LABEL=$BIG | head -n 1) && sha256sum \"\$d/backshot1/bin/bko-holt\"" | cut -d' ' -f1) || true
    check "bs1: the drive's backshot1/bin/bko-holt is HOLT (SHA-256)" test "${h:-none}" = "$(sha256sum <"$HOLT" | cut -d' ' -f1)"
    bs1_step 03-reboot reboot || return 0
    bs1_wait_host 04-wait-host || return 0
    bs1_boot bs1-zimaos2

    echo "== bs1: phase 1, offline (the live gate on ZimaOS, the backup on the stick)"
    bs1_step 05-phase1-offline phase1-offline || return 0
    run=$(sed -n 's/^RUN=//p' "$BS1/05-phase1-offline.log" | tail -n 1)
    check "bs1: phase1-offline: the live gate passed (LIVE OK)" grep -q 'LIVE OK: ZimaOS 1\.8' "$BS1/05-phase1-offline.log"
    check "bs1: phase1-offline: the backup passed (PHASE 1 OK), its run named from the layout (${run:-none})" \
        bash -c 'grep -q "PHASE 1 OK: " "$1" && [[ $2 =~ ^zimaos-1\.8\.1-[0-9]{8}-[0-9]{6}$ ]]' bash "$BS1/05-phase1-offline.log" "$run"
    [[ $run =~ ^[A-Za-z0-9._-]+$ ]] || { echo "  FAIL  bs1: no run to restore"; fails+=(bs1-run); return 0; }
    bs1_boot bs1-source

    echo "== bs1-round1: $run in place, cycle-offline's words one by one"
    bs1_step 06-to-stick to-stick --no-drive || return 0
    bs1_step 07-plan plan "$run" || return 0
    bs1_step 08-phase2 phase2 "$run" || return 0
    bs1_step 09-verify-disk verify-disk "$run" || return 0
    bs1_step 10-reboot reboot || return 0
    bs1_wait_host 11-wait-host || return 0
    bs1_step 12-boot-check boot-check "$run" || true
    bs1_round 1 "$run" 12-boot-check.log

    echo "== bs1-round2: $run again, by cycle-offline"
    bs1_step 13-cycle-offline cycle-offline "$run" 1 --erase-serial "$SERIAL" || return 0
    bs1_round 2 "$run" 13-cycle-offline.log
    check "bs1: the NVRAM's Boot#### count holds ($(head -n 1 "$BS1/entries-round1.txt"), then $(head -n 1 "$BS1/entries-round2.txt"))" \
        bash -c '[[ $(head -n 1 "$1") =~ ^[0-9]+$ ]] && cmp -s "$1" "$2"' bash "$BS1/entries-round1.txt" "$BS1/entries-round2.txt"
    check "bs1: A_TRY doesn't build up: grubenv's slot keys after round 2 are round 1's" \
        same_lines "$BS1/round1-grubenv.txt" "$BS1/round2-grubenv.txt" '^(ORDER|A_OK|A_TRY|B_OK|B_TRY)='
}
if has bs1; then
    echo "== bs1: BackShot1's ZimaOS lane by its driver ($DRIVER)"
    # The offline restore's target, checked, makes room for bs1's overlay;
    # kept with KEEP_DISKS=1 or after a FAIL.
    if [[ -e $TARGET ]]; then
        if [[ ${KEEP_DISKS:-} != 1 && ${#fails[@]} == 0 ]]; then
            rm -f "$TARGET"
            echo "  target.qcow2 deleted: bs1's overlay takes its room"
        else
            room "$D" 3072 "bs1's overlay beside target.qcow2 (kept)" "$BS1SRC"
        fi
    fi
    bs1_setup
    [[ -z $G3 ]] || { g3_setup; g3_rest_start; }
    rm -f "$BS1SRC"
    qemu-img create -q -f qcow2 -F qcow2 -b "$INTERNAL" "$BS1SRC"
    cp "$W/vars.fd" "$BS1VARS"
    VARS=$BS1VARS
    bs1_run
    bs1_off
    VARS=$W/vars.fd
    [[ -z $G3 ]] || { g3_rest_stop; g3_secrets; }
fi

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
if [[ ${KEEP_DISKS:-} != 1 ]]; then
    rm -f "$W/stick-key.qcow2" "$W/stick.qcow2" "$STICK" "$INTERNAL" "$TARGET" "$W/$BIG.raw" "$W/decoy.raw" "$BS1SRC" "$BS1VARS"
    rm -rf "$W/bs1/tools"
    [[ -z $G3 ]] || rm -rf "${REST:?}"
fi
echo PASS
