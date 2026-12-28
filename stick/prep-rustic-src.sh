#!/bin/sh
# Point a copy of rustic at the rustic_core beside it, to build the two
# unpushed: every package that rustic's [patch.crates-io] takes from the fork's
# git branch comes from DIR/rustic_core instead, from the directory of crates/
# or vendor/ whose Cargo.toml has its name (rustic_core itself, its vendored
# walkdir, which lists directories with O_NOATIME, and since
# 0.12.0+backotter.16 rustic_backend, rustic_testing and more vendored
# crates).  Cargo.lock takes them from there too, so that the build after it
# can be --locked: with every other package as it was, where rustic pins this
# rustic_core, else after cargo update -p rustic_core -p walkdir.  Every
# build-rustic.sh runs it in SRC= mode.  All of them or none: a rustic_backend
# from git brings a second rustic_core with it.
#
# Usage: prep-rustic-src.sh DIR
#
# DIR holds rustic/ and rustic_core/ (checkouts of the forks, or copies
# without .git).  DIR/rustic/Cargo.toml and Cargo.lock are changed in place:
# give it a copy, not your checkout.  Running it again changes nothing more.
# Plain sh, sed-free and with awk's POSIX subset, so that it runs in the BSD
# and illumos guests as well as here: the native builds run it there, with
# the guest's cargo.
#
#   CARGO   the cargo to run (default: cargo from PATH, else ~/.cargo/bin/cargo)
#
# Needs: cargo, and crates.io's index (the update may look walkdir's
# dependencies up there).

set -eu

die() { echo "prep-rustic-src: $*" >&2; exit 1; }
[ $# -eq 1 ] || die "usage: prep-rustic-src.sh DIR"
dir=$1
toml=$dir/rustic/Cargo.toml
lock=$dir/rustic/Cargo.lock
[ -f "$toml" ] && [ -f "$lock" ] || die "$dir/rustic has no Cargo.toml and Cargo.lock"
[ -f "$dir/rustic_core/crates/core/Cargo.toml" ] && [ -f "$dir/rustic_core/vendor/walkdir/Cargo.toml" ] ||
    die "$dir/rustic_core has no crates/core and vendor/walkdir"
# illumos' /usr/bin/awk is the old one, without -v.
awk=$(command -v nawk 2>/dev/null || command -v awk)

url=https://github.com/mchobbit/rustic_core.git
# "NAME=DIR ..." of the packages in rustic_core, DIR below it.
packages=
for f in "$dir"/rustic_core/crates/*/Cargo.toml "$dir"/rustic_core/vendor/*/Cargo.toml; do
    name=$("$awk" '/^\[/ { p = ($0 == "[package]") }
        p && /^name *=/ { gsub(/^name *= *"|".*$/, ""); print; exit }' "$f")
    d=${f#"$dir/rustic_core/"}
    packages="$packages $name=${d%/Cargo.toml}"
done
# In [patch.crates-io], each line that takes a package from the fork's git (or
# from its path, from an earlier run) becomes its path line.  walkdir's comes
# after rustic_core's, whether there was one or not.
"$awk" -v url="$url" -v packages="$packages" '
    function line(name) { return name " = { path = \"../rustic_core/" dir[name] "\" }" }
    BEGIN {
        n = split(packages, p, " ")
        for (i = 1; i <= n; i++) { split(p[i], q, "="); dir[q[1]] = q[2] }
    }
    /^\[/ { inpatch = ($0 == "[patch.crates-io]") }
    inpatch && /^walkdir *=/ { next }
    inpatch && (index($0, "git = \"" url "\"") || index($0, "path = \"../rustic_core/")) {
        name = $0; sub(/ *=.*/, "", name)
        if (!(name in dir)) { print "prep-rustic-src: rustic_core has no package " name | "cat >&2"; bad = 1; next }
        print line(name)
        if (name == "rustic_core") { print line("walkdir"); found = 1 }
        next
    }
    { print }
    END { exit bad || !found }' "$toml" >"$toml.new" || {
    rm -f "$toml.new"
    die "rustic's [patch.crates-io] doesn't take rustic_core, and what it takes with it, from $url or ../rustic_core"
}
# Unchanged, the file keeps its time, and cargo sees nothing to rebuild.
changed=yes
if cmp -s "$toml" "$toml.new"; then rm "$toml.new"; changed=no; else mv "$toml.new" "$toml"; fi

cargo=${CARGO:-}
if [ -z "$cargo" ]; then
    cargo=$(command -v cargo 2>/dev/null) || cargo=$HOME/.cargo/bin/cargo
fi
[ -x "$cargo" ] || die "no cargo (set CARGO)"

# The packages that the manifest takes from ../rustic_core now.
ours=$("$awk" '/^\[/ { inpatch = ($0 == "[patch.crates-io]") }
    inpatch && /path = "\.\.\/rustic_core\// { sub(/ *=.*/, ""); print }' "$toml")
# Path dependencies have no "source" in Cargo.lock.  Each of ours has to be
# there without one, and none may come from the fork's git.  Only a vendored
# crate may be there from crates.io as well, in another version (quick-xml
# 0.41 beside 0.39), not rustic_core or walkdir.  [[patch.unused]] doesn't count.
from_paths() {
    "$awk" -v url="$url" -v ours="$(echo $ours)" '
        function done() {
            if (name in want) {
                if (source == "") here[name] = 1
                else if (index(source, url) || name == "rustic_core" || name == "walkdir") {
                    print name " still comes from " source; bad = 1
                }
            }
            name = source = ""
        }
        BEGIN { n = split(ours, o, " "); for (i = 1; i <= n; i++) want[o[i]] = 1 }
        /^\[/ { done(); inpackage = ($0 == "[[package]]"); next }
        inpackage && /^name = / { name = $3; gsub(/"/, "", name) }
        inpackage && /^source = / { source = $3 }
        END {
            done()
            for (i = 1; i <= n; i++) if (!(o[i] in here)) { print o[i] " is not taken from its path"; bad = 1 }
            exit bad
        }' "$lock"
}
# Whether cargo takes Cargo.lock as it is: not if it doesn't match the trees,
# e.g. after rustic_core's version or dependencies changed.
lock_fits() {
    from_paths >/dev/null &&
        (cd "$dir/rustic" && "$cargo" update --workspace --locked >/dev/null 2>&1)
}
if [ $changed = no ] && lock_fits; then
    echo "prep-rustic-src: $dir/rustic already takes $(echo $ours) from $dir/rustic_core"
    exit 0
fi
# First only without the fork's git as a source: then the build has the
# packages that rustic was reviewed and tested with.  cargo update also
# changes others (windows-sys, itertools).
cp "$lock" "$lock.old"
"$awk" -v url="$url" 'index($0, "source = \"git+" url) == 1 { next } { print }' "$lock.old" >"$lock"
if lock_fits; then
    rm "$lock.old"
    echo "prep-rustic-src: $dir/rustic takes $(echo $ours) from $dir/rustic_core, the rest of Cargo.lock as it was"
    exit 0
fi
mv "$lock.old" "$lock"
(cd "$dir/rustic" && "$cargo" update -p rustic_core -p walkdir) || die "cargo update failed"
from_paths >&2 || die "Cargo.lock doesn't take all of these from $dir/rustic_core: $(echo $ours)"
