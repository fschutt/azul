#!/usr/bin/env bash
# sideload.sh: put our unsigned iPhone builds on your own iPhone, with a free Apple account.
#
#   bash scripts/ios/sideload.sh check                      what is missing on this Mac, one line each
#   bash scripts/ios/sideload.sh AzMail [AzNotes ...]       the builds of the last release (<Name>-ios-device.app.zip), compared with builds.txt, signed and installed
#   bash scripts/ios/sideload.sh path/to/X-ios-device.app.zip
#
# Needs: Xcode 26 (26.3 is the last one for macOS 15; NOT Xcode 27: an app built with the iOS 27 SDK must use scenes, ours does not yet),
# an Apple account in Xcode > Settings > Accounts with an "Apple Development" certificate (Manage Certificates > +), the iPhone on the
# cable, trusted, with Settings > Privacy & Security > Developer Mode on. Nothing is compiled except an empty app of three lines: Xcode
# makes the certificate's provisioning profile for it, and the real app is signed with that profile.
#
# Apple's rules for a free account: an app runs for 7 days (then run this again), 3 apps on a phone at a time, 10 app ids in 7 days, no
# push messages. The apps get the ids io.azlin.side.<name>, so that the ids of the release stay free for the paid account.
#
# AZ_IOS_DEVICE=<id>   which phone, when more than one is connected.
set -euo pipefail

RELEASE="${AZ_IOS_RELEASE:-0.2.0}"
BUILDS="$(cd "$(dirname "$0")" && pwd)/builds.txt"
ID_PREFIX=io.azlin.side
problems=0
note() { echo "$1: $2"; }
missing() { problems=1; echo "MISSING $1: $2"; }

xcode_version() { xcodebuild -version 2>/dev/null | sed -n 's/^Xcode //p' || true; }
# the certificate as "SHA1 name": the name is not always unique, the hash is. The team stands in its OU field
identity() { security find-identity -v -p codesigning 2>/dev/null | sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) "\(Apple Development: [^"]*\)".*/\1 \2/p' | head -1 || true; }
team() { security find-certificate -c "$1" -p 2>/dev/null | openssl x509 -noout -subject -nameopt sep_multiline 2>/dev/null | sed -n 's/^ *OU *= *//p' | head -1 || true; }
device() {
  [ -n "${AZ_IOS_DEVICE:-}" ] && { echo "$AZ_IOS_DEVICE"; return; }
  local json; json="$(mktemp)"
  xcrun devicectl list devices --json-output "$json" >/dev/null 2>&1 || true
  python3 - "$json" <<'PY'
import json, sys
try:
    devices = json.load(open(sys.argv[1]))["result"]["devices"]
except (OSError, ValueError, KeyError):
    devices = []
for d in devices:
    if d.get("hardwareProperties", {}).get("platform") == "iOS" and d.get("connectionProperties", {}).get("transportType") == "wired":
        print(d["hardwareProperties"].get("udid") or d["identifier"])
        break
PY
  rm -f "${json:?}"
}

check() {
  local v; v="$(xcode_version)"
  case "$v" in
    26.*|16.4*) note xcode "$v" ;;
    "") missing xcode "install Xcode 26.3 (macOS 15.6 or later) from https://developer.apple.com/download/all/, then: sudo xcode-select -s /Applications/Xcode.app" ;;
    *) missing xcode "$v is here, 26.3 is the one to use" ;;
  esac
  [ -n "$v" ] || { note disk "$(df -h / | awk 'NR==2 {print $4}') free; Xcode wants about 12 GB to install (2.3 GB download, unpacked, moved) and about 5 GB afterwards"; return; }
  local found; found="$(identity)"
  CERT="${found%% *}"
  [ -z "$found" ] || TEAM="$(team "${found#* }")"
  if [ -n "$TEAM" ]; then note certificate "${found#* }, team $TEAM"
  else missing certificate "Xcode > Settings > Accounts: add your Apple account, Manage Certificates > + > Apple Development"; fi
  DEVICE="$(device)"
  if [ -n "$DEVICE" ]; then note iphone "$DEVICE"
  else missing iphone "connect it by cable, unlock it, tap Trust, switch Developer Mode on (Settings > Privacy & Security)"; fi
}

