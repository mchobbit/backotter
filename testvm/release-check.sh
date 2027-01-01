#!/usr/bin/env bash
# release-check.sh RUN GUEST OUT [CASE...]: BackOtter's updates by the system's own package manager, proved in a
# guest with a staged site (docs/design/distribution.md, "Built (DI6)").
# OUT: testvm/make-test-release.sh's folder.  Cases k, l and m, and m's thief, need one made with --new-key:
#
#   testvm/make-test-release.sh --new-key 0.9.3 OUT 0.9.1 0.9.2 0.9.3 0.9.4
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 3 3 \
#       testvm/release-check.sh RUN debian13 OUT a b b2
#
# (--reserve 12 4 for a run with b3, which upgrades the whole guest.  cmp-run.sh starts it in
# ~/backotter-work: a copy elsewhere, and its OUT, need their full paths.)  CASEs: the names that `WHAT` below
# lists; b, e and k stand for all that begin with b-, e- and k- too; none: all of GUEST's.  Each case starts from
# a guest without BackOtter, so several runs with other CASEs may go on at once, each in a guest of its own.
# The report has one line for each case; a case that fails doesn't end the run.
#
# testvm/release-server.py serves a folder on this host's 127.0.0.1 only.  Its link `live` is the site: it is
# turned from one OUT/V to the next, as an upload would change the real one.  Nothing asks kotter.dev.
#
# GUEST, in BKO_WORK/vms, is a throwaway copy, and its own sources stay on: it needs the internet.  Only an
# unattended update has them off, as it would upgrade the whole system; b3 does that, with all on.  What a
# case needs and the guest lacks is installed by its package manager, and the report says so.
#
# Every case also looks in the server's log: an update that never asked our site proves nothing.
#
# Exit 0 all passed; 1 not; 2 bad usage, or something is missing.  Logs: BKO_WORK/release-check/RUN.
# shellcheck disable=SC2016,SC2034,SC2317,SC2329 # cases are called by name; "$" for the guest
set -uo pipefail
die() { echo "release-check: $*" >&2; exit 2; }
[[ $# -ge 3 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $2 =~ ^[a-z0-9-]+$ ]] || die "usage: release-check.sh RUN GUEST OUT [CASE...]"
RUN=$1 GUEST=$2 OUT=$(realpath -m -- "$3"); shift 3
WORK=${BKO_WORK:-$HOME/backotter-work}
HERE=$(cd "$(dirname "$0")" && pwd)
[[ $(uname -m) == x86_64 ]] || die "this host is $(uname -m), not x86_64"

declare -A WHAT=(
    [a]="a first install by the site's script: the package, its key and the source file; the system's update is clean"
    [a2]="the same where rpm takes signed packages only (_pkgverify_level all)"
    [b]="a new version on the site: the system's update lists it and installs it; the timer stays; backotter-get is content"
    [b-dnf4]="the same by dnf4" [b-pkcon]="the same by PackageKit"
    [b2]="the same, unattended"
    [b3]="an upgrade of the whole system brings it"
    [c]="after an update, backotter-get gets the new version's image, by the signature"
    [d]="back to an older version, by the manager and by --version: the next update ends it, but not once updates are off"
    [e-package]="a lying site: one byte of the package changed"
    [e-list]="a lying site: the signed list changed"
    [e-sums]="a lying site: the list of packages, which the signed one names, changed"
    [e-stranger]="a lying site: signed by a stranger"
    [e-unsigned]="a lying site: no signature"
    [e2]="an older site, rightly signed: an upgrade and backotter-get change nothing; dup and distro-sync go back"
    [f]="the source file deleted: asked, and added again; edited: it stays"
    [g]="to the plain programs and back: the source file goes and comes"
    [h]="removed by the script, and by the manager alone: nothing of ours stays, and the updates are clean"
    [i]="the lines for the site, by hand: installed, and upgraded"
    [k-upgrade]="a change of GPG keys in two releases, by the upgrade"
    [k-unattended]="a change of GPG keys in two releases, unattended"
    [l]="a computer that missed the first of the two: refused, until backotter-get install"
    [m]="a thief with the old key: refused in every way, and the system's own updates go on"
    [n]="SELinux: no denial names BackOtter"
)
E="e-package e-list e-sums e-stranger e-unsigned" K="k-upgrade k-unattended"
# MANAGER: what this driver expects there.  (debian13 has no SELinux: n would prove nothing.)
case $GUEST in
    debian13) MANAGER=apt ALL="a b b2 c d $E e2 f g h i $K l m b3" ;;
    debian12 | ubuntu26-uefi) MANAGER=apt ALL="a b b2 c d $E e2 h $K" ;;
    mint22) MANAGER=apt ALL="a b h" ;;
    fedora44) MANAGER=dnf5 ALL="a a2 b b-pkcon b2 c d $E e2 f g h i $K l m n b3" ;;
    ultramarine45) MANAGER=dnf5 ALL="a a2 b b-dnf4 b-pkcon b2 c d $E e2 f g h i $K l m n" ;;
    rocky10) MANAGER=dnf4 ALL="a a2 b b2 c d $E e2 f g h i $K l m n b3" ;;
    leap16) MANAGER=zypper ALL="a a2 b b2 c d $E e2 f g h i $K l m n b3" ;;
    tumbleweed) MANAGER=zypper ALL="a a2 b b2 c d $E e2 h $K l m" ;;
    *) die "no proof on $GUEST (the guests are in this script)" ;;
esac
CASES=()
for c in "${@:-all}"; do
    found=
    for a in $ALL; do [[ $c != all && $a != "$c" && $a != "$c"-* ]] || { CASES+=("$a"); found=yes; }; done
    [[ -n $found ]] || die "no case $c on $GUEST: $ALL"
done

