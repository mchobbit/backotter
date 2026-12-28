#!/bin/sh
# Run inside a BackOtter test guest by vm-update (ssh ... sh -s), before
# update/in-guest.sh and again after the reboot: print what the guest has
# installed, one typed line each.
#
#   pkg NAME VERSION [ARCH]    a package of its package manager (Portage:
#                              the CHOST for ARCH; Ubuntu Core: a snap's
#                              revision, VERSION+rREV TRACKING NOTES)
#   nix-pkg NAME VERSION       a store path in NixOS's (or Guix System's)
#                              system closure
#   nix-system PATH            NixOS's (or Guix System's) system profile
#   syspatch ID                an OpenBSD patch applied
#   base NAME VALUE            what no package manager lists: the base system
#                              of a BSD (a kernel's or libc's sha256, a release
#                              string), and "base pm KIND", the kind of listing
#   unknown [WHY]              alone: this guest can't be listed
#
# vm-update compares the two listings (the merge rule: anything that differs
# means a merge), and update/fingerprint.py reads the second.  So a listing
# that isn't whole says unknown instead: a part of one could hide a change.
# Each listing only reads; pkg -N first, as any other pkg command installs
# pkg on a guest that has none.

PATH=/usr/local/sbin:/usr/local/bin:/usr/pkg/sbin:/usr/pkg/bin:/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/bin:/run/current-system/profile/bin:/run/current-system/profile/sbin:$PATH
LC_ALL=C
export PATH LC_ALL
has() { command -v "$1" >/dev/null 2>&1; }
# The whole listing is captured, so what stops it is its last line.
fail() { echo "unknown $*"; exit 1; }
# Each line of $1, or none (printf would make one of an empty listing).
lines() { [ -z "$1" ] || printf '%s\n' "$1"; }

# name-version as "pkg NAME VERSION": the version starts at the first
# "-DIGIT" (pkg_info's and pkgsrc's names).
pkg_dash() { awk '{ i = match($0, /-[0-9]/); if (i) print "pkg", substr($0, 1, i - 1), substr($0, i + 1); else print "pkg", $0, "-" }'; }

