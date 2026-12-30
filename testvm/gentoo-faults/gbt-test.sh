#!/usr/bin/env bash
# The local tests of this folder: no VM, no host, a minute or so.  From a
# checkout, as a plain user.  All that runs does so in a closed box (bwrap: / read-only,
# its own /tmp, no network, no capabilities), so nothing outside can change.
# The bootctl step's text comes from git: BASE and FIX, below.
# shellcheck disable=SC2015  # A && B || C: C is wanted when B fails too
set -uo pipefail

HERE=$(dirname "$(realpath "$0")")
BASE=${GBT_BASE_REF:-abd001100} FIX=${GBT_FIX_REF:-fix/gentoo-faults}
git -C "$HERE" rev-parse -q --verify "$FIX^{commit}" >/dev/null || FIX=HEAD   # merged, its branch gone

if [[ ${1:-} != --inside ]]; then
    [[ $(id -u) != 0 ]] || { echo "gbt-test: not as root" >&2; exit 2; }
    # (A test host has records of real runs there, which gbt.sh table would read: out of sight.)
    runs=() d=/bkoscratch/holttest1d; [[ ! -d $d ]] || runs=(--tmpfs "$d")
    exec bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run --tmpfs /var/tmp --tmpfs /dev/shm "${runs[@]}" \
        --unshare-all --die-with-parent --new-session --cap-drop ALL --setenv GBT_BOXED 1 --setenv TMPDIR /tmp --chdir /tmp \
        "$HERE/gbt-test.sh" --inside
fi
[[ ${GBT_BOXED:-} == 1 && -z $(ls -A /tmp) ]] && ! touch "$HERE/.box-probe" 2>/dev/null || { echo "gbt-test: not in its box: nothing run" >&2; exit 2; }

bad=0
ok() { echo "ok   $*"; }
no() { echo "FAIL $*"; bad=1; }
is() { local what=$1 want=$2 got=$3; if [[ $got == "$want" ]]; then ok "$what: $got"; else no "$what: '$got', not '$want'"; fi; }
sum() { grep "^RESULT.sweep.$2" "$1" | grep -o "$3=[0-9]*" | awk -F= '{ s += $2 } END { print s + 0 }'; }

# ---- the scripts themselves
for f in "$HERE"/*.sh; do bash -n "$f" || no "bash -n ${f##*/}"; done
if (cd "$HERE" && shellcheck ./*.sh); then ok "shellcheck"; else no "shellcheck"; fi
for f in "$HERE"/*.py; do python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$f" || no "${f##*/} doesn't parse"; done
python3 -I - "$HERE/in-rescuer.py" >/tmp/wrapper.sh <<'PY'
import re, sys
print(re.search(r'WRAPPER = r"""(.*?)"""', open(sys.argv[1]).read(), re.S)[1], end="")
PY
sh -n /tmp/wrapper.sh || no "sh -n of the stand-in"

