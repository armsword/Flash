#!/bin/sh
# Install a per-user app. The desktop and terminal share a Rust executable.
set -eu
umask 022
[ "$(uname -s)" = Darwin ] || { echo "Flash.app requires macOS" >&2; exit 1; }
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
destination=${1:-"$HOME/Applications"}
case "$destination" in
    /*) ;;
    *) echo "Use an absolute install directory" >&2; exit 1 ;;
esac
mkdir -p "$destination"
app="$destination/Flash.app"
identifier=com.github.armsword.Flash
if [ -e "$app" ] || [ -L "$app" ]; then
    old_id=$(/usr/bin/plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist" 2>/dev/null || true)
    if [ -L "$app" ] || [ "$old_id" != "$identifier" ]; then
        echo "Refusing to replace another app at $app" >&2
        exit 1
    fi
fi

cargo build --release --locked --bin flash --target-dir "$root/target"
binary="$root/target/release/flash"
version=$("$binary" --version | awk '{ print $2 }')
stage=$(mktemp -d "$destination/.flash-install.XXXXXXXX")
cleanup() {
    if [ -d "$stage/previous.app" ] && [ ! -e "$app" ]; then
        mv "$stage/previous.app" "$app" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

contents="$stage/Flash.app/Contents"
resources="$contents/Resources"
setdir="$stage/Flash.iconset"
mkdir -p "$contents/MacOS" "$resources" "$setdir"
install -m 755 "$binary" "$contents/MacOS/Flash"
for points in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=
        if [ "$scale" = 2 ]; then suffix=@2x; fi
        pixels=$((points * scale))
        /usr/bin/sips -z "$pixels" "$pixels" assets/macos/Flash.png \
            --out "$setdir/icon_${points}x${points}$suffix.png" >/dev/null
    done
done
/usr/bin/iconutil -c icns "$setdir" -o "$resources/Flash.icns"
info="$contents/Info.plist"
cat >"$info" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Flash</string>
  <key>CFBundleDisplayName</key><string>Flash</string>
  <key>CFBundleIdentifier</key><string>$identifier</string>
  <key>CFBundleExecutable</key><string>Flash</string>
  <key>CFBundleIconFile</key><string>Flash.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>12.4</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSEnvironment</key><dict/>
</dict>
</plist>
PLIST
# Finder does not run the user's shell startup scripts.
tools="$HOME/.cargo/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
/usr/bin/plutil -insert LSEnvironment.PATH -string "$tools" "$info"
/usr/bin/plutil -lint "$info"
/usr/bin/codesign --force --sign - "$stage/Flash.app"
/usr/bin/codesign --verify --strict --deep "$stage/Flash.app"
if [ -d "$app" ]; then mv "$app" "$stage/previous.app"; fi
mv "$stage/Flash.app" "$app"
printf 'Installed Flash %s at %s\n' "$version" "$app"