pkg_apk() {
    x=$(apk info -v 2>/dev/null) || fail "apk info -v failed"
    lines "$x" | sed 's/^\(.*\)-\([^-]*-r[0-9]*\)$/pkg \1 \2/'
}
# Portage's database of what is installed: /var/db/pkg/CATEGORY/PF, PF
# being NAME-VERSION[-rN], with its CHOST in a file of that name.  The bare
# NAME, as bko-holt's dump has it (docs/design/gentoo.md, decision 4).  A
# merge under way (CATEGORY/-MERGING-PF) is a listing that isn't whole.
portage_dirs() {
    for d in /var/db/pkg/*/*; do
        [ -d "$d" ] || continue
        case ${d##*/} in
        -MERGING-*) echo "-MERGING- ${d#/var/db/pkg/}" ;;
        *) echo "${d##*/} $(cat "$d/CHOST" 2>/dev/null)" ;;
        esac
    done
}
pkg_portage() {
    x=$(portage_dirs)
    [ -n "$x" ] || fail "/var/db/pkg lists nothing"
    lines "$x" | awk '$1 == "-MERGING-" { print "unknown a merge under way:", $2; exit 1 }
                      { i = match($1, /-[0-9]+(\.[0-9]+)*[a-z]?(_(alpha|beta|pre|rc|p)[0-9]*)*(-r[0-9]+)?$/)
                        if (!i) { print "unknown a package name without a version:", $1; exit 1 }
                        print "pkg", substr($1, 1, i - 1), substr($1, i + 1), $2 }'
}
# Slackware's pkgtools: one file a package in /var/lib/pkgtools/packages,
# named NAME-VERSION-ARCH-BUILD (no dash in the last three), as bko-holt's
# dump splits it (docs/design/slackware.md).  The version is VERSION-BUILD,
# so a rebuild (the same VERSION, a new BUILD) is a change.
pkg_pkgtools() {
    x=$(ls /var/lib/pkgtools/packages) || fail "/var/lib/pkgtools/packages can't be listed"
    [ -n "$x" ] || fail "/var/lib/pkgtools/packages lists nothing"
    lines "$x" | awk '{ n = split($0, a, "-"); if (n < 4) { print "unknown a package name without version, arch and build:", $0; exit 1 }
                        name = a[1]; for (i = 2; i <= n - 3; i++) name = name "-" a[i]
                        print "pkg", name, a[n - 2] "-" a[n], a[n - 1] }'
}
# ABRoot (Vanilla OS; docs/design/vanillaos.md): the present root's own dpkg
# database, its var/lib/dpkg/status, which /var (vos-var, shared by both
# roots) hides: read through a bind mount of / alone, read-only like /.  A
# root `abroot upgrade` wrote has one (the image's); the installer's root
# has none, only the install's copy on /var, which is read then.  Then the
# image the root was made from, /abimage.abr's digest: an image can change
# with no package's version.
pkg_abroot() {
    f=/var/lib/dpkg/status
    if d=$(mktemp -d 2>/dev/null); then
        if mount --bind -o ro / "$d" 2>/dev/null; then
            [ ! -f "$d/var/lib/dpkg/status" ] || f=$d/var/lib/dpkg/status
        else
            rmdir "$d"; d=
        fi
    else
        d=
    fi
    x=$(awk -v RS= -F'\n' '{ p = v = a = s = ""
            for (i = 1; i <= NF; i++) {
                if ($i ~ /^Package: /) p = substr($i, 10)
                else if ($i ~ /^Version: /) v = substr($i, 10)
                else if ($i ~ /^Architecture: /) a = substr($i, 15)
                else if ($i ~ /^Status: /) s = substr($i, 9)
            }
            n = split(s, w, " ")
            if (p != "" && n == 3 && w[3] == "installed") print "pkg", p, v, a }' "$f")
    rc=$?
    if [ -n "$d" ]; then umount "$d"; rmdir "$d"; fi
    [ $rc -eq 0 ] && [ -n "$x" ] || fail "no installed package in the root's dpkg status"
    lines "$x"
    x=$(sed -n 's/.*"digest" *: *"\([^"]*\)".*/\1/p' /abimage.abr 2>/dev/null)
    [ -n "$x" ] || fail "no image digest in /abimage.abr"
    echo "base abimage $x"
}
# SteamOS 3 (docs/design/steamos.md): the booted slot's packages, from the
# pacman database in its image (/usr/lib/holo/pacmandb, which pacman.conf
# names); then the slot booted and each slot's build, "base steamos-KEY
# VALUE": an update rewrites the other slot whole and boots it.  The other
# rootfs is read through a read-only mount of it in a mount namespace of its
# own.
pkg_steamos() {
    x=$(pacman -Q) || fail "pacman -Q failed"
    [ -n "$x" ] || fail "pacman -Q lists nothing"
    lines "$x" | sed 's/^/pkg /'
    s=$(holo-bootconf this-image 2>/dev/null || steamos-bootconf this-image 2>/dev/null)
    case $s in A) o=B ;; B) o=A ;; *) fail "bootconf this-image says '$s'" ;; esac
    echo "base steamos-booted $s"
    x=$(steamos_build </etc/os-release) || fail "no BUILD_ID in /etc/os-release"
    y=$(unshare -m sh -c 'mount -t tmpfs none /run && mkdir /run/r && mount -t btrfs -o ro,rescue=nologreplay "$1" /run/r && cat /run/r/etc/os-release' \
        sh "$(readlink -f "/dev/disk/by-partsets/$o/rootfs")" 2>/dev/null) || fail "slot $o's rootfs can't be read"
    y=$(lines "$y" | steamos_build) || fail "no BUILD_ID in slot $o's os-release"
    if [ "$s" = A ]; then a=$x b=$y; else a=$y b=$x; fi
    echo "base steamos-A $a"
    echo "base steamos-B $b"
}
# os-release on stdin as VERSION_ID/BUILD_ID/VARIANT_ID; fails without a BUILD_ID.
steamos_build() {
    awk -F= '{ gsub(/"/, "", $2); v[$1] = $2 }
             END { if (v["BUILD_ID"] == "") exit 1; print v["VERSION_ID"] "/" v["BUILD_ID"] "/" v["VARIANT_ID"] }'
}
pkg_query() {
    x=$(pkg query '%n %v') || fail "pkg query failed"
    lines "$x" | sed 's/^/pkg /'
}
# Ubuntu Core (docs/design/ubuntu-core.md): snaps, not packages.  Every
# revision snapd keeps (snap list --all: the current one and the disabled,
# which snap revert brings back), as "pkg NAME VERSION+rREV TRACKING NOTES":
# a refresh moves the revision, not always the version (pc's 24-0.1 is
# revision 178 and 196).  Then modeenv's base, gadget, current kernels and
# recovery systems, as "base snapcore-KEY VALUE": what boots, which a
# refresh or a new recovery system moves.
pkg_snapcore() {
    x=$(snap list --all 2>&1) || fail "snap list --all failed"
    y=$(lines "$x" | awk 'NR == 1 { if ($1 != "Name" || $3 != "Rev" || $6 != "Notes") { bad = 1; print "unknown snap list --all printed:", substr($0, 1, 60); exit 1 }; next }
                         NF != 6 { bad = 1; print "unknown snap list --all printed:", substr($0, 1, 60); exit 1 }
                         { print "pkg", $1, $2 "+r" $3, $4, $6; n++ }
                         END { if (!bad && !n) { print "unknown snap list --all listed nothing"; exit 1 } }') ||
        { lines "$y" | sed -n '$p'; exit 1; }
    lines "$y"
    for k in base gadget current_kernels current_recovery_systems; do
        v=$(sed -n "s/^$k=//p" /var/lib/snapd/modeenv | head -n 1)
        [ -n "$v" ] || fail "no $k in /var/lib/snapd/modeenv"
        echo "base snapcore-$k $v"
    done
}
# systemd-sysupdate (KDE Linux, GNOME OS; docs/design/kde-linux.md): no
# packages; the OS image is the unit.  The image's name, the version booted
# and every version installed (newest first; not one whose download isn't
# finished, partial or pending, which list names too), as
# "base sysupdate-KEY VALUE".
pkg_sysupdate() {
    x=$(sed -n 's/^IMAGE_ID=//p' /etc/os-release | tr -d '"')
    echo "base sysupdate-image ${x:--}"
    x=$(sed -n 's/^IMAGE_VERSION=//p' /etc/os-release | tr -d '"')
    [ -n "$x" ] || fail "no IMAGE_VERSION in /etc/os-release"
    echo "base sysupdate-booted $x"
    x=$(/usr/lib/systemd/systemd-sysupdate --offline --json=short list 2>/dev/null </dev/null) || fail "systemd-sysupdate list failed"
    vs=
    for x in $(lines "$x" | sed -n 's/.*"all":\[\([^]]*\)\].*/\1/p' | tr -d '" ' | tr , ' '); do
        case $(/usr/lib/systemd/systemd-sysupdate --offline --json=short list "$x" 2>/dev/null </dev/null) in
        *'"partial":true'* | *'"pending":true'*) ;;
        *'"installed":true'*) vs=$vs${vs:+,}$x ;;
        esac
    done
    [ -n "$vs" ] || fail "systemd-sysupdate lists no version installed"
    echo "base sysupdate-versions $vs"
}

