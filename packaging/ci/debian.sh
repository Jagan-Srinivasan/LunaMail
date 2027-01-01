#!/usr/bin/env bash
# Runs inside a Debian 12 (bookworm) container. Builds, validates and packages LunaMail.
set -euo pipefail
VERSION="${VERSION:?VERSION is required}"

echo "== Installing build dependencies"
apt-get update -qq
apt-get install -y --no-install-recommends dpkg-dev desktop-file-utils ca-certificates

echo "== Building .deb"
cd /work
bash packaging/debian/build-deb.sh "$VERSION"
DEB="/work/dist/lunamail_${VERSION}_amd64.deb"

echo "== Package metadata"
dpkg-deb --info "$DEB"
dpkg-deb --contents "$DEB"

echo "== Installing package"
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
  test -f "/usr/share/icons/hicolor/${size}x${size}/apps/lunamail.png"
done
test -f /usr/share/metainfo/io.github.JaganSrinivasan.LunaMail.metainfo.xml
test -f /usr/share/doc/lunamail/LICENSE.md
test -f /usr/share/doc/lunamail/copyright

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
echo "== Debian validation passed"
