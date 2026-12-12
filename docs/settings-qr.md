# Settings transfer by QR code: tray → phone

Contract between the tray (it makes the code) and the Android app (it reads it). Both sides
implement exactly this format. Status: agreed with the owner; the tray side is being implemented (`src/pair.rs`).

## What the owner gets

In the tray menu: **Settings ▸ Connect a phone…** (its own small window). The window shows a QR code and, in large letters
next to it, a one-time code like `K7Q2-9MXP`. In the app: **Import from computer** → the camera
reads the QR → the app asks for the code → it shows "5 machines, 5 host keys - import?" → done.

The QR is encrypted. A photo or screenshot of the QR alone is useless without the code; the code is
never inside the QR.

## What is transferred

| Field | Content |
|---|---|
| `settings` | The text of `tray-remote-control.json` as the tray has it (comments included). It holds no secrets: private keys are never in the settings file. Desktop paths (`keys`, `identity`, `editor`, `browser`, `kubeconfig`) mean nothing on a phone; the app ignores the paths but keeps key **names** (the phone uses its own key with the same name for a machine). |
| `hosts` | Host key fingerprints the computer already trusts, for each machine and jump host in the settings: `{ "host:port": ["SHA256:...", ...] }`. Taken from the user's `~/.ssh/known_hosts` with `ssh-keygen -l -F "[host]:port"` (or `host` for port 22) - **never** by connecting (`ssh-keyscan` would trust whatever answers). Hosts not in `known_hosts` are left out; the phone asks about them on first connection as usual. Hashed `known_hosts` entries work with `-F`. |
| `from` | Tray version, e.g. `0.5.0+3016588`. |
| `created` | Unix time (seconds). The phone refuses codes older than 15 minutes. |

Never transferred: private keys, passwords, kubeconfig contents, agent settings, the MCP switch.

## Format

Plaintext - JSON, UTF-8:

```json
{ "v": 1, "settings": "...", "hosts": { "10.0.0.5:22": ["SHA256:..."] }, "from": "0.5.0+3016588", "created": 1797000000 }
```

1. `packed` = raw DEFLATE (RFC 1951, no zlib header) of the plaintext.
2. The one-time code: 8 random characters from Crockford Base32 (`0123456789ABCDEFGHJKMNPQRSTVWXYZ`,
   40 bits) from the OS random generator, shown as `XXXX-XXXX`. On input the phone ignores `-` and
   spaces, uppercases, and maps `O`→`0`, `I`/`L`→`1`.
3. `salt` = 16 random bytes. `key` = Argon2id(password = the 8 code characters without `-`,
   salt, memory 64 MiB, iterations 3, parallelism 1, output 32 bytes).
4. `nonce` = 12 random bytes. `sealed` = AES-256-GCM(key, nonce, packed, AAD = `TRC1`)
   (ciphertext followed by the 16-byte tag).
5. `blob` = `0x01` (format version) ‖ `salt` ‖ `nonce` ‖ `sealed`.
6. QR text = `TRC1:` + base64url(blob) without padding. QR in byte mode, error correction M.

**Size.** One QR holds about 2300 characters at level M. If the QR text is longer, the tray shows
"Too many settings for one QR code" and offers **Save to file** instead: the same QR text written
to `trc-settings.trcpair`, with the one-time code shown as before. The phone imports that file with
the system file picker and asks for the code. (A series of QR codes can come later if needed.)

**Wrong code / damaged QR.** GCM fails → the phone says "Wrong code or damaged QR" and lets you
retry the code; after 5 wrong codes it asks to make a new QR. Nothing is stored until the import is
confirmed.

## Where the code lives

The format is shared logic, so it is written once, in the tray, in a new file `src/pair.rs`
without platform dependencies (pure functions: `seal(plain, code) -> String`,
`open(text, code) -> Result<Vec<u8>>`, `new_code()`), with tests: round trip, wrong code, damaged
text, old format version, code normalisation, a fixed test vector that the phone checks too:
code `K7Q2-9MXP`, salt 16 × `0x11`, nonce 12 × `0x22`, plaintext
`{"v":1,"settings":"{}","hosts":{},"from":"test","created":0}` → the QR text in the tray's test. The Android core gets `pair.rs` through the daily sync
(`scripts/upstream-sync.sh` gains the line `src/pair.rs:core/src/pair.rs`).

Crates (pure Rust, build for all tray targets and Android): `argon2`, `aes-gcm`, `miniz_oxide`
(raw DEFLATE), `base64`, `getrandom`. QR drawing in the tray: `qrcode` crate → SVG/PNG in the
settings page.

## Tray side ("Connect a phone" window)

- Tray menu item **Settings ▸ Connect a phone…** opens its own window. It builds the payload from the settings file on disk (saved
  changes only - if there are unsaved ones, ask to save first) and `known_hosts`.
- Dialog: the QR, the code in large monospace letters, "Valid for 15 minutes", **Save to file**,
  **Close**. Closing forgets the code; the next press makes a new code and salt.
- Nothing listens on the network: the transfer is the camera (or a file). The program keeps its
  rule of opening no ports.

## Phone side

- **Import from computer** on the Settings screen: camera scan (CameraX + a QR decoder, no Google
  Play services dependency), or **From file** for `.trcpair`.
- Code input with the normalisation above; decryption in the Rust core (`pair::open`).
- Preview: number of machines, settings problems (from `parse_settings`), number of host keys, the
  tray version and age. **Import** replaces the settings text and adds the host fingerprints to the
  trusted hosts. A fingerprint that conflicts with an already trusted one is **not** replaced
  silently: the conflict is listed and the old one stays until the user replaces it by hand.