for p in gpg python3 ssh ss; do command -v $p >/dev/null || die "no $p on this host ($(uname -n))"; done
[[ -d $WORK/vms/$GUEST ]] || die "no guest $GUEST in $WORK/vms"
[[ -d $OUT/site/deb && -f $OUT/stranger/InRelease ]] || die "$OUT isn't make-test-release.sh's folder"
mapfile -t VS < <(cd "$OUT" && printf '%s\n' [0-9]*/sh | sed 's|/sh$||' | sort -V)
[[ ${#VS[@]} -ge 2 ]] || die "$OUT has one version: this needs two"
V1=${VS[0]} V2=${VS[1]} LAST=${VS[-1]} BEFORE=${VS[-2]}
# keys V: the fingerprints of that release's GPG key file.
keys() { gpg --batch --no-options --no-default-keyring --show-keys --with-colons "$OUT/$1/key/backotter-packages.asc" 2>/dev/null | awk -F: '$1 == "pub" { p = 1 } $1 == "fpr" && p { print tolower($10); p = 0 }' | xargs; }
OLD=$(keys "$V1") NEW=$(keys "$LAST")
[[ $OLD =~ ^[0-9a-f]{40,64}$ ]] || die "$OUT/$V1 has no one GPG key"
if [[ " ${CASES[*]}" == *" k-"* || " ${CASES[*]} " == *" l "* || " ${CASES[*]} " == *" m "* ]]; then
    [[ ${#VS[@]} == 4 && -d $OUT/thief && $NEW != "$OLD" && "$(keys "$V2") $(keys "$BEFORE")" == "$OLD $NEW $OLD" ]] ||
        die "k, l and m need four versions, made with --new-key for the third: $OUT isn't that"
fi
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /bkoscratch/tmp)
LOGS=$WORK/release-check/$RUN
[[ ! -e $LOGS ]] || die "$LOGS is there: another RUN"
mkdir -p "$LOGS" || die "can't make $LOGS"
T_=$(mktemp -d "$TMPDIR/release-check.$RUN.XXXXXX") || die "no scratch in $TMPDIR"
export TMPDIR=$T_
vm_halt() { :; }   # (vm-lib.sh's comes below)
SERVER=
trap 'vm_halt >/dev/null 2>&1; [[ -z $SERVER ]] || kill "$SERVER" 2>/dev/null; rm -rf "${T_:?}"' EXIT
trap 'exit 130' INT TERM HUP
fails=0
say() { echo "$*" | tee -a "$LOGS/report.txt"; }
ok() { say "ok    $*"; }
bad() { say "FAIL  $*"; fails=$((fails + 1)); }
end() { if [[ $fails == 0 ]]; then say "RESULT: PASS"; exit 0; else say "RESULT: FAIL ($fails; logs in $LOGS)"; exit 1; fi; }

# --- the site -----------------------------------------------------------------
mkdir "$T_/www" "$T_/lie"
: >"$LOGS/server.log"; : >"$T_/port"     # (there before the server is: both are read at once)
# (--no-ranges: apt asks for the rest of a refused list, and with no time of it the server can't know that it changed.)
python3 -I "$HERE/release-server.py" "$T_/www" --no-ranges --log "$LOGS/server.log" >"$T_/port" 2>"$LOGS/server.err" &
SERVER=$!
for _ in {1..100}; do PORT=$(grep -oE '[0-9]+' "$T_/port" | head -n 1); [[ -z $PORT ]] || break; sleep 0.1; done
[[ -n $PORT ]] || die "the server doesn't start: $(tail -n 1 "$LOGS/server.err")"
ADDRESS=http://10.0.2.2:$PORT/live      # this host, as the guest sees it
# use SITE: a folder of OUT, or a lie's, is the site from now on.
use() {
    local d=$OUT/$1
    [[ $1 != lie ]] || d=$T_/lie/site
    [[ -d $d ]] || fail "no site $d"
    ln -s "$d" "$T_/www/new"; mv -T "$T_/www/new" "$T_/www/live"
    echo "== the site is $1"
}
if [[ $MANAGER == apt ]]; then
    LISTED=/live/deb/dists/stable/InRelease
    package() { echo "/live/deb/pool/backotter_$1_amd64.deb"; }
else
    LISTED=/live/rpm/x86_64/repodata/repomd.xml
    package() { echo "/live/rpm/x86_64/backotter-$1-1.x86_64.rpm"; }
fi
# lie WHAT V: V's site, changed.  (Of links to OUT's files; what is changed is a copy.)
own() { cp --remove-destination "$(readlink -f "$1")" "$1"; chmod u+w "$1"; }
changed() { own "$1"; cp "$1" "$T_/was"; sed -i "$2" "$1"; ! cmp -s "$1" "$T_/was" || fail "$1 wasn't changed"; }   # FILE SED
flip() {
    own "$1"
    python3 -I - "$1" <<'EOP'
import os, sys
with open(sys.argv[1], "r+b") as f:
    f.seek(os.path.getsize(sys.argv[1]) // 2)
    b = f.read(1)
    f.seek(-1, 1)
    f.write(bytes([b[0] ^ 1]))
EOP
}
lie() {
    local s=$T_/lie/site v=$2 f p
    rm -rf "$s"; mkdir "$s"; cp -rs "$OUT/$v/." "$s/"
    p=$(package "$v"); p=${p#/live/}
    case $1 in
        package) flip "$s/$p"; flip "$s/release/$v/${p##*/}" ;;
        list)
            changed "$s/deb/dists/stable/InRelease" 's/^Label: BackOtter$/Label: BackOttex/'
            changed "$s/rpm/x86_64/repodata/repomd.xml" 's/<revision>/<revision>1/'
            changed "$s/release/latest.json" 's/"number": [0-9]*/"number": 99/' ;;
        sums)
            for f in "$s"/deb/dists/stable/main/binary-amd64/{Packages,by-hash/SHA256/*} "$s"/rpm/x86_64/repodata/*-primary.xml; do flip "$f"; done ;;
        stranger)
            [[ $v == "$LAST" ]] || fail "the stranger signed $LAST"
            own "$s/deb/dists/stable/InRelease"; cp "$OUT/stranger/InRelease" "$s/deb/dists/stable/"
            own "$s/rpm/x86_64/repodata/repomd.xml.asc"; cp "$OUT/stranger/repomd-x86_64.xml.asc" "$s/rpm/x86_64/repodata/repomd.xml.asc"
            own "$s/release/latest.json.minisig"; cp "$OUT/stranger/latest.json.minisig" "$s/release/" ;;
        unsigned) rm "$s/deb/dists/stable/InRelease" "$s/rpm/x86_64/repodata/repomd.xml.asc" "$s/release/latest.json.minisig" ;;
    esac
    use lie
}

# --- in a case (each is a subshell with errexit) ------------------------------
fail() { echo "$*" >"$T_/why"; echo "FAIL: $*"; exit 1; }
# guest SCRIPT: in the guest, by sh, after the library; ends the case when it fails.
guest() {
    local rc=0
    echo "+ guest: $1"
    wc -l <"$LOGS/server.log" >"$T_/mark"
    vm_ssh 'cat >/root/rc-step.sh; sh -c ". /root/rc-lib.sh; . /root/rc-step.sh" </dev/null' <<<"$1" >"$T_/guest.out" 2>&1 || rc=$?
    cat "$T_/guest.out"
    [[ $rc == 0 ]] || fail "$({ grep '^FAIL: ' "$T_/guest.out" || tail -n 2 "$T_/guest.out"; } | tail -n 2 | tr '\n' ' ') (${1%%$'\n'*})"
}
# asked PATH [STATUS], not_asked PATH: whether the last step got that file, or one below that folder, from the server.
# (A HEAD request gets no file, so it doesn't count for `asked`; it does for not_asked.)
asked_for() {
    tail -n +$(($(cat "$T_/mark") + 1)) "$LOGS/server.log" |
        awk -v p="$1" -v s="^(${2:-200|206})\$" -v head="${3-}" '($2 != "HEAD" || head) && (p ~ /\/$/ ? index($1, p) == 1 : $1 == p) && $3 ~ s { n = 1 } END { exit !n }'
}
asked() { asked_for "$@" || fail "the server wasn't asked for $1: this proves nothing"; }
not_asked() { ! asked_for "$1" '200|206|404' head || fail "the server was asked for $1"; }
# typed EXIT COMMAND ANSWER...: tester's COMMAND at a terminal, each ANSWER typed WAIT (6) seconds after the one
# before it.  What it said is in TYPED.
TYPES=0
typed() {
    local want=$1 cmd=$2 rc a; shift 2
    TYPES=$((TYPES + 1)) TYPED=$LOGS/$CASE.typed$TYPES.txt
    echo "+ typed: $cmd"
    wc -l <"$LOGS/server.log" >"$T_/mark"
    set +e
    { for a; do sleep "${WAIT:-6}"; printf '%b' "$a"; done; sleep 5; } |
        timeout 900 ssh -tt -o LogLevel=ERROR -i "$VM_KEY" -p "$VM_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
            tester@127.0.0.1 "PATH=\$PATH:/usr/local/bin BACKOTTER_BASE=$ADDRESS/release; export PATH BACKOTTER_BASE; $cmd" >"$TYPED" 2>&1
    rc=${PIPESTATUS[1]}     # (ssh's own: a key typed after its end gives the pipe a 141)
    set -e
    cat "$TYPED"
    [[ $rc == "$want" ]] || fail "exit $rc, want $want: $cmd: $(tail -n 3 "$TYPED" | tr -d '\r' | tr '\n' ' ' | cut -c1-400)"
}
typed_said() { grep -qF -- "$1" "$TYPED" || fail "it didn't say: $1"; }
# start V: no BackOtter, then V by its site's script.
start() { guest clean; use "$1"; guest "site install --yes; is $1; source_ours"; asked "/live/release/$1/$(basename "$(package "$1")")"; }

case_a() {
    guest 'clean; update; good; rpm_has'
    not_asked /live/
    use "$V1"
    guest "site install --yes; is $V1; source_ours; rpm_has $OLD
        said \"adds BackOtter to your system's updates (\$SRC)\"
        said \"New versions come when you update your system. The rescue image doesn't: then run backotter-get image.\""
    asked /live/sh; asked "/live/release/$V1/$(basename "$(package "$V1")")"
    guest "update; good; offers $V1"
    asked "$LISTED"
}
case_a2() {
    local file; file=$(package "$V1"); file=${file#/live/}
    use "$V1"
    guest "clean; echo '%_pkgverify_level all' >/etc/rpm/macros.zz-release-check; [ \"\$(rpm --eval %_pkgverify_level)\" = all ] || fail 'the level is not all'
        curl -fsS $ADDRESS/$file >/root/rc.rpm
        run rpm -U /root/rc.rpm; [ \$RC != 0 ] && [ \"\$(ver)\" = none ] || fail 'rpm takes the package without its key: this proves nothing'"
    asked "/live/$file"
    guest "site install --yes; is $V1; source_ours; rpm_has $OLD"
    asked "/live/release/$V1/${file##*/}"
    guest "update; good"
    asked "$LISTED"
    guest "run rpm -e backotter; rpm_has $OLD; run rpm -U /root/rc.rpm; [ \$RC = 0 ] || fail 'rpm -U refuses it with the key known'; is $V1"
}
# new_version WAY: V1 here, V2 on the site.
new_version() {
    start "$V1"
    guest 'units'
    use "$V2"
    guest "update; good; offers $V2; [ \"\$(ver)\" = $V1 ] || fail 'the list alone installed it'"
    asked "$LISTED"
    guest "by $1; good; is $V2; source_ours; units_same"
    asked "$(package "$V2")"
    guest 'get 0 install --yes; said "is up to date"'
    asked /live/release/latest.json
}
case_b() { new_version upgrade; }
case_b-dnf4() { new_version dnf4; }
case_b-pkcon() { new_version pkcon; }
case_b2() { new_version unattended; }
case_b3() {
    start "$V1"; use "$V2"
    guest "by whole; good; is $V2"
    asked "$(package "$V2")"
}
case_c() {
    start "$V1"; use "$V2"
    guest "by upgrade; good; is $V2"
    lie list "$V2"
    guest 'get 1 image --yes; no_image'
    asked /live/release/latest.json
    use "$V2"
    guest 'get 0 image --yes; said "with the BackOtter that is installed"'
    asked "/live/release/$V2/"
    guest "echo '$(sha256sum <"$(ls "$OUT/$V2/release/$V2"/backotter-live-linux-*-amd64.img)")' >\$S/want; sha256sum <\"\$(ls /var/cache/backotter/images/*/*.img)\" | cmp - \$S/want || fail \"it isn't $V2's image\""
}
case_d() {
    start "$V1"; use "$V2"
    guest "by upgrade; good; is $V2"
    guest "older $V1; is $V1"
    asked "$(package "$V1")"
    guest "by upgrade; good; is $V2"
    asked "$(package "$V2")"
    guest "get 0 install --version $V1 --yes; is $V1
        said \"Your system's next update brings the newest version again. To stay with $V1, write \\\"\$OFF\\\" in \$SRC.\""
    guest "by upgrade; good; is $V2"
    guest "get 0 install --version $V1 --yes; turn off"
    guest "by upgrade; is $V1; by unattended; is $V1"
    not_asked /live/
    guest "get 0 install --yes; is $V2; said \"BackOtter's updates are turned off in \$SRC. To upgrade, run backotter-get install.\""
    guest "get 0 install --version $V1 --yes; turn on; by upgrade; good; is $V2"
    asked "$(package "$V2")"
}
# lied WHAT: nothing is installed or changed; then the true site's new version is.
lied() {
    start "$BEFORE"
    guest 'state >$S/before'
    lie "$1" "$LAST"
    # (Of this lie, dnf 5 has a word only in its log: it passes over our source.)
    if [[ $1:$MANAGER == sums:dnf5 ]]; then guest ": >\$DNF5LOG; by upgrade; skipped; same"
    else guest "by upgrade; complains; same"; fi
    case $1 in package) asked "$(package "$LAST")" ;; unsigned) asked "$LISTED" '200|404' ;; *) asked "$LISTED" ;; esac
    # (The list of packages is the manager's alone.)
    if [[ $1 != sums ]]; then
        guest 'get 1 install --yes; same'
        case $1 in package) asked "/live/release/$LAST/$(basename "$(package "$LAST")")" ;; *) asked /live/release/latest.json ;; esac
    fi
    use "$LAST"
    guest "by upgrade; [ \$RC = 0 ] || fail 'the true site fails too: exit '\$RC; is $LAST"
    asked "$(package "$LAST")"
}
case_e-package() { lied package; }
case_e-list() { lied list; }
case_e-sums() { lied sums; }
case_e-stranger() { lied stranger; }
case_e-unsigned() { lied unsigned; }
case_e2() {
    start "$V2"
    guest 'get 0 install --yes; said "is up to date"; state >$S/before'     # (the first signed list seen)
    use "$V1"
    guest "by upgrade; good; same; is $V2"
    asked "$LISTED"
    guest "offers $V1; offers_no $V2; by unattended_upgrade; same; get 3 install --yes; same"
    asked /live/release/latest.json
    if [[ $MANAGER != apt ]]; then
        guest "by sync; is $V1; note \"(dup or distro-sync went back to $V1: the known limit)\""
        asked "$(package "$V1")"
    fi
}
case_f() {
    start "$V1"
    guest 'rm $SRC; state >$S/before'
    typed 0 "backotter-get install" 'n\n'
    typed_said "BackOtter $V1 is here, but your system doesn't get its new versions yet."
    typed_said "Add them to your system's updates? [Y/n]"
    guest 'same; [ ! -e $SRC ] || fail "answered no, and it is there"'
    typed 0 "backotter-get install" 'y\n' 'n\n'
    guest "source_ours; is $V1; edit; sha256sum \$SRC >\$S/edited; get 0 install --yes; said 'is up to date'"
    use "$V2"
    guest "by upgrade; good; is $V2; get 0 install --version $V1 --yes; is $V1; get 0 install --yes; is $V2; sha256sum -c \$S/edited || fail 'the edit is gone'"
    asked "$LISTED"
}
case_g() {
    start "$V1"
    guest "tool tar tar; get 0 install --tarball --yes; plain $V1; gone; rpm_has; update; good"
    not_asked /live/deb/; not_asked /live/rpm/
    # (Enter to the question about the package, yes to "Go on?", no to the image.)
    typed 0 "backotter-get install" '\n' 'y\n' 'n\n' 'n\n'
    typed_said "A package for this system exists too. New versions then come with your system's updates. Switch to it? [Y/n]"
    guest "is $V1; source_ours; rpm_has $OLD; [ ! -e /usr/local/lib/backotter ] || fail 'the plain programs are still there'"
    use "$V2"
    guest "by upgrade; good; is $V2"
    asked "$(package "$V2")"
}
case_h() {
    start "$V1"
    guest 'update; good'
    asked "$LISTED"
    clean_now() { guest "gone; ${1-}update; good"; not_asked /live/deb/; not_asked /live/rpm/; }
    guest 'get 0 remove --yes'
    clean_now 'rpm_has; '
    guest "site install --yes; is $V1; source_ours; manager_removes"
    clean_now
    guest "site install --yes; is $V1; source_ours; turn off; manager_removes"
    clean_now
    if [[ $MANAGER == zypper ]]; then
        guest "site install --yes; is $V1; source_ours; zypper mr -d backotter; zypper mr -p 90 backotter; ! grep -q '^# BackOtter' \$SRC || note '(zypper kept the comment)'; manager_removes"
        clean_now
    fi
}
case_i() {
    local lines=$T_/by-hand
    guest clean
    use "$V1"
    { cmp "$OUT/$V1/deb/backotter.sources" "$HERE/../stick/backotter.sources" && cmp "$OUT/$V1/rpm/backotter.repo" "$HERE/../stick/backotter.repo"; } ||
        fail "the site's source files aren't this checkout's"
    # The page's own lines, with this site's address; the source file that they fetch gets it by one sed.
    python3 -I - "$HERE/../docs/design/distribution.md" "$MANAGER" "$ADDRESS" >"$lines" <<'EOP' || fail "the lines aren't in distribution.md"
import sys
doc, manager, address = sys.argv[1:]
word = {"apt": "apt install backotter", "zypper": "zypper install backotter"}.get(manager, "dnf install backotter")
blocks = [b.split("\n", 1)[1] for b in open(doc, encoding="utf-8").read().split("```")[1::2]]
(block,) = [b for b in blocks if word in b and "sudo tee" in b]
for line in block.splitlines():
    print(line.replace("https://kotter.dev", address))
    if "sudo tee /etc/" in line:
        print(f"sudo sed -i 's|https://kotter.dev|{address}|' {line.split('sudo tee ')[1].split()[0]}")
EOP
    cat "$lines"
    vm_put "$lines" /var/tmp/release-check/by-hand.sh 644
    WAIT=10 typed 0 "sh -e /var/tmp/release-check/by-hand.sh" 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n' 'y\n'
    asked "$(package "$V1")"
    guest "is $V1; source_ours; get 0 install --yes; said 'is up to date'"
    use "$V2"
    guest "by upgrade; good; is $V2"
    asked "$(package "$V2")"
}
# cured: what docs/release-keys.md "A new GPG key" promises of `backotter-get install`, with the last release on the site.
cured() {
    guest "get 0 install --yes; is $LAST; source_ours; rpm_has $NEW"
    guest "by upgrade; good; is $LAST"
    asked "$LISTED"
    guest "by unattended; good; is $LAST"
    asked "$LISTED"
}
case_k-upgrade() {
    start "$V2"; use "$BEFORE"
    guest "by upgrade; good; is $BEFORE"
    use "$LAST"
    if [[ $MANAGER == zypper ]]; then guest "by upgrade; complains; is $BEFORE"
    else guest "by upgrade; is $LAST"; fi
    asked "$LISTED"
    cured
}
case_k-unattended() {
    start "$V2"; use "$BEFORE"
    guest "by unattended; good; is $BEFORE"
    use "$LAST"
    guest "by unattended; note \"($LAST, unattended: exit \$RC, \$(ver) is there)\""
    asked "$LISTED"
    case $MANAGER:$GUEST in
        zypper:* | dnf4:*) guest "is $BEFORE" ;;
        # (dnf 5 asks before it takes the new key, and with nobody there it goes by its default: no, but yes on Ultramarine.)
        dnf5:fedora*) guest "said 'Is this ok [y/N]'; is $BEFORE" ;;
        *) guest "is $LAST" ;;
    esac
    cured
}
case_l() {
    start "$V2"; use "$LAST"
    guest 'state >$S/before; by upgrade; complains; same'
    asked "$LISTED"
    guest "by unattended; same; is $V2"
    asked "$LISTED"
    cured
}
case_m() {
    local way ways="upgrade unattended"
    # (The thief's list is good for who trusts the old key: else a refusal would prove nothing.)
    start "$V2"; use thief
    guest 'by upgrade; [ "$(ver)" = 9.9.9 ] || fail "a computer with the old key does not take it: this proves nothing"'
    start "$V2"
    for way in "$BEFORE" "$LAST"; do use "$way"; guest "get 0 install --yes; is $way"; done
    guest "rpm_has $NEW; state >\$S/before"
    use thief
    [[ $MANAGER == apt ]] || ways+=" sync"
    [[ $ALL != *b-dnf4* ]] || ways+=" dnf4"
    [[ $ALL != *b-pkcon* ]] || ways+=" pkcon"
    for way in $ways; do
        guest "by $way; same; is $LAST"
        asked "$LISTED"
    done
    guest 'by upgrade; complains'
    guest "own_upgrade; is $LAST"
    asked "$LISTED"
}
case_n() {
    guest 'selinux_mark'
    start "$V1"; use "$V2"
    guest "by upgrade; good; is $V2; get 0 image --yes; get 0 remove --yes"
    asked "$(package "$V2")"
    guest 'selinux_clean'
}

