#!/usr/bin/env bash
# Build + package + sign + (optional) deploy an Azul cdylib as an APK,
# entirely from the command line. No Gradle, no Android Studio.
#
# Required tools (validated by check-prereqs-mobile.sh):
#   sdkmanager + build-tools 34.0.0 (aapt2, zipalign, apksigner)
#   platform-tools (adb)
#   NDK 27 (linker config in workspace .cargo/config.toml)
#   JDK 17 (apksigner / keytool)
#
# Usage:
#   bash scripts/build-android.sh aarch64-linux-android [APP_NAME] [PACKAGE]
#
# Env knobs:
#   AZ_ANDROID_NO_DEPLOY=1   only make the APK, do not install it on the connected phone. Such a file can be handed on, so it needs a key:
#   AZ_ANDROID_KEYSTORE=...  the key store to sign with (alias androiddebugkey, password android)
#   AZ_ANDROID_DEBUG_KEY=1   or the word that this file is for trying: it gets the key that everybody has (scripts/android/debug.keystore).
#                            What people download has the release key instead: scripts/android/release_sign.py
#   AZ_ANDROID_FEATURES=...  override cargo --features list (default: same as Sprint F gate)
#   AZ_ANDROID_LINK_LIB=...  the prebuilt libazul.so of this ABI (scripts/demo_lib.sh): the app is
#                            built with link-dynamic against it (AZ_LINK_PATH, no engine crate
#                            compiles) and the APK carries it next to the app's own library
#   AZ_ANDROID_PERMISSIONS=a,b  <uses-permission> entries on top of the template's normal ones
#   AZ_ANDROID_LOCALAI_RUNTIME=...  the runtime library of the on-device AI for this ABI (scripts/ci/localai_runtime.sh): it goes into
#                          lib/<abi>/ of the APK as libazul_localai_candle.so, where the app finds it by its name
#   AZ_DOCUMENTS=<file.json>    the files and links the app opens ([[document]] / [links] of its app.toml as JSON):
#                            <intent-filter>s for the app's activity, made by scripts/documents_manifest.py (none declared: none made)
#   AZ_ANDROID_BUILD_JSON=...   where cargo's JSON log goes (default target/android-build-<crate>-<target>.json),
#                            read by scripts/demo_gate.py (the engine crates must not appear in it)
#   VERSION_NAME, VERSION_CODE, LABEL   the manifest's version and the name under the icon
#   AZ_APP_DIR=apps/notes    the folder of an app.toml (doc/app_metadata.md): the package id, the names in every language, EXACTLY the
#                            permissions of the app and its icon come from there (PACKAGE, LABEL and the template's permissions do not
#                            count). Without it the APK has the template's permissions and an icon drawn from its name
#   AZ_APP_SUFFIX=e2e        a mark behind the names of a QA build

set -euo pipefail

TARGET="${1:-aarch64-linux-android}"
APP_NAME="${2:-azul-example}"
PACKAGE="${3:-com.azul.example}"
# CRATE is the package built as the NativeActivity cdylib. A demo opts into
# Android by declaring `crate-type=["cdylib","rlib"]` + an `android_main` shim
# (see guide/mobile.md); a plain bin produces no .so and is skipped here.
CRATE="${4:-${AZ_ANDROID_CRATE:-azul-dll}}"
LIB_NAME="${CRATE//-/_}"
VERSION_CODE="${VERSION_CODE:-1}"
VERSION_NAME="${VERSION_NAME:-1.0}"
LABEL="${LABEL:-${APP_NAME}}"

case "$TARGET" in
    aarch64-linux-android)    ABI=arm64-v8a ;;
    armv7-linux-androideabi)  ABI=armeabi-v7a ;;
    x86_64-linux-android)     ABI=x86_64 ;;
    i686-linux-android)       ABI=x86 ;;
    *) echo "unknown Android target: $TARGET" >&2; exit 2 ;;
esac

