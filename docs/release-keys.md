# BackOtter's release keys: what you do

**Only you do this. Never give a key or its password to Claude, and never use a key on a computer where Claude runs.
That includes your usual Mac and Bigfoot.**

No real key exists yet. Until "Give the public keys" is done, every BackOtter refuses every release, and no release
can be made. The reasons are in docs/design/distribution.md, "Trust" and "Built (DI3)".

## The keys
| Key | Signs | If you lose it |
|---|---|---|
| main (minisign) | each release's list of files, `latest.json` | the spare takes its place |
| spare (minisign) | nothing, until main is lost | you make a new one |
| GPG | the package lists for `apt`, `dnf` and `zypper` (from step DI6) | you make a new one; users must get it too |

Each BackOtter holds the two *public* minisign keys, and takes a release signed with either.

## What you need
- A 64-bit PC (Intel or AMD). A Mac with an Apple chip can't start this stick.
- A USB stick with Debian's live system, the GNOME one, from debian.org. Compare the download's SHA-256 with the one
  on debian.org before you write it to the stick.
- Four more USB sticks, and paper. Format each stick as FAT or exFAT, and give it one of these names as you do: A, A2,
  B, T (on a Mac: Disk Utility, Erase). The commands below use the names. T only carries files between computers.
  Copy this page (docs/release-keys.md) to T.

## Start the live system
Each time below begins with this. The live system forgets everything when you shut it down.

1. Start the PC from the live stick, with the network on.
2. Open a terminal and run: `sudo apt-get update && sudo apt-get -y install minisign gnupg wamerican`
3. Put in T, and open this page from it: then you can copy the commands.
4. Unplug the network cable, or turn Wi-Fi off. It stays off until you shut down.
5. Only now put in a stick with keys. A stick with keys never goes into another computer.

A stick that you open in Files is then the folder `/media/$USER/NAME`, such as `/media/$USER/A`. Eject it in Files
before you pull it out.

## Make the keys (once)
You need three different passwords, one for each key, each of six random words. Open a second terminal for this, and
close it once both papers are written. This prints one; run it three times, and write each on both papers, with the
name of its key:

```sh
grep -E '^[a-z]{4,8}$' /usr/share/dict/words | shuf -n 6 --random-source=/dev/urandom | xargs
```

