#!/bin/sh
# Prototype packaging: build the APK, then rewrite its manifest to allow plain
# http (pages served from the Mac), which cargo-apk has no field for.
# Usage: web-apk.sh [--no-build]   (needs CARGO_TARGET_DIR)
set -eu
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:-/opt/homebrew/share/android-sdk}
export ANDROID_HOME="$sdk" ANDROID_NDK_ROOT="${ANDROID_NDK_ROOT:-$sdk/ndk/24.0.8215888}"
[ "${1:-}" = "--no-build" ] || cargo apk build
tools=$(ls -d "$sdk"/build-tools/*/ | tail -1)
dir=$CARGO_TARGET_DIR/debug/apk
sed -i '' 's/<application android:debuggable/<application android:usesCleartextTraffic="true" android:debuggable/' "$dir/AndroidManifest.xml"
cd "$dir"
rm -f web.apk web-unaligned.apk
"$tools/aapt" package -f -F web-unaligned.apk -M AndroidManifest.xml -I "$sdk/platforms/android-32/android.jar"
"$tools/aapt" add -0 "" web-unaligned.apk lib/arm64-v8a/*.so >/dev/null
"$tools/zipalign" -p 4 web-unaligned.apk web.apk
rm web-unaligned.apk
"$tools/apksigner" sign --ks ~/.android/debug.keystore --ks-pass pass:android web.apk
echo "$dir/web.apk"
