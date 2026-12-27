#!/usr/bin/env bash
# The source of Mondo's 3.3 snapshot as recipe.sh builds it (MONDO=3.3), from a git
# repository that has it, which is only read:
#
#   src33.sh REPOSITORY TAG OUT-DIR     writes OUT-DIR/mondo-3.3-20260307.tar.gz
#
# The snapshot has no configure, so this needs autoconf, automake and libtool.  With the
# same versions of these the same file comes out each time; recipe.sh has its SHA-256.
# What is changed, and that no backup can be made without:
#   - the version, which is a placeholder in the snapshot;
#   - Mondo compares the kernel's version with 2.6 before it has kept it, and so stops on
#     every machine;
#   - in its call of Mindi, two numbers and a quotation mark don't go with the values:
#     Mondo ends with a memory fault, or the shell refuses the line;
#   - the heading of its progress display is made from itself instead of the text, which
#     it takes for a fault of its own, and asks about without end;
#   - the threads that write the file sets share a block of memory with the one that stores
#     them: two counters, and then a bit for each set.  Two brackets are in the wrong place,
#     so the counters lie among the bits.  Set 32 changes the count of threads that run, and
#     Mondo waits without end for them; set 160 changes which set is next;
#   - the manual pages that `make install` asks for: empty.
# Nothing of that is in a backup but the version.
set -eu -o pipefail
[ $# = 3 ] || { sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2; }
out=$(cd "$3" && pwd)/mondo-3.3-20260307.tar.gz
export LC_ALL=C TZ=UTC
d=$(mktemp -d); trap 'rm -rf "${d:?}"' EXIT
mkdir "$d/m33"; git -C "$1" archive "$2" mindi mondo | tar -xf - -C "$d/m33"
cd "$d/m33"
sed -i 's/PBVER/3.3/; s/PBREV/20260307/' mondo/configure.ac mindi/{install.sh,mindi,rootfs/etc/init.d/rcS,mindi-get-perl-modules}

# change FILE OLD NEW: in one line, which has to be there once.
change() {
    [ "$(grep -cF -- "$2" "$1")" = 1 ] || { echo "src33: $1 isn't as expected: $2" >&2; exit 1; }
    F=$2 T=$3 perl -pi -e 's/\Q$ENV{F}\E/$ENV{T}/' "$1"
}
change mondo/src/common/libmondo-tools.c 'if (g_kernel_version < 2.6)' 'if (d < 2.6)'
change mondo/src/common/libmondo-archive.c "'%ld' '%s' '%s' '%s' '%s' '%ld' '%s' %s' '%s' 2>&1" "'%ld' '%s' '%s' '%s' '%ld' '%d' '%s' '%s' '%s' 2>&1"
for block in inbuf transfer_block; do
    change mondo/src/common/libmondo-archive.c "(int *) ($block) + 4;" "(int *) ($block + 4);"
    change mondo/src/common/libmondo-archive.c "(int *) ($block) + 8;" "(int *) ($block + 8);"
done
change mondo/src/common/newt-specific.c 'b1c = mr_center_string(b1c, 80);' 'b1c = mr_center_string(blurb1, 80);'

(cd mondo && ./bootstrap && rm -rf autoscan.log configure.scan autom4te.cache && [ -x configure ]) > "$d/log" 2>&1 || { tail -n 15 "$d/log" >&2; exit 1; }
mkdir -p mondo/docs/man; : > mondo/docs/man/mondoarchive.8; : > mondo/docs/man/mondorestore.8
tar -cf - --sort=name --mtime='2026-03-07 00:00:00' --owner=0 --group=0 --numeric-owner --mode=u+w,go-w -C "$d" m33 | gzip -9n > "$out"
sha256sum "$out"
