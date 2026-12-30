import Foundation

func check(_ value: @autoclosure () -> Bool, _ message: String) {
    guard value() else { fatalError(message) }
}
let section = Markdown.links(in: "[Vai](#titolo-e-caff%C3%A8)").first?.target
check(Markdown.headingAnchor("Titolo e **caffè!**") == "titolo-e-caffè", "section anchor uses the visible heading text")
check(Markdown.headingAnchor("[[Progetto|Indice]] =={green}nuovo==") == "indice-nuovo", "section anchors use Wiki aliases and highlight labels")
check(section == .heading("titolo-e-caffè"), "section links decode accented fragments")
check(section?.url.scheme == "boarnote-heading", "section links stay within the note")

let desktop = ##"{"version":1,"notes":[{"id":"desktop-1","body":"# Title\n\nHello 🐗\n#work/ideas","created":"2026-12-05T10:20:30.123456789Z","modified":"2026-12-05T11:20:30Z"}],"deleted":[],"tag_icons":{"work":"briefcase"}}"##
let library = try LibraryCoding.decoder().decode(LibraryFile.self, from: Data(desktop.utf8))
check(library.notes[0].title == "Title", "desktop title")
let drawing = Note(body: "# Old title\r\n\r\n![Drawing canvas](assets/drawing/scene.excalidraw.png)\r\n")
check(drawing.bodyWithTitle("#1 Diagram") == "# #1 Diagram\r\n\r\n![Drawing canvas](assets/drawing/scene.excalidraw.png)\r\n",
      "renaming a drawing preserves the canvas marker and line endings")