# ---- a fake rescuer: DIR SIDE REF
# A script's text out of a Rust file: the string literals of its concat!.
rust_text() {  # REF FILE CONST
    git -C "$HERE" show "$1:holt/src/load/$2" | python3 -I -c '
import json, re, sys
body = re.search("const " + sys.argv[1] + r": &str = concat!\(\n(.*?)^\);", sys.stdin.read(), re.S | re.M)[1]
body = re.sub(r"^\s*//.*$", "", body, flags=re.M)
print("".join(m[1] if m[1] is not None else json.loads(m[0]) for m in re.finditer(r"r#\"(.*?)\"#|\"(?:[^\"\\]|\\.)*\"", body, re.S)), end="")' "$3"
}
fake() {
    local d=$1 side=$2 ref=$3 t
    t=$d/mnt/bko-target
    mkdir -p "$d"/{mnt/share,run/bko-holt/log,run/gbt,bin} "$t"/{tmp,var/tmp,run,boot,etc/kernel,etc/cryptsetup-keys.d}
    touch "$d/gbt-fake-root"
    echo "$side" >"$d/side"
    rust_text "$ref" gentoo_bls.rs BOOTCTL_KEEP_ETC >"$d/keep"
    # ugrd's step, its /tmp the fake one.
    rust_text "$ref" ugrd.rs UGRD_ONE_IMAGE | sed "s|/tmp/|$t/tmp/|g" >"$d/ugrd"
    printf '0123456789abcdef0123456789abcdef\n' >"$t/etc/kernel/entry-token"
    chmod 640 "$t/etc/kernel/entry-token"; touch -d '2020-01-02 03:04:05 UTC' "$t/etc/kernel/entry-token"
    touch -d '2020-01-02 04:05:06.123456789 UTC' "$t/etc/kernel" "$t/etc"
    head -c 4096 /dev/urandom >"$t/etc/cryptsetup-keys.d/cryptroot.key"
    echo image >"$t/boot/initramfs-6.1.img"
    echo '{"boot": {"esps": [{"mounted_at": "/efi", "contents": {"files": [{"path": "EFI/Linux/mid-6.1.efi", "size": 7}]}}]}}' >"$d/mnt/share/layout.json"
    echo '==== bko-holt load 0.3 ["/mnt/share/bko-holt", "load", "/mnt/share/layout.json", "--map", "vda=vdb", "--erase", "/dev/vdb", "--no-nvram", "--repo", "/r", "--password-file", "/p", "--archiver", "/a", "--snapshot", "latest:/x", "--only", "restore", "--commit"]' >"$d/run/bko-holt/log/load.log"
    # bootctl: the token written anew, by rename, as bootctl's own.
    cat >"$d/bin/chroot" <<'END'
#!/bin/sh
t=$1; shift
[ "$1" = bootctl ] || exec "$@"
n=$(mktemp "$t/etc/kernel/.#tokXXXXXX") && echo 0123456789abcdef0123456789abcdef >"$n" && chmod 644 "$n" && mv -f "$n" "$t/etc/kernel/entry-token"
END
    cat >"$d/bin/ugrd" <<'END'
#!/bin/sh
mkdir -p "$TMPDIR/initramfs_build/etc" && cp "$GBT_FAKE_ROOT/mnt/bko-target/etc/cryptsetup-keys.d/cryptroot.key" "$TMPDIR/initramfs_build/etc/" && sleep 1 && echo new >"$4"
END
    cat >"$d/mnt/share/bko-holt" <<'END'
#!/usr/bin/bash
# load LAYOUT ARGS: a plan (events, when a writing stage is named), or the bootctl and ugrd steps.
d=$GBT_FAKE_ROOT t=$GBT_FAKE_ROOT/mnt/bko-target
echo "$*" >>"$d/calls"
case " $* " in
*" --only "*" --json "* | *" --json "*" --only "*) printf '%s\n' '{"event": "start"}' '{"event": "end"}' ;;
*" --json "*) exec python3 -I -c '
import json, sys
d, layout = sys.argv[1:]
t, side = d + "/mnt/bko-target", open(d + "/side").read().strip()
f = json.load(open(layout))["boot"]["esps"][0]["contents"]["files"][0]
cmds = [["sh", "-c", open(d + "/keep").read(), "sh", t]]
problems, notes = ["another stage has a problem of its own"], []
if "size" in f: cmds.insert(0, ["sh", "-c", "the dump had $2 bytes", "sh", t + "/efi/" + f["path"], "7"])
elif side == "base": problems.append("Gentoo: the dump found no UKI in an ESP")
else: notes = ["Gentoo: the dump has no size for /efi/" + f["path"]]
print(json.dumps({"problems": [{"text": x} for x in problems], "notes": [{"text": x} for x in notes],
                  "stages": [{"name": "boot", "commands": [{"argv": a, "env": [["LC_ALL", "C"]]} for a in cmds]}]}))
sys.exit(4 if problems else 0)' "$d" "$2" ;;
*" --only boot "*)
    sh -c "$(cat "$d/keep")" sh "$t" || exit 1
    [ ! -e "$d/with-ugrd" ] || sh -c "$(cat "$d/ugrd")" sh 6.1 "$t/boot/initramfs-6.1.img" ;;
