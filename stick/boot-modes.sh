#!/usr/bin/env bash
# The boot tests of one image, its modes side by side (docs/design/img-speed.md §9, D8):
#
#   boot-modes.sh [--width N] [--ram DIR] [--ram-gib G] [--sha256 HEX] [--manifest FILE]
#                 [--no-zoo] [--guest DIR] PLATFORM IMG OUT MODE...
#
# MODE: bios, uefi, uefi-secureboot, cdrom (BIOS, the image as a CD, as a BMC's virtual
# media may attach it), or cdrom-uefi (the same under UEFI); bios-2stick, uefi-2stick and
# uefi-secureboot-2stick (Linux) boot it with a second stick of the same image, which
# Linux finds first (boot-test.py --other-stick IMG: docs/design/ro-boot.md, "Two
# sticks"; a copy of the image in TMPDIR for the second stick, removed after), and
# uefi-2stick-oldmenu the same with the booted stick's EFI partition as on an image from
# before the fix (--no-esp-menu: the system comes up from the other stick, which must
# name no partition, and bko-stick-backup must refuse).  bios-toram, uefi-toram and
# uefi-secureboot-toram (Linux) boot the "run from RAM" entry and pull the stick out after
# the checks (--toram: docs/design/rescue-ram.md), and bios-toram-lowmem, uefi-toram-lowmem
# and uefi-secureboot-toram-lowmem the same entry in a guest too small for the copy, which
# must boot from the stick as before (--low-memory).  bios-toram-repo, uefi-toram-repo and
# uefi-secureboot-toram-repo (Linux) are the toram modes with --repo-disk (rescue-ram.md,
# R5): the copy of the config partition made at boot, then, the stick pulled, a disk holding
# a rustic-bko repository plugged in, bko-holt stick reading the copy, and a restore from
# that disk.  On the Linux image uefi and the *-toram and *-toram-repo modes also attach a
# disk with a swap partition, which must stay off (--swap-disk).  The Linux boot menu's
# modes (docs/design/boot-menu.md): uefi-backup-ram backs a small internal disk up to the
# stick while the system runs from RAM (--backup-ram); uefi-restore-ram-otherdisk backs
# --guest DIR's disks (default BKO_WORK's vms/ubuntu26-uefi) up to a first stick, then boots
# a second from RAM, pulls it, plugs the first in as another disk and restores from it with
# the console's "Restore this PC" (--restore-otherdisk DIR; about 5 GiB in TMPDIR); and
# uefi-boot-env boots a boot.env naming a harmless entry by its old path (an alias since
# Other Options), then one naming bko-restore-ram, which GRUB must ignore (--boot-env), the
# first boot with noise on the serial line during GRUB's countdown, which must go on
# (boot-test.py's boot-env-serial-noise; OVMF kept off COM1 by its variables); bios-boot-env
# the same under BIOS.
# uefi-default-restore-2g and uefi-default-restore-4g boot the top "Restore this PC"
# itself (boot-menu.md, "Automatic low-RAM mode"; --default-restore MIB) in a 2 GiB guest,
# which must skip the RAM copy and run from the stick in low-RAM mode (the console's line,
# the thread cap, zram all of RAM), and in a 4 GiB one, which must still run from RAM; both
# need a --test image (its top items' console is on the serial line).
# The splash's modes (Linux; docs/design/plymouth.md, "Tests"; boot-test.py --screen): the
# entries whose console is the screen, booted with the screen transport (a getty on the
# serial line, no kernel console there), screendumps every second as PNGs in
# OUT/boot-MODE.screens/: uefi-splash boots BackOtter menu (other>bko-rescue) and checks GRUB's
# theme, the splash, Esc during it (its boot messages), plymouth's quit before the console,
# the splash watchdog's lines in the kernel log (it watched, and killed nothing), tty1's font
# and the shutdown splash; uefi-secureboot-splash and bios-splash the same entry under Secure Boot and BIOS (there also simpledrm from GRUB's VBE framebuffer), without Esc;
# uefi-toram-splash the run from RAM twin (other>bko-rescue-toram): the same, the copy's bar
# (/run/backotter-toram-progress up to 100) and the toram checks, the stick pulled; bios-safe
# the safe graphics entry under BIOS: no splash, no quiet, plymouth skipped, VGA text.
# By hand only (plymouth.md's table; boot-test.py directly, its screendumps to look at):
# uefi-safe (boot-test.py IMG uefi --screen safe); uefi-splash-slow (--screen splash, with
# the stick throttled by hand in boot-test.py's QEMU line: throttling.bps-total, kernel to
# console over 2 minutes); uefi-toram-splash-slow (--screen splash --toram, throttled so that
# the copy takes over 240 s: the bar stays, splash-watchdog passes); uefi-splash-emergency (--screen
# splash --emergency: the word emergency, systemd's short one for the spec's systemd.unit=emergency.target, which doesn't
# fit; checked by screendumps alone, since emergency.target leaves the transport's serial getty
# out (PL10): GRUB's theme, the splash, then systemd's prompt on tty1 by 60 s); uefi-splash-panic
# (--test-args layerfs-path=x, a second, bogus one: the panic shell's text screen);
# uefi-splash-lowmem (--screen splash --toram, the guest's -m set by hand to boot-test.py's
# low_memory_mib, 896 MiB for PL10's image, so the copy doesn't fit: 2 GiB holds it; no copy,
# plymouth's "Not enough RAM to copy the stick: running from it; leave it plugged in", the
# console's low-RAM line); uefi-release-top-splash
# (a release image's "Back up this PC" made the default by hand, the transport as above);
# uefi-dryrun-splash (other>bko-rescue-dry-run, likewise); uefi-com2-menu (OVMF's terminal on
# COM2 alone: the release image's menu absent there, and present with bko_menu=text in
# boot.env).  Their words go in the menu's comment line before "export bko_test_args", after
# the transport's: 67 bytes in all (boot-test.py's test_args_patches says when they don't fit).
# Every Linux mode also checks the image's menu (its top items Restore this PC, Back up
# this PC and Other Options..., bko.lowmem=auto on those two only, every path the harness
# boots) and
# GRUB's menu on the serial line (boot-test.py).  For each,
# boot-test.py (beside this script) writes OUT/boot-MODE.log (the serial console),
# OUT/boot-MODE.out (its verdicts) and OUT/boot-MODE.rc (its exit status).  At most N
# modes run at once (default 1: one after another, in the order given).  Each guest has its
# own copy-on-write overlay and firmware variables in TMPDIR and no network port, so the
# modes share the image read-only; each is 2 vCPUs and 4 GiB, as when they ran one by one.
# The caller's reservation holds N of them (4.5 GiB each).
#
# --ram DIR (the reservation's RAM directory): IMG is first copied into DIR, and the modes
# boot the copy, which is removed at the end.  --sha256 HEX: the copy must have that
# SHA-256.  --ram-gib G: the copy is made only when IMG + 0.5 GiB fits in what DIR has
# left of G GiB.  Where no copy is made (no room, a failed copy, another SHA-256), the
# modes boot IMG itself, as before, and OUT/boot-modes.txt says why.  That check is for
# this copy alone: a 2-stick mode's second stick is copied into TMPDIR whether or not it
# is made, and when TMPDIR is DIR, boot-test.py --tmp-gib G makes that copy only when it
# fits in what DIR has left of G GiB then, else fails the mode before its guest starts.
# (img-lanes.sh's G holds a copy for each 2-stick mode that runs at once.)
#
# --manifest FILE: the first MODE named also types PLATFORM/manifest.sh (FILE, JSON).  When
# it wrote none (it failed before or during its checks), the next mode in order that
# completed its checks in the batch is booted once more, alone, with --manifest, into
# OUT/manifest-MODE.log and OUT/manifest-MODE.out: the verdicts stay the batch's.
#
# The zoo (docs/design/ro-boot-other.md, "Regression guard"): every mode boots with
# ro-boot-zoo's seeded disks attached, a 4 GiB GPT disk of six OSes' volumes, several
# dirty, on NVMe (serial BKOZOO) and a 256 MiB BFS disk as a USB stick (BKOUSBZOO).  This
# script runs `testvm/vm-store ensure ro-boot-zoo@VID` once (VID: stick/ro-boot-zoo.pin;
# the testvm/ beside stick/, else BKO_WORK's) and passes its folder to each mode's
# boot-test.py --zoo, which boots the disks behind overlays in TMPDIR and fails the mode,
# with a "ro-boot-zoo: FAIL pN (NAME) ..." line in OUT/boot-MODE.out, when the boot wrote
# to them; else that file says "ro-boot-zoo: ok".  It sees every write QEMU got: boot-test.py
# powers the guest off after its checks and waits up to 60 s for QEMU to end, and kills QEMU
# only when that wait runs out, or at once after a failed boot, a timeout or a stop; a write
# the guest still held in its own cache then is never seen.  When ensure fails, or its folder
# isn't the pin's VID, the modes boot without the zoo and every one fails, with a line in
# OUT/boot-modes.txt and each OUT/boot-MODE.out saying why.  uefi-backup-ram and
# uefi-restore-ram-otherdisk never have the zoo: bko-stick-backup stops at more than one
# installed system, and the zoo's disks would be more (OUT/boot-modes.txt says so).  --no-zoo (by hand only;
# img-one.sh never gives it) attaches nothing.  amd64 only: on an arm64 host (Bigfoot, which
# holds no image store) the zoo isn't attached, and OUT/boot-modes.txt says so.
#
# OUT/boot-modes.txt: the width, what was booted, each mode's start, end and rc.  A stop
# (TERM, INT, HUP) stops the modes' boot-test.py (each powers its QEMU off) and removes the
# copy.  Exit 0 when every mode passed, 1 when one failed, 2 on bad usage.
set -u
HERE=$(dirname "$(realpath "$0")")
usage() { sed -n '2,/^set -u/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
WIDTH=1 RAM="" RAMGIB="" SUM="" MF="" ZOO=1 GUEST=${BKO_WORK:-$HOME/backotter-work}/vms/ubuntu26-uefi
while [[ ${1:-} == --* ]]; do
    if [[ $1 == --no-zoo ]]; then ZOO=""; shift; continue; fi
    [[ $# -ge 2 ]] || usage
    case $1 in
    --width) WIDTH=$2 ;;
    --ram) RAM=$2 ;;
    --ram-gib) RAMGIB=$2 ;;
    --sha256) SUM=$2 ;;
    --manifest) MF=$2 ;;
    --guest) GUEST=$2 ;;
    *) usage ;;
    esac
    shift 2
