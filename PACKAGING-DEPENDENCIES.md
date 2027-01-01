# LunaMail packaging dependencies

This file records the real build-time and runtime dependencies of LunaMail
(version 0.0.1), checked against `Cargo.toml`, `Cargo.lock`, the crate sources
and `cargo tree -p lunamail -i <crate>`.

Commands used for verification:

```bash
cargo tree --locked --offline -p lunamail -i gtk
cargo tree --locked --offline -p lunamail -i gdk-pixbuf
cargo tree --locked --offline -p lunamail -i cairo-rs
cargo tree --locked --offline -p lunamail -i pango
cargo tree --locked --offline -p lunamail -i libappindicator
cargo tree --locked --offline -p lunamail -i libdbus-sys
cargo tree --locked --offline -p lunamail -i libsqlite3-sys
cargo tree --locked --offline -p lunamail -i ring
cargo tree --locked --offline -p lunamail -i bindgen
```

Results:

- `gtk`, `gdk-pixbuf`, `cairo-rs`, `pango`, `libappindicator` and `libdbus-sys`
  are **not** in the `lunamail` dependency graph. They only appear in
  `Cargo.lock` for other platforms or disabled features of workspace crates.
- The GUI uses `eframe`/`egui` with the `glow` (OpenGL) renderer and `winit`
  (`x11` + `wayland` features). There is no GTK, Qt/QML or WebView runtime.
- HTML mail is rendered by `litehtml` + `litehtml-sys`. `litehtml-sys` has only
  `cc` and `diffy` as build dependencies, so it needs a C++ compiler. There is
  **no `bindgen`** and **no `libclang`/LLVM** requirement.
- `rusqlite` uses the `bundled` feature (`libsqlite3-sys` compiles SQLite with
  `cc`). No system SQLite package is required.
- `reqwest` uses `rustls` + `ring` (compiled with `cc`); **OpenSSL is not
  linked** and no CA bundle package is required (webpki-roots are compiled in).
- D-Bus is used only through pure-Rust `zbus` at runtime (Secret Service via
  `keyring`, notifications via `notify-rust`, tray via `ksni`, portals via
  `rfd`/`ashpd`). No `libdbus` is linked.
- The QML/JS files under `crates/lunamail-app/widgets` are optional desktop
  widgets copied by the app for KDE Plasma / DMS; LunaMail does not link Qt.
- Tray is `ksni` on Linux and `tray-icon` on Windows; no AppIndicator library
  is linked on Linux.
- Fonts: `egui` bundles fallback fonts; `theme::load_fonts` optionally reads
  system font files (DejaVu/Roboto) by direct path if present. Fontconfig is
  not linked and is not a dependency. A font package is recommended, not
  required.

## Mandatory runtime dependencies (Linux)

| Dependency | Purpose | Build / runtime / linking | Minimum version | Arch | Debian / Ubuntu | AnduinOS | Fedora | Windows equivalent |
|---|---|---|---|---|---|---|---|---|
| glibc (`libc.so.6`) | C runtime used by Rust std and native code | Runtime, dynamically linked; system-provided | 2.35 (Ubuntu 22.04 / Debian 12 baseline) | `glibc` | `libc6 (>= 2.35)` | `libc6 (>= 2.35)` (Ubuntu base) | `glibc` | Windows CRT is statically linked (`+crt-static`) |
| libgcc_s | Unwinding for Rust/native code | Runtime, dynamically linked; system-provided | Packaged with GCC | `gcc-libs` | `libgcc-s1` | `libgcc-s1` | `libgcc` | Static CRT, none needed |
| libxkbcommon | Keyboard keymap handling in winit | Runtime, dynamically linked | 1.3+ | `libxkbcommon` | `libxkbcommon0` | `libxkbcommon0` | `libxkbcommon` | Built into Windows |
| libwayland-client | Wayland client protocol for winit | Runtime (Wayland sessions), dynamically linked via winit/wayland-client | 1.20+ | `wayland` | `libwayland-client0` | `libwayland-client0` | `libwayland-client` | Not applicable |
| libX11 | X11 client for winit on X11 sessions | Runtime (X11/XWayland sessions), dynamically linked | 1.7+ | `libx11` | `libx11-6` | `libx11-6` | `libX11` | Not applicable |
| libGL / libEGL (libglvnd) | OpenGL/EGL dispatch for `eframe` `glow` renderer | Runtime, dynamically loaded/linked through glutin; system driver (Mesa/NVIDIA) supplies the implementation | libglvnd 1.4+ | `libglvnd` | `libgl1`, `libegl1` | `libgl1`, `libegl1` | `libglvnd-glx`, `libglvnd-egl` | OpenGL via Windows system/GPU driver (`opengl32.dll`), built in |

