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
| GPG | the `.rpm` packages, and the package lists for `apt`, `dnf` and `zypper` | you make a new one; users must get it too |

Each BackOtter holds the two *public* minisign keys, and takes a release signed with either. The second signing of a
release uses both keys, main and GPG.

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
2. `stick/backotter-packages.asc`: T's file of that name, unchanged. Claude may do this. Each package carries it. The
   `gpg --show-keys` line above must print the fingerprint of your photo or note for it.
3. On `https://kotter.dev/key/`: the three files. `release.sh` puts them in the site's folder `key/`.
4. In README.md: the two minisign keys, whole, and the GPG key's fingerprint, both as in your photo or note. The
   `gpg --show-keys` line above must print the same fingerprint for T's file (a Mac needs gpg installed first).
5. Look at the public pages from another network, such as your phone's, and compare again.

## Sign a release
You sign twice, in one session. The offline PC stays on, and only T goes back and forth. It takes about half an hour.

**First signing: the .rpm packages**

1. `release.sh prepare V` stops and prints a command. Run it on your usual computer: it empties T's folders and copies
   the folder `pass1` to T. Then run `shasum -a 256 /Volumes/T/pass1/SHA256SUMS` (Linux: `sha256sum`), and note the
   first and last eight characters. Eject T.
2. Start the live system. Put in T and A, and run:

   ```sh
   A=/media/$USER/A T=/media/$USER/T; mkdir ~/sign1; cd ~/sign1; cp $T/pass1/* .
   date -u; sha256sum SHA256SUMS; sha256sum -c SHA256SUMS
   ```

3. Don't sign unless the date is right, the first sum is the one you noted, each file says `OK`, and the names have
   the version you expect. There is one file for each kind of computer: `x86_64`, and `aarch64` if this release has
   it.
4. Sign. gpg asks for its password:

   ```sh
   gpg --import $A/keys/backotter-packages.secret.asc
   ok=yes
   for f in $(cut -c 67- SHA256SUMS); do
     [ "$(head -c 4 $f | od -An -tx1)" = " 8e ad e8 01" ] &&
     gpg --yes -u "BackOtter packages" --digest-algo SHA512 --output $f.sig --detach-sign $f || ok=
   done
   [ "$ok" ] && cp *.header.sig $T/pass1/ && echo DONE
   ```

   Without `DONE`, run these lines again. If it still doesn't come, a file isn't what it should be: stop.
5. Eject A and T. **Leave the PC on, and offline.** Keep A with you, and don't leave the PC with anyone.
6. On your usual computer, run the two commands that `prepare` printed: one copies T's `.sig` files back, the other is
   `release.sh signed V`. It stops again, and prints the command for the folder `pass2`. Do as in step 1, and note the
   sum of `/Volumes/T/pass2/SHA256SUMS`.

**Second signing: the lists**

7. Put T and A in the offline PC again, and run, in the same terminal:

   ```sh
   mkdir ~/sign2; cd ~/sign2; cp $T/pass2/* .
   sha256sum SHA256SUMS; sha256sum -c SHA256SUMS
   ls -v $A/signed | tail -n 1
   tail -qn 1 $A/keys/backotter-main.pub $A/keys/backotter-spare.pub
   less latest.json
   ```

8. Don't sign unless all of this holds (`q` leaves `less`):
   - The first sum is the one you noted, and the four files say `OK`.
   - Its `number` is one higher than the one that `ls` printed (the highest folder in `signed`), or 1 if you never
     signed. Go by your own stick, never by the website.
   - The version and the date are right, and the files are those you expect.
   - The two lines under `keys` are the two that `tail` printed, main first. If not, someone changed the keys in the
     program: stop.
