#!/usr/bin/env bash
# Runs inside an Arch Linux container. Builds, validates and packages LunaMail.
# Mount the repository at /work and provide a git-archive tarball at
# /work/dist/LunaMail-<VERSION>.tar.gz (already created by the workflow).
set -euo pipefail
VERSION="${VERSION:?VERSION is required}"

echo "== Installing build dependencies"
pacman -Syu --noconfirm --needed \
  base-devel git cargo rust desktop-file-utils appstream-glib \
  libxkbcommon wayland libx11 libglvnd

echo "== Preparing build tree"
useradd -m builder
rm -rf /build
cp -a /work /build
chown -R builder:builder /build

echo "== Running tests"
su builder -c "cd /build && cargo test --workspace --locked"

echo "== Building package with makepkg"
su builder -c "cd /build/packaging/arch && LUNAMAIL_SOURCE='/work/dist/LunaMail-${VERSION}.tar.gz' makepkg --nodeps --noconfirm"

PKG=$(ls /build/packaging/arch/lunamail-"${VERSION}"-*.pkg.tar.zst | head -n1)
cp "$PKG" /work/dist/
echo "== Package metadata"
pacman -Qip "$PKG"
pacman -Qlp "$PKG"

echo "== Installing package"
pacman -U --noconfirm "$PKG"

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
test -f /usr/share/licenses/lunamail/LICENSE.md

echo "== CLI check"
lunamail --version | tee /tmp/version.txt
grep -q "LunaMail ${VERSION}" /tmp/version.txt

echo "== Uninstall check (must keep user data)"
mkdir -p /root/.config/lunamail
echo keep > /root/.config/lunamail/keep
pacman -Rns --noconfirm lunamail
test ! -e /usr/bin/lunamail
test ! -e /usr/share/applications/lunamail.desktop
test -f /root/.config/lunamail/keep
if pacman -Q lunamail >/dev/null 2>&1; then
  echo "ERROR: package still installed"
  exit 1
fi
echo "== Arch validation passed"