# Who signs, asked before the long build. A phone takes an update of an app from whoever signed the installed one. The debug key stands in the
# repository with its password, so everybody could make an "update" of an app that carries it.
KS="${AZ_ANDROID_KEYSTORE:-}"
if [[ -z "$KS" && "${AZ_ANDROID_NO_DEPLOY:-}" == "1" && "${AZ_ANDROID_DEBUG_KEY:-}" != "1" ]]; then
    echo "no key to sign the APK with: name one with AZ_ANDROID_KEYSTORE, or say with AZ_ANDROID_DEBUG_KEY=1 that this file is only for trying" >&2
    exit 8
fi
if [[ -n "$KS" && ! -f "$KS" ]]; then
    echo "AZ_ANDROID_KEYSTORE=$KS is not a file" >&2
    exit 8
fi

: "${ANDROID_HOME:=/opt/homebrew/share/android-commandlinetools}"
: "${ANDROID_NDK_HOME:=$ANDROID_HOME/ndk/27.0.12077973}"
export ANDROID_HOME ANDROID_NDK_HOME

if [[ -z "${JAVA_HOME:-}" ]] && [[ -d /opt/homebrew/opt/openjdk@17 ]]; then
    export JAVA_HOME="/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
fi

# The C and C++ in build scripts (blake3's SIMD, zstd, ...) compiles for the target with the
# NDK's clang. The cc crate looks for `<target>-clang`, which the NDK names with the API
# level, so it is named here (unless the caller named one).
case "$(uname -s)" in
    Darwin) NDK_HOST=darwin-x86_64 ;;
    *)      NDK_HOST=linux-x86_64 ;;
esac
NDKBIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$NDK_HOST/bin"
case "$TARGET" in
    armv7-linux-androideabi) CLANG_TARGET=armv7a-linux-androideabi ;;
    *)                       CLANG_TARGET="$TARGET" ;;
esac
TARGET_ENV="${TARGET//-/_}"
for tool in "CC:${CLANG_TARGET}24-clang" "CXX:${CLANG_TARGET}24-clang++" "AR:llvm-ar"; do
    var="${tool%%:*}_${TARGET_ENV}"
    if [[ -z "${!var:-}" ]]; then
        export "$var=$NDKBIN/${tool#*:}"
    fi
done
# The LINKER cargo links the cdylib with (the app's own, and azul-dll's when it is built link-dynamic).
# The workspace's .cargo/config.toml names it once, for the Homebrew layout of a Mac
# (/opt/homebrew/...darwin-x86_64/...): anywhere else (a Linux runner) cargo stops with
# "error: linker ... not found" at the first cdylib it links, which is how the first x86_64 emulator
# run died (2026-11-26: the library step, scripts/demo_lib.sh, named its linker, this step did not).
# The environment wins over config.toml, so name the linker of THIS NDK (unless the caller named one).
TARGET_UPPER="$(echo "$TARGET_ENV" | tr '[:lower:]' '[:upper:]')"
for tool in "LINKER:${CLANG_TARGET}24-clang" "AR:llvm-ar"; do
    var="CARGO_TARGET_${TARGET_UPPER}_${tool%%:*}"
    if [[ -z "${!var:-}" ]]; then
        export "$var=$NDKBIN/${tool#*:}"
    fi
done

BT="$ANDROID_HOME/build-tools/34.0.0"
PLATFORM="$ANDROID_HOME/platforms/android-34"

for need in "$BT/aapt" "$BT/aapt2" "$BT/zipalign" "$BT/apksigner" "$PLATFORM/android.jar"; do
    [[ -e "$need" ]] || { echo "missing $need — run sdkmanager 'build-tools;34.0.0' 'platforms;android-34'" >&2; exit 3; }
done

