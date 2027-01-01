#!/usr/bin/env bash
# backotter-get-check.sh RUN GUEST|host RELEASES: the script backotter-get
# proved with real programs (docs/design/distribution.md, "Built (DI4)").
# RELEASES: testvm/make-test-release.sh's folder, with two versions or more.
# testvm/release-server.py serves its last site, on this host's 127.0.0.1 only; nothing
# asks kotter.dev or GitHub.  They must have an image for this host's
# architecture; make-test-release.sh makes none for arm64 (since DI6), so
# there this check is refused.
#
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 2 2 \
#       testvm/backotter-get-check.sh RUN host RELEASES
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 6 3 \
#       testvm/backotter-get-check.sh RUN debian13 RELEASES
# (6 3 for a full guest; 2 5 for one of the others with 4 GiB of memory.)
#
# host: the real bko-backup, verify-release, apt-get and dpkg, and rpm where
# this host has it, in a small root of its own: copies of this host's
# programs in TMPDIR, in a user and mount namespace.  Its uid 0 is this
# user, and it can't write this host's files.  systemctl and dnf are
# stand-ins there; that root and a user are apart is for the guests.
#
# GUEST, in BKO_WORK/vms, booted on a throwaway copy with a blank 12 GiB
# disk, is of one of three kinds (the case below):
#   full        the whole life: try, install, setup and a backup, image,
#               upgrade during a backup and after it, an older version, both
#               switches, cut and killed installs, try, remove
#   refused     `install` refuses it by name and writes nothing; try works
#               on the two named so
#   recognised  the question that `install` asks, answered no: it writes nothing
# Everything there is typed by a user `tester`, who may use sudo or doas.
# Where neither is there, or no curl or tar, the copy's own package manager
# installs them first, and the report says so (and that Debian's mirror was
# named to apt, where it had none); so also cronie where setup
# finds no cron daemon that it can use (Alpine, Void).  Where `install` is
# only refused nothing is installed: wget does, and on Ubuntu Core, which has
# neither, the site's script comes as a file.  A disk passphrase is typed on
# the guest's keyboard.  run0 isn't tried anywhere, nor a Qubes:
# that guest has no network and no ssh.
#
# Prints a line per check and at the end "RESULT: PASS" or "RESULT: FAIL";
# logs in BKO_WORK/get-check/RUN.  Exit 0, 1 on a FAIL, 2 on bad usage.
set -uo pipefail
die() { echo "backotter-get-check: $*" >&2; exit 2; }
[[ $# -eq 3 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $2 =~ ^[a-z0-9-]+$ ]] || die "usage: backotter-get-check.sh RUN GUEST|host RELEASES"
RUN=$1 GUEST=$2 REL=$(realpath -m -- "$3")
WORK=${BKO_WORK:-$HOME/backotter-work}
HERE=$(cd "$(dirname "$0")" && pwd)
case $(uname -m) in x86_64) ARCH=amd64 ;; aarch64) ARCH=arm64 ;; *) die "this host is $(uname -m)" ;; esac
[[ -f $REL/site/release/latest.json && -f $REL/stranger/latest.json.minisig ]] || die "$REL isn't make-test-release.sh's folder"
mapfile -t VS < <(cd "$REL" && printf '%s\n' [0-9]*/sh | sed 's|/sh$||' | sort -V)
[[ ${#VS[@]} -ge 2 ]] || die "$REL has one version: this needs two"
V1=${VS[0]} V2=${VS[-1]}
IMG=backotter-live-linux-$V2-$ARCH.img
[[ -f $REL/site/release/$V2/$IMG ]] || die "$REL has no rescue image for $ARCH, which this check needs"
# KIND: what an install puts there.
# (The two arm64 guests on Bigfoot: CLAUDE.md doesn't allow them with this driver.  The user did, for DI4's
# proof only (2026-12-29): ask again.)
CLASS=full KIND=tar
case $ARCH:$GUEST in
    *:host) CLASS=host ;;
    amd64:debian13 | amd64:ubuntu26-uefi | amd64:devuan6 | arm64:debian13-arm64) KIND=deb ;;
    amd64:fedora44 | amd64:rocky10 | amd64:leap16 | arm64:fedora44-arm64) KIND=rpm ;;
    amd64:microos | amd64:arch | amd64:slackware15 | amd64:alpine325 | amd64:void-musl) ;;
    amd64:kinoite44 | amd64:nixos2605) CLASS=refused KIND=try ;;
    amd64:vanilla3 | amd64:steamos3 | amd64:kdelinux | amd64:gnomeos51 | amd64:truenas25 | amd64:proxmox9 | amd64:deepin25 | amd64:uc24 | amd64:guix15) CLASS=refused ;;
    amd64:tumbleweed | amd64:openmamba | amd64:mageia10 | amd64:pclinuxos) CLASS=recognised KIND=rpm ;;
    amd64:solus49 | amd64:gentoo | amd64:artix-dinit | amd64:chimera) CLASS=recognised ;;
    *) die "no proof on $GUEST on $ARCH (the guests are in this script)" ;;
esac
[[ $CLASS == host || -d $WORK/vms/$GUEST ]] || die "no guest $GUEST in $WORK/vms"
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /bkoscratch/tmp)
LOGS=$WORK/get-check/$RUN
[[ ! -e $LOGS ]] || die "$LOGS is there: another RUN"
mkdir -p "$LOGS" || die "can't make $LOGS"
T_=$(mktemp -d "$TMPDIR/get-check.$RUN.XXXXXX") || die "no scratch in $TMPDIR"
export TMPDIR=$T_
vm_halt() { :; }   # (vm-lib.sh's comes with a guest)
SERVERS=()
trap 'vm_halt >/dev/null 2>&1; [[ ${#SERVERS[@]} == 0 ]] || kill "${SERVERS[@]}" 2>/dev/null; rm -rf "${T_:?}"' EXIT
trap 'exit 130' INT TERM HUP
fails=0
say() { echo "$*" | tee -a "$LOGS/report.txt"; }
ok() { say "ok    $*"; }
bad() { say "FAIL  $*"; fails=$((fails + 1)); }
end() { if [[ $fails == 0 ]]; then say "RESULT: PASS"; exit 0; else say "RESULT: FAIL ($fails; logs in $LOGS)"; exit 1; fi; }
# serve NAME DIR [OPTION...]: DIR served; its address in PORT, its log in LOGS/NAME-server.log.
serve() {
    local n=$1; shift
    : >"$T_/$n.port"
    python3 -I "$HERE/release-server.py" "$@" --log "$LOGS/$n-server.log" >"$T_/$n.port" 2>"$LOGS/$n-server.err" &
    SERVERS+=($!)
    for _ in {1..100}; do PORT=$(grep -oE '[0-9]+' "$T_/$n.port" | head -n 1); [[ -z $PORT ]] || return 0; sleep 0.1; done
    die "the server doesn't start: $(tail -n 1 "$LOGS/$n-server.err")"
}
# result NAME WHAT STATUS: a step's line in the report; ends the run when it failed.
result() {
    if [[ $3 == 0 ]]; then ok "$2$(sed -n 's/^SAY / /p' "$LOGS/$1.log" | tr '\n' ' ')"
    else bad "$2: exit $3: $(tail -n 4 "$LOGS/$1.log" | tr '\n' ' ' | cut -c1-600)"; end; fi
}

