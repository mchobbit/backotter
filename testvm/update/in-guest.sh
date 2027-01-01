#!/bin/sh
# Run as root (Haiku: its only user, uid 0) inside a BackOtter test guest
# by vm-update (ssh ... sh -s):
# bring the guest up to date with its own package manager, unattended, then
# empty the package caches.  Exits 0 when the update ran, 3 when nothing on
# this guest can update it, anything else when the update failed.
#
# Several builders freeze their guest's repositories at the day or release
# it was built (Ubuntu, Debian, Arch, Fedora, Rocky, Tumbleweed, AerynOS),
# so that the install is reproducible; updating such a guest would change
# nothing.  So the first update points it at its distribution's live
# repositories, where it stays.
#
# "in-guest: step: WHAT" lines name what this run changed besides packages:
# vm-update's merge rule reads them, with update/pkgset.sh's listing before and
# after.  So each fires only when it changed something: a step on every run
# would merge every run.  The "# t2-section: NAME" lines mark what each kind of
# guest runs, for GuestTest2's keys (testvm/test2/README.md): a change in one
# section re-tests only its guests.  From one marker to the next is that name's.
# A section holds only code its guests alone run: what every guest that gets
# there tests (an if or elif condition, a case pattern, a for list, the fi,
# done or ;; that ends it) is the prologue's, or Linux.common's inside Linux,
# and so is code a guest of any package manager may run (the file system
# fixes).  test_vm_update checks that each stretch of a guest's own section
# parses alone, between such a test and its end.

# t2-section: prologue
PATH=/usr/local/sbin:/usr/local/bin:/usr/pkg/sbin:/usr/pkg/bin:/usr/sbin:/usr/bin:/sbin:/bin:$PATH
export PATH
has() { command -v "$1" >/dev/null 2>&1; }
say() { echo "in-guest: $*"; }
step() { echo "in-guest: step: $*"; }
say "$(uname -srm)"

