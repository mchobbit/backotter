#!/usr/bin/env bash
# Install (or remove) bko-ksm, always-on kernel same-page merging for the QEMU
# guests, on farm hosts, from the Mac at the repo root (testvm/ksm/README.md).
# Idempotent: run it again after changing a file here and it reinstalls.
# Turning KSM on is live and harmless to running guests.
#
#   testvm/ksm/ksm-setup.sh [--dry-run] [HOST...]
#   testvm/ksm/ksm-setup.sh [--dry-run] --uninstall HOST...
#
# HOST default: every enabled amd64 host in testvm/hosts.json.
#
# Install, on each HOST (sudo -n):
#   1. /usr/local/sbin/bko-ksm, /etc/systemd/system/bko-ksm.service, and
#      /etc/default/bko-ksm (only when missing, so a host's own tuning stays).
#   2. ksmtuned.service stopped and masked when the host has it (Debian's
#      qemu-system recommends it; it sets run=0 whenever free memory is over
#      20%, which is nearly always on the farm).  ksm.service stays.
#   3. bko-ksm.service enabled and started (run=1), then "bko-ksm status 5".
#
# --uninstall: stops and disables bko-ksm (run=0; merged pages stay merged
# until the guests write them), removes its files, and unmasks ksmtuned
# (left disabled; "systemctl enable --now ksmtuned" brings it back).
#
# --dry-run prints the steps and changes nothing (it connects nowhere).
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
SSHO=(-o BatchMode=yes -o ConnectTimeout=15)

dry=0 uninstall=0 hosts=()
for a in "$@"; do
    case $a in
        --dry-run) dry=1 ;;
        --uninstall) uninstall=1 ;;
        -h|--help) sed -n '2,/^set -u/s/^# \{0,1\}//p' "$0" | sed '$d'; exit 0 ;;
        -*) echo "ksm-setup.sh: unknown option $a (see --help)" >&2; exit 2 ;;
        *)
            if ! [[ $a =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]]; then
                echo "ksm-setup.sh: bad host name $a" >&2; exit 2
            fi
            hosts+=("$a") ;;
    esac
done
if [ "${#hosts[@]}" = 0 ]; then
    [ "$uninstall" = 1 ] && { echo "ksm-setup.sh: --uninstall needs the hosts named" >&2; exit 2; }
    # shellcheck disable=SC2207
    hosts=($(python3 - "$repo/testvm/hosts.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
rows = d["hosts"] if isinstance(d, dict) else d
print(" ".join(r["name"] for r in rows
               if r.get("enabled") and r.get("arch", "amd64") == "amd64"))
PY
))
    [ "${#hosts[@]}" -gt 0 ] || { echo "ksm-setup.sh: no hosts from testvm/hosts.json" >&2; exit 1; }
fi
for f in bko-ksm bko-ksm.service bko-ksm.default; do
    [ -r "$here/$f" ] || { echo "ksm-setup.sh: missing $here/$f" >&2; exit 1; }
done

say() { printf '%s\n' "$*"; }
host_ip() {  # HOST: its row's "ip" in hosts.json, or nothing
    python3 - "$repo/testvm/hosts.json" "$1" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
rows = d["hosts"] if isinstance(d, dict) else d
print(next((r.get("ip") or "" for r in rows if r["name"] == sys.argv[2]), ""))
PY
}
host_run() {  # HOST SCRIPT: run SCRIPT by sudo -n bash -s on HOST, by NAME.local,
    # then (when that can't connect, ssh's 255) by the row's ip, pinned under
    # NAME.local (chopin.local doesn't always resolve on the Mac).  Both
    # scripts are idempotent, so a retry after a cut connection is safe.
    local h=$1 script=$2 ip rc
    ssh "${SSHO[@]}" "m@$h.local" sudo -n bash -s <<<"$script"
    rc=$?
    [ "$rc" = 255 ] || return "$rc"
    ip=$(host_ip "$h")
    [ -n "$ip" ] || return "$rc"
    say "($h.local unreachable; trying $ip)"
    ssh "${SSHO[@]}" -o HostKeyAlias="$h.local" "m@$ip" sudo -n bash -s <<<"$script"
}
b64() { base64 <"$1" | tr -d '\n'; }

install_script() {
    printf "SCRIPT='%s'\nSERVICE='%s'\nCONF='%s'\n" \
        "$(b64 "$here/bko-ksm")" "$(b64 "$here/bko-ksm.service")" "$(b64 "$here/bko-ksm.default")"
    cat <<'EOF'
set -eu
[ -d /sys/kernel/mm/ksm ] || { echo "no /sys/kernel/mm/ksm on this kernel"; exit 1; }
put() {  # B64 FILE MODE: write atomically
    printf %s "$1" | base64 -d >"$2.new"
    chmod "$3" "$2.new"
    mv -f "$2.new" "$2"
}
put "$SCRIPT" /usr/local/sbin/bko-ksm 0755
put "$SERVICE" /etc/systemd/system/bko-ksm.service 0644
[ -e /etc/default/bko-ksm ] || put "$CONF" /etc/default/bko-ksm 0644
if systemctl cat ksmtuned.service >/dev/null 2>&1; then
    systemctl disable --now ksmtuned.service >/dev/null 2>&1 || true
    systemctl mask ksmtuned.service >/dev/null 2>&1
    echo "ksmtuned: $(systemctl is-enabled ksmtuned.service 2>/dev/null), $(systemctl is-active ksmtuned.service 2>/dev/null)"
else
    echo "ksmtuned: not installed"
fi
systemctl daemon-reload
systemctl enable bko-ksm.service >/dev/null 2>&1
systemctl restart bko-ksm.service
echo "bko-ksm.service: $(systemctl is-enabled bko-ksm.service), $(systemctl is-active bko-ksm.service)"
/usr/local/sbin/bko-ksm status 5
EOF
}

uninstall_script() {
    cat <<'EOF'
set -u
systemctl disable --now bko-ksm.service >/dev/null 2>&1
rm -f /etc/systemd/system/bko-ksm.service /usr/local/sbin/bko-ksm /etc/default/bko-ksm
systemctl unmask ksmtuned.service >/dev/null 2>&1
systemctl daemon-reload
echo "removed; run=$(cat /sys/kernel/mm/ksm/run); ksmtuned $(systemctl is-enabled ksmtuned.service 2>/dev/null)"
EOF
}

rc=0
for h in "${hosts[@]}"; do
    say "== $h"
    if [ "$dry" = 1 ]; then
        if [ "$uninstall" = 1 ]; then
            say "would stop and remove bko-ksm and unmask ksmtuned on $h"
        else
            say "would install bko-ksm, bko-ksm.service and (when missing) /etc/default/bko-ksm on $h,"
            say "mask ksmtuned, enable and start bko-ksm.service"
        fi
        continue
    fi
    if [ "$uninstall" = 1 ]; then
        host_run "$h" "$(uninstall_script)" || { say "FAILED on $h"; rc=1; }
    else
        host_run "$h" "$(install_script)" || { say "FAILED on $h"; rc=1; }
    fi
done
exit "$rc"