# What every step starts with (sh; in the guest, or in host's small root).  V1, V2, ARCH, KIND and BASE are set.
# (Updates by the package manager itself are testvm/release-check.sh's.)
cat >"$T_/lib.sh" <<'EOL'
L=/usr/local/lib/backotter P=/usr/libexec/backotter I=/var/cache/backotter/images S=/var/tmp/get-check
SVC=/etc/systemd/system/bko-backup.service CRON=/etc/cron.d/bko-backup
WHOLE="bko-backup bko-holt rustic-bko SHA256SUMS"
KEY=/usr/share/backotter/backotter-packages.asc
# The source files, by which the system's updates find BackOtter.
SOURCES="/etc/apt/sources.list.d/backotter.sources /etc/yum.repos.d/backotter.repo /etc/zypp/repos.d/backotter.repo"
fail() { echo "$*"; exit 1; }
absent() { for f; do [ ! -e "$f" ] && [ ! -L "$f" ] || fail "$f is there"; done; }
said() { grep -qF -- "$1" "$S/said" || fail "it didn't say: $1"; }
# get EXIT COMMAND...: COMMAND must end with EXIT; its words in $S/said.
get() {
    want=$1 rc=0; shift
    echo "+ $*"
    hash -r     # (a switch moves backotter-get to another folder)
    "$@" >"$S/said" 2>&1 </dev/null || rc=$?
    cat "$S/said"
    [ $rc = "$want" ] || fail "exit $rc, want $want: $*"
}
# only KIND V: that copy is there, whole, linked and of version V, and no other.
only() {
    case $1 in tar) f=$L o=$P b=/usr/local/bin s=/usr/local/sbin ob=/usr/bin os=/usr/sbin ;; *) f=$P o=$L b=/usr/bin s=/usr/sbin ob=/usr/local/bin os=/usr/local/sbin ;; esac
    for n in $WHOLE backotter-get; do [ -f "$f/$n" ] || fail "no $f/$n"; done
    (cd "$f" && sha256sum -c SHA256SUMS >/dev/null) || fail "$f isn't whole"
    [ "$("$s/bko-backup" --version)" = "bko-backup $2" ] || fail "$s/bko-backup is $("$s/bko-backup" --version), want $2"
    [ "$(readlink -f "$s/bko-backup") $(readlink -f "$b/backotter-get")" = "$f/bko-backup $f/backotter-get" ] || fail "the links don't lead to $f"
    absent "$o" "$ob/backotter-get" "$os/bko-backup" "${L%/*}/.backotter.new" "${L%/*}/.backotter.old" "$I/.work"
    [ "$(find "$f" ! -user 0 | wc -l)" = 0 ] || fail "not all of $f is root's"
    if [ "$1" = tar ]; then absent "$KEY" $SOURCES
    else
        [ -f "$KEY" ] || fail "no $KEY"
        [ "$(grep -lF "${BASE%/release}/" $SOURCES 2>/dev/null | wc -l)" = 1 ] || fail "no source file names ${BASE%/release}"
    fi
}
# rpm_left: what a cut rpm was writing (NAME;NUMBER), in each folder where the package has a file.
rpm_left() { find "$P" /usr/bin /usr/sbin /usr/share/licenses/backotter /usr/share/backotter -maxdepth 1 -name '*;*' 2>/dev/null; }
none() {
    absent "$L" "$P" /usr/bin/backotter-get /usr/local/bin/backotter-get /usr/sbin/bko-backup /usr/local/sbin/bko-backup "${L%/*}/.backotter.new" \
        /usr/share/licenses/backotter /usr/share/backotter $SOURCES $(rpm_left)
}
# state: every file of the two copies and the images, with its time, and the programs' sums.
state() { find "$L" "$P" "$I" /usr/local/sbin /usr/local/bin "$SVC" "$CRON" "$KEY" $SOURCES ! -path "$I" ! -path "$I/.*" -exec ls -ldn {} + 2>/dev/null; find "$L" "$P" -type f -exec sha256sum {} + 2>/dev/null; }
same() { state >"$S/after"; diff "$S/before" "$S/after" || fail "something was changed"; }
# starts FOLDER: the service, or the cron file, names FOLDER's program.
starts() { cat $SVC $CRON 2>/dev/null | grep -F "$1/bko-backup run" || fail "the daily backups don't start $1/bko-backup"; }
# below PID: it and every process under it.
below() {
    grep -H '^PPid:' /proc/[0-9]*/status 2>/dev/null | awk -v p="$1" '{ split($1, a, "/"); up[a[3]] = $2 }
        END { for (q in up) { x = q; while ((x in up) && x != p) x = up[x]; if (x == p) printf "%s ", q } }'
}
# pid_of TEXT [TEXT]: the first process whose command line has TEXT, and the other after it.
pid_of() { for q in /proc/[0-9]*; do case "$(tr '\0' ' ' 2>/dev/null <"$q/cmdline")" in *"$1"*"${2-}"*) echo "${q#/proc/}"; return 0 ;; esac; done; return 1; }
# killed KIND OPTION: tester's `install OPTION` of V1: root's shell and all under it killed once a file of
# the install shows; then the site's script installs V2.  Again when the install had ended before the kill.
killed() {
    kind=$1 how=$2 tries=0 cut=0
    while [ $cut = 0 ]; do
        tries=$((tries + 1)); [ $tries -le 5 ] || fail "$kind: five times it had ended before the kill: not proved"
        was=$(ls -A "$P" "${L%/*}" 2>/dev/null)
        tester "backotter-get install $how --version $V1 --yes" >"$S/said" 2>&1 </dev/null &
        j=$!
        until p=$(pid_of "/bin/sh -s -- " " install "); do kill -0 $j 2>/dev/null || break; done
        while [ "$(ls -A "$P" "${L%/*}" 2>/dev/null)" = "$was" ] && kill -0 $j 2>/dev/null; do :; done
        # shellcheck disable=SC2046 # process ids
        [ -z "$p" ] || kill -KILL $(below "$p") 2>/dev/null || :
        wait $j || cut=$?
        cat "$S/said"; sleep 1
        w=''
        for f in "$L" "$P"; do
            [ ! -d "$f" ] || { (cd "$f" && sha256sum -c SHA256SUMS) >/dev/null 2>&1 && w="$w $f whole" || w="$w $f damaged"; }
        done
        for f in "${L%/*}"/.backotter.* $(rpm_left); do [ ! -e "$f" ] && [ ! -L "$f" ] || w="$w $f"; done
        [ $cut = 0 ] || said "Root's step ended early"
        [ $cut = 0 ] || echo "SAY ($kind, exit $cut, left:${w:- nothing})"
        mended=0; site "$V2" install "$how" --yes >"$S/said" 2>&1 </dev/null || mended=$?
        cat "$S/said"
        if [ $mended != 0 ]; then
            # (dpkg wants its own repair first; the script says: do what its words say, then run this again.)
            said "dpkg --configure -a"; said "Then run this again."
            echo "SAY (dpkg --configure -a was needed)"; dpkg --configure -a
            get 0 site "$V2" install "$how" --yes
        fi
        # (rpm writes NAME;NUMBER first, and never clears a killed rpm's: the script does, when it had work.)
        [ -z "$(rpm_left)" ] || grep -q "is up to date" "$S/said" || fail "stayed: $(rpm_left)"
        only "$kind" "$V2"
        [ "$kind" = tar ] && f=$L || f=$P
        starts "$f"
    done
}
image() { for f in "backotter-live-linux-$1-$ARCH.img" latest.json latest.json.minisig; do [ -f "$I/$1/$f" ] || fail "no $I/$1/$f"; done; }
EOL

# --- host -------------------------------------------------------------------
if [[ $CLASS == host ]]; then
    # put PROGRAM...: a copy of each, with its libraries, in $W.
    put() {
        local p f
        for p; do
            f=$(PATH=$PATH:/usr/sbin:/sbin type -P "$p") || die "no $p on this host"
            for f in "$f" $(ldd "$f" 2>/dev/null | grep -o '/[^ ]*'); do
                [[ -e $W$f ]] || { mkdir -p "$W$(dirname "$f")" && cp -L "$f" "$W$f"; } || die "can't copy $f"
            done
        done
    }
    # world KIND: $W, a small root with dash as sh, and KIND's package manager with an empty database.
    world() {
        W=$T_/$1
        mkdir -p "$W"/{proc,dev,root,run/systemd/system,tmp,etc/systemd/system/timers.target.wants} "$W"/usr/{bin,sbin,lib,lib64} "$W"/var/{tmp/get-check,lib,log,cache}
        chmod 700 "$W/root"
        for d in bin sbin lib lib64; do ln -s "usr/$d" "$W/$d"; done
        ln -s /proc/self/fd "$W/dev/fd"
        for d in null zero full random urandom; do : >"$W/dev/$d"; done
        echo 'root:x:0:0:root:/root:/bin/sh' >"$W/etc/passwd"; echo 'root:x:0:' >"$W/etc/group"
        put dash cat chmod chown cp cut date dd df diff dirname basename du env find flock grep head id ln ls mkdir mktemp mount mv ps \
            readlink realpath rm rmdir sed sha256sum sleep sort stat sync tail tar touch tr true umount uname wc xz curl wget awk
        mv "$W/usr/bin/dash" "$W/usr/bin/sh"
        case $1 in
            deb)
                put dpkg dpkg-deb dpkg-query dpkg-split dpkg-trigger apt-get ldconfig start-stop-daemon
                for f in /usr/lib/apt/methods/*; do put "$f"; done
                mkdir "$W/usr/share"; cp -r /usr/share/dpkg "$W/usr/share/"
                mkdir -p "$W"/etc/{apt/apt.conf.d,apt/preferences.d,apt/sources.list.d,dpkg/dpkg.cfg.d} "$W"/var/lib/dpkg/{info,updates,triggers} "$W"/var/lib/apt/lists/partial "$W"/var/cache/apt/archives/partial "$W"/var/log/apt
                printf 'Package: dpkg\nStatus: install ok installed\nArchitecture: %s\nVersion: 1.22\nMaintainer: test <test@invalid>\nDescription: test\n\n' $ARCH >"$W/var/lib/dpkg/status"
                printf 'ID=debian\nVERSION_ID="13"\nPRETTY_NAME="Debian, a test"\n' >"$W/etc/os-release" ;;
            rpm)
                put rpm rpmdb rpmkeys rpm2cpio cpio
                cp -r /usr/lib/rpm "$W/usr/lib/"
                mkdir -p "$W/var/lib/rpm" "$W/etc/yum.repos.d" "$T_/rpmbuild"
                # (`rpm -q rpm` must know a package, and the shell must be some package's.)
                printf 'Name: rpm\nVersion: 1\nRelease: 1\nSummary: test\nLicense: test\nBuildArch: noarch\nProvides: /bin/sh\n%%description\ntest\n%%files\n' >"$T_/rpm.spec"
                rpmbuild --quiet --define "_topdir $T_/rpmbuild" -bb "$T_/rpm.spec" >"$LOGS/rpmbuild.log" 2>&1 || die "no test rpm"
                cp "$T_/rpmbuild/RPMS/noarch/rpm-1-1.noarch.rpm" "$W/root/rpm.rpm"
                printf 'ID=fedora\nVERSION_ID=44\nPRETTY_NAME="Fedora, a test"\n' >"$W/etc/os-release"
                cat >"$W/usr/bin/dnf" <<'EOD'
#!/bin/sh
# A stand-in: the dnf calls that backotter-get makes, by rpm.
echo "dnf $*" >>/var/tmp/get-check/calls
[ "$1" = -y ] || exit 64; shift
while case $1 in --disablerepo=* | --enablerepo=*) ;; *) false ;; esac; do shift; done
case $1:${2-} in
    makecache:) exit 0 ;;
    remove:backotter) exec rpm -e backotter ;;
    install:/*) exec rpm -U "$2" ;;
    reinstall:/*) exec rpm -U --replacepkgs --replacefiles "$2" ;;
    downgrade:/*) exec rpm -U --oldpackage "$2" ;;
esac
exit 64
EOD
                chmod 755 "$W/usr/bin/dnf" ;;
        esac
        cat >"$W/usr/bin/systemctl" <<'EOD'
#!/bin/sh
# A stand-in: it notes its calls; the timer is on where its file is.
echo "systemctl $*" >>/var/tmp/get-check/calls
case "$*" in *is-enabled*) [ -e /etc/systemd/system/bko-backup.timer ] && echo enabled || { echo disabled; exit 1; } ;; esac
EOD
        chmod 755 "$W/usr/bin/systemctl"
        for v in "$V1" "$V2"; do cp "$REL/site/release/$v/sh" "$W/root/site-$v.sh"; done
        cp "$T_/lib.sh" "$W/root/lib.sh"
        cat >>"$W/root/lib.sh" <<'EOL'
tester() { sh -c "$*"; }     # (one user there)
site() { v=$1; shift; sh "/root/site-$v.sh" "$@"; }
EOL
    }
    # step NAME WHAT <SCRIPT: SCRIPT in $W, as its root.
    step() {
        local rc=0 n=$KIND-$1
        cat >"$W/root/step.sh"
        # shellcheck disable=SC2016  # (the namespace's sh expands it)
        timeout 600 env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root TERM=dumb V1="$V1" V2="$V2" ARCH=$ARCH KIND="$KIND" BASE="$BASE" BACKOTTER_BASE="$BASE" \
            unshare -rmpf --mount-proc sh -c '
                # (A mount of its own: bko-backup makes / private.)
                mount --bind "$1" "$1" && mount -t proc proc "$1/proc" || exit 99
                for d in null zero full random urandom; do mount --bind "/dev/$d" "$1/dev/$d" || exit 99; done
                exec chroot "$1" /bin/sh -c ". /root/lib.sh; . /root/step.sh"' sh "$W" >"$LOGS/$n.log" 2>&1 </dev/null || rc=$?
        result "$n" "$KIND: $2" "$rc"
    }
    # Three sites that lie: a manifest changed after it was signed, one that a stranger signed, an older one as the latest.
    declare -A AT
    for x in changed stranger older; do
        mkdir -p "$T_/$x/release"; ln -s "$REL"/site/release/[0-9]* "$T_/$x/release/"
        case $x in
            changed) sed 's/"number": [0-9]*/"number": 99/' "$REL/site/release/latest.json" >"$T_/$x/release/latest.json"; cp "$REL/site/release/latest.json.minisig" "$T_/$x/release/"
                ! cmp -s "$REL/site/release/latest.json" "$T_/$x/release/latest.json" || die "latest.json wasn't changed" ;;
            stranger) cp "$REL"/stranger/latest.json* "$T_/$x/release/" ;;
            older) cp "$REL/site/release/$V1"/latest.json* "$T_/$x/release/" ;;
        esac
        serve $x "$T_/$x"; AT[$x]=http://127.0.0.1:$PORT/release
    done
    serve good "$REL/site"
    GOOD=http://127.0.0.1:$PORT/release
    say "backotter-get check $RUN: $V1 and $V2 on $(uname -n), $(date -u +%FT%TZ)"
    KINDS="deb"
    if command -v rpm >/dev/null && command -v rpmbuild >/dev/null; then KINDS+=" rpm"; else say "note  no rpm and rpmbuild here: the .rpm isn't tried"; fi
    for KIND in $KINDS; do
        world "$KIND"; BASE=$GOOD
        [[ $KIND == deb ]] || step ready "a database with one package" <<'EOS'
rpm --initdb && rpm -i /root/rpm.rpm && rpm -q rpm
EOS
        step tarball-refused "a first install of the plain programs on a Linux that bko-holt doesn't know: refused, nothing left" <<'EOS'
cp /etc/os-release $S/os-release; sed 's/^VERSION_ID=.*/VERSION_ID=1/' $S/os-release >/etc/os-release
get 3 site $V1 install --tarball --yes
said "supports only"; none; absent $I/.work
cp $S/os-release /etc/os-release
EOS
        step tarball "the plain programs: a first install of $V1, an upgrade, someone's file beside them, an open /usr/local/bin, removed" <<'EOS'
get 0 site $V1 install --tarball --yes
only tar $V1; said "BackOtter $V1 is installed. Nothing is backed up yet."
mkdir $L/hooks; echo mine >$L/hooks/dump-db.sh; state >$S/before
for w in install remove; do get 3 backotter-get $w --yes; said "hooks"; said "Move them away"; same; done
mkdir /root/b; curl -fsS $BACKOTTER_BASE/$V2/backotter-backup-$V2-linux-$ARCH.tar | tar -C /root/b -xf -
get 3 /root/b/*/linux-$ARCH/bko-backup install; said "hooks"; same
rm -r $L/hooks
get 0 backotter-get install --yes; only tar $V2
get 0 backotter-get remove --yes; none
chmod 775 /usr/local/bin
get 0 site $V2 install --tarball --yes; said "/usr/local/bin/backotter-get isn't made"; absent /usr/local/bin/backotter-get
get 0 $L/backotter-get install --yes; said "is up to date"
chmod 755 /usr/local/bin
get 0 $L/backotter-get install --yes; only tar $V2
get 0 backotter-get remove --yes; none
rm /var/lib/backotter/release-seen     # (the next step is a first install too)
EOS
        step install "a first install of $V1, by the list in the script" <<'EOS'
get 0 sh /root/site-$V1.sh install --yes
only pkg $V1; said "BackOtter $V1 is installed. Nothing is backed up yet."
get 0 backotter-get install --version $V1 --yes
said "BackOtter $V1 of "; said "is up to date."; only pkg $V1
# (What setup would write, for the steps below.)
printf '[Service]\nExecStart=/usr/bin/env %s/bko-backup run\n' $P >$SVC; echo '[Timer]' >${SVC%service}timer
EOS
        step broken "a damaged package: the shipped script can't help; the site's installs it again" <<'EOS'
echo x >>$P/bko-backup; rm /usr/libexec/backotter/rustic-bko; state >$S/before
get 3 sh $P/backotter-get install --yes
said "Use the script from the site"; same
get 0 sh /root/site-$V1.sh install --yes
only pkg $V1; starts $P
EOS
        for x in changed stranger; do
            BASE=${AT[$x]}
            step $x "the latest release's manifest: $x; refused, nothing changed" <<'EOS'
state >$S/before
get 1 backotter-get install --yes
said "isn't signed with BackOtter's release keys"; same
EOS
        done
        BASE=$GOOD
        step upgrade "an upgrade to $V2, and then nothing to do" <<'EOS'
get 0 backotter-get install --yes
only pkg $V2; starts $P; said "Your settings and daily backups go on."
get 0 backotter-get install --yes
said "BackOtter $V2 of "; said "is up to date."
EOS
        BASE=${AT[older]}
        step older "an older manifest as the latest: refused, nothing changed" <<'EOS'
state >$S/before
get 3 backotter-get install --yes
said "Nothing was changed."; same
EOS
        BASE=$GOOD
        step version "$V1 on purpose, and $V2 again" <<'EOS'
get 0 backotter-get install --version $V1 --yes
only pkg $V1; starts $P
get 0 backotter-get install --yes
only pkg $V2
EOS
        step switch "to the plain programs, $V1 of them, and back to the package: the service follows" <<'EOS'
get 0 backotter-get install --tarball --yes
only tar $V2; starts $L
get 0 backotter-get install --version $V1 --yes
only tar $V1; starts $L
get 0 backotter-get install --package --yes
only pkg $V2; starts $P
EOS
        step half "the plain programs without their link and with a leftover: finished" <<'EOS'
get 0 backotter-get install --tarball --yes
rm /usr/local/sbin/bko-backup; mkdir ${L%/*}/.backotter.new; cp $L/bko-holt ${L%/*}/.backotter.new/
get 0 $L/backotter-get install --yes
said "finishing the install of BackOtter $V2"; only tar $V2
get 0 backotter-get install --package --yes
only pkg $V2
EOS
        step killed "root's part killed in the middle of its work: run again, whole" <<'EOS'
killed tar --tarball
killed $KIND --package
EOS
        step image "the image: got, kept, and with another the oldest goes" <<'EOS'
mkdir -p -m 700 $I/0.0.1; touch -d 2001-01-01 $I/0.0.1
get 0 backotter-get image --yes
image $V2; said "$I/$V2/"
get 0 backotter-get image --yes
said "is here already, and checked"; [ -d $I/0.0.1 ] || fail "the one before was removed"
get 0 backotter-get image --version $V1 --yes
image $V1; image $V2; absent $I/0.0.1 $I/.work
echo x >>$I/$V2/latest.json
get 0 backotter-get image --yes
image $V2; image $V1
$P/bko-backup verify-release --older $I/$V2/latest.json $I/$V2/backotter-live-linux-$V2-$ARCH.img
EOS
        step remove "removed: the images and settings stay; again: nothing to remove; an old script then installs nothing" <<'EOS'
mkdir -p -m 700 /var/lib/backotter; echo '{}' >/var/lib/backotter/config.json
get 0 backotter-get remove --yes
none; absent $SVC ${SVC%service}timer
image $V1; image $V2; [ -s /var/lib/backotter/config.json ] || fail "the settings are gone"
get 0 sh /root/site-$V2.sh remove --yes
said "BackOtter isn't installed here."
get 3 sh /root/site-$V1.sh install --yes
said "computer has already seen release"; none
EOS
        rm -rf "${W:?}"
    done
    end
fi

# --- a guest ----------------------------------------------------------------
# shellcheck source=vm-lib.sh
. "$HERE/vm-lib.sh"
for VPORT in 2682 2683 2684 2685 2686 2687 2688 2689 ""; do
    [[ -n $VPORT ]] || die "no free port of 2682-2689"
    # (The lock, held to the end: a run beside this one may not listen on its port yet.)
    exec 9>>"/run/lock/get-check.$VPORT" || die "no lock in /run/lock"
    ! flock -n 9 || [[ -n $(ss -Hltn "sport = :$VPORT" 2>/dev/null) ]] || break
done
# (The image is cut once: check 4.)
serve good "$REL/site" --cut "$IMG:20000000:1"
BASE=http://10.0.2.2:$PORT/release      # this host, as the guest sees it
step() {  # NAME WHAT [SECONDS] <SCRIPT
    local rc=0
    T=${3:-1800} vm_ssh "cat >/root/get-step.sh && V1=$V1 V2=$V2 ARCH=$ARCH KIND=$KIND BASE=$BASE sh -c \". /root/get-lib.sh; . /root/get-step.sh\" </dev/null" >"$LOGS/$1.log" 2>&1 || rc=$?
    result "$1" "$2" "$rc"
}
# typed NAME WHAT EXITS COMMAND ANSWER...: tester's COMMAND at a terminal, each ANSWER typed
# WAIT (5) seconds after the one before it; its exit is one of EXITS (a pattern).
# (A login has /usr/local/bin in its PATH; openSUSE's sshd gives a mere command none.)
typed() {
    local n=$1 what=$2 want=$3 cmd=$4 rc a; shift 4
    { for a; do sleep "${WAIT:-5}"; printf '%b' "$a"; done; sleep 5; } |
        timeout 900 ssh -tt -o LogLevel=ERROR -i "$VM_KEY" -p "$VM_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
            tester@127.0.0.1 "PATH=\$PATH:/usr/local/bin BACKOTTER_BASE=$BASE; export PATH BACKOTTER_BASE; $cmd" >"$LOGS/$n.log" 2>&1
    rc=${PIPESTATUS[1]} RC=$rc      # (ssh's own: a key typed after its end gives the pipe a 141)
    printf '\nSAY (exit %s)\n' "$rc" >>"$LOGS/$n.log"
    if [[ $rc =~ ^($want)$ ]]; then rc=0; else echo "exit $rc, want $want" >>"$LOGS/$n.log"; rc=1; fi
    result "$n" "$what" "$rc"
}
logged() { grep -qF -- "$2" "$LOGS/$1.log" || { bad "$1: it didn't say: $2"; end; }; }
say "backotter-get check $RUN: $V1 and $V2 on $GUEST ($CLASS, $KIND), $(uname -n), $(date -u +%FT%TZ)"
qemu-img create -q -f qcow2 "$T_/target.qcow2" 12G || die "no target disk"
# A guest that asks for its disk passphrase on its screen (deepin, openmamba): typed on its keyboard, as
# holttest1d/ht1.sh does.  openmamba's GRUB asks first, on the serial console; the keyboard's turn is
# once that has opened the disk.
TYPED=() PASS=$WORK/vms/$GUEST/luks-passphrase
if [[ -f $PASS ]]; then
    echo "-monitor unix:$T_/monitor,server,nowait" >"$T_/monitor.opt"
    TYPED=(--qemu-options "$T_/monitor.opt") AFTER=(25 55 85 115 145 175 205 235 265 295)
    [[ $GUEST != openmamba ]] || { AFTER=(20 40 60 90 120 150); export VM_CONSOLE_KEY=$PASS; }
    (
        [[ $GUEST != openmamba ]] || for _ in {1..300}; do ! grep -aq 'Slot [0-9]* opened' "$LOGS/serial.log" 2>/dev/null || break; sleep 1; done
        exec python3 "$HERE/omarchy/type-luks-passphrase.py" "$T_/monitor" "$PASS" "${AFTER[@]}"
    ) >"$LOGS/passphrase.log" 2>&1 &
    SERVERS+=($!)
fi
vm_boot "$GUEST" "$VPORT" "$LOGS" --snapshot --disk "$T_/target.qcow2" "${TYPED[@]}" 2>"$LOGS/boot.err" || { bad "$GUEST boots: $(tail -n 2 "$LOGS/boot.err" | tr '\n' ' ')"; end; }
if [[ ${#TYPED[@]} == 0 ]]; then ok "$GUEST boots"
else
    # (No key goes into the running system.)
    kill "${SERVERS[-1]}" 2>/dev/null; unset 'SERVERS[-1]'
    ok "$GUEST boots, its disk passphrase typed"
fi
cat >>"$T_/lib.sh" <<'EOL'
case $KIND in tar) F=$L ;; *) F=$P ;; esac
systemd() { [ -d /run/systemd/system ]; }
# tester COMMAND: as tester types it, in a login shell with no terminal.
tester() { su - "$(cat "$S/user")" -c "BACKOTTER_BASE=$BASE; export BACKOTTER_BASE; $*"; }
# site V WORD...: the site's script of V, through a pipe.
site() {
    v=$1; shift
    if command -v curl >/dev/null; then g="curl -fsSL $BASE/$v/sh"
    elif command -v wget >/dev/null; then g="wget -qO- $BASE/$v/sh"
    else g="cat $S/site.sh"; fi     # (V2's; only where `install` is refused)
    tester "$g | sh -s -- $*"
}
# starts FOLDER: as above, and systemd's timer is on.
starts() {
    cat $SVC $CRON 2>/dev/null | grep -F "$1/bko-backup run" || fail "the daily backups don't start $1/bko-backup"
    ! systemd || [ "$(systemctl is-enabled bko-backup.timer) $(systemctl is-active bko-backup.timer)" = "enabled active" ] || fail "the timer isn't on"
}
# tool NAME: put into this throwaway copy by its own package manager, where it is missing.
tool() {
    ! command -v "$1" >/dev/null || return 0
    # (debian13-arm64 came from its DVD alone, and has no address to install from.)
    if command -v apt-get >/dev/null && ! grep -rqs -e '^deb ' -e '^URIs:' /etc/apt/sources.list /etc/apt/sources.list.d; then
        . /etc/os-release; [ "$ID" = debian ] || fail "apt has no sources here"
        echo "deb http://deb.debian.org/debian $VERSION_CODENAME main" >/etc/apt/sources.list.d/get-check.list
        echo "SAY (apt had no sources: Debian's mirror was added for this test)"
    fi
    if command -v apt-get; then apt-get -q update && DEBIAN_FRONTEND=noninteractive apt-get -qy install "$1"
    elif command -v dnf; then dnf -qy install "$1"
    elif command -v zypper; then zypper -nq install "$1"
    elif command -v pacman; then pacman -Sy --noconfirm "$1"
    elif command -v apk; then apk add "$1"
    elif command -v xbps-install; then xbps-install -Syu xbps; xbps-install -Sy "$1"
    elif command -v emerge; then emerge -qg "app-admin/$1"     # (only sudo is missing on Gentoo)
    fi >/dev/null
    command -v "$1" >/dev/null || fail "no $1 here, and it can't be installed"
    echo "SAY ($1 was installed for this test)"
}
# cron: cronie, by the same package manager, and started, instead of busybox's crond.
cron() {
    if command -v apk; then apk add cronie; rc-service crond stop; rc-service cronie start
    elif command -v xbps-install; then xbps-install -Sy cronie; ln -s /etc/sv/cronie /var/service/; fi >/dev/null 2>&1
    i=0; until pid_of crond >/dev/null; do i=$((i + 1)); [ $i -lt 100 ] || fail "no cron daemon"; sleep 0.2; done
    echo "SAY (refused without a cron daemon; cronie was installed for this test)"
}
# backup FOLDER: a whole backup, by the service where systemd runs.
backup() {
    if systemd; then
        # (The unit takes a 4, "the system is busy", as a success: here it is none.)
        systemctl start bko-backup.service && [ "$(systemctl show -p ExecMainStatus --value bko-backup.service)" = 0 ] ||
            { journalctl -u bko-backup.service -o cat | tail -n 5; fail "the service's backup failed"; }
    else "$1/bko-backup" run || fail "the backup failed"; fi
}
# hold FOLDER: a backup begun, and stopped by a signal once rustic-bko copies; let_go: let go, and its end awaited.
hold() {
    head -c 402653184 /dev/urandom >/root/ballast; sync
    if systemd; then systemctl start --no-block bko-backup.service; else "$1/bko-backup" run >"$S/run" 2>&1 & fi
    i=0
    until q=$(pid_of " --password-file /var/lib/backotter/password") && tr '\0' ' ' <"/proc/$q/cmdline" | grep -q ' backup '; do
        i=$((i + 1)); [ $i -lt 3000 ] || fail "no backup seen"; sleep 0.1
    done
    kill -STOP "$q"; echo "$q" >"$S/held"
}
let_go() {
    kill -CONT "$(cat "$S/held")"
    i=0; while pid_of "$1/bko-backup run" >/dev/null; do i=$((i + 1)); [ $i -lt 9000 ] || fail "it doesn't end"; sleep 0.2; done
}
# (Left out too: what the guests' own programs write meanwhile, in places that tester can't write in.  deepin's
# file manager keeps an index in its user's home, and root's weekly xfs_scrub_all, due at a boot, its stamp; on
# SteamOS the desktop runs as deck; openmamba's packagekitd fills its icon cache after a boot, and
# cupsd writes its subscriptions.  And this driver's own files: SteamOS's /var/tmp is in /home.)
places() {
    find /usr /etc /opt /root /home/ /var/lib /var/cache -xdev 2>/dev/null | grep -v -e /var/lib/systemd -e /root/get- -e /var/lib/sudo \
        -e '^/home/bko/.local/share/deepin/dde-file-manager/' -e '^/var/lib/xfsprogs/xfs_scrub_all_media.stamp$' \
        -e '^/home/deck/' -e '^/var/cache/swcatalog/' -e '^/etc/cups/subscriptions.conf' \
        -e '^/home/.steamos/offload/var/tmp/get-check/' | sort
}
# unwritten: places gives the same as in $S/before.  (comm: Solus has no diff.)
unwritten() {
    places >$S/after; comm -3 $S/before $S/after >$S/new
    [ ! -s $S/new ] || { head -n 40 $S/new; fail "it wrote something"; }
    none
}
settings() { find /var/lib/backotter -type f -exec sha256sum {} + 2>/dev/null | sort; }
EOL
# (Where `install` is only refused, nobody has to become root.)
[[ $CLASS == refused && $KIND != try ]] && ROOTED=no || ROOTED=yes
# (These two's os-release names only the Debian that they are built on.)
case $GUEST in proxmox9) NAMED=Proxmox ;; truenas25) NAMED=TrueNAS ;; *) NAMED= ;; esac
echo "ROOTED=$ROOTED FULL=$([[ $CLASS == full ]] && echo yes) GUEST=$GUEST NAMED=$NAMED" >>"$T_/lib.sh"
vm_ssh 'mkdir -p -m 755 /var/tmp/get-check' && vm_put "$REL/site/release/$V2/sh" /var/tmp/get-check/site.sh 644 && vm_put "$T_/lib.sh" /root/get-lib.sh 644 || { bad "the first files into the guest"; end; }
step tester "a user tester$([[ $ROOTED == no ]] || echo ", who may become root")" <<'EOS'
# (TrueNAS writes /etc/passwd again from its own list while it starts.)
[ "$NAMED" != TrueNAS ] || timeout 600 systemctl is-system-running --wait
# (openmamba's desktop runs as a tester of its own, and goes on writing in his home.)
if [ $GUEST = openmamba ]; then
    systemctl stop display-manager || fail "tester's desktop doesn't stop"
    loginctl terminate-user tester 2>/dev/null
    echo "SAY (tester's desktop was stopped for this test)"
fi
if id tester >/dev/null 2>&1 || useradd -m -s /bin/sh tester 2>/dev/null || adduser -D -s /bin/sh tester; then
    echo tester >$S/user
elif [ $ROOTED = no ]; then
    echo root >$S/user; echo "SAY (no user can be added: as root)"
else fail "no user tester"; fi
if [ $ROOTED = no ]; then
    command -v curl >/dev/null || { command -v wget >/dev/null && echo "SAY (no curl here: by wget)"; } ||
        echo "SAY (no curl and no wget here: the site's script came as a file)"
    exit 0
fi
h=$(sed -n 's/^tester:.*:\([^:]*\):[^:]*$/\1/p' /etc/passwd)
echo "tester:tester-in-a-throwaway-guest" | chpasswd
mkdir -p "$h/.ssh"; cat /root/.ssh/authorized_keys /etc/ssh/authorized_keys.d/root 2>/dev/null >"$h/.ssh/authorized_keys"
chown -R tester "$h/.ssh"; chmod 700 "$h/.ssh"; chmod 600 "$h/.ssh/authorized_keys"
tool curl
command -v sudo >/dev/null || command -v doas >/dev/null || { command -v apk >/dev/null && tool doas || tool sudo; }
if command -v sudo >/dev/null; then
    w=sudo; mkdir -p -m 750 /etc/sudoers.d
    echo 'tester ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/tester; chmod 440 /etc/sudoers.d/tester
    # (NixOS's own file, a link to its store, doesn't read that folder.)
    grep -q '^[@#]includedir.*/etc/sudoers.d' /etc/sudoers || {
        { cat /etc/sudoers; echo '@includedir /etc/sudoers.d'; } >/etc/sudoers.new
        chmod 440 /etc/sudoers.new; mv /etc/sudoers.new /etc/sudoers
    }