# --- the guest ----------------------------------------------------------------
# What every step starts with (sh).
{
    printf '%s=%q ' MANAGER "$MANAGER" ADDRESS "$ADDRESS"; echo
    cat <<'EOL'
S=/var/tmp/release-check DNF5LOG=/var/log/dnf5.log P=/usr/libexec/backotter KEY=/usr/share/backotter/backotter-packages.asc
SVC=/etc/systemd/system/bko-backup.service
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
case $MANAGER in
    apt) SRC=/etc/apt/sources.list.d/backotter.sources OFF='Enabled: no' ;;
    dnf*) SRC=/etc/yum.repos.d/backotter.repo OFF=enabled=0 ;;
    zypper) SRC=/etc/zypp/repos.d/backotter.repo OFF=enabled=0 ;;
esac
RC=0
fail() { echo "FAIL: $*"; exit 1; }
note() { echo "NOTE $*"; }
said() { grep -qF -- "$1" "$S/said" || fail "it didn't say: $1"; }
# run COMMAND...: with no terminal; its words in $S/said, its status in RC.  more: the same, after another one.
run() { : >"$S/said"; RC=0; more "$@"; }
more() {
    echo "+ $*"; r_rc=0
    "$@" >"$S/said1" 2>&1 </dev/null || r_rc=$?
    cat "$S/said1"; cat "$S/said1" >>"$S/said"; echo "[exit $r_rc]"
    [ $RC != 0 ] || RC=$r_rc
}
# tester COMMAND: as tester types it, in a login shell with no terminal.  get EXIT WORD...: backotter-get, as he types it.
tester() { su - tester -c "PATH=\$PATH:/usr/local/bin BACKOTTER_BASE=$ADDRESS/release; export PATH BACKOTTER_BASE; $*"; }
get() { g_want=$1; shift; run tester "backotter-get $*"; [ $RC = "$g_want" ] || fail "exit $RC, want $g_want: backotter-get $*: $(tail -n 2 $S/said | tr '\n' ' ')"; }
site() { run tester "curl -fsSL $ADDRESS/sh | sh -s -- $*"; [ $RC = 0 ] || fail "exit $RC: the site's script: $(tail -n 3 $S/said | tr '\n' ' ')"; }