done
[[ $# -ge 4 ]] || usage
P=$1 IMG=$2 OUT=$3; shift 3
MODES=("$@")
[[ $WIDTH =~ ^[1-9][0-9]*$ ]] || { echo "boot-modes: --width: a whole number from 1, not '$WIDTH'" >&2; exit 2; }
[[ -z $RAMGIB || $RAMGIB =~ ^[0-9]+([.][0-9]+)?$ ]] || { echo "boot-modes: --ram-gib: GiB, not '$RAMGIB'" >&2; exit 2; }
[[ -z $SUM || $SUM =~ ^[0-9a-f]{64}$ ]] || { echo "boot-modes: --sha256: 64 hex, not '$SUM'" >&2; exit 2; }
for m in "${MODES[@]}"; do
    case $m in bios|uefi|uefi-secureboot|cdrom|cdrom-uefi) ;;
    bios-2stick|uefi-2stick|uefi-secureboot-2stick|uefi-2stick-oldmenu|\
    bios-toram|uefi-toram|uefi-secureboot-toram|bios-toram-lowmem|uefi-toram-lowmem|uefi-secureboot-toram-lowmem|\
    bios-toram-repo|uefi-toram-repo|uefi-secureboot-toram-repo|\
    uefi-backup-ram|uefi-restore-ram-otherdisk|uefi-boot-env|bios-boot-env|uefi-default-restore-2g|uefi-default-restore-4g|\
    uefi-splash|uefi-secureboot-splash|bios-splash|uefi-toram-splash|bios-safe)
        [[ $P == linux ]] || { echo "boot-modes: $m is for the Linux image" >&2; exit 2; } ;;
    *) echo "boot-modes: MODE: bios, uefi, uefi-secureboot, cdrom, cdrom-uefi, bios-2stick, uefi-2stick, uefi-secureboot-2stick, uefi-2stick-oldmenu, {bios,uefi,uefi-secureboot}-toram, {bios,uefi,uefi-secureboot}-toram-lowmem, {bios,uefi,uefi-secureboot}-toram-repo, uefi-backup-ram, uefi-restore-ram-otherdisk, {uefi,bios}-boot-env, uefi-default-restore-{2g,4g}, {uefi,uefi-secureboot,bios,uefi-toram}-splash or bios-safe, not '$m'" >&2; exit 2 ;;
    esac