else w=doas; echo 'permit nopass tester' >>/etc/doas.conf; fi
[ "$(tester "$w id -u")" = 0 ] || fail "tester doesn't become root"
echo "$w" >$S/by; echo "SAY by $w"
# (try unpacks with it; a small Rocky Linux has none.)
command -v tar >/dev/null || { get 1 site $V2 try --yes; said "This needs tar"; none; absent /var/cache/backotter; tool tar; }
# (apt's daily jobs start soon after a boot, and a backup rightly waits for them.)
if [ $FULL = yes ] && systemd && command -v apt-get >/dev/null; then
    systemctl stop apt-daily.timer apt-daily-upgrade.timer; i=0
    while systemctl show -p ActiveState --value apt-daily.service apt-daily-upgrade.service | grep -q -e '^activ' -e '^deactiv'; do
        i=$((i + 1)); [ $i -lt 1500 ] || fail "apt's daily job doesn't end"; sleep 1
    done
    echo "SAY (apt's daily jobs were stopped for this test)"
fi
EOS

if [[ $CLASS == recognised ]]; then
    # (On Chimera a login starts the user's own services, and these make files in ~, not at once.)
    typed login "tester logs in once" 0 "sleep 15"
    step places "the files before the question are listed" <<'EOS'
places >$S/before
EOS
    typed recognised "install asks its question; answered no" 0 "curl -fsSL $BASE/$V2/sh | sh -s -- install" 'n\n'
    case $KIND in rpm) w="a .rpm package" ;; *) w="the plain programs" ;; esac
    logged recognised "$w"; logged recognised "Nothing was changed."
    step unchanged "and after it: nothing was written" <<'EOS'