# THE ASSET PATHS (ledger A11Y-6). A change of the contrast level (Settings > Display > Color contrast), of the wallpaper colours and of any runtime
# resource overlay is a change of the app's asset paths (ActivityInfo.CONFIG_ASSETS_PATHS). An activity that does not name it in
# android:configChanges is made again by the system, and a native app cannot be made again in its process (AzulActivity.onDestroy ends it): the
# person changes a setting and the app starts again, cold. The manifest token for it, `assetsPaths`, is in the platform jars from API 36 on (aapt2 of
# the android-34 jar refuses it, and refuses a number for a flags attribute): the manifest is linked against the newest installed platform of 36 or
# later, and the token is added to the activity's list. The app runs on every device the minSdk allows: the bit is the platform's own since the
# overlays exist, only its name is new. Without such a platform the build goes on and says that the setting restarts the app.
LINK_PLATFORM="$PLATFORM"
LINK_API=0
for candidate in "$ANDROID_HOME"/platforms/android-*; do
    api="${candidate##*android-}"
    case "$api" in ''|*[!0123456789]*) continue ;; esac
    if (( api >= 36 && api > LINK_API )) && [[ -f "$candidate/android.jar" ]]; then
        LINK_API="$api"
        LINK_PLATFORM="$candidate"
    fi
done
CONFIG_CHANGES_EXTRA=""
if (( LINK_API >= 36 )); then
    CONFIG_CHANGES_EXTRA="|assetsPaths"
    echo "==> manifest linked against android-$LINK_API: the activity takes a change of the asset paths (the contrast level) itself"
else
    echo "NOTE: no platforms;android-36 (or later): a change of the contrast level restarts this app (a cold start). Install it with: sdkmanager 'platforms;android-36'" >&2
fi

# The one libazul of this ABI, built once by the lib job (scripts/demo_lib.sh): every app links it over the
# C ABI (azul-dll's link-dynamic) instead of compiling the engine into its own library.
LINK_LIB="${AZ_ANDROID_LINK_LIB:-}"
if [[ -n "$LINK_LIB" ]]; then
    [[ -f "$LINK_LIB" ]] || { echo "AZ_ANDROID_LINK_LIB=$LINK_LIB is not a file" >&2; exit 8; }
    LINK_LIB="$(cd "$(dirname "$LINK_LIB")" && pwd)/$(basename "$LINK_LIB")"
    export AZ_LINK_PATH="$LINK_LIB"
fi

# The workspace to BUILD. Normally this script's own parent (running from a
# checkout), but azul-doc embeds this file and materializes it into a cache
# directory — from there `dirname $0/..` is the cache, not a crate. So the
# caller may name the workspace explicitly.
WORKSPACE_ROOT="${AZ_WORKSPACE_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
# Where the templates + helper scripts live (android/*.java, cargo_bin_path.py).
# Same directory as this script when in-tree; the cache dir when materialized.
ASSET_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# The app's own identity, read before anything is built: a wrong app.toml or a missing icon stops here.
APP_RES=""
if [[ -n "${AZ_APP_DIR:-}" ]]; then
    PACKAGE="$(python3 "$ASSET_ROOT/scripts/app_meta.py" get "$AZ_APP_DIR" id)" || exit 10
    AZ_ANDROID_PERMISSIONS="$(python3 "$ASSET_ROOT/scripts/app_meta.py" android-permissions "$AZ_APP_DIR")" || exit 10
    APP_RES="$WORKSPACE_ROOT/target/android-bundle/${APP_NAME}-${ABI}-identity"
    rm -rf "${APP_RES:?}"
    python3 "$ASSET_ROOT/scripts/app_meta.py" android-res "$AZ_APP_DIR" "$APP_RES" ${AZ_APP_SUFFIX:+"$AZ_APP_SUFFIX"} || exit 10
    python3 "$ASSET_ROOT/scripts/app_icons.py" files android "$AZ_APP_DIR" "$APP_RES" || exit 10
    LABEL="@string/app_name"
fi
BUILD_DIR="$WORKSPACE_ROOT/target/android-bundle/${APP_NAME}-${ABI}"
mkdir -p "$BUILD_DIR/lib/$ABI"

