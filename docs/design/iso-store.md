# Spec: rebuild inputs in vm-store (installer ISOs and other build media)

Status: draft 2026-12-18, revised the same day after a 21-point review.
D1-D7 approved by the user 2026-12-18 (all as recommended); Q1 answered
(GMK pools have room). The other approvals in §11 are still open. Nothing
is built.

This spec was written read-only. Four surveys read the code and measured
every farm host over ssh on 2026-12-18. Bigfoot was reached only through
Chopin, with commands the repo's own scripts already run there
(`vm-store bigfoot-health`, `status`, the janitor's `df -Pk`). It is the
"Install media as objects" item in image-store.md §7 Later.

Labels used below:
- **[A…]** marks an assumption that a host test checks.
- **[D…]** marks a decision the user makes. Each has a recommendation.

## 0. Goal and facts this spec rests on

**Goal.** Rebuild inputs live once, as vm-store entries, with the master
on Bigfoot. A build host fetches the inputs a recipe names when it builds,
and gc evicts them later. Chopin stops being a 243 GiB loose archive. The
small hosts stop keeping copies nobody tracks.

Why now: Chopin holds about 208 GiB of installer ISOs in loose folders,
and some inputs can't be downloaded again. Their only copy is a single
NVMe disk.

1. **Sizes on Chopin** (/bkoscratch: 1.8T XFS, reflink=1, 496G free,
   floor 200G):
   - `/bkoscratch/rebuild-inputs`: 206 GiB in 73 folders (hard links
     counted once). 62 ISOs, 154 GiB unique. About 52 GiB of other media
     (.erofs, .squashfs, .img, .raw.zst, .img.zst, .txz, .tar.xz, keys,
     sums).
   - Largest folders: kdelinux 23G, qubes43 16G, openkylin3sp1 15G,
     mageia10 9.8G, nobara44 7.9G, deepin25 6.9G, gnomeos51 6.6G,
     steamos3 6.3G, truenas25 6.0G.
   - Hard links already dedup: the Arch 2026.10.01 ISO has 10 links,
     Fedora 44 has 3, and 149 files have more than one link.
   - Junk mixed in: `openkylin3sp1/x` is 7.5G of unpacked study tree
     (21,600 files, all 423 symlinks, 23 dangling). There are also logs,
     `try*/`, `peek/`, `extract/`, `inspect/` and `fetch.pid`.
   - Derived ISOs, 9.5 GiB: qubes43's `*-bko-HASH.iso` and proxmox9's
     `*-auto-part-HASH.iso`. make-qubes.sh:246-266 and
     make-proxmox.sh:163-176 write them into `--iso-dir`, keyed by a hash
     of install-grub.cfg or first-boot.sh, and rebuild them when missing.
     They are caches, not inputs.
   - Real trees: slackware15 (2,131 files), kdelinux/sysupdate,
     tinyhat/1.0.9, proxmox9 (23 files).
   - Install media inside Chopin's real guest folders `/bkoscratch/vms/G/`:
     about 37 GiB unique, 2.7 GiB of it already store objects. 33.7 GiB is
     the only input of 16 guests that have no rebuild-inputs folder
     (aerynos, chimera, chimera-uefi, chimera-zfs, freebsd14, ghostbsd26,
     hardenedbsd15, hardenedbsd15-zfs, mint22, mx25, nixos2605, omarchy,
     pop24, tumbleweed, void-musl, zorin18). rebuild-one.sh falls back to
     `vms/G` for them (:86-91).
   - 10 symlinks in Chopin's guest folders point into rebuild-inputs:
     kali, elementary8, elementary8-luks, gnomeos51, gnomeos51-tpm (2:
     the ISO and `recovery-key`), mageia10-luks (2), alpine325,
     arch-gptauto. Cinqcent has 3 (gnomeos51 and gnomeos51-tpm, the
     `recovery-key` link included).
   - About 17 GiB of copies sit in work dirs (`work/img-media`, `*-wt`).
2. **Sizes elsewhere** (`/bkoscratch/rebuild-inputs`): cinqcent 94G,
   clementi 41G, czerny 34G, copland 22G, cage 14G. That is about 205 GiB.
   - About 104G shares a folder name with Chopin.
   - About 80G (after cross-host dedup) exists on no copy of Chopin's:
     alma10(+rescue), centos10(+rescue), cachyos-zfs, tuxedo, ultramarine45,
     lubuntu2604, nitrux7(+rescue), q4os611, linuxlite82, openmandriva,
     peppermint(+rescue), obarun, parrot7, void-musl-rootfs.
   - So janitor-rules.tsv:38 ("chopin's is the source the others copy
     from") is no longer true. OS sessions download on the host they work on.
   - OS-session inputs also sit in `/bkoscratch/*-wt` dirs, which
     janitor-rules.tsv:161 archives after 21 days: debian14-wt (cinqcent;
     the pinned weekly netinst and its rescue-test.img, only there; rule
     :117, day 30), easyos-wt (cage, czerny) and puppy-wt, which BS1All
     rows bs-easyos and bs-puppy name in rows.json, and kaos, mocaccino,
     antix, nitrux, obarun, openmandriva and others. Nobody has counted
     them; I9 does.
   - Every store root and every rebuild-inputs dir is on the same XFS
     file system as the host's store, with reflink=1 (checked on all six
     hosts 2026-12-18). On cinqcent both are bind mounts of
     `/bkoscratch/fast` (one device).
3. **No guest needs an ISO at boot.** No `vm-run-options` names a cdrom.
   Inputs are needed only while a guest is built, or while a BackShot1 row
   installs a testbed.
4. **vm-store already has a non-guest kind**, `diskset` (vmstore.py:870-896,
   image-store.md §1.5). A diskset is published with `--from DIR --diskset`,
   is never linked, and is skipped by relink and status. `ensure`, `fetch`,
   `push`, `verify`, `gc` and retention treat it as any version. Sidecar
   objects are `sha256-HEX.file` (0400). This spec copies that pattern.
5. **Install media can't be published today.** `SKIP_GLOBS` (:113) drops
   `*.iso *.img* *.tar* *.xz *.zst`, `BIG_SIDECAR` (64 MiB) drops bigger
   files, and `materialize` *copies* sidecars with `shutil.copyfile`
   (:2216).
6. **The mirror never fetches.** On Chopin a missing object is "damage"
   (:2267). Retention already prunes mirror objects that Bigfoot holds
   whole and writes `VID.pruned` (§2.7a), but nothing brings them back.
   The Bigfoot source code (`Source.bigfoot` :524, the pool gate,
   `xfer.lock`, bwlimit, timeouts) exists, used only by a test cache.
   Mirror `ensure` never calls `need_room`, and `gc()` refuses off a cache
   (:4446; on the mirror, gc is `prune`, which runs `in_use`, so stamps
   do count there).
7. **Bigfoot** (via Chopin, 2026-12-18): DantePool ONLINE, last scrub
   2026-12-15 with 0 errors, about 38 TiB free. BkoStore is 541G on disk.
   - The push gate fails today on a USB disconnect on bus 13, a USB-2 bus
     with no disks. Nothing has been pushed since 2026-12-08: 87 objects,
     124 manifests and 61 latest files are waiting.
   - Reads from Bigfoot use the pool-only gate (`Source` :545): a USB
     reset doesn't block them, only a pool that isn't ONLINE or a failed
     ssh.
   - `bt/` is `root:root 755` (image-store.md:20). `bt/.bko-staging`
     (m, 2775, not backed up) holds `test-store/` (image-store.md:67).
8. **The gmk backups.** Bigfoot copies bt's top level (`BkoStore`
   included) to gmkone, gmktwo and gmkthree without `--del` (D1 of
   image-store.md). Anything put in BkoStore is stored three more times,
   for good. The GMK pools were 82-88% full on 2026-10-31; nobody has
   checked since.