# profile BUNDLE_ID FILE: an empty app with this id, signed by Xcode for the connected phone; its provisioning profile goes to FILE
profile() {
  local id="$1" out="$2" p="$WORK/stub"
  rm -rf "${p:?}"; mkdir -p "${p:?}/Stub.xcodeproj"
  printf 'int main(void) {\n    return 0;\n}\n' > "$p/main.c"
  stub_project > "$p/Stub.xcodeproj/project.pbxproj"
  xcodebuild -project "$p/Stub.xcodeproj" -scheme Stub -configuration Debug -destination "id=$DEVICE" -derivedDataPath "$p/build" \
    -allowProvisioningUpdates -allowProvisioningDeviceRegistration PRODUCT_BUNDLE_IDENTIFIER="$id" DEVELOPMENT_TEAM="$TEAM" \
    build > "$p/log.txt" 2>&1 || {
      { grep -E "error:|is not installed" "$p/log.txt" || tail -5 "$p/log.txt"; } | sort -u | head -5 >&2 || true
      if grep -q "is not installed" "$p/log.txt"; then echo "sideload: once: xcodebuild -downloadPlatform iOS   (about 8 GB)" >&2; fi
      return 1; }
  cp "$p/build/Build/Products/Debug-iphoneos/Stub.app/embedded.mobileprovision" "$out"
}

stub_project() { cat <<'PBX'
// !$*UTF8*$!
{
	archiveVersion = 1;
	classes = {};
	objectVersion = 56;
	objects = {
		A00000000000000000000001 = {isa = PBXProject; buildConfigurationList = A00000000000000000000002; compatibilityVersion = "Xcode 14.0"; mainGroup = A00000000000000000000003; productRefGroup = A00000000000000000000003; targets = (A00000000000000000000004); };
		A00000000000000000000002 = {isa = XCConfigurationList; buildConfigurations = (A00000000000000000000005); defaultConfigurationName = Debug; };
		A00000000000000000000003 = {isa = PBXGroup; children = (A00000000000000000000006, A00000000000000000000007); sourceTree = "<group>"; };
		A00000000000000000000004 = {isa = PBXNativeTarget; name = Stub; productName = Stub; productType = "com.apple.product-type.application"; productReference = A00000000000000000000007; buildConfigurationList = A00000000000000000000008; buildPhases = (A00000000000000000000009); buildRules = (); dependencies = (); };
		A00000000000000000000005 = {isa = XCBuildConfiguration; name = Debug; buildSettings = {SDKROOT = iphoneos; }; };
		A00000000000000000000006 = {isa = PBXFileReference; lastKnownFileType = sourcecode.c.c; path = main.c; sourceTree = "<group>"; };
		A00000000000000000000007 = {isa = PBXFileReference; explicitFileType = wrapper.application; path = Stub.app; sourceTree = BUILT_PRODUCTS_DIR; };
		A00000000000000000000008 = {isa = XCConfigurationList; buildConfigurations = (A0000000000000000000000A); defaultConfigurationName = Debug; };
		A00000000000000000000009 = {isa = PBXSourcesBuildPhase; files = (A0000000000000000000000B); };
		A0000000000000000000000A = {isa = XCBuildConfiguration; name = Debug; buildSettings = {PRODUCT_NAME = Stub; CODE_SIGN_STYLE = Automatic; GENERATE_INFOPLIST_FILE = YES; IPHONEOS_DEPLOYMENT_TARGET = 16.0; TARGETED_DEVICE_FAMILY = "1,2"; ENABLE_DEBUG_DYLIB = NO; }; };
		A0000000000000000000000B = {isa = PBXBuildFile; fileRef = A00000000000000000000006; };
	};
	rootObject = A00000000000000000000001;
}
PBX
}

