GuestTest2's fixtures.  The judge's tests (test_guest_judge.py) take mount lists from the corpus
(holt/tests/corpus/*/src.json) and build hook output in check-image.sh's and check-after.sh's format,
rule by rule; the formats are confirmed on real guests by host test T3.8.  Nothing here comes from a guest's
image: no raw dump, serial, LAN address or key.

The log sweep's tests (RealLogLines) use package-manager lines taken from the hosts' real
vms/G/update.log files, read in place on 2026-11-10 and copied by hand with generic package names only.

hook-*.out here are complete hook outputs for one PASSing debian12 run (test_guest.py).
solus49-before.out is the before hook (RULES="S-eopkg L-cbm K-cbm B-lin M-lin") run on solus49
on Chopin, 2026-11-14, from a --snapshot boot (test_guest_judge.py's Solus class).
slackware15-before.out and slackware15-uefi-before.out are the before hook (RULES="S-slackpkg
L-lilo K-slackware B-lin M-lin", and L-elilo for -uefi) run on each guest on Chopin, 2026-11-15,
from a --snapshot boot (test_guest_judge.py's Slackware class); they hold no UUID, MAC or address.
pclinuxos-before.out and pclinuxos-bios-before.out are the before hook (RULES="S-dnf-pclos L-grub K-pclos
B-lin M-lin") run on each guest on Chopin, 2026-12-02, from a --snapshot boot of PC3's second update, their
file systems' UUIDs replaced by a made-up one (test_pclinuxos.py's RealHooks).
mageia10-before.out is the before hook (RULES="S-mga L-grub K-mga B-lin M-lin") run on mageia10 (generation
1f1cec0145d91fe6) on Chopin, 2026-12-03, from a --snapshot boot, its / and swap UUIDs replaced by made-up ones
(test_guest_judge.py's Mageia class).
guix-reconfigure-unbuilt.out and guix-reconfigure-substituted.out are guix15-bios's `guix system
reconfigure` build lists from its update.log on Chopin (t2v-20261121T1624-bd34, head's guix and
linux-libre with no substitute yet; t2v-20261120T0601-2cfb, all substituted), read in place on
2026-11-24, the swap's UUID in a shepherd service's name replaced by a made-up one
(test_vm_update.py's Guix hold tests).
