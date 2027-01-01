#!/usr/bin/env bash
# state.sh on a host, with the image's own bko-holt (base) and then with the
# build of this copy (fix): docs/design/holt-source-state-test.md.  Its logs
# are in this copy's logs-base and logs-fix.
#   state-both.sh        both runs; "end" when they are done
#   state-both.sh table  what they said
set -uo pipefail
WT=$(cd "$(dirname "$0")/../../.." && pwd) || exit 2
HOLT=$WT/holt/target/x86_64-unknown-linux-musl/release/bko-holt
SPIKE=$WT/testvm/realworld/stacks-spike

if [[ ${1:-} == table ]]; then
    for s in base fix; do
        echo "== $s"
        grep -E '^(ok|NOT|state:) |good state|holt source close didn' "$WT/logs-$s/script.out"
        grep -oE '"(all_same|script_rc|clean_poweroff)": [a-z0-9]+' "$WT/logs-$s/result.json"
    done
    exit 0
fi
[[ -x $HOLT ]] || { echo "no $HOLT: build it first"; exit 2; }
cd ~/backotter-work || exit 2
echo "pid $$"
for s in base fix; do
    own=()
    [[ $s == base ]] || own=(--holt "$HOLT")
    WEAR_TAG=stickstacks:state:$s ./cmp-run.sh --reserve 5 7 \
        python3 "$SPIKE.py" --guest void-zbm-enc --script "$SPIKE/state.sh" --no-save --tag "$s" \
        --logs "$WT/logs-$s" ${own[@]+"${own[@]}"}
    echo "$s: exit $?"
done
echo end