if [ -e /etc/NIXOS ]; then
    # t2-section: NixOS
    # Built from a pinned release tarball (nix.nixPath): move it to the
    # newest of the same release's channel, and rebuild from that.
    release=$(. /etc/os-release; echo "$VERSION_ID")
    url=https://channels.nixos.org/nixos-$release/nixexprs.tar.xz
    say "nixos-rebuild from $url"
    # nix.nixPath holds only nixpkgs=, so name the configuration too (in the
    # guest's own path as well, for its later nixos-rebuild runs).
    if ! grep -qF "\"nixpkgs=$url\"" /etc/nixos/configuration.nix; then
        sed -i "s|\"nixpkgs=[^\"]*\"|\"nixpkgs=$url\"|" /etc/nixos/configuration.nix
        step "configuration.nix: nixpkgs is $url"
    fi
    if ! grep -q 'nixos-config=' /etc/nixos/configuration.nix; then
        sed -i "s|\"nixpkgs=$url\"|& \"nixos-config=/etc/nixos/configuration.nix\"|" /etc/nixos/configuration.nix
        step "configuration.nix: nixos-config named in nixPath"
    fi
    nixos-rebuild switch -I "nixpkgs=$url" -I nixos-config=/etc/nixos/configuration.nix || exit 1
    # Every generation is a GC root and keeps its kernel in the 1 GiB /boot:
    # keep this one and the one before, drop what only the others held, and
    # rewrite the boot menu, which removes their kernels from /boot.
    nix-env -p /nix/var/nix/profiles/system --delete-generations +2 &&
        nix-collect-garbage && /nix/var/nix/profiles/system/bin/switch-to-configuration boot || exit 1
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Guix
# Guix System (make-guix.sh: guix15, guix15-bios): built from the 1.5.0
# installation image's Guix; root's `guix pull` follows the channel's head
# (docs/design/guix.md, decision 6), and the system is rebuilt from the
# guest's own /etc/config.scm.  Its tools are only in the profiles.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ -d /gnu/store ] && [ -d /var/guix/profiles ] && [ -f /etc/config.scm ]; then
    # t2-section: Guix
    PATH=/root/.config/guix/current/bin:/run/current-system/profile/bin:/run/current-system/profile/sbin:$PATH
    export PATH
    # fetched CMD...: a guix that downloads, run again while it fails at a
    # download, up to 20 times 60 s apart (guix15 and guix15-bios, GuestTest2
    # t2v-20261119T0157-c8c7: "guix pull: error: Git error: SSL error:
    # syscall failure", every try of both attempts, codeberg.org, where
    # git.guix.gnu.org redirects, cut off by an internet at 50 % loss; the
    # fix's own --try then took 10 tries, a failed one taking 10 s).  A
    # pull changes nothing until it has the commit, and the objects it got
    # stay in its checkout; a reconfigure keeps in the store each substitute
    # it got.  Each try's output goes to /run first: a try tried again is
    # one line, with the first of its lines that made it so (its own lines
    # never reach the log, for GuestTest2's sweep), and the last try's
    # output is printed whole, a last failure's ending the log for
    # GuestTest2's flake rules to read.
    fetched() {
        n=0
        while :; do
            "$@" >/run/bko-fetch.log 2>&1; r=$?
            [ "$r" -ne 0 ] && [ $n -lt 20 ] &&
                why=$(grep -m1 -E "error: Git error: |substitution of /gnu/store/.* failed|download from .* failed|TLS error in procedure|failed to connect to |Temporary failure in name resolution" /run/bko-fetch.log) ||
                break
            n=$((n + 1)); say "a download failed: $1 $2 again in 60 s ($n of 20): $(printf '%s' "$why" | tr -d '\r')"; sleep 60
        done
        cat /run/bko-fetch.log; rm -f /run/bko-fetch.log
        return "$r"
    }
    # package_builds <OUTPUT: the packages (NAME-VERSION) in a dry run's
    # "would be built" lists ("will", as a real run says it).  Not the
    # system's own derivations (shepherd services' .scm files, profile, etc,
    # grub.cfg, system), which every reconfigure builds in seconds, nor
    # sources (.tar.*, .patch, .zip, -checkout) and locale directories
    # (locale-2.41), which come with a package or take a minute.  A version starts with digits and then a dot,
    # a dash or the end, so a pull's guix-5cea8de04 (a commit) isn't one.
    # Nor zfs (guix15-zfs): it is #:substitutable? #f (its licence), so no
    # server ever has a build of it and every reconfigure that moves it or
    # the kernel builds it here; counted, it would hold the guest forever.
    package_builds() {
        awk '{ gsub(/\r|\033\[K/, "") }
             /The following derivations? w(ill|ould) be built:$/ { on = 1; next }
             on && /^ +\/gnu\/store\/[0-9a-z]+-[^ ]+\.drv$/ {
                 sub(/^ +\/gnu\/store\/[0-9a-z]+-/, ""); sub(/\.drv$/, ""); print; next }
             { on = 0 }' |
            grep -E -- '-[0-9]+([.-][0-9A-Za-z]|$)' |
            grep -vE -- '\.(scm|patch|zip)$|\.tar(\.[a-z0-9]+)?$|-checkout$|^locale-[0-9]|^zfs-[0-9]'
    }
    fetched guix pull || exit 1
    # On a guest's first pull, /root/.config/guix/current didn't exist yet,
    # so the shell found (and hashed) the system profile's guix, the guix
    # package of the release (230aa37 in 1.5.0): describe, the dry run and
    # the reconfigure all ran that one, which rolled the channel back to it
    # ("rolling back channel 'guix' from d58da8a... to 230aa37...") instead
    # of taking the head just pulled (guix15-lvm and guix15-zfs's first
    # update, 2026-12-01).  Forget the hashed path: PATH's first guix now is
    # the pull's.
    hash -r 2>/dev/null || true
    say "$(guix describe | head -5 | tr '\n' ' ')"
    # --allow-downgrades: 1.5.0's commit (d58da8a, the installed system's)
    # is on its release branch, not an ancestor of master's, so the first
    # reconfigure would abort as a "downgrade" (2026-11-14).  The pull above
    # just took the channel's head, so nothing older can come in this way.
    #
    # Head a step ahead of the substitute servers: master can bump a package
    # before ci.guix.gnu.org and bordeaux have built it, and the reconfigure
    # then builds it here.  On 2026-11-21 that was guix-1.5.0-7.5ceffb6 with
    # linux-libre 7.3.5, qemu-minimal and grub-pc beside it: "building of
    # `/gnu/store/...-guix-1.5.0-7.5ceffb6.drv' timed out after 3600 seconds
    # of silence" (guix15-bios, t2v-20261121T1624-bd34, both attempts), or
    # t2 stopping the run at its 7200 s (t2v-20261121T1316-3466 on cinqcent
    # and czerny).  Such a head isn't broken (docs/design/guix.md, decision
    # 6): the servers build it within hours.  So a dry run first, and when it
    # would build a package, the pull is rolled back and the system stays as
    # it is: one say line names the packages, the old pull's generation is
    # the current one again (the one below deletes the new one), and
    # in-guest.sh exits 0, as an update that found nothing to take.
    # vm-update reboots it, its listing is the same ("nothing changed; no
    # merge") and GuestTest2's try is a PASS; exit 3 would be "nothing
    # updates this guest", no reboot and a SKIP, which a hold isn't.  The
    # next update pulls head again.  A build that fails is still the
    # reconfigure's, which stops the update and names it.
    fetched guix system reconfigure --dry-run --allow-downgrades /etc/config.scm >/run/bko-plan.log 2>&1 || {
        cat /run/bko-plan.log; rm -f /run/bko-plan.log; exit 1
    }
    cat /run/bko-plan.log
    unbuilt=$(package_builds </run/bko-plan.log | sort -u | paste -sd ' ' -)
    rm -f /run/bko-plan.log
    if [ -n "$unbuilt" ]; then
        say "held back: the substitute servers have no build yet of head's $unbuilt: kept the previous pull (guix pull --roll-back), no reconfigure"
        guix pull --roll-back || exit 1
    else
        # Every generation is a GC root: the reconfigure's and the one
        # before it are kept, so every one older than the current goes now,
        # before it.  delete-generations writes grub.cfg anew, from Guix's
        # default bootloader-configuration (reinstall-bootloader: gfxterm,
        # timeout 5), not config.scm's (terminal-outputs console serial,
        # timeout 2): run after the reconfigure, it left guix15-lvm and
        # guix15-zfs, at their third update, with no GRUB menu on the
        # serial console (HoltTest2 t2h-20261204T0706-2db0: console-keys
        # never saw "GNU system, old configurations").  The reconfigure's
        # grub.cfg is the last one written.  A hold deletes no system
        # generation, so grub.cfg stays as the last reconfigure wrote it.
        old=$(ls /var/guix/profiles | sed -n 's/^system-\([0-9][0-9]*\)-link$/\1/p' | sort -n | sed '$d' | paste -sd, -)
        if [ -n "$old" ]; then guix system delete-generations "$old" || exit 1; fi
        fetched guix system reconfigure --allow-downgrades /etc/config.scm || exit 1
    fi
    # Drop the older Guix builds of root's pulls, then what only those and
    # the deleted system generations held.
    guix package -p /var/guix/profiles/per-user/root/current-guix --delete-generations || exit 1
    guix gc || exit 1
    # The UEFI guests' copy of GRUB at the removable-media path
    # (guix/install.sh: EFI/BOOT/BOOTX64.EFI, for vm-run's fresh variable
    # store, which has no Guix entry): grub-efi-bootloader rewrites only
    # EFI/Guix/grubx64.efi and /boot/grub's modules, so the copy stayed the
    # install's GRUB 2.12 core under head's 2.14 modules, "error: symbol
    # `grub_memcpy' not found" and grub rescue at every fresh boot
    # (guix15-lvm and guix15-zfs, SticTest2 t2s-20261204T0357-996b).
    # vm-update's reboot didn't see it: that boot keeps the run's variable
    # store, where the reconfigure's grub-install had just written a Guix
    # entry.  So the copy follows the binary, after everything that
    # installs GRUB (the reconfigure, delete-generations), whether the
    # pull was taken or held back.
    efi=/boot/efi/EFI
    if [ -f $efi/Guix/grubx64.efi ] && [ -f $efi/BOOT/BOOTX64.EFI ] &&
        ! cmp -s $efi/Guix/grubx64.efi $efi/BOOT/BOOTX64.EFI; then
        cp $efi/Guix/grubx64.efi $efi/BOOT/BOOTX64.EFI.new &&
            mv -f $efi/BOOT/BOOTX64.EFI.new $efi/BOOT/BOOTX64.EFI && sync || exit 1
        cmp -s $efi/Guix/grubx64.efi $efi/BOOT/BOOTX64.EFI || exit 1
        step "EFI/BOOT/BOOTX64.EFI is EFI/Guix/grubx64.efi again"
    fi
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.portage
# Gentoo (testvm/bootstrap/gentoo.sh: gentoo, gentoo-systemd): Portage, with binary packages from
# the 23.0 binhost (make.conf's getbinpkg, signatures checked against
# getuto's keyring).  Before the other Linux package managers, as NixOS is:
# a Gentoo may have dpkg, rpm or dnf emerged as tools.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ -e /etc/gentoo-release ] && has emerge; then
    # t2-section: Linux.portage
    # The only source builds allowed: what the binhost has no build of with
    # the guest's USE flags, bootstrap/gentoo.sh's SOURCE_OK
    # (test2/tests/test_vm_update.py checks that the two agree).  Any other
    # "[ebuild" line in the plan stops the update, by name, before anything
    # is built.  make.conf's getbinpkg makes the plan's -puDN the -uDNg after.
    SOURCE_OK="sys-fs/lvm2 sys-boot/grub sys-kernel/dracut sys-kernel/installkernel sys-kernel/gentoo-kernel-bin virtual/dist-kernel net-dns/avahi app-doc/info-manual sys-apps/systemd net-libs/nghttp2 net-misc/rsync dev-python/charset-normalizer"
    # And dbus under systemd only, as bootstrap/gentoo.sh adds it: the
    # binhost's builds of it for systemd are all USE=X.  OpenRC's has a
    # matching build, so there a new version waits for it (held back, below).
    if [ -d /run/systemd/system ]; then SOURCE_OK="$SOURCE_OK sys-apps/dbus"; fi
    # And, as bootstrap/gentoo.sh adds them by the guest's boot setup: the
    # microcode and the tool that makes its image, only where it is
    # installed (gentoo-btrfs); pyelftools, only where systemd has USE=boot,
    # whose build needs it (gentoo-sdboot, gentoo-uki); ugrd, only where it is
    # installed (gentoo-ugrd).
    if ls -d /var/db/pkg/sys-firmware/intel-microcode-[0-9]* >/dev/null 2>&1; then
        SOURCE_OK="$SOURCE_OK sys-firmware/intel-microcode sys-apps/iucode_tool"
    fi
    if cat /var/db/pkg/sys-apps/systemd-[0-9]*/USE 2>/dev/null | tr ' ' '\n' | grep -qx boot; then
        SOURCE_OK="$SOURCE_OK dev-python/pyelftools"
    fi
    if ls -d /var/db/pkg/sys-kernel/ugrd-[0-9]* >/dev/null 2>&1; then SOURCE_OK="$SOURCE_OK sys-kernel/ugrd"; fi
    o="--color=n --nospinner"
    # Again, up to 5 times a minute apart, when the sync fails: an rsync
    # mirror caught mid-update fails the tree's Manifest check
    # ("Manifest mismatch for metadata/Manifest.gz", gentoo-systemd
    # 2026-11-17), and the next sync puts it right.  Each try's output goes
    # to /run first: a failed try is one line, its first !!! or error line,
    # and the last try's output is printed whole, stdout and stderr as
    # emerge wrote them (GuestTest2's sweep, as apt-get update's in
    # Linux.apt).
    # And no try starts once SYNC_BUDGET s have passed since the first began.
    # A try that can't refresh the tree's signing keys takes 20 min: Portage
    # itself retries for 1200 s (sync-openpgp-key-refresh-retry-overall-timeout).
    # Five of those run past t2's 5400 s for the whole job, which stopped it
    # before the last try's output was printed (t2v-20261225T0654-dcbb-r2).
    # 1800 s allows a second such try, and one begun at the last moment ends
    # about 3000 s after the first began.  What is left of the 5400 s is then
    # 2400 s less what the job did before the sync (the boot, the "before"
    # hook, the package listing); real updates took 13 to 15 min.
    SYNC_BUDGET=1800
    t0=$(date +%s)
    tries=0
    until emerge --sync -q $o >/run/bko-sync.out 2>/run/bko-sync.err; do
        tries=$((tries + 1))
        took=$(($(date +%s) - t0))
        if [ $tries -ge 5 ] || [ $((took + 60)) -ge $SYNC_BUDGET ]; then
            [ $tries -ge 5 ] || say "emerge --sync failed: no more tries after $took s ($tries of 5 made)"
            cat /run/bko-sync.out; cat /run/bko-sync.err >&2
            rm -f /run/bko-sync.out /run/bko-sync.err; exit 1
        fi
        # That line, and the next while it ends in a colon, for the cause:
        # "!!! Manifest verification impossible due to keyring problem:"
        why=$(cat /run/bko-sync.out /run/bko-sync.err | tr -d '\r' |
            awk '/^!!! |[Ee]rror/ { f = 1 }
                f && NF { $1 = $1; w = w s $0; s = " "; if (!/:$/) exit }
                END { print w }')
        say "emerge --sync failed: again in 60 s ($tries of 4): ${why:-no !!! or error line}"; sleep 60
    done
    cat /run/bko-sync.out; cat /run/bko-sync.err >&2
    rm -f /run/bko-sync.out /run/bko-sync.err
    # The binhost's index, fetched before the plan below needs it.  When it
    # can't be fetched, emerge says so on stderr, goes on with the copy it
    # has and exits 0: with an old copy nearly every upgrade then looks
    # unbuilt and is held back, and what is left builds from source (the
    # guest's resolver had no answer: gentoo-systemd,
    # t2v-20261231T1624-089d).  So a plan that isn't printed, again up to 10
    # times a minute apart while it says that.  The plans below use the copy
    # it fetched (the index has a TTL of an hour).  Any other failure of it
    # is left for them to print.
    tries=0
    while :; do
        emerge -puDN $o @world >/run/bko-index.out 2>&1
        # "!!! [gentoo] Error fetching binhost package info from 'URL'", and
        # the next line, which has the cause
        why=$(tr -d '\r' </run/bko-index.out |
            awk '/Error fetching binhost package info/ { f = 1 }
                f && NF { $1 = $1; w = w s $0; s = " "; if (++n == 2) exit }
                END { print w }')
        rm -f /run/bko-index.out
        [ -n "$why" ] || break
        tries=$((tries + 1))
        if [ $tries -ge 10 ]; then say "the binhost's index couldn't be fetched (10 tries): $why"; exit 1; fi
        say "the binhost's index wasn't fetched: again in 60 s ($tries of 9): $why"; sleep 60
    done
    # The binhost builds a version some hours after the tree has it, and its
    # builds with other USE flags over a day or two (glib 2.88.2's five on
    # 2026-11-11 from 09:25 to 13:10 UTC, this guest's the fourth, and one
    # more on 11-13).  GuestTest2's gentoo try stopped on that three days
    # running, twice each: gpgme, platformdirs and setuptools on 2026-11-21;
    # glib 2.88.4 on 2026-11-22, minutes after its first build and before
    # the mirror had it; zlib 1.4 on 2026-11-23, and glib again, built by then
    # with USE=dbus only.
    # So an upgrade outside the allowlist that the binhost has no build of
    # for this guest yet is held back, as apt keeps a package back: the plan
    # is made again with --exclude for it, the installed version stays, and
    # the next update takes the binhost's build.  With it go the packages
    # only its source build needed (glib's docutils and pygments).  Only an
    # upgrade ("U": a new package has no version to stay at).  And only
    # while the binhost may still build it: no build of that version at all,
    # or (emerge -p's stderr names it among the binary packages "ignored due
    # to non matching USE") builds the newest of which is under HOLD_DAYS
    # old, by its BUILD_TIME in Portage's copy of the binhost's index.  Older
    # than that, the binhost won't have it for this guest
    # (charset-normalizer 3.5.2, USE=native-extensions only since
    # 2026-11-15), and it stops the update as before, by name, for the
    # allowlist or a USE flag (docs/design/gentoo.md, Risks).  Held back once:
    # what the second plan still builds outside the allowlist stops the update
    # too.
    # --exclude keeps every newer version away, also one the binhost has: on
    # 2026-12-31 it had glibc 2.44-r7 but no 2.44-r9 yet, and its new builds
    # (portage 3.0.83-r3) needed 2.44-r7 or newer, so the second plan failed,
    # "masked by: exclude option" (t2v-20261231T1624-089d, twice).  A held
    # version the failed plan names so is then masked, that version alone, in
    # HOLD_MASK until the update is done, in place of its --exclude; the plan
    # is made a third time, and can take the build of the version before.
    # cpv_name: CATEGORY/NAME of each CATEGORY/NAME-VERSION[-rN][:SLOT] line.
    cpv_name() { sed -E 's/:.*//; s/-[0-9]+(\.[0-9]+)*[a-z]?(_(alpha|beta|pre|rc|p)[0-9]*)*(-r[0-9]+)?$//'; }
    HOLD_DAYS=3
    HOLD_MASK=/etc/portage/package.mask/bko-hold
    hold=""
    all_held=""
    rm -f $HOLD_MASK
    while :; do
        plan=$(emerge -puDN $o $hold @world 2>/run/bko-plan.err) || {
            if [ -n "$all_held" ] && [ ! -e $HOLD_MASK ]; then
                hold=""; masked=""
                for v in $all_held; do
                    if awk -v v="$v::" '$1 == "-" && index($2, v) == 1 && /exclude option/ { f = 1 } END { exit !f }' /run/bko-plan.err; then
                        masked="$masked $v"
                    else
                        hold="$hold --exclude=$(printf '%s\n' "$v" | cpv_name)"
                    fi
                done
                if [ -n "$masked" ]; then
                    mkdir -p "${HOLD_MASK%/*}" && printf '=%s\n' $masked >$HOLD_MASK || { rm -f /run/bko-plan.err $HOLD_MASK; exit 1; }
                    say "held back, that version alone, as other builds need a newer one than installed:$masked"
                    continue
                fi
            fi
            rm -f $HOLD_MASK
            printf '%s\n' "$plan"; cat /run/bko-plan.err >&2; rm -f /run/bko-plan.err
            say "emerge -puDN @world failed"; exit 1
        }
        printf '%s\n' "$plan"; cat /run/bko-plan.err >&2
        # CATEGORY/NAME of each "[ebuild" line.
        bad=$(printf '%s\n' "$plan" | sed -n 's/^\[ebuild[^]]*\] *\([^ ]*\).*/\1/p' |
            cpv_name |
            grep -vxF "$(printf '%s\n' $SOURCE_OK)")
        [ -n "$bad" ] || break
        held=""
        if [ -z "$all_held" ]; then
            for p in $bad; do
                # CATEGORY/NAME-VERSION of its line, when the line is an upgrade
                v=$(printf '%s\n' "$plan" | awk -v p="$p" '
                    /^\[ebuild[^]]*U[^]]*\]/ { sub(/^[^]]*\] */, ""); sub(/[ :].*/, "")
                        if (substr($0, 1, length(p) + 1) == p "-" && substr($0, length(p) + 2, 1) ~ /[0-9]/) print }')
                [ -n "$v" ] || continue
                if awk -v v="=$v" '$1 == v { f = 1 } END { exit !f }' /run/bko-plan.err; then
                    # the newest BUILD_TIME of its builds (0: no index, so no wait)
                    t=$(find /var/cache/edb/binhost -name Packages -exec cat {} + 2>/dev/null |
                        awk -v v="$v" 'BEGIN { RS = ""; FS = "\n" }
                            { c = 0; t = 0
                              for (i = 1; i <= NF; i++) {
                                  if ($i == "CPV: " v) c = 1
                                  if ($i ~ /^BUILD_TIME: /) t = substr($i, 13) + 0 }
                              if (c && t > m) m = t }
                            END { printf "%d\n", m }')
                    [ $(($(date +%s) - t)) -lt $((HOLD_DAYS * 86400)) ] || continue
                fi
                hold="$hold --exclude=$p"; held="$held $v"
            done
        fi
        all_held=$held
        [ -n "$held" ] || { rm -f /run/bko-plan.err $HOLD_MASK; say "source builds outside the allowlist:" $bad; exit 1; }
        say "held back, no build for this guest on the binhost yet:$held"
    done
    rm -f /run/bko-plan.err
    # sys-boot/grub's COUNTER: Portage's merge counter, new on every merge of it.
    grubc() { cat /var/db/pkg/sys-boot/grub-[0-9]*/COUNTER 2>/dev/null; }
    grub_was=$(grubc)
    emerge -uDNg $o $hold --quiet-build=y @world && emerge --depclean $o || { rm -f $HOLD_MASK; exit 1; }
    rm -f $HOLD_MASK
    # CONFIG_PROTECT's ._cfgNNNN_NAME files: a package's new default for a
    # config file the image changed (Portage replaces one the image left as
    # it was).  The image's file stays, as apt's --force-confold keeps it,
    # when it still has every line of the new default (the default plus the
    # image's additions: bootstrap/gentoo.sh appends GRUB_CMDLINE_LINUX and
    # GRUB_TIMEOUT to /etc/default/grub, and grub 2.14-r5 and 2.16-r1 both
    # install the same files/grub.default-4, without them).  Removing the
    # ._cfg file is etc-update's "keep": Portage's confmem then skips that
    # same default from now on.  Any other is left for review, and named.
    for c in $(find $(portageq envvar CONFIG_PROTECT) -name '._cfg[0-9][0-9][0-9][0-9]_*' 2>/dev/null | sort); do
        f=${c%/*}/${c##*/._cfg[0-9][0-9][0-9][0-9]_}
        if [ -f "$f" ] && ! grep -vxF -f "$f" -- "$c" >/dev/null; then
            rm -f -- "$c" && say "kept the image's $f: it has every line of $c"
        else
            say "config file left for review: $c"
        fi
    done
    # GRUB merged again: its ebuild only says "Re-run grub-install ... Re-run
    # grub-mkconfig", so both are done here, as bootstrap/gentoo.sh installed
    # it: UEFI only (GRUB_PLATFORMS="efi-64": no BIOS boot code), under the
    # id gentoo with no NVRAM entry, and again at the fallback path
    # EFI/BOOT/BOOTX64.EFI that the VM's firmware boots; the ESP at /efi
    # (gentoo) or /boot (gentoo-systemd).  Else the old GRUB (ESP image and
    # /boot/grub's modules) would boot a grub.cfg the new grub-mkconfig writes
    # at the next kernel's installkernel.
    if [ -n "$(grubc)" ] && [ "$(grubc)" != "$grub_was" ]; then
        g=$(ls -d /var/db/pkg/sys-boot/grub-[0-9]*); g=${g#/var/db/pkg/}
        esp=""
        for e in /efi /boot /boot/efi; do
            [ -e "$e/EFI/gentoo/grubx64.efi" ] && grep -q "^[^ ]* $e vfat " /proc/mounts || continue
            grub-install --target=x86_64-efi --efi-directory=$e --bootloader-id=gentoo --no-nvram || exit 1
            if [ -e "$e/EFI/BOOT/BOOTX64.EFI" ]; then
                grub-install --target=x86_64-efi --efi-directory=$e --removable --no-nvram || exit 1
            fi
            esp=$e; break
        done
        [ -n "$esp" ] || { say "$g merged, and no GRUB in a mounted ESP to reinstall"; exit 1; }
        grub-mkconfig -o /boot/grub/grub.cfg || exit 1
        step "$g: GRUB reinstalled in the ESP at $esp, grub.cfg remade"
    fi
    rm -rf /var/cache/binpkgs/* /var/cache/distfiles/*
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.slackpkg
# Slackware 15.0 (testvm/bootstrap/slackware.sh: slackware15, slackware15-uefi;
# docs/design/slackware.md): slackpkg from the one mirror in
# /etc/slackpkg/mirrors, which brings the 15.0 tree's patches/.  Before the
# other Linux package managers: a full Slackware has rpm (series ap) as a tool.
# slackpkg's batch mode skips its own "run lilo?" questions, so a kernel
# upgrade is finished here as Slackware's UPGRADE.TXT says: the initrd again
# (generic kernels), then lilo, or the kernel and initrd copied to ELILO's
# ESP directories.  upgradepkg replaces a kernel in place (the running one's
# modules go with it), so this can't wait: vm-update reboots next.  .new
# config files stay as slackpkg leaves them in batch mode, listed.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ -e /etc/slackware-version ] && has slackpkg; then
    # t2-section: Linux.slackpkg
    kernels() { ls /var/lib/pkgtools/packages | grep '^kernel-\(huge\|generic\)-' | sort; }
    before=$(kernels)
    sp() { slackpkg -batch=on -default_answer=y "$@"; }
    # Slackware's key in root's keyring, which slackpkg checks every file
    # list and package against.  Images built before 2026-11-18 lack it
    # (the build's "slackpkg update gpg" failed unseen).  Not "slackpkg
    # update gpg" here: it pings www.slackware.com first, QEMU's user
    # network passes no ICMP, and its fallback question would read this
    # script's own lines from stdin (sh -s).  So its other path, the
    # mirror's GPG-KEY, held to Slackware's fingerprint (by gpg2: gpg is
    # GnuPG 1.4 on Slackware 15, without --import-options show-only) before
    # gpg, slackpkg's, imports it as slackpkg does.
    slk_key=EC5649DA401E22ABFA6736EF6A4463C040102233
    has_key() { HOME=/root gpg --batch --with-colons --fingerprint --list-keys "$slk_key" 2>/dev/null | grep -q "^fpr:*$slk_key:"; }
    if ! has_key; then
        mirror=$(grep -v '^[[:space:]]*#' /etc/slackpkg/mirrors | grep -m 1 .)
        say "Slackware's key isn't in root's keyring: ${mirror}GPG-KEY, held to $slk_key"
        kd=$(mktemp -d)
        wget -q -O "$kd/GPG-KEY" "${mirror}GPG-KEY" </dev/null || { say "could not fetch ${mirror}GPG-KEY"; rm -rf "$kd"; exit 1; }
        fprs=$(GNUPGHOME=$kd gpg2 --batch --with-colons --import-options show-only --import "$kd/GPG-KEY" 2>/dev/null | awk -F: '$1 == "pub" { p = 1; next } p && $1 == "fpr" { print $10; p = 0 }')
        [ "$fprs" = "$slk_key" ] || { say "${mirror}GPG-KEY holds $(echo $fprs), not Slackware's $slk_key"; rm -rf "$kd"; exit 1; }
        mkdir -p /root/.gnupg && chmod 700 /root/.gnupg
        HOME=/root gpg --batch --import "$kd/GPG-KEY" </dev/null 2>/dev/null
        rm -rf "$kd"
        has_key || { say "gpg --import didn't add Slackware's key ($slk_key)"; exit 1; }
    fi
    sp update || exit 1
    # 20: nothing to upgrade.  50: slackpkg upgraded itself, and is run again.
    for i in 1 2; do
        sp upgrade-all; rc=$?
        [ $rc -eq 50 ] || break
    done
    [ $rc -eq 0 ] || [ $rc -eq 20 ] || { say "slackpkg upgrade-all failed ($rc)"; exit 1; }
    after=$(kernels)
    if [ "$before" != "$after" ]; then
        say "kernel packages now: $(echo $after)"
        k=$(ls -t /lib/modules | head -n 1)
        [ -d "/lib/modules/$k/kernel" ] || { say "no modules for the new kernel ($k)"; exit 1; }
        if [ -e /boot/initrd.gz ]; then
            # The command the initrd was made with, for the new kernel; else
            # the command generator's for this root.  command_line is
            # mkinitrd's "$0 $*": "/sbin/mkinitrd -c -k ...", its path first
            # when it was run from PATH.
            cmd=""
            [ -s /boot/initrd-tree/command_line ] && cmd=$(sed 's/ -k [^ ]*//' /boot/initrd-tree/command_line)
            [ -n "$cmd" ] || cmd=$(/usr/share/mkinitrd/mkinitrd_command_generator.sh -r -k "$k" | grep '^mkinitrd ')
            case $cmd in mkinitrd\ *|*/mkinitrd\ *) ;; *) say "no mkinitrd command for kernel $k"; exit 1 ;; esac
            sh -c "$cmd -k $k" || { say "mkinitrd failed for kernel $k"; exit 1; }
        fi
        if [ -e /boot/efi/EFI/Slackware/elilo.conf ]; then
            v=$(ls /boot/vmlinuz-generic-"$k" /boot/vmlinuz-huge-"$k" 2>/dev/null | head -n 1)
            [ -n "$v" ] || { say "no /boot/vmlinuz-*-$k for ELILO"; exit 1; }
            for d in /boot/efi/EFI/Slackware /boot/efi/EFI/BOOT; do
                [ -e "$d/elilo.conf" ] || continue
                cp "$v" "$d/vmlinuz" || exit 1
                if grep -q '^[[:space:]]*initrd=initrd.gz' "$d/elilo.conf"; then cp /boot/initrd.gz "$d/initrd.gz" || exit 1; fi
            done
            say "ELILO: $v copied to the ESP"
        elif [ -e /etc/lilo.conf ]; then
            lilo || { say "lilo failed"; exit 1; }
        else
            say "a new kernel, and neither ELILO's nor LILO's configuration"; exit 1
        fi
    fi
    new=$(find /etc -name '*.new' 2>/dev/null | sort)
    [ -z "$new" ] || say "config files left as .new: $(echo $new)"
    rm -rf /var/cache/packages/*
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.abroot
# ABRoot (Vanilla OS: vanilla3; docs/design/vanillaos.md): two roots, the
# present one read-only, with no apt or dpkg on it (lpkg locks them away).
# `abroot upgrade` pulls the image abroot.json names (vanilla-os/gnome:latest)
# and, when it has moved, writes it into the other root, its kernel and
# initramfs into init/LABEL/, merges /etc into that root's upper and swaps the
# master grub.cfg: vm-update's clean reboot then boots the new root, and the
# one booted now is the previous.  With nothing newer it says "No update
# available", exits 1 and changes nothing: an update with nothing to merge.
# No --force: that rewrites the other root from the same image, a change no
# listing shows.  vanilla-updates.timer (vso's hourly upgrade) stays masked,
# as make-vanilla.sh left it: an upgrade of its own would race this one, and
# change a guest between updates.  abroot reads its prompts from stdin, which
# is this script (sh -s): /dev/null, or it eats the rest.
# t2-section: prologue
if [ "$(uname)" = Linux ] && { [ -f /usr/share/abroot/abroot.json ] || has abroot; }; then
    # t2-section: Linux.abroot
    has abroot || { say "ABRoot's abroot.json, and no abroot"; exit 1; }
    case $(systemctl is-enabled vanilla-updates.timer 2>/dev/null) in
    ""|masked|not-found) ;;
    *)
        step "vanilla-updates.timer masked"
        systemctl mask --now vanilla-updates.timer || exit 1
        ;;
    esac
    # apt-daily.timer and apt-daily-upgrade.timer: Debian's apt enables them
    # in the image, but lpkg takes apt-config and apt-get off the root, which
    # is read-only, so apt.systemd.daily fails whenever they fire
    # ("apt-config: not found", "cannot create /daily_lock").  Their stamps
    # are the image's last boot's (a test boot's overlay is thrown away), so
    # every boot catches up, at a random moment (RandomizedDelaySec: 60 min,
    # 12 h) after it: the unit failed in some boots and not others (GuestTest2
    # and HoltTest2 of t2v/t2h-20261118T2305-edbb).  Masked in both roots'
    # /etc uppers, as make-vanilla.sh masks them (an upgrade merges the
    # present root's /etc into the other's; without one, nothing does).
    rootlabel=$(lsblk -dno LABEL "$(findmnt -vno SOURCE /)" 2>/dev/null)
    case $rootlabel in
    vos-a) other=vos-b ;;
    vos-b) other=vos-a ;;
    *) say "ABRoot: the root's label is '$rootlabel', not vos-a or vos-b"; exit 1 ;;
    esac
    ou=/var/lib/abroot/etc/$other/systemd/system
    for t in apt-daily.timer apt-daily-upgrade.timer; do
        case $(systemctl is-enabled $t 2>/dev/null) in
        ""|not-found) continue ;;
        masked) ;;
        *)
            # Stopped before it is masked: masked first, the running timer
            # loses its unit and fails ("Unit to trigger vanished").
            step "$t masked"
            systemctl stop $t && systemctl -q mask $t || exit 1
            ;;
        esac
        if [ "$(readlink "$ou/$t" 2>/dev/null)" != /dev/null ]; then
            step "$t masked in $other's /etc"
            mkdir -p "$ou" && ln -sfn /dev/null "$ou/$t" || exit 1
        fi
    done
    # The master grub.cfg's default, which only an upgrade's swap changes.
    dflt() { sed -n 's/^set default=//p' /boot/grub/grub.cfg 2>/dev/null | head -n 1; }
    was=$(dflt)
    out=$(abroot upgrade </dev/null 2>&1); rc=$?
    # Each progress bar's \r frames (~330,000 of them in an upgrade, one per
    # file synced) down to its last: GuestTest2's sweep reads 20,000 lines,
    # \r frames counted.  LC_ALL=C: a frame can cut a UTF-8 file name short.
    printf '%s\n' "$out" | LC_ALL=C sed 's/\x1b\[[0-9;]*m//g; s/\r*$//; s/.*\r//'
    if [ $rc -ne 0 ]; then
        if printf '%s\n' "$out" | grep -q 'No update available'; then
            say "ABRoot: no newer image, nothing changed"
            exit 0
        fi
        say "abroot upgrade failed ($rc)"
        exit 1
    fi
    now=$(dflt)
    [ "$now" = "$was" ] || step "ABRoot: upgraded the other root; grub.cfg's default is $now, was $was"
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.steamos
# SteamOS 3 (steamos3; docs/design/steamos.md): two image slots, A and B, the
# booted one's root read-only; pacman must not touch it.  `steamos-update`
# (3.9's holo-update) has atomupd write the newest build of the guest's
# branch raw over the slot that isn't booted, make its var partition afresh
# with the keep-listed /etc, its GRUB and grub.cfg, and select it: vm-update's
# clean reboot boots it.  "check" exits 7 with nothing newer.
# An update always starts from slot B, so that it is A that is rewritten: B
# holds the update the builder made (3.9.5), which one from A would rewrite.
# With A booted (the last update's) and an update offered, the boot
# records are set as holo-reboot --reboot-other sets them and vm-update
# reboots into B first (exit 4); with none offered A stays.
# The new slot's grub.cfg has no serial console and its /etc no bko-slot:
# the console goes in here, so that its first boot is on it, the mark
# (which the shutdown's var sync would delete) after the reboot, where
# vm-update checks the slot and its build too (steamos_check there, from
# "in-guest: steamos: expect SLOT BUILD").  A check that fails (Valve's
# servers) is tried again.  atomupd reads stdin, which is this script (sh
# -s): /dev/null.
# t2-section: prologue
if [ "$(uname)" = Linux ] && grep -qs '^ID=steamos$' /etc/os-release && [ -f /usr/lib/steamos-atomupd/client.conf ]; then
    # t2-section: Linux.steamos
    bootconf=$(command -v holo-bootconf || command -v steamos-bootconf) || { say "SteamOS, and no bootconf"; exit 1; }
    update=$(command -v steamos-update || command -v holo-update) || { say "SteamOS, and no steamos-update"; exit 1; }
    ls /efi/EFI /esp/SteamOS/conf >/dev/null || exit 1          # (automounts)
    slot=$($bootconf this-image)
    case $slot in A) other=B ;; B) other=A ;; *) say "SteamOS: the booted slot is '$slot'"; exit 1 ;; esac
    build=$(sed -n 's/^BUILD_ID=//p' /etc/os-release | tr -d '"')
    [ -n "$build" ] || { say "SteamOS: no BUILD_ID in /etc/os-release"; exit 1; }
    if [ -e /run/steamos-atomupd/reboot_for_update ]; then say "SteamOS: an update already waits for a reboot"; exit 1; fi
    # The serial console on grub.cfg $1's kernel lines; prints yes when it had to add it.
    console() {
        ! grep -q 'console=ttyS0' "$1" || return 0
        sed -i -E '/^[[:space:]]*(steamenv_boot[[:space:]]+)?linux[[:space:]]/ s/$/ console=ttyS0,115200/' "$1" &&
            grep -q 'console=ttyS0' "$1" && sync && echo yes
    }
    c=$(console /efi/EFI/steamos/grub.cfg) || { say "slot $slot's grub.cfg has no kernel line"; exit 1; }
    [ -z "$c" ] || step "SteamOS: slot $slot's grub.cfg: the serial console"
    mark=$(echo "$slot" | tr AB ab)
    if [ "$(cat /etc/bko-slot 2>/dev/null)" != "$mark" ]; then
        step "SteamOS: slot $slot's /etc/bko-slot"
        echo "$mark" >/etc/bko-slot || exit 1
    fi
    n=0
    while :; do
        out=$($update check </dev/null 2>&1); rc=$?
        case $rc in 0|7) break ;; esac
        [ $n -lt 10 ] || { printf '%s\n' "$out"; say "steamos-update check failed ($rc)"; exit 1; }
        n=$((n + 1)); say "a download failed: steamos-update check again in 60 s ($n of 10): $(printf '%s\n' "$out" | tail -n 1)"; sleep 60
    done
    if [ $rc -eq 7 ]; then
        say "SteamOS: nothing newer than $build, nothing changed"
        say "steamos: expect $slot $build"
        exit 0
    fi
    new=$(printf '%s\n' "$out" | tail -n 1)
    say "SteamOS: $new offered (slot $slot is $build)"
    if [ "$slot" != B ]; then
        $bootconf set-mode reboot-other || exit 1
        [ "$($bootconf selected-image)" = B ] || { say "SteamOS: slot B isn't what boots next"; exit 1; }
        sync
        step "SteamOS: slot B selected, to update from"
        say "reboot first: slot A is booted, and updates start from slot B"
        exit 4
    fi
    $update </dev/null >/run/bko-update.log 2>&1; rc=$?
    # The progress bar's frames (\r, ESC [K) out.
    LC_ALL=C sed 's/\x1b\[[0-9;?]*[A-Za-z]//g; s/\r*$//; s/.*\r//' /run/bko-update.log | grep -vE '^[[:space:]]*([0-9.]+%.*)?$'
    rm -f /run/bko-update.log
    if [ $rc -ne 0 ]; then
        journalctl -b -q --no-pager -n 40 -u atomupd.service -u rauc.service 2>/dev/null
        say "steamos-update failed ($rc)"
        exit 1
    fi
    new=$(sed -n 's/^\([0-9.]*\)-.*/\1/p' /run/steamos-atomupd/reboot_for_update 2>/dev/null)
    [ -n "$new" ] || { say "steamos-update wrote no reboot_for_update"; exit 1; }
    [ "$($bootconf selected-image)" = "$other" ] || { say "SteamOS: updated, but slot $other isn't what boots next"; exit 1; }
    # (umount -l: a desktop's mount watchers may hold it for a moment)
    d=$(mktemp -d) && mount "$(readlink -f /dev/disk/by-partsets/other/efi)" "$d" || { say "slot $other's efi can't be mounted"; exit 1; }
    console "$d/EFI/steamos/grub.cfg" >/dev/null; rc=$?
    umount "$d" 2>/dev/null || { sync; umount -l "$d"; }
    [ $rc -eq 0 ] || { say "slot $other's grub.cfg has no kernel line"; exit 1; }
    step "SteamOS: slot $other rewritten with $new; slot $slot is $build"
    say "steamos: expect $other $new"
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.snapcore
# Ubuntu Core (uc24, uc24-fde; docs/design/ubuntu-core.md): everything is a
# snap, the kernel (pc-kernel), the base that is / (core24), the gadget (pc)
# and snapd included, and `snap refresh` takes them all in one change.  A
# kernel, base, gadget or snapd refresh needs a reboot: snapd schedules one a
# few minutes out (a shutdown -r +N; under FDE it first reseals the TPM's
# keys for the new boot chain), and completes the change once booted, now
# and then after a second reboot.  So: refresh with --no-wait (it prints the
# change's ID) and wait here while the change runs.  Once it waits for that
# restart (its status Wait, or a shutdown scheduled), say "in-guest:
# snapcore: restart pending ID" and stop: vm-update reboots the guest
# itself, waits across whatever reboots more the change takes until snapd
# has no change in progress, and holds the auto-refreshes again
# (snapcore_settle there).  The scheduled shutdown is looked for first, and
# every snap call in the wait is bounded (timeout 20): snapd, the reboot
# scheduled, stops, and a snap call made then never returns (snapd.socket
# takes the connection, no snapd answers) until the reboot drops the SSH
# (uc24, t2v-20261208T1625-150b).  The auto-refreshes stay held all along
# (make-ubuntu-core.sh held them: one of snapd's own would race this one,
# or change a guest between updates); `snap refresh --hold` with no names
# holds them all for good, and a refresh asked for still runs.  Root's:
# snapd 2.78 lets only root refresh and list changes.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ -f /var/lib/snapd/modeenv ] && grep -qs '^ID=ubuntu-core$' /etc/os-release && has snap; then
    # t2-section: Linux.snapcore
    busy() { timeout 20 snap changes 2>/dev/null | awk 'NR > 1 && $2 ~ /^(Do|Doing|Undo|Undoing|Wait|Hold)$/ { printf "%s:%s ", $1, $2 }'; }
    restart_due() { [ -e /run/systemd/shutdown/scheduled ]; }
    pending() {  # CHANGE: stop here, for vm-update's reboot
        timeout 20 snap refresh --hold >/dev/null 2>&1 || true
        say "snapcore: restart pending $1"
        exit 0
    }
    # A change already under way (an earlier boot's): wait for it first.
    t0=$(date +%s)
    while b=$(busy) && [ -n "$b" ]; do
        case $b in *:Wait*) pending "${b%%:*}" ;; esac
        if restart_due; then pending "${b%%:*}"; fi
        [ $(($(date +%s) - t0)) -lt 1800 ] || { say "snapd still has changes in progress after 30 min: $b"; exit 1; }
        sleep 10
    done
    # The store or its CDN failing in transit (Go's url.Error, METHOD "URL":
    # why; the store's own refusals aren't): run again, up to 10 times 30 s
    # apart, as Linux.apt's snap refresh does.  OUT, the last try's output;
    # each earlier try is one line, its url.Error line (its own lines never
    # reach the log, for GuestTest2's sweep).
    stored() {
        n=0
        while :; do
            out=$("$@" 2>&1); r=$?
            [ $r -ne 0 ] && [ $n -lt 10 ] && why=$(printf '%s\n' "$out" | grep -m1 -E '(Get|Post|Head) "https://[^"]*": ') || break
            n=$((n + 1)); say "the snap store didn't answer: $* again in 30 s ($n of 10): $why"; sleep 30
        done
        return $r
    }
    stored snap refresh --list; rc=$?
    printf '%s\n' "$out"
    if printf '%s\n' "$out" | grep -q 'All snaps up to date'; then
        say "snapd: all snaps up to date, nothing changed"
        exit 0
    fi
    [ $rc -eq 0 ] || { say "snap refresh --list failed ($rc)"; exit 1; }
    stored snap refresh --no-wait || { printf '%s\n' "$out"; say "snap refresh --no-wait failed"; exit 1; }
    id=$out
    case $id in
    '' | *[!0-9]*) printf '%s\n' "$id"; say "snap refresh --no-wait printed no change ID"; exit 1 ;;
    esac
    say "snapcore: refresh change $id"
    t0=$(date +%s)
    while :; do
        if restart_due; then pending "$id"; fi
        st=$(timeout 20 snap changes 2>/dev/null | awk -v id="$id" '$1 == id { print $2 }')
        case $st in
        Done) break ;;
        Error | Undone | Abort) snap tasks "$id" 2>&1 | tail -n 20; say "the refresh (change $id) ended $st"; exit 1 ;;
        Wait) pending "$id" ;;
        esac
        [ $(($(date +%s) - t0)) -lt 7200 ] || { snap tasks "$id" 2>&1 | tail -n 20; say "the refresh (change $id) is still ${st:-unlisted} after 2 h"; exit 1; }
        sleep 10
    done
    snap refresh --hold >/dev/null || { say "snap refresh --hold failed"; exit 1; }
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.sysupdate
# systemd-sysupdate (KDE Linux: kdelinux, docs/design/kde-linux.md; GNOME OS,
# docs/design/gnome-os.md): a whole OS image a version, its transfers in
# sysupdate.d, the unified kernel images (UKIs) that boot each version on the
# ESP.  `updatectl update` downloads the newest version beside the ones kept
# (InstancesMax; the booted one is protected), its UKI with a boot counter,
# which systemd-boot boots at vm-update's clean reboot.  Nothing of the
# running system changes.  Where the versions are (files, partitions) is the
# transfers' business: they are listed by systemd-sysupdate itself.  Says
# "in-guest: sysupdate: newest V": vm-update checks after the reboot that V
# is booted and its UKI blessed (sysupdate_check there).  With nothing newer
# nothing changes: an update with nothing to merge.  No update may run by
# itself meanwhile: the timers (off by the images' presets) are turned off.
# KDE Linux's delta proxy (kde-linux-sysupdated) rebuilds an image from the
# chunks of those here; a failed update is run again without it, a full
# download, as KDE's own update page says to, after a vacuum: sysupdate
# refuses a version that a failed try left half downloaded.  updatectl reads stdin, which
# is this script (sh -s): /dev/null.
# t2-section: prologue
if [ "$(uname)" = Linux ] && has updatectl && grep -qs '^IMAGE_VERSION=' /etc/os-release &&
    grep -qsE '^PathRelativeTo=(boot|esp|xbootldr)' /etc/sysupdate.d/*.transfer /usr/lib/sysupdate.d/*.transfer; then
    # t2-section: Linux.sysupdate
    su=/usr/lib/systemd/systemd-sysupdate
    [ -x $su ] || { say "sysupdate.d's transfers, and no $su"; exit 1; }
    for t in systemd-sysupdate.timer systemd-sysupdate-update.timer systemd-sysupdate-reboot.timer; do
        case $(systemctl is-enabled $t 2>/dev/null) in
        enabled|enabled-runtime)
            step "$t disabled"
            systemctl -q disable --now $t || exit 1
            ;;
        esac
    done
    # The versions installed, newest first, with commas.  list names one that is
    # still being downloaded too (partial, then pending), which an update that
    # was cut off leaves behind: not those.
    installed() {
        o=
        for v in $($su --offline --json=short list </dev/null 2>/dev/null | sed -n 's/.*"all":\[\([^]]*\)\].*/\1/p' | tr -d '" ' | tr , ' '); do
            case $($su --offline --json=short list "$v" </dev/null 2>/dev/null) in
            *'"partial":true'* | *'"pending":true'*) ;;
            *'"installed":true'*) o=$o${o:+,}$v ;;
            esac
        done
        echo "$o"
    }
    was=$(installed)
    [ -n "$was" ] || { say "systemd-sysupdate lists no version installed"; exit 1; }
    # Each try's progress (its lines drawn over and over) down to one of each.
    n=0
    while :; do
        updatectl update </dev/null >/run/bko-sysupdate.log 2>&1; r=$?
        LC_ALL=C sed 's/\x1b\[[0-9;?]*[A-Za-z]//g; s/\r*$//; s/.*\r//' /run/bko-sysupdate.log |
            awk '!/^(-*|[[:space:]]*)$/ && !seen[$0]++' >/run/bko-sysupdate.out
        [ $r -ne 0 ] && [ $n -lt 2 ] || break
        n=$((n + 1)); say "updatectl update failed ($r): again in 60 s ($n of 2): $(tail -n 1 /run/bko-sysupdate.out)"
        if systemctl -q is-active kde-linux-sysupdated.socket; then
            say "kde-linux-sysupdated stopped for this boot: full downloads"
            systemctl stop kde-linux-sysupdated.socket kde-linux-sysupdated.service
        fi
        sleep 60
        # "Update is already acquired and partially installed. Vacuum it to try
        # installing again": the half download goes, nothing booted or whole.
        updatectl vacuum </dev/null >/run/bko-sysupdate.log 2>&1 || { r=$?; say "updatectl vacuum failed ($r): $(tail -n 1 /run/bko-sysupdate.log)"; }
    done
    cat /run/bko-sysupdate.out; rm -f /run/bko-sysupdate.log /run/bko-sysupdate.out
    if [ $r -ne 0 ]; then
        journalctl -b -q --no-pager -n 40 -u systemd-sysupdated.service -u kde-linux-sysupdated.service 2>/dev/null | grep -v ' Got [0-9]*% of '
        say "updatectl update failed ($r)"
        exit 1
    fi
    now=$(installed)
    [ -n "$now" ] || { say "systemd-sysupdate lists no version installed after the update"; exit 1; }
    if [ "$now" = "$was" ]; then
        say "sysupdate: nothing newer than ${now%%,*}, nothing changed"
    else
        step "sysupdate: version ${now%%,*} installed (was $was, now $now)"
    fi
    say "sysupdate: newest ${now%%,*}"
    say "updated"
    exit 0