check(Note(body: "# #1 Diagram").title == "#1 Diagram", "renamed headings preserve literal hashes in the title")
check(Note(body: "- A list item").bodyWithTitle("List") == "# List\n\n- A list item", "renaming adds a title above a note without a heading")
check(drawing.bodyWithTitle("Old title") == nil, "renaming to the same title is a no-op")
var files = Note(body: #"[Report \[Q4\].pdf](assets/panel/report.pdf) [Duplicate](assets/panel/report.pdf) [Foreign](assets/other/report.pdf)"#)
files.id = "panel"
files.attachments = ["assets/panel/report.pdf": NoteAttachment(), "assets/other/report.pdf": NoteAttachment()]
check(files.attachmentLinks(in: files.body).map(\.exportName) == ["Report [Q4].pdf"], "managed attachments retain display names and exclude other notes")
check(library.notes[0].tags == ["work/ideas"], "hierarchical tag")
check(library.notes[0].body.contains("🐗"), "emoji preserved")
let data = try LibraryCoding.encoder().encode(library)
let roundtrip = try LibraryCoding.decoder().decode(LibraryFile.self, from: data)
check(roundtrip.notes == library.notes, "backup roundtrip")
check(roundtrip.tagIcons == library.tagIcons, "tag icons preserved")
let archivedWorkspace = Workspace(id: Workspace.newID(), name: "Research")
let workspaceBackup = try LibraryCoding.encoder().encode(WorkspaceBackupSnapshot(library: library, workspace: archivedWorkspace))
let archiveMetadata = try LibraryCoding.decoder().decode(WorkspaceBackupMetadata.self, from: workspaceBackup)
let workspaceLibrary = try LibraryCoding.decoder().decode(LibraryFile.self, from: workspaceBackup)
check(archiveMetadata.workspace == archivedWorkspace, "workspace backup preserves its identity")
check(workspaceLibrary.notes == library.notes && workspaceLibrary.tagIcons == library.tagIcons, "workspace backup preserves its library")
check(NoteCollection.tag("work").includes(library.notes[0]), "parent tag matches descendants")
let calendar = Calendar(identifier: .gregorian)
let january6 = calendar.date(from: DateComponents(year: 2026, month: 1, day: 6, hour: 12))!
var recent = Note()
recent.created = calendar.date(byAdding: .day, value: -6, to: january6)!
recent.modified = calendar.date(byAdding: .day, value: -1, to: january6)!
check(!NoteCollection.today.includes(recent, now: january6), "Today excludes other days")
check(NoteCollection.thisWeek.includes(recent, now: january6), "Monday belongs to the same week")
check(NoteCollection.thisMonth.includes(recent, now: january6), "January edits belong to the same month")
recent.modified = calendar.date(byAdding: .day, value: -2, to: january6)!
check(!NoteCollection.thisWeek.includes(recent, now: january6), "Sunday belongs to the previous week")
check(NoteCollection.thisMonth.includes(recent, now: january6), "January edits can span multiple weeks")
check(NoteCollection.thisYear.includes(recent, now: january6), "year filters include edits in the current year")
recent.modified = recent.created
check(!NoteCollection.thisYear.includes(recent, now: january6), "year filters exclude notes from December of the previous year")
recent.modified = january6
recent.archived = true
check(!NoteCollection.thisMonth.includes(recent, now: january6), "date filters exclude archived notes")
var deleted = LibraryFile(notes: [])
deleted.deleted = [.init(id:"desktop-1", modified: Date(timeIntervalSince1970: 2_000_000_000))]
let merged = LibraryCoding.merge(deleted, into: library)
check(merged.notes.isEmpty, "remote deletion wins over older note")
let restored = LibraryCoding.merge(library, into: merged)
check(restored.notes.isEmpty, "stale backup cannot resurrect a deletion")
var newer = library
newer.notes[0].modified = Date(timeIntervalSince1970: 2_000_000_100)
check(LibraryCoding.merge(newer, into:merged).notes.count == 1, "newer note can be restored")
var conflict = library
conflict.notes[0].body = "A different version"
check(LibraryCoding.merge(conflict, into: library).notes.count == 2, "equal-time conflicts keep both versions")
check(Markdown.tags(in: "# Heading\n#valid/child\n`#inline`\n```\n#code\n```\n#outside") == ["outside", "valid/child"], "tags ignore Markdown and code")
let encrypted = #"{"id":"secret","body":"must not leak","encrypted":true,"cipher":"encrypted-payload","locked_title":"Private","locked_tags":["secret"],"created":"2026-12-05T10:00:00Z","modified":"2026-12-05T10:00:00Z"}"#
let locked = try LibraryCoding.decoder().decode(Note.self, from:Data(encrypted.utf8))
check(locked.body.isEmpty && locked.cipher == "encrypted-payload", "encrypted content preserved, plaintext discarded")
var trash = library.notes[0]; trash.trashed = true
check(!NoteCollection.notes.includes(trash) && NoteCollection.trash.includes(trash), "trash stays out of normal collections")
let invalid = #"{"version":99,"notes":[]}"#
do { _ = try LibraryCoding.decoder().decode(LibraryFile.self, from:Data(invalid.utf8)); fatalError("unsupported version accepted") }
catch LibraryError.unsupportedVersion { }

let links = Markdown.links(in: #"🐗 [[Projects/Plan|the plan]] and [site](https://example.com) or `[[code]]`."#)
check(links.count == 2, "ignore wiki link in code")
check(links.first?.target == .note("Projects/Plan"), "wiki target excludes display label")
check(links.first?.label.location == 19, "Markdown link uses UTF-16 offsets")

let noteURL = NoteLink.url(id: "note + 1", workspace: Workspace.defaultID)!
check(NoteLink(noteURL)?.id == "note + 1", "copied note link preserves its ID")
check(NoteLink(noteURL)?.workspace == Workspace.defaultID, "copied note link preserves its workspace")
let desktopURL = URL(string: "boar://x-callback-url/open-note?id=note+%2B+1&workspace=default")!
check(NoteLink(desktopURL)?.id == "note + 1", "iOS reads desktop note links")

let tableLines = ["| Name | Details |", "| :--- | ---: |", #"| A \| B | done |"#, "Next | paragraph"]
let table = MarkdownTable.parse(tableLines, at: 0)
check(table?.rows.last == ["A | B", "done"], "parse escaped pipes")
check(table?.source == 0..<3, "stop at prose")
check(table?.markdown == Array(tableLines.prefix(3)), "table round trip preserves alignment")

let referenceURL = "https://www.keepersecurity.com/features/encrypted-vault/"
let referenceLines = Markdown.lines("""
| Password manager | Sync storage |
| --- | --- |
| Keeper | [Provider cloud][keeper-sync] |
| Control | [Inline control](\(referenceURL)) |

[Paragraph link][keeper-sync]

[keeper-sync]: \(referenceURL)
""")
let referenceTable = MarkdownTable.parse(referenceLines, at: 0)!
let (referenceLabel, referenceDestination) = Markdown.referenceDefinition(referenceLines.last!)!
let linkDefinitions = [referenceLabel: referenceDestination]
let referenceCell = referenceTable.rows[1][1]
let paragraph = "[Paragraph link][keeper-sync]"
for (source, label) in [(referenceCell, "Provider cloud"), (paragraph, "Paragraph link")] {
    let replacements = Markdown.referenceLinks(in: source, definitions: linkDefinitions, excluding: [])
    check(replacements.count == 1, "resolve a forward reference in \(source)")
    let (range, replacement) = replacements[0]
    check(range == NSRange(source.startIndex..., in: source), "replace the entire reference")
    let rendered = try AttributedString(markdown: replacement, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))
    check(String(rendered.characters) == label, "render the reference label")
    check(rendered.runs.first?.link == URL(string: referenceURL), "render the reference destination")
}
let inlineControl = referenceTable.rows[2][1]
check(Markdown.links(in: inlineControl).first?.target == .web(URL(string: referenceURL)!), "parse the inline link in the table")
check(Markdown.referenceLinks(in: inlineControl, definitions: linkDefinitions, excluding: []).isEmpty,
    "leave the inline link intact")

let fresh = LibraryFile(notes: [Note(body: "# Fresh")])
let decodedFresh = try LibraryCoding.decoder().decode(LibraryFile.self, from: LibraryCoding.encoder().encode(fresh))
check(fresh.notes == decodedFresh.notes, "unchanged local note equals its cloud payload")
let secondMerge = LibraryCoding.merge(conflict, into: LibraryCoding.merge(conflict, into: library))
check(secondMerge.notes.count == 2, "retrying a sync does not duplicate conflict copies")
print("Boar Note iOS model checks passed.")

let imagePath = "assets/desktop-1/photo.png"
let start = Date(timeIntervalSince1970: 100_000)
let pending = NoteAttachments.scan([imagePath: NoteAttachment()], owner: "desktop-1", body: "", now: start)
check(pending[imagePath]?.orphanedAt == start, "unreferenced attachments get a persisted start time")
let restoredImage = NoteAttachments.scan(pending, owner: "desktop-1", body: "![](" + imagePath + ")", now: start.addingTimeInterval(60))
check(restoredImage[imagePath]?.orphanedAt == nil, "restoring the reference resets the timer")
let staleTimer = NoteAttachments.merge(restoredImage, pending, note: library.notes[0])
check(staleTimer[imagePath]?.orphanedAt == nil, "a stale device cannot restore a timer that was cleared")
var withImage = library
withImage.notes[0].attachments = pending
var deletedImage = LibraryFile(notes: [])
deletedImage.deleted = [DeletedNote(id: imagePath, modified: start.addingTimeInterval(86_400))]
check(LibraryCoding.merge(deletedImage, into: withImage).notes[0].attachments.isEmpty, "attachment deletion does not delete the owner note")
check(LibraryCoding.merge(withImage, into: deletedImage).notes[0].attachments.isEmpty, "attachment deletion survives a stale device")
