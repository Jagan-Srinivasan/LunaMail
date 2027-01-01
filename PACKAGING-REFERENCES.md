# Packaging references

Official documentation and package databases used to research and implement
LunaMail packaging.

## Rust and Cargo

- Cargo book: https://doc.rust-lang.org/cargo/
- Rust platform support: https://doc.rust-lang.org/rustc/platform-support.html
- Specifying dependencies: https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html
- Build scripts: https://doc.rust-lang.org/cargo/reference/build-scripts.html
- `dtolnay/rust-toolchain` action: https://github.com/dtolnay/rust-toolchain
- `Swatinem/rust-cache` action: https://github.com/Swatinem/rust-cache

## Arch Linux / CachyOS

- Creating packages: https://wiki.archlinux.org/title/Creating_packages
- PKGBUILD: https://wiki.archlinux.org/title/PKGBUILD
- Arch package database: https://archlinux.org/packages/
- AUR submission guidelines: https://wiki.archlinux.org/title/AUR_submission_guidelines
- CachyOS documentation: https://wiki.cachyos.org/
- Package lookups (Arch official database):
  - https://archlinux.org/packages/extra/x86_64/libglvnd/
  - https://archlinux.org/packages/extra/x86_64/libxkbcommon/
  - https://archlinux.org/packages/extra/x86_64/wayland/
  - https://archlinux.org/packages/extra/x86_64/libx11/
  - https://archlinux.org/packages/core/x86_64/glibc/
  - https://archlinux.org/packages/core/x86_64/gcc-libs/
  - https://archlinux.org/packages/extra/x86_64/fontconfig/
  - https://archlinux.org/packages/extra/x86_64/appstream-glib/
  - https://archlinux.org/packages/extra/x86_64/desktop-file-utils/

## Debian / Ubuntu / AnduinOS

- Debian Policy Manual: https://www.debian.org/doc/debian-policy/
- Debian packaging guide: https://www.debian.org/doc/manuals/maint-guide/
- Debian package database: https://packages.debian.org/
- Ubuntu packaging documentation: https://documentation.ubuntu.com/packaging/
- Ubuntu package database: https://packages.ubuntu.com/
- AnduinOS: https://www.anduinos.com/
- Debian package lookups:
  - https://packages.debian.org/bookworm/libc6
  - https://packages.debian.org/bookworm/libgcc-s1
  - https://packages.debian.org/bookworm/libxkbcommon0
  - https://packages.debian.org/bookworm/libwayland-client0
  - https://packages.debian.org/bookworm/libx11-6
  - https://packages.debian.org/bookworm/libgl1
  - https://packages.debian.org/bookworm/libegl1
  - https://packages.debian.org/bookworm/desktop-file-utils
- Ubuntu package lookups (jammy / 22.04):
  - https://packages.ubuntu.com/jammy/libgl1
  - https://packages.ubuntu.com/jammy/libegl1
  - https://packages.ubuntu.com/jammy/libwayland-client0
  - https://packages.ubuntu.com/jammy/libxkbcommon0
  - https://packages.ubuntu.com/jammy/gnome-shell-extension-appindicator
  - https://packages.ubuntu.com/jammy/xvfb
  - https://packages.ubuntu.com/jammy/libgl1-mesa-dri
- AnduinOS release base research:
  - https://www.anduinos.com/ (AnduinOS 2.0 based on Ubuntu 26.04; 1.x based on Ubuntu 22.04/24.04)

## Fedora / RPM

- Fedora packaging guidelines: https://docs.fedoraproject.org/en-US/packaging-guidelines/
- RPM documentation: https://rpm.org/documentation.html
- Fedora package database: https://packages.fedoraproject.org/
- Fedora package lookups:
  - https://packages.fedoraproject.org/pkgs/glibc/glibc/
  - https://packages.fedoraproject.org/pkgs/gcc/libgcc/
  - https://packages.fedoraproject.org/pkgs/libxkbcommon/libxkbcommon/
  - https://packages.fedoraproject.org/pkgs/libX11/libX11/
  - https://packages.fedoraproject.org/pkgs/wayland/libwayland-client/
  - https://packages.fedoraproject.org/pkgs/libglvnd/libglvnd-glx/
  - https://packages.fedoraproject.org/pkgs/libglvnd/libglvnd-egl/
  - https://packages.fedoraproject.org/pkgs/desktop-file-utils/desktop-file-utils/
  - https://packages.fedoraproject.org/pkgs/libappstream-glib/libappstream-glib/
  - https://packages.fedoraproject.org/pkgs/rust/rust/
  - https://packages.fedoraproject.org/pkgs/cargo/cargo/

## Linux desktop integration

- FreeDesktop specifications: https://specifications.freedesktop.org/
- Desktop Entry specification: https://specifications.freedesktop.org/desktop-entry-spec/latest/
- Icon Theme specification: https://specifications.freedesktop.org/icon-theme-spec/latest/
- D-Bus documentation: https://dbus.freedesktop.org/doc/dbus/
- StatusNotifierItem specification: https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/
- XDG Base Directory specification: https://specifications.freedesktop.org/basedir-spec/latest/
- AppStream metadata specification: https://www.freedesktop.org/software/appstream/docs/

## GTK / Qt / QML

Not used by LunaMail. Checked for completeness only:

- GTK: https://docs.gtk.org/
- Qt: https://doc.qt.io/
- Qt QML: https://doc.qt.io/qt-6/qtqml-index.html

## Windows

- Windows App SDK: https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/
- WebView2 deployment (not used): https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution
- Visual C++ Redistributable: https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist
- Inno Setup documentation: https://jrsoftware.org/ishelp/
- WiX Toolset: https://docs.firegiant.com/wix/
- Windows code signing: https://learn.microsoft.com/en-us/windows-hardware/drivers/install/authenticode

## GitHub Actions

- GitHub Actions documentation: https://docs.github.com/en/actions
- Workflow syntax: https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax
- Build matrices: https://docs.github.com/en/actions/how-tos/writing-workflows/choosing-what-your-workflow-does/running-variations-of-jobs-in-a-workflow
- Workflow artifacts: https://docs.github.com/en/actions/concepts/workflows-and-actions/workflow-artifacts
- GitHub Releases: https://docs.github.com/en/repositories/releasing-projects-on-github
- `actions/checkout`: https://github.com/actions/checkout
- `actions/upload-artifact`: https://github.com/actions/upload-artifact
- `actions/download-artifact`: https://github.com/actions/download-artifact

## Project files inspected

- `Cargo.toml`, `Cargo.lock`, `crates/lunamail-app/Cargo.toml`, `crates/lunamail-core/Cargo.toml`
- `crates/lunamail-app/src/main.rs` (CLI flags `--version`, `--help`, `--hidden`, `--screenshot`, `--widget-json`, `--widget-action`)
- `crates/lunamail-app/src/theme.rs` (optional system fonts, bundled egui fallback)
- `crates/lunamail-app/src/settings.rs`, `autostart.rs`, `widget.rs` (XDG directories)
- `crates/lunamail-app/src/html_view.rs` (`litehtml` renderer)
- `assets/lunamail.desktop`, `assets/lunamail-{16..512}.png`, `assets/lunamail.ico`, `assets/lunamail.svg`
- Existing packaging under `packaging/arch`, `packaging/debian`, `packaging/windows`
