// Package workspace stores immutable checkout snapshots outside the checkout.
package workspace

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"
)

const (
	MaxFile  = 16 << 20
	maxBytes = 512 << 20
	maxFiles = 50000
)

type File struct {
	ID   string      `json:"id"`
	Mode fs.FileMode `json:"mode"`
	Size int         `json:"size"`
}

type Tree map[string]File

type Store struct{ Dir string }

func Digest(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

func (s Store) path(id string) (string, error) {
	if len(id) != 64 || strings.Trim(id, "0123456789abcdef") != "" {
		return "", errors.New("invalid object id")
	}
	return filepath.Join(s.Dir, "objects", id[:2], id[2:]), nil
}

// Put publishes a complete immutable object. Concurrent writers to the same
// name have identical bytes. Readers never observe a partially written file.
func (s Store) Put(data []byte) (string, error) {
	if len(data) > MaxFile {
		return "", errors.New("object exceeds 16 MiB")
	}
	id := Digest(data)
	name, _ := s.path(id)
	if info, err := os.Stat(name); err == nil && info.Size() == int64(len(data)) {
		return id, nil
	}
	dir := filepath.Dir(name)
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	f, err := os.CreateTemp(dir, ".object-*")
	if err != nil {
		return "", err
	}
	defer os.Remove(f.Name())
	_, err = f.Write(data)
	if err == nil {
		err = f.Sync()
	}
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err == nil {
		err = os.Rename(f.Name(), name)
	}
	if err != nil {
		return "", err
	}
	return id, nil
}

func (s Store) Get(id string) ([]byte, error) {
	name, err := s.path(id)
	if err != nil {
		return nil, err
	}
	f, err := os.Open(name)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, MaxFile+1))
	if err != nil {
		return nil, err
	}
	if Digest(data) != id {
		return nil, fmt.Errorf("corrupt object %s", id)
	}
	return data, nil
}

func (s Store) Save(t Tree) (string, error) {
	if err := t.validate(); err != nil {
		return "", err
	}
	// encoding/json sorts map keys. Identical trees have identical IDs.
	b, err := json.Marshal(t)
	if err != nil {
		return "", err
	}
	return s.Put(b)
}

func (s Store) Load(id string) (Tree, error) {
	b, err := s.Get(id)
	if err != nil {
		return nil, err
	}
	var t Tree
	if err := json.Unmarshal(b, &t); err != nil {
		return nil, err
	}
	return t, t.validate()
}

func (t Tree) validate() error {
	if t == nil || len(t) > maxFiles {
		return errors.New("invalid tree or too many files")
	}
	total := 0
	for name, f := range t {
		if !Allowed(name) || f.Mode != f.Mode.Perm() || f.Size < 0 || f.Size > MaxFile {
			return fmt.Errorf("invalid file %q", name)
		}
		if _, err := (Store{}).path(f.ID); err != nil {
			return err
		}
		for dir := filepath.Dir(name); dir != "."; dir = filepath.Dir(dir) {
			if _, ok := t[dir]; ok {
				return fmt.Errorf("path conflicts with file %q", dir)
			}
		}
		total += f.Size
		if total > maxBytes {
			return errors.New("snapshot exceeds 512 MiB")
		}
	}
	return nil
}

// Allowed is deliberately narrower than a legal Git filename. Pass only
// portable relative paths to the model, materializer and publisher.
func Allowed(name string) bool {
	if name == "." || !fs.ValidPath(name) || !utf8.ValidString(name) || strings.Contains(name, `\`) ||
		strings.IndexFunc(name, unicode.IsControl) >= 0 {
		return false
	}
	for component := range strings.SplitSeq(strings.ToLower(name), "/") {
		switch component {
		case ".git", ".ssh", ".gnupg", ".aws", ".netrc", ".npmrc", ".pypirc", "id_rsa", "id_ed25519", "credentials.json", ".env":
			return false
		}
		if strings.HasPrefix(component, ".env.") || strings.HasSuffix(component, ".pem") ||
			strings.HasSuffix(component, ".key") || strings.HasSuffix(component, ".p12") {
			return false
		}
	}
	return true
}

func Changed(a, b Tree) []string {
	var paths []string
	for p, f := range a {
		if b[p] != f {
			paths = append(paths, p)
		}
	}
	for p := range b {
		if _, ok := a[p]; !ok {
			paths = append(paths, p)
		}
	}
	slices.Sort(paths)
	return paths
}

// Materialize writes only to fresh directories. O_EXCL also rejects name
// aliases on case-insensitive filesystems.
func (s Store) Materialize(dir string, tree Tree) error {
	if err := tree.validate(); err != nil {
		return err
	}
	if err := os.Mkdir(dir, 0700); err != nil {
		return err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return err
	}
	defer root.Close()
	for name, f := range tree {
		data, err := s.Get(f.ID)
		if err != nil {
			return err
		}
		if len(data) != f.Size {
			return fmt.Errorf("size mismatch for %q", name)
		}
		if err := root.MkdirAll(filepath.Dir(name), 0755); err != nil {
			return err
		}
		out, err := root.OpenFile(name, os.O_CREATE|os.O_EXCL|os.O_WRONLY, f.Mode)
		if err != nil {
			return err
		}
		_, err = out.Write(data)
		if closeErr := out.Close(); err == nil {
			err = closeErr
		}
		if err != nil {
			return err
		}
	}
	return nil
}
