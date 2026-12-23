#!/usr/bin/env bash
# GuestTest2's probe of Qubes OS (contract 2.1 step 4; docs/design/qubes.md): dom0 has no network, so
# no SSH.  make-qubes.sh --check-only boots the guest on a throwaway overlay (QEMU's -snapshot, in
# reserved RAM) with qubes/qubes-drive.py typing the LUKS passphrase on the serial console, and
# bko-qubes-check.service's lines there must end in BKO-QUBES-CHECK DONE PASS; then make-qubes.sh --check
# (the pinned release against the mirror's newest stable 4.x).  It runs in a copy directory in RAM
# (links to the guest's disk and secrets, a copy of its OVMF variables), where its logs go too: the
# guest's own folder is only read.  probe-qubes.sh GUEST OUT writes OUT/hook-probe.out (=== cmd probe, ok
# or what failed; === cmd update-check, "exit N" and its last line; === end), OUT/check.log, OUT/check.txt
# (the BKO-QUBES lines), OUT/check-boot-serial.log (not serial.log: the log sweep leaves Xen's and dom0's
# console alone), OUT/update-check.log and OUT/result.json, the guest's passphrase and password taken out
# of each.  --check's exit 10 or 11 is a note of need image:current, never a FAIL; nor is a check that
# couldn't run (a SKIP).  A host that can't run Xen nested (no kvm_amd nested=1) writes no hook-probe.out:
# a harness fault, not the guest's.
set -u
G=$1 OUT=$2
here=$(dirname "$(realpath "$0")")
TV=$(dirname "$(dirname "$here")")
W=${BKO_WORK:-$HOME/backotter-work}
gdir=$W/vms/$G
# PROBE_RAM, PROBE_NESTED: tests only
if [[ $(cat "${PROBE_NESTED:-/sys/module/kvm_amd/parameters/nested}" 2>/dev/null) != [1Y] ]]; then
    echo "probe-qubes.sh: this host has no kvm_amd nested=1 (Xen runs nested, with QEMU's amd-iommu)" >&2; exit 2
fi
R=$(mktemp -d "${PROBE_RAM:-/mnt/bko-ram}/t2-guest-probe.XXXXXX") || exit 2
printf '{"pid": %d, "work": "%s"}\n' "$$" "$(realpath "$W")" > "$R/owner.json"   # for preflight's sweep, after a KILL
trap 'trap "" TERM INT HUP; rm -rf "$R"' EXIT
trap 'exit 143' TERM INT HUP
t0=$SECONDS
d=$R/check
mkdir -p "$d"
for f in "$G.qcow2" console-passphrase root-password; do ln -s "$(realpath "$gdir/$f")" "$d/$f"; done
install -m 600 "$gdir/uefi-vars.fd" "$d/uefi-vars.fd"
TMPDIR=$R "$TV/make-qubes.sh" --check-only "$G" "$d" > "$OUT/check.log" 2>&1
rc=$?
"$TV/make-qubes.sh" --check > "$OUT/update-check.log" 2>&1
crc=$?
for f in "$d"/check.txt "$d"/check-boot-serial.log "$d"/failed-screen.png "$d"/check-*.png; do
    if [[ -f $f ]]; then cp "$f" "$OUT/"; fi
done
# Nothing prints the passphrase or the password; should anything ever, it isn't kept.
python3 -I - "$d" "$OUT" <<'PY'
import os, sys
d, out = sys.argv[1:]
for name in ("console-passphrase", "root-password"):
    try:
        with open(os.path.join(d, name), "rb") as f:
            secret = f.read().strip()
    except OSError:
        continue
    for log in ("check.log", "check.txt", "check-boot-serial.log"):
        p = os.path.join(out, log)
        if secret and os.path.isfile(p):
            with open(p, "rb") as f:
                t = f.read()
            if secret in t:
                with open(p, "wb") as f:
                    f.write(t.replace(secret, b"<" + name.encode() + b">"))
PY
{ echo "=== cmd probe"
  if [[ $rc -eq 0 ]] && grep -q '^BKO-QUBES-CHECK DONE PASS' "$OUT/check.txt" 2>/dev/null; then
      echo ok
  else
      echo "make-qubes.sh --check-only exit $rc, $(grep -m 1 -o 'BKO-QUBES-CHECK DONE [A-Z]*' "$OUT/check.txt" 2>/dev/null || echo 'no BKO-QUBES-CHECK DONE')"
      grep -E '^BKO-QUBES-CHECK [^ ]+ FAIL' "$OUT/check.txt" 2>/dev/null | grep -v '^BKO-QUBES-CHECK DONE' | head -n 10 | cut -c1-200
      grep -E '^(make-qubes|qubes-drive): ' "$OUT/check.log" 2>/dev/null | tail -n 1 | cut -c1-300
  fi
  echo "=== cmd update-check"
  echo "exit $crc"
  grep -v '^[[:space:]]*$' "$OUT/update-check.log" | tail -n 1 | cut -c1-300
  echo "=== end"; } > "$OUT/hook-probe.out"
python3 -I - "$OUT/result.json" "$G" $((SECONDS - t0)) <<'PY'
import json, sys
json.dump({"guest": sys.argv[2], "mode": "console", "rc": 0, "phase": "done", "wall_s": int(sys.argv[3])}, open(sys.argv[1], "w"))
PY
