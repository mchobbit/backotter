# TUXEDO OS on the Thinkpad (A100): bootstrap, then BackShot1

Status 2026-12-11: release and ISO verified. Installer layout not read yet. No
script written, nothing rehearsed, the A100 not touched.

## Goal

Install the current TUXEDO OS on the Thinkpad (A100) by bootstrap, in its
installer's encrypted default (Calamares on an Ubuntu base; verify), Secure Boot
off, then run BackShot1 on it.

## Verified

| | |
|---|---|
| ISO | `TUXEDO-OS-202610191505.iso`, 5006731264 bytes, from https://os.tuxedocomputers.com/ |
| sha256 | `25d5db9daceea96d332fea826f166890615abfd5f93b943019330e911bd19f26` |
| Signature | `checksums/TUXEDO-OS-202610191505.iso.sha256.asc`: good, key `938081773C3F27F3C1E6BDCC4E6C9F510268444C` (https://www.tuxedocomputers.com/keys/0x4E6C9F510268444C.asc, expires 2027-06-16) |
| Copy | Clementi `/bkoscratch/rebuild-inputs/tuxedo/` (ISO, checksum, signature, key) |
| Secure Boot | The vendor's product page says it must be disabled |

From the ISO's package manifest: Calamares `1:3.3.14-3~tux1`, kernel
`7.0.0-113038-tuxedo`, `cryptsetup-initramfs`. The Ubuntu base looks like 24.04
(package versions; inferred). The vendor pages read say nothing about the
encrypted layout, so read it from `/etc/calamares` in the ISO's squashfs.

## To do

1. Read the installer's layout from the ISO. If it cannot be bootstrapped, say
   why and stop.
2. `testvm/realworld/tuxedo-bootstrap.sh`, `tuxedo-bootstrap-qemu.sh` and
   `testvm/test2/tests/test_tuxedo_bootstrap.py`, modelled on the Kubuntu ones
   (same disk-serial safety checks; `docs/design/kubuntu.md`). Calamares 3.3.14
   is the version the Kubuntu script replays.
3. Ask the user before rehearsing.
4. Rehearse install and BackShot1 in QEMU.
5. Ask the user before touching the A100.
6. BackShot1 on the A100; add one row to `docs/design/bs1-all.md`.