unwritten
EOS
    end
fi
if [[ $CLASS == refused ]]; then
    step refused "11. install refuses it by name, and writes nothing" <<'EOS'
tester true     # (a first login makes ~/.cache on Vanilla OS and GNOME OS)
places >$S/before
get 3 site $V2 install --yes
n=${NAMED:-$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d "\"'").}
said "BackOtter can't back up this system yet: $n"; said "Nothing was installed."
unwritten
echo "SAY ($n)"
EOS
fi
# try_step NAME WHEN: bko-holt knows each of these systems, so its layout must come.
try_step() {
    step "$1" "9. try $2: the layout, and nothing left" <<'EOS'
get 0 tester "curl -fsSL $BASE/$V2/sh | sh -s -- try --yes"
grep -q '"disks"' $S/said || fail "no layout"
absent $I/.work
EOS
    WAIT=20 typed "$1-shell" "9. try $2 at a terminal: a shell, left by exit" 0 "curl -fsSL $BASE/$V2/sh | sh -s -- try" 'y\n' 'y\n' 'exit\n'
    logged "$1-shell" "You are root in this shell."
    step "$1-left" "9. nothing of it left" <<'EOS'
absent $I/.work
EOS
}
[[ $CLASS != refused ]] || { [[ $KIND != try ]] || try_step try "without an install"; end; }

