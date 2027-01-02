#!/usr/bin/env bash
# rt-common.sh's tree decoder (the awk rt_nodes runs on each tree's JSON) and
# what calls it, on made-up trees, in every awk here:
#
#   chunks   the decoder's output, and the next level's queue, must be the same
#            as with the whole tree in its window (how it read a tree before
#            the window, rt-common.sh "Tokens are cut off..."), and with chunks
#            of 16 bytes (every token across a chunk's end)
#   bytes    a tree whose only non-ASCII bytes aren't UTF-8 gives its one line,
#            the bytes as they are (in a UTF-8 locale gawk matches no such
#            string, and the decoder printed lines for ever, seen 2026-12-28)
#   cut      a small tree cut at each of its bytes must end the decoder with an
#            error, never as a whole tree, and never go on without end
#   odd      a tree that isn't cut but isn't one either must end it so too
#   LOCALE   rt-common.sh's own functions, with a restic that gives made-up
#            trees, in a caller of that locale: rt_tree and rt_nodes must print
#            what they print in the C locale; a tree cut short, below PATH or
#            on the way to it, must fail rt_nodes, rt_path_nodes and any
#            rt_node_diff of what they printed
#
# The decoder runs with LC_ALL=C whatever the caller's locale is, so the others
# run in C alone (gawk took time in the square of the tree's size in a UTF-8
# one); that rt-common.sh sets it is what the last one tests.
#
# Usage: testvm/compare/rt-decoder-test.sh [AWK...]   (default: each of
#        gawk mawk nawk "busybox awk" awk that is here, a program with two of
#        these names once; python3 makes the trees)
# Prints a line per awk and test; exits 1 if any fails.  (What an awk itself
# says on stderr is no failure: gawk --traditional warns of a "\{".)
# Each awk may use 20 s of processor time (not of the clock: the machine may be
# busy), print 2 MB and write files of 4 MB, far more than any needs, so a
# decoder that doesn't end is a FAIL soon and doesn't fill the disk.
set -u
export LC_ALL=C   # in a UTF-8 locale macOS's grep stops at bytes that aren't; each LOCALE case sets its own
HERE=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/rt-decoder-test.XXXXXX") || exit 2
trap 'rm -rf "$T"' EXIT
ulimit -t 20
ulimit -f 4096
MAX=2000000
awk '/^cat >\$rt_decoder <<.AWK.$/ { f = 1; next } /^AWK$/ { f = 0 } f' "$HERE/rt-common.sh" >"$T/dec.awk"
grep -q 'h <= 1024' "$T/dec.awk" || { echo "rt-decoder-test: no chunk size in the decoder" >&2; exit 2; }
sed 's/h <= 1024/h <= 1e15/' "$T/dec.awk" >"$T/whole.awk"
sed 's/h <= 1024/h <= 16/' "$T/dec.awk" >"$T/c16.awk"

# Walking: trees after "\001ID<TAB>PREFIX" lines; long strings and xattr
# values (past a chunk), escapes, multibyte and non-UTF-8 names, whitespace
# runs and line breaks between tokens, nodes: null, an empty tree.
# And repositories, REPO/ID a tree's bytes: "good", a root with "src" on it and
# trees like those above; "low", with the last tree below src cut in a string;
# "top", with the root cut between two tokens, after src's own node; "mid",
# nine trees below src, the second cut and the third larger than a pipe holds,
# so that its writer fails too, after the decoder has ended at the second.
python3 -I - "$T" <<'PY'
import json, os, random, sys
T = sys.argv[1]
random.seed(20261118)
POOL = ['a', 'Z', '0', ' ', '\\"', '\\\\', '\\n', '\\u00e9', 'é', '日本', '\\t', ',', ':', '{', '}', '[', ']', '/']
def rstr(n):
    return ''.join(random.choice(POOL) for _ in range(n))
def hexid():
    return "%064x" % random.getrandbits(256)