9. **LAN.** Chopin and Bigfoot each have 1 GbE, one hop. Store reads from
   Bigfoot are capped at `VM_STORE_BWLIMIT_BIGFOOT` = 40000 KiB/s (about
   41 MB/s), and today they ask rsync for zstd (:597). ISOs don't
   compress. An 8 GiB ISO takes about 3.5 min, and kdelinux's 23 GiB about
   10 min. Chopin to a cache runs at line rate, about 110 MB/s.
10. **Inputs that can't be fetched again** (or that nobody has checked;
    both are treated the same):
    - The pinned Gentoo stage3 20261108T170107Z (Gentoo prunes autobuilds).
    - mageia10 (10 GB, about 2 h). mageia.md D-H recommends a Bigfoot copy;
      the user approved it 2026-12-08. No commit or doc shows it was done,
      so treat it as not done.
    - The debian14 weekly netinst, Tumbleweed "Current" (only in
      vms/tumbleweed), the microos and aeon snapshots, kdelinux's sysupdate
      set, steamos3 (no published sum), and the slackware15 tree snapshot.
    - Our own files: the five `*-rescue/rescue-test.img` (sha-pinned, from
      make-img.sh `--test`). (The qubes43 and proxmox9 derived ISOs are not
      here: the builders make them again.)
    - The from-live ISOs that live only in vms/ (mint22, mx25, pop24,
      zorin18), with Tumbleweed 17 GiB.
    - Dated rolling ISOs (nobara44, neon24, endeavouros, manjaro, garuda,
      biglinux, openmamba; about 31 GiB) are probably gone from mirrors.
      Nobody has checked.
11. **Sizes, one table** (unique bytes, GiB, 2026-12-18):

    | Part | GiB |
    |---|---|
    | Chopin rebuild-inputs | 206 |
    | less openkylin3sp1/x (study tree) | −7.5 |
    | less the derived ISOs (qubes43, proxmox9) | −9.5 |
    | Chopin vms/G media, less the 2.7 already objects | +34 |
    | Off Chopin, on no copy of Chopin's (fact 2) | +80 |
    | `*-wt` inputs | not counted (I9) |
    | **Into the master with [D2](a)** | **about 300** |
    | Of it, can't be fetched again or unchecked (fact 10): Chopin folders 60, rolling ISOs 31, vms-only 17 | about 110 |
    | plus the I9 folders nobody has checked | up to 80 more |

    At 41 MB/s, 300 GiB is about 2.2 h of push; the 10-day backlog comes
    first.

## 1. The store model

### 1.1 A third kind: `inputs`

- A manifest with `"kind": "inputs"` and `"disks": []`. The `files` map
  lists every input file: `{rel: {object, mode, size}}`. `rel` may hold
  slashes, so trees work.
- Objects are `sha256-HEX.file`, mode 0400, owner m. There is no new
  suffix and no change to `OBJ_RE`. A `.qcow2` input (microos) is stored
  as `.file`, so gc's backing-chain scan never reads it.
- Identical bytes become one object (`commit_version` dedups by sha). The
  Arch ISO's 10 links become one object.
- Every place that says `kind == diskset` today says `kind != guest`:
  link :2363, relink-caches :3902, publish's relink :1591, status --farm
  :4009. `list` (:4735) also sums `files` sizes. `compress` touches only
  disks, so inputs are never turned into zstd forms.

### 1.2 Naming

- An entry is `in.NAME`, where NAME is the rebuild-inputs folder name:
  `in.mageia10`, `in.mageia10-rescue`, `in.gentoo`. `GUEST_RE` allows the
  dot.
- The prefix is needed: folder names equal guest names (mageia10, arch,
  gentoo), and a name keeps one kind (:1359).
- One entry per folder. So `shares()` and the "uses" words in rebuild-one.sh
  map one to one onto entries, and rebuild-one.sh `--inputs G` already
  prints the list a build needs.
- A guest whose only inputs sit in `vms/G` gets `in.G`, built from
  `rebuild-one.sh --input-files vms/G` (the argument is a folder; §4, I10).

### 1.3 Versions

- VID: "i" + `vid_of_sums` over the sorted `rel\tsha\tmode` lines.
  Re-publishing the same tree is a no-op.
- `latest` always moves to the new version for kind inputs (as
  `--set-latest`). A changed folder is a new version, just as editing
  a folder changes the inputs today.
- `publisher.from` records the source dir and host.
- **[D1]** A committed pins file (`testvm/rebuild-inputs.pins`, `NAME VID`),
  as `stick/ro-boot-zoo.pin` does for the diskset? *Recommended: no pins
  for now.* Builds use latest (or the version a live hold keeps linked,
  §1.7). rebuild-one writes the VID it used into the build log. Old
  versions stay on Bigfoot, so a build can be redone by VID. Pins can come
  later if a recipe needs fixed bytes.

### 1.4 Which files

`input_files(DIR)` walks the folder recursively and takes every regular
file, with no `SKIP_GLOBS` and no 64 MiB cap. Rules:

- Skip dotfiles, `*.part`, `*.part.*`, `*.joined`, `.partial`, `*.pid`,
  `*.log`, `dl.log`.
- Skip a file X when `X.part` exists beside it: rebuild-one.sh treats X as
  an unfinished download (:470), and the downloaders write X while
  `X.part` stands (make-cachyos-zfs.sh:85-90, make-pikaos.sh:164-167,
  make-vanilla.sh). Print it.
- Refuse the whole folder while a download is live: a `fetch.pid` whose
  pid runs, or any `*.part.N`. An append-only master must never take a
  truncated file.
- Skip the derived ISOs and their sums: `*-auto-part-*.iso*` and
  `*-bko-*.iso*` (§0 fact 1, §3.3).
- Skip directories named `x`, `peek`, `extract`, `inspect` and `try[0-9]*`
  (study and scratch trees), and print what was skipped.
- Refuse symlinks and print them. The one folder with symlinks
  (`openkylin3sp1/x`) is cleaned up first (I4).
- Empty dirs are not stored. No recipe needs one; this is checked in I5
  by a rebuild-one `--inputs` dry run.
- Refuse a folder that holds a `*.recovery` file. Those are guest state,
  not media (§1.8); I4 moves them out first.