# ---- what is here
ver() {
    if [ $MANAGER = apt ]; then v=$(dpkg-query -W -f '${db:Status-Status} ${Version}' backotter 2>/dev/null); case $v in "installed "*) echo "${v#* }" ;; *) echo none ;; esac
    else rpm -q --qf '%{VERSION}\n' backotter 2>/dev/null | grep '^[0-9]' || echo none; fi
}
is() {
    [ "$(ver)" = "$1" ] || fail "the package is $(ver | xargs), want $1"
    (cd $P && sha256sum -c SHA256SUMS) >/dev/null 2>&1 || fail "$P isn't whole"
    [ "$(/usr/sbin/bko-backup --version)" = "bko-backup $1" ] || fail "bko-backup is $(/usr/sbin/bko-backup --version), want $1"
    [ "$(stat -c '%a %U' $KEY)" = "644 root" ] || fail "$KEY: $(stat -c '%a %U' $KEY 2>&1)"
}
plain() { [ "$(/usr/local/lib/backotter/bko-backup --version)" = "bko-backup $1" ] || fail "no plain programs of $1"; }
source_ours() {
    [ "$(stat -c '%a %U' $SRC)" = "644 root" ] || fail "$SRC: $(stat -c '%a %U' $SRC 2>&1)"
    grep -q "$ADDRESS/" $SRC && ! grep -q 'kotter\.dev' $SRC || fail "$SRC names another site"
}
gone() {
    [ "$(ver)" = none ] || fail "the package $(ver) is there"
    for f in $P ${KEY%/*} $SRC /usr/bin/backotter-get /usr/sbin/bko-backup; do [ ! -e $f ] && [ ! -L $f ] || fail "$f is there"; done
}
no_image() { [ -z "$(ls -d /var/cache/backotter/images/*/*.img 2>/dev/null)" ] || fail "an image is there"; }
state() { ver; ls -ldn $P $P/* $KEY $SRC $SVC 2>/dev/null; cat $P/* $KEY $SRC 2>/dev/null | sha256sum; }
same() { state >$S/after; diff $S/before $S/after || fail "something was changed"; }
# rpm_has FINGERPRINT...: these are rpm's keys of our name, and no other.
rpm_has() {
    [ $MANAGER != apt ] || return 0
    h_n=0
    for h in $(rpm -q --qf '%{VERSION} %{SUMMARY}\n' gpg-pubkey 2>/dev/null | sed -n 's/^\([^ ]*\) BackOtter packages.*/\1/p'); do
        h_n=$((h_n + 1)); case " $* " in *"$h "*) ;; *) fail "rpm has BackOtter's key $h" ;; esac
    done
    [ $h_n = $# ] || fail "rpm has $h_n keys of BackOtter's, want $#"
}