esac
END
    chmod +x "$d/bin/"* "$d/mnt/share/bko-holt"
}
inr() { local d=$1; shift; GBT_FAKE_ROOT=$d PATH=$d/bin:$PATH "$HERE/in-rescuer.py" "$@"; }
token_state() { stat -c '%a %u:%g %Y %s' "$1/mnt/bko-target/etc/kernel/entry-token"; stat -c %.9Y "$1/mnt/bko-target/etc/kernel" "$1/mnt/bko-target/etc"; find "$1/mnt/bko-target/etc" | sort; }

# It refuses outside a VM, and a fake root without its marker.
"$HERE/in-rescuer.py" sweep 2>/tmp/refused && no "in-rescuer.py ran outside a VM" || ok "refused here: $(cat /tmp/refused)"
mkdir /tmp/bare; GBT_FAKE_ROOT=/tmp/bare "$HERE/in-rescuer.py" sweep 2>/dev/null && no "ran in a root without its marker"

for side in base fix; do
    d=/tmp/$side ref=$BASE; [[ $side == base ]] || ref=$FIX
    fake "$d" "$side" "$ref"
    out=/tmp/logs/stop-$side-gentoo-uki; mkdir -p "$out"
    was=$(token_state "$d")
    inr "$d" sweep >"$out/mode-sweep.txt" || no "$side: sweep: exit $?"
    grep '^RESULT.sweep' "$out/mode-sweep.txt"
    if [[ $was == "$(token_state "$d")" ]]; then ok "$side: the restored state is back after the sweep"; else no "$side: the sweep changed the restored state"; fi
    [[ $(sum "$out/mode-sweep.txt" token points) -gt 20 ]] || no "$side: too few points"
    lost=$(sum "$out/mode-sweep.txt" token lost)
    if [[ $side == base ]]; then
        ((lost > 0)) && ok "base: $lost points lose the token" || no "base: no point loses the token"
    else
        is "fix: points that lose the token" 0 "$lost"
        is "fix: points that leave something" 0 "$(sum "$out/mode-sweep.txt" . left)"
    fi
    inr "$d" stop-token >"$out/mode-stop-token.txt" || no "$side: stop-token: exit $?"
    cat "$out/mode-stop-token.txt"
    is "$side: the stop is right after the token's last mv" 1 "$(grep -c 'kill-after.mv' "$out/mode-stop-token.txt")"
    is "$side: the stop reached bko-holt" 1 "$(grep -c 'first_exit=-9' "$out/mode-stop-token.txt")"
    inr "$d" stop-token --at 99 | grep -q 'token=not-stopped' || no "$side: a stop that never came isn't said"
    inr "$d" uki-no-size >"$out/mode-uki-no-size.txt" || no "$side: uki-no-size: exit $?"
    grep -v uki-line "$out/mode-uki-no-size.txt"
    is "$side: the untouched dump's plan" silent "$(awk -F'\t' '$2 == "uki-true" { print $3 }' "$out/mode-uki-no-size.txt")"
    inr "$d" finish --no-boot
    is "$side: load's arguments" "load $d/mnt/share/layout.json --map vda=vdb --erase /dev/vdb --no-nvram --only close --commit" "$(tail -n 1 "$d/calls")"
    out=/tmp/logs/stop-$side-gentoo-ugrd; mkdir -p "$out"
    touch "$d/with-ugrd"
    inr "$d" stop-ugrd >"$out/mode-stop-ugrd.txt" || no "$side: stop-ugrd: exit $?"
    cat "$out/mode-stop-ugrd.txt"
    is "$side: processes left" "" "$(pgrep -f "$d/mnt/share/bko-holt|initramfs-6.1")"
done

