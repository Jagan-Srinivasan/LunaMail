# LunaMail

**LunaMail is a lightweight, fast Gmail desktop client written in Rust with an egui/eframe interface.** It focuses on email only: Google sign-in, the official Gmail API, local caching, system tray and desktop notifications. It replaces the Electron-based Mailspring frontend with a native Rust application.

<p align="center"><img src="assets/lunamail.svg" width="128" alt="LunaMail logo"></p>

LunaMail is a GPL-3.0 derivative of [Mailspring](https://github.com/Foundry376/Mailspring). It preserves Mailspring's Google OAuth 2.0 workflow and GPL-3.0 licensing. See [NOTICE.md](NOTICE.md) and [LICENSE.md](LICENSE.md).

---

## Features

### Email (Gmail API only)
- **Google Sign-In** with the system browser and loopback callback, multiple Gmail accounts, account selection, automatic access-token refresh and secure refresh-token storage in the OS keyring.
- **Folders and labels**: Inbox, Starred, Sent, Drafts, Spam, Trash, All Mail, and all user labels with unread counts.
- **Threaded conversations** with a Gmail-style reading pane and message stack.
- **Formatted messages**: HTML mail is rendered as clean headings, paragraphs, lists, quotes and bold/italic text. Links open in the browser. Remote PNG/JPEG images load automatically (tracking pixels are skipped).
- **Actions**: archive, move to trash, delete permanently, report spam/not spam, star, mark read/unread, add or remove labels.
- **Search**: instant local filtering and full Gmail search (press Enter).
- **Compose**: To/Cc/Bcc, subject, body, file attachments, autosaved drafts, and Reply / Forward with correct threading headers.
- **Attachments**: Gmail-style previews for PDF (first page), spreadsheets (XLSX/XLS/ODS/CSV), documents (DOCX/ODT/TXT) and images; open with the default app or save to a chosen folder.
- **Mail zoom**: − / + buttons above an open conversation resize the message content only (50–300%); also `Ctrl+Shift++` and `Ctrl+Shift+-`.

### Interface
- Gmail-inspired three-pane layout (sidebar, conversation list, reading pane), with a compact single-pane mode on narrow windows.
- Rounded surfaces, soft shadows, subtle hover animations, optional translucent glass panels.
- Light, dark and follow-system themes with six accent colors.
- Original LunaMail branding and icons.

### Desktop integration
- Native system tray with **Open**, **Check Mail**, **Pause/Resume Sync** and **Quit**.
- Closing the window minimizes to the tray; background sync continues while hidden.
- Unread count in the tray title/tooltip and notifications for new mail.
- Clicking a notification opens the related conversation.
- Linux desktop widgets (DMS, GNOME 42 and newer, Plasma) with an account selector; Settings chooses whether their unread count covers all accounts or one.
- Optional start with the operating system (XDG autostart on Linux, `HKCU\...\Run` on Windows).
- Desktop notifications use the freedesktop notification service on Linux and WinRT toasts on Windows.

### Rust architecture
| Component | Implementation |
|---|---|
| UI | `egui` / `eframe` (glow renderer, Wayland and X11) |
| Async runtime | Tokio (multi-threaded) |
| Networking | `reqwest` with rustls TLS (no OpenSSL dependency) |
| Gmail | Official Gmail REST API v1 (`crates/lunamail-core/src/gmail.rs`) |
| OAuth | Google installed-app flow with PKCE S256, state, loopback redirect `http://127.0.0.1:12141` |
| Credentials | OS keyring via `keyring` (GNOME Keyring / KWallet Secret Service, macOS Keychain, Windows Credential Manager) |
| Local cache | SQLite (`rusqlite`, bundled) in WAL mode: accounts, labels, threads, full messages, sync state |
| Sync | Incremental Gmail History API updates, periodic background sync, full seed on first login, offline cache fallback |
| MIME | `mailparse` input, own RFC 2822 builder for sending (multipart/mixed + base64) |

Workspace layout:

```
crates/lunamail-core   # Reusable library: OAuth, Gmail API, MIME, SQLite cache, sync
crates/lunamail-app    # Desktop app: egui UI, tray, notifications, autostart
assets/                # Logo, PNG/ICO icons, .desktop entry
packaging/arch         # Arch Linux PKGBUILD
packaging/debian       # .deb control files and build script
packaging/windows      # Inno Setup installer script
.github/workflows      # CI and cross-platform release builds
```

### Removed compared with Mailspring
Electron, Node.js, the Mailspring C++ sync engine, IMAP/SMTP providers, Outlook/Microsoft 365/iCloud/Yahoo/generic IMAP, calendar, contacts, tasks, snooze/send-later, tracking, translation, templates, themes marketplace and all non-Gmail integrations.

---

## Google sign-in and privacy

1. Click **Continue with Google**. LunaMail starts a local listener on `127.0.0.1:12141` and opens Google's consent page in your default browser.
2. You choose the Google account and approve Gmail access. Google redirects to the local listener, and LunaMail exchanges the one-time code for tokens using PKCE.
3. The **refresh token is stored in the OS keyring** under the service name `lunamail`; the short-lived access token stays in memory and refreshes automatically.
4. Mail data is fetched directly from Gmail to your computer and cached in SQLite. LunaMail has no server of its own and sends no credentials or mail content to any third party.
5. **Remove account** revokes the Google grant, deletes the keyring entry and removes the local cache for that account.

LunaMail requests only these scopes: `https://mail.google.com/`, `userinfo.email`, `userinfo.profile`. Calendar and contacts scopes are not requested.

> **OAuth client note:** To keep Mailspring's existing sign-in working, LunaMail uses Mailspring's desktop OAuth client credentials (the same client ID/secret and loopback redirect). Google may show the consent screen as "Mailspring". If you distribute your own build, you can register a Google Cloud **Desktop app** OAuth client with redirect `http://127.0.0.1:12141` and replace `GMAIL_CLIENT_ID` / `GMAIL_CLIENT_SECRET` in `crates/lunamail-core/src/oauth.rs`.

---

## Installation

All packages are built, tested and validated by GitHub Actions; download them from the [GitHub Releases](https://github.com/Jagan-Srinivasan/LunaMail/releases) page. Every release includes `SHA256SUMS` and `release-manifest.json`. Dependency details are in [PACKAGING-DEPENDENCIES.md](PACKAGING-DEPENDENCIES.md) and research sources in [PACKAGING-REFERENCES.md](PACKAGING-REFERENCES.md).

Supported formats (x86_64/amd64 only in CI): Arch/CachyOS `.pkg.tar.zst`, Ubuntu 22.04+ `.deb`, Debian 12+ `.deb`, AnduinOS `.deb`, Fedora `.rpm`, Windows 10/11 x64 installer `.exe` and portable `.zip`.

### Arch Linux / CachyOS

Install the release package:

```bash
sudo pacman -U lunamail-0.0.1-1-x86_64.pkg.tar.zst
```

Or build with the AUR `PKGBUILD`:

```bash
cd packaging/arch
makepkg -si
```

Run `lunamail` from the application menu or terminal. Optional tray/keyring packages are listed in `optdepends` (for GNOME: `gnome-shell-extension-appindicator`; for KDE: `plasma-workspace`; keyring: `gnome-keyring`, `kwallet` or `keepassxc`).

### Ubuntu 22.04 and newer / AnduinOS

Use `lunamail-<version>-ubuntu-22.04-amd64.deb`. It is built on Ubuntu 22.04 (glibc 2.35) and works on Ubuntu 22.04+, AnduinOS 1.x (Ubuntu 22.04/24.04 base) and AnduinOS 2.x (Ubuntu 26.04/26.10 base).

```bash
sudo apt install ./lunamail-0.0.1-ubuntu-22.04-amd64.deb
```

### Debian 12 and newer

Use `lunamail-<version>-debian-12-amd64.deb`, built in a Debian 12 environment:

```bash
sudo apt install ./lunamail-0.0.1-debian-12-amd64.deb
```

Optional integration packages (recommended): `gnome-keyring` or `kwalletd6` or `keepassxc`, `xdg-desktop-portal`, `fonts-dejavu-core`, and `gnome-shell-extension-appindicator` on GNOME.

### Fedora

```bash
sudo dnf install ./lunamail-0.0.1-1.fcXX.x86_64.rpm
```

Optional: `gnome-keyring`/`kwallet`, `xdg-desktop-portal`, `gnome-shell-extension-appindicator`, `dejavu-sans-fonts`.

### Windows 10 / 11 (x64)

- **Installer:** run `lunamail-<version>-windows-x64-setup.exe`. It installs per-user by default and can optionally create a desktop shortcut and a startup entry.
- **Portable:** download `lunamail-<version>-windows-x64-portable.zip` (or `lunamail-<version>-windows-x64-portable.exe`) and run `lunamail.exe`. No installation is needed.
- No WebView2, Visual C++ Redistributable, GTK, Qt or OpenSSL runtime is required (static CRT build, built-in HTML renderer, Windows Credential Manager).

### Build from source (any platform)

Prerequisites: Rust 1.92+ (stable), a C and C++ compiler (bundled SQLite, ring, litehtml), `pkg-config`, and a graphical session. On Debian/Ubuntu: `sudo apt install build-essential pkg-config desktop-file-utils`. On Windows, the MSVC build tools are enough; LLVM/libclang is not needed. No GTK, Qt/QML, WebView or libdbus development packages are required.

```bash
git clone https://github.com/Jagan-Srinivasan/LunaMail.git
cd LunaMail
cargo build --release --locked -p lunamail
./target/release/lunamail
```

Run tests with `cargo test --workspace --locked`. Optional Linux source install: `make install` (or `make install USER=1` for `~/.local`).

---

## Updating

- **Arch:** install the new `.pkg.tar.zst` with `sudo pacman -U`, or rebuild with `makepkg -si` / your AUR helper.
- **Ubuntu / Debian / AnduinOS:** `sudo apt install ./lunamail-<new-version>-<ubuntu-22.04|debian-12>-amd64.deb`.
- **Fedora:** `sudo dnf upgrade ./lunamail-<new-version>-1.fcXX.x86_64.rpm`.
- **Windows:** run the new installer over the old one; it keeps settings and mail cache. Or replace the portable `.exe`.
- **Source:** `git pull && make install`.
- **In-app:** LunaMail checks mail automatically; releases are published on GitHub Releases. Settings and cached mail stay in place across updates.

---

## Uninstalling

- **Arch:** `sudo pacman -Rns lunamail`
- **Ubuntu / Debian / AnduinOS:** `sudo apt remove lunamail`
- **Fedora:** `sudo dnf remove lunamail`
- **Windows:** Settings > Apps > LunaMail > Uninstall (or delete the portable files).
- **Source install:** `make uninstall` (or `make uninstall USER=1`).

Uninstalling removes application files only; user data is kept.

Remove local data and credentials yourself if you want a clean removal:

| Platform | Config / settings | Mail cache | Credentials |
|---|---|---|---|
| Linux | `~/.config/lunamail/` | `~/.local/share/lunamail/lunamail.db` | keyring service `lunamail` (e.g. `secret-tool clear service lunamail`) |
| Windows | `%APPDATA%\lunamail\` | `%APPDATA%\lunamail\lunamail.db` | Windows Credential Manager entries for `lunamail` |

---

## Usage

- `lunamail` starts the app. `lunamail --hidden` starts minimized to the tray (used by autostart).
- Keyboard: `Ctrl+N` new message; `Ctrl+F` focuses search in the top bar (click the field). Closing the window with **Close to tray** enabled keeps LunaMail running in the background.
- On **GNOME**, enable an AppIndicator/KStatusNotifierItem extension (for example "AppIndicator and KStatusNotifierItem Support") to see the tray icon. KDE Plasma shows it natively. On **Hyprland/Wayland**, the tray uses StatusNotifierItem over D-Bus, so a tray host (e.g. Waybar or the compositor's panel module) provides it.
- **Pause Sync** in the tray menu stops periodic checks and new-mail notifications until you resume. **Check Mail** syncs immediately.

---

## Development

```bash
cargo test --workspace          # unit tests for OAuth, MIME, Gmail parsing, SQLite
cargo run -p lunamail           # run from source
cargo build --release -p lunamail
```

Useful commands and tools:

- `cargo run -p lunamail-core --example seed_demo -- /tmp/demo.db` fills a cache with sample mail for UI development. Run with `XDG_DATA_HOME` / `XDG_CONFIG_HOME` pointing at a temporary folder to avoid touching your real mail.
- `lunamail --screenshot /tmp/ui.png` renders a few frames, saves a PNG and exits (visual check).
- `packaging/debian/build-deb.sh` builds the `.deb`; `make install` installs on Linux.

## Continuous integration and releases

- `.github/workflows/ci.yml` runs `cargo test --workspace --locked` on Ubuntu 22.04 and Windows, and builds the release binary.
- `.github/workflows/release.yml` runs on pushes, pull requests, manual dispatch and `v*` tags:
  - **Arch Linux / CachyOS:** builds and validates in an `archlinux:latest` container with `makepkg`, uploads `.pkg.tar.zst`.
  - **Ubuntu 22.04+:** builds on `ubuntu-22.04`, tests, builds `.deb` and portable `.tar.gz`, validates install/ldd/desktop/uninstall, runs a diagnostic headless screenshot check.
  - **Debian 12+:** builds and validates in a `rust:bookworm` (Debian 12) container, uploads `.deb`.
  - **AnduinOS compatibility:** installs and validates the Ubuntu-built `.deb` in `ubuntu:22.04` and `ubuntu:26.04` containers.
  - **Fedora:** builds and validates in a `fedora:latest` container with `rpmbuild`, uploads `.rpm`.
  - **Windows:** tests, builds with static CRT, creates portable `.zip`/`.exe` and Inno Setup `.exe`, validates PE architecture, ZIP contents, installer metadata, silent install, `--version`, uninstall and user-data preservation.
  - **Release job (only on `v*` tags):** waits for all build jobs, generates `SHA256SUMS` and `release-manifest.json`, and publishes the packages to the GitHub Release. Failed builds are not published; logs are kept as workflow artifacts.

The Arch `PKGBUILD` is in `packaging/arch/PKGBUILD`, the Fedora spec in `packaging/fedora/lunamail.spec`, the Debian packaging in `packaging/debian/`, and the Windows installer script in `packaging/windows/lunamail.iss`. CI helper scripts are in `packaging/ci/`.

## Known limitations

- HTML mail is rendered with a built-in simplified renderer, not a full browser engine: tables, CSS colors, custom fonts and web fonts are not shown, and HTML colors are replaced by the app theme. Remote images are fetched when a message is opened. Scripts are never run.
- Attachment previews are made for files up to 10 MB; opening a message downloads them from Gmail. They are kept in memory only. Password-protected PDFs show no preview.
- Sending uses plain-text bodies. Drafts are created/updated through Gmail's drafts API.
- Only Gmail / Google Workspace accounts that allow Gmail API access are supported (Google accounts with Gmail).
- CI builds Linux x86_64/amd64 and Windows x64 only. ARM64 is supported by source and listed in the Arch `PKGBUILD` but is not built by CI.
- AnduinOS has no official CI image; compatibility is checked on the matching Ubuntu base containers (22.04 for AnduinOS 1.x, 26.04 for AnduinOS 2.x).
- Windows installers are unsigned (no code-signing certificate); SmartScreen may show a warning.

## License

GNU General Public License v3.0 only. See [LICENSE.md](LICENSE.md) and [NOTICE.md](NOTICE.md). Source code for every distributed build is this repository.
