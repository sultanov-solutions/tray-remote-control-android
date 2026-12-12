# Releasing

Publishing (push, tag) is done only on the owner's word. Pushing a tag `vX.Y.Z` runs
`.github/workflows/release.yml`.

## Version

- One place: `trcVersion` in `android/gradle.properties`. `core/Cargo.toml` `version` must be the same
  (the Gradle task `checkCoreVersion` fails the build otherwise); keep `core/Cargo.lock` in step.
- `versionName` = `trcVersion`.
- `versionCode` = `(major*10000 + minor*100 + patch) * 10 + abi`, abi: universal 0, armeabi-v7a 1,
  arm64-v8a 2, x86_64 3. For 0.1.0: 1000 (universal), 1001, 1002, 1003. Every next version is higher
  for every ABI; at most 100 patch / 100 minor numbers per level.

## Signing key (once, by the owner)

Android updates only install over an APK signed with the same key. **If the key is lost, users cannot
update: they must uninstall (losing the app's data) and install again.** Make the key once, back it up
at once.

```
keytool -genkeypair -v -keystore trc-release.jks -alias trc -keyalg RSA -keysize 4096 \
  -validity 10950 -storetype PKCS12
```

`10950` days is about 30 years. Choose a long password for the store (with PKCS12 the key password
is the same). Keep `trc-release.jks` and both passwords in at least two separate private places
(password manager and an offline copy). Never put them into the repository (`*.jks`, `*.keystore` are
in `.gitignore`).

Show the certificate fingerprint and note it somewhere public (README or release notes): users can then
compare it with `apksigner verify --print-certs`.

```
keytool -list -v -keystore trc-release.jks -alias trc | grep SHA256
```

## GitHub secrets

Repository, Settings, Secrets and variables, Actions:

| Secret | Value |
|---|---|
| `TRC_KEYSTORE_BASE64` | `base64 -w0 trc-release.jks` |
| `TRC_KEYSTORE_PASSWORD` | store password |
| `TRC_KEY_ALIAS` | `trc` |
| `TRC_KEY_PASSWORD` | key password (same as the store password for PKCS12) |

The workflow decodes the keystore to a temporary file and passes it to Gradle in the environment
variables `TRC_KEYSTORE_FILE`, `TRC_KEYSTORE_PASSWORD`, `TRC_KEY_ALIAS`, `TRC_KEY_PASSWORD`. When any
secret is missing, the release job fails with a message.

## Steps

1. Everything committed; `docker/build.sh test` and `docker/build.sh release` pass.
2. Version in `android/gradle.properties` and `core/Cargo.toml` (+ `Cargo.lock`).
3. `CHANGELOG.md`: rename `Unreleased` into `## [X.Y.Z] - YYYY-MM-DD`, add an empty `## [Unreleased]`
   above, add the link line at the bottom. The release notes are cut from this section.
4. Check `THIRD_PARTY.md` against the dependencies (the Termux license note needs the owner's check).
5. Grep the diff since the last release for personal data. Commit `Release X.Y.Z`, push `main`, wait for CI.
6. `git tag -a vX.Y.Z -m "Tray Remote Control for Android X.Y.Z"` and push the tag.
7. Check the release: four `.apk` (universal, arm64-v8a, armeabi-v7a, x86_64) and four `.sha256`.

## Local build

`docker/build.sh release` builds the same APKs into `dist/`. With `TRC_KEYSTORE_FILE`,
`TRC_KEYSTORE_PASSWORD`, `TRC_KEY_ALIAS`, `TRC_KEY_PASSWORD` set on the host they are signed; without
them the files are named `*-release-unsigned.apk` and cannot be installed.
