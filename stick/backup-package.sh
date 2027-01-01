# backup-package.sh: bko-backup's .deb and .rpm (docs/design/distribution.md,
# "The packages" and "Built (DI2)").  Sourced (bash) by stick/backup-tarball.sh,
# whose variables it reads: SET, FILES, GET (the script backotter-get), when, and t,
# its scratch folder.  Both hold the set's three programs and backotter-get in
# /usr/libexec/backotter with a SHA256SUMS of plain names, the links
# /usr/sbin/bko-backup and /usr/bin/backotter-get, the public key that signs the
# .rpm files and the package lists, and the licence text; the .deb also a
# needrestart file.  Nothing is in /var, and setup writes the unit files.
#
#   package_ready KIND...     0 when this host can make them (tar too); else 1, why on stdout
#   package_licence           the licence text, for the tarball and both packages
#   licences_fit ARCH         0 when it is of the set's rustic-bko; else 1, why on stdout
#   package_fits ARCH         0 when the set's ARCH can be a package; else 1, why on stdout
#   package_name KIND ARCH VERSION [-staging]     the file's name
#   package_deb|package_rpm ARCH VERSION FILE     makes FILE and reads it back
# shellcheck shell=bash disable=SC2154,SC2086  # (SET, FILES, GET, when and t are the caller's; FILES is three names)
PACKAGE_HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# The GPL's text, which must be the repository's LICENSE.
PACKAGE_GPL3=${PACKAGE_GPL3:-/usr/share/common-licenses/GPL-3}
PACKAGE_GPL3_SUM=3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986
# rustic-bko's libraries, by stick/licences.py.
LICENCES_RUSTIC=${LICENCES_RUSTIC:-$PACKAGE_HERE/licences-rustic.txt}
PACKAGE_KEY=${PACKAGE_KEY:-$PACKAGE_HERE/backotter-packages.asc}
PACKAGE_DIR=usr/libexec/backotter
PACKAGE_KEY_FILE=usr/share/backotter/backotter-packages.asc
# DECISION(package-public-names): the packages name "BackOtter" and the site's address as their
# maintainer, and as the holder of the copyright of bko-backup and bko-holt (backup-package-licence.txt).
# Alternative: a person's name and mail address. Default, not asked.
PACKAGE_MAINTAINER="BackOtter <https://kotter.dev/>"
PACKAGE_TEXT='BackOtter backs up this computer with its disk layout, so that its rescue
image can rebuild the whole system. Installing it sets up no backups:
run "bko-backup setup" as root for that.'

package_ready() {
    local k x
    for k; do
        case $k in tar) continue ;; deb) set -- dpkg-deb "" ;; rpm) set -- "rpmbuild rpm rpm2cpio cpio" " (Debian: apt-get -y install rpm)" ;; esac
        for x in $1; do
            command -v "$x" >/dev/null 2>&1 || { echo "no $x here$2, which --kinds $k needs"; return 1; }
        done
        # (A secret key never gets into a package.)
        [[ $(head -n 1 -- "$PACKAGE_KEY" 2>/dev/null) == "-----BEGIN PGP PUBLIC KEY BLOCK-----" ]] && ! grep -q 'PRIVATE KEY' -- "$PACKAGE_KEY" ||
            { echo "$PACKAGE_KEY isn't there, or isn't a public key: --kinds $k needs it (docs/release-keys.md)"; return 1; }
    done
    [[ $(sha256sum "$PACKAGE_GPL3" 2>/dev/null | cut -d' ' -f1) == "$PACKAGE_GPL3_SUM" ]] ||
        { echo "$PACKAGE_GPL3 isn't there, or isn't the GPL's text as in the repository's LICENSE"; return 1; }
}

package_licence() { cat "$PACKAGE_HERE/backup-package-licence.txt" "$PACKAGE_HERE/licences-other.txt" "$LICENCES_RUSTIC" "$PACKAGE_GPL3"; }

