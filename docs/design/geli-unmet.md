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
