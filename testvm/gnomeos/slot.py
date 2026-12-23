#!/usr/bin/env python3
"""slot.py ESP [VERSION] < PARTITIONS: the GNOME OS /usr slot vm-mount opens, printed as
"VERSION USR_DEVICE VERITY_DEVICE ROOTHASH".  PARTITIONS has a line "DEVICE TYPE PARTUUID NAME"
for each GPT partition of the disk (blkid -p's PART_ENTRY_TYPE, PART_ENTRY_UUID and
PART_ENTRY_NAME), ESP is the ESP's mount point (its EFI/Linux holds the UKIs).

A slot is a version V's pair: the usr partition named gnomeos_usr_V of a DPS usr type, and the
usr-verity one named gnomeos_usr_v_V of a DPS usr-verity type, each once.  An empty slot
(_empty, gnomeos_usr_empty, gnomeos_usr_v_empty) is no version, nor is a pair sysupdate is still
writing (its partial or pending types are no DPS ones).  The slot is the newest version
(systemd's version order) with a UKI on the ESP, EFI/Linux/gnomeos_V[+LEFT[-DONE]].efi, LEFT not
0: the one systemd-boot boots; or VERSION's, given.  Its root hash is the DPS's: the usr
PARTUUID's 32 hex digits, then the usr-verity one's (holt/src/sysupdate/gnomeos.rs roothash(),
docs/design/gnome-os.md "What GN1 found").  Exit 1, with the reason on stderr, when there is no
such slot."""
import functools
import os
import re
import sys

# The DPS usr and usr-verity types of the two architectures GNOME OS may be built for
# (holt/src/rawpart.rs's list): x86-64, arm64.
USR_TYPES = {"8484680c-9521-48c6-9c11-b0720656f69e", "b0e01050-ee5f-4390-949a-9101b17104e9"}
VERITY_TYPES = {"77ff5f63-e7b6-4633-acf4-1565b864c0e6", "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e"}
EMPTY = {"_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty"}
UKI = re.compile(r"gnomeos_(.+?)(?:\+([0-9]+)(?:-[0-9]+)?)?\.efi\Z")
UAPI_VALID = set("0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ~-^.")


def vercmp(a, b):
    """-1, 0 or 1: systemd's strverscmp_improved (guest_judge.py's uapi_vercmp)."""
    cmp = lambda x, y: (x > y) - (x < y)
    i = j = 0
    while True:
        while i < len(a) and a[i] not in UAPI_VALID:
            i += 1
        while j < len(b) and b[j] not in UAPI_VALID:
            j += 1
        ca, cb = a[i:i + 1], b[j:j + 1]
        if ca == "~" or cb == "~":
            r = cmp(ca != "~", cb != "~")
            if r:
                return r
            i, j = i + 1, j + 1
            continue
        if not ca or not cb:
            return cmp(bool(ca), bool(cb))
        for sep in "-^.":
            if ca == sep or cb == sep:
                r = cmp(ca != sep, cb != sep)
                if r:
                    return r
                i, j = i + 1, j + 1
                break
        else:
            ea, eb = i, j
            if ca.isdigit() or cb.isdigit():
                r = cmp(ca.isdigit(), cb.isdigit())
                if r:
                    return r
                while ea < len(a) and a[ea].isdigit():
                    ea += 1
                while eb < len(b) and b[eb].isdigit():
                    eb += 1
                r = cmp(int(a[i:ea]), int(b[j:eb]))
            else:
                while ea < len(a) and a[ea].isascii() and a[ea].isalpha():
                    ea += 1
                while eb < len(b) and b[eb].isascii() and b[eb].isalpha():
                    eb += 1
                r = cmp(a[i:ea], b[j:eb])
            if r:
                return r
            i, j = ea, eb


def slots(lines):
    """{V: (usr device, usr PARTUUID, verity device, verity PARTUUID)}, the versions whose pair is
    whole, and a list of why the others aren't."""
    usr, verity, why = {}, {}, []
    for line in lines:
        f = line.split(None, 3)
        if len(f) < 4:
            continue
        dev, ptype, uuid, name = f[0], f[1].lower(), f[2].lower(), f[3].strip()
        if name in EMPTY:
            continue
        if name.startswith("gnomeos_usr_v_"):
            v, table, want = name[len("gnomeos_usr_v_"):], verity, VERITY_TYPES
        elif name.startswith("gnomeos_usr_"):
            v, table, want = name[len("gnomeos_usr_"):], usr, USR_TYPES
        else:
            continue
        if ptype not in want:
            why.append(f"{name} ({dev}) is of type {ptype}, no DPS one: an update not finished?")
            continue
        table.setdefault(v, []).append((dev, uuid))
    out = {}
    for v in sorted(set(usr) | set(verity)):
        u, h = usr.get(v, []), verity.get(v, [])
        if len(u) != 1 or len(h) != 1:
            why.append(f"version {v}: {len(u)} usr and {len(h)} usr-verity partitions, not one each")
            continue
        out[v] = (u[0][0], u[0][1], h[0][0], h[0][1])
    return out, why


def bootable(esp):
    """The versions with a UKI on the ESP that has tries left."""
    try:
        names = os.listdir(os.path.join(esp, "EFI/Linux"))
    except OSError:
        return set()
    return {m[1] for m in (UKI.match(n) for n in names) if m and (m[2] is None or int(m[2]))}


def pick(lines, esp, want=None):
    """(V, usr device, verity device, root hash), or SystemExit."""
    found, why = slots(lines)
    if want is not None:
        if want not in found:
            sys.exit(f"GNOME OS: no whole /usr slot of version {want} (slots: {' '.join(sorted(found)) or 'none'})"
                     + "".join(f"; {w}" for w in why))
        v = want
    else:
        boots = [v for v in found if v in bootable(esp)]
        if not boots:
            sys.exit(f"GNOME OS: no /usr slot with a UKI on the ESP that has tries left "
                     f"(slots: {' '.join(sorted(found)) or 'none'})" + "".join(f"; {w}" for w in why))
        v = max(boots, key=functools.cmp_to_key(vercmp))
    udev, uuuid, hdev, huuid = found[v]
    return v, udev, hdev, uuuid.replace("-", "") + huuid.replace("-", "")


def main(argv):
    if len(argv) not in (2, 3):
        sys.exit(__doc__)
    print(*pick(sys.stdin.read().splitlines(), argv[1], argv[2] if len(argv) == 3 else None))


if __name__ == "__main__":
    main(sys.argv)