done
[[ -f $IMG ]] || { echo "boot-modes: no $IMG" >&2; exit 2; }
mkdir -p "$OUT" || exit 2
note() { echo "$*" >>"$OUT/boot-modes.txt"; }
: >"$OUT/boot-modes.txt"
pids=() pmodes=() copy=""
stop() {
    trap '' TERM INT HUP
    local p
    for p in ${pids[@]+"${pids[@]}"}; do kill -TERM "$p" 2>/dev/null; done
    wait
    [[ -z $copy ]] || rm -f -- "$copy"
    note "stopped (exit $1)"
    exit "$1"
}
trap 'stop 143' TERM; trap 'stop 130' INT; trap 'stop 129' HUP

# The copy in the RAM disk, when it fits and is IMG's bytes.
SRC=$IMG
if [[ -n $RAM ]]; then
    why=""
    size=$(stat -Lc %s -- "$IMG" 2>/dev/null || stat -Lf %z -- "$IMG" 2>/dev/null)
    mkdir -p -- "$RAM" || why="can't make $RAM"
    if [[ -z $why && -n $RAMGIB ]]; then
        used=$(du -sk -- "$RAM" 2>/dev/null | cut -f1)
        awk -v s="${size:-0}" -v u="${used:-0}" -v g="$RAMGIB" \
            'BEGIN { exit !(s / 1073741824 + 0.5 + u / 1048576 <= g + 1e-9) }' ||
            why="$IMG ($size bytes) + 0.5 GiB is over what $RAM has left of its $RAMGIB GiB"
    fi
    if [[ -z $why ]]; then
        copy=$RAM/boot-modes.$$.${IMG##*/}
        { cp --sparse=always -- "$IMG" "$copy" 2>/dev/null || cp -- "$IMG" "$copy"; } || why="the copy into $RAM failed"
    fi
    if [[ -z $why && -n $SUM ]]; then
        h=$(sha256sum <"$copy" | cut -d' ' -f1)
        [[ $h == "$SUM" ]] || why="the copy's SHA-256 is ${h:0:12}, not ${SUM:0:12}"
    fi
    if [[ -z $why ]]; then
        SRC=$copy
        note "image: a copy in $RAM"
    else
        [[ -z $copy ]] || rm -f -- "$copy"
        copy=""
        note "image: $IMG itself ($why)"
    fi
else
    note "image: $IMG itself"
fi
note "width: $WIDTH, modes: ${MODES[*]}"
# The zoo: its folder (ZDIR) for every mode, or why there is none (ZFAIL: every mode fails).
ZDIR="" ZFAIL=""
if [[ -z $ZOO ]]; then
    note "zoo: none (--no-zoo)"
elif [[ $(uname -m) == aarch64 || $(uname -m) == arm64 ]]; then
    note "zoo: none: an arm64 host (the guard is amd64 only: no image store here)"
else
    pin=$HERE/ro-boot-zoo.pin
    vid=$(awk '$1 == "vid" { print $2 }' "$pin" 2>/dev/null)
    vs=$HERE/../testvm/vm-store
    [[ -x $vs ]] || vs=${BKO_WORK:-$HOME/backotter-work}/testvm/vm-store
    if [[ ! $vid =~ ^i[0-9a-f]{16}$ ]]; then
        ZFAIL="no VID in $pin"
    elif ! out=$("$vs" ensure "ro-boot-zoo@$vid" 2>"$OUT/zoo-ensure.err"); then
        ZFAIL="vm-store ensure ro-boot-zoo@$vid failed: $(tail -n 1 "$OUT/zoo-ensure.err")"
    elif [[ $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1])).get("version"))' \
                  "$out/.vm-store.json" 2>/dev/null) != "$vid" || ! -f $out/zoo.qcow2 || ! -f $out/usbzoo.qcow2 ]]; then
        ZFAIL="$out is not ro-boot-zoo@$vid (the pin) with zoo.qcow2 and usbzoo.qcow2"
    else
        ZDIR=$out
        note "zoo: ro-boot-zoo@$vid, $ZDIR"
    fi
    [[ -z $ZFAIL ]] || note "zoo: FAIL: $ZFAIL; the modes boot without it, and every one fails"
