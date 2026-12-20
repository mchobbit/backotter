//go:build freebsd || netbsd

package main

import (
	"fmt"
	"runtime"
	"strings"

	"golang.org/x/sys/unix"
)

var osName = runtime.GOOS

// setXattr: x/sys/unix's xattr_bsd.go maps "user.NAME" and "system.NAME" to extattr namespaces.
func setXattr(path, name string, val []byte, isLink bool) error {
	return unix.Lsetxattr(path, name, val, 0)
}

var setfaclPaths = []string{"/bin/setfacl", "/usr/bin/setfacl", "/root/og2/nbtools/setfacl"}

// setACL: NFSv4 entries (tag:qualifier:perms:flags:type) inserted at 0 in reverse, so they end up
// first in their order (setfacl -a); POSIX.1e entries in one setfacl -m, a dir's default ACL in
// one setfacl -d -m.
func setACL(path string, e *Entry) []Miss {
	var out []Miss
	add := func(what string, err error) {
		if err != nil {
			out = append(out, Miss{e.I, e.Path, what, err.Error()})
		}
	}
	if len(e.ACL) > 0 && strings.Count(e.ACL[0], ":") >= 4 {
		for i := len(e.ACL) - 1; i >= 0; i-- {
			add("acl "+e.ACL[i], tool(setfaclPaths, "-a", "0", e.ACL[i], path))
		}
	} else if len(e.ACL) > 0 {
		add("acl", tool(setfaclPaths, "-m", strings.Join(e.ACL, ","), path))
	}
	if len(e.DACL) > 0 {
		add("default acl", tool(setfaclPaths, "-d", "-m", strings.Join(e.DACL, ","), path))
	}
	return out
}

func setFlags(path string, e *Entry) error {
	if e.FlagBits == nil {
		return fmt.Errorf("flags %v without flagbits", e.Flags)
	}
	return unix.Chflags(path, *e.FlagBits)
}
