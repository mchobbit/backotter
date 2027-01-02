# Locked LUKS containers: unlock, take an image, or leave out

Status: proposed 2027-01-02. Design only: nothing is built, and nothing was run. Read in the code of
`main` at c477e4793 and of `fix/closed-container-load-2` at d03470dbb. The code starts after that
branch is merged. **[K]** marks general knowledge of Linux that must be tested first.

## 1. The rule

> When a backup finds a locked LUKS container, it asks: **unlock** it, take an **image** of it, or
> **leave it out**. A container that is open is backed up as files, as today.

An image is a copy of the whole device that the container is on (a partition, a whole disk, an LVM
volume or an md array), byte for byte. So its header, passphrases and contents come back as they were.

None of the 120 recorded layouts of test machines has one, so we don't know how common it is.

## 2. Where the question goes

| | Today | New |
|---|---|---|
| **Stick backup** (`bko-stick-backup`) | asks for the passphrase. After three wrong ones it stops, and nothing is backed up. It also stops at a container that only a TPM, FIDO2 or clevis key opens | asks the question for each locked container. Without a terminal: `--image-container UUID` or `--leave-out UUID`; with neither, it stops as today |
| **`bko-backup setup`** | offers only to leave it out, else refuses | asks the question, and keeps the answer in `config.json` by the container's UUID |
| **Scheduled run** | refuses (exit 3) if setup didn't leave it out | follows the answer. With none yet: leaves it out and warns |
| **`bko-rescue`** | only restores, so it has no such question | says on Review what comes back locked, and what is missing |

The question, with the size in it:

    /dev/sdb1 is a locked LUKS container (466 GiB).
      1  Unlock it, and back up its files            (suggested)
      2  Copy it whole, still locked: up to 466 GiB of room, and all of it is read at every backup
      3  Leave it out: a restore won't bring it back

- **Three wrong passphrases** lead back to the question.
- **Answer 1 in setup:** the user opens and mounts it, and setup looks again. BackOtter stores no
  passphrase. If it is locked at a later run, that is "no answer yet".
- **A key only the machine has** (TPM and so on): only answers 2 and 3 are offered.
- **The system needs it** (`/`, `/usr`, `/var`, `/boot` and the like): neither 2 nor 3 is offered, as the
  backup must read it. The stick learns this only once it has found the system. It then asks again, and says why.
  A separate `/home` can be an image.
- **Left out on purpose:** bko-backup warns at every run, and the run counts as good, as today. The
  stick ends PARTIAL, as for a raw volume.

## 3. In the backup

- **Path:** `/.bko-holt/raw/@luks/<UUID>.img`, and its SHA-256 beside it in `<UUID>.img.sha256`. No
  volume group can be named `@luks`, so it can't meet a raw volume's image.
- **The layout** gets a new list, `storage.luks_images`: UUID, device, image path, size in bytes.
  One list serves all four kinds of device. (As a `raw_partition`, an older load would refuse the whole
  restore and say "dump again".)
- **What is an image already stays one:** LUKS on an inactive LVM volume or a thin snapshot is a raw
  volume today. It gets no question.
- **The stick** uses what it has for raw volumes (`raw_stream`): one read straight into the
  repository, then a merge into one snapshot.
- **bko-backup** has no such step. *Proposed:* let rustic-bko's `--add-file PATH=FILE`, which the run
  uses already, take a block device too. The image is then in the same snapshot, with no merge. It is a
  small change in the fork rustic_core; stock restic still reads the backup. The SHA-256 has to be in
  the snapshot too, so rustic-bko must write it as it reads.
- **An image that can't be read whole** is left out. The rest is backed up, and the run ends PARTIAL.

**Room and time.** Encrypted data hardly compresses, so the first image takes up to the full size,
also where the container is nearly empty. The room check counts it in full. A later backup stores
only the parts that changed, but must read everything again: 500 GB at 150 MB/s is about 55 minutes.