# ---- the preps and the probe
prep() { GBT_ROOT=/tmp/g GBT_KERNEL=6.1.2-dist "$HERE/prep-$1.sh"; }
source_root() {
    rm -rf /tmp/g; mkdir -p /tmp/g/{etc,boot,efi/loader/entries}
    echo "ID='gentoo'" >/tmp/g/etc/os-release; echo 0123456789abcdef0123456789abcdef >/tmp/g/etc/machine-id
    m=0123456789abcdef0123456789abcdef; e=/tmp/g/efi/loader/entries/$m-6.1.2-dist.conf
    # (As in gentoo-sdboot's own, byte for byte but for the names: 2026-12-30.)
    printf '%s\n' '# Boot Loader Specification type#1 entry' \
        '# File created by /usr/lib/kernel/install.d/90-loaderentry.install (systemd 261.2)' 'title      Gentoo Linux' 'version    6.1.2-dist' "machine-id $m" 'sort-key   gentoo' \
        "options    root=UUID=1 ro console=tty0 console=ttyS0,115200n8 systemd.machine_id=$m" \
        "linux      /$m/6.1.2-dist/linux" "initrd     /$m/6.1.2-dist/initrd" >"$e"
    echo image >/tmp/g/boot/initramfs-6.1.2-dist.img
}
for p in token two-entries version link; do
    source_root
    if prep $p >/tmp/prep.txt 2>&1 && [[ $(tail -n 1 /tmp/prep.txt) != REBOOT && $(tail -n 1 /tmp/prep.txt) != AGAIN ]]; then ok "prep-$p.sh"; else no "prep-$p.sh: $(cat /tmp/prep.txt)"; fi
    GBT_ROOT=/tmp/g sh "$HERE/probe.sh" >/tmp/probe.txt || no "probe.sh"
    case $p in
    token) grep -q $'entry-token\tfile\t640' /tmp/probe.txt || no "the probe has no token" ;;
    two-entries)
        is "entries" 2 "$(grep -c $'\.conf\tfile' /tmp/probe.txt)"
        # (systemd-boot takes the lowest sort-key first.)
        is "the entry that is booted" 'sort-key   gentoo' "$(grep -h ^sort-key /tmp/g/efi/loader/entries/*.conf | LC_ALL=C sort | head -n 1)"
        is "the second entry's place" 'sort-key   gentoo-again' "$(grep ^sort-key "${e%.conf}-again.conf")" ;;
    version) grep -qx 'version    6.1.2 (Gentoo test)' "$e" || no "the version line: $(grep ^version "$e")" ;;
    link) grep -q $'img\tsymlink\t.*\tinitramfs-6.1.2-dist.img.1.old\t' /tmp/probe.txt || no "the probe has no link" ;;
    esac
    is "probe's last line" "END PROBE" "$(tail -n 1 /tmp/probe.txt)"
done
# /etc/os-release: Gentoo's own has single quotes.  Each form is let in, a like one isn't.
for p in token two-entries version link xattr; do
    for id in "ID=gentoo" 'ID="gentoo"' "ID='gentoo'"; do
        source_root; printf '%s\n' "NAME='Gentoo'" "$id" "PRETTY_NAME='Gentoo Linux'" >/tmp/g/etc/os-release
        prep $p >/tmp/prep.txt 2>&1; rc=$?
        # (xattr fails later on in this box, at the label.)
        ! grep -q "isn't Gentoo" /tmp/prep.txt && [[ $rc == 0 || $p == xattr ]] && ok "prep-$p.sh takes $id" || no "prep-$p.sh with $id: $(tail -n 1 /tmp/prep.txt)"
    done
    for id in "ID=gentoox" "ID='gentoox'" "ID_LIKE=gentoo" "ID_LIKE='gentoo'" "ID='gentoo"'"' "ID='gentoo" "ID=gentoo'"; do
        source_root; printf '%s\n' "NAME='Gentoo'" "$id" >/tmp/g/etc/os-release
        prep $p >/tmp/prep.txt 2>&1 && no "prep-$p.sh takes $id"
        [[ $(cat /tmp/prep.txt) == "prep-$p: this isn't Gentoo: refused" ]] && ok "prep-$p.sh refuses $id" || no "prep-$p.sh with $id: $(tail -n 1 /tmp/prep.txt)"
    done
done
source_root; prep xattr >/tmp/prep.txt 2>&1 && no "prep-xattr.sh passed where security.selinux can't be set" || ok "prep-xattr.sh fails where it can't: $(tail -n 1 /tmp/prep.txt)"
for p in token two-entries version link xattr; do "$HERE/prep-$p.sh" >/dev/null 2>&1 && no "prep-$p.sh ran outside Gentoo"; done

