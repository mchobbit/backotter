# GELI's unmet goals

2026-12-03. The user asked for this plan and for a session to carry it out
once; that scheduled task was deleted on 2026-12-07. It adds no design: the two goals are milestones
of docs/design/freebsd-bs1.md (approved 2026-11-27), whose rules and
decisions hold here. est. marks an estimate.

## Goals

1. **Real hardware.** A FreeBSD machine with its root on GELI is backed up,
   restored and booted (BackShot1 on the A100): F10, attended.
2. **Unattended boot of the restored system.** The loader finds the
   passphrase on the lane drive (geli.md D7): F11, family F.

QEMU is done: freebsd15-geli, -bios, -ufs and freebsd15-geli+img passed
HoltTest2 at af6f59b on 2026-12-01.

## Plan, 2026-12-14 (supersedes the tables below where they differ)

Done since 2026-12-07: F6 (af529127) and F7 (14fe7f03), both 2026-12-08;
the whole FreeBSD rehearsal again at HEAD on 2026-12-12 (0f595dfa: `zfs`,
`ufs`, `zfs-geli`, three rounds, PASS 186 checks, 7 GELI prompts) and the
lane's tool root (`backshot1 tools`). P6 is done (geli-a100.md). Still
open: F11 in QEMU, and everything on the A100.

Changed facts: mybig512 is gone (Bigfoot holds its contents); the Linux
lane's backups are on Bigfoot's REST store; the Thinkpad is testbed `a100`;
image rounds run from Bigfoot (`linux-og`). The FreeBSD lane uses its own
UFS2 drive, so none of this blocks it.

**Claude, no hardware (can start now, in parallel with R2-R4):**

| | What | Owner | Done when | est. |
|---|---|---|---|---|
| C1 | F11's QEMU half: the `--bootpool-geli` guest, family F, `local.lua` (with `geom_eli_passphrase_prompt=NO`), console-boot.py and vm-update matching `GELI Passphrase:`, ht1-bsd.sh mounting the boot-pool layout, `geli_key_test`'s key file, load rewriting `/boot/<prov>.eli`; F7 for `zfs-bootpool-geli` | the FreeBSD session (local_0916fddf); the user said go 2026-12-15 | HoltTest1 PASS on two pick-host hosts; three QEMU boots: drive present and nothing typed, drive absent and typed, restored with the drive | 1.5-2 d |
| C2 | The four GELI cells, `t2 explain` first, after C1's holt changes; `+img` after the running round-20261214 ends | the FreeBSD session, last step | each current or PASS from committed code | 0.25 d |
| C3 | A FreeBSD image carrying C1's bko-holt and `stick/` fixes, if C1 makes any (not needed for R1-R4) | Bigfoot's image round, on your say-so | an image round with them, its FreeBSD proof cells PASS | per round |

**You, with the A100 (testbed `a100`; not while BackShot1All uses it):**

| | What | You do | est. (yours) |
|---|---|---|---|
| R0 | Choose | a second USB stick for the FreeBSD image; a lane drive of 128 GB or more and its label (Q1); keying the stick on the Mac (install `sfdisk`/`mcopy`) or on a farm host; a window when `a100` is free | — |
| R1 | F2, first look, read-only | boot the stick by F12, type `lsdev` and `boot` at `OK` (answers Q2) | 1 h |
| R2 | F3, lane drive | plug it in, say yes to formatting its serial | 0.5 h |
| R3 | F8 `zfs`, F9 `ufs` | plug and unplug only; Claude erases the NVMe (`S7XMNF0Y787118`), installs, cycles | 0.5 d each, mostly unattended |
| R4 | F10 `zfs-geli`, **goal 1** | write the passphrase onto the lane drive once from the booted stick; type it twice a round at the A100 | 0.5 d, at the screen |
| R5 | F11 on the A100, **goal 2** (needs C1, and R1 showing USB at the loader) | turn off any fast boot that skips USB; type only at the drive-absent boot | 0.5 d |