licences_fit() {
    local is
    is=$(backup_set_rustic "$SET/linux-$1/rustic-commit")
    [[ $(head -n 2 -- "$LICENCES_RUSTIC" 2>/dev/null) == "rustic ${is/ /$'\n'rustic_core }" ]] || {
        echo "$LICENCES_RUSTIC isn't of this set's rustic-bko. Make it again and commit it, where the fork and its crates are:"
        echo "  stick/licences.py make --rustic REPO --rev ${is% *} --out stick/licences-rustic.txt"
        return 1
    }
}

package_fits() {
    local v
    v=$(head -n 1 "$SET/linux-$1/VERSION")
    # (rpm allows no "-" in a version, and "+" or "-rc1" sorts in surprising ways.)
    [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "VERSION is '$v': a package needs X.Y.Z, digits only"; return 1; }
    LC_ALL=C grep -aqF "/$PACKAGE_DIR" -- "$SET/linux-$1/bko-backup" ||
        { echo "$SET/linux-$1/bko-backup doesn't know /$PACKAGE_DIR: too old for a package"; return 1; }
}

package_name() {
    case $1-$2 in
        deb-*) echo "backotter${4:-}_$3_$2.deb" ;;
        rpm-amd64) echo "backotter${4:-}-$3-1.x86_64.rpm" ;;
        rpm-arm64) echo "backotter${4:-}-$3-1.aarch64.rpm" ;;
    esac
}

# package_tree KIND ARCH: the package's files, in $t/tree.
package_tree() {
    local d=$t/tree doc=usr/share/licenses/backotter/LICENSE
    [[ $1 == rpm ]] || doc=usr/share/doc/backotter/copyright
    mkdir -p "$d/$PACKAGE_DIR" "$d/usr/sbin" "$d/usr/bin" "$d/${PACKAGE_KEY_FILE%/*}" "$d/${doc%/*}" &&
        (cd "$SET/linux-$2" && cp -- $FILES "$d/$PACKAGE_DIR/") && cp -- "$GET" "$d/$PACKAGE_DIR/backotter-get" &&
        { backup_set_lines "$SET" "linux-$2" | sed 's|  linux-[a-z0-9]*/|  |' && (cd "$d/$PACKAGE_DIR" && sha256sum backotter-get); } |
            LC_ALL=C sort -k 2 >"$d/$PACKAGE_DIR/SHA256SUMS" &&
        ln -s ../libexec/backotter/bko-backup "$d/usr/sbin/bko-backup" &&
        ln -s ../libexec/backotter/backotter-get "$d/usr/bin/backotter-get" &&
        cp -- "$PACKAGE_KEY" "$d/$PACKAGE_KEY_FILE" && package_licence >"$d/$doc" || return 1
    [[ $1 == rpm ]] || {
        # DECISION(needrestart-leaves-a-backup-running): the .deb holds a file that keeps needrestart
        # (Ubuntu's, after each apt call) from restarting a running backup at an upgrade.
        # Alternative: no file in /etc, and an upgrade may stop a backup. Default, not asked.
        mkdir -p "$d/etc/needrestart/conf.d" && cat >"$d/etc/needrestart/conf.d/backotter.conf" <<'END'
# BackOtter: a backup that is running isn't restarted when its package is upgraded.
$nrconf{override_rc}->{qr(^bko-backup\.service$)} = 0;
END
    }
}

# package_modes: $t/tree's modes and its one time.  (00755 also takes away a set-group-ID bit
# that a folder has from OUT.)
package_modes() {
    find "$t/tree" -type d -exec chmod 00755 {} + && find "$t/tree" -type f -exec chmod 644 {} + &&
        (cd "$t/tree/$PACKAGE_DIR" && chmod 755 $FILES backotter-get) &&
        { [[ ! -d $t/tree/DEBIAN ]] || chmod 755 "$t/tree/DEBIAN/postinst" "$t/tree/DEBIAN/prerm"; } &&
        find "$t/tree" -exec touch -h -d "@$when" {} +
}