# ---- the package manager
# ours_bad: its words about our source that aren't good ones.
# (dnf4's warning at _pkgverify_level all is of the setting.  libgpg-error0 is a package, which an upgrade may list.)
ours_bad() { grep -v 'as per active RPM security policy' $S/said | sed 's/libgpg-error//g' | grep -iE '^(W|E|Err)(:| )|^>>>|error|fail|warning|ignoring|skipping|not signed|unknown key' | grep -iE 'backotter|10\.0\.2\.2|repomd|gpg|signature'; }
good() { [ $RC = 0 ] || fail "exit $RC: $(tail -n 3 $S/said | tr '\n' ' ')"; ! ours_bad >$S/bad || fail "it complains of us: $(head -n 2 $S/bad)"; }
complains() { ours_bad || [ $RC != 0 ] || fail "it says nothing of a bad source"; }
skipped() { grep -F 'Error loading repo "backotter"' $DNF5LOG || fail "dnf5's log says nothing of a bad source"; }
update() {
    case $MANAGER in
        apt) run apt-get update ;;
        dnf*) run dnf -y --refresh makecache ;;
        zypper) run zypper --non-interactive refresh ;;
    esac
}
# offered: the versions that our source has.
offered() {
    case $MANAGER in
        apt) apt-cache madison backotter | awk -F' *[|] *' '{ print $2 }' ;;
        dnf*) dnf -q list --available --showduplicates backotter | awk '$1 ~ /^backotter/ { sub(/-1$/, "", $2); print $2 }' ;;
        zypper) zypper --non-interactive --no-refresh search -s --match-exact backotter | awk -F' *[|] *' '$6 ~ /^BackOtter/ { sub(/-1$/, "", $4); print $4 }' ;;
    esac 2>/dev/null >$S/offered
}
offers() { offered; grep -qx "$1" $S/offered || fail "the manager doesn't list $1, but: $(xargs <$S/offered)"; }
offers_no() { ! grep -qx "$1" $S/offered || fail "the manager lists $1"; }
older() {
    case $MANAGER in
        apt) run apt-get -y --allow-downgrades install "backotter=$1" ;;
        dnf*) run dnf -y downgrade "backotter-$1" ;;
        zypper) run zypper --non-interactive install --oldpackage "backotter=$1" ;;
    esac
}
manager_removes() {
    case $MANAGER in
        apt) run apt-get -y remove backotter ;;
        dnf*) run dnf -y remove backotter ;;
        zypper) run zypper --non-interactive remove backotter ;;
    esac
    [ $RC = 0 ] || fail "the removal: exit $RC"
}
# turn off|on: as backotter-get's words and the file's first line say it.
turn() {
    if [ $MANAGER = apt ]; then sed -i '/^Enabled:/d' $SRC; [ $1 = on ] || echo "$OFF" >>$SRC
    else [ $1 = on ] && t=1 || t=0; sed -i "s/^enabled=.*/enabled=$t/" $SRC; grep -qx "enabled=$t" $SRC || fail "no enabled= in $SRC"; fi
}
edit() { if [ $MANAGER = apt ]; then echo 'Architectures: amd64' >>$SRC; else sed -i 's/^metadata_expire=.*/metadata_expire=1h/' $SRC; fi; echo '# mine' >>$SRC; }
# own_sources off|on: the system's own ones.
own_sources() {
    for d in /etc/yum.repos.d /usr/share/dnf5/repos.d /etc/zypp/repos.d /etc/zypp/services.d; do
        if [ $1 = on ]; then mv /root/rc-off$d/* $d/ 2>/dev/null
        elif [ -d $d ]; then
            mkdir -p /root/rc-off$d
            for f in $d/*; do [ ! -f "$f" ] || [ "$f" = $SRC ] || mv "$f" /root/rc-off$d/; done
        fi
    done
    return 0
}
# tool COMMAND PACKAGE: put into this throwaway copy, where it is missing.
tool() {
    ! command -v "$1" >/dev/null || return 0
    case $MANAGER in
        apt) apt-get -q update && apt-get -qy install "$2" ;;
        dnf*) dnf -qy install "$2" ;;
        zypper) zypper -nq install "$2" ;;
    esac >$S/tool 2>&1
    command -v "$1" >/dev/null || fail "no $1 here, and it can't be installed: $(tail -n 2 $S/tool)"
    note "($2 was installed for this test)"
}
# by WAY: an update, by one of the ways that users have.
by() {
    case $1:$MANAGER in
        # (clean: else it takes a package that it fetched before.)
        upgrade:apt) apt-get clean; run apt-get update; more apt-get -y install --only-upgrade backotter ;;
        upgrade:dnf*) run dnf -y --refresh upgrade backotter ;;
        upgrade:zypper) run zypper --non-interactive refresh; more zypper --non-interactive update backotter ;;
        dnf4:dnf5) tool dnf4 python3-dnf; run dnf4 -y --refresh upgrade backotter ;;
        pkcon:dnf*) tool pkcon PackageKit; run timeout 300 pkcon -p refresh force; more timeout 300 pkcon -p -y update backotter ;;
        # (Its daily job gets the lists first.  By itself it takes only the system's own packages.)
        unattended*:apt)
            tool unattended-upgrade unattended-upgrades
            printf '%s\n' '#clear Unattended-Upgrade::Allowed-Origins;' '#clear Unattended-Upgrade::Origins-Pattern;' \
                'Unattended-Upgrade::Origins-Pattern { "origin=BackOtter"; };' >/etc/apt/apt.conf.d/99release-check
            run apt-get update; more unattended-upgrade -v ;;
        # (Its copy of our list counts as good for 6 hours: as if they had passed.)
        unattended*:dnf5)
            dnf automatic --help >/dev/null 2>&1 || { dnf -qy install dnf5-plugin-automatic >/dev/null 2>&1; note "(dnf5-plugin-automatic was installed for this test)"; }
            own_sources off; dnf clean expire-cache; run dnf5 automatic --installupdates; own_sources on ;;
        unattended*:dnf4)
            tool dnf-automatic dnf-automatic
            # (dnf-automatic goes by the files' time alone, not by that command.)
            own_sources off; touch -d '7 hours ago' /var/cache/dnf/backotter*/repodata/* /var/cache/dnf/backotter*; run dnf-automatic --installupdates; own_sources on ;;
        unattended:zypper | sync:zypper) own_sources off; run zypper --non-interactive refresh; more zypper --non-interactive dup; own_sources on ;;
        # (zypper's dup goes back to an older list, so e2 needs the other one.)
        unattended_upgrade:zypper) own_sources off; run zypper --non-interactive refresh; more zypper --non-interactive update; own_sources on ;;
        sync:dnf*) run dnf -y --refresh distro-sync backotter ;;
        whole:apt) run apt-get update; more apt-get -y -o Dpkg::Options::=--force-confold dist-upgrade ;;
        whole:dnf*) run dnf -y --refresh upgrade ;;
        # (102 and 103: done, and the computer or zypper itself should be started again.)
        whole:zypper) run zypper --non-interactive refresh; more zypper --non-interactive update; case $RC in 102 | 103) note "(zypper's exit $RC: done, start again)"; RC=0 ;; esac ;;
        *) fail "no way $1 with $MANAGER" ;;
    esac
}
# own_upgrade: with a bad list of ours, the rest of the system's upgrade is still worked out, and another package comes.
own_upgrade() {
    for o in tree bc dos2unix figlet units none; do command -v $o >/dev/null || break; done
    [ $o != none ] || fail "no small package is missing here"
    case $MANAGER in
        apt) run apt-get update; RC=0; more apt-get -s dist-upgrade; more apt-get -y install $o ;;
        dnf*)
            run dnf --refresh upgrade --assumeno
            grep -qiE 'nothing to do|aborted' $S/said || fail "the system's upgrade isn't worked out: $(tail -n 3 $S/said)"
            RC=0; more dnf -y install $o ;;
        zypper) run zypper --non-interactive refresh; RC=0; more zypper --non-interactive update --dry-run; more zypper --non-interactive install $o ;;
    esac
    [ $RC = 0 ] && command -v $o >/dev/null || fail "the system's own updates fail: exit $RC"
}

# ---- around it
# units: the timer as setup makes it, on.
units() {
    printf '[Service]\nType=oneshot\nExecStart=%s/bko-backup run\n' $P >$SVC
    printf '[Timer]\nOnCalendar=yearly\n[Install]\nWantedBy=timers.target\n' >${SVC%service}timer
    systemctl daemon-reload; systemctl -q enable --now bko-backup.timer || fail "no timer"
    sha256sum $SVC ${SVC%service}timer >$S/units
}
units_same() {
    sha256sum -c $S/units || fail "the timer was changed"
    [ "$(systemctl is-enabled bko-backup.timer) $(systemctl is-active bko-backup.timer)" = "enabled active" ] || fail "the timer isn't on"
}
selinux_log() { { cat /var/log/audit/audit.log; journalctl -b --no-pager -o cat; } 2>/dev/null; }
selinux_mark() {
    [ "$(getenforce)" = Enforcing ] || fail "SELinux is $(getenforce): this proves nothing"
    auditctl -m rc-mark 2>/dev/null || logger rc-mark; sleep 1
    selinux_log | grep -q rc-mark || fail "no log of SELinux can be read"
}
# (Of the whole boot, so of every case before this one too.)
selinux_clean() { ! selinux_log | grep -aE 'avc: +denied' | grep -aE 'bko|backotter' || fail "denied"; }
# clean: no BackOtter, and nothing left that remembers one.
clean() {
    own_sources on
    systemctl -q disable --now bko-backup.timer 2>/dev/null; rm -f $SVC ${SVC%service}timer; systemctl daemon-reload
    if [ $MANAGER = apt ]; then dpkg --purge backotter; rm -f /var/lib/apt/lists/10.0.2.2* /var/lib/apt/lists/partial/10.0.2.2* /var/cache/apt/archives/backotter* /etc/apt/apt.conf.d/99release-check
    elif [ "$(ver)" != none ]; then rpm -e --allmatches backotter; fi 2>/dev/null
    rm -rf $P ${KEY%/*} /usr/local/lib/backotter /var/lib/backotter /var/cache/backotter ~tester/.cache/backotter /etc/rpm/macros.zz-release-check \
        /var/cache/dnf/backotter* /var/cache/libdnf5/backotter* /var/cache/PackageKit/*/metadata/backotter* /var/cache/zypp/*/backotter* /var/cache/zypp/pubkeys
    rm -f $SRC /usr/local/bin/backotter-get /usr/local/sbin/bko-backup
    if [ $MANAGER != apt ]; then
        for k in $(rpm -q --qf '%{VERSION}-%{RELEASE} %{SUMMARY}\n' gpg-pubkey 2>/dev/null | sed -n 's/^\([^ ]*\) BackOtter packages.*/\1/p'); do
            rpm -e --allmatches "gpg-pubkey-$k" 2>/dev/null || rpmkeys --delete "${k%-*}"
        done
    fi
    gone; rpm_has
}
EOL
} >"$T_/rc-lib.sh"
# shellcheck source=vm-lib.sh
. "$HERE/vm-lib.sh"
for VPORT in 2682 2683 2684 2685 2686 2687 2688 2689 ""; do
    [[ -n $VPORT ]] || die "no free port of 2682-2689"
    # (backotter-get-check.sh's lock and ports, held to the end.)
    exec 9>>"/run/lock/get-check.$VPORT" || die "no lock in /run/lock"
    ! flock -n 9 || [[ -n $(ss -Hltn "sport = :$VPORT" 2>/dev/null) ]] || break
