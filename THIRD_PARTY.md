# Third-party components

Tray Remote Control for Android is MIT-licensed (see LICENSE). The app bundles the components below;
each stays under its own license.

## Android app

| Component | License | Notes |
|---|---|---|
| JNA (`net.java.dev.jna:jna`) | Apache-2.0 or LGPL-2.1 | used under Apache-2.0 |
| ZXing core (`com.google.zxing:core`) | Apache-2.0 | QR decoding only |
| AndroidX: Activity, Navigation, Lifecycle, Biometric, CameraX | Apache-2.0 | |
| Jetpack Compose (UI, Material 3, icons) | Apache-2.0 | |
| Kotlin standard library | Apache-2.0 | |
| `trc-core` (Rust crate, git dependency) | MIT | our own shared core, github.com/sultanov-solutions/trc-core |
| Termux `terminal-view` and `terminal-emulator` | Apache-2.0 (see below) | terminal screen |

Apache-2.0 text: https://www.apache.org/licenses/LICENSE-2.0

**Termux.** The termux-app repository is GPLv3 as a whole, with an exception: the
`terminal-view` and `terminal-emulator` modules contain code from Android-Terminal-Emulator
(Apache-2.0) and are published under Apache-2.0. The app uses only these two modules, under
Apache-2.0 (accepted by the owner on 2026-12-13, based on the termux-app LICENSE.md exception).

**NOTICE files.** No bundled Apache-2.0 component is known to ship a NOTICE file that must be
repeated; check the merged assets of a release APK again when versions change.

## Rust core (`core/`)

Main libraries: `russh` (SSH client, Apache-2.0), `ring` (crypto, Apache-2.0 AND ISC, with
BoringSSL/OpenSSL-derived parts), `tokio` (MIT), `UniFFI` (MPL-2.0), `argon2`, `aes-gcm`,
`ed25519-dalek`, `curve25519-dalek` (BSD-3-Clause), `tar`, `serde_json`, `base64`, `zeroize`, `rustls` (TLS for Kubernetes API servers, ring backend), `webpki-roots`, `yaml-rust2` (kubeconfig).

**UniFFI is MPL-2.0** (file-level copyleft). It is used unmodified; its source is at
https://github.com/mozilla/uniffi-rs .

All crates the core build resolves (`cargo metadata --locked`, Android target; includes build-time
crates), grouped by license expression:

### MIT OR Apache-2.0