FEATURES="${AZ_ANDROID_FEATURES:-std,logging,link-static,a11y}"

# azul-dll takes its features explicitly; a demo/example crate pins its own azul
# features (link-static) in Cargo.toml, so build it with its defaults.
if [[ "$CRATE" == "azul-dll" ]]; then
    FEATURE_ARGS=(--no-default-features --features "$FEATURES")
else
    FEATURE_ARGS=()
fi
# Extra features layered on top, for BOTH cases. A demo pins its own azul
# features in Cargo.toml, so the only way to add one from the outside is
# cargo's `--features <dep>/<feature>` spelling — e.g.
# AZ_ANDROID_EXTRA_FEATURES=azul/debug-server to get the E2E op dispatcher
# into an APK that would otherwise ship without it.
if [[ -n "${AZ_ANDROID_EXTRA_FEATURES:-}" ]]; then
    FEATURE_ARGS+=(--features "$AZ_ANDROID_EXTRA_FEATURES")
fi
CARGO_LOG="${AZ_ANDROID_BUILD_JSON:-$WORKSPACE_ROOT/target/android-build-${CRATE}-${TARGET}.json}"
mkdir -p "$WORKSPACE_ROOT/target"

# --lib: Android loads the cdylib (.so) via NativeActivity; build ONLY the
# library target. A demo's `[[bin]]` is the desktop/iOS entry point and links as
# an executable (no undefined symbols allowed), which fails on the NDK media
# symbols — and we don't ship it in the APK anyway.
# Empty-safe: bash 3.2 (macOS) treats ${ARR[@]} on an empty array as an
# unbound variable under `set -u`. Linux runners have bash 5 and do not care,
# which is exactly why the identical bug in build-ios.sh went unnoticed while
# this script worked.
echo "==> cargo build --lib --target $TARGET --release -p $CRATE ${FEATURE_ARGS[*]:-}"
(cd "$WORKSPACE_ROOT" \
  && cargo build --lib --target "$TARGET" --release -p "$CRATE" ${FEATURE_ARGS[@]+"${FEATURE_ARGS[@]}"} \
       --message-format=json-render-diagnostics > "$CARGO_LOG")

# ASK CARGO for the .so instead of guessing it. A cdylib is named after the
# crate's `[lib] name`, not its package: AzMaps keeps `[lib] name = "azul_maps"`
# and therefore produces libazul_maps.so. The old guess, lib${CRATE//-/_}.so,
# was right only while the package happened to be spelled the same as the lib,
# and broke the moment the packages were renamed to AzXxx — the script hunted
# libAzMaps.so while cargo had written libazul_maps.so. Same failure as the
# desktop binaries, same fix.
SRC_SO="$(python3 "$ASSET_ROOT/scripts/cargo_bin_path.py" "$CARGO_LOG" "$CRATE" cdylib || true)"
[[ -f "$SRC_SO" ]] || { echo "missing $SRC_SO — '$CRATE' produced no cdylib (.so). A demo must declare crate-type=cdylib + android_main to ship as an APK; skipping." >&2; exit 4; }
cp "$SRC_SO" "$BUILD_DIR/lib/$ABI/lib${LIB_NAME}.so"
if [[ -n "$LINK_LIB" ]]; then
    # The app library names libazul.so as a needed library: Android's loader finds it in this same folder,
    # and NativeActivity finds ANativeActivity_onCreate and the JNI entry points in it through the app
    # library (dlsym searches the handle's dependencies).
    cp "$LINK_LIB" "$BUILD_DIR/lib/$ABI/libazul.so"
fi

# The runtime library of the on-device AI (AZ_ANDROID_LOCALAI_RUNTIME, built by scripts/ci/localai_runtime.sh): an app that opens it ships it
# in the same folder. The app does not link it: it opens the file by its name when the person asks a model (azul-localai's local.rs).
if [[ -n "${AZ_ANDROID_LOCALAI_RUNTIME:-}" ]]; then
    [[ -f "$AZ_ANDROID_LOCALAI_RUNTIME" ]] || { echo "AZ_ANDROID_LOCALAI_RUNTIME=$AZ_ANDROID_LOCALAI_RUNTIME is not a file" >&2; exit 9; }
    cp "$AZ_ANDROID_LOCALAI_RUNTIME" "$BUILD_DIR/lib/$ABI/libazul_localai_candle.so"
