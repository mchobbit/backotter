#!/usr/bin/env python3
"""Two disks whose unmounted ESPs share their PARTUUIDs, backed up and restored by the stick with
one bko-holt (docs/design/twin-esp-test.md).  No system but the stick's own is started.

    tesp.py run IMG HOLT WORK_DIR LOGS_DIR --port PORT     both boots; LOGS_DIR/tesp.json
    tesp.py table base|fix LOGS_DIR                        what LOGS_DIR/tesp.json shows

The guest is the farm's alpine324-uefi (its disk only read, through an overlay) and two small
disks of this script's: an ESP pair with different volume IDs, and one with equal ones.  run uses
stick-backup-qemu.py's functions; WORK_DIR must not be there, and is deleted at the end.  It exits
0 when both boots went to their end, whatever they show: table judges that.
"""

import argparse
import importlib.util
import json
import os
import re
import shutil
import signal
import subprocess
import sys

HERE = os.path.dirname(os.path.realpath(__file__))
SBQ = os.path.join(os.path.dirname(HERE), "realworld", "stick-backup-qemu.py")
GUEST, CASE = "alpine324-uefi", "TESP"
ESP_TYPE = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"
SECTORS, FIRST, ESP_SECTORS = 327680, 2048, 131072      # a disk of 160 MiB, its two ESPs of 64
# Partition (BKOS1D<disk>, its number) -> PARTUUID, volume ID.  .1 and .1 are a pair, .2 and .2.
ESPS = {
    "8.1": ("0b0b0b0b-0000-4000-8000-000000000001", "1A34-0001"),
    "9.1": ("0b0b0b0b-0000-4000-8000-000000000001", "1A34-0002"),
    "8.2": ("0b0b0b0b-0000-4000-8000-000000000002", "1A34-0003"),
    "9.2": ("0b0b0b0b-0000-4000-8000-000000000002", "1A34-0003"),
}
PAIRS = (("8.1", "9.1", "one PARTUUID, two volume IDs"), ("8.2", "9.2", "one PARTUUID, one volume ID"))

# In the stick: "part P VOLUME-ID PARTUUID", then "file P SHA256  ./PATH" for each of its files.
LIST = r"""udevadm settle; mkdir -p /run/tesp
for d in 8 9; do
    n=$(lsblk -dnro NAME,SERIAL | awk -v s=BKOS1D$d '$2 == s { print $1 }')
    [ -n "$n" ] || { echo "no disk $d"; continue; }
    for i in 1 2; do
        p=/dev/${n}p$i
        echo "part $d.$i $(blkid -p -o value -s UUID $p) $(blkid -p -o value -s PART_ENTRY_UUID $p)"
        mount -o ro $p /run/tesp || mount --bind "$(findmnt -nro TARGET -S $p | head -n 1)" /run/tesp || { echo "unread $d.$i"; continue; }
        (cd /run/tesp && find . -type f -exec sha256sum {} +) | sed "s/^/file $d.$i /"
        umount /run/tesp
    done
done
echo "tesp end"
"""


def tool(name: str) -> str:
    return shutil.which(name) or f"/sbin/{name}"


def make_disk(path: str, disk: int) -> None:
    """The small disk BKOS1D<DISK>, an image file: two ESPs, a file of its own on each and one that
    all four have, with other bytes."""
    parts = [p for p in ESPS if p.startswith(f"{disk}.")]
    with open(path, "wb") as f:
        f.truncate(SECTORS * 512)
    table = "label: gpt\n" + "".join(
        f"start={FIRST + i * ESP_SECTORS}, size={ESP_SECTORS}, type={ESP_TYPE}, uuid={ESPS[p][0]}\n" for i, p in enumerate(parts))
    subprocess.run([tool("sfdisk"), "-q", path], input=table, text=True, check=True, capture_output=True)
    for i, p in enumerate(parts):
        fs, src = f"{path}.fs", f"{path}.txt"
        with open(fs, "wb") as f:
            f.truncate(ESP_SECTORS * 512)
        subprocess.run([tool("mkfs.fat"), "-F", "32", "-i", ESPS[p][1].replace("-", ""), fs], check=True, capture_output=True)
        subprocess.run(["mmd", "-i", fs, "::/EFI", "::/EFI/tesp"], check=True, capture_output=True)
        with open(src, "w") as f:
            f.write(f"the ESP {p}\n" * 5000)
        for name in (f"only-on-{p.replace('.', '-')}.txt", "on-each.txt"):
            subprocess.run(["mcopy", "-i", fs, src, f"::/EFI/tesp/{name}"], check=True, capture_output=True)
        subprocess.run(["dd", f"if={fs}", f"of={path}", "bs=1M", f"seek={(FIRST + i * ESP_SECTORS) // 2048}", "conv=notrunc,sparse"],
                       check=True, capture_output=True)
        os.remove(fs)
        os.remove(src)


