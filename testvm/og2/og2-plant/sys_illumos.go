//go:build illumos

package main

import (
	"errors"
	"strings"

	"golang.org/x/sys/unix"
)

const osName = "illumos"

// setXattr: an attribute file ("attr.NAME"), written through openat(2) with O_XATTR, as runat(1)
// sees it.  A symlink takes none.
func setXattr(path, name string, val []byte, isLink bool) error {
	attr := strings.TrimPrefix(name, "attr.")
	if attr == name || isLink || attr == "" {
		return unix.EOPNOTSUPP
	}
	fd, err := unix.Open(path, unix.O_RDONLY|unix.O_NONBLOCK, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	afd, err := unix.Openat(fd, attr, unix.O_XATTR|unix.O_CREAT|unix.O_WRONLY|unix.O_TRUNC, 0o644)
	if err != nil {
		return err
	}
	defer unix.Close(afd)
	for len(val) > 0 {
		n, err := unix.Write(afd, val)
		if err != nil {
			return err
		}
		val = val[n:]
	}
	return nil
}

var chmodPaths = []string{"/usr/bin/chmod"}

// setACL: ZFS ACL entries (who:perms[:inheritance]:allow|deny), added in front by chmod A+.
func setACL(path string, e *Entry) []Miss {
	if len(e.ACL) == 0 {
		return nil
	}
	if err := tool(chmodPaths, "A+"+strings.Join(e.ACL, ","), path); err != nil {
		return []Miss{{e.I, e.Path, "acl", err.Error()}}
	}
	return nil
}

// setFlags: system attributes (hidden, system, archive, nodump, appendonly, nounlink, immutable),
// one chmod S+vNAME each.
func setFlags(path string, e *Entry) error {
	var errs []error
	for _, f := range e.Flags {
		errs = append(errs, tool(chmodPaths, "S+v"+f, path))
	}
	return errors.Join(errs...)
}
