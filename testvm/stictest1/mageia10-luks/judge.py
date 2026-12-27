#!/usr/bin/env python3
"""SticTest1 mageia10-luks: judge inner.sh's records, one PASS/FAIL/LIMIT line per need.

  judge.py LOGDIR

mageia10's judge.py first, unchanged (check.sh puts it beside this one as
mageia10-judge.py): every need of its, with its lines printed.  Its records are
what inner.sh writes for the ext4 like / (here inside LUKS2) and the ESP.  Then
what mageia10-luks has more: LUKS2 under the ext4 on the scratch disk and on
each target, /boot's own ext4 inside the backed-up path, and /etc/crypttab.
"""
import json, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
BASE = os.path.join(HERE, "mageia10-judge.py")
g = {"__name__": "mageia10_judge", "__file__": BASE}
with open(BASE, encoding="utf-8") as f:
    exec(compile(f.read(), BASE, "exec"), g)  # prints its lines
rd, line, same, src, out = g["rd"], g["line"], g["same"], g["src"], g["out"]
DIRS, diffs, baddiffs, under, ESP = g["DIRS"], g["diffs"], g["baddiffs"], g["under"], g["ESP"]
done = len(out)

# LUKS2 on the scratch disk and each target, as the guest's header has it, with / in it
ok, det = same("luks-guest", "luks-src", "LUKS2 header (version, data cipher, offset, sector, key bits, PBKDF, time, memory, threads)")
want = rd("luks-guest").split()
bad = [] if ok else ["the scratch disk's differs"]
if want and "version 2" not in rd("luks-guest"):
    bad.append("the guest's isn't LUKS2")
for d in DIRS:
    if rd(f"luks-{d}").split() != want:
        bad.append(f"{d}: {rd(f'luks-{d}').strip() or 'no record'}")
    # "/dev/mapper/bkst_DIR ext4 LUKS2 /dev/loopNpM", M the root partition of the target's own image
    m, p = rd(f"{d}.rootmount").split(), rd(f"{d}.parts").split()
    if len(p) != 2 or m != [f"/dev/mapper/bkst_{d}", "ext4", "LUKS2", p[1]]:
        bad.append(f"{d}: / on {m}, not in LUKS2 on {p[1:]}")
line("FAIL" if bad or not want else "PASS", "Scratch LUKS2 made like the guest's (holding the ext4 /), and each target's",
     f"{det}; {'; '.join(bad)}" if bad or not want else f"{det}, and on the 4 targets; each target's / an ext4 in its own")

# /boot: its own ext4 inside the backed-up path, with the ESP inside it
ok1, d1 = same("feat-guest-boot", "feat-src-boot", "ext4 (features, inode/block size, flex_bg, hash, journal, reserved)")
ok2, d2 = same("mopts-guest-boot", "mopts-src-boot", "mount options")
bad = []
for d in DIRS:
    m, p = rd(f"{d}.bootmount").split(), rd(f"{d}.parts").split()
    if len(p) != 2 or m != [p[0], "ext4"] or not re.fullmatch(r"/dev/loop[0-9]+p[0-9]+", p[0]):
        bad.append(f"{d}: /boot on {m}, not on {p[:1]}")
nb = [p for p in src if under("boot")(p) and not under(ESP)(p)]
bad += baddiffs(under("boot"))
if len(diffs) != len(DIRS):
    bad.append(f"no result for {', '.join(d for d in DIRS if d not in diffs)}")
fail = bool(bad or not (ok1 and ok2) or len(nb) < 20)
line("FAIL" if fail else "PASS", "/boot (ext4, its own partition) made and mounted like the guest's inside the backed-up path, the ESP inside it",
     f"{d1}; {d2}; {len(nb)} paths; {'; '.join(bad)[:500]}" if fail else
     f"{d1}; {d2}; {len(nb)} paths restored onto each target's own /boot partition, mounted before the restore, in 4 directions; no difference")

# /etc/crypttab, and the drop-in that puts it and systemd in the initramfs
want = ["etc/crypttab", "etc/dracut.conf.d/99-bko-mageia-systemd.conf"]
miss = [p for p in want if p not in src]
bad = baddiffs(under(*want))
if len(diffs) != len(DIRS):
    bad.append(f"no result for {', '.join(d for d in DIRS if d not in diffs)}")
line("FAIL" if bad or miss else "PASS", "The LUKS guest's own files (/etc/crypttab, dracut's 99-bko-mageia-systemd.conf)",
     "; ".join(bad)[:600] + (f" missing {miss}" if miss else "") if bad or miss else
     f"{len(want)} files identical in all four directions; crypttab's mode {oct(src['etc/crypttab']['mode'] & 0o7777)}")

line("LIMIT", "Whole-disk needs of LUKS2 (the header and its key slots, systemd's unlock in the initramfs, the typed passphrase)",
     "out of scope: whole-disk (HoltTest1 1Obscure recreates LUKS2 and boots the restored disk, console-boot.py typing the passphrase); here each LUKS2 is made fresh with the guest's parameters and a key file, and only what is in it is restored")

json.dump([{"line": l} for l in out], open(os.path.join(sys.argv[1], "results-guest.json"), "w"), indent=1)
for l in out[done:]:
    print(l)