- `--include GLOB` and `--exclude GLOB` let a publish override the rules
  for one folder, and the manifest records them.

### 1.5 Materialize: reflink copies, not symlinks

Builders realpath their input and check its name (make-anduinos.sh:75-78,
make-mageia.sh:81-84, make-solus.sh:75-78, make-steamos.sh:97-99,
make-tinyhat.sh:137-139, make-openindiana.sh:68-74's `PINNED[$base]`), and
the `*-bootstrap-qemu.sh` scripts put the ISO into the guest under its
basename (kubuntu :299, debian14 :321, deepin :839, centos :1066). Many
callers `cp` an input and then write the copy (29 `*-bootstrap-qemu.sh` do
`cp "$IMG" "$W/stick.img"` and add-ssh-key.sh mcopies into it as m;
make-opensuse.sh:322 resizes its microos copy), and 36 inputs on Chopin
are executable. A symlink into `sha256-HEX.file` (0400) would break all of
them. So:

- `live/in.NAME/VID/in.NAME/REL` is a **reflink copy** of the object
  (`ioctl FICLONE`, as `cp --reflink=always`), named by `rel`, with the
  manifest's mode (today's 0644, 0664 or 0755) and owner m. `realpath` of
  any input gives its real name; `cp` of it gives a writable copy.
- The copy shares the object's extents: a 10 GB ISO costs 10 GB once on
  disk (`du` counts it twice; `df` and the store's `use()`, which sums
  objects, count it once).
- If the file system refuses the clone, materialize stops with an error.
  A full copy happens only with `VM_STORE_INPUTS_COPY=full`, and then the
  copy's size goes through `need_room` first.
- The leaf dir and its subdirs are mode 0555 after materialize, so a
  builder can't add files there (§3.3 routes the two that do). Files stay
  writable by m, so a builder that writes one in place changes only its
  live copy (the clone unshares), never the object.
- `.vm-store.json` records each file's size and mtime. `link --inputs`,
  `inputs-ensure` and `vm-store verify` check them; a changed live copy is
  reported and, when no live hold names it, rebuilt from the objects.
  `verify --deep` checks shas.
- No image-state file is written. `.vm-store.json` is a dotfile, so
  rebuild-one.sh's `"$SRC"/*` glob skips it.
- rebuild-one.sh's staging (:466-476) keeps working: files over 64 MiB get
  `ln -s "$(readlink -f "$f")"`, which lands on the live copy with its
  real name, and smaller files are `cp -L`'d with their real mode.

### 1.6 The link: `/bkoscratch/rebuild-inputs/NAME`

- New: `vm-store link --inputs in.NAME[@VID] [--hold TOKEN] [--adopt]`
  makes `/bkoscratch/rebuild-inputs/NAME -> <root>/live/in.NAME/VID/in.NAME`.
  It uses the same rename-under-lock code as `link_one` (:2337-2405), with
  the target dir `VM_STORE_INPUTS_DIR` (default `/bkoscratch/rebuild-inputs`).
  `cmd_link` refuses on the mirror today (:2410); `link --inputs` is new
  code that runs on caches and on the mirror.
- **A real directory there** means "unpublished inputs" (§3.3). Without
  `--adopt` the link refuses it. With `--adopt`, every file the rules
  (§1.4) take must equal an entry file (size and sha) and every entry file
  must be there; then each file is reflinked into the store's objects (on
  a cache under `need_room`; on the mirror they are there already), the
  real dir is renamed to `/bkoscratch/iso-attic/NAME` (same file system,
  free), and the link is made. Nothing is fetched again. Any difference
  refuses and names the files, as rebuild-on does today.
- **The link exists exactly while the entry is resident.** When gc or
  prune removes an inputs version, it removes the link if it names that
  version, in the same step (`gc_live` :4512 is extended). So a consumer
  that tests for `/bkoscratch/rebuild-inputs/NAME/FILE` sees the file only
  when it is on that host.
- A link is never moved to a new VID while a live hold names the linked
  version on that host: `link --inputs` keeps the held version, says so,
  and the build gets that one (§1.7).
- On cinqcent the folder is a bind of `/bkoscratch/fast/rebuild-inputs`.
  The bind stays; it now holds links. FICLONE across its two bind mounts
  of one file system works on kernel 5.18 and later (the farm runs 7.2);
  I2 checks it **[A5]**.

### 1.7 Holds during a build, gc and eviction

A link alone no longer protects an entry (or it would be a standing keep).
What protects it:

- **Holds.** `vm-store hold in.NAME@VID TOKEN [--pid PID] [--hours N]`
  writes `holds/in.NAME/TOKEN` with host, pid, the pid's start time
  (`/proc/PID/stat`, against pid reuse) and an expiry. A hold with a pid
  is live while that pid runs on that host, as gc_live's tmp-pid check
  does (:4523-4530); its expiry (default 72 h) only caps a hold whose
  owner can't be checked. A hold without a pid (by hand) lives `--hours`
  (default 12). `vm-store release TOKEN` removes it, and `link --hold`
  takes one in the same step. gc and retention keep a version whole while
  it has a live hold.
- **Who holds.** rebuild-one.sh takes a hold on each folder it reads with
  its own pid, and releases it on exit (a trap; a crash ends with the
  pid). So a long build, a loop mount or a path read hours in is covered;
  QEMU's OFD lock is only a second guard. The hold Chopin takes for a
  cache's fetch is short: `inputs-ensure` releases it once the cache's
  copy is whole.
- **Stamps.** For kind inputs only, `ensure` and `link` stamp `used/`, on
  the mirror too (today the mirror never stamps, :2253). Guests keep
  today's stamping: stamps count in the mirror's prune through `in_use`
  (:4398-4402), so stamping guests on the mirror would change their
  retention. An inputs stamp keeps a version for `VM_STORE_INPUTS_HOT`
  (default 7 days) instead of the guests' 24 h.
- **keep-hot.** A committed list, `testvm/store/inputs-keep-hot`, names
  entries the mirror never prunes. Recommended contents: the inputs in
  §0 fact 10 that are slow or impossible to fetch again and small enough
  to keep: in.mageia10, in.gentoo, in.gentoo-systemd, the `*-rescue`
  entries, in.debian14, in.slackware15. That is about 20 GiB. See [D4].
- **Caches** (cinqcent, cage, copland, czerny, clementi): no new rule.
  Unheld, unstamped inputs age out least-recently-used under the cache's
  cap and floor, as guests do. Inputs count against the cap.
- **Mirror** (Chopin): new retention for kind inputs only. A version stays
  if it is held, stamped within INPUTS_HOT, on keep-hot, or not yet whole
  on Bigfoot. Otherwise its objects are pruned here (`VID.pruned` first,
  as §2.7a). The guests' rule "latest is always kept" does not apply to
  inputs.
- **Mirror cap for inputs.** `inputs_cap` in Chopin's store.json (default
  120G). When resident inputs pass it, prune removes the coldest prunable
  inputs versions first, even inside INPUTS_HOT. Held and keep-hot
  versions are never pruned. Guest objects on the mirror are unchanged.
