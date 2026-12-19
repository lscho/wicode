#!/usr/bin/env bash
# Check packaged programs in a clean directory without requiring a display or FUSE.
set -euo pipefail
target="${1:?missing target}"
cd "$(dirname "$0")/../.."
source release/linux/target.sh
version="$(node release/common/version.mjs)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
bundle="$PWD/target/$target/release/bundle"
stem="WiCode-$version-$platform"
image="$bundle/appimage/$stem.AppImage"
deb="$bundle/deb/$stem.deb"
[[ "$(dpkg-deb --field "$deb" Package)" == wicode ]]
[[ "$(dpkg-deb --field "$deb" Version)" == "$version" ]]
[[ "$(dpkg-deb --field "$deb" Architecture)" == "$deb_arch" ]]
dpkg-deb --extract "$deb" "$work/deb"
(cd "$work" && "$image" --appimage-extract >/dev/null)
for package in "$work/deb" "$work/squashfs-root"; do
  test -x "$package/usr/bin/wicode-pty"
  test ! -e "$package/usr/bin/winc"
  test -f "$package/usr/share/applications/wicode.desktop"
  test -f "$package/usr/share/icons/hicolor/256x256/apps/wicode.png"
done
test "$("$work/deb/usr/bin/wicode" --version)" = "wicode $version"
test "$("$work/squashfs-root/AppRun" --version)" = "wicode $version"
test -f "$work/deb/usr/share/mime/packages/wicode.xml"
grep -qx 'MimeType=x-scheme-handler/wicode;' "$work/deb/usr/share/applications/wicode-url-handler.desktop"
test -d "$work/squashfs-root/usr/lib"
if find "$work/squashfs-root/usr/lib" -name 'libwayland*' -print -quit | grep -q .; then
  echo 'AppImage bundles Wayland libraries' >&2
  exit 1
fi