# ---- the table, on made-up records
R=/tmp/runs
rec() {  # CASE SIDE GUEST RESULT-LINE [FAIL-LINE]
    mkdir -p "$R/gbt-$2-$1/$3/logs"
    printf '%s\n' "HoltTest1 $3" ${5:+"$5"} "$4" >"$R/gbt-$2-$1/$3/report.txt"
}
load_log() {  # CASE SIDE GUEST DRACUTS NOTE [UGRDS]
    {
        [[ -z $5 ]] || echo "note: $5"
        echo "==== stage boot"
        for ((i = 0; i < $4; i++)); do echo "# dracut --force, why"; echo "chroot /mnt/bko-target sh -c 'k=\$1; dracut --force \"\$i\"' sh K I"; done
        for ((i = 0; i < ${6:-0}; i++)); do echo "# ugrd --no-rotate --kver, why"; echo "chroot /mnt/bko-target sh -c 'k=\$1; TMPDIR=\"\$d\" ugrd --no-rotate --kver \"\$k\" \"\$n\"' sh K I"; done
        echo "==== stage boot done"
    } >"$R/gbt-$2-$1/$3/logs/rebuild-load.log"
}
meta() {  # FILE TYPE XATTRS SHA256-OF-THE-LINK'S-FILE
    printf '{"boot/x": {"links": ["boot/initramfs-6.1.img"]}, "boot/initramfs-6.1.img": {"type": "%s", "xattrs": {%s}}, "boot/initramfs-6.1.img.1.old": {"type": "file", "mtime": 1, "sha256": "%s"}, "z": {}}' "$2" "${3:-}" "${4:-aa}" >"$1"
}
F="RESULT: FAIL (1)" P="RESULT: PASS" X='"user.bko-test": "676274", "security.selinux": "00"' old="Gentoo: ugrd; untested on a booted restore until"
for g in gentoo gentoo-systemd gentoo-btrfs gentoo-luks gentoo-ugrd gentoo-sdboot gentoo-uki; do rec plain fix $g "$P"; load_log plain fix $g 1 ""; done
for s in base fix; do
    rec two-entries $s gentoo-sdboot "$P"; rec version $s gentoo-sdboot "$P"
    if [[ $s == base ]]; then
        for c in link xattr; do rec $c base gentoo-ugrd "$F" "FAIL fsmeta: DIFF boot"; load_log $c base gentoo-ugrd 0 "$old" 1; done
        load_log two-entries base gentoo-sdboot 2 ""; load_log version base gentoo-sdboot 0 ""
    else
        rec link fix gentoo-ugrd "$P"; rec xattr fix gentoo-ugrd "$P"
        load_log link fix gentoo-ugrd 0 "" 1; load_log xattr fix gentoo-ugrd 0 "" 1
        load_log two-entries fix gentoo-sdboot 1 ""; load_log version fix gentoo-sdboot 1 ""
    fi
    meta $R/gbt-$s-link/gentoo-ugrd/src-meta.json symlink; meta $R/gbt-$s-xattr/gentoo-ugrd/src-meta.json file "$X"
    echo "$P" | tee "/tmp/logs/stop-$s-gentoo-uki/report.txt" >"/tmp/logs/stop-$s-gentoo-ugrd/report.txt"