def listed(text: str) -> dict:
    """LIST's lines: {P: {"ids": [PARTUUID, volume ID], "files": {PATH: SHA256}}}; {} if cut short."""
    got: dict = {}
    for ln in text.splitlines():
        if m := re.fullmatch(r"part (\S+) (\S*) (\S*)", ln):
            got[m[1]] = {"ids": [m[3].lower(), m[2].upper()], "files": {}}
        elif m := re.fullmatch(r"file (\S+) ([0-9a-f]{64})  (.+)", ln):
            got[m[1]]["files"][m[3]] = m[2]
        elif m := re.fullmatch(r"unread (\S+)", ln):
            got[m[1]]["files"] = None
    return got if "tesp end" in text.splitlines() else {}


def load_sbq():
    spec = importlib.util.spec_from_file_location("stick_backup_qemu", SBQ)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def make_stick(sbq, a: argparse.Namespace) -> None:
    raw = f"{a.work}/stick.raw"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
    subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
    subprocess.run([sbq.ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
    sbq.put_holt(raw, a.holt)
    sbq.qimg("convert", "-O", "qcow2", raw, f"{a.work}/stick-base.qcow2")
    sbq.qimg("resize", "-q", f"{a.work}/stick-base.qcow2", "40G")
    os.remove(raw)


def both_boots(sbq, a: argparse.Namespace, rec: dict) -> None:
    """Boot A: the source's ESPs read, bko-stick-backup.  Boot B: bko-stick-restore onto three blank
    disks of the same sizes and serials, and their ESPs read, whatever it exited with."""
    w, gdir = a.work, os.path.join(a.vms, GUEST)
    sbq.log("== making the stick and the two disks")
    make_stick(sbq, a)
    shutil.copy(f"{sbq.OVMF}/{sbq.VARS}", a.vars)
    small = {d: f"{w}/src{d}.raw" for d in (8, 9)}
    for d, p in small.items():
        make_disk(p, d)
    res = sbq.Results(w)

    def during(vm, _names) -> None:
        rec["source"] = listed(vm.root(LIST).stdout)

    facts, _ = sbq.stack_run(a, res, CASE, GUEST, extra=[sbq.bkos(d, p, "raw") for d, p in small.items()], during=during)
    rec["backup"], rec["backup_failed"] = bool(facts.get("id")), list(res.fails.get(CASE, []))
    if not rec["backup"]:
        return
    blank = {0: f"{w}/new0.qcow2"} | {d: f"{w}/new{d}.qcow2" for d in small}
    sizes = {0: sbq.virtual_size(sbq.spike().guest_disks(gdir, GUEST)[0])} | dict.fromkeys(small, SECTORS * 512)
    for d, p in blank.items():
        sbq.qimg("create", "-q", "-f", "qcow2", p, str(sizes[d]))
    nvram = f"{w}/new-vars.fd"
    shutil.copy(f"{sbq.OVMF}/{sbq.VARS}", nvram)
    vm = sbq.VM(a, f"{CASE}-restore", [sbq.usb("stick", f"{w}/{CASE.lower()}-{GUEST}-stick.qcow2")]
                + [sbq.bkos(d, p) for d, p in blank.items()], vars_file=nvram)
    try:
        if not vm.wait_ssh():
            rec["error"] = "the stick with the backup doesn't answer over SSH"
            return
        vm.inject()
        rec["restore_exit"], out = vm.restore_tool(CASE, "--password-file /run/sbk-pw", "ERASE\n", 3600)
        rec["restore_result"] = next(iter(re.findall(r"RESULT: \S+", out)), "no RESULT")
        rec["restored"] = listed(vm.root(LIST).stdout)
    finally:
        vm.stop()


def run(a: argparse.Namespace) -> int:
    sbq = load_sbq()
    a.img, a.holt, a.work, a.logs = map(os.path.abspath, (a.img, a.holt, a.work, a.logs))
    a.key, a.vars, a.save_repos = f"{a.work}/stick_key", f"{a.work}/vars.fd", None
    rec: dict = {"img": os.path.basename(a.img), "holt": subprocess.run(
        ["sha256sum", a.holt], capture_output=True, text=True, check=True).stdout.split()[0]}

    def term(*_):
        for v in list(sbq.VM.running):
            v.kill()
        raise SystemExit(143)

    os.mkdir(a.work)        # (Refuses a folder that is there: another run's.)
    signal.signal(signal.SIGTERM, term)
    try:
        both_boots(sbq, a, rec)
    except Exception as e:
        rec["error"] = f"{type(e).__name__}: {str(e)[-300:]}"
        raise
    finally:
        os.makedirs(a.logs, exist_ok=True)
        with open(f"{a.logs}/tesp.json", "w") as f:
            json.dump(rec, f, indent=1)
        for n in os.listdir(a.work):
            if n.endswith((".log", ".out", ".txt", ".json")):
                shutil.copy(f"{a.work}/{n}", a.logs)
        shutil.rmtree(a.work)
    return 0 if "restored" in rec and "error" not in rec else 1


def holds(part: str, source: dict, restored: dict) -> str:
    """Whose files PART has after the restore: "its own", "none", "P's" or "a mix"."""
    files = (restored.get(part) or {}).get("files")
    if files is None:
        return "unreadable"
    if not files:
        return "none"
    whose = [p for p, e in source.items() if e["files"] == files]
    return "its own" if whose == [part] else f"{whose[0]}'s" if whose else "a mix"


def table(side: str, rec: dict) -> list[tuple[bool, str]]:
    src, new = rec.get("source") or {}, rec.get("restored") or {}
    lines = [(all((src.get(p) or {}).get("ids") == [u, v] and len(src[p]["files"] or {}) == 2 for p, (u, v) in ESPS.items())
              and len({json.dumps(e["files"], sort_keys=True) for e in src.values()}) == 4,
              "the source has the four ESPs as made, each with files of its own")]
    if rec.get("error"):
        lines.append((False, f"HARNESS: {rec['error']}"))
    lines.append((bool(rec.get("backup")), "the backup is made"))
    now = {p: holds(p, src, new) for p in ESPS}
    for a, b, what in PAIRS:
        text = f"{what}: {a} has {now[a]}, {b} has {now[b]}"
        own = now[a] == now[b] == "its own"
        lines.append((own, text) if side == "fix" else (bool(new) and not own, text + (": no fault shown" if own else "")))
    if side == "base":
        lines.append((True, f"(for the report) the restore: exit {rec.get('restore_exit')}, {rec.get('restore_result')}"))
        return lines
    bad = rec.get("backup_failed")
    lines.append((bad == [], "every check of the backup" + (f" (FAILED: {'; '.join(bad)})" if bad else "")))
    lines.append((rec.get("restore_exit") == 0 and rec.get("restore_result") == "RESULT: PASS",
                  f"the restore: exit {rec.get('restore_exit')}, {rec.get('restore_result')}"))
    ids = [p for p in ESPS if (new.get(p) or {}).get("ids") != (src.get(p) or {"ids": 0})["ids"]]
    lines.append((not ids, "each ESP has its PARTUUID and volume ID again" + (f" (NOT: {', '.join(ids)})" if ids else "")))
    return lines


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    for x in ("img", "holt", "work", "logs"):
        r.add_argument(x)
    r.add_argument("--port", type=int, required=True)
    r.add_argument("--vms", default="/home/m/backotter-work/vms")
    t = sub.add_parser("table")
    t.add_argument("side", choices=("base", "fix"))
    t.add_argument("logs")
    a = ap.parse_args(argv)
    if a.cmd == "run":
        return run(a)
    try:
        with open(f"{a.logs}/tesp.json") as f:
            rec = json.load(f)
    except FileNotFoundError:
        print(f"NOT  {a.side}: no record yet ({a.logs}/tesp.json)")
        return 1
    lines = table(a.side, rec)
    for ok, text in lines:
        print(f"{'ok ' if ok else 'NOT'}  {a.side}: {text}")
    return 0 if all(ok for ok, _ in lines) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
