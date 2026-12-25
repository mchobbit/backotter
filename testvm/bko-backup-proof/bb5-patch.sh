#!/usr/bin/env bash
# Patch this copy's ht1.sh for BB5's proof (bb5-live.sh): source BB5_LIVE
# before the phases run, the rebuild's --snapshot from R/bb5/snapshot when
# there is one, bb5_churn after verify's restored record, and a run that
# starts at live or faults seeded from K's state as one at backup is; and
# ht1-lib.sh's phase list.  Idempotent; each file replaced by a rename (a
# running ht1.sh keeps reading the old one).
set -euo pipefail
f=${1:?ht1.sh}
python3 - "$f" <<'PY'
import os, sys
p = sys.argv[1]; s = open(p).read(); o = s
if "BB5_LIVE" not in s:
    a = ': > "$R/report.txt"\n'
    assert s.count(a) == 1
    s = s.replace(a, '[[ -z ${BB5_LIVE:-} ]] || . "$BB5_LIVE"\n' + a)
    b = '--snapshot "latest:$SRC_MP")'
    assert s.count(b) == 1
    s = s.replace(b, '--snapshot "$(cat "$R/bb5/snapshot" 2>/dev/null || echo "latest:$SRC_MP")")')
    c = 'record "$DST_MP" "$(ht_meta_new dst)" "${BS2_FSMETA[@]}" > "$R/logs/fsmeta-dst.log" 2>&1\n'
    assert s.count(c) == 1
    i = s.index(c) + len(c)
    s = s[:i] + '        [[ -z ${BB5_LIVE:-} ]] || bb5_churn\n' + s[i:]
if "    live)    ht_seed" not in s:
    d = "    verify)  ht_seed decoy.qcow2 rescuer.qcow2 tmp/ ;;\n"
    assert s.count(d) == 1
    s = s.replace(d, d + "    live)    ht_seed share/repo/ 'dst-*.qcow2' decoy.qcow2 rescuer.qcow2 tmp/ ;;\n    faults)  ht_seed tmp/ ;;\n")
if s != o:
    t = p + ".bb5-new"
    with open(t, "w") as w:
        w.write(s)
    os.chmod(t, os.stat(p).st_mode & 0o7777)
    os.rename(t, p)
    print("patched")
else:
    print("already patched")
PY
l=$(dirname "$f")/ht1-lib.sh
grep -q 'verify|live|faults)' "$l" || sed -i 's/case $p in source|backup|rebuild|verify) ;;/case $p in source|backup|rebuild|verify|live|faults) ;;/' "$l"
grep -q 'verify|live|faults)' "$l"
