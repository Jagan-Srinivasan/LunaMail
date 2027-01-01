Name:           lunamail
Version:        0.1.0
Release:        1%{?dist}
Summary:        Lightweight Gmail desktop client written in Rust and egui
License:        GPL-3.0-only
URL:            https://github.com/Jagan-Srinivasan/LunaMail
# Upstream source: https://github.com/Jagan-Srinivasan/LunaMail/archive/refs/tags/v%{version}.tar.gz
# The tarball is named LunaMail-%{version}.tar.gz so rpmbuild does not need network access.
Source0:        LunaMail-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  pkgconf-pkg-config
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib

# OpenGL/EGL are loaded through libglvnd; Mesa or the NVIDIA driver must supply
# the actual driver at runtime.
Requires:       glibc
Requires:       libgcc
Requires:       libxkbcommon
Requires:       libX11
Requires:       libwayland-client
Requires:       libglvnd-glx
Requires:       libglvnd-egl
Recommends:     gnome-keyring
Recommends:     xdg-desktop-portal
Recommends:     gnome-shell-extension-appindicator
Recommends:     dejavu-sans-fonts

%global debug_package %{nil}

%description
LunaMail is a fast, memory-efficient Gmail client built with Rust and egui.
It signs in with Google OAuth 2.0, uses the official Gmail API only, caches
mail locally in SQLite, stores credentials in the OS keyring, and lives in
the system tray.

%prep
%autosetup -n LunaMail-%{version}

%build
export CARGO_HOME="${CARGO_HOME:-$PWD/.cargo-home}"
cargo build --release --locked -p lunamail

%check
desktop-file-validate assets/lunamail.desktop
appstream-util validate-relax --nonet assets/io.github.JaganSrinivasan.LunaMail.metainfo.xml

%install
install -Dm0755 target/release/lunamail %{buildroot}%{_bindir}/lunamail
install -Dm0644 assets/lunamail.desktop %{buildroot}%{_datadir}/applications/lunamail.desktop
install -Dm0644 assets/io.github.JaganSrinivasan.LunaMail.metainfo.xml \
  %{buildroot}%{_metainfodir}/io.github.JaganSrinivasan.LunaMail.metainfo.xml
for size in 16 24 32 48 64 128 256 512; do
  install -Dm0644 "assets/lunamail-$size.png" \
    "%{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/lunamail.png"
done
install -Dm0644 LICENSE.md %{buildroot}%{_licensedir}/lunamail/LICENSE.md

%post
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q %{_datadir}/applications || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -f -t %{_datadir}/icons/hicolor || :
fi

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q %{_datadir}/applications || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -f -t %{_datadir}/icons/hicolor || :
fi

%files
%{_bindir}/lunamail
%{_datadir}/applications/lunamail.desktop
%{_metainfodir}/io.github.JaganSrinivasan.LunaMail.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/lunamail.png
%license LICENSE.md

%changelog
* Fri Jan 01 2027 LunaMail contributors <lunamail@example.invalid> - 0.1.0-1
- Initial LunaMail package