step words "1. curl | sh with no word and no terminal: the usage; wget the same" <<'EOS'
get 2 site $V1; said "backotter-get install"
! command -v wget >/dev/null || { get 2 tester "wget -qO- $BASE/$V1/sh | sh"; said "backotter-get install"; }
none
EOS
typed menu "1. at a terminal: the menu, left by q" 0 "curl -fsSL $BASE/$V1/sh | sh" 'q\n'
logged menu "BackOtter: not installed."
try_step try-first "before an install"
step install "2. $V1 installed; by its name, as tester: nothing to do" <<'EOS'
get 0 site $V1 install --yes
only $KIND $V1
! command -v restorecon >/dev/null || [ -z "$(restorecon -nRv $F 2>&1)" ] || fail "restorecon has something to say"
get 0 tester "backotter-get install --version $V1 --yes"; said "BackOtter $V1 of "; said "is up to date."
EOS
step setup "3. set up on a blank disk, and a backup" 3600 <<'EOS'
d=
for n in /sys/block/*; do
    n=${n##*/}; [ "$(cat /sys/block/$n/size)" = 25165824 ] || continue
    [ -z "$(ls -d /sys/block/$n/$n* 2>/dev/null)" ] && [ -z "$(blkid "/dev/$n" 2>/dev/null)" ] && d=/dev/$n