If R1 shows the loader can't see the lane drive but sees the stick, R5
uses D7 option 3 (the stick's slice); if it sees neither, goal 2 ends in
QEMU at C1.

**Paused 2026-12-15 (user): the A100 steps R0-R5 wait until January,
when the user revisits them.** The keyed FreeBSD image is on the Mac at
`~/backotter-work/geli-a100/keyed-a100.img` (20261214.846a1f2, mode 600:
it holds BackShot1's host key); no stick written. The 117 GB stick in the
A100 is the Linux image (`bs1-a100` backups), never to be overwritten.

Order: say go for C1 and pick R0's items now; R1 and R2 don't wait for
C1; R3 then R4 (the spec's order: `zfs` and `ufs` before the attended
run); R5 last. Your total at the A100: about two days, half of it
unattended.

## What can be done without the user

"Prepare FreeBSD bare-metal support" (local_0916fddf-8399-411a-8f65-01a1e38ad364)
owns F6, F7 and F11's QEMU half (see "State, 2026-12-07").

| | What | Done when | est. |
|---|---|---|---|
| P1 | Who owns F6/F7/F11: read that session's latest events, `git log`/`git status` for the lane's files, and its running workflows. If it is working, or its timer is still due, it keeps them, and this session does only P5 and P6, then P2-P4's checks once it has finished. Otherwise this session asks it by one message to leave them alone, and takes P2-P4 | one owner; never two writers on the lane's files | 0.1 d |
| P2 | F6: `freebsd-bootstrap.sh`, `bsddialog-bs1`, `freebsd-bootstrap-qemu.sh` | F6's row in freebsd-bs1.md, `zfs-geli` among the layouts | 1 d |
| P3 | F7: `bs1-qemu-bsd.py`, the whole cycle | F7's row: PASS for `zfs`, `ufs` and `zfs-geli`, two prompts counted per round | 1.25 d |
| P4 | F11 in QEMU: the `--bootpool-geli` guest, HoltTest1 of its `keyed_by: both` restore, the bs1-luks step, `local.lua`, `zfs-bootpool-geli` | HoltTest1 PASS on two pick-host hosts; three boots: drive present and nothing typed, drive absent and typed, restored with the drive | 1 d |
| P5 | The three GELI cells and freebsd15-geli+img, by `t2 explain` at that day's main; run only what is due, after any holt change of P2-P4 | each current, or run and PASS from committed code | 0.25 d |
| P6 | A hardware sheet, docs/design/geli-a100.md: what to plug in and type, per step, for F2, F3, F10 and F11 (from "What the user must do" in freebsd-bs1.md); holt-bin and the image's bko-holt compared with main, and what an image round must include | the user can start F2 from it | 0.25 d |

## What waits for the user

Nothing here starts without the user's go in chat.

- **Hardware:** a second USB stick (the FreeBSD rescue image), and a drive
  for the lane (Q1). The user names each before anything is written to it.
- **F2, F3:** first look at the A100; format the lane drive.
- **F8, F9, then F10 (goal 1):** `zfs` and `ufs` first, as the lane orders
  them; then `zfs-geli`, the passphrase typed at each prompt.
- **F11 on the A100 (goal 2):** only if F2's `lsdev` shows that the firmware
  gives loader.efi the USB drive (Q2). If not, option 3 (the stick's slice)
  if it shows the stick; otherwise goal 2 ends at QEMU.

The installer's default GELIBOOT layout can't boot unattended at all: goal 2
means the boot-pool layout.

## Done

- **The run:** P1-P6 done or reported blocked with the reason, and
  one list of what the user must supply.
- **The goals:** F10 PASS (1) and F11's hands-free A100 cycle PASS (2).

## State, 2026-12-07 (read-only survey; nothing built or run)

**Who runs it.** The user chose the FreeBSD session for P2-P4 (2026-12-07).
Its timer for Dec 13 23:30 is still listed (its own CronList, after the app
restart), and its F6, F7 and F11 briefs now point here and at the new image
directory. `geli-unmet-20261207` was deleted on 2026-12-07 16:50, so nothing
starts P5. Since 0d0b3dde the lane's own FreeBSD files are unchanged, but
shared scripts in the
`backshot1/` folder have changed (617b2fc5, a0f7a231; bs1-restore among them).

**P2, P3.** Prerequisites are in place (F1, F4, F5; `--test` image
`/bkoscratch/work/images/freebsd/test/` sha 6c69ec9c, and the 15.1 memstick,
on chopin and cinqcent). None of `freebsd-bootstrap.sh`, `bsddialog-bs1`,
`freebsd-bootstrap-qemu.sh`, `bs1-qemu-bsd.py` exists. Also needed: the
bootstrap placed where `stage_tree` copies it, the pkgbase repository taken
from the memstick, the bash/python3 tool root rebuilt, a rehearsal conf, a
stand-in mybig512. F7 wants 12 GiB: chopin or cinqcent only.

**P4.** About 1.5-2 d, not 1 d. Not built: `--bootpool-geli`, family F,
`local.lua`. Found by reading code, none run:
- the boot-pool loader prompts `GELI Passphrase:`, which `console-boot.py`
  and `vm-update` don't match;
- `local.lua` must also set `geom_eli_passphrase_prompt` to NO, or the
  prompt overwrites its passphrase;
- `ht1-bsd.sh` can't mount the layout (the key file is on bootpool) and
  would FAIL it for having no fstab mount on the provider;
- `geli_key_test` (bs1-common-freebsd) passes no key file;
- load rewrites `/var/backups/*.eli` only, so `/boot/<prov>.eli` stays stale.

The saved lane workflow (wf_3f046da3-61b) has been pointed at these.

**P5.** At 5bbfead3 all four cells are due: the three plain ones on holt
code, new guest images and harness; `+img` on harness only. About 11 min of
runs. Run it last, from a clean checkout (an uncommitted holt test edit in
the main one changes the code key). The user chose to rerun them after the
FreeBSD work (2026-12-07); the FreeBSD session was asked to do it as its last
step.

**P6.** Done: [geli-a100.md](geli-a100.md).