def tree(nn, raw=False, subtree=hexid):
    nodes = []
    for _ in range(nn):
        n = {"name": rstr(random.randint(1, 40)), "type": random.choice(["file", "dir", "symlink"]),
             "mode": random.choice([0, 420, 2147484141]), "size": random.choice([0, 7, 123456789012]),
             "mtime": "2026-11-18T21:%02d:%02d.%09d%s" % (random.randint(0, 59), random.randint(0, 59),
                                                         random.randint(0, 999999999), random.choice(["Z", "+01:00", "-05:30"])),
             "uid": random.randint(0, 70000), "content": None if random.random() < .5 else [hexid()],
             "extended_attributes": [{"name": "user.%s" % rstr(5), "value": rstr(random.choice([1, 300, 2500]))}
                                     for _ in range(random.choice([0, 0, 0, 2]))]}
        if n["type"] == "dir":
            n["subtree"] = subtree()
        nodes.append(n)
    b = json.dumps({"nodes": nodes}, separators=(",", ":"), ensure_ascii=False, sort_keys=random.random() < .5)
    if random.random() < .4:
        b = b.replace(',"', ',   \n  "').replace(':[', ' :\t[ ')
    b = b.encode()
    if raw:
        b = b.replace(b'"name":"', b'"name":"\xff\xfe\xc3\xa9', 1 + nn // 2)
    return b
def put(name, b):
    with open(os.path.join(T, name), "wb") as f:
        f.write(b)
def walk(name, sizes, raw):
    put(name, b"".join(b"\x01%s\tp%d/\n" % (hexid().encode(), t) + tree(nn, raw) + b"\n\n" for t, nn in enumerate(sizes))
        + b"\x01%s\tnull/\n" % hexid().encode() + b'{"nodes":null}\n')
walk("walk.in", [0, 1, 3, 40, 200, 2, 120, 7, 60, 1], False)
put("one.in", tree(150) + b"\n")
walk("raw.in", [1, 3, 12, 2, 8, 5, 1], True)
put("oneraw.in", tree(12, True) + b"\n")
ONLY = b'{"nodes":[{"name":"\xff\xfeabc","type":"file"}]}'
put("bytes.in", ONLY + b"\n")
put("bytes.want", b'\xff\xfeabc\t-\ttype="file"\n')
put("cut.in", b'{"nodes":[{"name":"\xc3\xa9\xff","uid":7,"content":["ab"],"subtree":"cd","x":[{"name":"n","value":null}]},{"name":"b\\""}]}')

ids = ["%064x" % n for n in range(1, 9)]                     # the trees below src, but its own
left = [("e" * 64)] * 3 + ids[::-1]                            # the empty tree, once these are used up
def sub():
    return left.pop() if len(left) > 1 else left[0]
trees = {"b" * 64: tree(12, True, sub), "e" * 64: b'{"nodes":[]}'}
for n, i in enumerate(ids):
    trees[i] = ONLY if n == 3 else tree(random.randint(1, 30), n % 3 == 1, sub)
last = "f" * 64
trees[last] = ONLY
trees["b" * 64] = trees["b" * 64].rstrip()[:-2] + b',{"name":"last","type":"dir","subtree":"%s"}]}' % last.encode()
root = b'{"nodes":[{"name":"src","type":"dir","mode":2147484141,"subtree":"%s"},{"name":"zz","type":"file"}]}' % (b"b" * 64)
trees["a" * 64] = root
for repo, cut, off in (("good", None, 0), ("low", last, 5), ("top", "a" * 64, 9)):
    os.mkdir(os.path.join(T, repo))
    for i, b in trees.items():
        put(os.path.join(repo, i), b[:-off] if i == cut else b)

os.mkdir(os.path.join(T, "mid"))
ids = ["%064x" % n for n in range(0xc1, 0xca)]
put("mid/" + "a" * 64, root)
put("mid/" + "b" * 64, b'{"nodes":[%s]}' % b",".join(b'{"name":"d%d","type":"dir","subtree":"%s"}' % (n, i.encode())
                                                     for n, i in enumerate(ids)))
for n, i in enumerate(ids):
    put("mid/" + i, ONLY[:-5] if n == 1 else b'{"nodes":[%s]}' % b",".join([ONLY[10:-2]] * 20000) if n == 2 else ONLY)
PY
[ -s "$T/top/$(printf '%064d' 0 | tr 0 a)" ] || { echo "rt-decoder-test: python3 made no trees" >&2; exit 2; }
cat >"$T/restic" <<'SH'
#!/bin/sh
# -r REPO ... snapshots | cat blob ID
case " $* " in
    *" snapshots "*) echo "[{\"time\":\"x\",\"tree\":\"$(printf '%064d' 0 | tr 0 a)\"}]" ;;
    *" cat blob "*) r=$2; for i; do :; done; cat "$r/$i" ;;
    *) exit 1 ;;
