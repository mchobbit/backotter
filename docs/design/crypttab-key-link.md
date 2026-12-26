# A LUKS key file behind a symbolic link (fix/crypttab-key-link, 2026-12-20)

## The problem

load makes a LUKS container whose crypttab names a key file with a
temporary random key, since the key file comes back only with the
restore. The boot stage then adds the restored key file's keyslot
(`cryptsetup luksAddKey ... T/KEY`) and removes the temporary key
(`Builder::restored_key_files`, holt/src/load/commands.rs). Those key steps
run in the rescue system, before /dev, /proc, /sys and /run are bound into
the restored tree T. cryptsetup therefore follows a link on KEY's path in
the rescue system's namespace:

- an absolute link (`/etc/keys/root.key -> /root/k`) reads the rescue
  system's `/root/k`, not T's;
- a relative link whose `..` climbs past T's root reaches T's parent,
  whereas on the restored system `..` stops at /.

If the rescue system has no such file, luksAddKey fails. If it has one,
the keyslot holds the wrong key, and the step after it removes the
temporary key. The restored system then can't open the container
unattended. In the plain temporary-key case nothing opens it at all.

The source's boot reads the key file as a chroot at its root would:
systemd-cryptsetup in the real root, and the initramfs builders
(initramfs-tools, dracut, mkinitcpio, ugrd) in `chroot T`. Only the keyslot
step differed. The old guard (`[ -f ] && [ ! -L ] && readlink -f`) covered
only key files the dump had recorded (`content.key_files`). Crypttab's key
file and the encrypt hook's had no check. Its `warning:` reached only
load.log, because the step wasn't `warns`.

No supported OS or installer in the repository makes such a link: every
documented key file is a regular file (Calamares' /crypto_keyfile.bin,
/etc/cryptsetup-keys.d/NAME.key). The case is a hand-made crypttab.

## The fix

