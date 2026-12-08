#!/bin/sh
# OtterGrind2's overlay (docs/design/ottergrind2.md §4.1, §10): puts the
# fuzz_api shims over holt's and rescue's private parsers, and any planted
# bugs, into a throwaway COPY.  Never into a git work tree: the overlay and
# the plants must never reach a commit (the guard below refuses them).
#
#   apply.sh [--from SRC] DEST [--plant NAME]...
#       --from SRC   first copy SRC's holt/, rescue/ and testvm/og2/ into DEST
#                    (rsync, without target/ dirs); SRC defaults to nothing,
#                    DEST must then hold a copy already
#       --plant NAME apply testvm/og2/plants/NAME.diff (OG2-PLANT) after
#                    the overlay
#   apply.sh --guard DIR
#       exit 1 when DIR's holt/ or rescue/ holds OG2-OVERLAY or OG2-PLANT
#       (preflight --og2 and og2 dispatch refuse such a tree)
#
# Exit: 0 done, 1 refused (a guard hit, DEST in a git work tree, DEST
# overlaid already, a plant that does not apply), 2 bad arguments.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
og2=$(dirname "$here")

usage() {
    sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

guard() {
    hits=$(grep -rlE 'OG2-(OVERLAY|PLANT)' "$1/holt" "$1/rescue" 2>/dev/null \
        | grep -v '/target/' || true)
    if [ -n "$hits" ]; then
        echo "og2 overlay guard: $1 holds an overlay or a plant:" >&2
        echo "$hits" | sed 's/^/  /' >&2
        return 1
    fi
    return 0
}

[ $# -ge 1 ] || usage
if [ "$1" = "--guard" ]; then
    [ $# -eq 2 ] || usage
    guard "$2"
    exit $?
fi

from=
if [ "$1" = "--from" ]; then
    [ $# -ge 3 ] || usage
    from=$2
    shift 2
fi
dest=$1
shift
plants=
while [ $# -gt 0 ]; do
    case $1 in
        --plant)
            [ $# -ge 2 ] || usage
            [ -f "$og2/plants/$2.diff" ] || { echo "apply.sh: no plant $2 ($og2/plants/$2.diff)" >&2; exit 2; }
            plants="$plants $2"
            shift 2
            ;;
        *) usage ;;
    esac
done

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
if git -C "$dest" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "apply.sh: $dest is inside a git work tree: the overlay goes to copies only" >&2
    exit 1
fi

if [ -n "$from" ]; then
    from=$(cd "$from" && pwd)
    for d in holt rescue testvm/og2; do
        [ -d "$from/$d" ] || { echo "apply.sh: $from has no $d" >&2; exit 2; }
        mkdir -p "$dest/$d"
        rsync -a --delete --exclude /target/ --exclude '__pycache__/' \
            "$from/$d/" "$dest/$d/"
    done
fi

for d in holt/src rescue/src; do
    [ -d "$dest/$d" ] || { echo "apply.sh: $dest has no $d" >&2; exit 2; }
done
if ! guard "$dest" 2>/dev/null; then
    echo "apply.sh: $dest is overlaid or planted already; make a fresh copy (--from)" >&2
    exit 1
fi

cp "$og2/overlay/holt/fuzz_api.rs" "$dest/holt/src/fuzz_api.rs"
cp "$og2/overlay/rescue/fuzz_api.rs" "$dest/rescue/src/fuzz_api.rs"
grep -v '^#' "$og2/overlay/APPEND" | while IFS='	' read -r file line; do
    [ -n "$file" ] || continue
    [ -f "$dest/$file" ] || { echo "apply.sh: $dest has no $file" >&2; exit 1; }
    case $line in
        *OG2-OVERLAY*) ;;
        *) echo "apply.sh: APPEND line without the marker: $line" >&2; exit 1 ;;
    esac
    printf '%s\n' "$line" >>"$dest/$file"
done

for p in $plants; do
    if ! grep -q 'OG2-PLANT' "$og2/plants/$p.diff"; then
        echo "apply.sh: plant $p carries no OG2-PLANT marker" >&2
        exit 1
    fi
    if ! patch -p1 -s --forward -d "$dest" <"$og2/plants/$p.diff"; then
        echo "apply.sh: plant $p does not apply to $dest" >&2
        exit 1
    fi
done
echo "apply.sh: $dest overlaid${plants:+, planted:$plants}"