aead 0.6.1, aes 0.9.4, aes-gcm 0.11.1, anyhow 1.0.105, argon2 0.6.0, arraydeque 0.5.1, askama 0.16.1, askama_derive 0.16.1, askama_macros 0.16.1, askama_parser 0.16.1, async-trait 0.1.92, autocfg 1.5.1, base16ct 1.0.0, base64 0.23.1, base64ct 1.8.3, basic-toml 0.1.10, bcrypt-pbkdf 0.11.0, bitflags 2.13.2, blake2 0.11.0, block-buffer 0.12.2, block-padding 0.4.2, blowfish 0.10.0, camino 1.2.6, cargo-platform 0.3.3, cbc 0.2.1, cc 1.14.0, cfg-if 1.0.5, chacha20 0.10.2, cipher 0.5.2, cmov 0.5.4, const-oid 0.10.3, cpubits 0.1.1, cpufeatures 0.3.2, crc32fast 1.5.6, crypto-bigint 0.7.12, crypto-common 0.2.2, crypto-primes 0.7.2, ctr 0.10.1, ctutils 0.4.9, delegate 0.13.5, der 0.8.3, des 0.9.0, digest 0.11.3, ecdsa 0.17.1, ed25519 3.0.0, elliptic-curve 0.14.3, enum_dispatch 0.3.13, equivalent 1.0.3, errno 0.3.15, fastrand 2.5.0, ff 0.14.0, filetime 0.2.30, find-msvc-tools 0.1.18, flate2 1.1.11, fs-err 3.3.2, futures 0.3.34, futures-channel 0.3.34, futures-core 0.3.34, futures-executor 0.3.34, futures-io 0.3.34, futures-macro 0.3.34, futures-sink 0.3.34, futures-task 0.3.34, futures-util 0.3.34, getrandom 0.2.17, getrandom 0.4.4, ghash 0.6.0, glob 0.3.4, group 0.14.0, hashbrown 0.15.5, hashbrown 0.17.2, hashlink 0.10.0, heck 0.5.0, hex 0.4.3, hex-literal 1.1.0, hkdf 0.13.0, hmac 0.13.0, hybrid-array 0.4.16, indexmap 2.15.0, inout 0.2.6, itoa 1.0.19, keccak 0.2.3, libc 0.2.191, log 0.4.35, md5 0.8.1, minimal-lexical 0.2.1, ml-dsa 0.1.3, module-lattice 0.2.6, num-bigint 0.5.1, num-integer 0.1.47, num-traits 0.2.19, once_cell 1.21.4, p256 0.14.0, p384 0.14.0, p521 0.14.1, password-hash 0.6.1, pbkdf2 0.13.0, pem-rfc7468 1.0.0, percent-encoding 2.3.2, phc 0.6.1, pin-project-lite 0.2.19, pkcs1 0.8.0, pkcs5 0.8.1, pkcs8 0.11.0, plain 0.2.3, poly1305 0.9.1, polyval 0.7.3, primefield 0.14.0, primeorder 0.14.0, proc-macro2 1.0.107, quote 1.0.47, rand 0.10.5, rand_core 0.10.1, rfc6979 0.6.0, rsa 0.10.0, rustc-hash 2.1.4, rustc_version 0.4.1, rustls-pki-types 1.16.0, salsa20 0.11.0, scrypt 0.12.0, sec1 0.8.1, semver 1.0.28, serde 1.0.230, serde_core 1.0.230, serde_derive 1.0.230, serde_json 1.0.157, serde_spanned 1.1.3, serdect 0.4.3, sha1 0.11.0, sha2 0.11.3, shake 0.1.0, shlex 2.0.1, signature 3.0.0, siphasher 1.0.5, socket2 0.6.7, spki 0.8.1, sponge-cursor 0.1.0, ssh-cipher 0.4.0-rc.0, ssh-encoding 0.4.0-rc.2, ssh-key 0.7.0-rc.13, static_assertions 1.1.0, syn 2.0.119, syn 3.0.10, sys-locale 0.3.2, tar 0.4.46, tempfile 3.27.0, thiserror 2.0.21, thiserror-impl 2.0.21, tokio-rustls 0.26.6, toml 1.2.3+spec-1.1.0, toml_datetime 1.1.3+spec-1.1.0, toml_parser 1.1.7+spec-1.1.0, toml_writer 1.2.0+spec-1.1.0, typenum 1.20.1, unicode-width 0.2.3, universal-hash 0.6.1, wnaf 0.14.1, yaml-rust2 0.10.4, zeroize 1.9.2

### MIT

bytes 1.12.2, cargo_metadata 0.23.1, cfg_aliases 0.2.2, data-encoding 2.11.1, goblin 0.8.2, mio 1.2.6, nix 0.31.4, nom 7.1.3, scroll 0.12.0, scroll_derive 0.12.1, simd-adler32 0.3.10, slab 0.4.12, smawk 0.3.3, textwrap 0.16.4, tokio 1.54.2, tokio-macros 2.7.2, weedle2 5.0.0, winnow 1.0.5, zmij 1.0.23

### MPL-2.0

uniffi 0.33.0, uniffi_bindgen 0.33.0, uniffi_core 0.33.0, uniffi_internal_macros 0.33.0, uniffi_macros 0.33.0, uniffi_meta 0.33.0, uniffi_parse_rs 0.33.0, uniffi_pipeline 0.33.0, uniffi_udl 0.33.0

### Apache-2.0

codespan-reporting 0.13.1, russh 0.66.1, russh-cryptovec 0.66.0, russh-util 0.66.0

### Unlicense OR MIT

byteorder 1.5.1, memchr 2.8.4, termcolor 1.4.1

### BSD-3-Clause

curve25519-dalek 5.1.0, ed25519-dalek 3.0.0, subtle 2.6.1

### Zlib

foldhash 0.1.5, foldhash 0.2.0, zlib-rs 0.6.9

### Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT

linux-raw-sys 0.12.1, rustix 1.1.6

### 0BSD OR MIT OR Apache-2.0

adler2 2.0.1

### MIT OR Zlib OR Apache-2.0

miniz_oxide 0.9.1

### Apache-2.0 AND ISC

ring 0.17.14

### Apache-2.0 WITH LLVM-exception

target-lexicon 0.13.6

### (MIT OR Apache-2.0) AND Unicode-3.0

unicode-ident 1.0.27

### Apache-2.0 OR ISC OR MIT

rustls 0.23.49

### CDLA-Permissive-2.0

webpki-roots 1.0.12 (the Mozilla root certificate list, data only)

### ISC

rustls-webpki 0.103.17, untrusted 0.9.0
