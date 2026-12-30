# Boar Note

A local-first Markdown notebook for macOS, Windows, Linux, iPhone and iPad. Write in a live Markdown editor, organize notes with tags and workspaces, and optionally sync through iCloud on Apple devices, Dropbox, or an S3-compatible bucket.

Sketch with the built-in [Excalidraw editor](#excalidraw) on desktop and view your drawings on iPhone and iPad.

[Website](https://boar.0x7f.it/) · [Desktop releases](https://github.com/emanuelelongo/boar/releases) · [iOS and TestFlight](ios/README.md#testflight)

![Boar Note on macOS showing the library, note list and Markdown editor](docs/screenshots/desktop.png)

<details>
<summary>Dark theme and iPhone</summary>

![Boar Note desktop in the dark theme](docs/screenshots/desktop-dark.png)

<img src="docs/screenshots/ios.png" width="270" alt="Boar Note showing a demo note on iPhone">

</details>

## Downloads

GitHub Releases provides packages for Apple Silicon and Intel Macs, Windows
x64 and Linux x64. Published macOS bundles are signed with Developer ID and
notarized by Apple. The iOS release artifacts are for simulators and development;
TestFlight uses Apple's signed distribution flow.

Boar Note stores its library at `~/Library/Application Support/app.Boar.Boar` on macOS.

## Run

Run `task desktop:run` to launch Boar Note in debug mode or `task desktop:release:run` in release mode.
Building the desktop app requires Rust, Node.js 22.12 or later, and npm.
Cargo builds and embeds the Excalidraw editor. Run `task` to list the
available commands, or launch directly with Cargo.

```sh
cargo run --release
```

The debug desktop app saves Rust panic reports locally in the `panic-reports`
subfolder of its data directory. On macOS that is
`~/Library/Application Support/app.Boar.Boar/panic-reports`, or
`$DEN_DATA_DIR/panic-reports` when you set `DEN_DATA_DIR`. Each report includes
the panic message, source location, and backtrace. Review the report before
sharing it, since panic messages and backtraces can include local paths.

The window is a three-pane notebook: workspaces, date filters, nested tags and Trash on the left, the note list in the middle with prose previews and relative dates, and a Markdown page on the right. Archive is in the View menu and each note's menu. On macOS, Boar Note uses the system menu bar. On Windows, the menu bar is inside the window. On Linux, press and release **Alt** on its own or press **F10** to show the menu bar. Press **Esc** to hide it. Note bodies are stored as Markdown in Boar Note’s local library. **File → Backup Notes** makes a portable JSON copy.

## Note links

**Copy Link to Note** copies a `boar://x-callback-url/open-note` URL with the
note and workspace IDs. Open it on a device that has that workspace and note.
Links work within Markdown notes or through the OS after installing Boar Note
with `task install:linux`, opening the macOS app bundle built by
`task package:macos`, or registering the Windows release binary with
`task register:windows`. The iOS app registers the scheme when installed.
On desktop you can also pass the URL to `boar --open-note-link`.

Use `[Jump to project notes](#project-notes)` to jump to `## Project notes`
in the same note on desktop or iOS. In the desktop heading menu, choose
**Copy Link to Here** to copy the Markdown link.

## Command line

The desktop binary can read and update local notes without opening a window.

```sh
boar workspaces
boar list --workspace default
boar read NOTE_ID > note.md
boar selection
boar markdown
boar update NOTE_ID < note.md
boar read NOTE_ID --start-line 10 --line-count 5
boar update NOTE_ID --start-line 10 --line-count 5 < replacement.md
boar assets add NOTE_ID photo.png
boar assets list NOTE_ID
boar assets remove NOTE_ID ASSET_PATH
boar assets gc --dry-run
boar assets gc
boar help
```

`workspaces` and `list` print JSON. `list`, `read` and `update` use the active
workspace unless you pass `--workspace ID`. The output of `read` is the exact
note source, either Markdown or HTML. `update` replaces that source with UTF-8
from stdin and preserves the note's ID and type. Pass both range options to
select existing lines, numbered from 1, with a positive count. An empty
replacement deletes those lines. When more lines follow, a nonempty replacement
without a final line ending gets the original line ending at that boundary.

`boar selection` prints JSON with the open Markdown note's `workspace`, `id`,
`title`, `start`, `end`, and `text`. Positions use 1-based lines and Unicode
character columns, with an exclusive end. A cursor without a selection gives
equal positions and an empty string. The desktop editor supplies the live
source, including unsaved edits. A selection across a fold includes the folded
source within that range. Use **Show Markdown** for a rendered table cell.
For an encrypted note, unlock it in the editor and provide
`BOARNOTE_NOTE_PASSWORD` to the command.

Run `boar markdown` before composing or updating Markdown with an agent. It
prints the [syntax guide](docs/markdown.md) as raw Markdown to stdout and
works without a workspace.

Imported HTML and read-only notes require `update --force`. Supply
`BOARNOTE_NOTE_PASSWORD` through the environment for encrypted notes.
The desktop app picks up updates while it is open. If you edit the same
note in both places, the newer edit wins.

## Importing HTML

Use the import command to add a UTF-8 `.html` or `.htm` file as a read-only
note. Boar Note keeps the original HTML and displays it with its inline CSS.
The reader runs offline and skips scripts and external resources. On desktop,
use **Text view** in the note menu to select or search the extracted text. The
HTML export preserves the original source. Notes imported previously as Markdown
snapshots need to be reimported from the original HTML file for this view.

## Exporting a note

The export dialog offers Markdown, HTML, plain text, RTF, **Word (DOCX)**, **e-book (ePub)**, **a picture (JPG) of the note as a page**, TextBundle and JSON; the note menu's **Print / Save as PDF** covers PDF. The DOCX and ePub files are written by Boar Note itself, so no book- or word-processor library is needed; the picture is the note rendered as a clean page in the current theme.


## The live page

The page displays formatted Markdown and reveals the source of the active line as you edit. Bullets are drawn discs, tasks are real checkboxes you can click, quotes sit beside a bar, `---` becomes a rule, and `![alt](path)` shows the picture itself when the file exists. A preference ("Hide Markdown markers until the caret reaches their line") turns the live page off if you want the raw text everywhere.

Fenced code has a continuous rounded background and syntax highlighting in both the live editor and reading view. Indentation and blank lines remain intact; unknown languages fall back to plain text. The editor fills the window height, with integrated controls and a compact sticky title when the document title scrolls away (click it to return to the top). On macOS, the native window controls sit directly on the sidebar, without an extra title or status bar. Document font size is independent of interface text size; the defaults are 13 pt and 1.7 line spacing. Existing preferences are preserved.

In a bulleted or numbered list, **Alt+Enter** (**⌥+Return** on macOS) starts a new line in the same item. **Enter** starts the next item.

To leave a code block at the end of a note, click the blank paper below it, use **Cmd/Ctrl+Enter**, or press **↓** at the end of its last line. An unfinished fence is closed only when you explicitly leave it. Ordinary Enter keeps writing code; a second Enter on the empty final line exits (Shift+Enter keeps a blank code line). The heading selector lives in the left gutter, with a compact menu for levels, folds and copying a Markdown fragment link. HTML exports include the corresponding heading anchors.

The default macOS document face uses the system-installed Avenir Next in Regular and Demi Bold. The native document face is loaded from the system. The desktop packages include notices for the bundled fallback fonts. Icon paths use a consistent stroke and larger optical silhouettes; sidebar text, excerpts and dates are sized independently from the document.

Visual checks (sample library only, no changes to saved notes):

```sh
cargo run -- --screenshot shots/code.png --view code
cargo run -- --screenshot shots/code-dark.png --view code-dark
cargo run -- --screenshot shots/code-preview.png --view code-preview
cargo run -- --screenshot shots/code-narrow.png --view code-narrow
cargo run -- --screenshot shots/sticky.png --view sticky
```

## Library backup

**Backup all notes** exports a ZIP containing `library.json` and the local
`assets/` directory. Import the ZIP on desktop or iOS to merge it into the
current library. Newer edits and deletions are respected. Settings and sync
credentials are excluded. Download cloud attachments before exporting if
they are not already on this device.

Each newly added attachment belongs to its note. Duplicating the note copies
its attachments. Trashed notes keep their files until permanent deletion.
On desktop, click a linked file or its name under **Information → Attachments**
to open it. Use the download button beside an attachment to save a copy elsewhere.
When an attachment is removed from the text, opening or closing the note starts
a 24-hour grace period. A later check reclaims it if the reference is still
gone. With sync enabled, the next successful sync confirms the note revision
and publishes the deletion before removing the file from cloud storage.
`boar assets gc --dry-run` previews eligible attachments and local bytes.
`boar assets gc` performs cleanup and runs synchronization when a connected
workspace has eligible attachments.

## Workspaces

Select a workspace in the sidebar to switch libraries. Its filters and tags appear beneath it. Choose which filters to show in
**Settings → Sidebar**. Each workspace has its own notes, attachments, and cloud connection.
Default contains the Welcome Note and stays available on every device. Editor
and theme preferences apply across workspaces. Open Settings with the gear to manage
workspaces and synchronization.

To open a workspace on another device, choose **Open from Cloud** in
**Settings → Workspaces**, choose its cloud provider and select the workspace
by name. Linked workspaces synchronize
periodically while Boar Note is open, including when another workspace is
selected. Drag past the top of the note list to run a manual sync. A workspace
appears in the cloud list after its first successful sync.


## Cloud sync

Open **Settings → Sync** and connect **Dropbox**, or enter the details for an
existing **S3-compatible** bucket. Dropbox uses its Boar Note app folder by
default. With **Full Dropbox**, enter the path of an existing shared folder
with edit access. Boar Note keeps its files in a `BoarNote` subfolder. To join,
accept the Dropbox share and use **Workspaces → Open from Cloud** with the
folder path as it appears in your Dropbox account.

On macOS, iPhone, and iPad, choose **iCloud** to sync with the Apple Account
already signed in on the device. In the workspace's sync settings, choose
**Share workspace** to privately invite collaborators with editing access.
Recipients can open the invitation directly or paste it into **Workspaces →
Open from Cloud** after selecting iCloud.

On macOS, iPhone, and iPad, owners can use **Delete from iCloud** beside a workspace in
**Open from Cloud** to permanently remove its cloud copy and end sharing.
Device copies remain available. Disconnect the workspace on devices running
earlier versions of Boar Note first, since those versions can recreate a
missing cloud workspace during automatic sync.

Select a workspace in **Settings → Workspaces**, then choose **Export workspace**
to save its notes, attachments, and deletion records as a ZIP. **Import workspace** creates a
local copy without cloud settings and rejects an existing workspace with
the same name or original ID. The ordinary notes backup can still be merged
into an existing workspace.

With automatic sync enabled, sync starts when Boar Note opens and runs in the background. Newer edits win, simultaneous text edits at the
same timestamp produce a conflict copy, and deletions travel as timestamped
records. A deletion keeps the earlier remote revision available for recovery.
Encrypted note bodies upload as ciphertext. Disconnecting preserves your
library and the cloud copy.

### Cloud registration for maintainers

- The **Boar Note** Dropbox registration uses App Folder access with
  `files.metadata.read`, `files.content.read`, `files.content.write`, and
  `account_info.read`. The built-in public app key can be overridden with
  `BOARNOTE_DROPBOX_APP_KEY`. The redirect is
  `http://localhost:53682/oauth/dropbox/callback`. The registration is in
  development mode.
- **Full Dropbox** uses the separate **Boar Note Sync - Full Access** development
  registration with the same scopes and desktop redirect. To use your own
  registration, override its public key with `BOARNOTE_DROPBOX_FULL_APP_KEY`
  on desktop and as an Xcode build setting on iOS. Register the iOS callback
  `db-<app-key>://2/token`.
- S3 requires an existing private bucket and access keys. Enter its endpoint,
  region, bucket, and optional prefix in Settings. Boar Note verifies conditional
  writes with a temporary object before connecting. The keys need permission
  to list the chosen prefix, read and write its objects, and delete the test
  object. Boar Note does not provision a bucket.
- Boar Note stores sign-in tokens in the macOS Keychain when available. It
  supports private local credential files as a fallback and keeps these files
  out of Git.

## Interface conventions

The interface uses a 15 pt control and body size, 13 pt supporting copy, 17 pt
section headings, and 23 pt dialog titles. Forms use at least 32 pt controls,
8 pt vertical spacing and 20 pt dialog insets. Borders and interaction colors
come from the active palette. The note editor uses a separate font size and
line spacing.

Markdown tables support optional outer pipes and column alignment with colons
in the separator row. Click a rendered cell to edit it directly in the
note. Changes are saved as you type. Tab and Shift+Tab move between cells.
The active cell highlights its row and column. The grid menu in the margin
uses them for insert, move, delete and alignment commands. It also lets you
copy the table as Markdown or tab-separated values. Use **Show Markdown** to
edit the source and **Show table** in the same menu to return to the grid.

The desktop editor also understands these Markdown extensions:

- Start a callout with `> [!TIP] Optional title` and put its text on subsequent
  `>` lines. `NOTE`, `IMPORTANT`, `WARNING`, and `CAUTION` use their own colors
  and icons. Callouts also render in the iOS reading view.
- Write a reference as `[^1]` and define it elsewhere as `[^1]: More detail.`.
  Cmd/Ctrl-click the reference in the editor to jump to the definition. In
  reading view, click either label to jump between the two.
- Use `$E = mc^2$` inline or put a display formula between two standalone
  `$$` lines. For a diagram, use a fenced `mermaid` block whose first line
  declares the diagram type, such as `flowchart LR`.

Move the caret into a formula or diagram to edit its source. Graphics render
locally, and HTML exports include the images and footnote links. Formulas
and diagrams that the local renderers cannot process retain their source.

In **Settings → Themes**, **Customize** copies a preset into a local **Custom N**
theme or opens an existing custom theme. Set its name and Light or Dark
appearance, then adjust eight base colors. Related colors update as you edit.
**Advanced** exposes the derived colors, and the editor flags low contrast on
common surfaces. **Delete** is available for custom themes.

## Excalidraw

![A standalone Excalidraw drawing open for editing in Boar Note on macOS](docs/screenshots/excalidraw-desktop.png)

The editor is available by default on desktop. On Linux, run Boar Note in an
X11 session to edit drawings. Building on Linux requires the GTK 3 and
WebKitGTK 4.1 development packages. In an editable Markdown note without a password,
choose **New drawing** in the formatting toolbar or the note's **More** menu.
Save to insert the preview. Right-click the preview and choose **Open drawing**
to edit it again.

Use the **New drawing** button beside **New note** to create a note that opens
directly as a canvas. It saves automatically. On iPhone and iPad, standalone
drawings open directly in the read-only viewer.

Boar stores the drawing as a PNG with the editable scene embedded, so it travels
as one note attachment and works offline. On iPhone and iPad, tap the preview
for pan, pinch zoom, and a minimap that appears when zoomed. Use **Fit drawing**
to see the whole canvas again.

![An Excalidraw diagram embedded in a Markdown note in Boar Note](docs/screenshots/excalidraw-markdown.png)

## Useful commands

`task desktop:build` builds the debug binary, `task desktop:release:build` builds the release binary,
and `task desktop:check` checks compilation. `task test` runs the desktop and iOS model tests.

On Linux, run `task install:linux` to build and
install Boar Note for your user account. The executable goes in `~/.local/bin/boar`
and the app appears in your desktop's application launcher.

Run **Release builds** manually for test artifacts. Its macOS archives are
ad hoc signed. For a public release, push a version tag such as `v1.1.0`.
The tag workflow signs both macOS bundles with Developer ID, notarizes them
and attaches the tickets. It then publishes all six archives and
`SHA256SUMS.txt` together. A tag such as `v1.1.0-rc.1` publishes a prerelease.
Use a draft GitHub Release for curated release notes. The workflow preserves
draft notes and generates notes when it creates a release.

Configure these repository secrets before pushing a release tag.

- `MACOS_CERTIFICATE_P12` and `MACOS_CERTIFICATE_PASSWORD` hold the base64-encoded
  password-protected Developer ID Application identity and its export password.
- `MACOS_PROVISION_PROFILE` holds the base64-encoded Developer ID profile for
  `app.Boar.Boar`, matched to the certificate and the Boar Note CloudKit container.
- `APPLE_ACCOUNT`, `APPLE_TEAM_ID`, and `APPLE_NOTARY_PASSWORD` hold the Apple
  Account, developer team ID, and app-specific password for notarization.

For local notarization, use the same script with a Developer ID identity, the
Boar Note provisioning profile, and a `notarytool` Keychain profile.

```sh
BOAR_DEVELOPER_ID='Developer ID Application: NAME (TEAM)' \
BOAR_NOTARY_PROFILE='profile-name' \
BOAR_MAC_ICLOUD_PROFILE='/path/to/Boar.provisionprofile' \
  scripts/notarize-macos.sh "$PWD/downloaded" "$PWD/release"
```

On macOS, `task package:macos` builds and verifies the signed bundle at
`build/macos/Boar Note.app`. Packaging uses Xcode 26 or later to compile the Dock icon.
Set `BOARNOTE_MAC_SIGN_IDENTITY` in `.env` to a
local code-signing identity. Use the same identity across builds so macOS can
recognize the app when it accesses saved cloud credentials.
Set `BOAR_MAC_ICLOUD_PROFILE` to a Developer ID provisioning profile for
`app.Boar.Boar` with CloudKit and container `iCloud.app.boarnote` to enable
iCloud in the packaged app. Before distributing an iCloud-enabled release,
deploy Boar Note's CloudKit schema from Development to Production in CloudKit Console.
`task desktop:screenshot -- --view code` captures the
sample code view in `shots/boarnote.png`.
Set `BOARNOTE_SYNC_TIMING=1` in the app launch environment to log the timing of each sync phase.

```sh
cargo test          # parser, statistics, encryption, export and sync-merge tests
cargo build --release
cargo run -- --screenshot /tmp/boarnote.png --view photo   # the JPG export path, headless
cargo run -- --screenshot /tmp/boarnote.png   # draw, save a picture, exit without taking focus
```

## iOS

A native iPhone and iPad companion lives in [`ios/`](ios/README.md), with SwiftUI navigation, a UIKit Markdown editor, local storage and iCloud, Dropbox, or S3 synchronization compatible with the desktop library.

Run `task ios:sim:run` to build and open it in the simulator, or `task ios:xcode` for Xcode. Use `task ios:test` for model and backup checks and `task ios:sim:test` for simulator interaction tests. Device builds require selecting your Apple development team in Xcode.

## License

Boar Note is available under the [Apache License 2.0 with the Commons Clause](LICENSE).
