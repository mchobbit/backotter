#!/usr/bin/env bash
# rt-common.sh's tree decoder (the awk rt_nodes runs on each tree's JSON) on
# made-up trees, in every awk here: its output, and the next level's queue,
# must be the same as the decoder's with the whole tree in its window (how it
# read a tree before the window, rt-common.sh "Tokens are cut off..."), and
# with chunks of 16 bytes (every token across a chunk's end).
#
# The whole tree's output is taken from the C locale where a UTF-8 locale's is
# the same: in a UTF-8 one gawk needs time in the square of the tree's size
# for it (35 s for the trees of walk.in, 0.4 s in C; with gawk under three
# names, the test took over 15 minutes on a busy machine).  Where the two
# differ, the whole tree is decoded in the locale itself, and that output
# counts: so for names that aren't UTF-8, which gawk prints with U+FFFD in
# them.  Those are in trees of their own, small ones (raw.in, oneraw.in).
# Not tested: a tree whose only non-ASCII bytes aren't UTF-8 (each of these has
# UTF-8 ones beside them).  In a UTF-8 locale gawk matches no such string, and
# the decoder never ends (seen 2026-12-28; rt-common.sh isn't changed for it).
#
# Usage: testvm/compare/rt-decoder-test.sh [AWK...]   (default: each of
#        gawk mawk nawk "busybox awk" awk that is here, a program with two of
#        these names once; python3 makes the trees)
# Prints a line per awk, locale and mode; exits 1 if any differs (an awk
# that fails on the input must fail in every mode).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/rt-decoder-test.XXXXXX") || exit 2
trap 'rm -rf "$T"' EXIT
awk '/^cat >\$rt_decoder <<.AWK.$/ { f = 1; next } /^AWK$/ { f = 0 } f' "$HERE/rt-common.sh" >"$T/dec.awk"
grep -q 'h <= 1024' "$T/dec.awk" || { echo "rt-decoder-test: no chunk size in the decoder" >&2; exit 2; }
sed 's/h <= 1024/h <= 1e15/' "$T/dec.awk" >"$T/whole.awk"
sed 's/h <= 1024/h <= 16/' "$T/dec.awk" >"$T/c16.awk"

# Walking: trees after "\001ID<TAB>PREFIX" lines; long strings and xattr
# values (past a chunk), escapes, multibyte and non-UTF-8 names, whitespace
# runs and line breaks between tokens, nodes: null, an empty tree.
python3 -I - "$T/walk.in" "$T/one.in" "$T/raw.in" "$T/oneraw.in" <<'PY'
import json, random, sys
random.seed(20261118)
POOL = ['a', 'Z', '0', ' ', '\\"', '\\\\', '\\n', '\\u00e9', 'é', '日本', '\\t', ',', ':', '{', '}', '[', ']', '/']
def rstr(n):
    return ''.join(random.choice(POOL) for _ in range(n))
