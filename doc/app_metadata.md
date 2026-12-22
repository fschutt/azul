# App metadata: one file per app

Every app keeps three files next to its crate, in the `dir` that `scripts/demo_apps.toml` names for it:

* `<dir>/app.toml`: the names, id, store texts, categories, permissions and store pictures of the app.
* `<dir>/icon.svg`: the app icon (1024 x 1024, the macOS 11 grid with an 824 body).
* `<dir>/icon.png`: the same at 256 x 256, compiled into the program (`libs/app-identity`): a program that was started without a package shows it in the Dock and in its windows. `scripts/app_icons.py window` draws it again when `icon.svg` changed.

`apps/app_common.toml` holds what all apps share. `scripts/demo_apps.toml` keeps what is about building (`cargo_package`, `platforms`, `e2e`, `mobile_lib`, `needs`, the smoke tests). Every build reads the two files through `scripts/app_meta.py`; an id, a permission, a file type or a link in `scripts/demo_apps.toml` is an error of `demo_apps.py check`.

There are 17 shipping apps. The hidden apps (Maps, News, Player, Terminal, ERP, Pdf, Reader, Photo, Paint, Music, VideoCut, Clock, Calculator, Monitor, Dashboard), the QA app AzSelfTest and the two apps that are cut from the release (`apps/code` and `apps/password-manager`, `cut = true` in `scripts/demo_apps.toml`) have `ships = false`: they have their id, names, permissions and icon. `libs/forge-ui/app.toml` belongs to the preview window of the forge views; it has `ships = false` and carries only `[app]`.

Each value has a comment. `from code:` names the path where the tree held the value before these files; `new:` marks a value these files introduced. The loader ignores comments.

## 1. The file of one app

| Table | Field | Type | Rule |
|---|---|---|---|
| `[app]` | `slug` | string | `[a-z0-9]+`, unique; the folder name of the screenshot run and the site page |
| | `package`, `dir` | string | the package and folder of `scripts/demo_apps.toml` |
| | `ships` | bool | false for `forge` and for an app that is in no store: hidden, cut from the release, or a QA build |
| | `platforms` | list | subset of linux, macos, windows, android, ios; at least one |
| | `bundle_id` | string | `io.azlin.<slug>`; the one string for `CFBundleIdentifier`, `applicationId`, the AppStream id, the Flatpak id, the desktop file name and `AppConfig::with_app_id` |
| | `homepage` | url | `api.json` `apps.<Package>.web` |
| `[version]` | `marketing`, `build` | string | name the source: `release` is the release version of `api.json` (major.minor.patch), `ci-run` the run number of the build job |
| `[name]` | `en`, `de` | string | `Azlin <Name>`, at most 30: the store title, window title, About line and the label under the icon. `AzX` is the binary name only |
| `[subtitle]` | `en`, `de` | string | at most 30; the App Store subtitle |
| `[short_description]` | `en`, `de` | string | at most 80; the Play short description, the AppStream summary, the desktop `Comment` |
| `[description]` | `en`, `de` | string | at most 4000; two or three paragraphs of flow text, sentences of at most 40 words |
| `[keywords]` | `en`, `de` | string | comma separated, at most 100 characters; also the desktop and AppStream keywords |
| `[category]` | `apple_macos`, `app_store`, `play`, `microsoft`, `freedesktop` | | the category of each store; `app_store` is primary and secondary, `freedesktop` main category first |
| `[[permission]]` | `kind` | string | a kind of section 2 |
| | `used`, `used_in` | bool, string | whether the app's own `src/` uses it, and the `file:line` of the first use |
| | `purpose` | `{ en, de }` | one sentence of at most 200 characters on what the app does with it |
| `[[document]]` | `name`, `role`, `extensions`, `mime`, `uti` | | the file types the app opens |
| `[links]` | `schemes`, `hosts` | lists | the links the app opens |
| `[store.pictures]` | one list per slot of section 5 | scene refs | `mobile:<key>`, `desktop:<key>`, `hero-mobile:<key>`, `hero-desktop:<key>`, `<slug>:mobile:<key>` (a scene of another app), all from `scripts/site_screens.toml` |
| `[store.feature]` | `desktop`, `phone` | scene ref | the two pictures of the Play feature graphic (1024 x 500) |

