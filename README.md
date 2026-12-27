<img src="brand/mark.svg" width="120" alt="dupe">

# dupe

Same notifs, both screens. Whatever pings your Android phone pops up on your
Windows PC, and the other way round. Dismiss it on one, it's gone on both.

- **Live.** Each device keeps one websocket open. No polling the server.
- **End-to-end encrypted.** The pairing QR holds the only key. The relay stores
  ciphertext and deletes it after 24 hours.
- **No account.** Scan a QR, done.
- **Mute apps** you don't want to share, and copy login codes with one tap.

## Download

- **Android 8+:** [dupe.apk](https://github.com/alchemist4real/dupe/raw/main/download/dupe.apk)
- **Windows:** [dupe-setup.exe](https://github.com/alchemist4real/dupe/raw/main/download/dupe-setup.exe)

Early build. The Windows app hasn't been tested on a real PC yet. If either gets
blocked, see [Install warnings](#install-warnings).

## How it fits together

| Path | What it is |
| --- | --- |
| `core/` | Rust. Pairing, encryption, live socket, catch-up, feed. Shared by both apps. |
| `app/` | Rust + Tauri 2. One UI (`app/ui`, plain HTML/CSS/JS) for the EXE and the APK. |
| `app/src/win.rs` | Reads the Windows notification centre and shows toasts. |
| `app/gen/android/` | Kotlin glue: notification listener, showing and cancelling. |
| `server/` | Rust function on Vercel, plus a passphrase-locked showcase page. |
| `server/migrations/` | Postgres schema for Supabase. |

```
phone ──POST ciphertext──▶ Vercel (Rust) ──▶ Postgres ──broadcast──▶ PC
  ◀───────────────── one open socket per device ─────────────────▶
```

The sockets go to Supabase Realtime, not Vercel, because holding connections
open around the clock on a Vercel function is slow to reconnect and expensive.
Messages are numbered per room, so a device that was offline notices the gap
and pulls what it missed.

## Build

Needs Rust and Node (for the Tauri CLI only).

```bash
cd app && npm i && npm run tauri build                                   # Windows installer
cd app && npm i && npm run tauri android build -- --apk --target aarch64 armv7  # APK
```

Set `DUPE_RELAY=https://your-relay.example` at build time to use your own relay.

For a signed APK, put `keystore.properties` in `app/gen/android/`:

```
storeFile=/absolute/path/dupe.keystore
keyAlias=dupe
password=...
```

## Run your own relay

1. Run `server/migrations/0001_dupe.sql` on a Supabase project.
2. `openssl rand -hex 32` is your `RELAY_SECRET`. Put its sha256 in `dupe.config`.
3. Deploy `server/` to Vercel with the variables from `server/.env.example`.
   `DUPE_PASS` opens the showcase page. Leave it out and the page stays locked.

## Test

```bash
cargo test -p dupe-core
(cd server && cargo run) &     # with the env vars set
RELAY=http://127.0.0.1:8787 cargo run -p dupe-core --example e2e
```

`node app/dev/preview.mjs` serves the UI with fake data in a browser. None of
that ships in the app.

## Good to know

- Android 15 and later hides login codes from apps like this one, so those may
  arrive as "sensitive content hidden".
- Ongoing notifications (music, downloads, calls in progress) aren't synced.
- Windows only lists what reaches its notification centre. Apps that draw their
  own popups can't be seen.

Fonts: [Anybody](https://github.com/Etcetera-Type-Co/Anybody) and
[Familjen Grotesk](https://github.com/Familjen/Familjen-Grotesk), both OFL.

## Install warnings

dupe reads notifications and isn't in a store, so both systems are suspicious of
it. The app asks for as little as it can (no SMS, accessibility, contacts or
storage), and the APK is signed. The rest is about reputation, which code can't fix:

- **Android, by cable:** `adb install dupe.apk` skips the unverified-developer check.
- **Android, for good:** register `lol.dupe.app` and its signing key in the Android
  Developer Console. A limited distribution account is free and covers 50 devices.
- **Windows, your own PC:** right-click the downloaded exe → Properties → Unblock.
- **Windows, for good:** ship it through the Microsoft Store as MSIX, which Microsoft
  signs. A bought certificate still warns until enough people have downloaded the file.
