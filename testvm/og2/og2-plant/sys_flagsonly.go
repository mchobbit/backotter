//go:build openbsd || dragonfly

package main

import (
	"fmt"
	"runtime"

	"golang.org/x/sys/unix"
)

var osName = runtime.GOOS

// OpenBSD and DragonFly keep no extended attributes or ACLs (s3caps.py asks for none): any asked
// for is not-covered.
func setXattr(path, name string, val []byte, isLink bool) error {
	return unix.EOPNOTSUPP
}

func setACL(path string, e *Entry) []Miss {
	return []Miss{{e.I, e.Path, "acl", "no ACLs on " + osName}}
}

func setFlags(path string, e *Entry) error {
	if e.FlagBits == nil {
		return fmt.Errorf("flags %v without flagbits", e.Flags)
	}
	return unix.Chflags(path, *e.FlagBits)
}
