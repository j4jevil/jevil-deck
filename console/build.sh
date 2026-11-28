#!/usr/bin/env bash
# Builds jevil_deck_console.apk without Gradle: javac -> d8 -> aapt2 link -> zipalign -> apksigner.
# Needs JDK 17 (JAVA_HOME) and the Android SDK (ANDROID_HOME) with platform android-35 and build-tools 35.0.0.
# Signing: set KEYSTORE, KEYSTORE_PASS and KEY_ALIAS for a release build; otherwise a local debug key is made.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
: "${JAVA_HOME:?set JAVA_HOME to a JDK 17}"
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
bt="$ANDROID_HOME/build-tools/${BUILD_TOOLS:-35.0.0}"
jar="$ANDROID_HOME/platforms/android-35/android.jar"
tool() { for s in "" .exe .bat; do [ -f "$bt/$1$s" ] && { echo "$bt/$1$s"; return; }; done; echo "missing $1 in $bt" >&2; exit 1; }
out="$here/build"
rm -rf "$out" && mkdir -p "$out/classes" "$out/dex"
"$JAVA_HOME/bin/javac" -source 17 -target 17 -classpath "$jar" -d "$out/classes" $(find "$here/src" -name '*.java')
"$(tool d8)" --min-api 30 --lib "$jar" --output "$out/dex" $(find "$out/classes" -name '*.class')
"$(tool aapt2)" link -I "$jar" --manifest "$here/android_manifest.xml" -o "$out/unsigned.apk"
(cd "$out/dex" && "$JAVA_HOME/bin/jar" uf "$out/unsigned.apk" classes.dex)
"$(tool zipalign)" -f 4 "$out/unsigned.apk" "$out/aligned.apk"
if [ -n "${KEYSTORE:-}" ]; then
  ks="$KEYSTORE"; pass="$KEYSTORE_PASS"; alias="${KEY_ALIAS:-jevil}"
else
  ks="$here/debug.keystore"; pass=android; alias=jevil
  [ -f "$ks" ] || "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$ks" -storepass "$pass" -keypass "$pass" -alias "$alias" -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Jevil Deck debug"
fi
"$(tool apksigner)" sign --ks "$ks" --ks-pass "pass:$pass" --ks-key-alias "$alias" --out "$here/jevil_deck_console.apk" "$out/aligned.apk"
echo built "$here/jevil_deck_console.apk"