# package_list KIND: all that the package may hold: mode, owner, path, a link's target.
package_list() {
    {
        echo "drwxr-xr-x root/root /$PACKAGE_DIR"
        printf -- "-rwxr-xr-x root/root /$PACKAGE_DIR/%s\n" $FILES backotter-get
        echo "-rw-r--r-- root/root /$PACKAGE_DIR/SHA256SUMS"
        echo "lrwxrwxrwx root/root /usr/sbin/bko-backup ../libexec/backotter/bko-backup"
        echo "lrwxrwxrwx root/root /usr/bin/backotter-get ../libexec/backotter/backotter-get"
        echo "drwxr-xr-x root/root /${PACKAGE_KEY_FILE%/*}"
        echo "-rw-r--r-- root/root /$PACKAGE_KEY_FILE"
        if [[ $1 == deb ]]; then
            printf 'drwxr-xr-x root/root %s\n' / /etc /etc/needrestart /etc/needrestart/conf.d /usr /usr/bin /usr/libexec \
                /usr/sbin /usr/share /usr/share/doc /usr/share/doc/backotter
            printf -- '-rw-r--r-- root/root %s\n' /usr/share/doc/backotter/copyright /etc/needrestart/conf.d/backotter.conf
        else
            echo "drwxr-xr-x root/root /usr/share/licenses/backotter"
            echo "-rw-r--r-- root/root /usr/share/licenses/backotter/LICENSE"
        fi
    } | LC_ALL=C sort
}

# package_back KIND ARCH <SEEN: the package, unpacked in $t/back, has the set's programs, the script and the key, and
# SEEN (its own list, in package_list's form) names what it should and no more.
package_back() {
    local f
    (cd "$t/back/$PACKAGE_DIR" && sha256sum -c --quiet --strict SHA256SUMS) || return 1
    for f in $FILES; do cmp "$SET/linux-$2/$f" "$t/back/$PACKAGE_DIR/$f" || return 1; done
    cmp "$GET" "$t/back/$PACKAGE_DIR/backotter-get" && cmp "$PACKAGE_KEY" "$t/back/$PACKAGE_KEY_FILE" || return 1
    sed 's/ *$//' | LC_ALL=C sort | diff <(package_list "$1") - >&2 ||
        { echo "backup-package: it doesn't hold what it should (above: < should, > does)" >&2; return 1; }
}

package_deb() {
    local d=$t/tree kib x
    package_tree deb "$1" || return 1
    kib=$(find "$d" -type f -printf '%s\n' | awk '{ s += int(($1 + 1023) / 1024) } END { print s }')
    mkdir "$d/DEBIAN" && (cd "$d" && find etc usr -type f | LC_ALL=C sort | xargs md5sum >DEBIAN/md5sums) &&
        cp "$PACKAGE_HERE/backup-package-install.sh" "$d/DEBIAN/postinst" &&
        cp "$PACKAGE_HERE/backup-package-remove.sh" "$d/DEBIAN/prerm" &&
        cat >"$d/DEBIAN/control" <<END || return 1
Package: backotter
Version: $2
Architecture: $1
Maintainer: $PACKAGE_MAINTAINER
Installed-Size: $kib
Section: admin
Priority: optional
Homepage: https://kotter.dev/
Description: whole-computer backups that restore to an empty disk
$(sed 's/^/ /' <<<"$PACKAGE_TEXT")
END
    package_modes && SOURCE_DATE_EPOCH=$when dpkg-deb --root-owner-group -Zxz --build "$d" "$3" >/dev/null || return 1
    dpkg-deb -x "$3" "$t/back" && dpkg-deb -e "$3" "$t/back/DEBIAN" || return 1
    for x in control md5sums postinst prerm; do cmp "$d/DEBIAN/$x" "$t/back/DEBIAN/$x" || return 1; done
    dpkg-deb --fsys-tarfile "$3" | LC_ALL=C tar -tvf - |
        awk '{ sub(/^\./, "", $6); if ($6 != "/") sub(/\/$/, "", $6); print $1, $2, $6, $8 }' | package_back deb "$1"
}

