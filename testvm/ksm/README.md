# KSM on the farm hosts

Since 2026-11-28 every amd64 farm host merges identical guest pages with the
kernel's same-page merging (KSM), at a fixed, low rate, always on. Before
that, KSM was installed but never ran: Debian's `qemu-system` recommends
`ksmtuned`, and ksmtuned sets `run=0` whenever free memory is over 20%,
which on the farm is nearly always.

QEMU marks guest RAM mergeable on its own (`MADV_MERGEABLE`; `-machine`
`mem-merge=on` is its default, and nothing in the repo passes
`mem-merge=off` or a `memory-backend-*`). The guests' RAM VMAs carry the
`mg` flag in `/proc/PID/smaps`, and `/proc/PID/ksm_stat` says
`ksm_mergeable: yes`.

## Where things are

| what | where |
|---|---|
| the script | each host: `/usr/local/sbin/bko-ksm` (copied from `bko-ksm` here) |
| its unit | `bko-ksm.service`: a oneshot at boot, `bko-ksm start` (writes the settings, then `run=1`) |
| its settings | `/etc/default/bko-ksm` (written once from `bko-ksm.default`, then the host's own) |
| ksmtuned | stopped and masked by the setup (the unit also `Conflicts=` it); Debian's `ksm.service` stays |
| the installer | `testvm/ksm/ksm-setup.sh [--dry-run] [HOST...]`, from the Mac at the repo root |

## Settings

| knob | value | why |
|---|---|---|
| `pages_to_scan` | 1000 | pages per wake-up |
| `sleep_millisecs` | 20 | 50,000 pages/s (~195 MiB/s): a full pass over 27 GB in under 2.5 min, 62 GB in under 6 |
| `use_zero_pages` | 1 | empty guest pages map the kernel's zero page, outside the stable tree (counted in `ksm_zero_pages`) |
| `smart_scan` | 1 | skip pages that didn't merge on earlier passes (the kernel's default) |
| `advisor_mode` | none | the fixed rate above; the scan-time advisor may take up to `advisor_max_cpu` (70% of a core by default) |

First measurements (2026-11-28, BackShot2All tier-0/1 guests of 1-4 GiB,
one to four per host, each living minutes; an hour of 5-minute samples):
ksmd took 10-25% of one core while guests ran (about 5% scanning alone,
more while merging; at most 2% of a 12- or 16-core host), and the saving
peaked at 0.33-0.45 GiB per host (Chopin: 0.45 GiB of 10.6 GiB guest RSS,
about 4%), mostly pages inside one guest (zero-filled and duplicate pages),
since short-lived guests of different OSes share little. It takes nothing
with no guests (and no other mergeable memory). The rate is fixed, so ksmd
keeps scanning at it while any guest is up; halving `pages_to_scan` halves
that cost and only slows the merging of short-lived guests. To change the rate on one host,
edit its `/etc/default/bko-ksm` and `sudo systemctl restart bko-ksm`; to
change it farm-wide, change `bko-ksm.default` and the script's defaults
together, commit, and rewrite each host's file (the setup leaves an existing
one alone).

## Use

    bko-ksm status [SECS]          # counters, saving in GiB, ksmd CPU over SECS (default 10)
    bko-ksm status --line [SECS]   # the same as one key=value line
    sudo bko-ksm stop              # run=0: no more merging; merged pages stay until written
    sudo bko-ksm unmerge           # run=2: unmerge everything (needs that RAM free)

The saving is `general_profit`: merged pages (`pages_sharing` plus
`ksm_zero_pages`) less KSM's own metadata (one rmap item per scanned page),
so it is slightly negative on a host whose guests share nothing yet.

## Trade-offs

- **THP.** The farm runs `transparent_hugepage=always`, and QEMU also
  `MADV_HUGEPAGE`s guest RAM. KSM splits a huge page to merge part of it, so
  a merged guest has fewer huge pages (khugepaged may collapse them back
  once pages are unmerged). On test guests this costs a little guest speed,
  not correctness.
- **Writes.** A guest that writes a merged page takes a copy-on-write fault.
  Merging never changes what a guest reads, so it changes nothing a backup or
  restore test sees.
- **Side channels.** KSM makes cross-guest timing attacks possible (page
  dedup detection). Every guest on the farm is our own test guest; a host
  that ever runs someone else's guests should `bko-ksm stop` and unmerge.
- **Admission.** cmp-run.sh admits jobs by static reservations, not by real
  use, so KSM's saving shows up as free memory (page cache, ARC), not as more
  jobs, until the reservations are sized by measurement.

## A new host

Run `testvm/ksm/ksm-setup.sh NAME` once the host is provisioned (it is a step
in HOSTS.md, "Adding a host"). It is idempotent: run it again after changing
a file here. `--uninstall NAME` stops it, removes the files, and unmasks
ksmtuned (left disabled).