9. Sign, and keep all of it on A. The third line prints the number and the version: they must be the ones you just read.

   ```sh
   N=$(sed -n 's/^ "number": \([0-9]*\),$/\1/p' latest.json)
   V=$(sed -n 's/^ "version": "\(.*\)",$/\1/p' latest.json)
   echo "$N $V"
   g() { gpg --yes -u "BackOtter packages" --digest-algo SHA512 "$@"; }
   [ ! -e $A/signed/$N ] &&
   minisign -S -s $A/keys/backotter-main.key -x latest.json.minisig -m latest.json -t "BackOtter release $N, $V" &&
   minisign -V -p $A/keys/backotter-main.pub -x latest.json.minisig -m latest.json &&
   g --output InRelease --clear-sign Release &&
   g --armor --output repomd-x86_64.xml.asc --detach-sign repomd-x86_64.xml &&
   g --armor --output repomd-aarch64.xml.asc --detach-sign repomd-aarch64.xml &&
   mkdir $A/signed/$N && cp latest.json* *Release repomd-* $A/signed/$N/ &&
   cp latest.json.minisig InRelease repomd-*.asc $T/pass2/ && echo DONE
   ```

   Without `DONE`, nothing was signed, or not all was kept: give nothing to anyone. After a mistyped password, run it
   again. If it stops without asking for a password, that number was signed before: stop.
10. Put in A2 and run this, even if the release is never published:

    ```sh
    A=/media/$USER/A2; mkdir $A/signed/$N && cp latest.json* *Release repomd-* $A/signed/$N/ && echo DONE
    ```

11. On your usual computer, run the two commands that `release.sh signed V` printed. **Shut the offline PC down only
    when it says that all four signatures are good.** To check the list yourself:
    `minisign -V -P KEY -x latest.json.minisig -m latest.json`, with main's key from the README.
12. If it names a bad or missing file, don't sign again. Put T and A in the offline PC (it may have been restarted),
    and copy the signatures from A, with the release's number as N. Then do step 11 again:

    ```sh
    A=/media/$USER/A T=/media/$USER/T N=7
    cd $A/signed/$N && cp latest.json.minisig InRelease repomd-*.asc $T/pass2/ && echo DONE
    ```

The main key signs `latest.json` files, and nothing else but the test file above. The GPG key signs the `.header`
files, `Release` and the two `repomd` files, and nothing else but the test file. A changed `latest.json` gets a new
number, and a file that was built again a new version.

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
| GPG lost (gone from A, A2 and B) | Make a new key and do "A new GPG key" below, without its first release. Until `backotter-get install` has run once on a computer, its package manager brings nothing new from BackOtter. Say so on the site |
| GPG stolen | Do "A new GPG key" below, today. Publish the `.rev` file (first take away the `:` before `-----BEGIN` in it), and say on the site what its step 5 says. A thief also needs the site to do harm |

**A new GPG key** takes two releases, soon after one another: then most computers follow by themselves.

1. In the live system, make it as in "Make the keys" (only the `gpg` lines and the `cp` of the `.rev` file), but call
   the three files `backotter-packages-new…`. Copy them to A, A2 and B, beside the old ones, and the public one to T.
2. `stick/backotter-packages.asc` gets both public keys, **the new one above the old one**. Claude may do this.
3. Make a release, and sign it with the **old** key, as always. `release.sh` refuses the new one here.
4. Once it is on the site: on A, A2 and B, delete the three old files and give the new ones their names.
   `stick/backotter-packages.asc` gets the new key alone. Do "Give the public keys" again. Then make the next release,
   and sign it with the new key.
5. Say on the site: "If you have Fedora, RHEL, openSUSE or a relative of them, or your system says that BackOtter's
   list isn't signed right, run `backotter-get install` once." Until then those systems go on trusting the old key,
   openSUSE gets nothing new from BackOtter, nor do Fedora's automatic updates bring it, and on RHEL 10 the automatic
   updates can fail.

A version from before the change then comes only with `backotter-get install --version V`, not from the package manager.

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
can't make the next one. These are the last list you signed, published or not, and that of each version that was on the
site and isn't withdrawn, as the package lists hold them all. `release.sh prepare` names the numbers.
Sign the *unchanged* `latest.json` in your own folder `signed`, with its number as N. For each one, with A and T in:

```sh
A=/media/$USER/A N=7
cd $A/signed/$N && minisign -S -s $A/keys/backotter-main.key -x latest.json.minisig -m latest.json &&
minisign -V -p $A/keys/backotter-main.pub -x latest.json.minisig -m latest.json &&
mkdir -p /media/$USER/T/$N && cp latest.json.minisig /media/$USER/T/$N/ && echo DONE
```

Then copy `signed` to A2, copy T's numbered folders to the computer that makes releases, and run
`release.sh renewed FOLDER` there. Only here is a number signed twice, and only for the very same bytes.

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