esac
SH
chmod +x "$T/restic"
# What a caller does with rt-common.sh, in the locale this is started in: the
# listings, exit statuses and messages into $3.*.
cat >"$T/caller.sh" <<'SH'
# RT-COMMON AWK OUT TESTDIR MAX
T=$4 o=$3 max=$5
. "$1"
rt_awk=$2 RT_JOBS=3        # (after it: it picks an awk itself)
lim() { head -c $max; }
tree() { rt_blob() { cat "$3"; }; rt_tree - - "$T/$1.in"; echo "rc=$?"; }
for m in one oneraw bytes; do (tree $m) 2>>$o.err; done | lim >$o.trees
st() { n=$1; shift; { "$@"; echo $? >$o.$n.rc; } 2>$o.$n.err | lim >$o.$n; }
for r in good low mid top; do
    st $r rt_nodes $T/restic $T/$r /src
    st $r-path rt_path_nodes $T/restic $T/$r /src/last
done
# Each cut listing against itself: two tools' listings cut at the same place.
for r in good low mid top good-path top-path; do st $r-diff rt_node_diff $o.$r $o.$r; done
printf 'x\t~k=\377\376\n' >$o.t1; printf 'x\t~k=\377\375\n' >$o.t2
st tilde rt_node_diff $o.t1 $o.t2
SH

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
locs=(C)
for loc in en_US.UTF-8 C.UTF-8; do
    # shellcheck disable=SC2016
    if [ "$(LC_ALL=$loc "$BASH" -c 'x=é; echo ${#x}' 2>/dev/null)" = 1 ]; then locs+=("$loc")
    else echo "$loc: no such locale here, not tested"; fi
done