done
[ -n "$d" ] || fail "no blank 12 GiB disk"
u=$(cat /proc/sys/kernel/random/uuid)
mkfs.ext4 -q -F -L bkotarget -U "$u" "$d" || fail "no ext4 on it"; sleep 2
# (Alpine's mdev names a file system in /dev/disk only when its drive comes: as if it was plugged in now.)
[ -e "/dev/disk/by-uuid/$u" ] || { echo add >"/sys/class/block/${d##*/}/uevent"; sleep 2; }
[ -e "/dev/disk/by-uuid/$u" ] || fail "no /dev/disk/by-uuid/$u"
umask 077; head -c 24 /dev/urandom | base64 >/root/pw
printf '{"format": "bko-backup-answers", "schema": 1, "target": {"kind": "local", "uuid": "%s"}, "password_file": "/root/pw", "keyboard": {"layout": "us"}, "recovery_key": false}\n' \
    "$u" >/root/answers.json
umask 022
if ! $F/bko-backup setup --answers /root/answers.json >$S/said 2>&1; then
    # (Alpine and Void come with no cron daemon that reads /etc/cron.d: refused. Do what the words say, then again.)
    cat $S/said; systemd || ! grep -q "no cron daemon that reads /etc/cron.d" $S/said && fail "setup failed"
    cron; get 0 $F/bko-backup setup --answers /root/answers.json