fi

# Java sources for the optional native-gesture bridge. If present, we
# compile them with javac, dex with d8, and ship classes.dex inside the
# APK (which forces android:hasCode="true" in the manifest below).
# AZ_ANDROID_NO_JAVA=1 skips the dex even when sources exist.
JAVA_SRC_DIR="$ASSET_ROOT/scripts/android"
JAVA_SOURCES=()
HAS_JAVA=0
if [[ "${AZ_ANDROID_NO_JAVA:-}" != "1" ]]; then
    while IFS= read -r f; do
        JAVA_SOURCES+=("$f")
        HAS_JAVA=1
    done < <(find "$JAVA_SRC_DIR" -maxdepth 2 -name '*.java' -print 2>/dev/null)
fi

DEX_FILE=""
if (( HAS_JAVA == 1 )); then
    : "${JAVA_HOME:=$(brew --prefix openjdk@17 2>/dev/null)/libexec/openjdk.jdk/Contents/Home}"
    export JAVA_HOME
    [[ -x "$JAVA_HOME/bin/javac" ]] \
        || { echo "javac not found at $JAVA_HOME/bin — AZ_ANDROID_NO_JAVA=1 to skip" >&2; exit 5; }
    echo "==> javac ${#JAVA_SOURCES[@]} Java source(s)"
    rm -rf "${BUILD_DIR:?}/classes" "${BUILD_DIR:?}/dex"
    mkdir -p "$BUILD_DIR/classes" "$BUILD_DIR/dex"
    "$JAVA_HOME/bin/javac" -source 11 -target 11 \
        -classpath "$PLATFORM/android.jar" \
        -d "$BUILD_DIR/classes" \
        ${JAVA_SOURCES[@]+"${JAVA_SOURCES[@]}"}
    echo "==> d8 classes -> classes.dex"
    "$BT/d8" \
        --output "$BUILD_DIR/dex" \
        $(find "$BUILD_DIR/classes" -name '*.class')
    DEX_FILE="$BUILD_DIR/dex/classes.dex"
    [[ -f "$DEX_FILE" ]] || { echo "d8 did not produce classes.dex" >&2; exit 6; }
fi

# Manifest: substitute placeholders into the template, and flip
# android:hasCode="true" when we're shipping a .dex.
MANIFEST_TEMPLATE="$ASSET_ROOT/scripts/android/AndroidManifest.xml"
MANIFEST_OUT="$BUILD_DIR/AndroidManifest.xml"
HAS_CODE_VALUE="false"
if (( HAS_JAVA == 1 )); then
    HAS_CODE_VALUE="true"
