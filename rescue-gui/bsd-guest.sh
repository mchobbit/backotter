#!/bin/sh
# Inside a throwaway FreeBSD guest (bsd-host.sh boots it on a --snapshot
# overlay), as root: bko-rescue's tests and bko-rescue-gui's, headless.
#
#   sh /tmp/bko/rescue-gui/bsd-guest.sh [STEP ...]
#
# /tmp/bko is a repo-shaped tree (rescue/, holt/src/json.rs,
# holt/src/bip39-english.txt, holt/src/load/late.rs and exec.rs,
# testvm/rescue/, rescue-gui/).  STEPs, in this
# order by default:
#   pkgs     pkg install -y Python, PySide6 (the guest is thrown away), and
#            note the versions and the disk they took (pkgs.txt), and
#            fail unless fontconfig has the skin's two fonts
#   build    cargo build of rescue/ (debug), as the test user
#   cargo    cargo test --no-fail-fast (the goldens, the app under the pipe,
#            tests/pipe_binary.rs)
#   abi      rescue/abi/check.sh with the guest's cc
#   pty      testvm/rescue's pty-test.py, demo-test.py and app-test.py
#            (drive.py finds what FreeBSD's ptys do that Linux's don't by
#            trying them, and puts a python3 for the fakes on its runs'
#            PATH: pkg has only python3.12)
#   protocol, dialogs, shots, real
#            rescue-gui/check.sh's steps, with pkg's python3.12 and PySide6,
#            offscreen, the software renderer (dialogs fails without the
#            skin's fonts: test_dialogs.Fonts)
# And for the display tests, only when named (bsd-host.sh's `screen`; they
# want pkgs and build done before them):
#   xpkgs    pkg install -y Xorg, its vesa, scfb and libinput drivers,
#            xsetroot, xrefresh and setxkbmap (for the tests alone: xset, xdotool); and
#            tests/screen-caller.sh on ttyv0, started by getty
#   launcher the unit tests of bko-rescue-gui-x (no X)
#   efidisk  /tmp/bko-efi.img: a small GPT disk with this guest's own
#            loader.efi, which boots this BIOS-installed guest under UEFI
# Each step's verdict goes to /tmp/bko-out/summary.txt (PASS or FAIL NAME),
# its output to /tmp/bko-out/STEP.log, the screenshots to
# /tmp/bko-out/shots and /tmp/bko-out/flow-shots.  A failed step doesn't
# stop the next.  Exit: 1 when a step failed.
#
# Everything but pkgs runs as a non-root user (bkotest, made here), as the
# Linux farm runs the tests as m: bko-rescue's tests don't run as root.
set -u
T=/tmp/bko OUT=/tmp/bko-out PY=python3.12 U=bkotest
PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
export PATH
[ -d $T/rescue ] || { echo "bsd-guest: no $T/rescue" >&2; exit 2; }
mkdir -p $OUT
[ $# -gt 0 ] || set -- pkgs build cargo abi pty protocol dialogs shots real
# The packages: what the port study (gui-ports/report.md) names for
# FreeBSD: py312-pyside6, which pulls Qt 6 and Python 3.12 in; and the
# skin's fonts (Theme.qml: Noto Sans, Noto Sans Mono; ui.md "Fonts"),
# without which every glyph is a box and every test still passes.
PKGS=${BSD_PKGS:-python312 py312-pyside6 noto-basic}
FONTS="Noto Sans|Noto Sans Mono"
XPKGS="xorg-server xf86-video-vesa xf86-video-scfb xf86-input-libinput xsetroot xrefresh setxkbmap xset xdotool"

if ! id $U >/dev/null 2>&1; then
    pw useradd $U -m -s /bin/sh >/dev/null
fi
chown -R $U $T $OUT
# As the test user, in the tree, with the environment the tests want.
as_user() {
    su -m $U -c "env HOME=/home/$U USER=$U LOGNAME=$U PATH=$PATH TMPDIR=/tmp LANG=C.UTF-8 /bin/sh -c '$1'"
}
B=$T/rescue/target/debug/bko-rescue
QT='QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QT_QUICK_CONTROLS_STYLE=Basic'

fail=0
for step in "$@"; do
    log=$OUT/$step.log
    echo "== $step"
    rc=0
    case $step in
        pkgs)
            before=$(df -m / | tail -1 | awk '{print $3}')
            env ASSUME_ALWAYS_YES=yes pkg install -y $PKGS >$log 2>&1 || rc=$?
            {
                uname -a
                echo "disk used on /: $before MiB before, $(df -m / | tail -1 | awk '{print $3}') MiB after"
                grep -E '^Number of packages to be installed|to be downloaded' $log
                for p in python312 py312-pyside6 py312-shiboken6 qt6-base qt6-declarative qt6-tools; do
                    pkg query '%n %v %sh' $p 2>/dev/null
                done
                echo "packages installed: $(pkg query '%n' | wc -l | tr -d ' ')"
                echo "all packages, flat size: $(pkg query '%sb' | awk '{s+=$1} END {printf "%d MiB", s/1048576}')"
                pkg query '%sb %n-%v' | sort -rn | head -25 | awk '{printf "%8.1f MiB  %s\n", $1/1048576, $2}'
                $PY -c 'import PySide6, sys; from PySide6 import QtCore; print("python", sys.version.split()[0]); print("PySide6", PySide6.__version__, "Qt", QtCore.qVersion())'
                fc-list : family | tr ',' '\n' | grep -Ex "$FONTS" | sort -u | sed 's/^/font: /'
            } >$OUT/pkgs.txt 2>&1
            [ "$(grep -c '^font: ' $OUT/pkgs.txt)" -eq 2 ] || { echo "pkgs: fontconfig lacks one of: $FONTS" >>$OUT/pkgs.txt; rc=1; }
            cat $OUT/pkgs.txt >>$log ;;
        build) as_user "cd $T/rescue && cargo --version && rustc --version && cargo build --locked --offline 2>&1" >$log 2>&1 || rc=$? ;;
        cargo) as_user "cd $T/rescue && cargo test --locked --offline --no-fail-fast 2>&1" >$log 2>&1 || rc=$? ;;
        abi) as_user "cd $T/rescue && sh abi/check.sh $B 2>&1" >$log 2>&1 || rc=$? ;;
        pty)
            for t in pty-test demo-test app-test; do
                echo "-- $t"
                as_user "cd $T/rescue && $PY -B ../testvm/rescue/$t.py $B 2>&1" || { rc=$?; echo "-- $t: FAIL ($rc)"; }
            done >$log 2>&1 ;;
        protocol) as_user "cd $T/rescue-gui && env $QT $PY -B -m unittest -v tests.test_protocol 2>&1" >$log 2>&1 || rc=$? ;;
        dialogs) as_user "cd $T/rescue-gui && env $QT $PY -B -m unittest -v tests.test_dialogs 2>&1" >$log 2>&1 || rc=$? ;;
        shots) as_user "cd $T/rescue-gui && env $QT $PY -B tests/shots.py --out $OUT/shots 2>&1" >$log 2>&1 || rc=$? ;;
        real) as_user "cd $T/rescue-gui && env $QT BKO_RESCUE=$B BKO_RESCUE_GUI_SHOTS=$OUT/flow-shots $PY -B -m unittest -v tests.test_real_rescue 2>&1" >$log 2>&1 || rc=$? ;;
        xpkgs)
            {
                env ASSUME_ALWAYS_YES=yes pkg install -y $XPKGS &&
                    pkg query '%n %v %sh' $XPKGS &&
                    # getty runs the caller as root's login program, from
                    # the next time it starts: now, by init's own doing at
                    # the HUP, or once the old one's pid has ended.
                    old=$(ps -o pid= -t ttyv0 | tr -d ' ') &&
                    printf 'bkoscreen:al=root:lo=%s:tc=Pc:\n' $T/rescue-gui/tests/screen-caller.sh >>/etc/gettytab &&
                    sed -i '' 's|^ttyv0.*|ttyv0 "/usr/libexec/getty bkoscreen" xterm on secure|' /etc/ttys &&
                    kill -HUP 1 || rc=1
                sleep 2
                [ -e /tmp/bko-x/drawn ] || kill "$old"
                n=0
                until [ -e /tmp/bko-x/drawn ] || [ $n -ge 20 ]; do sleep 1; n=$((n + 1)); done
                ps -axo pid,tty,args | grep 'ttyv\| v0 '
                [ -e /tmp/bko-x/drawn ] || { echo "no caller on ttyv0"; rc=1; }
            } >"$log" 2>&1 ;;
        launcher) as_user "cd $T/rescue-gui && $PY -B -m unittest -v tests.test_launcher 2>&1" >"$log" 2>&1 || rc=$? ;;
        efidisk)
            {
                e=/tmp/bko-esp
                rm -rf $e $e.img /tmp/bko-efi.img
                mkdir -p $e/EFI/BOOT $e/EFI/freebsd &&
                    cp /boot/loader.efi $e/EFI/BOOT/BOOTX64.EFI &&
                    echo "rootdev=$(kenv vfs.root.mountfrom):" >$e/EFI/freebsd/loader.env &&
                    cat $e/EFI/freebsd/loader.env &&
                    makefs -t msdos -s 64m -o fat_type=16 $e.img $e &&
                    mkimg -s gpt -p efi:=$e.img -o /tmp/bko-efi.img &&
                    ls -l /tmp/bko-efi.img
            } >"$log" 2>&1 || rc=$? ;;
        *) echo "bsd-guest: no step $step" >&2; rc=2 ;;
    esac
    if [ $rc -eq 0 ]; then v=PASS; else v="FAIL ($rc)"; fail=1; fi
    echo "$step: $v" | tee -a $OUT/summary.txt
    tail -5 $log
done
exit $fail
