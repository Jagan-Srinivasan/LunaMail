#!/usr/bin/env bash
# Installs, validates and removes a .deb inside an Ubuntu (or Ubuntu-based)
# container. Runs as root. Usage: validate-deb.sh <deb-path> <version>
set -euo pipefail
DEB="${1:?deb path required}"
VERSION="${2:?version required}"

echo "== OS release"
cat /etc/os-release

echo "== Package metadata"
dpkg-deb --info "$DEB"
dpkg-deb --contents "$DEB" > /tmp/contents.txt
grep -q "usr/bin/lunamail" /tmp/contents.txt

echo "== Installing package"
apt-get update -qq
apt-get install -y --no-install-recommends desktop-file-utils ca-certificates
apt-get install -y --no-install-recommends "$DEB"
dpkg-query -W -f='${Package} ${Version} ${Architecture}\n' lunamail
dpkg-query -W -f='${Depends}\n' lunamail

echo "== Shared library check"
ldd /usr/bin/lunamail | tee /tmp/ldd.txt
if grep -q "not found" /tmp/ldd.txt; then
  echo "ERROR: missing shared libraries"
  exit 1
fi

echo "== Desktop entry and asset checks"
desktop-file-validate /usr/share/applications/lunamail.desktop
for size in 16 24 32 48 64 128 256 512; do
  icon="/usr/share/icons/hicolor/${size}x${size}/apps/lunamail.png"
  if [[ ! -f "$icon" ]]; then echo "ERROR: missing $icon"; exit 1; fi
done
metainfo="/usr/share/metainfo/io.github.JaganSrinivasan.LunaMail.metainfo.xml"
if [[ ! -f "$metainfo" ]]; then echo "ERROR: missing $metainfo"; exit 1; fi
# Containers can exclude /usr/share/doc from installed files, so verify docs in the package listing.
grep -q "usr/share/doc/lunamail/LICENSE.md" /tmp/contents.txt
if ! grep -q "usr/share/doc/lunamail/copyright" /tmp/contents.txt; then
  echo "ERROR: package is missing doc files"
  exit 1
fi

echo "== CLI check"
lunamail --version | tee /tmp/version.txt
grep -q "LunaMail ${VERSION}" /tmp/version.txt

echo "== Uninstall check (must keep user data)"
mkdir -p /root/.config/lunamail
echo keep > /root/.config/lunamail/keep
apt-get remove -y lunamail
test ! -e /usr/bin/lunamail
test ! -e /usr/share/applications/lunamail.desktop
test -f /root/.config/lunamail/keep
PKG_STATUS="$(dpkg-query -W -f='${Status}' lunamail 2>/dev/null || true)"
if [[ "$PKG_STATUS" == "install ok installed" ]]; then
  echo "ERROR: package still installed"
  exit 1
fi
echo "== .deb validation passed"