# package_spec VERSION: the .rpm's spec.  The first three lines keep the programs' bytes and add
# no links; no glibc is required (the programs are static).
package_spec() {
    local libs
    libs=$(sed -n '4s/^licences: //p' "$LICENCES_RUSTIC")
    cat <<END
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}
%global _binary_payload w6.xzdio
%global _binary_filedigest_algorithm 8
%global _buildhost backotter
%global use_source_date_epoch_as_buildtime 1
%global build_mtime_policy clamp_to_source_date_epoch
%global source_date_epoch_from_changelog 0
Name: backotter
Version: $1
Release: 1
Summary: Whole-computer backups that restore to an empty disk
License: GPL-3.0-or-later AND GPL-3.0-or-later WITH GCC-exception-3.1 AND LGPL-2.1-or-later AND Apache-2.0 WITH LLVM-exception AND ${libs// / AND }
URL: https://kotter.dev/
AutoReqProv: no
%description
$PACKAGE_TEXT
%install
cp -a %{tree}/. %{buildroot}/
%post
$(cat "$PACKAGE_HERE/backup-package-install.sh")
%preun
$(cat "$PACKAGE_HERE/backup-package-remove.sh")
%files
%defattr(-,root,root,-)
%dir /$PACKAGE_DIR
/$PACKAGE_DIR/*
/usr/sbin/bko-backup
/usr/bin/backotter-get
%dir /${PACKAGE_KEY_FILE%/*}
/$PACKAGE_KEY_FILE
%dir /usr/share/licenses/backotter
%license /usr/share/licenses/backotter/LICENSE
END
}

package_rpm() {
    local m=x86_64 needs
    [[ $1 == amd64 ]] || m=aarch64
    package_tree rpm "$1" && package_modes && package_spec "$2" >"$t/backotter.spec" || return 1
    # (HOME: not the user's own rpm macros.  _tmppath: what a failed build leaves goes with $t.
    # The database: an empty one, as the host's own may be missing or root's.)
    HOME=$t SOURCE_DATE_EPOCH=$when rpmbuild -bb --quiet --target "$m-linux" --define "_topdir $t/rpm" \
        --define "_tmppath $t" --define "_dbpath $t/rpmdb" --define "tree $t/tree" "$t/backotter.spec" >&2 && mv "$t/rpm/RPMS/$m/backotter-$2-1.$m.rpm" "$3" || return 1
    needs=$(rpm --dbpath "$t/rpmdb" -qp --requires "$3") && ! grep -vE '^(/bin/sh|rpmlib\(.*)$' <<<"$needs" >&2 ||
        { echo "backup-package: it requires more than /bin/sh and rpmlib (above)" >&2; return 1; }
    cmp <(rpm --dbpath "$t/rpmdb" -qp --qf '%{POSTIN}\n' "$3") "$PACKAGE_HERE/backup-package-install.sh" &&
        cmp <(rpm --dbpath "$t/rpmdb" -qp --qf '%{PREUN}\n' "$3") "$PACKAGE_HERE/backup-package-remove.sh" || return 1
    # (cat: cpio leaves off before the last bytes, and rpm2cpio, still writing, then fails now and then.)
    rpm2cpio "$3" | (cd "$t/back" && cpio -id --quiet --no-absolute-filenames && cat >/dev/null) || return 1
    rpm --dbpath "$t/rpmdb" -qp --qf '[%{FILEMODES:perms} %{FILEUSERNAME}/%{FILEGROUPNAME} %{FILENAMES} %{FILELINKTOS}\n]' "$3" | package_back rpm "$1"
}
