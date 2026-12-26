# vm-store: the test guests' images, content-addressed

`testvm/vm-store` keeps versions of the guests in `vms/` as immutable,
sha256-named objects, so that a host without a full `vms/` can fetch the
exact version a test needs.  The contract is `docs/design/image-store.md`;
this is how to use it.  The logic is `vmstore.py`; the tests are in `tests/`.

## Roles

| Role | Where | Does |
|---|---|---|
| mirror | Chopin, `/bkoscratch/bko-store` | the only publisher; pushes to Bigfoot; is also Chopin's cache |
| master | Bigfoot, `/media/DantePool/bt/BkoStore` (`VM_STORE_BIGFOOT`) | the copy of record; written only by Chopin's push, by rename from `/media/DantePool/bt/.bko-staging`; vm-store never runs there |
| cache | Cinqcent, Copland, Cage, Czerny and Clementi (Choubox until 2026-12-13), `/bkoscratch/bko-cache` | fetches from Chopin with `ensure`, evicts with `gc` |

Bigfoot keeps every version; Chopin and the caches keep only each guest's
latest (`VM_STORE_KEEP`, below: "Retention").

A root's role is its `store.json`'s, set by `init`.  `testvm/hosts.json`
records the same split as host roles (`store-mirror` on Chopin, `cache` on
the others; testvm/HOSTS.md), for the test scripts.  vm-store goes by
`store.json` for what a root is.  It reads hosts.json only to find the cache
hosts that `relink-caches`, publish's relink and `status --farm` reach from
Chopin (or takes them from `VM_STORE_CACHE_HOSTS`), and `link` there still
refuses on any root that isn't a cache.

Only Chopin talks to Bigfoot: push, `init --bigfoot` and `verify --where
bigfoot` run there, and no other host has a key on Bigfoot.  With Chopin
down, a cache's `ensure` uses the versions it already holds (as `--offline`,
with a warning for `@latest`).  `BkoStore` sits at bt's top level, which the
weekly backup copies to the three gmk servers without `--del`, so those
copies are append-only; the staging dot-dir is never backed up.  Test-guest
secrets (`id_ed25519` and the like) are stored 0400 and go to those backups
too.

## Commands

```
vm-store init /bkoscratch/bko-store --role mirror        # once, on Chopin
vm-store init --bigfoot                                  # once, from Chopin (after S0)
vm-store init /bkoscratch/bko-cache --role cache [--cap 100G --floor 100G]

vm-store publish GUEST...            # Chopin: store vms/GUEST's current state, then relink the caches
vm-store publish --changed --push    # weekly (by hand; there is no scheduler)
vm-store publish --changed --stateless G1,G2   # and these state-less guests too (opt-in)
vm-store publish ... --no-relink     # leave the cache hosts' vms/ alone
vm-store push [--now]                # Chopin to Bigfoot, in VM_STORE_WINDOW unless --now
vm-store relink-caches [GUEST...] [--hosts NAME,...] [--existing] [--offline] [--dry-run] [--json]
                                     # Chopin: run link on every cache host

vm-store ensure GUEST[@VID]          # prints the guest folder made of that version
vm-store fetch GUEST...              # the same, printing nothing (prefetch)
vm-store link GUEST[@VID]... | --all # caches: point vms/GUEST at that version (default latest)
vm-store gc [--keep N|all] [--prune-only] [--dry-run]   # drop old versions (VM_STORE_KEEP); caches:
                                     # then make room, least recently ensured first (not with
                                     # --prune-only); the mirror: only what Bigfoot holds
vm-store list [GUEST] [--source chopin]
vm-store status
vm-store status --farm [--json]      # Chopin: each cache host's vms/ against latest
vm-store verify [--where local|bigfoot]
vm-store bigfoot-health [--pool-only] [--json]   # Chopin: is Bigfoot fit to write to? exit 0 yes, 1 no
vm-store share GUEST... | --all [--dry-run] [--verify] [--blocks] [--json]
                                     # Chopin: vms/'s disks share the mirror objects' blocks (spec 3.0a);
                                     # --blocks: also the blocks a differently laid-out disk has in common
vm-store compress GUEST... | --all [--stateless] [--dry-run] [--json]
                                     # the disks as zstd forms (spec 3.0b): objects in place, Chopin's
                                     # vms/ re-encoded onto them; on a cache, the mirror's forms

# rebuild inputs (kind inputs, below)
vm-store publish --from DIR --inputs [in.NAME] [--include GLOB]... [--exclude GLOB]...   # Chopin
vm-store link --inputs in.NAME[@VID]... [--adopt] [--hold TOKEN [--pid PID] [--hours N]]  # a cache or Chopin
vm-store hold in.NAME[@VID] TOKEN [--pid PID] [--hours N]
vm-store release TOKEN [in.NAME]
vm-store export in.NAME[@VID] DIR    # a real folder of the entry's files again
vm-store status --inputs [--json]    # entries here; real dirs and *-wt media (Chopin: every cache host's too)
vm-store verify --deep               # also hash the live inputs copies
vm-store verify --where bigfoot --sha in.NAME...   # Chopin: hash those objects on Bigfoot
```

