# A GELI or ZFS key file behind a symbolic link (fix/geli-zfs-key-link, 2026-12-21)

The follow-ups of docs/design/crypttab-key-link.md for FreeBSD's GELI and
for ZFS's `keylocation=file://`: the same bug, the same resolver.

## The problem

The boot stage's key steps run in the rescue system before /dev, /proc,
/sys and /run are bound into the restored tree T. Two of them handed a
key file to a tool as `T/KEY`, so a link on KEY's path was followed in the
rescue system's namespace: an absolute link from the rescuer's /, a
relative one whose `..` climbs past T's root into T's parent.

- **GELI** (`geli_boot`, holt/src/other/geli.rs): `geli setkey -n 0 -K
  T/KEY ... DEV` ran as a bare argv, then the next step removed the
  temporary key the provider was made with. A link to a file the rescue
  system has keyed the provider with that file. The restored loader and
  rc.d/geli read KEY in the restored system, where the link leads
  elsewhere, so the restored boot can't attach the provider, and with the
  temporary key gone nothing opens it: a lockout. A key file under /dev
  (a raw key device, `-K /dev/da1`) read the rescuer's device the same way.
- **ZFS** (`zfs_key_file_checks`, holt/src/load/zfsbootmenu.rs): `cmp -s
  GIVEN T/PATH` checks that the restored key file is the key `--key-file`
  gave. A link there compared the rescuer's file: a false refusal (the
  stage fails, nothing is damaged), or a false pass when the rescuer's
  file happened to hold the key.

## The fix

- **GELI setkey** is a `sh -c` key step. Each key file is resolved first
  with `"${BKO_HOLT:-bko-holt}" key-path T KEY` into `$k1`, `$k2`, ...
  (`setkey_key_path`), and setkey gets those: `geli setkey -n 0 -K "$k1"
  ... [-i N -J FILE | -P] DEV`. A refusal (3: no link on the path, 4: a
  link) or a `key-path` that can't run (127) fails the step there: no
  setkey, and the next step, the temporary key's removal, never runs. The
  text (`setkey_refused`) says that nothing was changed, that the provider
  still opens only with the temporary key `RUN_DIR/keys/PROV.key` while
  this run has it (it is in RAM: after a reboot nothing opens it and the
  restore starts again from the format stage), and how to go on:
  - no link (3): put KEY back in the restored tree and run the boot stage
    again; keyed by key files alone, also: start again from the format
    stage with `--key-file PROV=FILE` (no setkey step then, so a key file
    missing from the backup doesn't matter);
  - a link (4), keyed by key files alone: put the file the link leads to
    back, or start again from the format stage with `--key-file
    PROV=FILE`, which makes the provider with FILE's key and sets no key
    slot from KEY;
  - a link (4), keyed by both: only putting the file back helps, since
    `--key-file` gives such a provider only its passphrase.

  The task that started this branch said a provider keyed by both also
  opens with its passphrase before setkey. It doesn't: assemble makes it
  with `-P -K TEMPORARY` whatever `keyed_by` is, and boot's setkey sets the
  key files and the passphrase together (`-J`). The text says so.

  bsdinstall's boot-pool layout (/boot a relative link to bootpool/boot,
  key file /boot/encryption.key) resolves inside T to
  T/bootpool/boot/encryption.key, as before.

- **Where key-path runs on FreeBSD.** The FreeBSD rescue image runs
  bko-holt's own FreeBSD build; other/load.rs already runs it as
  `current_exe()` (`write-table`, `fat-set`). exec's `key_step_env` gives
  every key step `BKO_HOLT=current_exe()` on any OS, and setkey has always
  been a key step, so the step finds that bko-holt whether or not it is on
  PATH. `key-path` uses only std::fs and std::os::unix, nothing
  Linux-specific, and the script only POSIX sh (`$(...)`, `${V:-x}`,
  `case`), which FreeBSD's sh has.

- **`key-path`'s first check** (`keylink::in_restored_tree`) is now an
  absolute path in T without `..`, not under /dev, /proc, /sys or /run.
  The `:` crypttab's `restorable_key_file` refuses (systemd's
  `path:device`) is only a name's for GELI and ZFS. LUKS is unchanged:
  its plan filters crypttab's key files by `restorable_key_file` before any
  `key-path` call, and the dump's `keylink::of` still does.