bad=0
say() {  # OK TITLE: OK is empty for a FAIL
    if [ -n "$1" ]; then echo "PASS $a $2"; else echo "FAIL $a $2"; bad=1; fi
}
# decode V MODE: V's decoder (whole, dec, c16) on MODE's input in $a, its
# output, exit status and queue into o.V.
decode() {
    rm -f "$T/q.$1" "$T/b.$1"
    # shellcheck disable=SC2086
    { LC_ALL=C $a -v "walk=$(case $2 in walk|raw) echo 1 ;; esac)" -v prune= -v queue="$T/q.$1" -v badfile="$T/b.$1" \
        -f "$T/$1.awk" <"$T/$2.in" 2>/dev/null; echo "rc=$?" >"$T/rc.$1"; } | head -c $MAX >"$T/o.$1"
    cat "$T/rc.$1" >>"$T/o.$1"
    if [ -f "$T/q.$1" ]; then cat "$T/q.$1" >>"$T/o.$1"; fi
}
rc() { cat "$T/l.$1.rc" 2>/dev/null; }
for a in "${awks[@]}"; do
    for mode in walk one raw oneraw; do
        for v in whole dec c16; do decode $v $mode; done
        ok=""; cmp -s "$T/o.whole" "$T/o.dec" && cmp -s "$T/o.whole" "$T/o.c16" && grep -qx rc=0 "$T/rc.whole" && ok=1
        say "$ok" "chunks: $mode ($(grep -c . "$T/o.whole") lines, $(cat "$T/rc.whole"))"
    done
    decode dec bytes
    ok=""; { cat "$T/bytes.want"; echo rc=0; } | cmp -s - "$T/o.dec" && ok=1
    say "$ok" "bytes ($(grep -c . "$T/o.dec") lines, $(cat "$T/rc.dec"))"

    n=$(wc -c <"$T/cut.in" | tr -d ' ') i=0 wrong=""
    while [ "$i" -le "$n" ]; do
        # shellcheck disable=SC2086
        head -c "$i" "$T/cut.in" | { LC_ALL=C $a -f "$T/dec.awk" 2>"$T/e"; echo $? >"$T/rc.cut"; } | head -c 100000 >"$T/o.cut"
        if [ "$i" = "$n" ]; then [ "$(<"$T/rc.cut")" = 0 ] && ! grep -q '^rt_' "$T/e" && [ "$(grep -c . "$T/o.cut")" = 2 ]
        else [ "$(<"$T/rc.cut")" = 1 ] && [[ $(<"$T/e") == *"the decoder stops"* ]]; fi || { wrong=$i; break; }
        i=$((i + 1))
    done
    if [ -z "$wrong" ]; then say 1 "cut at each of its $n bytes"
    else say "" "cut at byte $wrong of $n (no further): exit $(cat "$T/rc.cut"), $(grep -c . "$T/o.cut") lines"; fi

    wrong=""
    for t in '' '{"nodes"}' '{"nodes":7}' '{"nodes":[]' '{"nodes":[]}]' '{"nodes":[{"name":"a\\"b"}]}' '{"nodes":[{"name" "a"}]}' \
        '{"nodes":[{"x":{"y" 1}}]}' '{"nodes":["a"]}' '{"nodes":nul}' '{"nodes":null'; do
        # shellcheck disable=SC2086
        printf '%s\n' "$t" | { LC_ALL=C $a -f "$T/dec.awk" 2>"$T/e"; echo $? >"$T/rc.cut"; } | head -c 100000 >/dev/null
        [ "$(<"$T/rc.cut")" = 1 ] && [[ $(<"$T/e") == *"the decoder stops"* ]] || wrong="$wrong $t"
    done
    if [ -z "$wrong" ]; then say 1 "odd trees"; else say "" "odd trees, taken for good ones:$wrong"; fi

    for loc in "${locs[@]}"; do
        rm -f "$T"/l.*; mkdir -p "$T/tmp"
        RT_TMP="$T/tmp" LC_ALL=$loc "$BASH" "$T/caller.sh" "$HERE/rt-common.sh" "$a" "$T/l" "$T" $MAX >"$T/l.out" 2>&1 </dev/null
        if [ "$loc" = C ]; then
            for f in trees good good-path; do cp "$T/l.$f" "$T/C.$f"; done
        fi
        ok=""; cmp -s "$T/l.trees" "$T/C.trees" && [ "$(grep -c '^rc=0$' "$T/l.trees")" = 3 ] && ! grep -q '^rt_' "$T/l.err" &&
            grep -qxF "$(cat "$T/bytes.want")" "$T/l.trees" && ok=1
        say "$ok" "LC_ALL=$loc rt_tree ($(grep -c . "$T/l.trees") lines)"
        ok=""; [ "$(rc good) $(rc good-path) $(rc good-diff) $(rc good-path-diff)" = "0 0 0 0" ] && ! grep -q '^rt_' "$T/l.good.err" &&
            cmp -s "$T/l.good" "$T/C.good" && cmp -s "$T/l.good-path" "$T/C.good-path" &&
            [ "$(grep -c . "$T/l.good-path")" = 2 ] && [ "$(grep -c . "$T/l.good")" -gt 60 ] && ok=1
        say "$ok" "LC_ALL=$loc rt_nodes, rt_path_nodes ($(grep -c . "$T/l.good") lines)"
        # "low": all but the last tree listed, and the line that says so.
        ok=""; [ "$(rc low) $(rc low-diff)" = "1 1" ] && grep -q "can't read tree ffff" "$T/l.low.err" &&
            [ "$(tail -n 1 "$T/l.low")" = "$(printf '"unread"\ttree=%s\trepo=%s' "$(printf '%064d' 0 | tr 0 f)" "$T/low")" ] &&
            grep -q 'not a whole listing' "$T/l.low-diff" && ok=1
        say "$ok" "LC_ALL=$loc a cut tree below PATH fails (rt_nodes $(rc low), rt_node_diff $(rc low-diff))"
        # "mid": the cut tree is named, not the good one after it.
        ok=""; c2=$(printf '%062dc2' 0)
        [ "$(rc mid) $(rc mid-diff)" = "1 1" ] && grep -q "can't read tree $c2" "$T/l.mid.err" &&
            [ "$(tail -n 1 "$T/l.mid")" = "$(printf '"unread"\ttree=%s\trepo=%s' "$c2" "$T/mid")" ] && ok=1
        say "$ok" "LC_ALL=$loc a cut tree with a large one after it is the one named (rt_nodes $(rc mid))"
        # "top": nothing listed, though the cut comes after src's node.
        ok=""; [ "$(rc top) $(rc top-path) $(rc top-diff) $(rc top-path-diff)" = "1 1 1 1" ] && [ ! -s "$T/l.top" ] &&
            grep -q "can't read tree aaaa" "$T/l.top.err" && ok=1
        say "$ok" "LC_ALL=$loc a cut tree on the way to PATH fails (rt_nodes $(rc top), rt_path_nodes $(rc top-path), rt_node_diff $(rc top-diff))"
        ok=""; [ "$(rc tilde)" = 0 ] && grep -q '(not a check)' "$T/l.tilde" && ok=1
        say "$ok" "LC_ALL=$loc rt_node_diff leaves a ~key out, its bytes not UTF-8"
    done
done
exit $bad