Exit status: 0 ok, 1 failure, 2 usage, 3 busy (try later; compress: also
unpushed objects), 4 no room, 5 share found a disk that differs from its
object, or compress a form whose content isn't its source's (it stops there,
nothing of it replaced), 6 no such inputs entry (`in.NAME` has no latest
where a source answered: rebuild-one's cue to fall back to `vms/G`).

## Compressed disks (zstd forms)

Since 2026-11-30 the store keeps its disks compressed (spec section 3.0b).
A disk's *form* is `qemu-img convert -c -o compression_type=zstd` of it
(zstd: 8.7 s for ubuntu24 where zlib took 70.7 s, the same 1.9 GiB), its
`fresh-install` snapshot taken again with the source's date, so one disk
always gives the same bytes.  It replaces nothing before `qemu-img compare`
and `qemu-img check` pass.  Guests boot from it as before (ubuntu24,
freebsd15, openbsd8: the same boot-to-ssh time); writes land uncompressed.

- **publish** stores a guest with `image-state` as forms (named by their own
  bytes; the manifest's `encoding` names the disk they were made from), then
  re-encodes `vms/G` onto them.  `VM_STORE_COMPRESS=0`: raw copies.
- **compress** on Chopin: each object stored raw gets its form in its place
  under the same name, recorded in `forms/OBJECT.json` (manifests, Bigfoot,
  VIDs and generations unchanged), but only when Bigfoot holds it already
  (else `unpushed`: push, then compress again), and a guest's objects only
  together, with its `vms/G` stored (else `waits`: they share their blocks).  Then each real `vms/G` of a
  stored generation: its disks become reflinks of the forms (proven first),
  `image-state`'s sha256 and `image-stat.json` follow, and `vms/` shares the
  mirror's blocks again.
- **compress** on a cache: adopts the mirror's forms (encodes here when that
  gives the mirror's bytes, else fetches them); `ensure` fetches a form with
  its record.  So every host holds the same bytes, and the live dirs'
  `image-state` names them.
- **Sidecars:** a `DISK.sha256` (sha256sum's line, pclinuxos's) naming the
  disk's old bytes follows the form, in `vms/G` and in the caches' live dirs.
- **Left as they are:** state-less guests (t2 keys them by their bytes:
  `--stateless` takes them, and t2 tests them again), busy guests (a QEMU on
  the disk, the fleet or guest lock, an unfinished update), disks with other
  snapshots than one `fresh-install` that is the active content.

```
vm-store compress --all --dry-run     # what it would do
vm-store compress --all               # Chopin first, then each cache host
vm-store verify                       # forms check against their records
```
Progress goes to stderr; stdout carries only the result.

## Bigfoot's health gate

Since the 2026-11-13 DantePool suspension (a push without an rsync timeout
hung on the suspended pool for about 8 h), every job that talks to Bigfoot
first runs a health probe. The probe is one ssh round trip under a local
45 s timeout, each step on Bigfoot under 5 s. Bigfoot not answering in that
time counts as unhealthy, and the verdict keeps what the probe said before it
stopped (a SUSPENDED pool, say, before `zpool status` hung). The probe checks
three things:

- `zpool list -H -o health` of `VM_STORE_BF_POOL`;
- whether `zpool status` shows a scrub or resilver in progress;
- the USB reset and disconnect lines (`error -71` among them) in Bigfoot's
  kernel log over the last `VM_STORE_BF_RESET_WINDOW`, read by
  `sudo -n journalctl _TRANSPORT=kernel`, not `-k` (which means this boot
  only): resets before a reboot count as long as Bigfoot's journal is
  persistent. Without passwordless sudo this check is skipped with a
  warning; it does not fail.

- **push** needs all three to pass: the pool `ONLINE`, no scrub or resilver,
  and no USB reset in the window. Otherwise it exits 1 with `push: Bigfoot is
  not healthy: ...; not pushing`, before any rsync. `--now` skips only the
  window, never the gate. `--dry-run` prints the verdict and doesn't fail;
  with the pool not `ONLINE` (or no answer) it lists nothing either, since a
  suspended pool would hang the listing there.
- **Readers** need only an ONLINE pool: `verify --where bigfoot`, `status`,
  `list --source bigfoot`, `init --bigfoot`, and ensure or fetch from a
  `bigfoot=` source. A Bigfoot source that fails the check is down for the
  run, so ensure tries the next source.
- **rsync:** every rsync to or from Bigfoot passes
  `--timeout=$VM_STORE_RSYNC_TIMEOUT`. When one fails (exit 30 is the I/O
  timeout), the probe runs once and its verdict goes into the message (`...;
  Bigfoot is not healthy: pool DantePool is SUSPENDED`). If Bigfoot is not
  healthy (and `VM_STORE_BF_GATE=1`), push then stops instead of sending the
  rest; on a healthy pool it goes on and runs the accept step as before.
- **xfer.lock:** rsync's `--timeout` also counts the silent wait for
  Bigfoot's `xfer.lock` (one stream at a time), so each try's `flock` waits
  30 s less than the timeout (270 s by default) and then exits 99. vm-store
  tries again while the lock stays busy, up to an hour in all, as the old
  `flock -w 3600` did. If an rsync fails anyway, the probe also says when
  the lock is still held (`Bigfoot's xfer.lock is still held`).
- **Override:** `VM_STORE_BF_GATE=0` skips the gate and prints a loud
  warning. It is for a pool you know is fine, for example during a scrub you
  started yourself.

From other scripts on Chopin (the nightly push wrapper, the results and
attic syncs), gate on the subcommand:

```
testvm/vm-store bigfoot-health || { echo "bigfoot unhealthy; not syncing" >&2; exit 1; }
testvm/vm-store bigfoot-health --pool-only     # a reader: only the pool's health counts
testvm/vm-store bigfoot-health --json          # {"ok", "reasons", "health", "scan", "resets", "last_reset", "warnings", ...}
```

The subcommand exits 0 when healthy and 1 when not, and prints `healthy: ...`
or `unhealthy: REASON; ...` on stdout. It exits 2 on a usage error, or when
it isn't run on the mirror: by D2 only Chopin talks to Bigfoot. It ignores
`VM_STORE_BF_GATE`. Put a timeout on your own rsyncs to Bigfoot too
(`--timeout=300`), and keep any lock wait of theirs shorter than it.

## Versions

A guest with `image-state` gets the version `g` + the first 16 hex of its
generation; one without gets `i` + 16 hex of t2's `img:` sum of its disks.
Publishing a version again changes nothing (but finishes a publish that died
before moving `latest`).  `latest` moves to a new `g` version with more
updates, to the first `g` version of an `i` one's disks, or with
`--set-latest`; a new `i` version (a rebuild) never moves it on its own.

Publish the changed guests weekly (`publish --changed --push`), not after
every vm-update round: until deltas (M2) every new version is a full copy
kept forever on Bigfoot and on each gmk server.  Nothing schedules it.

A guest without `image-state` is published by name, and `--changed` skips
it unless `--stateless G` names it (repeatable, or comma-separated).  An
opted-in guest is always copied and hashed, since its `i` VID is known only
then; an unchanged one is dropped at commit ("already published").  Its
`latest` follows `vms/G` as with `--set-latest`, so a rebuild of a guest in
development becomes its latest (by name, without `--stateless`, a rebuild
leaves `latest` alone).  Which guests to opt in is the user's call.

`sculpt2610` gets an `image-state` from `testvm/sculpt-update` (vm-update
refuses it: it has no sshd), on its first real run, in vm-update's format;
from then on it is a `g` guest like the others, and a Sculpt update is a new
generation that `publish sculpt2610` (or `sculpt-update --publish`) stores
and `link` brings to the caches.

**The floor** (default 200G on the mirror): by default every copy needs
its allocated size, reflinked or not, and publish refuses (exit 4) when that
would take free space below the floor.  Opt in with
`VM_STORE_FLOOR_REFLINK=1` to count what the copies write now instead: with
`VM_STORE_COPY=auto`, the guest's disks on the store's file system and a
probe file there reflinking, a copy writes no new blocks, so it needs no
room and goes ahead even below the floor (with a warning).  The blocks a
reflinked object comes to hold alone are taken later, as vm-update rewrites
the guest's own image, and nothing checks those against the floor.  A
reflink that fails at copy time is checked again as a full copy before it
is made.  Whether to opt in, or lower Chopin's floor instead, is the user's
call.

Publish takes vm-update's fleet lock (exit 3 while a round or update runs),
and refuses a guest with an unfinished update, a disk with a backing file,
or one open for writing (a writable boot, vm-mount without `--ro`).  Readers
(`--ram`, `--snapshot`, compare, ht1) don't stop it.

## Retention: the latest version only, on the local hosts

Decided 2026-12-01 ("don't keep old versions"): Chopin's mirror and each
cache keep only each guest's latest version; Bigfoot's masters keep the
whole history and nothing ever deletes there.  `VM_STORE_KEEP` (else the
root's `store.json` `"keep"`, else 1) is how many versions of a guest stay:
the latest and the KEEP-1 newest others; `all` keeps everything (the old
behaviour).  Besides those, a version stays whole while:

- a `vms/G` link points into it, or Chopin's real `vms/G` is at it (its
  `image-state` generation; `latest` for a state-less guest);
- one of its own objects is in use by gc's rules: a QEMU holding it, an
  overlay on it (a t2/bs2 job's, an ht1 R dir), a `used/` stamp younger
  than `VM_STORE_MIN_AGE` (a job's ensure of an old version), with the
  same 7-day rule for unreadable dirs;
- on the mirror, Bigfoot doesn't hold it whole (its manifest pair, and each
  object at its canonical size): it goes after the next push.

An object a kept version also names never goes.  On the mirror the
manifests stay (the history; `list` says `pruned here`), each with a
`VID.pruned` record written before its objects go: `verify` then counts
those objects as `pruned`, `verify --where bigfoot` doesn't call Bigfoot's
copies extra but does report one of their objects Bigfoot no longer
holds (the only copy is gone), and `latest` never moves to such a version
(`--set-latest` of it is refused: publish a new generation instead).  A
cache keeps its manifests anyway.

It runs by itself: `push` prunes the mirror after a push; `publish` prunes
the guests whose `latest` moved (when Bigfoot already holds what it
supersedes, else the next push does); `link` prunes the cache it ran on;
`relink-caches` (and publish's relink) runs each guest's `link` with
`VM_STORE_LINK_PRUNE=0` and then `gc --prune-only` once per host (one
in-use scan, about 15 s on a cache host, not one per guest); a cache's
`gc` prunes first, then evicts to its cap.  `vm-store gc [--keep N|all] [--dry-run]` runs it by
hand on either role, saying what each kept version waits for.  Since every
new zstd version is a full copy that shares no blocks with the one before,
this is what stops the mirror from growing by a guest's size per publish.

## Disk sets: a test's disks, not a guest

`vm-store publish --from DIR --diskset NAME` stores DIR's disks (one boot
`*.qcow2` and vm-run-options' `--disk` ones, as for a guest) as a version
whose manifest says `"kind": "diskset"` (spec section 1.5).  The one disk set
today is `ro-boot-zoo`, the seeded disks every image boot test attaches
(stick/boot-modes.sh, docs/design/ro-boot-other.md, "Regression guard"; its
VID is pinned in stick/ro-boot-zoo.pin).  A test gets it with `vm-store ensure
ro-boot-zoo@VID`, whose folder it attaches through its own overlays; ensure,
fetch, push, verify and gc treat it as any version, and a running test's
overlays and QEMU keep its objects from gc.  It is never a guest: `link`
refuses it (named, or a link `--all` meets), `relink-caches` leaves it out
(and refuses it named), its publish relinks nothing, and `status --farm`
shows no row for it.  Publish it with `--no-relink` too while any host's
synced vm-store predates disk sets: an older relink would link it.

## Rebuild inputs: installer ISOs and other build media (kind `inputs`)

The contract is `docs/design/iso-store.md` (D1-D7 approved 2026-12-18).
Each `/bkoscratch/rebuild-inputs/NAME` folder is an entry `in.NAME` whose
manifest says `"kind": "inputs"`, has no disks, and lists every file as
`{rel: {object, mode, size}}` (`rel` may hold slashes) plus the `filter`
(`--include`/`--exclude`) it was published with.  Objects are
`sha256-HEX.file` (0400); identical bytes are one object.  The version is
`i` + 16 hex of the sorted `rel<tab>sha<tab>mode` lines, so publishing the
same folder again changes nothing, and `latest` always moves to a new one.

- **Which files** (spec 1.4): every regular file, no SKIP_GLOBS, no size
  cap.  Skipped and said: dotfiles and dot dirs, `*.part`, `*.part.*`,
  `*.joined`, `.partial`, `*.pid`, `*.log`, a file `X` with `X.part` beside
  it, the derived ISOs `*-auto-part-*.iso*` and `*-bko-*.iso*`, dirs at the
  folder's top named `x`, `peek`, `extract`, `inspect`, `try[0-9]*` (deeper
  ones are kept: Slackware's `slackware64/x`), and a top `.vm-store.json`
  even with `--include`.  Refused (nothing
  taken): a running `fetch.pid`, any `*.part.N`, a symlink, a `*.recovery`
  file.  `--include GLOB` takes what a skip rule drops; `--exclude GLOB`
  leaves a file or dir out (matched on the relative path and the name).
- **publish** runs on Chopin under a lock of the entry's own
  (`guests/in.NAME/.publish.lock`), not vm-update's fleet lock.  Files are
  reflinked into `.incoming` where the file system can (such a file needs no
  room), else copied (its size counts against the floor).
- **The live dir** `live/in.NAME/VID/in.NAME/` holds a reflink copy of each
  object under its own name and mode (never a symlink: builders realpath
  their inputs and `cp` them).  If the file system refuses the clone, it
  stops; `VM_STORE_INPUTS_COPY=full` makes full copies (their size checked
  first).  The leaf and its subdirs are 0555, so a builder can't add files
  there; the files stay writable, so a write changes only that copy.
  `.vm-store.json` records each copy's size and mtime: `link --inputs` and
  `ensure` rebuild a changed copy from the objects unless a live hold names
  that version; `verify` reports it, and `verify --deep` hashes the copies.
- **link --inputs** (a cache or Chopin) points `VM_STORE_INPUTS_DIR/NAME` at
  the live dir by one rename, fetching first.  A real folder there is
  unpublished inputs: refused, or with `--adopt` taken when every file the
  rules take equals an entry file (size and sha256) and none is missing;
  its files then become the objects (nothing fetched) and the folder moves
  to `VM_STORE_INPUTS_ATTIC/NAME` (it must be on the same mount: a bind
  mount, as cinqcent's rebuild-inputs, refuses the rename even on one file
  system, so `--adopt` tries one with an empty dir first and refuses before
  it takes anything).  The link
  is never moved to a newer version while a live hold names the linked one.
  gc and prune remove the link with the version, so the link exists exactly
  while the entry is here.  `link` (no `--inputs`) refuses an inputs entry,
  `relink-caches` and publish's relink leave it out, `status --farm` has no
  row for it.
- **Holds**: `holds/in.NAME/TOKEN` with host, pid and the pid's start time.
  A hold with a pid lives while that pid runs on its host (start time
  checked against pid reuse where `/proc` has it); its expiry (72 h, or
  `--hours`) counts only where that can't be checked.  A hold without a pid
  lives `--hours` (12 h).  gc and retention keep a held version whole and
  drop dead holds.  A QEMU reading a live copy (its lock on that copy's
  inode, which is not the object's) keeps that version too.  `link --inputs --hold T --pid P` takes one in the same
  step; `release T` drops T's holds.
- **Stamps**: `ensure` and `link` stamp an inputs version's objects in
  `used/`, on Chopin too (guests keep today's stamping).
- **Caches**: inputs have no retention there (no keep=1: a pinned link
  caches no latest); they count against the cap and go least recently used
  only when gc needs the room, an evicted object's live dir and link with it
  at once (a reflinked copy holds its blocks until then).  With
  `VM_STORE_INPUTS_COPY=full` the live copies count against the cap too.
- **Chopin's retention for inputs**: with `VM_STORE_INPUTS_PRUNE=0`
  (store.json's `inputs_prune`, the default) nothing of an inputs entry is
  pruned.  With 1, a version stays while it is held, on
  `testvm/store/inputs-keep-hot` (names or globs), stamped within
  `VM_STORE_INPUTS_HOT` (7 days), or not whole on Bigfoot; `latest` is not
  kept as such.  Past `inputs_cap` (store.json, default 120G) the coldest
  hot ones go too, never a held or keep-hot one.  Guests are unchanged.
- **Fetch-back** (Chopin only, inputs only): `ensure` or `link --inputs` of
  a pruned version fetches its objects from Bigfoot (the pool gate,
  `xfer.lock`, the bwlimit and rsync timeout, no `--compress`, not
  window-gated), after pruning other inputs down to `inputs_cap` less the
  fetch and checking the floor (exit 4 when held and keep-hot ones leave no
  room).  Bigfoot's pool not readable, or ssh to it failing: `in.NAME is
  only on Bigfoot and Bigfoot's pool is not readable`.  `VID.pruned` goes once every object is
  back and sha-checked.  A guest object missing on Chopin is still damage.
- **verify --where bigfoot --sha in.NAME[@VID]...** hashes those objects on
  Bigfoot (niced, ionice idle, under `xfer.lock`), not over the LAN.
- **status --inputs** lists the entries here (versions, resident, held,
  last use, keep-hot), and per host (on Chopin each cache host too) the
  inputs dir's links, dangling or foreign links, real dirs (unpublished
  inputs), and install media in `VM_STORE_INPUTS_WT` dirs.
- **export in.NAME DIR** makes a real folder of the entry again (reflink
  copies where it can, with the modes), for a rollback.

A `*-bootstrap-qemu.sh` rehearsal on some host reads its ISO from a path
given by hand: run `vm-store link --inputs in.NAME` on that host first (the
scripts' headers don't say so: they are GuestTest2 harness files).
`make-bootstrap.sh`'s "on both hosts" note is left as it is for the same
reason.

## The guest folder

`ensure` prints `ROOT/live/GUEST/VID/GUEST/`: the disks as relative links to
the read-only objects (under their own names, so `vm-run-options`' `--disk`
names still work), the sidecars as copies with their modes (`id_ed25519`
0600), a synthesized `image-state`, and `.vm-store.json` naming the version.

vm-run refuses to boot a store object writable, and vm-mount refuses to mount
one without `--ro`, even as root: boot it with `--ram` or `--snapshot`.
qcow2-punch.py refuses it outright.

## Cache hosts' `vms/`: link

On a cache host without a full `vms/` (the small hosts, Copland and Cage:
hosts.json's hosts without the `fleet` role), each `$BKO_WORK/vms/G`
is a symlink to `ROOT/live/G/VID/G`, so the test scripts find the guest
where they always do.  `vm-store link G` ensures G's latest (fetching it
from Chopin) and re-points `vms/G` at it with one rename (`--offline`: only
what is cached; `G@VID`: that version, a rollback; `--dry-run`: say what it
would do).  `link --all` re-points every `vms/` link that already points
into this store, hand-made ones and dangling ones included; it adds none.
Link:

- runs on a cache root only (exit 1 on the mirror);
- never replaces a real `vms/G` folder, nor a link that points anywhere
  but this store's `live/G/` (exit 1, before fetching anything);
- refuses (exit 3, after the fetch) while a VM of G runs: a QEMU program
  holding one of the current version's disk objects (rule a's lock test),
  or a `compare.py` / `compare-freebsd.sh` of G (Linux `/proc`);
- does nothing to a link that already names the version.

### Publish relinks the caches

After a publish, Chopin runs `link` on every cache host for each guest
whose `latest` moved (or that was published for the first time): one ssh
per host, the hosts at once, while `--push` runs.  `--no-relink` skips it,
and `--dry-run` never does it.  The same is `vm-store relink-caches` by hand:

- GUESTs default to every guest with a `latest` on Chopin. A guest a host
  doesn't have yet gets a new link there; with `--existing`, only a guest
  whose `vms/G` is already a link into a store is relinked (what `link
  --all` takes), and the others are "skipped".
- A guest in a host's `cache_skip` (a list of guest names in its hosts.json
  row; only choubox's, a reserved row since 2026-12-13, has one) is never linked there, by publish or
  by hand, even when named: it is "skipped" ("cache_skip in hosts.json"), and
  a host with nothing else to link gets no ssh.  `status --farm` shows such a
  guest missing there as "skipped", not as skew.
- On each host it runs that host's own `~/backotter-work/testvm/vm-store
  link [--offline] [--dry-run] G`, one guest at a time, so the host's own
  rules hold: a running QEMU or compare of G leaves it alone (busy), and a
  full folder or a link of someone else's is refused.  A full folder whose
  `image-state` is already the latest generation counts as "already" (link
  isn't run on it), so a current folder never fails a publish.
- `--hosts cage,copland` takes only those (an unknown name is a usage error).
  A host's run may last `VM_STORE_RELINK_TIMEOUT` (2 h) in all; one that
  doesn't answer ssh, or runs out of time, is "down", and the others go on.

The cache hosts are `VM_STORE_CACHE_HOSTS` (`name=ssh` tokens, `cage=m@cage.local`;
empty: none), or else hosts.json's rows that are enabled, amd64 (no `arch`
is amd64) and have the `cache` role.  Whatever the source, a host named
`bigfoot`, or whose ssh target is `VM_STORE_BIGFOOT_HOST`'s host or
`m@bigfoot.local`, is left out with a warning: only push talks to Bigfoot.

The report is a line per host, counting its guests by how they ended, and a
line for each guest not on the latest:

```
cage: 18 linked, 2 already, 1 busy
  void-musl: busy: a QEMU program has void-musl.qcow2 open (...); link it later
copland: down, 21 guest(s) not linked (ssh: connect to host copland.local port 22: No route to host)
cinqcent: 19 already, 2 refused
  alpine324: refused: a full folder (...)
```

A guest ends as linked, already (it was current), would-link (`--dry-run`),
skipped, busy, down, old (the host linked a version it held, not Chopin's
latest: Chopin didn't answer it, or `--offline`), no-room, refused or
failed.  relink-caches exits 0 when every host it reached is on the latest
for every guest asked, 3 when only busy or down ones are left, 4 for no
room, 1 for any refusal or failure.  Publish prints the same report on
stderr; a relink problem never undoes a publish, but it shows in publish's
exit: 3 for busy or down hosts (when publish was otherwise fine), 1 for
anything worse.

`vm-store status --farm` checks the result without changing anything: for
each guest with a `latest` on Chopin, what each cache host's `vms/G` is
(one ssh per host, at once): `ok` (a link to the latest), an older VID,
`missing`, `ok folder` or `folder gXXXX` (a full folder, by its
`image-state` generation), `folder ?` (no `image-state`: not counted),
`foreign link`, `dangling VID`, `broken VID` (no whole version there),
`unreadable`, or `down` for a host that didn't answer.  Chopin's own column
is for information: `unpublished gXXXX` is a guest updated since its
publish.  The last line is `skew: N`, then the stale and missing guests per
host.  It exits 0 with no skew, 1 with skew, 3 when a host was down and
nothing else was wrong.

### What gc keeps

gc keeps whatever `vms/` uses (rule f): every object of a version a `vms/G`
link resolves into, and every object a link inside a real `vms/G` resolves
to; it never removes a `live/G/VID` a link points into.  So a cache's
linked guests are never evicted however long ago they were ensured, and
once `link` moves `vms/G` on, the old version ages out like any other.
A dir under `vms/` gc can't read (a sudo `compare.py`'s 0700 one) may hide
a link: gc says "can't read" and keeps what was ensured in the last 7 days,
as for an unreadable overlay scan dir.  The overlay scan doesn't walk
`VM_STORE_SCAN_SKIP`'s trees.  It doesn't count a dir it can't read inside an OS
tree (a chroot: `usr/` plus `etc/os-release`) as blind either; it reports how many
in one line.  An unreadable `*.qcow2` stays blind wherever it is.

Before it calls a path blind, gc reads it as root, read only, with
`sudo -n` (probed once per run with `sudo -n true`): a small Python helper
walks the dir as the scan does (into mounts, not into linked dirs), follows
each regular `*.qcow2`'s backing chain, and lists a `vms/` dir's links.
What it finds counts as usual (an overlay keeps its objects, a link keeps
its version), and gc says "read N unreadable paths with sudo -n".  Only
where `sudo -n` can't (a password needed, a 60 s timeout, `VM_STORE_SUDO=0`)
does the path stay blind.  So a root-made leftover (a test's 0700
`/bkoscratch/tmp/holebug/repo-restic`) no longer blinds every gc on the test
hosts.  Size a cache's cap for every linked guest plus room for one new version.

This is an interim step of M3 (`docs/design/image-store.md` section 3): the
per-job pins (`VM_STORE_PIN`, `vm_store_dir`) are not built.

## Environment

| Variable | Default |
|---|---|
| `VM_STORE_ROOT` | `/bkoscratch/bko-store` if it exists, else `/bkoscratch/bko-cache` |
| `VM_STORE_SOURCES` | hosts.json's enabled `store-mirror` rows in table order, each `NAME=SSH:/bkoscratch/bko-store`: `chopin=m@chopin.local:/bkoscratch/bko-store` today (never Bigfoot's row; no table or no such row is an error, read only when a fetch needs a source) (in order; a bare path is a local source; on Chopin only, `bigfoot=m@bigfoot.local:/media/DantePool/bt/BkoStore` may be added for a test cache root) |
| `VM_STORE_BIGFOOT`, `VM_STORE_BIGFOOT_STAGE` | `/media/DantePool/bt/BkoStore`, `/media/DantePool/bt/.bko-staging` |
| `VM_STORE_BIGFOOT_HOST` | `m@bigfoot.local` (empty: Bigfoot's side runs here on local paths, for tests) |
| `VM_STORE_BWLIMIT_BIGFOOT` | `40000` (KiB/s of compressed bytes on the wire, not of the files) |
| `VM_STORE_WINDOW` | `00:30-07:30` (push only) |
| `VM_STORE_RSYNC_TIMEOUT` | `300` (seconds; `rsync --timeout` of every rsync to or from Bigfoot; its `xfer.lock` wait is 30 s less) |
| `VM_STORE_BF_POOL` | the pool `VM_STORE_BIGFOOT_STAGE` is under (`/media/POOL/...`), else `DantePool` |
| `VM_STORE_BF_RESET_WINDOW` | `6h` (the gate's look-back for USB resets in Bigfoot's kernel log; `0` skips that check) |
| `VM_STORE_BF_GATE` | `1`; `0` skips Bigfoot's health gate (with a warning) |
| `VM_STORE_COPY` | `auto` (reflink, else a sparse copy); `plain` |
| `VM_STORE_COMPRESS` | `zstd` (publish stores a guest with `image-state` as zstd forms); `0` stores raw copies |
| `VM_STORE_FLOOR_REFLINK` | `0` (publish counts every copy's allocated size against the floor); `1` counts a reflinked copy as no new space |
| `VM_STORE_SCAN` | `/mnt/bko-ram /dev/shm /bkoscratch` (gc's search for overlays) |
| `VM_STORE_SCAN_SKIP` | `/bkoscratch/tools` (trees that search never walks: tool trees and chroots with no overlays) |
| `VM_STORE_SUDO` | `auto` (gc reads what it can't read with `sudo -n`, when that works); `0` never runs sudo |
| `VM_STORE_MIN_AGE` | `24h` (gc keeps what was ensured more recently) |
| `VM_STORE_KEEP` | the root's `store.json` `"keep"`, else `1`: versions of each guest the mirror and a cache keep (the latest and the newest others); `all` keeps every one |
| `VM_STORE_CACHE_HOSTS` | unset: hosts.json's enabled amd64 hosts with the `cache` role; else `name=ssh` tokens (`cage=m@cage.local copland=m@copland.local`; empty: none); never Bigfoot |
| `VM_STORE_RELINK_TIMEOUT` | `7200` (seconds; one cache host's whole relink, fetches included) |
| `VM_STORE_CAP`, `VM_STORE_FLOOR` | the root's `store.json` |
| `VM_STORE_INPUTS_DIR` | `/bkoscratch/rebuild-inputs` (where `link --inputs` puts its links) |
| `VM_STORE_INPUTS_ATTIC` | `/bkoscratch/iso-attic` (where `link --inputs --adopt` moves a real folder; the inputs dir's mount) |
| `VM_STORE_INPUTS_COPY` | `reflink` (live copies are clones or nothing); `full` copies them (their size checked first) |
| `VM_STORE_INPUTS_PRUNE` | store.json's `inputs_prune`, else `0`: Chopin prunes no inputs; `1` turns its inputs retention on |
| `VM_STORE_INPUTS_CAP` | store.json's `inputs_cap`, else `120G` on the mirror: resident inputs past it go coldest first |
| `VM_STORE_INPUTS_HOT` | store.json's `inputs_hot`, else `7d`: on the mirror a stamp keeps an inputs version this long |
| `VM_STORE_INPUTS_KEEP_HOT` | `testvm/store/inputs-keep-hot` (entries the mirror never prunes) |
| `VM_STORE_INPUTS_WT` | `/bkoscratch/*-wt` (OS sessions' dirs `status --inputs` lists media in) |
| `BKO_WORK` | `~/backotter-work` (`vms/` is under it: link's links, gc's rule f) |

## Tests

```
cd testvm/store && python3 -B -m unittest tests.test_vmstore
bash testvm/store/tests/vm-run-guard.sh
```

Both use temp dirs only.  Without qemu-img (the Mac) the disks are
hand-built qcow2 headers, and the real-image cases are skipped; under a bash
older than 4 the guard script tests only `in_store`.