# t2-section: prologue
fi

# t2-section: Linux.common
# --- Unfreeze -----------------------------------------------------------------------
# Each pin is recognized by its own mark, so an unfrozen guest is left alone.
# t2-section: prologue
if [ "$(uname)" = Linux ]; then
    # t2-section: Linux.common
    . /etc/os-release
    f=/etc/apt/sources.list.d/ubuntu.sources
    if [ -f $f ] && grep -q 'snapshot\.ubuntu\.com' $f; then
        # t2-section: Linux.apt
        # The archive serves the -security suites too.
        step "unfreezing: $f from snapshot.ubuntu.com to archive.ubuntu.com"
        sed -i -E 's#https://snapshot\.ubuntu\.com/ubuntu/[^/ ]+/?#http://archive.ubuntu.com/ubuntu/#' $f
    # t2-section: Linux.common
    fi
    if [ "$ID" = debian ] && has apt-get &&
        ! grep -hqsE '^[[:space:]]*(deb|URIs:)[[:space:]]' /etc/apt/sources.list /etc/apt/sources.list.d/*; then
        # t2-section: Linux.apt
        # Installed from the DVD alone, which the installer then disabled.
        f=/etc/apt/sources.list.d/debian.sources
        step "unfreezing: $f, Debian's mirror and security archive for $VERSION_CODENAME"
        cat >$f <<EOF
Types: deb
URIs: http://deb.debian.org/debian
Suites: $VERSION_CODENAME $VERSION_CODENAME-updates
Components: main non-free-firmware
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg

Types: deb
URIs: http://security.debian.org/debian-security
Suites: $VERSION_CODENAME-security
Components: main non-free-firmware
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg
EOF
    # t2-section: Linux.common
    fi
    if [ "$ID" = devuan ] && [ -n "$VERSION_CODENAME" ] && has apt-get &&
        ! grep -hqsE "^[[:space:]]*(deb|Suites:)[[:space:]].*$VERSION_CODENAME-security" \
            /etc/apt/sources.list /etc/apt/sources.list.d/*; then
        # t2-section: Linux.apt
        # make-debian.sh's Devuan installs have the release's own suite
        # only: no security fixes, no point-release updates.
        f=/etc/apt/sources.list.d/devuan-updates.list
        step "unfreezing: $f, Devuan's $VERSION_CODENAME-security and -updates"
        printf 'deb http://deb.devuan.org/merged %s main\n' \
            $VERSION_CODENAME-security $VERSION_CODENAME-updates >$f || exit 1
    # t2-section: Linux.common
    fi
    f=/etc/pacman.d/mirrorlist
    if [ -f $f ] && grep -q 'archive\.archlinux\.org/repos/' $f; then
        # t2-section: Linux.pacman
        step "unfreezing: $f from Arch's archive to its mirrors"
        echo 'Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch' >$f
    # t2-section: Linux.common
    fi
    if grep -qs '^ID=artix' /etc/os-release && [ -f $f ] && ! grep -q '^Server = .*artix' $f; then
        # t2-section: Linux.pacman
        # Artix's builder once let pacstrap copy the Arch live system's
        # mirror list in (no -M), whose mirrors serve no Artix repository.
        # Artix's own, the file as its artix-mirrorlist package has it,
        # fetched through the mirror the guest was built from.
        step "unfreezing: $f, Artix's mirrors instead of Arch's"
        echo 'Server = https://mirrors.dotsrc.org/artix-linux/repos/$repo/os/$arch' >$f
        pkg=/var/cache/pacman/pkg/$(pacman -Sy >/dev/null && pacman -Sp artix-mirrorlist | sed 's|.*/||')
        pacman -Sw --noconfirm artix-mirrorlist && bsdtar -xOf "$pkg" etc/pacman.d/mirrorlist >$f.new &&
            mv $f.new $f || exit 1
        grep -q '^Server = .*artix' $f || { say "artix-mirrorlist gave no Artix mirrors"; exit 1; }
    # t2-section: Linux.common
    fi
    f=/etc/yum.repos.d/fedora-updates.repo
    if [ -f $f ] && sed -n '/^\[updates\]/,/^\[/p' $f | grep -q '^enabled=0'; then
        # t2-section: Linux.dnf
        step "unfreezing: $f, the updates repository on again"
        sed -i '/^\[updates\]/,/^\[/ s/^enabled=0/enabled=1/' $f
    # t2-section: Linux.common
    fi
    if grep -qs '^baseurl=https://dl\.rockylinux\.org/vault/rocky/' /etc/yum.repos.d/rocky*.repo; then
        # t2-section: Linux.dnf
        step "unfreezing: Rocky's repositories from the vault to the mirrors"
        sed -i -e 's/^#mirrorlist=/mirrorlist=/' \
            -e 's|^baseurl=https://dl\.rockylinux\.org/vault/rocky/[^/]*/|#baseurl=http://dl.rockylinux.org/$contentdir/$releasever/|' \
            /etc/yum.repos.d/rocky*.repo
    # t2-section: Linux.common
    fi
    if grep -qs '^baseurl=https\?://download\.opensuse\.org/history/' /etc/zypp/repos.d/*.repo; then
        # t2-section: Linux.zypper
        step "unfreezing: Tumbleweed's repositories from openSUSE's history to the live ones"
        sed -i -E 's#^baseurl=https?://download\.opensuse\.org/history/[^/]+/#baseurl=http://download.opensuse.org/#' \
            /etc/zypp/repos.d/*.repo
    # t2-section: Linux.common
    fi
    # t2-section: Linux.moss
    # AerynOS's builder pins its repository at one day's tag (version
    # "tag/2026-11-02-unstable-stream"); the live one is the unstable stream.
    # t2-section: Linux.common
    for f in $(grep -lsE '^[[:space:]]*version "tag/' /etc/moss/repo.d/*.kdl /etc/moss/system-model.kdl); do
        # t2-section: Linux.moss
        step "unfreezing: $f from its tag to the unstable stream"
        sed -i -E 's#^([[:space:]]*version )"tag/[^"]*"#\1"stream/unstable"#' "$f"
    # t2-section: Linux.common
    done
    # t2-section: Linux.zypper
    # The DVD it was installed from, which YaST adds as a repository after
    # the profile's own scripts have run: no DVD here, and zypper fails on
    # a repository it can't reach.
    # t2-section: Linux.common
    for f in $(grep -lsE '^baseurl=(cd|dvd):' /etc/zypp/repos.d/*.repo); do
        # t2-section: Linux.zypper
        step "dropping the install DVD's repository ($(basename "$f"))"
        rm -f "$f"
    # t2-section: Linux.common
    done
# t2-section: prologue
fi

# --- Room ---------------------------------------------------------------------------
# NILFS2 (zorin18's root) keeps what is deleted or overwritten, in its
# checkpoints, until its cleaner reclaims it, an hour later by default: an
# update would fill the disk with the files it replaced.  So reclaim runs the
# cleaner at once (no protection period) and waits for it.  But only while
# nothing else writes: the cleaner running beside a big apt run broke the
# file system (a bad DAT b-tree node, then read-only).  In between, it's
# suspended.  update-initramfs's "/sbin/fsck.nilfs2 doesn't exist" is
# harmless: nilfs-tools has no fsck (NILFS2 recovers from its log at mount),
# and fstab's pass for / is 0.
nilfs=
reclaim() { :; }
if [ "$(uname)" = Linux ] && [ "$(findmnt -no FSTYPE / 2>/dev/null)" = nilfs2 ] && has nilfs-clean; then
    # t2-section: Linux.common
    nilfs=$(findmnt -no SOURCE /)
    # journald off /var/log/journal for the rest of this boot, onto /run
    # (vm-update reads the run's journal before the reboot, /run's too).
    # After a cleaner run, what journald writes to its open system.journal
    # never reaches the disk, though files written and synced do: a clean
    # reboot then finds that file ONLINE ("corrupted or uncleanly shut
    # down") with the rest of the boot's entries gone.  Closed first, the
    # file stays clean (zorin18, GuestTest2 t2v-20261118T0027-d7c8 and
    # throwaway boots on Chopin, 2026-11-18).
    ! has journalctl || journalctl --relinquish-var >/dev/null 2>&1 || :
    reclaim() {
        sync
        nilfs-clean -r "$nilfs" && nilfs-clean -p 0 "$nilfs" || { say "nilfs-clean failed"; exit 1; }
        # Until 10 s free up less than 64 MiB, after 30 s at least (the
        # oldest segments, cleaned first, may hold little to free), and for
        # 5 minutes at most.
        now=$(df -Pk / | awk 'NR == 2 { print $4 }') i=0
        while [ $i -lt 30 ]; do
            sleep 10; i=$((i + 1))
            prev=$now now=$(df -Pk / | awk 'NR == 2 { print $4 }')
            [ $i -lt 3 ] || [ $((now - prev)) -ge 65536 ] || break
        done
        nilfs-clean -s "$nilfs" || { say "could not suspend NILFS's cleaner"; exit 1; }
        nilfs_ok
        say "NILFS: $((now / 1024)) MiB free"
    }
    nilfs_ok() {
        if dmesg | grep -q 'NILFS error'; then
            say "NILFS reported errors:"; dmesg | grep 'NILFS' | tail -5; exit 1
        fi
    }
    reclaim
# t2-section: prologue
fi
# t2-section: Linux.common
# Omarchy's installer keeps a read-only snapshot of the fresh install,
# @factory (for its factory reset), beside @ at the btrfs top level, outside
# the mounted tree.  It holds on to every file an update replaces: on
# omarchy's 14 GiB btrfs, update 1 ran out of room in the middle of a kernel.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ "$(findmnt -no FSTYPE / 2>/dev/null)" = btrfs ] && has btrfs; then
    # t2-section: Linux.common
    top=$(mktemp -d)
    if mount -o subvolid=5 "$(findmnt -nvo SOURCE /)" "$top"; then
        if [ -d "$top/@factory" ]; then
            step "deleting the installer's read-only @factory snapshot"
            btrfs subvolume delete "$top/@factory" || { umount "$top"; exit 1; }
        fi
        umount "$top"
    fi
    rmdir "$top"
# t2-section: prologue
fi
# t2-section: Linux.common
# Ubuntu's guided ZFS install (Subiquity: bpool holds /boot) leaves no
# /etc/zfs/zfs-list.cache, so systemd has no mount unit for /boot, and
# mounts the ESP's /boot/efi first: zfs-mount.service then mounts bpool's
# /boot over it (ubuntu26-zfs, 2026-11-07: /boot/efi showed bpool's empty
# directory), and a grub or shim update would miss the real ESP.  The cache
# zed's zfs-list-cacher keeps (the OpenZFS root-on-ZFS guides' setup) gives
# zfs-mount-generator what it needs to make one, and boot-efi.mount is
# ordered after it.  It's written here as the cacher would; zed keeps it
# current.  And for this boot, /boot/efi is mounted again, over /boot.
# t2-section: prologue
if [ "$(uname)" = Linux ] && [ -d /run/systemd/system ] && [ "$(findmnt -no FSTYPE /boot 2>/dev/null)" = zfs ] &&
    [ ! -d /etc/zfs/zfs-list.cache ] && [ -f /etc/zfs/zed.d/history_event-zfs-list-cacher.sh ]; then
    # t2-section: Linux.common
    step "ZFS: listing the pools' file systems in /etc/zfs/zfs-list.cache, for /boot's mount unit"
    props=$(sed -n '/^PROPS="/,/"$/p' /etc/zfs/zed.d/history_event-zfs-list-cacher.sh | tr -d '\\\n' |
        sed 's/^PROPS="//; s/"$//')
    case $props in name,mountpoint,*) ;; *) say "can't read zfs-list-cacher's PROPS"; exit 1 ;; esac
    mkdir -p /etc/zfs/zfs-list.cache || exit 1
    for p in $(zpool list -H -o name); do
        zfs list -H -t filesystem -o "$props" -r "$p" >"/etc/zfs/zfs-list.cache/$p" || exit 1
    done
    if findmnt -n /boot/efi >/dev/null && [ ! -d /boot/efi/EFI ]; then
        b=$(findmnt -no SOURCE /boot)
        umount /boot && umount /boot/efi && zfs mount "$b" && mount /boot/efi && [ -d /boot/efi/EFI ] ||
            { say "could not mount /boot/efi again, over /boot"; exit 1; }
        say "/boot/efi mounted again, over /boot"
    fi
# t2-section: prologue
fi

case $(uname) in
Linux)
    # t2-section: Linux.apt
    # With dpkg-query: BigLinux's apt-get (and apt) only point the user at
    # pamac, and it has a dpkg too, but no dpkg-query.
    # t2-section: Linux.common
    if has apt-get && has dpkg-query; then
        # t2-section: Linux.apt
        export DEBIAN_FRONTEND=noninteractive
        # The guest's own apt jobs (apt-daily, unattended-upgrades, PackageKit)
        # often start at boot, and would take apt's locks between our steps:
        # stop them for this boot (runtime state only, in /run).  Then wait
        # for any still holding a lock: DPkg::Lock::Timeout covers dpkg's
        # lock, not the lists'.
        # Pop!_OS's two updaters run apt-get update too: pop-system-updater
        # at boot, and pop-upgrade's daemon when root's ssh login starts its
        # user units (pop-upgrade-notify's "pop-upgrade release check" a
        # minute on, and the updater's session half asks over D-Bus).  The
        # second took the lists' lock from apt-get clean (pop24, GuestTest2
        # t2v-20261118T1426-76be attempt 1): masked, D-Bus can't start them
        # again.  The updater's KillMode=process leaves a running apt-get
        # to finish; the update below waits it out.
        if [ -d /run/systemd/system ]; then
            systemctl mask --runtime --now packagekit.service >/dev/null 2>&1
            if has pop-system-updater || has pop-upgrade; then
                systemctl mask --runtime --now com.system76.SystemUpdater.service pop-upgrade.service >/dev/null 2>&1
            fi
            # apt's timers first; a run they already started is left to end,
            # 15 min at most: both services are oneshots, and one stop kills
            # fails "with result 'signal'" in the guest's journal (apt-daily,
            # the timer's catch-up at boot, killed the second this script
            # started: ubuntu24-luks, GuestTest2 t2v-20261208T0611-2f86).  A
            # oneshot is "activating" while it runs.  Then the services are
            # stopped: a no-op once they ended (a queued start is cancelled),
            # and as before for one still running.
            systemctl stop apt-daily.timer apt-daily-upgrade.timer >/dev/null 2>&1
            w=0
            while [ $w -lt 900 ] && systemctl is-active apt-daily.service apt-daily-upgrade.service 2>/dev/null |
                grep -qxE 'active|activating|deactivating|reloading'; do
                sleep 5; w=$((w + 5))
            done
            systemctl stop apt-daily.service apt-daily-upgrade.service >/dev/null 2>&1
        fi
        # Pop!_OS: systemd-boot's menu has kernelstub's two entries, the
        # newest kernel (Pop_OS-current) and the one before (Pop_OS-oldkern),
        # but make-from-live.sh once left loader.conf without a default, and
        # systemd-boot then takes the last by name: oldkern.  Its kernel is
        # the one an update's autoremove purges the modules of, so the reboot
        # after one stopped in emergency mode (no FAT charset for /boot/efi).
        l=/boot/efi/loader/loader.conf
        if [ -f /etc/kernelstub/configuration ] && [ -f $l ] &&
            ! grep -qE '^[[:space:]]*default[[:space:]]' $l; then
            step "boot menu: Pop_OS-current by default"
            echo "default Pop_OS-current" >>$l || exit 1
        fi
        # Kexec handover (KHO), on by default in Ubuntu 26.04's 7.0 kernel
        # (CONFIG_KEXEC_HANDOVER_ENABLE_DEFAULT=y), reserves a scratch area
        # at boot that only movable pages may use.  On a 2 GiB guest, when
        # the reservation succeeds (on some boots, not others), that is
        # 1.28 GB, and the kernel keeps ~450 MB: ubuntu26-zfs's ARC, which
        # isn't movable, starved it during an update, kswapd0 failing page
        # allocations with all its free memory free_cma (GuestTest2
        # t2v-20261118T0027-d7c8).  Nothing here kexecs, so kho=off, added
        # the way kdump-tools.cfg adds crashkernel= (GRUB's drop-ins; this
        # update-grub writes it, the next boot boots with it).  Under ZFS the
        # update can't run on this boot: ubuntu26-zfs hung (SSH gone, no
        # console output) at the end of an update on a boot whose scratch
        # reservation had succeeded ("Memory: 190160K/2008888K available",
        # GuestTest2 t2v-20261118T0617-4a11, attempt 1 on choubox).  So
        # exit 4 with "reboot first": vm-update reboots the guest and runs
        # this script again, which then finds bko-kho.cfg and goes on.
        # Proxmox VE's kernel is Ubuntu's, KHO and all, but on a ZFS root
        # booted by UEFI without Secure Boot it starts through systemd-boot,
        # whose entries proxmox-boot-tool writes with /etc/kernel/cmdline's
        # one line: GRUB's drop-in changed nothing there, and proxmox9 went
        # on updating with the scratch area reserved after its "reboot
        # first" ("Memory: 1225704K/2090728K available", 857 MB reserved;
        # 1885596K and 197 MB with kho=off).  So that line gets kho=off too,
        # and the ESPs their entries again (proxmox-boot-tool refresh).
        kho=
        if grep -qs '^CONFIG_KEXEC_HANDOVER_ENABLE_DEFAULT=y' "/boot/config-$(uname -r)" &&
            ! grep -qw 'kho=off' /proc/cmdline && [ -f /etc/default/grub ] && has update-grub &&
            [ ! -f /etc/default/grub.d/bko-kho.cfg ]; then
            step "kernel command line: kho=off (kexec handover's scratch area took most of RAM)"
            mkdir -p /etc/default/grub.d &&
                echo 'GRUB_CMDLINE_LINUX_DEFAULT="$GRUB_CMDLINE_LINUX_DEFAULT kho=off"' >/etc/default/grub.d/bko-kho.cfg &&
                update-grub || exit 1
            kho=new
        fi
        if grep -qs '^CONFIG_KEXEC_HANDOVER_ENABLE_DEFAULT=y' "/boot/config-$(uname -r)" &&
            ! grep -qw 'kho=off' /proc/cmdline && has proxmox-boot-tool && [ -s /etc/kernel/proxmox-boot-uuids ] &&
            [ -s /etc/kernel/cmdline ] && ! grep -qw 'kho=off' /etc/kernel/cmdline; then
            step "kernel command line: kho=off in /etc/kernel/cmdline too (proxmox-boot-tool's systemd-boot entries)"
            sed '1s/[[:space:]]*$/ kho=off/' /etc/kernel/cmdline >/etc/kernel/cmdline.bko &&
                grep -qw 'kho=off' /etc/kernel/cmdline.bko && mv /etc/kernel/cmdline.bko /etc/kernel/cmdline &&
                proxmox-boot-tool refresh || exit 1
            kho=new
        fi
        if [ -n "$kho" ] && [ -d /sys/module/zfs ]; then
            say "reboot first: kho=off, before ZFS's ARC runs the update short of kernel memory"
            exit 4
        fi
        # Proxmox VE: watchdog-mux (a static unit that pve-ha-lrm and
        # pve-ha-crm want) arms the kernel's software watchdog at boot, HA in
        # use or not, with a 10 s timeout, and feeds it once a second.  When
        # it doesn't get to run for 10 s, softdog resets the machine there and
        # then, with no line on the console: proxmox9 was reset in the
        # update's last step, pve-ha-manager's triggers (they restart the two
        # HA daemons, 240 MB each at their peak, on a 2 GiB guest with no
        # swap, short of memory as above): SSH "closed by remote host", the
        # console's next line the firmware's, the journal's file "uncleanly
        # shut down" (GuestTest2 t2v-20261123T1729-550e, attempt 1 on czerny;
        # a watchdog-mux held with kill -STOP in a throwaway boot gave the
        # same reset 10 s on).  A test VM on a busy host, in the middle of an
        # upgrade, can't promise it those 10 s.  Stopped with no HA client
        # (/run/watchdog-mux.active, its own note of one: none on a guest
        # with no HA resource), it disarms the watchdog as it goes; masked
        # for this boot (in /run), the upgrade's restarts of the HA daemons
        # don't start it again.  The reboot after the update starts it as
        # ever.
        if [ -d /run/systemd/system ] && [ -x /usr/sbin/watchdog-mux ] && [ ! -e /run/watchdog-mux.active ] &&
            systemctl -q is-active watchdog-mux.service; then
            systemctl mask --runtime --now watchdog-mux.service >/dev/null 2>&1
            for w in /sys/class/watchdog/watchdog*/state; do
                if [ -f "$w" ] && [ "$(cat "$w")" = active ]; then
                    say "warning: ${w%/state} is still armed after watchdog-mux was stopped"
                fi
            done
        fi
        # snapd (Ubuntu): the image's refresh hold has lapsed and it has never
        # refreshed, so the upgrade's new snapd (its postinst restarts it)
        # starts an auto-refresh at once, and the reboot stopped that in
        # mid-change: its "Start snap services" task waits on a systemctl
        # that a shutdown never answers, and systemd killed snapd after 90 s
        # (ubuntu26-uefi, t2v-20261118T0027-d7c8; reproduced on its overlay,
        # hwctl's refresh).  So auto-refreshes are held for good, as
        # make-ubuntu-core.sh holds them (they would change a guest between
        # updates too), and the snaps refresh after apt instead, by hand, the
        # hold notwithstanding.  Only where snapd answers.
        snapd=
        if has snap && [ -f /var/lib/snapd/state.json ] && snap changes >/dev/null 2>&1; then
            snapd=yes
            snap_settle() {
                t0=$(date +%s)
                while b=$(snap changes 2>/dev/null | awk 'NR > 1 && $2 ~ /^(Do|Doing|Undo|Undoing|Wait)$/ { printf "%s:%s ", $1, $2 }'); [ -n "$b" ]; do
                    [ $(($(date +%s) - t0)) -lt 1800 ] || { say "snapd still has changes in progress after 30 min: $b"; exit 1; }
                    sleep 5
                done
            }
            snap_settle
            if ! snap refresh --time 2>/dev/null | grep -q '^hold: *forever'; then
                step "snapd: auto-refreshes held (the snaps refresh with each update instead)"
                snap refresh --hold >/dev/null || { say "snap refresh --hold failed"; exit 1; }
            fi
        fi
        # Error-Mode=any: a repository that failed to download is an error
        # (to retry), not a warning that leaves the old lists in place.
        apt="apt-get -y -o DPkg::Lock::Timeout=900 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold"
        # PackageKit's apt hook asks it over D-Bus to reload after every
        # change, and with it masked above it fails loudly each time ("Unit
        # packagekit.service is masked"): apt runs here with a copy of the
        # guest's apt.conf.d less that hook (in /run, gone at the reboot).
        # Only APT_CONFIG's file is read before the parts directory, so
        # that's where it is named (-o comes too late).
        # AnduinOS's snapshot manager takes a Btrfs snapshot before every dpkg
        # run (its Pre-Invoke hook, above a 40 GiB free-space floor): the
        # image keeps the installer's baselines only (docs/design/anduinos.md,
        # Decision 5), so its hook goes from that copy too, its
        # NeverAutoRemove line kept.
        # PikaOS's pikman-update-manager 1.3.2 has a Post-Invoke hook that
        # only tells its own window, over a socket in /tmp, that packages
        # changed.  Its 4.4 is an empty transitional package: dpkg deletes the
        # hook's script and its apt.conf.d file, but the apt that runs dpkg
        # read that file before, calls the missing script and fails with
        # every package installed (pikaos4 and pikaos4-luks, GuestTest2
        # t2v-20261227T2020-69ee).  A user's next apt works; ours would read
        # the hook in the copy again.  So on PikaOS it goes from the copy.
        sm=90-anduinos-btrfs-snapshots-manager
        pm=99dpkgpikmanreload
        grep -qs '^ID=pika$' /etc/os-release && [ -f /etc/apt/apt.conf.d/$pm ] || pm=
        if [ -f /etc/apt/apt.conf.d/20packagekit ] || [ -f /etc/apt/apt.conf.d/$sm ] || [ -n "$pm" ]; then
            rm -rf /run/bko-apt.conf.d && cp -a /etc/apt/apt.conf.d /run/bko-apt.conf.d &&
                rm -f /run/bko-apt.conf.d/20packagekit &&
                echo 'Dir::Etc::parts "/run/bko-apt.conf.d";' >/run/bko-apt.conf || exit 1
            if [ -f /run/bko-apt.conf.d/$sm ]; then
                grep -v 'Invoke' /etc/apt/apt.conf.d/$sm >/run/bko-apt.conf.d/$sm || exit 1
                say "apt runs without the snapshot manager's pre- and post-dpkg hooks"
            fi
            if [ -n "$pm" ]; then
                rm -f /run/bko-apt.conf.d/$pm || exit 1
                say "apt runs without pikman-update-manager's post-dpkg hook"
            fi
            export APT_CONFIG=/run/bko-apt.conf
        fi
        # Up to 60 times 15 s apart.  Each try's output goes to /run first,
        # and only the try that worked is printed, its stdout and stderr as
        # apt-get wrote them: a failed try is one line, its first E: line
        # (or its first Err: line and the reason under it), so a mirror's
        # passing 502s don't stay in the log for GuestTest2's sweep
        # (neon24's archive.neon.kde.org, three tries, 2026-11-20).  The
        # last failure's output is printed whole, ending the log, for
        # GuestTest2's flake rules to read.
        tries=0
        until $apt -o APT::Update::Error-Mode=any update >/run/bko-update.out 2>/run/bko-update.err; do
            tries=$((tries + 1))
            if [ $tries -ge 60 ]; then
                cat /run/bko-update.out; cat /run/bko-update.err >&2
                rm -f /run/bko-update.out /run/bko-update.err; exit 1
            fi
            why=$(cat /run/bko-update.out /run/bko-update.err | grep -m1 '^E: ') ||
                why=$(cat /run/bko-update.out /run/bko-update.err | grep -m1 -A1 '^Err:' | tr -s ' \n' '  ' | sed 's/ *$//')
            say "apt-get update failed (try $tries of 60): ${why:-no E: or Err: line}"
            sleep 15
        done
        cat /run/bko-update.out; cat /run/bko-update.err >&2
        rm -f /run/bko-update.out /run/bko-update.err
        # fetched CMD...: an apt-get that downloads, run again while it fails
        # at a download, up to 10 times 30 s apart (Launchpad's PPAs answered
        # every few requests with a 503 for over an hour on 2026-11-17, and
        # apt's own three tries came too close together).  apt stops before
        # dpkg runs when it can't fetch everything, and what it did fetch
        # stays in its cache for the next try.  The same for the lists' or
        # the archives' lock held by an apt of the guest's own:
        # DPkg::Lock::Timeout waits for dpkg's lock only, and apt-get clean
        # takes both of the others.  Each try's output goes to /run first, as
        # apt-get update's above: a try tried again is one line, its first
        # E: line that made it so, and the last try's output is printed
        # whole, a last failure's ending the log for GuestTest2's flake rules.
        fetched() {
            n=0
            while :; do
                "$@" >/run/bko-fetch.log 2>&1; r=$?
                [ "$r" -ne 0 ] && [ $n -lt 10 ] || break
                if why=$(grep -m1 '^E: Failed to fetch ' /run/bko-fetch.log); then
                    n=$((n + 1)); say "a download failed: apt-get again in 30 s ($n of 10): $why"
                elif why=$(grep -m1 -E '^E: Could not get lock /var/(lib/apt/lists|cache/apt/archives)/lock' /run/bko-fetch.log); then
                    n=$((n + 1)); say "another apt holds apt's lock: apt-get again in 30 s ($n of 10): $why"
                else
                    break
                fi
                sleep 30
            done
            cat /run/bko-fetch.log; rm -f /run/bko-fetch.log
            return "$r"
        }
        # deps_first PKG...: the packages again, each after those of them it
        # depends on (its candidate's Depends and Pre-Depends, as apt-cache
        # lists them; a cycle is cut where it closes).  The batches below go
        # in this order, so no package is set up before the newer library it
        # was built against: on pikaos4 and pikaos4-luks (2026-11-18)
        # libglib2.0-0t64 2.90.0 came in a batch before libpcre2-8-0 10.48
        # (its Depends asks for >= 10.22 only), and every glib program run
        # until libpcre2's batch warned that the old libpcre2-8.so.0 had "no
        # version information available".  A package apt-cache doesn't list
        # keeps its place.
        deps_first() {
            [ $# -gt 0 ] || return 0
            apt-cache depends --important "$@" 2>/dev/null | awk -v want="$*" '
                function visit(p,   i, n, d) {
                    if (p in done) return
                    done[p] = 1
                    n = split(deps[p], d, " ")
                    for (i = 1; i <= n; i++) if (d[i] in up) visit(d[i])
                    print p
                }
                BEGIN { nw = split(want, w, " "); for (i = 1; i <= nw; i++) up[w[i]] = 1 }
                /^[^ ]/ { cur = $1; sub(/:.*/, "", cur); next }
                $1 ~ /^\|?(Pre)?Depends:$/ && $2 !~ /^</ { d = $2; sub(/:.*/, "", d); deps[cur] = deps[cur] " " d }
                END { for (i = 1; i <= nw; i++) visit(w[i]) }'
        }
        # A batch can make apt install what the whole upgrade wouldn't:
        # dbus-user-session depends on "dbus-daemon (= its own version) |
        # dbus-broker", and a batch with the new dbus-daemon but not the new
        # dbus-user-session brought in dbus-broker, the other system bus,
        # whose reloads then failed until the reboot (ubuntu26-raid, GuestTest2
        # t2v-20261227T2020-69ee).  So:
        # dist_sim: the packages a dist-upgrade would newly install, simulated
        # before the first batch, in /run/bko-dist.new (no file: apt couldn't
        # say, and the batches go as they are).
        # leave_out PKG...: sets $out to the others that this batch would newly
        # install, each as apt's "NAME-" (don't install it); empty unless a
        # simulation with them left out works, installs nothing else that the
        # dist-upgrade wouldn't, and removes no more than the batch as it is.
        sim_new() { sed -n 's/^Inst \([^ ]*\) (.*/\1/p' "$1" | LC_ALL=C sort -u; }
        sim_gone() { sed -n 's/^Remv \([^ ]*\) .*/\1/p' "$1" | LC_ALL=C sort -u; }
        dist_sim() {
            rm -f /run/bko-dist.new
            $apt -s dist-upgrade >/run/bko-dist.sim 2>/dev/null || return 0
            sim_new /run/bko-dist.sim >/run/bko-dist.new
        }
        leave_out() {
            out=
            [ -f /run/bko-dist.new ] || return 0
            $apt -s install --only-upgrade "$@" >/run/bko-batch.sim 2>/dev/null || return 0
            x=$(sim_new /run/bko-batch.sim | grep -vxF -f /run/bko-dist.new) || return 0
            y=$(echo "$x" | sed 's/$/-/')
            if $apt -s install --only-upgrade "$@" $y >/run/bko-out.sim 2>/dev/null &&
                ! sim_new /run/bko-out.sim | grep -qvxF -f /run/bko-dist.new &&
                [ "$(sim_gone /run/bko-out.sim)" = "$(sim_gone /run/bko-batch.sim)" ]; then
                out=$y
                say "this batch leaves out what the whole upgrade wouldn't install:" $x
            else
                say "this batch installs what the whole upgrade wouldn't:" $x
            fi
        }
        # In batches, the downloads deleted after each: a desktop guest's
        # 16 GB disk hasn't room for all of a big update's packages at once
        # beside their unpacked files.  dist-upgrade does the rest (packages
        # that replace others).
        # snapd's postinst runs setcap on snap-confine unconditionally, which
        # fails on NILFS2: no xattrs, so no file capabilities.  Its
        # snap-confine stays without them, as make-from-live.sh built it, and
        # no snaps are installed.  So dpkg finds a setcap first that lets a
        # failure on snap-confine pass, and snapd takes its security updates
        # (older images held it instead).  Only snap-confine's: other
        # packages fall back on their own when setcap fails
        # (libgstreamer1.0-0's gst-ptp-helper and mtr-tiny's mtr-packet to
        # setuid), and a setcap that let any NILFS2 file pass made their
        # postinsts skip it (zorin18, GuestTest2 t2v-20261118T2305-edbb:
        # "Setcap worked! gst-ptp-helper is not suid!").  apt runs dpkg with
        # PATH set to DPkg::Path (default /usr/sbin:/usr/bin:/sbin:/bin), so
        # that's where it goes; dpkg passes PATH on to the maintainer scripts.
        bkobin=
        apt0=$apt
        if [ -n "$nilfs" ] && dpkg -s snapd >/dev/null 2>&1; then
            if apt-mark showhold | grep -qx snapd; then
                apt-mark unhold snapd >/dev/null || exit 1
                step "snapd unheld: setcap's failure on NILFS2 passes instead"
            fi
            real=
            for f in /usr/sbin/setcap /sbin/setcap; do [ -x $f ] && { real=$f; break; }; done
            if [ -n "$real" ]; then
                dp= && eval "$(apt-config shell dp DPkg::Path)"
                bkobin=$(mktemp -d) || exit 1
                trap '[ -z "$bkobin" ] || rm -rf "$bkobin"' EXIT
                trap 'exit 1' HUP INT TERM
                # setcap [-q] [-v] [-n ROOTID] then CAPS FILE pairs (CAPS may
                # be - for stdin, or -r): a failure passes only when every
                # FILE is snapd's snap-confine, on NILFS2; any other keeps
                # setcap's own exit status.
                { echo '#!/bin/sh'; echo "real=$real"; cat <<'EOF'
"$real" "$@" && exit 0
s=$? files=
sc=$(readlink -f /usr/lib/snapd/snap-confine)
while [ $# -gt 0 ]; do
    case $1 in
    -q | -v) shift ;;
    -n) [ $# -ge 2 ] || exit $s; shift 2 ;;
    *)
        [ $# -ge 2 ] && [ -e "$2" ] && [ "$(readlink -f "$2")" = "$sc" ] &&
            [ "$(findmnt -no FSTYPE -T "$2" 2>/dev/null)" = nilfs2 ] || exit $s
        files="$files $2"; shift 2 ;;
    esac
done
[ -n "$files" ] || exit $s
echo "bko: setcap skipped on NILFS2 (no xattrs):$files" >&2
EOF
                } >"$bkobin/setcap" && chmod 755 "$bkobin/setcap" || exit 1
                apt="$apt -o DPkg::Path=$bkobin:${dp:-$PATH}"
            fi
        fi
        # KDE neon pins its own ubuntu-release-upgrader and base-files to its
        # archive (Pin-Priority 1100, /etc/apt/preferences.d/*neon*), so where
        # the image holds Ubuntu's newer build apt's candidate is neon's, an
        # upgrade that is a downgrade, as neon means it.  apt=$apt0 below
        # drops the option again.
        if grep -qs '^ID=neon$' /etc/os-release; then apt="$apt --allow-downgrades"; fi
        # TRIM while dpkg unpacks: vm-update's overlay (vm-run --ram --discard,
        # in the host's RAM disk) keeps every block the guest writes until a
        # TRIM hands it back, and trim.sh's comes only after the reboot.  On a
        # root without online discard each download and each file a package
        # replaced stayed there: elementary8's 445 upgrades, which grew / by a
        # few MiB, peaked at 6.5 GiB (2026-11-17).  So fstrim every 30 s
        # until the upgrade is done (or this script has gone): beside writes
        # it is safe, as the weekly fstrim.timer is.  Not on NILFS2, whose
        # cleaner reclaim runs between batches instead.  A LUKS volume opened
        # without discards (elementary8-luks's, it seems) passes none on, and
        # fstrim fails there, quietly: its overlay still holds every block.
        trimmer=
        if [ -z "$nilfs" ] && has fstrim; then
            ( while sleep 30 && kill -0 $$ 2>/dev/null; do fstrim -a >/dev/null 2>&1; done ) </dev/null >/dev/null 2>&1 &
            trimmer=$!
        fi
        # elementary OS ships its apps as system flatpaks, each behind a stub
        # deb (org.gnome.epiphany, io.elementary.camera, ...) whose prerm
        # removes the flatpak and whose postinst installs it again, "|| true".
        # Upgrading the stubs moved every app to a new runtime
        # (io.elementary.Platform 8.2 -> 9.1, 1.2 GB) while the old one stayed
        # (flatpak remove keeps runtimes), all in the same apt run as the HWE
        # kernel and the split linux-firmware (865 MB of archives): elementary8's
        # 11.4 GiB root, 3.2 GiB free, filled, and Epiphany's postinst failed
        # ("Not enough disk space"), left uninstalled (GuestTest2
        # t2v-20261118T0027-d7c8).  So the flatpaks are updated first and the
        # runtimes nothing uses any more removed (1.1 GB back, measured on an
        # overlay of elementary8 on 2026-11-18): the stubs' postinsts then find
        # their app's runtime there.  GL.default//24.08 stays: the epiphany
        # stub installs it by name, which pins it.
        if grep -qs '^ID=elementary$' /etc/os-release && has flatpak; then
            fl0=$(flatpak list --system --columns=ref,active 2>/dev/null)
            # Each try's output goes to /run first: a failed try is one line,
            # its first error: line, and the last try's is printed whole,
            # stdout and stderr as flatpak wrote them (as apt-get update's).
            n=0
            until flatpak update --system --noninteractive -y >/run/bko-flatpak.out 2>/run/bko-flatpak.err; do
                n=$((n + 1))
                if [ $n -ge 10 ]; then
                    cat /run/bko-flatpak.out; cat /run/bko-flatpak.err >&2
                    rm -f /run/bko-flatpak.out /run/bko-flatpak.err; say "flatpak update failed"; exit 1
                fi
                why=$(cat /run/bko-flatpak.out /run/bko-flatpak.err | grep -m1 -i '^error: ' | tr -d '\r')
                say "flatpak update failed: again in 30 s ($n of 10): ${why:-no error: line}"; sleep 30
            done
            cat /run/bko-flatpak.out; cat /run/bko-flatpak.err >&2
            rm -f /run/bko-flatpak.out /run/bko-flatpak.err
            flatpak uninstall --system --unused --noninteractive -y || { say "flatpak uninstall --unused failed"; exit 1; }
            [ "$(flatpak list --system --columns=ref,active 2>/dev/null)" = "$fl0" ] ||
                step "flatpaks updated, unused runtimes removed"
        fi
        # grub-pc's postinst installs GRUB on the disks debconf's
        # grub-pc/install_devices names; with none named (and the empty
        # answer not confirmed, grub-pc/install_devices_empty), it asks, and
        # under DEBIAN_FRONTEND=noninteractive fails the upgrade instead:
        # "You must correct your GRUB install devices before proceeding"
        # (mx25, grub-pc 2.12-9+deb13u4, GuestTest2 t2v-20261121T1316-3466).
        # make-from-live.sh's BIOS guests (mint22, zorin18, mx25) have it
        # empty, as their installers leave it (they run grub-install
        # themselves), and bko-holt reads that case (the disk whose MBR holds
        # GRUB), so the image keeps it: for the upgrade only, debconf names
        # the disk a user would pick there, the one under /boot/grub's file
        # system whose first sector is GRUB's boot.img (as Linux.pacman's
        # GRUB finds it), and the postinst installs the new GRUB on it, as it
        # does on debian13.  The empty answer goes back after the upgrade.
        # Only when the upgrade takes a new grub-pc: nothing else runs that
        # postinst.
        # grubpc_q QUESTION: debconf's "0 VALUE" for it.
        grubpc_q() { echo "get $1" | debconf-communicate grub-pc 2>/dev/null; }
        grubpc_dev=
        if [ ! -d /sys/firmware/efi ] && [ -d /boot/grub/i386-pc ] &&
            apt list --upgradable 2>/dev/null | grep -q '^grub-pc/' &&
            v=$(grubpc_q grub-pc/install_devices) && [ "${v% }" = 0 ] && [ "$(grubpc_q grub-pc/install_devices_empty)" != "0 true" ]; then
            gs=$(findmnt -no SOURCE -T /boot/grub 2>/dev/null | sed 's/\[.*//')
            gd=$(lsblk -lnps -o NAME,TYPE "$gs" 2>/dev/null | awk '$2 == "disk" { print $1 }' | sort -u)
            if [ -n "$gd" ] && [ "$(echo "$gd" | wc -l)" -eq 1 ] && head -c 512 "$gd" | grep -aq GRUB; then
                grubpc_dev=$gd
                echo "grub-pc grub-pc/install_devices multiselect $grubpc_dev" | debconf-set-selections || exit 1
                say "grub-pc's install device for this update: $grubpc_dev (debconf names none)"
            else
                say "warning: debconf names no install device for grub-pc, and no one disk under /boot/grub's file system ($gs) starts with GRUB's boot code: $(echo ${gd:-none})"
            fi
        fi
        apt-mark showhold >/run/bko-held || exit 1
        set -- $(apt list --upgradable 2>/dev/null | sed -n 's|/.*||p' | grep -vxF -f /run/bko-held)
        order=$(deps_first "$@"); [ -z "$order" ] || set -- $order
        dist_sim
        while [ $# -gt 0 ]; do
            batch=
            while [ $# -gt 0 ] && [ $(echo $batch | wc -w) -lt 40 ]; do batch="$batch $1"; shift; done
            leave_out $batch
            fetched $apt install --only-upgrade $batch $out && fetched $apt clean || exit 1
            reclaim
        done
        fetched $apt dist-upgrade && $apt autoremove --purge && fetched $apt clean || exit 1
        if [ -n "$grubpc_dev" ]; then
            echo "grub-pc grub-pc/install_devices multiselect" | debconf-set-selections || exit 1
        fi
        if [ -n "$snapd" ]; then
            snap_settle
            # Run again while the store or its CDN fails in transit, up to 10
            # times 30 s apart: a POST to api.snapcraft.io that timed out, a
            # download's connection reset (ubuntu26-zfs and ubuntu26-raid,
            # GuestTest2 t2v-20261118T1426-76be attempt 1).  snap prints
            # those as Go's url.Error, METHOD "URL": why; the store's own
            # refusals aren't.  A snap whose lane did refresh keeps it, so
            # every try's output counts for the step line.  A try tried again
            # is one line, its url.Error line, its own lines never reaching
            # the log (GuestTest2's sweep, as apt-get update's above); the
            # last try's output is printed whole.
            all= n=0
            until out=$(snap refresh 2>&1); do
                all="$all$out
"
                if [ $n -lt 10 ] && why=$(printf '%s\n' "$out" | grep -m1 -E '(Get|Post|Head) "https://[^"]*": '); then
                    n=$((n + 1)); say "the snap store didn't answer: snap refresh again in 30 s ($n of 10): $why"
                    sleep 30; snap_settle
                else
                    printf '%s\n' "$out"; say "snap refresh failed"; exit 1
                fi
            done
            printf '%s\n' "$out"; out="$all$out"
            # A snap refreshed is an update no package listing shows.  Sorted:
            # snap refresh prints them in no fixed order.
            refreshed=$(printf '%s\n' "$out" | sed -n 's/^\([^ ]*\) .* refreshed$/\1/p' | LC_ALL=C sort -u | tr '\n' ' ')
            [ -z "$refreshed" ] || step "snapd: refreshed $refreshed"
            snap_settle
        fi
        [ -z "$trimmer" ] || { kill $trimmer; wait $trimmer; } 2>/dev/null
        apt=$apt0
        if [ -n "$bkobin" ]; then
            rm -rf "$bkobin" || exit 1
            bkobin=; trap - EXIT HUP INT TERM
        fi
        # A helper whose package falls back to setuid when setcap fails (a
        # postinst that runs setcap and chmod u+s on the same path:
        # gst-ptp-helper, mtr-packet), on NILFS2, which holds no file
        # capabilities: given that fallback here when it has neither.
        # make-from-live.sh's unsquashfs -no-xattrs dropped the live image's
        # capabilities, and the setcap above let every NILFS2 file's failure
        # pass until 2026-11-19, so zorin18's had neither.  A path the
        # postinst names by a variable isn't found; none on zorin18 does.
        if [ -n "$nilfs" ]; then
            for f in $(grep -l setcap /var/lib/dpkg/info/*.postinst 2>/dev/null |
                xargs -r sed -n "s#.*chmod u+s \\(/[^ ;|&\"')]*\\).*#\\1#p" | sort -u); do
                [ -f "$f" ] && [ ! -u "$f" ] && [ -z "$(getcap "$f" 2>/dev/null)" ] || continue
                step "$f setuid, its package's fallback: NILFS2 holds no file capabilities"
                chmod u+s "$f" || exit 1
            done
        fi
        # Linux Mint (make-from-live.sh): the live session's casper outlived
        # the live packages' removal, and runs at every shutdown.  Purged if
        # nothing else goes with it.
        if [ -f /etc/linuxmint/info ] && dpkg -s casper >/dev/null 2>&1 &&
            [ "$($apt -s purge casper 2>/dev/null | grep -c '^Purg ')" = 1 ]; then
            step "purging casper"
            $apt purge casper || exit 1
        fi
        # Pop!_OS and Zorin OS (make-from-live.sh): fdisk and ethtool, which
        # the live system's removal list takes and a real install keeps.
        # Installed only when missing (pkgset.sh's listing shows the change).
        if grep -qsE '^ID=(pop|zorin)$' /etc/os-release; then
            miss=
            for p in fdisk ethtool; do
                [ "$(dpkg-query -W -f '${db:Status-Status}' $p 2>/dev/null)" = installed ] || miss="$miss $p"
            done
            [ -z "$miss" ] || { fetched $apt install $miss && fetched $apt clean || exit 1; }
        fi
        # xfsprogs 7.2.0 (Debian sid's; pikaos4-luks takes it) enables
        # xfs_healer@-.service, the healer for /, on every system: on a root
        # that isn't XFS its support check exits 255, the unit fails at every
        # boot and the guest comes up "degraded" (upstream bug, not fixed in
        # 7.2.1 or master).  Masked where / isn't XFS (in /etc, so it stays
        # masked); an XFS root (pikaos4) keeps it.  Nothing to do without
        # systemd or the unit, or once masked.
        if [ -d /run/systemd/system ] && has systemctl &&
            [ "$(systemctl show -p LoadState --value 'xfs_healer@-.service' 2>/dev/null)" = loaded ]; then
            rootfs=$(findmnt -no FSTYPE / 2>/dev/null)
            if [ -n "$rootfs" ] && [ "$rootfs" != xfs ]; then
                step "xfs_healer@-.service masked: / is $rootfs, not XFS"
                systemctl mask 'xfs_healer@-.service' >/dev/null || exit 1
                systemctl reset-failed 'xfs_healer@-.service' >/dev/null 2>&1 || :
            fi
        fi
    # t2-section: Linux.common
    elif [ -e /run/ostree-booted ] && has rpm-ostree; then
        # t2-section: Linux.ostree
        # An image-mode system (Fedora's atomic desktops, Bazzite; kinoite44):
        # /usr is the image's and read-only, so dnf can't, though it's there.
        # rpm-ostree pulls the image the origin names (kinoite44's follows
        # the :44 tag) and stages it as a new deployment; vm-update's clean
        # reboot boots it (ostree-finalize-staged writes it at shutdown), and
        # ostree keeps the one booted now as the rollback and drops the one
        # before.  No `cleanup -r`: the guest keeps two deployments.
        # cleanup -b -m drops the pull's temporary files and rpm-ostree's
        # metadata cache, which would stay in the image; vm-update's
        # qcow2-punch.py hands back what the dropped deployment's objects
        # held.  A new deployment is a step: an image can change with no
        # package's version.
        # mcelog decodes Intel machine checks only: on the hosts' AMD CPUs it
        # fails at every boot, and the guest comes up "degraded".  The image
        # has it, so mask it (in /etc, which the staged deployment takes on);
        # ks-ostree.cfg now does at the install.  Nothing to do where the
        # image has no mcelog.
        case $(systemctl is-enabled mcelog.service 2>/dev/null) in
        ""|not-found|masked) ;;
        *)
            step "mcelog masked"
            systemctl mask mcelog.service || exit 1
            ;;
        esac
        booted() {
            rpm-ostree status --json | python3 -c 'import json, sys
d = [x for x in json.load(sys.stdin)["deployments"] if x.get(sys.argv[1])]
print(d[0]["checksum"] if d else "")' "$1"
        }
        # fetched CMD...: an rpm-ostree that downloads, run again while it
        # fails on the network.  quay.io's CDN drops a layer's download now
        # and then ("proxy failure: ... unexpected EOF", "Reading large
        # regfile: unexpected end of file": kinoite44 on cinqcent, twice in
        # t2v-20261118T2305-edbb, at layer 10 and then 41 of 42) and the
        # image proxy's one reconnect fails too.  The layers already imported
        # stay in the repo, so the next try fetches only those after them.
        # rpm-ostreed's own transaction (an automatic update) is waited out
        # the same way.  Any other error ends it.  Each try's output goes to
        # /run first: a try tried again is one line, its error: line, and the
        # last try's output is printed whole (GuestTest2's sweep and flake
        # rules, as apt-get update's in Linux.apt).
        fetched() {
            n=0
            while :; do
                "$@" >/run/bko-fetch.log 2>&1; r=$?
                [ "$r" -ne 0 ] && [ $n -lt 10 ] &&
                    why=$(grep -m1 -iE '^error: .*(EOF|end of file|connection reset|connection refused|broken pipe|timed out|timeout|TLS handshake|name resolution|no such host|network is unreachable|50[234] |Transaction in progress)' /run/bko-fetch.log) ||
                    break
                n=$((n + 1)); say "a download failed: rpm-ostree again in 30 s ($n of 10): $(printf '%s' "$why" | tr -d '\r')"; sleep 30
            done
            cat /run/bko-fetch.log; rm -f /run/bko-fetch.log
            return "$r"
        }
        was=$(booted booted) || exit 1
        fetched rpm-ostree upgrade || exit 1
        staged=$(booted staged) || exit 1
        if [ -n "$staged" ] && [ "$staged" != "$was" ]; then
            step "ostree: deployment $staged staged, in place of $was"
        fi
        rpm-ostree cleanup -b -m || exit 1
    # t2-section: Linux.urpmi
    # Mageia, before dnf: dnf5 is installed there too, but urpmi is
    # Mageia's own tool (what mgaapplet runs), docs/design/mageia.md
    # Decision 3.
    # t2-section: Linux.common
    elif grep -qs '^ID=mageia$' /etc/os-release && has urpmi; then
        # t2-section: Linux.urpmi
        # The install DVD's media, if a guest still has them (make-mageia.sh
        # swaps them for the online ones at its first boot): no DVD here.
        if urpmq --list-media 2>/dev/null | grep -q '(Installer)$'; then
            step "urpmi: the install DVD's media dropped for Mageia's online ones"
            urpmi.removemedia -a && urpmi.addmedia --distrib --mirrorlist '$MIRRORLIST' || exit 1
        fi
        urpmi.update -a || exit 1
        urpmi --auto --auto-update || exit 1
        # Kernels beyond the newest two per flavour, by Mageia's own
        # remove-old-kernels (1.0.6): -a no questions, -m no colours, -n 2
        # this run only (its minimum).  It never removes the running kernel
        # or the *-latest metapackages, and does nothing while there are
        # fewer than two.
        if has remove-old-kernels; then remove-old-kernels -a -m -n 2 || exit 1; fi
        urpmi --clean || exit 1
    # t2-section: Linux.pclos
    # PCLinuxOS (make-bootstrap.sh: pclinuxos, pclinuxos-bios;
    # docs/design/pclinuxos.md): dnf5 from /etc/repo.d's unsigned repositories
    # (gpgcheck=0, over https: Decision 10), before dnf's Fedora steps.
    # t2-section: Linux.common
    elif grep -qs '^ID=pclinuxos$' /etc/os-release && has dnf; then
        # t2-section: Linux.pclos
        dnf -y distro-sync --refresh || exit 1
        # The kernels installed, VERSION-pclosN, oldest first: each version is
        # a package of its own name (kernel-VERSION-pclosN), so distro-sync
        # never brings a new one, and dnf's installonly_limit never removes
        # an old one.
        kernels() { rpm -qa --qf '%{NAME}\n' 'kernel-[0-9]*' | sed 's/^kernel-//' | sort -V; }
        # The newest, by name: what the kernel-latest metapackage (which isn't
        # installed) requires.
        latest=$(dnf -q repoquery --latest-limit=1 --requires kernel-latest | sed -n 's/^kernel-\([0-9][^ ]*\).*/\1/p' | sort -V | tail -n 1)
        [ -n "$latest" ] || { say "kernel-latest names no kernel"; exit 1; }
        if [ "$( (kernels; echo "$latest") | sort -V | tail -n 1)" = "$latest" ] && ! kernels | grep -qxF "$latest"; then
            dnf -y install "kernel-$latest" || exit 1
        fi
        # Kernels beyond the newest two, with their kernel-devel (what dkms
        # built for them goes with the package); never the running one.
        for v in $(kernels | sort -rV | tail -n +3); do
            [ "$v" != "$(uname -r)" ] || continue
            d=$(rpm -q --qf '%{NAME}\n' "kernel-devel-$v") || d=""
            dnf -y remove "kernel-$v" $d || exit 1
        done
        # mkinitrd only warns about what it can't find, and installkernel's
        # exit status is its scriptlet's, which dnf doesn't fail on.
        for k in /boot/vmlinuz-*; do
            [ ! -L "$k" ] || continue
            [ -s "/boot/initrd-${k#/boot/vmlinuz-}.img" ] || { say "$k has no initrd-${k#/boot/vmlinuz-}.img"; exit 1; }
        done
        # GRUB_DEFAULT=saved with GRUB_SAVEDEFAULT=true: GRUB boots the entry
        # booted last, the old kernel's, until another is chosen in its menu.
        # So choose the newest kernel's, as a user does there once.
        if grep -qs '^GRUB_DEFAULT="*saved"*$' /etc/default/grub; then
            v=$(kernels | tail -n 1)
            id=$(grep -o "gnulinux-[^']*-advanced-[^']*" /boot/grub2/grub.cfg | grep -F "gnulinux-$v-advanced-" | head -n 1)
            [ -n "$id" ] || { say "grub.cfg has no entry for kernel $v"; exit 1; }
            if [ "$(grub2-editenv - list | sed -n 's/^saved_entry=//p')" != "$id" ]; then
                grub2-set-default "$id" || exit 1
                step "GRUB's default entry is kernel $v's"
            fi
        fi
        # The UEFI guest's copy of GRUB at the fallback path (install.sh's
        # grub2-install --removable: EFI/BOOT/BOOTX64.EFI, which vm-run's
        # fresh variable store boots, having no pclinuxos entry): grub2-efi's
        # update rewrites only EFI/pclinuxos/grubx64.efi and /boot/grub2's
        # modules, so the copy stayed the install's core under the new
        # modules (pclinuxos's 2026-12-06 update; the trap that broke
        # guix15-lvm and guix15-zfs, see Guix above).  So the copy follows the
        # binary, after everything here that installs GRUB.  The ESP is at
        # /boot/EFI (mylive-install's), the others in case; pclinuxos-bios
        # has none.  Its names are found case-blind (vfat) and kept.
        for e in /boot/EFI /boot/efi /efi; do
            g=$(find "$e" -maxdepth 3 -ipath "$e/EFI/pclinuxos/grubx64.efi" -type f 2>/dev/null | head -n 1)
            b=$(find "$e" -maxdepth 3 -ipath "$e/EFI/BOOT/BOOTX64.EFI" -type f 2>/dev/null | head -n 1)
            [ -n "$g" ] && [ -n "$b" ] || continue
            if ! cmp -s "$g" "$b"; then
                cp "$g" "$b.new" && mv -f "$b.new" "$b" && sync || exit 1
                cmp -s "$g" "$b" || exit 1
                step "${b#"$e"/} is ${g#"$e"/} again"
            fi
            break
        done
        dnf clean all || exit 1
    # t2-section: Linux.dnf
    # Not BigLinux's dnf (and yum), a script that only execs pamac.
    # t2-section: Linux.common
    elif has dnf && ! grep -qs '^exec pamac' "$(command -v dnf)"; then
        # t2-section: Linux.dnf
        # Fedora's server install has mcelog, which decodes Intel machine
        # checks only: on the hosts' AMD CPUs it fails at every boot, and the
        # guest comes up "degraded".  make-fedora.sh's kickstart now leaves
        # it out.
        if [ -e /etc/fedora-release ] && rpm -q mcelog >/dev/null 2>&1; then
            dnf -y remove mcelog || exit 1
        fi
        # tpm2-tools: only dracut's weak dependency, and not on the Server
        # DVD the kickstart installs from offline, so a fresh guest lacks it
        # until an online dnf pulls it in.  Installed by name, so a Fedora
        # guest has it like rocky10 does.
        if [ -e /etc/fedora-release ] && ! rpm -q tpm2-tools >/dev/null 2>&1; then
            dnf -y install --refresh tpm2-tools || exit 1
        fi
        dnf -y upgrade --refresh && dnf clean all || exit 1
    # t2-section: Linux.common
    elif has pacman; then
        # t2-section: Linux.pacman
        # BigLinux: big-first-boot runs once, at the first boot (Timeshift's
        # first snapshot, pacman -R of the VM tools it doesn't need, then of
        # itself), and auto-unlock-pacman at every boot after it, which holds
        # db.lck while it populates the keyrings and then deletes db.lck,
        # whoever holds it.  So pacman waits until neither runs or waits to.
        for u in big-first-boot.service auto-unlock-pacman.service; do
            [ "$(systemctl show -p LoadState --value $u 2>/dev/null)" = loaded ] || continue
            waited=0
            while s=$(systemctl is-active $u 2>/dev/null); [ "$s" = activating ] || [ "$s" = deactivating ] ||
                systemctl list-jobs --no-legend 2>/dev/null | awk -v u=$u '$2 == u { f = 1 } END { exit !f }'; do
                [ $waited -lt 600 ] || { say "$u is still $s after 600 s: pacman would fight it for db.lck"; exit 1; }
                [ $waited -gt 0 ] || say "waiting for $u ($s) to finish before pacman runs"
                sleep 5; waited=$((waited + 5))
            done
            [ $waited -eq 0 ] || say "$u done after ${waited} s ($s)"
        done
        # dinit on a JFS root (artix-dinit): dinit-rc's root-ro remounts /
        # read-only, fsck-root checks it, and early-root-rw.target remounts it
        # read-write while net-lo, hostname and udevd already run.  JFS's
        # remount to rw (jfs_mount_rw) frees its block map and makes it again,
        # and a lookup that reads an inode from disk meanwhile reads the map
        # unlocked: ip's, for net-lo, oopsed on the NULL sbi->bmap in diRead
        # (Linux 7.2.14), net-lo failed and with it the whole boot, sshd
        # never started (GuestTest2 t2v-20261118T1159-2749, cinqcent; one
        # boot in several).  So / stays read-write, as the initramfs mounted
        # it after its fsck hook checked it: root-ro only makes it rshared,
        # and fsck-root is a target, with the same place in the order.  In
        # /etc/dinit.d, ahead of /usr/lib/dinit.d.  bootstrap/artix.sh writes
        # the same two files.
        if [ -f /usr/lib/dinit.d/root-ro ] && [ -f /usr/lib/dinit.d/fsck-root ] &&
            [ "$(findmnt -no FSTYPE / 2>/dev/null)" = jfs ] && ! grep -qs bko-jfs-root /etc/dinit.d/root-ro; then
            step "dinit: / stays read-write at boot (JFS's ro to rw remount races lookups)"
            cat >/etc/dinit.d/root-ro <<'EOF' &&
# bko-jfs-root: / stays read-write, as the initramfs mounted it (its fsck
# hook checked it): JFS's remount from ro to rw races other lookups.
type    = scripted
command = /bin/mount --make-rshared /
restart = false
EOF
            cat >/etc/dinit.d/fsck-root <<'EOF' || exit 1
# bko-jfs-root: the initramfs checked / before mounting it read-write.
type       = internal
depends-on = early-prepare.target
depends-ms = udevd-early
after      = udev-settle
EOF
        fi
        # A group /etc/group has and /etc/gshadow hasn't gets its gshadow
        # entry: locked ("!*", as systemd-sysusers writes one), no
        # administrators, the group's members.  EndeavourOS's ISO has six
        # (adm, wheel, uucp, nopasswdlogin, rfkill, sys: its own /etc/group
        # names them for liveuser, its /etc/gshadow only root and liveuser).
        # Calamares's removeuser and users modules (userdel, useradd, usermod
        # -aG) write no entry a group lacks, nor did arch/install-live.sh, so
        # an installed system keeps them: `grpck -r` exits 2 ("no matching
        # group file entry in /etc/gshadow"), and Arch's shadow.service (pwck
        # -qr and grpck -r; shadow.timer, daily and persistent) fails
        # whenever the system is up at midnight UTC, and at every boot a day
        # or more after the timer's stamp reached the image (endeavouros and
        # endeavouros-grub, GuestTest2 t2v-20261123T2354-df7f: "shadow.service:
        # Failed with result 'exit-code'." at 00:00:16Z, five minutes into the
        # update; the other pacman guests' files agree).  Before pacman's long
        # run, so that a timer that elapses during it finds the files right;
        # install-live.sh does the same at the install.  gshadow- is the file
        # as it was, as the shadow tools leave it.
        if [ -f /etc/group ] && [ -f /etc/gshadow ]; then
            miss=$(awk -F: -v s=/etc/gshadow 'BEGIN { while ((r = (getline l < s)) > 0) { split(l, a, ":"); have[a[1]] = 1 }
                if (r < 0) exit 2 } $1 ~ /^[A-Za-z0-9_]/ && !($1 in have) { have[$1] = 1; print $1 ":!*::" $4 }' /etc/group) || exit 1
            if [ -n "$miss" ]; then
                step "gshadow: entries for $(printf '%s\n' "$miss" | cut -d: -f1 | paste -sd' ' -), which /etc/group has and /etc/gshadow had not"
                cp -p /etc/gshadow /etc/gshadow- && cp -p /etc/gshadow /etc/gshadow.bko &&
                    { [ -z "$(tail -c1 /etc/gshadow.bko)" ] || echo >>/etc/gshadow.bko; } &&
                    printf '%s\n' "$miss" >>/etc/gshadow.bko && mv /etc/gshadow.bko /etc/gshadow || exit 1
            fi
        fi
        # The keyrings first: packages signed by keys newer than the guest's
        # keyring would fail to verify.  Omarchy's pacman hook stops a plain
        # pacman upgrade (for "omarchy update", which is interactive) unless
        # told this is meant.
        export OMARCHY_ALLOW_DIRECT_PACMAN=1
        keyrings=$(pacman -Qq archlinux-keyring artix-keyring biglinux-keyring cachyos-keyring chaotic-keyring endeavouros-keyring manjaro-keyring omarchy-keyring 2>/dev/null)
        # fetched CMD...: a pacman that downloads, run again while it fails
        # at a download, up to 10 times 30 s apart (a mirror that stalled
        # on one file: "Operation too slow", endeavouros-grub 2026-11-17).
        # pacman upgrades nothing unless it has every package, and keeps
        # what it fetched in its cache for the next try.  Each try's output
        # goes to /run first: a try tried again is one line, the first of its
        # lines that made it so, and the last try's output is printed whole,
        # a last failure's ending the log for GuestTest2's flake rules (as
        # apt-get update's in Linux.apt).
        fetched() {
            n=0
            while :; do
                "$@" >/run/bko-fetch.log 2>&1; r=$?
                [ "$r" -ne 0 ] && [ $n -lt 10 ] &&
                    why=$(grep -m1 -E 'failed to retrieve some files|failed retrieving file|failed to synchronize all databases' /run/bko-fetch.log) ||
                    break
                n=$((n + 1)); say "a download failed: pacman again in 30 s ($n of 10): $(printf '%s' "$why" | tr -d '\r')"; sleep 30
            done
            cat /run/bko-fetch.log; rm -f /run/bko-fetch.log
            return "$r"
        }
        # Manjaro: the installer ranks the mirrors once and nothing ranks them
        # again, so a guest keeps the mirrors of the day it was built; some
        # stop syncing, and pacman reads their old databases (manjaro, built
        # 2026-08-25, its first mirrors frozen in June: "there is nothing to
        # do" on 2026-11-17, and archlinux-keyring downgraded).  pacman-mirrors
        # --status exits 0 while the first mirror is up to date on the
        # guest's branch, 4 when it is behind, 5 when the list names a
        # mirror Manjaro no longer has, 1 when the list has no Server line or
        # repo.manjaro.org's status can't be read (tried again like
        # fetched).  Then --fasttrack 5 ranks five mirrors up to date on
        # that branch (pacman-mirrors.conf's, kept).  Offline it writes the
        # list anyway, from its own old pool, and exits 0, so the old list
        # comes back unless --status then says 0, and the update fails:
        # pacman on mirrors known to be behind would update nothing.  A
        # status that can't be read at all leaves the list alone, and pacman
        # tries it.
        if has pacman-mirrors && grep -qs '^ID="*manjaro' /etc/os-release; then
            f=/etc/pacman.d/mirrorlist why= n=0
            while s=$(pacman-mirrors --status 2>&1); r=$?
                [ $r -eq 1 ] && [ $n -lt 10 ] && printf '%s\n' "$s" | grep -q 'Downloading status failed'; do
                n=$((n + 1)); say "Manjaro's mirror status didn't download: again in 30 s ($n of 10)"; sleep 30
            done
            case $r in
            0) ;;
            1)  if printf '%s\n' "$s" | grep -q 'Downloading status failed'; then
                    say "Manjaro's mirror status didn't download: $f stays as it is"
                else
                    why="it had no mirror pacman-mirrors could read"
                fi ;;
            4) why="its first mirror was behind" ;;
            5) why="it named a mirror Manjaro no longer has" ;;
            *) printf '%s\n' "$s"; say "pacman-mirrors --status exited $r"; exit 1 ;;
            esac
            if [ -n "$why" ]; then
                cp -p $f /run/bko-mirrorlist || exit 1
                n=0
                until o=$(pacman-mirrors --fasttrack 5 2>&1) && s=$(pacman-mirrors --status 2>&1); do
                    if [ $n -ge 10 ]; then
                        cp -p /run/bko-mirrorlist $f; rm -f /run/bko-mirrorlist
                        printf '%s\n' "$o" "$s"
                        say "pacman-mirrors --fasttrack 5 gave no list whose first mirror is up to date: $f is as it was"
                        exit 1
                    fi
                    n=$((n + 1)); say "pacman-mirrors --fasttrack 5 gave no up-to-date list: again in 30 s ($n of 10)"; sleep 30
                done
                rm -f /run/bko-mirrorlist
                step "mirrors: $f ranked again by pacman-mirrors --fasttrack 5 ($why)"
            fi
        fi
        # GRUB, when the upgrade takes a new one.  Arch's grub only says ":: To
        # use the new features provided in this GRUB update, it is recommended
        # to install it to the MBR or UEFI ... # grub-install ... # grub-mkconfig"
        # (endeavouros-grub, GuestTest2 t2v-20261118T0617-4a11, 2026-11-18):
        # left undone, the old boot code (the core image in the ESP, or after
        # the MBR) loads /boot/grub's new modules and the new grub-mkconfig's
        # grub.cfg, and a symbol or version mismatch there stops the boot.
        # Manjaro's and BigLinux's install-grub hook and Garuda's garuda-hooks
        # do it themselves; again here it only writes the same files.  How it
        # was installed is read before the upgrade (a hook may rewrite the
        # ESP's image during it), as the builders install it (arch/install.sh,
        # arch/install-live.sh, bootstrap/artix.sh):
        # - UEFI (the guest booted so): the one EFI/ID/grubx64.efi in a vfat
        #   ESP mounted at /efi, /boot/efi or /boot, ID being the
        #   --bootloader-id (endeavouros, manjaro, Garuda, BigLinux), and the
        #   fallback EFI/BOOT/BOOTX64.EFI when it is a copy of that image
        #   (Calamares's installEFIFallback; the guests have no NVRAM entry,
        #   --no-nvram, so their firmware boots the fallback);
        # - BIOS: i386-pc, to the one disk under /boot/grub's file system
        #   whose first sector is GRUB's boot.img (arch, cachyos, artix-*).
        # Anything else (no GRUB boot code, two candidates, /boot on no one
        # disk) is named and left alone rather than guessed, and only when
        # the upgrade takes a new grub.
        grubv() { pacman -Qo /usr/bin/grub-install 2>/dev/null | sed 's/.* is owned by //'; }
        grub_was=$(grubv) grub_target= grub_dev= grub_id= grub_fb= grub_fbnote= grub_skip=
        if [ -z "$grub_was" ]; then
            :
        elif [ -d /sys/firmware/efi ]; then
            gn=0
            for ge in /efi /boot/efi /boot; do
                ls "$ge"/ >/dev/null 2>&1     # an automounted ESP mounts here
                awk -v m="$ge" '$2 == m && $3 == "vfat" { f = 1 } END { exit !f }' /proc/mounts || continue
                for gf in "$ge"/EFI/*/grubx64.efi; do
                    [ -f "$gf" ] || continue
                    gd=${gf%/grubx64.efi}; gd=${gd##*/}
                    case $gd in [Bb][Oo][Oo][Tt]) continue ;; esac
                    gn=$((gn + 1)) grub_dev=$ge grub_id=$gd
                done
            done
            if [ $gn -eq 1 ]; then
                grub_target=x86_64-efi
                for gf in "$grub_dev"/EFI/*/*; do
                    case ${gf#"$grub_dev"/EFI/} in [Bb][Oo][Oo][Tt]/[Bb][Oo][Oo][Tt][Xx]64.[Ee][Ff][Ii]) ;; *) continue ;; esac
                    if [ "$(sha256sum <"$gf")" = "$(sha256sum <"$grub_dev/EFI/$grub_id/grubx64.efi")" ]; then
                        grub_fb=$gf
                    else
                        grub_fbnote="; ${gf#"$grub_dev"/} left as it was: not a copy of EFI/$grub_id/grubx64.efi"
                    fi
                done
            elif [ $gn -eq 0 ]; then
                grub_skip="no EFI/*/grubx64.efi in a vfat ESP mounted at /efi, /boot/efi or /boot"
            else
                grub_skip="$gn EFI/*/grubx64.efi in the mounted ESPs, the last EFI/$grub_id in $grub_dev"
            fi
        elif [ -d /boot/grub/i386-pc ]; then
            gs=$(findmnt -no SOURCE -T /boot/grub 2>/dev/null | sed 's/\[.*//')
            gd=$(lsblk -lnps -o NAME,TYPE "$gs" 2>/dev/null | awk '$2 == "disk" { print $1 }' | sort -u)
            if [ -z "$gd" ]; then
                grub_skip="/boot/grub's file system ($gs) is on no disk lsblk shows"
            elif [ "$(echo "$gd" | wc -l)" -ne 1 ]; then
                grub_skip="/boot/grub's file system ($gs) is on more than one disk: $(echo $gd)"
            elif ! head -c 512 "$gd" | grep -aq GRUB; then
                grub_skip="the first sector of $gd, under /boot/grub's file system, isn't GRUB's"
            else
                grub_target=i386-pc grub_dev=$gd
            fi
        else
            grub_skip="not booted by UEFI, and no /boot/grub/i386-pc"
        fi
        # Then only the keyrings the repositories have newer: pacman -S of an
        # older one downgrades it, --needed or not (archlinux-keyring on
        # manjaro's stale mirrors).  -Su never downgrades.
        fetched pacman -Sy --noconfirm || exit 1
        up=
        [ -z "$keyrings" ] || up=$(pacman -Qqu $keyrings)
        # Plasma 6.8 has no X11 session: its plasma-workspace conflicts with
        # plasma-x11-session (6.7's, in no repository any more) and replaces
        # nothing.  pacman asks "Remove plasma-x11-session? [y/N]",
        # --noconfirm answers no, and the upgrade stops: "error: unresolvable
        # package conflicts detected" (EndeavourOS's live image; BigLinux
        # once its stable branch took 6.8.2, GuestTest2 t2v-20261123T2125-d754).
        # So it goes first, on any distribution, but only once the
        # repositories' plasma-workspace names it: a guest whose branch is
        # still at 6.7 keeps its X11 session.  -Rdd: nothing else goes with
        # it (BigLinux keeps 6.7.5's kwin-x11 beside kwin 6.8.2), and a
        # package that still needs it is the upgrade's to settle.
        if pacman -Qq plasma-x11-session >/dev/null 2>&1 &&
            LC_ALL=C pacman -Si plasma-workspace 2>/dev/null | awk '
                /^Conflicts With/ { for (i = 4; i <= NF; i++) { sub(/[<>=].*/, "", $i); if ($i == "plasma-x11-session") f = 1 } }
                END { exit !f }'; then
            pacman -Rdd --noconfirm plasma-x11-session || exit 1
        fi
        # BigLinux's power-profiles-daemon-biglinux was an add-on that depended
        # on Arch's power-profiles-daemon; 26.12 is the whole daemon: it
        # provides, replaces and conflicts with Arch's.  pacman stops there as
        # above (biglinux, GuestTest2 t2v-20261227T2020-69ee).  Its own Replaces
        # says what a user is to answer, so Arch's goes first, but only once
        # the repositories' package names it in all three fields.
        if pacman -Qq power-profiles-daemon-biglinux >/dev/null 2>&1 &&
            [ "$(pacman -Qq power-profiles-daemon 2>/dev/null)" = power-profiles-daemon ] &&
            LC_ALL=C pacman -Si power-profiles-daemon-biglinux 2>/dev/null | awk '
                /^(Provides|Conflicts With|Replaces) / {
                    k = $1; sub(/^[^:]*: /, "")
                    for (i = 1; i <= NF; i++) { sub(/[<>=].*/, "", $i); if ($i == "power-profiles-daemon") f[k] = 1 }
                }
                END { exit !(f["Provides"] && f["Conflicts"] && f["Replaces"]) }'; then
            pacman -Rdd --noconfirm power-profiles-daemon || exit 1
        fi
        # The downloads in RAM when the cache's file system hasn't room for
        # them beside what the upgrade unpacks: pacman keeps every package
        # it fetched until the transaction ends, and the cache is usually on
        # the file system it unpacks to.  omarchy's 14 GiB btrfs root (3.3
        # GiB free, 4 GiB of it the hibernation swapfile) took 2026-12-08's
        # 2.6 GiB download and had 0.8 GiB left for a 0.55 GiB net upgrade,
        # which copy-on-write unpacking outgrew: "could not extract
        # /usr/bin/qemu-x86_64-static (Write failed)", both attempts at the
        # same package (GuestTest2 t2v-20261208T0611-2f86, czerny).  So when
        # the downloads (pacman -Sup's sizes) would leave the cache's file
        # system under 2 GiB free, and the guest has RAM for them with 1.5
        # GiB to spare (spec.json gives omarchy 6 GiB), they go to a tmpfs
        # of their own, gone at the reboot; else the cache stays where it is
        # and a warning says the upgrade may run out of room.
        pkgcache=
        dl=$(pacman -Sup --noconfirm --print-format '%s' 2>/dev/null | awk '$1 ~ /^[0-9]+$/ { s += $1 } END { printf "%d", s / 1024 }')
        cache=$(pacman-conf CacheDir 2>/dev/null | awk 'NR == 1')
        cache=${cache%/}
        cache=${cache:-/var/cache/pacman/pkg}
        room=$(df -Pk "$cache" 2>/dev/null | awk 'NR == 2 { print $4 }')
        avail=$(awk '$1 == "MemAvailable:" { print $2 }' /proc/meminfo)
        if [ "${dl:-0}" -gt 0 ] && [ -n "$room" ] && [ $((room - dl)) -lt 2097152 ]; then
            if [ -n "$avail" ] && [ $((avail - dl)) -ge 1572864 ]; then
                pkgcache=/run/bko-pkgcache
                mkdir -p $pkgcache && mount -t tmpfs -o size=$((dl + dl / 10 + 262144))k,mode=0755 bko-pkgcache $pkgcache || exit 1
                step "pacman's downloads ($((dl / 1024)) MiB) in a tmpfs at $pkgcache: $cache's file system has $((room / 1024)) MiB free"
            else
                say "warning: pacman's downloads ($((dl / 1024)) MiB) would leave $cache's file system $(((room - dl) / 1024)) MiB free, and $((${avail:-0} / 1024)) MiB of RAM can't hold them: the upgrade may run out of room"
            fi
        fi
        # TRIM while pacman unpacks: vm-update's overlay (vm-run --ram
        # --discard, in the host's RAM disk) keeps every block the guest
        # writes until a TRIM hands it back, and trim.sh's comes only after
        # the reboot.  endeavouros's ext4 has no online discard: its upgrade
        # of 2026-11-17 (2.2 GiB downloaded, 6.7 GiB unpacked, / grown by
        # 0.4) passed 6 GiB of overlay with the files it replaced still in
        # it, and outgrew three reservations.  So fstrim every 30 s until
        # the upgrade is done (or this script has gone): beside writes it is
        # safe, as the weekly fstrim.timer is.  The downloads stay in the
        # cache until pacman -Scc; a LUKS volume opened without discards
        # passes none on, and fstrim fails there, quietly.
        trimmer=
        if has fstrim; then
            ( while sleep 30 && kill -0 $$ 2>/dev/null; do fstrim -a >/dev/null 2>&1; done ) </dev/null >/dev/null 2>&1 &
            trimmer=$!
        fi
        { [ -z "$up" ] || fetched pacman -S --noconfirm --needed ${pkgcache:+--cachedir=$pkgcache} $up; } &&
            fetched pacman -Su --noconfirm ${pkgcache:+--cachedir=$pkgcache} || exit 1
        [ -z "$trimmer" ] || { kill $trimmer; wait $trimmer; } 2>/dev/null
        [ -z "$pkgcache" ] || umount $pkgcache || exit 1
        # A new grub: install it again where the old one was (read above),
        # and its grub.cfg.
        grub_now=$(grubv)
        if [ -n "$grub_was" ] && [ -n "$grub_now" ] && [ "$grub_now" != "$grub_was" ]; then
            case $grub_target in
            x86_64-efi)
                grub-install --target=x86_64-efi --efi-directory="$grub_dev" --bootloader-id="$grub_id" --no-nvram || exit 1
                if [ -n "$grub_fb" ]; then
                    cp "$grub_dev/EFI/$grub_id/grubx64.efi" "$grub_fb" || exit 1
                    grub_fbnote=", and its copy ${grub_fb#"$grub_dev"/}"
                fi
                grub-mkconfig -o /boot/grub/grub.cfg || exit 1
                step "$grub_was -> $grub_now: GRUB reinstalled (x86_64-efi) as EFI/$grub_id in the ESP at $grub_dev$grub_fbnote; grub.cfg remade" ;;
            i386-pc)
                grub-install --target=i386-pc "$grub_dev" || exit 1
                grub-mkconfig -o /boot/grub/grub.cfg || exit 1
                step "$grub_was -> $grub_now: GRUB reinstalled (i386-pc) to $grub_dev; grub.cfg remade" ;;
            *)  say "warning: $grub_was -> $grub_now, and GRUB is not installed again: $grub_skip" ;;
            esac
        fi
        yes | pacman -Scc >/dev/null
    # t2-section: Linux.tukit
    # A transactional system (MicroOS: microos; docs/design/aeon.md): / is a
    # read-only snapper snapshot (fstab's ro), the btrfs default, and only
    # transactional-update changes it; zypper, there too, can't.  Its dup
    # runs zypper in a new snapshot of the default and makes that the
    # default (--drop-if-no-change: none is kept when nothing changed);
    # vm-update's clean reboot boots it, and then checks that the snapshot
    # booted is the one named on the "tukit: default" line: health-checker
    # sets the default back to the last good one, and reboots into that,
    # when a new snapshot fails its first boot.
    # The snapshots stay bounded: `transactional-update cleanup` gives the
    # ones before the booted snapshot snapper's number algorithm only while
    # the booted one is the default, which is now (the image is always
    # merged after the last update's reboot), and snapper's number cleanup
    # then deletes what is over its NUMBER_LIMIT.  So it runs first, as the
    # last update's after-reboot step, and a deletion is a step.
    # t2-section: Linux.common
    elif has transactional-update &&
        awk '$1 !~ /^#/ && $2 == "/" && $4 ~ /(^|,)ro(=[^,]*)?(,|$)/ { f = 1 } END { exit !f }' /etc/fstab; then
        # t2-section: Linux.tukit
        dflt() { btrfs subvolume get-default / | sed 's/.* path //'; }
        # snapper's list, not /.snapshots: a dropped snapshot leaves its empty directory.
        snaps() { snapper --no-dbus --csvout list --columns number | sed '1d; /^0$/d' | tr '\n' ' '; }
        booted=$(findmnt -no FSROOT / | sed 's|^/||') was=$(dflt)
        [ -n "$was" ] && [ "$booted" = "$was" ] ||
            { say "tukit: booted $booted, but the default is $was: an update is pending, or was rolled back"; exit 1; }
        before=$(snaps)
        transactional-update --non-interactive cleanup && snapper --no-dbus cleanup number || exit 1
        after=$(snaps)
        [ "$after" = "$before" ] || step "snapper: snapshots ${before% } cleaned up to ${after% }"
        # zypper's exit codes stay inside: 0, 102 and 103 are its 0, else 1;
        # "zypper: nothing to update" is a 0 that drops the snapshot.  (103,
        # zypper updated itself, leaves the rest to the next update.)
        transactional-update --non-interactive --drop-if-no-change dup || { say "transactional-update dup failed ($?)"; exit 1; }
        now=$(dflt)
        [ "$now" = "$was" ] || step "transactional-update: $now is the default, in place of $was"
        say "tukit: default $now"
        # The cache is in /var, which is writable.
        zypper -n clean -a
    # t2-section: Linux.common
    elif has zypper; then
        # t2-section: Linux.zypper
        # 103: zypper updated itself and wants to run again.  100-102: done,
        # with something to say (a reboot is needed, for one).
        # Leap is a release, updated within it by `zypper up` (a dup would
        # also switch vendors and downgrade); Tumbleweed is rolling: dup.
        how=$( . /etc/os-release 2>/dev/null; [ "${ID:-}" = opensuse-leap ] && echo up || echo dup)
        for i in 1 2 3; do
            # --no-recommends: as the install (autoinst.xml), which leaves
            # them out; otherwise a dup brings some 1 GB of firmware.
            zypper -n --gpg-auto-import-keys $how --auto-agree-with-licenses --no-recommends; rc=$?
            [ $rc -eq 103 ] || break
        done
        [ $rc -eq 0 ] || [ $rc -ge 100 -a $rc -le 102 ] || exit 1
        zypper -n clean -a
    # t2-section: Linux.common
    elif has xbps-install; then
        # t2-section: Linux.xbps
        # fetched CMD...: an xbps-install run again while it fails at a
        # download, up to 10 times 30 s apart (void-zbm, GuestTest2
        # t2v-20261119T0157-c8c7: "failed to download `gawk-5.4.2_1'
        # package ... Input/output error" at 5 KB/s).  A transaction
        # installs nothing until it has every package, and the ones it got
        # stay in its cache for the next try.  A last failure's output
        # ends the log, for GuestTest2's flake rules to read.
        # A repodata sync (-S) that failed is an "ERROR: [reposync] ..."
        # line, and xbps-install goes on with the old repodata and may exit
        # 0 or 17 (void-zbm, t2v-20261119T0726-e436: x86_64-repodata cut off
        # at 69 % at 3 KB/s, then "Package 'xbps' is up to date."): tried
        # again whatever the status, and a failure still after the last try,
        # an update on stale repodata, is no success (1 in place of 0 or 17).
        # Each try's output goes to /run first: a try tried again is one
        # line, the first of its lines that made it so, and the last try's
        # output is printed whole (GuestTest2's sweep and flake rules, as
        # apt-get update's in Linux.apt).
        fetched() {
            n=0
            while :; do
                "$@" >/run/bko-fetch.log 2>&1; r=$?
                stale=$(grep -c 'ERROR: \[reposync\] ' /run/bko-fetch.log)
                [ $n -lt 10 ] && { [ "$stale" -gt 0 ] || { [ "$r" -ne 0 ] && [ "$r" -ne 17 ] &&
                    grep -q "failed to download .* package from" /run/bko-fetch.log; }; } ||
                    break
                why=$(grep -m1 -E 'ERROR: \[reposync\] |failed to download .* package from' /run/bko-fetch.log | tr -d '\r')
                n=$((n + 1)); say "a download failed: xbps-install again in 30 s ($n of 10): $why"; sleep 30
            done
            cat /run/bko-fetch.log; rm -f /run/bko-fetch.log
            if [ "$stale" -gt 0 ]; then
                say "xbps-install's repodata sync failed ($stale [reposync] errors): not run on stale repodata"
                [ "$r" -ne 0 ] && [ "$r" -ne 17 ] || r=1
            fi
            return "$r"
        }
        # xbps itself first, as xbps-install asks.
        fetched xbps-install -Syu xbps || [ $? -eq 17 ] || exit 1   # 17: it is current already
        fetched xbps-install -yu || exit 1
        # Kernels are preserve=yes: an upgrade keeps the old one, its
        # initramfs and modules, until vkpurge removes them (not the one
        # running, nor any a package still owns).
        if has vkpurge; then vkpurge rm all || exit 1; fi
        xbps-remove -yO || exit 1
    # t2-section: Linux.common
    elif has apk; then
        # t2-section: Linux.apk
        apk upgrade -U || exit 1
        # Alpine: findmnt (util-linux's), which busybox lacks and HoltTest's
        # health check runs.  Installed only when missing (pkgset.sh's
        # listing shows the change).
        if grep -qs '^ID=alpine$' /etc/os-release && ! apk info -e findmnt >/dev/null 2>&1; then
            apk add findmnt || exit 1
        fi
        # Alpine with /boot on XFS (alpine324-lvm): a freeze tool for
        # vm-update's reboot to freeze /boot's file system first (its REBOOT
        # says why).  busybox has no fsfreeze, and Alpine's xfsprogs no
        # xfs_io: xfsprogs-extra's.  Never util-linux-misc's fsfreeze: that
        # package's /sbin/hwclock replaces busybox's, and OpenRC's hwclock
        # service then fails at every boot ("select() to /dev/rtcN to wait
        # for clock tick timed out", t2v-20261205T0734-6e63).  Installed only
        # when no tool is there.
        if grep -qs '^ID=alpine$' /etc/os-release && [ "$(stat -f -c %T /boot 2>/dev/null)" = xfs ] \
                && ! has fsfreeze && ! has xfs_io && ! has xfs_freeze; then
            apk add xfsprogs-extra || exit 1
        fi
    # t2-section: Linux.common
    elif has eopkg; then
        # t2-section: Linux.eopkg
        # Solus: a curated rolling release, upgraded whole (it takes no
        # partial upgrade).  eopkg's triggers run usysconf, whose
        # clr-boot-manager step mounts the ESP at /boot itself (it isn't in
        # fstab), copies the new kernel and initrd there and makes its
        # systemd-boot entry, and drops kernels but the newest and the
        # running one.  Then the package cache, which eopkg keeps.
        # In a UTF-8 locale: ssh's command has none, and eopkg 6.0.1's
        # progress bar then ends the upgrade, every package downloaded and
        # none installed, with a bare "System error" (t2v-20261225T0654-dcbb,
        # t2v-20261227T2020-69ee; UnicodeEncodeError under --debug, in a
        # chroot of the second run's overlay with no locale set).
        sshd_was=$(cksum </usr/sbin/sshd)
        LC_ALL=C.UTF-8 eopkg up -y || exit 1
        eopkg dc || exit 1
        # The sshd still running hands each new connection to the sshd-session
        # just replaced, which needn't match it: after openssh 10.6 to 10.7
        # every connection failed at once (status 255), so the reboot could
        # not be asked for (t2v-20261231T1624-089d).  The new sshd takes over;
        # this connection stays (the unit's KillMode=process).  First the
        # reexec, for the reason given at Linux.moss: that upgrade moved
        # systemd 261 to 262 too, and the old PID 1 could then start nothing.
        if [ -d /run/systemd/system ] && [ "$(cksum </usr/sbin/sshd)" != "$sshd_was" ]; then
            systemctl daemon-reexec && systemctl try-restart sshd.service || { say "sshd didn't restart"; exit 1; }
        fi
    # t2-section: Linux.common
    elif has moss; then
        # t2-section: Linux.moss
        # AerynOS: each sync makes a new state and keeps the ones before it
        # (each a /usr of hard links into /.moss's assets, with its boot
        # entry on the ESP).  This one and the one before stay, as on NixOS;
        # then the assets no state holds any more, and the downloads, which
        # cache prune keeps while the repository has them (moss fetches
        # again what it needs).
        moss -y sync -u && moss -y state remove --keep 2 && moss -y cache prune || exit 1
        rm -rf /.moss/cache/downloads
        # The sync swapped /usr under the running systemd, and none of moss's
        # triggers (/usr/share/moss/triggers) re-executes it.  PID 1 starts
        # every process through the systemd-executor it opened at boot (the
        # old state's, /.moss/root/N/usr/lib/systemd/systemd-executor), which
        # loads libsystemd-shared-OLD.so from /usr/lib/systemd, and a sync
        # that moves systemd (261 to 262, GuestTest2 t2v-20261118T0027-d7c8)
        # leaves only the new one there: each exec fails with status 127,
        # so the reboot's ExecStops, swapoffs and umounts all fail
        # (blk-availability, dracut-shutdown, systemd-random-seed, the swap
        # partition's 15 units, /efi, /tmp...).  The reexec puts PID 1 on
        # the new state's systemd and executor: the reboot is then clean (a
        # sync of 261.4 to 262.2 in an overlay, 2026-11-18).
        if [ -d /run/systemd/system ]; then
            systemctl daemon-reexec || exit 1
        fi
    # t2-section: Linux.common
    else
        say "no package manager found"; exit 3
    fi
    # t2-section: prologue
    ;;
