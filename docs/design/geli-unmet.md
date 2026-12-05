# GELI's unmet goals

2026-12-03. The user asked for this plan and for a session to carry it out
on Tuesday 2026-12-08 at 06:00. It adds no design: the two goals are milestones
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
owns F6, F7 and F11's QEMU half. It set a timer of its own for 05:59 on Monday
2026-12-07, the day before, which lives only while that session is open. freebsd-bs1-support's
memory also says a Dec 7 timer is cancelled. So P1 decides who works.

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

- **Tuesday's session:** P1-P6 done or reported blocked with the reason, and
  one list of what the user must supply.
- **The goals:** F10 PASS (1) and F11's hands-free A100 cycle PASS (2).
