#!/bin/sh
# Inside a throwaway FreeBSD guest (bsd-host.sh boots it on a --snapshot
# overlay), as root: bko-rescue's tests and bko-rescue-gui's, headless.
#
#   sh /tmp/bko/rescue-gui/bsd-guest.sh [STEP ...]
#
# /tmp/bko is a repo-shaped tree (rescue/, holt/src/json.rs,
# holt/src/bip39-english.txt, testvm/rescue/, rescue-gui/).  STEPs, in this
# order by default:
#   pkgs     pkg install -y Python, PySide6 (the guest is thrown away), and
#            note the versions and the disk they took (pkgs.txt), and
#            fail unless fontconfig has the skin's two fonts
#   build    cargo build of rescue/ (debug), as the test user
#   cargo    cargo test --no-fail-fast (the goldens, the app under the pipe,
#            tests/pipe_binary.rs)
#   abi      rescue/abi/check.sh with the guest's cc
#   protocol, dialogs, shots, real
#            rescue-gui/check.sh's steps, with pkg's python3.12 and PySide6,
#            offscreen, the software renderer
# and, only when named (not in the default: testvm/rescue's pty tools
# don't allow for FreeBSD's ptys yet, which revoke as macOS's do):
#   pty      testvm/rescue's pty-test.py, demo-test.py and app-test.py,
#            after /usr/bin/python3 as a link to pkg's python3.12, for the
#            fakes' `#!/usr/bin/env python3` under those tools' PATH of
#            /usr/bin:/bin only (drive.py's, app-test.py's; test_real_rescue
#            puts its own python3 first on its PATH): a workaround, in this
#            throwaway guest only, until those tools do the same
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
[ $# -gt 0 ] || set -- pkgs build cargo abi protocol dialogs shots real
# The packages: what the port study (gui-ports/report.md) names for
# FreeBSD: py312-pyside6, which pulls Qt 6 and Python 3.12 in; and the
# skin's fonts (Theme.qml: Noto Sans, Noto Sans Mono; ui.md "Fonts"),
# without which every glyph is a box and every test still passes.
PKGS=${BSD_PKGS:-python312 py312-pyside6 noto-basic}
FONTS="Noto Sans|Noto Sans Mono"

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
            [ -e /usr/bin/python3 ] || ln -s /usr/local/bin/$PY /usr/bin/python3
            for t in pty-test demo-test app-test; do
                echo "-- $t"
                as_user "cd $T/rescue && $PY -B ../testvm/rescue/$t.py $B 2>&1" || { rc=$?; echo "-- $t: FAIL ($rc)"; }
            done >$log 2>&1 ;;
        protocol) as_user "cd $T/rescue-gui && env $QT $PY -B -m unittest -v tests.test_protocol 2>&1" >$log 2>&1 || rc=$? ;;
        dialogs) as_user "cd $T/rescue-gui && env $QT $PY -B -m unittest -v tests.test_dialogs 2>&1" >$log 2>&1 || rc=$? ;;
        shots) as_user "cd $T/rescue-gui && env $QT $PY -B tests/shots.py --out $OUT/shots 2>&1" >$log 2>&1 || rc=$? ;;
        real) as_user "cd $T/rescue-gui && env $QT BKO_RESCUE=$B BKO_RESCUE_GUI_SHOTS=$OUT/flow-shots $PY -B -m unittest -v tests.test_real_rescue 2>&1" >$log 2>&1 || rc=$? ;;
        *) echo "bsd-guest: no step $step" >&2; rc=2 ;;
    esac
    if [ $rc -eq 0 ]; then v=PASS; else v="FAIL ($rc)"; fail=1; fi
    echo "$step: $v" | tee -a $OUT/summary.txt
    tail -5 $log
done
exit $fail