fi
# Dangerous permissions the app opted into, one <uses-permission> per entry.
# Comma-separated so a caller can pass several without quoting gymnastics.
EXTRA_PERMISSIONS_XML=""
if [[ -n "${AZ_ANDROID_PERMISSIONS:-}" ]]; then
    IFS=',' read -ra _perms <<< "$AZ_ANDROID_PERMISSIONS"
    for p in "${_perms[@]}"; do
        p="$(echo "$p" | tr -d '[:space:]')"
        [[ -z "$p" ]] && continue
        # Already declared by the template (notifications); a second
        # <uses-permission> for it is a duplicate declaration. (An app.toml's list replaces the template's.)
        [[ -z "$APP_RES" && "$p" == "android.permission.POST_NOTIFICATIONS" ]] && continue
        EXTRA_PERMISSIONS_XML+="    <uses-permission android:name=\"$p\" />"$'\n'
    done
    # A FINE location request is made together with the COARSE one (Android 12+: the user may grant the approximate
    # location only, and a request for the fine one alone is ignored on some releases): declared together, or the
    # coarse permission of the request is refused for want of a declaration.
    if [[ "$AZ_ANDROID_PERMISSIONS" == *android.permission.ACCESS_FINE_LOCATION* \
          && "$AZ_ANDROID_PERMISSIONS" != *android.permission.ACCESS_COARSE_LOCATION* ]]; then
        EXTRA_PERMISSIONS_XML+="    <uses-permission android:name=\"android.permission.ACCESS_COARSE_LOCATION\" />"$'\n'
    fi
    # The hardware a permission goes with is NOT required: a store filters an app out of every device without a
    # declared feature that is `required` (an app that can use a camera is not an app that needs one). One
    # <uses-feature required="false"> per capability, whatever the list names.
    _features=""
    [[ "$AZ_ANDROID_PERMISSIONS" == *android.permission.CAMERA* ]] \
        && _features+="android.hardware.camera android.hardware.camera.autofocus "
    [[ "$AZ_ANDROID_PERMISSIONS" == *android.permission.RECORD_AUDIO* ]] \
        && _features+="android.hardware.microphone "
    [[ "$AZ_ANDROID_PERMISSIONS" == *android.permission.ACCESS_*_LOCATION* ]] \
        && _features+="android.hardware.location android.hardware.location.gps "
    for f in $_features; do
        EXTRA_PERMISSIONS_XML+="    <uses-feature android:name=\"$f\" android:required=\"false\" />"$'\n'
    done
fi
# Written to a file because sed cannot substitute a multi-line replacement
# portably (GNU and BSD disagree), and `r` needs a file.
PERM_FILE="$BUILD_DIR/extra-permissions.xml"
printf '%s' "$EXTRA_PERMISSIONS_XML" > "$PERM_FILE"

# The redirect activity of sign-in sessions (AuthSession, scripts/android/AzulAuthSession.java):
# an intent filter for the app's own scheme, AZ_ANDROID_AUTH_SCHEME (com.example.app for the
# redirect URI com.example.app:/oauth2redirect). Only with the Java bridge in the APK.
AUTH_REDIRECT_XML=""
AUTH_SCHEME="$(echo "${AZ_ANDROID_AUTH_SCHEME:-}" | tr -d '[:space:]')"
if [[ -n "$AUTH_SCHEME" && "${HAS_JAVA:-0}" == "1" ]]; then
    if ! (LC_ALL=C; [[ "$AUTH_SCHEME" =~ ^[A-Za-z][A-Za-z0-9+.-]*$ ]]); then
        echo "AZ_ANDROID_AUTH_SCHEME=$AUTH_SCHEME is no URL scheme" >&2
        exit 7
    fi
    AUTH_REDIRECT_XML+="        <activity"$'\n'
    AUTH_REDIRECT_XML+="            android:name=\"com.azul.auth.AzulAuthSession\$RedirectActivity\""$'\n'
    AUTH_REDIRECT_XML+="            android:exported=\"true\""$'\n'
    AUTH_REDIRECT_XML+="            android:noHistory=\"true\""$'\n'
    AUTH_REDIRECT_XML+="            android:theme=\"@android:style/Theme.Translucent.NoTitleBar\">"$'\n'
    AUTH_REDIRECT_XML+="            <intent-filter>"$'\n'
    AUTH_REDIRECT_XML+="                <action android:name=\"android.intent.action.VIEW\" />"$'\n'
    AUTH_REDIRECT_XML+="                <category android:name=\"android.intent.category.DEFAULT\" />"$'\n'
    AUTH_REDIRECT_XML+="                <category android:name=\"android.intent.category.BROWSABLE\" />"$'\n'
    AUTH_REDIRECT_XML+="                <data android:scheme=\"$AUTH_SCHEME\" />"$'\n'
    AUTH_REDIRECT_XML+="            </intent-filter>"$'\n'
    AUTH_REDIRECT_XML+="        </activity>"$'\n'