# entitlements PROFILE ID OUT: what the profile allows, for this app alone. A profile may say TEAM.* where the app has to say TEAM.<its id>
entitlements() {
  python3 - "$@" <<'PY'
import plistlib, sys
profile, ident, out = sys.argv[1:]
with open(profile, "rb") as f:
    allowed = plistlib.load(f)["Entitlements"]
own = lambda text: text[:-1] + ident if isinstance(text, str) and text.endswith(".*") else text
allowed = {key: [own(v) for v in value] if isinstance(value, list) else own(value) for key, value in allowed.items()}
with open(out, "wb") as f:
    plistlib.dump(allowed, f)
PY
}

# install_app NAME-or-ZIP: fetch, unpack, own id, profile, sign, install, start. Runs under `set -e`: the first step that fails ends it.
install_app() {
  local zip="$1" dir="$WORK/app" app name id part want got
  if [ ! -f "$zip" ]; then
    want="$(awk -v r="$RELEASE" -v a="$1" '$1 == r && $2 == a { print $3 }' "$BUILDS")"
    [ "${#want}" = 64 ] || { echo "sideload: $BUILDS has no checksum for $1 of the release $RELEASE, so nobody could see whether the download was changed" >&2; return 1; }
    zip="$WORK/$1.zip"
    curl -fsSL --proto '=https' --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$zip" "https://github.com/fschutt/azul/releases/download/$RELEASE/$1-ios-device.app.zip"
    got="$(shasum -a 256 "$zip" | cut -d' ' -f1)"
    [ "$got" = "$want" ] || { echo "sideload: the download of $1 is not the file of the release: its checksum is $got, and $BUILDS names $want" >&2; return 1; }
  fi
  rm -rf "${dir:?}"; mkdir -p "${dir:?}"
  ditto -x -k "$zip" "$dir"
  app="$(find "$dir" -maxdepth 1 -name '*.app' -type d | head -1)"
  [ -n "$app" ] || { echo "sideload: $zip holds no .app" >&2; return 1; }
  name="$(basename "$app" .app)"
  id="$ID_PREFIX.$(echo "${name#Az}" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9')"
  profile "$id" "$app/embedded.mobileprovision"
  security cms -D -i "$app/embedded.mobileprovision" > "$WORK/profile.plist"
  entitlements "$WORK/profile.plist" "$id" "$WORK/entitlements.plist"
  plutil -replace CFBundleIdentifier -string "$id" "$app/Info.plist"
  for part in "$app"/Frameworks/*.dylib "$app"/Frameworks/*.framework; do
    [ -e "$part" ] || continue
    codesign --force --timestamp=none --sign "$CERT" "$part"
  done
  codesign --force --timestamp=none --sign "$CERT" --entitlements "$WORK/entitlements.plist" "$app"
  codesign --verify --strict "$app"
  xcrun devicectl device install app --device "$DEVICE" "$app"
  xcrun devicectl device process launch --device "$DEVICE" "$id" >/dev/null || \
    echo "$name: installed, but it did not start. First time: Settings > General > VPN & Device Management > your account > Trust"
  echo "$name: on the phone as $id until $(plutil -extract ExpirationDate raw "$WORK/profile.plist")"
}

[ "$#" -gt 0 ] || { sed -n '2,/^[^#]/s/^# \{0,1\}//p' "$0"; exit 2; }
CERT="" TEAM="" DEVICE=""
check
if [ "$1" = check ]; then exit "$problems"; fi
[ "$problems" = 0 ] || exit 1
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK:?}"' EXIT
failed=0
for what in "$@"; do
  [ -f "$what" ] || (LC_ALL=C; [[ "$what" =~ ^Az[A-Za-z]+$ ]]) || { echo "sideload: $what is neither a file nor an app name" >&2; exit 2; }
done
for what in "$@"; do
  # a subshell with its own `set -e`, not `install_app || ...`: on the left of || bash ignores every failure inside the function
  set +e
  ( set -e; install_app "$what" )
  done_with=$?
  set -e
  [ "$done_with" = 0 ] || { echo "$what: not installed" >&2; failed=1; }
done
exit "$failed"