Texts are plain sentences in US spelling, German in formal Sie, with no bullets and no emoji.

## 2. Permission kinds

A kind in a file means the app uses it. Every Android app also keeps `INTERNET`, `ACCESS_NETWORK_STATE` and `VIBRATE`.

| Kind | iOS plist | macOS plist and entitlement | Android manifest | Windows Appx capability | Linux (Flatpak) |
|---|---|---|---|---|---|
| `camera` | `NSCameraUsageDescription` | same key; `com.apple.security.device.camera` | `CAMERA` | `webcam` | `--device=all` |
| `microphone` | `NSMicrophoneUsageDescription` | same key; `com.apple.security.device.audio-input` | `RECORD_AUDIO` | `microphone` | `--socket=pulseaudio` |
| `speech_recognition` | `NSSpeechRecognitionUsageDescription` and the microphone key | same keys | `RECORD_AUDIO` | `microphone` | `--socket=pulseaudio` |
| `location` | `NSLocationWhenInUseUsageDescription` | `NSLocationUsageDescription`, `NSLocationWhenInUseUsageDescription`; `com.apple.security.personal-information.location` | `ACCESS_FINE_LOCATION`, `ACCESS_COARSE_LOCATION` | `location` | GeoClue2 talk name |
| `biometric` | `NSFaceIDUsageDescription` | Touch ID uses no key | `USE_BIOMETRIC` | Windows Hello uses no capability | |
| `local_network` | `NSLocalNetworkUsageDescription`, `NSBonjourServices = [_irohv1._udp]` | same keys | `ACCESS_WIFI_STATE`, `CHANGE_WIFI_MULTICAST_STATE` | `privateNetworkClientServer` | `--share=network` |
| `motion` | `NSMotionUsageDescription` | | `ACTIVITY_RECOGNITION` | | |
| `notifications` | the system asks at the first post | | `POST_NOTIFICATIONS`, `RECEIVE_BOOT_COMPLETED` | | |
| `exact_alarm` (calendars and alarm clocks only) | | | `USE_EXACT_ALARM` | | |
| `background` (the app looks for news while it is not on the screen; switched on in the app) | | | `WAKE_LOCK`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_SPECIAL_USE` | | |
| `screen_capture` | the system picker | the system asks at the first use | the system dialog | | `--socket=wayland` and the portal |

iOS and macOS show `purpose` in the system dialog. On Android and Windows it is the in-app explanation shown before the request, and on every platform it feeds the store privacy sheet.

## 3. `apps/app_common.toml`

| Table | Content |
|---|---|
| `[developer]` | `name` (the seller in every store: Felix Schütt), `website`, `copyright`, `privacy_url`, `support_url` |
| `[ids]` | `scheme = "io.azlin.<slug>"`, `windows_identity = "Azlin.<Slug>"`, `publisher` |
| `[locales]` | `shipped = ["en", "de"]`, `default = "en"` |
| `[android]` | `min_sdk`, `target_sdk`, `baseline_permissions`, `conditional_permissions` |
| `[apple]` | `min_ios`, `min_macos`, `ipad = true` (`UIDeviceFamily [1, 2]`), `encryption_declaration` |
| `[limits]` | the numbers of section 4 |

`privacy_url` and `support_url` are pages of the site (`/legal/privacy`, `/legal/support`); the mailbox on the support page comes from the secret `AZLIN_IMPRINT_TOML` (`doc/imprint.toml` holds placeholders). `publisher` and `encryption_declaration` are filled in at the first store upload. The apps ship their own end-to-end and post-quantum encryption, so the export question of App Store Connect and Google Play (`ITSAppUsesNonExemptEncryption`) is answered with yes.

## 4. Limits

| Field | Limit | Store |
|---|---|---|
| Name | 30 | App Store, Google Play |
| Subtitle | 30 | App Store |
| Keywords | 100 characters | App Store |
| Short description | 80 | Google Play |
| Description | 4000 | App Store, Google Play |
| Windows tile short name | 13: the name when it fits, else the name without "Azlin ", else no name on the tile | Windows |
| Purpose string | 200 | iOS, macOS |
| Sentence | 40 words | `doc/src/docgen/app_copy.rs` |

## 5. Store picture slots

A slot is listed when the app has the platform. Phone slots take the phone scenes of the app, tablet and desktop slots the desktop scenes.

| Slot | Platform | Size | Max | Min |
|---|---|---|---|---|
| `ios_iphone_69` | ios | 1320x2868 (or 1290x2796, 1260x2736) | 10 | 1 |
| `ios_iphone_65` | ios | 1284x2778 (or 1242x2688) | 10 | 1 |
| `ios_ipad_13` | ios | 2064x2752 (or 2048x2732) | 10 | 1 |
| `mac_app_store` | macos | 2560x1600 (or 2880x1800, 1440x900, 1280x800) | 10 | 1 |
| `play_phone` | android | 1080x2160, long side at most twice the short side | 8 | 2 |
| `play_tablet_7` | android | 1200x1920 | 8 | 1 |
| `play_tablet_10` | android | 1600x2560 or 2560x1600 | 8 | 1 |
| `microsoft_store` | windows | 2560x1600 (at least 1366x768) | 10 | 1 |
| `appstream` | linux | 1600x1000 (at least 620 px wide) | 6 | 1 |

## 6. Scripts

* `python3 -I scripts/app_meta_check.py` checks every `app.toml`: the id is `io.azlin.<slug>`, each slug is unique, the names and the purpose of every permission are there in each shipped language, `icon.svg` is there, and the store texts of an app that ships keep the limits of `[limits]`. It refuses `com.azul.*` and `org.azul.*`. It prints one `PROBLEM` line per finding and exits 1 when there is one. The preflight job runs it.
* `python3 -I scripts/app_meta.py` prints one value of an app or writes `strings.xml`, `InfoPlist.strings`, `PrivacyInfo.xcprivacy`, the desktop file and the metainfo.
* `python3 -I scripts/app_icons.py svg` draws every icon and writes `<dir>/icon.svg`. The drawing code in the script is the source of the icons.
* `python3 -I scripts/app_icons.py png <out dir> [sizes]` renders each `<dir>/icon.svg` to `<out>/<slug>-<size>.png` and writes a preview page `<out>/index.html`.
* `python3 -I scripts/app_icons.py build <out dir>` draws every picture the packages need. `AZ_APP_ICONS` names that folder for a computer without a renderer; without it each build draws its own. `files <system> <app> <out dir>` packs them: `.icns`, `.ico`, the Android mipmaps, the iOS pictures, the hicolor folders. It uses resvg, rsvg-convert, Chrome, Brave, Edge or Inkscape, whichever runs first. An icon that is missing or comes out empty ends the build. These pictures are build output and stay out of the tree.
* `python3 -I scripts/app_bundle.py macos <app> <program> <out dir>` makes the signed `.app` of a program on a Mac; `linux` and `windows` write what those systems read.

## 7. What a build puts into an app

| System | Id | Names, texts | Icon |
|---|---|---|---|
| Android | `applicationId` | `values/strings.xml`, `values-de/strings.xml`: `app_name`, `permission_<kind>` | mipmaps, with an adaptive icon |
| iOS | `CFBundleIdentifier` | `Info.plist`, `en.lproj` and `de.lproj/InfoPlist.strings` | `AppIcon*.png` without alpha |
| macOS | `CFBundleIdentifier` | the same | `AppIcon.icns` |
| Windows | the AppUserModelID (`AppConfig::with_app_id`), `InternalName` | the version resource in both languages | icon resource 1 |
| Linux | `<id>.desktop`, `StartupWMClass`, `<id>.metainfo.xml` | `Name`, `Comment`, `Keywords` in both languages | `share/icons/hicolor/*/apps/<id>.png` and `.svg` |
