# 🌙 LunaMail

**LunaMail is a lightweight, fast Gmail desktop client written in Rust with an egui/eframe interface.** It focuses on email only: Google sign-in, the official Gmail API, local caching, system tray and desktop notifications. It replaces the Electron-based Mailspring frontend with a native Rust application.

<p align="center"><img src="assets/lunamail-256.png" width="128" alt="LunaMail logo"></p>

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
- **Attachments**: download, open with the default app, or save to a chosen folder.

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

### Arch Linux (and CachyOS, Manjaro, EndeavourOS)

From the repository:

```bash
cd packaging/arch
makepkg -si
```

`PKGBUILD` builds the release binary and installs the binary, desktop entry, icons and license. You can also build yourself:

```bash
make install        # installs to /usr/local (needs permission for /usr/local)
make install USER=1 # installs to ~/.local without sudo
```

### Debian and Ubuntu

Build a `.deb` (requires `cargo` and `dpkg-dev`):

```bash
packaging/debian/build-deb.sh 0.1.0
sudo apt install ./dist/lunamail_0.1.0_amd64.deb
```

Or download the `.deb` from the GitHub Releases page:

```bash
sudo apt install ./lunamail_0.1.0_amd64.deb
```

### Windows 10 / 11

- **Installer:** run `lunamail-0.1.0-setup.exe` from the GitHub Releases page. It installs per-user by default and can optionally create a desktop shortcut and a startup entry.
- **Portable executable:** download `lunamail-0.1.0-windows-x64-portable.exe` (or the `.zip`) and run it. No installation is needed.

### Build from source (any platform)

Prerequisites: Rust 1.85+ (stable), a C and C++ compiler (bundled SQLite and litehtml), libclang, and a graphical session. On Debian/Ubuntu: `sudo apt install build-essential pkg-config libclang-dev`; on Windows also install LLVM (no GTK or webkit development packages are required).

```bash
git clone https://github.com/lunamail/lunamail.git
cd lunamail
cargo build --release --locked -p lunamail
./target/release/lunamail
```

Run tests with `cargo test --workspace`.

---

## Updating

- **Arch:** pull the new source and run `makepkg -si` again, or update your AUR helper package.
- **Debian/Ubuntu:** download the new `.deb` and run `sudo apt install ./lunamail_<new-version>_amd64.deb`.
- **Windows:** run the new installer over the old one, or replace the portable `.exe`.
- **Source:** `git pull && make install`.
- **In-app:** LunaMail checks mail automatically; releases are published on GitHub Releases. Settings and cached mail stay in place across updates.

---

## Uninstalling

- **Arch:** `sudo pacman -Rns lunamail`
- **Debian/Ubuntu:** `sudo apt remove lunamail`
- **Windows:** Settings > Apps > LunaMail > Uninstall (or delete the portable `.exe`).
- **Source install:** `make uninstall` (or `make uninstall USER=1`).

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

- `.github/workflows/ci.yml` runs tests and a release build on Linux for pushes and pull requests.
- `.github/workflows/release.yml` runs on `v*` tags (or manually) and builds:
  - Linux: release binary, portable `.tar.gz` with checksum, `.deb` package;
  - Windows: portable `.exe` / `.zip` and the Inno Setup installer (`.exe`);
  - publishes all files to the GitHub Release.

The Arch `PKGBUILD` is in `packaging/arch/PKGBUILD` for `makepkg` or AUR packaging.

## Known limitations

- HTML mail is rendered with a built-in simplified renderer, not a full browser engine: tables, CSS colors, custom fonts and web fonts are not shown, and HTML colors are replaced by the app theme. Remote images are fetched when a message is opened. Scripts are never run.
- Attachments can be opened or saved; inline preview is not included.
- Sending uses plain-text bodies. Drafts are created/updated through Gmail's drafts API.
- Only Gmail / Google Workspace accounts that allow Gmail API access are supported (Google accounts with Gmail).

## License

GNU General Public License v3.0 only. See [LICENSE.md](LICENSE.md) and [NOTICE.md](NOTICE.md). Source code for every distributed build is this repository.