fi
AUTH_FILE="$BUILD_DIR/auth-redirect.xml"
printf '%s' "$AUTH_REDIRECT_XML" > "$AUTH_FILE"

# The files and links the app opens (what it declared in its app.toml: AZ_DOCUMENTS names the JSON of it): the
# intent filters of its activity, for "Open with", "Share" and the links of its schemes. An app that declares none gets none.
OPEN_FILTERS_XML=""
if [[ -n "${AZ_DOCUMENTS:-}" ]]; then
    [[ -f "$AZ_DOCUMENTS" ]] || { echo "AZ_DOCUMENTS=$AZ_DOCUMENTS is not a file" >&2; exit 7; }
    OPEN_FILTERS_XML="$(python3 "$ASSET_ROOT/scripts/documents_manifest.py" android "$AZ_DOCUMENTS")" || exit 7
fi
OPEN_FILE="$BUILD_DIR/open-filters.xml"
printf '%s' "${OPEN_FILTERS_XML:+$OPEN_FILTERS_XML$'\n'}" > "$OPEN_FILE"

# A launcher icon: the app's own (AZ_APP_DIR), else scripts/demo_icon.py draws one from the app's name. Without
# the script, or with AZ_ANDROID_NO_ICON=1, the manifest names none and Android shows its default.
ICON_ATTR=""
rm -rf "${BUILD_DIR:?}/res" "${BUILD_DIR:?}/compiled-res.zip"
# The theme of the activity (scripts/android/res: the window's colour per night mode, so the starting window, the empty
# window and the first frame are one colour instead of the platform's default dark window between them), always.
mkdir -p "$BUILD_DIR/res"
cp -R "$ASSET_ROOT/scripts/android/res/." "$BUILD_DIR/res/"
if [[ -n "$APP_RES" ]]; then
    cp -R "$APP_RES/." "$BUILD_DIR/res/"
    ICON_ATTR='android:icon="@mipmap/ic_launcher"'
fi
if [[ -f "$ASSET_ROOT/scripts/demo_icon.py" && -z "$ICON_ATTR" && "${AZ_ANDROID_NO_ICON:-}" != "1" ]]; then
    python3 "$ASSET_ROOT/scripts/demo_icon.py" android "$APP_NAME" "$BUILD_DIR/res"
    ICON_ATTR='android:icon="@mipmap/ic_launcher"'
fi
"$BT/aapt2" compile --dir "$BUILD_DIR/res" -o "$BUILD_DIR/compiled-res.zip"

# An app.toml's permissions are the whole list: the lines of the template go (sed leaves what `r` reads in alone).
TEMPLATE_PERMISSIONS=()
[[ -n "$APP_RES" ]] && TEMPLATE_PERMISSIONS=(-e "/<uses-permission /d")
sed \
    ${TEMPLATE_PERMISSIONS[@]+"${TEMPLATE_PERMISSIONS[@]}"} \
    -e "s|@ICON_ATTR@|$ICON_ATTR|g" \
    -e "/@EXTRA_PERMISSIONS@/r $PERM_FILE" \
    -e "/@EXTRA_PERMISSIONS@/d" \
    -e "/@AUTH_REDIRECT_ACTIVITY@/r $AUTH_FILE" \
    -e "/@AUTH_REDIRECT_ACTIVITY@/d" \
    -e "/@OPEN_FILTERS@/r $OPEN_FILE" \
    -e "/@OPEN_FILTERS@/d" \
    -e "s|@PACKAGE@|$PACKAGE|g" \
    -e "s|@LABEL@|$LABEL|g" \
    -e "s|@LIB_NAME@|${LIB_NAME}|g" \
    -e "s|@VERSION_CODE@|$VERSION_CODE|g" \
    -e "s|@VERSION_NAME@|$VERSION_NAME|g" \
    -e "s|android:hasCode=\"false\"|android:hasCode=\"$HAS_CODE_VALUE\"|g" \
    -e "s#\(android:configChanges=\"[^\"]*\)\"#\1$CONFIG_CHANGES_EXTRA\"#" \
    "$MANIFEST_TEMPLATE" > "$MANIFEST_OUT"