**If someone unlocks it while it is read.** The copy would mix old and new data. So BackOtter holds the
device (`O_EXCL`) from before the first byte to after the last, and unlocking it fails with "in use" until
then [K]. If it is open already, the run backs up its files where they are mounted; else it leaves it
out and warns. On the stick nothing else runs.

## 4. Restoring

- The device is made as today, but nothing is made on it and no passphrase is asked for. In the
  `restore` stage `bko-holt raw-write` writes the image, and checks its size and SHA-256. The system's
  crypttab still fits, as the UUID is the same. A restore cut short here starts from scratch, as for all else.
- **Size:** a partition, volume or array comes back at exactly its old size. A whole disk may be bigger.
  If the target is smaller, load refuses before it erases anything, and says how much it needs.
  `--fit` never resizes such a device. A target with larger sectors than the container allows is refused [K].
- **"Only copy":** the refusal goes away only if load finds the image in the snapshot, at its full size.
  The list alone is no proof. Without a repository to look in, it refuses as today.
- **Without the image:** `--accept-empty DEVICE` restores everything else and leaves that device empty.
- **Left out:** the end of the restore names the container, its size and where it was. Its lines in
  fstab and crypttab get `nofail`, as `--leave-out-vg` does, so that the system starts without it.
- **An older load** doesn't know the new list. It treats the container as locked and not in the backup:
  it refuses to erase the original, and on other disks it notes that the container doesn't come back.
  It doesn't unpack the image as a file, as it leaves `raw/` out (since 2026-12-14). The image can
  still be written by hand, with `rustic-bko dump` and `bko-holt raw-write`.

## 5. Not in the first version

- Other locked things: GELI, ZFS datasets, BitLocker, VeraCrypt, plain dm-crypt, a LUKS header kept on
  another device, and a drive that locks itself (OPAL), which can't be read.
- A volume group, btrfs or pool that is partly in a locked container: refused, as today.
- Two containers with the same UUID (a copy): refused, as today.
- Systems whose backup is their own tree (KDE Linux, SteamOS and so on), and the BSD, illumos and Haiku
  sticks.
- Skipping the read when nothing changed; making a container bigger or smaller at the restore.

## 6. Stages

Restore comes first, so that no backup holds what no load can restore. Lines are rough guesses.

| | What | Lines: code + tests | Done when |
|---|---|---|---|
| 1 | load, and the dump's option | 500 + 600 | a hand-made backup restores on all four kinds of device; SHA-256 equal; it opens with its old passphrase; the system starts |
| 2 | the stick's question | 250 + 300 | QEMU: each answer, three wrong passphrases, a full stick, a read error |
| 3 | rustic_core, and bko-backup's setup and runs | 450 + 550 | a run with each answer and with none; unlocking is tried during the read; a second run stores only what changed |

Stage 1 also tests the refusals: a smaller target, no image, no repository, an older load.

## 7. Choices for the user

**A condition, not a choice:** images and the added `nofail` change what a restore writes. You see the
comparison and approve it before stage 1 is merged.

1. **May bko-backup block unlocking while it reads the image?** *Recommended: yes.* That can be an hour
   or more at each run. The other way is to allow it and throw the image away when it happens.
2. **Does a scheduled run end PARTIAL when it leaves out a container without an answer?** *Recommended:
   yes.* It may be a container that was open until yesterday, so its files are missing from tonight's
   backup. PARTIAL (exit 5) makes that visible, and an earlier complete backup is kept beside it. It ends
   when you run setup and answer.
3. **Containers that only a TPM, FIDO2 or clevis key opens: offer image or leave out?** *Recommended:
   yes, where the system doesn't need them.* This changes your decision of 2026-12-08, which stops the
   backup (`token-only-volume-stops`). For the system's own container the stop stays.
4. **Change rustic_core for bko-backup's images?** *Recommended: yes.* The other way is separate
   snapshots and a merge, as on the stick: more code, and a power cut can leave half-made snapshots behind.
5. **The order:** load and the stick first, then bko-backup? *Recommended: yes.* The stick has most of
   the parts. Until stage 3, bko-backup refuses or leaves out, as today.