FreeBSD)
    # t2-section: FreeBSD
    export ASSUME_ALWAYS_YES=yes
    if has hbsd-update; then
        # HardenedBSD (uname says FreeBSD): its base system's binary updates
        # come from hbsd-update, which exits 0 when the guest is current;
        # it has neither freebsd-update nor pkgbase.  Packages only where
        # pkg is installed (pkg -N), as the guest's install has none: any
        # other pkg command would install pkg first (ASSUME_ALWAYS_YES), and
        # then fail, as 15-STABLE's repository can't be read (2026-11: its
        # meta.conf names data.tzst, it holds data.pkg).
        hbsd-update || exit 1
        if pkg -N >/dev/null 2>&1; then pkg upgrade -y || exit 1; fi
    elif pkg info -e FreeBSD-runtime || pkg info -e GhostBSD-runtime; then
        # pkgbase: the base system is packages too, upgraded with the rest.
        # GhostBSD (uname says FreeBSD) has it as GhostBSD-* (repository
        # GhostBSD-base) and no freebsd-update; its Update Station runs pkg
        # too, into a new boot environment where / is ZFS.
        pkg update -f && pkg upgrade -y || exit 1
    else
        PAGER=cat freebsd-update --not-running-from-cron fetch install; rc=$?
        [ $rc -eq 0 ] || [ $rc -eq 2 ] || exit 1      # 2: nothing to install
        pkg upgrade -y || exit 1
    fi
    ! pkg -N >/dev/null 2>&1 || pkg clean -ay
    # t2-section: prologue
    ;;
