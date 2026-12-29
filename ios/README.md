# Boar Note for iOS

Native SwiftUI app with a UIKit text editor. Requires Xcode 16 or newer and iOS 18 or newer. The iOS build uses Rust for the shared Mermaid and LaTeX renderer and the Argon2 key derivation used by desktop notes.

Install the target for each iOS environment you build:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
# Intel simulators or universal simulator builds
rustup target add x86_64-apple-ios
```

## Run

From the repository root:

```sh
task ios:sim:run    # build, install and launch on iPhone 17 Pro
task ios:xcode      # open the project in Xcode
task ios:test       # model, backup and synchronization merge checks
task ios:sim:test   # simulator UI tests, with a separate disposable library
```

Choose a different simulator with `task ios:sim:run SIMULATOR='iPad Pro 11-inch (M5)'`. The same variable applies to simulator screenshots and UI tests.
For a real iPhone or iPad, run `task ios:xcode` and select your Apple development team in Signing & Capabilities once. Keep the OAuth bundle identifier `app.boarnote.ios` unchanged. Pair and trust the device in Xcode and enable Developer Mode on it.

The physical-device commands follow the same naming and `DEVICE` argument as Kivo:

```sh
xcrun devicectl list devices
task ios:device:install DEVICE="Name of your iPhone"
task ios:device:install DEVICE="Name of your iPad"
task ios:device:run DEVICE="Name of your iPhone"
```

`ios:device:install` builds, signs, verifies the signature and installs the app. `ios:device:run` also launches it. Use the exact paired device name from the list. `ios:device:signed-build` only builds and signs; `ios:device:build` checks an unsigned device build. Signed artifacts go into `ios/build/SignedDerivedData`.

The signed build first initializes the device's developer disk image services, avoiding a destination timeout when Xcode has not prepared the connected device yet. To select a signing team from the command line, set `BOARNOTE_IOS_TEAM=YOUR_TEAM_ID` in the ignored `.env.local` file or pass `IOS_TEAM=YOUR_TEAM_ID` to Task. Otherwise the project’s Xcode signing settings are used. A certificate in Keychain alone is insufficient for the first installation: sign in under Xcode → Settings → Accounts so automatic signing can create a development provisioning profile for `app.boarnote.ios`.

## Features

- Welcome to Boar Note for iOS on first launch. Settings → Workspaces → Restore Welcome Note restores the iOS guide.
- Note creation, editing, search, pinning, duplication, archive, read-only notes, trash, restore and permanent deletion.
- The active workspace shows Today, This Week, Locked, and Pinned above its tags by default. Choose which filters to show in **Settings → Sidebar**.
- iPhone sidebar drawer and note navigation; side-by-side library, list and note on larger iPads.
- Live Markdown editor with wiki and web links, clickable footnotes and tasks, callouts, editable tables, and offline LaTeX and Mermaid.
- Tap in the note to place the caret and type while the rest of the document stays formatted. Settings → Editor controls which commands appear above the keyboard. Find in note uses the native find navigator.
- Photo insertion, image previews, note sharing, document text size, named light and dark presets, and custom themes with eight colors.
- Import Markdown, text and Boar Note ZIP backups from iOS or desktop. The ZIP includes all library notes and their metadata, deletion records, tag icons and the local `assets/` directory.

## Storage and recovery

The app saves `Documents/BoarNote/library.json` atomically; images are in its `assets/` directory. These files are visible through Finder file sharing and the Files app. Edits save after a short debounce and when leaving the editor or backgrounding the app. An unreadable existing library is never replaced with sample notes.

Imports merge by note ID and modification time. A newer deletion prevents stale notes from being resurrected. Equal-time conflicting text is kept as a separate copy. Unsupported formats and duplicate IDs are rejected.

Encrypted notes use the same password format on iOS and desktop. The app persists and synchronizes ciphertext, title, tags and metadata. The decrypted text stays in memory while the note is open and locks on backgrounding. Attachments are stored separately.

## Workspaces

Select a workspace in the sidebar to switch between local libraries. Use **Settings →
Workspaces** to create a library or choose **Open from Cloud…** and select an existing one by name.
The gear opens Settings, where Workspace Sync configures the current workspace.
Pull down from the top of its notes list to sync, including in an empty workspace.

## Synchronization

Choose iCloud, Dropbox, or an S3-compatible bucket in Settings → Workspace Sync.
For iCloud, use the same Apple Account as on your other devices. Use **Share
workspace…** to invite collaborators with editing access. To join, open the
invitation or paste it under **Open from Cloud…** with iCloud selected.
For Dropbox and S3, use the same account, shared folder, or bucket and prefix as on desktop.
To use a shared folder, choose **Full Dropbox** and enter its path. Dropbox uses
PKCE and the system authentication session. Register the iOS callback
`db-59qh3xe6m24i4i0://2/token` on the Boar Note Dropbox app.
The separate Boar Note Full Dropbox registration is built in. When using
your own registration, override `BOARNOTE_DROPBOX_FULL_APP_KEY` in Xcode and
register `db-<app-key>://2/token`.
Credentials live in the device Keychain. S3 requires an existing bucket
and verifies conditional writes before connecting.

Open the selected workspace's settings to export its ZIP. **Settings → Workspaces**
imports workspace ZIPs as local copies without cloud credentials and rejects
an existing workspace with the same name or original ID.

## Visual checks

```sh
task ios:sim:run -- --demo --dark
task ios:sim:run -- --demo --dark --sidebar
task ios:sim:run -- --demo --dark --note
task ios:sim:run -- --demo --dark --note --focus-editor
task ios:sim:screenshot SHOT=ios/build/screenshot.png
```

`--demo` uses a temporary sample library and never synchronizes. UI tests use `Documents/BoarNote-UITests` and also disable synchronization; ordinary app data is untouched. `--ui-test-reset` only resets that test directory.

`task ios:icon` regenerates the opaque iOS app icon from `assets/boar-1024.png` without copying desktop rounded-corner transparency into the app icon.

## TestFlight

Use Xcode 26 or newer with a signed-in Apple Developer Program account that
can distribute `app.boarnote.ios`. Use the existing App Store Connect app
record for that bundle ID, or create one before the first upload. The
[privacy page](https://boar.0x7f.it/privacy.html) is available for that record.

From the repository root, use a build number higher than any previous upload
for the same marketing version.

```sh
rustup target add aarch64-apple-ios
task ios:testflight BUILD_NUMBER=1
task ios:testflight BUILD_NUMBER=1 -- --upload
```

Set `BOARNOTE_IOS_TEAM` in the ignored `.env.local` file or select the team in
Xcode. The first Task command exports a signed IPA for local validation.
Use `--upload` to send the build to App Store Connect. The archive and dSYM are
kept under `ios/build/testflight/build-1/`. The GitHub release workflow creates
unsigned iOS artifacts separately.

In App Store Connect, complete the beta information, export compliance and
tester group for the build. Boar Note includes note encryption, so review
[Apple's export compliance questions](https://developer.apple.com/help/app-store-connect/test-a-beta-version/provide-export-compliance-information-for-beta-builds/)
for this app before assigning testers. [Apple's TestFlight guide](https://developer.apple.com/help/app-store-connect/test-a-beta-version/testflight-overview/)
describes internal and external testing.
