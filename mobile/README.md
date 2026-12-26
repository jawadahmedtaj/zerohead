# zerohead for phones (`mobile/`)

The Android and iPhone apps. One Kotlin Multiplatform code base with one set of Compose screens. They reach the computer the way the hosted web app does: through zerohead Connect, end-to-end encrypted ([`connect/PROTOCOL.md`](../connect/PROTOCOL.md)). Why it is built like this, and what is still to do: [`plan/53-mobile-apps.md`](../plan/53-mobile-apps.md).

| Folder | Contents |
|---|---|
| `shared/` | Everything the two apps share, which is nearly all of it |
| `androidApp/` | The Android app: one activity, the manifest, the icon |
| `iosApp/` | The Xcode project: one Swift file, the icon, the settings |

Inside `shared/src/commonMain`: `crypto/` and `connect/` (the encrypted channel and the service), `rpc/` (requests, events, reconnecting), `model/` (what is read), `data/` (the computer's methods, what an event changes, who is signed in), `ui/` (the screens). `androidMain` and `iosMain` hold only the key and secret storage.

## Try it on Android

You need Java 17 or newer and the Android SDK (Android Studio brings both). The build fetches the rest.

1. On the phone, turn on **Developer options → USB debugging**, and connect it.
2. Run `./gradlew :androidApp:installDebug` here. Or open this folder in Android Studio and press Run.
3. On your computer, open zerohead, then **Settings → Devices & remote → Pair a device**, and type the code into the app.

It needs Android 12 or newer, and zerohead 0.32 or newer on the computer. The debug app is called "zerohead debug" and can stand beside the released one.

## Try it on an iPhone

You need a Mac with Xcode 16.2 or newer and Java 17 or newer.

1. Write `DEVELOPMENT_TEAM = <your team ID>` into `iosApp/Configuration/Local.xcconfig`. Git ignores that file. The simulator does not need it.
2. Open `iosApp/iosApp.xcodeproj`, pick your iPhone and press Run. The first build takes several minutes.
3. Pair it as above.

It needs iOS 17 or newer.

## Checks

| Do | Command |
|---|---|
| Tests: encryption vectors, requests, every screen | `./gradlew :shared:jvmTest` (pictures of the screens: set `ZEROHEAD_SCREENSHOTS=<folder>`) |
| The same code against a real service and computer | `pnpm --dir connect interop:mobile`, from the repository's root |
| A real service and computer to try an app on | `pnpm --dir connect interop:mobile --hold`, then build with `-Pzerohead.connectUrl=<the address it prints>` and run `adb reverse tcp:<port> tcp:<port>` |
| Does the iPhone code compile (works on Linux) | `./gradlew :shared:compileKotlinIosArm64` |

`ContractTest` fails when a field, method, event or colour used here is not in the generated types or `design/tokens.css` any more.

## Release builds

- **Version:** `zerohead.version` and `zerohead.build` in `gradle.properties`, and the same two in `iosApp/Configuration/Config.xcconfig`. The build number goes up with every upload.
- **Android:** `./gradlew :androidApp:bundleRelease` signs with your upload key when `ZEROHEAD_ANDROID_KEYSTORE`, `ZEROHEAD_ANDROID_KEYSTORE_PASSWORD`, `ZEROHEAD_ANDROID_KEY_ALIAS` and `ZEROHEAD_ANDROID_KEY_PASSWORD` are set. Keep the key outside the repository.
- **iPhone:** Product → Archive in Xcode.

The fonts are Figtree, Newsreader and IBM Plex Mono under the SIL Open Font License (`design/fonts/LICENSES/`). The icons are Lucide (ISC).
