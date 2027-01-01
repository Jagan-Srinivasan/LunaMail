#!/usr/bin/env bash
# Builds a Debian/Ubuntu/AnduinOS .deb package for LunaMail.
# Usage: packaging/debian/build-deb.sh [version]
# Requires: cargo, dpkg-deb (from dpkg-dev)
# Set SKIP_BUILD=1 to reuse an existing target/release/lunamail binary.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="${1:-0.1.0}"
ARCH="$(dpkg --print-architecture)"
OUT="${ROOT}/dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

cd "$ROOT"
if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  cargo build --release --locked -p lunamail
fi

# Validate desktop entry and AppStream metadata before packaging.
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate assets/lunamail.desktop
fi
if command -v appstream-util >/dev/null 2>&1; then
  appstream-util validate-relax --nonet assets/io.github.JaganSrinivasan.LunaMail.metainfo.xml
fi

install -Dm0755 target/release/lunamail "$STAGE/usr/bin/lunamail"
install -Dm0644 assets/lunamail.desktop "$STAGE/usr/share/applications/lunamail.desktop"
install -Dm0644 assets/io.github.JaganSrinivasan.LunaMail.metainfo.xml \
  "$STAGE/usr/share/metainfo/io.github.JaganSrinivasan.LunaMail.metainfo.xml"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm0644 "assets/lunamail-$size.png" \
    "$STAGE/usr/share/icons/hicolor/${size}x${size}/apps/lunamail.png"
done
install -Dm0644 LICENSE.md "$STAGE/usr/share/doc/lunamail/LICENSE.md"
install -Dm0644 packaging/debian/copyright "$STAGE/usr/share/doc/lunamail/copyright"
gzip -9 -c packaging/debian/changelog > "$STAGE/usr/share/doc/lunamail/changelog.gz"
chmod 0644 "$STAGE/usr/share/doc/lunamail/changelog.gz"

mkdir -p "$STAGE/DEBIAN"
SIZE_KB="$(du -sk "$STAGE/usr" | cut -f1)"
sed \
  -e "s/^Version: .*/Version: ${VERSION}/" \
  -e "s/^Architecture: .*/Architecture: ${ARCH}/" \
  -e "s/^Installed-Size: .*/Installed-Size: ${SIZE_KB}/" \
  packaging/debian/control > "$STAGE/DEBIAN/control"

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 0755 "$STAGE/DEBIAN/postinst"

cat > "$STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 0755 "$STAGE/DEBIAN/postrm"

mkdir -p "$OUT"
DEB="${OUT}/lunamail_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$STAGE" "$DEB"
echo "Built $DEB"