DragonFly)
    # t2-section: DragonFly
    export ASSUME_ALWAYS_YES=yes
    # fetched pkg ARGS...: a pkg that downloads, run again while it fails at
    # a download, up to 10 times 60 s apart, with the whole catalogue
    # fetched again first (pkg update -f).  The catalogue is fetched whole
    # before anything else too: pkg 2.2's own update before an upgrade, its
    # data.pkg cut off by an internet at 50 % loss, said "Avalon repository
    # is up to date" and kept the image's old catalogue, whose git-lite
    # 2.49.0 and the rest the mirror no longer has ("Lzma library error",
    # "cached package libidn2-2.3.8: missing or size mismatch, cannot
    # continue"; dragonfly6, GuestTest2 t2v-20261119T0157-c8c7).  pkg 2.8's
    # package fetch cut off says only "An error occurred while fetching
    # package" (python312 for git-lite at 10 KB/s, dragonfly6, GuestTest2
    # t2v-20261119T0726-e436).  Each try's output goes to /tmp first (no
    # /run here): a try tried again is one line, the first of its lines
    # that made it so (its own lines never reach the log, for GuestTest2's
    # sweep), and the last try's output is printed whole, a last failure's
    # ending the log for GuestTest2's flake rules to read.
    fetched() {
        n=0
        while :; do
            "$@" >/tmp/bko-fetch.log 2>&1; r=$?
            [ "$r" -ne 0 ] && [ $n -lt 10 ] &&
                why=$(grep -m1 -E "Unable to update repository|Error updating repositories|An error occurred while fetching package|Failure when receiving data|missing or size mismatch|Repo extraction failed|Error extracting the archive|[Tt]imed? ?out|Transfer closed with|No address record|Connection (reset|refused)" /tmp/bko-fetch.log) ||
                break
            n=$((n + 1)); say "a download failed: $1 $2 again in 60 s ($n of 10): $(printf '%s' "$why" | tr -d '\r')"; sleep 60
            [ "$2" = update ] || pkg update -f >/dev/null 2>&1
        done
        cat /tmp/bko-fetch.log; rm -f /tmp/bko-fetch.log
        return "$r"
    }
    fetched pkg update -f || exit 1
    fetched pkg upgrade -y || exit 1
    # The base system: DragonFly publishes it in binary only as each point
    # release's install image, and its fixes land on the release branch in
    # between.  So it is rebuilt from that branch's head, as DragonFly's own
    # upgrade steps do it (buildworld, buildkernel, installkernel,
    # installworld, upgrade), unless that is what it runs: /var/db/bko-base
    # holds the commit the last rebuild came from (before the first, the
    # release's tag stands for it).  A rebuild that fails, installworld half
    # done included, fails the update, whose overlay vm-update throws away.
    # From DragonFly's mirror on GitHub, over HTTPS: its own git server
    # (/usr/Makefile's) speaks only git://, which nothing authenticates.
    # git only for this, then gone again: just what installing it added,
    # since pkg autoremove would also take most of the guest's own
    # packages, which its install marks automatic.
    branch=DragonFly_RELEASE_$(uname -r | sed 's/-.*//; s/\./_/')
    repo=https://github.com/DragonFlyBSD/DragonFlyBSD.git
    gitpkgs=
    if ! has git; then
        pkg query %n | sort >/tmp/bko-pkgs && fetched pkg install -y git-lite || exit 1
        gitpkgs=$(pkg query %n | sort | comm -13 /tmp/bko-pkgs -)
    fi
    # lsremote REF: REF's commit at $repo (nothing when it has none), git
    # ls-remote run again while it fails, up to 10 times 30 s apart.  Its
    # stderr goes to /tmp first: a try tried again is one line, its first
    # fatal: or error: line, and the last try's stderr is printed whole.
    lsremote() {
        n=0
        until l=$(git ls-remote $repo "$1" 2>/tmp/bko-lsremote.err); do
            n=$((n + 1))
            if [ $n -gt 10 ]; then
                cat /tmp/bko-lsremote.err >&2; rm -f /tmp/bko-lsremote.err
                say "git ls-remote $repo $1 kept failing" >&2; return 1
            fi
            why=$(grep -m1 -E '^(fatal|error): ' /tmp/bko-lsremote.err | tr -d '\r')
            say "git ls-remote $repo failed: again in 30 s ($n of 10): ${why:-no fatal: or error: line}" >&2; sleep 30
        done
        cat /tmp/bko-lsremote.err >&2; rm -f /tmp/bko-lsremote.err
        printf '%s\n' "$l" | cut -f1
    }
    head=$(lsremote refs/heads/$branch) || exit 1
    [ -n "$head" ] || { say "no $branch at $repo"; exit 1; }
    if [ -f /var/db/bko-base ]; then
        built=$(cat /var/db/bko-base)
    else
        tag=$(uname -v | sed -n 's/^DragonFly \(v[0-9.]*\)-RELEASE .*/\1/p')
        built=$(lsremote "refs/tags/$tag^{}") || exit 1
    fi
    if [ "$head" = "$built" ]; then
        say "base system: current, $branch at $head"
    else
        say "base system: rebuilding from $branch at $head (built from ${built:-?})"
        # What a rebuild cut short left (src-create-shallow won't clone
        # over a /usr/src).
        rm -rf /usr/src /usr/obj/* || exit 1
        # Again, up to 5 times a minute apart, when the clone fails: GitHub
        # or the way there cutting it off (git keeps nothing of a failed one).
        # Its stderr goes to /tmp first, as lsremote's: a try tried again is
        # one line, and the last try's stderr is printed whole.
        n=0
        until make -C /usr src-create-shallow BRANCH=$branch GITURL_SRC=$repo >/dev/null 2>/tmp/bko-clone.err; do
            n=$((n + 1))
            [ $n -le 5 ] || { cat /tmp/bko-clone.err >&2; rm -f /tmp/bko-clone.err; exit 1; }
            why=$(grep -m1 -E '^(fatal|error): ' /tmp/bko-clone.err | tr -d '\r')
            say "the shallow clone of $repo failed: again in 60 s ($n of 5): ${why:-no fatal: or error: line}"; sleep 60
            rm -rf /usr/src || exit 1
        done
        cat /tmp/bko-clone.err >&2; rm -f /tmp/bko-clone.err
        commit=$(git -C /usr/src rev-parse HEAD) || exit 1
        # The running kernel's configuration: the release's is X86_64_GENERIC.
        k=$(uname -i)
        [ -f /usr/src/sys/config/$k ] || { say "no kernel configuration $k in /usr/src"; exit 1; }
        # The log goes with the objects: the sources, objects and log take
        # some 3 GB, which trim.sh's zeroing hands back after the reboot.
        # The kernel and modules stripped, as kernel.old is: with their debug
        # symbols the release's take twice the room, and /boot has 1 GiB,
        # kernel.old in it too.  Each step's start goes to the output, for
        # its time: buildworld prints none.
        n=$(sysctl -n hw.ncpu) log=/usr/obj/bko-build.log
        mk() {
            say "base system: make $* ($(date +%T))"
            (cd /usr/src && make "$@") >>$log 2>&1 || { tail -n 30 $log; say "base system: make $* failed"; exit 1; }
        }
        mk -j$n buildworld
        mk -j$n buildkernel KERNCONF=$k
        mk installkernel KERNCONF=$k INSTALLSTRIPPED=1
        mk installworld
        mk upgrade
        echo "$commit" >/var/db/bko-base
        # The sshd still running hands each new connection to the binaries
        # just replaced, which needn't match it: the new one takes over.
        /etc/rc.d/sshd restart >/dev/null || exit 1
        rm -rf /usr/src /usr/obj/*
        step "base system: rebuilt from $branch at $commit ($(date +%T)), running from the next boot"
    fi
    [ -z "$gitpkgs" ] || pkg delete -y $gitpkgs || exit 1
    pkg clean -ay || exit 1
    # t2-section: prologue
    ;;
OpenBSD)
    # t2-section: OpenBSD
    # Not while the kernel is relinked (KARL), as every boot does, starting
    # late: two relinks at once break each other.  So wait for 30 s with
    # none, patch, and then relink again until it works (syspatch's own
    # relink fails when it collides with one, and the first run after a
    # failed one fails too).
    quiet() {
        n=0 t=0
        while [ $n -lt 3 ]; do
            if pgrep -qf reorder_kernel; then n=0; else n=$((n + 1)); fi
            t=$((t + 1)); [ $t -lt 180 ] || { say "reorder_kernel never ended"; return 1; }
            sleep 10
        done
    }
    quiet || exit 1
    # syspatch updates itself first when it has to, and must then run again
    # (exit 2).  Exit 1 also when only its relink failed: retried below.
    for i in 1 2 3; do
        missing=$(syspatch -c) || { say "syspatch -c failed"; exit 1; }
        [ -n "$missing" ] || break
        syspatch; [ $? -le 2 ] || exit 1
    done
    missing=$(syspatch -c) || { say "syspatch -c failed"; exit 1; }
    [ -z "$missing" ] || { say "patches still missing:" $missing; exit 1; }
    for i in 1 2 3; do
        quiet || exit 1
        /usr/libexec/reorder_kernel && break
        [ $i -lt 3 ] || { say "the kernel relink keeps failing"; exit 1; }
    done
    pkg_add -u -I || exit 1
    # t2-section: prologue
    ;;
NetBSD)
    # t2-section: NetBSD
    if has apk; then
        # AlpineBSD.  Its kernel (netbsd-kernel-generic-bin: NetBSD's own
        # build of the release) and its base (netbsd-base, built from the
        # release's sources) are apk packages, upgraded with the rest.
        # apk checks TLS against ca-certificates-bundle, which apk-tools
        # depends on: a guest without its file gets it first with the check
        # off, the package's signature still checked against the repository
        # key.  ca-certificates: the same roots, one file each and hashed in
        # /etc/ssl/certs, for other TLS clients.  openssh-sftp-server: the
        # sftp-server dropbear runs for scp and sftp, which a guest built
        # before netbsd/install.sh added it lacks.  apk update, not add -U:
        # add goes on with the old index when a repository can't be fetched.
        if [ ! -s /etc/ssl/certs/ca-certificates.crt ]; then
            step "fetching the CA certificates unchecked"
            apk add -U --check-certificate=no ca-certificates-bundle &&
                apk fix --check-certificate=no ca-certificates-bundle || exit 1
        fi
        apk update && apk add ca-certificates openssh-sftp-server && apk upgrade || exit 1
        # The kernel package's version needn't be its kernel's: 11.1-r0
        # (2026-11) holds 11.0's, the Jul 30 build, beside an 11.1 base.
        # Nothing here can mend that; say so, rather than leave it to be
        # found in uname after the reboot.
        k=$(strings /netbsd | sed -n 's/^NetBSD \([0-9][0-9.]*\) (.*/\1/p' | head -n 1)
        p=$(apk info -v 2>/dev/null | sed -n 's/^netbsd-kernel-generic-bin-\([0-9.]*\)-r[0-9]*$/\1/p')
        [ "$k" = "$p" ] ||
            say "AlpineBSD's netbsd-kernel-generic-bin $p holds NetBSD ${k:-?}'s kernel; the reboot runs that"
    else
        # NetBSD, installed from a release's base sets.  netbsd/install.sh
        # now adds what updates it; for a guest built before that, the
        # first update does: the CA certificates its base set ships
        # (certctl); IPv4 first (a network that hands out an IPv6 address
        # leading nowhere, as QEMU's user network did before vm-run turned
        # its IPv6 off, stalls a download); pkgin, from pkgsrc's binary
        # packages for this release; and sysupgrade.  Then the base system
        # from the release branch's newest build (security fixes within
        # days, though with SHA512 sums only, unsigned: fetched over TLS
        # from NetBSD's CDN), and the packages.  etcupdate, which asks
        # about every changed file, stays out: postinstall fixes what a
        # newer base needs of /etc (obsolete files, mtree's lists, the
        # certificates' hashes) and the rc.d scripts and /etc/defaults,
        # which belong to the etc set (a daily's new /etc/rc.d/network or
        # /etc/defaults/rc.conf fails postinstall's rc or defaults check
        # otherwise, t2v-20261117T1639-dc6b, t2v-20261227T2020-69ee; local
        # settings live in rc.conf, never in rc.d or defaults).
        arch=$(uname -m) rel=$(uname -r | sed 's/_.*//')
        # The running kernel's configuration, "(GENERIC)" in uname -v:
        # KERNEL=AUTO would need config(1), from the comp set, not here.
        kernel=$(uname -v | sed -n 's/.*(\([A-Za-z0-9_]*\)).*/\1/p')
        if [ -z "$(ls /etc/openssl/certs)" ]; then
            certctl rehash || exit 1
            step "certctl rehash: the base set's CA certificates"
        fi
        if ! grep -q '^ip6addrctl_policy=ipv4_prefer' /etc/rc.conf; then
            printf 'ip6addrctl=YES\nip6addrctl_policy=ipv4_prefer\n' >>/etc/rc.conf
            step "rc.conf: IPv4 first"
        fi
        /etc/rc.d/ip6addrctl start >/dev/null || exit 1
        pkgs=https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/$arch/$rel/All
        if ! has pkgin; then
            step "installing pkgin and sysupgrade from $pkgs"
            PKG_PATH=$pkgs pkg_add pkgin || exit 1
        fi
        # pkgin follows the release the guest runs (11.0 to 11.1: from the
        # update after the one that brought the new base), once pkgsrc has
        # packages for it: the branch can say 11.2 before pkgsrc does.  Only
        # a guest whose repository isn't this release's asks: the summary
        # pkgin reads first, pkg_summary.bz2 (ftp follows the CDN's
        # redirects, amd64 to x86_64 and on to the quarterly branch).  A 404
        # is "not yet"; any other failure is tried again, and said with
        # ftp's own words: once, the probe of a guest already on 11.1's
        # repository failed, silently, as "no packages"
        # (t2v-20261118T0942-226e, choubox), every other run's got through.
        repo=$(cat /usr/pkg/etc/pkgin/repositories.conf 2>/dev/null)
        if [ "$repo" != "$pkgs" ]; then
            got= n=0
            while [ $n -lt 3 ]; do
                n=$((n + 1))
                if err=$(ftp -V -o /dev/null "$pkgs/pkg_summary.bz2" 2>&1 >/dev/null); then got=yes; break; fi
                case $err in *"404 Not Found"*) got=no; break ;; esac
                sleep 10
            done
            case $got in
            yes)
                echo "$pkgs" >/usr/pkg/etc/pkgin/repositories.conf || exit 1
                step "pkgin's repository is $pkgs" ;;
            no) say "no packages at $pkgs yet: pkgin stays on $repo" ;;
            *) say "$pkgs/pkg_summary.bz2 didn't download ($(echo $err)): pkgin stays on $repo" ;;
            esac
        fi
        has sysupgrade || pkgin -y install sysupgrade || exit 1
        releasedir=https://nycdn.netbsd.org/pub/NetBSD-daily/netbsd-${rel%%.*}/latest/$arch
        cat >/usr/pkg/etc/sysupgrade.conf.new <<EOF
