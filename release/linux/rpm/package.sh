#!/usr/bin/env bash
# RPM package built from the same Linux binaries as the deb, then installed into a clean Fedora and
# into AlmaLinux 8, whose glibc is the oldest supported one, to check that its dependencies resolve
# and the program runs.
set -euo pipefail
target="${1:?a Rust target triple is required}"
cd "$(dirname "$0")/../../.."
source release/linux/target.sh
version="$(node release/common/version.mjs)"
# RPM versions cannot contain `-`; `~` sorts prereleases before the final release, as in the deb.
rpm_version="${version//-/~}"
release_dir="target/$target/release"
workdir="$(mktemp -d)"
trap 'rm -rf -- "$workdir"' EXIT
files="$workdir/files"
mkdir -p "$files"
install -m755 "$release_dir/wicode" "$files/wicode"
install -m755 "$release_dir/wicode-pty" -t "$files"
install -m644 release/linux/wicode.desktop release/linux/wicode-url-handler.desktop release/linux/wicode.xml \
  crates/winc-app/assets/file-icons/project.svg "$release_dir/bundle/icons/wicode.png" LICENSE NOTICE \
  -t "$files"
install -m644 release/linux/file-manager/* -t "$files"
install -m644 release/linux/rpm/wicode.spec -t "$workdir"

# Fedora's base image has no rpmbuild; it is installed in a throwaway container that only packages
# the files above. The build tree stays in the container; only the RPM is handed back, owned by the
# runner's user.
image=fedora:42
package="WiCode-$version-$platform.rpm"
docker run --rm --volume "$workdir:/work" "$image" bash -euc '
  dnf -y -q install rpm-build >/dev/null
  rpmbuild -bb --define "_topdir /tmp/rpmbuild" --define "winc_version $1" \
    --define "winc_files /work/files" /work/wicode.spec
  built=(/tmp/rpmbuild/RPMS/"$4"/wicode-*.rpm)
  ((${#built[@]} == 1)) || { echo "expected one RPM, found ${#built[@]}" >&2; exit 1; }
  cp "${built[0]}" "/work/$3"
  chown "$2" "/work/$3"
' bash "$rpm_version" "$(id -u):$(id -g)" "$package" "$machine"

for system in "$image" almalinux:8; do
  docker run --rm --volume "$workdir:/work:ro" "$system" bash -euc '
    dnf -y -q install "/work/$1" >/dev/null
    test "$(rpm -q --qf "%{VERSION}" wicode)" = "$2"
    test "$(wicode --version)" = "wicode $3"
    test -x /usr/bin/wicode-pty
    test -f /usr/share/kio/servicemenus/wicode-open-folder.desktop
    grep -qx "MimeType=x-scheme-handler/wicode;" /usr/share/applications/wicode-url-handler.desktop
    test -f /usr/share/mime/packages/wicode.xml
    test -f /usr/share/icons/hicolor/scalable/mimetypes/application-x-wicode-project.svg
    test -f /usr/share/nemo/actions/wicode-open-current-folder.nemo_action
    test -f /usr/share/licenses/wicode/LICENSE
  ' bash "$package" "$rpm_version" "$version"
done

install -Dm644 "$workdir/$package" "$release_dir/bundle/rpm/$package"