The OpenGL implementation itself (Mesa `libgl1-mesa-dri`/`mesa-dri-drivers`,
NVIDIA driver) is supplied by the distribution/desktop. CI installs `libgl1`
and `libegl1`/`libglvnd`; the package declares the libglvnd user-space
dispatch libraries, not a specific vendor driver.

## Build-time dependencies (Linux)

| Dependency | Purpose | Arch package | Debian/Ubuntu package | AnduinOS | Fedora package | Windows |
|---|---|---|---|---|---|---|
| Rust toolchain + Cargo (>= 1.85, stable) | Compile workspace crates | `rust`, `cargo` | `cargo`, `rustc` via rustup (`dtolnay/rust-toolchain@stable`) | same as Ubuntu | `rust`, `cargo` | `dtolnay/rust-toolchain@stable` (MSVC target) |
| C compiler (`cc`) | Build `ring`, bundled SQLite (`libsqlite3-sys`) | `gcc` (in `base-devel`) | `build-essential` (`gcc`) | same as Ubuntu | `gcc` | MSVC build tools on `windows-latest` |
| C++ compiler | Build `litehtml-sys` | `gcc` (in `base-devel`) | `build-essential` (`g++`) | same as Ubuntu | `gcc-c++` | MSVC build tools (`cl.exe`) |
| pkg-config | Build scripts of `wayland-sys` / `libsqlite3-sys` probe libraries | `pkgconf` (in `base-devel`) | `pkg-config` | same as Ubuntu | `pkgconf-pkg-config` | Not needed |
| desktop-file-utils | Validate `.desktop` entry during build/check | `desktop-file-utils` | `desktop-file-utils` | same as Ubuntu | `desktop-file-utils` | Not needed |
| appstream-glib (`appstream-util`) | Validate AppStream metainfo during checks | `appstream-glib` | `appstream-glib` (optional check) | same as Ubuntu | `libappstream-glib` | Not needed |
| dpkg-dev / rpm-build / makepkg | Produce `.deb` / `.rpm` / `.pkg.tar.zst` | `base-devel` (makepkg) | `dpkg-dev` | `dpkg-dev` | `rpm-build` | Not needed |
| Inno Setup 6 | Build Windows installer `.exe` | Not needed | Not needed | Not needed | Not needed | `choco install innosetup` |
| Git | Checkout and build source tarballs | `git` | action-internal | action-internal | `git` (not needed in container) | checkout action |

`libclang`, LLVM, GTK development libraries, Qt/QML development libraries,
WebKit/WebView development libraries, OpenSSL development libraries and
`libdbus` development libraries are **not required**.

## Optional runtime integrations (Linux)

