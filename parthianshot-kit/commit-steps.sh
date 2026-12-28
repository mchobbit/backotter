#!/bin/bash
# commit-steps.sh FILE PREFIX : one commit per line of the file's
# combo/STEPS.tsv ("stepN.rs<TAB>group<TAB>sentence").  Doesn't push.
# SCRATCH/pipe/trailer.txt holds the attribution lines of the commits.
set -eu
f=$1 prefix=$2 P=@S@/pipe; cd /home/user/backotter
n=$(sed -E 's#/src/#-#; s#\.rs$##; s#[^A-Za-z0-9]+#-#g' <<< "$f"); d=$P/files/$n/combo
case "$(git branch --show-current)" in feat/parthianshot-*) ;; *) echo "wrong branch"; exit 1;; esac
git diff --quiet HEAD -- "$f" || { echo "uncommitted changes in $f"; exit 1; }
cmp -s "$f" "$P/base2/$f" || { echo "$f changed since the copy"; exit 1; }
last=$(tail -1 "$d/STEPS.tsv" | cut -f1); cmp "$d/$last" "$d/final.rs"
if grep -niE '^// ---- group|claude|opus|alder|birch|scratchpad|mutant' "$d/final.rs"; then echo "look at these words first (WORDS_OK=1 to go on)"; [ "${WORDS_OK-}" = 1 ]; fi
until mkdir /tmp/bko-commit.lock 2>/dev/null; do sleep 3; done; trap 'rmdir /tmp/bko-commit.lock' EXIT
for h in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do if git rev-parse -q --verify $h >/dev/null; then echo "NOT COMMITTED: $h is open"; exit 1; fi; done
while IFS=$'\t' read -r step group text; do
  cp "$d/$step" "$f"; files=("$f")
  if [ -f "$d/EXTRA.tsv" ]; then while IFS=$'\t' read -r s2 from to; do [ "$s2" = "$step" ] || continue; git ls-files --error-unmatch "$to" >/dev/null; cp "$d/$from" "$to"; files+=("$to"); done < "$d/EXTRA.tsv"; fi
  { printf '%s, %s rewritten\n\n%s\n\n' "$prefix" "$group" "$text"; cat "$P/trailer.txt"; } | git commit -q -F - -- "${files[@]}"
  echo "$(git rev-parse --short HEAD) $f $group"
done < "$d/STEPS.tsv"
