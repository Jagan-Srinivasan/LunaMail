#!/usr/bin/env bash
# Runs inside a Fedora container. Builds, validates and packages LunaMail.
# Mount the repository at /work and provide /work/dist/LunaMail-<VERSION>.tar.gz.
set -euo pipefail
VERSION="${VERSION:?VERSION is required}"

echo "== Installing build dependencies"
dnf install -y --setopt=install_weak_deps=False \
  rpm-build cargo rust gcc gcc-c++ pkgconf-pkg-config \
  desktop-file-utils libappstream-glib \
  glibc libgcc libxkbcommon libX11 libwayland-client libglvnd-glx libglvnd-egl

echo "== Preparing build tree"
useradd -m builder
rm -rf /build
cp -a /work /build
chown -R builder:builder /build

echo "== Running tests"
su builder -c "cd /build && cargo test --workspace --locked"

echo "== Building RPM"
mkdir -p /build/rpmbuild/BUILD /build/rpmbuild/RPMS /build/rpmbuild/SOURCES /build/rpmbuild/SPECS /build/rpmbuild/SRPMS
cp "/work/dist/LunaMail-${VERSION}.tar.gz" /build/rpmbuild/SOURCES/
chown -R builder:builder /build/rpmbuild
su builder -c "rpmbuild -bb --define '_topdir /build/rpmbuild' /build/packaging/fedora/lunamail.spec"

cp /build/rpmbuild/RPMS/x86_64/lunamail-"${VERSION}"-*.rpm /work/dist/
RPM=$(ls /work/dist/lunamail-"${VERSION}"-*.rpm | head -n1)
echo "== Package metadata"
rpm -qip "$RPM"
rpm -qlp "$RPM"

echo "== Installing package"
dnf install -y "$RPM"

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
dnf remove -y lunamail
test ! -e /usr/bin/lunamail
test ! -e /usr/share/applications/lunamail.desktop
test -f /root/.config/lunamail/keep
if rpm -q lunamail >/dev/null 2>&1; then
  echo "ERROR: package still installed"
  exit 1
fi
echo "== Fedora validation passed"