fi
# nozoo MODE: true for the modes that boot without the zoo (bko-stick-backup's run).
nozoo() { [[ $1 == uefi-backup-ram || $1 == uefi-restore-ram-otherdisk ]]; }
for m in "${MODES[@]}"; do
    ! nozoo "$m" || note "zoo: not for $m (bko-stick-backup stops at more than one installed system)"
done
# The 2-stick modes' second sticks go to TMPDIR (boot-test.py): when that is DIR, they are
# held to G too.
TG=()
[[ -n $RAM && -n $RAMGIB && $RAM -ef ${TMPDIR:-/tmp} ]] && TG=(--tmp-gib "$RAMGIB")

# boot MODE LOG OUTFILE [--manifest FILE]: boot-test.py in the background (its PID in $!).
boot() {
    local m=$1 log=$2 out=$3 media=usb mm=$1; shift 3
    case $m in
    cdrom) media=cdrom mm=bios ;;
    cdrom-uefi) media=cdrom mm=uefi ;;
    *-2stick) mm=${m%-2stick}; set -- --other-stick "$SRC" ${TG[@]+"${TG[@]}"} "$@" ;;
    *-2stick-oldmenu) mm=${m%-2stick-oldmenu}; set -- --other-stick "$SRC" --no-esp-menu ${TG[@]+"${TG[@]}"} "$@" ;;
    *-toram) mm=${m%-toram}; set -- --toram "$@" ;;
    *-toram-lowmem) mm=${m%-toram-lowmem}; set -- --low-memory "$@" ;;
    *-toram-repo) mm=${m%-toram-repo}; set -- --toram --repo-disk "$@" ;;
    uefi-backup-ram) mm=uefi; set -- --backup-ram "$@" ;;
    uefi-restore-ram-otherdisk) mm=uefi; set -- --restore-otherdisk "$GUEST" "$@" ;;
    uefi-boot-env) mm=uefi; set -- --boot-env "$@" ;;
    bios-boot-env) mm=bios; set -- --boot-env "$@" ;;
    uefi-default-restore-2g) mm=uefi; set -- --default-restore 2048 "$@" ;;
    uefi-default-restore-4g) mm=uefi; set -- --default-restore 4096 "$@" ;;
    uefi-splash) mm=uefi; set -- --screen splash --esc "$@" ;;
    uefi-secureboot-splash) mm=uefi-secureboot; set -- --screen splash "$@" ;;
    bios-splash) mm=bios; set -- --screen splash "$@" ;;
    uefi-toram-splash) mm=uefi; set -- --screen splash --toram "$@" ;;
    bios-safe) mm=bios; set -- --screen safe "$@" ;;
    esac
    [[ $P != linux || ! $m =~ ^(uefi|.*-toram|.*-toram-repo)$ ]] || set -- --swap-disk "$@"
    [[ -z $ZDIR ]] || nozoo "$m" || set -- --zoo "$ZDIR" "$@"
    python3 -B "$HERE/boot-test.py" "$SRC" "$mm" --platform "$P" --media "$media" --log "$log" "$@" >"$out" 2>&1 &
}
# reap: each finished mode's rc, into OUT/boot-MODE.rc.  Echoes how many still run.
reap() {
    local i n=0 rc
    running=0
    [[ ${#pids[@]} -gt 0 ]] || return 0
    for i in "${!pids[@]}"; do
        [[ -n ${pids[i]} ]] || continue
        if kill -0 "${pids[i]}" 2>/dev/null; then n=$((n + 1)); continue; fi
        wait "${pids[i]}"; rc=$?
        echo "$rc" >"$OUT/boot-${pmodes[i]}.rc"
        note "${pmodes[i]}: ended $(date -u +%H:%M:%S) rc=$rc"
        pids[i]=""
    done
    running=$n
}
running=0 first=1
for m in "${MODES[@]}"; do
    while reap; [[ $running -ge $WIDTH ]]; do sleep 0.5; done
    mf=()
    [[ -n $MF && $first == 1 ]] && mf=(--manifest "$MF")
    first=0
    boot "$m" "$OUT/boot-$m.log" "$OUT/boot-$m.out" ${mf[@]+"${mf[@]}"}
    pids+=($!) pmodes+=("$m")
    note "$m: started $(date -u +%H:%M:%S)"
done
while reap; [[ $running -gt 0 ]]; do sleep 0.5; done

# The manifest, when the first mode typed none: the next mode that completed its checks, alone.
if [[ -n $MF && ! -s $MF ]]; then
    for m in "${MODES[@]:1}"; do
        grep -q 'reached login in' "$OUT/boot-$m.out" 2>/dev/null || continue
        note "manifest: none from ${MODES[0]}; $m booted once more, alone, with --manifest"
        boot "$m" "$OUT/manifest-$m.log" "$OUT/manifest-$m.out" --manifest "$MF"
        pids=($!) pmodes=("manifest-$m")
        while reap; [[ $running -gt 0 ]]; do sleep 0.5; done
        rm -f "$OUT/boot-manifest-$m.rc"
        break
    done
fi
[[ -z $copy ]] || rm -f -- "$copy"
if [[ -n $ZFAIL ]]; then
    for m in "${MODES[@]}"; do
        ! nozoo "$m" || continue
        echo "ro-boot-zoo: FAIL: not attached: $ZFAIL" >>"$OUT/boot-$m.out"
        [[ $(cat "$OUT/boot-$m.rc" 2>/dev/null) != 0 ]] || echo 1 >"$OUT/boot-$m.rc"
    done
fi
fails=0
for m in "${MODES[@]}"; do
    [[ $(cat "$OUT/boot-$m.rc" 2>/dev/null) == 0 ]] || fails=$((fails + 1))
done
note "failed: $fails of ${#MODES[@]}"
[[ $fails -eq 0 ]]