def tree(nn, raw=False):
    nodes = []
    for _ in range(nn):
        n = {"name": rstr(random.randint(1, 40)), "type": random.choice(["file", "dir", "symlink"]),
             "mode": random.choice([0, 420, 2147484141]), "size": random.choice([0, 7, 123456789012]),
             "mtime": "2026-11-18T21:%02d:%02d.%09d%s" % (random.randint(0, 59), random.randint(0, 59),
                                                         random.randint(0, 999999999), random.choice(["Z", "+01:00", "-05:30"])),
             "uid": random.randint(0, 70000), "content": None if random.random() < .5 else ["%064x" % random.getrandbits(256)],
             "extended_attributes": [{"name": "user.%s" % rstr(5), "value": rstr(random.choice([1, 300, 2500]))}
                                     for _ in range(random.choice([0, 0, 0, 2]))]}
        if n["type"] == "dir":
            n["subtree"] = "%064x" % random.getrandbits(256)
        nodes.append(n)
    b = json.dumps({"nodes": nodes}, separators=(",", ":"), ensure_ascii=False, sort_keys=random.random() < .5)
    if random.random() < .4:
        b = b.replace(',"', ',   \n  "').replace(':[', ' :\t[ ')
    b = b.encode()
    if raw:
        b = b.replace(b'"name":"', b'"name":"\xff\xfe\xc3\xa9', 1 + nn // 2)
    return b
def walk(path, sizes, raw):
    with open(path, "wb") as f:
        for t, nn in enumerate(sizes):
            f.write(b"\x01%064x\tp%d/\n" % (random.getrandbits(256), t) + tree(nn, raw) + b"\n\n")
        f.write(b"\x01%064x\tnull/\n" % random.getrandbits(256) + b'{"nodes":null}\n')
def one(path, nn, raw):
    with open(path, "wb") as f:
        f.write(tree(nn, raw) + b"\n")
walk(sys.argv[1], [0, 1, 3, 40, 200, 2, 120, 7, 60, 1], False)
one(sys.argv[2], 150, False)
walk(sys.argv[3], [1, 3, 12, 2, 8, 5, 1], True)
one(sys.argv[4], 12, True)
PY
[ -s "$T/oneraw.in" ] || { echo "rt-decoder-test: python3 made no trees" >&2; exit 2; }

if [ $# -gt 0 ]; then awks=("$@"); else
    awks=() seen="|"
    for a in gawk mawk nawk "busybox awk" awk; do
        # shellcheck disable=SC2086
        $a 'BEGIN { exit 0 }' </dev/null >/dev/null 2>&1 || continue
        # Debian's nawk and awk are links to gawk or mawk: tested already.
        p=$(command -v "${a%% *}"); p=$(readlink -f "$p" 2>/dev/null || echo "$p")${a#"${a%% *}"}
        case $seen in *"|$p|"*) echo "$a: $p, tested under its other name"; continue ;; esac
        seen="$seen$p|"; awks+=("$a")
    done
fi
[ ${#awks[@]} -gt 0 ] || { echo "rt-decoder-test: no awk here" >&2; exit 2; }
# decode V LOCALE MODE [NAME]: V's decoder (whole, dec, c16) on MODE's input in
# $a, its output, exit status and queue into o.NAME (default V).
decode() {
    local n=${4:-$1} rc
    rm -f "$T/q.$n"
    # shellcheck disable=SC2086
    LC_ALL=$2 $a -v "walk=$(case $3 in walk|raw) echo 1 ;; esac)" -v prune= -v queue="$T/q.$n" -v badfile="$T/b.$n" \
        -f "$T/$1.awk" <"$T/$3.in" >"$T/o.$n" 2>/dev/null
    rc=$?
    echo "rc=$rc" >"$T/rc.$n"; cat "$T/rc.$n" >>"$T/o.$n"
    if [ -f "$T/q.$n" ]; then cat "$T/q.$n" >>"$T/o.$n"; fi
}
same() { cmp -s "$T/o.$1" "$T/o.dec" && cmp -s "$T/o.$1" "$T/o.c16"; }   # as the decoder's, in both chunk sizes
bad=0
for a in "${awks[@]}"; do
    for mode in walk one raw oneraw; do decode whole C $mode C.$mode; done
    for loc in C en_US.UTF-8 C.UTF-8; do
        for mode in walk one raw oneraw; do
            decode dec $loc $mode; decode c16 $loc $mode
            w=C.$mode
            if [ $loc != C ] && ! same $w; then decode whole $loc $mode; w=whole; fi
            # (An awk that fails on the input, as macOS's awk on non-UTF-8 bytes in
            # a UTF-8 locale, fails in every mode, after output that differs: rt_walk
            # takes a failed decode as "can't read tree", whatever came before it.)
            if same $w; then r=PASS
            elif ! grep -qx 'rc=0' "$T/rc.$w" && ! grep -qx 'rc=0' "$T/rc.dec" && ! grep -qx 'rc=0' "$T/rc.c16"; then
                r="PASS (fails in each)"
            else r=FAIL; bad=1; fi
            echo "$r $a LC_ALL=$loc $mode ($(grep -c . "$T/o.$w") lines, $(cat "$T/rc.$w"))"
        done
    done
done
exit $bad
