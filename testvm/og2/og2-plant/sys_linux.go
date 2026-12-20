//go:build linux

package main

import (
	"encoding/binary"
	"fmt"
	"sort"
	"strconv"
	"strings"

	"golang.org/x/sys/unix"
)

const osName = "linux"

func setXattr(path, name string, val []byte, isLink bool) error {
	return unix.Lsetxattr(path, name, val, 0)
}

// posixACL encodes getfacl -n's entries ("user:4242:r--") as Linux's system.posix_acl_* value:
// version 2, then (tag u16, perm u16, id u32) little-endian, sorted by tag and id (the kernel's
// posix_acl_valid order).
func posixACL(entries []string) ([]byte, error) {
	type ent struct {
		tag, perm uint16
		id        uint32
	}
	es := make([]ent, 0, len(entries))
	for _, t := range entries {
		f := strings.Split(t, ":")
		if len(f) != 3 || len(f[2]) != 3 {
			return nil, fmt.Errorf("ACL entry %q", t)
		}
		e := ent{id: 0xFFFFFFFF}
		switch {
		case f[0] == "user" && f[1] == "":
			e.tag = 0x01
		case f[0] == "user":
			e.tag = 0x02
		case f[0] == "group" && f[1] == "":
			e.tag = 0x04
		case f[0] == "group":
			e.tag = 0x08
		case f[0] == "mask":
			e.tag = 0x10
		case f[0] == "other":
			e.tag = 0x20
		default:
			return nil, fmt.Errorf("ACL entry %q: tag", t)
		}
		if e.tag == 0x02 || e.tag == 0x08 {
			id, err := strconv.ParseUint(f[1], 10, 32)
			if err != nil {
				return nil, fmt.Errorf("ACL entry %q: %v", t, err)
			}
			e.id = uint32(id)
		}
		for i, c := range f[2] {
			if c != '-' {
				e.perm |= 4 >> uint(i)
			}
		}
		es = append(es, e)
	}
	sort.SliceStable(es, func(i, j int) bool {
		if es[i].tag != es[j].tag {
			return es[i].tag < es[j].tag
		}
		return es[i].id < es[j].id
	})
	b := make([]byte, 4, 4+8*len(es))
	binary.LittleEndian.PutUint32(b, 2)
	for _, e := range es {
		var x [8]byte
		binary.LittleEndian.PutUint16(x[0:], e.tag)
		binary.LittleEndian.PutUint16(x[2:], e.perm)
		binary.LittleEndian.PutUint32(x[4:], e.id)
		b = append(b, x[:]...)
	}
	return b, nil
}

func setACL(path string, e *Entry) []Miss {
	var out []Miss
	for _, a := range []struct {
		name string
		ents []string
	}{{"system.posix_acl_access", e.ACL}, {"system.posix_acl_default", e.DACL}} {
		if len(a.ents) == 0 {
			continue
		}
		b, err := posixACL(a.ents)
		if err == nil {
			err = unix.Lsetxattr(path, a.name, b, 0)
		}
		if err != nil {
			out = append(out, Miss{e.I, e.Path, "acl " + a.name, err.Error()})
		}
	}
	return out
}

var chattrPaths = []string{"/usr/bin/chattr", "/bin/chattr", "/sbin/chattr", "/usr/sbin/chattr"}

// setFlags: chattr's letters (d nodump, A noatime, a append, i immutable), all at once.
func setFlags(path string, e *Entry) error {
	return tool(chattrPaths, "+"+strings.Join(e.Flags, ""), path)
}