- **Boot stage** (`restored_key_files`, all three branches):
  - Each key step starts with `bko-holt key-path T KEY`
    (holt/src/keylink.rs). It resolves KEY inside T as the dump resolves
    it in the source's tree (`keylink::walk`, one walk for both):
    absolute links from T, relative ones from their directory, `..`
    clamped at T, at most 40 links. A trailing `/` (on KEY or on a
    link's target) names a directory, as the kernel's open() takes it:
    a regular file written `/etc/k/` is missing (3), as cryptsetup found
    it before.
  - cryptsetup gets the path it prints (`"$k"`).
  - It refuses a loop, a missing or dangling path, a directory, FIFO or
    device, and a path leading under /dev, /proc, /sys or /run, or
    through them on the way (`/etc/keys/k -> /run/x -> /root/k`), as the
    dump does: a T that has `/run/x` (a backup that kept /run, or /run
    still bound into T) must not get a keyslot the restored boot's empty
    /run can't feed. Exit 3 with no link on KEY's path in T, 4
    (`REFUSED_LINK`) with one.
  - The step names bko-holt as `"${BKO_HOLT:-bko-holt}"`. exec gives every
    key step `BKO_HOLT=current_exe`, so the plan text (and `plan_sha256`,
    the goldens) names no machine's path. HoltTest1's /mnt/share/bko-holt
    isn't on PATH. Typed by hand, the bko-holt on PATH runs.
- **Crypttab's key file and a hook file the dump didn't record**, with or
  without `--key-file` (`keylink::or_fail`):
  - A refusal fails the step before any keyslot is added or removed, as a
    missing key file always failed it (cryptsetup's `--test-passphrase`
    on it).
  - The temporary key's removal never runs, nor the wipe of RUN_DIR/keys,
    so the temporary key (if the container was made with one) still opens
    it and the boot stage can run again.
  - The failure text says what still opens the container (`keylink::Kept`):
    the temporary key; for GRUB's cryptodisk and the hook's file the
    temporary key while the run has it, else the passphrase asked for
    beside it (a retry after a reboot); with `--key-file`, its key if the
    format stage had it, else the temporary key and that passphrase.
  - And what to do next. No link on the path (3: the file is missing, or
    a directory): put it back in the restored tree as the source had it
    and run the boot stage again. Nothing else works: a `--key-file`
    boot stage fails on it the same way. A link (4): start again from the
    format stage with `--key-file NAME=FILE`, and the same at the boot
    stage, whose step then goes on without a keyslot of KEY (below); or,
    if the backup lacks the file the link leads to, put that back and run
    the boot stage again. With crypttab's `key-slot=N` (any of the three
    kinds, `Kept`'s pin) the format stage again would leave keyslot N free
    for KEY, and `--key-file`'s key in another, which the restored boot
    doesn't try: the text says instead to put the file the link leads to
    back, or a key in keyslot N by hand (`cryptsetup luksAddKey
    --key-slot=N`, with the temporary key, the format stage's
    `--key-file`, or the passphrase asked for beside the temporary key)
    and run the boot stage again with `--key-file NAME=FILE`. The
    format stage put the temporary key in the first keyslot that isn't
    N, M; that boot stage removes it once FILE's key opens keyslot N,
    while the run still has the key (below: "The temporary key after a
    format stage without `--key-file`"), so the text says so, and that
    after a reboot it stays in M: remove it by number then (`cryptsetup
    luksKillSlot --key-file=FILE DEVICE M`: luksKillSlot checks that
    FILE opens another keyslot, N, so M is never the last).
    It says so only if the format stage had no `--key-file`, whichever
    kind the boot stage's step is: the stages run apart, so a boot stage
    without `--key-file` may follow a format stage with one, whose key
    M then holds (BackShot1's typed passphrase, say), and a format
    stage's own `--key-file` in M stays, as after any boot stage. A
    plan-level test ties M to the format stage's `luksFormat
    --key-slot=`.
    Without `key-slot=` no text needs it: the format stage again makes
    a new container, and a boot stage with the file back removes the
    temporary key itself. It never says to make KEY a regular file: the
    source had a link there, and restore output keeps it.
  - With `--key-file`, a refusal with a link (4) is what the plan does for
    a link the dump found: no keyslot of KEY, a `warning:` (the step
    `warns`), and the link left as restored. But only once `--key-file`'s
    key is shown to open the container (`luks_key_test`): the format
    stage may have made it with the temporary key (no `--key-file`
    there), and then the wipe after the key steps would leave no keyslot
    anyone has. Otherwise the step fails, nothing changed, its text
    naming the format stage's `--key-file`. With crypttab's `key-slot=N`
    the key must open keyslot N, the only one the restored boot tries
    (`luks_key_test_slot`, asked only once `luks_key_test` shows the key
    opens some keyslot: keyslot N alone exits 1 both when N is empty and
    when `--key-file` can't be read, and the latter keeps cryptsetup's
    own exit, as without `key-slot=`): a format stage that saw no link left N free
    for the key file and put `--key-file`'s key in another, so the step
    fails, nothing changed, its text saying to put the file the link
    leads to back, or a key in keyslot N by hand (starting again from
    the format stage leaves N free again). `key-path` gives its reason on
    standard output there (`--why-on-stdout`), and the script prints it
    as a `warning:` only when the step goes on, so a refusal that fails
    the step is never labelled one. Without a link (3) it fails,
    as a missing key file always failed it (cryptsetup's
    `--test-passphrase` on it), so plain key files behave as before.
  - A `key-path` call that fails other than by refusing (exit 127: no
    bko-holt on PATH and `BKO_HOLT` unset, the plan run by hand) says that,
    with its exit status, not that the key file is unreadable.
- **The temporary key gone** (`temp_key_removal`, both boot steps that
  remove it: its own step after the key file's, and the end of the GRUB
  cryptodisk / encrypt hook step): a reboot that cleared RUN_DIR before
  the boot stage ran again leaves no temporary key file, so its keyslot
  can't be tested or removed. The removal skipped it without a word; it
  now prints one `warning:` line (the step `warns`, so the terminal has
  it) naming the device: a keyslot of a random key nobody has may be
  left; `cryptsetup luksDump DEVICE` lists the keyslots, `cryptsetup open
  --test-passphrase --key-slot=N DEVICE` shows whether the passphrase
  opens keyslot N, and the same with `--key-file=T/K` and crypttab's
  `--keyfile-offset=`/`--keyfile-size=` whether the restored key file K
  does. K's keyslot stays (the restored boot unlocks with it: crypttab,
  GRUB's cryptodisk, the encrypt hook; tested with the passphrase alone it
  would look like the leftover one), and so does every keyslot luksDump's
  Tokens section names (systemd-tpm2, systemd-fido2, clevis, enrolled
  after the restore), which neither test opens. `cryptsetup luksKillSlot
  DEVICE N`, given a key that opens another keyslot (the passphrase it
  asks for, or `--key-file=FILE`), removes one none of these opens; never
  the last keyslot a key the user has opens. "If one is left": an earlier run may have removed it before
  the reboot. The exit status (0) and the cryptsetup commands run are as
  before. With the plain temporary key, the step before fails on a
  missing temporary key unless the key file opens the device already, so
  the warning comes only then.
- **The temporary key after a format stage without `--key-file`**
  (2026-12-21, the user: "Fix it"): a boot stage with `--key-file
  NAME=FILE` (`restored_key_files`' `--key-file` branch, `Kept::Given`)
  never removed the temporary key RUN_DIR/keys/NAME a format stage
  without `--key-file` had made the container with, even when every step
  succeeded: the restored container had one keyslot more than the
  source's, of a random key nobody has. Now that step removes it
  (`commands::given_temp_key_removal`), in the same step (it ends the
  step's script; no step of its own):
  - only once the step has shown that a key the user keeps opens the
    container: the restored key file, its keyslot just added or found
    there (in keyslot N with crypttab's `key-slot=N`); or, the key file
    refused with a link on its path, `--key-file`'s key (in keyslot N
    with a pin), the warning path above. The luksAddKey ends the step
    on failure (`|| exit`, its status), and that key is tested again
    right before luksRemoveKey: not opening the container then, no
    keyslot is removed and the step fails (exit 1), saying so. (Review,
    2026-12-21: without both, a luksAddKey that failed, as it does when
    `--key-file`'s key opens no keyslot or crypttab's keyslot N is taken,
    went on to remove the temporary key, the container's only keyslot in
    the plain mixed case: a lockout. A sh test with a failing luksAddKey
    pins it.) `--key-file`'s key not opening the container then (the
    plain mixed case) is said in words, not by cryptsetup's "No key
    available" alone (`commands::given_add_failed`, review 2026-12-23):
    no keyslot added or removed, the temporary key's keyslot kept while
    the run has it, and to give a key that opens it or run the boot stage
    again without `--key-file`, before a reboot; the step still ends with
    luksAddKey's status;
  - only while TMP is there (`[ -e TMP ]`), differs from FILE (`cmp -s`:
    the temporary key given back as `--key-file` keeps its keyslot,
    which is FILE's too) and still opens the container (`cryptsetup open
    --test-passphrase --key-file=TMP`, exit 0; 2 is a run again after the
    removal: nothing; anything else fails the step with cryptsetup's
    status, as `temp_key_removal`). Then `cryptsetup luksRemoveKey DEVICE
    TMP`, which removes only the keyslot TMP opens; a random key shares
    none with FILE or the key file;
  - and afterwards the key shown must still open the container (keyslot N
    with a pin; a recorded key file, whose keyslot is the dump's, any),
    and, after the key file's keyslot, so must FILE if it did just before
    the removal (tested then): else the step fails (exit 1), saying
    which key no longer opens it and how to see the keyslots
    (`cryptsetup luksDump`, `open --test-passphrase --key-slot=N`).
  - With TMP gone the removal is silent and runs no cryptsetup command,
    unlike `temp_key_removal`'s warning: a format stage with `--key-file`
    (HoltTest1, BackShot1) makes no temporary key, and a reboot that
    cleared RUN_DIR cleared every mark of the format stage with it, so
    nothing knowable at the boot stage says one was made. After a reboot
    the leftover keyslot stays, as before; the key-slot refusal text
    still gives the luksKillSlot for that case, and the step's plan text
    (`why`) says to check `cryptsetup luksDump` after a reboot since the
    format stage. (A marker of the temporary key outside RUN_DIR would
    have to live on the target, which restore output must not gain, or
    in the rescue system, which a reboot clears too.)
  - A recorded key file refused (`or_warn`'s warning path, now
    `keylink::or_warn_else`: no keyslot of it): the temporary key goes
    once `--key-file`'s key opens the container (any keyslot: a recorded
    key's is the dump's, not crypttab's N), as with crypttab's key file
    refused for a link, and `--key-file`'s key must still open it after.
    `--key-file`'s key not opening it: a `warning:` that the temporary
    key's keyslot stays, how to remove it, and the step goes on, as
    before. With no temporary key, no cryptsetup command runs.
  - Crypttab's key-slot=N: the format stage without `--key-file` put the
    temporary key in `other_keyslots(N).next()` (M) and left N free; the
    key file's keyslot goes in N, the removal empties M, and the refusal
    texts (`refused_text`, a link with a pin) now say that boot stage
    removes the temporary key from M while the run still has it, else
    (a reboot since) it stays in M: remove it then (`luksKillSlot`).
- **A recorded key file crypttab doesn't name** (its `--expect KEY` stands
  in for the old guard): a refusal prints a `warning:` and adds no keyslot
  (`keylink::or_warn`); the new passphrase's keyslot stays. The step
  `warns`, so the terminal sees it; the old warning reached only load.log.
  The same with `--key-file`, as before this branch: no lockout is
  possible there. A format stage without `--key-file` asked for a new
  passphrase beside the temporary key (luks's `ask`; under `--json` that
  is a `key_needed` problem, so no plan), and one with it made the
  container with `--key-file`'s key, neither of which the key steps
  touch.
- **Dump**: for a crypttab key file that passes `restorable_key_file` and
  has a link on its path, the entry records:
  - `key_file_resolved`: where the link leads, read through `Sys`'s
    readlink, its /etc overlay included, live or `--sysroot`;
  - `key_file_regular`: whether that is a regular file.

  Both are absent with no link, so existing dumps and corpora are
  unchanged. `key_file_resolved` is redacted like `key_file`.
- **Plan**:
  - A recorded link leading under /dev, /proc, /sys or /run, a dangling
    one, a loop, or one to anything other than a regular file is
    `key_file_unrestorable` (`needs_key_file_link`). Its `unlock` is
    `key_file_elsewhere`, and no temporary key is made.
  - With `--key-file` it is a note instead, and the boot stage has no step
    for that key file (`--key-file`'s keyslot opens it). Nor does crypttab's
    `key-slot=N` keep keyslot N free for it: `--key-file`'s key goes there.
  - A link that passes through /dev, /proc, /sys or /run on its way
    (`/etc/keys/k -> /run/x`, where `/run/x -> /root/k` on the dump's
    system) is refused too: the dump stops at the first path below one of
    them and records it (`key_file_resolved: /run/x`, `key_file_regular:
    false`), never reading the dump system's /run, which the restored
    boot's won't have. The rest of the path after it is recorded as
    written, `..` included (`/run/a/../../etc/k`, not `/run/a/etc/k`,
    which no link names), as is the rest after a part that isn't there.
  - The dump reads the path one part at a time through `Sys::readlink`,
    so on a dump whose /etc is read through an overlay (ABRoot), a
    directory link in the upper layer is the last part of one question and
    is seen and followed from its place in /etc, not passed through unseen
    (a test: `dump_records_links_through_the_etc_overlay`).
  - The boot stage resolves the key file every time, whatever the dump
    recorded, because the backup is taken apart from the dump.
  - The problem's and the note's text say only that the restore can't add
    a keyslot of the file, not that the restored boot couldn't read it: a
    link into /dev (a raw key device) the restored boot may read as the
    source's did. It is refused as a key path under /dev is
    (`needs_key_file`).

## Restore output

For a key file with no link (every guest so far), `key-path` prints `T/KEY`
itself. The commands cryptsetup runs, the keyslots and their costs are
unchanged. Only the plan's text gained the call.

Of the corpus' golden plans, four changed, each in exactly its key step's
line (plan.txt, and plan.json's argv and text): chimera-uefi,
debian13-hostile, gentoo-systemd and pearos2611. Their `arch` field stays
x86_64 (bless ran on an arm64 host, and its `arch` was put back by hand).
The review rounds after it (`or_fail`'s text per case, `keylink::Kept`,
its separate message for a `key-path` that could not run, then exit 3 and
4 told apart) changed the same four lines again, and nothing else: the
first time by a script that rebuilt each step's refusal text, checked
against `golden_plans`; the second by bless, with `arch` put back. In
each, the cryptsetup commands after the `key-path` call are unchanged. No
corpus plan has a `--key-file` key step.
The scenarios' expected key-step text was updated the same way
(luks_keys, linuxlite, sparky, peppermint, dmcrypt, debian14, the keyslot
cost test).
The temporary key's removal (2026-12-21: its warning when the key is
gone) changed the same four plans again, in the removal's line alone
(plan.txt, and plan.json's argv and text; `arch` put back to x86_64
after bless on arm64): `[ ! -e TMP ] || { ... }` became `if [ -e TMP ];
then { ... }; else echo WARNING >&2; fi`, the commands inside unchanged.
Scenarios updated: luks_keys, linuxlite.

The `--key-file` key step's removal of the format stage's temporary key
(2026-12-21) changes restore output only for the mixed case, a format
stage without `--key-file` and a boot stage with it: one keyslot fewer
(the temporary key's), as the source had. A run with `--key-file` at both
stages (HoltTest1 always) or at neither runs the same cryptsetup commands
as before: the removal there is `[ -e TMP ]` failing, no cryptsetup run.
The plan text of every `--key-file` key step changed (the step's `why`
gained "; a temporary key a format stage without --key-file left is then
removed while this run has it (after a reboot ...)", its script
`|| exit` after the luksAddKey and the guarded removal at its end, in
the link warning path and in a recorded key file's warning path). No corpus golden plan has a `--key-file` key step, so none
changed. Scenarios updated: luks_keys, linuxlite, sparky (their `--key-file`
plans' expected step text, and "no luksRemoveKey" became "only a
temporary key's", `removes_only_temp`). The mixed case's
fsmeta/judge comparison is under "The mixed case on the farm
(2026-12-26)", below; the user's approval of it is still owed.

## Comparison and rehearsal (2026-12-21)

HoltTest1 on chopin, OLD = main a108bd06 (bko-holt 92dd76e9), NEW =
63ee95e1 (bko-holt 41350b89), run dirs /bkoscratch/holttest1d/ckl1-old,
ckl1-new and ckl-*-{old,new}. ht1.sh gives load `--key-file` for every
LUKS container, so the boot stage takes the `--key-file` branch.

| Guest | key file | OLD | NEW |
|---|---|---|---|
| pearos2611 | encrypt hook's | PASS | PASS |
| linuxlite82 | recorded | PASS | PASS |
| sparky | crypttab, `keyscript=/bin/cat` | PASS | PASS |
| ubuntu26-luks | none (control) | PASS | PASS |
| debian13-hostile | crypttab /crypto_keyfile.bin, LUKS1 | PASS | PASS |
| debian14 | /etc/cryptsetup-keys.d, ZFS | FAIL (1) | FAIL (1) |
| debian13-stack | none (control) | PASS | PASS |

(endeavouros, listed here before, has no LUKS and was dropped.)
Judge: 0 differences, except debian14's 4, identical in OLD and NEW
(ZFS vdev `devid`/`phys_path` absent after the restore; a regression on
main, not from this fix). Restored key files and fsmeta comparisons are
the same in OLD and NEW. Report differences are noise only: backup sizes,
loop-device order (ubuntu26-luks, 4 more ignored fields), md resync state
(debian13-stack). NEW's boot stage runs `key-path` before `luksAddKey`.

Rehearsal: debian13-hostile with HT_SOURCE_PREP moving
/crypto_keyfile.bin to /root/keys/root.key behind /etc/keys/root.key
(prep scripts keylink-*.sh, crypttab and the initramfs hook changed to
match):

| Variant | link | OLD | NEW |
|---|---|---|---|
| a | absolute `/etc/keys/root.key -> /root/keys/root.key` | FAIL at boot | PASS |
| b | relative with extra `..` (climbs past /) | FAIL at boot | PASS |
| c | directory link `/etc/keys -> /var/keys` | FAIL at boot | PASS |
| e | directory link plus relative link onto /srv/a | FAIL at boot | PASS |
| b0 | plain relative `../../root/keys/root.key` | (not run) | PASS |
| d1 | into /run/keys (source phase only) | | plan: refused |
| d2 | chain through /run/bko-x (source phase only) | | plan: refused |

NEW: KEYFILES passes (the restored key file and the passphrase each open
vda2_crypt; the initramfs asks nothing), judge 0 differences. OLD: the
boot stage's `--key-file` branch passed `T/etc/keys/root.key` to
cryptsetup, which followed the link in the rescue system and failed: a
loud stop, not a lockout. d1/d2: the dump records `key_file_resolved`
(/run/keys/root.key, /run/bko-x) and `key_file_regular: false`; a plan
with NEW notes that no keyslot of it is added and vda2_crypt opens with
`--key-file`'s key.

**Approved by the user, 2026-12-21**: this comparison and the
`--key-file` exit-4 behaviour (warn and go on when `--key-file`'s key
opens the container).

Recheck from 5db5767a (bko-holt 418d3ae7, after the temporary-key
removal and its two reviews), runs ckl2 and ckl2-a on chopin:
debian13-hostile, linuxlite82, sparky and pearos2611 PASS, debian14
FAIL (1) with the same 4 ZFS differences (fixed on fix/zfs-vdev-devid),
rehearsal variant a PASS. Against ckl1-new: the same judge differences
and the same restored key files on every guest, and no `luksRemoveKey`
ran (HoltTest1 gives `--key-file` at every stage, so there is no
temporary key to remove).

## The mixed case on the farm (2026-12-26)

HoltTest1 on chopin, run ckmix1, bko-holt 73503982 (holt-bin's, main
0ebb18c9), the driver from be2ca260 (fix/ht1-mixed-case), records in
/bkoscratch/holttest1d/ckmix1. No `--key-file` at partition, assemble,
format, mount or restore, one at boot (`HT_KEY_FILE_FROM=boot`). Both
guests' /boot is read by GRUB through the container, so assemble asks for
a new passphrase beside its temporary key: the driver answers that prompt
(`HT_ANSWER_PROMPT=1`). `probe/luks-keyslots.sh` tried each key on each
active keyslot, in the source and in the restored system after it booted.

| Guest | RESULT | judge | fsmeta |
|---|---|---|---|
| debian13-hostile | PASS | 0 differences, of 916 fields | 0 differences |
| linuxlite82 | PASS | 0 differences, of 704 fields | 0 differences |

(fsmeta sets apart the boot stage's own changes, 342 and 375; judge
ignored 14 and 10 fields by its usual rules.)

| Container (LUKS1) | source | after assemble | restored |
|---|---|---|---|
| debian13-hostile vda2 | 0, 1 | 0, 7 | 0, 1 |
| linuxlite82 nvme0n1p2 | 0, 1 | 0, 7 | 0, 1 |
| linuxlite82 nvme0n1p3 | 0, 1 | 0, 7 | 0, 1 |

On both sides keyslot 0 is the passphrase's and keyslot 1
/crypto_keyfile.bin's, each at the source's iterations. Keyslot 7 was the
temporary key's: the boot stage removed it and no other, and no keyslot a
user's key opens is missing (`cmp-keyslots.py`: "the same keyslots, costs
and keys" for both guests).

LUKS2 is in the next section. Not covered: a container for which
assemble has no prompt. There the temporary key is the only one, so a
boot stage's `--key-file` whose key isn't in the container stops with an
error (cmpt20-kl-base, chimera-uefi, 2026-12-23). With a passphrase added
as a stand-in for the prompt, chimera-uefi (LUKS2, cmpt20-klr-fix) kept
one keyslot, as the source, but numbered 1 where the source has 0.

### LUKS2 (2026-12-26)

At the user's request, the same check on debian13-hostile-l2
(`make-debian-hostile.sh --luks2`: debian13-hostile with vda2 as LUKS2, a
prompt in assemble too). Its source has three keyslots, and an ordinary
restore of it already differs from the source, so an ordinary run is the
control. Same host, bko-holt (73503982) and driver as ckmix1; records in
/bkoscratch/holttest1d/ckl2mix2 (mixed) and ckl2ctl2 (control:
`--key-file` at every stage).

| Keyslot | source | control, restored | mixed, after assemble | mixed, restored |
|---|---|---|---|---|
| 0 | passphrase, argon2id | passphrase, pbkdf2 400000 | passphrase, pbkdf2 400000 | passphrase, pbkdf2 400000 |
| 1 | /crypto_keyfile.bin, pbkdf2 100000 | the same | | the same |
| 2 | passphrase, pbkdf2 400000 | absent | | absent |
| 31 | | | temporary key | absent |

- The mixed case restores what the control does: the same keyslots, costs
  and keys. The boot stage removed the temporary key's keyslot 31 and no
  other. `cmp-keyslots.py`: "every user key that opened a container opens
  it still", for both runs (exit 1, for the differences below).
- Both runs: 0 fsmeta differences, the restored disk boots by itself, and
  the passphrase and the key file each open the container.
- Both runs end RESULT: FAIL (1), only because the dumps differ, by 18
  fields of 956 each. 17 are the same in both: the passphrase's two
  keyslots come back as one, at the cost of the one GRUB can open. The
  18th is the LUKS2 header's `sequence_id`, a count of header updates: 5
  in the source, 4 in the control, 6 in the mixed case.

So the mixed case adds no difference but that count. The two keyslots
made one are an ordinary restore's behaviour, not this fix's. (ckl2mix1
and ckl2ctl1 test nothing: started together, they met on one mount point
and stopped before the backup.)

**Not yet approved by the user** (the mixed case, LUKS1 and LUKS2).

## Follow-ups (not fixed here)

- **ZFS** `keylocation=file://` and **FreeBSD GELI** `geli setkey -K`:
  done on fix/geli-zfs-key-link, docs/design/geli-zfs-key-link.md (both
  resolve the key file with `key-path`; GELI's dump records the link and
  its plan refuses a bad one). Still open there: `key_file_in_tree`
  decides by the link path's mount, not its target's.
- **mkinitcpio's encrypt hook key file** (`FILES=`, pearOS'
  /crypto_keyfile.bin) **and recorded key files** (`content.key_files`,
  holt/src/lukskeys.rs) get no dump-side link record: `keylink::of` runs
  only for `storage.crypttab` entries. A bad link in the hook's file is
  found only at boot, after the container was made with a temporary key,
  and recovery means starting again from the format stage with
  `--key-file`. A recorded key file's link is refused at boot by
  `--expect` and only warns (another keyslot opens it). Recording the
  hook file's link would let the plan refuse it first.
- **OpenRC dmcrypt and ugrd** entries reach `restored_key_files` as crypttab
  lines and are resolved at boot like crypttab's own. Their dump records
  (`key_present`, follow links) don't record the link, so a bad one is
  found only at boot. dmcrypt's `in_backup` checks the link path's mount,
  not its target's.
- **crypto-4** (`/etc/cryptsetup-keys.d/NAME.key` found by name with
  crypttab's `none`): when it is fixed, that file can be a link too, and
  should go through the same `key-path`.
- **Audit HD1-03** (`..` in a key path): the in-T resolver is the physical
  answer that item asks about. Check it against this fix before closing it.