| Dependency / service | Purpose | Arch | Debian / Ubuntu | AnduinOS | Fedora | Windows |
|---|---|---|---|---|---|---|
| Secret Service provider | Store Google OAuth refresh token (`keyring` with `secret-service` feature) | `gnome-keyring` or `kwallet` or `keepassxc` | `gnome-keyring` \| `kwalletd6` \| `keepassxc` | same as Ubuntu | `gnome-keyring` or `kwallet` | Windows Credential Manager (built in, no extra package) |
| D-Bus session bus | Transport for Secret Service, StatusNotifierItem tray, notifications, portals via `zbus` | Session bus started by the desktop environment | same | same | same | Not applicable |
| StatusNotifierItem host | Show tray icon | `plasma-workspace` (KDE), `gnome-shell-extension-appindicator` (GNOME), Waybar/DMS on Hyprland | `gnome-shell-extension-appindicator` (GNOME), KDE Plasma, Waybar/DMS | same as Ubuntu | `gnome-shell-extension-appindicator` (GNOME), `plasma-workspace` | System tray (built in) |
| Desktop notification daemon | New-mail notifications via `notify-rust` (`org.freedesktop.Notifications`) | Provided by desktop environment (`dunst` on minimal WMs) | Provided by desktop environment | Provided by desktop environment | Provided by desktop environment | Windows toast notifications (built in) |
| xdg-desktop-portal | Native file dialogs via `rfd` portal backend | `xdg-desktop-portal` (+ desktop backend) | `xdg-desktop-portal` | `xdg-desktop-portal` | `xdg-desktop-portal` | Native Windows dialogs (built in) |
| Font package | Optional UI font read from system paths; egui fallback fonts are bundled | `ttf-dejavu` | `fonts-dejavu-core` | `fonts-dejavu-core` | `dejavu-sans-fonts` | Segoe UI / bundled fallback |
| GPU driver | OpenGL rendering | `mesa` or NVIDIA driver | `mesa`/`libgl1-mesa-dri` or NVIDIA driver | same as Ubuntu | Mesa or NVIDIA driver | GPU driver |

No optional integration is required to install, launch or remove LunaMail.
Without a Secret Service provider the sign-in token cannot be persisted
securely; without a tray host the window still works with the tray icon
hidden/absent.

## Windows specifics

| Item | Status in LunaMail | Handling |
|---|---|---|
| WebView2 | Not used (no WebView; HTML mail uses bundled `litehtml`) | No WebView2 runtime check or bootstrapper needed |
| Visual C++ Redistributable | Rust MSVC target defaults to dynamic `/MD`; CI builds with `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"` | Static CRT in the executable; no VC++ redistributable required |
| GTK / Qt / QML / OpenSSL / libdbus | Not used | None needed |
| Windows Credential Manager | Used by `keyring` for OAuth token | Built into Windows 10/11 |
| Notifications | `notify-rust` WinRT toast notifications | Built into Windows 10/11 |
| System tray | `tray-icon` native tray | Built into Windows 10/11 |
| Installer | Inno Setup installer, per-user default, Start Menu shortcut, optional desktop/startup shortcuts | Installs exe, LICENSE.md, icon; uninstall keeps `%APPDATA%\lunamail` and credentials |

## Bundling decisions

- **Bundled into the binary:** SQLite (`rusqlite bundled`), TLS roots
  (`webpki-roots`), Rust crates, egui default fonts, HTML renderer.
- **System-provided (not bundled):** glibc, libgcc_s, libxkbcommon,
  libwayland-client, libX11, libglvnd (libGL/libEGL dispatch), fontconfig. These
  are declared as package dependencies on each distribution and must match the
  distribution ABI.
- **Not bundled by design:** GPU drivers, D-Bus daemon, keyring, portal, tray
  hosts and notification daemons — these are desktop services.

## Compatibility limits

- Linux binaries are built on Ubuntu 22.04 (glibc 2.35), Debian 12 (glibc 2.36
  container, built with `rust:bookworm`) and the current Arch/Fedora
  containers. Ubuntu-built `.deb` requires glibc >= 2.35; Debian 12+ and AnduinOS
  (Ubuntu 22.04/26.04 base) satisfy this.
- CI produces Linux `x86_64`/`amd64` and Windows `x64` packages only.
  AArch64/ARM64 is listed in the Arch `PKGBUILD` and is buildable from source,
  but CI does not build ARM artifacts.
- Windows packages require Windows 10/11 x64 (Inno Setup
  `ArchitecturesAllowed=x64compatible`).
- Fedora RPM is built against the current `fedora:latest` container; Fedora
  upgrade policies require rebuilds for older/newer releases.
- AnduinOS has no official Docker image in CI; compatibility is validated with
  the Ubuntu 22.04 base (AnduinOS 1.0/1.1) and Ubuntu 26.04 base (AnduinOS
  2.0) containers.
