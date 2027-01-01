#!/bin/sh
# The display tests' caller of bko-rescue-gui-x, in a throwaway FreeBSD
# guest (bsd-guest.sh's `xpkgs` step): getty starts it on ttyv0 as its login
# program, as the rescue image's getty starts stick/bsd/console, so the
# launcher has a real console under it.  bsd-screen.py steers it through
# files in /tmp/bko-x:
#
#   go     a shell script to run (the launcher); then err holds its stderr,
#          also shown on the screen, and rc its exit code
#   draw   clear the screen and draw the fixed text again, and after it what
#          this file holds; then drawn is there
#
# The text never changes, so a picture of the screen taken before a run and
# one taken after it can be compared.
D=/tmp/bko-x
mkdir -p $D
draw() {
    clear
    echo "BackOtter's display test: the console, before and after X."
    echo
    echo "The quick brown fox jumps over the lazy dog. 0123456789"
    echo
    printf 'Waiting: '
}
rm -f $D/go $D/draw
draw
: >$D/drawn
while :; do
    if [ -e $D/draw ]; then
        mv $D/draw $D/drawing
        draw
        cat $D/drawing
        : >$D/drawn
    elif [ -e $D/go ]; then
        mv $D/go $D/going
        # As stick/bsd/console: Ctrl+C is for the launcher, not for this script.
        trap : INT
        sh $D/going 2>$D/err
        rc=$?
        trap - INT
        cat $D/err
        echo $rc >$D/rc.new
        mv $D/rc.new $D/rc
    fi
    sleep 0.2
done