RELEASEDIR="$releasedir"
KERNEL=${kernel:-GENERIC}
SETS=AUTO
POSTINSTALL_AUTOFIX="obsolete mtree opensslcertsrehash rc defaults"
ETCUPDATE=no
AUTOCLEAN=yes
EOF
        if cmp -s /usr/pkg/etc/sysupgrade.conf.new /usr/pkg/etc/sysupgrade.conf; then
            rm -f /usr/pkg/etc/sysupgrade.conf.new
        else
            mv /usr/pkg/etc/sysupgrade.conf.new /usr/pkg/etc/sysupgrade.conf || exit 1
            step "sysupgrade.conf: the netbsd-${rel%%.*} daily, kernel ${kernel:-GENERIC}"
        fi
        # The build's checksums, sets' and kernels': the same as at the last
        # sysupgrade, and there's nothing new to install (sysupgrade would
        # fetch and extract every set again, some 500 MiB of writes).  Each
        # is tried five times, 30 s apart, and the last failure is said with
        # ftp's own words: both attempts of t2v-20261209T0015-4bb8 (clementi)
        # failed here within seconds, with ftp's output thrown away and
        # nothing said.  (ftp follows "latest"'s redirect to the dated build,
        # the same relative 302 as cdn.netbsd.org's amd64 -> x86_64.)
        sums=/var/db/bko-netbsd-daily.sha512
        daily_sum() {
            n=0
            until err=$(ftp -V -o "$sums.$1" "$releasedir/binary/$1/SHA512" 2>&1); do
                n=$((n + 1))
                [ $n -lt 5 ] || { say "$releasedir/binary/$1/SHA512 didn't download ($(echo $err))"; return 1; }
                sleep 30
            done
        }
        daily_sum sets && daily_sum kernel &&
            cat $sums.sets $sums.kernel >$sums.new || { rm -f $sums.sets $sums.kernel $sums.new; exit 1; }
        rm -f $sums.sets $sums.kernel
        if cmp -s $sums.new $sums; then
            say "the netbsd-${rel%%.*} daily is the one installed: no sysupgrade"
            rm -f $sums.new
        else
            sysupgrade auto || exit 1
            mv $sums.new $sums || exit 1
            step "base system: sysupgrade to the netbsd-${rel%%.*} daily"
            # The sshd still running hands each new connection to the
            # binaries just replaced, which needn't match it: the new one
            # takes over.  (Its pid file comes a moment after start returns.)
            /etc/rc.d/sshd restart >/dev/null || exit 1
            n=0; until /etc/rc.d/sshd status >/dev/null 2>&1; do
                n=$((n + 1)); [ $n -lt 15 ] || { say "sshd didn't come back"; exit 1; }; sleep 1
            done
        fi
        pkgin -y update && pkgin -y upgrade && pkgin -y clean || exit 1
    fi
    # t2-section: prologue
    ;;