cd "$BUILD_DIR"

echo "==> aapt2 link (compile manifest)"
"$BT/aapt2" link \
    --manifest AndroidManifest.xml \
    -I "$LINK_PLATFORM/android.jar" \
    -o base.apk \
    $( [[ -f compiled-res.zip ]] && echo compiled-res.zip )

echo "==> add lib/$ABI/*.so to APK"
# zip from BUILD_DIR so entries carry the FULL lib/<abi>/ prefix. `cd lib`
# stripped it, shipping the .so at <abi>/... where Android never looks —
# every published APK crashed on launch with "Unable to find native
# library" while installing fine (install does not read native lib paths).
# aapt (build-tools) adds the files: a host needs no zip program.
"$BT/aapt" add base.apk "lib/$ABI/"*.so >/dev/null

# Ship classes.dex inside the APK (at the root, where Android expects it).
if [[ -n "$DEX_FILE" ]]; then
    echo "==> add classes.dex to APK"
    ( cd dex && "$BT/aapt" add ../base.apk classes.dex >/dev/null )
fi

echo "==> zipalign"
"$BT/zipalign" -f 4 base.apk aligned.apk

# A device with 16 KiB pages (Android 15 and later) cannot load a library whose PT_LOAD segments are aligned to 4 KiB, NDK 27's
# default; the rustflags of the Android targets in the workspace's .cargo/config.toml link them with 16 KiB. Said here for whoever
# builds an APK by hand; the demos pipeline FAILS the app (scripts/demo_build.py verify_apk).
if [[ -f "$ASSET_ROOT/scripts/android_elf_check.py" ]]; then
    python3 "$ASSET_ROOT/scripts/android_elf_check.py" aligned.apk \
        || echo "warning: a library of this APK cannot be loaded on a device with 16 KiB pages (see above)" >&2
fi

# THE debug keystore: scripts/android/debug.keystore is in the repo (a public key, alias androiddebugkey,
# password android), so every build for trying is signed with the same key and a phone accepts it
# over an older install. Generated only when absent (a checkout that lost it).
KS="${KS:-$ASSET_ROOT/scripts/android/debug.keystore}"
if [[ ! -f "$KS" ]]; then
    echo "==> creating debug keystore at $KS"
    keytool -genkeypair \
        -keystore "$KS" -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 \
        -storepass android -keypass android \
        -dname "CN=Android Debug,O=Android,C=US"
fi

echo "==> apksigner sign"
# v2 alone. No v1 (JAR) signature: it stands inside the ZIP, minSdk 24 reads none, and scripts/android/release_sign.py replaces only the signing block.
"$BT/apksigner" sign --v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled false \
    --ks "$KS" --ks-key-alias androiddebugkey \
    --ks-pass pass:android \
    aligned.apk

echo "==> built: $BUILD_DIR/aligned.apk"

if [[ "${AZ_ANDROID_NO_DEPLOY:-}" == "1" ]]; then
    echo "AZ_ANDROID_NO_DEPLOY=1 — skipping adb install"
    exit 0
fi

if ! command -v adb >/dev/null 2>&1; then
    echo "adb not on PATH — APK is at aligned.apk, deploy manually."
    exit 0
fi

echo "==> adb install -r aligned.apk"
adb install -r aligned.apk || { echo "no connected device — APK at $BUILD_DIR/aligned.apk" >&2; exit 0; }
# The manifest declares com.azul.app.AzulActivity (a NativeActivity subclass
# that constructs the gesture + a11y bridges in onCreate), so launching
# android.app.NativeActivity fails with "Activity class does not exist" — this
# line had drifted from the manifest and the script's own deploy path could
# not start the app it had just installed.
adb shell am start -n "$PACKAGE/com.azul.app.AzulActivity"
