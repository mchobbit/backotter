# Qubes OS support (Xen, LVM on LUKS, thin snapshots at scale)

2026-11-14. Asked for by the user: support Qubes OS, the current 4.x
release, the way Proxmox, Guix, Vanilla OS and the other 2026-11-14
distros were added. Qubes was picked for three restore paths no current
guest tests: **GRUB → `xen.gz` → the dom0 kernel through EFI**, **LVM on
LUKS with thin pools**, and **one VG holding dom0's root and every
qube's volumes, with their snapshots and revisions**. The restored disk
must boot Xen and dom0, unlock LUKS, and start the stock templates and
qubes. **The user approved this spec on 2026-11-14 with every recommended
decision (the last section).**

**Conventions.** est. marks an estimate. *Check* marks a fact the sources
don't settle, to be settled in Q0/Q1 before the code that depends on it.
Qubes's facts come from its 4.3.0 release announcement (2025-12-21: dom0
on Fedora 41, Xen 4.19, default templates Fedora 42, Debian 13, Whonix
18; 4.2 supported to 2026-06-21, so **4.3 is the only current 4.x**), its
automated-tests documentation and forum threads on running Qubes under
KVM, seen through a web search on 2026-11-14, and what is known of the
4.1/4.2 installer's disk layout. Nothing has been downloaded or
installed. Code references are to local `main` at d5e8686 plus the
uncommitted tree (Vanilla OS's thin-pool work is in it, uncommitted).

## Summary

- Qubes OS 4.3 becomes a supported system for bko-holt, with one UEFI
  QEMU guest, **`qubes43`**, installed unattended by a kickstart, booted
  under nested virtualisation on the farm, in **1Obscure** (Decision 7).
- **Nested virtualisation is available on all four hosts** (checked
  2026-11-14: AMD-V, `kvm_amd nested=1`, host AMD-Vi, QEMU 10.0.13). The
  open question is only whether Xen 4.19 runs well under it with QEMU's
  emulated IOMMU; **Q0 is a one-day feasibility probe that gates
  everything else** (Decision 1).
- **dom0 has no network**, so bko-holt dump runs only from the rescue
  image (`dump --disk`, as Sculpt and Redox; *corrected 2026-12-02: not
  `--disk` but the Linux dump chrooted into dom0's root, "What Q2-Q4
  built"*); the post-restore check runs
  in dom0 as a one-shot systemd unit that reports on the Xen serial
  console. No SSH into dom0 (Decision 4).
- **Load's thin support (Vanilla V3/V7) makes pools and plain thin LVs
  only.** Qubes needs four more things, the core of this work (Q2-Q4):
  thin **snapshots** made as snapshots (in origin order, between restore
  steps); **raw block volumes** (a qube's volumes are disk images, not
  filesystems bko-holt can mount); **activation-skip** snapshot LVs read
  and made; and a pool **fit check that counts shared blocks**, not the
  sum of the thin LVs.
- Recommended design: **dom0's root file by file** (as any Linux), **every
  `vm-*` volume as a sparse raw image** with snapshot chains restored as
  base image + changed blocks (Decision 2).
- Guest size: 64 GiB virtual disk, ~22 GiB used est., 10 GiB RAM, 4 vCPU;
  on /bkoscratch (`DISK_OVER=1`), Chopin and Copland (Decision 6).
- Steps Q0-Q9, ~7 d est. after Q0 passes.

## Why

No guest boots a hypervisor: every restored boot today hands GRUB's
`linux` line straight to a kernel. Qubes's GRUB menu loads `xen.gz` with
`multiboot2` and the dom0 kernel and initramfs as `module2`s, and its
`/etc/default/grub` splits options between `GRUB_CMDLINE_XEN_DEFAULT` and
`GRUB_CMDLINE_LINUX`: a load that rewrites `rd.luks.uuid=` in the one but
not the other, or regenerates the menu without `20_linux_xen`, boots
nothing.

LVM on LUKS is tested (ubuntu26-luks, elementary8-luks), and thin pools
are (vanilla3: one pool, two thin LVs). Nothing tests **thin snapshots**:
load refuses them today (`thin_of`, `holt/src/load/commands.rs:846`,
"version 1 doesn't make thin snapshots"). A stock Qubes install has two
pools and ~40-60 thin LVs est., about a third of them snapshots
(revisions), over-provisioned several times.

## What Qubes OS 4.3 is (as far as bko cares)

| Thing | Qubes 4.3 (*check* all in Q1) | Like |
|---|---|---|
| Disk | GPT: p1 ESP 600 MiB FAT at /boot/efi; p2 `/boot` ext4 1 GiB; p3 LUKS2 (argon2id) holding PV of VG **`qubes_dom0`** | Fedora |
| VG `qubes_dom0` | `swap` linear; thin pool **`root-pool`** with thin LV `root` (dom0's ext4 /, ~20 GiB virtual); thin pool **`vm-pool`** with every qube volume | vanilla3 (pools), new (snapshots) |
| Qube volumes | `vm-NAME-root` (templates only: a whole **disk image**, GPT with BIOS-boot, ESP and ext4 root inside), `vm-NAME-private` (ext4 on the whole LV, no partition table), `vm-NAME-volatile` (remade at each start); revisions `vm-NAME-private-TIMESTAMP-back`, thin snapshots kept per `revisions_to_keep` (default 1 est.); `-snap` LVs exist only while a qube runs | new |
| Snapshot links | at a qube's stop Qubes renames `private` to `private-TS-back` and `private-snap` to `private`, so the live volume's `origin` is the newest revision: chains of snapshots, by name, in the VG metadata; LVM gives snapshots **activation skip** (`k`) | new |
| Boot | GRUB2 EFI (`\EFI\qubes\grubx64.efi`, NVRAM entry "Qubes"), no shim, Secure Boot off; menu by `grub2-mkconfig`, `20_linux_xen`: `multiboot2 /xen-4.19.*.gz`, `module2 /vmlinuz-*`, `module2 --nounzip /initramfs-*.img` | Fedora GRUB, new Xen entry |
| Cmdlines | Xen: `GRUB_CMDLINE_XEN_DEFAULT` (`console=none dom0_mem=... ucode=scan smt=off ...`); dom0: `rd.luks.uuid=luks-UUID rd.lvm.lv=qubes_dom0/root rd.lvm.lv=qubes_dom0/swap ...` | |
| Initramfs | dracut (Fedora 41), with the LUKS UUID and LV names in it | Fedora |
| os-release | `ID=qubes`, `VERSION_ID=4.3` est., `ID_LIKE` fedora est. | osrel.rs row |
| Qubes's own state | `/var/lib/qubes/qubes.xml` names pools and volumes by VG, pool and LV **name**; vm-kernels under `/var/lib/qubes/vm-kernels` | names kept, UUIDs may change |
| Network | none in dom0; NICs go to `sys-net` by PCI passthrough (needs IOMMU), USB controllers to `sys-usb` | |

## Gate 1: running Qubes under the farm's KVM

**Checked 2026-11-14 on all four hosts:** AMD Ryzen 5 5600H (chopin,
cinqcent) and Ryzen 7 255 (cage, copland), `Virtualization: AMD-V`,
`/sys/module/kvm_amd/parameters/nested` = 1, the host's own IOMMU
`ivhd0`, QEMU 10.0.13. So L0 KVM can run Xen as L1 with SVM, and Xen's
guests as L2.

What's known from Qubes's side: its openQA installs Qubes in KVM; older
docs say HVM nested was crash-prone and **PV qubes were the workaround**;
later forum reports run HVM/PVH qubes nested under KVM with tweaks. All
reports are on Intel hosts with `intel-iommu`; nothing seen for Xen on
nested AMD with QEMU's `amd-iommu`. So **Q0** tries, in order, on Chopin
and Copland (Cinqcent is out until about 10:30 today):

1. `-machine q35,kernel-irqchip=split -cpu host -device
   amd-iommu,intremap=on` (Xen should see an IVRS table and enable
   AMD-Vi);
2. the same with `-device intel-iommu,intremap=on,caching-mode=on` (an
   emulated VT-d on an AMD CPU: *check* Xen accepts a DMAR table there);
3. no IOMMU: the installer warns, and PCI passthrough is off.

For each: does the installer ISO boot Xen and Anaconda; does a minimal
install finish; do PVH qubes start; does `sys-net` with **no** PCI device
start (HVM with a stubdomain, the heaviest L2 case). Record times.

**What the test needs is less than a usable Qubes:** Xen and dom0 booting,
LUKS, the pools, and the templates and app qubes starting. It doesn't
need networking or USB. So the guest never assigns PCI devices: no
`sys-usb`, `sys-net` with nothing assigned (or none, Decision 3), and
config 3 is enough if 1 and 2 fail.

**Fallbacks**, in order (Decision 1):

- **A. Qubes with PV qubes.** If PVH/HVM fail nested, kickstart `%post`
  (or the first-boot unit) sets `virt_mode pv` on the templates and the
  qubes the check starts. PV needs no SVM at all, which is what openQA
  did. The disk layout is unchanged, so the test of bko is unchanged.
- **B. "Xen-shaped" guest, no Qubes.** If Xen won't boot or dom0 won't
  reach a login: Fedora 41 with the `xen` package, on Qubes's exact disk
  layout (the table above, same names), with `vm-pool` filled by a script
  that copies Qubes's volume lifecycle (templates' disk images,
  ext4 privates, `lvcreate -s` revisions with renames). The check boots
  Xen + PV dom0 (no SVM needed) and compares each LV's checksums and
  each snapshot's origin. It loses "start the stock qubes" and the real
  qubes.xml.
- **C. No Xen.** B without the hypervisor: tests only the LVM part. Not
  worth a guest of its own; the thin-snapshot scenarios in `scenarios.rs`
  and a SticTest2-style LVM case would cover it.

## Gate 2: thin LVM in load

**What exists (Vanilla OS V3/V7, uncommitted):** `thin_of`
(`holt/src/load/commands.rs:762`) reads each VG's pools and thin LVs;
`vg_metadata` writes the VG without them for `vgcfgrestore`; the
assemble stage runs `lvcreate --type thin-pool` (sizes, chunk size,
discards, zeroing, `--poolmetadataspare`) and `lvcreate --type thin` per
thin LV in `device_id` order; tags, activation skip and read-only are
carried; `lvchange --errorwhenfull y` where the source had it;
`plan.rs:64` checks the rescuer has thin-pool segtypes, `thin_check` and
`dm-thin-pool`. More than one pool per VG is in the data model
(`Thin.pools`) but no guest has tested it.

*(2026-12-02: the above and the list below are as of 2026-11-14; what is
refused now is in "What Q2-Q4 built".)*

**Refused in v1, all needed by Qubes:** a thin LV with `origin`
(snapshot), `--fit-largest` with thin pools, and (implicitly) any thin
LV whose content isn't a filesystem the format stage can make.

**What load must add (Q2-Q4):**

1. **Thin snapshots, made as snapshots.** For each pool, a forest from
   the `origin` links. A root (no origin) is created as today. A snapshot
   is created with `lvcreate -s VG/ORIGIN -n NAME` **after its origin's
   content is restored**, then its own differences written. That moves
   these lvcreates out of the assemble stage into the restore stage, the
   way btrfs's shared snapshots already wait for the restore
   (`commands.rs:2295`). Activation skip: snapshots are made with the
   source's `-k` flag and activated with `-K` to be written.
   `external_origin` stays refused.
2. **Raw volumes.** A content kind beside "filesystem": the LV's bytes.
   Dump stores each `vm-*` LV as a sparse image (zero runs not stored;
   unprovisioned thin blocks read as zeros), restic/rustic dedup the
   revisions' shared chunks in the repository. Load writes the base
   image skipping zero runs (a fresh thin LV reads zeros, so they stay
   unprovisioned), then for a snapshot writes **only the blocks that
   differ from its origin's image** (compare chunk by chunk; `thin_delta`
   on a metadata snapshot is the faster alternative, *check* in Q2), so
   the pool's sharing survives. Which LVs are raw: a dump-time rule,
   `vm-*` in a pool that qubes.xml names (Decision 2), and generally any
   LV whose content probes as a partition table or nothing bko-holt can
   mount (today such an LV is made empty, as Proxmox's zvols are).
3. **Reading snapshots in dump.** The revisions are inactive
   (activation skip). Dump activates each with `-K`, read-only (*2026-12-02: a thin one plainly,
   its device set read-only after; "What Q2-Q4 built"*), reads
   it, and deactivates it. Two snapshot ext4s have the same filesystem
   UUID; raw capture never mounts them, and the probe must key them by
   device, not UUID (*check* where `probe` dedups by UUID).
4. **Pool fit by provisioned data.** The used-data check compares the
   source pool's `data_percent` × size (and metadata's) with the target
   pool, not the sum of the thin LVs (several times the pool). Plan
   prints both. `--fit-largest` may grow `vm-pool` to the target disk;
   shrinking a pool below its used data is refused.
5. **Scale.** ~60 lvcreates and as many writes: one `--devices` filter
   built once, lvcreate batched where LVM allows (*check*), the plan
   grouping volumes by qube instead of 60 bare lines.
6. **Volatile and leftovers.** `vm-*-volatile` is made empty (Qubes
   remakes it at start); a leftover `-snap` (unclean shutdown) is
   restored like any snapshot and noted.

## The design

### Detection

`osrel.rs`: a SUPPORTED row `("qubes", "4.3", "Qubes OS 4.3")`, own row,
appended per the shared-lines notes. `os.product` "Qubes OS 4.3".
`boot.xen`: present when `/boot/xen*.gz` and a `20_linux_xen` menu
exist: the Xen version, `GRUB_CMDLINE_XEN_DEFAULT`, the `multiboot2`
entries found in grub.cfg. `qubes`: the pools and volume names from
`qubes.xml` (no other content), so plan can say which qube each LV is.

### `dump`

Only `dump --disk DEV` from the rescuer, with LUKS opened by passphrase
(console-boot types it, as ubuntu26-luks). *(Corrected 2026-12-02: the
dump is chrooted into dom0's root in the rescuer, LUKS opened with the
guest's `console-passphrase` as a key file; raw LVs are listed, not
stored.)* dom0's root, `/boot` and the
ESP file by file, as Fedora. Every `vm-*` LV raw (above). `swap`
recorded, not backed up.

### `load`

- **Assemble:** LUKS with its UUID kept (as today), the VG by
  `vgcfgrestore`, both pools, the root thin LVs; snapshots wait.
- **Restore:** dom0 files; the raw volumes base-first, each snapshot
  created then filled with its changed blocks.
- **Boot:** the Fedora GRUB arm, plus: `GRUB_CMDLINE_LINUX`'s
  `rd.luks.uuid=` rewritten only if the LUKS UUID changed (it doesn't by
  default), `GRUB_CMDLINE_XEN_DEFAULT` left alone, `grub2-mkconfig` in the
  chroot with `20_linux_xen` (*check* it finds `xen*.gz` offline), dracut
  regenerated, the "Qubes" NVRAM entry made (`--no-nvram` as Proxmox's).
  *(Corrected 2026-12-02: the entry is "Qubes OS", and nothing rewrites
  `rd.luks.uuid=`.)*
  No shim, no Secure Boot.
- **Refused:** Qubes's btrfs layout (an installer option, Out of scope),
  Qubes 4.2 or older, and a source whose qubes.xml names a pool not in
  the dump.

### `redact.rs`

GENERIC_LABELS / VG and pool names: `qubes_dom0`, `root-pool`,
`vm-pool`; GENERIC_HOSTS `dom0`; SYSTEMS `qubes`. Qube names in LV
names: the stock ones (`sys-net`, `sys-firewall`, `default-dvm`,
`personal`, `work`, `untrusted`, `vault`, `fedora-42-xfce`,
`debian-13-xfce`, ...) are generic words; a qube the user named would
be redacted like a hostname.

## Guest

**`qubes43`**, UEFI (OVMF without Secure Boot), q35 with the IOMMU Q0
picks, 4 vCPU `-cpu host`, **10 GiB RAM** (dom0 4 GiB max + the
templates and qubes the check starts, one at a time), **64 GiB** qcow2,
~22 GiB used est. (dom0 ~6, Fedora 42 template ~7, Debian 13 ~4, privates
and revisions ~3, swap). No Whonix (Decision 3). 1Obscure.

**Unattended install:** Qubes's Anaconda takes `inst.ks=` (*check* the
4.3 ISO; its own openQA and the 2022 "testing on physical laptops" post
pass a kickstart). The ISO goes in `rebuild-inputs` with its published
SHA-256 and signature checked. Kickstart: autopart LVM thin on LUKS
(the installer's default layout, so the guest is what users get), the
LUKS passphrase from the test key file (not in the repo), `%addon` for
Qubes's initial setup with: default templates Fedora and Debian, default
system qubes **without** `sys-usb` and with nothing assigned to
`sys-net`, default app qubes, no Whonix (*check* the addon's option
names; if initial-setup can't be driven by kickstart, a `%post` that runs
`qubes-initial-setup`'s own steps at first boot). `%post` adds the
**check unit** (below) and the serial console: Xen `console=com1
com1=115200,8n1`, dom0 `console=hvc0`.

**Revisions on purpose:** after install, a first-boot script starts and
stops `work` and `personal` twice each and the Debian template once,
so there are `-back` revisions and snapshot chains of length 2, and
sets `revisions_to_keep 2` on `work` (one chain of three).

**The check unit** (`bko-qubes-check.service`, dom0, oneshot, after
`qubesd`): `qvm-start` the Fedora and Debian templates, `sys-firewall`,
`work`, `personal`, one after another; `qvm-run --pass-io` a command in
each that prints its hostname and checksum of a seeded file; `qvm-ls
--raw-data`; LVM: each LV's origin and `k` flag; then shuts them down
and writes one `BKO-QUBES-CHECK ...` result line per item to `/dev/hvc0`
and a log in `/var/log`. ht1 reads the Xen serial file and judges. This
is test-only code in the guest, as sculpt-check.sh is test-only.

**Updates:** `qubes-dom0-update` needs `sys-net`'s network: the guest
can't take updates the normal way, so `vm-update` refuses it; it is
refreshed by a reinstall from a newer ISO (like Sculpt has its own path;
**Decision 5**). This conflicts with "images take OS updates" only for the
guest, not the rescue images.

**Host placement:** on /bkoscratch (`DISK_OVER=1`, like vanilla3), not
RAM. Chopin and Copland (Decision 6): Cinqcent's disk is at 79 % today
(not 69 %), and the guest needs no host ZFS. 10 GiB guest RAM fits a
small host's 27 GiB.

## Tests

- **Unit/scenarios** (`holt/src/scenarios.rs`): `qubes_guest` (two pools,
  50 thin LVs, chains of 1-3 snapshots, `k` flags, raw volumes), refusals
  (`external_origin`, a pool too small for its provisioned data, a
  chain whose origin isn't in the dump).
- **Corpus:** `holt/tests/corpus/qubes43` (src.json, golden plan.txt),
  redacted and leakscanned as vanilla3's.
- **HoltTest1 1Obscure:** ht1-offline.sh's path (dump --disk in the
  rescuer, both dumps), the restore, a boot judged by the check unit's
  serial lines; judge.py rules: snapshot LVs' UUIDs and device ids new,
  origins by name equal, each raw volume's checksum equal, pool used data
  within 5 % (sharing kept). Both Q0 hosts.
- **SticTest1:** as Sculpt: the offline path only (bko can't run in dom0
  without a network); one entry, dom0's root backed up from the rescuer's
  mount, restored and compared. *Check* the archivers' offline path takes
  a LUKS-opened LV.
- **Test2:** registered in the batched Test2 pass: classes.json Obscure +
  uefi + `nested_virt` (a new class flag: the guest runs only on hosts with
  `kvm_amd`/`kvm_intel nested=1`, all four today), holt/spec.json,
  guest/spec.json (GuestTest2's check = the check unit's lines),
  estimates.tsv, plan.py counts, world.py.
- **BackShot1:** not proposed. The Thinkpad would need Qubes installed
  (it may run it fine, VT-d on a Thinkpad is usual), and the user didn't
  ask.

## Shared lines (with TrueNAS, Aeon/MicroOS, ZFSBootMenu, Ubuntu Core and the in-flight distros)

osrel.rs SUPPORTED (own row) and the supported_names string; redact.rs
GENERIC_* and SYSTEMS; boot.rs PACKAGES (+`xen`, `xen-hypervisor`,
`grub2-xen-pvh` est.) and fingerprint.py's mirror; the thin code in
`load/commands.rs` (**Vanilla's**: a note in the shared folder before Q2
starts, and Q2 waits until Vanilla's thin hunks are committed or Vanilla
says it is done with them); the Aeon/MicroOS session may touch
snapper/btrfs, not LVM; Ubuntu Core may add raw-ish partitions (snaps'
seed) — if it also needs "raw volume" capture, **one session writes it**
(note in the shared folder, Q3). holttest1d README 1Obscure row, one edit
at a time; check-manifests.py count; classes.json in the batched pass.

## What Q0 found (2026-11-14: PASS, full Qubes with PVH qubes, no fallback)

- **ISO:** `Qubes-R4.3.2-x86_64.iso`, 8,459,569,152 bytes, from
  `mirrors.edge.kernel.org/qubes/iso/`, SHA-256 `13bc750b…26776`, in
  `/bkoscratch/rebuild-inputs/qubes43/` on Chopin and Copland (with its
  `.asc`, `.DIGESTS`, `.DIGESTS.asc` and both keys). The DIGESTS signature
  checks with the Qubes OS Release 4.3 Signing Key (F3FA 3F99 … 7F3F
  ADA4), which the Qubes Master Signing Key (427F 11FD 0FAA 4B08 0123 F01C
  DDFA 1A3E 3687 9494) signs.
- **Templates on the ISO:** `fedora-44-xfce` (not 42: 4.3.2 ships
  Fedora 44), `debian-13-xfce`, `whonix-gateway-18`,
  `whonix-workstation-18`. The guest's Fedora template is fedora-44-xfce.
- **Boot media:** El Torito BIOS (`images/eltorito.img`) and UEFI (a
  9,844-sector `efiboot.img`); EFI GRUB reads `/EFI/BOOT/grub.cfg` from
  the ISO9660 tree (label `QUBES-R4-3-2-X86-64`). Its entries are
  `multiboot2 /images/pxeboot/xen.gz console=none` + `module2
  /images/pxeboot/vmlinuz inst.repo=hd:LABEL=… quiet` + `module2
  initrd.img`, plus a kernel-latest entry (7.2.6-1.qubes.fc41).
- **Unattended install needs no remaster:** grub.cfg has an **OEM entry**
  that becomes the default when a volume labelled `QUBES_OEM` exists, with
  `inst.ks=hd:LABEL=QUBES_OEM`. The probe gives it a 16 MiB FAT image
  (`mformat -v QUBES_OEM`, `ks.cfg` at its root). The installer's own
  console stays `console=none` (screenshots via QEMU's monitor); the
  installed system gets serial consoles from `%post`.
- **Kickstart addon** (qubes-anaconda-addon `service/kickstart.py`):
  `%addon org_qubes_os_initial_setup`, one `param value` per line;
  booleans `system_vms`, `disp_firewallvm_and_usbvm`, `disp_netvm`,
  `disp_preload`, `default_vms`, `whonix_vms`, `whonix_default`, `usbvm`,
  `usbvm_with_netvm`, `allow_usb_mouse`, `allow_usb_keyboard`,
  `create_default_tpool`, `skip`; values `default_template`,
  `templates_to_install` (space-separated), `lvm_pool VG/POOL`. Its tasks
  (templates, default pool, dom0 config, default qubes, DVM, network)
  run as Anaconda install tasks, not at first boot.
- **Nested Xen works; the stock install doesn't boot as is.** With QEMU's
  `amd-iommu` on Cage, Xen 4.19.5 enables AMD-Vi ("IOMMU 0 Enabled"),
  SVM with HAP (4k/2M/1G) and HVM, and starts dom0, which then halts:
  `Xen hypervisor allocated kernel memory conflicts with E820 map`. The
  Linux PV dom0's kernel image is pseudo-physical 2-64 MiB, and Debian's
  `OVMF_CODE_4M.fd` marks 0x800000-0x807fff, 0x80b000-0x80bfff and
  0x811000-0x8fffff ACPI NVS (OVMF's SEC/PEI work areas, kept for S3
  resume). Same stall with `intel-iommu` on Copland (no serial then,
  so not confirmed it's the same line). Fix tried next: `-global
  ICH9-LPC.disable_s3=1`, which makes OVMF allocate those areas as boot
  services data instead; the guest keeps it (a Qubes guest never sleeps).
  **It works:** the EFI RAM map then has nothing below 0x7ed3f000 but
  usable RAM, and dom0 (Linux 6.18.51-1.qubes.fc41) boots on. It then
  oopses at 2 s in `print_s5_reset_status_mmio` (an AMD Zen initcall that
  ioremaps the FCH's ACPI MMIO at 0xfed80000, which QEMU's q35 doesn't
  have; under Xen PV the read faults): `Kernel panic - not syncing:
  Fatal exception`. Next: `initcall_blacklist=print_s5_reset_status_mmio`
  on dom0's command line (the debug ISO's, and `GRUB_CMDLINE_LINUX` in
  the kickstart's `%post`). The guest keeps it too, and a restore must
  carry it (it is in `/etc/default/grub`, a restored file, and in the
  regenerated grub.cfg). Both farm CPU types are AMD Zen, so every host
  needs it.
- **With both, the kickstart install completes** on Cage (amd-iommu,
  8 GiB): 7 min, 11 GiB written, "Configuring addons", `%post`, power-off.
  The installed disk boots GRUB on serial (`GRUB_TERMINAL="serial
  console"`), loads Xen 4.19.5 and Linux 6.18.51, and dom0 reaches
  systemd-cryptsetup's "Please enter passphrase for disk luks-UUID". The
  addon's template install doesn't appear in the install log:
  `initial-setup` is installed, so the templates and default qubes are
  presumably made at first boot (to confirm). Qubes's
  `GRUB_CMDLINE_XEN_DEFAULT` carries `console=none` and Xen takes the
  last `console=`, so `%post` replaces it rather than prepending.
- **First boot stops at `initial-setup`'s GUI**, by design: after LUKS
  (typed over serial; systemd-ask-password redraws its prompt with a `*`
  per key, so a driver must not take a redraw for a new prompt), qubesd
  and qmemman start, then initial-setup shows a "QUBES OS" spoke marked
  incomplete. In qubes-anaconda-addon (main and release4.3)
  `gui/spokes/qubes_os.py` has `completed` = `self.seen`, set only in
  `apply()` when a human leaves the spoke; kickstart values only pre-fill
  it (here they didn't even do that: the spoke showed Qubes's defaults,
  Whonix and sys-usb ticked; cause not settled). initial-setup reads
  `/root/anaconda-ks.cfg`. Qubes's own openQA (`tests/firstboot.pm`)
  clicks through it. Q0 drove it by QEMU `sendkey` from the monitor:
  Enter on the spoke, Tab order Done → Debian 13 → Fedora 44 → Whonix 18
  → Default → system qubes → disposable sys-firewall/sys-usb → disposable
  sys-net → app qubes → sys-usb (…), Space toggles, Alt+D Done, Alt+F
  Finish configuration; it then shows "Installing TemplateVM
  debian-13-xfce". **Q1 choice:** drive the same keys from make-qubes.sh
  (Qubes's own code path, as openQA), or `firstboot --disable` plus a
  first-boot unit of ours running the addon's tasks (`qvm-template
  install`, `qubesctl --all state.highstate`, …). Recommended: the keys;
  the unit would be our copy of Qubes's setup, drifting with each release.
  The stock menu passes `console=none` to Xen, so the probe uses a
  debug copy of the ISO (`q0-dbg.iso`: the same tree, both `grub.cfg`
  copies, the ISO9660 one and `efiboot.img`'s, replaced by one entry
  with Xen on com1 and dom0 on hvc0, `inst.text`, `inst.ks=hd:LABEL=QUBES_OEM`;
  made with `xorriso -boot_image any replay -map`).
- **Q0 PASS (Cage, amd-iommu, 8 GiB, 2026-11-14 14:15).** After the
  spoke, initial-setup installed both templates and made the default
  qubes (about 10 min). The probe then logged in on hvc0 and found:
  - os-release `ID=qubes`, `VERSION_ID=4.3`, `PRETTY_NAME="Qubes OS 4.3.2
    (R4.3)"`; Xen 4.19.5, `virt_caps pv hvm hvm_directio pv_directio hap`;
    dom0 4080 MiB (`dom0_mem=min:1024M dom0_mem=max:4096M`), 2955 MiB
    free of 8187 with three qubes running.
  - Disk: vda1 600 MiB vfat /boot/efi, vda2 1 GiB ext4 /boot, vda3 LUKS2
    `luks-UUID` → VG `qubes_dom0`: `root-pool` thin (20 GiB, tmeta 40 MiB)
    with thin `root` (20 GiB, ext4, 27.6 % used); `swap` linear 3.93 GiB;
    `vm-pool` thin (34.48 GiB, tmeta 36 MiB, 34 % used); `lvol0_pmspare`
    40 MiB. NVRAM `Boot0004* Qubes OS HD(1,GPT,…)/\EFI\qubes\grubx64.efi`.
  - grub.cfg: `multiboot2 /xen-4.19.5.gz placeholder console=com1 …
    dom0_mem=… ucode=scan smt=off gnttab_max_frames=2048 …`, `module2
    /vmlinuz-6.18.51-1.qubes.fc41.x86_64 placeholder root=/dev/mapper/qubes_dom0-root
    ro … rd.luks.uuid=luks-UUID rd.lvm.lv=qubes_dom0/root
    rd.lvm.lv=qubes_dom0/swap …`, `module2 --nounzip /initramfs-….img`.
    Anaconda also copied the installer's own extra arguments into
    `GRUB_CMDLINE_LINUX` (the blacklist appears twice).
  - Qubes: pools `varlibqubes` (file), `linux-kernel`, `vm-pool`
    (lvm_thin). Qubes dom0, debian-13-xfce and fedora-44-xfce templates
    (pvh), default-dvm, default-mgmt-dvm, personal, work, untrusted,
    vault (pvh AppVMs), sys-firewall (pvh DispVM of default-dvm), sys-net
    (**hvm**, with its stub domain `sys-net-dm`). No sys-usb, no Whonix.
  - `qvm-start work` 10 s, the Debian template 16 s, `qvm-run --pass-io`
    works (uname, os-release), `qvm-shutdown --wait --all` 8 s. No
    domain crashed. The only journal errors are parport DMA notes and
    initial-setup's hub warning.
  - **Thin LVs after one shutdown:** 26 in `vm-pool`, with chains: e.g.
    `vm-debian-13-xfce-private` ← origin `…-private-1794662077-back` ←
    origin `…-private-1794661636-back` (three deep), the same for its
    `root`; `vm-work-private` ← `…-1794662082-back`. Template root
    revisions differ in **virtual size** from their successor (a
    10 GiB `…-root-1794661610-back` beside 20 GiB roots: the template
    RPM's image was grown). While qubes run there are `-snap` LVs whose
    origin is the template's root (`vm-sys-net-root-snap` ← 
    `vm-fedora-44-xfce-root`) or the DVM's private, and `-volatile` LVs.
  - **No activation skip anywhere** (attrs `Vwi-a-tz--`): Qubes creates
    its snapshots with `-kn`. Gate 2's point 1 needs no `-K` for Qubes,
    but load must still make snapshots with the source's flag (lvcreate
    -s defaults to `-ky`).
  - Size: 22 GiB of qcow2 after setup and one round of qube starts. Kept
    at `/bkoscratch/qubes-q0/amd/disk.qcow2` on Cage for Q1.
  - Not run: intel-iommu and no-IOMMU (not needed: amd-iommu works),
    and the 10 GiB size (8 GiB works; keep 10 GiB for the check unit's
    five qubes).
- **Hosts:** Chopin ran it behind other sessions' reservations; Copland's
  free memory (14 GiB with 7 GiB of RAM-disk room counted) doesn't fit a
  10 GiB guest while other work runs there.

## What Q1 found (2026-11-14, Cage)

- **make-qubes.sh builds qubes43 unattended** (`testvm/make-qubes.sh`,
  `testvm/qubes/`: `qubes-drive.py`, `ks.cfg.in`, `install-grub.cfg`,
  `revisions.sh`, `bko-qubes-check.sh` and `.service`). Run 2 on Cage
  (`cmp-run.sh --reserve 0 10`, work dir `/bkoscratch/qubes-q1/qubes43`):
  install 435 s; first boot 938 s, of which initial-setup's templates
  and qubes ~11 min; the check boot ~3 min. The qcow2 is 18 GiB on disk
  (24 GiB apparent). The prepared ISO is
  `Qubes-R4.3.2-x86_64-bko-3472d477b6a7.iso` in the ISO dir.
- **initial-setup by keys works first time**: qubes-drive.py finds the
  focus from GTK's dotted focus ring rather than counting Tabs, and checks
  every box before Done (`setup-08-spoke-before-done.png`: Debian 13 +
  Fedora 44, Whonix 18 off, system and app qubes on, sys-usb off,
  vm-pool created).
- **Two driver bugs, fixed:** (1) `timeout` puts its command in a process
  group of its own, so `qvm-run --pass-io` run from the serial login shell
  read the terminal, got SIGTTIN and hung until the timeout ("seed in work
  after 300 s"); `revisions.sh` now starts with `exec </dev/null`, and
  bko-qubes-check.sh's qvm-run reads /dev/null too. (2) After `DONE PASS`
  the check boot's login failed: audit lines landed on the
  `dom0 login: ` line and the one Enter came before the getty; `login()`
  now presses Enter every 15 s until a prompt ends a line.
- **The check boot (run 2): every item PASS** — qubesd at once; starts
  fedora-44-xfce 9 s, debian-13-xfce 8 s, sys-firewall (already up with
  sys-net), work 10 s, personal 10 s; `qvm-run` in each gives its hostname
  and the round-2 seed's hash in work and personal; 11 qubes; all down
  in 9 s; LVM: 26 thin LVs, 14 with an origin, work's private chain 3.
- **Revision chains** (after revisions.sh; `revisions.txt`):
  `vm-work-private` ← `…-1794670270-back` ← `…-1794670226-back`, the same
  shape for personal, debian-13-xfce private and root; fedora-44-xfce root
  ← `…-1794670062-back` plus a lone 10 GiB `…-root-1794670030-back` (the
  RPM's image before it was grown); sys-net private ← one revision.
  **Qubes 4.3's default `revisions_to_keep` is 2, not 1**: personal (left
  at the default) keeps two as work does; so most volumes that have been
  used reach chains of 3. Every boot of the guest runs the check unit,
  which stops qubes and so adds revisions (bounded by the setting): the
  chains a dump sees depend on how many boots the guest has had.
- **Full build PASS on Chopin (run 5, 2026-11-14 21:31)**, from the
  committed scripts (24a3c78), picked by `testvm/pick-host`: install 750 s,
  first boot 1347 s (initial-setup ~17 min on the busier host), check boot
  168 s with 15 BKO-QUBES-CHECK items PASS, none FAIL (lvm: 26 thin,
  14 with origin, work's chain 3); qcow2 18 GiB on disk with the snapshot
  `fresh-install`; `vm-run-options` `--uefi --no-secure-boot --cpus 4
  --memory 10240`, `qemu-options` `-machine q35,accel=kvm,kernel-irqchip=split
  -device amd-iommu,intremap=on -global ICH9-LPC.disable_s3=1 -nic none`.
  The guest is `/bkoscratch/qubes-q1/qubes43` on Chopin (not yet in
  vm-store; *published 2026-11-18, see the Finishing plan*). An earlier Chopin run was cut short by the 18:13 host reboot
  for the backports upgrade. Queueing note: on Cage and Copland (ceiling
  10.2 GiB) a 10 GiB reservation sits first in line for hours while
  smaller jobs pass it; Chopin holds its turn. *(Out of date for Cage:
  since 2026-11-29 it has 64 GB and a 30G RAM disk.)*
- **The ram-sizes.tsv row moves to Q7**: its numbers are ht1.sh's measured
  peak, which only a HoltTest1 run gives.
- **vm-run can't boot qubes43 yet**: it has no word for `amd-iommu`,
  `kernel-irqchip=split` or `ICH9-LPC.disable_s3`. make-qubes.sh writes
  them to `WORK_DIR/qemu-options`; vm-run needs an option for them before
  Q7 (a shared file). *(Done 2026-11-15: `vm-run --qemu-options`.)*

## What Q2-Q4 built

Written 2026-12-02 from the code in `main` (the Finishing plan's F2). No
run on the guest has checked any of it end to end: it is held by unit
tests and by `holt/src/scenarios.rs` (below). Line numbers move, so the
references are to files and functions.

### `dump` (`holt/src/qubes.rs`, called from `report.rs`'s `build_with`)

- **Which systems.** `osrel.rs`'s SUPPORTED row is `("qubes", "4", "Qubes
  OS 4.3")`, matched by the major; `check_supported` refuses 4.0-4.2 by
  the minor. `os.product` is "Qubes OS 4.3" (`product`).
- **`storage.qubes`** (`read`, `parse_xml`): from dom0's
  `/var/lib/qubes/qubes.xml`, when os-release says `ID=qubes`. The pools
  (`name`, `driver`, and where they are there `volume_group`,
  `thin_pool`, `dir_path`, `revisions_to_keep`) and every qube's volumes
  (`qube`, `class`, `volume`, `pool`, `vid`, `revisions_to_keep`,
  `size_bytes`, `snap_on_start`, `save_on_stop`, `rw`), nothing else of the
  file. An unreadable file is a warning. `volume_of` finds the qube an LV
  belongs to by its `vid`: the LV itself, its `-snap`, or a
  `-TIMESTAMP-back` revision.
- **Raw volumes** (`raw_volumes`): each raw LV's dm device gets
  `raw_volume` {`image`, `why`, and `qube` and `volume` when qubes.xml
  names it, and `activated`}, and `storage.backup_sources` gets an entry of fstype `raw`
  with `from: null` and the path `/.bko-holt/raw/VG/LV.img`. The rule, in
  order: a mounted LV never, nor one in use under what load makes on it
  (`stacked_in_use`, immutable-1, 2026-12-19: a holder in sysfs that load
  makes again (`made_again`: a LUKS container, an md array or an LV of
  another group on it), open whether or not anything on it is mounted; or a
  device the kernel lists for a mounted btrfs or bcachefs, under
  `/sys/fs/btrfs/UUID/devices` or `/sys/fs/bcachefs/UUID/dev-N/block`, so
  not a thin snapshot that only shares its UUID. A holder load doesn't make
  (a kpartx partition mapping, a hand-made linear, dm-integrity, bcache, a
  plain dm-crypt) keeps the LV raw, as before (audit b1 review): load
  writes its image with nothing over it, and would otherwise make it empty
  and lose a disk image. Not a ZFS pool's member: ZFS shows no holder, and
  a thin snapshot of a member has the same labels; load refuses a pool it
  would make over a raw volume, below); a Qubes
  `volatile` volume never; a volume
  qubes.xml names, with its revisions and `-snap`; a thin snapshot; the
  origin of one; an LV holding a partition table; an LV holding nothing
  bko-holt recognises, or a type load can't make (`MADE`); a PV of a volume
  group that lies on idle LVs alone and has no active LV (`inner_vgs`: a
  guest's, straight on its disk; 2026-12-03). An unmounted
  filesystem load can make stays a filesystem, unless a dump activated the LV
  (below). Except for the qubes.xml
  lines the rule is every system's, not only Qubes's.
- **dump doesn't write the images.** It lists them; whoever makes the
  backup copies each LV sparse to its path in the tree (the entry's `note`
  gives a `cp --sparse=always`). In the farm that is `ht1-offline.sh`,
  which writes the SHA-256s too. The image's SHA-256 may go beside it as `VG/LV.img.sha256` (`sha256sum`'s
  output), which load then checks the image by.
- **Inactive LVs, read** (`activate_inactive`, `Activated`; the policy the
  user chose 2026-12-02, dump reads them and load refuses only what stayed
  unread, because Proxmox VE 9 makes its guests' LVs with autoactivation
  off, so a stopped guest's disk is normally inactive; before that only LVs
  with activation skip): as root, the visible thin, linear and striped LVs
  that have no device are activated before the dump, one by one, with
  `lvchange --activate y` (`--ignoreactivationskip` for the `k` flag), and
  deactivated when the dump ends, by a panic too. A linear or striped LV is
  activated with a one-LV `activation/read_only_volume_list`. A thin one
  can't be: LVM then loads its pool's table read-only as well, and the kernel
  refuses it ("thin-pool: target type may not be included in a read-only
  table", whether the pool is active or not; found on LVM 2.03.31 with Linux
  7.2, 2026-12-02, so the older code for activation skip never worked for a
  thin LV either). So it is activated plainly and `blockdev --setro` set on
  its device at once; where that fails it is let go, and where it can't be
  let go at the end (something opened it since) it gets `--setrw` back. A
  failure is a warning. A thin LV brings its pool up
  with it, read-write as ever (`thin_check` runs); LVM takes an unused pool
  down with its last thin LV, and one that was down and stays up is
  deactivated. On Qubes all the LVs are normally active (its snapshots are
  `-kn`, Q0), so this does nothing; a volatile volume is never activated.
  A guest that is started while they are activated (2026-12-22): each LV is
  looked at again (`dmsetup info`) just before its `lvchange`, and one that
  is active by then is left as any running guest's: not let go, not in the
  record. Activated once more, its device would be read-only under that
  guest: by `--setro`, or, a linear one's, by a new table (by its source, LVM
  skips an active LV only where its mode is what `read_only_volume_list` asks
  for; not tried). But if the record of a dump that still runs names it, it
  is that dump's, which began at the same time: raw here too. A thin one that
  something keeps open for a second before its `--setro` stays read-write;
  it is the dump's as the others are, but LVM doesn't let it go while it is
  open. (Udev looks into a new device too, and closes it.) After a stop
  signal (a Ctrl-C ends a look as well) nothing more is activated or set
  read-only. The moment between a look and the command is left.
- **A dump that is ended early** (2026-12-22; before that it left them
  active, and the next dump took one with a plain filesystem for a running
  guest's: not in the backup, made empty by a restore, without a word).
  Before the first `lvchange` the dump writes a record,
  `/run/bko-holt/dump-lvs.PID.START` (0600: this boot's ID, its pid and when
  that process started, the LVs, the pools they bring up); it goes when they
  are let go.
  - *SIGINT, SIGTERM and SIGHUP* are held back from then on
    (`sys::HeldSignals`): the dump finishes its step (`Activated::go_on`),
    lets the LVs go, writes no layout and dies of the first signal that
    came. A second Ctrl-C ends it at once; a second SIGTERM or SIGHUP
    doesn't (`timeout` sends two, and so does a dropped ssh session;
    `timeout -s INT`'s two may end it at once). With nothing to activate,
    the signals do what they always did.
  - *Killed* (SIGKILL, that second Ctrl-C): the next dump (`leftovers`), before
    it looks which LVs are inactive, reads the records of this boot whose
    process is gone, and lets go what of them is active, read-only
    (`blockdev --getro`) and not open. Then it activates them for itself, as
    ever. One that is open, or read-write (its dump was killed between a thin
    LV's `lvchange` and `blockdev`, or somebody activated it since), stays, is
    raw all the same, and is said; one that is both is a guest's by now, and
    as any active LV (its record stays, as a dump that can't let a thin LV go
    sets it read-write too). Those of a dump that still runs are raw here
    too, and its own to let go. On the rescue stick no record is looked at
    while a source is open: `source open` activated its LVs, read-only as
    well.
- **Left alone**, each with its reason in the warning (below): RAID, cache,
  VDO and mirror LVs, classic snapshots and their origins, external origins
  and thin LVs with one; a VG with a lock type, a clustered or shared, an
  exported or partial one, one of another system ID; a VG that
  `/etc/pve/storage.cfg` gives as shared `lvm` storage, or on a Proxmox whose
  /etc/pve isn't mounted any linear LV (it may be in use on another node); a
  VG lying on an LV or a ZFS volume (a virtual machine's); with
  `--only-disk`, a VG with no PV on a chosen disk (the skipped ones too,
  which before 2026-12-02 were activated whatever disk they were on). The
  list is taken before anything is activated, so a VG inside an LV the dump
  activates isn't touched.
- **What the dump activated is raw** (`raw_volumes`): whatever it holds but
  swap, as nothing mounts it and no backup of files has it; `activated:
  true` in its `raw_volume`, and a warning names them (but for activation
  skip on a qube's volume or a thin snapshot, raw anyway): the backup must
  activate them too. ABRoot's own two, backed up as files, are excepted.
- **Inactive LVs, unread** (`inactive_lvs`, `warn_inactive`; 2026-12-02,
  before that silent): a visible LV, not a pool, that has no dm device after
  that; a warning per VG and reason names them and why they weren't read.
  Not named: a volatile volume (`is_volatile`: by
  qubes.xml, else on Qubes by the name `vm-QUBE-volatile`), a thin LV with
  0 mapped bytes or in a pool with 0 data in use (only `dmsetup status`
  knows either, not LVM's metadata), and the LVs of a VG that lies in raw
  volumes.
- **Active LVs mounted nowhere** (`warn_unmounted_lvs`; 2026-12-22, before
  that silent until load's note): one warning names those with a filesystem
  load makes that no backup source has: a running container's (mounted in
  the container alone), or one somebody activated by hand. And those with
  what nothing here has open (`unopened`), a running virtual machine's
  straight on its disk: a closed LUKS container, a member of no md array in
  the dump, a PV of no group in it, or a device of a ZFS pool that isn't
  imported, for which load refuses the dump (said in a warning of its own
  alone, `ZFS: the ZFS pool NAME (GUID N) on ... isn't imported: ...`,
  `idle_pool_warnings`). Of one a guest activated while the dump
  ran (left as any running guest's, above), which the dump never read,
  whatever else it holds but swap: a PV of a group the dump has, an XFS's
  external log, a cache device, any other type. Not named: a raw
  volume, an LV of a VG that lies in raw volumes, a layer of an LV, a classic
  snapshot, a volatile volume; nor a pool's with an imported one's name
  (a warning of its own says it). (The rescue stick's backup stops before its
  dump: `source open` refuses a filesystem nothing mounts, `uncovered`.)
  On a system whose backup is its own partitions (KDE Linux, SteamOS and
  others) it doesn't say to mount one and back up again, which gets it into
  no backup there, but to back it up another way.
- **Thin usage** (`thin_usage`): `data_used_bytes` and
  `metadata_used_bytes` on each pool and `mapped_bytes` on each thin LV,
  from one bare `dmsetup status` (one per device if that fails). Every
  system with thin LVs gets them.
- **Two devices, one filesystem UUID** (`report.rs`, `resolve`): the
  mounted device wins, so a revision of an ext4 volume doesn't take
  fstab's `UUID=`.
- **`boot.xen`** (`xen_json`): on any system whose `/boot` holds
  `xen-*.gz`: `version` (the newest), `versions`, `hypervisors`,
  `grub_d_20_linux_xen` (whether the script is installed),
  `cmdline_xen_default` and `cmdline_linux` from `/etc/default/grub`,
  `grub_cfg` (the first of `/boot/grub2/grub.cfg`,
  `/boot/efi/EFI/qubes/grub.cfg`, `/boot/grub/grub.cfg` that reads) and
  `entries` (each `multiboot2` menu entry with its `module2` lines).
  `boot/packages.rs` lists `xen`, `xen-hypervisor`, `xen-runtime`,
  `qubes-core-dom0`, `qubes-release` and the rest.
- **Redaction** (`redact/tables.rs`): `qubes_dom0`, `root-pool`, `vm-pool`
  and host `dom0` are generic; `GENERIC_QUBES` and `generic_qube` keep the
  stock qubes, the `fedora-N-*` and `debian-N-*` templates, `whonix-*` and
  `NAME-dm`. Any other qube's name is redacted.

### Thin snapshots in `load` (`load/commands.rs`, `load/rawvol.rs`)

- **`thin_of`** reads each VG's pools and thin LVs and now refuses only: an
  external origin; a snapshot whose origin isn't a thin LV of the same pool
  in the dump; a loop of origins; and what it refused before (a pool on
  RAID or cache, a striped metadata LV, differing data stripes, a PV that
  isn't allocatable, a pool or thin LV of more than one segment, a thin LV
  whose pool isn't in the group). Several pools per VG are tested in the
  scenario (root-pool and vm-pool).
- **Order** (`thin_forest`): the LVs without an origin in `device_id`
  order, then each snapshot after its origin, breadth first, siblings in
  `device_id` order.
- **Assemble** (`vg`): `lvcreate --type thin-pool` for each pool and
  `--type thin` for each LV without an origin, one command per LV;
  snapshots are skipped. `pool_use_note` adds a plan line per pool: the
  sizes it is made with, what the source used, the count of thin LVs and
  snapshots and the sum of their virtual sizes. Used data or metadata above
  the pool made here is a problem; a dump without the figures gets a note
  only.
- **Restore** (`thin_restore`, after the archiver's restore and btrfs's
  shared snapshots): the raw LVs that aren't thin, then each VG's pools, LV
  by LV in forest order. For a snapshot: `lvcreate --snapshot VG/ORIGIN -n
  NAME --setactivationskip y|n` (the source's flag) with its tags, left out
  when `lvs` already finds it; then, when its virtual size isn't its
  origin's, `lvresize --yes --fs ignore -L` to its own (a template root
  grown from 10 to 20 GiB); then, with activation skip, `lvchange --activate
  y --ignoreactivationskip`. Its image is written straight after, before
  any snapshot of it is made. A read-only one gets `lvchange --permission r`
  in close. The done-checks (`thin_snapshots`, 2026-12-03; assemble's asked
  for the snapshots before, so every `--commit` of such a layout stopped
  there): assemble is done without them, restore with `--repo` only with
  them, by node or, not active, by `lvs`; not root, the row is unknown.
  A `-snap` is made like any snapshot, with a word in its step;
  a volatile volume (`is_volatile`) stays empty, with a note.
- **Refused** (`thin_problems`, with or without `--repo`): a thin snapshot
  with no dm device in the dump (inactive then; `--accept-empty` makes it
  an empty thin LV of its own, without an origin), or one the dump didn't
  take raw (mounted, or something on it open, or an older dump). A snapshot
  gets its content only from a raw image. A raw snapshot whose origin isn't
  a raw volume gets a note: it shares little with the restored origin, so
  the pool needs room for both in full; where no backup source has the
  origin's files (`files_backed_up`: none is on it, or on its btrfs; a LUKS
  container open on it with its filesystem unmounted), the note says the
  origin comes back empty and the pool needs room for the snapshot in full.
- **Refused** (`raw_stack_problems`, immutable-1, 2026-12-19): a raw volume
  that assemble or format makes something on (an md array, a LUKS
  container open on it, a volume group or ZFS pool load makes, a btrfs
  over it and a device that isn't raw): its image would be written under
  what load made and restored files through, and the volume would come back
  as neither. Each says what to do (`RawUnder`, audit b1 review): an md
  array, a LUKS container, a group with an active LV on this LV (a holder;
  the group's other PVs don't count) or a btrfs that was mounted only a
  dump from before `stacked_in_use` has, so dump again; a group whose LVs
  on it (by their segments' PVs, `vg_under`) were inactive or a btrfs
  nothing mounted a dump again has too, so activate them or mount it
  first; a group no LV of which has extents on it (a PV of free space) any
  dump has, so take the PV out of the group first; a ZFS pool any dump of the
  unchanged system has (ZFS shows nothing on its members), so change first
  what the dump's warning says (`dump_warnings`: usually, remove the thin
  snapshots of the LV the pool is on), then dump and back up again. So too where the backup has no image of the volume,
  with `--accept-empty` or without it (2026-12-24): nothing would be written
  under what load makes there, but of an older dump's btrfs fstab may name
  the raw device, which `mount` leaves out, and a plan can't say which parts
  of a mounted btrfs, pool or group the backup has no files of. The refusal
  is `raw_image_missing` then, one for each thing made on the volume: it
  names the missing image and says that the source must be dumped and backed
  up again (a ZFS pool's: that bko-holt can't restore it). Nothing offers
  `--accept-empty` for such a volume: not load's words, and the problem has
  no `lv`, which bko-stick-restore and bko-rescue go by. A thin
  snapshot of a mounted btrfs's device, idle, has its fsid and devid but
  isn't a device of it: storage.btrfs gives it an entry of its own
  (`copies_apart`: one sysfs doesn't list, mounted nowhere, with nothing
  over it or its disk, with a listed one's devid), so load makes the btrfs on its devices alone and the
  snapshot stays raw; an older dump listed it among the btrfs's devices.
  A thin pool's own devices (its `_tdata` and `_tmeta`, its `-tpool`, the
  visible pool LV, and the LVs of its VG only they hold: a raid1's
  `_rimage_N` and `_rmeta_N`, a cache's `_corig`, `_cdata` and `_cmeta`,
  which lvm2 gives no layer of their own; `probe::lvm::thin_pool_own`,
  one rule for dump and load) show the superblock of the thin LV written
  first into the pool: none is a btrfs's device or holds what an fstab
  or crypttab tag names, and load drops them from an older dump's
  storage.btrfs (audit b1 U2, D2). Load still refuses a pool on RAID or
  cache (`thin_of`, above).
- **Refused too** (`unread_problems`; 2026-12-02): any other thin LV, and
  any linear or striped one, that `inactive_lvs` finds in the dump, so
  nothing read it. Load made the first empty and the second
  (`vgcfgrestore`) with whatever its place on the target disks held, without
  a word. The dump's layout alone decides, so an older dump with such an LV
  is refused as well. `--accept-empty VG/LV` (repeatable) makes one a note:
  the thin one empty, the linear or striped one with its signatures, first
  4 MiB and last 1 MiB cleared. A name that isn't such an LV is a problem.
- **A note** (`unmounted_lv_note`) for an active LV mounted nowhere whose
  filesystem load makes: it stays empty, as before. Since 2026-12-25 (the
  user) `only_copy` refuses it too, until `--accept-empty VG/LV`, where a
  target holds its physical volume right now, as the source's own disk does
  (load/unbacked.rs `lost_lv`), and so one mounted only in part or hidden: a
  yes for each running container on an LV. Not a volatile volume. Another
  (`closed_lv_note`, 2026-12-03) for an active LV holding a closed LUKS
  container, a PV of no volume group in the dump or a member of no md array
  in it: load makes nothing on it. Not for one with the container open, or
  in a group or array that load makes.
- **Autoactivation** (2026-12-03): off on the source for a pool, a thin LV
  or a thin snapshot (`NOAUTOACTIVATE`) is off again, by `lvchange
  --setautoactivation n` after each is made. Tried on LVM 2.03.31: lvcreate
  refuses `--setautoactivation` with thin pools, thin LVs and snapshots
  (Proxmox's lvm2 is patched), a snapshot doesn't inherit it, and
  vgcfgrestore keeps the group's and the linear LVs'.
- **A VG or ZFS pool in raw volumes alone** isn't made (`in_raw_volumes`):
  it comes back with their bytes.  But a pool that was imported is made (on
  an LV with a thin snapshot, say), and its files are restored into it: it is
  refused like the others above where the image is to be written
  (`imported_on_raw`, 2026-12-24).  The dump says so of any pool on a raw
  volume that load refuses it for, and what helps (`dump_warnings`; of one
  that isn't imported, or only has an imported one's name,
  `idle_pool_warnings`).
- **Without `--repo`** neither snapshots nor raw volumes are made;
  `thin_by_hand_note` says so.
- **`--fit-largest`** (`load/fit.rs`): pools and thin LVs hold no extents
  of their own, so a VG with them is fitted through the pools' data LVs. A
  VG that grows gives all its new extents to the largest pool
  (`grow_pool`); a pool may shrink to its `data_used_bytes` and no further,
  and is refused when the dump has none (`pool_shrink_ok`). Metadata keeps
  its size.
- **The rescue system** must have LVM's thin-pool segment type,
  `thin_check` and dm-thin-pool (`plan.rs`, `thin_problems`; the vanilla3
  work's, unchanged).

### Raw volumes in `load` (`load/rawvol.rs`)

- `format` leaves a raw device alone (`is_raw_volume`), and the main
  restore leaves `/.bko-holt/raw/**` out (`raw_globs`).
- Each image is streamed by the archiver's `dump` of that one file
  (`dump_argv`: `rustic dump SNAPSHOT:PATH`, or restic's two arguments)
  into `bko-holt raw-write --size BYTES --chunk BYTES /dev/mapper/VG-LV`
  (`raw_write_script`); a failed dump fails the step.
- **Looked for first** (`load/rawlist.rs`, 2026-12-03): with `--repo`, the
  plan's checks, which every writing run makes again, list `/.bko-holt` of
  the snapshot once (`rustic ls --json --long --recursive
  SNAPSHOT:/.bko-holt`, or `restic ls --json --recursive SNAPSHOT
  /.bko-holt`; a rustic before 0.12 refuses `--long` there and is asked
  without, for the names alone). An image missing, or of another size, is the problem
  `raw_image_missing`, and so is a listing that fails. `--accept-empty VG/LV`
  answers a missing one (2026-12-22) of a volume that load makes nothing on
  (`raw_stack_problems`, above, refuses the others): the LV is made empty, as
  one nothing read is, and it is refused for an image that is there; one
  stage alone that
  neither wipes, makes nor fills the LV (`--only format`, `mount`, `boot`,
  `close`) takes it without having looked. It doesn't answer an fstab line
  that names the LV where load makes that filesystem on another device and
  the dump found it there: the backup's files under it would be restored
  nowhere (`mount`). Snapshots of an LV that
  comes back empty share nothing through it any more: the plan adds what all
  but the largest of them had mapped to the pool's use (at most what all that
  stay had mapped), and refuses a pool that can't hold it (`pool_unshared`).
  What the empty LV alone had held stays counted: LVs whose common origin was
  removed may share it, and no figure in the dump rules that out.
  What snapshots shared only with each other, and zeros over what their origin
  was given since, take room the source didn't use, and the dump can't tell how
  much: where the most it can be is over the pool, a note
  (`pool_snapshots_note`; the most by the figures of the LVs' origins, so too
  little where LVs share through an origin that was removed). An origin that is
  filled from files, not from an image, shares nothing with its snapshots after
  the restore, and is counted so.
  Not looked: `--only
  boot`, `close` and `status`, a layout with no image, and a plan without
  `--commit` that would have the archiver ask for the password (a note).
- **`raw-write`** (`write_diff`) compares each chunk (the pool's chunk
  size; 64 KiB for an LV that isn't thin) with what the device *now* holds
  and writes only those that differ. A fresh thin LV reads zeros, so zero
  runs stay unprovisioned; a snapshot gets only what differs from its
  origin. An input shorter or longer than `--size` is an error; past the
  input's end the device is made zero where it isn't. An LV's image has no
  SHA-256 in the dump (a raw *partition*'s has, below). Where the listing
  shows `IMAGE.sha256` beside the image, the step reads it back first and
  `raw-write --sha256-file` checks the image by it, failing after the
  writes; else length is all that is checked. The plan's hash is the same
  either way (`planned_argv`), so a resume's `--only boot`, which doesn't
  look, is still the plan reviewed.
- A stick's backup streams the images into the repository itself
  (stick-backup.md, "Raw volumes").
- `qubes_note` sums the raw volumes up by qube in one note; the plan still
  has a line per LV.

`rawpart.rs` (2026-11, for GNOME OS) is the same idea for GPT partitions:
images under `RAWPART_DIR` by PARTUUID, a SHA-256 each, the same
`raw-write`. Qubes has none of them.

### The Xen boot arm (`load/qubes.rs`)

- **Refused** (`qubes_problems`): before 4.3; booting by BIOS
  (2026-12-03); root on btrfs in fstab, or a
  `file-reflink` pool; an `lvm_thin` pool of qubes.xml that isn't a thin
  pool of the dump's LVM.
- **Boot stage** (`qubes_boot_cmds`, `boot_stage`'s grub arm on UEFI, ahead
  of the generic `/boot/grub2` one): after the generic dracut step,
  os-prober is bound over with `true`, `grub2-mkconfig -o CFG` runs in the
  chroot (CFG is `boot.xen.grub_cfg`), os-prober comes back, and
  `xen_check` fails the stage unless CFG has a `multiboot2 ... /xen` line.
  No GRUB is installed: `EFI/qubes/grubx64.efi` and `EFI/BOOT/BOOTX64.EFI`
  come back with the ESP. Nothing in `/etc/default/grub` is rewritten.
- **Problems:** shim, a dump without `boot.xen`, no `20_linux_xen`, or an
  `rd.luks.uuid=` in `GRUB_CMDLINE_LINUX` that names no LUKS container of
  the layout. Shim is an ESP's file (`shim*.efi`, MokManager, the fallback;
  `qubes_shim`, 2026-12-03), not `boot.loader.via_shim`, which in a dump
  made offline is the rescue system's (its MOK variables); only a dump that
  lists no ESP file is taken at that word.
- **NVRAM** (`qubes_entry`, skipped with `--no-nvram`): a "Qubes OS" entry
  for `\EFI\qubes\grubx64.efi`, made when the source's boot order had none
  for it on the layout's disks.

### Tests

`scenarios.rs`: `qubes_guest` (two pools, 26 thin LVs in vm-pool of which
13 are snapshots, chains of three, a grown template root, one
activation-skip revision, a volatile volume, a leftover `-snap`, an ext4
with dom0's root's UUID), `qubes_refusals` (external origin, pool too
small, origin missing, btrfs root, 4.2), `qubes_inactive_lvs`,
`inactive_lvs_read`, `unmounted_lv_is_said_to_stay_empty`,
`inner_volume_group_comes_with_its_raw_volume` and
`qubes_thin_usage_from_one_dmsetup`; unit tests in both `qubes.rs` files,
`rawvol.rs`, `osrel.rs`, `fit.rs` and
`holt/src/load/commands/tests/lvmtext.rs`
(`thin_pools_that_load_cant_make_are_refused`).
`scenarios/rawvol.rs` (2026-12-03): `closed_lv_is_said_to_stay_empty`,
`guest_vg_straight_on_an_lv`, `autoactivation_off_comes_back`,
`raw_images_are_looked_for_first`, `raw_images_not_looked_for`,
`raw_images_in_the_plan`, `unread_lvs_are_coded`, `qubes_boot_refusals`
(BIOS, shim, no `boot.xen`, no `20_linux_xen`, a wrong `rd.luks.uuid=`) and
`qubes_nvram_entry`.
Not tested: the `file-reflink` and missing-pool refusals. The corpus has
qubes43's dump and golden plan since 2026-12-27 (F7).

### The rigs

- **`vm-run --qemu-options FILE`**: FILE's words go before vm-run's own
  devices; `-nic none` leaves out its network card. `make-qubes.sh` names
  it in the guest's `vm-run-options`.
- **SticTest1** (`testvm/stictest1/qubes43/check.sh`): dom0's root alone,
  offline, from `vm-mount --ro --key` (LUKS opened, LVM activating
  `qubes_dom0` from throwaway snapshots of its PV); both tools, all four
  directions, node identity, a restore over a changed tree. dom0's root's
  two sockets are left out and checked to be in neither snapshot. The qube
  volumes and the whole-disk needs are LIMITs. Runs under `--reserve 16 4`.
- **HoltTest1** (`ht1-offline.sh`'s `qubes` kind, handed over by `ht1.sh`;
  needs the UEFI rescuer and nested KVM): the source boots and its
  `BKO-QUBES-CHECK` lines are kept; `QUBES_DUMP`, in the rescuer on a
  throwaway overlay, opens LUKS, activates `qubes_dom0`, mounts dom0's root,
  /boot and /boot/efi read-only and runs **`bko-holt dump --only-disk vdb`
  chrooted there**;
  `qubes_backup` mounts an overlay with `vm-mount --key` (`qubes_mount`),
  copies and checksums each raw volume (`qubes_raw_pass`) and makes one
  rustic-bko snapshot; load runs with `--key-file` and `--no-nvram`;
  `qubes_verify` compares fsmeta and the raw checksums, boots the restored
  disk on a copy of the guest's NVRAM, and judges. Only rustic-bko is used.
- **judge.py `qubes`** (`judge_qubes`): each snapshot's origin by name and a
  new LV UUID, each LV's activation skip, each pool's used data **and
  metadata** within 5 % (`QUBES_POOL_PCT`), each raw volume's SHA-256, and
  `raw_volume`, `storage.qubes` and `boot.xen` equal to the source's.
  **`qubes-check`** (`judge_qubes_check`): the restored boot's lines
  against the source's. `qubes_thin_why` excuses device and transaction
  ids, used and mapped bytes in the general judge.

### Where the code differs from the design above

| Design | Code |
|---|---|
| dump runs as `dump --disk DEV` | `--disk` is for systems that can't run bko-holt (Redox, Sculpt); Qubes's dump is the plain Linux one, chrooted into dom0's root in the rescuer. `ht1-offline.sh`'s report line still says `--disk` |
| dump stores each `vm-*` LV as a sparse image | dump lists them; the backup makes the images |
| Raw rule: qubes.xml's `vm-*` plus LVs nothing can mount | also any unmounted thin snapshot and any origin of one, on every system |
| `boot.xen` needs a `20_linux_xen` menu too | `/boot/xen-*.gz` is enough; a missing `20_linux_xen` is load's problem to raise |
| `lvcreate` batched, plan grouped by qube | one command and plan line per LV, plus one note summed by qube |
| `thin_delta` as a faster way | not used |
| `rd.luks.uuid=` rewritten if the LUKS UUID changed | never rewritten; load keeps the UUID, and a mismatch is a problem |
| An NVRAM entry "Qubes" | "Qubes OS", the installer's own name (Q0) |
| `--fit-largest` "may grow `vm-pool`" | the largest pool by data, whichever it is |
| A 50-LV scenario | 26 in vm-pool, as Q1 found |

### What F6 found (2026-12-27)

HoltTest1 `qubes43` passed three times on Chopin, on /bkoscratch
(`HT_RAM=0`), with a bko-holt built from this tree (`HT_HOLT_BIN`):

| Run | Result | Disk peak | Memory peak (anon) | Time | Written |
|---|---|---|---|---|---|
| `qf7a` | PASS | 33.9 GiB | 10.0 GiB | 2639 s | 59.1 GB |
| `qf7b` | PASS | 34.4 GiB | 10.1 GiB | 2543 s | 59.7 GB |
| `qf7c` | PASS | 34.1 GiB | 10.1 GiB | 2578 s | 59.4 GB |

In `qf7c`, 23 raw volumes (28 GiB sparse) made a 6.4 GiB repository; fsmeta
had 0 differences (13 paths are the boot stage's), the dumps 0, `judge.py
qubes` 0, and the restored boot's 15 checks passed and equal the source's.
Not run on Cinqcent or Clementi yet.

**The SELinux labels.** dom0 has a policy, a kernel without SELinux, and
labels on /boot and its lost+found alone. What the source had in /boot or
/etc/kernel without a label ends without one, also where the boot stage made
the file again (user, 2026-12-27): layload.md, the boot stage's item 7.

### What was unsettled until F6

Answered by `qf7c`:

- A chrooted dump sees the Qubes disk alone: the dump's `storage.disks` is
  `vdb` (`QUBES_DUMP` passes `--only-disk vdb` since 2026-12-02).
- dom0's LVM lists the VG in that chroot: the pools, the thin volumes and
  their origins are all in the dump.
- Pool use comes back within the judge's limits (no more than 5 % above the
  source's, sharing no more than 5 % below; less use is fine). root-pool's
  data went from 5,915,017,216 to 5,907,742,720 bytes, vm-pool's from
  12,702,515,200 to 12,086,083,584 (4.9 % less); their metadata went down by
  2.4 % and 5.4 %.
- `boot.xen`, its entries included, and the check's `lvm` line are equal
  after a restore.
- The listing of the raw images, their sidecars and the group's
  `vgcfgrestore` and `lvcreate` ran against a real repository and group.

Still open:

- The chrooted dump lists the harness's own share, `/mnt` (9p, on no
  device), in `storage.backup_sources`, because `QUBES_DUMP` binds it there.
  The backup doesn't take it and load mounts nothing for it; golden_plans.rs
  passes over a VM host's share that fstab doesn't name.
- A snapshot of a *mounted* origin (none on Qubes; possible elsewhere): its
  whole image is compared with a filesystem restored file by file, so
  little is shared, and the fit check, which counts the source's use,
  doesn't allow for that.
- `qubes_entry` is not run by HoltTest1 (`--no-nvram`); `qubes_nvram_entry`
  tests its commands.
- `lvchange --setautoactivation n` in load has run in scenarios only: no
  volume of qubes43 needs it (its plan has none).

## Finishing plan (2026-12-01)

**Where it stands.** Paused 2026-11-15; the two agents' partial work went
into 08f427ff with other sessions' work and has since been carried by
later commits (RustAudit1, raw GPT partitions, thin-use reads):
- Q2-Q4 code is in main: `holt/src/qubes.rs` (dump side: qubes.xml,
  boot.xen), `holt/src/load/qubes.rs` (boot arm), `holt/src/load/rawvol.rs`
  (raw volumes), thin snapshots in `load/commands.rs` (`thin_of` now
  refuses only external origins), osrel/redact/packages rows, ~80 lines of
  Qubes scenarios. Never checked end to end on the guest.
  *(Corrected 2026-12-02: of what Q2 was to lift, only external origins
  are still refused, plus a missing or looping origin; and the scenarios
  are ~800 lines.)*
- Rigs: `vm-run --qemu-options`; HoltTest1's offline arm for `qubes43`
  (`ht1-offline.sh`, `ht1.sh`, `judge.py`, README 1Obscure row, an est.
  `ram-sizes.tsv` row); SticTest1's manifest/limits entry and
  `stictest1/qubes43/` (one fix on 2026-11-16, so it has met the guest at
  least once; its result isn't recorded); Test2's `holt/spec.json` paths.
  *(Corrected 2026-12-02: the results are recorded. `t2 ledger show --cell
  stic:qubes43` has a FAIL on 2026-11-16 and then PASS on Chopin again and
  again from 2026-11-18, on committed code from 2026-11-19, to
  2026-11-24.)*
- The guest is in `chopin:~/backotter-work/vms/qubes43` (with
  `fresh-install`), not in vm-store. *(Corrected 2026-12-02: it is in
  Chopin's vm-store, published 2026-11-18 as `ib3c4fcd6f067d1a7`; no cache
  host has it linked.)*
- Missing: Test2 registration proper (classes.json family/uefi/
  `nested_virt`, guest/spec.json, estimates, counts), the corpus entry
  and golden plan (Q5), the docs (Q8: this spec's built sections,
  layload.md), and every real run (SticTest1, HoltTest1, Test2).
  *(Corrected 2026-12-02: SticTest1 has run; GuestTest2, HoltTest1 and
  HoltTest2 haven't.)*

**Steps** (F = finishing; code at High effort via agents; runs on the
host `pick-host` gives, which for a 10 GiB guest is Chopin or Cinqcent):

| Step | What | Kind | Est. |
|---|---|---|---|
| F1 | Health check: `cargo test` for holt (warm dir), Test2's unit tests, shellcheck of the Qubes scripts; fix whatever the 11-15 pause left broken. Clear the stale `commands.rs` hold in the shared notes. | code | 0.3 d |
| F2 | Docs (Q8): a "What Q2-Q4 built" section here from the code as it is (thin snapshot order and sizes, raw volume capture and changed-block writes, the Xen arm, what dump reads from qubes.xml); layload.md's thin-snapshot, raw-volume and Xen paragraphs; holt/README already lists Qubes. | docs | 0.3 d |
| F3 | Test2 registration (Q9): classes.json (Obscure, uefi, a `nested_virt` flag and big-host-only placement), guest/spec.json (GuestTest2's check = `qubes-drive.py check`), estimates.tsv, plan/world counts, p2 goldens re-blessed; `holttest1all.batch` gains qubes43 once F6 passes. | plumbing | 0.5 d |
| F4 | Publish qubes43 to vm-store from Chopin (weekly push to Bigfoot), marked big-only, so Cinqcent can run it too. | plumbing | 0.2 d |
| F5 | **Your test pass, part 1:** SticTest1 qubes43 (offline), then the GuestTest2 cell (boot + check unit). | run | 0.5 d |
| F6 | **Your test pass, part 2:** HoltTest1 1Obscure qubes43 on Chopin (README's by-hand command): dump --disk, backup with raw volumes, load onto a blank disk, boot, `BKO-QUBES-CHECK DONE PASS`, judge (origins by name, raw checksums, pool use within 5 %). Each bug gets a fixer agent. Then once on Cinqcent. | run + fixes | 1-2 d |
| F7 | Corpus + golden plan (Q5) from F6's source dump: `holt/tests/corpus/qubes43`, index.tsv row, leakscan; measured `ram-sizes.tsv` row. | plumbing | 0.3 d |
| F8 | HoltTest2 cell and the batch line; first `t2 batch` with qubes43 in it. | run | 0.3 d |
| F9 | Freshness (Decision 5): a `make-qubes.sh --check` (or a line in an existing checker) that compares the pinned ISO with Qubes's newest 4.x release; reinstall when it moves. | plumbing | 0.2 d |

*(Corrected 2026-12-02: F4's publish step is done; what is left of it is
linking qubes43 on Cinqcent or Cage. F5's SticTest1 half is done; F5 still
lacks the GuestTest2 cell. F3's HoltTest2 registration waits for F7's
corpus dump, which `golden_plans` needs. The guest fits Cage now, 64 GB
since 2026-11-29.)*

**Status 2026-12-02 (uncommitted):** F1 holt 1144 tests pass; F2 done; F3
GuestTest2 only (kind `qubes`, `probe-qubes.sh`; no `nested_virt` flag: the
11 GiB memory need keeps it on Chopin, Cinqcent and Cage; no HoltTest2 or
img panel until F7's dump), never run against the guest; F4 done (linked on
Cinqcent); F9 done (`make-qubes.sh --check`: CURRENT, R4.3.2). Also fixed:
the HoltTest dump's missing `--only-disk vdb`, and LVs inactive at dump time
coming back empty (dump activates them read-only and takes them raw; load
refuses what stayed unread, `--accept-empty VG/LV` overriding; chosen by the
user 2026-12-02; dump's half checked on real LVM, a loop VG on Cage, never run
against a guest). F6 needs a bko-holt built from
this tree.

**Status 2026-12-27:** F5 done: SticTest2 and GuestTest2 `qubes43` have PASS
rows on Chopin. F6 done on Chopin ("What F6 found", above); its second run on
Cinqcent isn't done. F7 done: `holt/tests/corpus/qubes43` from `qf7c`, its
golden plan, and `ram-sizes.tsv` measured (D 39, M 12). F3 and F8: qubes43 is a
HoltTest2 source (kind `offline`, family Obscure), in `holttest1all.batch`.
It is in no image panel (ImgTest2). F8's first `t2 batch` with it hasn't run.

**First HoltTest2 run: PASS (2026-12-27).** `t2h-20261227T1504-d969` on
Chopin, base 236cd4d57, bko-holt code `0497ad5e53fa`, started with
`T2_UNHOLD=qubes43`: `gate:holt` PASS (ledger row
`chopin-20261227T154403Z-2f91a3b1`) and `holt:qubes43` PASS (row
`chopin-20261227T162708Z-7f0465e7`), 42.9 guest-minutes, 58.60 GB written.
`testvm/test2/holds.json` held qubes43 until then; its line is out, so
HoltTest2, SticTest2 and GuestTest2 run it without `T2_UNHOLD`. The user
approved the changed restore output for `main` the same day: what the source
had in /boot and /etc/kernel without an SELinux label stays without one
("What F6 found", above).

F1-F4 and F9 need no long runs and can go now; F5-F8 are the test pass
you said you'd run, in that order (F7 needs F6's dumps). BackShot1 stays
out of scope (spec, "Tests").

## Pieces to build (ordered, est.)

- **Q0 Feasibility probe** (1 d): the three IOMMU configs on Chopin and
  Copland, a minimal manual install, PVH/HVM/PV qube starts; a note with
  times. **Stop and report**: the choice of full Qubes vs fallback A/B
  is the user's if the recommended one fails.
- **Q1 Guest** (1.5 d): `make-qubes.sh` + kickstart, ISO in
  rebuild-inputs, revisions script, check unit, `rebuild-one.sh` recipe,
  ram-sizes.tsv row; settle every *check* in the table above into a
  "What Q1 found" section.
- **Q2 Thin snapshots in load** (1.5 d, High): origin forests, snapshot
  lvcreates in the restore stage, `-k`/`-K`, multiple pools, fit by
  provisioned data, scenarios.
- **Q3 Raw volumes** (1.5 d, High): dump's sparse capture of chosen LVs
  (activating revisions `-K` read-only), load's base + changed-block
  writes, scenarios; generic (any LV, not only Qubes's).
- **Q4 Xen boot arm** (0.5 d, High): `boot.xen`, the Fedora GRUB arm's
  Xen cmdline handling, NVRAM "Qubes", osrel row, redact words.
- **Q5 Corpus + golden plan** (0.3 d).
- **Q6 SticTest1 offline entry** (0.3 d).
- **Q7 HoltTest1 1Obscure** (1 d incl. runs): ht1 hand-off to the offline
  path, judge rules, serial check reading; PASS on both Q0 hosts.
- **Q8 Docs** (0.2 d): holt/README.md, layload.md (snapshots, raw
  volumes, Xen), the 1Obscure row, this file's "found" sections.
- **Q9 Test2** registrations: in the batched pass.

## Risks

- **Xen nested on AMD with QEMU's emulated IOMMU** is untested by anyone
  we know of. Q0 exists for this; fallback A keeps the whole test of bko.
- **Slowness:** L2 qubes under nested SVM are slow (est. 1-3 min per
  qube start); the check starts five, so ~15 min per boot check.
- **Kickstart for initial-setup** may not be drivable; the `%post`
  fallback is more code.
- **Changed-block writes** must compare against what the origin *now*
  holds on the target, not the source: they are the same bytes only if
  the base write was exact. The judge's per-volume checksum guards it.
- **The raw-volume rule could catch LVs a user meant as filesystems.**
  Decision 2 keeps it to qubes.xml's volumes plus LVs nothing can mount.
- **Thin metadata at scale:** a too-small `--poolmetadatasize` fails
  late; load uses the source's metadata size, never smaller.

## Out of scope

Qubes's btrfs (reflink pool) layout and file pools; Qubes 4.2; Whonix
qubes; HVM qubes with PCI passthrough; Windows qubes; restoring onto a
disk too small for `vm-pool`'s provisioned data; `qvm-backup` interop
(Qubes's own backup format); online dump in dom0.

## Decisions for the user

1. **Gate and fallback.** Recommended: Q0 first; full Qubes 4.3 with PVH
   qubes if it works, else fallback A (PV qubes), else stop and ask
   before building fallback B (Xen-shaped Fedora).
2. **How qube volumes are backed up.** Recommended: **raw sparse images**
   for `vm-*` volumes with snapshot chains restored as base + changed
   blocks (fs-agnostic: template roots are whole disk images, Windows
   qubes would work too). Alternative: file by file per volume, which
   needs partition tables inside LVs and loses sharing unless each
   revision is rsync-ed onto its snapshot; more code, no gain here.
3. **Which qubes the guest has.** Recommended: Fedora 42 and Debian 13
   templates, `sys-net` (no PCI device), `sys-firewall`, `default-dvm`,
   `personal`, `work`, `untrusted`, `vault`; no `sys-usb`, no Whonix.
4. **dom0 access.** Recommended: no network in dom0; offline dump only;
   a test-only check unit that reports on the serial console.
   Alternative: a test-only NIC kept in dom0 with sshd, closer to other
   guests' harness but unlike any real Qubes.
5. **Guest updates.** Recommended: refreshed by reinstalling from a
   newer ISO (no `vm-update` arm), checked monthly against Qubes's
   release list.
6. **Hosts.** Recommended: Chopin and Copland, on /bkoscratch, not
   Cinqcent (disk at 79 %).
7. **HoltTest1 word.** Recommended: **1Obscure**.