SunOS)
    # t2-section: SunOS
    # A new boot environment when the update needs one; the reboot after
    # this activates it.  4: nothing to update.
    # Boot environments: each update that makes one leaves the last behind,
    # so only the newest two are kept (the running one and the one before),
    # never one marked N (running) or R (next boot).  beadm list -H:
    # name;uuid;flags;mountpoint;space;policy;created (seconds).  The
    # fields stay ;-separated through the sort: an inactive one's flags
    # are empty, which whitespace would fold away (OpenIndiana 2026.10's
    # beadm, GuestTest2 t2v-20261204T0725-2db8: it destroyed "").
    beadm list -H 2>/dev/null | awk -F';' '{ print $7 ";" $3 ";" $1 }' | sort -t';' -k1,1rn |
        awk -F';' 'NR > 2 && $3 != "" && $2 !~ /[NR]/ { print $3 }' |
    while read -r be; do
        say "removing the old boot environment $be"
        beadm destroy -Ffs "$be" || exit 1
    done || exit 1
    # The boot environments' snapshots: an update leaves two (pkg's own and
    # the new environment's origin), and beadm destroy takes only the origin
    # of the one it destroys.  The rest, the installer's too, stay on the
    # running one and keep all it ever replaced (oi2610, GuestTest2
    # t2v-20261225T0654-dcbb: ~6.9 GB of a 16 GiB pool, no room left for pkg
    # refresh).  So each that no dataset in the pool is a clone of, and that
    # nobody holds (userrefs 0), goes.  An origin has one field, a snapshot
    # two, tab-separated; with no snapshots, zfs says so on stderr.  Without
    # the whole list of origins nothing is destroyed.  Snapshots only: a name
    # with no @ stops the update, and zfs destroy gets no -r, -R or -f.
    root=$(zfs list -H -o name /) || { say "can't tell which dataset / is"; exit 1; }
    case $root in
    */*/*) ;;
    *) say "/ is no boot environment's dataset: $root"; exit 1 ;;
    esac
    origins=$(zfs list -H -o origin -t filesystem,volume -r "${root%%/*}") && [ -n "$origins" ] ||
        { say "can't list the origins in the pool ${root%%/*}"; exit 1; }
    snaps=$(zfs list -H -o name,userrefs -t snapshot -r "${root%/*}" 2>&1) ||
        { say "can't list the snapshots in ${root%/*}: $snaps"; exit 1; }
    old=$(printf '%s\n' "$origins" "$snaps" | awk -F'\t' '
        NF < 2 { origin[$1] = 1; next }
        $2 == "0" && !($1 in origin) { print $1 }') || exit 1
    if [ -n "$old" ]; then
        say "removing the boot environments' old snapshots: $(printf '%s\n' "$old" | awk 'END { print NR }')"
        printf '%s\n' "$old" | while IFS= read -r snap; do
            case $snap in
            ?*@?*) zfs destroy "$snap" || { say "can't destroy the snapshot $snap"; exit 1; } ;;
            *) say "not a snapshot: $snap"; exit 1 ;;
            esac
        done || exit 1
    fi
    # Downloads not kept once installed: OpenIndiana's image doesn't flush
    # them (a first update there is ~5 GiB of cache in the overlay).
    pkg set-property flush-content-cache-on-success True || exit 1
    # A publisher's repository that pkg update can't reach is only a warning
    # (pkg.openindiana.org's "Framework stall", GuestTest2
    # t2v-20261118T2305-edbb): it plans from the catalog it had, says "No
    # updates available" and exits 4, as with nothing to update.  So the
    # catalogs are refreshed first, tried again while the network or the
    # repository may still be coming back, and pkg update's own errors in
    # reaching one fail the update: after exit 4 (nothing done) tried again,
    # after 0 (updated from an old catalog) at once.  Each try's output goes
    # to /tmp first: a try tried again is one line, the first of its lines
    # that says why (its own lines never reach the log, for GuestTest2's
    # sweep), and the last try's output is printed whole.  No grep -m: not
    # every illumos grep has it.
    unreached() {
        grep -Eq 'Unable to contact|Errors were encountered when attempting|Framework (stall|error)' /tmp/bko-pkg.log
    }
    # A full disk is no network problem and no later try mends it: at once
    # (oi2610, t2v-20261225T0654-dcbb: pkg refresh's OSError, 10 tries, then
    # "a publisher's repository can't be reached").
    full() {
        grep -q 'No space left on device' /tmp/bko-pkg.log || return 0
        cat /tmp/bko-pkg.log; say "$1 failed: the guest's disk is full"; exit 1
    }
    tries=0
    while :; do
        pkg refresh --full >/tmp/bko-pkg.log 2>&1; rc=$?
        full "pkg refresh --full"
        if [ "$rc" -ne 0 ]; then
            what="pkg refresh --full failed"
        elif unreached; then
            what="pkg refresh --full couldn't reach a publisher's repository"
        else
            pkg update -v >/tmp/bko-pkg.log 2>&1; rc=$?
            full "pkg update"
            [ "$rc" -eq 0 ] || [ "$rc" -eq 4 ] || { cat /tmp/bko-pkg.log; say "pkg update failed ($rc)"; exit 1; }
            unreached || break
            [ "$rc" -eq 4 ] || { cat /tmp/bko-pkg.log; say "pkg update couldn't reach a publisher's repository"; exit 1; }
            what="pkg update couldn't reach a publisher's repository"
        fi
        tries=$((tries + 1))
        [ $tries -lt 10 ] || { cat /tmp/bko-pkg.log; say "a publisher's repository can't be reached"; exit 1; }
        why=$(grep -E 'Unable to contact|Errors were encountered when attempting|Framework (stall|error)' /tmp/bko-pkg.log | head -n 1)
        [ -n "$why" ] || why=$(grep '^pkg: ' /tmp/bko-pkg.log | head -n 1)
        say "$what (try $tries of 10): ${why:-no pkg: or error line}"
        sleep 30
    done
    cat /tmp/bko-pkg.log; rm -f /tmp/bko-pkg.log
    # t2-section: prologue
    ;;
Haiku)
    # t2-section: Haiku
    # Each update keeps the packages it replaced in a state folder, to boot
    # back into from the boot menu: the last update's go first, as the
    # running system doesn't use them.  Updates to packages in use (haiku,
    # the kernel's) take effect at the reboot after this.
    rm -rf /boot/system/packages/administrative/state_* || exit 1
    # A repository pkgman can't refresh is only a warning, and the sync
    # then goes by the old index ("Nothing to do", exit 0): an error here,
    # retried while the network may still be coming up.
    unrefreshed() { grep -Eq 'Refreshing repository .* failed|Skipping\.' /tmp/bko-pkgman.log; }
    tries=0
    until pkgman refresh >/tmp/bko-pkgman.log 2>&1 && ! unrefreshed; do
        tries=$((tries + 1))
        [ $tries -lt 20 ] || { cat /tmp/bko-pkgman.log; say "the repositories can't be refreshed"; exit 1; }
        sleep 15
    done
    pkgman full-sync -y >/tmp/bko-pkgman.log 2>&1; rc=$?
    cat /tmp/bko-pkgman.log
    [ $rc -eq 0 ] || exit 1
    ! unrefreshed || { say "a repository couldn't be refreshed"; exit 1; }
    # t2-section: prologue
    ;;
Redox)
    # t2-section: Redox
    # Every installed package: kernel, initfs and relibc too (the boot
    # loader's stages in the boot partitions only redox_installer writes).
    # --yes, as nothing may ask.  pkg exits 0 whatever happens (2026-11),
    # so its errors are read from what it says, with case: grep panics on
    # Redox today.  Under --yes, pkg doesn't retry a download that times
    # out ("Download error: ... timed out"), which is common: again, here.
    # A try tried again is one line, its first line that says so (its own
    # lines never reach the log, for GuestTest2's sweep); the last try's
    # output is printed whole.  Its line by read and case, not grep.
    tries=0
    while :; do
        pkg --yes update >/tmp/bko-pkg.log 2>&1; rc=$?
        case $(cat /tmp/bko-pkg.log) in
        *"Download error"*|*"timed out"*)
            tries=$((tries + 1))
            [ $tries -lt 5 ] || { cat /tmp/bko-pkg.log; say "pkg's downloads timed out $tries times"; exit 1; }
            why=
            while IFS= read -r l; do
                case $l in *"Download error"*|*"timed out"*) why=$l; break ;; esac
            done </tmp/bko-pkg.log
            say "a download timed out: again in 20 s ($tries of 4): $why"
            sleep 20; continue ;;
        esac
        cat /tmp/bko-pkg.log
        case $(cat /tmp/bko-pkg.log) in
        *error:*|*Error:*) say "pkg failed"; exit 1 ;;
        esac
        [ $rc -eq 0 ] || { say "pkg exited $rc"; exit 1; }
        break
    done
    rm -rf /tmp/pkg_download /tmp/bko-pkg.log
    # t2-section: prologue
    ;;
*)
    say "no updater for $(uname)"; exit 3 ;;
esac
if [ -n "$nilfs" ]; then
    # Once more for what dist-upgrade and autoremove replaced, so that the
    # image leaves with that room free, then the cleaner as it was.
    reclaim
    nilfs-clean -r "$nilfs" || exit 1
fi
say "updated"
