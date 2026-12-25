#!/usr/bin/env bash
# Judges a cell of cell.sh once more, from its records alone, by the bko-mondo and
# the documents of today.  Nothing is restored, and nothing of the cell is changed.
#
#   rejudge.sh DIR NAME [FROM]   DIR is what cell.sh left; the new judgement goes to
#                            DIR/NAME, which must not be there.  FROM is an earlier
#                            one, by the same bko-mondo: its layout is taken, and only
#                            judge.py judges anew
#
# CODE and BIN are as for cell.sh.  It counts only if the layout that is made today of
# the backup's records is the one that was restored: `layout-same` in DIR/NAME says so.
# Only bko-mondo's own `mondo` block may differ, which bko-holt doesn't read.
#
# The records of all the media are in one directory, without most of the sets.  Empty
# sets take their places: `layout` reads only the small files that cut.py wanted too,
# and those sets are there.
set -eu -o pipefail
D=$(cd "$1" && pwd) N=$2 FROM=${3:-} HERE=$(cd "$(dirname "$0")" && pwd) T=$(cd "$(dirname "$0")/.." && pwd)
CODE=${CODE:-$(dirname "$T")/code}; BIN=${BIN:-$(dirname "$CODE")/bin}

# lzop, where the guest had to lend its own: bko-mondo looks in /usr/local/bin too, and
# in a mount namespace of this script's own it is there.
if [[ -z $FROM && -d $D/lzop && -z ${LENT:-} ]]; then
    LENT=$(mktemp -d)
    cp "$D/lzop/lzop" "$LENT/lzop.real"; cp "$D/lzop/liblzo2.so.2" "$LENT/"
    printf '#!/bin/sh\nLD_LIBRARY_PATH=/usr/local/bin exec /usr/local/bin/lzop.real "$@"\n' > "$LENT/lzop"; chmod 755 "$LENT"/lzop*
    export LENT
    # shellcheck disable=SC2016  # the inner shell's
    unshare -rm sh -c 'mount --bind "$LENT" /usr/local/bin && exec "$0" "$@"' "$0" "$@" && rc=0 || rc=$?
    rm -f "$LENT"/{lzop,lzop.real,liblzo2.so.2}; rmdir "$LENT"
    exit "$rc"
fi

G=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["guest"])' "$D/result.json")
O=$D/$N; mkdir "$O"

# Today's layout, and what it is worth beside the source's dump.
layout() {
    M=$(mktemp -d); trap 'rm -rf "${M:?}"' EXIT
    cp -r "$D/medium/." "$M/"
    rm -f "$M/archives/NOT-THE-LAST"; echo 1 > "$M/archives/THIS-CD-NUMBER"
    for f in "$M"/archives/filelist.*; do
        n=${f##*.}
        [[ $n == *[!0-9]* || -n $(compgen -G "$M/archives/$n.afio*" || compgen -G "$M/archives/$n.star*") ]] || gzip < /dev/null > "$M/archives/$n.afio.gz"
    done

    "$BIN/bko-mondo" layout --media "$M" --output "$O/layout.json" > "$O/layout.txt" 2>&1 || true
    [[ -s $O/layout.json ]] || { echo "$G: no layout: $(tail -n 1 "$O/layout.txt")"; exit 1; }
    # (It ends with 4, as points are open.)
    token=$({ "$BIN/bko-mondo" layout --check "$O/layout.json" --media "$M" --json || true; } | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["token"])')
    "$BIN/bko-mondo" layout --accept "$O/layout.json" --media "$M" --hash "$token" > "$O/accept.txt" 2>&1 || { echo "$G: not accepted: $(tail -n 1 "$O/accept.txt")"; exit 1; }
    python3 -I - "$D/layout.json" "$O/layout.json" <<'P' > "$O/layout-same" || true
import json, sys
a, b = (json.load(open(f)) for f in sys.argv[1:])
def differ(a, b, at=""):
    if type(a) is type(b) and isinstance(a, (dict, list)):
        keys = sorted(a.keys() | b.keys()) if isinstance(a, dict) else range(max(len(a), len(b)))
        for k in keys:
            x, y = ((v.get(k) if isinstance(v, dict) else v[k] if k < len(v) else None) for v in (a, b))
            yield from differ(x, y, f"{at}.{k}")
    elif a != b:
        yield f"{at[1:]}: {json.dumps(a)[:200]} -> {json.dumps(b)[:200]}"
a.pop("mondo"), b.pop("mondo")
all_ = list(differ(a, b))
print("\n".join(all_) or "the same, but for the mondo block")
sys.exit(bool(all_))
P
    mkdir "$O/judge"
    python3 -I -B "$CODE/mondo/tests/fixtures/layout/cut.py" "$M" "$O/judge/$G" > "$O/cut.log" 2>&1 || { echo "$G: cut.py: $(tail -n 1 "$O/cut.log")"; exit 1; }
    cp "$D/src-dump.json" "$O/judge/$G/dump.json"
    BKO_MONDO_JUDGE=$O/judge "$BIN/mondo-judge" judge_these --ignored --nocapture > "$O/guesses.txt" 2>&1 || true
}

if [[ -n $FROM ]]; then
    [[ $(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["code"])' "$D/$FROM/result.json") == "$(cat "$CODE/TREE")" ]] ||
        { echo "$G: $FROM is of another bko-mondo than CODE"; exit 1; }
    cp "$D/$FROM"/{layout.json,layout-same,guesses.txt} "$O/"
else
    layout
fi

# The records that the judge wants beside today's layout.
for f in "$D"/{src,dst}-{dump.json,meta.json.gz,volumes.json.gz,state.txt,changed,df} "$D"/{by-hand,backup-start,media,medium,restore,fit,took.tsv,mib,ram-mib}; do
    [[ ! -e $f ]] || ln -s "../${f##*/}" "$O/"
done
# The cells of stage 2 are from before some of these.
earlier=(); [[ -e $D/by-hand ]] || earlier=(earlier)
rc=0; python3 -I -B "$HERE/judge.py" cell "$O" "$T" "$G" "${earlier[@]}" > "$O/comparison.txt" || rc=$?
case $rc in 0) word=PASS ;; 3) word=SILENT ;; 4) word=COMPARE ;; *) word=HARNESS ;; esac
[[ $word != PASS ]] || grep -q "^the same" "$O/layout-same" || word="PASS, but not of this layout"
python3 -I - "$D/result.json" <<'P' > "$O/args"
import json, sys
r = json.load(open(sys.argv[1]))
print(r["host"], r["mondoarchive"], sep="\n")
P
{ read -r host; read -r options; } < "$O/args"; rm "$O/args"
python3 -I -B "$HERE/judge.py" result "$O" "$G" "$word" rejudged "$(grep -E '^(HARNESS|SILENT|COMPARE)' "$O/comparison.txt" | head -n 1 | cut -c1-300)" "$host" "$options" "$CODE"
echo "$G: $word; layout: $(head -n 1 "$O/layout-same" | cut -c1-200)"