done
meta $R/gbt-base-link/gentoo-ugrd/dst-meta.json file; meta $R/gbt-fix-link/gentoo-ugrd/dst-meta.json symlink "" bb
meta $R/gbt-base-xattr/gentoo-ugrd/dst-meta.json file; meta $R/gbt-fix-xattr/gentoo-ugrd/dst-meta.json file "$X"
zstd -q --rm $R/gbt-fix-xattr/gentoo-ugrd/dst-meta.json
table() { "$HERE/table.py" --runs $R --logs /tmp/logs "$@"; }
if table >/tmp/table.txt; then ok "table.py: every row ok"; else no "table.py on good records"; fi
cat /tmp/table.txt
"$HERE/gbt.sh" lane cage --list | table --steps - >/tmp/cage.txt; is "table.py --steps: cage's rows" 15 "$(($(wc -l </tmp/cage.txt) - 1))"
flip() {  # WHAT CASE KEY: a changed record is seen
    table >/tmp/flip.txt && no "table.py passes with $1"
    is "with $1, the rows that aren't ok" "$2 $3" "$(awk '/ NOT/ { print $1, ($4 == "FAIL" ? $7 : $5) }' /tmp/flip.txt)"
}
load_log two-entries fix gentoo-sdboot 2 ""; flip "two dracut runs" two-entries dracut; load_log two-entries fix gentoo-sdboot 1 ""
meta $R/gbt-fix-link/gentoo-ugrd/dst-meta.json file "" bb; flip "a link that became a file" link link
meta $R/gbt-fix-link/gentoo-ugrd/dst-meta.json symlink; flip "a link whose file was left alone" link target; meta $R/gbt-fix-link/gentoo-ugrd/dst-meta.json symlink "" bb
load_log xattr fix gentoo-ugrd 0 ""; flip "an image that ugrd didn't remake" xattr ugrd; load_log xattr fix gentoo-ugrd 0 "" 1
for g in gentoo-uki gentoo-ugrd; do
    printf '%s\n' "FAIL fsmeta: DIFF etc" "$F" >/tmp/logs/stop-fix-$g/report.txt; flip "a FAIL after fix's stop of $g" stop result; echo "$P" >/tmp/logs/stop-fix-$g/report.txt
done
cp /tmp/logs/stop-fix-gentoo-uki/mode-sweep.txt /tmp/keep; cp /tmp/logs/stop-base-gentoo-uki/mode-sweep.txt /tmp/logs/stop-fix-gentoo-uki/
flip "the base's sweep as the fix's" stop sweep; cp /tmp/keep /tmp/logs/stop-fix-gentoo-uki/mode-sweep.txt

# ---- the lanes
for l in cage copland czerny clementi common; do echo "lane $l:"; "$HERE/gbt.sh" lane $l --list | sed 's/^/  /'; done
mkdir /tmp/hosts; printf '#!/bin/sh\necho "%s"\n' "\$GBT_HOST" >/tmp/hosts/hostname; chmod +x /tmp/hosts/hostname
for h in chopin:2 cage:15; do is "gbt.sh table: ${h%:*}'s rows" "${h#*:}" "$(GBT_HOST=${h%:*} PATH=/tmp/hosts:$PATH "$HERE/gbt.sh" table | grep -c 'no run')"; done
"$HERE/gbt.sh" lane cage >/dev/null 2>/tmp/refused; is "a lane on another machine" 2 $?; cat /tmp/refused
# copland's lane on cage.  From a copy that isn't gbt-wt: a lane let in ends there, before any step.
mkdir -p /tmp/copy/testvm /tmp/copy/logs; cp -r "$HERE" /tmp/copy/testvm/gentoo-faults
on() { local h=$1; shift; GBT_HOST=$h PATH=/tmp/hosts:$PATH /tmp/copy/testvm/gentoo-faults/gbt.sh "$@" 2>&1; }
for h in cage copland; do [[ $(on $h lane copland) == "gbt: run it "* ]] && ok "lane copland may run on $h" || no "lane copland on $h"; done
for x in copland:czerny copland:chopin cage:copland czerny:cage; do
    is "lane ${x%:*} on ${x#*:}" "gbt: lane ${x%:*} runs on ${x%:*}, not on ${x#*:}" "$(on "${x#*:}" lane "${x%:*}")"
done
guests() { on "$1" check | grep -o 'gentoo-[a-z]*:' | sort -u | tr -d '\n'; }
is "check's guests on cage" gentoo-btrfs:gentoo-luks:gentoo-ugrd: "$(guests cage)"
is "check's guests on copland" gentoo-luks:gentoo-ugrd: "$(guests copland)"
rows() { on "$1" table | grep -c 'no run'; }
own=$(rows copland) other=$(rows czerny)
is "table on cage, copland's lane not started" 15 "$(rows cage)"
touch /tmp/copy/logs/lane-copland.pid
((own > 0)) && is "table on cage, copland's lane started" $((15 + own)) "$(rows cage)" || no "no rows for copland"
is "table on czerny with that file" "$other" "$(rows czerny)"

((bad == 0)) && echo "gbt-test: all ok" || echo "gbt-test: FAILED"
exit $bad