- **The off switch.** `VM_STORE_INPUTS_PRUNE` (Chopin's store.json),
  default **0**: the mirror prunes no inputs and `inputs_cap` is only
  reported. It is set to 1 at I8, after the rebuilds of I7 pass, with the
  user's OK. Setting it back to 0 stops all pruning of inputs at once.

### 1.8 Guest state that sits in rebuild-inputs today

- `ubuntu-core24/uc24-fde.recovery` and `gnomeos51/gnomeos51-tpm.recovery`
  are guest recovery keys. make-ubuntu-core.sh (:15, :325, :359) and
  make-gnomeos.sh write the key to `--recovery-key-file` and link
  `vms/G/recovery-key` to it. Guests built before rebuild-one.sh passed
  `$W.recovery` (:338-367) still link into rebuild-inputs: on Chopin and
  on Cinqcent, `vms/gnomeos51-tpm/recovery-key ->
  /bkoscratch/rebuild-inputs/gnomeos51/gnomeos51-tpm.recovery` (one key,
  the same on both, sha 51e74e1d28eb). Readers of `recovery-key`:
  compare/compare.py:343, realworld/backshot1/bs1-qemu.py:1071, vm-update,
  HoltTest1, `vm-mount --key`. rolog/uc-offline:35 and rolog/make-dirty:52
  read the uc24-fde key at its rebuild-inputs path.
- **[D6]** *Recommended:* in I4, on every host with a real `vms/G`, find
  the links (`find ~/backotter-work/vms -lname '*rebuild-inputs*'`), move
  each key to `vms/G/G.recovery` (mode 600) and repoint `vms/G/recovery-key`
  to it. A host that has the key but no guest keeps nothing. It is under
  64 MiB and not on the denylist, so the guest's own manifest carries it
  to every cache (secrets in the store are allowed by D3). rolog's two
  paths change to `vms/uc24-fde/recovery-key`. Other choice: a small real
  dir `/bkoscratch/guest-state/` with the links pointing there.
- `sparky-8.4/iso.key` and `qubes43-copland-rsync.log`: the key is
  published with its folder; the log is skipped (§1.4).

## 2. Who publishes, and where the master lives

- **Chopin publishes**, as for guests: `cmd_publish` refuses unless the
  role is mirror. New form: `vm-store publish --from DIR --inputs in.NAME`.
- Objects are reflinked from DIR into incoming (FICLONE, no fallback),
  so a publish from Chopin's own folders adds no space. This is new code:
  today `publish_room` treats a reflink as free only with
  `VM_STORE_FLOOR_REFLINK=1` and only for disks (:1381-1385), and sidecars
  are copied with `shutil.copyfile` (:1464). An inputs publish counts a
  file as free only when `reflink_ok` says so for it, and the full size
  otherwise.
- An inputs publish reads no guest folder, so it takes a per-entry lock
  (`guests/in.NAME/.publish.lock`), not Chopin's vm-update fleet lock
  (:1402-1404).
- **Inputs found only on another host.** Chopin pulls the folder into
  `/bkoscratch/iso-import/NAME` (rsync over ssh, as m, `.part` then rename,
  sha256 compared on both ends). It publishes from there and deletes the
  import dir after the push and the sha read-back (I6). This is the
  janitor's stage-on-Chopin pattern. Batches keep Chopin above its 200G
  floor.
- **Push** is unchanged: objects, then manifests, then latest, under
  `xfer.lock`, in the 00:30-07:30 window, behind the full gate (pool and
  USB resets; Q3).
- **Reading back.** `verify --where bigfoot` compares object sizes only
  (:4915, :4955), and push's accept step renames objects into place
  without hashing them (ACCEPT_PY :1005-1015). New:
  `vm-store verify --where bigfoot --sha in.NAME...` runs a niced, ionice
  idle `sha256sum` of each named object on Bigfoot, under `xfer.lock`,
  reading Bigfoot's disks, not the LAN (Q9). Every entry from §0 fact 10
  is read back this way before anything of it is deleted anywhere. The
  per-file sums Chopin wrote first (`iso-attic/sums/`) are kept for good.
- **Master: Bigfoot's existing BkoStore** (`/media/DantePool/bt/BkoStore`).
  It needs no new dataset, no sudo and no change to CLAUDE.md:81. Bigfoot
  keeps every version, as for guests (§2.7a).
- **[D2] The gmk cost.** About 300 GiB into BkoStore lands three more
  times on the GMK pools, for good, and grows with every new ISO release.
  Options:
  - (a) Everything into BkoStore (one root, one code path). Needs about
    300 GiB on each GMK pool now; with releases to come, ask for about
    500 GiB free on each.
  - (b) BkoStore holds what can't be fetched again or that nobody has
    checked (about 110 GiB, up to about 190 GiB with I9's unchecked
    folders). Entries checked to be downloadable again go into a second
    master root on the same dataset, `/media/DantePool/bt/.bko-inputs`. It
    is a dot-dir, so the `bt/[0-9A-Za-z]*` backup glob skips it, as it does
    `.bko-staging`. It is protected by raidz2 only. `bt/` is
    `root:root 755`, so making it needs one `sudo install -d -o m -g video
    -m 2775` on Bigfoot, as image-store.md D1 did. It needs a `bf_root`
    per entry class: about a day more of code.
  - (c) A new dataset. Not recommended: sudo for `zfs create` on Bigfoot,
    a CLAUDE.md:81 change, and no gain over (b).
  - *Recommended:* (a) if the GMK pools have room (check first, open
    question Q1); otherwise (b).
- **Satisfies mageia.md D-H.** After I6, mageia10 has its Bigfoot copy
  (and, with (a), three gmk copies).

## 3. Fetch on demand, per consumer

The rule: a farm host never talks to Bigfoot. Only Chopin does (D2 of
image-store.md). A host other than Chopin fetches from Chopin's mirror,
as it does for guests. Chopin fetches a pruned entry from Bigfoot first.

### 3.1 The shared step: `testvm/inputs-ensure`

A new script. It can run on the Mac, on Bigfoot as controller
(`linux-og`, over ssh only), or on any farm host:

```
inputs-ensure [--host H] [--token T] [--pid P] [--hours N] NAME...   # prints H:/bkoscratch/rebuild-inputs/NAME per NAME
inputs-ensure --release T [--host H]
```

1. On Chopin: `vm-store link --inputs in.NAME --hold T` (on Chopin too:
   after a prune, this makes the link again). If the version is pruned on
   Chopin, Chopin first pulls the missing objects from Bigfoot (§3.2).
   When H is Chopin this hold is the build's (`--pid P`); otherwise it is
   short and keeps Chopin's copy whole while H fetches.
2. On H (skipped when H is Chopin): `vm-store link --inputs in.NAME
   --hold T --pid P`. It runs `ensure`, which fetches from Chopin into the
   cache under its cap (`need_room` gc protects the version being
   fetched), then makes the link. Then step 1's short hold is released.
3. `--release T` drops T's holds on H (and Chopin, if any remain). The
   links stay until gc evicts the entry.

Exit codes (as built in I1): 0 ok, 1 failed, 2 usage, 3 busy, 4 "no such
entry" (vm-store's 6), which rebuild-one.sh uses for its vms/G fallback,
and 5 no room (vm-store's 4). Pool
not ONLINE (or ssh failing) and the entry cold gives `Unhealthy`, with the
message "in.NAME is only on Bigfoot and Bigfoot's pool is not readable".
The USB-reset gate (Q3) does not block reads (§0 fact 7).

### 3.2 New: the mirror fetches pruned inputs from Bigfoot

- In `ensure` on the mirror, for kind inputs only, a version with
  `VID.pruned` gets `srcs = [Source("bigfoot", ...)]` instead of `[]`
  (:2239), and missing objects are fetched instead of reported as damage
  (:2267). `VID.pruned` goes once every object is back and sha-checked.
- **Room.** Before it fetches, the mirror prunes other prunable inputs
  versions down to `inputs_cap` less the fetch, and checks the 200G floor
  (as `need_room` does on caches, which today the mirror never calls,
  :2266-2271). If held and keep-hot entries leave no room, it gives
  `NoRoom` and fetches nothing. With `VM_STORE_INPUTS_PRUNE=0` it only
  checks the floor.
- It reuses `fetch_object` (`.incoming`, sha check, rename), the pool-only
  gate, `xfer.lock` (one stream at a time), the 40000 KiB/s bwlimit and
  the 300 s rsync timeout, but without `--compress` for kind inputs (ISOs
  don't compress, and zstd costs Bigfoot CPU). Reads are not
  window-gated; push still is.
- A guest object missing on the mirror stays damage. Nothing changes for
  guests.

### 3.3 Each consumer

| Consumer (where it runs) | Reads | How it gets the inputs |
|---|---|---|
| `rebuild-one.sh` (on the build host, by rebuild-on or by hand) | its own folder (or the one it shares) and each folder its recipe names | **It calls `inputs-ensure --pid $$` itself** (as m) for each folder before staging, and releases in its exit trap; it logs each VID. When the own folder's answer is "no such entry", it falls back to `vms/G` as today (:86-91); it never falls back when the entry exists but can't be had (it stops and says why). One file changes: rebuild-one.sh is in no Test2 harness (it is in classes.json's `unmapped_ignore`), so no cell re-keys |
| `rebuild-on build G --host H` (controller) | as above | Runs rebuild-one on H, which ensures its inputs. Its tar copy and SHA walk (`plan_inputs` :130, `cmd_inputs` :159) stay behind `BKO_INPUTS_FROM=tar` for rollback; I1 makes that path follow links into store live dirs and ignore `.vm-store.json`, so it works on Chopin after I7. `rebuild-on inputs G --host H` becomes `inputs-ensure` for G's folders |
| Builders that write into `--iso-dir` (make-proxmox.sh:165-176, make-qubes.sh:248-266: the derived ISO and its .sha256) | the folder | rebuild-one passes `--iso-dir /bkoscratch/rebuild-derived/NAME` for proxmox9, proxmox9-mirror and qubes43: a real per-host dir it fills with reflink copies of the entry's files (refreshed when size or mtime differ) and where the derived ISO stays as the builder's cache. No builder edit, so no cell re-keys. A janitor rule covers the dir (§5) |
| Builders that download into the folder only when a file is missing (make-cachyos-zfs.sh:85-90, make-pikaos.sh:149-167, make-vanilla.sh:153-171, make-bootstrap.sh:421-431 into SLACKWARE_TREE) | the folder | Unchanged. With the whole entry there they write nothing. If a file is missing, the 0555 dir makes the write fail loudly: the fix is a new entry version from a folder with the file, published on Chopin, never a write into a live dir |
| Builders that realpath and check names, or `put` by basename (§1.5) | W's link to the live copy | Unchanged: the live copy has its real name and mode |
| Builders: `vm-run --cdrom` (make-ubuntu/fedora/debian/opensuse/gnomeos/bootstrap) | the ISO through W's link | Unchanged. **[A1]** vm-run's write guard (§2.9) lets a read-only cdrom on a live inputs copy through |
| Builders that loop-mount or extract | the ISO through W's link | Unchanged. **[A2]** root `mount -o loop,ro` on a live copy works |
| Builders that hard-link inputs (`make-midnightbsd.sh:83 ln ... \|\| cp`) | `$IN/...` paths | Unchanged. The hard link is to the live copy, not the object; a write through it changes only that copy, which §1.5's check finds. **[A3]** I1 lists every `ln` and `--iso-dir` builder; none is edited |
| `make-guix.sh:75`, `make-kdelinux.sh:111` defaults | `$IN/...` | Unchanged, through the link |
| BS1All `find_inputs` (controller: Bigfoot or the Mac) | rows.json `dirs` paths | Its probe changes to `stat -Lc %s` (bs1-all:1308; without -L it gives a link's length, so `free_checks(extra_mib)` at :1382 under-counts). When no host holds the file, it runs `inputs-ensure --host chopin` for the row's folders (a path `/bkoscratch/rebuild-inputs/NAME` maps to `in.NAME`), streams from Chopin, and releases after the install phase. Rows that name a `*-wt` dir (bs-easyos, bs-puppy) get `/bkoscratch/rebuild-inputs/NAME` first in `dirs` once I9 imports them |
| BackShot1 README by-hand runs (`ssh m@chopin.local cat .../mageia10/...iso`, `--input chopin:...`) | Chopin paths | Each snippet gets a first line `testvm/inputs-ensure NAME` on Chopin. README edit only |
| `*-bootstrap-qemu.sh` rehearsals (any host, `ISO=$2`) | a path given by the user | Run `inputs-ensure` on that host first. Said in the BackShot1 README and the store README, not in the scripts' headers: those scripts are in GuestTest2 harnesses, and an edit re-keys their cells |
| `testvm/test2/gate/abi-ref.sh:51` | `vms/freebsd14/FreeBSD-14.5-RELEASE-amd64-disc1.iso` | I10 leaves that file in vms/freebsd14 (or the user agrees to repoint it to `$IN/freebsd14/` with an `inputs-ensure` line; that edit is to a gate file, so it waits for the user) |
| `stick/openbsd/platform.conf:34` | `$WORK/vms/$BUILD_VM/install${BASE_RELEASE/./}.iso` | An IMG input (Q6): I10 never moves an `install*.iso` out of an OpenBSD guest folder |
| OS sessions (docs/os-branches.md) that download a new OS | a real dir `$IN/NAME` on their host | Unchanged while the OS is new: a real dir is "unpublished inputs". At the OS-branch gate, the main machine has Chopin import and publish it (§2), then the host runs `link --inputs --adopt`. `vm-store status --inputs` lists every real dir under rebuild-inputs and every `*-wt` dir with media on every host, so none is forgotten. OS branches still never publish |
| rolog `uc-offline`, `make-dirty` | the uc24-fde key | `vms/uc24-fde/recovery-key` per [D6]. rolog/make-dirty is in the holt rolog variant's harness (holt/spec.json:42): that edit re-keys those cells; batch it with the next rolog change |
| IMG builds (`img-one.sh`, `img_inputs.py`, `make-img-bsd.sh`: `imgbuild/server`, `img-media`) | fixed paths, hashed into the image digest | **Out of scope.** Bigfoot is the image controller, the bytes must stay identical, and image-store.md keeps `/bkoscratch/imgbuild` out of the store. A Later item |

No consumer runs on the Mac except as a controller. The Mac holds no
inputs.

## 4. Migration (I1..I14)

Each step that deletes, moves user data, pushes to Bigfoot, changes a
safety switch or changes the janitor waits for the user's OK. Steps run on
Chopin as m unless named otherwise. No step runs during a farm-wide run
without the farm claim.

| Step | What | Depends on | User |
|---|---|---|---|
| **I1** | Build the code (High-effort Opus subagents): vmstore.py kind inputs (§1, §3.2: reflink materialize, 0555 leaf dirs, size/mtime record, pid holds, `link --inputs --adopt`, inputs stamps, mirror retention, `inputs_cap`, `VM_STORE_INPUTS_PRUNE` default 0, mirror fetch-back with room logic and no compression, inputs publish by reflink without the fleet lock, `verify --where bigfoot --sha`, `status --inputs`, `export`), `testvm/inputs-ensure`, rebuild-one.sh (ensure and hold per folder, the guarded vms/G fallback, `rebuild-derived` for proxmox9 and qubes43), rebuild-on and rebuild_on_host.py (the tar path follows store links and ignores the marker), BS1All `find_inputs` (`stat -L`, fallback), the rolog paths ([D6]). Unit tests beside TestDiskset (test_vmstore.py:4238); `t2 self-test` green. List every `--iso-dir`, `ln` and write-into-input builder ([A3]); edit none | approval of this spec | approve the spec |
| **I2** | Host tests from a `~/backotter-work/iso-store-wt` copy on Chopin and cinqcent, with a test root and small entries: H-a reflink publish adds no space; H-b materialized copies keep name, mode and x bits, a `cp` of one is writable by m, and rebuild-one `--inputs` lists the same files; H-c `vm-run --cdrom` and a loop mount on a live copy ([A1], [A2]); H-d prune on the test mirror, then `ensure` pulls it back from Bigfoot's `bt/.bko-staging/test-store` and the sha matches, and `verify --sha` reads it on Bigfoot; H-e gc keeps a version held by a live pid, drops the hold when the pid ends, evicts the unheld version and removes its link; H-f a cache fetches from Chopin while Chopin holds; H-g FICLONE across cinqcent's bind mounts ([A5]); H-h `--adopt` of a matching real dir fetches nothing, and of a differing one refuses; H-i the 0555 dir makes a downloader fail loudly; H-j staging dry runs of anduinos2, oi2610 and kubuntu2604 (name checks, `PINNED`, `cp` + add-ssh-key of rescue-test.img); H-k `BKO_INPUTS_FROM=tar` copies a linked folder | I1; Q3 for H-d | OK to fetch from and write the test store on Bigfoot (approval item 2) |
| **I3** | Deploy: `testvm/sync-hosts.sh chopin cinqcent cage copland czerny clementi` from main, by the farm-claim holder, with no t2 run live and testvm/ and stick/ clean; never bigfoot. All six in one round, before any `in.*` manifest exists (I5), so no old cache ever sees one (old `ensure` would make full copies, :2216). `VM_STORE_INPUTS_PRUNE` stays 0. Rollback: sync the previous head (only clean before I5) | I2 | yes (a sync round) |
| **I4** | Clean up on Chopin: move `openkylin3sp1/x` (7.5G) and the logs, `try*/` dirs and `fetch.pid` into `/bkoscratch/iso-attic/`; move the derived ISOs to `/bkoscratch/rebuild-derived/` (§3.3). On every host with a real `vms/G`: the `.recovery` keys per [D6] | I3 | yes (moves user data) |
| **I5** | On Chopin, for each of the 73 folders: write `sha256sum` of every file to `iso-attic/sums/NAME.sha256`, run `publish --from rebuild-inputs/NAME --inputs in.NAME`, then compare the manifest's `files` map with the sums file (every file, sha, size and mode). Any mismatch stops that folder | I4 | — |
| **I6** | Push in the night window. The entries from §0 fact 10 go first: mageia10, gentoo, gentoo-systemd, the `*-rescue` entries, slackware15, kdelinux, steamos3, microos, aeon, the rolling ISOs. About 190 GiB from Chopin is about 1.4 h at the bwlimit, after the backlog. Then `verify --where bigfoot` for all, and `--sha` for every fact-10 entry | I5, [D2], Q1, Q3 | yes (writes the master) |
| **I7** | Switch Chopin, per folder: `vm-store link --inputs --adopt in.NAME` (the real dir goes to `iso-attic/NAME`; the objects share its extents). Remove the 9 guest-folder symlinks into rebuild-inputs other than `recovery-key` (build leftovers; fact 3), after a grep shows no reader. Then rebuild with rebuild-on: on Chopin ubuntu24 (`--cdrom`), alpine324 (loop mount), slackware15 (a tree), anduinos2 (name check), oi2610 (`PINNED`), kubuntu2604 (rescue-test.img + add-ssh-key) and proxmox9 (rebuild-derived); on cinqcent one guest, after `link --inputs --adopt` of its matching folders. Compare each guest with the last published version as today's rebuild check does | I6 | yes |
| **I8** | Turn pruning on: `VM_STORE_INPUTS_PRUNE=1` on Chopin. Watch the first prune and one fetch-back | I7 | yes (a safety switch) |
| **I9** | Import the inputs found off Chopin (§0 fact 2), by Chopin pull (§2), in batches with Chopin above its floor. First debian14 (as `in.debian14` and `in.debian14-rescue`, from cinqcent `debian14-wt/inputs`, before janitor day 30, 2027-01-13), then an inventory of every `*-wt` dir with media on every host (easyos-wt, puppy-wt, kaos, mocaccino, antix, nitrux, obarun, openmandriva and the rest), imported before its janitor day, then the single-host folders, then the rest. Folders that differ from Chopin's (cinqcent steamos3, solus49, nobara44 `inspect/`): per [D5]. Push, verify and `--sha` as I6. The rows.json `dirs` edit for bs-easyos and bs-puppy (§3.3) | I6 | yes, per batch |
| **I10** | The media inside Chopin's `vms/G/` (about 34 GiB new), after checking references. Only files the guest's manifest leaves out (SKIP_GLOBS or over BIG_SIDECAR); small files there are guest sidecars and stay. For each: grep the repo for its name and path, check `rebuild-one.sh --input-files vms/G`, and check atime; leave abi-ref.sh's FreeBSD ISO and OpenBSD's `install*.iso` (§3.3). Files whose sha already is an inputs object (the 2.7 GiB: gentoo stage3s, dragonfly6, NetBSD, void-zbm rootfs, sculpt) need no publish. The 16 vms-only guests get `in.G` from `--input-files vms/G`, pushed, verified and `--sha`'d, then `link --inputs in.G`. **[A4]** rebuild-one's search order puts `$IN/G` before `vms/G`, so the same files are found. Then, under the guest's vm-update lock, move the media from `vms/G` to `iso-attic/vms/G`. Guest manifests don't change | I7 | yes |
| **I11** | Other hosts, one at a time: `link --inputs --adopt` for every folder that matches an entry (it becomes cache objects; the real dir goes to that host's `iso-attic`). A folder that doesn't match is deleted only after its content is in an entry `--sha`-verified on Bigfoot. Then delete the host's `iso-attic` | I9, I7 | yes (permanent deletion, per host) |
| **I12** | After 14 days and the I7 rebuilds passing, delete `/bkoscratch/iso-attic` on Chopin, except `sums/` | I7-I11 | yes (permanent deletion) |
| **I13** | Janitor rules (§5) and docs: image-store.md §1.5, §1.7, §1.8, §2.7a and §7 point here; store README; mageia.md D-H marked done; make-bootstrap.sh:49-50 ("on both hosts") left as is (a harness file) and noted in the README; docs/os-branches.md gate gets "Chopin publishes the inputs"; the BackShot1 README snippets | I7 | yes (janitor rules) |
| **I14** | Report to the user: per-host space before and after, entries on Bigfoot, entries kept hot, cells re-keyed | I12 | — |

## 5. Janitor rules

- janitor-rules.tsv:38 `/bkoscratch/rebuild-inputs`: still infra keep, and
  still PROTECTED in testvm/janitor:75. New note: "links into vm-store
  live dirs (kind inputs); vm-store gc owns the bytes; a real dir here is
  unpublished inputs (vm-store status --inputs)". The janitor skips
  symlinked units, so the links are never its business.
- New, above the general rules:
  - `/bkoscratch/iso-attic	leftover	days=14	report	-	*	inputs moved aside in the ISO-store migration and by link --inputs --adopt (docs/design/iso-store.md I4-I12); the bytes are vm-store objects verified on Bigfoot; deleted at I11/I12 with the user's OK`
  - `/bkoscratch/iso-import	leftover	days=3	report	-	chopin	a folder Chopin pulled from another host to publish as in.NAME (iso-store.md §2)`
  - `/bkoscratch/rebuild-derived	cache	days=30	delete	-	*	derived ISOs a builder makes from its inputs (qubes43 -bko, proxmox9 auto-part; iso-store.md §3.3), made again when missing`
- `/bkoscratch/*-wt` (:161) and the parked `*-wt` rules (:113-118): unchanged.
  I9 imports their media before their janitor days, and the OS-branch gate
  publishes the inputs first (I13), so the attic gets only the leftovers.
  *Later:* the janitor's archive skips files whose sha is already a store
  object.
- `/bkoscratch/rebuild-*` (:142): unchanged (rebuild-derived gets its own
  rule above it).

## 6. Rollback

- Until I11 nothing is lost: Chopin's originals are in `iso-attic`, and the
  other hosts' copies are untouched.
- Roll back one folder on Chopin: `rm` the link, then
  `mv iso-attic/NAME rebuild-inputs/NAME`. rebuild-one.sh finds a real dir
  first and uses it as before.
- Roll back consumers: `BKO_INPUTS_FROM=tar` makes rebuild-on copy by tar
  again. I1 makes that path follow store links and ignore the marker, and
  I2 (H-k) tests it, so it works whether Chopin's folder is a link or a
  real dir. It stays until I12.
- Roll back pruning: `VM_STORE_INPUTS_PRUNE=0` on Chopin. Nothing more is
  pruned; what was pruned comes back on demand from Bigfoot.
- Roll back the code: before I5, sync the previous head (I3's rule).
  After I5, old code mishandles `in.*` manifests (full copies on caches,
  damage on the mirror), so roll back per folder instead.
- After I12: `vm-store export in.NAME DIR` (reflink copies of each file
  into a real dir) rebuilds any real folder from the objects. Bigfoot keeps
  every version.
- The store side: an inputs entry is removed from the mirror and caches by
  `vm-store forget in.NAME` (gc with no hold). Bigfoot keeps it, as it
  keeps every version.

## 7. Risks

- **Bigfoot's pool.** DantePool has suspended before (2026-11-13). While
  the pool isn't readable, a cold entry can't be fetched and its build
  waits. Pushes also stop on any USB reset (Q3); reads don't. Mitigation:
  keep-hot for what can't be fetched again, `INPUTS_HOT` for what was used
  recently. A build that can wait loses nothing.
- **Bigfoot load.** Bigfoot is the user's desktop and the image controller.
  Fetches are whole-file and sequential, one stream (`xfer.lock`), capped
  at 40 MB/s, uncompressed. `--sha` read-backs are niced and ionice idle.
  An xfer.lock wait (up to 3600 s) can delay a build behind a push.
- **LAN speed.** A cold kdelinux is about 10 min from Bigfoot plus 4 min to
  a cache. Most entries are 1-5 GiB (under 2 min). rebuild-on runs by hand,
  so this is a small cost per build.
- **Inputs that can't be fetched again.** Today they have one copy on one
  NVMe disk (Chopin's, "whose disk was wiped once") or on one small host.
  After I6 and I9 they are on raidz2, sha-read-back (and, with [D2](a), on
  three gmk pools). This is the main safety gain.
- **Builders that write to inputs.** They write only their live copy (a
  reflink unshares), never an object; they can't add files to a live dir
  (0555); §1.5's size/mtime check finds a changed copy. The two that add
  derived ISOs get `rebuild-derived` (§3.3).
- **Concurrent builds** on one host share the link. Holds are per token
  and per pid, so one build's release never evicts another's inputs, and
  a link never moves under a live hold.
- **Space on Chopin during migration.** Reflinks make I5 free, and I7's
  moves are free. I9's imports add up to about 80 GiB until they are
  pushed and pruned: batches keep the floor. With pruning off until I8,
  Chopin's inputs stay resident; I8 frees them.
- **Restore fidelity is unaffected.** Nothing here touches bko-holt,
  the forks, restore code or restore output. Guests are built from the same
  bytes.
- **Test keys.** No edit to `cmp-run.sh`, `stic/limits.json` or any stic
  digest input, and none to a `make-*.sh`, `*-bootstrap-qemu.sh` or
  stick/add-ssh-key.sh: the fixes live in vmstore.py, vm-store,
  rebuild-one.sh and rebuild-on, which are in no harness (classes.json
  `unmapped_ignore`). What does re-key: rolog/make-dirty ([D6]; the holt
  rolog cells) and, if the user agrees, abi-ref.sh (§3.3). bs1-all's edit
  re-keys whatever lists it; I1 checks with `t2` before committing. Guest
  manifests don't change (I10), so no guest fingerprint changes. The image
  digest inputs (`img-media`, `imgbuild/server`) are out of scope.
- **The gmk growth trap** ([D2]): every ISO version ever pushed stays on
  Bigfoot and three GMK pools.

## 8. Expected savings

Rough, from the 2026-12-18 measurements. The steady state depends on use.

| Host | Today | After | Saved |
|---|---|---|---|
| Chopin | 206 GiB rebuild-inputs + 37 GiB in vms/ | keep-hot about 20 GiB + recently used inputs under `inputs_cap` (120G; by the reads since 2026-12-02, about 60-100 GiB) + rebuild-derived 9.5 GiB | about 115-215 GiB |
| cinqcent | 94 GiB, outside any cap, on the suspect SK900 | what its builds used lately, inside its 420G cap | up to 94 GiB |
| clementi | 41 GiB | under cap | up to 41 GiB |
| czerny | 34 GiB | under cap | up to 34 GiB |
| copland | 22 GiB | under cap | up to 22 GiB |
| cage | 14 GiB | under cap | up to 14 GiB |
| `*-wt` dirs | not counted | imported (I9); the janitor's rules remove the dirs | — |
| Bigfoot BkoStore | 541 GiB | plus about 300 GiB (or about 110-190 GiB with [D2](b)) | — |
| each GMK pool | — | plus about 300 GiB with [D2](a) | — |

The 17 GiB of copies in work dirs (`work/img-media`, `*-wt`) are out of
scope here beyond I9's import; the janitor's existing rules handle them.

## 9. Open questions (each with a recommendation)

- **Q1. How full are the GMK pools now?** *Answered 2026-12-18:* GMKOne
  84% (12.4T free), GMKTwo 88% (9.2T), GMKThree 86% (10.0T); the user
  says that is fine, so [D2](a): everything in BkoStore. GMKTwo nears 90%
  in a week or two on its own growth: watch it.
- **Q2. The backup script's `--del` and `/Software` rules disagree**
  (image-store.md:16-20 and the memory note). *Recommended:* the user
  confirms, or allows Chopin to `cat` the script once. It decides whether a
  dot-dir under bt is really skipped ([D2](b)).
- **Q3. The push gate trips on bus-13 USB events.** Nothing has been pushed
  for 10 days, and I2's H-d and I6 need pushes. *Recommended:* narrow the
  reset filter to the buses the disks are on (4, 8, 10). It is a safety
  check, so this needs the user's OK and is a separate change.
- **Q4. Was the mageia D-H Bigfoot copy made?** *Recommended:* don't
  check by hand. I6 makes it either way. If a loose copy exists on
  Bigfoot, the user decides whether to remove it after I6.
- **Q5. One object per file, or tar the big trees** (slackware15's 2,131
  files)? *Recommended:* one object per file. Builders read the paths
  directly, and identical packages dedup.
- **Q6. Should the IMG inputs (`imgbuild/server`, `img-media`, OpenBSD's
  `install*.iso` in its build guest) join later?** *Recommended:* not in
  this spec. Bigfoot is the image controller and their bytes are hashed
  into the image digest. Revisit after I14.
- **Q7. Where does the janitor's attic go?** Answered by the code:
  testvm/janitor:64 `DEST_SETS` sends `attic` to `backotter-attic` on
  Bigfoot. I9 imports debian14's and the other `*-wt` inputs before their
  janitor days, so the attic copy is only a fallback.
- **Q8. Record source URL and sha for re-downloadable ISOs**, so they could
  later be dropped from Bigfoot? *Recommended:* yes, as an optional
  `source` field in the manifest, written when known. No dropping now. It
  also lets [D2](b) move an entry once someone checks it.
- **Q9. How to read back on Bigfoot.** *Recommended:* a niced, ionice idle
  `sha256sum` run on Bigfoot from Chopin under `xfer.lock` (about 110 GiB
  of fact-10 objects, read from Bigfoot's own disks). Other choice:
  `fetch_object` each into a scratch root on Chopin (no new remote
  command, but about 45 min of LAN per 110 GiB and Chopin space for it).

## 10. Decisions for the user (recommendations first)

Approved 2026-12-18: D1-D7, each as recommended.

- **D1. Pins.** No pins file now; builds use latest and log the VID
  (*recommended*). Or a committed `testvm/rebuild-inputs.pins`.
- **D2. Where on Bigfoot.** (a) BkoStore for everything, if Q1 shows room
  (*recommended*); (b) BkoStore for what can't be fetched again or isn't
  checked, plus `bt/.bko-inputs` for the rest (one sudo `install -d` on
  Bigfoot); (c) a new dataset (not recommended).
- **D3. The mirror's "never fetches" rule.** Change it for kind inputs only:
  Chopin prunes cold inputs that Bigfoot holds and fetches them back on
  demand, with pruning off (`VM_STORE_INPUTS_PRUNE=0`) until I8
  (*recommended*). Or a separate cache-role root on Chopin (more code,
  same effect).
- **D4. keep-hot list.** The ones in §1.7, about 20 GiB (*recommended*).
  Or everything that can't be fetched again (about 110 GiB). Or nothing.
- **D5. Folders that differ from Chopin's.** Publish each distinct input
  file that a recipe or a BS1All row names into the entry as a new
  version. Derived ISOs (cage's own qubes43 `-bko` ISO among them) are not
  inputs: they go to that host's `rebuild-derived` or are deleted. Logs
  and scratch go to the attic (*recommended*).
- **D6. The `.recovery` keys.** Into `vms/G/G.recovery` as guest sidecars,
  with `recovery-key` repointed on every host (*recommended*), or a small
  real dir `/bkoscratch/guest-state/`.
- **D7. `inputs_cap` 120G and `VM_STORE_INPUTS_HOT` 7 days on Chopin**
  (*recommended*), to be tuned after a month.

## 11. What needs the user's approval

1. This spec, and D1-D7.
2. Writing about 300 GiB (or about 110-190 GiB) into the vm-store master
   (CLAUDE.md: "never touch ... the vm-store master" beyond today's push),
   the GMK space that costs (Q1), and I2's test entry in
   `bt/.bko-staging/test-store`.
3. Chopin reading from Bigfoot on demand (D3), and the `--sha` read-back
   run on Bigfoot (Q9).
4. Narrowing the push gate (Q3), as a separate change. I2's H-d and I6
   wait for it.
5. The I3 sync round (farm claim).
6. Each move and deletion: I4, I7, I10 (moves), I11 per host and I12
   (permanent deletions).
7. Turning pruning on (I8).
8. The janitor-rules.tsv changes (§5), and the rows.json `dirs` edit (I9).
9. The seeding nights for I6 and I9.
10. The re-keyed cells (§7): the holt rolog cells, and abi-ref.sh's if
    repointed.

## 12. Cost

- Code (I1): about 2.5 days of agent work, plus about 1 more day for
  [D2](b).
- Host tests (I2): about 1 day.
- Migration (I3-I12): about 2 nights of push (about 190 GiB plus about
  80 GiB plus I9's `*-wt` media, after the 10-day backlog), and about two
  weeks of calendar time for the attic wait.
- Re-runs: the holt rolog cells (make-dirty), and abi-ref.sh's cells if
  the user repoints it.
- The user's time: the approvals above, and the Q1/Q2 checks.
