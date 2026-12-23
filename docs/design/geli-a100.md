# GELI on the A100: hardware sheet

2026-12-07, from docs/design/freebsd-bs1.md (the authority; this adds no
design). Goal 1 is F10 (attended `zfs-geli`), goal 2 is F11 (family F, no
typing). Nothing here starts without the user's go in chat.

## Order

| Step | Needs first |
|---|---|
| Stick written and keyed | the user's second USB stick |
| F2, first look (read-only) | the keyed stick |
| F3, lane drive | F2, a drive chosen (Q1) |
| F8 `zfs`, F9 `ufs` | F3 |
| F10 `zfs-geli`, goal 1 | F8 and F9 PASS |
| F11, goal 2 | F11's QEMU half (not built yet), F2's `lsdev` (Q2) |

F6 and F7 are done (2026-12-08, rehearsed again 2026-12-12). mybig512 is gone since
2026-12-14: skip every step about it below; the Linux stick (the 117 GB BackOtter
stick) takes its place in `NEVER_PARTUUIDS`. The current plan is geli-unmet.md, "Plan, 2026-12-14".

## Before F2: the stick

Image (release, not `test/`), on chopin:
`/bkoscratch/work/images/freebsd/backotter-live-freebsd-dev.20261207.3bf42c7-amd64.img`,
SHA-256 `7e30fbf9fa284f587253553f90478b15f9fdae855444b3e99015ab9c5901a4f9`.
A newer image round replaces both.

- **User:** write it from the Mac, or name `/dev/diskN` and say yes for that
  one write after seeing `diskutil info` (external, removable, size, not
  mybig512).
- **Keying:** `add-ssh-key.sh --host-key ~/.ssh/backshot1/ssh_host_ed25519_key`
  with `~/.ssh/backshot1/id_ed25519.pub`, once. The Mac has no `sfdisk` or
  `mcopy`. Either install them, or key a copy on a farm host, which puts
  BackShot1's private host key on that host. **The user chooses.**
- **BIOS:** Secure Boot off, USB boot on, wired network.

## Every FreeBSD block

Unplug mybig512 and the Linux stick. Plug in the FreeBSD stick and the lane
drive. Boot the stick by F12. At the end swap back and F12 the Linux stick.

## F2: first look, nothing written (about 1 h of the user's)

- **Plug:** the stick, plus any USB drive (for `lsdev`).
- **Type:** at the loader's `OK` prompt, `lsdev`, then `boot`; note whether
  the USB drive is listed. This is the stick's loader: whether the NVMe's
  loader sees USB too (Q2) is only proven by F11. If the root does not mount:
  `set kern.maxphys=65536`, `boot`.
- **Claude:** `backshot1 find-rescue`, then over SSH: boot method (UEFI), two
  full hashes of the stick's root, `re0`, every disk's ident (the stick's
  becomes `STICK_SERIAL`), `efibootmgr -v` and BootOrder saved on the Mac,
  the SecureBoot variable.

## F3: the lane drive

- **User:** a drive of 128 GB or more (Q1, and its label). After seeing its
  serial, size and model, say yes to formatting that serial.
- **Claude:** fill `LANE_SERIAL`, `STICK_SERIAL` and `NEVER_PARTUUIDS` in
  `testvm/realworld/backshot1/a100-bsd.conf` (all empty today; take
  mybig512's GUIDs from its current rescue-disk layout, and note FreeBSD's
  ident for it may differ from the Linux serial). Then
  `format-lane SERIAL` (shows only), `format-lane SERIAL --yes`,
  `stage --rescue TOOLS_DIR`, a multi-GB write and read-back by SHA-256.
- `TOOLS_DIR` (FreeBSD bash and python3, pkgbase media, bko-holt,
  rustic-bko) has to be prepared; no saved copy was found.
- All commands run with `--on a100-bsd` (`BS1_CONF=a100-bsd.conf`).

## F10: goal 1

- **Before:** F8's check that a PASSed backup of the current Linux install
  exists. The A100's NVMe `S7XMNF0Y787118` is erased.
- **User, once:** put the passphrase in `backshot1/keys/disk-passphrase` on
  the lane drive (`printf '%s'`, no newline), typed on the booted stick (the
  Mac can't write UFS2, inferred). Never in chat.
- **User, each round:** type it on the A100's screen twice: at the stick's
  loader (three empty answers also pass it) and at the restored system's.
- **Claude:** install, adopt, preflight, phase 1, then by hand: to-stick,
  plan, phase2, reboot, wait-host, verify. PASS: `RESULT PASS`,
  `UNLOCK=attended`.

## F11: goal 2

- Gated on F2's `lsdev`. If the firmware shows the stick but not the drive,
  D7 option 3; otherwise goal 2 ends in QEMU.
- **User:** turn off any "fast boot" that skips USB. Type only at the
  drive-absent boot.
- **Claude:** one cycle with nothing typed; `kenv bs1.unlock` names the
  drive.
- The installer's default GELIBOOT layout can't do this: it needs the
  boot-pool layout.

## bko-holt and images (at HEAD 5bbfead3)

- holt-bin FreeBSD and the image both carry 590a15e4 (sha `e655dfc5`).
  `holt/src` has 19 commits since. None is required by F2-F10 as written.
- The image already has F1 (key access). **No image round is needed for F2
  or F3.** One is needed only if F6, F7 or F11 turn up fixes to bko-holt or
  `stick/`; it must then carry those, and bko-holt at least b7e5db32 (F4).
- BackShot1 restores with the lane drive's `backshot1/bin/bko-holt`, not the
  image's.
