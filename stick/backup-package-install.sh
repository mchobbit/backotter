#!/bin/sh
# BackOtter's word after an install (docs/design/distribution.md, "Built (DI2)"):
# the .deb's postinst and the .rpm's post, the same text in both.  It writes and
# starts nothing.  No percent sign in it: rpm would expand it.
#
# Whatever happened before (an install after a removal, a removal that failed or
# was cut short): a computer that was set up and has no timer is told so.  A timer
# that the user disabled is still a file, and says nothing.
if [ -e /var/lib/backotter/config.json ] && [ ! -e /etc/systemd/system/bko-backup.timer ] &&
    [ ! -e /etc/cron.d/bko-backup ]; then
    echo "BackOtter: this computer's settings are here, but its daily backups are OFF."
    echo "To start them again, run: sudo bko-backup setup"
    exit 0
fi
# Only a first install: rpm's 1, dpkg's "configure" with no earlier version.
case $1 in 1) ;; configure) [ -z "$2" ] || exit 0 ;; *) exit 0 ;; esac
echo "BackOtter is installed. To set up backups of this computer, run: sudo bko-backup setup"
exit 0