fi
starts $F; cp /var/lib/backotter/install-id $S/id; backup $F
EOS
step cron "3. where systemd isn't: the cron daemon itself starts a backup, and it ends well" <<'EOS'
! systemd || { echo "SAY (systemd is here)"; exit 0; }
cp $CRON $S/cron; touch $S/mark
t=$(($(date +%s) + 120)); m=$(date -d @$t +%M) h=$(date -d @$t +%H); m=${m#0} h=${h#0}
sed -i "s/^[0-9][0-9]* [0-9][0-9]* \* /$m $h * /" $CRON
grep "^$m $h \* \* \* .*$F/bko-backup run" $CRON || fail "the cron line's time can't be set"
# (Slackware's crond is dcron, which reads a changed file only once an hour.)
[ ! -x /etc/rc.d/rc.crond ] || /etc/rc.d/rc.crond restart
i=0
until r=$(find /var/log/backotter -name result.json -newer $S/mark | grep .); do
    i=$((i + 1)); [ $i -lt 900 ] || fail "no backup came"; sleep 1
done
while pid_of "$F/bko-backup run" >/dev/null; do sleep 1; done
grep -qE '"exit": *0([^0-9]|$)' $r || fail "it didn't end well: $r"
mv $S/cron $CRON; echo "SAY (after $i s)"
EOS
step image "4. the image, cut and taken up again; kept; its copy can be read" <<'EOS'
get 1 tester "backotter-get image --yes"
get 0 tester "backotter-get image --yes"
image $V2
get 0 tester "backotter-get image --yes"; said "is here already, and checked"
f=$I/$V2/backotter-live-linux-$V2-$ARCH.img
get 0 tester "$(cat $S/by) cp $f . && cat ${f##*/} >/dev/null && rm ${f##*/}"
EOS
grep -F "$IMG" "$LOGS/good-server.log" | grep -q 'bytes=[1-9]' || { bad "4. the server saw no request for the rest of $IMG"; end; }
step image-out "4. the next backup holds the images' folder, and not what is in it" 3600 <<'EOS'
backup $F
m=$S/target     # (MicroOS's / is read-only)
mkdir -p $m; mount -o ro,noload LABEL=bkotarget $m || fail "the backup drive isn't mounted"; : >/root/empty.toml
RUSTIC_PASSWORD_FILE=/root/pw $F/rustic-bko -P /root/empty.toml -r $m/backotter/machines/$(cat $S/id)/repo --no-progress --no-cache ls latest >$S/ls || fail "no ls"
umount $m
sed 's|^/||' $S/ls | grep '^var/cache/backotter/' >$S/cache; cat $S/cache
grep -qx 'var/cache/backotter/images' $S/cache || fail "no folder"; ! grep '/images/' $S/cache || fail "an image is in the backup"
EOS
step busy "5, 10. install and remove during a backup: refused, nothing changed" 3600 <<'EOS'
hold $F; state >$S/before
get 4 tester "backotter-get install --yes"; said "Nothing was changed"
get 4 tester "backotter-get remove --yes"
same; let_go $F
EOS
step upgrade "5, 6. $V2 and a backup; $V1 on purpose; $V2 again" 3600 <<'EOS'
get 0 tester "backotter-get install --yes"
only $KIND $V2; starts $F; backup $F
get 0 tester "backotter-get install --version $V1 --yes"
only $KIND $V1; starts $F
get 0 tester "backotter-get install --yes"
only $KIND $V2
EOS
if [[ $KIND != tar ]]; then
    step switch "7. to the plain programs and back: the timer follows; the same settings and repository" 3600 <<'EOS'
settings >$S/settings
for w in "--tarball tar $L $P" "--package $KIND $P $L"; do
    set -- $w
    get 0 tester "backotter-get install $1 --yes"
    only $2 $V2; starts $3; ! cat $SVC $CRON 2>/dev/null | grep -F "$4/" || fail "the other copy is started too"
    settings | cmp - $S/settings || fail "the settings changed"
    backup $3
    # (A backup counts up in its own state.)
    settings >$S/settings
done
EOS
fi
step killed "8. root's part killed in the middle of its work; run again: whole" 3600 <<'EOS'
killed tar --tarball
[ $KIND = tar ] || killed $KIND --package
EOS
# (An install that had ended before the Ctrl-C proves nothing: again, sooner.)
# (The trap keeps the shell around it, which gets the Ctrl-C too: dash would die of it, and ssh say 255.)
for WAIT in 3 2 1 0.5; do
    typed interrupt "8. Ctrl-C after $WAIT s" '130|0' "trap : INT; backotter-get install --version $V1 --yes" '\003'
    step after-interrupt "8. run again: whole" <<'EOS'
get 0 tester "backotter-get install --yes"
only $KIND $V2; starts $F
EOS
    [[ $RC != 130 ]] || ! grep -q "As root: installing BackOtter" "$LOGS/interrupt.log" || { RC=met; break; }
done
unset WAIT
[[ $RC == met ]] || { bad "8. no Ctrl-C came while it worked: not proved"; end; }
if [[ $GUEST == ubuntu26-uefi ]]; then
    step password "sudo asks for a password from now on" <<'EOS'
echo 'tester ALL=(ALL) ALL' >/etc/sudoers.d/tester; ! tester "sudo -n true" 2>/dev/null || fail "it doesn't ask"
EOS
    typed typed-password "an install with the password typed" 0 "backotter-get install --version $V1 --yes" 'tester-in-a-throwaway-guest\n'
    step no-password "that one is there, whole" <<'EOS'
echo 'tester ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/tester; only $KIND $V1
EOS
fi
try_step try "with BackOtter installed"
step remove "10. removed; what must stay stays; installed again: it says that the backups are off" <<'EOS'
settings >$S/settings
get 0 tester "backotter-get remove --yes"
none; absent $SVC $CRON ${SVC%service}timer ${SVC%/*}/timers.target.wants/bko-backup.timer; image $V2
! systemd || [ "$(systemctl is-active bko-backup.timer)" != active ] || fail "the timer still runs"
settings | cmp - $S/settings || fail "the settings changed"
get 0 site $V2 install --yes
only $KIND $V2; said "daily backups are OFF"
EOS
step selinux "SELinux: no denial names BackOtter" <<'EOS'
command -v getenforce >/dev/null || { echo "SAY (none here)"; exit 0; }
{ cat /var/log/audit/audit.log 2>/dev/null; journalctl -b --no-pager -o cat 2>/dev/null; } >$S/audit
! grep -aE 'avc: +denied' $S/audit | grep -aE 'bko|backotter' || fail "denied"
echo "SAY ($(getenforce))"
EOS
end
