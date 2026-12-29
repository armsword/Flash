package workspace

import (
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"
)

func must(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func write(t *testing.T, dir, name, value string) {
	t.Helper()
	full := filepath.Join(dir, name)
	must(t, os.MkdirAll(filepath.Dir(full), 0755))
	must(t, os.WriteFile(full, []byte(value), 0644))
}

func testGit(t *testing.T, dir string, args ...string) {
	t.Helper()
	_, err := git(t.Context(), dir, args...)
	must(t, err)
}

func TestWorkingCopy(t *testing.T) {
	dir := t.TempDir()
	testGit(t, dir, "init", "-q")
	write(t, dir, "dir/名字.txt", "index")
	write(t, dir, "gone", "deleted")
	testGit(t, dir, "add", ".")
	write(t, dir, "dir/名字.txt", "working")
	must(t, os.Remove(filepath.Join(dir, "gone")))
	write(t, dir, ".env", "secret")
	write(t, dir, ".gitignore", "build/\n")
	write(t, dir, "build/a", "generated")
	write(t, dir, "script", "#!/bin/sh\n")
	must(t, os.Chmod(filepath.Join(dir, "script"), 0755))
	must(t, os.Symlink(".env", filepath.Join(dir, "alias")))
	root, err := Root(t.Context(), filepath.Join(dir, "dir"))
	must(t, err)
	store := Store{t.TempDir()}
	tree, n, err := store.Capture(t.Context(), root)
	must(t, err)
	if n != 3 || !slices.Equal(Changed(nil, tree), []string{".gitignore", "dir/名字.txt", "script"}) {
		t.Fatal(tree, n)
	}
	id, err := store.Save(tree)
	must(t, err)
	loaded, err := store.Load(id)
	must(t, err)
	if !reflect.DeepEqual(tree, loaded) {
		t.Fatal(loaded)
	}
	out := filepath.Join(t.TempDir(), "checkout")
	must(t, store.Materialize(out, loaded))
	if err := store.Materialize(out, loaded); err == nil {
		t.Fatal("reused a directory")
	}
	b, err := os.ReadFile(filepath.Join(out, "dir/名字.txt"))
	must(t, err)
	info, err := os.Stat(filepath.Join(out, "script"))
	must(t, err)
	if string(b) != "working" || info.Mode().Perm() != 0755 {
		t.Fatal(string(b), info)
	}
	b, err = git(t.Context(), dir, "show", ":dir/名字.txt")
	must(t, err)
	if string(b) != "index" {
		t.Fatal("index changed")
	}
}

func TestIntegrity(t *testing.T) {
	s := Store{t.TempDir()}
	id, err := s.Put([]byte("before"))
	must(t, err)
	path, err := s.path(id)
	must(t, err)
	must(t, os.WriteFile(path, []byte("damage"), 0600))
	for _, id := range []string{id, "../foo", strings.Repeat("/", 64)} {
		if _, err := s.Get(id); err == nil {
			t.Fatal(id)
		}
	}
	f := File{ID: id, Mode: 0644}
	for _, tree := range []Tree{nil, {"a": f, "a/b": f}, {"../a": f}, {"foo": {ID: id, Size: MaxFile + 1}}} {
		if _, err := s.Save(tree); err == nil {
			t.Fatal(tree)
		}
	}
}

func TestPathPolicy(t *testing.T) {
	for _, p := range []string{".", "", "a/../b", "./a", "/a", "a//b", "a/\n", "a\\b", "a/.Git/config", "sub/.env.local", "private.KEY", ".ssh/key", ".npmrc"} {
		if Allowed(p) {
			t.Errorf("allowed %q", p)
		}
	}
	for _, p := range []string{".github/workflows/ci.yml", ".editorconfig", "文件 名", "cmd/main.go"} {
		if !Allowed(p) {
			t.Errorf("blocked %q", p)
		}
	}
}
