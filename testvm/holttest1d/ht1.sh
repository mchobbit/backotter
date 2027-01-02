#!/usr/bin/env bash
# HoltTest1x driver (testvm/holttest1d/README.md): a whole-machine round trip
# of GUEST through bko-holt and rustic-bko.  Run as root on a test host:
#
#   ht1.sh GUEST RUN [PHASE...]      PHASEs: source backup rebuild verify
#                                    (default: all four, in that order)
#
# RUN names the run's directory, /bkoscratch/holttest1d/RUN/GUEST/ (K),
# where the run ends up.  Under a reservation of the RAM disk (cmp-run.sh
# --reserve D M, D from ram-size.sh) it works in
# /mnt/bko-ram/holttest1d/RUN/GUEST/ and moves to K at its end.  A pass
# that ran verify keeps only report.txt, logs/, dumps/ and the fsmeta
# records (zstd); a FAIL keeps everything (README "Where a run works, and
# what it keeps").  Later phases reuse what earlier ones left, so after a
# bko-holt fix only `rebuild verify` need running again: on a failure's
# state, copied back into RAM from K, not on records only (a pass's).
# Needs /bkoscratch/holttest1d/bin/ with f2fs-tools_*.deb and
# jfsutils_*.deb (installed in a rescuer that lacks them), and bcachefs
# with bcachefs-deps-*.deb (make-bcachefs-tools.sh: Debian 13 has no
# bcachefs-tools; installed only for a layout with a bcachefs, and of the
# debs only those the rescuer has no version of), and
# /bkoscratch/holttest1d/rescuer/rescuer.qcow2 (make-rescuer.sh): a run
# that would use the debs or the rescuer refuses to start without them
# (exit 2).  rustic-bko is the shipped set's
# (~/backotter-work/bko-bin/linux/, checked against its SHA256SUMS), and
# bko-holt the promoted one's (~/backotter-work/holt-bin/linux/bko-holt,
# checked against holt-bin's SHA256SUMS; missing or unmatched, exit 2).
#
#   source   dump the live guest (a throwaway overlay; the guest's own
#            image is never written), with its boot state as the baseline
#   backup   rustic-bko backup of the overlay mounted read-only, as
#            compare.py does; fsmeta.py records it, beside the backup
#            where the reservation has the memory for both
#   rebuild  a rescuer VM (a throwaway debian13 overlay) gets a blank disk
#            and the share (9p, read-only); bko-holt load's safety checks
#            must refuse, then each stage runs with --commit, `status`
#            checked after each
#   verify   fsmeta.py compares the restored disk with the source, and the
#            restored disk boots alone (writes thrown away) and is dumped, at
#            once where the reservation has the memory for both, else in turn;
#            judge.py compares the dumps.  An ostree source (kinoite44) has
#            its rollback deployment booted too, on the source before its
#            dump and on the restored disk after its dump, each boot held
#            to the source's (README "The ostree guest"); so does an ABRoot
#            source (vanilla3) its other root, GRUB's other entry picked on
#            the serial console (README "The ABRoot guest").  A Proxmox
#            source's ESPs (proxmox-boot-tool's, mounted by nothing) are
#            recorded on their own and judged by content (judge.py esp);
#            with one on each disk (proxmox9-mirror), each restored disk
#            boots alone too, the others detached (the spec's
#            --boot-each-disk: HT_BOOT_EACH_DISK=1 asks for it on any
#            source of more than one disk, =0 never).  A ZFSBootMenu source
#            (its dump's boot.zfsbootmenu: void-zbm, void-zbm-enc) has each
#            of its other boot environments booted too, picked from ZBM's
#            serial menu, on the source after its dump and on the restored
#            disk after its dump, each held to the source's (zbm_source,
#            zbm_verify), and judge.py zbm holds its images, BEs and pool
#            properties (docs/design/zfsbootmenu.md, "HoltTest1 1V").  A
#            KDE Linux source (kdelinux) has each other version booted too,
#            by `bootctl set-oneshot` over SSH, on the source before its dump
#            and on the restored disk after its dump, each held to the
#            source's (kdelinux_source, kdelinux_verify; README "The KDE
#            Linux guests"), and judge.py fs gets --kdelinux.  So does a
#            GNOME OS source (gnomeos51, gnomeos51-tpm: gnomeos_source,
#            gnomeos_verify), whose raw /usr slots are staged for the
#            backup (rawpart_stage) and judged on the dumps (judge.py
#            rawparts), with judge.py fs --gnomeos; gnomeos51-tpm's restored
#            disk boots on the source's TPM (cell c) and on a new one
#            (cell d: gnomeos_cell_d; README "The GNOME OS guests").
#            A SteamOS source (steamos3) has its other slot booted too, by
#            SteamOS's own `--reboot-other` over SSH, and its default again,
#            all in one QEMU (the choice is kept on the ESP), on the source
#            before its dump and on the restored disk after its dump, each
#            held to the source's (steamos_source, steamos_verify), and
#            judge.py fs gets --steamos-origins, what the /etc overlays'
#            origins name in each tree (steamos_origins; README "The SteamOS
#            guest")
#
# Where it works (ht1-lib.sh): with HT_RAM unset, in RAM when the run holds
# a reservation of at least 1 GiB, else on /bkoscratch (a note: line says
# so); HT_RAM=1 refuses without one; HT_RAM=0 works on /bkoscratch.  In RAM
# a run that outgrows its reservation is stopped (the harness's FAIL, which
# keeps the records only).  HT_CLEAN=0 leaves the run as it ends: nothing
# deleted, compressed or moved.  HT_RESERVE_PID is the ledger PID of a
# reservation that outlives the run (ht1-debug.sh's); in RAM, HT_CLEAN=0
# and HT_KEEP=1 need it.  For rustic-bko, HT_BKO_BIN=DIR takes another set,
# HT_ROUND=NAME round NAME's (~/backotter-work/roundNAME/bin), and
# HT_RUSTIC=FILE a file, unchecked.  HT_NVRAM=1 runs a UEFI load without
# --no-nvram, so it writes the rescuer's own (throwaway) NVRAM, which is
# recorded after the load (logs/rescuer-nvram.txt): for debugging.
# HT_FAIL_AT=PHASE adds a FAIL line
# after that phase (a test hook).  HT_SOURCE_PREP=FILE is a script run as
# root in the source before its dump (its overlay only), rebooted after it
# when its last line is REBOOT: prep/tumbleweed-snapper.sh (the default for
# leap16*); or, when its last
# line is AGAIN, rebooted, waited for until a boot settles (running or
# degraded, and no reboot of its own), and run again, up to 10 rounds: a
# prep of several boots, which keeps its own place (prep/microos-tu.sh,
# the default for microos* and aeon*; HT_SOURCE_PREP= runs none).  A
# transactional-update source (/ read-only, tukit) is checked by ht1-tu.sh.
# HT_REFORMAT="MOUNT=TYPE ..." gives every load call from the dry run on a
# --reformat MOUNT=TYPE for each (docs/design/reformat.md), and judge.py's
# fs and dump forms the same --reformats, which hold the restored disk to
# what the change predicts; the source's btrfs read-only snapshots are then
# left out by design, so one missing after the restore isn't a FAIL.
#
# HT_GUEST_DIR=DIR reads the guest from DIR (an absolute path, named GUEST,
# holding GUEST.qcow2 and the files ~/backotter-work/vms/GUEST would hold)
# instead of ~/backotter-work/vms/GUEST: a guest built on one host and not
# in the vm-store (an OS branch's: parrot7, docs/design/parrot.md "The
# parrot7 guest").  The report's note: line names it.
# HT_HOLT_BIN=DIR takes bko-holt from DIR/bko-holt, else DIR/linux/bko-holt
# (DIR/PLATFORM/bko-holt in ht1-bsd.sh), instead of holt-bin's: HoltTest2's
# builds (T2_HOST_ROOT/holt-bin/CODE) or a set laid out as holt-bin is; a
# run refuses when it lacks the file (the ledger row holds a CODE set's to
# its SHA256SUMS).
# HT_VARIANT=bs2 (BackShot2's cases) may take the source's preparation for
# the source phase and the backup, and resume the rescuer from a saved state
# and quit it once synced (testvm/backshot2/ht1-bs2.sh; BS2_REUSE_SOURCE,
# BS2_REUSE_BACKUP, BS2_RESCUER_STATE, BS2_FAST_DOWN =0 turn each off).
#
# For debugging (ht1-debug.sh drives these): HT_HOLT=FILE is the bko-holt
# to test instead of holt-bin's or HT_HOLT_BIN's, unchecked (the old
# /bkoscratch/holttest1d/bin/bko-holt is used only this way; whichever it is
# is copied as the run starts, and that copy serves the whole run);
# HT_QUICK=1 leaves out rebuild's refusals, dry
# run and edge checks; HT_THROUGH=STAGE ends rebuild after that load stage
# (snapshots, after boot, only where the plan has it);
# HT_RESUME=1 (holt-json.md's J14, RT10o) closes after the restore stage:
# `status --json` must offer Go on by opening (resume.go_on, resume.stages
# from open), and rebuild goes on with those stages, each --only STAGE
# --commit (logs rebuild-STAGE-2); then the rescuer reboots, so the
# session's records and marks are gone, and status must still offer Go on
# by opening (every target `resumable`, `all_done` false): every disk has a
# serial bko-holt reads (open question 43), the source's (the guest's own
# --disk-serials, else bkosrcI) never the same string as the rescuer's
# targets' (bkotgtI), so each is known to be another disk than the
# source's.  `--only open --json --commit` must exit 0, and rebuild goes on
# with the stages after open (logs rebuild-STAGE-3), asking status again first
# where it says so (resume.ask_again);
# HT_OVERLAP=0 has backup's and verify's two parts run in turn;
# HT_KEEP=1 leaves the rescuer running after rebuild, its disks and load's
# state as they are, for a look inside.  A rebuild first stops a rescuer
# kept up by the last try; on /bkoscratch a run from source refuses while
# one is up.  The report's note: line names those set.  A
# run stops only its own VMs (the ones it started with disks in R:
# ht1-lib.sh's ht_qemus), never another run's on its port (HT_PORT, default
# 2690; by-hand runs use 2690-2699), nor one started by hand on R's files.
#
# Exit 0 when every check of the phases run passed; 1 when one failed or
# the run ended early; 2 when it refused to start (nothing made or kept);
# 129, 130 or 143 when HUP, INT or TERM ended it (RESULT: FAIL).  Results:
# report.txt, logs/ (manifest.txt: the binaries and inputs; phases.tsv:
# each phase's time and peaks), dumps/.  The rescuer is Debian 13, or
# BackOtter's own rescue image under HT_VARIANT=img.
set -uo pipefail

G=$1 RUN=$2; shift 2
# Systems other than Linux have their own driver (their rescuer is of their
# own system, and Linux can't read their filesystems).
# t2-only: midnightbsd
# MidnightBSD too (docs/design/midnightbsd.md; no Test2 guest yet).
[[ $G != midnightbsd* ]] || exec "$(dirname "$(realpath "$0")")/ht1-bsd.sh" "$G" "$RUN" "$@"
# t2-only-end
case $G in
    freebsd*|hardenedbsd*|ghostbsd*|netbsd*|alpinebsd*|openbsd*|dragonfly*|omnios*|oi*|haiku*)
        exec "$(dirname "$(realpath "$0")")/ht1-bsd.sh" "$G" "$RUN" "$@" ;;
    # Systems that can't run bko-holt: read off their disks from Linux.
    # (Qubes OS: dom0 has no network, so no SSH: docs/design/qubes.md.)
    redox|sculpt*|qubes*)
        exec "$(dirname "$(realpath "$0")")/ht1-offline.sh" "$G" "$RUN" "$@" ;;
esac
PHASES=("$@")   # the default is the variant's (below): all four, or source and rebuild
W=/home/m/backotter-work
HERE=$(dirname "$(realpath "$0")")
T=$(dirname "$HERE")   # this copy's testvm/ (vm-run, vm-mount, compare/)
[[ -r $HERE/ht1-lib.sh ]] || { echo "ht1: no ht1-lib.sh beside $0" >&2; exit 2; }
# shellcheck source=ht1-lib.sh
. "$HERE/ht1-lib.sh"
# BIN: the debs and bcachefs.  bko-holt: HT_HOLT's file, else HT_HOLT_BIN's
# set, else the promoted holt-bin's linux/bko-holt, vouched for by its
# SHA256SUMS (ht_holt_pick); +img takes the pin's (below).
BIN=/bkoscratch/holttest1d/bin
# GARCH: the guest's architecture (hosts.py's guest_arch: *-arm64 is arm64,
# every other amd64), and PLAT its binaries' platform: linux-arm64's for an
# arm64 guest (bko-holt and rustic-bko in PLAT/ of their sets, the +img pin in
# img-pin/linux-arm64; docs/design/arm64.md A2, A6).  A guest runs only on a
# host of its own architecture: an arm64 one on an aarch64 host (Bigfoot).
GARCH=amd64 PLAT=linux
[[ $G != *-arm64 ]] || GARCH=arm64 PLAT=linux-arm64
if [[ $GARCH == arm64 && $(uname -m) != aarch64 || $GARCH == amd64 && $(uname -m) == aarch64 ]]; then
    echo "ht1: $G is an $GARCH guest, and $(hostname -s) is $(uname -m): run it on a host of its architecture" >&2; exit 2
fi
# t2-only: rescue
# "rescue" (docs/design/rescue-tui.md, RT14): an +img run (below) whose rebuild is
# bko-rescue's, driven over the image's serial console as a person would, instead of
# bko-holt load's stages over SSH: the source's system.json goes onto the image's config
# partition in the overlay first (config-part.py), this copy's launcher (RT13's
# stick/layer/usr/lib/backotter/console) replaces the image's over SSH, the serial getty is
# restarted so that the launcher starts bko-rescue there, and rescue-drive.py answers its
# screens through img-boot.py's relay (IMG_BOOT_RELAY): plain mode, or with
# HT_RESCUE_UI=full the full screen held to screen.py's interpreter.  No refusals, dry run or
# stages of ht1.sh's own: bko-rescue's one load --through close is the rebuild; verify is
# as ever.  HT_RESCUE_BIN=FILE puts FILE on the image as its bko-rescue (and this copy's
# bko-store beside it), for a bko-rescue newer than the pin's; HT_RESCUE_HOLT=FILE puts FILE
# there as its bko-holt, and the dumps are FILE's too.
# HT_RESCUE_REST=1 (bko-backup.md, BB12): the repository is reached over a REST server of
# this run's own on the host's loopback (10.0.2.2 from the image) that wants a login;
# system.json has its address with the user's name and no password, which is typed at
# bko-rescue's "Log in to", a wrong one first; afterwards nothing on the image, its config
# partition, any command line sampled during the restore or the run's logs may hold it.
# Plain mode, in GUEST-rescue, is HoltTest2's cell GUEST+rescue; full mode, in
# GUEST-rescue-full, and HT_RESCUE_REST=1 are no cell and write no Test2 ledger row.  In a
# Test2 run (T2_CELLS) the two binaries aren't the pin's but what the next image will carry:
# rescue-bin's bko-rescue (stick/img-refresh-rescue.sh's set) and the run's own bko-holt
# (HT_HOLT_BIN's, CODE's build).  (A t2-only block, as these below: only the +rescue cells
# key them, and they do nothing in another run.)
RESCUE="" RESCUE_UI="" RESCUE_FAILED=""
if [[ ${HT_VARIANT:-} == rescue ]]; then
    RESCUE_UI=${HT_RESCUE_UI:-plain}
    [[ $RESCUE_UI == plain || $RESCUE_UI == full ]] || { echo "HT_RESCUE_UI: plain or full, not $RESCUE_UI" >&2; exit 2; }
    [[ -z ${T2_CELLS:-} ]] || export HT_RESCUE_BIN=${HT_RESCUE_BIN:-$W/rescue-bin/$PLAT/bko-rescue}
    for v in HT_RESCUE_BIN HT_RESCUE_HOLT; do
        [[ -z ${!v:-} || ( -f ${!v} && -x ${!v} ) ]] || { echo "ht1: $v: no executable ${!v}" >&2; exit 2; }
    done
    [[ -z ${HT_RESCUE_REST:-} || $HT_RESCUE_REST == 1 ]] || { echo "ht1: HT_RESCUE_REST: 1 or unset, not $HT_RESCUE_REST" >&2; exit 2; }
    for c in ${HT_RESCUE_REST:+restic-rest-server setpriv}; do
        command -v "$c" >/dev/null || { echo "ht1: HT_RESCUE_REST: no $c on $(hostname -s)" >&2; exit 2; }
    done
    # (The variant's own inputs: checked here, and their sha256s in logs/manifest.txt.)
    RESCUE_INPUTS=("$HERE/config-part.py" "$HERE/rescue-drive.py" "$HERE/img-boot.py" "$T/rescue/drive.py" "$T/rescue/screen.py"
                   "$(dirname "$T")/stick/layer/usr/lib/backotter/console" "$(dirname "$T")/stick/layer/usr/local/bin/bko-store")
    for f in "${RESCUE_INPUTS[@]}"; do
        [[ -r $f ]] || { echo "ht1: HT_VARIANT=rescue: no $f in this copy" >&2; exit 2; }
    done
    for c in mmd mcopy mdir qemu-io; do
        command -v "$c" >/dev/null || { echo "ht1: HT_VARIANT=rescue: no $c on $(hostname -s) (mtools, qemu-utils)" >&2; exit 2; }
    done
    RESCUE=1 HT_VARIANT=img
    if [[ $RESCUE_UI != plain ]]; then
        ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_RESCUE_UI=$RESCUE_UI is no cell's run: the +rescue cells are plain mode's)" >&2; }
    elif [[ -n ${HT_RESCUE_REST:-} ]]; then
        ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_RESCUE_REST=1 is no cell's run: the +rescue cells' repository is on the share)" >&2; }
    fi
fi
# t2-only-end
HOLT=""; [[ ${HT_VARIANT:-} == img ]] || ht_holt_pick "$PLAT"
# HT_VARIANT (README's HoltTest1D plan): "bigger" rebuilds onto disks 1 GiB
# bigger than the source's (GPT's backup header must move to the new end);
# "oneshot" runs the whole rebuild as one `--through close` command, as an
# administrator would; "degraded" runs the source with its last disk
# detached (a RAID member's: its arrays degraded), so load recreates those
# arrays with "missing" slots onto one disk fewer, and the restored machine
# must boot degraded too; "img" rebuilds from BackOtter's own rescue image
# (ImgTest2's panel: below).  A variant has a directory of its own, GUEST-VARIANT.
# The fitting variants (README "The fitting variants") give load
# --fit-largest, which contracts or expands the largest partition of each
# disk: "smaller" rebuilds onto disks 1 GiB smaller than the source's and
# "fitbigger" onto disks 1 GiB bigger, both judged with judge.py --fit;
# "nearfull" fills the source's / first and "refuse" takes a guest whose
# largest partition is a stack load won't fit, and both check that plan
# refuses and writes nothing, so neither backs up or restores anything.
VARIANT=${HT_VARIANT:-}
# t2-only: reformat-*
# "reformat-TYPE" (HoltTest2's GUEST+reformat-TYPE cells) is a plain run with
# HT_REFORMAT="/=TYPE" (HT_REFORMAT's above; one set too must say just that),
# in a directory of its own, GUEST-reformat-TYPE; judge.py gets the
# --reformat as under HT_REFORMAT.  (A t2-only block: only those cells key
# these lines, testvm/test2/t2lib/keys.py only_text, so it must do nothing in
# any other run.)
RF_VARIANT=""
if [[ $VARIANT == reformat-* ]]; then
    [[ $VARIANT =~ ^reformat-[a-z0-9]+$ ]] || { echo "HT_VARIANT=reformat-TYPE, TYPE a filesystem type: not $VARIANT" >&2; exit 2; }
    [[ -z ${HT_REFORMAT:-} || $HT_REFORMAT == "/=${VARIANT#reformat-}" ]] ||
        { echo "HT_VARIANT=$VARIANT is HT_REFORMAT=/=${VARIANT#reformat-}, not HT_REFORMAT=$HT_REFORMAT" >&2; exit 2; }
    export HT_REFORMAT=/=${VARIANT#reformat-}
    RF_VARIANT=$VARIANT VARIANT=""
fi
# t2-only-end
# t2-only: json
# "json" (docs/design/holt-json.md, "Testing"; RT10j) is a plain run whose
# rebuild and verify run again with --json (ht1-json.sh), in a directory of
# its own, GUEST-json: HoltTest2's GUEST+json cells.  (Only those cells key
# these blocks, and they do nothing in any other run.)
JSON_RUN=""
[[ $VARIANT != json ]] || JSON_RUN=1 VARIANT=""
# t2-only-end
case $VARIANT in ""|bigger|oneshot|degraded|img|smaller|fitbigger|nearfull|refuse|bs2) ;;
    *) echo "HT_VARIANT: bigger, oneshot, degraded, img, smaller, fitbigger, nearfull, refuse or bs2" >&2; exit 2 ;;
esac
# HT_FIT=fill (holt-json.md's RT10n, J16): with HT_VARIANT=bigger, load is
# given --fit SRC=fill for each source disk instead of nothing, so each
# disk's largest partition takes the whole extra GiB, no percentage capping
# it; the fit checks run first and judge.py holds the geometry as for
# fitbigger, uncapped (no --fit-pct).  Its directory is GUEST-bigger-fill.
# HT_FIT=fill-lv (holt-json.md's open question 37): as fill, with --fit
# SRC=fill-lv, so where the largest partition holds LVM (or LVM inside
# LUKS) the new extents all go to /'s LV (else the largest), its
# filesystem with it; judged with judge.py --fit-lv.  Its directory is
# GUEST-bigger-fill-lv.
# HT_FIT=PCT (1 to 99; RT10n's review fixes): with HT_VARIANT=bigger or
# smaller, each source disk's own --fit SRC=PCT instead of --fit-largest,
# judged with --fit-pct PCT (past --fit-largest's 50, so a shrink of 51 to
# 99 % is tried).  Its directory is GUEST-VARIANT-fitPCT.
FIT_FILL="" FIT_OWN=""
case ${HT_FIT:-} in
    "") ;;
    fill|fill-lv)
          [[ $VARIANT == bigger && $G != tinyhat* ]] ||
              { echo "HT_FIT=$HT_FIT goes with HT_VARIANT=bigger (not Tiny Hat, which grows THDATA itself)" >&2; exit 2; }
          FIT_FILL=1 FIT_OWN=$HT_FIT ;;
    [1-9]|[1-9][0-9])
          [[ ($VARIANT == bigger || $VARIANT == smaller) && $G != tinyhat* ]] ||
              { echo "HT_FIT=PCT goes with HT_VARIANT=bigger or smaller (not Tiny Hat)" >&2; exit 2; }
          FIT_OWN=$HT_FIT ;;
    *) echo "HT_FIT: fill, fill-lv, a percentage 1 to 99, or unset" >&2; exit 2 ;;
esac
# HT_DELTA_GIB=N (RT10n's review fixes): with HT_VARIANT=bigger, fitbigger
# or smaller, the targets are N GiB bigger or smaller than the source's
# disks instead of 1, so a fit far past 50 % (or, with fill, past 99 %) is
# run on a guest.  Its directory gains -Ng.
if [[ -n ${HT_DELTA_GIB:-} ]]; then
    [[ $HT_DELTA_GIB =~ ^[1-9][0-9]{0,3}$ && $VARIANT =~ ^(bigger|fitbigger|smaller)$ && $G != tinyhat* ]] ||
        { echo "HT_DELTA_GIB: a whole number of GiB, with HT_VARIANT=bigger, fitbigger or smaller (not Tiny Hat)" >&2; exit 2; }
fi
# t2-only: rolog
# HT_ROLOG=1 (docs/design/rolog.md, R2 and R3): a plain vanilla3 run whose
# source, once its baseline boots are done, has its other root (btrfs) and
# init LV (ext4) left with dirty logs (testvm/rolog/dirty-guest.sh: a marker
# fsynced, then a reset with no unmount).  The live dump is taken twice: with
# dmsetup hidden (both unread, fs_log) and as it is (both read, the logs
# replayed into throwaway snapshots), the source's two devices unwritten and
# still dirty after each.  The backup mounts the two as the dump's hints say
# (`bko-holt ro-mount`), and the restored disk must hold both markers.  (No
# Test2 cell is a rolog one: these blocks key no cell, and such a run writes
# no ledger row, which would count for the plain vanilla3 cell.)
ROLOG=""
if [[ -n ${HT_ROLOG:-} ]]; then
    [[ $HT_ROLOG == 1 && $G == vanilla3 && -z $VARIANT && -z $RF_VARIANT && -z $JSON_RUN && -z ${HT_REFORMAT:-} ]] ||
        { echo "HT_ROLOG=1 goes with a plain vanilla3 run" >&2; exit 2; }
    ROLOG=1
    ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_ROLOG is not the plain cell's run)" >&2; }
    [[ -x $T/rolog/make-dirty && -r $T/rolog/dirty-guest.sh ]] || { echo "ht1: HT_ROLOG: no $T/rolog/make-dirty and dirty-guest.sh" >&2; exit 2; }
fi
# t2-only-end
# HT_REFORMAT: load's --reformat, one per MOUNT=TYPE.
REFORMAT=()
for f in ${HT_REFORMAT:-}; do
    [[ $f == /*=* ]] || { echo "HT_REFORMAT: MOUNT=TYPE ..., not $f" >&2; exit 2; }
    REFORMAT+=(--reformat "$f")
done
# t2-only: luksunread
# A LUKS2 header the dump can't read (README's section of that name), with
# HT_SOURCE_PREP=prep/luks-damage-first.sh or prep/luks-damage-both.sh, whose
# last line names the device (LUKS-UNREAD DEV) ht1.sh damages last before the
# dump, by the prep's /run/ht-luks-damage:
# HT_KEEP_LUKS=1 dumps the source with --keep-luks-header all, and puts the
# headers beside the layout for load.  HT_LOAD_ARGS="ARG ..." gives every load
# call from the dry run on those arguments (words of plain characters).  With
# --accept-luks-defaults DEV among them, load without them must first exit 4
# with luks_unread and no other problem, and judge.py lets DEV's cipher, KDF
# and tokens differ.  The dump must have json_error for each device the prep
# names, else the run is HARNESS.  Its header is then put back (the backup
# opens the container offline) and the source dumped again for judge.py
# (dumps/src-read.json), which so holds the restored header to a read one.
# (No Test2 cell sets these: the blocks key no cell and do nothing in another
# run, and such a run writes no ledger row.)
LUNREAD="" LOAD_ARGS=()
if [[ -n ${HT_KEEP_LUKS:-}${HT_LOAD_ARGS:-} ]]; then
    [[ -z ${HT_KEEP_LUKS:-} || $HT_KEEP_LUKS == 1 ]] || { echo "HT_KEEP_LUKS: 1 or unset, not $HT_KEEP_LUKS" >&2; exit 2; }
    [[ -z $VARIANT && -z $RF_VARIANT && -z $JSON_RUN && -z $RESCUE && -z $ROLOG && -z ${HT_REFORMAT:-} ]] ||
        { echo "HT_KEEP_LUKS and HT_LOAD_ARGS go with a plain run" >&2; exit 2; }
    read -ra LOAD_ARGS <<<"${HT_LOAD_ARGS:-}"
    for f in "${LOAD_ARGS[@]}"; do
        [[ $f =~ ^[A-Za-z0-9@%+=:,./_-]+$ ]] || { echo "HT_LOAD_ARGS: $f has a character a shell would take" >&2; exit 2; }
    done
    LUNREAD=1
    ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_KEEP_LUKS and HT_LOAD_ARGS are not the plain cell's run)" >&2; }
fi
# t2-only-end
# t2-only: redump
# HT_SOURCE_REDUMP='NAME=FILE[:off] ...' (ht1-lib.sh's ht_redump_parse, README
# "Comparison runs"): after the source's dump, the source dumped again in the same boot
# by each FILE, with the main dump's flags, into dumps/src-NAME.json; ":off" turns the
# source prep's fault off first (/run/bko-fault/off).
ht_redump_parse
# t2-only-end
# t2-only: late
# The snapshots that load makes after boot, when something goes wrong
# (docs/design/live-first.md, section 6; README "Late snapshots"), on a source
# with HT_SOURCE_PREP=prep/late-snaps.sh or prep/late-big.sh, whose LATE lines
# (logs/source-prep.txt) have the paths:
# HT_LACKS="PATH ...": the snapshots stage must end with 7, and status --json
# name these snapshots, by their paths in the btrfs, as missing and no other.
# HT_LATE_DAMAGE=FILE: before the rebuild, a pack of the backup that holds only
# contents of FILE is cut short (late-pack.py); once the stage has ended so,
# the pack is put back, and the stage, run again, must make what was missing.
# HT_LATE_CUT=N: the rescuer resets itself, nothing synced, while the stage
# fills its Nth snapshot (late-cut.sh).  Go on must then open, and finish
# without restore or boot.
# (No Test2 cell sets these: the blocks key no cell.)
if [[ -n ${HT_LACKS:-}${HT_LATE_DAMAGE:-}${HT_LATE_CUT:-} ]]; then
    [[ $VARIANT =~ ^(smaller)?$ && -z $RF_VARIANT && -z $JSON_RUN && -z $RESCUE && -z $ROLOG && -z $LUNREAD && -z ${HT_REFORMAT:-} && -z ${HT_RESUME:-} && -z ${HT_THROUGH:-} ]] ||
        { echo "HT_LACKS, HT_LATE_DAMAGE and HT_LATE_CUT go with a plain run or HT_VARIANT=smaller" >&2; exit 2; }
    [[ -z ${HT_LATE_CUT:-} || $HT_LATE_CUT =~ ^[1-9][0-9]?$ ]] || { echo "HT_LATE_CUT: a snapshot's number, 1 to 99, not $HT_LATE_CUT" >&2; exit 2; }
    [[ -z ${HT_LATE_DAMAGE:-} || $HT_LATE_DAMAGE == /* && -n ${HT_LACKS:-} && -z ${HT_LATE_CUT:-} ]] ||
        { echo "HT_LATE_DAMAGE: a file's path from the source's /, with HT_LACKS and without HT_LATE_CUT" >&2; exit 2; }
    ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_LACKS, HT_LATE_DAMAGE and HT_LATE_CUT are not the plain cell's run)" >&2; }
fi
# t2-only-end
# t2-only: top-row
# HT_TOP_ROW=1 (README "The btrfs's top level"), for every phase: the backup also has
# what no mount of the source shows, the top level of the btrfs that / is on, and the
# dump that load is given has the row that says so (docs/design/unreached-subvolumes.md).
# Load must then bring all of it back.
if [[ -n ${HT_TOP_ROW:-} ]]; then
    [[ $HT_TOP_ROW == 1 ]] || { echo "HT_TOP_ROW: 1 or unset, not $HT_TOP_ROW" >&2; exit 2; }
    [[ $VARIANT =~ ^(smaller)?$ && -z $RF_VARIANT && -z $JSON_RUN && -z $RESCUE && -z $ROLOG && -z $LUNREAD && -z ${HT_REFORMAT:-} ]] ||
        { echo "HT_TOP_ROW goes with a plain run or HT_VARIANT=smaller" >&2; exit 2; }
    ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_TOP_ROW is not the plain cell's run)" >&2; }
fi
# HT_NOT_MOUNTED=/data, with it: a subvolume that the source's fstab names, without noauto,
# and that wasn't mounted when the backup ran (HT_SOURCE_PREP=prep/biglinux-unreached.sh).
if [[ -n ${HT_NOT_MOUNTED:-} ]]; then
    [[ -n ${HT_TOP_ROW:-} && $HT_NOT_MOUNTED =~ ^(/[A-Za-z0-9._-]+)+$ ]] ||
        { echo "HT_NOT_MOUNTED: a mount point of the source's fstab, with HT_TOP_ROW=1" >&2; exit 2; }
    export VM_MOUNT_SKIP=$HT_NOT_MOUNTED
fi
# t2-only-end
# t2-only: uc24-fde
# (uc24-fde, HoltTest1's cell c, below: no Test2 cell, so no ledger row.)
[[ $G != uc24-fde ]] || ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (uc24-fde has no cell)" >&2; }
# t2-only-end
# t2-only: no-t2-row
# HT_NO_T2_ROW=1 (README "Comparison runs"): the run writes no Test2 ledger row, whatever
# else it sets.  A comparison's run (a fault prep, another bko-holt by HT_HOLT_BIN) isn't
# its cell's, and rows_holt's DEBUG_ENV doesn't know HT_HOLT_BIN, so its row would count
# for holt:GUEST, a planned FAIL too.  (No Test2 cell sets it.)
case ${HT_NO_T2_ROW:-} in
    "") ;;
    1) ht_t2_row() { echo "${0##*/}: note: no Test2 ledger row (HT_NO_T2_ROW=1)" >&2; } ;;
    *) echo "HT_NO_T2_ROW: 1 or unset, not $HT_NO_T2_ROW" >&2; exit 2 ;;
esac
# t2-only-end
# t2-only: key-file-from
# HT_KEY_FILE_FROM=STAGE (README "Comparison runs"; crypttab-key-link's mixed case): the
# --key-file arguments ht1.sh gives load for the source's encrypted volumes are left out
# of the dry run and of every stage before STAGE (and of the status calls after them),
# and given to STAGE and every stage after it, as one who made the containers without a
# key file and booted with one would.  boot: the containers are made with load's
# temporary key, which the boot stage's key step removes.  A plain run only, and a source
# with a passphrase (else the rebuild says the run tests nothing, a harness FAIL).
# (No Test2 cell sets it.)
KFF="" KFF_KEYS=() KFF_REST=()
if [[ -n ${HT_KEY_FILE_FROM:-} ]]; then
    case $HT_KEY_FILE_FROM in partition|assemble|format|mount|restore|boot|close) ;;
        *) echo "HT_KEY_FILE_FROM: a load stage (partition, assemble, format, mount, restore, boot, close), not $HT_KEY_FILE_FROM" >&2; exit 2 ;;
    esac
    [[ -z $VARIANT && -z $RF_VARIANT && -z $JSON_RUN && -z $RESCUE && -z $ROLOG && -z $LUNREAD && -z ${HT_REFORMAT:-} && -z ${HT_RESUME:-} ]] ||
        { echo "HT_KEY_FILE_FROM goes with a plain run (no HT_VARIANT, HT_REFORMAT, HT_ROLOG, HT_KEEP_LUKS, HT_LOAD_ARGS or HT_RESUME)" >&2; exit 2; }
    KFF=$HT_KEY_FILE_FROM
fi
# The --key-file pairs of FLAGS (load's flags) into KFF_KEYS, and the others into
# KFF_REST.  Exit 1 when there are none (the harness's FAIL said).
kff_split() {  # FLAG...
    local a=("$@") i
    KFF_KEYS=() KFF_REST=()
    for ((i = 0; i < ${#a[@]}; i++)); do
        if [[ ${a[i]} == --key-file ]] && ((i + 1 < ${#a[@]})); then KFF_KEYS+=(--key-file "${a[i + 1]}"); i=$((i + 1))
        else KFF_REST+=("${a[i]}"); fi
    done
    if ((${#KFF_KEYS[@]} == 0)); then
        harness "HT_KEY_FILE_FROM=$KFF: load gets no --key-file for this source, so the run tests nothing"; return 1
    fi
    say "note: HT_KEY_FILE_FROM=$KFF: ${KFF_KEYS[*]} left out of the dry run and the stages before $KFF, given from $KFF on"
}
# t2-only-end
# t2-only: new-passphrase
# HT_NEW_PASSPHRASE=1 (README "Comparison runs"; KL-M's option (b) in the comparisons of
# 2026-12-23): assemble's prompt for a new passphrase, emulated on a container that has
# none.  Load asks for one beside its temporary key where GRUB reads /boot through the
# container or the encrypt hook opens it with a key file of its own (load/commands.rs's
# `ask`), and ht1's ssh types nothing.  Here, between the restore and boot stages, each
# container of a --key-file NAME=FILE that HT_KEY_FILE_FROM kept from assemble, which so
# made it with load's temporary key /run/bko-holt/keys/NAME, gets FILE (the share's
# passphrase) in a keyslot of its own: cryptsetup luksAddKey --key-file=THAT KEY, with
# that luksFormat's own --pbkdf options (and LUKS2's --hash=), as the prompt's luksAddKey
# has them.  It tests the boot stage's key step beside a key the user keeps (the
# temporary key's removal), not the prompt.  It goes with HT_KEY_FILE_FROM at format,
# mount, restore or boot (the first three read no --key-file, so they act as boot does),
# not close: the boot stage would then have no --key-file, and its key step (the restored
# key file added unless it opens the container, then the temporary key removed) leaves
# one keyslot whichever bko-holt runs it, so the run could show nothing; and with
# HT_NO_T2_ROW=1: such a run is not its cell's.  (No Test2 cell sets it.)
NEWPASS=""
if [[ -n ${HT_NEW_PASSPHRASE:-} ]]; then
    [[ $HT_NEW_PASSPHRASE == 1 ]] || { echo "HT_NEW_PASSPHRASE: 1 or unset, not $HT_NEW_PASSPHRASE" >&2; exit 2; }
    case $KFF in format|mount|restore|boot) ;;
        *) echo "HT_NEW_PASSPHRASE goes with HT_KEY_FILE_FROM=format, mount, restore or boot (assemble without --key-file, so with load's temporary key, and the boot stage with it), not ${KFF:-none}" >&2; exit 2 ;;
    esac
    [[ ${HT_NO_T2_ROW:-} == 1 ]] || { echo "HT_NEW_PASSPHRASE goes with HT_NO_T2_ROW=1" >&2; exit 2; }
    case ${HT_THROUGH:-} in ""|boot|close) ;;
        *) echo "HT_NEW_PASSPHRASE: its step comes before the boot stage, which HT_THROUGH=$HT_THROUGH leaves out" >&2; exit 2 ;;
    esac
    NEWPASS=1
fi
# The step, before the boot stage, in the rescuer (rkey): for each NAME=FILE of KFF_KEYS,
# the last luksFormat in load.log (logs/rebuild-newpass-load.log) whose key is
# /run/bko-holt/keys/NAME (a '/' in NAME as '_': load's temp_key_name); then that
# luksAddKey, a check that FILE opens the container, and its luksDump
# (logs/rebuild-newpass.txt).  The note names the luksAddKey, and whether FILE has the
# bytes of the key file crypttab gives NAME in the restored tree.  A NAME with no such
# luksFormat (a ZFS encryption root's) is left as it is, and said.  Exit 1 (a harness
# FAIL said) when the luksFormat names a keyslot (--key-slot=: which one the prompt
# would take isn't known here), when assemble asked for a passphrase itself (a
# luksAddKey of its own with the temporary key), when the add or the check fails, or
# when no container had the temporary key.
newpass_add() {
    local f=$R/logs/rebuild-newpass.txt log=$R/logs/rebuild-newpass-load.log i name file out rc n=0 same L=()
    : > "$f"
    TMO=120 sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$log" 2>> "$f" ||
        { harness "HT_NEW_PASSPHRASE: the rescuer's load.log couldn't be read before the boot stage (logs/rebuild-newpass.txt)"; return 1; }
    for ((i = 1; i < ${#KFF_KEYS[@]}; i += 2)); do
        name=${KFF_KEYS[i]%%=*} file=${KFF_KEYS[i]#*=}
        out=$(python3 -I - "$log" "/run/bko-holt/keys/${name//\//_}" "$file" "$S/layout.json" "$name" 2>&1 <<'PY'
import json, shlex, sys
log, tmp, new, layout, name = sys.argv[1:]
# The last luksFormat whose key is TMP, and a luksAddKey with TMP after it (assemble's prompt).
fmt = asked = None
with open(log, encoding="utf-8", errors="replace") as f:
    for line in f:
        if tmp not in line:
            continue
        try:
            w = shlex.split(line)
        except ValueError:
            continue
        keys = [x[len("--key-file="):] for x in w if x.startswith("--key-file=")]
        keys += [w[j + 1] for j in range(len(w) - 1) if w[j] == "--key-file"]
        if tmp not in keys:
            continue
        if "luksFormat" in w:
            fmt, asked = w, None
        elif fmt is not None and "luksAddKey" in w and asked is None:
            asked = w
if fmt is None:
    print(f"load.log has no luksFormat with the temporary key {tmp}")
    sys.exit(3)
if asked is not None:
    sys.exit(f"assemble asked for a new passphrase itself ({shlex.join(asked)}): there is no prompt to stand for")
args = fmt[fmt.index("luksFormat") + 1:]
slot = [x for x in args if x.startswith("--key-slot")]
if slot:
    sys.exit(f"its luksFormat names a keyslot ({slot[0]}): which one assemble's prompt would take isn't known here")
dev = args[-1] if args else ""
if not dev.startswith("/dev/"):
    sys.exit(f"its luksFormat's last word {dev!r} isn't a device")
# The prompt's own options (load/commands.rs's `ask`): luksFormat's --pbkdf*, and LUKS2's --hash=.
luks1 = "--type=luks1" in args
opts = [x for x in args if x.startswith("--pbkdf") or (not luks1 and x.startswith("--hash="))]
key = ""
try:
    with open(layout, encoding="utf-8") as f:
        tab = json.load(f)["storage"].get("crypttab") or []
    key = next((e.get("key_file") or "" for e in tab if isinstance(e, dict) and e.get("name") == name), "")
except (OSError, ValueError, KeyError, TypeError, AttributeError):
    pass
key = key if isinstance(key, str) and key.startswith("/") else ""
print(dev)
print(shlex.join(["cryptsetup", "luksAddKey", f"--key-file={tmp}", *opts, dev, new]))
print(shlex.join(["cryptsetup", "open", "--test-passphrase", f"--key-file={new}", dev])
      + "; r=$?; " + shlex.join(["cryptsetup", "luksDump", dev]) + "; exit $r")
print(shlex.join(["cmp", "-s", new, "/mnt/bko-target" + key]) if key else "")
print(key)
PY
        ); rc=$?
        if ((rc == 3)); then say "note: HT_NEW_PASSPHRASE: $name: $out, so it isn't a container assemble made with it: left as it is"; continue; fi
        ((rc == 0)) || { harness "HT_NEW_PASSPHRASE: $name: ${out//$'\n'/ }"; return 1; }
        mapfile -t L <<<"$out"
        printf '+ %s\n' "${L[1]}" >> "$f"
        TMO=600 sshk "$rkey" "${L[1]}" >> "$f" 2>&1 ||
            { harness "HT_NEW_PASSPHRASE: $name: its luksAddKey failed (logs/rebuild-newpass.txt: $(grep -v '^$' "$f" | tail -n 1))"; return 1; }
        printf '+ %s\n' "${L[2]}" >> "$f"
        TMO=600 sshk "$rkey" "${L[2]}" >> "$f" 2>&1 ||
            { harness "HT_NEW_PASSPHRASE: $name: $file doesn't open ${L[0]} after its luksAddKey (logs/rebuild-newpass.txt)"; return 1; }
        same=""
        if [[ -n ${L[3]:-} ]]; then
            TMO=120 sshk "$rkey" "${L[3]}" >> "$f" 2>&1
            case $? in
                0) same="; the restored key file ${L[4]} has its bytes" ;;
                1) same="; the restored key file ${L[4]} has other bytes" ;;
                *) same="; whether the restored key file ${L[4]} has its bytes couldn't be read" ;;
            esac
        fi
        say "note: HT_NEW_PASSPHRASE: $name: $file added to ${L[0]} with the temporary key, as assemble's prompt for a new passphrase would have, and opens it: ${L[1]}$same"
        n=$((n + 1))
    done
    ((n > 0)) || { harness "HT_NEW_PASSPHRASE: assemble made no container with load's temporary key, so there is no prompt to stand for, and the run tests nothing"; return 1; }
}
# t2-only-end
# t2-only: answer-prompt
# HT_ANSWER_PROMPT=1 (README "Comparison runs"; crypttab-key-link's mixed case on
# debian13-hostile and linuxlite82): load's own prompts for a new passphrase in assemble,
# answered, where HT_NEW_PASSPHRASE only stands for one.  Load asks beside its temporary
# key where GRUB reads /boot through the container or a key file crypttab doesn't name
# opened it: `cryptsetup luksAddKey --key-file=TMP ... DEV` with load's own stdin
# (load/exec.rs run_cmd).  With no terminal there cryptsetup reads one line of it a
# prompt, byte by byte, so the next prompt has the next line, and at its end fails
# ("Nothing to read on input."): it never waits.  So assemble gets the share's
# passphrase (what --key-file gives the boot stage) on its stdin, as lines, two for each
# container (one that has no key file at all asks at luksFormat and at open): read in the
# rescuer from the share, never in an argument or a log.  It goes with HT_KEY_FILE_FROM
# at format, mount, restore or boot and with HT_NO_T2_ROW=1, not with HT_NEW_PASSPHRASE.
# (No Test2 cell sets it.)
ANSWER=""
if [[ -n ${HT_ANSWER_PROMPT:-} ]]; then
    [[ $HT_ANSWER_PROMPT == 1 ]] || { echo "HT_ANSWER_PROMPT: 1 or unset, not $HT_ANSWER_PROMPT" >&2; exit 2; }
    case $KFF in format|mount|restore|boot) ;;
        *) echo "HT_ANSWER_PROMPT goes with HT_KEY_FILE_FROM=format, mount, restore or boot (assemble without --key-file, so with prompts, and the boot stage with it), not ${KFF:-none}" >&2; exit 2 ;;
    esac
    [[ -z $NEWPASS ]] || { echo "HT_ANSWER_PROMPT answers assemble's own prompt, HT_NEW_PASSPHRASE stands for one it hasn't: set one of them" >&2; exit 2; }
    [[ ${HT_NO_T2_ROW:-} == 1 ]] || { echo "HT_ANSWER_PROMPT goes with HT_NO_T2_ROW=1" >&2; exit 2; }
    case ${HT_THROUGH:-} in ""|boot|close) ;;
        *) echo "HT_ANSWER_PROMPT: the boot stage's key step is what it is for, which HT_THROUGH=$HT_THROUGH leaves out" >&2; exit 2 ;;
    esac
    ANSWER=1
fi
# load_step's assemble call with those lines, then what it asked, from this call's part of
# load.log (logs/rebuild-answer-load.log): each luksAddKey with a temporary key and no new
# key file is a prompt, and the passphrase must open its container, in the keyslot it
# names if it names one (logs/rebuild-answer.txt, with the container's luksDump: the
# temporary key's keyslot is still there).  Exit 1 with a harness FAIL said: a prompt left
# unanswered, one answered with something else, or no such prompt at all, so that no run
# passes that tests nothing.  Any other failure of load is load_step's own FAIL.
answer_load_step() {  # WANT NAME ARG...
    local want=$1 name=$2; shift 2
    local got i out rc dev slot tmp cmd key lines=${#KFF_KEYS[@]} f=$R/logs/rebuild-answer.txt log=$R/logs/rebuild-answer-load.log asked=()
    : > "$f"
    ht_load_try "$R/logs/rebuild-$name.out" "$R/logs/rebuild-$name.err" sshk "$rkey" "echo $HT_STARTED; i=0; while [ \$i -lt $lines ]; do cat /mnt/share/passphrase; echo; i=\$((i + 1)); done 2>/dev/null | $RHOLT load /mnt/share/layout.json $*"
    got=$?
    if [[ $got != "$want" ]]; then
        if grep -qF 'Nothing to read on input' "$R/logs/rebuild-$name.err"; then
            harness "HT_ANSWER_PROMPT: load $name: exit $got, a prompt left unanswered (logs/rebuild-$name.err)"
        else
            bad "load $name: exit $got, want $want: $(grep -v '^$' "$R/logs/rebuild-$name.err" | tail -3 | tr '\n' ' ')"
        fi
        return 1
    fi
    ok "load $name (exit $got)"
    TMO=120 sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$log" 2>> "$f" ||
        { harness "HT_ANSWER_PROMPT: the rescuer's load.log couldn't be read after $name (logs/rebuild-answer.txt)"; return 1; }
    out=$(python3 -I - "$log" 2>&1 <<'PY'
import shlex, sys
# The last load call's `cryptsetup luksAddKey --key-file=TMP ... DEV`: "DEV SLOT TMP", SLOT - for none named.
asked = []
with open(sys.argv[1], encoding="utf-8", errors="replace") as f:
    for line in f:
        if line.startswith("==== bko-holt load "):
            asked = []
        if not line.startswith("cryptsetup luksAddKey "):
            continue
        w = shlex.split(line)[2:]
        words = [x for x in w if not x.startswith("--")]
        opts = dict(x[2:].split("=", 1) for x in w if x.startswith("--") and "=" in x)
        tmp = opts.get("key-file", "")
        # (A second word is the new key's file: no prompt.)
        if len(words) == 1 and words[0].startswith("/dev/") and tmp.startswith("/run/bko-holt/keys/"):
            asked.append(f"{words[0]} {opts.get('key-slot', '-')} {tmp}")
print("\n".join(asked))
PY
    ); rc=$?
    ((rc == 0)) || { harness "HT_ANSWER_PROMPT: load.log couldn't be read for assemble's prompts: ${out//$'\n'/ }"; return 1; }
    while read -r dev slot tmp; do
        [[ -n $dev ]] || continue
        cmd="cryptsetup open --test-passphrase$([[ $slot == - ]] || echo " --key-slot=$slot") --key-file=/mnt/share/passphrase $dev"
        printf '+ %s\n' "$cmd" >> "$f"
        TMO=600 sshk "$rkey" "$cmd; r=\$?; cryptsetup luksDump $dev; exit \$r" < /dev/null >> "$f" 2>&1 ||
            { harness "HT_ANSWER_PROMPT: assemble asked for $dev's new passphrase, and the share's doesn't open it$([[ $slot == - ]] || echo " by keyslot $slot") (logs/rebuild-answer.txt)"; return 1; }
        say "note: HT_ANSWER_PROMPT: assemble asked for $dev's new passphrase beside its temporary key, and has the share's$([[ $slot == - ]] || echo " in keyslot $slot")"
        asked+=("${tmp##*/}")
    done <<<"$out"
    ((${#asked[@]} > 0)) || { harness "HT_ANSWER_PROMPT: assemble asked for no passphrase beside a temporary key, so the run tests nothing (HT_NEW_PASSPHRASE=1 stands for a prompt)"; return 1; }
    for ((i = 1; i < ${#KFF_KEYS[@]}; i += 2)); do
        key=${KFF_KEYS[i]%%=*}
        [[ " ${asked[*]} " == *" ${key//\//_} "* ]] || say "note: HT_ANSWER_PROMPT: $key: assemble asked for no passphrase beside a temporary key"
    done
}
# t2-only-end
# t2-only: probe
# HT_PROBE=FILE (README "Comparison runs"; R11's probe/zfs-r11-probe.sh): a read-only
# script of the test's, copied to /run/ht-probe and run as root by sh (TMO 300) in the
# source right after its dump (logs/probe-src.txt, stderr probe-src.err) and in the
# restored system once its boot has settled, before its dump (logs/probe-dst.txt).  Its
# exit status goes to logs/probe-src.rc and probe-dst.rc and is never a verdict: an
# oracle that doesn't go through bko-holt's dump, judged by hand or by cmp-rig.py.  It
# goes with HT_NO_T2_ROW=1: such a run is not its cell's.  HT_PROBE_KEY=1 (probe/luks-keyslots.sh):
# the guest's passphrase for the script, over ssh's stdin into /run/ht-probe-pass (root's
# alone, in the guest's RAM) and gone after it.  (No Test2 cell sets them.)
PROBE=""
if [[ -n ${HT_PROBE:-} ]]; then
    [[ -f $HT_PROBE && -r $HT_PROBE ]] || { echo "HT_PROBE: no file $HT_PROBE" >&2; exit 2; }
    [[ ${HT_NO_T2_ROW:-} == 1 ]] || { echo "HT_PROBE goes with HT_NO_T2_ROW=1" >&2; exit 2; }
    PROBE=$(realpath "$HT_PROBE")
fi
[[ ${HT_PROBE_KEY:-1} == 1 ]] || { echo "HT_PROBE_KEY: 1 or unset, not $HT_PROBE_KEY" >&2; exit 2; }
[[ -z ${HT_PROBE_KEY:-} || -n $PROBE ]] || { echo "HT_PROBE_KEY goes with HT_PROBE" >&2; exit 2; }
# ht_probe src|dst KEY: PROBE run in the guest up on PORT, its records in logs/probe-WHO.*.
ht_probe() {
    [[ -n $PROBE ]] || return 0
    local f=$R/logs/probe-$1 rc
    if ! scpk "$2" "$PROBE" root@127.0.0.1:/run/ht-probe 2> "$f.err"; then
        rc=scp; : > "$f.txt"
    elif [[ ${HT_PROBE_KEY:-} == 1 ]] && ! printf '%s' "$(cat "$gpass")" | sshk "$2" 'umask 077; cat > /run/ht-probe-pass' 2>> "$f.err"; then
        rc=key; : > "$f.txt"
    else
        TMO=300 sshk "$2" 'sh /run/ht-probe; r=$?; rm -f /run/ht-probe; exit $r' > "$f.txt" 2>> "$f.err"; rc=$?
    fi
    [[ ${HT_PROBE_KEY:-} != 1 ]] || sshk "$2" 'rm -f /run/ht-probe-pass' 2>> "$f.err"
    echo "$rc" > "$f.rc"
    say "note: HT_PROBE ${PROBE##*/} in the $([[ $1 == src ]] && echo source || echo "restored system"): exit $rc, $(wc -l < "$f.txt" | tr -d ' ') lines (logs/probe-$1.txt)"
}
# t2-only-end
# t2-only: source-disks
# HT_SOURCE_DISKS='SIZE[,SIZE...]' (README "Comparison runs"; the whole-disk comparison of
# 2026-12-23): blank disks (1G, 512M) after the source's own, for a prep to lay out
# (prep/wd-*.sh).  Each is a disk like those from then on: in every boot, with a target of
# its own mapped and erased; the backup reads what is on it as a whole (vm-mount's
# VM_MOUNT_WHOLE_DISKS).  HT_SOURCE_PREP_KEY=1: the guest's passphrase for the prep, in the
# source's /run/ht-prep-pass (root's alone) before each of its rounds, gone after it.
# A plain run only, with HT_NO_T2_ROW=1: such a run is not its cell's.  (No Test2 cell sets them.)
SDISKS=()
if [[ -n ${HT_SOURCE_DISKS:-}${HT_SOURCE_PREP_KEY:-} ]]; then
    [[ -z ${HT_SOURCE_DISKS:-} ]] || IFS=, read -ra SDISKS <<<"$HT_SOURCE_DISKS"
    for i in "${SDISKS[@]}"; do [[ $i =~ ^[1-9][0-9]*[MG]$ ]] || { echo "HT_SOURCE_DISKS: sizes as 512M or 1G, by commas, not '$HT_SOURCE_DISKS'" >&2; exit 2; }; done
    [[ ${HT_SOURCE_PREP_KEY:-1} == 1 ]] || { echo "HT_SOURCE_PREP_KEY: 1 or unset, not $HT_SOURCE_PREP_KEY" >&2; exit 2; }
    [[ ${HT_NO_T2_ROW:-} == 1 ]] || { echo "HT_SOURCE_DISKS and HT_SOURCE_PREP_KEY go with HT_NO_T2_ROW=1" >&2; exit 2; }
    [[ -z $VARIANT && -z $RF_VARIANT && -z $JSON_RUN && -z $RESCUE && -z $ROLOG && -z $LUNREAD && -z ${HT_REFORMAT:-} && -z ${HT_RESUME:-} ]] ||
        { echo "HT_SOURCE_DISKS and HT_SOURCE_PREP_KEY go with a plain run (no HT_VARIANT, HT_REFORMAT, HT_ROLOG, HT_KEEP_LUKS, HT_LOAD_ARGS or HT_RESUME)" >&2; exit 2; }
fi
# prep_key put|drop: the guest's passphrase as the prep's file (as the share's: no final newline), or that gone.
prep_key() {
    [[ ${HT_SOURCE_PREP_KEY:-} == 1 ]] || return 0
    if [[ $1 == put ]]; then printf '%s' "$(cat "$gpass")" | sshk "$gkey" 'umask 077; cat > /run/ht-prep-pass'
    else sshk "$gkey" 'rm -f /run/ht-prep-pass'; fi
}
# t2-only-end
# DELTA: how far the targets are from the source's disks.  FIT: load is given
# --fit-largest FIT_PCT, so it fits the layout to them.  FITONLY: the run is a
# refusal, and stops after plan.
DELTA=0 FIT="" FITONLY="" FIT_PCT=10
case $VARIANT in
    bigger)              DELTA=$((1 << 30)); [[ -z $FIT_OWN ]] || FIT=1 ;;
    fitbigger)           DELTA=$((1 << 30)); FIT=1 ;;
    smaller)             DELTA=-$((1 << 30)); FIT=1 ;;
    nearfull|refuse)     DELTA=-$((1 << 30)); FIT=1; FITONLY=1 ;;
esac
# Tiny Hat (docs/design/tinyhat.md, HoltTest1's cells c and d): an 8 GiB
# guest restored onto 12 GiB, which Tiny Hat grows THDATA into at its first
# boot (no --fit-largest), and onto 6 GiB under --fit-largest, which takes
# 2 GiB (27 %) of THDATA's 7.3: 30 %.
case $G:$VARIANT in
    tinyhat*:bigger)     DELTA=$((4 << 30)) ;;
    tinyhat*:smaller)    DELTA=-$((2 << 30)) FIT_PCT=30 ;;
esac
[[ -z ${HT_DELTA_GIB:-} ]] || DELTA=$(( (DELTA < 0 ? -1 : 1) * (HT_DELTA_GIB << 30) ))
[[ $FIT_OWN != [0-9]* ]] || FIT_PCT=$FIT_OWN
# FITA: load's fit flags (HT_FIT's are set per source disk once the rebuild
# knows its map); JPCT: judge.py's cap for them, none for fill, and
# --fit-lv for fill-lv.
FITA=(--fit-largest "$FIT_PCT%") JPCT=(--fit-pct "$FIT_PCT")
[[ -z $FIT_FILL ]] || JPCT=()
[[ $FIT_OWN != fill-lv ]] || JPCT=(--fit-lv)
if [[ -n $FITONLY ]]; then
    HT_DONE_PHASE=rebuild   # ht1-lib's ht_end: the run is whole after it
    [[ ${#PHASES[@]} -gt 0 ]] || PHASES=(source rebuild)
    for p in "${PHASES[@]}"; do
        [[ $p == source || $p == rebuild ]] ||
            { echo "HT_VARIANT=$VARIANT: a refusal, so it has no $p phase (source and rebuild only)" >&2; exit 2; }
    done
else
    [[ ${#PHASES[@]} -gt 0 ]] || PHASES=(source backup rebuild verify)
fi
FIT_SFX=""
if [[ -n $FIT_FILL ]]; then FIT_SFX=-$FIT_OWN; elif [[ -n $FIT_OWN ]]; then FIT_SFX=-fit$FIT_OWN; fi
GV=$G${VARIANT:+-$VARIANT}$FIT_SFX${HT_DELTA_GIB:+-${HT_DELTA_GIB}g}
# t2-only: reformat-*
[[ -z $RF_VARIANT ]] || GV=$G-$RF_VARIANT
# t2-only-end
# t2-only: json
[[ -z $JSON_RUN ]] || GV=$G-json
# t2-only-end
# t2-only: rescue
if [[ -n $RESCUE ]]; then GV=$G-rescue; [[ $RESCUE_UI == plain ]] || GV+=-$RESCUE_UI; fi
# t2-only-end
# bs2: a BackShot2 case (testvm/backshot2/ht1-bs2.sh: its hooks, and GV the case's name).
BS2_FLAGS=() BS2_VFW=() BS2_FSJUDGE=() BS2_FSMETA=()
# shellcheck source=../backshot2/ht1-bs2.sh
[[ $VARIANT != bs2 ]] || . "$(dirname "$HERE")/backshot2/ht1-bs2.sh"
# +img: the pinned --test image (t2-host tool img pin) is the rescuer, as a
# 16 GiB throwaway overlay, its own bko-holt and rustic-bko do the load, and
# nothing is installed in it; source and backup take the pin's bko-holt and
# rustic-bko, so the dumps and the load are one build.  Its sshd is started
# over the serial console with a key made for this run (img-boot.py): R's
# img-key, never in an image, deleted at the rebuild's end and in ht_release.
IMG_PIN=${T2_HOST_ROOT:-/bkoscratch/test2}/img-pin/$PLAT
if [[ $VARIANT == img ]]; then
    [[ -f $IMG_PIN/rescuer.img && -f $IMG_PIN/rustic-bko && -f $IMG_PIN/bko-holt ]] || { echo "ht1: +img: no pinned image in $IMG_PIN (t2-host tool img pin $PLAT)" >&2; exit 2; }
    [[ ! -e $IMG_PIN/bins-stale ]] || { echo "ht1: +img: $IMG_PIN/bins-stale: the pin's binaries aren't the image's" >&2; exit 2; }
    [[ ${HT_KEEP:-} != 1 && ${HT_CLEAN:-1} != 0 ]] || { echo "ht1: +img: no HT_KEEP or HT_CLEAN=0 (the run's key goes at its end)" >&2; exit 2; }
    export HT_RUSTIC=$IMG_PIN/rustic-bko HT_HOLT=$IMG_PIN/bko-holt
    HOLT=$HT_HOLT IMG_PLAT=$PLAT
fi
# t2-only: rescue
# (HT_VARIANT is rescue again: the manifest's, and the row's.  The run's one bko-holt, its
# dumps' and the one rescue_rebuild puts on the image: HT_RESCUE_HOLT's file; in a Test2 run
# HT_HOLT_BIN's; else the pin's, as +img's.)
if [[ -n $RESCUE ]]; then
    HT_VARIANT=rescue
    if [[ -n ${HT_RESCUE_HOLT:-} ]]; then export HT_HOLT=$HT_RESCUE_HOLT; HOLT=$HT_HOLT
    elif [[ -n ${T2_CELLS:-} ]]; then unset HT_HOLT; ht_holt_pick "$PLAT"; export HT_RESCUE_HOLT=$HOLT; fi
fi
# t2-only-end
# The pin as this run took it: the image's and the binaries' size, mtime and
# inode, and rescuer.img.sha256's hash (what the row is keyed to).  A re-pin
# renames over them; the rebuild checks the pin is still this one, else it
# isn't the image the row would be credited to (a harness FAIL), as ht1-bsd.sh.
pin_id() {
    local f; for f in rescuer.img bko-holt rustic-bko; do echo -n "$f $(stat -L -c '%s %Y %i' "$IMG_PIN/$f" 2>/dev/null || echo none); "; done
    echo "sha256 $(head -n 1 "$IMG_PIN/rescuer.img.sha256" 2>/dev/null | cut -d' ' -f1)"
}
IMG_ID=""; [[ $VARIANT == img ]] && IMG_ID=$(pin_id)
IMG_HARNESS=""   # the pin's change, a harness failure's why for the RESULT line (rows_holt: HARNESS)
PORT=${HT_PORT:-2690}   # by-hand runs: 2690-2699 (ht1-queue.sh hands out 2600-2689)
export SSH_PORT=$PORT   # vm-run's guest SSH port
RESCUER=${HT_RESCUER:-debian13}
# The rescuer: make-rescuer.sh's debian13 copy with ZFS and every mkfs, or
# HT_RESCUER_IMG's image (the debian13 guest's own, say).  A rebuild without
# it refuses to start: never a quiet fallback to a rescuer with no ZFS or
# extra mkfs, and another rescuer than the other hosts'.  So do a backup and
# a rebuild without bin/'s f2fs-tools and jfsutils debs (the share's, for a
# rescuer that lacks them).  +img takes neither.
RESCUER_IMG=${HT_RESCUER_IMG:-/bkoscratch/holttest1d/rescuer/rescuer.qcow2}
# An arm64 guest's rescuer: make-rescuer.sh --arch arm64's copy of
# ubuntu26-arm64 (UEFI, as every arm64 guest is; Ubuntu's OpenZFS 2.4 and
# every mkfs installed in it), with no debs: bin/'s are amd64's.
[[ $GARCH != arm64 ]] || RESCUER=${HT_RESCUER:-ubuntu26-arm64} RESCUER_IMG=${HT_RESCUER_IMG:-/bkoscratch/holttest1d/rescuer/rescuer-arm64.qcow2}
if [[ $VARIANT == img ]]; then RESCUER=img-pin RESCUER_IMG=$IMG_PIN/rescuer.img
else
    if [[ " ${PHASES[*]} " == *" rebuild "* && ! -f $RESCUER_IMG ]]; then
        echo "ht1: no rescuer $RESCUER_IMG on $(hostname -s)${HT_RESCUER_IMG:+ (HT_RESCUER_IMG)}: copy it and its .sha256 from a host" \
             "that has it, or make it (make-rescuer.sh); HT_RESCUER_IMG=$W/vms/$RESCUER/$RESCUER.qcow2 takes the plain guest" >&2
        exit 2
    fi
    if [[ $GARCH == amd64 ]] && [[ " ${PHASES[*]} " == *" backup "* || " ${PHASES[*]} " == *" rebuild "* ]]; then
        for p in f2fs-tools jfsutils; do
            compgen -G "$BIN/${p}_*.deb" >/dev/null ||
                { echo "ht1: no $BIN/${p}_*.deb on $(hostname -s): copy bin/ from a host that has it" >&2; exit 2; }
        done
    fi
fi
SRC_MP=/mnt/ht1-src-$GV
DST_MP=/mnt/ht1-dst-$GV
fails=0
say() { echo "$*" | tee -a "$R/report.txt"; }
ok() { say "PASS $*"; }
bad() { say "FAIL $*"; fails=$((fails + 1)); }
# harness WHY: a FAIL of the harness itself, not of bko-holt (a read of the
# rescuer that never came back, say).  The run carries on, so its first reason
# goes on the RESULT line, which classes the run HARNESS, not FAIL (rows_holt),
# only when every FAIL of the run was one: a real FAIL beside it stays a FAIL
# and is rerun.
hfails=0 HARNESS_WHY=""
harness() { bad "$*"; hfails=$((hfails + 1)); HARNESS_WHY=${HARNESS_WHY:-$*}; }
# t2-only: json
if [[ -n $JSON_RUN ]]; then
    JDRV=linux JLAYOUT=/mnt/share/layout.json JKEYS=/run/ht1-keys JREPO_PW=/mnt/share/repo-password JROOT=(dst-meta.json.zst dst-meta.json)
    # shellcheck source=ht1-json.sh
    . "$HERE/ht1-json.sh"
fi
# t2-only-end

# GD: the guest's folder (HT_GUEST_DIR's, else vms/GUEST).
GD=$W/vms/$G
if [[ -n ${HT_GUEST_DIR:-} ]]; then
    GD=${HT_GUEST_DIR%/}
    [[ $GD == /* && ${GD##*/} == "$G" && -f $GD/$G.qcow2 ]] ||
        { echo "ht1: HT_GUEST_DIR=$HT_GUEST_DIR: an absolute path to a folder named $G, with $G.qcow2 in it" >&2; exit 2; }
fi
gkey=$GD/id_ed25519
rkey=$W/vms/$RESCUER/id_ed25519
# The guest's disks (vm-run-options' --disk, after its own image) and
# firmware options (--uefi and the like, for the source and restored boots).
# Its --guest-vars store (GVFROM) is the source's alone (gvars).  Its
# --guest-tpm state (GTPM: aeon's aeon.tpm, which its disk's key is sealed
# to) too: the source boots on a copy of it, the restored disk on a new
# machine's TPM (gvars; docs/design/aeon.md, A4).
imgs=("$GD/$G.qcow2") fw=() GVFROM="" GTPM=""
if [[ -f $GD/vm-run-options ]]; then
    read -ra o < "$GD/vm-run-options"
    for ((i = 0; i < ${#o[@]}; i++)); do
        case ${o[i]} in
        --disk) d=${o[++i]}; [[ $d == /* ]] || d=$GD/$d; imgs+=("$d") ;;
        --guest-vars) d=${o[++i]}; [[ $d == /* ]] || d=$GD/$d; GVFROM=$d ;;
        --guest-tpm) d=${o[++i]}; [[ $d == /* ]] || d=$GD/$d; GTPM=$d ;;
        *) fw+=("${o[i]}") ;;
        esac
    done
fi
# t2-only: uc24-fde
# uc24-fde (docs/design/ubuntu-core.md, HoltTest1's cell c; README "Ubuntu Core with
# full-disk encryption"): Ubuntu Core 24, its ubuntu-save and ubuntu-data in LUKS2 with
# the keys sealed to its TPM.  The restored disk boots on the same machine, copies of the
# TPM and the variable store as the source's boot left them, and must do it unattended.
# UCFDE=1 is that run; every other guest's has it empty, and these blocks do nothing.
# vm-run-options may name neither the TPM nor the store (the guest's of 2026-11-14 has
# only --uefi --memory 2048): then they are tpm/ and uefi-vars.fd beside the disk, only
# ever read here.  (No Test2 cell has this guest: the blocks key no cell, and a run
# writes no ledger row.)
UCFDE=""
if [[ $G == uc24-fde ]]; then
    UCFDE=1
    [[ -z $VARIANT$RF_VARIANT$JSON_RUN$RESCUE$ROLOG && -z ${HT_REFORMAT:-} && -z ${HT_SOURCE_PREP:-} ]] ||
        { echo "ht1: uc24-fde has a plain run only (cell c): no HT_VARIANT, HT_REFORMAT or HT_SOURCE_PREP" >&2; exit 2; }
    GTPM=${GTPM:-$GD/tpm} GVFROM=${GVFROM:-$GD/uefi-vars.fd}
    [[ -s $GTPM/tpm2-00.permall ]] ||
        { echo "ht1: uc24-fde: no TPM state $GTPM/tpm2-00.permall: its disk's keys are sealed to it, so nothing else boots it" >&2; exit 2; }
    [[ -s $GVFROM ]] ||
        { echo "ht1: uc24-fde: no variable store $GVFROM: its keys are sealed to its Secure Boot variables (PCR 7) too" >&2; exit 2; }
    command -v swtpm >/dev/null || { echo "ht1: uc24-fde: no swtpm on $(hostname -s)" >&2; exit 2; }
fi
# t2-only-end
# SBLK: the source's disks' block sizes, vm-run-options' --disk-block-sizes
# (a 4Kn guest's: debian13-4kn, 4096), which stays in fw for the source's and
# the restored disk's boots; the rescuer's targets and decoy get them too
# (phase_rebuild), its own disk 512.
SBLK=()
for ((i = 0; i < ${#fw[@]}; i++)); do [[ ${fw[i]} != --disk-block-sizes ]] || IFS=, read -ra SBLK <<<"${fw[i+1]}"; done
# SBUS: the source's disk bus, vm-run-options' --disk-bus (easyos: nvme, as
# its install's and the A100's disk), which stays in fw for the source's and
# the restored disk's boots; the rescuer's targets are virtio as ever.  The
# source's disk I is sdisk I in its dump: vdX, or nvmeIn1 (vm-run gives each
# NVMe disk a controller of its own).
SBUS=virtio
for ((i = 0; i < ${#fw[@]}; i++)); do [[ ${fw[i]} != --disk-bus ]] || SBUS=${fw[i+1]}; done
[[ $SBUS == virtio || $SBUS == nvme ]] || { echo "ht1: $G's --disk-bus $SBUS: ht1.sh knows virtio and nvme" >&2; exit 2; }
# HT_RESUME: the source's disks have serials (bko-holt reads a virtio disk's
# from /sys/block/NAME/serial, open question 43), so its dump records them
# and Go on after the rescuer's reboot can tell the targets (bkotgtI,
# phase_rebuild) from the source's own disks (J14).  A guest's own
# --disk-serials (aeon, truenas25-mirror) stand as they are; else bkosrcI,
# for the source's and the restored disks' boots alike.  (HT_LATE_CUT too.)
if [[ (${HT_RESUME:-} == 1 || -n ${HT_LATE_CUT:-}) && " ${fw[*]} " != *" --disk-serials "* ]]; then
    ser=()
    for ((i = 0; i < ${#imgs[@]}; i++)); do ser+=("bkosrc$i"); done
    fw+=(--disk-serials "$(IFS=,; echo "${ser[*]}")")
fi
# R, where the run works, and K, where it ends up (ht1-lib.sh: everything it
# reads is set by here).  Nothing is made until ht_begin.
ht_paths
S=$R/share
# t2-only: rescue
if [[ -n $RESCUE ]]; then
    # (A Unix socket's path: at most 107 bytes.)
    export IMG_BOOT_RELAY=$R/console.sock
    ((${#IMG_BOOT_RELAY} < 100)) || { echo "ht1: HT_VARIANT=rescue: $IMG_BOOT_RELAY is too long a path for the console's socket (a shorter RUN)" >&2; exit 2; }
fi
# t2-only-end
# (+img in RAM only: on disk R is K, where a killed run would leave the key.)
[[ $VARIANT != img || $HT_MODE == ram ]] || { echo "ht1: +img: only in the RAM disk (under cmp-run.sh --reserve, not HT_RAM=0): on disk the run's key would be in $K" >&2; exit 2; }
uefi=0; [[ " ${fw[*]} " == *" --uefi "* ]] && uefi=1
# t2-only: rescue
# What the rescue variant isn't built for is refused, never run with its settings dropped:
# a UEFI source (bko-rescue's load writes NVRAM, where +img runs pass --no-nvram), an arm64
# one (the getty restart is ttyS0's), and the knobs rescue_rebuild doesn't pass on (HT_FIT,
# HT_REFORMAT, HT_POOLS, TrueNAS mirror's own HT_POOLS too, HT_THROUGH, HT_RESUME, HT_QUICK).
if [[ -n $RESCUE ]]; then
    ((uefi == 0)) || { echo "ht1: HT_VARIANT=rescue: not built for UEFI sources yet ($G)" >&2; exit 2; }
    [[ $GARCH == amd64 ]] || { echo "ht1: HT_VARIANT=rescue: not built for $GARCH guests yet ($G)" >&2; exit 2; }
    case $G in truenas*-mirror) [[ -n ${HT_POOLS+set} ]] || { echo "ht1: HT_VARIANT=rescue: not built for $G (its own HT_POOLS=boot-pool)" >&2; exit 2; } ;; esac
    for v in HT_FIT HT_REFORMAT HT_POOLS HT_THROUGH HT_RESUME HT_QUICK; do
        [[ -z ${!v:-} ]] || { echo "ht1: HT_VARIANT=rescue: $v isn't passed to bko-rescue: unset it" >&2; exit 2; }
    done
fi
# t2-only-end
detached=""
if [[ $VARIANT == degraded ]]; then
    ((${#imgs[@]} >= 2)) || { echo "HT_VARIANT=degraded: $G has one disk" >&2; exit 2; }
    detached=${imgs[-1]}; unset 'imgs[-1]'
fi
# A UEFI source is rebuilt from a UEFI-booted rescuer (make-rescuer.sh
# --uefi, from ubuntu26-uefi), as BackOtter's stick boots in the machine's
# own firmware mode: grub-mkconfig writes UEFI's grub.cfg only there.
# HT_RESCUER_UEFI_IMG names another such image (a new build's, tried before
# it is promoted); HT_RESCUER_IMG, as ever, takes its image for every source.
RESCUER_UEFI_IMG=${HT_RESCUER_UEFI_IMG:-/bkoscratch/holttest1d/rescuer/rescuer-uefi.qcow2}
rfw=()
if [[ $VARIANT == img ]]; then
    # The image boots in the source's firmware mode, as a stick would.  (Its shim and
    # kernel are signed; a guest with --no-secure-boot runs it with Secure Boot off.)
    ((uefi)) && rfw=(--uefi)
    [[ " ${fw[*]} " == *" --no-secure-boot "* ]] && rfw+=(--no-secure-boot)
    rkey=$R/img-key
elif [[ $GARCH == arm64 ]]; then
    rfw=(--uefi)   # (on an aarch64 host UEFI is always on: --uefi is Secure Boot, as ubuntu26-arm64's own)
    rkey=$W/vms/$RESCUER/id_ed25519
elif ((uefi)) && [[ -z ${HT_RESCUER_IMG:-} && -f $RESCUER_UEFI_IMG ]]; then
    RESCUER=ubuntu26-uefi RESCUER_IMG=$RESCUER_UEFI_IMG rfw=(--uefi)
    rkey=$W/vms/$RESCUER/id_ed25519
fi
# A BIOS source with a file system the Debian 13 rescuer's kernel (6.12) can't
# mount is rebuilt from the UEFI rescuer's system (Ubuntu 26.04's newer kernel)
# booted by SeaBIOS on its own kernel and initrd (rescuer_kernel, QEMU's
# -kernel): BIOS firmware as the source's, and no rescuer image of its own.
# pclinuxos-bios: its / is an XFS with metadir (xfsprogs 7's default), which
# Linux has since 6.13 (6.12: "Superblock has unknown incompatible features
# (0x100)"), as BackOtter's images do (docs/design/pclinuxos.md, PC6).
RKERN=0
if [[ $G == pclinuxos-bios && $VARIANT != img && $VARIANT != bs2 && -z ${HT_RESCUER_IMG:-} ]]; then
    if [[ " ${PHASES[*]} " == *" rebuild "* && ! -f $RESCUER_UEFI_IMG ]]; then
        echo "ht1: no rescuer $RESCUER_UEFI_IMG on $(hostname -s): $G's rebuild boots its kernel (make-rescuer.sh --uefi, or copy it and its .sha256 from a host that has it)" >&2
        exit 2
    fi
    RKERN=1 RESCUER=ubuntu26-uefi RESCUER_IMG=$RESCUER_UEFI_IMG rkey=$W/vms/ubuntu26-uefi/id_ed25519
fi
[[ $VARIANT != bs2 ]] || bs2_setup
# A guest with an NVRAM of its own (uefi-vars.fd beside its disk: its
# install's, with its boot loader's entry, e.g. cachyos-zfs's Limine) boots
# the source and the restored disk each on a fresh copy of it, as the machine
# it was installed on: through that entry, as the Thinkpad boots, not the
# ESP's removable path.  With Secure Boot off only (the store is
# OVMF_CODE_4M.fd's), and not for BackShot2, whose NVRAM is its own (tier 2's
# shared store, judge.py's --nvram-kept and --new-uuids); otherwise each boot
# has a fresh store, as ever.  GV_ENTRY: the store has an entry on a disk.
GVARS=${GVFROM:-$GD/uefi-vars.fd} GV_ENTRY=0
((uefi)) && [[ $VARIANT != bs2 && -f $GVARS && " ${fw[*]} " == *" --no-secure-boot "* ]] || GVARS=""
# t2-only: uc24-fde
# (With Secure Boot on: R/source-vars.fd is the source's own copy, which its boot may write.)
[[ -z ${UCFDE:-} ]] || GVARS=$GVFROM
# t2-only-end
[[ -n $GVARS ]] && command -v virt-fw-vars >/dev/null &&
    virt-fw-vars -i "$GVARS" --print 2>/dev/null | grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\(' && GV_ENTRY=1
# NAME: VFW, vm-run's options for a boot on R/NAME-vars.fd, made a fresh copy of it (none without).
# Without GVARS (BackShot2), the source alone boots on a copy of the store
# vm-run-options names (--guest-vars: void-zbm, which has no EFI/BOOT
# fallback), and a restored disk on the NVRAM its run gives it, never on that.
# With GTPM, VFW also has the boot's TPM (vm-run --tpm, which wins over
# --guest-tpm): every source boot R/source.tpm, a copy of the guest's made
# by phase_source, so what the source's boots seal (sdbootutil's pcrlock
# policy for a new slot's entry) carries over from one to the next; every
# restored boot R/restored.tpm, a new machine's, made empty by phase_verify.
gvars() {
    VFW=()
    if [[ -n $GTPM ]]; then if [[ $1 == source* ]]; then VFW=(--tpm "$R/source.tpm"); else VFW=(--tpm "$R/restored.tpm"); fi; fi
    if [[ -z $GVARS ]]; then [[ $1 != source || -z $GVFROM ]] || VFW+=(--guest-vars "$GVFROM"); return 0; fi
    cp "$GVARS" "$R/$1-vars.fd" && VFW+=(--uefi-vars "$R/$1-vars.fd")
}
# The entry the guest booted through: its efibootmgr -v line (HD(...): on a disk).
# Without efibootmgr (Guix System), nvboot-efivars.sh reads it from efivarfs.
NVBOOT="command -v efibootmgr >/dev/null || {
$(<"$HERE/nvboot-efivars.sh")
}
"'c=$(efibootmgr | sed -n "s/^BootCurrent: *//p"); efibootmgr -v | grep -E "^Boot$c\\*? " || echo "BootCurrent ${c:-none}, no such entry"'
# What the load runs in the rescuer (+img: the image's own, as a user's would).
RHOLT=/mnt/share/bko-holt RARCH=/mnt/share/rustic-bko
if [[ $VARIANT == img ]]; then RHOLT=/usr/local/bin/bko-holt RARCH=/usr/local/bin/rustic-bko; fi
# t2-only: source-disks
if ((${#SDISKS[@]})); then
    [[ $SBUS == virtio && ${#SBLK[@]} == 0 ]] || { echo "HT_SOURCE_DISKS: $G's own disks are $SBUS${SBLK[*]:+, of ${SBLK[*]}-byte sectors}: virtio disks of 512-byte ones only" >&2; exit 2; }
    # (The rescuer has its own disk, a target for each and the decoy: vda to vdh.)
    ((${#imgs[@]} + ${#SDISKS[@]} + 2 <= 8)) || { echo "HT_SOURCE_DISKS: $G's ${#imgs[@]} disks and ${#SDISKS[@]} more are too many: 6 at most" >&2; exit 2; }
    for i in "${!SDISKS[@]}"; do imgs+=("$R/blank-$i.qcow2"); done
    export VM_MOUNT_WHOLE_DISKS=1
fi
# t2-only-end
n=${#imgs[@]}
src=() dst=() extra_src=() extra_dst=() map=() erase=()
letters=(a b c d e f g h)
sdisk() { if [[ $SBUS == nvme ]]; then echo "nvme${1}n1"; else echo "vd${letters[$1]}"; fi; }   # (SBUS above)
for ((i = 0; i < n; i++)); do
    src+=("$R/src-$i.qcow2"); dst+=("$R/dst-$i.qcow2")
    ((i > 0)) && extra_src+=(--disk "$R/src-$i.qcow2") && extra_dst+=(--disk "$R/dst-$i.qcow2")
    # The rescuer's own disk is vda: the source's vdX goes to the next letter on.
    map+=(--map "$(sdisk "$i")=vd${letters[i+1]}"); erase+=(--erase "/dev/vd${letters[i+1]}")
done
size_of() { qemu-img info --output=json "$1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["virtual-size"])'; }
# HT_POOLS=NAME[,NAME]: load's --pools, so only those ZFS pools are restored
# (TrueNAS's boot-pool: the spec's Decision 6).  A disk that holds another
# pool and none of them (TrueNAS's data pool's) is no target: the rescuer
# and every restored boot get it as the backup read it, dst-I.qcow2 an
# overlay of src-I.qcow2 (the guest's own image is never written), attached
# unchanged and never mapped or erased, as a machine whose boot disks are
# replaced keeps its data disks.  pools_keep sets KEEP[I]=1 for each, from
# the source's dump.
KEEP=()
pools_keep() {
    KEEP=()
    [[ -n ${HT_POOLS:-} ]] || return 0
    local i
    for i in $(python3 -I - "$R/dumps/src.json" "$HT_POOLS" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
want = set(sys.argv[2].split(","))
for disk in (d.get("storage") or {}).get("disks") or []:
    name = str(disk.get("name") or "")
    cs = [disk.get("content") or {}] + [p.get("content") or {} for p in disk.get("partitions") or []]
    pools = {c.get("label") or "" for c in cs if c.get("type") == "zfs_member"}
    if len(name) == 3 and name.startswith("vd") and pools and not pools & want:
        print(ord(name[2]) - ord("a"))
PY
    ); do KEEP[i]=1; done
}
# A LUKS or ZFS passphrase the guest's disks need (vm-mount --key, and load's
# --key-file for the volumes it makes).
# A luks-keyfile (make-bootstrap.sh's alpine-luks) unlocks the guest at boot
# from its initramfs: it serves vm-mount and load, with nothing to type (ckey).
# A recovery-key (aeon: tik's, which its kept LUKS2 header still has) serves
# vm-mount and load too, and is typed at the restored disk's prompts: its
# TPM2 token doesn't unseal on a new machine's TPM (gvars).
gpass=""; for f in console-passphrase zfs-passphrase luks-passphrase luks-keyfile recovery-key; do [[ -f $GD/$f ]] && gpass=$GD/$f && break; done
# t2-only: guest-key
# HT_GUEST_KEY=FILE (README "Comparison runs"; R11's prep/zfs-r11-vault.pass): the
# guest's key when vms/GUEST has none, for a source a prep encrypted: it is gpass, so
# vm-mount --key, the share's passphrase and load's --key-file for each LUKS volume and
# each ZFS encryption root with a passphrase.  Never a file dropped into the shared
# vms/GUEST, which other runs read.  A guest with a key of its own refuses it.  It goes
# with HT_NO_T2_ROW=1: such a run is not its cell's.  (No Test2 cell sets it.)
if [[ -n ${HT_GUEST_KEY:-} ]]; then
    [[ -f $HT_GUEST_KEY && -s $HT_GUEST_KEY ]] || { echo "HT_GUEST_KEY: no file $HT_GUEST_KEY, or it is empty" >&2; exit 2; }
    [[ ${HT_NO_T2_ROW:-} == 1 ]] || { echo "HT_GUEST_KEY goes with HT_NO_T2_ROW=1" >&2; exit 2; }
    [[ -z $gpass ]] || { echo "HT_GUEST_KEY: $G has a key of its own ($gpass)" >&2; exit 2; }
    gpass=$(realpath "$HT_GUEST_KEY")
fi
# t2-only-end
ckey=$gpass; [[ $gpass != */luks-keyfile ]] || ckey=""
# t2-only: uc24-fde
# The recovery key opens the two volumes for vm-mount and load.  Nothing types it, or
# anything else, at a console: an unattended boot is what the run is about.
if [[ -n $UCFDE ]]; then
    [[ -n $gpass ]] ||
        { echo "ht1: uc24-fde: no recovery key on $(hostname -s) ($GD/recovery-key): copy the guest's there, or give its file as HT_GUEST_KEY=FILE HT_NO_T2_ROW=1" >&2; exit 2; }
    [[ $(grep -c '' "$gpass") -le 1 ]] && grep -Eqx '[0-9]{5}(-[0-9]{5}){7}' "$gpass" ||
        { echo "ht1: uc24-fde: $gpass isn't a recovery key as snap recovery --show-keys prints it (eight groups of five digits)" >&2; exit 2; }
    ckey=""
fi
# t2-only-end
# Where the run works and what a pass keeps (ht1-lib.sh; README "Where a run works, and what it keeps").
HT_BULK=(share 'src-*.qcow2' 'dst-*.qcow2' decoy.qcow2 rescuer.qcow2 rescuer-vmlinuz rescuer-initrd rustic-bko tmp img-key img-key.pub source-vars.fd restored-vars.fd 'restored-disk*-vars.fd')
HT_BULK+=(source.tpm restored.tpm)   # (a --guest-tpm guest's: gvars)
# (GNOME OS: the raw partitions' images for the backup, rawpart_stage; the
# restored boots' TPMs and variable stores of cells c and d, gnomeos_cell_c
# and gnomeos_cell_d.)
HT_BULK+=(rawvol-stage)   # (the raw volumes' images for the backup: rawvol_stage)
HT_BULK+=(rawpart-stage restored-same.tpm restored-same-vars.fd restored-setup-vars.fd)
HT_BULK+=('source-zbm-*-vars.fd' 'restored-zbm-*-vars.fd')   # (ZFSBootMenu's menu boots: zbm_menu_boot)
HT_BULK+=(dst-booted.qcow2)   # (Tiny Hat's restored boots kept on an overlay: tinyhat_verify)
[[ $VARIANT != bs2 ]] || HT_BULK+=(rescuer-vars.fd)   # (a resumed UEFI rescuer's NVRAM)
# t2-only: luks-vm
# A LUKS volume whose cipher this host's kernel lacks (the openkylin guest's
# sm4-xts-plain64: the farm's Debian kernels have no SM4) is opened by
# vm-mount in a helper VM, this run's rescuer image booted on an overlay of
# its own (vm-luks-vm, in R/luks-vm), whose kernel has it, and the opened
# volume comes back here as an nbd device: the backup's, verify's and the
# restored journal's mounts then go on here as for any guest
# (docs/design/openkylin.md "HoltTest guest").  The helper is up only while
# such a mount is, never with another VM of the run's, so it takes the run's
# SSH port.  vm-mount asks for it only where a volume's cipher is missing
# here: every other guest's volumes open on this host as ever.  (A t2-only
# block, which keys no HoltTest cell.)
if [[ -n $gpass && $VARIANT != img && $VARIANT != bs2 && $RKERN == 0 ]]; then
    export VM_LUKS_VM_IMAGE=$RESCUER_IMG VM_LUKS_VM_KEY=$rkey VM_LUKS_VM_PORT=$PORT VM_LUKS_VM_DIR=$R/luks-vm VM_LUKS_VM_OPTS="${rfw[*]}"
    HT_BULK+=(luks-vm)
fi
# t2-only-end
HT_ZIP=(src-meta.json dst-meta.json)
# t2-only: json
[[ -z $JSON_RUN ]] || HT_ZIP+=(dst-meta-json.json)
# t2-only-end
# t2-only: top-row
[[ -z ${HT_TOP_ROW:-} ]] || HT_ZIP+=(srctop-meta.json dsttop-meta.json)
# t2-only-end
# Settings that change what a run checks, or its rescuer: its report names them.
dbg=""; for v in HT_QUICK HT_THROUGH HT_RESUME HT_KEEP HT_FAIL_AT HT_RESCUER HT_RESCUER_IMG HT_RESCUER_UEFI_IMG HT_SOURCE_PREP HT_BOOT_EACH_DISK HT_NVRAM HT_REFORMAT HT_POOLS HT_GNOMEOS_D_NOSB HT_GUEST_DIR; do [[ -z ${!v:-} ]] || dbg+=" $v=${!v}"; done
[[ -z $dbg ]] || ht_note "set for debugging or tests:$dbg"
# t2-only: luksunread
[[ -z $LUNREAD ]] || ht_note "set for a test:${HT_KEEP_LUKS:+ HT_KEEP_LUKS=1}${HT_LOAD_ARGS:+ HT_LOAD_ARGS=$HT_LOAD_ARGS}"
# t2-only-end
# t2-only: late
[[ -z ${HT_LACKS:-}${HT_LATE_CUT:-} ]] || ht_note "set for a test:${HT_LACKS:+ HT_LACKS=$HT_LACKS}${HT_LATE_DAMAGE:+ HT_LATE_DAMAGE=$HT_LATE_DAMAGE}${HT_LATE_CUT:+ HT_LATE_CUT=$HT_LATE_CUT}"
# t2-only-end
# t2-only: top-row
[[ -z ${HT_TOP_ROW:-} ]] || ht_note "set for a test: HT_TOP_ROW=1${HT_NOT_MOUNTED:+ HT_NOT_MOUNTED=$HT_NOT_MOUNTED}"
# t2-only-end
# t2-only: redump
((${#REDUMP_NAMES[@]} == 0)) || ht_note "set for a test: HT_SOURCE_REDUMP=$HT_SOURCE_REDUMP"
# t2-only-end
# t2-only: no-t2-row
[[ -z ${HT_NO_T2_ROW:-} ]] || ht_note "set for a test: HT_NO_T2_ROW=1"
# t2-only-end
# t2-only: key-file-from
[[ -z $KFF ]] || ht_note "set for a test: HT_KEY_FILE_FROM=$KFF"
# t2-only-end
# t2-only: new-passphrase
[[ -z $NEWPASS ]] || ht_note "set for a test: HT_NEW_PASSPHRASE=1"
# t2-only-end
# t2-only: answer-prompt
[[ -z $ANSWER ]] || ht_note "set for a test: HT_ANSWER_PROMPT=1"
# t2-only-end
# t2-only: guest-key
[[ -z ${HT_GUEST_KEY:-} ]] || ht_note "set for a test: HT_GUEST_KEY=$gpass"
# t2-only-end
# t2-only: probe
[[ ${HT_PROBE_KEY:-} != 1 || -n $gpass ]] || { echo "HT_PROBE_KEY: $G has no passphrase" >&2; exit 2; }
[[ -z $PROBE ]] || ht_note "set for a test: HT_PROBE=$PROBE${HT_PROBE_KEY:+ HT_PROBE_KEY=1}"
# t2-only-end
# t2-only: source-disks
[[ ${HT_SOURCE_PREP_KEY:-} != 1 || -n $gpass ]] || { echo "HT_SOURCE_PREP_KEY: $G has no passphrase" >&2; exit 2; }
((${#SDISKS[@]} == 0)) || { HT_BULK+=('blank-*.qcow2'); ht_note "set for a test: HT_SOURCE_DISKS=$HT_SOURCE_DISKS"; }
[[ -z ${HT_SOURCE_PREP_KEY:-} ]] || ht_note "set for a test: HT_SOURCE_PREP_KEY=1"
# t2-only-end
# A transactional-update guest's own history of slots (docs/design/aeon.md, M5).
case $G in microos*|aeon*) [[ -n ${HT_SOURCE_PREP+set} ]] || HT_SOURCE_PREP=$HERE/prep/microos-tu.sh ;; esac
# openSUSE Leap 16: snapper's chain, the old root and a rolled-back default
# restored as on Tumbleweed (docs/design/leap16.md, L5).
case $G in leap16*) [[ -n ${HT_SOURCE_PREP+set} ]] || HT_SOURCE_PREP=$HERE/prep/tumbleweed-snapper.sh ;; esac
# EasyOS: a whiteout and an opaque directory in the session's overlay upper,
# made through the running overlay (prep/easyos-overlay.sh; easyos_compare).
case $G in easyos*) [[ -n ${HT_SOURCE_PREP+set} ]] || HT_SOURCE_PREP=$HERE/prep/easyos-overlay.sh ;; esac
# shellcheck source=ht1-tu.sh
. "$HERE/ht1-tu.sh"
ht_require
# A rerun from a later phase goes on from K's state (a failure's): all of it
# but what the rerun makes again and the disks only a rebuild uses, so the
# attempt it leaves in K can be rerun again.
case ${PHASES[0]} in
    backup)  ht_seed share/repo/ 'dst-*.qcow2' decoy.qcow2 rescuer.qcow2 tmp/ ;;
    rebuild) ht_seed 'dst-*.qcow2' decoy.qcow2 rescuer.qcow2 tmp/ ;;
    verify)  ht_seed decoy.qcow2 rescuer.qcow2 tmp/ ;;
esac
ht_begin; mkdir -p "$S"
# t2-only: source-disks
for i in "${!SDISKS[@]}"; do [[ -f $R/blank-$i.qcow2 ]] || qemu-img create -q -f qcow2 "$R/blank-$i.qcow2" "${SDISKS[i]}" || ht_die "no blank disk $R/blank-$i.qcow2"; done
# t2-only-end
ht_rustic_take "$PLAT"
# bko-holt as the run starts (bin/'s may be replaced while it runs): the
# dumps and the load are one build's.
cp --remove-destination "$HOLT" "$S/bko-holt"
# The raw partitions' images (docs/design/gnome-os.md, GN3's "Staging"): a
# dump whose partitions have a raw_partition (GNOME OS's /usr slots: their
# bytes, not their files) backs each non-empty one up as the file
# /.bko-holt/rawpart/PARTUUID.img, which load writes back onto its
# partition.  Here the dump runs in the guest and the backup on the host,
# from the read-only vm-mount: rawpart_stage MOUNTPOINT runs bko-holt
# rawpart-stage there, as root, from the partitions of vm-mount's own nbd
# device (--dev-dir RAWDEV: a link PARTUUID -> /dev/nbdNpK each, never the
# host's /dev/disk/by-partuuid, where another run's disk or a restored copy
# of the same PARTUUIDs could be), into RAWSTAGE (R's, HT_BULK), each image
# checked against the dump's size and SHA-256; the lines it prints must name
# every non-empty raw partition of the dump.  The stage is bound read-only
# at the tree's .bko-holt/rawpart (the source made the directory:
# gnomeos_source) for the backup and fsmeta's record.  rawpart_unstage
# unbinds and removes it, after the backup and from ht_release after a cut.
# Exit 1 (a FAIL said) when a dump with raw partitions can't be staged.
RAWSTAGE=$R/rawpart-stage RAWDEV=$R/tmp/rawpart-dev
RAWPARTS_PY='import json, sys
d = json.load(open(sys.argv[1]))
for disk in (d.get("storage") or {}).get("disks") or []:
    for p in disk.get("partitions") or []:
        r = p.get("raw_partition")
        if isinstance(r, dict) and r.get("empty") is not True:
            print(str(p.get("uuid") or "?").lower(), r.get("size_bytes"), str(r.get("sha256") or "?").lower())'
rawpart_stage() {
    local mp=$1 want got st nbd p u
    # (No dump, or a broken one: the source phase said so already.)
    [[ -s $R/dumps/src.json ]] || return 0
    want=$(python3 -I -c "$RAWPARTS_PY" "$R/dumps/src.json" 2>/dev/null) || { say "note: harness: rawpart: dumps/src.json unreadable: no raw partition staged"; return 0; }
    [[ -n $want ]] || return 0
    want=$(sort <<<"$want")
    st=/run/vm-mount/$(systemd-escape --path "$(realpath "$mp")")
    nbd=$(head -n 1 "$st" 2>/dev/null)
    [[ $nbd == /dev/nbd* && -b $nbd ]] || { bad "rawpart: no nbd device on vm-mount's state's first line ($st)"; return 1; }
    rm -rf "$RAWDEV" "$RAWSTAGE"; mkdir -p "$RAWDEV"
    for p in "$nbd"p*; do
        [[ -b $p ]] || continue
        u=$(blkid -p -s PART_ENTRY_UUID -o value "$p" 2>/dev/null) || continue
        [[ $u =~ ^[0-9A-Fa-f-]+$ ]] && ln -s "$p" "$RAWDEV/${u,,}"
    done
    if ! "$S/bko-holt" rawpart-stage --dev-dir "$RAWDEV" "$R/dumps/src.json" "$RAWSTAGE" > "$R/logs/rawpart-stage.txt" 2> "$R/logs/rawpart-stage.err"; then
        bad "bko-holt rawpart-stage: $(tail -n 1 "$R/logs/rawpart-stage.err") (logs/rawpart-stage.err)"; rawpart_unstage; return 1
    fi
    rm -rf "$RAWDEV"
    got=$(tr 'A-F' 'a-f' < "$R/logs/rawpart-stage.txt" | sort)
    if [[ $got != "$want" ]]; then
        bad "bko-holt rawpart-stage staged $(grep -c . <<<"$got") images, not the dump's $(grep -c . <<<"$want") raw partitions: $(diff <(echo "$want") <(echo "$got") | grep '^[<>]' | head -3 | tr '\n' ' ')(logs/rawpart-stage.txt)"
        rawpart_unstage; return 1
    fi
    [[ -d $mp/.bko-holt/rawpart ]] || { bad "rawpart: the source's tree has no .bko-holt/rawpart to bind the images at (gnomeos_source makes it)"; rawpart_unstage; return 1; }
    if ! mount --bind "$RAWSTAGE" "$mp/.bko-holt/rawpart" || ! mount -o remount,bind,ro,noatime "$mp/.bko-holt/rawpart"; then
        bad "rawpart: bind the staged images read-only at $mp/.bko-holt/rawpart"; rawpart_unstage; return 1
    fi
    ok "rawpart: $(grep -c . <<<"$got") raw partitions staged from the source's disk (bko-holt rawpart-stage, each its dump's size and SHA-256: $(du -sh "$RAWSTAGE" | cut -f1) on disk) and bound read-only at .bko-holt/rawpart for the backup"
}
rawpart_unstage() {
    local b=$SRC_MP/.bko-holt/rawpart
    if mountpoint -q "$b" 2>/dev/null; then umount "$b" 2>/dev/null || umount -l "$b"; fi
    rm -rf "$RAWDEV" "$RAWSTAGE"
}
# The raw volumes' images (crate::qubes::raw_volumes: an LV the dump takes
# as its bytes, not its files: one holding nothing bko-holt recognises,
# such as Nobara's read-only nobara_reserve, docs/design/nobara.md G7; a
# partition table; a type load can't make).  The dump lists each as a
# backup source of fstype raw, from null, at /.bko-holt/raw/VG/LV.img of
# the backup's tree, which load lists before it erases anything and writes
# back to its LV (bko-holt raw-write).  Nothing mounts them, so a backup of
# the mounted tree alone has none, and load refuses it (exit 4, "the raw
# images in the backup couldn't be checked").  rawvol_source makes
# /.bko-holt/raw in the live source's root, their mount point, as a backup
# of the running machine would.  rawvol_stage MOUNTPOINT copies each LV
# sparse from vm-mount's read-only mapping of it (its state's "lv VG LV
# DMNAME" line; a group LVM activated itself, /dev/VG/LV) into RAWVOLSTAGE
# (R's, HT_BULK) as VG/LV.img, each its dump's size, with its SHA-256
# beside it (LV.img.sha256, which load checks the image by), refusing one
# the stage's file system has no room for at the LV's full size; gives the
# stage's root the mount point's mode, owner, xattrs and times (the
# backup's node of /.bko-holt/raw is the stage's root, and the restore
# keeps that directory: only what is under it goes to the LVs); and binds
# it read-only there.  rawvol_unstage unbinds and removes it, after the
# backup and before fsmeta's record of the source (which the restored
# tree, without the images, is held to), and from ht_release after a cut.
# Exit 1 (a FAIL said) when a dump with raw volumes can't be staged.
RAWVOLSTAGE=$R/rawvol-stage RAWVOL_MAPPER=/dev/mapper
# A line each: VG LV SIZE_BYTES PATH ("?" first for one that isn't
# /dev/VG/LV at /.bko-holt/raw/VG/LV.img, SIZE "?" for one with no size).
RAWVOLS_PY='import json, sys
d = json.load(open(sys.argv[1]))
st = d.get("storage") or {}
size = {}
for g in (st.get("lvm") or {}).get("volume_groups") or []:
    for l in g.get("logical_volumes") or []:
        size[(g.get("name"), l.get("name"))] = l.get("size_bytes")
for b in st.get("backup_sources") or []:
    p, src = str(b.get("path") or ""), str(b.get("source") or "")
    if b.get("fstype") != "raw" or not p.startswith("/.bko-holt/raw/"):
        continue
    w = src[len("/dev/"):].split("/") if src.startswith("/dev/") else []
    if len(w) != 2 or not all(w) or p != f"/.bko-holt/raw/{w[0]}/{w[1]}.img":
        print("?", src or "?", "?", p)
        continue
    print(w[0], w[1], size.get((w[0], w[1])) or "?", p)'
# SRC DST: DST (a directory) given SRC's owner, mode, xattrs (ACLs and the
# SELinux label among them) and atime and mtime.
RAWVOL_META_PY='import os, sys
src, dst = sys.argv[1], sys.argv[2]
st = os.lstat(src)
os.chown(dst, st.st_uid, st.st_gid)
os.chmod(dst, st.st_mode & 0o7777)
for n in os.listxattr(src, follow_symlinks=False):
    os.setxattr(dst, n, os.getxattr(src, n, follow_symlinks=False), follow_symlinks=False)
os.utime(dst, ns=(st.st_atime_ns, st.st_mtime_ns), follow_symlinks=False)'
# The raw volumes' mount point in the live source (gkey's guest): made when
# the dump lists any.  Exit 1 (a FAIL said) when it can't be made.
rawvol_source() {
    local n
    [[ -s $R/dumps/src.json ]] || return 0
    n=$(python3 -I -c "$RAWVOLS_PY" "$R/dumps/src.json" 2>/dev/null | grep -c .) || n=0
    [[ $n -gt 0 ]] || return 0
    sshk "$gkey" 'mkdir -p /.bko-holt/raw' ||
        { bad "rawvol: make /.bko-holt/raw in the source's root (the $n raw volumes' mount point for the backup)"; return 1; }
    ok "rawvol: the dump lists $n raw volumes; /.bko-holt/raw made in the source's root, their images' mount point for the backup"
}
rawvol_stage() {
    local mp=$1 want st vg lv bytes path dev dm img sum have free n=0 err
    # (No dump, or a broken one: the source phase said so already.)
    [[ -s $R/dumps/src.json ]] || return 0
    want=$(python3 -I -c "$RAWVOLS_PY" "$R/dumps/src.json" 2>/dev/null) || { say "note: harness: rawvol: dumps/src.json unreadable: no raw volume staged"; return 0; }
    [[ -n $want ]] || return 0
    if grep -q '^?' <<<"$want"; then
        bad "rawvol: a raw volume's source isn't /dev/VG/LV at /.bko-holt/raw/VG/LV.img: $(grep '^?' <<<"$want" | head -n 2 | cut -d' ' -f2,4 | tr '\n' ' ')"; return 1
    fi
    st=/run/vm-mount/$(systemd-escape --path "$(realpath "$mp")")
    [[ -s $st ]] || { bad "rawvol: no vm-mount state for $mp ($st)"; return 1; }
    [[ -d $mp/.bko-holt/raw ]] || { bad "rawvol: the source's tree has no .bko-holt/raw to bind the images at (rawvol_source makes it)"; return 1; }
    rm -rf "$RAWVOLSTAGE"; mkdir -p "$RAWVOLSTAGE"; : > "$R/logs/rawvol-stage.txt"
    while read -r vg lv bytes path; do
        [[ $bytes =~ ^[0-9]+$ ]] || { bad "rawvol: $vg/$lv: the dump has no size of it"; rawvol_unstage; return 1; }
        dm=$(awk -v g="$vg" -v l="$lv" '$1 == "lv" && $2 == g && $3 == l { print $4 }' "$st" | tail -n 1)
        if [[ -n $dm ]]; then
            dev=$RAWVOL_MAPPER/$dm
        elif awk -v g="$vg" '$1 == "vg" && $2 == g { f = 1 } END { exit !f }' "$st"; then
            dev=/dev/$vg/$lv   # (a group LVM activated itself, under its own names)
        else
            bad "rawvol: $vg/$lv: vm-mount set up no volume group $vg ($st)"; rawvol_unstage; return 1
        fi
        [[ -r $dev ]] || { bad "rawvol: $vg/$lv: no $dev (not active?)"; rawvol_unstage; return 1; }
        have=$(blockdev --getsize64 "$dev" 2>/dev/null || stat -L -c %s "$dev")
        [[ $have == "$bytes" ]] || { bad "rawvol: $vg/$lv: $dev holds $have bytes, the dump's LV $bytes"; rawvol_unstage; return 1; }
        free=$(df -B1 --output=avail "$RAWVOLSTAGE" | tail -n 1 | tr -d ' ')
        [[ $free =~ ^[0-9]+$ ]] || free=0
        ((free > bytes)) ||
            { bad "rawvol: $vg/$lv: $((bytes >> 20)) MiB wouldn't surely fit in $RAWVOLSTAGE ($((free >> 20)) MiB free; run on /bkoscratch: HT_RAM=0)"; rawvol_unstage; return 1; }
        img=$RAWVOLSTAGE/${path#/.bko-holt/raw/}
        mkdir -p "${img%/*}"
        if ! err=$(cp --sparse=always "$dev" "$img" 2>&1); then
            bad "rawvol: $vg/$lv: copy $dev: $err"; rawvol_unstage; return 1
        fi
        sum=$(sha256sum < "$img" | cut -c1-64)
        [[ ${#sum} == 64 ]] || { bad "rawvol: $vg/$lv: no SHA-256 of $img"; rawvol_unstage; return 1; }
        echo "$sum  ${img##*/}" > "$img.sha256"
        echo "$vg/$lv $bytes $sum $dev" >> "$R/logs/rawvol-stage.txt"
        n=$((n + 1))
    done <<<"$want"
    if ! err=$(python3 -I -c "$RAWVOL_META_PY" "$mp/.bko-holt/raw" "$RAWVOLSTAGE" 2>&1); then
        bad "rawvol: give the stage the mode, owner, xattrs and times of $mp/.bko-holt/raw: $(tail -n 1 <<<"$err")"; rawvol_unstage; return 1
    fi
    if ! mount --bind "$RAWVOLSTAGE" "$mp/.bko-holt/raw" || ! mount -o remount,bind,ro,noatime "$mp/.bko-holt/raw"; then
        bad "rawvol: bind the staged images read-only at $mp/.bko-holt/raw"; rawvol_unstage; return 1
    fi
    ok "rawvol: $n raw volumes staged from the source's LVs ($(cut -d' ' -f1 "$R/logs/rawvol-stage.txt" | paste -sd ' ' -); each its dump's size, a .sha256 beside it: $(du -sh "$RAWVOLSTAGE" | cut -f1) on disk) and bound read-only at .bko-holt/raw for the backup"
}
rawvol_unstage() {
    local b=$SRC_MP/.bko-holt/raw
    if mountpoint -q "$b" 2>/dev/null; then umount "$b" 2>/dev/null || umount -l "$b"; fi
    rm -rf "$RAWVOLSTAGE"
}
# t2-only: top-row
# HT_TOP_ROW's row, in a dump of its own beside the source's (dumps/src-row.json), and
# what it leaves out: each mounted subvolume, so all below it too.
TOP_MP=$R/top-mnt
top_row_add() {
    if ! python3 -I - "$R/dumps/src.json" > "$R/dumps/src-row.json" 2> "$R/logs/top-row.err" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
st = d["storage"]
root = next((b for b in st["backup_sources"] if b["path"] == "/" and b["fstype"] == "btrfs"), None)
fs = next((f for f in st.get("btrfs") or [] if any(m["target"] == "/" for m in f["mounted_subvolumes"])), None)
if not root or not fs:
    sys.exit("/ is on no btrfs")
mounted = {m["subvol"] for m in fs["mounted_subvolumes"]}
if "/" in mounted:
    sys.exit("the btrfs's top level is mounted, so the backup has all of it")
st["backup_sources"].append({
    "path": "/.bko-holt/btrfs/" + fs["uuid"], "from": None, "device": root["device"], "fstype": "btrfs", "subvol": "/",
    "mount": {"device": "UUID=" + fs["uuid"], "fstype": "btrfs", "options": "ro,noatime,subvolid=5"},
    "exclude": sorted(s for s in mounted if not any(s.startswith(m + "/") for m in mounted)),
    "note": "added by ht1.sh (HT_TOP_ROW)"})
json.dump(d, sys.stdout, indent=2)
PY
    then bad "HT_TOP_ROW: no row for the btrfs's top level: $(tail -n 1 "$R/logs/top-row.err")"; return 1; fi
    cp "$R/dumps/src-row.json" "$S/layout.json"
    ok "the dump for load has a row for the btrfs's top level, without $(top_row | tail -n +2 | tr '\n' ' ')(dumps/src-row.json)"
}
top_row() {  # its UUID, then each path that it leaves out, a line each
    python3 -I -c 'import json, sys
b = next(b for b in json.load(open(sys.argv[1]))["storage"]["backup_sources"] if b["path"].startswith("/.bko-holt/btrfs/"))
print(b["path"].rpartition("/")[2], *b["exclude"], sep="\n")' "$R/dumps/src-row.json"
}
# vm-mount mounts all that fstab names.  A subvolume that the source had not mounted (a
# /data) would then be in the backup at its usual place as well as under the row, and the
# run would not be the case that it is meant to be.
top_only() {  # MP
    local uuid x y out=() extra=()
    uuid=$(top_row | head -n 1); mapfile -t out < <(top_row | tail -n +2)
    while read -r x; do
        x=$(printf %b "$x")   # (findmnt -r writes a space as \x20)
        for y in "${out[@]}"; do [[ $x/ != "$y"/* ]] || continue 2; done
        extra+=("$x")
    done < <(findmnt -Rrno UUID,FSROOT "$1" | sed -n "s/^$uuid //p")
    ((${#extra[@]} == 0)) || { harness "mount the source: vm-mount mounted ${extra[*]} of its btrfs, which the running source had not (README, \"The btrfs's top level\")"; return 1; }
}
# The top level of the disk that vm-mount has at MP, read-only at TOP_MP, and top_umount.
top_mount() {  # MP
    local uuid dev
    uuid=$(top_row | head -n 1)
    dev=$(findmnt -Rrno UUID,SOURCE "$1" | awk -v u="$uuid" '$1 == u { sub(/\[.*/, "", $2); print $2; exit }')
    mkdir -p "$TOP_MP"
    [[ -n $uuid && -n $dev ]] && mount -t btrfs -o ro,noatime,subvolid=5 "$dev" "$TOP_MP" && return
    bad "mount the top level of the btrfs ${uuid:-(no row in dumps/src-row.json)} that $1 shows"; return 1
}
top_umount() { ! mountpoint -q "$TOP_MP" 2>/dev/null || umount "$TOP_MP" || umount -l "$TOP_MP"; rmdir "$TOP_MP" 2>/dev/null; }
# HT_NOT_MOUNTED on the restored system: its fstab mounts it there, with its files.  It is
# unmounted again, as it was on the source, for the dump that is compared with the source's.
top_not_mounted() {  # KEY
    local said
    said=$(TMO=120 sshk "$1" "findmnt -no FSROOT '$HT_NOT_MOUNTED' && find '$HT_NOT_MOUNTED' -type f | wc -l && umount '$HT_NOT_MOUNTED'" 2>&1)
    if [[ $said =~ ^/[^$'\n']*$'\n'[1-9][0-9]*$ ]]; then
        ok "$HT_NOT_MOUNTED, which the source hadn't mounted: the restored system's fstab mounts ${said/$'\n'/, files: }"
    else
        bad "$HT_NOT_MOUNTED, which the source hadn't mounted: the restored system should mount it, with files: ${said//$'\n'/; }"
    fi
}
top_record() {  # src|dst
    local x skip=()
    while IFS= read -r x; do skip+=(--skip "${x#/}"); done < <(top_row | tail -n +2)
    python3 "$T/compare/fsmeta.py" record "$TOP_MP" "$(ht_meta_new "$1top")" "${skip[@]}" > "$R/logs/fsmeta-$1top.log" 2>&1 ||
        { bad "fsmeta record of the btrfs's top level (logs/fsmeta-$1top.log)"; return 1; }
}
# The top level, backed up at the row's path, in one snapshot with the rest: the merge
# has the time of the newer of the two, which it deletes, so "latest" is the merged one.
top_backup() {  # RUSTIC ARG...
    local x globs=()
    while IFS= read -r x; do globs+=(--glob "!$(printf %s "$TOP_MP$x" | sed 's/[][\\*?{}]/\\&/g')"); done < <(top_row | tail -n +2)
    if "$@" backup --set-atime yes --as-path "$SRC_MP/.bko-holt/btrfs/$(top_row | head -n 1)" "${globs[@]}" "$TOP_MP" >> "$R/logs/backup.log" 2>&1 &&
        "$@" merge --delete >> "$R/logs/backup.log" 2>&1; then
        ok "rustic-bko backup of the btrfs's top level, merged with the rest ($(du -sh "$S/repo" | cut -f1))"
    else
        bad "rustic-bko backup of the btrfs's top level (logs/backup.log)"; return 1
    fi
}
# The restored top level against the source's.
top_judge() {
    local f=$R/logs/fsjudge-top.txt
    if python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$(ht_meta srctop)" "$(ht_meta dsttop)" \
        --top "$R/dumps/src-row.json" "$(ht_meta src)" "$(ht_meta dst)" > "$f" 2>&1; then
        ok "fsmeta: the btrfs's top level, and the subvolumes that no mount shows, as the source's ($(tail -n 1 "$f"))"
    else
        bad "fsmeta: the btrfs's top level: $(grep '^DIFF' "$f" | head -5 | tr '\n' ' ')(logs/fsjudge-top.txt)"
    fi
}
# snaps_check's judge for these runs: of writable snapshots and unmounted ones too.
top_snaps_judge() {
    local f=$R/logs/snaps-judge.txt
    if python3 "$HERE/judge.py" snaps "$R/dumps/src-row.json" "$R/logs/source-snaps.txt" "$R/logs/restored-snaps.txt" > "$f" 2>&1; then
        ok "btrfs snapshots: $(grep -c . "$f") checks, extents shared, with the live system too: $(tail -n 1 "$f") (logs/snaps-judge.txt)"
    else
        bad "btrfs snapshots: $(grep '^FAIL' "$f" | head -5 | tr '\n' ' ')(logs/snaps-judge.txt)"
    fi
}
# t2-only-end
HT_MOUNTED=""
ht_release() { [[ $VARIANT != bs2 ]] || { bs2_repo_release; bs2_rescuer_keep; }; rawpart_unstage; rawvol_unstage; rm -f "$R/img-key" "$R/img-key.pub"; [[ -n $HT_MOUNTED ]] && mountpoint -q "$HT_MOUNTED" && "$T/vm-umount" "$HT_MOUNTED" >/dev/null 2>&1; rmdir "$SRC_MP" "$DST_MP" 2>/dev/null; [[ $VARIANT != bs2 ]] || bs2_dst_release; }
# t2-only: top-row
if [[ -n ${HT_TOP_ROW:-} ]]; then
    eval "$(declare -f ht_release | sed '1s/ht_release/ht_release_rest/')"
    ht_release() { top_umount; ht_release_rest; }
fi
# t2-only-end

# ConnectTimeout is SSH_CTO (ht1-lib.sh, 30 s: a rescuer's sshd busy after a
# big write can take longer than 5 s to answer); vm_wait's polls keep their
# own TMO=8, so a guest not up yet costs no more.
sshk() { local key=$1; shift; timeout "${TMO:-600}" ssh -q -i "$key" -p "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=$SSH_CTO -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
scpk() { local key=$1; shift; timeout 300 scp -q -i "$key" -P "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$@"; }
# gput KEY FILE PATH: FILE to the guest's PATH, executable; over ssh's stdin
# when scp fails (Tiny Hat's dropbear has no sftp-server, nor scp).
gput() { scpk "$1" "$2" "root@127.0.0.1:$3" 2>/dev/null || sshk "$1" "cat > '$3' && chmod 755 '$3'" < "$2"; }
# edges_read KEY CMD FILE WANT: the disks' first and last MiB (CMD, which only
# reads) into FILE, WANT lines, one a disk.  sshk waits SSH_CTO seconds for the
# sshd to answer, and on a loaded host a slow one answers nothing at all, so an
# empty or short capture is not a disk that changed: try again a few times.
# (WANT or more lines: a platform that prints a warning of its own still counts).
# 1: it still couldn't be read, which is the harness's problem, not a write.
edges_read() {
    local key=$1 cmd=$2 file=$3 want=$4 i
    for i in 1 2 3; do
        [[ $i == 1 ]] || sleep 3
        sshk "$key" "$cmd" > "$file" 2>&1 && [[ $(grep -c . "$file") -ge "$want" ]] && return 0
    done
    return 1
}
VDB_WHY=""
# vdb_blank KEY: whether the dry run left /dev/vdb unwritten, by wipefs -n.
# 0 no signature (nothing written), 1 a signature (something was), 2 nothing
# to go by: no wipefs on the rescuer, wipefs itself failed, or the sshd didn't
# answer three tries (VDB_WHY says which).  An unanswered call is not a PASS.
# (wipefs's stdout only, where it lists a signature: a warning on stderr, the
# rescuer's shell's own, say, goes to logs/vdb-blank.err and isn't a write.)
vdb_blank() {
    local key=$1 i out rc
    for i in 1 2 3; do
        [[ $i == 1 ]] || sleep 3
        out=$(sshk "$key" 'command -v wipefs >/dev/null || { echo "no wipefs on the rescuer"; exit 9; }
            wipefs -n /dev/vdb || { echo "wipefs -n failed"; exit 9; }' 2>"$R/logs/vdb-blank.err"); rc=$?
        if ((rc == 0)); then [[ -z ${out//[[:space:]]/} ]]; return $?; fi
        if ((rc == 9)); then VDB_WHY="$(tr '\n' ' ' <<<"$out")$(tail -n 1 "$R/logs/vdb-blank.err")"; return 2; fi
        VDB_WHY="the rescuer didn't answer (exit $rc)"
    done
    return 2
}
# rescuer_kernel (RKERN): the kernel and initrd in R/rescuer.qcow2, copied out
# (R/rescuer-vmlinuz, R/rescuer-initrd), and RKARGS, the QEMU options that boot
# them with that system's root, read-only until it remounts it.
rescuer_kernel() {
    local log=$R/logs/rescuer-kernel.log root="" rc=1
    RKARGS=()
    (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "$R/rescuer.qcow2" "$DST_MP") > "$log" 2>&1 || return 1
    root=$(awk '$1 !~ /^#/ && $2 == "/" {print $1; exit}' "$DST_MP/etc/fstab")
    cp -L "$DST_MP/boot/vmlinuz" "$R/rescuer-vmlinuz" >> "$log" 2>&1 && cp -L "$DST_MP/boot/initrd.img" "$R/rescuer-initrd" >> "$log" 2>&1 && rc=0
    (trap '' TERM INT HUP; exec "$T/vm-umount" "$DST_MP") >> "$log" 2>&1 || rc=1
    case $root in
        /dev/disk/by-uuid/*) root=UUID=${root#/dev/disk/by-uuid/} ;;   # what an initrd always resolves
        UUID=*) ;;
        *) echo "the rescuer's / is \"$root\" in its fstab, not by UUID" >> "$log"; rc=1 ;;
    esac
    RKARGS=(-kernel "$R/rescuer-vmlinuz" -initrd "$R/rescuer-initrd" -append "root=$root ro console=tty0 console=ttyS0,115200n8")
    return $rc
}
vm_up() { # IMAGE LOG [vm-run options...] [-- QEMU_ARGS...]
    local image=$1 log=$2 opts=() qargs=(); shift 2
    while [[ $# -gt 0 && $1 != -- ]]; do opts+=("$1"); shift; done
    [[ ${1:-} == -- ]] && { shift; qargs=(-- "$@"); }
    # (Without ht_begin's copies of the caller's stdout and stderr: a rescuer
    # HT_KEEP keeps up outlives the run, and its caller's ssh or pipe.)
    if [[ -n ${IMG_BOOT:-} ]]; then
        # The rescue image: img-boot.py logs its console and starts sshd with the run's key.
        setsid -f python3 -B "$HERE/img-boot.py" "$log" "$IMG_BOOT" "$R/img-key.pub" -- \
            "$T/vm-run" "${opts[@]}" "$image" "${qargs[@]}" </dev/null 2>"$log.vm-run" {HT_FD1}>&- {HT_FD2}>&-
    elif [[ ${CONSOLE_KEY:-} == */luks-passphrase ]]; then
        # Asked for on the screen (Plymouth, Omarchy): typed on the guest's
        # keyboard through QEMU's monitor, every 30 s until SSH answers (at
        # a login prompt it does no harm), as compare.py does.
        rm -f "$log.monitor"
        [[ ${#qargs[@]} -gt 0 ]] || qargs=(--)
        setsid -f "$T/vm-run" --serial-log "$log" "${opts[@]}" "$image" "${qargs[@]}" -monitor "unix:$log.monitor,server,nowait" </dev/null >"$log.vm-run" 2>&1 {HT_FD1}>&- {HT_FD2}>&-
        setsid -f python3 "$T/omarchy/type-luks-passphrase.py" "$log.monitor" "$CONSOLE_KEY" $(seq 25 30 295) </dev/null >/dev/null 2>&1 {HT_FD1}>&- {HT_FD2}>&-
    elif [[ -n ${GRUB_PICK:-} ]]; then
        # A GRUB menu entry picked on the serial console (an ABRoot guest's
        # other root: its master grub.cfg reads `default` literally, so
        # grub-reboot can't): console-keys.py logs the console and types
        # GRUB_KEYS once GRUB_PICK (a regular expression) shows.  With
        # CONSOLE_KEY (a serial console's: luks-passphrase is above) it types
        # that at each prompt too, before or after GRUB_PICK, and sends
        # GRUB_KEYS' first chunk at GRUB_PICK, the rest once the menu is
        # drawn (ZFSBootMenu asks for its passphrase after Escape: zbm_menu_boot).
        setsid -f python3 "$T/vanilla/console-keys.py" ${CONSOLE_KEY:+--passphrase "$CONSOLE_KEY"} "$log" "$GRUB_PICK" "$GRUB_KEYS" -- \
            "$T/vm-run" "${opts[@]}" "$image" "${qargs[@]}" </dev/null 2>"$log.vm-run" {HT_FD1}>&- {HT_FD2}>&-
    elif [[ -n ${GRUB_MENU:-} ]]; then
        # GRUB's serial menu walked by grub-menu.py, its steps GRUB_MENU's
        # lines (a transactional guest's older slots: ht1-tu.sh).
        local steps=(); mapfile -t steps <<<"$GRUB_MENU"
        # (Its stdout nowhere: a caller's $(...) would wait for it.)
        setsid -f python3 "$HERE/grub-menu.py" "$log" "${steps[@]}" -- \
            "$T/vm-run" "${opts[@]}" "$image" "${qargs[@]}" </dev/null >/dev/null 2>"$log.vm-run" {HT_FD1}>&- {HT_FD2}>&-
    elif [[ -n ${CONSOLE_KEY:-} ]]; then
        # The guest asks for its disk passphrase on the serial console:
        # console-boot.py logs the console and types it at each prompt.
        setsid -f python3 "$T/console-boot.py" "$log" "$CONSOLE_KEY" -- \
            "$T/vm-run" "${opts[@]}" "$image" "${qargs[@]}" </dev/null 2>"$log.vm-run" {HT_FD1}>&- {HT_FD2}>&-
    else
        setsid -f "$T/vm-run" --serial-log "$log" "${opts[@]}" "$image" "${qargs[@]}" </dev/null >"$log.vm-run" 2>&1 {HT_FD1}>&- {HT_FD2}>&-
    fi
}
# (The waits below ask every second, for at least as long as they gave when
# they asked every 5 s: a guest up in 11 s was seen at 15 then, about 2.5 s
# lost a boot, and as much a shutdown.)
# (LOG: a rescue image's console log; once img_dead says why it will never
# answer, there is nothing to wait for.)
vm_wait() { local key=$1 log=${2:-} end=$((SECONDS + 600))   # KEY [LOG]
    while ((SECONDS < end)); do
        TMO=8 sshk "$key" true 2>/dev/null && return 0
        [[ -z $log || -z $(img_dead "$log") ]] || return 1
        sleep 1
    done
    return 1
}
# img_dead LOG: img-boot.py's line when bko-rescue's screen never came up on
# the image's console: it starts no sshd then.  Nothing for another rescuer.
img_dead() { grep -a '^img-boot: console-rescue FAIL: ' "$1.vm-run" 2>/dev/null | head -n 1; }
# What PORT (QEMU's forward of the guest's port 22) says once vm_wait gave
# up, while the VM is still up: one line for a FAIL.  A connection QEMU closes
# at once is no guest listening; one that stays silent is a guest (or its
# network) that doesn't answer; a banner is an sshd that refused the key.
port_note() {
    python3 -I - "$1" <<'EOF' 2>/dev/null || echo "port $1: not probed"
import socket, sys
p = int(sys.argv[1])
try:
    s = socket.create_connection(("127.0.0.1", p), timeout=5)
except OSError as e:
    print(f"port {p}: no connection ({e.strerror or e}): QEMU's forward is gone")
    sys.exit(0)
s.settimeout(15)
try:
    b = s.recv(256)
except OSError:
    print(f"port {p}: connected, no SSH banner in 15 s: the guest or its network doesn't answer")
    sys.exit(0)
if not b:
    print(f"port {p}: connected, closed with no banner: nothing in the guest took port 22")
else:
    line = b.splitlines()[0].decode("ascii", "replace").strip()[:60]
    print(f"port {p}: the guest's sshd answered ({line}): SSH with the key failed")
EOF
}
# Reboot the guest over SSH and wait for its next boot (a new boot ID: its
# SSH answers for a while after `systemctl reboot`, so vm_wait can't tell).
# CMD, when given, is what reboots it (SteamOS's --reboot-other), its output
# in LOG.  REBOOT_SECS: how long it waits.
vm_reboot() { local key=$1 cmd=${2:-} log=${3:-/dev/null} id now
    id=$(TMO=20 sshk "$key" cat /proc/sys/kernel/random/boot_id) && [[ -n $id ]] || return 1
    # Guix System (Shepherd) has no systemctl: its own reboot.
    [[ -n $cmd ]] || cmd='if command -v systemctl >/dev/null; then systemctl reboot; else reboot; fi'
    TMO=20 sshk "$key" "$cmd" >"$log" 2>&1
    local end=$((SECONDS + ${REBOOT_SECS:-600}))
    while ((SECONDS < end)); do
        now=$(TMO=8 sshk "$key" cat /proc/sys/kernel/random/boot_id 2>/dev/null) && [[ -n $now && $now != "$id" ]] && return 0
        sleep 1
    done
    return 1
}
# This run's VM only (ht_qemus: a QEMU with its disks in R that this run
# started, ht_own), never another run's that took the port while none of
# this run's was up, nor one started by hand on R's (K's) disks.
vm_down() { local key=$1
    [[ -n $(ht_qemus "$R") ]] || return 0
    # Guix System has no poweroff: Shepherd's halt powers off.
    TMO=20 sshk "$key" 'if command -v poweroff >/dev/null; then poweroff; else halt; fi' >/dev/null 2>&1
    for _ in $(seq 180); do [[ -n $(ht_qemus "$R") ]] || return 0; sleep 1; done
    # shellcheck disable=SC2046  # PIDs
    kill $(ht_qemus "$R") 2>/dev/null; sleep 5
    # shellcheck disable=SC2046
    kill -9 $(ht_qemus "$R") 2>/dev/null; sleep 1
}
# The restored machine's health (README step 4): one line per check, FAIL
# lines for those that fail, exit 1 if any did.  A check whose tool is
# missing never ran: "MISSING-TOOL name", which the source can't excuse.
HEALTH='f=0; no() { echo "FAIL $*"; f=1; }; gone() { echo "MISSING-TOOL $1"; f=1; }
if command -v findmnt >/dev/null; then findmnt --verify >/dev/null 2>&1 && echo "fstab verifies" || no "findmnt --verify: $(findmnt --verify 2>&1 | grep -iE "error|warn" | head -2 | tr "\n" " ")"; else gone findmnt; fi
if command -v mountpoint >/dev/null; then m=0; for t in $(awk "\$1 !~ /^#/ && \$2 ~ /^\// && \$4 !~ /noauto/ {print \$2}" /etc/fstab); do mountpoint -q "$t" && m=$((m + 1)) || no "fstab mount $t not mounted"; done; echo "$m fstab mounts mounted"; else gone mountpoint; fi
[ "$(grep -c . /proc/swaps)" -gt 1 ] && echo "swap on" || no "no swap"
if command -v zpool >/dev/null && [ -n "$(zpool list -H -o name 2>/dev/null)" ]; then zpool status -x | grep -q "all pools are healthy" && echo "zpool healthy" || no "zpool status -x: $(zpool status -x | head -3 | tr "\n" " ")"; elif awk "\$3 == \"zfs\"" /proc/mounts | grep -q .; then command -v zpool >/dev/null && no "ZFS mounted, zpool lists no pool" || gone zpool; fi
[ -r /proc/mdstat ] && grep -q "^md" /proc/mdstat && ! command -v mdadm >/dev/null && gone mdadm
[ -r /proc/mdstat ] && command -v mdadm >/dev/null && for a in $(awk "/^md/ {print \$1}" /proc/mdstat); do st=$(mdadm --detail /dev/$a | sed -n "s/^ *State : *//p" | sed "s/ *$//"); case $st in clean|active|"active, resyncing"|"clean, resyncing") echo "$a $st" ;; "clean, degraded"|"active, degraded") [ "${DEGRADED:-0}" = 1 ] && echo "$a $st" || no "$a: $st" ;; *) no "$a: $st" ;; esac; done
[ -f /etc/crypttab ] && awk "\$1 !~ /^#/ && NF" /etc/crypttab | grep -q . && ! command -v cryptsetup >/dev/null && gone cryptsetup
[ -f /etc/crypttab ] && command -v cryptsetup >/dev/null && for c in $(awk "\$1 !~ /^#/ && NF {print \$1}" /etc/crypttab); do cryptsetup status "$c" 2>/dev/null | grep -q "is active" && echo "$c open" || no "LUKS $c not open"; done
{ ls /var/log/bko-holt/load.log || ls /var/lib/tinyhat/bko-holt/load.log || ls /mnt/*/bko-holt/load.log; } >/dev/null 2>&1 && echo "load log kept" || no "/var/log/bko-holt/load.log missing"
exit $f'
# HT_REFORMAT's /=TYPE of another type than ext4: load's fstab rewrite gives
# / pass 0 (judge.py reformat_expect), which findmnt --verify before
# util-linux 2.38 warns of for any type ("recommended root FS passno is 1
# (current is 0)", Slackware 15's 2.37; later ones skip XFS and btrfs).
# That warning is the type change's, not the restore's: rf_health KEY writes
# R/tmp/restored-health-rf.txt, restored-health.txt with its findmnt line
# the source's, when the restored findmnt --verify --verbose
# (logs/restored-findmnt.txt) has it in /'s entry and its counts are the
# source's with that one warning more; else it fails (returns 1).
# findmnt --verify's counts, "PARSE ERRORS WARNINGS", from its summary line
# or the health line that has it.
findmnt_counts() { sed -nE 's/^(FAIL findmnt --verify: )?([0-9]+) parse errors?, ([0-9]+) errors?, ([0-9]+) warnings?.*/\2 \3 \4/p' | head -1; }
rf_health() {
    local f rf="" h=$R/logs/restored-health.txt fv=$R/logs/restored-findmnt.txt want="" got line p e w
    for f in ${HT_REFORMAT:-}; do [[ $f != /=* ]] || rf=${f#/=}; done
    [[ -n $rf && $rf != ext4 ]] && grep -q '^FAIL findmnt --verify: ' "$h" || return 1
    sshk "$1" 'findmnt --verify --verbose 2>&1' > "$fv"
    line=$(grep '^FAIL findmnt --verify: ' "$R/logs/source-health.txt")
    if [[ -n $line ]]; then want=$(findmnt_counts <<<"$line"); elif grep -qx 'fstab verifies' "$R/logs/source-health.txt"; then want="0 0 0"; fi
    got=$(grep '^FAIL findmnt --verify: ' "$h" | findmnt_counts)
    [[ -n $want && -n $got ]] && read -r p e w <<<"$want" && [[ $got == "$p $e $((w + 1))" && $(findmnt_counts < "$fv") == "$got" ]] || return 1
    awk '/^[^ ]/ { e = $0; next } e == "/" && $0 ~ /^ +\[W\] recommended root FS passno is 1 \(current is 0\)$/ { n++ } END { exit n != 1 }' "$fv" || return 1
    { grep -v '^FAIL findmnt --verify: ' "$h"; [[ -z $line ]] || echo "$line"; } > "$R/tmp/restored-health-rf.txt"
    ok "health: findmnt --verify's one warning more is the reformat's: / at pass 0 (--reformat /=$rf; logs/restored-findmnt.txt)"
}
# Boot state: line 1 systemd's overall state (or the init system's name;
# Debian's sysvinit, Slackware's BSD-style rc and PCLinuxOS's rc.d with their
# runlevel; "unknown init: ..." for one it doesn't know: bootstate_known), then for
# Slackware each rc script that is executable (on) whose daemon isn't running,
# for PCLinuxOS each service its runlevel's rcN.d starts whose daemon isn't
# running (or, when its daemon isn't known here, with no /var/lock/subsys
# file; testvm/compare/boot-state.sh's RCD_DAEMONS and RCD_NONE, and why not
# `chkconfig --list`),
# then one line per failed unit or service that isn't up, sorted.  A
# restored machine may have no line its source lacked.  Under s6 the boot's
# s6-rc change may still be running when SSH answers (sshd is a longrun,
# up before the oneshots behind it): wait for it to end first, as systemd's
# is-system-running --wait does (up to 300 s).  Artix's mount-net isn't in
# that change: it is in the network bundle, which network-detection's
# oneshot brings up from a background `sh .../network-detection/shell_up`
# that polls `ip route` each second (up to 60 s) and then runs its own
# `s6-rc -bu change network`; between the two changes no s6-rc process
# runs, so wait while that sh does too (t2h-20261212T0744-5429 choubox:
# "down mount-net" on the restored side only, with the s6-rc wait alone).  So
# with OpenRC (while an openrc, or Gentoo's older rc, process runs the
# runlevel, or rc-status shows a service starting) and dinit (while dinitctl
# list shows one starting, "<<"), and PCLinuxOS (while its rc, or the prcsys
# it starts the services by, runs).  Each wait logs on stderr.
# systemd is PID 1's name or executable, not /run/systemd/system alone:
# KaOS's dinit makes that directory (its rcboot.sh) with no systemctl there,
# so run kaos1 compared nothing with nothing ("as the source's ()").  Where
# neither tells (a PID 1 that is only "init"), systemctl decides.  66
# (Obarun) goes by PID 1's name, 66-scandir, and its `66` command.
# OpenRC shows a supervise-daemon service up as "[ started 00:00:04 (0) ]"
# (its uptime and restarts; Nitrux 7's dbus, NetworkManager, elogind ...):
# started, as a plain "[ started ]" (before: "down" on both sides); and a
# "Stacked Runlevel: NAME" line (Nitrux's async, stacked on default) is no
# service: its services count in the runlevel it is stacked on.
BOOTSTATE='if grep -qs "^DISTRO_NAME_NORMAL=.EasyOS" /etc/DISTRO_SPECS; then
    # EasyOS (BusyBox init): /etc/rc.d/rc[.]services starts each executable
    # /etc/init.d script; until it ends (300 s at most), then the daemons of
    # those ht1.sh knows.  Its rc[.]services_ipc helpers wait for events for
    # ever (X, which never starts here), so they are no part of it.  (This
    # text is on the command line of the shell that runs it: nowhere in it
    # is that name spelt plainly.)
    rcs() { for c in /proc/[0-9]*/cmdline; do tr "\0" " " 2>/dev/null < "$c"; echo; done | grep -qE "/rc[.]services( |$)"; }
    t=$(date +%s) i=0; while [ $i -lt 300 ] && rcs; do sleep 1; i=$(($(date +%s) - t)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for rc[.]services" >&2
    echo "easyos-init"
    for p in sshd-backshot1:sshd network-manager:NetworkManager; do
        [ -x "/etc/init.d/${p%%:*}" ] || continue; pidof "${p#*:}" >/dev/null || echo "down ${p%%:*}"
    done | sort
elif [ -d /run/systemd/system ] && { p=$(cat /proc/1/comm 2>/dev/null); [ "$p" = systemd ] || p=$(readlink /proc/1/exe 2>/dev/null) || p=
        case ${p##*/} in systemd|"systemd (deleted)") ;; ""|init|"init (deleted)") command -v systemctl >/dev/null ;; *) false ;; esac; }; then
    timeout 300 systemctl is-system-running --wait; systemctl --failed --no-legend --plain | awk "{print \$1}" | sort
elif [ "$(cat /proc/1/comm 2>/dev/null)" = 66-scandir ] && command -v 66 >/dev/null; then
    # 66 (Obarun): each service `66 status` lists as enabled, with the Status
    # line of its own `66 status NAME` ("enabled, up (pid N) ...", "enabled,
    # done ..."), each call bounded; while one is starting, stopping,
    # finishing or restarting (or one does not answer), wait (300 s at most);
    # then "down NAME" for each neither up nor done.  The login shell of root
    # is zsh there: no unquoted variable is split and no pattern globs.
    s66() { timeout 10 66 status 2>/dev/null | awk "{ gsub(/\033\[[0-9;]*m/, \"\") } /^[|\`]-[^ ]+ \(pid=.*state=Enabled/ { sub(/^[|\`]-/, \"\"); sub(/ .*\$/, \"\"); print }" |
        while read -r n; do echo "$n $(timeout 10 66 status "$n" 2>/dev/null | awk "{ gsub(/\033\[[0-9;]*m/, \"\") } sub(/^Status *: */, \"\") { print; exit }")"; done; }
    echo 66
    t=$(date +%s) i=0; while [ $i -lt 300 ] && s66 | awk "{ sub(/^[^ ]+ ?/, \"\") } /^\$|(^|[^a-z])(starting|stopping|finishing|restarting)([^a-z]|\$)/ { f = 1 } END { exit !f }"; do sleep 2; i=$(($(date +%s) - t)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for 66" >&2
    s66 | awk "!/^[^ ]+ enabled, (up \(pid [0-9]+\)|done)( |\$)/ {print \"down \" \$1}" | sort
elif [ "$(cat /proc/1/comm 2>/dev/null)" = runit ]; then
    # runit (Void, Peppermint): a service is up once `sv status` has had it
    # in "run" for 10 s; one that keeps dying is started again each second
    # and never is.  Wait until each has been in its state for 10 s, up or
    # not (60 s at most), then "down NAME" for each that is not up.  (Not its
    # log service, after the ";".)
    rsv() { for d in /var/service/* /etc/service/* /run/runit/service/*; do [ ! -d "$d" ] || echo "${d##*/} $(sv status "$d" 2>&1 | sed "s/;.*//;q")"; done |
        awk "{ t = 0; for (i = 3; i <= NF; i++) if (\$i ~ /^[0-9]+s,?\$/) t = \$i + 0 } t < 10 { print \"new \" \$1 } \$2 != \"run:\" || t < 10 { print \"down \" \$1 }" | sort -u; }
    echo runit
    t=$(date +%s) i=0; while [ $i -lt 60 ] && rsv | grep -q "^new "; do sleep 2; i=$(($(date +%s) - t)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for runit" >&2
    rsv | sed -n "/^down /p"
elif command -v rc-status >/dev/null; then
    echo openrc
    i=0; while [ $i -lt 300 ] && { grep -qsxE "openrc|rc" /proc/[0-9]*/comm || rc-status -a 2>/dev/null | grep -q "\[ *starting"; }; do sleep 1; i=$((i + 1)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for openrc" >&2
    { rc-status -a | awk "/^Runlevel: / {lv=\$2; next} /^Dynamic Runlevel: / {lv=\$3; next} /^Stacked Runlevel: / {next} (lv == \"sysinit\" || lv == \"boot\" || lv == \"default\" || lv == \"needed/wanted\") && !/\\[ *started( [^]]*)?\\]/ {print \"down \" \$1}"
      rc-status --crashed | sed "s/^/crashed /"; } | sort
elif command -v dinitctl >/dev/null; then
    echo dinit
    i=0; while [ $i -lt 300 ] && dinitctl list 2>/dev/null | grep -q "^\[[^]]*<<"; do sleep 1; i=$((i + 1)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for dinit" >&2
    dinitctl list | awk "!/^\\[[^]]*\\+[^]]*\\]/ {sub(/^\\[[^]]*\\] */, \"\"); print \"down \" \$1}" | sort
elif command -v s6-rc >/dev/null; then
    echo s6
    i=0; while [ $i -lt 300 ] && { grep -qsx s6-rc /proc/[0-9]*/comm || ps -e -o args= 2>/dev/null | grep -q "^[^ ]*sh /etc/s6/sv/network-detection/shell_up"; }; do sleep 1; i=$((i + 1)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for s6-rc" >&2
    s6-rc -da list | sed "s/^/down /" | sort
elif command -v herd >/dev/null; then
    # Guix System: herd status lists its services under Started:, Stopped:
    # and Failed: (then Running timers: and One-shot:), one " X NAME" each.
    # sshd-N is one SSH connection of the inetd-style sshd: stopped once
    # that connection ends, and listed until Shepherd forgets it, so it says
    # nothing of the boot (t2h-20261124T1449-d9fd: "down sshd-4").
    echo shepherd
    herd status | awk "/^[A-Z][^:]*:\$/ {sec=\$0; next} sec == \"Stopped:\" && \$2 !~ /^sshd-[0-9]+\$/ {print \"down \" \$2} sec == \"Failed:\" {print \"failed \" \$2}" | sort
elif [ -f /etc/rc.d/rc.sysinit ] && [ -f /etc/pclinuxos-release ] && command -v chkconfig >/dev/null; then
    i=0; while [ $i -lt 300 ] && ps -e -o args= | grep -qE "^(/bin/bash /etc/rc\.d/rc |/sbin/prcsys )"; do sleep 1; i=$((i + 1)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for rc" >&2
    rl=$(runlevel | cut -d " " -f 2)
    echo "rc.d-chkconfig runlevel $rl"
    for s in /etc/rc.d/rc"$rl".d/S*; do
        [ -x "$s" ] || continue
        n=${s##*/S??} d=""
        case " network-up openvpn udev-post wpa " in *" $n "*) continue ;; esac
        for p in NetworkManager:NetworkManager acpid:acpid atd:atd avahi-daemon:avahi-daemon crond:crond cups:cupsd cups-browsed:cups-browsed irqbalance:irqbalance messagebus:dbus-daemon rsyslog:rsyslogd sshd:sshd xfs:xfs xinetd:xinetd; do [ "${p%%:*}" != "$n" ] || d=${p#*:}; done
        if [ -n "$d" ]; then pgrep -x "$d" >/dev/null || echo "down $n"
        elif [ "$n" = rc-local ]; then [ -e /var/lock/subsys/local ] || echo "down $n"
        else [ -e "/var/lock/subsys/$n" ] || echo "down $n"; fi
    done | sort
elif [ -f /etc/rc.d/rc.M ] && [ -f /etc/slackware-version ]; then
    echo "slackware-rc runlevel $(runlevel | cut -d " " -f 2)"
    for p in rc.sshd:sshd rc.syslog:syslogd rc.crond:crond rc.atd:atd rc.acpid:acpid rc.udev:udevd rc.elogind:elogind-daemon rc.messagebus:dbus-daemon rc.inet1:dhcpcd rc.ntpd:ntpd rc.cups:cupsd; do
        [ -x "/etc/rc.d/${p%%:*}" ] || continue; pgrep -x "${p#*:}" >/dev/null || echo "down ${p%%:*}"
    done | sort
elif [ -d /etc/rcS.d ] && command -v runlevel >/dev/null; then
    # sysvinit with rc (MX): it keeps no record of its services, so each
    # script the runlevel starts is asked, once rc is done, by its own status
    # action: "down NAME" for one that does not say 0 (one with no such action
    # never does, on the source and on the restored machine alike).  Until
    # two rounds 10 s apart say the same (60 s at most).
    i=0; while [ $i -lt 300 ] && { runlevel | grep -q unknown || ps -e -o args= | grep -q "^/bin/sh /etc/init\.d/rc "; }; do sleep 1; i=$((i + 1)); done; [ $i = 0 ] || echo "bootstate: waited ${i} s for rc" >&2
    rl=$(runlevel | cut -d " " -f 2)
    echo "sysv-rc runlevel $rl"
    sysv() { for s in /etc/rcS.d/S* /etc/rc"$rl".d/S*; do [ -x "$s" ] || continue; n=${s##*/S??}; timeout 20 "/etc/init.d/$n" status >/dev/null 2>&1 </dev/null || echo "down $n"; done | sort -u; }
    a=$(sysv) i=0; while [ $i -lt 6 ]; do sleep 10; b=$(sysv); [ "$b" != "$a" ] || break; a=$b i=$((i + 1)); done
    [ -z "$a" ] || echo "$a"
else
    echo "unknown init: $(cat /proc/1/comm 2>/dev/null) ($(readlink /proc/1/exe 2>/dev/null))"
fi'
# FLAKY_UNITS (space-separated): units known to fail on some boots of this
# guest and not others, whatever the restore did: left out of its boot
# state, and "degraded" read as "running" when they were all that failed.
# Each boot's state as it was is in logs/bootstate-raw.txt.
FLAKY_UNITS=""
case $G in
    # V1 of docs/design/vanillaos.md: networkd's wait-online fails on some
    # boots of the guest (QEMU's user network), on the source as well.
    vanilla3*) FLAKY_UNITS="systemd-networkd-wait-online.service" ;;
    # EndeavourOS's installer leaves six of /etc/group's groups (adm, wheel,
    # uucp, nopasswdlogin, rfkill, sys) out of /etc/gshadow, so shadow.service
    # (pwck -qr, then grpck -r) fails whenever shadow.timer starts it: grpck
    # -r exits 2 in both guests' own images.  The timer is daily and
    # Persistent with no random delay, and the image has no stamp of it: the
    # source's boot makes one, the backup holds it, and a restored boot past
    # the guest's next midnight (UTC) starts the unit at once, where the
    # source's boot never did (run t2h-20261122T2116-b591: the source up at
    # 23:57 UTC, the restored disk at 00:02, "degraded shadow.service").
    endeavouros*) FLAKY_UNITS="shadow.service" ;;
    # Debian's runit starts all services at once, and the run scripts of these
    # five begin with `sv start dbus || exit 170`: one that comes before
    # dbus's own supervisor is there gives up for that boot (finish-exec:
    # `sv d`).  Seen in two of six boots of the stock guest (2026-12-23):
    # bluetooth and lightdm down in one, network-manager in the other
    # ("invoke-run: ERROR 170 in network-manager"), which then has no SSH.
    peppermint*) FLAKY_UNITS="avahi-daemon bluetooth elogind lightdm network-manager" ;;
esac
# t2-only: mdmonitor
# Mageia's mdmonitor.service is Type=forking with a PID file, and `mdadm
# --monitor --scan` ends at once where there is no array.  Whether systemd
# still finds the file is a race: "Started", or "Can't open PID file ... (yet?)
# after start" and failed.  Both are in one guest's own journal (mageia10-luks:
# failed 2026-12-03, started 2026-12-31).
case $G in mageia*) FLAKY_UNITS="mdmonitor.service" ;; esac
# t2-only-end
# TrueNAS (docs/design/truenas.md): its middleware wants more than vm-run's
# 2 GiB, so the source's and the restored boots get 4 GiB (the spec's T6;
# the rescuer has its own --memory); and the mirror guest's data pool is
# left out of the restore (HT_POOLS, below).
case $G in truenas*) export MEMORY=${MEMORY:-4096} ;; esac
case $G in truenas*-mirror) [[ -n ${HT_POOLS+set} ]] || HT_POOLS=boot-pool ;; esac
bootstate() {
    local o; o=$(sshk "$1" "$BOOTSTATE")
    [[ -n $FLAKY_UNITS ]] || { printf '%s\n' "$o"; return; }
    { echo "== $(date -u +%FT%TZ)"; printf '%s\n' "$o"; } >> "$R/logs/bootstate-raw.txt"
    printf '%s\n' "$o" | awk -v f=" $FLAKY_UNITS " 'NR == 1 { first = $0; next } index(f, " " $NF " ") { d = 1; next } { rest[++n] = $0 }
        END { if (first == "degraded" && n == 0 && d) first = "running"; print first; for (i = 1; i <= n; i++) print rest[i] }'
}
# bootstate_same SOURCE RESTORED (two bootstate files): the restored boot
# state is no worse than the source's: no line the source lacked, and the
# first line the source's, or "running" where the source's was "degraded"
# (a unit that failed on the source's boot only, as elementary's own
# check-for-firmware-updates, run t2h-20261209T0427-7ba7).
bootstate_same() {
    local s r; s=$(head -1 "$1"); r=$(head -1 "$2")
    [[ $s == "$r" || ($s == degraded && $r == running) ]] && [[ -z $(comm -13 <(tail -n +2 "$1") <(tail -n +2 "$2")) ]]
}
# bootstate_known FILE (a source's bootstate file, of its default boot or of
# another slot's): it says something, and of an init system BOOTSTATE knows;
# else a harness FAIL that names it: held to itself it was a PASS on every
# runit and sysvinit guest (script audit, issue 27).  A restored machine's
# alone is a difference, bootstate_same's.
bootstate_known() {
    local s; s=$(head -1 "$1" 2>/dev/null)
    case $s in
        "unknown init"*) harness "the source's boot state: $s: ht1.sh's BOOTSTATE has no branch for this init system" ;;
        "") harness "the source's boot state: no answer (logs/${1##*/})" ;;
        *) return 0 ;;
    esac
    return 1
}
# GRUB's core image names its prefix by (lvmid/VG-UUID/LV-UUID) when
# /boot/grub is on an LV (Gentoo: grub-install re-embeds it on load).  One
# EMBED line per EFI binary on a mounted vfat file system per id it embeds,
# then GRUBLV: the VG and LV UUIDs of the LV holding /boot/grub (none: "-"),
# and its VG/LV name.  Its last line, GRUBLV's, says the record is whole.
LVMID='for m in $(findmnt -rn -t vfat -o TARGET); do find "$m" -xdev -type f -iname "*.efi"; done | sort -u | while read -r f; do
    for id in $(grep -a -o "lvmid/[0-9A-Za-z-]*/[0-9A-Za-z-]*" "$f" | sort -u); do echo "EMBED $f $id"; done
done
d=$(findmnt -n -o SOURCE --target /boot/grub 2>/dev/null)
l=$(lvs --noheadings -o vg_uuid,lv_uuid,vg_name,lv_name "$d" 2>/dev/null | awk "NF == 4 {print \"lvmid/\" \$1 \"/\" \$2 \" \" \$3 \"/\" \$4}")
echo "GRUBLV ${l:--}"'
# The checks that go by a record of the source's and one of the restored
# guest's: one that isn't whole (an ssh that got no answer, or was cut) says
# nothing of what the guest has, so it isn't one with nothing to check.
# (A source's from before 2026-12-24, in a K's or by hand: rerun its source phase.)
record_whole() {  # WHAT LAST FILE: FILE (logs/FILE) has its LAST line (an ERE of it); else a harness FAIL
    grep -qE "^($2)\$" "$R/logs/$3" 2>/dev/null && return 0
    harness "$1: not checked: no whole answer from the ${3%%-*} system (logs/$3: $(tail -n 1 "$R/logs/$3" 2>/dev/null | grep . || echo nothing))"; return 1
}
lvmid_check() {  # the restored guest's: every embedded lvmid is /boot/grub's LV, and none of the source's is lost
    sshk "$1" "$LVMID" > "$R/logs/restored-lvmid.txt" 2>&1
    record_whole "GRUB's embedded lvmid" 'GRUBLV .+' source-lvmid.txt || return 0
    record_whole "GRUB's embedded lvmid" 'GRUBLV .+' restored-lvmid.txt || return 0
    local want got bad
    if ! grep -q '^EMBED ' "$R/logs/restored-lvmid.txt"; then
        # (Neither has one: /boot/grub is on no LV, or GRUB finds it another way.)
        got=$(awk '/^EMBED / {print $2}' "$R/logs/source-lvmid.txt" | sort -u | tr '\n' ' ')
        [[ -z $got ]] ||
            bad "GRUB's embedded lvmid: the source has one in $got, the restored system in no EFI binary on a mounted ESP (logs/source-lvmid.txt, restored-lvmid.txt)"
        return 0
    fi
    want=$(awk '/^GRUBLV / {print $2}' "$R/logs/restored-lvmid.txt")
    got=$(awk '/^EMBED / {print $3}' "$R/logs/restored-lvmid.txt" | sort -u)
    bad=$(awk -v w="$want" '/^EMBED / && $3 != w {print $2 " " $3}' "$R/logs/restored-lvmid.txt")
    if [[ -z $bad && -n $want && $want != - ]]; then
        ok "GRUB's embedded lvmid is /boot/grub's LV: $(awk '/^GRUBLV / {print $3 " " $2}' "$R/logs/restored-lvmid.txt"), in $(grep -c '^EMBED ' "$R/logs/restored-lvmid.txt") EFI binary(ies): $(awk '/^EMBED / {print $2}' "$R/logs/restored-lvmid.txt" | tr '\n' ' ')$(grep -qF -- "$want" "$R/logs/source-lvmid.txt" 2>/dev/null && echo '(the source'"'"'s UUIDs)')"
    else
        bad "GRUB's embedded lvmid: /boot/grub's LV is ${want:--}, embedded $(echo "$got" | tr '\n' ' ')(logs/restored-lvmid.txt)"
    fi
}
# crypttab's key files (Manjaro's /crypto_keyfile.bin in a LUKS keyslot of
# its own beside the passphrase's: debian13-hostile): KEYFILES prints, for
# each crypttab entry whose key is a file, whether that file and the
# passphrase (gpass, on stdin) each open the volume; then whether the
# initramfs asked at the console (it shouldn't: the key file opened it).
# The restored system must have every "ok" line the source has.
# (Its line "end": the record is whole.)
KEYFILES='umask 077; cat > /run/ht1-pass
[ -e /etc/crypttab ] || { rm -f /run/ht1-pass; echo end; exit 0; }
while read -r n d k o <&3; do
    case $n in ""|\#*) continue ;; esac
    case $k in ""|none|-|/dev/*) continue ;; esac
    case $d in UUID=*) d=/dev/disk/by-uuid/${d#UUID=} ;; PARTUUID=*) d=/dev/disk/by-partuuid/${d#PARTUUID=} ;; esac
    if [ ! -f "$k" ]; then echo "FAIL $n: no key file $k"; continue; fi
    if cryptsetup open --test-passphrase --key-file "$k" "$d" 2>/dev/null; then echo "ok $n: key file $k opens it"; else echo "FAIL $n: key file $k"; fi
    if [ ! -s /run/ht1-pass ]; then :; elif cryptsetup open --test-passphrase --key-file /run/ht1-pass "$d" 2>/dev/null; then echo "ok $n: the passphrase opens it"; else echo "FAIL $n: the passphrase"; fi
done 3< /etc/crypttab
rm -f /run/ht1-pass; echo end'
keyfiles_record() {  # keyfiles_record source|restored KEY SERIAL-LOG
    local f=$R/logs/$1-keyfiles.txt
    if [[ -n $gpass && $gpass != */luks-keyfile ]]; then sshk "$2" "$KEYFILES" < "$gpass" > "$f" 2>&1; else sshk "$2" "$KEYFILES" < /dev/null > "$f" 2>&1; fi
    grep -q '^ok .*: key file ' "$f" || return 0
    if grep -aq 'Please unlock disk' "$3"; then echo "FAIL initramfs: asked for a passphrase (\"Please unlock disk\" on the console)"; else echo "ok initramfs: asked nothing"; fi >> "$f"
}
keyfiles_check() {  # the restored guest's, against the source's
    keyfiles_record restored "$1" "$R/logs/restored-serial.log"
    record_whole "crypttab's key files" end source-keyfiles.txt || return 0
    grep -q '^ok ' "$R/logs/source-keyfiles.txt" || return 0
    record_whole "crypttab's key files" end restored-keyfiles.txt || return 0
    local lost; lost=$(comm -23 <(grep '^ok ' "$R/logs/source-keyfiles.txt" | sort) <(grep '^ok ' "$R/logs/restored-keyfiles.txt" | sort))
    if [[ -z $lost ]]; then
        ok "crypttab's key files as on the source: $(grep '^ok ' "$R/logs/restored-keyfiles.txt" | sed 's/^ok //' | tr '\n' ';' | sed 's/;$//; s/;/; /g')"
    else
        bad "crypttab's key files: $(echo "$lost" | sed 's/^ok //' | tr '\n' ';' | sed 's/;$//; s/;/; /g') on the source, not on the restored system ($(grep -vE '^(ok |end$)' "$R/logs/restored-keyfiles.txt" | tr '\n' ' '))"
    fi
}
# Parrot OS 7 (parrot7: Calamares's LUKS1 with /boot inside, GRUB
# cryptodisk, /crypto_keyfile.bin in the initramfs; docs/design/parrot.md,
# "bko-holt support").  What HoltTest must show there that no other check
# does (KEYFILES has the key file and the passphrase opening the volume and
# the initramfs asking nothing; the dumps the LUKS1 header, its two slots
# and their first one's iterations; fsmeta the key file's bytes and mode,
# the initrds' mode, /boot's C flag, fstab, crypttab, /etc/default/grub,
# grub.d/grub.cfg and lightdm.conf): PARROT_BOOT (parrot-boot.sh, its lines) records which slot each
# key opens and every slot's iterations, each initrd's key file and
# crypttab, /boot's flags (fsmeta's judge lets btrfs's m go) and its
# compression property, the cryptomount -u GRUB's image embeds (load's
# grub-install writes it again) and the ESP's EFI/ directories;
# parrot_record adds the serial console's GRUB and initramfs prompts and
# the NVRAM entry the guest booted through (NVBOOT: the restored disk boots
# from a copy of the source's store, so the source's entry must still find
# GRUB on the restored ESP).
# parrot_check holds the restored disk's record to the source's (judge.py
# parrot): a DIFF fails; a KNOWN line (load's key slots numbered 1 and 2
# where the source's are 0 and 1, and the key file's slot at load's own
# benchmarked cost) passes, printed as a note for the user to decide at the
# fsmeta/judge review.
parrot=0; case $G in parrot*) parrot=1 ;; esac
PARROT_BOOT=$(<"$HERE/parrot-boot.sh")
parrot_record() {  # parrot_record source|restored KEY SERIAL-LOG
    ((parrot)) || return 0
    local f=$R/logs/$1-parrot.txt
    if [[ -n $gpass && $gpass != */luks-keyfile ]]; then sshk "$2" "$PARROT_BOOT" < "$gpass" > "$f" 2>&1; else sshk "$2" "$PARROT_BOOT" < /dev/null > "$f" 2>&1; fi
    { echo "grub-prompts $(grep -aci 'enter passphrase for' "$3")"; echo "initramfs-prompts $(grep -aci 'please unlock disk' "$3")"
      printf 'nvram '; sshk "$2" "$NVBOOT" 2>&1 | head -1; } >> "$f"
}
parrot_check() {  # the restored guest's, against the source's
    ((parrot)) || return 0
    parrot_record restored "$1" "$R/logs/restored-serial.log"
    local out rc l
    out=$(python3 "$HERE/judge.py" parrot "$R/logs/source-parrot.txt" "$R/logs/restored-parrot.txt" 2>&1); rc=$?
    printf '%s\n' "$out" > "$R/logs/judge-parrot.txt"
    while IFS= read -r l; do say "note: $G: ${l#KNOWN } (KNOWN: a difference load makes by design, approved pending: the user decides at the fsmeta/judge review; logs/judge-parrot.txt)"; done < <(grep '^KNOWN ' <<<"$out")
    if ((rc == 0)); then
        ok "$G: $(tail -n 1 <<<"$out")"
    else
        bad "$G: $(grep '^DIFF ' <<<"$out" | sed 's/^DIFF //' | head -n 5 | tr '\n' ';' | sed 's/;$//; s/;/; /g') (logs/judge-parrot.txt)"
    fi
}
# Parrot with HT_NVRAM=1: load's own NVRAM entry (made with the source's
# label, for the ID the source's entry has) in the rescuer's NVRAM.
parrot_nvram_check() {
    ((parrot)) && [[ ${HT_NVRAM:-} == 1 ]] || return 0
    if grep -qiE '^Boot[0-9A-F]{4}\*? Parrot[[:space:]].*EFI.Parrot.grubx64\.efi' "$R/logs/rescuer-nvram.txt"; then
        ok "$G: load made NVRAM's Parrot entry for \\EFI\\Parrot\\grubx64.efi (HT_NVRAM=1, logs/rescuer-nvram.txt)"
    else
        bad "$G: no NVRAM entry Parrot for \\EFI\\Parrot\\grubx64.efi after load (HT_NVRAM=1, logs/rescuer-nvram.txt)"
    fi
}
# A guest whose vm-run-options enroll a MOK (--mok: AnduinOS's GRUB, signed
# on the machine with its own key) boots with Secure Boot on, the source and
# the restored disk alike (both take the guest's options; BackShot2's tier 2
# adds --no-secure-boot to both, see sboff).  Its MOK
# certificate is vms/GUEST/GUEST-mok.der (the source's MOK.der).
mok=0; [[ " ${fw[*]} " == *" --mok "* ]] && mok=1
# openSUSE Leap 16 (leap16: --uefi, SUSE's Microsoft-signed shim, no MOK of
# its own; docs/design/leap16.md, L5) must boot under Secure Boot too, the
# source and the restored disk alike: sb_check wants "SecureBoot enabled".
sbreq=0; case $G in leap16*) [[ $uefi == 1 && " ${fw[*]} " != *" --no-secure-boot "* ]] && sbreq=1 ;; esac
MOKCERT=$GD/$G-mok.der
SBSTATE='mokutil --sb-state 2>&1; [ -f /var/lib/shim-signed/mok/MOK.der ] && mokutil --test-key /var/lib/shim-signed/mok/MOK.der 2>&1; true'
# BackShot2's tier 2 (ht1-bs2.sh's bs2_setup) boots every guest, a --mok one
# too, with --no-secure-boot (the firmware without Secure Boot): there the
# restored boot's --sb-state must be the source's, not "SecureBoot enabled",
# and the MOK's enrollment is not judged (vm-run --mok enrolls it in a fresh
# variable store only; the restored boot carries $R/vars.fd).
sboff=0; [[ " ${fw[*]} " == *" --no-secure-boot "* ]] && sboff=1
sb_check() {  # the restored guest's Secure Boot state, against the source's
    ((mok || sbreq)) || return 0
    sshk "$1" "$SBSTATE" > "$R/logs/restored-sbstate.txt" 2>&1
    if ((sboff)); then
        local src got
        src=$(grep -vF /var/lib/shim-signed/mok/MOK.der "$R/logs/source-sbstate.txt" 2>/dev/null)
        got=$(grep -vF /var/lib/shim-signed/mok/MOK.der "$R/logs/restored-sbstate.txt")
        if [[ -n $src && $got == "$src" ]]; then
            ok "the restored disk's Secure Boot state is the source's (both booted with Secure Boot off, --no-secure-boot): $(echo $got)"
        else
            bad "mokutil --sb-state on the restored guest (Secure Boot off, --no-secure-boot): $(echo ${got:-nothing}) (the source's: $(echo ${src:-nothing}))"
        fi
    elif grep -q '^SecureBoot enabled' "$R/logs/restored-sbstate.txt"; then
        ok "the restored disk booted under Secure Boot$( ((mok)) && echo " with the MOK enrolled by vm-run --mok"): $(tr '\n' ' ' < "$R/logs/restored-sbstate.txt")"
    else
        bad "mokutil --sb-state on the restored guest: $(tr '\n' ' ' < "$R/logs/restored-sbstate.txt") (the source's: $(tr '\n' ' ' < "$R/logs/source-sbstate.txt" 2>/dev/null))"
    fi
}
# SELinux (docs/design/leap16.md, L5): a label the restore wrote wrongly, or
# one the boot stage made, shows only as a denial.  SELINUX_STATE prints
# getenforce's word, "relabel pending FILE" for a relabel left for the next
# boot, "avc N KEY" for each kind of AVC denial since boot (KEY: the
# permissions, comm, name, scontext, tcontext, tclass and permissive; pids,
# inodes and devices left out), then "end".  Two logs, N the larger count:
# auditd's when it runs (--input-logs: ausearch reads its stdin otherwise,
# under ssh, and finds nothing) and the journal, which has what came before
# auditd started.
# A guest under `check` must come up Enforcing, with no relabel pending and no
# kind of denial (selinux_kinds) that its source's own boot lacked, beyond
# SELINUX_KNOWN; `note` is the same line with no FAIL, for a guest that no
# run or trial boot has shown to pass: fedora44-arm64 (no farm host but the
# arm64 one has it) and nobara* (its kernels lack SELinux, and the image has
# an /.autorelabel of its own).  Other guests: nothing (microos* and aeon*:
# ht1-tu.sh's own).
selinux=none
case $G in
    fedora44-arm64*|nobara*) selinux=note ;;
    leap16*|tumbleweed*|fedora*|rocky*|alma*|centos*|ultramarine*|kinoite*) selinux=check ;;
esac
# Denials expected on a restored boot: "ERE<TAB>reason", matched against KEY.
SELINUX_KNOWN=()
SELINUX_STATE='command -v getenforce >/dev/null 2>&1 || { echo "selinux none"; echo end; exit 0; }
echo "selinux $(getenforce 2>/dev/null)"
for f in /.autorelabel /etc/selinux/.autorelabel; do [ -e "$f" ] && echo "relabel pending $f"; done
a=; if command -v ausearch >/dev/null 2>&1 && systemctl -q is-active auditd 2>/dev/null; then a=auditd+; fi
echo "avc-log ${a}journal"
{ [ -z "$a" ] || ausearch --input-logs -m AVC,USER_AVC -ts boot -r 2>/dev/null </dev/null | sed "s/^/auditd /"; journalctl -b -o cat 2>/dev/null | sed "s/^/journal /"; } |
    grep "avc: *denied" | awk "{ k = \$0; sub(/.*denied *\\{ */, \"\", k); sub(/ *\\}.*/, \"\", k); k = \"{ \" k \" }\"
        for (i = 2; i <= NF; i++) if (\$i ~ /^(comm|name|scontext|tcontext|tclass|permissive)=/) k = k \" \" \$i
        c = ++n[\$1 k]; if (c > m[k]) m[k] = c } END { for (k in m) print \"avc \" m[k] \" \" k }" | sort -k 3
echo end'
selinux_record() {  # WHO KEY
    [[ $selinux != none ]] || return 0
    sshk "$2" "$SELINUX_STATE" > "$R/logs/$1-selinux.txt" 2>&1
}
# The kinds of denial in FILE (SELINUX_STATE's output), one a line, sorted: its
# KEYs less name= (a temporary file's is another each boot; a wrong label shows
# in tcontext) and the MCS categories a sandbox draws.
selinux_kinds() { sed -nE 's/^avc [0-9]+ //p' "$1" 2>/dev/null | sed -E 's/ name=[^ ]*//; s/:c[0-9]+([.,]c[0-9]+)*( |$)/\2/g' | sort -u; }
selinux_check() {  # KEY: the restored guest's SELinux mode, relabel and denials
    [[ $selinux != none ]] || return 0
    selinux_record restored "$1"
    local f=$R/logs/restored-selinux.txt s=$R/logs/source-selinux.txt mode smode n k e known line x unk=() why=()
    for x in "$s" "$f"; do
        grep -qx end "$x" 2>/dev/null && continue
        line="SELinux on the restored guest: no whole answer in logs/${x##*/}"
        if [[ $selinux == note ]]; then say "note: $line"; else harness "$line"; fi
        return 0
    done
    mode=$(sed -n 's/^selinux //p' "$f") smode=$(sed -n 's/^selinux //p' "$s")
    while read -r k; do
        known=""
        for e in ${SELINUX_KNOWN[@]+"${SELINUX_KNOWN[@]}"}; do [[ $k =~ ${e%%$'\t'*} ]] && { known=${e#*$'\t'}; break; }; done
        if [[ -n $known ]]; then why+=("$known"); else unk+=("$k"); fi
    done < <(comm -13 <(selinux_kinds "$s") <(selinux_kinds "$f"))
    n=$(awk '/^avc / {s += $2} END {print s + 0}' "$f")
    line="SELinux on the restored guest: $mode, $n AVC denial(s) since boot (in $(sed -n 's/^avc-log //p' "$f")), ${#unk[@]} kind(s) the source's boot had not${why:+ (known: ${why[*]})}, $(grep -q '^relabel pending' "$f" && grep '^relabel pending' "$f" | tr '\n' ' ' || echo "no relabel pending"); the source's: $smode, $(awk '/^avc / {s += $2} END {print s + 0}' "$s") denial(s) (logs/restored-selinux.txt)"
    if [[ $selinux == note ]]; then say "note: $line"; return 0; fi
    if [[ $mode == Enforcing && ${#unk[@]} == 0 ]] && ! grep -q '^relabel pending' "$f"; then
        ok "$line"
    elif [[ $smode != Enforcing ]]; then
        harness "$line: the source isn't Enforcing itself"
    else
        bad "$line${unk:+: ${unk[*]:0:3}}"
    fi
}
mok_check() {  # MNT: the restored tree, mounted: every grubx64.efi on its vfat file systems is signed by the source's MOK
    ((mok)) || return 0
    local m=$1 f n=0 bad_=() pem=$R/tmp/mok.pem
    mkdir -p "$R/tmp"
    [[ -f $MOKCERT ]] || { bad "MOK signature: no $MOKCERT (the source's MOK.der)"; return; }
    openssl x509 -inform DER -in "$MOKCERT" -out "$pem" 2>/dev/null || cp "$MOKCERT" "$pem"
    : > "$R/logs/restored-sbverify.txt"
    while read -r f; do
        n=$((n + 1))
        { echo "== ${f#"$m"/}"; sbverify --cert "$pem" "$f" 2>&1; } >> "$R/logs/restored-sbverify.txt" || bad_+=("${f#"$m"/}")
    done < <(findmnt -rn -t vfat -o TARGET | awk -v m="$m" 'index($0, m "/") == 1' | while read -r v; do find "$v" -xdev -type f -iname grubx64.efi; done | sort)
    if ((n == 0)); then
        bad "MOK signature: no grubx64.efi on the restored disk's ESPs"
    elif ((${#bad_[@]})); then
        bad "MOK signature: sbverify --cert ${MOKCERT##*/} fails on ${bad_[*]} (logs/restored-sbverify.txt)"
    else
        ok "MOK signature: $n restored grubx64.efi verify with sbverify --cert ${MOKCERT##*/} ($(sha256sum < "$MOKCERT" | cut -c1-16)...): $(grep '^== ' "$R/logs/restored-sbverify.txt" | cut -c4- | tr '\n' ' ')"
    fi
}
# Solus (solus49; docs/design/solus.md, S5): the ESP is /boot, but not in
# fstab (clr-boot-manager mounts it when it needs it), so nothing mounts it
# at boot and `bko-holt dump` refuses until something has.  Before each
# dump, the source's and the restored system's, SOLUS_BOOT mounts it as the
# user would: `clr-boot-manager mount-boot`, else the one partition of the
# ESP's GPT type.  (The backup and fsmeta's records are of vm-mount's tree,
# which mounts the ESP at /boot itself.)  The restored disk boots alone
# under the guest's vm-run-options (--uefi --mok: sb_check wants
# "SecureBoot enabled", mok_check systemd-boot's grubx64.efi signed by
# solus-enroll-me.cer), and SOLUS_LOADER must say systemd-boot booted it
# (LoaderInfo, bootctl status), as on the source.
solus=0; case $G in solus*) solus=1 ;; esac
SOLUS_BOOT='if mountpoint -q /boot; then how=already
elif clr-boot-manager mount-boot >/dev/null 2>&1 && mountpoint -q /boot; then how="clr-boot-manager mount-boot"
else
    p=$(lsblk -rnpo NAME,PARTTYPE | awk "tolower(\$2) == \"c12a7328-f81f-11d2-ba4b-00a0c93ec93b\" {print \$1}")
    if [ "$(printf "%s\n" "$p" | grep -c .)" = 1 ] && mount "$p" /boot; then how="mount $p, the ESP by GPT type (clr-boot-manager mount-boot failed)"
    else echo "no ESP at /boot: clr-boot-manager mount-boot failed; ESPs by GPT type: ${p:-none}"; exit 1; fi
fi
echo "$how: $(findmnt -no SOURCE,FSTYPE,OPTIONS /boot)"
ls -d /boot/EFI/com.solus-project/bootloaderx64.efi /boot/loader/loader.conf'
SOLUS_LOADER='f=/sys/firmware/efi/efivars/LoaderInfo-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f
if [ -r "$f" ]; then echo "LoaderInfo $(tail -c +5 "$f" | tr -d "\000")"; else echo "LoaderInfo none"; fi
bootctl status 2>/dev/null | sed -n "s/^ *Product: */Product /p" | head -1; true'
solus_mount_boot() {  # WHO KEY: the ESP at /boot before WHO's dump (source, restored)
    ((solus)) || return 0
    if sshk "$2" "$SOLUS_BOOT" > "$R/logs/$1-solus-boot.txt" 2>&1; then
        ok "solus: the ESP at /boot for the $1 system's dump: $(head -1 "$R/logs/$1-solus-boot.txt")"
    else
        bad "solus: the ESP at /boot on the $1 system: $(tr '\n' ' ' < "$R/logs/$1-solus-boot.txt")"; return 1
    fi
}
solus_loader_check() {  # KEY: the restored guest booted through systemd-boot, under Secure Boot
    ((solus)) || return 0
    ((mok)) || bad "solus: the guest's vm-run-options have no --mok, so its boots aren't under Secure Boot (sb_check skipped)"
    sshk "$1" "$SOLUS_LOADER" > "$R/logs/restored-loader.txt" 2>&1
    if grep -Eq '^(LoaderInfo|Product) systemd-boot' "$R/logs/restored-loader.txt"; then
        ok "solus: the restored disk booted through systemd-boot: $(tr '\n' ' ' < "$R/logs/restored-loader.txt")"
    else
        bad "solus: the restored disk's boot loader: $(tr '\n' ' ' < "$R/logs/restored-loader.txt") (the source's: $(tr '\n' ' ' < "$R/logs/source-loader.txt" 2>/dev/null))"
    fi
}
# Mageia (mageia10; docs/design/mageia.md, F7): dracut's image is
# /boot/initrd-K.img, and load's dracut remakes it in the restored system.
# MAGEIA_INITRD prints the running kernel's image (its mtime and sha256), the
# kernel's ctime (a restored file's: the restore's own time, before the boot
# stage, which doesn't touch it), each /boot/initramfs-*.img (Fedora's name,
# which lsinitrd and the boot entries would prefer or miss: there must be
# none), and the image's dracut modules by lsinitrd.
mageia=0; case $G in mageia*) mageia=1 ;; esac
MAGEIA_INITRD='k=$(uname -r); f=/boot/initrd-$k.img
echo "initrd $f $(stat -c %Y "$f" 2>/dev/null || echo none) $(sha256sum "$f" 2>/dev/null | cut -c1-64)"
echo "kernel-ctime $(stat -c %Z "/boot/vmlinuz-$k" 2>/dev/null || echo none)"
for i in /boot/initramfs-*.img; do if [ -e "$i" ] || [ -L "$i" ]; then echo "initramfs $i"; fi; done
lsinitrd -m "$f" 2>/dev/null | awk "/^dracut modules:/ {f = 1; next} /^=/ {f = 0} f {for (i = 1; i <= NF; i++) print \"module \" \$i}"
true'
mageia_initrd_check() {  # KEY: the restored guest booted GRUB through its NVRAM entry, with a remade initrd
    ((mageia)) || return 0
    local f=$R/logs/restored-mageia-initrd.txt w path mtime sha ctime ssha how="" mods bad_=()
    sshk "$1" "$MAGEIA_INITRD" > "$f" 2>&1
    { printf 'nvram '; sshk "$1" "$NVBOOT" 2>&1 | head -1; } >> "$f"
    read -r w path mtime sha < <(grep '^initrd ' "$f")
    ctime=$(sed -n 's/^kernel-ctime //p' "$f")
    ssha=$(awk -v p="$path" '$1 == "initrd" && $2 == p {print $4}' "$R/logs/source-mageia-initrd.txt" 2>/dev/null)
    if [[ ! $mtime =~ ^[0-9]+$ || -z $sha ]]; then bad_+=("no ${path:-/boot/initrd-K.img}")
    elif [[ $ctime =~ ^[0-9]+$ ]] && ((mtime >= ctime)); then how="newer than the restored kernel's ctime"
    elif [[ -n $ssha && $sha != "$ssha" ]]; then how="other bytes than the source's"
    else bad_+=("$path wasn't remade: mtime $mtime, the restored kernel's ctime ${ctime:-none}, sha256 $([[ -n $ssha ]] && echo "the source's" || echo "$sha, the source's not recorded")"); fi
    ! grep -q '^initramfs ' "$f" || bad_+=("$(sed -n 's/^initramfs //p' "$f" | tr '\n' ' ')beside it")
    mods=$(grep -c '^module ' "$f")
    ((mods)) || bad_+=("lsinitrd lists no modules in ${path:-it}")
    grep -i '^nvram ' "$f" | grep -qiF '\EFI\mageia\grubx64.efi' || bad_+=("not booted through \\EFI\\mageia\\grubx64.efi: $(sed -n 's/^nvram //p' "$f")")
    if ((${#bad_[@]})); then
        w=$(printf '%s; ' "${bad_[@]}")
        bad "mageia: the restored boot: ${w%; } (logs/restored-mageia-initrd.txt)"
    else
        ok "mageia: $path remade ($how), $mods dracut modules by lsinitrd, no initramfs-*.img; $(sed -n 's/^nvram //p' "$f")"
    fi
}
# Slackware 15.0 (slackware15, slackware15-uefi; docs/design/slackware.md,
# S6).  Its fstab names devices (/dev/vda2 /, the uefi guest's /dev/vda1 at
# /boot/efi), which vm-mount resolves, and the ESP is mounted at boot, so the
# dumps need nothing mounted by hand.  slackware15 boots LILO from the MBR:
# load runs lilo on a copy of lilo.conf with root= by name in append=, since
# lilo stores root as a device number and virtio_blk's major is the rescue
# kernel's there.  slack_mbr_check reads the restored disk's sector 0 on the
# host (LILO's first stage: "LILO" at offset 6, then its version), and
# slack_root_check wants the restored boot's / on the source's device, as
# the source has it (SLACK_ROOT: by the root's major:minor in /sys, as a
# boot without an initrd shows / as /dev/root; a btrfs's is an anonymous
# 0:N, not in /sys/dev/block: then by findmnt's SOURCE, its [/subvol] cut,
# resolved as /sys names it (dm-0 for a /dev/mapper name); under
# HT_REFORMAT's /=TYPE, of that TYPE): a wrong numeric root panics the
# kernel or mounts another.
# slackware15-uefi boots ELILO from the fallback path, on a fresh NVRAM
# (--uefi --no-secure-boot): elilo_check
# wants ELILO in the restored ESP's EFI/Slackware (elilo.efi) and EFI/BOOT
# (BOOTX64.EFI), each with its elilo.conf, a kernel with the bytes of one of
# the restored /boot/vmlinuz-*, and an initrd with those of the restored
# /boot/initrd.gz (load remakes it with the source's mkinitrd command and
# copies it over the ESP's).  judge.py fs holds the rest (LILO_STAGE,
# ELILO_KEPT).
slack=0; case $G in slackware*) slack=1 ;; esac
SLACK_ROOT='d=$(mountpoint -d /); n=$(basename "$(readlink -f "/sys/dev/block/$d")")
if [ ! -e "/sys/dev/block/$d" ]; then s=$(findmnt -no SOURCE --mountpoint / | tail -1); s=${s%%\[*}; [ ! -b "$s" ] || n=$(basename "$(readlink -f "$s")"); fi
echo "root $n $(findmnt -no FSTYPE --mountpoint / | tail -1) $(findmnt -no OPTIONS --mountpoint / | tail -1 | cut -d, -f1)"
echo "cmdline $(cat /proc/cmdline)"'
slack_root_check() {  # KEY: the restored boot's / as the source's
    ((slack)) || return 0
    sshk "$1" "$SLACK_ROOT" > "$R/logs/restored-root.txt" 2>&1
    local want got f rf="" w
    want=$(grep '^root ' "$R/logs/source-root.txt" 2>/dev/null) got=$(grep '^root ' "$R/logs/restored-root.txt")
    # (HT_REFORMAT's /=TYPE: the source's line with TYPE for its FSTYPE.)
    for f in ${HT_REFORMAT:-}; do [[ $f != /=* ]] || rf=${f#/=}; done
    if [[ -n $rf && -n $want ]]; then
        read -ra w <<<"$want"
        ((${#w[@]} < 3)) || { w[2]=$rf; want="${w[*]}"; }
    fi
    if [[ -n $want && $got == "$want" ]]; then
        ok "slackware: the restored boot's / is the source's: ${got#root }${rf:+ (--reformat /=$rf)} ($(sed -n 's/^cmdline //p' "$R/logs/restored-root.txt"))"
    else
        bad "slackware: the restored boot's /: ${got:-none} (the source's: ${want:-none}${rf:+ with --reformat /=$rf as its type}; logs/restored-root.txt)"
    fi
}
slack_mbr_check() {  # the restored disk's MBR holds LILO's first stage (slackware15)
    ((slack && !uefi)) || return 0
    local f=$R/tmp/restored-mbr.bin sig
    mkdir -p "$R/tmp"; rm -f "$f"
    # (dst-0 a block device: bs2's zram target, ht1-bs2.sh bs2_zram_target.)
    if ! qemu-img dd -f "$([[ -b ${dst[0]} ]] && echo raw || echo qcow2)" -O raw bs=512 count=1 if="${dst[0]}" of="$f" > "$R/logs/restored-mbr.txt" 2>&1; then
        bad "slackware: read the restored disk's MBR: $(tail -1 "$R/logs/restored-mbr.txt")"; return
    fi
    sig=$(dd if="$f" bs=1 skip=6 count=4 status=none)
    od -A d -t x1z -N 16 "$f" >> "$R/logs/restored-mbr.txt"
    if [[ $sig == LILO ]]; then
        ok "slackware: the restored disk's MBR holds LILO's first stage (\"LILO\" at offset 6, version $(od -A n -t u1 -j 10 -N 2 "$f" | xargs | tr ' ' .))"
    else
        bad "slackware: the restored disk's MBR isn't LILO's: offset 6 holds \"$(printf '%s' "$sig" | tr -c '[:print:]' .)\" (logs/restored-mbr.txt)"
    fi
    rm -f "$f"
}
elilo_check() {  # MNT: the restored tree, mounted: ELILO in the ESP's EFI/Slackware and EFI/BOOT (slackware15-uefi)
    ((slack && uefi)) || return 0
    local m=$1 esp=$1/boot/efi d dir efi conf img ird k v bad_=() said=()
    : > "$R/logs/restored-elilo.txt"
    for d in Slackware:elilo.efi BOOT:BOOTX64.EFI; do
        dir=$esp/EFI/${d%%:*} efi=${d#*:} conf=$esp/EFI/${d%%:*}/elilo.conf
        if [[ ! -f $dir/$efi || ! -f $conf ]]; then bad_+=("EFI/${d%%:*}: no $efi or elilo.conf"); continue; fi
        # elilo.conf's image= and initrd=: beside it, or from the ESP's root.
        img=$(sed -n 's/^[[:space:]]*image[[:space:]]*=[[:space:]]*//p' "$conf" | head -1 | tr -d '"')
        ird=$(sed -n 's/^[[:space:]]*initrd[[:space:]]*=[[:space:]]*//p' "$conf" | head -1 | tr -d '"')
        [[ $img == /* ]] && img=$esp$img || img=$dir/${img:-vmlinuz}
        [[ $ird == /* ]] && ird=$esp$ird || ird=$dir/${ird:-initrd.gz}
        { echo "== EFI/${d%%:*}"; sha256sum "$dir/$efi" "$img" "$ird" "$m"/boot/vmlinuz-* "$m/boot/initrd.gz" 2>&1 | sed "s|$m/||"; } >> "$R/logs/restored-elilo.txt"
        k=""
        for v in "$m"/boot/vmlinuz-*; do [[ -f $v && ! -L $v ]] && cmp -s "$img" "$v" && { k=${v##*/}; break; }; done
        [[ -n $k ]] || bad_+=("EFI/${d%%:*}/${img##*/}: no restored /boot/vmlinuz-* has its bytes")
        cmp -s "$ird" "$m/boot/initrd.gz" || bad_+=("EFI/${d%%:*}/${ird##*/}: not the restored /boot/initrd.gz")
        said+=("EFI/${d%%:*}: $efi, ${img##*/} = /boot/${k:-?}, ${ird##*/} = /boot/initrd.gz")
    done
    if ((${#bad_[@]})); then
        bad "slackware: ELILO on the restored ESP: ${bad_[*]} (logs/restored-elilo.txt)"
    else
        ok "slackware: ELILO on the restored ESP: ${said[*]}"
    fi
}
# PCLinuxOS (pclinuxos, pclinuxos-bios; docs/design/pclinuxos.md, HoltTest1):
# no shim, GRUB 2 in /boot/grub2, the ESP at /boot/EFI, mkinitrd's nash
# images.  Load runs mkinitrd, grub2-install and grub2-mkconfig in the
# restored system.  PCLOS_BOOT prints, on the running guest: its kernel's
# image (its mtime and sha256) and the kernel's ctime (a restored file's: the
# restore's own time, before the boot stage, which doesn't touch it), the
# image's mkrootdev lines, / as it is mounted, whether /'s file system is a
# module of that kernel (WANT) and whether the image has it (HAVE), each
# /boot/initramfs-*.img (dracut's name: there must be none), the prefix each
# EFI GRUB on the ESP embeds and the partition /boot/grub2 is really on, in
# GRUB's words ((,gpt3)/boot/grub2: grub2-install names the partition of the
# disk GRUB was loaded from, not a UUID).
# pclos_boot_check wants the restored boot's image remade (newer than that
# ctime, or other bytes than the source's), each mkrootdev naming /'s type
# (HT_REFORMAT's /=TYPE where it is given, else the source's), that type's
# module in it where it is one, and each GRUB's prefix to be where /boot/grub2
# is.  (The prefix in BIOS's core.img is compressed: booting is its test.)
pclos=0; case $G in pclinuxos*) pclos=1 ;; esac
PCLOS_BOOT='k=$(uname -r); f=/boot/initrd-$k.img; t=$(findmnt -no FSTYPE --mountpoint / | tail -1)
echo "initrd $f $(stat -c %Y "$f" 2>/dev/null || echo none) $(sha256sum "$f" 2>/dev/null | cut -c1-64)"
echo "kernel-ctime $(stat -c %Z "/boot/vmlinuz-$k" 2>/dev/null || echo none)"
gzip -dc "$f" 2>/dev/null | cpio -i --to-stdout --quiet init 2>/dev/null | sed -n "s/^ *\(mkrootdev .*\)/\1/p"
echo "root $t $(findmnt -no OPTIONS --mountpoint / | tail -1 | cut -d, -f1)"
[ -z "$(find "/lib/modules/$k/kernel" -name "$t.ko*" 2>/dev/null | head -1)" ] || echo "module WANT $t"
! gzip -dc "$f" 2>/dev/null | cpio -it --quiet 2>/dev/null | grep -q "/$t\.ko" || echo "module HAVE $t"
for i in /boot/initramfs-*.img; do if [ -e "$i" ] || [ -L "$i" ]; then echo "initramfs $i"; fi; done
m=$(findmnt -no TARGET --target /boot/grub2 | tail -1); d=$(basename "$(readlink -f "/sys/dev/block/$(mountpoint -d "$m")")")
p=$(lsblk -no PTTYPE "/dev/$d" | head -1); case $p in dos) p=msdos ;; esac
g=/boot/grub2; [ "$m" = / ] || g=${g#"$m"}
echo "grub-at (,$p$(cat "/sys/class/block/$d/partition"))$g"
for v in $(findmnt -rn -t vfat -o TARGET); do find "$v" -xdev -type f -iname "*.efi"; done | sort -u | while read -r e; do
    grep -a -o "([^()]\{1,80\})/[A-Za-z0-9_./-]*" "$e" | sort -u | sed "s|^|prefix $e |"
done
echo "cmdline $(cat /proc/cmdline)"'
pclos_boot_check() {  # KEY: the restored guest booted a remade nash image of /'s type, through a GRUB whose prefix is /boot/grub2's partition
    ((pclos)) || return 0
    local f=$R/logs/restored-pclos-boot.txt s=$R/logs/source-pclos-boot.txt x path mtime sha ctime ssha how="" rf="" t want at pre npre=0 bad_=()
    sshk "$1" "$PCLOS_BOOT" > "$f" 2>&1
    read -r x path mtime sha < <(grep '^initrd ' "$f")
    ctime=$(sed -n 's/^kernel-ctime //p' "$f")
    ssha=$(awk -v p="$path" '$1 == "initrd" && $2 == p {print $4}' "$s" 2>/dev/null)
    if [[ ! $mtime =~ ^[0-9]+$ || -z $sha ]]; then bad_+=("no ${path:-/boot/initrd-K.img}")
    elif [[ $ctime =~ ^[0-9]+$ ]] && ((mtime >= ctime)); then how="newer than the restored kernel's ctime"
    elif [[ -n $ssha && $sha != "$ssha" ]]; then how="other bytes than the source's"
    else bad_+=("$path wasn't remade: mtime $mtime, the restored kernel's ctime ${ctime:-none}, sha256 $([[ -n $ssha ]] && echo "the source's" || echo "$sha, the source's not recorded")"); fi
    ! grep -q '^initramfs ' "$f" || bad_+=("$(sed -n 's/^initramfs //p' "$f" | tr '\n' ' ')beside it")
    for x in ${HT_REFORMAT:-}; do [[ $x != /=* ]] || rf=${x#/=}; done
    read -r x t x < <(grep '^root ' "$f")
    want=${rf:-$(awk '$1 == "root" {print $2}' "$s" 2>/dev/null)}
    [[ -n $want && $t == "$want" ]] || bad_+=("/ is ${t:-nothing}, not ${want:-the source's, which wasn't recorded}")
    grep -q '^mkrootdev ' "$f" || bad_+=("no mkrootdev in the image's init")
    ! grep '^mkrootdev ' "$f" | grep -qv -- "-t ${want:-?} " || bad_+=("the image mounts another type: $(grep -m 1 '^mkrootdev ' "$f")")
    ! grep -q '^module WANT ' "$f" || grep -q '^module HAVE ' "$f" || bad_+=("$t is a module of the kernel and isn't in $path")
    if ((uefi)); then
        at=$(sed -n 's/^grub-at //p' "$f")
        # (GRUB 2.16's loaders also hold the printf format "(%s)/": not a prefix)
        pre=$(grep '^prefix ' "$f" | grep -v '^prefix [^ ]* ([^()]*%[^()]*)/')
        while read -r x path x; do
            npre=$((npre + 1)); [[ $x == "$at" ]] || bad_+=("$path's prefix is $x, /boot/grub2 is at ${at:-nowhere}")
        done < <(printf '%s' "${pre:+$pre$'\n'}")
        ((npre)) || bad_+=("no GRUB with a prefix on the ESP")
        grep -q '^prefix [^ ]*/EFI/pclinuxos/grubx64\.efi ' <<<"$pre" || bad_+=("no prefix in EFI/pclinuxos/grubx64.efi")
    fi
    if ((${#bad_[@]})); then
        x=$(printf '%s; ' "${bad_[@]}")
        bad "pclinuxos: the restored boot: ${x%; } (logs/restored-pclos-boot.txt)"
    else
        ok "pclinuxos: the running kernel's image remade ($how), mkrootdev -t $want$(grep -q '^module HAVE ' "$f" && echo ", $t's module in it")$( ((npre)) && echo "; $npre GRUB on the ESP with the prefix $at, where /boot/grub2 is")"
    fi
}
# btrfs read-only snapshots (AnduinOS's baselines under @snapshots,
# snapper's): one SNAP line per read-only subvolume, its path from the top
# level, its ro property and `btrfs filesystem du` total, exclusive and set
# shared bytes where a mount reaches it ("unmounted" where none does).  load
# makes each a snapshot of its origin and restores it with --clone-from, so
# its extents stay shared (docs/design/btrfs-snapshots.md).  Its last line,
# "end", says the record is whole.
SNAPS='command -v btrfs >/dev/null || { echo end; exit 0; }
M=$(findmnt -rn -t btrfs -o UUID,TARGET,FSROOT | sort -u)
for u in $(echo "$M" | cut -d" " -f1 | sort -u); do
    m=$(echo "$M" | awk -v u="$u" "\$1 == u {print \$2; exit}")
    btrfs subvolume list -r "$m" 2>/dev/null | sed "s/.* path //" | while read -r p; do
        best= bl=-1 root=
        while read -r uu t r; do
            [ "$uu" = "$u" ] || continue
            [ "$r" = / ] && r=
            case "/$p/" in
            "$r"/*) if [ -z "$r" ]; then c="${t%/}/$p"; else c="${t%/}${p#"${r#/}"}"; fi
                # (The subvolume mounted at / itself, a transactional root:
                # through another mount (/.snapshots) if one reaches it, as
                # btrfs filesystem du of / would walk the other file systems.)
                if [ -z "$c" ]; then root=/
                elif [ ${#r} -gt $bl ]; then bl=${#r}; best=$c; fi ;;
            esac
        done <<EOF
$M
EOF
        [ -n "$best" ] || best=$root
        if [ -n "$best" ] && [ -d "$best" ]; then
            ro=$(btrfs property get -ts "$best" ro 2>/dev/null | sed "s/^ro=//")
            # (bootx: the exclusive bytes of its initramfs images, which the
            # boot stage rebuilds in the origin, so that the copies in the
            # snapshot share nothing with it any more.)
            bx=$(btrfs filesystem du -s --raw "$best"/boot/initrd.img-* "$best"/boot/initramfs-* "$best"/boot/initrd-* 2>/dev/null | awk "NR > 1 && \$2 ~ /^[0-9]+\$/ {s += \$2} END {print s + 0}")
            echo "SNAP $p ro=${ro:-?} $(btrfs filesystem du -s --raw "$best" 2>/dev/null | awk "NR == 2 {print \"total=\" \$1, \"excl=\" \$2, \"shared=\" \$3}") bootx=$bx"
        else
            echo "SNAP $p unmounted"
        fi
    done
done
echo end'
# t2-only: top-row
# HT_TOP_ROW: every subvolume, those that no mount shows too, by a mount of the top level
# while SNAPS runs; then the whole btrfs (ALL) and /boot (BOOT).  judge.py snaps reads it.
[[ -z ${HT_TOP_ROW:-} ]] || SNAPS='top=$(mktemp -d) && mount -t btrfs -o noatime,subvolid=5 "$(findmnt -no SOURCE / | sed "s/\[.*//")" "$top" || exit 1
btrfs() {
    if [ "$1 $2 $3" = "subvolume list -r" ]; then command btrfs subvolume list "$4"
    else command btrfs "$@"; fi
}
'"${SNAPS%echo end}"'whole() { echo "$1 $(btrfs filesystem du -s --raw "$2" 2>/dev/null | awk "NR == 2 {print \"total=\" \$1, \"excl=\" \$2, \"shared=\" \$3}")"; }
whole ALL "$top"; whole BOOT "$top$(findmnt -no FSROOT /)/boot"
umount "$top" && rmdir "$top" && echo end'
# (A name's white space at its ends is the name's.)
[[ -z ${HT_TOP_ROW:-} ]] || SNAPS=${SNAPS/while read -r p; do/while IFS= read -r p; do}
# t2-only-end
# Tiny Hat (docs/design/tinyhat.md, "Tests": HoltTest1 1Obscure, TH6;
# tinyhat64): / is an overlay of TINYHAT's squashfs and THDATA's upper, so
# the restore's proof is what the system shows, not what a root holds.
# TINYHAT_PROBE's "TH key=value" lines (read-only) are recorded on the source
# (logs/source-tinyhat.txt) and on each restored boot and held to the
# source's (tinyhat_compare): the marks, the whiteout, the opaque directory,
# the package, the home file, THDATA's one root and one THDATA, the machine
# ID and dropbear's host key (made once, at the build's first boot).  Then
# tinyhat_verify: the MBR code and the gap as the source's (cell b), the
# restored disk booted on an overlay of its own (twice for `bigger`, cell c:
# Tiny Hat grows THDATA at its first boot and the filesystem at the next),
# judged block by block (p2: only its superblock and log; sectors 0-2047:
# nothing, but `bigger`'s partition entry) and file by file (judge.py fs
# --tinyhat-booted: the settled churn of a boot), and the plain run's
# restored disk booted by SeaBIOS too (cell b).
tinyhat=0; case $G in tinyhat*) tinyhat=1 ;; esac
TINYHAT_PROBE='kv() { printf "TH %s=%s\n" "$1" "$2"; }
kv firmware "$([ -d /sys/firmware/efi ] && echo uefi || echo bios)"
kv machine "$(uname -m)"
kv kernel "$(uname -r)"
kv version_id "$(. /etc/os-release; echo "$VERSION_ID")"
kv persistroot "$(cat /run/tinyhat/persistroot 2>/dev/null)"
kv roots "$(cd /persist 2>/dev/null && echo $(ls -d root-* 2>/dev/null))"
kv thdata "$(blkid -o device -t LABEL=THDATA 2>/dev/null | sort | tr "\n" " ")"
kv tinyhat "$(blkid -o device -t LABEL=TINYHAT 2>/dev/null | sort | tr "\n" " ")"
kv mark "$(cat /etc/bko-mark 2>/dev/null)"
kv home_mark "$(cat /home/tinyhat/bko-home 2>/dev/null)"
kv home_mark_owner "$(stat -c %U:%G:%a /home/tinyhat/bko-home 2>/dev/null)"
kv whiteout_gone "$([ -e /usr/share/licenses/dropbear/LICENSE ] && echo no || echo yes)"
kv opaque_dir "$(echo $(ls -A /usr/share/licenses/zlib 2>/dev/null))"
kv package "$(pacman -Q tree 2>/dev/null)"
kv packages "$(pacman -Q 2>/dev/null | md5sum | cut -c1-32)"
kv machine_id "$(cat /etc/machine-id 2>/dev/null)"
kv dropbear_keys "$(cat /etc/dropbear/*_host_key 2>/dev/null | md5sum | cut -c1-32) $(ls /etc/dropbear 2>/dev/null | tr "\n" " ")"
kv persist_service "$(systemctl is-active tinyhat-persist.service 2>/dev/null)"
kv thdata_part_bytes "$(( $(cat /sys/class/block/vda3/size 2>/dev/null || echo 0) * 512 ))"
kv thdata_fs_bytes "$(xfs_info /persist 2>/dev/null | sed -n "s/^data *= *bsize=\([0-9]*\) *blocks=\([0-9]*\),.*/\1 \2/p" | { read -r b n && echo $((b * n)); })"
kv disk_bytes "$(( $(cat /sys/class/block/vda/size 2>/dev/null || echo 0) * 512 ))"
kv grow_pending "$([ -e /persist/.tinyhat-grow ] && echo yes || echo no)"
kv load_log "$(ls /var/lib/tinyhat/bko-holt/ 2>/dev/null | tr "\n" " ")"
kv grubenv "$(tr -d "#" < "$(findmnt -rno TARGET -S /dev/vda1 | head -1)/tinyhat/grubenv" 2>/dev/null | tr -s "\n" " ")"'
# The fields held to the source's on every restored boot.
TINYHAT_SAME="kernel version_id persistroot roots thdata tinyhat mark home_mark home_mark_owner whiteout_gone opaque_dir package packages machine_id dropbear_keys persist_service"
tinyhat_record() {  # WHO KEY
    ((tinyhat)) || return 0
    sshk "$2" "$TINYHAT_PROBE" > "$R/logs/$1-tinyhat.txt" 2>&1
}
th_val() { sed -n "s/^TH $2=//p" "$1" | head -1; }   # FILE KEY
tinyhat_compare() {  # WHO FIRMWARE: logs/WHO-tinyhat.txt against the source's
    ((tinyhat)) || return 0
    local s=$R/logs/source-tinyhat.txt f=$R/logs/$1-tinyhat.txt k bad_=() got
    for k in $TINYHAT_SAME; do
        [[ $(th_val "$f" "$k") == "$(th_val "$s" "$k")" ]] || bad_+=("$k: \"$(th_val "$f" "$k")\", source \"$(th_val "$s" "$k")\"")
    done
    [[ $(th_val "$f" firmware) == "$2" ]] || bad_+=("firmware $(th_val "$f" firmware), want $2")
    [[ $(th_val "$s" roots) == root-* && $(th_val "$s" roots) != *" "* ]] || bad_+=("the source's THDATA holds \"$(th_val "$s" roots)\", not one root-<time>")
    [[ -n $(th_val "$s" mark) && $(th_val "$s" whiteout_gone) == yes && -n $(th_val "$s" opaque_dir) && -n $(th_val "$s" package) && -n $(th_val "$s" home_mark) ]] ||
        bad_+=("the source lacks a test mark (logs/source-tinyhat.txt)")
    [[ $(th_val "$f" load_log) == *load.log* ]] || bad_+=("no load.log in /var/lib/tinyhat/bko-holt (THDATA's state/bko-holt)")
    if ((${#bad_[@]})); then
        bad "Tiny Hat, $1 ($2): $(printf '%s; ' "${bad_[@]}")(logs/$1-tinyhat.txt)"
    else
        got="mark, whiteout, opaque $(th_val "$f" opaque_dir), $(th_val "$f" package), home file, $(th_val "$f" roots) alone, THDATA $(th_val "$f" thdata), machine ID and dropbear's host key as the source's"
        ok "Tiny Hat, $1 ($2): $got"
    fi
}
# Tiny Hat's 32-bit image (tinyhat32; docs/design/tinyhat.md, "The i686,
# aarch64 and rpi4 images", TH9): bko-holt is a 64-bit program its kernel
# can't run, so th_offline (the source's uname -m, logs/source-tinyhat.txt,
# not x86_64) has both dumps made by `bko-holt dump --disk` in the rescuer,
# the disk attached as vdb on a throwaway overlay (tinyhat_offline_dump), never
# in the guest; the dump names that disk vdb, so load maps vdb (DOFF: the
# dump's disks start one letter on).  Its kernel has no EFI: it boots by
# SeaBIOS only (vm-run-options without --uefi), so cell b is its every boot.
# The Debian 13 rescuer has no unsquashfs (squashfs-tools), which dump reads
# the squashfs's os-release with: THDEBS's squashfs-tools deb (Debian 13's
# own, 4.6.1-1; its libraries are in the rescuer) is installed in that
# throwaway rescuer when it lacks it.
THDEBS=$BIN/tinyhat
th_offline() {
    local m
    ((tinyhat)) && m=$(th_val "$R/logs/source-tinyhat.txt" machine 2>/dev/null) && [[ -n $m && $m != x86_64 ]]
}
tinyhat_offline_dump() {  # IMAGE OUT NAME
    local o=$R/tmp/rescuer-dump-$3.qcow2 ov=$R/tmp/disk-dump-$3.qcow2 rc
    mkdir -p "$R/tmp"; rm -f "$o" "$ov"; rm -rf "$S/th-debs"
    mkdir -p "$S/th-debs" && cp "$THDEBS"/squashfs-tools_*.deb "$S/th-debs/" && chmod -R a+rX "$S" ||
        { echo "no $THDEBS/squashfs-tools_*.deb (Debian 13's squashfs-tools, for the rescuer)" > "$R/logs/dump-$3.err"; return 1; }
    qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$o" && qemu-img create -q -f qcow2 -b "$(realpath "$1")" -F qcow2 "$ov" ||
        { echo "the throwaway overlays" > "$R/logs/dump-$3.err"; return 1; }
    vm_up "$o" "$R/logs/dump-$3-serial.log" "${rfw[@]}" --memory 3072 --disk "$ov" -- \
        -virtfs "local,path=$S,mount_tag=bkoshare,security_model=none,readonly=on"
    if ! vm_wait "$rkey"; then echo "the rescuer didn't answer SSH (logs/dump-$3-serial.log)" > "$R/logs/dump-$3.err"; vm_down "$rkey"; rm -f "$o" "$ov"; return 1; fi
    sshk "$rkey" 'mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share || exit 1
command -v unsquashfs >/dev/null && { echo "setup: unsquashfs there"; exit 0; }
echo "setup: installing" /mnt/share/th-debs/*.deb; dpkg -i /mnt/share/th-debs/*.deb >/dev/null && unsquashfs -version | head -n 1' > "$R/logs/dump-$3-setup.log" 2>&1 ||
        { echo "rescuer setup (share, squashfs-tools): $(tail -n 1 "$R/logs/dump-$3-setup.log")" > "$R/logs/dump-$3.err"; vm_down "$rkey"; rm -f "$o" "$ov"; return 1; }
    sshk "$rkey" "$RHOLT dump --disk /dev/vdb" > "$2" 2> "$R/logs/dump-$3.err"; rc=$?
    vm_down "$rkey"
    # What the dump wrote to the disk: nothing (its overlay holds no data).
    if [[ -n $(ht_qemus "$R") ]]; then
        echo "the rescuer didn't power off" >> "$R/logs/dump-$3.err"; rc=1
    elif qemu-img map --output=json "$ov" > "$R/tmp/dump-$3-map.json" && python3 -I -c 'import json, sys; sys.exit(1 if any(e.get("depth") == 0 and e.get("data") for e in json.load(open(sys.argv[1]))) else 0)' "$R/tmp/dump-$3-map.json"; then
        :
    else
        echo "the dump wrote to the disk it read (its throwaway overlay has data: logs/dump-$3-map.json)" >> "$R/logs/dump-$3.err"
        cp "$R/tmp/dump-$3-map.json" "$R/logs/"; rc=1
    fi
    rm -f "$o" "$ov" "$R/tmp/dump-$3-map.json"; rm -rf "$S/th-debs"
    return $rc
}
# ESP_OPTS: the options the source's live dump read the ESP through (udev's
# automount at /media/vda1: uid, gid, fmask, dmask), with tz=UTC, for every
# vm-mount of a Tiny Hat disk here (VM_MOUNT_TINYHAT_ESP_OPTS): the backup
# then records the owners load's restore sets on a vfat it mounts the same
# way (a chown to root fails there), and FAT's local times read alike.
tinyhat_env() {
    ((tinyhat)) || return 0
    local o
    o=$(python3 -I - "$R/dumps/src.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
st = d["storage"]
src = next((b for b in st.get("backup_sources") or [] if b.get("path") == "/run/tinyhat/esp"), {})
m = next((m for m in st.get("mounts") or [] if src.get("from") and m.get("target") == src["from"]), None)
keep = [o for o in ((m or {}).get("options", "") + "," + (m or {}).get("super_options", "")).split(",")
        if o.split("=")[0] in ("uid", "gid", "fmask", "dmask", "umask")]
print(",".join(list(dict.fromkeys(keep)) + ["tz=UTC"]))
PY
) || { bad "Tiny Hat: the ESP's options from the source's dump (dumps/src.json)"; return 1; }
    export VM_MOUNT_TINYHAT_ESP_OPTS=$o
    say "note: Tiny Hat: the ESP mounted here with -o $o (the source dump's, and tz=UTC)"
}
# tinyhat_blocks MODE BASE OTHER: two disks read off their images (qemu-img
# dd).  MODE restore (BASE the source's, OTHER the restored disk): the MBR's
# boot code (bytes 0-439), its disk and boot signatures and the gap after it
# (sectors 1-2047, GRUB's core image) byte for byte; the table's entries are
# load's (sfdisk writes its own CHS bytes) and the dumps judge them.  MODE
# boot (BASE the restored disk, OTHER an overlay of it a boot wrote to): the
# same, the four table entries too, and every 4 KiB block of p2 (TINYHAT,
# mounted read-only by the initramfs) but its primary superblock and its log
# (docs/design/tinyhat.md, "What TH1 found": they change at every boot).
# `bigger` (cell c): p3's entry may change its CHS end and its sector count
# (Tiny Hat's grow), nothing else.
tinyhat_blocks() {
    python3 -I - "$R/dumps/src.json" "$1" "$2" "$3" "$R/tmp" "$VARIANT" <<'PY'
import json, os, struct, subprocess, sys
src, mode, base, other, tmp, variant = sys.argv[1:7]
d = json.load(open(src))
def dd(img, out, start, size):
    # (qemu-img dd's count ends the copy at that block of the input: it
    # counts the skipped blocks too, QEMU 11.1's as before it.)
    bs = 1 << 20 if start % (1 << 20) == 0 and size % (1 << 20) == 0 else 512
    subprocess.run(["qemu-img", "dd", "-f", "qcow2", "-O", "raw", f"bs={bs}", f"skip={start // bs}", f"count={(start + size) // bs}",
                    f"if={img}", f"of={out}"], check=True, stdout=subprocess.DEVNULL)
    with open(out, "rb") as f:
        b = f.read()
    os.unlink(out)
    if len(b) != size:
        sys.exit(f"HARNESS: qemu-img dd read {len(b)} bytes of {img} at {start}, not {size}")
    return b
os.makedirs(tmp, exist_ok=True)
bad, said = [], []
a, b = dd(base, f"{tmp}/th-a", 0, 1 << 20), dd(other, f"{tmp}/th-b", 0, 1 << 20)
if a[:440] != b[:440]:
    bad.append("the MBR's boot code (bytes 0-439)")
if a[440:446] != b[440:446] or a[510:512] != b[510:512]:
    bad.append("the MBR's disk signature (bytes 440-445) or boot signature")
if mode == "boot":
    for i in range(4):
        ea, eb = a[446 + 16 * i:462 + 16 * i], b[446 + 16 * i:462 + 16 * i]
        if ea == eb:
            continue
        if variant == "bigger" and i == 2 and ea[:5] == eb[:5] and ea[8:12] == eb[8:12]:
            said.append(f"p3's entry {struct.unpack('<I', ea[12:16])[0]} -> {struct.unpack('<I', eb[12:16])[0]} sectors (Tiny Hat's grow)")
        else:
            bad.append(f"the table's entry {i + 1}")
gap = [s for s in range(1, 2048) if a[512 * s:512 * s + 512] != b[512 * s:512 * s + 512]]
if gap:
    bad.append(f"{len(gap)} sectors of the gap (first {gap[0]})")
print(f"sectors 0-2047: MBR code {'same' if a[:440] == b[:440] else 'CHANGED'}, gap {'same' if not gap else 'CHANGED'}"
      f"{', table entries ' + ('same' if a[446:510] == b[446:510] else 'differ') if mode == 'boot' else ''}{'; ' + '; '.join(said) if said else ''}")
if mode == "boot":
    # (Tiny Hat's alone: restore's checks are any MBR disk's, EasyOS's too.)
    p2 = next(p for p in d["boot"]["tinyhat"]["partitions"] if p["role"] == "boot")
    x, y = dd(base, f"{tmp}/th-c", p2["start_bytes"], p2["size_bytes"]), dd(other, f"{tmp}/th-d", p2["start_bytes"], p2["size_bytes"])
    logstart, = struct.unpack(">Q", x[48:56]); logblocks, = struct.unpack(">I", x[96:100])
    agblocks, = struct.unpack(">I", x[84:88]); agblklog = x[124]
    ls = (logstart >> agblklog) * agblocks + (logstart & ((1 << agblklog) - 1))
    changed = [i for i in range(len(x) // 4096) if x[4096 * i:4096 * i + 4096] != y[4096 * i:4096 * i + 4096]]
    out = [i for i in changed if i != 0 and not ls <= i < ls + logblocks]
    print(f"p2: {len(changed)} of {len(x) // 4096} blocks changed, {sum(1 for i in changed if i == 0)} the superblock, "
          f"{sum(1 for i in changed if ls <= i < ls + logblocks)} in the log [{ls},{ls + logblocks - 1}], {len(out)} elsewhere{': ' + str(out[:10]) if out else ''}")
    if out:
        bad.append(f"p2: {len(out)} blocks outside the superblock and the log ({out[:5]})")
for m in bad:
    print("DIFF " + m)
sys.exit(1 if bad else 0)
PY
}
tinyhat_verify() {
    ((tinyhat)) || return 0
    local ov=$R/dst-booted.qcow2 n_=1 i rc
    # MBR code and gap: the restored disk's as the source's, before any boot.
    if tinyhat_blocks restore "${src[0]}" "${dst[0]}" > "$R/logs/tinyhat-mbr-gap.txt" 2>&1; then
        ok "Tiny Hat: the restored MBR's boot code and the gap (sectors 1-2047) byte for byte the source's ($(head -1 "$R/logs/tinyhat-mbr-gap.txt"))"
    else
        bad "Tiny Hat: MBR code or gap: $(grep '^DIFF' "$R/logs/tinyhat-mbr-gap.txt" | head -3 | tr '\n' ' ')(logs/tinyhat-mbr-gap.txt)"
    fi
    # The restored disk's boots, kept on an overlay of 4 KiB clusters.
    rm -f "$ov"; (cd "$R" && qemu-img create -q -f qcow2 -o cluster_size=4096 -b dst-0.qcow2 -F qcow2 dst-booted.qcow2) || { bad "Tiny Hat: an overlay of dst-0.qcow2"; return; }
    [[ $VARIANT == bigger ]] && n_=2
    for ((i = 1; i <= n_; i++)); do
        vm_up "$ov" "$R/logs/restored-booted-$i-serial.log" "${fw[@]}"
        if ! vm_wait "$gkey"; then bad "Tiny Hat: the restored disk's boot $i on its overlay (no SSH; logs/restored-booted-$i-serial.log)"; vm_down "$gkey"; return; fi
        bootstate "$gkey" > "$R/logs/restored-booted-$i-bootstate.txt"
        tinyhat_record "restored-booted-$i" "$gkey"
        vm_down "$gkey"
        [[ -z $(ht_qemus "$R") ]] || { bad "Tiny Hat: boot $i on the overlay didn't power off"; return; }
        tinyhat_compare "restored-booted-$i" "$( ((uefi)) && echo uefi || echo bios)"
    done
    if [[ $VARIANT == bigger ]]; then
        local f1=$R/logs/restored-booted-1-tinyhat.txt f2=$R/logs/restored-booted-2-tinyhat.txt s=$R/logs/source-tinyhat.txt
        local disk part1 part2 fs1 fs2 start
        disk=$(th_val "$f2" disk_bytes) part1=$(th_val "$f1" thdata_part_bytes) part2=$(th_val "$f2" thdata_part_bytes) fs1=$(th_val "$f1" thdata_fs_bytes) fs2=$(th_val "$f2" thdata_fs_bytes)
        start=$(python3 -I -c 'import json, sys; print(next(p["start_bytes"] for p in json.load(open(sys.argv[1]))["boot"]["tinyhat"]["partitions"] if p["role"] == "data"))' "$R/dumps/src.json")
        # (Tiny Hat grows the partition and, remounting it, the XFS in one
        # boot; a grow left pending is done at the next mount: either way
        # both are grown by the second boot, the partition by the first.)
        if [[ $part1 == "$part2" && $((start + part1)) -le $disk && $((disk - start - part1)) -lt $((64 << 20)) && $part1 -ge $(( $(th_val "$s" thdata_part_bytes) + DELTA - (1 << 20) )) && $fs2 -gt $(th_val "$s" thdata_fs_bytes) && $((part2 - fs2)) -lt $((64 << 20)) && $(th_val "$f2" grow_pending) == no ]]; then
            ok "Tiny Hat grew THDATA at the first boot: p3 $(th_val "$s" thdata_part_bytes) -> $part1 bytes (disk $disk), its XFS $(th_val "$s" thdata_fs_bytes) -> $fs1 at boot 1, $fs2 at boot 2 (grow pending after boot 1: $(th_val "$f1" grow_pending))"
        else
            bad "Tiny Hat's grow: source p3 $(th_val "$s" thdata_part_bytes); boot 1 p3 $part1, XFS $fs1; boot 2 p3 $part2, XFS $fs2; disk $disk"
        fi
    fi
    if tinyhat_blocks boot "$R/dst-0.qcow2" "$ov" > "$R/logs/tinyhat-booted-blocks.txt" 2>&1; then
        ok "Tiny Hat: the boot$( ((n_ > 1)) && echo s) wrote nothing of sectors 0-2047$([[ $VARIANT == bigger ]] && echo " but p3's table entry") and of p2 but its superblock and log ($(grep '^p2:' "$R/logs/tinyhat-booted-blocks.txt"))"
    else
        bad "Tiny Hat: what the boot wrote: $(grep '^DIFF' "$R/logs/tinyhat-booted-blocks.txt" | head -3 | tr '\n' ' ')(logs/tinyhat-booted-blocks.txt)"
    fi
    if (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "$ov" "$DST_MP") > "$R/logs/booted-mount.log" 2>&1; then
        HT_MOUNTED=$DST_MP
        python3 "$T/compare/fsmeta.py" record "$DST_MP" "$(ht_meta_new booted)" > "$R/logs/fsmeta-booted.log" 2>&1
        (trap '' TERM INT HUP; exec "$T/vm-umount" "$DST_MP") >> "$R/logs/booted-mount.log" 2>&1; HT_MOUNTED=
        local grow=(); [[ $VARIANT == bigger ]] && grow=(--tinyhat-grow)
        if python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$(ht_meta src)" "$(ht_meta booted)" --tinyhat-booted "${grow[@]}" --tinyhat-dump "$R/dumps/src.json" > "$R/logs/fsjudge-booted.txt" 2>&1; then
            ok "Tiny Hat after the boot$( ((n_ > 1)) && echo s): p1, p2 and THDATA as the source's but a boot's settled churn ($(tail -1 "$R/logs/fsjudge-booted.txt"); logs/fsjudge-booted.txt)"
        else
            bad "Tiny Hat after the boot: $(grep '^DIFF' "$R/logs/fsjudge-booted.txt" | head -5 | tr '\n' ' ')(logs/fsjudge-booted.txt)"
        fi
    else
        bad "Tiny Hat: mount the booted overlay (logs/booted-mount.log)"
    fi
    # The 32-bit image's restored disk dumped as the source's was: offline,
    # in the rescuer, after a boot and its poweroff (which leaves THDATA's
    # log dirty, as the source's: the dump's backup hint follows the log).
    if th_offline; then
        if tinyhat_offline_dump "$ov" "$R/dumps/dst.json" restored; then
            ok "dump of the restored disk offline, after its boot: bko-holt dump --disk in the rescuer"
        else
            bad "dump of the restored disk offline, in the rescuer: $(tail -n 1 "$R/logs/dump-restored.err")"
        fi
    fi
    rm -f "$ov"
    # Cell b: the same restored disk by SeaBIOS (writes thrown away).  (A
    # source that boots by SeaBIOS alone, the 32-bit image, had every boot
    # above by SeaBIOS: that is its cell b.)
    if [[ -z $VARIANT ]] && ((uefi)); then
        local bfw=() o; for o in "${fw[@]}"; do [[ $o == --uefi || $o == --no-secure-boot ]] || bfw+=("$o"); done
        vm_up "${dst[0]}" "$R/logs/restored-bios-serial.log" --snapshot "${bfw[@]}"
        if vm_wait "$gkey"; then
            bootstate "$gkey" > "$R/logs/restored-bios-bootstate.txt"
            tinyhat_record restored-bios "$gkey"
            vm_down "$gkey"
            tinyhat_compare restored-bios bios
        else
            bad "Tiny Hat: the restored disk boots by SeaBIOS (no SSH; logs/restored-bios-serial.log)"; vm_down "$gkey"
        fi
    fi
}
# EasyOS (docs/design/easyos.md; HoltTest1 1Obscure: easyos, made from the
# QEMU rehearsal's install on its NVMe disk, SBUS nvme): / is an overlay of
# the sfs and the working directory's .session/session1 on an ext4 at
# /mnt/<its name>, the FAT with Limine mounted by nothing.  EASYOS_PROBE's
# "EO key=value" lines (read-only) are recorded on the source and the
# restored boot (logs/WHO-easyos.txt) and held to what easyos-bootstrap.sh
# and the dump want (easyos_check): EasyOS 7.5.3, the session written to the
# disk (.zramtl.flg 0, EOS_TOP_LEVEL_ZRAM 0, the overlay's upper
# .session/session1 on the ext4 wkg_uuid= names, no zram mount, no
# lockdown), sshd running, nothing asked (one keymap.* file, .qlang, root's
# shadow "*", no menu choice left: no .rollback.flg, .fsckme.flg only
# rc.sysinit's own, no root/bootcnt.txt), no fscrypt policy; the restored
# boot's EASYOS_SAME values the source's (the marker /root/bko-persist and
# prep/easyos-overlay.sh's whiteout and opaque directory among them) and
# load's log in /mnt/<dev>/bko-holt (easyos_compare).  Each boot's power-on
# to SSH (easyos_boot) must be under EASYOS_BOOT_LIMIT: every timed prompt
# of the initrd waits 240 or 300 s, an untimed one for ever.
easyos=0; case $G in easyos*) easyos=1 ;; esac
EASYOS_BOOT_LIMIT=240
EASYOS_PROBE='kv() { printf "EO %s=%s\n" "$1" "$2"; }
kv distro "$(. /etc/DISTRO_SPECS 2>/dev/null; echo "$DISTRO_NAME_NORMAL $DISTRO_VERSION")"
kv kernel "$(uname -r)"
. /etc/rc.d/PUPSTATE 2>/dev/null
d=${WKG_DEV#/dev/} w=/mnt/${WKG_DEV#/dev/}/${WKG_DIR%/}
kv wkg_dev "$d"
kv wkg_uuid "$WKG_UUID"
kv wkg_dir "${WKG_DIR%/}"
kv cmdline_uuid "$(tr " " "\n" < /proc/cmdline | sed -n "s/^wkg_uuid=//p")"
kv eosmode_zram "$(( ${EOSMODE:-0} & 2 ))"
kv top_level_zram "$EOS_TOP_LEVEL_ZRAM"
kv boot_lock "$BOOT_LOCK"
kv upper "$(awk "\$2 == \"/\" && \$3 == \"overlay\"" /proc/mounts | tail -n 1 | tr "," "\n" | sed -n "s/^upperdir=//p")"
kv want_upper "$w/.session/session1"
kv wkg_mounted "$(awk -v d="/dev/$d" "\$1 == d { print \$2 }" /proc/mounts | head -n 1)"
kv zramtl "$(cat "$w/.zramtl.flg" 2>/dev/null)"
kv zram_mounts "$(grep -c "^/dev/zram" /proc/mounts)"
kv sshd "$(pidof sshd >/dev/null && echo running || echo down)"
kv hostname "$(cat /etc/hostname 2>/dev/null)"
kv mark "$(cat /root/bko-persist 2>/dev/null)"
kv keymaps "$(cd "$w/sfs/settings/initrd" 2>/dev/null && ls -1 keymap.* 2>/dev/null | tr "\n" " ")"
kv qlang "$(cat "$w/.qlang" 2>/dev/null)"
kv shadow_root "$(sed -n "s/^root:\([^:]*\):.*/\1/p" /etc/shadow 2>/dev/null)"
f=""; [ -e "$w/.rollback.flg" ] && f="$f .rollback.flg"; [ -e "$w/.fsckme.flg" ] && [ "$(cat "$w/.fsckme.flg")" != "$d,ext4," ] && f="$f .fsckme.flg:$(cat "$w/.fsckme.flg")"; [ -e "$w/.session/session1/root/bootcnt.txt" ] && f="$f root/bootcnt.txt"
kv menu_left "${f# }"
f=""; for x in containers releases files sfs .session .session/session1 data; do [ -e "$w/$x" ] && lsattr -d "$w/$x" 2>/dev/null | awk "{ print \$1 }" | grep -q E && f="$f $x"; done
kv fscrypt "${f# }"
m=/root/bko-overlay-marks
kv whiteout "$(p=$(sed -n "s/^whiteout //p" $m 2>/dev/null); [ -n "$p" ] && { [ -e "$p" ] && echo "$p there" || echo "$p gone"; })"
kv whiteout_upper "$(p=$(sed -n "s/^whiteout //p" $m 2>/dev/null); [ -n "$p" ] && stat -c %F:%t:%T "$w/.session/session1$p" 2>/dev/null)"
kv opaque "$(p=$(sed -n "s/^opaque //p" $m 2>/dev/null); [ -n "$p" ] && echo "$p: $(ls -A "$p" 2>/dev/null | tr "\n" " ")")"
kv opaque_xattr "$(p=$(sed -n "s/^opaque //p" $m 2>/dev/null); [ -n "$p" ] && python3 -c "import os, sys; print(os.getxattr(sys.argv[1], \"trusted.overlay.opaque\").decode())" "$w/.session/session1$p" 2>&1)"
kv load_log "$(ls /mnt/*/bko-holt/ 2>/dev/null | tr "\n" " ")"'
EASYOS_SAME="distro kernel wkg_dev wkg_uuid wkg_dir upper zramtl hostname mark keymaps qlang shadow_root whiteout whiteout_upper opaque opaque_xattr"
eo_val() { sed -n "s/^EO $2=//p" "$1" | head -1; }   # FILE KEY
easyos_record() {  # WHO KEY
    ((easyos)) || return 0
    sshk "$2" "$EASYOS_PROBE" > "$R/logs/$1-easyos.txt" 2>&1
}
# easyos_check WHO: logs/WHO-easyos.txt is EasyOS as the bootstrap makes it
# and the dump wants it.  Prints the reasons it isn't, one per line.
easyos_check() {
    local f=$R/logs/$1-easyos.txt u
    [[ $(eo_val "$f" distro) == "EasyOS 7.5.3" ]] || echo "DISTRO_SPECS says \"$(eo_val "$f" distro)\", not EasyOS 7.5.3"
    u=$(eo_val "$f" upper)
    [[ -n $u && $u == "$(eo_val "$f" want_upper)" && $u == */.session/session1 ]] || echo "the overlay's upper at / is \"$u\", not $(eo_val "$f" want_upper)"
    [[ -n $(eo_val "$f" wkg_uuid) && $(eo_val "$f" wkg_uuid) == "$(eo_val "$f" cmdline_uuid)" ]] || echo "PUPSTATE's WKG_UUID \"$(eo_val "$f" wkg_uuid)\" isn't the cmdline's wkg_uuid= \"$(eo_val "$f" cmdline_uuid)\""
    [[ $(eo_val "$f" wkg_mounted) == /mnt/"$(eo_val "$f" wkg_dev)" ]] || echo "the working partition is mounted at \"$(eo_val "$f" wkg_mounted)\", not /mnt/$(eo_val "$f" wkg_dev)"
    [[ $(eo_val "$f" zramtl) == 0 && $(eo_val "$f" top_level_zram) == 0 && $(eo_val "$f" eosmode_zram) == 0 && $(eo_val "$f" zram_mounts) == 0 ]] ||
        echo "the session isn't written to the disk: .zramtl.flg \"$(eo_val "$f" zramtl)\", EOS_TOP_LEVEL_ZRAM \"$(eo_val "$f" top_level_zram)\", EOSMODE's zram bit $(eo_val "$f" eosmode_zram), $(eo_val "$f" zram_mounts) zram mounts"
    [[ -z $(eo_val "$f" boot_lock) || $(eo_val "$f" boot_lock) == 0 ]] || echo "lockdown (BOOT_LOCK $(eo_val "$f" boot_lock))"
    [[ $(eo_val "$f" sshd) == running ]] || echo "sshd isn't running"
    [[ $(eo_val "$f" keymaps) =~ ^keymap\.[^\ ]+\ $ ]] || echo "keymap files: \"$(eo_val "$f" keymaps)\", not one (the initrd asked for a keyboard)"
    [[ $(eo_val "$f" shadow_root) == '*' ]] || echo "root's shadow password is \"$(eo_val "$f" shadow_root)\", not * (the initrd asked for one)"
    [[ -n $(eo_val "$f" qlang) ]] || echo "no .qlang (the initrd asks for a language)"
    [[ -z $(eo_val "$f" menu_left) ]] || echo "a menu choice left pending: $(eo_val "$f" menu_left)"
    [[ -z $(eo_val "$f" fscrypt) ]] || echo "an fscrypt policy on $(eo_val "$f" fscrypt)"
    [[ -n $(eo_val "$f" mark) ]] || echo "no marker /root/bko-persist"
}
easyos_boot() {  # WHO SECONDS: power-on to SSH under EASYOS_BOOT_LIMIT
    ((easyos)) || return 0
    if (($2 < EASYOS_BOOT_LIMIT)); then
        ok "EasyOS, $1: SSH $2 s after power-on (under ${EASYOS_BOOT_LIMIT} s: no prompt of the initrd waited)"
    else
        bad "EasyOS, $1: SSH only $2 s after power-on, not under ${EASYOS_BOOT_LIMIT} s: a prompt of the initrd waited (its screen: no serial console)"
    fi
}
easyos_source() {  # the source's record, held to easyos_check
    ((easyos)) || return 0
    local why
    easyos_record source "$gkey"
    why=$(easyos_check source)
    if [[ -z $why ]]; then
        ok "EasyOS, source: $(eo_val "$R/logs/source-easyos.txt" distro), upper $(eo_val "$R/logs/source-easyos.txt" upper), .zramtl.flg 0, sshd, nothing asked, marker \"$(eo_val "$R/logs/source-easyos.txt" mark)\""
    else
        bad "EasyOS, source: $(tr '\n' ';' <<<"$why" | sed 's/;$//; s/;/; /g') (logs/source-easyos.txt)"
    fi
    [[ -n $(eo_val "$R/logs/source-easyos.txt" whiteout) ]] || say "note: harness: EasyOS: no overlay marks (prep/easyos-overlay.sh didn't run): the whiteout and opaque directory aren't checked"
}
easyos_compare() {  # WHO: logs/WHO-easyos.txt against the source's and easyos_check
    ((easyos)) || return 0
    local s=$R/logs/source-easyos.txt f=$R/logs/$1-easyos.txt k bad_=() why
    while IFS= read -r why; do [[ -z $why ]] || bad_+=("$why"); done < <(easyos_check "$1")
    for k in $EASYOS_SAME; do
        [[ $(eo_val "$f" "$k") == "$(eo_val "$s" "$k")" ]] || bad_+=("$k \"$(eo_val "$f" "$k")\", the source's \"$(eo_val "$s" "$k")\"")
    done
    [[ $(eo_val "$f" load_log) == *bko-holt* || $(eo_val "$f" load_log) == *load.log* ]] || bad_+=("no load.log in /mnt/<dev>/bko-holt")
    if ((${#bad_[@]})); then
        bad "EasyOS, $1: $(printf '%s; ' "${bad_[@]}")(logs/$1-easyos.txt)"
    else
        ok "EasyOS, $1: as the source ($EASYOS_SAME), the session on the disk, nothing asked, load's log in /mnt/$(eo_val "$f" wkg_dev)/bko-holt"
    fi
}
# easyos_env: vm-mount's tree for this guest is the dump's: the working
# partition at /mnt/<the name the dump's backup source has> (the running
# EasyOS's, nvme0n1p2), and the FAT with tz=UTC, so its local times read the
# same on the host whatever its sys_tz (the backup reads, load writes and the
# restored record reads them alike).
easyos_env() {
    ((easyos)) || return 0
    local n
    n=$(python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1]))
b = [x["path"] for x in d["storage"].get("backup_sources") or [] if x.get("path", "").startswith("/mnt/")]
assert len(b) == 1, b
print(b[0][len("/mnt/"):])' "$R/dumps/src.json" 2>/dev/null)
    if [[ ! $n =~ ^[A-Za-z0-9_-]+$ ]]; then
        bad "EasyOS: the working partition's place /mnt/NAME from the source's dump's backup sources (dumps/src.json)"; return 1
    fi
    export VM_MOUNT_EASYOS_WKG=$n VM_MOUNT_EASYOS_ESP_OPTS=tz=UTC
    say "note: EasyOS: the working partition mounted here at /mnt/$n (the dump's), the FAT with -o tz=UTC"
}
# easyos_verify: the restored disk's sectors 0-2047 (the MBR's code: Limine's
# stage 1, its disk and boot signatures, and the gap's stage 2) byte for byte
# the source's (tinyhat_blocks restore, before any boot); and what the two
# dumps say of the disk: the kernel, initrd and sfs (size and SHA-256),
# limine.conf, BOOTX64.EFI, BOOTIA32.EFI and limine-bios.sys, the ext4's UUID (wkg_uuid=), label and
# features (encrypt among them), the FAT's id and label, the MBR's disk id,
# types, boot flag and partitions' places, all the source's.
easyos_verify() {
    ((easyos)) || return 0
    if tinyhat_blocks restore "${src[0]}" "${dst[0]}" > "$R/logs/easyos-mbr-gap.txt" 2>&1; then
        ok "EasyOS: the restored MBR's boot code (Limine's stage 1), its signatures and the gap (sectors 1-2047, Limine's stage 2) byte for byte the source's ($(head -1 "$R/logs/easyos-mbr-gap.txt"))"
    else
        bad "EasyOS: MBR code or gap: $(grep '^DIFF' "$R/logs/easyos-mbr-gap.txt" | head -3 | tr '\n' ' ')(logs/easyos-mbr-gap.txt)"
    fi
    if python3 -I - "$R/dumps/src.json" "$R/dumps/dst.json" > "$R/logs/easyos-dumps.txt" 2>&1 <<'PY'
import json, sys
a, b = (json.load(open(p)) for p in sys.argv[1:3])
def disk(d):
    e = d["boot"]["easyos"]
    k = next(x for x in d["storage"]["disks"] if x.get("name") == e["disk"])
    return e, k
bad, said = [], []
(ea, ka), (eb, kb) = disk(a), disk(b)
for f in ("kernel", "initrd", "sfs"):
    x, y = ea["wkg"].get(f) or {}, eb["wkg"].get(f) or {}
    (said if x.get("sha256") and (x.get("path"), x.get("size_bytes"), x.get("sha256")) == (y.get("path"), y.get("size_bytes"), y.get("sha256")) else bad).append(
        f"{f} {x.get('path')} {x.get('size_bytes')} bytes sha256 {str(x.get('sha256'))[:12]} -> {y.get('path')} {y.get('size_bytes')} {str(y.get('sha256'))[:12]}")
for f in ("limine_conf", "bootx64", "bootia32", "limine_bios_sys"):
    x, y = ea["esp"].get(f) or {}, eb["esp"].get(f) or {}
    (said if x.get("sha256") and x.get("sha256") == y.get("sha256") else bad).append(f"{f} sha256 {str(x.get('sha256'))[:12]} -> {str(y.get('sha256'))[:12]}")
def parts(k):
    return {p.get("number"): p for p in k.get("partitions") or []}
pa, pb = parts(ka), parts(kb)
for key in ("disk_signature", "type"):
    x, y = (ka.get("partition_table") or {}).get(key), (kb.get("partition_table") or {}).get(key)
    (said if x == y else bad).append(f"partition table {key} {x} -> {y}")
for n, p in sorted(pa.items()):
    q = pb.get(n) or {}
    for key in ("start_lba", "sectors", "type", "bootable", "flags", "uuid"):
        if p.get(key) != q.get(key):
            bad.append(f"partition {n} {key} {p.get(key)} -> {q.get(key)}")
    c, d = p.get("content") or {}, q.get("content") or {}
    keys = [k for k in ("type", "uuid", "label", "features", "compat_features", "incompat_features", "ro_compat_features", "block_size", "volume_id", "fat_bits", "cluster_size") if k in c or k in d]
    diff = [k for k in keys if c.get(k) != d.get(k)]
    (bad if diff else said).append(f"partition {n} {c.get('type')} " + ("differs in " + ", ".join(f"{k} {c.get(k)} -> {d.get(k)}" for k in diff) if diff else
        f"{', '.join(k for k in keys)} kept (uuid {c.get('uuid')}, label {c.get('label')})"))
feat = " ".join(str(v) for p in pb.values() for k, v in (p.get("content") or {}).items() if "feature" in k and (p.get("content") or {}).get("type") == "ext4")
(said if "encrypt" in feat else bad).append("the restored ext4's features " + ("have" if "encrypt" in feat else "lack") + " encrypt")
if set(pa) != set(pb):
    bad.append(f"partitions {sorted(pa)} -> {sorted(pb)}")
for m in said:
    print(m)
for m in bad:
    print("DIFF " + m)
sys.exit(1 if bad else 0)
PY
    then
        ok "EasyOS: the dumps' kernel, initrd, sfs, limine.conf and BOOTX64.EFI, the MBR and both file systems' ids, labels and features (encrypt among them) the source's ($(grep -c . "$R/logs/easyos-dumps.txt") lines: logs/easyos-dumps.txt)"
    else
        bad "EasyOS: the dumps: $(grep -E '^(DIFF|Traceback|[A-Za-z]+Error)' "$R/logs/easyos-dumps.txt" | head -4 | tr '\n' ' ')(logs/easyos-dumps.txt)"
    fi
}
# The restored read-only snapshots against the source's: each still there and
# read-only, its exclusive bytes at most twice the source's plus 64 MiB (a
# snapshot restored in full would have nearly all of its total exclusive),
# not counting its initramfs images: the boot stage rebuilds the origin's, so
# the snapshot's own copies are its alone (anduinos2's 87 MiB, run a5-1).
snaps_check() {
    record_whole "btrfs read-only snapshots" end source-snaps.txt || return 0
    grep -q '^SNAP ' "$R/logs/source-snaps.txt" || return 0
    TMO=1800 sshk "$1" "$SNAPS" > "$R/logs/restored-snaps.txt" 2>&1
    record_whole "btrfs read-only snapshots" end restored-snaps.txt || return 0
# t2-only: top-row
    [[ -z ${HT_TOP_ROW:-} ]] || { top_snaps_judge; return; }
# t2-only-end
    local out rc=0
    # HT_REFORMAT: a snapshot of a btrfs made another type isn't restored
    # (docs/design/reformat.md); one that is still there is judged as ever.
    out=$(awk -v reformat="${HT_REFORMAT:-}" 'NR == FNR { if ($1 == "SNAP") src[$2] = $0; next }
        $1 == "SNAP" { dst[$2] = $0 }
        function f(l, k,   n, i, a, kv) { n = split(l, a, " "); for (i = 3; i <= n; i++) { split(a[i], kv, "="); if (kv[1] == k) return kv[2] } return "" }
        END {
            bad = 0
            for (p in src) {
                if (src[p] ~ / unmounted$/) { print "skip " p " (no mount reaches it on the source)"; continue }
                if (!(p in dst) && reformat != "") { print "ok " p " left out (HT_REFORMAT=" reformat ")"; continue }
                if (!(p in dst)) { print "FAIL " p " missing"; bad = 1; continue }
                if (f(src[p], "ro") == "true" && f(dst[p], "ro") != "true") { print "FAIL " p " not read-only (" dst[p] ")"; bad = 1; continue }
                se = f(src[p], "excl"); de = f(dst[p], "excl")
                if (se == "" || de == "") { print "FAIL " p " no exclusive size (source " src[p] ", restored " dst[p] ")"; bad = 1; continue }
                bx = f(dst[p], "bootx") + 0
                if (de - bx > 2 * se + 64 * 1048576) { bad = 1; w = "FAIL" } else w = "ok"
                printf "%s %s ro=%s excl %.1f MiB (source %.1f MiB; %.1f MiB of it the initramfs the boot stage rebuilt in its origin) of %.1f MiB\n", w, p, f(dst[p], "ro"), de / 1048576, se / 1048576, bx / 1048576, f(dst[p], "total") / 1048576
            }
            exit bad
        }' "$R/logs/source-snaps.txt" "$R/logs/restored-snaps.txt") || rc=$?
    printf '%s\n' "$out" > "$R/logs/snaps-judge.txt"
    if ((rc == 0)); then
        ok "btrfs read-only snapshots kept read-only, extents shared: $(tr '\n' ';' <<<"$out" | sed 's/;$//; s/;/; /g; s/^ok //; s/; ok /; /g')"
    else
        bad "btrfs read-only snapshots: $(grep '^FAIL' <<<"$out" | tr '\n' ' ')(logs/snaps-judge.txt)"
    fi
}
# AnduinOS's Disk Snapshots Manager keys its records by subvolume UUID
# (Decision 6 of docs/design/anduinos.md): what its CLI says after the
# restore, with the file system's subvolume UUIDs beside it.  Recorded,
# never judged.
SNAPMGR='c=anduinos-btrfs-snapshots-manager-cli; command -v $c >/dev/null || exit 0
echo "== status --json"; timeout 120 $c status --json 2>&1; echo "== exit $?"
echo "== list --json"; timeout 120 $c list --json 2>&1; echo "== exit $?"
echo "== btrfs subvolume list -u -q /"; btrfs subvolume list -u -q / 2>&1'
snapmgr_summary() {  # FILE: one line of what the CLI's JSON says, and which UUIDs it names
    python3 -I - "$1" <<'PY' 2>&1 | head -c 600
import json, re, sys
t = open(sys.argv[1]).read()
parts = dict(re.findall(r"^== (.+?)\n(.*?)(?=^== |\Z)", t, re.S | re.M))
uuids = set(re.findall(r"\buuid ([0-9a-f-]{36})", parts.get("btrfs subvolume list -u -q /", "")))
out = []
for name in ("status --json", "list --json"):
    try:
        d = json.loads(parts.get(name, ""))
    except ValueError:
        out.append(f"{name.split()[0]}: not JSON: {parts.get(name, '').strip()[:80]!r}")
        continue
    named = set()
    def walk(v, k=""):
        if isinstance(v, dict):
            for kk, x in v.items():
                walk(x, kk)
        elif isinstance(v, list):
            for x in v:
                walk(x, k)
        elif isinstance(v, str) and k in ("snapshot_uuid", "snapshot_parent_uuid") and re.fullmatch(r"[0-9a-f-]{36}", v):
            named.add(v)
    walk(d)
    head = {k: d[k] for k in ("available", "state", "issues") if isinstance(d, dict) and k in d}
    out.append(f"{name.split()[0]}: {json.dumps(head)[:160]}, {len(named)} snapshot UUIDs named, {len(named & uuids)} of them on this file system")
print("; ".join(out))
PY
}
snapmgr_record() {  # WHO KEY
    sshk "$2" "$SNAPMGR" > "$R/logs/$1-snapmgr.txt" 2>&1
    if [[ ! -s $R/logs/$1-snapmgr.txt ]]; then
        rm -f "$R/logs/$1-snapmgr.txt"
        [[ $1 != restored || ! -s $R/logs/source-snapmgr.txt ]] ||
            say "note: harness: the snapshot manager's CLI said nothing on the restored system, as if it weren't there; it did on the source (logs/source-snapmgr.txt)"
        return 0
    fi
    [[ $1 == restored ]] || return 0
    local sum; sum=$(snapmgr_summary "$R/logs/restored-snapmgr.txt")
    say "note: the snapshot manager after the restore (recorded, not judged; logs/restored-snapmgr.txt, source-snapmgr.txt): $sum"
}
# The degraded variant: the arrays may be degraded (and must be, see below).
[[ $VARIANT == degraded ]] && HEALTH="DEGRADED=1; $HEALTH"
# nearfull's fill, run in the source guest: random files under /var/tmp until
# df shows under 900 MiB free on /, so the fit's data check (free against what
# the shrink takes, plus its margin) must refuse.  Each round writes what is
# free beyond 700 MiB, at most 4 GiB at a time; it stops when a round frees
# nothing, rather than looping, and prints what df says at the end.
FILL='set -e
for i in $(seq 24); do
    a=$(df -k / | awk "NR > 1 {print \$4; exit}")
    [ "$a" -le 900000 ] && break
    w=$(( (a - 700000) / 1024 ))
    [ "$w" -lt 1 ] && break
    [ "$w" -gt 4096 ] && w=4096
    dd if=/dev/urandom of=/var/tmp/ht1-fill.$i bs=1M count=$w 2>/dev/null ||
        echo "round $i stopped short of $w MiB"
    sync
done
a=$(df -k / | awk "NR > 1 {print \$4; exit}")
[ "$a" -le 1048576 ] || { echo "still $a KiB free on /: nothing left to fill it with"; exit 1; }
df -h / | tail -1'
# md's view of each array: its name, level, and member slots up or missing
# ([UU_]), sorted.  A degraded run's restored machine must show the source's.
MDSTAT='awk "/^md/ {a = \$1; for (i = 3; i <= NF; i++) if (\$i ~ /^(raid|linear)/) {l = \$i; break}} / blocks / && a {print a, l, \$NF; a = \"\"}" /proc/mdstat | sort'
# An ostree guest (kinoite44; docs/design/bazzite.md, B6) has two
# deployments, the default and the rollback, and boots each in turn: the
# source for the baseline, then the restored disk, whose two boots must show
# what the source's did.  OSTREE_STATE is what a boot shows: the booted
# deployment (CHECKSUM.SERIAL, which the kernel's ostree= leads to), the
# kernel's command line (the deployment's kargs), its /etc/bko-deployment,
# `ostree admin status`, the root's type and source (the composefs
# overlay) and SELinux's mode.
OSTREE_STATE='o=$(tr " " "\n" </proc/cmdline | sed -n "s/^ostree=//p")
echo "deployment $(basename "$(readlink -f "$o")")"
echo "cmdline $(cat /proc/cmdline)"
echo "bko-deployment $(cat /etc/bko-deployment 2>/dev/null || echo none)"
echo "root $(findmnt -no FSTYPE,SOURCE /)"
echo "selinux $(getenforce 2>/dev/null || echo none)"
ostree admin status'
# OSTREE_OTHER points GRUB at the one BLS entry whose ostree= leads to a
# deployment other than the booted one, for the next boots, and prints its
# ID.  bootupd's static grub.cfg loads grubenv but never reads next_entry,
# so grub2-reboot does nothing there; a `default` in grubenv is what its
# menu takes (an index or an entry's ID, its file name without .conf).  The
# caller unsets it again: `grub2-editenv FILE unset default` leaves grubenv
# byte for byte as it was.
OSTREE_OTHER='b=$(readlink -f "$(tr " " "\n" </proc/cmdline | sed -n "s/^ostree=//p")"); n=0; id=""
for e in /boot/loader/entries/ostree-*.conf; do
    [ -f "$e" ] || continue
    o=$(sed -n "s/^options[ \t]*//p" "$e" | tr " " "\n" | sed -n "s/^ostree=//p")
    [ -n "$o" ] && [ "$(readlink -f "$o")" != "$b" ] && { id=$(basename "$e" .conf); n=$((n + 1)); }
done
[ "$n" = 1 ] || { echo "$n BLS entries lead to a deployment other than the booted $b" >&2; exit 1; }
grub2-editenv /boot/grub2/grubenv set default="$id" && echo "$id"'
OSTREE_UNSET='grub2-editenv /boot/grub2/grubenv unset default'
# t2-only: kylin
# openKylin (docs/design/openkylin.md "HoltTest guest": both guests,
# openkylin and openkylin-custom, whose /boot is the second partition too,
# the openkylin* glob below) boots Debian's GRUB
# from (,gpt2)/grub: grub-editenv, /boot/grub/grubenv (there, empty, from
# the install), and a grub.cfg (ostree's, in /boot/loader, linked from
# /boot/grub) made by grub-mkconfig, whose header boots next_entry once and
# empties it, and whose 41_custom sources /boot/grub/custom.cfg last.  Its
# 15_ostree (kylin's grub2-generate) writes one plain entry, the default
# deployment's; the other deployment has only "Factory Restore", in the
# submenu "System Restore Mode", whose factory-restore argument has kylin's
# initramfs (systemkybackup) ask y/n on Plymouth and then wipe the system
# back to the factory deployment.  So no grub.cfg entry boots it plainly
# (oky1: next_entry 3, the Factory Restore entry counted as top-level, was
# no top-level entry, and GRUB booted the default).  OSTREE_OTHER there
# writes custom.cfg with one entry, --id bko-ht1-rollback: the body of the
# grub.cfg entry whose ostree= leads to the deployment other than the
# booted one (a plain one if there is, else the restore one), less
# kybackup's mode arguments (backup, restore, restore-retain-userdata,
# rollback-backup, factory-restore, ostree-factory-restore), refused if its
# linux line still has "backup" or "restore" in it (system-layer's test);
# then sets next_entry to that ID.  It refuses an existing custom.cfg, no
# grubenv, or one with a next_entry.  OSTREE_UNSET deletes custom.cfg (only
# ht1.sh's) and takes the emptied next_entry out again, which leaves
# grubenv byte for byte as it was; KYLIN_GRUBENV (grubenv's sha256 and
# custom.cfg's absence) is ostree_source's proof.  (A t2-only block, which
# keys no HoltTest cell.)
case $G in
openkylin*)
OSTREE_OTHER='g=/boot/grub; u=$g/custom.cfg; id=bko-ht1-rollback; set -f
b=$(readlink -f "$(tr " " "\n" </proc/cmdline | sed -n "s/^ostree=//p")")
[ -f "$g/grub.cfg" ] || { echo "no $g/grub.cfg" >&2; exit 1; }
[ -s "$g/grubenv" ] || { echo "no $g/grubenv: GRUB would load none" >&2; exit 1; }
[ ! -e "$u" ] || { echo "$u is there already" >&2; exit 1; }
! grub-editenv "$g/grubenv" list | grep -q "^next_entry=" || { echo "$g/grubenv has a next_entry already" >&2; exit 1; }
in=0; d=""; plain=""; kept=""
while IFS= read -r l; do
    t=${l#"${l%%[![:space:]]*}"}
    case $t in
    "menuentry "*) in=1; body=""; o=""; mode=""; continue ;;
    "}"*) [ "$in" = 1 ] || continue; in=0 ;;
    *)  [ "$in" = 1 ] || continue
        case $t in
        linux[[:space:]]*)
            s=""
            for w in $t; do
                case $w in
                ostree=*) o=${w#ostree=} ;;
                backup|restore|restore-retain-userdata|rollback-backup|factory-restore|ostree-factory-restore) mode="$mode $w"; continue ;;
                esac
                s="${s:+$s }$w"
            done
            t=$s ;;
        esac
        body="$body$t
"
        continue ;;
    esac
    [ -n "$o" ] || continue
    r=$(readlink -f "$o"); [ "$r" != "$b" ] || continue
    [ -z "$d" ] || [ "$d" = "$r" ] || { echo "GRUB entries of $g/grub.cfg lead to $d and $r, besides the booted $b" >&2; exit 1; }
    d=$r
    if [ -z "$mode" ]; then [ -n "$plain" ] || plain=$body; else [ -n "$kept" ] || kept=$body; fi
done < "$g/grub.cfg"
[ -n "$d" ] || { echo "0 GRUB entries of $g/grub.cfg lead to a deployment other than the booted $b" >&2; exit 1; }
body=${plain:-$kept}
! printf "%s" "$body" | grep -E "^linux[[:space:]]" | grep -qE "backup|restore" || { echo "the entry for $d keeps a restore-mode argument" >&2; exit 1; }
if ! { echo "# bko-ht1: one boot of $d (ht1.sh OSTREE_OTHER); OSTREE_UNSET deletes this file"
        echo "menuentry \"bko-ht1: $(basename "$d")\" --id $id {"
        printf "%s" "$body"
        echo "}"; } > "$u" || ! sync || ! grub-editenv "$g/grubenv" set next_entry=$id; then
    rm -f "$u"; exit 1
fi
echo "$id"'
OSTREE_UNSET='g=/boot/grub; u=$g/custom.cfg
if [ -e "$u" ]; then head -n 1 "$u" | grep -q "^# bko-ht1: " || { echo "$u is not made by ht1.sh" >&2; exit 1; }; rm -f "$u"; fi
grub-editenv "$g/grubenv" unset next_entry && sync'
KYLIN_GRUBENV='sha256sum </boot/grub/grubenv; if [ -e /boot/grub/custom.cfg ]; then echo "custom.cfg $(sha256sum </boot/grub/custom.cfg)"; else echo "no custom.cfg"; fi'
;;
esac
# kylin_lacks_check: the restored physical root lacks the mount points the
# source's did, no more and no fewer, as vm-mount says of each ("vm-mount:
# openKylin: the physical root lacks: LIST", in the backup's and verify's
# mount logs): a directory load left in it (/data) shows nowhere else, as
# vm-mount's tree has the mount on it.  An openkylin guest whose backup
# log has no such line fails; any other guest has none.
KYLIN_LACKS='vm-mount: openKylin: the physical root lacks: '
kylin_lacks_check() {
    local src dst
    src=$(grep -h "^$KYLIN_LACKS" "$R/logs/backup-mount.log" 2>/dev/null | tail -n 1)
    dst=$(grep -h "^$KYLIN_LACKS" "$R/logs/verify-mount.log" 2>/dev/null | tail -n 1)
    if [[ -z $src ]]; then
        [[ $G != openkylin* ]] || bad "openKylin: the source's mount said nothing of the mount points its physical root lacks (logs/backup-mount.log)"
        return 0
    fi
    src=${src#"$KYLIN_LACKS"} dst=${dst#"$KYLIN_LACKS"}
    if [[ $dst == "$src" ]]; then
        ok "openKylin: the restored physical root lacks the source's mount points, no more and no fewer: $src"
    else
        bad "openKylin: the restored physical root lacks ${dst:-(vm-mount said nothing of it)}, the source's $src (logs/backup-mount.log, logs/verify-mount.log)"
    fi
}
# t2-only-end
# t2-only: ro-boot
# Anaconda 45 writes /boot with `ro` in the fstab of every ostree or bootc
# install (docs/design/bazzite45-aurora.md, "New on 45"), so grub2-editenv
# can't write grubenv there: both commands first remount /boot rw when it is
# ro, and ro again as they end, whatever they end with.  The names are of
# Kinoite 45 and of overlays of it.  (A t2-only block: only holt:kinoite45
# keys it, by its only: item, as openkylin's has for kylin.)
case $G in
kinoite45*)
OSTREE_RW='case ",$(findmnt -no OPTIONS /boot | head -n 1)," in
*,ro,*) mount -o remount,rw /boot || exit 1
    trap "r=\$?; sync; mount -o remount,ro /boot || r=1; exit \$r" EXIT ;;
esac
'
OSTREE_OTHER=$OSTREE_RW$OSTREE_OTHER OSTREE_UNSET=$OSTREE_RW$OSTREE_UNSET ;;
esac
# t2-only-end
# The source's baseline: its two BLS entries (B5 and B6 need the two
# deployments B1 built), each deployment booted, and the default again for
# the dump, with grubenv as it was.  The rollback reboots in the same QEMU,
# as the restored disk's does; the default's boot for the dump is a new
# QEMU, as abroot_source's and guix_source's are, on a fresh NVRAM (gvars:
# a new copy of a GVARS store), as the restored disk's first boot (its
# dump) is.  Fedora 44's bootloader-update.service (bootupd) adds a
# "Fedora" entry for EFI/fedora/shimx64.efi at a first boot on a store
# without one, and a reboot in the same QEMU boots through it: the source's
# dump then had BootCurrent on that entry, the restored disk's on the
# removable path (kinoite44, t2h-20261118T0132-4a99).  Exit 1 when the run
# can go no further.
ostree_source() {
    local L=$R/logs ne id a r
    ne=$(sshk "$gkey" 'ls /boot/loader/entries/ostree-*.conf 2>/dev/null | wc -l')
    [[ $ne == 2 ]] || { bad "ostree: the source has ${ne:-no} BLS entries, not the default's and the rollback's"; return 1; }
    sshk "$gkey" "$OSTREE_STATE" > "$L/source-ostree-first.txt" 2>&1
    sshk "$gkey" 'sha256sum </boot/grub2/grubenv' > "$L/source-grubenv-before.txt" 2>&1
# t2-only: kylin
    [[ $G != openkylin* ]] || sshk "$gkey" "$KYLIN_GRUBENV" > "$L/source-grubenv-before.txt" 2>&1
# t2-only-end
    id=$(sshk "$gkey" "$OSTREE_OTHER" 2>"$L/source-ostree-other.err") ||
        { bad "ostree: no rollback entry on the source: $(tail -1 "$L/source-ostree-other.err")"; return 1; }
    vm_reboot "$gkey" || { bad "ostree: the source's rollback entry $id boots (no SSH; logs/source-serial.log)"; return 1; }
    sshk "$gkey" "$OSTREE_STATE" > "$L/source-ostree-rollback.txt" 2>&1
    bootstate "$gkey" > "$L/source-rollback-bootstate.txt"
    bootstate_known "$L/source-rollback-bootstate.txt" || return 1
    sshk "$gkey" "$OSTREE_UNSET" || { bad "ostree: grub2-editenv unset default on the source"; return 1; }
    vm_down "$gkey"
    gvars source; local vfw=("${VFW[@]}")
    CONSOLE_KEY=$ckey vm_up "${src[0]}" "$L/source-serial-3.log" "${fw[@]}" "${vfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "ostree: the source boots its default entry again (no SSH; logs/source-serial-3.log)"; return 1; }
    sshk "$gkey" "$OSTREE_STATE" > "$L/source-ostree.txt" 2>&1
    sshk "$gkey" 'sha256sum </boot/grub2/grubenv' > "$L/source-grubenv-after.txt" 2>&1
# t2-only: kylin
    [[ $G != openkylin* ]] || sshk "$gkey" "$KYLIN_GRUBENV" > "$L/source-grubenv-after.txt" 2>&1
# t2-only-end
    a=$(sed -n 's/^deployment //p' "$L/source-ostree.txt") r=$(sed -n 's/^deployment //p' "$L/source-ostree-rollback.txt")
    if [[ -z $a || -z $r || $a == "$r" ]]; then
        bad "ostree: the source's rollback boot ($id) booted ${r:-nothing}, its default ${a:-nothing}"; return 1
    fi
    cmp -s "$L/source-ostree-first.txt" "$L/source-ostree.txt" ||
        { bad "ostree: the source's default boot after its rollback isn't its first: $(diff "$L/source-ostree-first.txt" "$L/source-ostree.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"; return 1; }
    cmp -s "$L/source-grubenv-before.txt" "$L/source-grubenv-after.txt" ||
        { bad "ostree: the source's grubenv isn't as it was after the rollback boot"; return 1; }
    ok "ostree: the source booted its default $a and its rollback $r (entry $id), grubenv left as it was"
}
# The restored disk's two boots against the baseline: the default (booted
# already, and dumped), then the rollback.  Its bootstate may have no line
# the source's rollback boot lacked.
ostree_verify() {
    local L=$R/logs id
    sshk "$gkey" "$OSTREE_STATE" > "$L/restored-ostree.txt" 2>&1
    if cmp -s "$L/source-ostree.txt" "$L/restored-ostree.txt"; then
        ok "ostree: the restored default boot is the source's ($(sed -n 's/^deployment //p' "$L/restored-ostree.txt"): kargs, /etc/bko-deployment, ostree admin status, composefs root, SELinux)"
    else
        bad "ostree: the restored default boot isn't the source's: $(diff "$L/source-ostree.txt" "$L/restored-ostree.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    id=$(sshk "$gkey" "$OSTREE_OTHER" 2>"$L/restored-ostree-other.err") ||
        { bad "ostree: no rollback entry on the restored disk: $(tail -1 "$L/restored-ostree-other.err")"; return; }
    vm_reboot "$gkey" || { bad "ostree: the restored rollback entry $id boots (no SSH; logs/restored-serial.log)"; return; }
    sshk "$gkey" "$OSTREE_STATE" > "$L/restored-ostree-rollback.txt" 2>&1
    if cmp -s "$L/source-ostree-rollback.txt" "$L/restored-ostree-rollback.txt"; then
        ok "ostree: the restored rollback boot (entry $id) is the source's ($(sed -n 's/^deployment //p' "$L/restored-ostree-rollback.txt"): kargs, /etc/bko-deployment, ostree admin status, composefs root, SELinux)"
    else
        bad "ostree: the restored rollback boot (entry $id) isn't the source's: $(diff "$L/source-ostree-rollback.txt" "$L/restored-ostree-rollback.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    bootstate "$gkey" > "$L/restored-rollback-bootstate.txt"
    if diff -q <(head -1 "$L/source-rollback-bootstate.txt") <(head -1 "$L/restored-rollback-bootstate.txt") >/dev/null \
        && [[ -z $(comm -13 <(tail -n +2 "$L/source-rollback-bootstate.txt") <(tail -n +2 "$L/restored-rollback-bootstate.txt")) ]]; then
        ok "ostree: the rollback's boot state as the source's ($(head -1 "$L/restored-rollback-bootstate.txt"))"
    else
        bad "ostree: the rollback's boot state: source $(tr '\n' ' ' < "$L/source-rollback-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-rollback-bootstate.txt")"
    fi
}
# A Guix System guest (guix15, guix15-bios; docs/design/guix.md, GX6) keeps
# its system generations, each a GRUB entry: the current one first, the
# others in the submenu "GNU system, old configurations...", newest first.
# The source boots the one before its current one (picked on GRUB's serial
# menu by console-keys.py: v, Enter, Enter) and its current one again, for
# the baseline; the restored disk does the same, alone, and must show what
# the source did.  Nothing is switched (switch-generation rebuilds the boot
# loader's files, from substitutes: GX6's gx6-11 waited on them past 10 min).
# GUIX_STATE is what a boot shows: the booted and current system (store
# paths), the system profile's link (by name: a reconfigure writes it whole,
# switch-generation relative) and the kernel's root= and gnu.system= (where
# it leads: switch-generation's grub.cfg names the profile's link, a
# reconfigure's the store path).
GUIX_STATE='echo "booted $(readlink -f /run/booted-system)"
echo "current $(readlink -f /run/current-system)"
echo "profile $(basename "$(readlink /var/guix/profiles/system)")"
s=$(tr " " "\n" </proc/cmdline | sed -n "s/^gnu\.system=//p"); echo "gnu.system $(readlink -f "$s")"
tr " " "\n" </proc/cmdline | grep "^root="'
# GUIX_GENS prints "CURRENT PREVIOUS PREVIOUS-SYSTEM": the profile's
# generation numbers (its link is system-N-link, or that by its whole path
# once a reconfigure has made it) and where the previous one leads.
GUIX_GENS='n=$(readlink /var/guix/profiles/system | sed -n "s/^.*system-\([0-9]*\)-link\$/\1/p")
p=$(ls /var/guix/profiles | sed -n "s/^system-\([0-9]*\)-link\$/\1/p" | sort -n | awk -v n="$n" "\$1 < n" | tail -n 1)
[ -n "$n" ] && [ -n "$p" ] || { echo "no generation before ${n:-the current one}" >&2; exit 1; }
echo "$n $p $(readlink -f /var/guix/profiles/system-$p-link)"'
# "v" is GRUB's menu Down as one byte.  The Down arrow is three (ESC [ B),
# and on UEFI two readers share COM1 (terminal-inputs console and serial:
# OVMF's TerminalDxe and GRUB's own serial driver), so one could take the
# ESC and the other the rest; GRUB waits 100 ms for the rest of a sequence,
# so Down was lost and the first Enter booted the current generation
# (t2h-20261118T2037-e7d1 on Copland).  guix15-bios has only GRUB's reader.
GUIX_PICK_RE='GNU system, old configurations' GUIX_PICK_KEYS='v|\r|\r'
# The source's baseline: its previous generation booted, then its current
# one again, with every GUIX_STATE line as at first.  Exit 1 when the run
# can go no further.
guix_source() {
    local L=$R/logs n p ps
    sshk "$gkey" "$GUIX_STATE" > "$L/source-guix-first.txt" 2>&1
    read -r n p ps < <(sshk "$gkey" "$GUIX_GENS" 2>"$L/source-guix-gens.err") ||
        { bad "guix: the source's generations: $(tail -1 "$L/source-guix-gens.err")"; return 1; }
    vm_down "$gkey"
    # (CONSOLE_KEY: guix15-luks's passphrase, typed at GRUB's prompt and the
    # initrd's, before and after the menu.)
    GRUB_PICK=$GUIX_PICK_RE GRUB_KEYS=$GUIX_PICK_KEYS CONSOLE_KEY=$ckey vm_up "${src[0]}" "$L/source-serial-prev.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "guix: the source's generation $p boots (no SSH; logs/source-serial-prev.log)"; return 1; }
    grep -q 'console-keys.py: typed' "$L/source-serial-prev.log" || { bad "guix: GRUB's menu never showed \"$GUIX_PICK_RE\" on the source's serial console"; return 1; }
    sshk "$gkey" "$GUIX_STATE" > "$L/source-guix-prev.txt" 2>&1
    bootstate "$gkey" > "$L/source-prev-bootstate.txt"
    bootstate_known "$L/source-prev-bootstate.txt" || return 1
    vm_down "$gkey"
    CONSOLE_KEY=$ckey vm_up "${src[0]}" "$L/source-serial-3.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "guix: the source boots its generation $n again (no SSH; logs/source-serial-3.log)"; return 1; }
    sshk "$gkey" "$GUIX_STATE" > "$L/source-guix.txt" 2>&1
    if ! cmp -s "$L/source-guix-first.txt" "$L/source-guix.txt"; then
        bad "guix: the source's generation $n doesn't boot as at first: $(diff "$L/source-guix-first.txt" "$L/source-guix.txt" | grep '^[<>]' | head -3 | tr '\n' ' ')"; return 1
    fi
    if [[ $(sed -n 's/^booted //p' "$L/source-guix-prev.txt") != "$ps" ]]; then
        bad "guix: the source's pick of \"$GUIX_PICK_RE\" booted $(sed -n 's/^booted //p' "$L/source-guix-prev.txt"), not generation $p ($ps)"; return 1
    fi
    echo "$n $p $ps" > "$L/source-guix-gens.txt"
    ok "guix: the source boots its generation $p ($ps), picked on GRUB's serial menu, then $n again"
}
# The restored disk: its current generation (booted already, and dumped),
# then the previous one, the restored disk alone again (a fresh --snapshot
# boot), each as the source's; its boot state may have no line the source's
# previous-generation boot lacked.
guix_verify() {
    local L=$R/logs n p ps
    read -r n p ps < "$L/source-guix-gens.txt"
    sshk "$gkey" "$GUIX_STATE" > "$L/restored-guix.txt" 2>&1
    if cmp -s "$L/source-guix.txt" "$L/restored-guix.txt"; then
        ok "guix: the restored disk boots generation $n as the source did ($(sed -n 's/^booted //p' "$L/restored-guix.txt"))"
    else
        bad "guix: the restored generation $n boot isn't the source's: $(diff "$L/source-guix.txt" "$L/restored-guix.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    vm_down "$gkey"
    GRUB_PICK=$GUIX_PICK_RE GRUB_KEYS=$GUIX_PICK_KEYS CONSOLE_KEY=$ckey vm_up "${dst[0]}" "$L/restored-serial-prev.log" --snapshot "${fw[@]}" "${dvfw[@]}" "${BS2_VFW[@]}" "${extra_dst[@]}"
    vm_wait "$gkey" || { bad "guix: the restored generation $p boots (no SSH; logs/restored-serial-prev.log)"; return; }
    grep -q 'console-keys.py: typed' "$L/restored-serial-prev.log" || bad "guix: GRUB's menu never showed \"$GUIX_PICK_RE\" on the restored disk's serial console"
    sshk "$gkey" "$GUIX_STATE" > "$L/restored-guix-prev.txt" 2>&1
    if cmp -s "$L/source-guix-prev.txt" "$L/restored-guix-prev.txt"; then
        ok "guix: the restored disk boots generation $p as the source did ($(sed -n 's/^booted //p' "$L/restored-guix-prev.txt"))"
    else
        bad "guix: the restored generation $p boot isn't the source's: $(diff "$L/source-guix-prev.txt" "$L/restored-guix-prev.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    bootstate "$gkey" > "$L/restored-prev-bootstate.txt"
    if diff -q <(head -1 "$L/source-prev-bootstate.txt") <(head -1 "$L/restored-prev-bootstate.txt") >/dev/null \
        && [[ -z $(comm -13 <(tail -n +2 "$L/source-prev-bootstate.txt") <(tail -n +2 "$L/restored-prev-bootstate.txt")) ]]; then
        ok "guix: generation $p's boot state as the source's ($(head -1 "$L/restored-prev-bootstate.txt"))"
    else
        bad "guix: generation $p's boot state: source $(tr '\n' ' ' < "$L/source-prev-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-prev-bootstate.txt")"
    fi
}
# An ABRoot guest (vanilla3; docs/design/vanillaos.md, V7) has two roots,
# each with its kernel and initramfs in the init LV, its abroot.cfg and its
# /etc upper; the master grub.cfg's literal `set default=N` picks one (B,
# "Current State (B)", after the guest's upgrade), and its other entry
# ("Previous State (A)") boots the other.  grub-reboot would do nothing, so
# that entry is picked on GRUB's serial menu (console-keys.py, vm_up's
# GRUB_PICK).  The source boots its default, the other root, and its
# default again, for the baseline; the restored disk boots each the same
# way, alone, and must show what the source did.  ABROOT_STATE is what a
# boot shows: the root `abroot status` calls present, and the one it marks
# ✓ (the root GRUB's default boots: it never says "previous", V1), the
# booted root's label, its /abimage.abr digest, /etc/bko-root, the
# kernel's command line, and the master grub.cfg's and grub.cfg.future's
# sha256 (only an upgrade or a rollback writes them, never a boot).
ABROOT_STATE='echo "present $(abroot status --json 2>/dev/null | sed -n "s/.*\"present\": *\"\([^\"]*\)\".*/\1/p")"
echo "checked $(abroot status 2>/dev/null | sed "s/\x1b\[[0-9;]*m//g" | sed -n "s/.*\(Present\|Future\): \([^ ]*\) ✓.*/\2/p" | tr "\n" " ")"
echo "root $(lsblk -dno LABEL "$(findmnt -vno SOURCE /)")"
echo "abimage $(tr -d " \n\t" </abimage.abr 2>/dev/null | sed -n "s/.*\"digest\":\"\([^\"]*\)\".*/\1/p")"
echo "bko-root $(cat /etc/bko-root 2>/dev/null || echo none)"
echo "cmdline $(cat /proc/cmdline)"
for f in /boot/grub/grub.cfg /boot/grub/grub.cfg.future; do echo "sha256 $f $(sha256sum <"$f" 2>/dev/null | cut -d" " -f1)"; done'
# The master grub.cfg's default and its entries' titles, one a line.
ABROOT_MENU='sed -n "s/^set default=//p" /boot/grub/grub.cfg | head -1; sed -n "s/^menuentry \"\([^\"]*\)\".*/\1/p" /boot/grub/grub.cfg'
# The lines this boot's journal has of an ABRoot repair.
ABROOT_REPAIRS='journalctl -b --no-pager 2>/dev/null | grep -i abroot | grep -iE "repair|integrity check"'
# PICK_RE and PICK_KEYS, vm_up's GRUB_PICK and GRUB_KEYS for the master
# grub.cfg's other entry (logs/source-abroot-menu.txt): its title as a
# regular expression, and GRUB's one-byte Up (^) or Down (v) toward it
# twice (two entries: the second press stays there), then Enter.  Not the
# arrows' ESC [ A: the master grub.cfg's terminal_input console serial puts
# two readers on COM1 under UEFI (OVMF's TerminalDxe and GRUB's serial
# driver), either can take the ESC, and GRUB waits 100 ms for the rest
# (guix15, 33ff371).  ABROOT_OTHER: its title.
abroot_pick() {
    local m=$R/logs/source-abroot-menu.txt d o t=()
    mapfile -t t < <(tail -n +2 "$m")
    d=$(head -1 "$m")
    [[ ${#t[@]} == 2 && $d =~ ^[01]$ ]] || return 1
    o=$((1 - d)) ABROOT_OTHER=${t[o]}
    PICK_RE=$(sed 's/[][\.*^$()+?{}|]/\\&/g' <<<"${t[o]}")
    if ((o < d)); then PICK_KEYS='^|^|\r'; else PICK_KEYS='v|v|\r'; fi
}
# WHO LOG KEY: ABRoot's mount-sys (its init hook, before systemd: on the
# console only, never in the journal; it mounts /var and /etc's overlay,
# and repairs the root's links and paths, RepairRootIntegrity, when they're
# broken) must end in its success line in this boot's console log, and
# print nothing of a repair; nor may the journal (ABROOT_REPAIRS).
mountsys_check() {
    local who=$1 log=$2 key=$3 seg rep
    seg=$(sed 's/\x1b\[[0-9;]*[A-Za-z]//g' "$log" 2>/dev/null | tr -d '\r' |
        awk '/Running hook: \/usr\/share\/init\.d\/100-abroot-mount-sys\.sh/ {on = 1} on {print} on && /Successfully ran hook: \/usr\/share\/init\.d\/100-abroot-mount-sys\.sh/ {exit}')
    rep=$(sshk "$key" "$ABROOT_REPAIRS" 2>/dev/null)
    printf '== %s\n%s\n== journal\n%s\n' "${log##*/}" "$seg" "$rep" > "$R/logs/$who-mountsys.txt"
    if grep -q 'The system mounts have been performed successfully' <<<"$seg" && ! grep -qiE 'repair|integrity check' <<<"$seg" && [[ -z $rep ]]; then
        ok "abroot: $who: mount-sys mounted the system, no integrity repair (console, journal)"
    else
        bad "abroot: $who: mount-sys: $(grep -iE 'repair|integrity check|error|fail' <<<"$seg$rep" | head -3 | tr '\n' ' ')$(grep -q 'performed successfully' <<<"$seg" || echo "no success line ")(logs/$who-mountsys.txt)"
    fi
}
# The source's baseline: its default boot (up already), the other root, and
# its default again for the dump.  Exit 1 when the run can go no further.
abroot_source() {
    local L=$R/logs a o
    sshk "$gkey" "$ABROOT_MENU" > "$L/source-abroot-menu.txt" 2>&1
    abroot_pick || { bad "abroot: the source's master grub.cfg hasn't a default of 0 or 1 and two entries: $(tr '\n' ' ' < "$L/source-abroot-menu.txt")"; return 1; }
    sshk "$gkey" "$ABROOT_STATE" > "$L/source-abroot-first.txt" 2>&1
    mountsys_check source "$L/source-serial.log" "$gkey"
    vm_down "$gkey"
    GRUB_PICK=$PICK_RE GRUB_KEYS=$PICK_KEYS vm_up "${src[0]}" "$L/source-serial-other.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "abroot: the source's \"$ABROOT_OTHER\" boots (no SSH; logs/source-serial-other.log)"; return 1; }
    grep -q 'console-keys.py: typed' "$L/source-serial-other.log" || { bad "abroot: GRUB's menu never showed \"$ABROOT_OTHER\" on the source's serial console"; return 1; }
    sshk "$gkey" "$ABROOT_STATE" > "$L/source-abroot-other.txt" 2>&1
    bootstate "$gkey" > "$L/source-other-bootstate.txt"
    bootstate_known "$L/source-other-bootstate.txt" || return 1
    mountsys_check source-other "$L/source-serial-other.log" "$gkey"
    vm_down "$gkey"
    vm_up "${src[0]}" "$L/source-serial-3.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "abroot: the source boots its default entry again (no SSH; logs/source-serial-3.log)"; return 1; }
    sshk "$gkey" "$ABROOT_STATE" > "$L/source-abroot.txt" 2>&1
    a=$(sed -n 's/^root //p' "$L/source-abroot.txt") o=$(sed -n 's/^root //p' "$L/source-abroot-other.txt")
    if [[ -z $a || -z $o || $a == "$o" ]] || ! grep -qx "present $a" "$L/source-abroot.txt" || ! grep -qx "present $o" "$L/source-abroot-other.txt"; then
        bad "abroot: the source's \"$ABROOT_OTHER\" booted ${o:-nothing}, its default ${a:-nothing} ($(grep '^present' "$L/source-abroot-other.txt"), $(grep '^present' "$L/source-abroot.txt"))"; return 1
    fi
    cmp -s "$L/source-abroot-first.txt" "$L/source-abroot.txt" ||
        { bad "abroot: the source's default boot after its other root isn't its first: $(diff "$L/source-abroot-first.txt" "$L/source-abroot.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"; return 1; }
    [[ $(sed -n 's/^sha256 //p' "$L/source-abroot-other.txt") == "$(sed -n 's/^sha256 //p' "$L/source-abroot.txt")" ]] ||
        { bad "abroot: the source's boot of \"$ABROOT_OTHER\" changed grub.cfg or grub.cfg.future"; return 1; }
    ok "abroot: the source booted its default $a ($(sed -n 's/^bko-root //p' "$L/source-abroot.txt")) and \"$ABROOT_OTHER\" $o ($(sed -n 's/^bko-root //p' "$L/source-abroot-other.txt")) picked on GRUB's serial menu; grub.cfg as it was"
}
# The restored disk's two boots against the baseline: the default (booted
# already, and dumped), then the other root, the restored disk alone again
# (a fresh --snapshot boot).  The other's boot state may have no line the
# source's lacked.
abroot_verify() {
    local L=$R/logs
    sshk "$gkey" "$ABROOT_STATE" > "$L/restored-abroot.txt" 2>&1
    if cmp -s "$L/source-abroot.txt" "$L/restored-abroot.txt"; then
        ok "abroot: the restored default boot is the source's ($(sed -n 's/^root //p' "$L/restored-abroot.txt"): abroot status, /abimage.abr, /etc/bko-root, the command line, grub.cfg and grub.cfg.future unwritten)"
    else
        bad "abroot: the restored default boot isn't the source's: $(diff "$L/source-abroot.txt" "$L/restored-abroot.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    mountsys_check restored "$L/restored-serial.log" "$gkey"
    vm_down "$gkey"
    abroot_pick || { bad "abroot: no other entry in the source's logs/source-abroot-menu.txt"; return; }
    GRUB_PICK=$PICK_RE GRUB_KEYS=$PICK_KEYS vm_up "${dst[0]}" "$L/restored-serial-other.log" --snapshot "${fw[@]}" "${dvfw[@]}" "${BS2_VFW[@]}" "${extra_dst[@]}"
    vm_wait "$gkey" || { bad "abroot: the restored \"$ABROOT_OTHER\" boots (no SSH; logs/restored-serial-other.log)"; return; }
    grep -q 'console-keys.py: typed' "$L/restored-serial-other.log" || bad "abroot: GRUB's menu never showed \"$ABROOT_OTHER\" on the restored disk's serial console"
    sshk "$gkey" "$ABROOT_STATE" > "$L/restored-abroot-other.txt" 2>&1
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_restored_boot
# t2-only-end
    if cmp -s "$L/source-abroot-other.txt" "$L/restored-abroot-other.txt"; then
        ok "abroot: the restored \"$ABROOT_OTHER\" boot is the source's ($(sed -n 's/^root //p' "$L/restored-abroot-other.txt"): abroot status, /abimage.abr, /etc/bko-root, the command line, grub.cfg and grub.cfg.future unwritten)"
    else
        bad "abroot: the restored \"$ABROOT_OTHER\" boot isn't the source's: $(diff "$L/source-abroot-other.txt" "$L/restored-abroot-other.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
    mountsys_check restored-other "$L/restored-serial-other.log" "$gkey"
    bootstate "$gkey" > "$L/restored-other-bootstate.txt"
    if diff -q <(head -1 "$L/source-other-bootstate.txt") <(head -1 "$L/restored-other-bootstate.txt") >/dev/null \
        && [[ -z $(comm -13 <(tail -n +2 "$L/source-other-bootstate.txt") <(tail -n +2 "$L/restored-other-bootstate.txt")) ]]; then
        ok "abroot: \"$ABROOT_OTHER\"'s boot state as the source's ($(head -1 "$L/restored-other-bootstate.txt"))"
    else
        bad "abroot: \"$ABROOT_OTHER\"'s boot state: source $(tr '\n' ' ' < "$L/source-other-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-other-bootstate.txt")"
    fi
}
# A KDE Linux guest (kdelinux, kdelinux-luks; docs/design/kde-linux.md, K7)
# keeps a version per image file (/system/kde-linux_V.erofs, /usr's erofs,
# no loop device) and UKI (/boot/EFI/Linux/kde-linux_V[+counter].efi), with
# an /etc layer each: kdelinux two (V2 the default, V1 by `bootctl
# set-oneshot`), kdelinux-luks one.  The source boots its default, each
# other version by set-oneshot (a reboot in the same QEMU: no console), and
# its default again in a new QEMU (a fresh NVRAM, as the restored disk's
# first boot), for the baseline; the restored disk boots its default (and is
# dumped), then each other version the same way.  KDELINUX_STATE is what a
# boot shows (judge.py's KDELINUX_BOOT_KEYS): IMAGE_VERSION, /usr's type and
# source (the image file), /etc/bko-version, /proc/cmdline and the versions
# with both an image file and a UKI.  judge.py's kdelinux-* forms pick the
# versions, make the set-oneshot command and judge the boots.
KDELINUX_STATE='( . /etc/os-release 2>/dev/null; echo "image_version ${IMAGE_VERSION:-none}" )
awk "\$5 == \"/usr\" { for (i = 7; i < NF; i++) if (\$i == \"-\") { u = \$(i + 1) \" \" \$(i + 2); break } } END { print \"usr \" (u == \"\" ? \"none\" : u) }" /proc/self/mountinfo
b=$(cat /etc/bko-version 2>/dev/null | tr "\n" " " | sed "s/ *\$//"); echo "bko-version ${b:-none}"
echo "cmdline $(cat /proc/cmdline)"
echo "versions $(for f in /system/kde-linux_*.erofs; do [ -f "$f" ] || continue; v=${f##*/kde-linux_}; v=${v%.erofs}
    for u in /boot/EFI/Linux/kde-linux_"$v".efi /boot/EFI/Linux/kde-linux_"$v"+*.efi; do [ -f "$u" ] && { echo "$v"; break; }; done; done | sort -n | paste -sd " " -)"'
# WHO VERSION: the running guest's next boot is VERSION's UKI (judge.py
# kdelinux-oneshot's bootctl set-oneshot), a reboot in the same QEMU.  Exit 1
# (a FAIL said) when it doesn't boot.
kdelinux_oneshot() {
    local who=$1 v=$2 cmd f=$R/logs/$1-kdelinux-oneshot-$2.txt
    cmd=$(python3 "$HERE/judge.py" kdelinux-oneshot "$v" 2>&1) || { bad "kdelinux: $who: $cmd"; return 1; }
    sshk "$gkey" "$cmd" > "$f" 2>&1 || { bad "kdelinux: $who: $cmd: $(tail -n 1 "$f") (logs/${f##*/})"; return 1; }
    vm_reboot "$gkey" || { bad "kdelinux: $who: version $v by $cmd boots (no SSH; logs/$who-serial.log)"; return 1; }
}
# The source's baseline (logs/source-kdelinux-V.txt, one a version; the other
# versions' boot states; source-kdelinux-versions.txt, the default first).
# Exit 1 when the run can go no further.
kdelinux_source() {
    local L=$R/logs v out booted others=() args=()
    sshk "$gkey" "$KDELINUX_STATE" > "$L/source-kdelinux-first.txt" 2>&1
    out=$(python3 "$HERE/judge.py" kdelinux-others "$L/source-kdelinux-first.txt" 2>&1) ||
        { bad "kdelinux: the source's versions: $out (logs/source-kdelinux-first.txt)"; return 1; }
    read -ra others <<<"${out//$'\n'/ }"
    booted=$(sed -n 's/^image_version //p' "$L/source-kdelinux-first.txt")
    args=("$booted=$L/source-kdelinux-$booted.txt")
    for v in "${others[@]}"; do
        kdelinux_oneshot source "$v" || return 1
        sshk "$gkey" "$KDELINUX_STATE" > "$L/source-kdelinux-$v.txt" 2>&1
        bootstate "$gkey" > "$L/source-kdelinux-$v-bootstate.txt"
        bootstate_known "$L/source-kdelinux-$v-bootstate.txt" || return 1
        args+=("$v=$L/source-kdelinux-$v.txt")
    done
    if ((${#others[@]})); then
        vm_down "$gkey"
        gvars source; local vfw=("${VFW[@]}")
        CONSOLE_KEY=$ckey vm_up "${src[0]}" "$L/source-serial-3.log" "${fw[@]}" "${vfw[@]}" "${extra_src[@]}"
        vm_wait "$gkey" || { bad "kdelinux: the source boots its default $booted again (no SSH; logs/source-serial-3.log)"; return 1; }
        sshk "$gkey" "$KDELINUX_STATE" > "$L/source-kdelinux-$booted.txt" 2>&1
        cmp -s "$L/source-kdelinux-first.txt" "$L/source-kdelinux-$booted.txt" ||
            { bad "kdelinux: the source's default boot after ${others[*]} isn't its first: $(diff "$L/source-kdelinux-first.txt" "$L/source-kdelinux-$booted.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"; return 1; }
    else
        cp "$L/source-kdelinux-first.txt" "$L/source-kdelinux-$booted.txt"
    fi
    python3 "$HERE/judge.py" kdelinux-baseline "${args[@]}" > "$L/source-kdelinux-baseline.txt" 2>&1 ||
        { bad "kdelinux: the source's boots: $(grep '^DIFF' "$L/source-kdelinux-baseline.txt" | head -3 | tr '\n' ' ')(logs/source-kdelinux-baseline.txt)"; return 1; }
    printf '%s\n' "$booted" "${others[@]}" > "$L/source-kdelinux-versions.txt"
    ok "kdelinux: the source booted its default $booted$( ((${#others[@]})) && echo ", ${others[*]} by bootctl set-oneshot and $booted again"), each with its own IMAGE_VERSION, image file on /usr and /etc/bko-version"
}
# VERSION: the restored boot's state (logs/restored-kdelinux-VERSION.txt)
# held to the source's boot of VERSION.
kdelinux_judge_boot() {
    local L=$R/logs v=$1 how=$2
    sshk "$gkey" "$KDELINUX_STATE" > "$L/restored-kdelinux-$v.txt" 2>&1
    if python3 "$HERE/judge.py" kdelinux-boot "$L/source-kdelinux-$v.txt" "$L/restored-kdelinux-$v.txt" "$v" > "$L/restored-kdelinux-$v-judge.txt" 2>&1; then
        ok "kdelinux: the restored $how boot of $v is the source's: IMAGE_VERSION, /usr on kde-linux_$v.erofs, /etc/bko-version, the command line and the versions"
    else
        bad "kdelinux: the restored $how boot of $v isn't the source's: $(grep '^DIFF' "$L/restored-kdelinux-$v-judge.txt" | head -4 | tr '\n' ' ')(logs/restored-kdelinux-$v-judge.txt)"
    fi
}
# The restored disk's boots against the baseline: the default (booted
# already, and dumped), then each other version by set-oneshot in the same
# (--snapshot) QEMU; each other version's boot state may have no line the
# source's lacked.
kdelinux_verify() {
    local L=$R/logs v booted others=()
    { read -r booted; mapfile -t others; } < "$L/source-kdelinux-versions.txt"
    kdelinux_judge_boot "$booted" default
    for v in "${others[@]}"; do
        kdelinux_oneshot restored "$v" || return
        kdelinux_judge_boot "$v" set-oneshot
        bootstate "$gkey" > "$L/restored-kdelinux-$v-bootstate.txt"
        if diff -q <(head -1 "$L/source-kdelinux-$v-bootstate.txt") <(head -1 "$L/restored-kdelinux-$v-bootstate.txt") >/dev/null \
            && [[ -z $(comm -13 <(tail -n +2 "$L/source-kdelinux-$v-bootstate.txt") <(tail -n +2 "$L/restored-kdelinux-$v-bootstate.txt")) ]]; then
            ok "kdelinux: $v's boot state as the source's ($(head -1 "$L/restored-kdelinux-$v-bootstate.txt"))"
        else
            bad "kdelinux: $v's boot state: source $(tr '\n' ' ' < "$L/source-kdelinux-$v-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-kdelinux-$v-bootstate.txt")"
        fi
    done
}
# A SteamOS 3 guest (steamos3; docs/design/steamos.md, S7) has two slots, A
# and B, each a read-only btrfs image with its own var (/etc's overlay upper)
# and efi (GRUB and the partsets).  steamcl on the ESP starts the one the
# boot records there name (SteamOS/conf/{A,B}.conf); `holo-reboot
# --reboot-other` (3.8: steamos-reboot) writes them for the other slot, which
# stays the choice until it is asked again.  So the other slot's boot and the
# one back are reboots in the same QEMU, never a new --snapshot one, which
# would drop those records: on the source before its dump (its writes go into
# the backup: the records end as they began, the default chosen), and on the
# restored disk after its dump.  STEAMOS_STATE is what a boot shows (judge.py's
# STEAMOS_BOOT_KEYS and STEAMOS_BOOT_FILES); it waits for the unit that marks
# the boot good, which starts after graphical.target, so boot-attempts is this
# boot's last word.  (No single quote in it: ht1.sh has it in a pair.)
# shellcheck disable=SC2016  # the guest's
STEAMOS_STATE='bc=$(command -v holo-bootconf || command -v steamos-bootconf); slot=$("$bc" this-image 2>/dev/null)
u=holo-boot.service; systemctl cat $u >/dev/null 2>&1 || u=steamos-boot.service
p() { systemctl show -p "$1" --value $u 2>/dev/null; }
i=0; while [ $i -lt 180 ]; do
    case $(p ActiveState),$(p ExecMainExitTimestampMonotonic) in active,*|failed,*|inactive,[1-9]*) break ;; esac
    sleep 1; i=$((i + 1))
done
case $(p ActiveState),$(p ExecMainExitTimestampMonotonic) in active,*|inactive,[1-9]*) r=$(p Result) ;; *) r="never ran ($(p ActiveState))" ;; esac
m() { sed -n "s/^.*\"$1\": *\"\([^\"]*\)\".*/\1/p" /etc/steamos-atomupd/manifest.json | head -n 1; }
echo "slot ${slot:-none}"
echo "root $(lsblk -dno PARTLABEL,PARTUUID "$(findmnt -vno SOURCE /)" | tr -s " ")"
echo "ro $(btrfs property get -ts / ro 2>&1 | sed -n "s/^ro=//p")"
echo "build $(m buildid) $(m version) $(m variant)"
echo "bko-slot $(cat /etc/bko-slot 2>/dev/null)"
echo "boot-unit $u $r"
ls /efi/SteamOS /esp/SteamOS >/dev/null 2>&1   # (automounts)
echo "boot-attempts $(sed -n "s/^boot-attempts:[[:space:]]*//p" "/esp/SteamOS/conf/$slot.conf" 2>/dev/null)"
echo "cmdline $(cat /proc/cmdline)"
for f in /efi/EFI/steamos/grub.cfg /efi/EFI/steamos/grubx64.efi /efi/SteamOS/partsets/* /esp/efi/boot/bootx64.efi /esp/efi/steamos/steamcl.efi \
    /esp/efi/steamos/steamcl-version /esp/efi/steamos/steamcl-restricted /esp/efi/steamos/steamcl-verbose /esp/efi/steamos/steamcl-menu; do
    [ -f "$f" ] && echo "file:$f $(sha256sum < "$f" | cut -d" " -f1)"
done; :'
# shellcheck disable=SC2016  # the guest's
STEAMOS_OTHER='r=$(command -v holo-reboot || command -v steamos-reboot) && "$r" --reboot-other'
# Exit 0 for a SteamOS source (steamos_source's record).
steamos_is() { [[ -s $R/logs/source-steamos-slots.txt ]]; }
# WHO NAME: the running guest's state in logs/WHO-steamos-NAME.txt.
steamos_state() { TMO=300 sshk "$gkey" "$STEAMOS_STATE" > "$R/logs/$1-steamos-$2.txt" 2> "$R/logs/$1-steamos-$2.err"; }
# WHO SLOT: the running guest reboots into its other slot, which is SLOT.
# Exit 1 (a FAIL said) when nothing answers on a new boot.
steamos_reboot_other() {
    vm_reboot "$gkey" "$STEAMOS_OTHER" "$R/logs/$1-steamos-reboot-$2.log" && return 0
    bad "steamos: $1: slot $2 boots by --reboot-other (no SSH on a new boot; logs/$1-steamos-reboot-$2.log, logs/$1-serial.log)"; return 1
}
# The source's baseline: logs/source-steamos-{A,B}.txt, the other slot's boot
# state, and source-steamos-slots.txt, the default first.  Exit 1 when the
# run can go no further.
steamos_source() {
    local L=$R/logs out own other
    steamos_state source first
    out=$(python3 "$HERE/judge.py" steamos-slots "$L/source-steamos-first.txt" 2>&1) ||
        { bad "steamos: the source's slots: $out (logs/source-steamos-first.txt)"; return 1; }
    read -r own other <<<"$out"
    steamos_reboot_other source "$other" || return 1
    steamos_state source "$other"
    bootstate "$gkey" > "$L/source-steamos-other-bootstate.txt"
    bootstate_known "$L/source-steamos-other-bootstate.txt" || return 1
    steamos_reboot_other source "$own" || return 1
    steamos_state source "$own"
    cmp -s "$L/source-steamos-first.txt" "$L/source-steamos-$own.txt" ||
        { bad "steamos: the source's boot of $own after $other isn't its first: $(diff "$L/source-steamos-first.txt" "$L/source-steamos-$own.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"; return 1; }
    python3 "$HERE/judge.py" steamos-baseline "$own=$L/source-steamos-$own.txt" "$other=$L/source-steamos-$other.txt" > "$L/source-steamos-baseline.txt" 2>&1 ||
        { bad "steamos: the source's boots: $(grep '^DIFF' "$L/source-steamos-baseline.txt" | head -3 | tr '\n' ' ')(logs/source-steamos-baseline.txt)"; return 1; }
    printf '%s\n' "$own" "$other" > "$L/source-steamos-slots.txt"
    ok "steamos: the source booted its default slot $own ($(sed -n 's/^build //p' "$L/source-steamos-$own.txt")), $other ($(sed -n 's/^build //p' "$L/source-steamos-$other.txt")) by --reboot-other and $own again, each marked good, with boot-attempts 0"
}
# TREE WHO [SRC.json]: what the /etc overlays' origins name in TREE, a
# mounted SteamOS disk, for judge.py fs (R/logs/WHO-steamos-origins.json).
steamos_origins() {
    steamos_is || return 0
    local f=$R/logs/$2-steamos-origins
    rm -f "$f.json"
    python3 "$HERE/judge.py" steamos-origins "$1" ${3:+"$3"} > "$f.json" 2> "$f.err" && rm -f "$f.err" && return 0
    rm -f "$f.json"
    bad "steamos: read the $2 tree's /etc overlay origins: $(tail -n 1 "$f.err") (logs/$2-steamos-origins.err)"
}
# SLOT NAME HOW: the restored boot's state (logs/restored-steamos-NAME.txt)
# held to the source's boot of SLOT.
steamos_judge_boot() {
    local L=$R/logs j=$R/logs/restored-steamos-$2-judge.txt
    steamos_state restored "$2"
    if python3 "$HERE/judge.py" steamos-boot "$L/source-steamos-$1.txt" "$L/restored-steamos-$2.txt" "$1" > "$j" 2>&1; then
        ok "steamos: the restored $3 of slot $1 is the source's: this-image, rootfs-$1's PARTUUID, ro=true, the build, /etc/bko-slot, marked good, boot-attempts 0, the command line, GRUB, the partsets and steamcl"
    else
        bad "steamos: the restored $3 of slot $1 isn't the source's: $(grep '^DIFF' "$j" | head -4 | tr '\n' ' ')(logs/${j##*/})"
    fi
}
# SLOT SOURCE RESTORED: the restored boot's state (systemd's) against the source's of SLOT.
steamos_bootstate() {
    local L=$R/logs
    bootstate "$gkey" > "$L/$3"
    if bootstate_same "$L/$2" "$L/$3"; then
        ok "steamos: slot $1's boot state as the source's ($(tr '\n' ' ' < "$L/$3" | sed 's/ $//'))"
    else
        bad "steamos: slot $1's boot state: source $(tr '\n' ' ' < "$L/$2"), restored $(tr '\n' ' ' < "$L/$3")"
    fi
}
# The restored disk's boots against the baseline: the default (booted
# already, and dumped), the other slot and the default again.
steamos_verify() {
    local L=$R/logs own other
    { read -r own; read -r other; } < "$L/source-steamos-slots.txt"
    steamos_judge_boot "$own" "$own" "default boot"
    steamos_reboot_other restored "$other" || return
    steamos_judge_boot "$other" "$other" "--reboot-other boot"
    steamos_bootstate "$other" source-steamos-other-bootstate.txt restored-steamos-other-bootstate.txt
    steamos_reboot_other restored "$own" || return
    steamos_judge_boot "$own" back "--reboot-other boot back"
    steamos_bootstate "$own" source-bootstate.txt restored-steamos-back-bootstate.txt
}
# A GNOME OS guest (gnomeos51; gnomeos51-tpm, its root in LUKS2 with the key
# sealed to its TPM; docs/design/gnome-os.md, GN7): two versions, each a
# /usr slot (the raw partitions gnomeos_usr_V, its erofs, and
# gnomeos_usr_v_V, its dm-verity hashes) and a UKI on the ESP at /boot
# (EFI/Linux/gnomeos_V.efi); the root is a btrfs top level.  Its boots are
# KDE Linux's (above): the source's default, each other version by
# `bootctl set-oneshot` (a reboot in the same QEMU) and its default again in
# a new QEMU, for the baseline; the restored disk's default (and its dump),
# then each other version the same way (cells a and b).  GNOMEOS_STATE is
# what a boot shows (judge.py's GNOMEOS_BOOT_KEYS): IMAGE_VERSION, /usr's
# slot (its dm-verity device's slaves, GPTNAME=PARTUUID each), the command
# line's usrhash=, systemd-boot's LoaderEntrySelected, the UKIs (their
# names without a boot counter) and /proc/cmdline.  judge.py's gnomeos-*
# forms pick the versions, make the set-oneshot command and judge the boots.
GNOMEOS_STATE='( . /usr/lib/os-release 2>/dev/null; echo "image_version ${IMAGE_VERSION:-none}" )
d=$(readlink -f "$(findmnt -nvo SOURCE /usr 2>/dev/null)" 2>/dev/null); d=${d##*/}
echo "usr $(for s in /sys/class/block/"${d:-none}"/slaves/*; do [ -e "$s" ] && lsblk -dno PARTLABEL,PARTUUID "/dev/${s##*/}" | tr -s " " "="; done | LC_ALL=C sort | paste -sd " " -)"
echo "usrhash $(tr " " "\n" < /proc/cmdline | sed -n "s/^usrhash=//p" | head -n 1)"
f=/sys/firmware/efi/efivars/LoaderEntrySelected-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f
echo "entry $([ -r "$f" ] && tail -c +5 "$f" | tr -d "\0")"
echo "ukis $(ls /boot/EFI/Linux 2>/dev/null | grep -E "^gnomeos_.*[.]efi\$" | sed -E "s/[+][0-9]+(-[0-9]+)?[.]efi\$/.efi/" | LC_ALL=C sort | paste -sd " " -)"
echo "cmdline $(cat /proc/cmdline)"'
# The firmware's Secure Boot and setup mode (efivarfs: the value is the
# byte after the 4-byte attributes, the fifth), the source's and each
# restored boot's.  od reads the whole variable, no -j or -N, which
# uutils' od (Ubuntu 26.10's 0.12) fails on an efivarfs file.
GNOMEOS_SB='for v in SecureBoot SetupMode; do set -- $(od -An -tu1 -v /sys/firmware/efi/efivars/$v-8be4df61-93ca-11d2-aa0d-00e098032b8c 2>/dev/null); echo "$v ${5:-}"; done'
# FILE, a GNOMEOS_SB record, in words for the report: "SecureBoot 1
# SetupMode 0"; a variable it couldn't read "absent" (firmware without Secure
# Boot has neither: gnomeos51's OVMF), and Secure Boot then off.  The records
# themselves are compared as they are.
gnomeos_sb_words() {
    local w
    w=$(sed -E 's/^([A-Za-z]+) *$/\1 absent/' "$1" 2>/dev/null | tr '\n' ' ' | sed 's/ $//')
    [[ $w != "SecureBoot absent"* ]] || w+=": Secure Boot off (no SecureBoot variable)"
    echo "${w:-unread}"
}
# The console's prompt for the root's key (systemd-cryptsetup's, through
# ask-password; console-boot.py types the recovery key at it).
GNOMEOS_PROMPT='please enter (recovery key|passphrase) for disk'
# A TPM policy's record (gnomeos51-tpm; GN7's cells c and d): the root's
# LUKS2 header's JSON (systemd-cryptenroll's list of its slots as well,
# should cryptsetup be missing), pcrlock.json, the ESP's credentials (the
# copy the initrd reads) and systemd-pcrlock predict, for judge.py
# gnomeos-tpm, which keeps only the token's policy fields, the PCRs and
# SHA-256es (never the sealed blob nor pcrlock.json's encrypted PIN).
# luksDump --dump-json-metadata ends its JSON without a newline (gn7a's
# record read "}== enroll"), hence the echo after it.
GNOMEOS_TPM='ls /boot/loader >/dev/null 2>&1; r=/dev/disk/by-partlabel/root
echo "== luks"; cryptsetup luksDump --dump-json-metadata "$r" 2>&1; echo
echo "== enroll"; systemd-cryptenroll "$r" 2>&1
echo "== pcrlock-json"; cat /var/lib/systemd/pcrlock.json 2>&1; echo
echo "== credentials"; sha256sum /boot/loader/credentials/* 2>&1
echo "== predict"; timeout 120 /usr/lib/systemd/systemd-pcrlock predict --json=short 2>/dev/null || echo "(systemd-pcrlock predict --json=short: exit $?)"'
# Exit 0 for a GNOME OS source (gnomeos_source's record).
gnomeos_is() { [[ -s $R/logs/source-gnomeos-versions.txt ]]; }
# For every vm-mount of a GNOME OS disk here (backup, verify, the restored
# journal): VM_MOUNT_GNOMEOS_USR=no, the tree the dump backs up as files
# (/usr's slots are raw partitions, staged by rawpart_stage); and the ESP
# mounted with the FAT time option load gives it (VM_MOUNT_GNOMEOS_ESP_OPTS,
# from the source's dump as load's fat_time_option works it out: the /boot
# mount's tz= or time_offset=, else its sys_tz_minuteswest: 0 is tz=UTC),
# so FAT's local times are read here as load wrote them, whatever this
# host's own sys_tz.  (Modes and owners come from the mount options alone,
# the same on both sides.)  Exit 1 (a FAIL said) when the dump can't say.
gnomeos_env() {
    [[ -f $R/dumps/src.json ]] || return 0
    local o rc
    o=$(python3 -I - "$R/dumps/src.json" 2> "$R/logs/gnomeos-env.err" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
st = d.get("storage") or {}
parts = [p for disk in st.get("disks") or [] for p in disk.get("partitions") or []]
if not any(str(p.get("partlabel") or "").startswith("gnomeos_usr_") for p in parts):
    sys.exit(3)
m = next((m for m in st.get("mounts") or [] if m.get("target") == "/boot" and m.get("fstype") == "vfat"), None)
if m is None:
    sys.exit("no vfat mount at /boot in the dump")
named = [o for o in (str(m.get("options") or "") + "," + str(m.get("super_options") or "")).split(",") if o.startswith(("tz=", "time_offset="))]
tz = st.get("sys_tz_minuteswest")
if named:
    print(named[0])
elif isinstance(tz, int) and not isinstance(tz, bool) and abs(tz) <= 24 * 60:
    print("tz=UTC" if tz == 0 else f"time_offset={-tz}")
else:
    print("")
PY
    ); rc=$?
    ((rc == 0 || rc == 3)) && rm -f "$R/logs/gnomeos-env.err"
    ((rc != 3)) || return 0
    ((rc == 0)) || { bad "gnomeos: the ESP's time option from the source's dump (dumps/src.json): $(tail -n 1 "$R/logs/gnomeos-env.err")"; return 1; }
    export VM_MOUNT_GNOMEOS_USR=no VM_MOUNT_GNOMEOS_ESP_OPTS=$o
    say "note: gnomeos: vm-mount here without /usr (VM_MOUNT_GNOMEOS_USR=no) and the ESP with -o ${o:-nothing more} (the source dump's FAT time, as load mounts it)"
}
# t2-only: mx254luks
# MX 25.4's private guest (docs/design/mx.md, "HoltTest"; no Test2 cell has it, and
# another guest's run does nothing here).  mx_env, for every vm-mount of its disks here
# (backup, verify, the restored journal):
# - VM_MOUNT_CRYPTTAB=1: /home, a LUKS volume of its own that fstab names by its
#   crypttab name, is mounted too, and a mount of fstab's that isn't there fails
#   vm-mount, and so the run.  Run mxl1 had /home on neither side, and only
#   vm-mount's logs said so.
# - VM_MOUNT_FAT_OPTS: the ESP's FAT time option as load's fat_time_option has it from
#   the source's dump (as gnomeos_env's).  sysvinit's hwclock gives MX's kernel the
#   time zone (Paris: sys_tz_minuteswest -60), so load writes the ESP with
#   time_offset=60, and read without it here its files are an hour newer than the
#   source's (mxl1: EFI/debian).
# Exit 1 (a FAIL said) when the dump can't say.
mx_env() {
    [[ $G == mx254luks ]] || return 0
    local o
    o=$(python3 -I - "$R/dumps/src.json" 2> "$R/logs/mx-env.err" <<'PY'
import json, sys
st = json.load(open(sys.argv[1])).get("storage") or {}
m = next((m for m in st.get("mounts") or [] if m.get("target") == "/boot/efi" and m.get("fstype") == "vfat"), None)
if m is None:
    sys.exit("no vfat mount at /boot/efi in the dump")
named = [o for o in (str(m.get("options") or "") + "," + str(m.get("super_options") or "")).split(",") if o.startswith(("tz=", "time_offset="))]
tz = st.get("sys_tz_minuteswest")
if named:
    print(named[0])
elif isinstance(tz, int) and not isinstance(tz, bool) and abs(tz) <= 24 * 60:
    print("tz=UTC" if tz == 0 else f"time_offset={-tz}")
else:
    sys.exit(f"no time zone of the source's kernel in the dump (sys_tz_minuteswest {tz})")
PY
    ) || { bad "mx254luks: the ESP's time option from the source's dump (dumps/src.json): $(tail -n 1 "$R/logs/mx-env.err")"; return 1; }
    rm -f "$R/logs/mx-env.err"
    export VM_MOUNT_CRYPTTAB=1 VM_MOUNT_FAT_OPTS=$o
    say "note: mx254luks: vm-mount here with every mount of fstab's or none (VM_MOUNT_CRYPTTAB=1), and the ESP with -o $o (the source dump's FAT time, as load mounts it)"
}
# mx_home: /home's own files are in both fsmeta records, so the comparison is of them too.
mx_home() {
    [[ $G == mx254luks ]] || return 0
    local w n=()
    # (The record is one long line of JSON, {"PATH": {...}, ...}: a line a brace, for grep's sake.)
    for w in src dst; do n+=("$(zstd -dcfq "$(ht_meta "$w")" 2>/dev/null | tr '{' '\n' | grep -acE '"home/tester/([^"\]|\\.)+": $')"); done
    if ((n[0] > 0 && n[1] > 0)); then
        ok "mx254luks: /home, a LUKS volume of its own, is compared too: ${n[0]} paths under home/tester in the source's record, ${n[1]} in the restored disk's"
    else
        bad "mx254luks: /home isn't compared: ${n[0]} paths under home/tester in the source's record, ${n[1]} in the restored disk's (logs/backup-mount.log, logs/verify-mount.log)"
    fi
}
# t2-only-end
# t2-only: uc24-fde
# uc24-fde's record of a boot (UCFDE above), for judge.py's ucfde-boot and ucfde-same:
# the mode, Secure Boot, the two LUKS UUIDs and what is mounted of them, what
# snap-bootstrap said of opening them (the journal; unlocked.json, which snapd 2.76 writes
# in run mode with the key each volume was opened by; degraded.json, which only a recover
# mode that fell back writes), and what must be the source's.  The recovery key leaves the
# guest as a SHA-256 only, and a key anywhere else in the record as <KEY>.
UCFDE_STATE='{ exec 2>&1
timeout 300 snap wait system seed.loaded
echo "== cmdline"; cat /proc/cmdline
echo "== secure-boot"; set -- $(od -An -tu1 -v /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c); echo "${5:-absent}"
for r in data save; do echo "== luks-$r"; blkid -c /dev/null -s UUID -o value -t LABEL=ubuntu-$r-enc; done
echo "== mounts"; for m in data ubuntu-save; do echo "$m $(findmnt -nro SOURCE --mountpoint /run/mnt/$m | head -n 1)"; done
echo "== journal"; journalctl -b -o cat --no-pager | grep -iE "encrypted device|error with keyslot|cannot unlock|enter (the )?(passphrase|pin|recovery key)"
for j in unlocked degraded; do echo "== $j.json"; if [ -e /run/snapd/snap-bootstrap/$j.json ]; then cat /run/snapd/snap-bootstrap/$j.json; echo; else echo absent; fi; done
echo "== snap-list"; timeout 120 snap list --all
echo "== snap-recovery"; timeout 120 snap recovery
echo "== modeenv"; cat /var/lib/snapd/modeenv
echo "== mark-data"; cat /run/mnt/data/bko-mark
echo "== mark-save"; cat /run/mnt/ubuntu-save/bko-mark
echo "== recovery-keys"; a=$(timeout 120 snap recovery --show-keys 2>/dev/null); k=$(printf "%s\n" "$a" | sed -n "s/^recovery: *//p" | head -n 1)
if printf "%s\n" "$k" | grep -Eqx "[0-9]{5}(-[0-9]{5}){7}"; then echo "recovery $(printf %s "$k" | sha256sum | cut -d" " -f1)"; echo "all $(printf "%s\n" "$a" | sha256sum | cut -d" " -f1)"; else echo "no recovery key in its output"; fi
echo "== end"; } | sed -E "s/[0-9]{5}(-[0-9]{5}){7}/<KEY>/g"'
# `snap revert hello` with no way out of the guest (its SSH comes from QEMU's own subnet,
# which has a route still), and what hello is before and after.
UCFDE_REVERT='{ exec 2>&1
echo "== before"; timeout 120 snap list --all hello
ip route add unreachable default metric 0; ip -6 route add unreachable default metric 1
echo "== offline"; command -v ip >/dev/null || echo "no ip"; ip route get 1.1.1.1 >/dev/null 2>&1 && echo "a route to 1.1.1.1"; ip -6 route get 2001:4860:4860::8888 >/dev/null 2>&1 && echo "a route to 2001:4860:4860::8888"
echo "== revert"; timeout 600 snap revert hello; echo "exit $?"
echo "== after"; timeout 120 snap list --all hello
echo "== current"; readlink /var/snap/hello/current; cat /var/snap/hello/current/bko-data*
echo "== run"; timeout 120 snap run hello; echo "exit $?"
echo "== end"; } | sed -E "s/[0-9]{5}(-[0-9]{5}){7}/<KEY>/g"'
# NAME FORM ARG...: judge.py FORM ARG..., into logs/ucfde-NAME.txt, each of its PASS, FAIL
# and HARNESS lines a line of the report.  One that says nothing is a harness failure.
ucfde_judge() {
    local f=$R/logs/ucfde-$1.txt l rc good=0 not=0; shift
    python3 "$HERE/judge.py" "$@" > "$f" 2>&1; rc=$?
    while IFS= read -r l; do
        case $l in
            "PASS "*) ok "${l#PASS }"; good=$((good + 1)) ;;
            "FAIL "*) bad "${l#FAIL }"; not=$((not + 1)) ;;
            "HARNESS "*) harness "${l#HARNESS }"; not=$((not + 1)) ;;
        esac
    done < "$f"
    ((rc == 0 && good > 0 && not == 0)) || ((rc == 1 && not > 0)) ||
        harness "uc24-fde: judge.py $1 exits $rc with $good PASS and $not other lines (logs/${f##*/}): $(tail -n 1 "$f")"
}
# source|restored: the running guest's boot, recorded and judged on its own.
ucfde_boot() {
    TMO=1200 sshk "$gkey" "$UCFDE_STATE" > "$R/logs/$1-ucfde.txt" 2>&1
    ucfde_judge "$1-boot" ucfde-boot "$1" "$R/logs/$1-ucfde.txt" "$R/logs/$1-serial.log"
}
# The LUKS2 headers: on Ubuntu Core dump keeps them unasked, as a user's does, in
# /run/bko-holt/luks-headers.  They go beside the layout, where load looks.  (By tar over
# ssh: scp needs an sftp-server in the guest.)
ucfde_headers_fetch() {
    rm -f "$S"/luks2-header-*.img
    sshk "$gkey" 'cd /run/bko-holt/luks-headers && tar cf - luks2-header-*.img' 2> "$R/logs/ucfde-headers-fetch.err" | tar xf - --no-same-owner -C "$S" 2>> "$R/logs/ucfde-headers-fetch.err"
    if [[ $(compgen -G "$S/luks2-header-*.img" | wc -l) == 2 ]]; then
        ok "uc24-fde: the LUKS2 headers the dump kept by default (no --keep-luks-header) copied beside the layout: $(cd "$S" && echo luks2-header-*.img)"
    else
        bad "uc24-fde: the dump's two LUKS2 headers (/run/bko-holt/luks-headers) aren't beside the layout: $(tail -n 1 "$R/logs/ucfde-headers-fetch.err")"
    fi
}
# What the source's boot did to its copies, which the restored disk then boots on: a note.
ucfde_left() {
    local a=$R/tmp/ucfde-vars-guest.json b=$R/tmp/ucfde-vars-left.json v="" state=written
    ! cmp -s "$GTPM/tpm2-00.permall" "$R/source.tpm/tpm2-00.permall" || state=unchanged
    virt-fw-vars -i "$GVFROM" --output-json "$a" >/dev/null 2>&1 && virt-fw-vars -i "$R/source-vars.fd" --output-json "$b" >/dev/null 2>&1 &&
        v=$(python3 "$HERE/judge.py" ucfde-vars "$a" "$b" 2>&1 | tail -n 1)
    say "note: uc24-fde: after the source's boot: ${v:-its Secure Boot variables not compared (virt-fw-vars)}; its TPM state $state"
    rm -f "$a" "$b"
}
# The share's key file: the recovery key as the 16 bytes its keyslot holds, by the command
# a user has for it (the digits on stdin).
ucfde_key() {
    rm -f "$S/passphrase"
    if "$S/bko-holt" recovery-key-file "$S/passphrase" < "$gpass" > "$R/logs/recovery-key-file.txt" 2>&1 && [[ $(stat -c %s "$S/passphrase") == 16 ]]; then return 0; fi
    rm -f "$S/passphrase"
    bad "bko-holt recovery-key-file: no key file for load (logs/recovery-key-file.txt)"
    return 1
}
# The same machine, for the restored disk's boot: copies of R/source.tpm and
# R/source-vars.fd as the source's boot left them.  Exit 1 without them: on any others the
# disk can't unlock, and the run would say nothing of the restore.
ucfde_same_machine() {
    rm -rf "$R/restored-same.tpm" "$R/restored-same-vars.fd"
    [[ -s $R/source.tpm/tpm2-00.permall && -s $R/source-vars.fd ]] &&
        cp -a "$R/source.tpm" "$R/restored-same.tpm" && chmod -R u+w "$R/restored-same.tpm" &&
        cp "$R/source-vars.fd" "$R/restored-same-vars.fd" && chmod u+w "$R/restored-same-vars.fd" && return 0
    harness "cell c: no copy of the TPM and the variable store the source's boot left (source.tpm, source-vars.fd: run the source phase again)"
    return 1
}
# The restored disk's LUKS2 headers, read out of its image before anything boots it.
ucfde_headers() { ucfde_judge headers ucfde-headers "$R/dumps/src.json" "$S" "${dst[0]}" "$R/tmp"; }
# The restored disk's boot: its own evidence, then all that must be the source's.
ucfde_cell_c() {
    ucfde_boot restored
    ucfde_judge same ucfde-same "$R/logs/source-ucfde.txt" "$R/logs/restored-ucfde.txt" "$(tr -d '[:space:]' < "$gpass" | sha256sum | cut -d' ' -f1)"
}
# Last of all: it changes the restored system (whose boot is a throwaway one).
ucfde_revert() {
    TMO=1200 sshk "$gkey" "$UCFDE_REVERT" > "$R/logs/restored-ucfde-revert.txt" 2>&1
    ucfde_judge revert ucfde-revert "$R/logs/restored-ucfde-revert.txt"
}
# t2-only-end
# WHO VERSION: the running guest's next boot is VERSION's UKI (judge.py
# gnomeos-oneshot's bootctl set-oneshot, the entry ID `bootctl list` gives
# its first profile), a reboot in the same QEMU.  Exit 1 (a FAIL said) when
# it doesn't boot.
gnomeos_oneshot() {
    local who=$1 v=$2 cmd f=$R/logs/$1-gnomeos-oneshot-$2.txt l=$R/tmp/gnomeos-bootctl-list.json lj=()
    sshk "$gkey" 'bootctl list --json=short' > "$l" 2>/dev/null && lj=("$l")
    cmd=$(python3 "$HERE/judge.py" gnomeos-oneshot "$v" "${lj[@]}" 2>&1) || { bad "gnomeos: $who: $cmd"; return 1; }
    rm -f "$l"
    sshk "$gkey" "$cmd" > "$f" 2>&1 || { bad "gnomeos: $who: $cmd: $(tail -n 1 "$f") (logs/${f##*/})"; return 1; }
    vm_reboot "$gkey" || { bad "gnomeos: $who: version $v by $cmd boots (no SSH; logs/$who-serial.log)"; return 1; }
}
# WHO (source, restored, restored-d-before, restored-d-after): the TPM
# policy's record (GNOMEOS_TPM) in logs/WHO-tpm-policy.txt, and a note of
# its PCRs: whether PCR 5 (the GPT) is in it.
gnomeos_tpm() {
    local raw=$R/tmp/$1-tpm-raw.txt f=$R/logs/$1-tpm-policy.txt
    TMO=300 sshk "$gkey" "$GNOMEOS_TPM" > "$raw" 2>&1
    python3 "$HERE/judge.py" gnomeos-tpm "$raw" > "$f" 2>&1; rm -f "$raw"
    say "note: gnomeos: $1's TPM policy: $(python3 "$HERE/judge.py" gnomeos-policy "$f" 2>&1 | head -n 1) (logs/${f##*/})"
}
# The source's baseline (logs/source-gnomeos-V.txt, one a version, and the
# other versions' boot states; source-gnomeos-versions.txt, the default
# first), its Secure Boot state, with GTPM its TPM policy (the kept LUKS2
# header's tokens among it), and /.bko-holt/rawpart made in its root, the
# mount point the raw images are bound at for the backup.  Exit 1 when the
# run can go no further.
gnomeos_source() {
    local L=$R/logs v out booted others=() args=()
    sshk "$gkey" "$GNOMEOS_STATE" > "$L/source-gnomeos-first.txt" 2>&1
    out=$(python3 "$HERE/judge.py" gnomeos-others "$L/source-gnomeos-first.txt" 2>&1) ||
        { bad "gnomeos: the source's versions: $out (logs/source-gnomeos-first.txt)"; return 1; }
    read -ra others <<<"${out//$'\n'/ }"
    booted=$(sed -n 's/^image_version //p' "$L/source-gnomeos-first.txt")
    args=("$booted=$L/source-gnomeos-$booted.txt")
    for v in "${others[@]}"; do
        gnomeos_oneshot source "$v" || return 1
        sshk "$gkey" "$GNOMEOS_STATE" > "$L/source-gnomeos-$v.txt" 2>&1
        bootstate "$gkey" > "$L/source-gnomeos-$v-bootstate.txt"
        bootstate_known "$L/source-gnomeos-$v-bootstate.txt" || return 1
        args+=("$v=$L/source-gnomeos-$v.txt")
    done
    if ((${#others[@]})); then
        vm_down "$gkey"
        gvars source; local vfw=("${VFW[@]}")
        CONSOLE_KEY=$ckey vm_up "${src[0]}" "$L/source-serial-3.log" "${fw[@]}" "${vfw[@]}" "${extra_src[@]}"
        vm_wait "$gkey" || { bad "gnomeos: the source boots its default $booted again (no SSH; logs/source-serial-3.log)"; return 1; }
        sshk "$gkey" "$GNOMEOS_STATE" > "$L/source-gnomeos-$booted.txt" 2>&1
        cmp -s "$L/source-gnomeos-first.txt" "$L/source-gnomeos-$booted.txt" ||
            { bad "gnomeos: the source's default boot after ${others[*]} isn't its first: $(diff "$L/source-gnomeos-first.txt" "$L/source-gnomeos-$booted.txt" | grep '^[<>]' | head -2 | tr '\n' ' ')"; return 1; }
    else
        cp "$L/source-gnomeos-first.txt" "$L/source-gnomeos-$booted.txt"
    fi
    python3 "$HERE/judge.py" gnomeos-baseline "${args[@]}" > "$L/source-gnomeos-baseline.txt" 2>&1 ||
        { bad "gnomeos: the source's boots: $(grep '^DIFF' "$L/source-gnomeos-baseline.txt" | head -3 | tr '\n' ' ')(logs/source-gnomeos-baseline.txt)"; return 1; }
    sshk "$gkey" "$GNOMEOS_SB" > "$L/source-gnomeos-sb.txt" 2>&1
    [[ -z $GTPM ]] || gnomeos_tpm source
    sshk "$gkey" 'mkdir -p /.bko-holt/rawpart' ||
        { bad "gnomeos: make /.bko-holt/rawpart in the source's root (the raw images' mount point for the backup)"; return 1; }
    printf '%s\n' "$booted" "${others[@]}" > "$L/source-gnomeos-versions.txt"
    ok "gnomeos: the source booted its default $booted$( ((${#others[@]})) && echo ", ${others[*]} by bootctl set-oneshot and $booted again"), each with its own IMAGE_VERSION, /usr slot (its usrhash= halves) and UKI ($(gnomeos_sb_words "$L/source-gnomeos-sb.txt"))"
}
# VERSION HOW: the restored boot's state (logs/restored-gnomeos-VERSION.txt)
# held to the source's boot of VERSION.
gnomeos_judge_boot() {
    local L=$R/logs v=$1 how=$2
    sshk "$gkey" "$GNOMEOS_STATE" > "$L/restored-gnomeos-$v.txt" 2>&1
    if python3 "$HERE/judge.py" gnomeos-boot "$L/source-gnomeos-$v.txt" "$L/restored-gnomeos-$v.txt" "$v" > "$L/restored-gnomeos-$v-judge.txt" 2>&1; then
        ok "gnomeos: the restored $how boot of $v is the source's: IMAGE_VERSION, /usr on gnomeos_usr_$v and gnomeos_usr_v_$v (the same PARTUUIDs and usrhash=), the entry, the UKIs and the command line"
    else
        bad "gnomeos: the restored $how boot of $v isn't the source's: $(grep '^DIFF' "$L/restored-gnomeos-$v-judge.txt" | head -4 | tr '\n' ' ')(logs/restored-gnomeos-$v-judge.txt)"
    fi
}
# The restored disk's first boot (verify's), right after it answers SSH:
# its Secure Boot state as the source's and, with GTPM, cell c: it booted
# on a copy of the source's TPM and uefi-vars.fd (phase_verify's dvfw), the
# same machine, and must unlock unattended (no prompt on its console),
# with the kept LUKS2 header's tokens the source's.
gnomeos_cell_c() {
    local L=$R/logs n
    sshk "$gkey" "$GNOMEOS_SB" > "$L/restored-gnomeos-sb.txt" 2>&1
    if cmp -s "$L/source-gnomeos-sb.txt" "$L/restored-gnomeos-sb.txt"; then
        ok "gnomeos: the restored disk's Secure Boot state is the source's ($(gnomeos_sb_words "$L/restored-gnomeos-sb.txt"))"
    else
        bad "gnomeos: the restored disk's Secure Boot state: $(gnomeos_sb_words "$L/restored-gnomeos-sb.txt"), the source's $(gnomeos_sb_words "$L/source-gnomeos-sb.txt")"
    fi
    [[ -n $GTPM ]] || return 0
    n=$(grep -aciE "$GNOMEOS_PROMPT" "$L/restored-serial.log")
    sshk "$gkey" 'journalctl -b -o cat --no-pager -u "systemd-cryptsetup@*" 2>/dev/null | grep -i tpm2 | head -n 20' > "$L/restored-cryptsetup-journal.txt" 2>&1
    if ((n == 0)); then
        ok "cell c: the restored disk unlocked unattended on a copy of the source's TPM and uefi-vars.fd: no recovery key prompt on its console ($(head -n 1 "$L/restored-cryptsetup-journal.txt" | grep . || echo "no TPM2 line in systemd-cryptsetup's journal"))"
    else
        bad "cell c: the recovery key was asked for ($n prompts on the console, logs/restored-serial.log), on a copy of the source's TPM and uefi-vars.fd"
    fi
    gnomeos_tpm restored
    local a b
    a=$(grep '^tokens ' "$L/source-tpm-policy.txt" 2>/dev/null) b=$(grep '^tokens ' "$L/restored-tpm-policy.txt")
    if [[ -n $a && $a == "$b" && $a != *unread* ]]; then
        ok "cell c: the kept LUKS2 header's tokens are the source's: ${a#tokens }"
    else
        bad "cell c: the LUKS2 header's tokens: ${b#tokens } (the source's: ${a#tokens })"
    fi
}
# bko-holt gnomeos-check in the restored guest (load runs it in its boot
# stage too: gnomeos_load_check): every UKI's usrhash= a restored slot's root
# hash, read off the restored GPT, and the ESP's files the dump's.
gnomeos_check() {
    local f=$R/logs/restored-gnomeos-check.txt
    gput "$gkey" "$S/layout.json" /root/layout.json
    if sshk "$gkey" 'ls /boot/loader >/dev/null 2>&1; /root/bko-holt gnomeos-check /root/layout.json /boot /dev/vda; r=$?; rm -f /root/layout.json; exit $r' > "$f" 2>&1; then
        ok "gnomeos: bko-holt gnomeos-check in the restored guest: $(grep '^gnomeos: [0-9]' "$f" | head -n 1)"
    else
        bad "gnomeos: bko-holt gnomeos-check in the restored guest: $(grep -v warning "$f" | tail -n 2 | tr '\n' ' ')(logs/${f##*/})"
    fi
}
# The rescuer's load log: its boot stage's gnomeos-check (which only warns,
# so the load goes on) must have passed.
gnomeos_load_check() {
    local f=$R/logs/rebuild-load.log line
    line=$(grep -a 'gnomeos: [0-9][0-9]* UKIs, each usrhash=' "$f" | tail -n 1)
    if grep -aq 'gnomeos: [0-9][0-9]* mismatches between' "$f"; then
        bad "load's gnomeos-check: $(grep -a 'gnomeos: [0-9][0-9]* mismatches between' "$f" | tail -n 1) (logs/rebuild-load.log)"
    elif [[ -n $line ]]; then
        ok "load's gnomeos-check passed: ${line#*gnomeos: }"
    else
        bad "load's log has no gnomeos-check result (logs/rebuild-load.log)"
    fi
}
# The restored disk's boots against the baseline: the default (booted
# already, and dumped), then each other version by set-oneshot in the same
# (--snapshot) QEMU; each other version's boot state may have no line the
# source's lacked.
gnomeos_verify() {
    local L=$R/logs v booted others=()
    { read -r booted; mapfile -t others; } < "$L/source-gnomeos-versions.txt"
    gnomeos_judge_boot "$booted" default
    for v in "${others[@]}"; do
        gnomeos_oneshot restored "$v" || return
        gnomeos_judge_boot "$v" set-oneshot
        bootstate "$gkey" > "$L/restored-gnomeos-$v-bootstate.txt"
        if diff -q <(head -1 "$L/source-gnomeos-$v-bootstate.txt") <(head -1 "$L/restored-gnomeos-$v-bootstate.txt") >/dev/null \
            && [[ -z $(comm -13 <(tail -n +2 "$L/source-gnomeos-$v-bootstate.txt") <(tail -n +2 "$L/restored-gnomeos-$v-bootstate.txt")) ]]; then
            ok "gnomeos: $v's boot state as the source's ($(head -1 "$L/restored-gnomeos-$v-bootstate.txt"))"
        else
            bad "gnomeos: $v's boot state: source $(tr '\n' ' ' < "$L/source-gnomeos-$v-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-gnomeos-$v-bootstate.txt")"
        fi
    done
}
# Cell d (GTPM): the restored disk on a new machine, after verify's boots:
# an empty TPM (R/restored.tpm) and a fresh variable store in setup mode
# (R/restored-setup-vars.fd, OVMF_VARS_4M.fd: no PK) with Secure Boot's
# firmware, where systemd-boot enrolls the ESP's loader/keys/auto by itself
# (secure-boot-enroll=if-safe, in a VM) and resets.  The TPM2 token can't
# unseal there: the recovery key is asked for and console-boot.py types it.
# Then GNOME's three re-seal commands (51's form, gnome-os.md "TPM2") over
# SSH, systemd-cryptenroll unlocking with the recovery key (as typed, from
# a file in the guest's /run, removed after), and a reboot in the same QEMU
# that must unlock unattended.  HT_GNOMEOS_D_NOSB=1 (the fallback should
# the enrolment not run unattended): the same with Secure Boot off.
gnomeos_cell_d() {
    [[ -n $GTPM ]] && gnomeos_is || return 0
    local L=$R/logs log=$R/logs/restored-d-serial.log nosb=() n sb sm size rc f=$R/logs/restored-d-reseal.txt
    say "== cell d: the restored disk on a new machine (an empty TPM, a fresh variable store in setup mode$([[ ${HT_GNOMEOS_D_NOSB:-} == 1 ]] && echo ", Secure Boot off: HT_GNOMEOS_D_NOSB=1"))"
    rm -rf "$R/restored.tpm"; mkdir -m 700 "$R/restored.tpm"
    rm -f "$R/restored-setup-vars.fd"
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$R/restored-setup-vars.fd" || { bad "cell d: a variable store in setup mode (/usr/share/OVMF/OVMF_VARS_4M.fd)"; return; }
    [[ ${HT_GNOMEOS_D_NOSB:-} != 1 ]] || nosb=(--no-secure-boot)
    CONSOLE_KEY=$ckey vm_up "${dst[0]}" "$log" --snapshot "${fw[@]}" "${nosb[@]}" --tpm "$R/restored.tpm" --uefi-vars "$R/restored-setup-vars.fd" "${extra_dst[@]}"
    if ! vm_wait "$gkey"; then
        bad "cell d: the restored disk boots on a new TPM and a setup-mode store, the recovery key typed (no SSH; logs/restored-d-serial.log)"; vm_down "$gkey"; return
    fi
    n=$(grep -aciE "$GNOMEOS_PROMPT" "$log")
    if ((n > 0)); then
        ok "cell d: on a new TPM the recovery key was asked for, typed by console-boot.py ($n prompts), and the restored disk booted"
    else
        bad "cell d: no recovery key prompt on a new TPM (logs/restored-d-serial.log): what unlocked the root?"
    fi
    sshk "$gkey" "$GNOMEOS_SB" > "$L/restored-d-sb.txt" 2>&1
    sb=$(sed -n 's/^SecureBoot //p' "$L/restored-d-sb.txt") sm=$(sed -n 's/^SetupMode //p' "$L/restored-d-sb.txt")
    if [[ ${HT_GNOMEOS_D_NOSB:-} == 1 ]]; then
        if [[ $sb == 0 ]]; then ok "cell d: Secure Boot off (HT_GNOMEOS_D_NOSB=1; SetupMode ${sm:-unread})"; else bad "cell d: SecureBoot ${sb:-unread} with --no-secure-boot (HT_GNOMEOS_D_NOSB=1)"; fi
    elif [[ $sb == 1 && $sm == 0 ]]; then
        ok "cell d: Secure Boot on, out of setup mode: systemd-boot enrolled the ESP's loader/keys/auto (SecureBoot 1, SetupMode 0)"
    else
        bad "cell d: SecureBoot ${sb:-unread}, SetupMode ${sm:-unread}, not 1 and 0: systemd-boot didn't enroll loader/keys/auto from setup mode (logs/restored-d-serial.log; HT_GNOMEOS_D_NOSB=1 runs the cell with Secure Boot off)"
    fi
    gnomeos_tpm restored-d-before
    : > "$f"
    printf '%s' "$(cat "$gpass")" | sshk "$gkey" 'umask 077; cat > /run/bko-ht1-rk' ||
        { bad "cell d: the recovery key's file in the guest's /run"; vm_down "$gkey"; return; }
    local c cmds=('/usr/lib/systemd/systemd-pcrlock remove-policy'
        '/usr/lib/systemd/systemd-pcrlock make-policy --location=770 --pcr=0+1+2+3+4+5+7+11+14+15'
        'systemd-cryptenroll --wipe-slot=tpm2 --tpm2-device=auto --unlock-key-file=/run/bko-ht1-rk /dev/disk/by-partlabel/root')
    rc=0
    for c in "${cmds[@]}"; do
        echo "== $c" >> "$f"
        TMO=600 sshk "$gkey" "ls /boot/loader >/dev/null 2>&1; $c" >> "$f" 2>&1; rc=$?
        echo "== exit $rc" >> "$f"
        if ((rc != 0)) && [[ $c == *remove-policy ]]; then
            say "note: cell d: $c: exit $rc (no policy to remove on a new TPM?): $(grep -v '^==' "$f" | tail -n 1) (logs/${f##*/})"; rc=0
        elif ((rc != 0)); then
            bad "cell d: the re-seal: $c: exit $rc: $(grep -v '^==' "$f" | tail -n 1) (logs/${f##*/})"; break
        fi
    done
    sshk "$gkey" 'rm -f /run/bko-ht1-rk'
    ((rc == 0)) || { vm_down "$gkey"; return; }
    gnomeos_tpm restored-d-after
    local cred; cred=$(grep -E '^credential [^ ]*pcrlock' "$L/restored-d-after-tpm-policy.txt" | head -n 1)
    if [[ -z $cred ]]; then
        bad "cell d: no pcrlock credential on the ESP's loader/credentials after the re-seal (logs/restored-d-after-tpm-policy.txt)"
    elif grep -qxF "$cred" "$L/restored-d-before-tpm-policy.txt"; then
        say "note: cell d: the ESP's pcrlock credential is as before the re-seal: ${cred#credential }"
    fi
    if cmp -s <(grep '^pcrlock-json-sha256 ' "$L/restored-d-before-tpm-policy.txt") <(grep '^pcrlock-json-sha256 ' "$L/restored-d-after-tpm-policy.txt"); then
        say "note: cell d: /var/lib/systemd/pcrlock.json is as before the re-seal"
    fi
    ok "cell d: re-sealed by GNOME's three commands (logs/${f##*/}): $(grep '^tokens ' "$L/restored-d-after-tpm-policy.txt" | sed 's/^tokens //')"
    size=$(stat -c %s "$log")
    if ! vm_reboot "$gkey"; then
        bad "cell d: the restored disk boots again after the re-seal (no SSH; logs/restored-d-serial.log)"; vm_down "$gkey"; return
    fi
    n=$(tail -c +$((size + 1)) "$log" | grep -aciE "$GNOMEOS_PROMPT")
    sshk "$gkey" 'journalctl -b -o cat --no-pager -u "systemd-cryptsetup@*" 2>/dev/null | grep -i tpm2 | head -n 20' > "$L/restored-d-cryptsetup-journal.txt" 2>&1
    if ((n == 0)); then
        ok "cell d: after the re-seal the restored disk boots unattended: no recovery key prompt, SSH ($(head -n 1 "$L/restored-d-cryptsetup-journal.txt" | grep . || echo "no TPM2 line in systemd-cryptsetup's journal"))"
    else
        bad "cell d: the boot after the re-seal asked for the recovery key again ($n prompts; logs/restored-d-serial.log)"
    fi
    vm_down "$gkey"
}

# t2-only: rolog
# HT_ROLOG's checks (above).  The two targets, by the names dirty-guest.sh and
# make-dirty give them: "future", the root the source's default doesn't boot,
# and "init".  R/logs/rolog/ has targets.tsv as make-dirty writes it, so that
# its --check can look at the source's overlay from the host.
rolog_field() { awk -F'\t' -v t="$1" -v n="$2" '$1 == t { print $n }' "$R/logs/rolog/targets.tsv"; }
# In the guest, for the filesystem UUIDs given: "UUID TYPE BYTES SHA256 LOG",
# read from the device itself.
ROLOG_STATE='for u in "$@"; do
d=$(blkid -U "$u") || { echo "$u gone"; continue; }
t=$(blkid -p -s TYPE -o value "$d")
case $t in
    btrfs) s=$(btrfs inspect-internal dump-super "$d" | awk "\$1 == \"log_root\" { print \"log_root=\" \$2 }") ;;
    ext4) if dumpe2fs -h "$d" 2>/dev/null | grep "^Filesystem features:" | grep -qw needs_recovery; then s=needs_recovery; else s=clean; fi ;;
    *) s=unknown ;;
esac
echo "$u $t $(blockdev --getsize64 "$d") $(dd if="$d" bs=4M iflag=direct status=none | sha256sum | cut -d" " -f1) $s"
done'
# STAGE: both targets' logs are dirty and, past after-reset, their sha256 is
# what it was after the reset (logs/rolog-state-STAGE.txt).
rolog_state() {
    local stage=$1 L=$R/logs u t bytes sha st n=0 why="" said="" first
    sshk "$gkey" "set -- $(cat "$L/rolog/uuids"); $ROLOG_STATE" > "$L/rolog-state-$stage.txt" 2>&1
    first=$L/rolog-state-after-reset.txt
    while read -r u t bytes sha st; do
        case $t:$st in
            btrfs:log_root=0|btrfs:log_root=) why+=" $u: clean ($st);" ;;
            btrfs:log_root=*|ext4:needs_recovery) n=$((n + 1)) ;;
            *) why+=" $u: not dirty ($t $st);" ;;
        esac
        [[ $stage == after-reset || $sha == "$(awk -v u="$u" '$1 == u { print $4 }' "$first")" ]] || why+=" $u: written (sha256 $sha);"
        said+=" $t $st sha256 ${sha:0:16};"
    done < "$L/rolog-state-$stage.txt"
    if [[ $n == 2 && -z $why ]]; then
        ok "rolog: $stage: both logs dirty$([[ $stage == after-reset ]] || echo ", both devices unwritten"):${said%;}"
    else
        bad "rolog: $stage:${why:- $n of 2 dirty targets} (logs/rolog-state-$stage.txt)"; return 1
    fi
}
# The source, up on its default root: dirty both targets and reset it, then
# wait for its next boot (of the default, which mounts neither).
rolog_dirty() {
    local L=$R/logs marker t tok args=() id now end u uuids=()
    rm -rf "$L/rolog"; mkdir -p "$L/rolog"; echo "$G" > "$L/rolog/guest"
    marker=$(od -An -tx1 -N4 /dev/urandom | tr -d ' \n')
    for t in future init; do tok=$(od -An -tx1 -N16 /dev/urandom | tr -d ' \n'); args+=("$t=$tok"); done
    gput "$gkey" "$T/rolog/dirty-guest.sh" /run/dirty-guest.sh || { bad "rolog: copy dirty-guest.sh to the source"; return 1; }
    id=$(TMO=20 sshk "$gkey" cat /proc/sys/kernel/random/boot_id) && [[ -n $id ]] || { bad "rolog: no boot ID from the source"; return 1; }
    # (The reset takes the connection with it: judged by what was said before it.)
    TMO=300 sshk "$gkey" "bash /run/dirty-guest.sh $G $marker ${args[*]} 2>&1" > "$L/rolog-dirty.txt" 2>&1
    grep -qx 'BKO reset' "$L/rolog-dirty.txt" || { bad "rolog: dirty-guest.sh did not reach its reset: $(tail -n 1 "$L/rolog-dirty.txt")"; return 1; }
    end=$((SECONDS + 600))
    while :; do
        now=$(TMO=8 sshk "$gkey" cat /proc/sys/kernel/random/boot_id 2>/dev/null) && [[ -n $now && $now != "$id" ]] && break
        ((SECONDS < end)) || { bad "rolog: the source didn't boot again after its reset (logs/source-serial*.log)"; return 1; }
        sleep 1
    done
    for t in "${args[@]}"; do
        u=$(awk -v t="${t%%=*}" '$1 == "BKO" && $2 == "target" && $3 == t { print $6 }' "$L/rolog-dirty.txt")
        [[ -n $u ]] || { bad "rolog: dirty-guest.sh named no filesystem for ${t%%=*}"; return 1; }
        uuids+=("$u")
    done
    echo "${uuids[*]}" > "$L/rolog/uuids"
    ok "rolog: the source's other root and init LV written (/bko-rolog-$marker, fsynced) and the machine reset with no unmount; it booted again"
    rolog_state after-reset || return 1
    local i=0 type bytes sha st
    : > "$L/rolog/targets.tsv"
    for t in "${args[@]}"; do
        read -r _ type bytes sha st < <(awk -v u="${uuids[i]}" '$1 == u' "$L/rolog-state-after-reset.txt")
        printf '%s\t%s\t%s\tbko-rolog-%s\t%s\tdirty %s\t%s\t%s\tabsent\ttoken\n' "${t%%=*}" "$type" "${uuids[i]}" "$marker" "${t#*=}" "$st" "$bytes" "$sha" >> "$L/rolog/targets.tsv"
        i=$((i + 1))
    done
    sshk "$gkey" "lsblk -dno LABEL \"\$(blkid -U ${uuids[0]})\"" > "$L/rolog/future-label" 2>&1
    sshk "$gkey" "$ABROOT_STATE" > "$L/rolog-abroot-state.txt" 2>&1
    if cmp -s "$L/source-abroot.txt" "$L/rolog-abroot-state.txt"; then
        ok "rolog: after the reset the source's default boot is as before (ABRoot's state), the other root $(cat "$L/rolog/future-label")"
    else
        bad "rolog: after the reset the source's default boot differs: $(diff "$L/source-abroot.txt" "$L/rolog-abroot-state.txt" | grep '^[<>]' | head -4 | tr '\n' ' ')"
    fi
}
# FILE (a dump): boot.abroot's codes, what was read, and its warnings.
rolog_abroot() {
    python3 -I - "$1" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
a = d["boot"]["abroot"]
roots = " ".join("%s:%s:%s" % (r["label"], "present" if r["present"] else "future", str(r["read"]).lower()) for r in sorted(a["roots"], key=lambda r: not r["present"]))
print("codes=%s init=%s %s" % (",".join(a["warning_codes"]), str(a["init"]["read"]).lower(), roots))
for w in a["warnings"]:
    print("warning", w)
top = d.get("warnings") or []
print("top %d warnings, %d of them boot.abroot's" % (len(top), sum(w in top for w in a["warnings"])))
PY
}
# In the guest, after a dump: what a dump's own mounts or snapshots left.
ROLOG_LEFT='echo "dm $(dmsetup ls | grep -c bko-holt) loop $(losetup -a | grep -c bko-holt) cow $(ls /run/bko-holt/*.cow 2>/dev/null | wc -l) mounts $(grep -c /run/bko-holt/abroot- /proc/mounts)"'
# What the kernel said of ext4 and btrfs since the line "bko-rolog: STAGE",
# and that line: a capture without it says nothing about the stage.
rolog_kmsg() { sshk "$gkey" "dmesg | sed -n '/bko-rolog: $1\$/,\$p' | grep -E 'bko-rolog: $1\$|EXT4-fs|BTRFS'" > "$R/logs/rolog-kmsg-$1.txt" 2>&1; }
# R3: the live dump with dmsetup hidden.  bko-holt runs the system's tools by
# a fixed path of its own, so a PATH shim hides nothing: /dev/null is bound
# over dmsetup in a mount namespace of the dump's own.
ROLOG_NODM='unshare -m --propagation private sh -c '\''
for d in /usr/sbin /usr/bin /sbin /bin; do [ ! -f $d/dmsetup ] || mount --bind /dev/null "$(readlink -f $d/dmsetup)" || exit 9; done
for d in /usr/sbin /usr/bin /sbin /bin /run/current-system/sw/sbin /run/current-system/sw/bin; do [ ! -f $d/dmsetup ] || { echo "BKO still $d/dmsetup"; exit 9; }; done
echo "BKO hidden"
/root/bko-holt dump >/run/rolog-nodm.json 2>/run/rolog-nodm.err
echo "BKO rc $?"
echo "BKO mounts $(grep -c /run/bko-holt/abroot- /proc/self/mountinfo)"
'\'''
rolog_nodm_dump() {
    local L=$R/logs got rc left
    rolog_state before-dumps || return 1
    sshk "$gkey" 'echo "bko-rolog: nodm" > /dev/kmsg'
    sshk "$gkey" "$ROLOG_NODM" > "$L/rolog-nodm.txt" 2>&1
    rolog_kmsg nodm
    sshk "$gkey" 'cat /run/rolog-nodm.json' > "$R/dumps/src-nodm.json"
    sshk "$gkey" 'cat /run/rolog-nodm.err; rm -f /run/rolog-nodm.json /run/rolog-nodm.err' > "$L/rolog-nodm.err" 2>&1
    rc=$(sed -n 's/^BKO rc //p' "$L/rolog-nodm.txt")
    left=$(sshk "$gkey" "$ROLOG_LEFT")
    if ! grep -qx 'BKO hidden' "$L/rolog-nodm.txt"; then bad "rolog: R3: dmsetup was not hidden (logs/rolog-nodm.txt)"; return 1; fi
    ROLOG_NODM_RC=$rc
    got=$(rolog_abroot "$R/dumps/src-nodm.json" 2>&1); echo "$got" > "$L/rolog-nodm-abroot.txt"
    if [[ $(head -n 1 <<<"$got") =~ ^codes=fs_log,fs_log\ init=false\ [^:]+:present:true\ [^:]+:future:false$ &&
          $(grep -c '^warning .*no dmsetup' <<<"$got") == 2 ]] && grep -q ", 2 of them boot.abroot's" <<<"$got"; then
        ok "rolog: R3: dump without dmsetup: $(head -n 1 <<<"$got"); two fs_log warnings, also top-level (dumps/src-nodm.json)"
    else
        bad "rolog: R3: dump without dmsetup: $(head -n 3 <<<"$got" | tr '\n' ' ')"
    fi
    if ! grep -q 'bko-rolog: nodm$' "$L/rolog-kmsg-nodm.txt"; then
        bad "rolog: R3: no kernel log of that dump: its marker line isn't in logs/rolog-kmsg-nodm.txt"
    elif grep -qx 'BKO mounts 0' "$L/rolog-nodm.txt" && [[ $left == "dm 0 loop 0 cow 0 mounts 0" ]] && ! grep -qE 'mounted filesystem|tree-log replay|recovery complete|first mount' "$L/rolog-kmsg-nodm.txt"; then
        ok "rolog: R3: nothing mounted: no ext4 or btrfs mount in the kernel's log of that dump, none left ($left)"
    else
        bad "rolog: R3: something was mounted or left: $left; $(tr '\n' ' ' < "$L/rolog-kmsg-nodm.txt")"
    fi
    rolog_state after-nodm-dump
}
# R2: what the dump just taken (dumps/src.json) read, and what it left.
rolog_dump_checks() {
    local L=$R/logs got left
    rolog_kmsg dump
    left=$(sshk "$gkey" "$ROLOG_LEFT")
    got=$(rolog_abroot "$R/dumps/src.json" 2>&1); echo "$got" > "$L/rolog-abroot.txt"
    if [[ $(head -n 1 <<<"$got") =~ ^codes=\ init=true\ [^:]+:present:true\ [^:]+:future:true$ ]]; then
        ok "rolog: R2: the live dump read init and both roots, no warning_codes: $(head -n 1 <<<"$got")"
    else
        bad "rolog: R2: the live dump: $(head -n 3 <<<"$got" | tr '\n' ' ')"
    fi
    # (A read without the logs would pass the checks around this one too.)
    if grep -q 'EXT4-fs (dm-[0-9]*): recovery complete' "$L/rolog-kmsg-dump.txt" && grep -q 'BTRFS.*tree-log replay' "$L/rolog-kmsg-dump.txt"; then
        ok "rolog: R2: the kernel replayed both logs during the dump: $(grep -E 'recovery complete|tree-log replay' "$L/rolog-kmsg-dump.txt" | sed 's/^\[[^]]*\] *//' | tr '\n' ';' | sed 's/;$//')"
    else
        bad "rolog: R2: no replay of both logs in the kernel's log of the dump (logs/rolog-kmsg-dump.txt)"
    fi
    if [[ $left == "dm 0 loop 0 cow 0 mounts 0" ]]; then ok "rolog: R2: the dump left nothing ($left)"; else bad "rolog: R2: the dump left: $left"; fi
    [[ $ROLOG_NODM_RC == "$1" ]] && ok "rolog: R3: the dump without dmsetup exited $ROLOG_NODM_RC, as the dump with it" || bad "rolog: R3: the dump without dmsetup exited ${ROLOG_NODM_RC:-?}, the dump with it $1"
    rolog_state after-dump
}
# The source powered off: make-dirty --check on its overlay, from the host.
rolog_host_check() {
    if (trap '' TERM INT HUP; exec "$T/rolog/make-dirty" --check "$R/logs/rolog" --image "${src[0]}") > "$R/logs/rolog-hostcheck.txt" 2>&1; then
        ok "rolog: from the host, the source powered off: both logs still dirty, sha256 as after the reset, the marker only in the logs (logs/rolog-hostcheck.txt)"
    else
        bad "rolog: make-dirty --check of the source's overlay: $(grep -E 'FAIL|make-dirty:|vm-mount:' "$R/logs/rolog-hostcheck.txt" | grep -v 'sha256 and views as recorded' | tail -n 3 | tr '\n' ' ')"
    fi
}
# The backup's mounts of the two: vm-mount's (which skip the log) replaced by
# the dump's hint, `bko-holt ro-mount DEVICE PATH`, as bs1-backup runs it.
rolog_backup_mounts() {
    local L=$R/logs t path m dev file tok before out cmd=()
    : > "$L/rolog-backup.log"
    for t in future:/part-future init:/boot/init; do
        path=${t#*:} t=${t%%:*}
        m=$SRC_MP$path
        file=$(rolog_field "$t" 4) tok=$(rolog_field "$t" 5)
        mapfile -t cmd < <(python3 -I -c 'import json, sys
for e in json.load(open(sys.argv[1]))["storage"]["backup_sources"]:
    if e["path"] == sys.argv[2]:
        print("\n".join(e["mount"]["command"]))' "$R/dumps/src.json" "$path")
        [[ ${#cmd[@]} == 4 && ${cmd[0]} == bko-holt && ${cmd[1]} == ro-mount && ${cmd[3]} == "$path" ]] ||
            { bad "rolog: backup: the dump's hint for $path is not \`bko-holt ro-mount DEVICE $path\`: ${cmd[*]}"; return 1; }
        dev=$(findmnt -vno SOURCE --mountpoint "$m")
        [[ -n $dev && $(readlink -f "$dev") == "$(readlink -f "${cmd[2]}")" ]] ||
            { bad "rolog: backup: the hint's ${cmd[2]} is not what vm-mount mounted at $path (${dev:-nothing})"; return 1; }
        before=absent; [[ ! -e $m/$file ]] || before="there ($(wc -c < "$m/$file") bytes)"
        umount "$m" || { bad "rolog: backup: umount $m"; return 1; }
        [[ $(blkid -p -s TYPE -o value "$dev") != btrfs ]] || btrfs device scan --forget "$dev" >/dev/null 2>&1
        out=$("$S/bko-holt" ro-mount "${cmd[2]}" "$m" 2>&1) || { bad "rolog: backup: bko-holt ro-mount ${cmd[2]}: $out"; return 1; }
        echo "$out" >> "$L/rolog-backup.log"
        if [[ $before != there* && $out == *"replayed into a throwaway snapshot"* && $(cat "$m/$file" 2>/dev/null) == "$tok" ]]; then
            ok "rolog: backup: $path: /$file $before in vm-mount's view; after the hint's \`bko-holt ro-mount ${cmd[2]}\` (replayed into a throwaway snapshot) it holds the token"
        else
            bad "rolog: backup: $path: vm-mount's view: $before; ro-mount said: $out; the token $([[ $(cat "$m/$file" 2>/dev/null) == "$tok" ]] && echo there || echo missing)"
        fi
    done
}
# After the backup's vm-umount: ro-mount's snapshots went with the mounts.
rolog_backup_left() {
    local s left=""
    udevadm settle
    for s in $(grep -o 'bko-holt-[0-9]*-mount' "$R/logs/rolog-backup.log" | sort -u); do
        [[ ! -e /dev/mapper/$s ]] || left+=" /dev/mapper/$s"
        [[ ! -e /run/bko-holt/$s.cow ]] || left+=" /run/bko-holt/$s.cow"
        ! losetup -a | grep -qF "$s.cow" || left+=" a loop of $s.cow"
    done
    if [[ -z $left && -s $R/logs/rolog-backup.log ]]; then ok "rolog: backup: no snapshot, loop or COW file of ro-mount's left after vm-umount"; else bad "rolog: backup: left:${left:- (no ro-mount ran)}"; fi
}
# The source's dump was taken with the init LV's log unreplayed, so its ext4
# features hold needs_recovery and orphan_present: state of the unclean
# source, which load's mke2fs rightly leaves out.  judge.py gets jsrc less
# those two of that one filesystem (dumps/src-judged.json); every other field
# is compared.
rolog_judge_src() {
    local said
    if said=$(python3 -I - "$jsrc" "$R/dumps/src-judged.json" "$(rolog_field init 3)" 2>&1 <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
hit = []
for x in d["storage"]["dm_devices"]:
    c = x.get("content") or {}
    if c.get("uuid") == sys.argv[3]:
        gone = [f for f in c["features"] if f in ("needs_recovery", "orphan_present")]
        c["features"] = [f for f in c["features"] if f not in gone]
        hit.append(gone)
if len(hit) != 1 or "needs_recovery" not in hit[0]:
    sys.exit("want one dm device of that filesystem, with needs_recovery: %r" % hit)
json.dump(d, open(sys.argv[2], "w"), indent=1)
print(" and ".join(hit[0]))
PY
    ); then
        jsrc=$R/dumps/src-judged.json
        say "note: rolog: the dumps are compared with $said left out of the source's init LV features (its unclean state; dumps/src-judged.json)"
    else
        bad "rolog: the source's dump of the dirty init LV: $said"
    fi
}
# The restored disk mounted on the host: both markers are files in it.
rolog_restored_tree() {
    local t path
    for t in future:/part-future init:/boot/init; do
        path=${t#*:} t=${t%%:*}
        if [[ $(cat "$DST_MP$path/$(rolog_field "$t" 4)" 2>/dev/null) == "$(rolog_field "$t" 5)" ]]; then
            ok "rolog: the restored $path holds /$(rolog_field "$t" 4) with its token (offline)"
        else
            bad "rolog: the restored $path has no /$(rolog_field "$t" 4) with its token (offline)"
        fi
    done
}
# The restored disk booted into GRUB's other entry: that root is the former
# future one and has the marker, and so has the init LV, read in the guest.
rolog_restored_boot() {
    local L=$R/logs ff fi_ label
    ff=$(rolog_field future 4) fi_=$(rolog_field init 4) label=$(cat "$L/rolog/future-label")
    sshk "$gkey" "echo \"label \$(lsblk -dno LABEL \"\$(findmnt -vno SOURCE /)\")\"; echo \"root \$(cat /$ff)\"
d=\$(mktemp -d /run/rolog.XXXXXX) && mount -o ro \"\$(blkid -L vos-init)\" \$d && { echo \"init \$(cat \$d/$fi_)\"; umount \$d; rmdir \$d; }" > "$L/rolog-restored-boot.txt" 2>&1
    if grep -qx "label $label" "$L/rolog-restored-boot.txt" && grep -qx "root $(rolog_field future 5)" "$L/rolog-restored-boot.txt" && grep -qx "init $(rolog_field init 5)" "$L/rolog-restored-boot.txt"; then
        ok "rolog: booted into \"$ABROOT_OTHER\" ($label), the restored root has /$ff with its token, and the init LV /$fi_ with its own"
    else
        bad "rolog: booted into \"$ABROOT_OTHER\": $(tr '\n' ' ' < "$L/rolog-restored-boot.txt")(want label $label and both tokens)"
    fi
}
# t2-only-end
# t2-only: luksunread
# HT_KEEP_LUKS's and HT_LOAD_ARGS's checks (above).  The devices the source's
# prep damaged the header of, and those --accept-luks-defaults names.
lunread_devs() { sed -n 's/^LUKS-UNREAD \([A-Za-z0-9]*\)$/\1/p' "$R/logs/source-prep.txt" 2>/dev/null; }
lunread_accepted() {
    local i
    for ((i = 1; i < ${#LOAD_ARGS[@]}; i++)); do
        [[ ${LOAD_ARGS[i-1]} != --accept-luks-defaults ]] || echo "${LOAD_ARGS[i]}"
    done
}
# DUMP DEV...: exit 0 when each DEV's LUKS2 content in DUMP has json_error,
# 3 when none has, else 1; a line for each.
lunread_errors() {
    python3 -I - "$@" <<'PY'
import json, sys
def walk(v, out):
    if isinstance(v, dict):
        c = v.get("content")
        if isinstance(c, dict) and c.get("type") == "crypto_LUKS":
            out[v.get("name")] = c.get("json_error")
        for x in v.values():
            walk(x, out)
    elif isinstance(v, list):
        for x in v:
            walk(x, out)
try:
    found = {}
    walk(json.load(open(sys.argv[1]))["storage"], found)
except (OSError, ValueError, KeyError, TypeError) as e:
    sys.exit("%s can't be read: %s" % (sys.argv[1], e))
errs = [found.get(d) if d in found else "" for d in sys.argv[2:]]
for d, e in zip(sys.argv[2:], errs):
    print("%s: %s" % (d, e or ("json_error absent" if d in found else "no LUKS container of that name")))
if any(d not in found for d in sys.argv[2:]):
    sys.exit(1)
sys.exit(0 if all(errs) else 3 if not any(errs) else 1)
PY
}
# Last before the source's dump: the damage its prep readied, read back.
# (Not in the prep: any cryptsetup command that reads the header repairs a
# damaged first copy, HEALTH's `cryptsetup status` among them.)
lunread_damage() {
    local log=$R/logs/source-luks-damage.txt
    rm -f "$log"
    [[ -n ${HT_SOURCE_PREP:-} && -n $(lunread_devs) ]] || return 0
    if ! sshk "$gkey" 'sh /run/ht-luks-damage' > "$log" 2>&1; then
        harness "the source's LUKS2 header couldn't be damaged before the dump (logs/source-luks-damage.txt: $(tail -n 1 "$log"))"; return 1
    fi
    ok "the source's LUKS2 header damaged, last before the dump ($(paste -sd ';' "$log"))"
}
# After the source's dump: the damage must have been in it, or the run tests
# nothing.  Then the header goes back, and dumps/src-read.json is the source's
# dump with it read.  Exit 1: the run ends here.
lunread_source() {
    local devs said log=$R/logs/source-luks-unread.txt
    rm -f "$R/dumps/src-read.json" "$log"
    [[ -n ${HT_SOURCE_PREP:-} ]] || rm -f "$R/logs/source-prep.txt"
    read -ra devs <<<"$(lunread_devs | tr '\n' ' ')"
    ((${#devs[@]})) || return 0
    if ! said=$(lunread_errors "$R/dumps/src.json" "${devs[@]}" 2>&1); then
        harness "the source's dump has no json_error for the header ${HT_SOURCE_PREP##*/} damaged: ${said//$'\n'/; }"; return 1
    fi
    ok "the source's dump couldn't read the damaged LUKS2 header (${said//$'\n'/; })"
    if ! sshk "$gkey" 'sh /run/ht-luks-undo' > "$log" 2>&1; then
        harness "the source's LUKS2 header couldn't be put back after the dump (logs/source-luks-unread.txt: $(tail -n 1 "$log"))"; return 1
    fi
    if ! sshk "$gkey" /root/bko-holt dump > "$R/dumps/src-read.json" 2> "$R/logs/source-dump-read.err"; then
        bad "dump of the source with its LUKS2 header back: $(tail -n 1 "$R/logs/source-dump-read.err")"; return 1
    fi
    said=$(lunread_errors "$R/dumps/src-read.json" "${devs[@]}" 2>&1)
    if [[ $? != 3 ]]; then
        harness "the source's second dump, its LUKS2 header back, still can't read it: ${said//$'\n'/; }"; return 1
    fi
    say "note: the source's LUKS2 header put back after its dump, and dumped again (dumps/src-read.json), which judge.py compares ($(grep 'copy 1' "$log"))"
}
# load's ARGS (no --accept-luks-defaults yet), before anything is written: a
# plan with --json must exit 4, its only problems luks_unread, one for each
# container HT_LOAD_ARGS accepts, each saying the flag can make it.  (--json
# wants a key file nobody else can read: a copy.)
lunread_refusal() {
    local devs args=("$@") f=$R/logs/rebuild-luks-unread.json keys=/run/ht1-luksunread rc why
    read -ra devs <<<"$(lunread_accepted | tr '\n' ' ')"
    ((${#devs[@]})) || return 0
    args=("${args[@]//=\/mnt\/share\/passphrase/=$keys/passphrase}")
    TMO=600 sshk "$rkey" "echo started >&2; { [ ! -f /mnt/share/passphrase ] || { install -d -m 700 $keys && install -m 600 /mnt/share/passphrase $keys/passphrase; }; } && $RHOLT load /mnt/share/layout.json ${args[*]} --json; r=\$?; rm -rf $keys; exit \$r" > "$f" 2> "${f%.json}.err"
    rc=$?
    if ! grep -qx started "${f%.json}.err" || [[ $rc == 255 || $rc == 124 ]]; then
        harness "load without --accept-luks-defaults: ssh got no answer (exit $rc; logs/rebuild-luks-unread.err)"; return 1
    fi
    if why=$(python3 -I - "$f" "$rc" "${devs[@]}" 2>&1 <<'PY'
import json, sys
f, rc, want = sys.argv[1], sys.argv[2], sorted(sys.argv[3:])
if rc != "4":
    sys.exit("exit %s, want 4" % rc)
p = json.load(open(f)).get("problems") or []
got = sorted(str(x.get("dev")) for x in p if x.get("code") == "luks_unread" and x.get("accept") is True)
if got != want or len(p) != len(want):
    sys.exit("want luks_unread for %s alone, accept true: %s" % (", ".join(want), json.dumps(p)[:600]))
PY
    ); then
        ok "load without --accept-luks-defaults refuses (exit 4): luks_unread for ${devs[*]}, and no other problem"
    else
        bad "load without --accept-luks-defaults: $(tail -n 1 <<<"$why") (logs/rebuild-luks-unread.json)"; return 1
    fi
}
# phase_verify's jsrc and how: the source's dump with its header read, and
# what a container made with cryptsetup's defaults may differ in.
lunread_judge() {
    local d
    [[ ! -s $R/dumps/src-read.json ]] || jsrc=$R/dumps/src-read.json
    while read -r d; do how+=(--luks-defaults "$d"); done < <(lunread_accepted)
}
# t2-only-end
# Proxmox (docs/design/proxmox.md): proxmox-boot-tool's ESPs, listed by volume
# ID in /etc/kernel/proxmox-boot-uuids, are mounted by nothing, so neither the
# backup nor fsmeta's record of MP holds them.  Each one on the disks vm-mount
# attached for MP is mounted read-only by itself and recorded by fsmeta.py as
# esp/WHO-ID.json, beside the list as esp/WHO-uuids, for judge.py esp.  A tree
# without the list has none.  Exit 1 when an ESP couldn't be found or read.
# TrueNAS's ESPs (docs/design/truenas.md) are mounted by nothing too: each
# vfat partition of GPT type EF00 on those disks (its installer's p2), listed
# by volume ID in disk order in esp/WHO-uuids, with esp/WHO-kind "truenas"
# for judge.py esp's rules.
is_truenas() { [[ -f $1/data/freenas-v1.db && -f $1/usr/local/bin/truenas-grub.py ]]; }   # MP: a TrueNAS tree
esp_record() { local mp=$1 who=$2 st u p q at f=0 devs=()
    st=/run/vm-mount/$(systemd-escape --path "$(realpath "$mp")")
    mapfile -t devs < <(awk 'NR == 1 { print; next } $1 == "nbd" { print $2 }' "$st")
    if [[ -f $mp/etc/kernel/proxmox-boot-uuids ]]; then
        mkdir -p "$R/esp" "$R/tmp"; rm -f "$R/esp/$who-"*
        cp "$mp/etc/kernel/proxmox-boot-uuids" "$R/esp/$who-uuids"
    elif is_truenas "$mp"; then
        mkdir -p "$R/esp" "$R/tmp"; rm -f "$R/esp/$who-"*
        echo truenas > "$R/esp/$who-kind"
        for q in $(for d in "${devs[@]}"; do compgen -G "${d}p*"; done); do
            [[ $(lsblk -dno PARTTYPE "$q" 2>/dev/null) == c12a7328-f81f-11d2-ba4b-00a0c93ec93b && $(blkid -s TYPE -o value "$q" 2>/dev/null) == vfat ]] &&
                blkid -s UUID -o value "$q"
        done > "$R/esp/$who-uuids"
        [[ -s $R/esp/$who-uuids ]] || { echo "$who: TrueNAS, and no vfat ESP on ${devs[*]}"; rm -f "$R/esp/$who-"*; return 0; }
    else
        return 0
    fi
    for u in $(cat "$R/esp/$who-uuids"); do
        p=""
        for q in $(for d in "${devs[@]}"; do compgen -G "${d}p*"; done); do
            [[ $(blkid -s TYPE -o value "$q" 2>/dev/null) == vfat && $(blkid -s UUID -o value "$q" 2>/dev/null) == "$u" ]] && { p=$q; break; }
        done
        [[ -n $p ]] || { echo "$who: no vfat partition with the ID $u on ${devs[*]}"; f=1; continue; }
        at=$R/tmp/esp-$who-$u; mkdir -p "$at"
        if mount -t vfat -o ro,nodev,nosuid,noexec "$p" "$at"; then
            python3 "$T/compare/fsmeta.py" record "$at" "$R/esp/$who-$u.json" || f=1
            echo "$who: ESP $u on $p: $(find "$at" -type f | wc -l) files"
            umount "$at"
        else
            echo "$who: can't mount $p (ESP $u) read-only"; f=1
        fi
        rmdir "$at"
    done
    return $f
}
# Whether the source's proxmox-boot-tool keeps more than one ESP, or its
# TrueNAS boot-pool is on more than one disk (a mirror: GRUB on each).
multi_esp() { python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1]))
tn = (d.get("boot") or {}).get("truenas") and sum(1 for k in (d.get("storage") or {}).get("disks") or []
    if any((p.get("content") or {}).get("type") == "zfs_member" and (p.get("content") or {}).get("label") == "boot-pool" for p in k.get("partitions") or []))
sys.exit(0 if len(((d.get("boot") or {}).get("proxmox_boot") or {}).get("uuids") or []) > 1 or (tn or 0) > 1 else 1)' "$R/dumps/src.json" 2>/dev/null; }
# Each restored disk booted by itself, the others detached (the spec's
# --boot-each-disk): firmware that finds one disk of the pair must still boot
# from its ESP.  The pool comes up DEGRADED, and no worse (no vdev FAULTED,
# no data errors); the boot state must be the source's, as for the restored
# disks' boot together.  A fresh copy of the guest's NVRAM each, as that boot.
# A disk HT_POOLS keeps (a data pool's) stays attached to each, and isn't
# booted alone; on TrueNAS its middleware must import that pool and list
# the source's shares (truenas_disk_check).
boot_each_disk() { local i k vfw pools keep=()
    for ((k = 0; k < n; k++)); do [[ -z ${KEEP[k]:-} ]] || keep+=(--disk "${dst[k]}"); done
    for ((i = 0; i < n; i++)); do
        [[ -z ${KEEP[i]:-} ]] || continue
        gvars "restored-disk$i"; vfw=("${VFW[@]}")
        CONSOLE_KEY=$ckey vm_up "${dst[i]}" "$R/logs/restored-disk$i-serial.log" --snapshot "${fw[@]}" "${vfw[@]}" "${keep[@]}"
        if ! vm_wait "$gkey"; then bad "restored disk $i boots alone, the others detached (no SSH; logs/restored-disk$i-serial.log)"; vm_down "$gkey"; continue; fi
        if [[ -n $GVARS ]]; then sshk "$gkey" "$NVBOOT" > "$R/logs/restored-disk$i-nvram-boot.txt" 2>&1; else echo "no NVRAM of its own: a fresh store" > "$R/logs/restored-disk$i-nvram-boot.txt"; fi
        [[ ! -f $R/logs/source-truenas.txt ]] || truenas_disk_check "$i"
        sshk "$gkey" 'zpool list -H -o name,health; echo; zpool status -v' > "$R/logs/restored-disk$i-zpool.txt" 2>&1
        bootstate "$gkey" > "$R/logs/restored-disk$i-bootstate.txt"
        vm_down "$gkey"
        pools=$(awk -F'\t' '/^$/ { exit } NF == 2 { print $1 " " $2 }' "$R/logs/restored-disk$i-zpool.txt" | tr '\n' ',' | sed 's/,$//; s/,/, /g')
        if ! grep -qP '^\S+\tDEGRADED$' "$R/logs/restored-disk$i-zpool.txt" || grep -qP '^\S+\t(FAULTED|UNAVAIL|SUSPENDED|OFFLINE)$' "$R/logs/restored-disk$i-zpool.txt" \
            || grep -qE '^ +(errors: [1-9]|.*(FAULTED|corrupted))' "$R/logs/restored-disk$i-zpool.txt" || ! grep -q '^errors: No known data errors' "$R/logs/restored-disk$i-zpool.txt"; then
            bad "restored disk $i alone: its pool isn't just DEGRADED: ${pools:-none} (logs/restored-disk$i-zpool.txt)"
        elif ! diff -q <(head -1 "$R/logs/source-bootstate.txt") <(head -1 "$R/logs/restored-disk$i-bootstate.txt") >/dev/null \
            || [[ -n $(comm -13 <(tail -n +2 "$R/logs/source-bootstate.txt") <(tail -n +2 "$R/logs/restored-disk$i-bootstate.txt")) ]]; then
            bad "restored disk $i alone: boot state: source $(tr '\n' ' ' < "$R/logs/source-bootstate.txt"), restored $(tr '\n' ' ' < "$R/logs/restored-disk$i-bootstate.txt")"
        else
            ok "restored disk $i boots alone, the others detached: ${pools}, boot state as the source's ($(head -1 "$R/logs/restored-disk$i-bootstate.txt")), through $(head -1 "$R/logs/restored-disk$i-nvram-boot.txt")"
        fi
    done
}

# TrueNAS (docs/design/truenas.md, T6): the middleware's view of a boot, as
# midclt (root's, over SSH) gives it once system.ready says so: the
# version, each boot environment (by ID, active, activated, keep,
# can_activate: not its dataset's size or creation time, which a restore
# makes anew), the pools and their health and the SMB shares.  TN_READY
# waits up to 10 min for the middleware (2-4 min after a boot).
TN_READY='for i in $(seq 120); do case $(midclt call system.ready 2>/dev/null) in True|true) exit 0 ;; esac; sleep 5; done; echo "system.ready not true after 10 min" >&2; exit 1'
TN_STATE='echo "version $(midclt call system.version 2>/dev/null)"
midclt call boot.environment.query 2>/dev/null | python3 -c "import json, sys
for b in sorted(json.load(sys.stdin), key=lambda b: b[\"id\"]):
    print(\"be\", b[\"id\"], *(k + \"=\" + str(b.get(k)).lower() for k in (\"active\", \"activated\", \"keep\", \"can_activate\")))"
zpool list -H -o name,health | sort | sed "s/^/pool /; s/\t/ /"
midclt call sharing.smb.query 2>/dev/null | python3 -c "import json, sys
for x in sorted(json.load(sys.stdin), key=lambda x: x[\"name\"]):
    print(\"share\", x[\"name\"], x[\"path\"], \"enabled=\" + str(x.get(\"enabled\")).lower())"'
# The config database's own check, on the running system (read-only).
TN_DBCHECK='python3 -c "import sqlite3; print(sqlite3.connect(\"file:/data/freenas-v1.db?mode=ro\", uri=True).execute(\"PRAGMA integrity_check\").fetchone()[0])"'
# The source's baseline: its middleware's view (logs/source-truenas.txt).
# Exit 1 when the run can go no further.
truenas_source() {
    TMO=700 sshk "$gkey" "$TN_READY" 2> "$R/logs/source-truenas.err" || { bad "TrueNAS: the source's middleware: $(tail -1 "$R/logs/source-truenas.err")"; return 1; }
    sshk "$gkey" "$TN_STATE" > "$R/logs/source-truenas.txt" 2>> "$R/logs/source-truenas.err"
    grep -q '^be .* active=true' "$R/logs/source-truenas.txt" || { bad "TrueNAS: the source's boot.environment.query shows no active BE (logs/source-truenas.txt)"; return 1; }
    ok "TrueNAS: the source's middleware ready: $(grep -c '^be ' "$R/logs/source-truenas.txt") BEs, $(head -1 "$R/logs/source-truenas.txt")"
}
# From a tree vm-mount mounted at MP (WHO: src, dst): grub.cfg's menu, each
# menuentry's and submenu's title and each linux line's root=ZFS=, in order
# (logs/WHO-grubmenu.txt), and the sha256 of each BE's config database and
# its key, the inactive BEs' under run/bko-be (logs/WHO-db.txt).
truenas_record() { local mp=$1 who=$2 f
    is_truenas "$mp" || return 0
    sed -nE "s/^[[:space:]]*(menuentry|submenu) '([^']*)'.*/\1 \2/p; s/^[[:space:]]*linux[[:space:]].*(root=ZFS=[^[:space:]]+).*/  \1/p" "$mp/boot/grub/grub.cfg" > "$R/logs/$who-grubmenu.txt" 2>&1
    for f in data/freenas-v1.db data/pwenc_secret "$mp"/run/bko-be/*/data/freenas-v1.db "$mp"/run/bko-be/*/data/pwenc_secret; do
        f=${f#"$mp/"}; [[ -f $mp/$f ]] && echo "$(sha256sum < "$mp/$f" | cut -d' ' -f1) $f"
    done > "$R/logs/$who-db.txt"
}
# The restored tree's records against the source's (verify, before boot).
truenas_judge_tree() {
    [[ -f $R/logs/src-db.txt ]] || return 0
    if [[ -s $R/logs/src-db.txt ]] && cmp -s "$R/logs/src-db.txt" "$R/logs/dst-db.txt"; then
        ok "TrueNAS: every BE's config database and key byte for byte before boot: $(awk '{print $2}' "$R/logs/dst-db.txt" | tr '\n' ' ')"
    else
        bad "TrueNAS: config databases and keys: $(diff "$R/logs/src-db.txt" "$R/logs/dst-db.txt" | grep '^[<>]' | head -4 | tr '\n' ' ') (logs/src-db.txt, dst-db.txt)"
    fi
    if grep -q '^menuentry ' "$R/logs/src-grubmenu.txt" 2>/dev/null && cmp -s "$R/logs/src-grubmenu.txt" "$R/logs/dst-grubmenu.txt"; then
        ok "TrueNAS: grub.cfg's menu as the source's, in order: $(grep -c '^menuentry ' "$R/logs/dst-grubmenu.txt") entries and $(grep -c '^submenu ' "$R/logs/dst-grubmenu.txt") submenus, $(grep -c 'root=ZFS=' "$R/logs/dst-grubmenu.txt") root=ZFS= lines ($(grep -o 'root=ZFS=[^ ]*' "$R/logs/dst-grubmenu.txt" | uniq | sed 's/root=ZFS=//' | tr '\n' ' ')in order)"
    else
        bad "TrueNAS: grub.cfg's menu: $(diff "$R/logs/src-grubmenu.txt" "$R/logs/dst-grubmenu.txt" 2>&1 | grep '^[<>]' | head -4 | tr '\n' ' ') (logs/src-grubmenu.txt, dst-grubmenu.txt)"
    fi
}
# The restored boot against the baseline (after its dump): the middleware's
# view the source's, the config database's integrity check, then the oldest
# BE activated (boot.environment.activate) and booted: its /etc/version, its
# root, and the middleware naming it active.  The boot is the restored
# disk's --snapshot one, so the copy isn't changed.
truenas_verify() {
    local L=$R/logs old v
    if ! TMO=700 sshk "$gkey" "$TN_READY" 2> "$L/restored-truenas.err"; then bad "TrueNAS: the restored middleware: $(tail -1 "$L/restored-truenas.err")"; return; fi
    sshk "$gkey" "$TN_STATE" > "$L/restored-truenas.txt" 2>> "$L/restored-truenas.err"
    if cmp -s "$L/source-truenas.txt" "$L/restored-truenas.txt"; then
        ok "TrueNAS: the restored middleware's view is the source's: $(head -1 "$L/restored-truenas.txt"), $(grep '^be ' "$L/restored-truenas.txt" | awk '{print $2 ($3 == "active=true" ? " (active)" : "")}' | tr '\n' ' ')$(grep '^pool \|^share ' "$L/restored-truenas.txt" | tr '\n' ' ')"
    else
        bad "TrueNAS: the restored middleware's view: $(diff "$L/source-truenas.txt" "$L/restored-truenas.txt" | grep '^[<>]' | head -4 | tr '\n' ' ') (logs/source-truenas.txt, restored-truenas.txt)"
    fi
    v=$(sshk "$gkey" "$TN_DBCHECK" 2>&1)
    if [[ $v == ok ]]; then ok "TrueNAS: /data/freenas-v1.db's PRAGMA integrity_check after boot: ok"; else bad "TrueNAS: /data/freenas-v1.db's PRAGMA integrity_check after boot: ${v:0:200}"; fi
    old=$(awk '$1 == "be" {print $2}' "$L/source-truenas.txt" | sort -V | head -1)
    if grep -q "^be $old active=true" "$L/source-truenas.txt"; then say "note: TrueNAS: the oldest BE $old is the active one: no other to activate"; return; fi
    sshk "$gkey" "midclt call boot.environment.activate '{\"id\": \"$old\"}'" > "$L/restored-activate.txt" 2>&1 ||
        { bad "TrueNAS: boot.environment.activate $old: $(tail -1 "$L/restored-activate.txt")"; return; }
    sshk "$gkey" 'zpool get -H -o value bootfs boot-pool' >> "$L/restored-activate.txt" 2>&1
    vm_reboot "$gkey" || { bad "TrueNAS: the restored disk boots its oldest BE $old once activated (no SSH; logs/restored-serial.log)"; return; }
    TMO=700 sshk "$gkey" "$TN_READY" 2>> "$L/restored-truenas.err" || bad "TrueNAS: the middleware on BE $old: $(tail -1 "$L/restored-truenas.err")"
    sshk "$gkey" 'echo "version $(cat /etc/version)"; echo "root $(findmnt -no SOURCE /)"; echo "bootfs $(zpool get -H -o value bootfs boot-pool)"' > "$L/restored-oldest.txt" 2>&1
    sshk "$gkey" "$TN_STATE" >> "$L/restored-oldest.txt" 2>&1
    if grep -qx "version $old" "$L/restored-oldest.txt" && grep -qx "root boot-pool/ROOT/$old" "$L/restored-oldest.txt" && grep -q "^be $old active=true" "$L/restored-oldest.txt"; then
        ok "TrueNAS: the oldest BE activated and booted: /etc/version $old, / boot-pool/ROOT/$old, the middleware names it active"
    else
        bad "TrueNAS: the oldest BE $old activated and booted: $(grep -E '^(version|root|bootfs) |active=true' "$L/restored-oldest.txt" | tr '\n' ' ')(logs/restored-oldest.txt)"
    fi
}
# Restored disk I booted alone (boot_each_disk): the middleware imports the
# kept data pools and lists the source's shares.
truenas_disk_check() { local i=$1 L=$R/logs
    TMO=700 sshk "$gkey" "$TN_READY" 2> "$L/restored-disk$i-truenas.err" || { bad "TrueNAS: restored disk $i alone: the middleware: $(tail -1 "$L/restored-disk$i-truenas.err")"; return; }
    sshk "$gkey" "$TN_STATE" > "$L/restored-disk$i-truenas.txt" 2>> "$L/restored-disk$i-truenas.err"
    if diff -q <(grep -E '^(pool|share) ' "$L/source-truenas.txt" | grep -v '^pool boot-pool ') <(grep -E '^(pool|share) ' "$L/restored-disk$i-truenas.txt" | grep -v '^pool boot-pool ') >/dev/null; then
        ok "TrueNAS: restored disk $i alone: $(grep -E '^(pool|share) ' "$L/restored-disk$i-truenas.txt" | tr '\n' ' ')"
    else
        bad "TrueNAS: restored disk $i alone: data pools and shares: $(grep -E '^(pool|share) ' "$L/restored-disk$i-truenas.txt" | tr '\n' ' '), the source's $(grep -E '^(pool|share) ' "$L/source-truenas.txt" | tr '\n' ' ')"
    fi
}

# ZFSBootMenu (docs/design/zfsbootmenu.md, "HoltTest1 1V"; void-zbm,
# void-zbm-enc): keyed on the source dump's boot.zfsbootmenu.  ZBM picks a
# boot environment (BE) at each boot, so each BE is booted: the booted one
# by the boot every guest gets (alone, through the source's NVRAM entries:
# GVARS, as proxmox9), each other one picked from ZBM's menu on the serial
# console by console-keys.py (vm_up's GRUB_PICK), every boot under
# --snapshot.  The source's boots are the baseline (after its dump); the
# restored disk's must show what they did.  On an encrypted pool ZBM asks
# for the passphrase after its countdown (or after Escape opens its menu:
# z7a's logs): console-boot.py types it (the
# plain boots), or console-keys.py --passphrase (the menu picks: the two
# can't be nested); each boot must have had that one prompt, no second:
# the BE's initramfs opens the pool with its key file, printing its own
# "Encrypted ZFS password for zroot: [1/5]:" once with nothing typed and no
# retry, the key available from that file (judge.py zbm-boot).  judge.py zbm then
# holds the images, every BE, the pool's properties and the key settings.
# ZBM_STATE is what a boot shows: the guest's own /etc/bko-be (make-void-zfs.sh
# writes the BE's name there), the kernel, / and the command line, and the
# key of /'s encryption root ("key -" with none): its keylocation, keystatus
# and whether a file:// key is in the initramfs ZBM loaded with that kernel
# (lsinitrd's listing only, never the file).
ZBM_STATE='echo "bko-be $(cat /etc/bko-be 2>/dev/null || echo none)"
echo "uname $(uname -r)"
echo "root $(findmnt -no SOURCE /)"
echo "cmdline $(cat /proc/cmdline)"
e=$(zfs get -H -o value encryptionroot "$(findmnt -no SOURCE /)" 2>/dev/null)
if [ -z "$e" ] || [ "$e" = - ]; then echo "key -"; else
    l=$(zfs get -H -o value keylocation "$e"); i=no
    case $l in file:///*) lsinitrd "/boot/initramfs-$(uname -r).img" 2>/dev/null | awk -v p="${l#file:///}" "\$NF == p {f = 1} END {exit !f}" && i=yes ;; esac
    echo "key $e $l $(zfs get -H -o value keystatus "$e") initramfs:$i"
fi'
# The menu's keys (Z1, "ZBM over the serial console"): Escape during the
# countdown, which shows "seconds" (plain text: ZBM's colour codes split
# anything longer across reads), 3.5 s for fzf's menu to draw, Down once a
# line, 1 s, Enter: console-keys.py's chunks are 0.5 s apart.  The menu
# lists the BEs sorted by name with the cursor on the first (Z1: void, then
# void-6.18; void is also the default, so which of the two the cursor starts
# on isn't settled by these guests).
ZBM_PICK_RE='seconds'
zbm_pick_keys() { local i=$1 k='\x1b|||||||'; for ((; i > 0; i--)); do k+='\x1b[B|'; done; printf '%s' "$k|\\r"; }
# Whether a dump (FILE) is a ZFSBootMenu source's.
zbm_is() { python3 -I -c 'import json, sys
sys.exit(0 if ((json.load(open(sys.argv[1])).get("boot") or {}).get("zfsbootmenu") or {}).get("bes") else 1)' "$1" 2>/dev/null; }
# From the source's dump, logs/source-zbm.tsv: "prompts N" (1 when a BE's
# pool has a passphrase encryption root: ZBM's prompt, else 0), then a line
# a BE: be, its line in the menu (0 first, by dataset name), name, dataset,
# bootfs and mounted (1/0), its newest kernel (the one ZBM boots), and the
# words of its own commandline property (%{parent} left out).
zbm_list() { python3 -I - "$R/dumps/src.json" <<'PY'
import json, re, sys
d = json.load(open(sys.argv[1]))
bes = d["boot"]["zfsbootmenu"]["bes"]
pools = {b.get("pool") for b in bes}
dss = (((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}).get("datasets") or []
enc = any(x.get("encryptionroot") == x.get("name") and x.get("keyformat") == "passphrase" and str(x.get("name")).split("/")[0] in pools for x in dss)
print(f"prompts {1 if enc else 0}")
key = lambda v: [int(x) if x.isdigit() else x for x in re.split(r"(\d+)", v)]
order = sorted(b["dataset"] for b in bes)
for b in bes:
    ks = sorted((k.removeprefix("vmlinuz-") for k in b.get("kernels") or [] if k.startswith("vmlinuz-")), key=key)
    words = " ".join(w for w in str(b.get("commandline") or "").split() if w != "%{parent}")
    print("\t".join(["be", str(order.index(b["dataset"])), b["name"], b["dataset"], str(int(bool(b.get("bootfs")))),
                     str(int(bool(b.get("mounted")))), ks[-1] if ks else "-", words]))
PY
}
# WHO NAME DATASET KVER WORDS LOG PROMPTS: WHO's boot of BE NAME (its
# logs/WHO-zbm-NAME.txt, and its console LOG) against what the BE must
# boot: /etc/bko-be NAME (or none), its newest kernel, root=zfs:DATASET and
# the BE's own words on the command line, and judge.py zbm-boot's
# prompts: ZBM's line booting that kernel for DATASET on the console, before
# it PROMPTS of ZBM's passphrase prompts, after it nothing typed and (on an
# encrypted pool) the initramfs's one load-key, no retry, the key loaded
# from its file, which is in that initramfs (logs/WHO-zbm-NAME-prompts.txt);
# the restored disk's also the source's state.  Exit 1 if any isn't so.
zbm_judge_boot() {
    local who=$1 name=$2 ds=$3 kver=$4 words=$5 log=$6 want=$7 f=$R/logs/$1-zbm-$2.txt why=() w b j=$R/logs/$1-zbm-$2-prompts.txt
    b=$(sed -n 's/^bko-be //p' "$f")
    [[ $b == "$name" || $b == none ]] || why+=("/etc/bko-be ${b:-unread}")
    [[ $(sed -n 's/^uname //p' "$f") == "$kver" ]] || why+=("uname -r $(sed -n 's/^uname //p' "$f"), not $kver")
    for w in "root=zfs:$ds" $words; do
        tr ' ' '\n' <<<"$(sed -n 's/^cmdline //p' "$f")" | grep -qxF -- "$w" || why+=("no $w on the command line")
    done
    python3 -I "$HERE/judge.py" zbm-boot "$f" "$log" "$ds" "$kver" "$want" > "$j" 2>&1 ||
        why+=("$( (grep '^DIFF ' "$j" || tail -1 "$j") | sed 's/^DIFF //' | head -4 | paste -sd ';' - | sed 's/;/; /g') (logs/${j##*/})")
    if [[ $who == restored ]] && ! cmp -s "$R/logs/source-zbm-$name.txt" "$f"; then
        why+=("not the source's boot: $(diff "$R/logs/source-zbm-$name.txt" "$f" | grep '^[<>]' | head -2 | tr '\n' ' ')")
    fi
    if ((${#why[@]})); then
        bad "ZFSBootMenu: the $who boot of $name: $(printf '%s; ' "${why[@]}" | sed 's/; $//') (logs/${f##*/}, ${log##*/})"; return 1
    fi
    ok "ZFSBootMenu: the $who boot of $name: /etc/bko-be $b, $kver, root=zfs:$ds${words:+ and $words}, $(tail -1 "$j" | sed 's/^0 differences; //')$([[ $who == restored ]] && echo ", as the source's")"
}
# WHO IMAGE INDEX NAME [vm-run options...]: boot BE NAME (the menu's line
# INDEX) picked on ZBM's menu, under --snapshot; WHO's state recorded.
# Exit 1 when it didn't come up (or the menu never showed).
zbm_menu_boot() {
    local who=$1 img=$2 idx=$3 name=$4 log; shift 4
    log=$R/logs/$who-zbm-$name-serial.log
    gvars "$who-zbm-$name"
    GRUB_PICK=$ZBM_PICK_RE GRUB_KEYS=$(zbm_pick_keys "$idx") CONSOLE_KEY=$ckey vm_up "$img" "$log" --snapshot "${fw[@]}" "${VFW[@]}" "$@"
    if ! vm_wait "$gkey"; then bad "ZFSBootMenu: the $who's $name, picked on ZBM's menu, boots (no SSH; logs/${log##*/})"; vm_down "$gkey"; return 1; fi
    grep -q 'console-keys.py: typed' "$log" || { bad "ZFSBootMenu: ZBM's countdown (\"$ZBM_PICK_RE\") never showed on the $who's serial console (logs/${log##*/})"; vm_down "$gkey"; return 1; }
    sshk "$gkey" "$ZBM_STATE" > "$R/logs/$who-zbm-$name.txt" 2>&1
    [[ -z $GVARS ]] || sshk "$gkey" "$NVBOOT" > "$R/logs/$who-zbm-$name-nvram-boot.txt" 2>&1
    bootstate "$gkey" > "$R/logs/$who-zbm-$name-bootstate.txt"
    vm_down "$gkey"
}
# The source's baseline, after its dump (the source up in its booted BE):
# that boot's state, then each other BE's boot.  Exit 1 when the run can go
# no further.
zbm_source() {
    local L=$R/logs p b=() l idx name ds bfs mnt kver words
    zbm_list > "$L/source-zbm.tsv" 2> "$L/source-zbm.err" || { bad "ZFSBootMenu: the source dump's boot.zfsbootmenu: $(tail -1 "$L/source-zbm.err")"; return 1; }
    p=$(awk '$1 == "prompts" {print $2}' "$L/source-zbm.tsv")
    mapfile -t b < <(awk -F'\t' '$1 == "be"' "$L/source-zbm.tsv")
    grep -qP '^be\t\d+\t[^\t]+\t[^\t]+\t1\t1\t' "$L/source-zbm.tsv" || { bad "ZFSBootMenu: the source dump has no BE that is the bootfs and booted (logs/source-zbm.tsv)"; return 1; }
    for l in "${b[@]}"; do
        IFS=$'\t' read -r _ idx name ds bfs mnt kver words <<<"$l"
        ((mnt)) || continue
        sshk "$gkey" "$ZBM_STATE" > "$L/source-zbm-$name.txt" 2>&1
        zbm_judge_boot source "$name" "$ds" "$kver" "$words" "$L/source-serial.log" "$p" || return 1
    done
    vm_down "$gkey"
    for l in "${b[@]}"; do
        IFS=$'\t' read -r _ idx name ds bfs mnt kver words <<<"$l"
        ((!mnt)) || continue
        zbm_menu_boot source "${src[0]}" "$idx" "$name" "${extra_src[@]}" || return 1
        bootstate_known "$L/source-zbm-$name-bootstate.txt" || return 1
        zbm_judge_boot source "$name" "$ds" "$kver" "$words" "$L/source-zbm-$name-serial.log" "$p" || return 1
    done
}
# The restored disk (after its dump, up in its booted BE): that boot, then
# each other BE's from the menu, alone through the source's NVRAM entries,
# each held to the source's (its boot state may have no line the source's
# boot of it lacked).
zbm_verify() {
    local L=$R/logs p b=() l idx name ds bfs mnt kver words
    p=$(awk '$1 == "prompts" {print $2}' "$L/source-zbm.tsv")
    mapfile -t b < <(awk -F'\t' '$1 == "be"' "$L/source-zbm.tsv")
    for l in "${b[@]}"; do
        IFS=$'\t' read -r _ idx name ds bfs mnt kver words <<<"$l"
        ((mnt)) || continue
        sshk "$gkey" "$ZBM_STATE" > "$L/restored-zbm-$name.txt" 2>&1
        zbm_judge_boot restored "$name" "$ds" "$kver" "$words" "$L/restored-serial.log" "$p"
    done
    vm_down "$gkey"
    for l in "${b[@]}"; do
        IFS=$'\t' read -r _ idx name ds bfs mnt kver words <<<"$l"
        ((!mnt)) || continue
        zbm_menu_boot restored "${dst[0]}" "$idx" "$name" "${BS2_VFW[@]}" "${extra_dst[@]}" || continue
        zbm_judge_boot restored "$name" "$ds" "$kver" "$words" "$L/restored-zbm-$name-serial.log" "$p"
        if grep -qs 'HD(' "$L/source-nvram-boot.txt" && [[ -n $GVARS ]]; then
            cmp -s "$L/source-nvram-boot.txt" "$L/restored-zbm-$name-nvram-boot.txt" ||
                bad "ZFSBootMenu: the restored boot of $name came through $(head -1 "$L/restored-zbm-$name-nvram-boot.txt"), the source through $(head -1 "$L/source-nvram-boot.txt")"
        fi
        if diff -q <(head -1 "$L/source-zbm-$name-bootstate.txt") <(head -1 "$L/restored-zbm-$name-bootstate.txt") >/dev/null \
            && [[ -z $(comm -13 <(tail -n +2 "$L/source-zbm-$name-bootstate.txt") <(tail -n +2 "$L/restored-zbm-$name-bootstate.txt")) ]]; then
            ok "ZFSBootMenu: $name's boot state as the source's ($(head -1 "$L/restored-zbm-$name-bootstate.txt"))"
        else
            bad "ZFSBootMenu: $name's boot state: source $(tr '\n' ' ' < "$L/source-zbm-$name-bootstate.txt"), restored $(tr '\n' ' ' < "$L/restored-zbm-$name-bootstate.txt")"
        fi
    done
}

phase_source() {
    say "== source: $G"
    # (bs2: the source's preparation stands in for its boot when it can.)
    if [[ $VARIANT == bs2 ]] && bs2_source_reuse; then cp "$R/dumps/src.json" "$S/layout.json"; bs2_after_source; return; fi
    for ((i = 0; i < n; i++)); do
        rm -f "${src[i]}"; qemu-img create -q -f qcow2 -b "${imgs[i]}" -F qcow2 "${src[i]}"
    done
    if [[ -n $GTPM ]]; then
        rm -rf "$R/source.tpm"
        cp -a "$GTPM" "$R/source.tpm" && chmod -R u+w "$R/source.tpm" || { bad "copy the guest's TPM ($GTPM) for the source's boots"; return; }
    fi
    gvars source; local svfw=("${VFW[@]}") t0=$SECONDS
    CONSOLE_KEY=$ckey vm_up "${src[0]}" "$R/logs/source-serial.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
    vm_wait "$gkey" || { bad "source boots (no SSH)"; vm_down "$gkey"; return; }
    ok "source boots${detached:+, with ${detached##*/} detached}"
    easyos_boot source $((SECONDS - t0))
    if [[ -n $GVARS ]]; then
        sshk "$gkey" "$NVBOOT" > "$R/logs/source-nvram-boot.txt" 2>&1
        if grep -q 'HD(' "$R/logs/source-nvram-boot.txt"; then
            ok "source booted through its own NVRAM entry (a copy of uefi-vars.fd): $(head -1 "$R/logs/source-nvram-boot.txt")"
        elif ((GV_ENTRY)); then
            bad "source didn't boot through the entry in its uefi-vars.fd: $(head -1 "$R/logs/source-nvram-boot.txt") (logs/source-nvram-boot.txt)"
        else
            say "note: source: on a copy of uefi-vars.fd, with no entry on a disk: $(head -1 "$R/logs/source-nvram-boot.txt")"
        fi
    fi
    if [[ -n $detached ]]; then
        sshk "$gkey" "$MDSTAT" > "$R/logs/source-mdstat.txt"
        if grep -q '_' "$R/logs/source-mdstat.txt"; then
            ok "source's arrays degraded: $(grep '_' "$R/logs/source-mdstat.txt" | tr '\n' ';' | sed 's/;$//; s/;/; /g')"
        else
            bad "no array of the source is degraded with ${detached##*/} detached (logs/source-mdstat.txt)"
        fi
    fi
    if [[ $VARIANT == nearfull ]]; then
        # Fill / in the overlay until under a gigabyte is free, so the fit's
        # data check must refuse: random bytes, which compress as badly as a
        # real disk's (Omarchy's btrfs has compress=zstd), in its own files
        # under /var/tmp.  Nothing of the system is deleted, and only the
        # throwaway overlay is written.
        if TMO=1800 sshk "$gkey" "$FILL" > "$R/logs/source-fill.txt" 2>&1; then
            ok "source's / filled: $(tail -1 "$R/logs/source-fill.txt")"
        else
            bad "filling the source's / (logs/source-fill.txt): $(tail -1 "$R/logs/source-fill.txt")"
            vm_down "$gkey"; return
        fi
    fi
    if [[ -n ${HT_SOURCE_PREP:-} ]]; then
        # A script of the test's, run as root in the source (its throwaway
        # overlay) before the dump: e.g. snapper snapshots and a rollback.
        # A last line REBOOT has the source rebooted after it.
        # A last line AGAIN has it rebooted and run again once a boot
        # settles (a prep of several boots: prep/microos-tu.sh).
        local round=1 rout=$R/logs/source-prep-round.txt
        : > "$R/logs/source-prep.txt"
        while :; do
            scpk "$gkey" "$HT_SOURCE_PREP" root@127.0.0.1:/root/ht-source-prep
            # t2-only: source-disks
            prep_key put || { harness "HT_SOURCE_PREP_KEY: the guest's passphrase wasn't put in the source"; vm_down "$gkey"; return; }
            # t2-only-end
            TMO=1800 sshk "$gkey" 'sh /root/ht-source-prep; r=$?; rm -f /root/ht-source-prep; exit $r' > "$rout" 2>&1
            local prc=$?
            # t2-only: source-disks
            prep_key drop
            # t2-only-end
            { ((round == 1)) || echo "== round $round"; cat "$rout"; } >> "$R/logs/source-prep.txt"
            if ((prc != 0)); then
                bad "preparing the source with ${HT_SOURCE_PREP##*/}$( ((round > 1)) && echo ", round $round") (logs/source-prep.txt): $(tail -1 "$rout")"
                vm_down "$gkey"; return
            fi
            [[ $(tail -1 "$rout") == AGAIN ]] || break
            if ((round >= 10)); then bad "${HT_SOURCE_PREP##*/} still says AGAIN after 10 rounds"; vm_down "$gkey"; return; fi
            if ! vm_reboot "$gkey" || ! vm_settle "$gkey"; then
                bad "source boots and settles again after ${HT_SOURCE_PREP##*/}'s round $round (logs/source-serial.log)"; vm_down "$gkey"; return
            fi
            round=$((round + 1))
        done
        rm -f "$rout"
        ok "source prepared by ${HT_SOURCE_PREP##*/}$( ((round > 1)) && echo " ($round rounds, rebooted between them)")"
        if [[ $(tail -1 "$R/logs/source-prep.txt") == REBOOT ]]; then
            vm_down "$gkey"
            CONSOLE_KEY=$gpass vm_up "${src[0]}" "$R/logs/source-serial-2.log" "${fw[@]}" "${svfw[@]}" "${extra_src[@]}"
            vm_wait "$gkey" || { bad "source boots again after ${HT_SOURCE_PREP##*/} (no SSH)"; vm_down "$gkey"; return; }
            ok "source rebooted after ${HT_SOURCE_PREP##*/}"
        fi
    fi
    # An ostree source boots its rollback and its default again first: the
    # baseline the restored disk's two boots are held to.
    rm -f "$R/logs/source-ostree"*.txt "$R/logs/source-rollback-bootstate.txt"
    # So does an ABRoot source its other root, then its default again.
    rm -f "$R/logs/source-abroot"*.txt "$R/logs/source-other-bootstate.txt"
    # So does a Guix System source its previous generation, then its current one.
    rm -f "$R/logs/source-guix"*.txt "$R/logs/source-prev-bootstate.txt"
    # And a transactional-update source records its slots (ht1-tu.sh).
    rm -f "$R/logs/source-tu"*.txt "$R/logs/source-hcstate.txt"
    # And a TrueNAS source its middleware's view.
    rm -f "$R/logs/source-truenas.txt"
    # And a ZFSBootMenu source each BE's boot, after its dump (zbm_source).
    rm -f "$R/logs/source-zbm"*
    # And a KDE Linux source each version's boot (kdelinux_source).
    rm -f "$R/logs/source-kdelinux"*
    # And a GNOME OS source each version's boot, and its TPM policy (gnomeos_source).
    rm -f "$R/logs/source-gnomeos"* "$R/logs/source-tpm-policy.txt"
    # And a SteamOS source its other slot, then its default again (steamos_source).
    rm -f "$R/logs/source-steamos"*
    # deepin 25's immutable system (deepin25; docs/design/deepin.md) comes
    # first: its initramfs writes /run/ostree-booted, but it has no BLS
    # entries and no ostree deployments that boot as ostree_source wants
    # (holt/src/deepin.rs, bs1-common is_deepin).  Its source is the plain
    # one: /, /persistent, /boot and /boot/efi, dumped as they are, with
    # its LUKS2 header kept (dflags, below).
    local deepin=0
    case $(sshk "$gkey" 'if [ -f /persistent/ostree/data/status.list ] && grep -sqxE "ID=\"?deepin\"?" /etc/os-release /usr/lib/os-release; then echo deepin; elif [ -e /run/ostree-booted ]; then echo ostree; elif [ -f /usr/share/abroot/abroot.json ] && command -v abroot >/dev/null; then echo abroot; elif [ -d /var/guix/profiles ] && command -v guix >/dev/null; then echo guix; elif command -v tukit >/dev/null && findmnt -no OPTIONS / | tr , "\n" | grep -qx ro; then echo tu; elif [ -f /data/freenas-v1.db ] && command -v midclt >/dev/null; then echo truenas; elif grep -qxE "ID=\"?org[.]gnome[.]os\"?" /usr/lib/os-release 2>/dev/null && lsblk -no PARTLABEL | grep -q "^gnomeos_usr_"; then echo gnomeos; elif [ -d /system/etc.mstack.v ] && ls /system/kde-linux_*.erofs >/dev/null 2>&1; then echo kdelinux; elif [ -f /usr/lib/steamos-atomupd/client.conf ] && { command -v holo-bootconf || command -v steamos-bootconf; } >/dev/null; then echo steamos; else echo plain; fi') in
        ostree) ostree_source || { vm_down "$gkey"; return; } ;;
        abroot) abroot_source || { vm_down "$gkey"; return; } ;;
        guix) guix_source || { vm_down "$gkey"; return; } ;;
        tu) tu_source || { vm_down "$gkey"; return; } ;;
        truenas) truenas_source || { vm_down "$gkey"; return; } ;;
        kdelinux) kdelinux_source || { vm_down "$gkey"; return; } ;;
        gnomeos) gnomeos_source || { vm_down "$gkey"; return; } ;;
        steamos) steamos_source || { vm_down "$gkey"; return; } ;;
        deepin) deepin=1 ;;
        plain) ;;
        *) bad "source: no answer over SSH to whether it is ostree"; vm_down "$gkey"; return ;;
    esac
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_dirty || { vm_down "$gkey"; return; }
# t2-only-end
    bootstate "$gkey" > "$R/logs/source-bootstate.txt"
    bootstate_known "$R/logs/source-bootstate.txt" || { vm_down "$gkey"; return; }
    tinyhat_record source "$gkey"
    easyos_source
    sshk "$gkey" "$LVMID" > "$R/logs/source-lvmid.txt" 2>&1
    keyfiles_record source "$gkey" "$R/logs/source-serial.log"
    parrot_record source "$gkey" "$R/logs/source-serial.log"
    ((mok || sbreq)) && sshk "$gkey" "$SBSTATE" > "$R/logs/source-sbstate.txt" 2>&1
    selinux_record source "$gkey"
    ((solus)) && sshk "$gkey" "$SOLUS_LOADER" > "$R/logs/source-loader.txt" 2>&1
    ((mageia)) && sshk "$gkey" "$MAGEIA_INITRD" > "$R/logs/source-mageia-initrd.txt" 2>&1
    ((slack)) && sshk "$gkey" "$SLACK_ROOT" > "$R/logs/source-root.txt" 2>&1
    ((pclos)) && sshk "$gkey" "$PCLOS_BOOT" > "$R/logs/source-pclos-boot.txt" 2>&1
    TMO=1800 sshk "$gkey" "$SNAPS" > "$R/logs/source-snaps.txt" 2>&1
    snapmgr_record source "$gkey"
    sshk "$gkey" "$HEALTH" 2>&1 | grep -v 'bko-holt/load.log' > "$R/logs/source-health.txt"
    solus_mount_boot source "$gkey" || { vm_down "$gkey"; return; }
    if th_offline; then
        # (Tiny Hat's 32-bit image: its disk dumped in the rescuer once it is down.)
        vm_down "$gkey"
        [[ -z $(ht_qemus "$R") ]] || { bad "the source didn't power off"; return; }
        if tinyhat_offline_dump "${src[0]}" "$R/dumps/src.json" source; then
            ok "dump of the source's disk offline: bko-holt dump --disk in the rescuer (its $(th_val "$R/logs/source-tinyhat.txt" machine) kernel can't run bko-holt)"
            if grep -q i686_offline "$R/dumps/src.json"; then ok "the offline dump says i686_offline"; else bad "the offline dump has no warning i686_offline (dumps/src.json, logs/dump-source.err)"; fi
        else
            bad "dump of the source's disk offline, in the rescuer: $(tail -n 1 "$R/logs/dump-source.err")"
        fi
        cp "$R/dumps/src.json" "$S/layout.json"
        return
    fi
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_boot source
# t2-only-end
    gput "$gkey" "$S/bko-holt" /root/bko-holt
    # A guest whose disk's key is sealed to its own TPM (GTPM: aeon) keeps
    # its LUKS2 headers (dump --keep-luks-header, in /run/bko-holt/luks-headers,
    # RAM, never in the backup): load restores them, so the recovery key
    # and the TPM2 token come back (docs/design/aeon.md, A2).  The files go
    # beside the layout in the share, where load looks for them.
    # deepin keeps its header too, as BackShot1 and the stick do
    # (docs/design/deepin.md, plan item 3): its installer's usec-full-crypt
    # token, the volume key and the salts come back only with it, and judge
    # compares the restored container's tokens and sequence_id to the
    # source's (t2h-20261214T1941-c179).  load opens it with the passphrase
    # (--key-file luks_crypt0=/mnt/share/passphrase).
    local dflags=()
    if [[ -n $GTPM ]] || ((deepin)); then
        read -ra dflags <<<"$(sshk "$gkey" 'for d in $(blkid -t TYPE=crypto_LUKS -o device); do printf -- "--keep-luks-header %s " "$d"; done')"
    fi
# t2-only: uc24-fde
    # (dump keeps Ubuntu Core's headers unasked: ucfde_headers_fetch.)
    [[ -z ${UCFDE:-} ]] || dflags=()
# t2-only-end
# t2-only: luksunread
    [[ ${HT_KEEP_LUKS:-} != 1 ]] || dflags=(--keep-luks-header all)
# t2-only-end
# t2-only: rolog
    [[ -z $ROLOG ]] || { rolog_nodm_dump && sshk "$gkey" 'echo "bko-rolog: dump" > /dev/kmsg'; } || { vm_down "$gkey"; return; }
# t2-only-end
# t2-only: luksunread
    [[ -z $LUNREAD ]] || lunread_damage || { vm_down "$gkey"; return; }
# t2-only-end
    if sshk "$gkey" /root/bko-holt dump "${dflags[@]}" > "$R/dumps/src.json" 2> "$R/logs/source-dump.err"; then
        ok "dump on the live source${dflags[*]:+ (${dflags[*]})}"
    else
        bad "dump on the live source: $(tail -1 "$R/logs/source-dump.err")"
    fi
# t2-only: probe
    ht_probe src "$gkey"
# t2-only-end
# t2-only: rolog
    # (The dump's exit status is 0 when the report line above says PASS.)
    [[ -z $ROLOG ]] || rolog_dump_checks "$(grep -q '^PASS dump on the live source' "$R/report.txt" && echo 0 || echo failed)"
# t2-only-end
    if ((${#dflags[@]})); then
        rm -f "$S"/luks2-header-*.img
        if scpk "$gkey" 'root@127.0.0.1:/run/bko-holt/luks-headers/*' "$S/" && compgen -G "$S/luks2-header-*.img" >/dev/null; then
            ok "the source's kept LUKS2 headers copied beside the layout: $(cd "$S" && echo luks2-header-*.img)"
        else
            bad "copy the source's kept LUKS2 headers (/run/bko-holt/luks-headers) to the share"
        fi
    fi
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_headers_fetch
# t2-only-end
# t2-only: luksunread
    [[ -z $LUNREAD ]] || lunread_source || { vm_down "$gkey"; return; }
# t2-only-end
# t2-only: redump
    ((${#REDUMP_NAMES[@]} == 0)) || ht_redump "$gkey" /root gput "${dflags[@]}"
# t2-only-end
    sshk "$gkey" 'rm -f /root/bko-holt'
    rawvol_source || { vm_down "$gkey"; return; }
    if zbm_is "$R/dumps/src.json"; then zbm_source || { vm_down "$gkey"; return; }; fi
    vm_down "$gkey"
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_host_check
# t2-only-end
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_left
# t2-only-end
    cp "$R/dumps/src.json" "$S/layout.json"
# t2-only: top-row
    [[ -z ${HT_TOP_ROW:-} ]] || top_row_add
# t2-only-end
    [[ $VARIANT != bs2 ]] || bs2_after_source
}

# phase_backup's record of the source beside rustic-bko, in at most KIB of memory
# (address space, which python3's use is all but 0.1 GiB of).
src_record_beside() {  # KIB
    (ulimit -v "$1"; exec python3 "$T/compare/fsmeta.py" record "$SRC_MP" "$(ht_meta_new src)") > "$R/logs/fsmeta-src.log" 2>&1 && return 0
    mv -f "$R/logs/fsmeta-src.log" "$R/logs/fsmeta-src-beside.log"
    return 1
}

# unmounted_sources DUMP MP TARGETS: the backup sources of the dump DUMP that
# aren't among TARGETS (findmnt -rno TARGET's lines) under MP, one a line.
# Not asked for: a raw volume (rawvol_stage's), a tmpfs, a 9p share (the test
# host's own, which qubes43's dump is made through: never on the image), and a
# btrfs subvolume that lies at its path inside /'s own, which / shows with no
# mount: microos's /etc, in each slot, whose fstab line vm-mount can't resolve.
# findmnt escapes a name byte by byte (e acute: \xc3\xa9); what isn't UTF-8
# becomes U+FFFD, as in bko-holt's dump.
unmounted_sources() {
    python3 -I - "$@" <<'PY'
import json, os, re, sys
dump, mp, targets = sys.argv[1:]
have = {re.sub(rb"\\x([0-9a-f]{2})", lambda m: bytes([int(m[1], 16)]), os.fsencode(t)).decode(errors="replace") for t in targets.splitlines()}
sources = json.load(open(dump))["storage"]["backup_sources"]
inside = [(s["device"], s["subvol"].rstrip("/")) for s in sources if s["path"] == "/" and s["subvol"]]
for s in sources:
    if s["fstype"] in ("raw", "tmpfs", "9p") or any((s["device"], s["subvol"]) == (d, v + s["path"]) for d, v in inside):
        continue
    if (mp + s["path"]).rstrip("/") not in have:
        print(s["path"])
PY
}
# What vm-mount skipped (it says so and goes on) would be neither backed up
# nor compared, so the run could pass without it.
source_mounts_check() {
    local at left
    if ! { at=$(findmnt -Rrno TARGET "$SRC_MP") && left=$(unmounted_sources "$R/dumps/src.json" "$SRC_MP" "$at" 2>&1); }; then
        harness "mount the source: its mounts couldn't be held to its dump's backup sources: $(tail -n 1 <<<"${left:-findmnt lists none at $SRC_MP}")"; return 1
    fi
    [[ -z $left ]] || { harness "mount the source: vm-mount left out ${left//$'\n'/ }, listed in its dump's backup sources (logs/backup-mount.log)"; return 1; }
}

phase_backup() {
    [[ $VARIANT != bs2 ]] || { phase_backup_bs2; return; }
    say "== backup"
    tinyhat_env || return
    easyos_env || return
    gnomeos_env || return
# t2-only: mx254luks
    mx_env || return
# t2-only-end
# t2-only: late
    rm -rf "$R/late-pack"   # (the old backup's)
# t2-only-end
    rm -rf "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"
    mkdir -p "$SRC_MP"
    local key=(); [[ -n $gpass ]] && key=(--key "$gpass")
    # (A transactional source with an update pending: / is its booted slot, as the live system's: ht1-tu.sh.)
    local -x VM_MOUNT_BTRFS_ROOT; VM_MOUNT_BTRFS_ROOT=$(tu_mount_root)
    # vm-mount and vm-umount ignore TERM, INT and HUP (a ^C, an abort): one
    # cut short leaves the host's devices half done.  The driver's own trap
    # runs once it returns.
    (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "${extra_src[@]}" "${key[@]}" "${src[0]}" "$SRC_MP") > "$R/logs/backup-mount.log" 2>&1 || { bad "mount the source read-only"; return; }
    HT_MOUNTED=$SRC_MP
    if ! source_mounts_check || ! rawpart_stage "$SRC_MP"; then
        (trap '' TERM INT HUP; exec "$T/vm-umount" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1; HT_MOUNTED=
        return
    fi
    if ! rawvol_stage "$SRC_MP"; then
        rawpart_unstage
        (trap '' TERM INT HUP; exec "$T/vm-umount" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1; HT_MOUNTED=
        return
    fi
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_backup_mounts || return
# t2-only-end
    # The source's record, beside the backup: both only read the source, mounted
    # read-only.  Not with raw volumes staged (below).  rustic-bko has 1.8 GiB of
    # the reservation (118 of 120 guests' backup phases peaked at 1.76 or less;
    # garuda's 2.98 and openkylin's 3.57 come with a larger M), the record the
    # rest (0.93 GiB for deepin25's 682515 paths).  One that needs more fails
    # there (src_record_beside) and is made after the backup, as it is where the
    # two can't run together.
    local rgib=1887436 beside=0 recorded=0
    if [[ ! -e $RAWVOLSTAGE ]] && ht_overlap "the source's record, beside its backup" $((rgib + 524288)); then
        beside=1; ht_beside src_record_beside $(($(ht_reserved_mem) - rgib))
    fi
    local rustic=("$RUSTIC" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache)
    if "${rustic[@]}" init > "$R/logs/backup.log" 2>&1 && "${rustic[@]}" backup --set-atime yes "$SRC_MP" >> "$R/logs/backup.log" 2>&1; then
        ok "rustic-bko backup ($(du -sh "$S/repo" | cut -f1))"
    else
        bad "rustic-bko backup (logs/backup.log)"
    fi
    # (The raw volumes' images are in the backup; the record is of the tree without them, as the restore makes it.)
    rawvol_unstage
    if ((beside)); then
        if ht_join; then recorded=1; else say "note: the source's record beside its backup failed (logs/fsmeta-src-beside.log): made again after it"; fi
    fi
    ((recorded)) || python3 "$T/compare/fsmeta.py" record "$SRC_MP" "$(ht_meta_new src)" > "$R/logs/fsmeta-src.log" 2>&1 || bad "fsmeta record of the source"
# t2-only: top-row
    if [[ -n ${HT_TOP_ROW:-} ]]; then
        top_only "$SRC_MP" && top_mount "$SRC_MP" && top_backup "${rustic[@]}" && top_record src
        top_umount
    fi
# t2-only-end
    steamos_origins "$SRC_MP" source "$R/dumps/src.json"
    esp_record "$SRC_MP" src >> "$R/logs/esp-record.log" 2>&1 || bad "record the source's ESPs that nothing mounts (logs/esp-record.log)"
    truenas_record "$SRC_MP" src
    rawpart_unstage
    (trap '' TERM INT HUP; exec "$T/vm-umount" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1; HT_MOUNTED=
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_backup_left
# t2-only-end
    cp "$RUSTIC" "$S/rustic-bko"; [[ $GARCH != amd64 ]] || cp "$BIN"/*.deb "$S/"   # (bko-holt is there from the run's start; bin/'s debs are amd64's)
    [[ ! -f $BIN/bcachefs ]] || cp "$BIN/bcachefs" "$S/"   # make-bcachefs-tools.sh's
    # As typed: without the file's newline (cryptsetup keeps it in a key).
    [[ -n $gpass ]] && printf '%s' "$(cat "$gpass")" > "$S/passphrase"
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_key || return
# t2-only-end
    chmod -R a+rX "$S"
}

# The fitting variants' checks, before anything is erased (README "The fitting
# variants"), with load's arguments: what the fit must come to on this guest,
# that plan refuses where it has to and for the reason it has to, and that
# every target image is byte for byte what it was (plan writes nothing, and the
# rescuer's QEMU leaves a blank qcow2 it isn't written through alone).  Exit 1
# when the run can go no further.
fit_checks() {
    local plan rc=0 holds want h1 h2
    # judge.py works the fit out from the source's layout, as load does from
    # the same numbers and as the judging will: an amount here is the one the
    # whole run is held to, and a stack load won't fit is a problem.
    plan=$(python3 "$HERE/judge.py" --fit-plan "$DELTA" "${JPCT[@]}" "$R/dumps/src.json" 2>&1) || rc=$?
    say "the fit here, targets $DELTA bytes and ${FITA[*]}: ${plan//$'\n'/; }"
    # The stacks the plan names on the largest partitions, for the refusal
    # check below to grep for.  A disk with no partition to fit prints "-"
    # there, and judge.py's own stderr is in $plan too: either in the
    # alternation would match any refusal text at all ("-" every one with a
    # hyphen, an empty branch every one), so only a plain type name counts.
    holds=$(awk '!/^problem: / && $5 ~ /^[A-Za-z][A-Za-z0-9_]*$/ {print $5}' <<<"$plan" | sort -u | paste -sd'|' -)
    if [[ $VARIANT == refuse ]]; then
        grep -q '^problem: ' <<<"$plan" ||
            { bad "HT_VARIANT=refuse: $G's largest partition ($holds) is one load can fit, so load has nothing to refuse"; return 1; }
    elif ((rc != 0)); then
        bad "HT_VARIANT=$VARIANT: no fit of $G to judge: ${plan//$'\n'/; }"
        return 1
    fi
    h1=$(md5sum "${dst[@]}" | cut -d' ' -f1 | paste -sd' ' -)
    if ((DELTA < 0)); then
        # Without the flag a smaller target is refused, as it was before it.
        load_step 4 refuse-smaller "$@" --only plan &&
            { grep -qi "is smaller" "$R/logs/rebuild-refuse-smaller".{out,err} ||
                bad "load refuse-smaller: refused, but not for the target's size: $(grep -v '^$' "$R/logs/rebuild-refuse-smaller".{out,err} | tail -3 | tr '\n' ' ')"; }
        # And with a PCT too small for what the fit would take out of the
        # largest partition.  (A guest whose largest partition is 100 GiB or
        # more loses under 1% of it to a gigabyte: nothing for 1% to refuse.
        # On a refuse guest the stack is refused first, whatever the PCT.)
        if [[ $VARIANT == refuse ]]; then
            ok "skipped the 1% refusal: load refuses $G's stack ($holds) whatever the percentage"
        elif python3 "$HERE/judge.py" --fit-plan "$DELTA" --fit-pct 1 "$R/dumps/src.json" >/dev/null 2>&1; then
            ok "skipped the 1% refusal: 1% of $G's largest partition covers the fit ($holds), so load has nothing to refuse there"
        else
            load_step 4 refuse-fit-1pct "$@" --fit-largest 1% --only plan &&
                { grep -qi "1%" "$R/logs/rebuild-refuse-fit-1pct".{out,err} ||
                    bad "load refuse-fit-1pct: refused, but not for the 1% limit: $(grep -v '^$' "$R/logs/rebuild-refuse-fit-1pct".{out,err} | tail -3 | tr '\n' ' ')"; }
        fi
    fi
    if [[ -n $FITONLY ]]; then
        # What the refusal has to name: the stack load won't fit, or the data
        # that wouldn't fit in what is left.
        case $VARIANT in
            refuse)   want=$(sed 's/linux_raid_member/md|raid/g; s/zfs_member/zfs/g' <<<"$holds")
                      [[ -n $want ]] || { bad "HT_VARIANT=refuse: the plan names no stack on $G's largest partition, so there is no reason to check for"; return 1; } ;;
            nearfull) want='free|used|data' ;;
        esac
        load_step 4 refuse-fit "$@" --fit-largest "$FIT_PCT%" --only plan &&
            { grep -qiE "($want)" "$R/logs/rebuild-refuse-fit".{out,err} ||
                bad "load refuse-fit: refused, but not for $VARIANT's reason ($want): $(grep -v '^$' "$R/logs/rebuild-refuse-fit".{out,err} | tail -3 | tr '\n' ' ')"; }
    else
        load_step 0 fit-plan "$@" "${FITA[@]}" --only plan
    fi
    h2=$(md5sum "${dst[@]}" | cut -d' ' -f1 | paste -sd' ' -)
    if [[ $h1 == "$h2" ]]; then
        ok "the plans left every target image's bytes as they were"
    else
        bad "a plan wrote to a target image ($h1 -> $h2)"
    fi
    return 0
}

# One bko-holt load call in the rescuer: WANT exit, NAME, then load's args.
load_step() { local want=$1 name=$2; shift 2
    # t2-only: answer-prompt
    if [[ -n $ANSWER && $name == assemble ]]; then answer_load_step "$want" "$name" "$@"; return; fi
    # t2-only-end
    # t2-only: json
    if [[ -n ${JPASS:-} ]] && json_is_stage "$name"; then json_load_step "$want" "$name" "$@"; return; fi
    # t2-only-end
    ht_load_try "$R/logs/rebuild-$name.out" "$R/logs/rebuild-$name.err" sshk "$rkey" "echo $HT_STARTED; $RHOLT load /mnt/share/layout.json $*"
    local got=$?
    if [[ $got == "$want" ]]; then ok "load $name (exit $got)"; return 0; fi
    bad "load $name: exit $got, want $want: $(grep -v '^$' "$R/logs/rebuild-$name.err" | tail -3 | tr '\n' ' ')"
    return 1
}

# Whether LAYOUT (a dump) has a TYPE anywhere in its storage: exit 0 it has,
# 1 it hasn't; a layout that can't be read counts as having it.
layout_has() {
    python3 -I -c 'import json, sys
def has(v):
    if isinstance(v, dict):
        return any(has(x) for x in v.values())
    if isinstance(v, list):
        return any(has(x) for x in v)
    return v == sys.argv[2]
try:
    with open(sys.argv[1]) as f:
        d = json.load(f)
except (OSError, ValueError):
    sys.exit(0)
sys.exit(0 if has(d.get("storage", d) if isinstance(d, dict) else d) else 1)' "$1" "$2"
}

# t2-only: rescue
# HT_VARIANT=rescue's config partition (rescue_config, RT14): the backup's hostname (its
# snapshots', which bko-rescue lists a machine's backups by) and repository ID, read here
# with the run's rustic-bko, and the source's dump as the machine's system.json, written
# onto the image's BACKOTTER partition in the new overlay by config-part.py
# (logs/rescue-config.log, and the document as logs/system.json).  RESCUE_HOST: the
# hostname.  Exit 1 (a harness FAIL said) when it can't be.
rescue_config() {
    local log=$R/logs/rescue-config.log rustic=("$RUSTIC" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache) id
    : > "$log"
    RESCUE_HOST=$("${rustic[@]}" snapshots --json 2>>"$log" | python3 -c '
import json, sys
flat = []
for g in json.load(sys.stdin):
    flat += g["snapshots"] if isinstance(g, dict) and isinstance(g.get("snapshots"), list) else [g]
hosts = sorted({s.get("hostname") for s in flat if s.get("hostname")})
if len(hosts) != 1:
    sys.exit("the backup has %d hostnames (%s), not one" % (len(hosts), hosts))
print(hosts[0])' 2>>"$log")
    id=$("${rustic[@]}" cat config 2>>"$log" | python3 -c 'import json, sys; print(json.load(sys.stdin)["id"])' 2>>"$log")
    if [[ -z $RESCUE_HOST || -z $id ]]; then
        harness "config partition: the backup's hostname and repository ID couldn't be read (logs/rescue-config.log: $(tail -n 1 "$log"))"; return 1
    fi
    local iid url=/mnt/share/repo
    if [[ -n ${HT_RESCUE_REST:-} ]]; then
        rest_up || return 1
        url=rest:http://bko@10.0.2.2:$REST_PORT/repo/
    fi
    iid=$(python3 -B "$HERE/config-part.py" "$R/rescuer.qcow2" --layout "$S/layout.json" --hostname "$RESCUE_HOST" \
              --repo-url "$url" --repo-id "$id" --out "$R/logs/system.json" 2>>"$log") ||
        { harness "config partition: config-part.py (logs/rescue-config.log: $(tail -n 1 "$log"))"; return 1; }
    ok "config partition: $RESCUE_HOST's system.json (install ID $iid, the source's dump as its layout, the repository $id at $url) on the image's BACKOTTER partition, in the overlay"
}
# HT_RESCUE_REST's server: restic-rest-server over S (its /repo) on a free loopback port,
# with one login of this run's (user bko; its password in R/rest, 0700, with characters an
# address must encode), checked to take it and no other.  REST_PORT, REST_PID.  It dies with
# this shell; rest_down stops it by its PID.
rest_up() {
    local d=$R/rest c="" i
    rest_down; rm -rf "$d"
    (umask 077 && mkdir -p "$d" && python3 -I - "$d" <<'EOS'
import base64, hashlib, secrets, sys, urllib.parse
d = sys.argv[1]
pw = "bb12/%s@%s%%:x" % (secrets.token_hex(8), secrets.token_hex(8))
open(d + "/password", "w").write(pw)
# What to look for: its two random parts, which every form of it has.
open(d + "/forms", "w").write("\n".join([pw[5:21], pw[22:38]]) + "\n")
open(d + "/htpasswd", "w").write("bko:{SHA}" + base64.b64encode(hashlib.sha1(pw.encode()).digest()).decode() + "\n")
EOS
    ) || { harness "rest-server: its login couldn't be made"; return 1; }
    REST_PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    setpriv --pdeathsig TERM "$(type -P restic-rest-server)" --path "$S" --listen "127.0.0.1:$REST_PORT" \
        --htpasswd-file "$d/htpasswd" --log "$R/logs/rest-access.log" </dev/null >"$R/logs/rest-server.log" 2>&1 &
    REST_PID=$!
    for ((i = 0; i < 30; i++)); do
        c=$(rest_codes "$d/password"); [[ $c == none* ]] || break
        sleep 1
    done
    [[ $c == "200 401 401" ]] || { harness "rest-server on 127.0.0.1:$REST_PORT: HTTP $c for the run's login, a wrong one and none, not 200 401 401 (logs/rest-server.log)"; return 1; }
    ok "rest-server up on 127.0.0.1:$REST_PORT: it takes this run's login, and refuses a wrong one and none"
}
rest_codes() {
    python3 -I - "$REST_PORT" "$1" <<'EOS'
import base64, sys, urllib.error, urllib.request
pw = open(sys.argv[2]).read()
op = urllib.request.build_opener(urllib.request.ProxyHandler({}))
def code(login):
    h = {"Authorization": "Basic " + base64.b64encode(login.encode()).decode()} if login else {}
    try:
        return op.open(urllib.request.Request("http://127.0.0.1:%s/repo/config" % sys.argv[1], headers=h), timeout=10).status
    except urllib.error.HTTPError as e:
        return e.code
    except OSError:
        return "none"
print(code("bko:" + pw), code("bko:not " + pw), code(None))
EOS
}
rest_down() {
    [[ -n ${REST_PID:-} ]] || return 0
    kill "$REST_PID" 2>/dev/null; wait "$REST_PID" 2>/dev/null
    REST_PID=
}
# HT_RESCUE_REST: where the login's password may not be, with the rescuer still up at Done:
# anywhere on the image (bko-rescue's session file, repo-url, had it until bko-holt's
# --wipe-secret took it before the boot stage's programs: one left there is a failed wipe), the
# config partition (raw), the command lines sampled during the restore (logs/rescue/argv.txt)
# and this run's logs.  The forms go over ssh's stdin, never in a command line.
rest_secret_check() {
    local forms=$R/rest/forms f found
    [[ $(sshk "$rkey" 'cat > /dev/null; echo up' < "$forms") == up ]] || { harness "rest-server: the image didn't answer for the login's search"; return; }
    found=$(sshk "$rkey" 'cat > /dev/shm/bb12-forms; grep -rlaF -D skip -f /dev/shm/bb12-forms /run /tmp /var /etc /root /mnt/backotter* /dev/shm 2>/dev/null | grep -v "^/dev/shm/bb12-forms$" | while read -r f; do stat -c "%a %n" "$f"; done; d=$(blkid -L BACKOTTER) && { grep -qaF -f /dev/shm/bb12-forms "$d" && echo "on the config partition $d"; echo "looked: $d"; }; journalctl --no-pager -o cat 2>/dev/null | grep -qF -f /dev/shm/bb12-forms && echo "in the journal"; rm -f /dev/shm/bb12-forms' < "$forms" 2>&1)
    printf '%s\n' "$found" > "$R/logs/rescue/login-found.txt"
    grep -q '^looked: /dev/' <<<"$found" || harness "rest-server: the config partition wasn't searched for the login (logs/rescue/login-found.txt)"
    # (A repo-url still in the session's folder, restlogin.rs's file, is one of these: not wiped.)
    f=$(grep -v '^looked: ' <<<"$found")
    [[ -z $f ]] && ok "the login's password: nowhere on the image at Done (bko-rescue's session file with it wiped), nor on its config partition or in its journal" ||
        bad "the login's password is on the image: ${f//$'\n'/; } (logs/rescue/login-found.txt)"
    if [[ $(grep -c rustic "$R/logs/rescue/argv.txt") -gt 0 && $(grep -c -- --repo-file "$R/logs/rescue/argv.txt") -gt 0 ]]; then
        ok "$(wc -l < "$R/logs/rescue/argv.txt") command lines sampled on the image during the restore, bko-holt's --repo-file and rustic-bko's among them"
    else
        bad "the command lines sampled on the image have no bko-holt --repo-file or no rustic-bko (logs/rescue/argv.txt)"
    fi
    f=$(grep -rlaF -f "$forms" "$R/logs")
    [[ -z $f ]] && ok "the login's password is in none of this run's logs (command lines, system.json, transcript, load.log, the stick's machines/)" ||
        bad "the login's password is in ${f//$'\n'/ }"
    local refused reads
    refused=$(grep -c '" 401 .*"rustic"$' "$R/logs/rest-access.log"); reads=$(grep -cE '"GET /repo/data/.*" 20[06] .*"rustic"$' "$R/logs/rest-access.log")
    if ((refused > 0 && reads > 0)); then
        ok "rest-server: rustic-bko's wrong login refused (401, $refused), and $reads reads of the repository's data with the right one"
    else
        bad "rest-server's access log: $refused requests of rustic-bko's refused, $reads reads of the repository's data: neither may be 0 (logs/rest-access.log)"
    fi
}
# HT_VARIANT=rescue's rebuild (RT14), with the rescuer up, the share mounted and the decoy
# (DECOY) made: the image's own bko-rescue said (logs/rescue-image.txt) and this copy's
# launcher put in place of its console over SSH (with HT_RESCUE_BIN, that bko-rescue and
# this copy's bko-store too; with HT_RESCUE_HOLT, that bko-holt); then rescue-drive.py
# restarts the serial getty from the shell img-boot.py left, and takes bko-rescue from its
# first screen to Done (logs/rescue/: transcript.txt, result.json; logs/rescue-drive.log).
# The decoy must keep its filesystem, `status` must see partition, format and close done and
# nothing next, and load.log is kept, as for the stages.  Then the rescuer goes down.
rescue_rebuild() {
    local decoy=$1 stick rc pairs=() a pp=() why
    stick=$(dirname "$T")/stick
    local bins="/usr/local/bin/bko-rescue $RHOLT /usr/lib/backotter/console /usr/local/bin/bko-store"
    sshk "$rkey" "echo \"image: \$(/usr/local/bin/bko-rescue --version 2>&1)\"; sha256sum $bins 2>&1" \
        > "$R/logs/rescue-image.txt" 2>&1
    # rput FILE PATH: FILE onto the image at PATH, executable, by a temp file renamed over it
    # once its sha256 is FILE's (an empty or short copy is never put in place).
    rput() {
        local h; h=$(sha256sum < "$1" | cut -d' ' -f1)
        sshk "$rkey" "cat > '$2.rt14' && h=\$(sha256sum < '$2.rt14' | cut -d' ' -f1) && { [ \"\$h\" = $h ] || { echo \"$2.rt14: sha256 \$h, not $h\"; exit 1; }; } && chmod 755 '$2.rt14' && mv -f '$2.rt14' '$2'" \
            < "$1" >> "$R/logs/rescuer-setup.log" 2>&1
    }
    rput "$stick/layer/usr/lib/backotter/console" /usr/lib/backotter/console ||
        { harness "rescue image: this copy's launcher couldn't be put in place of its console (logs/rescuer-setup.log)"; vm_down "$rkey"; return; }
    if [[ -n ${HT_RESCUE_BIN:-} ]]; then
        rput "$HT_RESCUE_BIN" /usr/local/bin/bko-rescue && rput "$stick/layer/usr/local/bin/bko-store" /usr/local/bin/bko-store ||
            { harness "rescue image: HT_RESCUE_BIN's bko-rescue couldn't be put on it (logs/rescuer-setup.log)"; vm_down "$rkey"; return; }
    fi
    if [[ -n ${HT_RESCUE_HOLT:-} ]]; then
        rput "$HT_RESCUE_HOLT" "$RHOLT" ||
            { harness "rescue image: HT_RESCUE_HOLT's bko-holt couldn't be put on it (logs/rescuer-setup.log)"; vm_down "$rkey"; return; }
    fi
    sshk "$rkey" "echo \"now: \$(/usr/local/bin/bko-rescue --version 2>&1)\"; sha256sum $bins 2>&1" \
        >> "$R/logs/rescue-image.txt" 2>&1
    # (The bko-rescue the run drove, in the ok line: its version (no commit in it) and its
    # sha256's head, the pin's unless HT_RESCUE_BIN's; and HT_RESCUE_HOLT's bko-holt.)
    local ver
    ver="$(sed -n 's/^now: //p' "$R/logs/rescue-image.txt" | head -n 1), sha256 $(awk '$2 == "/usr/local/bin/bko-rescue" { h = substr($1, 1, 12) } END { print h }' "$R/logs/rescue-image.txt"), $( [[ -n ${HT_RESCUE_BIN:-} ]] && echo "HT_RESCUE_BIN's" || echo "the pin's")"
    [[ -z ${HT_RESCUE_HOLT:-} ]] || ver+="; bko-holt sha256 $(awk -v f="$RHOLT" '$2 == f { h = substr($1, 1, 12) } END { print h }' "$R/logs/rescue-image.txt"), HT_RESCUE_HOLT's"
    # (Not in ${V:+...}: an apostrophe there opens a quote, as ht1-bsd.sh's.)
    local put_note=""
    [[ -z ${HT_RESCUE_BIN:-} ]] || put_note+=", HT_RESCUE_BIN's bko-rescue ($HT_RESCUE_BIN) with this copy's bko-store"
    [[ -z ${HT_RESCUE_HOLT:-} ]] || put_note+=", HT_RESCUE_HOLT's bko-holt ($HT_RESCUE_HOLT)"
    say "note: the image's $(sed -n 's/^image: //p' "$R/logs/rescue-image.txt"), the pin's build; this copy's launcher in place of its console$put_note"
    # img-boot.py's sshd was started from the serial console's shell, so it is in the serial
    # getty's unit, which the restart stops: it goes into a scope of its own first.
    sshk "$rkey" 'p=$(cat /run/sshd.pid 2>/dev/null) && [ -n "$p" ] && busctl call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager StartTransientUnit "ssa(sv)a(sa(sv))" bko-rt14-sshd.scope fail 1 PIDs au 1 "$p" 0 && sleep 1 && grep -q bko-rt14-sshd.scope /proc/$p/cgroup' \
        >> "$R/logs/rescuer-setup.log" 2>&1 ||
        { harness "rescue image: the run's sshd couldn't be moved out of the serial getty's unit (logs/rescuer-setup.log)"; vm_down "$rkey"; return; }
    for a in "${map[@]}"; do [[ $a == --map ]] || pairs+=("$a"); done
    if [[ -n $gpass ]]; then
        [[ $gpass == *-passphrase ]] || { bad "HT_VARIANT=rescue: $G's key is $(basename "$gpass"), and bko-rescue asks for a passphrase"; vm_down "$rkey"; return; }
        pp=(--passphrase-file "$gpass")
    fi
    rm -rf "$R/logs/rescue"
    local login=() sampler=
    if [[ -n ${HT_RESCUE_REST:-} ]]; then
        login=(--login-file "$R/rest/password" --login-wrong)
        mkdir -p "$R/logs/rescue"
        # Every command line the image has while bko-rescue runs, once each, ten looks a second.
        TMO=4600 sshk "$rkey" 'rm -f /run/bb12-stop; while [ ! -e /run/bb12-stop ]; do for p in /proc/[0-9]*/cmdline; do tr "\000\n" "  " < $p 2>/dev/null; echo; done; sleep 0.1; done 2>/dev/null | awk "!s[\$0]++ { print; fflush() }"' \
            > "$R/logs/rescue/argv.txt" 2>/dev/null </dev/null &
        sampler=$!
    fi
    timeout 4500 python3 -B "$HERE/rescue-drive.py" --socket "$IMG_BOOT_RELAY" --ui "$RESCUE_UI" --hostname "$RESCUE_HOST" \
        --password-file "$S/repo-password" "${pp[@]}" "${login[@]}" --map "$(IFS=,; echo "${pairs[*]}")" --out "$R/logs/rescue" \
        --restart "setsid -f systemctl --no-block restart serial-getty@ttyS0.service" --timeout 3600 > "$R/logs/rescue-drive.log" 2>&1
    rc=$?
    if [[ -n $sampler ]]; then
        sshk "$rkey" 'touch /run/bb12-stop' || kill "$sampler" 2>/dev/null
        wait "$sampler" 2>/dev/null
    fi
    why=$(python3 -c 'import json, sys; d = json.load(open(sys.argv[1])); print(d.get("why") or "", "|", " ".join(d.get("profile", {}).get(k, "?").split()[0] for k in ("mode", "lines", "colour")) if d.get("profile") else "")' \
              "$R/logs/rescue/result.json" 2>/dev/null)
    if ((rc == 0)); then
        ok "bko-rescue ($ver; $RESCUE_UI$( [[ $RESCUE_UI == full ]] && echo ", ${why#*| }")) restored $RESCUE_HOST onto ${pairs[*]} over the serial console (logs/rescue/transcript.txt)"
    else
        bad "bko-rescue over the serial console ($ver; $RESCUE_UI): ${why%% |*} (rc $rc; logs/rescue/transcript.txt, logs/rescue-drive.log)"
        RESCUE_FAILED=1
    fi
    sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load.log" 2>/dev/null
    # What bko-rescue left on the stick's config partition (the machine's folder: system.json,
    # its restore logs), read-only.
    sshk "$rkey" 'd=$(blkid -L BACKOTTER) && mkdir -p /tmp/bko-rt14-cp && mount -o ro "$d" /tmp/bko-rt14-cp && { tar -C /tmp/bko-rt14-cp -cf - backotter/machines; r=$?; umount /tmp/bko-rt14-cp; exit $r; }' \
        > "$R/logs/rescue/stick-machines.tar" 2>/dev/null || say "note: the config partition's machines/ couldn't be copied (logs/rescue/stick-machines.tar)"
    [[ -z ${HT_RESCUE_REST:-} ]] || rest_secret_check
    # (blkid's own exit said beside its output: 2, no label or filesystem, is a lost decoy, a
    # FAIL; only no answer at all, ssh's, is the harness's.)
    local out label
    out=$(sshk "$rkey" "blkid -o value -s LABEL $decoy; echo \"blkid-rc=\$?\"")
    if [[ $out =~ (^|$'\n')blkid-rc=([0-9]+)$ ]]; then
        label=${out%blkid-rc=*}; label=${label%$'\n'}
        [[ $label == ht1decoy ]] || bad "the decoy lost its filesystem (its label ${label:-none}, blkid exit ${BASH_REMATCH[2]})"
    else
        harness "the decoy's label couldn't be read after bko-rescue's restore: ssh got no answer"
    fi
    if ((rc == 0)); then
        if ht_status_read "$R/logs/rebuild-status-after-rescue.txt" sshk "$rkey" "$RHOLT load /mnt/share/layout.json ${map[*]} --only status"; then
            local st
            for st in partition format close; do
                grep -q "^$st  *done" "$R/logs/rebuild-status-after-rescue.txt" || { [[ $st == format ]] && ht_status_closed "$R/logs/rebuild-status-after-rescue.txt"; } || bad "status after bko-rescue's restore: $(grep "^$st " "$R/logs/rebuild-status-after-rescue.txt")"
            done
            grep -q "^next: nothing" "$R/logs/rebuild-status-after-rescue.txt" || bad "status after bko-rescue's restore: $(grep '^next' "$R/logs/rebuild-status-after-rescue.txt")"
        else
            harness "the load status after bko-rescue's restore couldn't be read (logs/rebuild-status-after-rescue.txt)"
        fi
    fi
    vm_down "$rkey"
    rest_down
    rm -rf "$R/rest"
    rm -f "$R/rescuer.qcow2" "$R/img-key" "$R/img-key.pub" "$IMG_BOOT_RELAY"
}
# t2-only-end
phase_rebuild() {
    say "== rebuild"
    # A rescuer HT_KEEP left up from the last try.
    [[ -z $(ht_qemus "$R") ]] || vm_down "$rkey"
    cp "$RUSTIC" "$S/rustic-bko"; [[ $GARCH != amd64 ]] || cp "$BIN"/*.deb "$S/"   # this run's, when rerun after a fix (bko-holt: copied as the run started)
    [[ ! -f $BIN/bcachefs ]] || cp "$BIN/bcachefs" "$S/"
    # load's --key-file needs it here too, in a run with no backup phase to
    # have written it (the refusal variants) as typed, without the newline.
    [[ -z $gpass ]] || printf '%s' "$(cat "$gpass")" > "$S/passphrase"
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_key || return
# t2-only-end
# t2-only: late
    # (Without it, a pack that an earlier rebuild cut short, and ended before its repair.)
    if [[ -n ${HT_LATE_DAMAGE:-} ]]; then late_pack damage || return
    elif [[ -d $R/late-pack ]]; then late_pack repair || return; fi
# t2-only-end
    # (bs2: the preparation's repository bound again for a run from here on, and
    # the chmod kept out of it: read-only, the preparation's; ht1-bs2.sh.)
    if [[ $VARIANT == bs2 ]]; then bs2_repo_again || return; bs2_share_readable; else chmod -R a+rX "$S"; fi
    rm -f "$R/rescuer.qcow2" "$R/logs/rebuild-plan.txt" "${dst[@]}"   # (verify judges by this rebuild's plan only)
    if [[ $VARIANT == img ]]; then
        qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F raw "$R/rescuer.qcow2" 16G
        rm -f "$R/img-key" "$R/img-key.pub"; ssh-keygen -q -t ed25519 -N '' -C ht1-img -f "$R/img-key" || { bad "rescue image: no run key"; return; }
    else
        qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$R/rescuer.qcow2"
    fi
    # t2-only: rescue
    [[ -z $RESCUE ]] || rescue_config || return
    # t2-only-end
    # HT_POOLS: the disks of the pools it leaves out are kept, not targets.
    pools_keep
    # (DOFF: an offline dump's disks are named as the rescuer saw them, vdb on: th_offline.)
    local DOFF=0; ! th_offline || DOFF=1
    # (SD: the source's disk I as its dump names it: sdisk, or the rescuer's vdX for an offline dump.)
    local SD=(); for ((i = 0; i < n; i++)); do if ((DOFF)); then SD+=("vd${letters[i+DOFF]}"); else SD+=("$(sdisk "$i")"); fi; done
    map=() erase=()
    for ((i = 0; i < n; i++)); do
        [[ -z ${KEEP[i]:-} ]] || continue
        map+=(--map "${SD[i]}=vd${letters[i+1]}"); erase+=(--erase "/dev/vd${letters[i+1]}")
    done
    # HT_FIT: each mapped source disk's own --fit SRC=fill, SRC=fill-lv or SRC=PCT.
    if [[ -n $FIT_OWN ]]; then
        FITA=()
        for a in "${map[@]}"; do [[ $a == --map ]] || FITA+=(--fit "${a%%=*}=$FIT_OWN"); done
    fi
    ((${#KEEP[@]} == 0)) || say "note: HT_POOLS=$HT_POOLS: disk(s) $(for i in "${!KEEP[@]}"; do echo -n "vd${letters[i]} "; done)kept as the source's (an overlay of each), not rebuilt"
    local disks=()
    for ((i = 0; i < n; i++)); do
        if [[ $VARIANT == bs2 ]]; then
            bs2_target_make "$i" "${dst[i]}" || return; disks+=(--disk "${dst[i]}")
        elif [[ -n ${KEEP[i]:-} ]]; then
            (cd "$R" && qemu-img create -q -f qcow2 -b "src-$i.qcow2" -F qcow2 "dst-$i.qcow2") || { bad "an overlay of src-$i.qcow2 for the kept disk vd${letters[i]}"; return; }
            disks+=(--disk "${dst[i]}")
        else
            qemu-img create -q -f qcow2 "${dst[i]}" "$(($(size_of "${imgs[i]}") + DELTA))"; disks+=(--disk "${dst[i]}")
        fi
    done
    # The decoy: a disk after the targets that already holds a filesystem,
    # as big as the source's first disk, so not being blank is the only
    # reason load can give for refusing it.
    local decoy=/dev/vd${letters[n+1]}
    rm -f "$R/decoy.qcow2"; qemu-img create -q -f qcow2 "$R/decoy.qcow2" "$(size_of "${imgs[0]}")"
    disks+=(--disk "$R/decoy.qcow2")
    # The rescuer boots in the source's firmware mode.  Its UEFI variables
    # aren't the restored machine's (each vm-run --uefi starts fresh), so
    # the boot stage runs with --no-nvram, and the restored disk boots from
    # the ESP's removable path (GVARS: through the entries of its own store).
    # (bs2: resumed from a saved state, its disks hot-plugged, when it can: ht1-bs2.sh.)
    local RKARGS=()
    if ((RKERN)); then
        rescuer_kernel || { harness "rescuer setup: its kernel and initrd, to boot it by BIOS ($(tail -n 1 "$R/logs/rescuer-kernel.log"))"; return; }
        say "note: the rescuer is $(basename "$RESCUER_IMG")'s system booted by SeaBIOS on its own kernel: the Debian 13 rescuer's can't mount $G's XFS (metadir)"
    fi
    if [[ $VARIANT == bs2 ]] && bs2_rescuer_resume; then :; else
    # The targets have the source's block sizes, and so has the decoy (its
    # first disk's): load refuses a target of another sector size before it
    # looks for a file system (target.rs), and the decoy must be refused
    # for its file system alone.  The rescuer's own disk stays at 512.
    local rblk=()
    if ((${#SBLK[@]})); then
        local b=512 j
        for ((j = 0; j < n; j++)); do b+=,${SBLK[j]:-512}; done
        rblk=(--disk-block-sizes "$b,${SBLK[0]:-512}")
    fi
    # HT_RESUME: the rescuer's disks have serials too, its targets' never
    # the source's (bkotgtI against the guest's or bkosrcI): with the same
    # string on both, J14 would take a target for the machine's own disk.
    local rser=()
    if [[ ${HT_RESUME:-} == 1 || -n ${HT_LATE_CUT:-} ]]; then
        local sl=bkoresc j
        for ((j = 0; j < n; j++)); do sl+=,bkotgt$j; done
        rser=(--disk-serials "$sl,bkodecoy")
    fi
    IMG_BOOT=${IMG_PLAT:-} vm_up "$R/rescuer.qcow2" "$R/logs/rescuer-serial.log" "${rfw[@]}" "${rblk[@]}" "${rser[@]}" --memory 3072 "${disks[@]}" -- "${RKARGS[@]}" \
        -virtfs "local,path=$S,mount_tag=bkoshare,security_model=none,readonly=on${BS2_VIRTFS_MORE:-}"
    vm_wait "$rkey" "$R/logs/rescuer-serial.log" ||
        { local why; why=$(img_dead "$R/logs/rescuer-serial.log"); bad "rescuer boots${why:+: $why}"
          # (No sshd to power it off by: vm_down would wait 180 s for that.)
          # shellcheck disable=SC2046  # PIDs
          [[ -z $why ]] || kill $(ht_qemus "$R") 2>/dev/null
          vm_down "$rkey"; return; }
    fi
    if [[ $VARIANT == img ]]; then
        # (After QEMU opened the image: the pin unchanged now means the
        # inode it booted is the one the run started with.)
        local now; now=$(pin_id)
        if [[ $now != "$IMG_ID" ]]; then
            IMG_HARNESS="the pin changed during the run"
            bad "rescue image: $IMG_HARNESS: $IMG_PIN at the start: $IMG_ID; at the rebuild: $now"
            vm_down "$rkey"; return
        fi
        say "note: booted the pin $IMG_PIN: $IMG_ID"
    fi
    if [[ $VARIANT == img ]]; then
        # The image's own tools, or a FAIL: nothing is installed in it.
        sshk "$rkey" 'mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share && for c in mkfs.ext4 mkfs.xfs mkfs.btrfs mkfs.vfat mkfs.f2fs mkfs.nilfs2 mkfs.jfs mkfs.bcachefs zpool zfs mdadm cryptsetup lvm sgdisk bko-holt rustic-bko; do command -v $c >/dev/null || { echo "missing: $c"; exit 1; }; done; uname -r' \
            > "$R/logs/rescuer-setup.log" 2>&1 || { bad "rescue image: share and tools ($(tail -n 1 "$R/logs/rescuer-setup.log"))"; vm_down "$rkey"; return; }
    else
    # The share, and what the rescuer lacks: f2fs-tools and jfsutils (the
    # rescuers have both since their rebuild of 2026-11-30; those of
    # 2026-11-05 lacked jfsutils, which every run installed: apt's caches,
    # man-db and, on Ubuntu 26, the initramfs), and bcachefs (make-bcachefs-tools.sh's, built on
    # Debian 13) only when the layout has a bcachefs.  The log names each deb
    # installed.  Its deps go in in one
    # apt call, only those the rescuer has no version of (the Ubuntu 26
    # rescuer's own libblkid1, libudev1 and the rest stay as they are), with
    # needrestart held off (it restarted udev, journald and ssh mid-run), and
    # bcachefs must then run, or the setup fails.
    local bch=0; ! layout_has "$S/layout.json" bcachefs || bch=1
    sshk "$rkey" "BCH=$bch"'; mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share && export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1 NEEDRESTART_MODE=l && inst() { echo "setup: installing $*"; apt-get install -y -q -o DPkg::Lock::Timeout=600 "$@" >/dev/null; } && { command -v mkfs.f2fs >/dev/null || inst /mnt/share/f2fs-tools_*.deb; } && { command -v mkfs.jfs >/dev/null || inst /mnt/share/jfsutils_*.deb; } && { [ "$BCH" = 0 ] || command -v bcachefs >/dev/null || { [ -f /mnt/share/bcachefs ] || { echo "the layout has a bcachefs, and neither the rescuer nor the share has bcachefs (make-bcachefs-tools.sh)"; exit 1; }; want=; for d in /mnt/share/bcachefs-deps-*.deb; do [ -f "$d" ] || continue; p=$(dpkg-deb -f "$d" Package) || exit 1; dpkg-query -W -f "\${Status}" "$p" 2>/dev/null | grep -q " installed$" || want="$want $d"; done; { [ -z "$want" ] || inst $want; } && install -m 755 /mnt/share/bcachefs /usr/local/sbin/bcachefs && LD_BIND_NOW=1 bcachefs version >/dev/null || { echo "bcachefs: its deps or the binary failed (deps:${want:- none})"; exit 1; }; echo "bcachefs installed (deps:${want:- none})"; }; }' \
        > "$R/logs/rescuer-setup.log" 2>&1 || { bad "rescuer setup (share, f2fs-tools, jfsutils$( ((bch)) && echo ", bcachefs")): $(tail -n 1 "$R/logs/rescuer-setup.log")"; vm_down "$rkey"; return; }
    fi
    sshk "$rkey" "mkfs.ext4 -q -F -L ht1decoy $decoy" >> "$R/logs/rescuer-setup.log" 2>&1 || { bad "rescuer setup (the decoy's filesystem)"; vm_down "$rkey"; return; }
    ok "rescuer up, share mounted"
    # t2-only: json
    [[ -z $JSON_RUN ]] || json_keys_put "$rkey" || { bad "rescuer setup (the key files into $JKEYS)"; vm_down "$rkey"; return; }
    # t2-only-end
    # t2-only: rescue
    if [[ -n $RESCUE ]]; then rescue_rebuild "$decoy"; return; fi
    # t2-only-end
    # (bs2's leftovers set: a seed, and what the rescuer found on the disk.)
    [[ $VARIANT != bs2 ]] || bs2_before_load || { vm_down "$rkey"; return; }
    # The first and last MiB of every target and the decoy, before and after
    # the refusals and the dry run, which must write nothing.
    local edges="for d in ${erase[*]#--erase} $decoy; do s=\$(blockdev --getsz \$d); echo \$d \$(dd if=\$d bs=512 count=2048 status=none | md5sum | cut -c1-32) \$(dd if=\$d bs=512 skip=\$((s - 2048)) count=2048 status=none | md5sum | cut -c1-32); done"
    # A line per target (erase holds --erase and the device, so half of it) and
    # the decoy's; before is 0 while that capture couldn't be read.
    local nedges=$(( ${#erase[@]} / 2 + 1 )) before=0
    local flags=()
    # (bs2: tier 1 boots with a fresh NVRAM, so --no-nvram as ever; tier 2
    # keeps one, and the case's own options say.)
    ((uefi)) && [[ $VARIANT != bs2 || $BS2_TIER == 1 ]] && [[ ${HT_NVRAM:-} != 1 ]] && flags+=(--no-nvram)
    [[ $VARIANT != bs2 ]] || flags+=("${BS2_FLAGS[@]}")
    flags+=("${REFORMAT[@]}")
    [[ -z ${HT_POOLS:-} ]] || flags+=(--pools "$HT_POOLS")
    # (A refusal variant always takes these: they are what it runs for.)
    if [[ ${HT_QUICK:-} != 1 || -n $FITONLY ]]; then
    if edges_read "$rkey" "$edges" "$R/logs/edges-before.txt" "$nedges"; then
        before=1
    else
        harness "the targets' and the decoy's first and last MiB couldn't be read before the refusals (logs/edges-before.txt): what they write isn't checked"
    fi
    # Safety first: each refuses and writes nothing.
    load_step 4 refuse-nomap
    load_step 4 refuse-root --map "${SD[0]}=vda" --erase vda
    # The decoy, mapped without --erase, must be refused for holding a
    # filesystem (the other disks map to their blank targets).
    load_step 4 refuse-decoy "--map ${SD[0]}=${decoy#/dev/}" "${map[@]:2}" \
        && { cat "$R/logs/rebuild-refuse-decoy".{out,err} | grep -q "isn't blank" || bad "load refuse-decoy: refused, but not for the decoy's filesystem"; }
    fi
    [[ -n $gpass ]] && flags+=($(python3 - "$S/layout.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
# Every LUKS volume (crypttab's, and Ubuntu's ZFS keystore, which isn't in
# crypttab) gets the source's passphrase, as does a ZFS encryption root
# that asks for one; a root with a raw or hex key file gets a new key.
names = {e["name"] for e in (d["storage"].get("crypttab") or [])}
for dm in d["storage"].get("dm_devices") or []:
    if (dm.get("dm") or {}).get("target") == "crypt" and not any(n == dm["dm"].get("dm_name") for n in names):
        names.add(dm["dm"]["dm_name"])
for n in sorted(names):
    print(f"--key-file {n}=/mnt/share/passphrase")
for ds in ((d["storage"].get("zfs") or {}).get("tools") or {}).get("datasets") or []:
    if ds.get("encryptionroot") == ds.get("name") and ds.get("keyformat") == "passphrase":
        print(f"--key-file {ds['name']}=/mnt/share/passphrase")
PY
))
# t2-only: luksunread
    if [[ -n $LUNREAD ]]; then
        lunread_refusal "${map[@]}" "${flags[@]}" || { kept_or_down; return; }
        flags+=("${LOAD_ARGS[@]}")
    fi
# t2-only-end
# t2-only: key-file-from
    # (The key files come back in the stage loop, at KFF.)
    if [[ -n $KFF ]]; then kff_split "${flags[@]}" || { kept_or_down; return; }; flags=("${KFF_REST[@]}"); fi
# t2-only-end
    # The fitting variants' own checks come before the dry run (and for
    # nearfull and refuse they are as far as the run goes), on load's
    # arguments as they are here, without --fit-largest: one of the checks is
    # that plan refuses without it.
    if [[ -n $FIT && ( ${HT_QUICK:-} != 1 || -n $FITONLY ) ]]; then
        fit_checks "${map[@]}" "${erase[@]}" "${flags[@]}" || { kept_or_down; return; }
    fi
    # From here every call carries the flag, the dry run, each stage and each
    # `status` alike: a stage run without it after a fit must not go on.
    [[ -z $FIT ]] || flags+=("${FITA[@]}")
    if [[ -n $FITONLY ]]; then
        # The refusal was the whole run: nothing may have been written.
        [[ $(sshk "$rkey" "blkid -o value -s LABEL $decoy") == ht1decoy ]] || bad "the decoy lost its filesystem"
        if ((before)); then
            if ! edges_read "$rkey" "$edges" "$R/logs/edges-after.txt" "$nedges"; then
                harness "the targets' and the decoy's first and last MiB couldn't be read after the refusals (logs/edges-after.txt)"
            elif cmp -s "$R/logs/edges-before.txt" "$R/logs/edges-after.txt"; then
                ok "the refusals left every target's and the decoy's first and last MiB as they were"
            else
                bad "a refusal wrote to a disk (logs/edges-before.txt, edges-after.txt)"
            fi
        fi
        sshk "$rkey" 'cat /run/bko-holt/log/load.log 2>/dev/null' > "$R/logs/rebuild-load.log"
        [[ ${HT_KEEP:-} == 1 ]] && { kept_or_down; return; }
        vm_down "$rkey"
        rm -f "$R/rescuer.qcow2" "$R/rescuer-vmlinuz" "$R/rescuer-initrd"
        return
    fi
    if [[ ${HT_QUICK:-} != 1 ]]; then
    load_step 0 dry-partition "${map[@]}" "${flags[@]}" --only partition
    vdb_blank "$rkey"
    case $? in
        0) ok "nothing written without --commit" ;;
        1) bad "vdb was written without --commit" ;;
        *) harness "whether vdb was written without --commit couldn't be checked: $VDB_WHY" ;;
    esac
    if ((before)); then
        if ! edges_read "$rkey" "$edges" "$R/logs/edges-after.txt" "$nedges"; then
            harness "the targets' and the decoy's first and last MiB couldn't be read after the refusals and the dry run (logs/edges-after.txt)"
        elif cmp -s "$R/logs/edges-before.txt" "$R/logs/edges-after.txt"; then
            ok "the refusals and the dry run left every target's and the decoy's first and last MiB as they were"
        else
            bad "a refusal or the dry run wrote to a disk (logs/edges-before.txt, edges-after.txt)"
        fi
    fi
    fi
    local map=("${map[@]}" "${erase[@]}" "${flags[@]}")
    local repo=(--repo /mnt/share/repo --password-file /mnt/share/repo-password --archiver "$RARCH" --snapshot "latest:$SRC_MP")
    [[ $VARIANT != bs2 ]] || repo=(--repo /mnt/share/repo --password-file /mnt/share/repo-password --archiver "$RARCH" --snapshot "$(bs2_snapshot)")
    # t2-only: json
    [[ -z $JSON_RUN ]] || json_private_args
    # t2-only-end
    local stages=()
    # oneshot: the whole rebuild as one command; `status` after it must show
    # every stage it can see done.  (Its plan is read too: verify's judge.py --plan.)
    read -ra stages < <(ht_load_stages "$R/logs/rebuild-plan.txt" sshk "$rkey" "$RHOLT load /mnt/share/layout.json ${map[*]} ${repo[*]} --only plan")
    ((${#stages[@]})) || { harness "load's plan couldn't be read: ssh got no answer (logs/rebuild-plan.txt)"; kept_or_down; return; }
    [[ $VARIANT != oneshot ]] || stages=(oneshot)
    # HT_RESUME: close after restore, Go on by opening (goon: status's
    # resume.stages, run in its place), then a reboot and Go on by opening
    # again (reboot: open under --json, then the stages after it).
    if [[ ${HT_RESUME:-} == 1 ]]; then
        [[ $VARIANT == "" && -z $JSON_RUN && -z ${HT_THROUGH:-} ]] || { bad "HT_RESUME=1 goes with a plain run (no HT_VARIANT, json or HT_THROUGH)"; vm_down "$rkey"; return; }
        stages=(partition assemble format mount restore close goon reboot)
    fi
    local resumed=0
    if [[ -n ${HT_THROUGH:-} ]]; then
        [[ " ${stages[*]} " == *" $HT_THROUGH "* ]] || { bad "HT_THROUGH=$HT_THROUGH: not one of ${stages[*]}"; vm_down "$rkey"; return; }
        local upto=() st; for st in "${stages[@]}"; do upto+=("$st"); [[ $st == "$HT_THROUGH" ]] && break; done; stages=("${upto[@]}")
    fi
    # t2-only: json
    [[ -z ${JPASS:-} ]] || json_before_stages || { kept_or_down; return; }
    # t2-only-end
    local k s
    for ((k = 0; k < ${#stages[@]}; k++)); do
        s=${stages[k]}
        if [[ $s == goon ]]; then
            resume_goon "${map[@]}" || { kept_or_down; return; }
            stages=("${stages[@]:0:k+1}" "${GOON[@]}" "${stages[@]:k+1}")
            resumed=1; continue
        fi
        if [[ $s == reboot ]]; then
            resume_reboot "${map[@]}" || { kept_or_down; return; }
            stages=("${stages[@]:0:k+1}" "${GOON[@]}" "${stages[@]:k+1}")
            resumed=2; continue
        fi
        if [[ $s == again ]]; then
            resume_again "${map[@]}" || { kept_or_down; return; }
            stages=("${stages[@]:0:k+1}" "${GOON[@]}" "${stages[@]:k+1}")
            continue
        fi
# t2-only: late
        if [[ $s == snapshots && -n ${HT_LACKS:-}${HT_LATE_CUT:-} ]]; then
            late_stage "${map[@]}" || { kept_or_down; return; }
            ((${#GOON[@]} == 0)) || stages=("${stages[@]:0:k+1}" "${GOON[@]}") resumed=1
            continue
        fi
# t2-only-end
        local how=(--only "$s") extra=() tag=$s
        ((resumed)) && tag=$s-$((resumed + 1))
        [[ $s == restore || $s == snapshots || $s == oneshot ]] && extra=("${repo[@]}")
        [[ $s == oneshot ]] && how=(--through close)
# t2-only: key-file-from
        [[ -z $KFF || $s != "$KFF" ]] || map+=("${KFF_KEYS[@]}")
# t2-only-end
# t2-only: new-passphrase
        # (Between the restore and boot stages: what assemble's prompt would have made.)
        [[ -z $NEWPASS || $s != boot ]] || newpass_add || { kept_or_down; return; }
# t2-only-end
        TMO=3600 load_step 0 "$tag" "${map[@]}" "${extra[@]}" "${how[@]}" --commit || {
            sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load.log"
            # What the rescuer looked like when the stage failed.
            sshk "$rkey" 'set -x; findmnt -R /mnt/bko-target; grep -E "zfs|/mnt/bko" /proc/mounts; zpool list -v; zfs list -o name,mounted,mountpoint,canmount; fuser -vm /mnt/bko-target 2>&1; lsblk -f; cat /proc/swaps; ls -l /dev/zvol 2>&1; dmsetup ls; cat /proc/mdstat; for f in /proc/[0-9]*/mountinfo; do grep -q bko-target $f 2>/dev/null && p=${f#/proc/} && p=${p%/mountinfo} && echo "mount namespace with bko-target: pid $p $(cat /proc/$p/comm) $(readlink /proc/$p/ns/mnt)"; done; findmnt -t nsfs; for b in $(findmnt -n -t nsfs -o TARGET); do nsenter --mount=$b cat /proc/self/mountinfo 2>/dev/null | grep bko-target | sed "s|^|mount namespace bound at $b: |"; done; readlink /proc/self/ns/mnt' > "$R/logs/rebuild-failed-state.txt" 2>&1
            kept_or_down; return; }
        ht_status_read "$R/logs/rebuild-status-after-$tag.txt" sshk "$rkey" "$RHOLT load /mnt/share/layout.json ${map[*]} --only status" ||
            { harness "the load status after $tag couldn't be read: ssh got no answer (logs/rebuild-status-after-$tag.txt)"; continue; }
        if [[ $s == oneshot ]]; then
            # Once closed, mount, restore and boot can't be seen (status
            # says so), just as after the staged run's close; nor the file
            # systems in a closed container (ht_status_closed).
            local st
            for st in partition format close; do
                grep -q "^$st  *done" "$R/logs/rebuild-status-after-$s.txt" || { [[ $st == format ]] && ht_status_closed "$R/logs/rebuild-status-after-$s.txt"; } || bad "status after the one-command rebuild: $(grep "^$st " "$R/logs/rebuild-status-after-$s.txt")"
            done
            grep -q "^next: nothing" "$R/logs/rebuild-status-after-$s.txt" || bad "status after the one-command rebuild: $(grep '^next' "$R/logs/rebuild-status-after-$s.txt")"
        else
            # (open's row is assemble's: what it opened.)
            local row=$s; [[ $s == open ]] && row=assemble
            grep -q "^$row  *done" "$R/logs/rebuild-status-after-$tag.txt" || [[ $row == assemble ]] || bad "status after $tag: $(grep "^$row " "$R/logs/rebuild-status-after-$tag.txt")"
        fi
        # t2-only: json
        [[ -z ${JPASS:-} ]] || json_status_after "$s"
        # t2-only-end
    done
    # The decoy was never a target: it still holds its filesystem.
    [[ $(sshk "$rkey" "blkid -o value -s LABEL $decoy") == ht1decoy ]] || bad "the decoy lost its filesystem"
    sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load.log"
    ! gnomeos_is || gnomeos_load_check
    [[ ${HT_NVRAM:-} != 1 ]] || sshk "$rkey" 'efibootmgr -v' > "$R/logs/rescuer-nvram.txt" 2>&1
    parrot_nvram_check
    [[ $VARIANT != bs2 ]] || bs2_after_load
    [[ ${HT_KEEP:-} == 1 ]] && { kept_or_down; return; }
    # (bs2: QEMU quits once the targets are let go of and synced: ht1-bs2.sh.)
    if [[ $VARIANT == bs2 ]]; then bs2_rescuer_down; else vm_down "$rkey"; fi
    [[ $VARIANT != bs2 ]] || bs2_chain_save
    rm -f "$R/rescuer-vmlinuz" "$R/rescuer-initrd"
    rm -f "$R/rescuer.qcow2" "$R/img-key" "$R/img-key.pub"
    # t2-only: json
    [[ -z $JSON_RUN || -n ${JPASS:-} ]] || json_rebuild
    # t2-only-end
}
# goon_of FILE: the resume.stages of the status in FILE, and `again` where
# more come once open has run (ask_again: what is on a closed container isn't
# known before).
goon_of() {
    python3 -c 'import json, sys
r = json.load(open(sys.argv[1]))["resume"]
print(" ".join(r["stages"] + ["again"] * (r.get("ask_again") is True)))' "$1"
}
# GOON from status asked once more, after open (logs/rebuild-again-status.json).
resume_again() {
    local f=$R/logs/rebuild-again-status.json
    TMO=600 sshk "$rkey" "$RHOLT load /mnt/share/layout.json $* --only status --json" > "$f" 2> "${f%.json}.err"
    read -ra GOON < <(goon_of "$f" 2>/dev/null)
    [[ ${#GOON[@]} -gt 0 && " ${GOON[*]} " != *" open "* && " ${GOON[*]} " != *" again "* ]] ||
        { bad "status --json, asked again after open, has no stages to go on with: ${GOON[*]:-none} (logs/rebuild-again-status.json; $(tail -n 1 "${f%.json}.err"))"; return 1; }
    ok "after open, status --json goes on with: ${GOON[*]}"
}
# HT_RESUME (J14, RT10o): after close, in the same session, `status
# --json` with the run's arguments (ARGS) must say Go on, and open first
# (logs/rebuild-resume-status.json); GOON is its resume.stages.  Exit 1 (a
# FAIL said) when it doesn't.
resume_goon() {
    local f=$R/logs/rebuild-resume-status.json why
    TMO=600 sshk "$rkey" "$RHOLT load /mnt/share/layout.json $* --only status --json" > "$f" 2> "$R/logs/rebuild-resume-status.err"
    why=$(python3 - "$f" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
r = d.get("resume") or {}
if r.get("go_on") is not True or (r.get("stages") or [None])[0] != "open":
    print("resume %s; targets %s" % (json.dumps(r), json.dumps(d.get("targets"))))
PY
) || why="its document can't be read ($(tail -n 1 "$R/logs/rebuild-resume-status.err"))"
    [[ -z $why ]] || { bad "status --json after close doesn't go on by opening: $why"; return 1; }
    read -ra GOON < <(goon_of "$f")
    ok "after close, status --json goes on by opening: ${GOON[*]}"
}
# HT_RESUME (J14, RT10o, open questions 41 and 43): the rescuer rebooted at
# the end, its share mounted again, so this session's records and marks are
# gone.  Its targets' serials (bkotgtI) aren't the source's, so each is known
# to be another disk: `status --json` with ARGS must offer Go on by opening,
# every target `resumable` (and `all_done` false: the marks are gone)
# (logs/rebuild-reboot-status.json), and `--only open --json --commit` must
# exit 0 (logs/rebuild-reboot-open.json).  GOON is then the stages after
# open in its resume.stages.  Exit 1 (a FAIL said) when not.
resume_reboot() {
    sshk "$rkey" 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load-before-reboot.log"
    vm_reboot "$rkey" || { bad "the rescuer's reboot after the rebuild (HT_RESUME)"; return 1; }
    resume_rebooted "$@"
}
# The same, once the rescuer is up again.
resume_rebooted() {
    local f=$R/logs/rebuild-reboot-status.json o=$R/logs/rebuild-reboot-open.json why rc
    sshk "$rkey" 'mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share' >> "$R/logs/rescuer-setup.log" 2>&1 ||
        { bad "the share after the rescuer's reboot"; return 1; }
    TMO=600 sshk "$rkey" "$RHOLT load /mnt/share/layout.json $* --only status --json" > "$f" 2> "${f%.json}.err"
    why=$(python3 - "$f" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
r = d.get("resume") or {}
t = d.get("targets") or []
if r.get("go_on") is not True or (r.get("stages") or [None])[0] != "open" or not t or any(x.get("resumable") is not True for x in t) or d.get("all_done") is not False:
    print("resume %s; targets %s; all_done %s" % (json.dumps(r), json.dumps(t), json.dumps(d.get("all_done"))))
PY
) || why="its document can't be read ($(tail -n 1 "${f%.json}.err"))"
    [[ -z $why ]] || { bad "after the rescuer's reboot, status --json doesn't go on by opening: $why"; return 1; }
    read -ra GOON < <(goon_of "$f"); GOON=("${GOON[@]:1}")
    # (With --json every run but status wants a key file nobody else can read: a copy of the
    # share's.  The stages without --json take the share's own.)
    local keys=/run/ht1-reopen args
    args=("${@//=\/mnt\/share\/passphrase/=$keys/passphrase}")
    TMO=600 sshk "$rkey" "{ [ ! -f /mnt/share/passphrase ] || { install -d -m 700 $keys && install -m 600 /mnt/share/passphrase $keys/passphrase; }; } && $RHOLT load /mnt/share/layout.json ${args[*]} --only open --json --commit; r=\$?; rm -rf $keys; exit \$r" > "$o" 2> "${o%.json}.err"; rc=$?
    ((rc == 0)) || { bad "after the rescuer's reboot, --only open --json --commit exits $rc (logs/rebuild-reboot-open.json: $(grep -o '"code":"[a-z_]*"' "$o" | sort -u | tr '\n' ' '))"; return 1; }
    ok "after the rescuer's reboot, status --json goes on by opening (every target resumable, all_done false), open ran; then ${GOON[*]}"
}
# t2-only: late
# late_pack damage|repair: HT_LATE_DAMAGE's pack.
late_pack() {
    local said
    if ! said=$(python3 -I "$HERE/late-pack.py" "$1" "$S/repo" "$R/late-pack" "$RUSTIC" "$S/repo-password" "$SRC_MP${HT_LATE_DAMAGE:-}" 2>&1); then
        harness "late-pack.py $1: $(tail -n 1 <<<"$said")"; return 1
    fi
    say "note: $(tail -n 1 <<<"$said")"
}
# late_missing PATH...: status --json names these snapshots as missing, and no
# other (but those that the backup hasn't got).
late_missing() {
    local f=$R/logs/rebuild-late-status.json why
    TMO=600 sshk "$rkey" "$RHOLT load /mnt/share/layout.json ${map[*]} --only status --json" > "$f" 2> "${f%.json}.err"
    why=$(python3 - "$f" "$@" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
got = {str(x["path"]) for x in d.get("snapshots_missing") or [] if x["state"] != "not-in-backup"}
if got != set(sys.argv[2:]):
    print("it names " + (", ".join(sorted(got)) or "none"))
PY
) || why="its document can't be read ($(tail -n 1 "${f%.json}.err"))"
    [[ -z $why ]] || { bad "status --json after the snapshots stage: missing should be ${*:-none}: $why"; return 1; }
    ok "status --json after the snapshots stage: missing: ${*:-none}"
}
# Runs the stage under late-cut.sh until the machine has restarted.  (Not vm_reboot, which
# would wait the whole hour too where load has ended without the cut.)
late_cut() {
    local id now end
    id=$(TMO=20 sshk "$rkey" cat /proc/sys/kernel/random/boot_id) && [[ -n $id ]] || { harness "the rescuer doesn't answer before the cut"; return 1; }
    TMO=20 sshk "$rkey" "setsid -f sh /root/late-cut.sh $HT_LATE_CUT $RHOLT load /mnt/share/layout.json $* ${repo[*]} --only snapshots --commit </dev/null >/run/late-cut.log 2>&1"
    # (As long as the whole stage may take: the snapshots before the Nth are made in full.)
    end=$((SECONDS + 3600))
    while ((SECONDS < end)); do
        now=$(TMO=8 sshk "$rkey" 'cat /proc/sys/kernel/random/boot_id; grep "^late-cut: load ended" /run/late-cut.log' 2>/dev/null)
        [[ -z $now || ${now%%$'\n'*} == "$id" ]] || return 0
        [[ $now != *"late-cut: load ended"* ]] || break
        sleep 1
    done
    bad "the cut in snapshot $HT_LATE_CUT never came: $(TMO=20 sshk "$rkey" 'tail -n 2 /run/late-cut.log' | tr '\n' ' ')"
    return 1
}
# The snapshots stage of a run with HT_LACKS or HT_LATE_CUT (phase_rebuild's
# map and repo).  GOON: the stages that finish the rebuild after the cut, else
# none.
late_stage() {
    GOON=()
    if [[ -n ${HT_LATE_CUT:-} ]]; then
        gput "$rkey" "$HERE/late-cut.sh" /root/late-cut.sh || { harness "late-cut.sh didn't get into the rescuer"; return 1; }
        late_cut "$@" || return 1
        HT_LATE_CUT=
        resume_rebooted "$@" || return 1
        [[ ${GOON[*]} != again ]] || resume_again "$@" || return 1
        [[ " ${GOON[*]} " == *" snapshots "* && " ${GOON[*]} " != *" restore "* && " ${GOON[*]} " != *" boot "* ]] ||
            { bad "after the cut, Go on should make the other snapshots, without restore or boot: ${GOON[*]}"; return 1; }
        return 0
    fi
    TMO=3600 load_step 7 snapshots "$@" "${repo[@]}" --only snapshots --commit || return 1
    # shellcheck disable=SC2086  # its words are the paths
    late_missing $HT_LACKS || return 1
    [[ -n ${HT_LATE_DAMAGE:-} ]] || return 0
    late_pack repair || return 1
    TMO=3600 load_step 0 snapshots-again "$@" "${repo[@]}" --only snapshots --commit && late_missing
}
# t2-only-end
# HT_KEEP=1: the rescuer stays up, as the stage left it; else it goes down.
kept_or_down() {
    if [[ ${HT_KEEP:-} == 1 ]]; then
        say "rescuer kept up: ssh -i $rkey -p $PORT -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null root@127.0.0.1 (load: $RHOLT load /mnt/share/layout.json ...)"
    else
        vm_down "$rkey"
    fi
}

# The restored boot's journal, when it never answered SSH (the console shows
# only a login prompt): its disks' writes, snap_hold's before vm_down, mounted
# read-only over the restored disks, and the boot's journal (its console's
# boot ID, else the last one there) into logs/restored-journal.txt.  For
# phase_verify (its key and DST_MP); what the FAIL line names in RJ_NOTE.
# (Not in a subshell: snap_save closes snap_hold's fds, and HT_MOUNTED.)
restored_journal() {
    RJ_NOTE=""
    local d=$R/tmp/restored-boot out=$R/logs/restored-journal.txt f i main="" others=() id j
    rm -rf "$d"; mkdir -p "$d"
    snap_save "$d"
    # Each restored disk's overlay: the next one of its size, in QEMU's order
    # (its disks' on vm-run's command line; a UEFI variable store's is smaller),
    # named its backing file (a zram target's raw, as vm-run boots it).
    local used=() vs fmt
    for ((i = 0; i < n; i++)); do
        vs=$(size_of "${dst[i]}" 2>/dev/null) || continue
        for f in "${SNAP_FILES[@]}"; do
            [[ " ${used[*]} " != *" $f "* && $(size_of "$f" 2>/dev/null) == "$vs" ]] || continue
            fmt=raw; [[ -b ${dst[i]} ]] || fmt=$(qemu-img info --output=json "${dst[i]}" | python3 -c 'import json, sys; print(json.load(sys.stdin)["format"])') || break
            qemu-img rebase -u -F "$fmt" -b "$(realpath "${dst[i]}")" "$f" || break
            used+=("$f")
            if ((i == 0)); then main=$f; else others+=(--disk "$f"); fi
            break
        done
    done
    if [[ -z $main ]]; then rm -rf "$d"; RJ_NOTE="no journal: QEMU's -snapshot file of ${dst[0]} not found"; return; fi
    if ! (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "${others[@]}" "${key[@]}" "$main" "$DST_MP") > "$R/logs/restored-journal-mount.log" 2>&1; then
        rm -rf "$d"; RJ_NOTE="no journal: its disks don't mount, logs/restored-journal-mount.log"; return
    fi
    HT_MOUNTED=$DST_MP
    # (SteamOS: /var/log is a bind of home's .steamos/offload/var/log, and
    # var's own var/log an empty mount point: docs/design/steamos.md.)
    j=$DST_MP/var/log/journal
    [[ -d $DST_MP/home/.steamos/offload/var/log/journal ]] && j=$DST_MP/home/.steamos/offload/var/log/journal
    id=$(grep -aoE 'bootid=[0-9a-f]{32}' "$R/logs/restored-serial.log" | tail -n 1 | cut -d= -f2)
    if [[ ! -d $j ]]; then
        RJ_NOTE="no journal: no /var/log/journal on the restored root"
    elif [[ -n $id ]] && journalctl -D "$j" -b "$id" -o short-monotonic --no-pager > "$out" 2>&1; then
        RJ_NOTE="logs/restored-journal.txt"
    elif journalctl -D "$j" -b 0 -o short-monotonic --no-pager > "$out" 2>&1; then
        RJ_NOTE="logs/restored-journal.txt: the journal's last boot, not the console's ${id:-(no boot ID there)}"
    else
        RJ_NOTE="no journal: journalctl failed, logs/restored-journal.txt"
    fi
    (trap '' TERM INT HUP; exec "$T/vm-umount" "$DST_MP") >> "$R/logs/restored-journal-mount.log" 2>&1; HT_MOUNTED=
    rm -rf "$d"
}

# What the restored disk's record beside its boot needs of memory, in KiB: the
# guest's, as its source phase measured it (phases.tsv: the same boot and dump),
# with a tenth on top, and the judging's, 8.5 times the source's record as JSON
# (fsmeta.py compare and judge.py hold both records: 5.2 to 8.6 times it over 47
# kept records of 25 MB to 670 MB, chopin and clementi 2026-12-23; python3's own
# 64 MiB count for more in a smaller one).  Nothing where either is unknown.
verify_need() {
    local vm f js; f=$(ht_meta src)
# t2-only: top-row
    [[ -z ${HT_TOP_ROW:-} ]] || return 0   # (the top level's records come on top: in turn)
# t2-only-end
    vm=$(awk -F'\t' '$1 == "source" { a = $5 } END { print a }' "$R/logs/phases.tsv" 2>/dev/null)
    [[ $vm =~ ^[1-9][0-9]*$ && -s $f ]] || return 0
    if [[ $f == *.zst ]]; then js=$(zstd -dcq -- "$f" | wc -c); else js=$(stat -c %s "$f"); fi
    [[ $js =~ ^[1-9][0-9]*$ ]] || return 0
    echo $((vm * 11 / 10 + 65536 + js / 1024 * 17 / 2))
}
dst_stat() { stat -L -c '%n: %s bytes, written %y' "${dst[@]}" 2>&1; }
# The record made beside the boot (phase_verify's dst0, from before both) is of
# the disk as load left it: its files weren't written since.
dst_unwritten() {
    [[ -n $dst0 ]] || return 0
    local now; now=$(dst_stat)
    [[ $now == "$dst0" ]] || harness "the restored disk was written to while it was recorded beside its boot: $(comm -13 <(sort <<<"$dst0") <(sort <<<"$now") | tr '\n' ';'), before: $(comm -23 <(sort <<<"$dst0") <(sort <<<"$now") | tr '\n' ';')"
    dst0=""
}

# phase_verify's: the restored disk mounted read-only, recorded and judged
# against the source's record, with the checks of its files (its key,
# VM_MOUNT_BTRFS_ROOT).
verify_tree() {
    # (As in backup: vm-mount and vm-umount ignore TERM, INT and HUP.)
    if (trap '' TERM INT HUP; exec "$T/vm-mount" --ro "${extra_dst[@]}" "${key[@]}" "${dst[0]}" "$DST_MP") > "$R/logs/verify-mount.log" 2>&1; then
        HT_MOUNTED=$DST_MP
        python3 "$T/compare/fsmeta.py" record "$DST_MP" "$(ht_meta_new dst)" "${BS2_FSMETA[@]}" > "$R/logs/fsmeta-dst.log" 2>&1
# t2-only: top-row
        local toprec=0
        if [[ -n ${HT_TOP_ROW:-} ]]; then
            top_mount "$DST_MP" && top_record dst && toprec=1
            top_umount
        fi
# t2-only-end
        [[ $VARIANT != bs2 ]] || bs2_after_dst_record
        steamos_origins "$DST_MP" restored
        esp_record "$DST_MP" dst >> "$R/logs/esp-record.log" 2>&1 || bad "record the restored ESPs that nothing mounts (logs/esp-record.log)"
        truenas_record "$DST_MP" dst
        mok_check "$DST_MP"
# t2-only: kylin
        kylin_lacks_check
# t2-only-end
# t2-only: rolog
        [[ -z $ROLOG ]] || rolog_restored_tree
# t2-only-end
        elilo_check "$DST_MP"
        tu_record_dst "$DST_MP"
        (trap '' TERM INT HUP; exec "$T/vm-umount" "$DST_MP") >> "$R/logs/verify-mount.log" 2>&1; HT_MOUNTED=
        python3 "$T/compare/fsmeta.py" compare "$(ht_meta src)" "$(ht_meta dst)" > "$R/logs/fsmeta-compare.txt" 2>&1
# t2-only: mx254luks
        mx_home
# t2-only-end
        # (--reformat onto btrfs: the source's swap files, which load makes again NOCOW.)
        swapsof=(); [[ ${#REFORMAT[@]} -eq 0 || ! -f $R/dumps/src.json ]] || swapsof=(--swap-files-of "$R/dumps/src.json")
        # (Tiny Hat: the source's dump says its architecture, and so the ESP's loader.)
        local thdump=(); ((tinyhat)) && thdump=(--tinyhat-dump "$R/dumps/src.json")
        # (KDE Linux: the records are of its btrfs top level, judged with the
        # source's booted version's /etc layer as etc/: kdelinux_source.)
        local kdl=(); [[ ! -s $R/logs/source-kdelinux-versions.txt ]] || kdl=(--kdelinux "$(head -n 1 "$R/logs/source-kdelinux-versions.txt")")
        # (GNOME OS: the ESP held to the source's bytes, the staged raw images left out: judge.py's GNOMEOS_SOURCE.)
        ! gnomeos_is || kdl+=(--gnomeos)
        # (SteamOS: what the /etc overlays' origins, which load rewrites, name in each tree; without both a DIFF.)
        if steamos_is && [[ -s $R/logs/source-steamos-origins.json && -s $R/logs/restored-steamos-origins.json ]]; then
            kdl+=(--steamos-origins "$R/logs/source-steamos-origins.json" "$R/logs/restored-steamos-origins.json")
        fi
        # (EasyOS: a running one's dump, so load's reset of its running
        # flags is expected, and required: judge.py's easyos_flags.)
        ((easyos)) && kdl+=(--easyos-dump "$R/dumps/src.json")
        # (Load's plan: with snapshots made after boot, grub-btrfs's menu is the source's.)
        [[ ! -s $R/logs/rebuild-plan.txt ]] || kdl+=(--plan "$R/logs/rebuild-plan.txt")
        if python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$(ht_meta src)" "$(ht_meta dst)" "${BS2_FSJUDGE[@]}" "${REFORMAT[@]}" "${swapsof[@]}" "${thdump[@]}" "${kdl[@]}" > "$R/logs/fsjudge.txt" 2>&1; then
            ok "fsmeta: the files agree but for the boot stage's ($(tail -1 "$R/logs/fsjudge.txt"))"
        else
            bad "fsmeta: $(grep '^DIFF' "$R/logs/fsjudge.txt" | head -5 | tr '\n' ' ')"
        fi
# t2-only: top-row
        ((!toprec)) || top_judge
# t2-only-end
        if [[ -f $R/esp/src-uuids ]]; then
            local whose="proxmox-boot-tool's ESPs"; [[ ! -f $R/esp/src-kind ]] || whose="TrueNAS's ESPs"
            if python3 "$HERE/judge.py" esp "$R/esp" > "$R/logs/espjudge.txt" 2>&1; then
                ok "$whose: the source's by content ($(tail -1 "$R/logs/espjudge.txt"); logs/espjudge.txt)"
            else
                bad "$whose: $(grep '^DIFF' "$R/logs/espjudge.txt" | head -3 | tr '\n' ' ')"
            fi
        fi
        truenas_judge_tree
    else
        bad "mount the restored disk"
    fi
}

phase_verify() {
    say "== verify"
    # t2-only: rescue
    [[ -z $RESCUE_FAILED ]] || { say "note: verify not run: bko-rescue's restore didn't end in Done (its FAIL above)"; return; }
    # t2-only-end
    tinyhat_env || return
    easyos_env || return
    gnomeos_env || return
# t2-only: mx254luks
    mx_env || return
# t2-only-end
    pools_keep   # (HT_POOLS's kept disks: boot_each_disk)
    [[ $VARIANT != bs2 ]] || bs2_verify_begin
    # A rescuer HT_KEEP left up has the targets open.
    [[ -z $(ht_qemus "$R") ]] || vm_down "$rkey"
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || { ucfde_headers; ucfde_same_machine || return; }
# t2-only-end
    mkdir -p "$DST_MP"
    local key=(); [[ -n $gpass ]] && key=(--key "$gpass")
    local -x VM_MOUNT_BTRFS_ROOT; VM_MOUNT_BTRFS_ROOT=$(tu_mount_root)   # (as in backup)
    # The files as load left them, recorded and judged, and the restored disk's
    # own boot: both at once where ht_overlap has the room, else in turn, the
    # files first.  Neither writes to the disk: vm-mount --ro and its qemu-nbd
    # and QEMU under -snapshot all open it read-only, the boot's writes going to
    # its overlay in R/tmp; dst_unwritten holds the run to that.  Always in turn:
    # BackShot2's cases (ht1-bs2.sh has steps between the two) and EasyOS's,
    # whose boot is timed (easyos_boot).
    local dst0=""
    if [[ $VARIANT != bs2 ]] && ((!easyos)) && ht_overlap "the restored disk's record, beside its boot" "$(verify_need)"; then
        dst0=$(dst_stat); HT_MOUNTED=$DST_MP
        ht_beside verify_tree
    else
        verify_tree
    fi
    slack_mbr_check
    # A --guest-tpm guest's restored disk boots on a new machine's TPM (gvars).
    [[ -z $GTPM ]] || { rm -rf "$R/restored.tpm"; mkdir -m 700 "$R/restored.tpm"; }
    gvars restored; local dvfw=("${VFW[@]}")
    # GNOME OS with GTPM: cell c, the same machine: the restored disk boots
    # on a copy of the source's TPM (as its boots left it) and of its
    # uefi-vars.fd (GNOME's enrolled db: with a fresh Microsoft-only store
    # GNOME's shim is refused and PCR 7 moves).  A new machine is cell d's
    # (gnomeos_cell_d, after these boots).
    if [[ -n $GTPM && -n $GVFROM ]] && gnomeos_is; then
        rm -rf "$R/restored-same.tpm" "$R/restored-same-vars.fd"
        if cp -a "$R/source.tpm" "$R/restored-same.tpm" && chmod -R u+w "$R/restored-same.tpm" && cp "$GVFROM" "$R/restored-same-vars.fd" && chmod u+w "$R/restored-same-vars.fd"; then
            dvfw=(--tpm "$R/restored-same.tpm" --uefi-vars "$R/restored-same-vars.fd")
        else
            bad "cell c: copy the source's TPM (R/source.tpm) and uefi-vars.fd for the restored boot: on a new machine's instead"
        fi
    fi
# t2-only: uc24-fde
    # (uc24-fde's cell c: the same machine, ucfde_same_machine's copies.)
    [[ -z ${UCFDE:-} ]] || dvfw=(--tpm "$R/restored-same.tpm" --uefi-vars "$R/restored-same-vars.fd")
# t2-only-end
    local t0=$SECONDS
    CONSOLE_KEY=$ckey vm_up "${dst[0]}" "$R/logs/restored-serial.log" --snapshot "${fw[@]}" "${dvfw[@]}" "${BS2_VFW[@]}" "${extra_dst[@]}"
    if ! vm_wait "$gkey"; then
        local pn="its QEMU had ended"; [[ -z $(ht_qemus "$R") ]] || pn=$(port_note "$PORT")
        snap_hold "$R"; vm_down "$gkey"; ht_join; dst_unwritten; restored_journal
        bad "the restored disk boots by itself (no SSH: $pn; logs/restored-serial.log; $RJ_NOTE)"; return
    fi
    ok "the restored disk boots by itself, SSH with the guest's key"
    easyos_boot restored $((SECONDS - t0))
    ! gnomeos_is || gnomeos_cell_c
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_cell_c
# t2-only-end
    # GRUB's environment block (grubenv's env_block=512+1, in btrfs's
    # reserved area, which mkfs.btrfs zeroes): load's format stage writes
    # it again.  GRUB says so on the console when it can't read it.
    if grep -aqs 'invalid environment block' "$R/logs/restored-serial.log" && ! grep -aqs 'invalid environment block' "$R/logs/source-serial.log"; then
        bad "GRUB on the restored disk: \"invalid environment block\" (logs/restored-serial.log), not on the source's"
    fi
    if grep -qs 'HD(' "$R/logs/source-nvram-boot.txt" && [[ -n $GVARS ]]; then
        sshk "$gkey" "$NVBOOT" > "$R/logs/restored-nvram-boot.txt" 2>&1
        if cmp -s "$R/logs/source-nvram-boot.txt" "$R/logs/restored-nvram-boot.txt"; then
            ok "the restored disk booted through the source's NVRAM entry: $(head -1 "$R/logs/restored-nvram-boot.txt")"
        else
            bad "the restored disk booted through $(head -1 "$R/logs/restored-nvram-boot.txt"), the source through $(head -1 "$R/logs/source-nvram-boot.txt")"
        fi
    fi
    if [[ -n $detached ]]; then
        sshk "$gkey" "$MDSTAT" > "$R/logs/restored-mdstat.txt"
        if cmp -s "$R/logs/source-mdstat.txt" "$R/logs/restored-mdstat.txt"; then
            ok "restored arrays degraded as the source's: $(grep '_' "$R/logs/restored-mdstat.txt" | tr '\n' ';' | sed 's/;$//; s/;/; /g')"
        else
            bad "restored arrays: $(tr '\n' ' ' < "$R/logs/restored-mdstat.txt"), source's $(tr '\n' ' ' < "$R/logs/source-mdstat.txt")"
        fi
    fi
    bootstate "$gkey" > "$R/logs/restored-bootstate.txt"
    if ! bootstate_known "$R/logs/source-bootstate.txt"; then :   # (a K's from before: rerun its source phase)
    elif ! bootstate_same "$R/logs/source-bootstate.txt" "$R/logs/restored-bootstate.txt"; then
        bad "boot state: source $(tr '\n' ' ' < "$R/logs/source-bootstate.txt"), restored $(tr '\n' ' ' < "$R/logs/restored-bootstate.txt")"
    elif cmp -s <(head -1 "$R/logs/source-bootstate.txt") <(head -1 "$R/logs/restored-bootstate.txt"); then
        ok "boot state as the source's ($(head -1 "$R/logs/restored-bootstate.txt"))"
    else
        ok "boot state no worse than the source's (running; the source's $(tr '\n' ' ' < "$R/logs/source-bootstate.txt" | sed 's/ $//'))"
    fi
# t2-only: probe
    ht_probe dst "$gkey"
# t2-only-end
    tinyhat_record restored "$gkey"; tinyhat_compare restored "$( ((uefi)) && echo uefi || echo bios)"
    easyos_record restored "$gkey"; easyos_compare restored
    lvmid_check "$gkey"
    keyfiles_check "$gkey"
    parrot_check "$gkey"
    sb_check "$gkey"
    selinux_check "$gkey"
    solus_loader_check "$gkey"
    mageia_initrd_check "$gkey"
    slack_root_check "$gkey"
    pclos_boot_check "$gkey"
    snaps_check "$gkey"
    snapmgr_record restored "$gkey"
    [[ $VARIANT != bs2 ]] || bs2_restored_probe "$gkey"
    # A check that failed on the source too isn't the restore's doing.
    sshk "$gkey" "$HEALTH" > "$R/logs/restored-health.txt" 2>&1
    local rh=$R/logs/restored-health.txt
    ! rf_health "$gkey" || rh=$R/tmp/restored-health-rf.txt
    # MISSING-TOOL: a check that never ran, a FAIL whatever the source said.
    local worse; worse=$(comm -13 <(grep '^FAIL' "$R/logs/source-health.txt" 2>/dev/null | sort) <(grep '^FAIL' "$rh" | sort); grep '^MISSING-TOOL' "$rh")
    if [[ -z $worse ]] && grep -q 'load log kept' "$rh"; then
        ok "health: $(grep -v '^FAIL' "$rh" | tr '\n' ',' | sed 's/,$//; s/,/, /g')$(grep -q '^FAIL' "$rh" && echo "; as on the source: $(grep '^FAIL' "$rh" | tr '\n' ' ')")"
    else
        bad "health: $(echo "$worse" | tr '\n' ' ')"
    fi
    # t2-only: json
    [[ -z $JSON_RUN ]] || json_restored_log "$gkey"
    # t2-only-end
    if ! th_offline; then   # (Tiny Hat's 32-bit image: dumped offline by tinyhat_verify)
# t2-only: top-row
    [[ -z ${HT_TOP_ROW:-} || -z ${HT_NOT_MOUNTED:-} ]] || top_not_mounted "$gkey"
# t2-only-end
    gput "$gkey" "$S/bko-holt" /root/bko-holt
    ! gnomeos_is || gnomeos_check
    solus_mount_boot restored "$gkey"
    # A deepin source's dump kept its LUKS2 header (phase_source's dflags),
    # and dump's deepin note (a warning) depends on that: the restored
    # system's is made with the same flags, so the notes compare
    # (t2h-20261214T2127-a64c).  The header goes to /run/bko-holt/luks-headers
    # (RAM); storage.luks_headers is judge.py's to ignore.
    local rflags=()
    if python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1]))
sys.exit(0 if (d.get("boot") or {}).get("deepin") and (d.get("storage") or {}).get("luks_headers") else 1)' "$R/dumps/src.json" 2>/dev/null; then
        read -ra rflags <<<"$(sshk "$gkey" 'for d in $(blkid -t TYPE=crypto_LUKS -o device); do printf -- "--keep-luks-header %s " "$d"; done')"
    fi
    sshk "$gkey" "/root/bko-holt dump${rflags[*]:+ ${rflags[*]}}; rm -f /root/bko-holt" > "$R/dumps/dst.json" 2> "$R/logs/restored-dump.err" || bad "dump of the restored system"
    fi
    # (What follows reads what verify_tree wrote, or mounts the disk.)
    ht_join; dst_unwritten
    # An ostree source's baseline (its source phase): the rollback boots too,
    # after the dump, which is of the default boot as the source's was.
    [[ ! -f $R/logs/source-ostree-rollback.txt ]] || ostree_verify
    # So does an ABRoot source's other root.
    [[ ! -f $R/logs/source-abroot-other.txt ]] || abroot_verify
    # So does a Guix System source's previous generation.
    [[ ! -f $R/logs/source-guix-gens.txt ]] || guix_verify
    # And a transactional-update source's slots and health-checker (ht1-tu.sh).
    [[ ! -f $R/logs/source-tu.txt ]] || tu_verify
    # And a TrueNAS source's middleware, and its oldest BE activated and booted.
    [[ ! -f $R/logs/source-truenas.txt ]] || truenas_verify
    # And a ZFSBootMenu source's other BEs, picked from ZBM's menu.
    [[ ! -f $R/logs/source-zbm.tsv ]] || zbm_verify
    # And a KDE Linux source's other versions, by bootctl set-oneshot.
    [[ ! -f $R/logs/source-kdelinux-versions.txt ]] || kdelinux_verify
    # And a GNOME OS source's other versions, by bootctl set-oneshot.
    ! gnomeos_is || gnomeos_verify
    # And a SteamOS source's other slot and its default again, by --reboot-other.
    ! steamos_is || steamos_verify
# t2-only: uc24-fde
    [[ -z ${UCFDE:-} ]] || ucfde_revert
# t2-only-end
    if [[ $VARIANT == bs2 ]]; then bs2_restored_down; else vm_down "$gkey"; fi
    # A GNOME OS source with GTPM: cell d, the restored disk on a new machine.
    gnomeos_cell_d
    # Each disk alone (the spec's --boot-each-disk): a source with an ESP on each disk, or asked for.
    local nb=$((n - ${#KEEP[@]}))   # (HT_POOLS's kept disks aren't booted alone)
    case ${HT_BOOT_EACH_DISK:-auto} in
        1) ((nb > 1)) && boot_each_disk ;;
        auto) ((nb > 1)) && multi_esp && boot_each_disk ;;
    esac
    tinyhat_verify
    easyos_verify
    local how=(); [[ $VARIANT == bigger ]] && how=(--grow "$DELTA")
    [[ $VARIANT == degraded ]] && how=(--degraded)
    # The fitting variants: judge.py works the new geometry out as load did,
    # and lets nothing else differ.
    [[ -z $FIT ]] || how=(--fit "$DELTA" "${JPCT[@]}")
    # bs2: the restored dump against the drifted layout the case asked for.
    local jsrc=$R/dumps/src.json
    [[ $VARIANT != bs2 ]] || { how=("${BS2_JUDGE[@]}"); jsrc=$R/dumps/drifted.json; }
# t2-only: rolog
    [[ -z $ROLOG ]] || rolog_judge_src
# t2-only-end
# t2-only: luksunread
    [[ -z $LUNREAD ]] || lunread_judge
# t2-only-end
    # SteamOS: what the restored /etc overlays' origins named before the first
    # boot, which the restored system may have changed by its dump, and what
    # the source's did on its disk, which it may have changed after its dump.
    local preboot=()
    ! steamos_is || [[ ! -s $R/logs/restored-steamos-origins.json ]] || preboot=(--steamos-preboot "$R/logs/restored-steamos-origins.json")
    ! steamos_is || [[ ! -s $R/logs/source-steamos-origins.json ]] || preboot+=(--steamos-source "$R/logs/source-steamos-origins.json")
    # The IDs load's plan gives the btrfs snapshots it makes after the restore.
    # (None with bko-rescue, whose restore is no stage of ours.)
    local plan=(); [[ ! -s $R/logs/rebuild-plan.txt ]] || plan=(--plan "$R/logs/rebuild-plan.txt")
# t2-only: top-row
    # (The row isn't in the source's own dump: what it covers must be there.)
    [[ -z ${HT_TOP_ROW:-} ]] || plan+=(--row "$R/dumps/src-row.json")
# t2-only-end
    # (--reformat first: --degraded has to come right before the dumps.)
    if python3 "$HERE/judge.py" "${REFORMAT[@]}" "${preboot[@]}" "${plan[@]}" "${how[@]}" "$jsrc" "$R/dumps/dst.json" > "$R/logs/judge.txt" 2>&1; then
        ok "the dumps agree ($(tail -1 "$R/logs/judge.txt"))"
    else
        bad "the dumps differ: $(grep -c '^DIFF' "$R/logs/judge.txt") fields (logs/judge.txt)"
    fi
    # Raw GPT partitions (GNOME OS's /usr slots: GN3): each one's bytes the
    # source's (the dumps' SHA-256 and size), an empty slot its GPT entry only.
    if [[ -n $(python3 -I -c "$RAWPARTS_PY" "$jsrc" 2>/dev/null) ]]; then
        if python3 "$HERE/judge.py" rawparts "$jsrc" "$R/dumps/dst.json" > "$R/logs/rawpartjudge.txt" 2>&1; then
            ok "raw partitions: $(tail -n 1 "$R/logs/rawpartjudge.txt")"
        else
            bad "raw partitions: $(grep '^DIFF' "$R/logs/rawpartjudge.txt" | head -4 | tr '\n' ' ')(logs/rawpartjudge.txt)"
        fi
    fi
    # ZFSBootMenu: its images, every BE, the pool's properties and the key settings.
    if [[ -f $R/logs/source-zbm.tsv ]]; then
        if python3 "$HERE/judge.py" zbm "$jsrc" "$R/dumps/dst.json" "$(ht_meta src)" "$(ht_meta dst)" > "$R/logs/zbmjudge.txt" 2>&1; then
            ok "ZFSBootMenu: images, boot environments, pool and ZBM properties as the source's ($(tail -1 "$R/logs/zbmjudge.txt"); logs/zbmjudge.txt)"
        else
            bad "ZFSBootMenu: $(grep '^DIFF' "$R/logs/zbmjudge.txt" | head -4 | tr '
' ' ')(logs/zbmjudge.txt)"
        fi
    fi
    # TrueNAS: its boot-pool's datasets, properties and bootfs on their own.
    if [[ -f $R/logs/source-truenas.txt ]]; then
        if python3 "$HERE/judge.py" bes "$jsrc" "$R/dumps/dst.json" > "$R/logs/bejudge.txt" 2>&1; then
            ok "TrueNAS: boot-pool's datasets, local and user properties and bootfs as the source's: $(head -1 "$R/logs/bejudge.txt")"
        else
            bad "TrueNAS: boot-pool: $(grep '^DIFF' "$R/logs/bejudge.txt" | head -4 | tr '\n' ' ')(logs/bejudge.txt)"
        fi
    fi
    # t2-only: json
    [[ -z $JSON_RUN || -n ${JPASS:-} ]] || json_verify
    # t2-only-end
}

# What a run of these guests always says, for ht1-lib.sh's ht_always_held.  Most of the checks here go
# by what the source is found to have (its dump, its records, a file beside its disk), and without it
# they say nothing: another boot environment or slot to boot, an NVRAM entry, a key file, a snapshot.
# A guest added here has said each in its runs; one that loses the thing for good (an update of the
# guest) leaves the list.  Not BackShot2's cases, which change the layout, nor a run by hand whose
# setting takes a check away.
ht_always() {
    [[ $VARIANT != bs2 && -n ${HT_SOURCE_PREP-unset} && ! $dbg =~ \ HT_(THROUGH|SOURCE_PREP|BOOT_EACH_DISK)= ]] || return 0
    cat <<'EOF'
source 1 deepin25|gnomeos51-tpm the source's kept LUKS2 headers copied
backup 1 nobara44 rawvol:
backup 1 gnomeos51(-tpm)? rawpart:
verify 1 gentoo|alpine324-lvm|guix15-lvm GRUB's embedded lvmid
verify 1 chimera-uefi|debian13-hostile|debian14|gentoo-systemd|peppermint|sparky crypttab's key files as on the source
verify 1 anduinos2|garuda|kdelinux(-luks)?|leap16|microos|tumbleweed btrfs read-only snapshots
verify 1 cachyos-zfs|debian14|deepin25|guix15(-luks|-lvm|-zfs)?|kaos|kdelinux(-luks)?|lubuntu2604|mageia10(-luks)?|nobara44|pearos2611|pikaos4|proxmox9(-mirror)?|sparky|steamos3|truenas25|tuxedo|ultramarine45|void-zbm(-enc)? the restored disk booted through the source's NVRAM entry
verify 1 proxmox9(-mirror)? proxmox-boot-tool's ESPs
verify 1 truenas25(-mirror)? TrueNAS's ESPs
verify 2 proxmox9-mirror|truenas25-mirror restored disk
verify 1 kinoite44 ostree: the restored rollback boot
verify 1 vanilla3 abroot: the restored "
verify 2 guix15(-bios|-luks|-lvm|-zfs)? guix: the restored disk boots generation
verify 3 microos transactional: slot
verify 1 truenas25(-mirror)? TrueNAS: every BE's config database
verify 1 truenas25(-mirror)? TrueNAS: the oldest BE activated and booted
verify 1 kdelinux kdelinux: the restored set-oneshot boot
verify 1 kdelinux-luks kdelinux: the restored default boot
verify 1 gnomeos51(-tpm)? gnomeos: the restored set-oneshot boot
verify 1 gnomeos51(-tpm)? raw partitions:
verify 2 gnomeos51-tpm cell c:
verify 2 gnomeos51-tpm cell d:
verify 1 steamos3 steamos: the restored --reboot-other boot of slot
verify 2 void-zbm(-enc)? ZFSBootMenu: the restored boot of
verify 1 void-zbm(-enc)? ZFSBootMenu: images, boot environments
EOF
}
# t2-only: kylin
# openKylin's rows, both guests' (the steps above are openkylin*'s; oky3 and okc1 said both), under
# ht_always's own conditions.  In a block, not in the list, so that only holt:openkylin keys them
# (its only: item; docs/design/openkylin.md, "In Test2").
case $G in
openkylin*)
    eval "$(declare -f ht_always | sed '1s/ht_always/ht_always_listed/')"
    ht_always() {
        local listed; listed=$(ht_always_listed)
        [[ -n $listed ]] || return 0
        printf '%s\n' "$listed"
        cat <<'EOF'
verify 1 openkylin(-custom)? the restored disk booted through the source's NVRAM entry
verify 1 openkylin(-custom)? ostree: the restored rollback boot
EOF
    }
    ;;
esac
# t2-only-end

# t2-only: uc24-fde
# uc24-fde's rows: how many lines its blocks above and judge.py's say, so that a check that
# never ran can't pass.
case $G in
uc24-fde)
    eval "$(declare -f ht_always | sed '1s/ht_always/ht_always_listed/')"
    ht_always() {
        local listed; listed=$(ht_always_listed)
        [[ -n $listed ]] || return 0
        printf '%s\n' "$listed"
        cat <<'EOF'
source 3 uc24-fde uc24-fde:
verify 12 uc24-fde cell c:
verify 1 uc24-fde the restored disk booted through the source's NVRAM entry
EOF
    }
    ;;
esac
# t2-only-end
# t2-only: ro-boot
# Kinoite 45's row, kinoite44's in the list above (p3k2 said it), in a block so that only
# holt:kinoite45 keys it.
case $G in
kinoite45)
    eval "$(declare -f ht_always | sed '1s/ht_always/ht_always_listed/')"
    ht_always() {
        local listed; listed=$(ht_always_listed)
        [[ -n $listed ]] || return 0
        printf '%s\n' "$listed"
        cat <<'EOF'
verify 1 kinoite45 ostree: the restored rollback boot
EOF
    }
    ;;
esac
# t2-only-end
: > "$R/report.txt"
say "HoltTest1 $G, run $RUN, $(date -u +%FT%TZ), phases: ${PHASES[*]}"
ht_manifest "$RESCUER_IMG" "$BIN/bcachefs" "$BIN"/*.deb "$S/bko-holt"
# t2-only: rescue
# (The driver, its helpers and the launchers this copy puts on the image, by their sha256: the
# manifest's own list has the harness, not them.  And the bko-rescue the run will drive.)
[[ -z $RESCUE ]] || for f in "${RESCUE_INPUTS[@]}" "${HT_RESCUE_BIN:-$IMG_PIN/bko-rescue}"; do
    [[ ! -f $f ]] || echo "sha256 $(sha256sum "$f" | cut -d' ' -f1) $f"
done >>"$R/logs/manifest.txt"
# (phases.tsv's rows before this run's phases: a rerun of some phases in R has the others'.)
rows0=0; [[ -z $RESCUE ]] || rows0=$(awk 'NR > 1' "$R/logs/phases.tsv" 2>/dev/null | grep -c .)
# t2-only-end
# Each phase needs the one before it: stop at the first that fails.
for p in "${PHASES[@]}"; do
    ht_phase_start "$p"; "phase_$p"; [[ $VARIANT != bs2 ]] || bs2_phase_after "$p"; ht_phase_end "$p"
    [[ $fails == 0 ]] || { say "stopped after $p"; break; }
done
# t2-only: rescue
# A shell error in a phase (bash's "bad substitution", say) ends the whole loop above, and
# the script goes on from here with no FAIL said: a PASS (as ht1-bsd.sh's rt14u run had it).
# With no FAIL, every phase asked for has its phases.tsv row.
if [[ -n $RESCUE && $fails == 0 ]]; then
    ran=$(($(awk 'NR > 1' "$R/logs/phases.tsv" 2>/dev/null | grep -c .) - rows0))
    ((ran == ${#PHASES[@]})) ||
        harness "the run ended after $ran of its ${#PHASES[@]} phases (${PHASES[*]}), with no FAIL said: a shell error in the ${PHASES[ran]:-next} phase (the run's log)"
fi
# t2-only-end
# t2-only: json
[[ -z $JSON_RUN ]] || json_done
# t2-only-end
ht_summary
# (The pin's why stands: the run stopped there.  harness()'s only when every
# FAIL was one.)
[[ -n $IMG_HARNESS ]] || ((hfails < fails)) || IMG_HARNESS=$HARNESS_WHY
say "RESULT: $([[ $fails == 0 ]] && echo PASS || echo "FAIL ($fails${IMG_HARNESS:+; harness: $IMG_HARNESS})")"
[[ $fails == 0 ]]
