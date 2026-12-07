# The Thinkpad session's unmet goals: the plan

2026-12-03. Approved by the user with every recommendation. It starts no
Thinkpad run: U4, U5 and U6 each wait for the user's go. Nothing is pushed
without asking. Only one session uses the Thinkpad at a time. Times are
estimates.

| # | Goal | Work | When |
|---|---|---|---|
| U1 | Finish Gentoo | gentoo-finish.md, GF1-GF11 | 2026-12-13 21:00 (moved 2026-12-06 and 2026-12-07), task `gentoo-finish-build` |
| U2 | SSH drops during BackShot1 runs (Guix, PikaOS; cause not found) | GF3's detached phase1; `plan` resumable the same way; link state logged on both ends during the next run | after GF3, 0.5 unit |
| U3 | BackShot1All made ready (bs1-all.md) | rows for the A100 passes after 2026-11-24 (Omarchy, TrueNAS, Guix, PikaOS on LUKS, both Gentoos, Vanilla OS); the staged tools read again; `--hold`, `--load-wipes`, `bs1-hold` and the rest of its Tooling; QEMU rehearsals | after U1, 1-1.5 units |
| U4 | BackShot1All run | attended rows first, then unattended | **the user's "run it"** |
| U5 | Mageia on LUKS: panic after the passphrase prompt on the A100 | one retry that records the panic; if it recurs, fix it, then BackShot1 | after the Mageia session's wave 3; **the user's go** |
| U6 | PCLinuxOS, SteamOS, GNOME OS, KDE Linux on the A100 | their own sessions; PCLinuxOS first | **the user's go per run** |
| U7 | BackShot1 for Qubes 4.3 and Ubuntu Core 24 | a spec for each, for approval; no building | after Qubes's F6, F7 and G4, 0.5 unit each |
| U8 | Secure Boot on the A100 | nothing until the user raises it | - |
| U9 | The 2027-01-25 resume | dropped: U3-U6 replace it | 2026-12-03 |

## Decisions

- **bs1-all.md Q6:** (a), keep the X13 backups. A `plan` check comes first;
  a row that fails only on something tied to the hardware moves to the
  waiting list.
- **Q7:** Bazzite's rollback deployment isn't booted.
- **Q8:** Ubuntu 26.10's B runs hands-free.
- **Q9:** one row per stack.
- **Q10:** one unattended stretch after the attended block, stopping at the
  first FAIL.
