package workspace

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

func git(ctx context.Context, dir string, args ...string) ([]byte, error) {
	cmd := exec.CommandContext(ctx, "git", append([]string{"-c", "core.fsmonitor=false"}, args...)...)
	cmd.Dir = dir
	cmd.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + os.Getenv("HOME"), "GIT_OPTIONAL_LOCKS=0", "LC_ALL=C"}
	out, err := cmd.Output()
	if err != nil {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		var exit *exec.ExitError
		if errors.As(err, &exit) {
			return out, fmt.Errorf("git %s: %s: %w", args[0], strings.TrimSpace(string(exit.Stderr)), err)
		}
	}
	return out, err
}

func Root(ctx context.Context, dir string) (string, error) {
	b, err := git(ctx, dir, "rev-parse", "--show-toplevel")
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(strings.TrimSuffix(string(b), "\n"))
}

// Capture takes the checkout as it is, not HEAD. Deleted entries in the
// index, submodules, links and deliberately excluded paths are omitted.
func (s Store) Capture(ctx context.Context, dir string) (Tree, int, error) {
	names, err := git(ctx, dir, "ls-files", "-z", "--cached", "--others", "--exclude-standard")
	if err != nil {
		return nil, 0, err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, 0, err
	}
	defer root.Close()
	t := Tree{}
	total, skipped := 0, 0
	for raw := range bytes.SplitSeq(names, []byte{0}) {
		if len(raw) == 0 {
			continue
		}
		if err := ctx.Err(); err != nil {
			return nil, 0, err
		}
		name := string(raw)
		if !Allowed(name) {
			skipped++
			continue
		}
		b, mode, err := readFile(root, name)
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, errSpecial) {
			skipped++
			continue
		}
		if err != nil {
			return nil, 0, err
		}
		total += len(b)
		if total > maxBytes || len(t) >= maxFiles {
			return nil, 0, errors.New("snapshot exceeds 512 MiB or 50000 files")
		}
		id, err := s.Put(b)
		if err != nil {
			return nil, 0, err
		}
		t[name] = File{ID: id, Mode: mode, Size: len(b)}
	}
	return t, skipped, t.validate()
}

var errSpecial = errors.New("symbolic link or non-regular file")

func readFile(root *os.Root, name string) ([]byte, fs.FileMode, error) {
	for dir := filepath.Dir(name); dir != "."; dir = filepath.Dir(dir) {
		info, err := root.Lstat(dir)
		if err != nil {
			return nil, 0, err
		}
		if !info.IsDir() {
			return nil, 0, fmt.Errorf("%s: %w", dir, errSpecial)
		}
	}
	info, err := root.Lstat(name)
	if err != nil {
		return nil, 0, err
	}
	if !info.Mode().IsRegular() {
		return nil, 0, fmt.Errorf("%s: %w", name, errSpecial)
	}
	f, err := root.Open(name)
	if err != nil {
		return nil, 0, err
	}
	defer f.Close()
	current, err := f.Stat()
	if err != nil {
		return nil, 0, err
	}
	if !os.SameFile(info, current) {
		return nil, 0, fmt.Errorf("%s changed during capture", name)
	}
	data, err := io.ReadAll(io.LimitReader(f, MaxFile+1))
	if err != nil {
		return nil, 0, err
	}
	if len(data) > MaxFile {
		return nil, 0, fmt.Errorf("%s exceeds 16 MiB", name)
	}
	return data, info.Mode().Perm(), nil
}
