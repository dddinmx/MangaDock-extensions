#!/usr/bin/env bash
set -euo pipefail

: "${ANDROID_BUILD_TOOLS:?Set ANDROID_BUILD_TOOLS to the Android SDK build-tools directory}"
: "${ANDROID_PLATFORM_JAR:?Set ANDROID_PLATFORM_JAR to the Android platform android.jar}"
: "${FANQIE_BUILD_DIR:?Set FANQIE_BUILD_DIR to an absolute build output directory}"

cd -- "$(dirname -- "$0")"
mkdir -p "$FANQIE_BUILD_DIR/deps" "$FANQIE_BUILD_DIR/host" "$FANQIE_BUILD_DIR/classes" "$FANQIE_BUILD_DIR/dex"
maven=https://repo.maven.apache.org/maven2
download() {
    local path="$1"
    local name="$2"
    if [[ ! -s "$FANQIE_BUILD_DIR/deps/$name" ]]; then
        curl --fail --silent --show-error --location "$maven/$path" -o "$FANQIE_BUILD_DIR/deps/$name.tmp"
        mv "$FANQIE_BUILD_DIR/deps/$name.tmp" "$FANQIE_BUILD_DIR/deps/$name"
    fi
}

download com/squareup/okhttp3/okhttp/3.14.9/okhttp-3.14.9.jar okhttp.jar
download com/squareup/okio/okio/1.17.5/okio-1.17.5.jar okio.jar

deps="$FANQIE_BUILD_DIR/deps"
classpath="$ANDROID_PLATFORM_JAR:$deps/okhttp.jar:$deps/okio.jar"
find host-api -name '*.java' | sort > "$FANQIE_BUILD_DIR/host-sources.txt"
javac --release 8 -encoding UTF-8 -cp "$classpath" \
    -d "$FANQIE_BUILD_DIR/host" @"$FANQIE_BUILD_DIR/host-sources.txt"
javac --release 8 -encoding UTF-8 -cp "$classpath:$FANQIE_BUILD_DIR/host" \
    -d "$FANQIE_BUILD_DIR/classes" src/main/java/Fanqie.java
jar cf "$FANQIE_BUILD_DIR/extension.jar" -C "$FANQIE_BUILD_DIR/classes" .
jar cf "$FANQIE_BUILD_DIR/host.jar" -C "$FANQIE_BUILD_DIR/host" .
"$ANDROID_BUILD_TOOLS/d8" --release --min-api 21 \
    --lib "$ANDROID_PLATFORM_JAR" --classpath "$FANQIE_BUILD_DIR/host.jar" \
    --classpath "$deps/okhttp.jar" --classpath "$deps/okio.jar" \
    --output "$FANQIE_BUILD_DIR/dex" "$FANQIE_BUILD_DIR/extension.jar"

"$ANDROID_BUILD_TOOLS/aapt2" compile --dir src/main/res -o "$FANQIE_BUILD_DIR/resources.zip"
"$ANDROID_BUILD_TOOLS/aapt2" link -I "$ANDROID_PLATFORM_JAR" \
    --manifest src/main/AndroidManifest.xml -o "$FANQIE_BUILD_DIR/unaligned.apk" "$FANQIE_BUILD_DIR/resources.zip"
(
    cd "$FANQIE_BUILD_DIR/dex"
    zip -q -X "$FANQIE_BUILD_DIR/unaligned.apk" classes.dex
)
"$ANDROID_BUILD_TOOLS/zipalign" -f -p 4 "$FANQIE_BUILD_DIR/unaligned.apk" "$FANQIE_BUILD_DIR/unsigned.apk"
echo "unsigned: $FANQIE_BUILD_DIR/unsigned.apk"

# Optional signing: set FANQIE_KEYSTORE, FANQIE_KS_PASS, FANQIE_KEY_ALIAS
# (and optionally FANQIE_KEY_PASS, FANQIE_APK_OUT) to also produce a signed APK.
if [[ -n "${FANQIE_KEYSTORE:-}" ]]; then
    : "${FANQIE_KS_PASS:?Set FANQIE_KS_PASS when FANQIE_KEYSTORE is set}"
    : "${FANQIE_KEY_ALIAS:?Set FANQIE_KEY_ALIAS when FANQIE_KEYSTORE is set}"
    signed_out="${FANQIE_APK_OUT:-$FANQIE_BUILD_DIR/tachiyomi-zh.mangadockfanqie-v1.4.3.apk}"
    "$ANDROID_BUILD_TOOLS/apksigner" sign \
        --ks "$FANQIE_KEYSTORE" \
        --ks-pass "env:FANQIE_KS_PASS" \
        --ks-key-alias "$FANQIE_KEY_ALIAS" \
        --key-pass "env:${FANQIE_KEY_PASS_VAR:-FANQIE_KS_PASS}" \
        --out "$signed_out" "$FANQIE_BUILD_DIR/unsigned.apk"
    "$ANDROID_BUILD_TOOLS/apksigner" verify --verbose --print-certs "$signed_out"
    echo "signed: $signed_out"
fi
