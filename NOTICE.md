# Notices and attribution

LunaMail is a derivative work of **Mailspring** (https://github.com/Foundry376/Mailspring),
Copyright 2017-2026 Mailspring contributors, licensed under the GNU General Public
License version 3. The original Mailspring source code is available in this
repository's git history and at the upstream repository above.

LunaMail is licensed under **GPL-3.0-only** (see `LICENSE.md`). If you distribute
a modified version, you must also make the corresponding source code available
under the same license.

## Reused from Mailspring

- **Google OAuth 2.0 desktop flow** (`crates/lunamail-core/src/oauth.rs`): the
  authorization and token endpoints, loopback redirect on `127.0.0.1:12141`,
  PKCE (S256) with state, offline access, and Google OAuth client credentials
  are taken from Mailspring's `app/internal_packages/onboarding` module so that
  existing Gmail sign-in continues to work without registering a new client.
  The client ID and embedded client secret are Mailspring's. Google may show the
  consent screen as the Mailspring application. Redistributors who prefer their
  own OAuth client can register a Google "Desktop app" client with the same
  loopback redirect and replace the constants in `oauth.rs`.
- **OAuth grant revocation** (`oauth.rs`, based on Mailspring's
  `app/src/oauth-revocation.ts`): disconnecting an account revokes the Google
  grant before deleting local data.
- **Data model concepts** (accounts, threads, messages, labels, Gmail API
  payload shapes): based on Mailspring's TypeScript client and its Gmail
  integration.

## Gmail scopes requested

LunaMail requests only mail and basic profile scopes:

- `https://mail.google.com/`
- `https://www.googleapis.com/auth/userinfo.email`
- `https://www.googleapis.com/auth/userinfo.profile`

Mailspring's contacts and calendar scopes are not requested.

## Original to LunaMail

- The Rust implementation (Gmail API client, MIME builder/parser, SQLite cache,
  background sync, token management).
- The egui/eframe interface, themes, LunaMail name, logo and icons.
- System tray integration, notifications, autostart and packaging.

## Other libraries

LunaMail uses open-source Rust crates listed in `Cargo.lock`, including eframe/egui
(Apache-2.0 OR MIT), reqwest (Apache-2.0 OR MIT), Tokio (MIT), rusqlite (MIT),
mailparse (0.6/BSD-style), keyring (Apache-2.0 OR MIT), ksni (MPL-2.0), tray-icon
(MIT OR Apache-2.0), notify-rust (MIT OR Apache-2.0) and tauri-winrt-notification
(MIT OR Apache-2.0). Their licenses apply to those components.