# Tiny Hat (docs/design/tinyhat.md): an image, not an installation.  No
# update between releases (vm-update refuses tinyhat64); a release is a new
# squashfs.  So besides pacman's database (the squashfs's, with what the
# overlay upper installed), what boots, from TINYHAT (p2, which the initramfs
# detaches; /run/tinyhat/bootdev names it): "base tinyhat-version"
# (os-release's VERSION_ID), "base tinyhat-sfs" (tinyhat/root.sfs's
# SHA-256) and "base tinyhat-kernel" (boot/vmlinuz's version, from its
# bzImage header), read through a read-only mount of p2 in a mount namespace
# of its own.
pkg_tinyhat() {
    x=$(pacman -Q) || fail "pacman -Q failed"
    [ -n "$x" ] || fail "pacman -Q lists nothing"
    lines "$x" | sed 's/^/pkg /'
    x=$(sed -n 's/^VERSION_ID=//p' /etc/os-release | tr -d '"')
    [ -n "$x" ] || fail "no VERSION_ID in /etc/os-release"
    echo "base tinyhat-version $x"
    dev=$(cat /run/tinyhat/bootdev 2>/dev/null)
    [ -b "$dev" ] || fail "no TINYHAT device in /run/tinyhat/bootdev"
    x=$(unshare -m sh -c 'd=$(mktemp -d) && mount -o ro "$1" "$d" || exit 1
        s=$(sha256sum <"$d/tinyhat/root.sfs" | cut -d" " -f1)
        k=$d/boot/vmlinuz
        o=$(od -An -tu2 -j526 -N2 "$k" 2>/dev/null | tr -d " ")
        v=$([ "$(od -An -c -j514 -N4 "$k" 2>/dev/null | tr -d " ")" = HdrS ] && [ -n "$o" ] &&
            dd if="$k" bs=1 skip=$((o + 512)) count=128 2>/dev/null | tr "\0" "\n" | head -n 1 | cut -d" " -f1)
        umount "$d"; rmdir "$d"
        echo "$s ${v:--}"' sh "$dev" 2>/dev/null) || fail "TINYHAT ($dev) can't be read"
    s=${x%% *} v=${x#* }
    case $s in *[!0-9a-f]* | '') s= ;; esac
    [ ${#s} -eq 64 ] || fail "no SHA-256 of TINYHAT's tinyhat/root.sfs"
    [ "$v" != - ] && [ -n "$v" ] || fail "no kernel version in TINYHAT's boot/vmlinuz"
    echo "base tinyhat-sfs $s"
    echo "base tinyhat-kernel $v"
}

listing() {
    if [ -e /etc/NIXOS ]; then
        echo "base pm nixos"
        sys=$(readlink -f /nix/var/nix/profiles/system)
        [ -n "$sys" ] || fail "no NixOS system profile"
        echo "nix-system $sys"
        x=$(nix-store -qR "$sys") || fail "nix-store -qR failed"
        # /nix/store/HASH-NAME-VERSION[-OUTPUT]
        lines "$x" | awk '{ s = $0; sub(/^\/nix\/store\/[^-]*-/, "", s); i = match(s, /-[0-9]/)
                            if (i) { v = substr(s, i + 1); sub(/-.*/, "", v); print "nix-pkg", substr(s, 1, i - 1), v } }' | sort -u
        return
    fi
    # Guix System: the same kinds of line as NixOS's, from its store.
    if [ -d /gnu/store ] && [ -d /var/guix/profiles ] && has guix; then
        echo "base pm guix"
        sys=$(readlink -f /var/guix/profiles/system)
        [ -n "$sys" ] || fail "no Guix system profile"
        echo "nix-system $sys"
        x=$(guix gc -R "$sys") || fail "guix gc -R failed"
        # /gnu/store/HASH-NAME-VERSION[-OUTPUT]
        lines "$x" | awk '{ s = $0; sub(/^\/gnu\/store\/[^-]*-/, "", s); i = match(s, /-[0-9]/)
                            if (i) { v = substr(s, i + 1); sub(/-.*/, "", v); print "nix-pkg", substr(s, 1, i - 1), v } }' | sort -u
        return
    fi
    # Ubuntu Core: snapd is its package manager, whatever else its base snap holds.
    if [ "$(uname)" = Linux ] && [ -f /var/lib/snapd/modeenv ] && grep -qs '^ID=ubuntu-core$' /etc/os-release && has snap; then
        echo "base pm snapcore"
        pkg_snapcore
        return
    fi
    # A sysupdate system, before the rest: the tools an image holds install nothing.
    if [ "$(uname)" = Linux ] && has updatectl && grep -qs '^IMAGE_VERSION=' /etc/os-release &&
        grep -qsE '^PathRelativeTo=(boot|esp|xbootldr)' /etc/sysupdate.d/*.transfer /usr/lib/sysupdate.d/*.transfer; then
        echo "base pm sysupdate"
        pkg_sysupdate
        return
    fi
    # Tiny Hat, before pacman: what boots is the image on TINYHAT.
    if [ "$(uname)" = Linux ] && grep -qsE '^ID="?tinyhat"?$' /etc/os-release; then
        echo "base pm tinyhat"
        pkg_tinyhat
        return
    fi
    # SteamOS, before pacman.
    if [ "$(uname)" = Linux ] && grep -qs '^ID=steamos$' /etc/os-release && [ -f /usr/lib/steamos-atomupd/client.conf ]; then
        echo "base pm steamos"
        pkg_steamos
        return
    fi
    case $(uname) in
    Linux)
        # Portage first, as in-guest.sh does: a Gentoo may have dpkg or rpm too.
        if [ -e /etc/gentoo-release ] && [ -d /var/db/pkg ]; then
            echo "base pm portage"
            pkg_portage
        # Slackware before the rest too: a full install has rpm (series ap).
        elif [ -e /etc/slackware-version ] && [ -d /var/lib/pkgtools/packages ]; then
            echo "base pm pkgtools"
            pkg_pkgtools
        # ABRoot (Vanilla OS) before dpkg: no apt or dpkg on the root (lpkg
        # locks them away), and the image's digest besides.
        elif [ -f /usr/share/abroot/abroot.json ] || has abroot; then
            echo "base pm abroot"
            pkg_abroot
        elif has apt-get && has dpkg-query; then
            # (BigLinux's apt-get and dnf are scripts that only exec pamac;
            # its rpm is real, with an empty database; its dpkg has no
            # dpkg-query beside it.)
            echo "base pm dpkg"
            x=$(dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version} ${Architecture}\n') || fail "dpkg-query failed"
            lines "$x" | awk '$1 ~ /^.i/ { print "pkg", $2, $3, $4 }'
        elif { has dnf && ! grep -qs '^exec pamac' "$(command -v dnf)"; } || has urpmi || { ! has pacman && has zypper; }; then
            echo "base pm rpm"
            x=$(rpm -qa --qf '%{NAME} %{EPOCHNUM}:%{VERSION}-%{RELEASE}.%{ARCH}\n') || fail "rpm -qa failed"
            lines "$x" | sed 's/^/pkg /'
        elif has pacman; then
            echo "base pm pacman"
            x=$(pacman -Q) || fail "pacman -Q failed"
            lines "$x" | sed 's/^/pkg /'
        elif has xbps-install; then
            echo "base pm xbps"
            x=$(xbps-query -l) || fail "xbps-query -l failed"
            lines "$x" | awk '{ print $2 }' | sed 's/^\(.*\)-\([^-]*\)$/pkg \1 \2/'
        elif has apk; then
            echo "base pm apk"
            pkg_apk
        elif has eopkg; then
            echo "base pm eopkg"
            # Solus: eopkg's database has a directory a package,
            # NAME-VERSION-RELEASE (NAME may hold dashes, VERSION none);
            # eopkg li prints names and summaries only.
            x=$(ls /var/lib/eopkg/package) || fail "no /var/lib/eopkg/package"
            lines "$x" | awk '/^.+-[^-]+-[0-9]+$/ { n = split($0, f, "-"); v = f[n - 1] "-" f[n]; print "pkg", substr($0, 1, length($0) - length(v) - 1), v; c++; next }
                              { print "unknown eopkg package directory:", substr($0, 1, 60); exit 1 }
                              END { if (!c) { print "unknown eopkg database lists no packages"; exit 1 } }'
        elif has moss; then
            echo "base pm moss"
            # moss lists under `pkg`: v0.26.10 (64070b2 and 05bd904) has no
            # `list`, so `moss list installed` is an unknown subcommand
            # (exit status 2).
            x=$(moss pkg list --installed) || fail "moss pkg list --installed failed (exit status $?)"
            # One a line, NAME VERSION-RELEASE - SUMMARY (styled only on a
            # tty).  Any other line, or none at all: not a whole listing.
            lines "$x" | awk '$2 ~ /[0-9]/ && $3 == "-" { n++; print "pkg", $1, $2; next }
                              { bad = 1; print "unknown moss pkg list --installed printed:", substr($0, 1, 60); exit 1 }
                              END { if (!bad && !n) { print "unknown moss pkg list --installed listed nothing"; exit 1 } }'
        else
            fail "no package manager found"
        fi ;;
    FreeBSD)
        if has hbsd-update; then echo "base pm hardenedbsd"; else echo "base pm freebsd"; fi
        x=$(sha256 -q /boot/kernel/kernel) || fail "no sha256 of the kernel"
        echo "base kernel $x"
        x=$(sha256 -q /lib/libc.so.7) || fail "no sha256 of libc"
        echo "base libc $x"
        x=$(freebsd-version -k) || fail "freebsd-version -k failed"
        echo "base freebsd-version-k $x"
        x=$(freebsd-version -u) || fail "freebsd-version -u failed"
        echo "base freebsd-version-u $x"
        if [ -f /var/db/hbsd-update/version ]; then echo "base hbsd-version $(cat /var/db/hbsd-update/version)"; fi
        if has zfs; then
            x=$(zfs version 2>/dev/null | sed -n '1s/^zfs-//p')
            if [ -n "$x" ]; then echo "base zfs $x"; fi
        fi
        if pkg -N >/dev/null 2>&1; then pkg_query; fi ;;
    DragonFly)
        echo "base pm dragonfly"
        # The commit in-guest.sh last rebuilt the base from; none before the first.
        if [ -f /var/db/bko-base ]; then echo "base bko-base $(cat /var/db/bko-base)"; fi
        if pkg -N >/dev/null 2>&1; then pkg_query; fi ;;
    OpenBSD)
        echo "base pm openbsd"
        # /bsd itself says nothing: KARL relinks it at every boot.
        x=$(syspatch -l) || fail "syspatch -l failed"
        lines "$x" | sed 's/^/syspatch /'
        echo "base syspatch-count $(lines "$x" | wc -l | tr -d ' ')"
        x=$(pkg_info -q) || fail "pkg_info -q failed"
        lines "$x" | pkg_dash ;;
    NetBSD)
        if has apk; then
            echo "base pm alpinebsd"
            pkg_apk
        else
            echo "base pm netbsd"
            f=/var/db/bko-netbsd-daily.sha512
            if [ -f $f ]; then
                x=$(cksum -a sha512 $f | awk '{ print $NF }')
                [ -n "$x" ] || fail "no sha512 of $f"
                echo "base netbsd-daily $x"
            fi
            x=$(pkg_info -q) || fail "pkg_info -q failed"
            lines "$x" | pkg_dash
        fi ;;
    SunOS)
        echo "base pm illumos"
        # -v for the FMRI, pkg://PUBLISHER/NAME@VERSION:TIMESTAMP IFO: OmniOS
        # republishes a fix at the same version, newer timestamp only.
        x=$(pkg list -Hv) || fail "pkg list -Hv failed"
        lines "$x" | awk 'NF == 2 && $1 ~ /^pkg:\/\/[^\/]+\/[^@]+@./ { s = substr($1, 7); s = substr(s, index(s, "/") + 1)
                                                                    i = index(s, "@"); n++; print "pkg", substr(s, 1, i - 1), substr(s, i + 1); next }
                          { bad = 1; print "unknown pkg list -Hv printed:", substr($0, 1, 60); exit 1 }
                          END { if (!bad && !n) { print "unknown pkg list -Hv listed nothing"; exit 1 } }' ;;
    Haiku)
        echo "base pm haiku"
        x=$(ls /boot/system/packages/*.hpkg) || fail "no packages in /boot/system/packages"
        lines "$x" | sed 's|.*/||; s/\.hpkg$//; s/^\([^-]*\)-\(.*\)$/pkg \1 \2/' ;;
    *)
        fail "no listing for $(uname)" ;;
    esac
}

out=$(listing)
rc=$?
if [ $rc -ne 0 ]; then
    printf '%s\n' "$out" | sed -n '$p'
elif [ -z "$out" ]; then
    echo "unknown the listing was empty"
else
    printf '%s\n' "$out"
fi
exit 0
