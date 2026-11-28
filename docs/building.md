# Building from source

## PC app (Rust)

Needs [Rust](https://rustup.rs) (stable, MSVC toolchain) on Windows.

```powershell
cd jevil_deck
cargo test --release
cargo build --release
```

The exe is `jevil_deck\target\release\jevil_deck.exe`. It serves the panel from a `www` folder next to itself, so copy
`panel\*` to `<exe folder>\www\`. `deploy.bat` does build, copy and restart in one step for development.

## Phone app (Android, no Gradle)

`console/build.sh` builds the APK directly with javac, d8, aapt2, zipalign and apksigner. Needs:

- JDK 17, with `JAVA_HOME` set
- Android SDK with `platforms;android-35` and `build-tools;35.0.0`, with `ANDROID_HOME` set
- Bash (Git Bash on Windows)

```bash
bash console/build.sh
```

Without signing settings it makes a local debug key (`console/debug.keystore`, never committed). For a release
signature set `KEYSTORE`, `KEYSTORE_PASS` and `KEY_ALIAS`.

## Releases

Pushing a tag `v*` runs `.github/workflows/release.yml`: tests, builds both apps, signs the APK with the release key
from repository secrets, and publishes `jevil_deck_windows.zip`, `jevil_deck_console.apk` and `sha256sums.txt`.
