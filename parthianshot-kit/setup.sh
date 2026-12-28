#!/bin/bash
# setup.sh SCRATCH: lay the kit out in SCRATCH/pipe, with a clean copy of the
# checked-out commit as the base.  Run it in the repository's root.
set -eu
S=$(realpath "$1"); K=$(dirname "$(realpath "$0")")
mkdir -p "$S/pipe/base2" "$S/pipe/files"
git archive HEAD | tar x -C "$S/pipe/base2"
for f in pipeline.js RULES.md commit-steps.sh; do sed "s#@S@#$S#g" "$K/$f" > "$S/pipe/$f"; done
chmod +x "$S/pipe/commit-steps.sh"; cp "$K/show.py" "$S/"
if [ -d "$K/example-cmp" ]; then cp -r "$K/example-cmp" "$S/pipe/"; fi
