#!/usr/bin/env bash
# Boot a HoltTest1 run's restored disk on the boot entries bko-holt load
# wrote, and say what the firmware started: OVMF's BdsDxe lines, and whether
# the console came to a login: prompt or stopped at GRUB's grub>.
#
# ht1.sh can't do this itself.  Its restored boot (phase_verify) is on a
# new copy of the guest's own uefi-vars.fd, or on a fresh store, never on
# what load wrote; and with HT_NVRAM=1 load writes the rescuer's NVRAM, a
# store vm-run made for that boot only and deleted with it, which ht1.sh
# records only as `efibootmgr -v` after the load (logs/rescuer-nvram.txt).
# efibootmgr 18's -v (the UEFI rescuer's, Ubuntu 26.04) prints each
# entry's device path and optional data as bytes too ("dp:" and "data:"
# lines), so the entries can be made again to the byte.
#
# Usage: boot-on-load-nvram.sh [--guest G] [--port P] [--wait SEC] RUN_DIR OUT_DIR
#
# RUN_DIR: a ht1.sh run's directory (R) of a UEFI guest, run with
# HT_NVRAM=1 and kept whole: HT_RAM=0 HT_CLEAN=0 (on /bkoscratch, so R is
# /bkoscratch/holttest1d/RUN/G and nothing is deleted at the end), or a
# failed run's.  It needs logs/rescuer-nvram.txt and dst-0.qcow2 (dst-1...
# are added as --disk, in order); the run's VMs must be down.
# OUT_DIR, which must not exist: vars.fd (the store), store.txt (what is in
# it), serial.log, vm-run.out and report.txt.  Put it under a directory
# testvm/janitor-rules.tsv covers (/bkoscratch/*-wt, /bkoscratch/holttest1d/*).
# --guest G: the guest whose vm-run-options give the firmware options
#   (--uefi, --no-secure-boot, --disk-bus and the like; ~/backotter-work/vms/G,
#   VMS names another directory); default RUN_DIR's last part
# --port P: the boot's SSH port on 127.0.0.1 (vm-run's SSH_PORT; nothing
#   uses it); default 2699, one of the by-hand ports 2690-2699
# --wait SEC: how long to wait for login: or grub> on the console; default 300
#
# The store: OVMF's template (OVMF_VARS_4M.fd with --no-secure-boot, else
# OVMF_VARS_4M.ms.fd, as vm-run picks) with every entry in the rescuer's
# BootOrder whose device path starts with a hard drive node (an entry on a
# disk: load's, and the rescuer's own on its disk, which isn't here), each
# under its own number, active as efibootmgr's * says, and a BootOrder of
# them in the rescuer's order.  The firmware's own entries (FvFile, PciRoot)
# are left out: OVMF makes its own again.  The boot is --snapshot: neither
# the disks nor vars.fd change, so it can be run again.  A guest whose disk
# asks for a passphrase stops at its prompt: "neither" below.
#
# Exit 0 when the console came to login:, 1 when it stopped at grub> or
# came to neither in time (report.txt says which), 2 when it refused to
# start.  It stops only the boot it started (TERM to its own timeout and
# vm-run).  amd64 guests only.  Needs python3, virt-fw-vars, qemu-img.

set -uo pipefail
here=$(dirname "$(realpath "$0")")
T=$(dirname "$here")
VMS=${VMS:-$HOME/backotter-work/vms} OVMF=${OVMF:-/usr/share/OVMF}
made=""   # (OUT_DIR, once this run made it: a refusal after that removes it)
die() { echo "boot-on-load-nvram: $*" >&2; [[ -z $made ]] || rm -rf --one-file-system -- "$made"; exit 2; }
usage() { die "usage: $0 [--guest G] [--port P] [--wait SEC] RUN_DIR OUT_DIR"; }

guest="" port=2699 wait=300
while [[ ${1:-} == --* ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --guest) guest=$2 ;;
        --port) port=$2 ;;
        --wait) wait=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ $# -eq 2 ]] || usage
