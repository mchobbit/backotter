#!/usr/bin/env python3
"""Judge mageia10-luks's check boot (make-mageia-luks.sh's check-boot.txt, an
"set -x" transcript): check_luks_boot.py FILE.  Prints what is wrong, one a
line; exit 0 when nothing is."""
import re
import sys

# They fail on every boot of DrakX's own install (docs/design/mageia.md, D-B).
TOLERATED = {"lm_sensors.service", "mdmonitor.service"}


def sections(text):
    """{command as traced: its output lines}"""
    out, cur = {}, None
    for line in text.splitlines():
        if line.startswith("+ "):
            cur = out.setdefault(line[2:], [])
        elif cur is not None and not line.startswith("++ "):
            cur.append(line)
    return out


def problems(text):
    s, bad = sections(text), []

    def out(prefix):
        return next((v for k, v in s.items() if k.startswith(prefix)), [])

    state = " ".join(out("systemctl is-system-running")).strip()
    if state not in ("running", "degraded"):
        bad.append(f"the boot didn't finish: {state or 'no state'}")
    failed = {l.split()[0] for l in out("systemctl --failed") if l.split()} - TOLERATED
    if failed:
        bad.append("failed units: " + " ".join(sorted(failed)))
    if out("hostname") != ["mageia10-luks"]:
        bad.append(f"the host name is {out('hostname')}")
    efi = out("efibootmgr -v")
    cur = next((l.split()[1] for l in efi if l.startswith("BootCurrent: ")), "")
    entry = next((l for l in efi if cur and re.match(rf"Boot{cur}\*? ", l)), "")
    if not re.search(r"\\EFI\\mageia\\grubx64\.efi", entry, re.I):
        bad.append(f"not booted through \\EFI\\mageia\\grubx64.efi (BootCurrent {cur or 'none'}: {entry})")
    for mnt, want in (("/", "/dev/mapper/crypt_root ext4"), ("/boot", "/dev/vda2 ext4"), ("/boot/EFI", "/dev/vda1 vfat")):
        got = " ".join(" ".join(s.get(f"findmnt -nvo SOURCE,FSTYPE {mnt}", [])).split())
        if got != want:
            bad.append(f"{mnt} is {got or 'nothing'}, not {want}")
    status = "\n".join(out("cryptsetup status crypt_root"))
    if not re.search(r"^ *type: +LUKS2$", status, re.M) or not re.search(r"^ *device: +/dev/vda3$", status, re.M):
        bad.append("crypt_root isn't vda3's LUKS2")
    if not any(re.match(r"crypt_root\s+UUID=[0-9a-f-]+\s+none\s+luks$", l) for l in out("cat /etc/crypttab")):
        bad.append("crypttab has no crypt_root UUID=... none luks")
    mods = set(out("lsinitrd -m"))
    for m in ("systemd", "crypt"):
        if m not in mods:
            bad.append(f"the initramfs has no {m} module")
    cmdline = " ".join(out("cat /proc/cmdline")).split()
    for w in ("console=ttyS0,115200n8", "plymouth.enable=0", "rd.plymouth=0"):
        if w not in cmdline:
            bad.append(f"the kernel command line has no {w}")
    if not any(w.startswith("rd.luks.uuid=") for w in cmdline):
        bad.append("the kernel command line has no rd.luks.uuid=")
    if out("systemctl get-default") != ["multi-user.target"]:
        bad.append(f"the default target is {out('systemctl get-default')}")
    media = out("urpmq --list-media active")
    for m in ("Core Release", "Core Updates"):
        if m not in media:
            bad.append(f"no online medium {m}")
    shadow = "\n".join(next((v for k, v in s.items() if k.startswith("sed ") and "shadow" in k), []))
    for u in ("root", "tester"):
        if not re.search(rf"^{u}:\$", shadow, re.M):
            bad.append(f"{u} has no password")
    return bad


if __name__ == "__main__":
    bad = problems(open(sys.argv[1], errors="replace").read())
    for b in bad:
        print(f"check_luks_boot: {b}", file=sys.stderr)
    sys.exit(bool(bad))