Then, one line at a time (each `-G`, and the first `gpg`, asks for a new password twice, and the third `gpg` asks
for GPG's):

```sh
umask 077; mkdir ~/keys; cd ~/keys
minisign -v
minisign -G -p backotter-main.pub -s backotter-main.key
minisign -G -p backotter-spare.pub -s backotter-spare.key
gpg --quick-generate-key "BackOtter packages" rsa4096 sign never
gpg --armor --export "BackOtter packages" >backotter-packages.asc
gpg --armor --export-secret-keys "BackOtter packages" >backotter-packages.secret.asc
cp ~/.gnupg/openpgp-revocs.d/*.rev backotter-packages.rev
```

If `minisign -v` says 2 or more, add `-E` after each `-G`. Without it you get the newer kind of key, which Debian's
minisign can't check.

**Try them before you trust them.** Both checks (`-V`) of the first five lines must say "Signature and comment
signature verified". The last line checks with the wrong key: it must fail, and name two key ids.

```sh
echo test >t
minisign -S -s backotter-main.key -x t.main -m t
minisign -V -p backotter-main.pub -x t.main -m t
minisign -S -s backotter-spare.key -x t.spare -m t
minisign -V -p backotter-spare.pub -x t.spare -m t
minisign -V -p backotter-spare.pub -x t.main -m t
```

## Copy them
| | Holds | Where |
|---|---|---|
| A | main, GPG | at hand |
| A2 | a copy of A, because sticks fail | with A or in a third place, never with B |
| B | spare, GPG | another building |
| two papers | all three passwords, on each | two places, neither with a stick, and at least one outside your home |

Never put main and spare on one stick or in one place. Whoever takes both can sign releases that no key of yours can
undo.

```sh
for s in A A2 B; do mkdir /media/$USER/$s/keys /media/$USER/$s/signed; cp *.pub *.asc *.rev /media/$USER/$s/keys/; done
cp backotter-main.key /media/$USER/A/keys/
cp backotter-main.key /media/$USER/A2/keys/
cp backotter-spare.key /media/$USER/B/keys/
cp *.pub backotter-packages.asc /media/$USER/T/
```

With too few USB ports, run the first line for one stick at a time, with only its name after `in`. T then has three
files and this page. Never put one on T whose name ends in `.key`, `.secret.asc` or `.rev`.

Write down the two public minisign keys and the GPG key's fingerprint, or take a photo of the screen, to compare below.
Look first that no password is on it:

```sh
clear; tail -qn 1 *.pub; gpg --show-keys --with-fingerprint backotter-packages.asc
```

**Check the copies.** Shut down, and start the live system again for each of the three sticks. Type the passwords as
they are on a paper, and use each paper at least once. In the first line, change `A` to the stick's name, and for B
also `main` to `spare`:

```sh
K=/media/$USER/A/keys N=main; cd; echo test >t
minisign -S -s $K/backotter-$N.key -x t.minisig -m t
minisign -V -p $K/backotter-$N.pub -x t.minisig -m t
gpg --import $K/backotter-packages.secret.asc
gpg --armor --output t.asc --detach-sign t
gpg --verify t.asc t
```

gpg must say "Good signature"; its warning that the key isn't certified is normal here. Do this again once a year.
Then also copy A's folder `signed` to B, by way of the live system: A and B are never in together.

## Give the public keys
Anyone may see these. On your usual computer, from T:

1. In `backup/release-keys`, add two lines: `main` and `spare`, each with a space and the last line of its `.pub`
   file. Claude may do this. Compare both with your photo or note, letter by letter at the start and the end.
2. On `https://kotter.dev/key/`: the three files.
3. In README.md: the two minisign keys, whole, and the GPG key's fingerprint, both as in your photo or note. The
   `gpg --show-keys` line above must print the same fingerprint for T's file (a Mac needs gpg installed first).
4. Look at the public pages from another network, such as your phone's, and compare again.

## Sign a release
1. `release.sh` (step DI6) stops and names `latest.json`. On your usual computer, copy it to T. Run
   `shasum -a 256 latest.json` (Linux: `sha256sum latest.json`), and note the first and last eight characters.
2. Start the live system. Put in T and A, and run:

   ```sh
   A=/media/$USER/A; mkdir ~/sign; cd ~/sign; cp /media/$USER/T/latest.json .
   sha256sum latest.json
   ls -v $A/signed | tail -n 1
   tail -qn 1 $A/keys/backotter-main.pub $A/keys/backotter-spare.pub
   less latest.json
   ```

3. Don't sign unless all of this holds (`q` leaves `less`):
   - The sum is the one you noted.
   - Its `number` is one higher than the one that `ls` printed (the highest folder in `signed`), or 1 if you never
     signed. Go by your own stick, never by the website.
   - The version and the date are right, and the files are those you expect.
   - The two lines under `keys` are the two that `tail` printed, main first. If not, someone changed the keys in the
     program: stop.
4. Sign, and keep both files. The third line prints the number and the version: they must be the ones you just read.

   ```sh
   N=$(sed -n 's/^ "number": \([0-9]*\),$/\1/p' latest.json)
   V=$(sed -n 's/^ "version": "\(.*\)",$/\1/p' latest.json)
   echo "$N $V"
   [ ! -e $A/signed/$N ] &&
   minisign -S -s $A/keys/backotter-main.key -x latest.json.minisig -m latest.json -t "BackOtter release $N, $V" &&
   minisign -V -p $A/keys/backotter-main.pub -x latest.json.minisig -m latest.json &&
   mkdir $A/signed/$N && cp latest.json latest.json.minisig $A/signed/$N/ &&
   cp latest.json.minisig /media/$USER/T/ && echo DONE
   ```

   Without `DONE`, nothing was signed, or not all was kept: give nothing to anyone. After a mistyped password, run it
   again. If it stops without asking for a password, that number was signed before: stop.
5. Put in A2 and run this, even if the release is never published. Then shut down.

   ```sh
   A=/media/$USER/A2; mkdir $A/signed/$N && cp latest.json latest.json.minisig $A/signed/$N/ && echo DONE
   ```

6. On your usual computer, take only `latest.json.minisig` from T. With minisign there, check it, with main's key
   from the README: `minisign -V -P KEY -x latest.json.minisig -m latest.json`

The main key signs `latest.json` files, and nothing else but the test file above. A changed `latest.json` gets a new
number, and a file that was built again a new version. Signing with GPG adds a step here, described when DI6 is built.

## A key is lost or stolen
A stolen stick is two stolen keys: A or A2 is main and GPG, B is spare and GPG. If you aren't sure that a stick is
only lost, it is stolen.

| What | Do |
|---|---|
| A or A2 lost | Copy the other one. If both are lost: "main lost" |
| main lost | The spare becomes main: every installed BackOtter takes what it signs. The next release brings new keys (below) |
| main stolen | The same, today. Until a computer has the new version, it still takes the thief's releases. Say so on the site and in the README |
| spare lost | Make a new spare for the next version: steps 3 and 4 below |
| spare stolen | The same, today, and say so, as above |
| main and spare lost | Make two new keys. Installed copies can't check a new release any more: people install it by hand, as the first time |
| main and spare stolen | The same, today, and warn everyone: each computer takes the thief's releases until BackOtter is installed on it again by hand |
| a paper lost | Change the passwords today (below), and write two new papers |
| GPG lost | Make a new one. Computers with the package need its public half before their next update (DI6 says how) |
| GPG stolen | The same, and publish the `.rev` file. First take away the `:` before `-----BEGIN` in it |

**New keys after main is gone.** Do this in the live system, in this order:

1. B's `signed` is old. Copy what it lacks from A or A2, if you still have one. If not, take `release.sh`'s signed
   lists, by way of T, and check each with the *old* main key, which is still on B, before you keep it:
   `minisign -V -p /media/$USER/B/keys/backotter-main.pub -x latest.json.minisig -m latest.json`. If main was stolen, a
   thief can have signed it: also read each one, as at a signing.
2. The old spare becomes main. Copy B's `keys` and `signed` to a new stick A. There, delete the old
   `backotter-main.pub`, and rename the two `backotter-spare` files to `backotter-main`. Empty A2, or take a new one,
   and make it a copy of A. Correct the papers: which password is main's now. Do "Check the copies" for A and A2.
3. Only then empty B, or take a new one. Make a new spare, with a new password on both papers, as in "Make the keys":
   the `minisign -G` line for the spare. Put on B: its two files, `backotter-main.pub`, the GPG files and `signed`.
   Copy the new `backotter-spare.pub` to `keys` on A and A2, and to T with `backotter-main.pub`. A and B are never in
   together: copy by way of the live system.
4. Do "Check the copies" for B, and "Give the public keys" again. The next `latest.json` must name these two keys.
5. Sign the old releases again, as follows. Only then make and sign the next release.

**Sign the old releases again** after main has changed; otherwise a new BackOtter calls them forged, and `release.sh`
can't make the next one. These are the last list you signed, published or not, and that of each release still offered.
Sign the *unchanged* `latest.json` in your own folder `signed`, with its number as N. For each one, with A and T in:

```sh
A=/media/$USER/A N=7
cd $A/signed/$N && minisign -S -s $A/keys/backotter-main.key -x latest.json.minisig -m latest.json &&
minisign -V -p $A/keys/backotter-main.pub -x latest.json.minisig -m latest.json &&
mkdir -p /media/$USER/T/$N && cp latest.json.minisig /media/$USER/T/$N/ && echo DONE
```

Then copy `signed` to A2, and give `release.sh` the new `.minisig` files for `release/VERSION/`. Only here is a number
signed twice, and only for the very same bytes.

**Change the passwords** on one stick, and check it, before you touch the next: a mistake then costs one copy. For A,
with K as in "Check the copies" (the last line asks for the new password; where another asks, it is for the old one
first):

```sh
minisign -C -s $K/backotter-main.key
gpg --import $K/backotter-packages.secret.asc
gpg --change-passphrase "BackOtter packages"
gpg --armor --export-secret-keys "BackOtter packages" >~/new.asc && cp ~/new.asc $K/backotter-packages.secret.asc
```

If gpg says "nothing exported", the stick still has the old file: run the last line again. Then do "Check the copies"
for A, with the new passwords. Only when all of it is good, copy A's `keys` over A2's. Then, by way of the live system,
copy the new `backotter-packages.secret.asc` to B, and run `minisign -C -s` for `backotter-spare.key` there. Check
those two sticks as well.

**After a theft,** good releases may look old, because the thief used a very high number. Once the new version is
installed by hand, this helps: `sudo rm /var/lib/backotter/release-seen`