run=${1%/} out=${2%/}
[[ $port =~ ^[1-9][0-9]{3,4}$ ]] && ((port >= 1024 && port <= 65535)) || die "--port $port: a port, 1024-65535"
[[ $wait =~ ^[1-9][0-9]*$ ]] || die "--wait $wait: whole seconds"
[[ -d $run ]] || die "no such run directory: $run"
G=${guest:-$(basename "$run")}
[[ $G =~ ^[A-Za-z0-9._-]+$ && $G != *-arm64 ]] || die "guest '$G': a plain name, not an arm64 guest's"
nv=$run/logs/rescuer-nvram.txt
[[ -s $nv ]] || die "no $nv: run ht1.sh with HT_NVRAM=1 (and HT_RAM=0 HT_CLEAN=0, so that the restored disk stays)"
grep -qE '^ +dp: ' "$nv" || die "$nv has no dp: lines (efibootmgr 18's -v): $(head -n 1 "$nv")"
disks=()
for ((i = 0; ; i++)); do
    [[ -f $run/dst-$i.qcow2 ]] || break
    disks+=("$run/dst-$i.qcow2")
done
((${#disks[@]})) || die "no $run/dst-0.qcow2: the run's restored disk was deleted (HT_CLEAN=0 keeps it)"
for d in "${disks[@]}"; do
    # (qemu-img takes the image's lock: a VM of the run that is still up holds it.)
    qemu-img info "$d" >/dev/null 2>&1 || die "$d is in use or unreadable: is the run's rescuer or restored boot still up?"
done
[[ -f $VMS/$G/vm-run-options ]] || die "no $VMS/$G/vm-run-options (--guest G)"
read -ra o <"$VMS/$G/vm-run-options"
fw=()
for ((i = 0; i < ${#o[@]}; i++)); do
    case ${o[i]} in
        --disk|--guest-vars|--guest-tpm|--uefi-vars|--mok) ((i++)) ;;   # (the run's disks, and this store)
        *) fw+=("${o[i]}") ;;
    esac
done
[[ " ${fw[*]} " == *" --uefi "* ]] || die "$G doesn't boot with UEFI (vm-run-options: ${o[*]})"
template=$OVMF/OVMF_VARS_4M.ms.fd
[[ " ${fw[*]} " != *" --no-secure-boot "* ]] || template=$OVMF/OVMF_VARS_4M.fd
[[ -f $template ]] || die "no $template (the ovmf package)"
for t in python3 virt-fw-vars qemu-img; do command -v "$t" >/dev/null || die "needs $t"; done
[[ ! -e $out && ! -L $out ]] || die "$out already exists"
mkdir -p "$out" || die "can't make $out"
made=$out

# The store's variables (vars.json) and what they are (store.txt), from efibootmgr -v.
python3 -I - "$nv" "$out/vars.json" "$out/store.txt" <<'PY' || die "no store made from $nv"
import json, re, struct, sys
lines = open(sys.argv[1], encoding="utf-8", errors="replace").read().splitlines()
order, entries, cur = [], {}, None
for line in lines:
    m = re.match(r"^BootOrder: ([0-9A-Fa-f,]*)$", line)
    if m:
        order = [x.upper() for x in m.group(1).split(",") if x]
        continue
    m = re.match(r"^Boot([0-9A-Fa-f]{4})([* ]?) (.*)$", line)
    if m:
        title, _, path = m.group(3).partition("\t")
        cur = entries[m.group(1).upper()] = {"active": m.group(2) == "*", "title": title, "text": path, "dp": None, "data": b""}
        continue
    m = re.match(r"^ +(dp|data): ([0-9a-fA-F /]*)$", line)
    if m and cur is not None:
        cur[m.group(1)] = bytes.fromhex(m.group(2).replace("/", " "))
guid = "8be4df61-93ca-11d2-aa0d-00e098032b8c"   # EFI_GLOBAL_VARIABLE
variables, kept, said = [], [], []
for n in order:
    e = entries.get(n)
    if e is None:
        said.append(f"Boot{n}: in BootOrder, no such entry: left out")
        continue
    if not e["dp"] or e["dp"][:2] != b"\x04\x01":
        said.append(f"Boot{n} {e['title']!r}: not on a disk ({e['text'][:60]}): left out")
        continue
    option = struct.pack("<IH", 1 if e["active"] else 0, len(e["dp"])) + (e["title"] + "\0").encode("utf-16-le") + e["dp"] + e["data"]
    variables.append({"name": f"Boot{n}", "guid": guid, "attr": 7, "data": option.hex()})
    kept.append(n)
    said.append(f"Boot{n}{'*' if e['active'] else ' '} {e['title']}\t{e['text']}")
for n in sorted(set(entries) - set(order)):
    said.append(f"Boot{n} {entries[n]['title']!r}: not in BootOrder: left out")
if not kept:
    sys.exit("no entry on a disk in BootOrder")
variables.append({"name": "BootOrder", "guid": guid, "attr": 7, "data": b"".join(struct.pack("<H", int(n, 16)) for n in kept).hex()})
json.dump({"version": 2, "variables": variables}, open(sys.argv[2], "w"))
with open(sys.argv[3], "w") as f:
    f.write("BootOrder: " + ",".join(kept) + "   (the rescuer's: " + ",".join(order) + ")\n")
    f.write("".join(s + "\n" for s in said))
PY
virt-fw-vars -i "$template" --set-json "$out/vars.json" -o "$out/vars.fd" >"$out/virt-fw-vars.log" 2>&1 ||
    die "virt-fw-vars --set-json failed ($out/virt-fw-vars.log)"

made=""
extra=()
for d in "${disks[@]:1}"; do extra+=(--disk "$d"); done
echo "Booting $(basename "${disks[0]}")${extra:+ and $((${#disks[@]} - 1)) more} on load's entries ($(head -n 1 "$out/store.txt")), port $port"
SSH_PORT=$port timeout -k 30 $((wait + 120)) "$T/vm-run" "${fw[@]}" --uefi-vars "$out/vars.fd" --snapshot --serial-log "$out/serial.log" \
    "${disks[0]}" "${extra[@]}" </dev/null >"$out/vm-run.out" 2>&1 &
pid=$!
stop() { kill -TERM "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; }
trap 'stop; exit 129' HUP
trap 'stop; exit 130' INT
trap 'stop; exit 143' TERM
seen="" t0=$SECONDS
con() { [[ -f $out/serial.log ]] && tr -d '\000' <"$out/serial.log"; }
while kill -0 "$pid" 2>/dev/null && ((SECONDS - t0 < wait)); do
    seen=$(con | grep -aoE 'grub>|login:' | tail -n 1)
    [[ -z $seen ]] || break
    sleep 2
done
[[ -n $seen ]] && sleep 3   # (the rest of the line, for the record)
alive=0; kill -0 "$pid" 2>/dev/null && alive=1
stop
trap - HUP INT TERM
seen=$(con | grep -aoE 'grub>|login:' | tail -n 1)
{
    echo "$G, $run, $(date -u +%FT%TZ): boot on load's entries (rescuer-nvram.txt)"
    cat "$out/store.txt"
    echo "firmware:"
    con | grep -aoE 'BdsDxe: [^'$'\r'']*' | sed 's/^/  /'
    case $seen in
        login:) echo "RESULT: login: (the restored system started)" ;;
        'grub>') echo "RESULT: grub> (stopped at GRUB's prompt)" ;;
        *) if ((alive)); then echo "RESULT: neither login: nor grub> in ${wait}s"
           else echo "RESULT: neither: vm-run ended first: $(tail -n 1 "$out/vm-run.out")"; fi ;;
    esac
} >"$out/report.txt"
cat "$out/report.txt"
[[ $seen == login: ]]