done
say "release check $RUN: ${VS[*]} on $GUEST ($MANAGER), $(uname -n), $(date -u +%FT%TZ)"
vm_boot "$GUEST" "$VPORT" "$LOGS" --snapshot 2>"$LOGS/boot.err" || { bad "$GUEST boots: $(tail -n 2 "$LOGS/boot.err" | tr '\n' ' ')"; end; }
(
    set -e
    vm_ssh 'mkdir -p -m 755 /var/tmp/release-check'
    vm_put "$T_/rc-lib.sh" /root/rc-lib.sh 644
    guest '
        case $MANAGER in
            # (No job of its own in the middle of a case.)
            apt) systemctl stop apt-daily.timer apt-daily-upgrade.timer
                i=0; while systemctl show -p ActiveState --value apt-daily.service apt-daily-upgrade.service | grep -q -e "^activ" -e "^deactiv"; do
                    i=$((i + 1)); [ $i -lt 1500 ] || fail "apts daily job does not end"; sleep 1; done ;;
            dnf*) systemctl stop dnf-makecache.timer dnf-makecache.service; d=$(readlink -f /usr/bin/dnf); [ "${d##*/}" = dnf5 ] && d=dnf5 || d=dnf4
                [ $d = $MANAGER ] || fail "dnf is $d here, not $MANAGER" ;;
            zypper) systemctl mask --now packagekit ;;
        esac 2>/dev/null
        tool curl curl; tool sudo sudo
        id tester >/dev/null 2>&1 || useradd -m -s /bin/sh tester || fail "no user tester"
        h=$(sed -n "s/^tester:.*:\([^:]*\):[^:]*$/\1/p" /etc/passwd)
        mkdir -p "$h/.ssh"; cp /root/.ssh/authorized_keys "$h/.ssh/"; chown -R tester "$h/.ssh"; chmod 700 "$h/.ssh"; chmod 600 "$h/.ssh/authorized_keys"
        command -v restorecon >/dev/null && restorecon -R "$h/.ssh"
        echo "tester ALL=(ALL) NOPASSWD: ALL" >/etc/sudoers.d/tester; chmod 440 /etc/sudoers.d/tester
        [ "$(tester "sudo id -u")" = 0 ] || fail "tester does not become root"
        . /etc/os-release; echo "SYSTEM $PRETTY_NAME"'
) >"$LOGS/first.log" 2>&1 9>&- || { bad "$GUEST is made ready: $(tail -n 2 "$LOGS/first.log" | tr '\n' ' ')"; end; }
ok "$GUEST starts: $(sed -n 's/^SYSTEM //p' "$LOGS/first.log") $(sed -n 's/^NOTE //p' "$LOGS/first.log" | tr '\n' ' ')"

for CASE in "${CASES[@]}"; do
    rm -f "$T_/why"; began=$SECONDS
    # (Not in an `if` or before `||`: bash would drop the errexit in it.)
    ( set -e; "case_$CASE" ) >"$LOGS/$CASE.log" 2>&1 9>&-
    rc=$?
    notes=$(sed -n 's/^NOTE //p' "$LOGS/$CASE.log" | sort -u | tr '\n' ' ')
    if [[ $rc == 0 ]]; then ok "$CASE. ${WHAT[$CASE]} ${notes}[$((SECONDS - began)) s]"
    else bad "$CASE. ${WHAT[$CASE]}: $({ cat "$T_/why" 2>/dev/null || tail -n 2 "$LOGS/$CASE.log"; } | tr '\n' ' ' | cut -c1-600) $notes"; fi
done
end