- **GELI dump** (`dump_partition`): `keyfile_links`, beside `keyfiles`,
  for each key file with a link on its path: `{"key_file", "key_file_resolved",
  "key_file_regular"}`, read as crypttab's are (`keylink::of_path`: the
  dump system's tree, a chroot at its root, stopping at /dev, /proc, /sys
  or /run). Absent with no link, so existing dumps and the corpus are
  unchanged; old dumps load. Redacted as crypttab's key fields are.
  holt-json.md, "A GELI key file behind a link".

- **GELI plan** (`geli_refusals`): where the restored key files are used
  (keyed by `both`, or `keyfile` without `--key-file`), a key file under
  /dev, /proc, /sys or /run, or one whose recorded link leads there,
  dangles, loops or ends at something other than a regular file
  (`keylink::Link::refusal`), is a problem before `geli init`, naming the
  key file and the way on (`--key-file PROV=FILE`, or for `both` that none
  covers it). Such a provider keyed by key files alone asks for
  `key_file_elsewhere` (with `--key-file`, nothing is refused and its key
  is the provider's). A dump without `keyfile_links` plans as before; the
  boot stage still refuses a bad link, then after `geli init`.

- **ZFS** (`zfs_key_file_checks`): `k=$(... key-path T PATH) || ...;`
  then the same `cmp` against `"$k"` (a passphrase or hex key may have one
  newline more or less; since 2026-12-30 only where both files can be read:
  one that couldn't passed for a key of just a newline). A refusal or a
  failed call fails the step, saying the restored key file can't be checked,
  that nothing was changed (the pool opens with `--key-file`'s key), and to put the file
  (or the file the link leads to) back and run the boot stage again.

  Not done here: `key_file_in_tree` still decides by the mount of the
  link's own path, not its target's (an /etc/zfs/k link into a tmpfs or
  another filesystem counts as in the tree). Deciding by the target needs
  the dump to record the link, as GELI's now does; the boot stage's
  `key-path` at least refuses such a link into /run.

## Restore output

For key files with no link (every corpus guest and every HoltTest guest
so far), `key-path` prints `T/KEY` itself: setkey and cmp get the same
path as before, and the provider's key slots and the compare are
unchanged. Only the plan's text gained the call.

Golden plans changed in exactly the key step's line (plan.txt, and
plan.json's argv and text): freebsd15-geli-ufs (setkey) and void-zbm-enc
(the ZFS check). plan.json's `arch` stays x86_64 (bless ran on an arm64
host and rewrote it in every plan.json; those were put back).

## Tests

- geli.rs: `setkey_resolves_the_key_files_inside_the_target_under_sh`
  (two key files, both kinds, with a fake bko-holt: resolved paths to
  setkey; 3, 4 and 127 fail before setkey with their texts),
  `key_path_reads_geli_key_files_inside_the_target` (relative /boot ->
  bootpool/boot, absolute link, `..` past /, a link into /dev, a loop, a
  `:` in a name), `a_geli_key_files_link_is_recorded_and_refused_in_the_plan`
  (the dump's `keyfile_links`, redaction, plan refusals and `unlock`, an
  old dump, `--key-file`).
- holt/tests/key_path_steps.rs: the golden plans' own setkey and ZFS
  scripts run by sh with this build's bko-holt as `BKO_HOLT` over real
  trees: plain, relative, absolute and `..` links resolved inside the
  tree; a link into /dev or /run, a loop, a dangling link and a missing
  file refused before setkey or cmp; no bko-holt (127).

## HoltTest1 (2026-12-21)

On chopin, from 840f73a2 (bko-holt freebsd 79e731f2, linux 6c57ca3f),
run gzk1:

| Guest | key file | Result |
|---|---|---|
| freebsd15-geli-ufs | /etc/geli/p4.key (keyed by the key file only) | PASS, judge 0 differences |
| freebsd15-geli-bootpool | /boot/encryption.key, through `/boot -> bootpool/boot` (keyed by both) | PASS, judge 0 differences |
| void-zbm-enc | ZFS keylocation /etc/zfs/zroot.key | PASS, judge 0 differences |

Each boot stage ran `key-path /mnt/bko-target KEY` before `geli setkey`
or the ZFS compare, and the restored systems attached their providers
and unlocked their pool at boot. No farm guest has a linked GELI or ZFS
key file; the link cases are covered by holt/tests/key_path_steps.rs.

**Approved by the user, 2026-12-21.**
