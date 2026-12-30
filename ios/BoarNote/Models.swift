import Foundation
import CryptoKit

struct NoteAttachment: Codable, Equatable, Sendable {
    var orphanedAt: Date?
    var resetAt: Date?
    enum CodingKeys: String, CodingKey {
        case orphanedAt = "orphaned_at", resetAt = "reset_at"
    }
}

struct AttachmentCleanup {
    let owner: String
    let revision: Date
    let paths: [String]
}

struct Workspace: Identifiable, Codable, Equatable {
    static let defaultID = "default"
    static let standard = Workspace(id: defaultID, name: "Default")
    let id: String
    let name: String
    var isDefault: Bool { id == Self.defaultID }

    static func validID(_ id: String) -> Bool {
        id == defaultID || (id.utf8.count == 32 && id.utf8.allSatisfy {
            (48...57).contains($0) || (97...102).contains($0)
        })
    }

    static func newID() -> String { UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased() }
}

struct NoteLink {
    let id: String
    let workspace: String?

    static func url(id: String, workspace: String) -> URL? {
        var components = URLComponents()
        components.scheme = "boar"
        components.host = "x-callback-url"
        components.path = "/open-note"
        components.queryItems = [URLQueryItem(name: "id", value: id), URLQueryItem(name: "workspace", value: workspace)]
        components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        return components.url
    }

    init?(_ url: URL) {
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "boar", components.host == "x-callback-url",
              components.percentEncodedPath == "/open-note", components.user == nil,
              components.password == nil, components.port == nil, components.fragment == nil else { return nil }
        components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%20")
        var noteID: String?
        var workspaceID: String?
        for item in components.queryItems ?? [] {
            switch (item.name, item.value) {
            case ("id", let value?) where noteID == nil && !value.isEmpty: noteID = value
            case ("workspace", let value?) where workspaceID == nil && Workspace.validID(value): workspaceID = value
            default: return nil
            }
        }
        guard let noteID else { return nil }
        id = noteID
        workspace = workspaceID
    }
}

enum NoteAttachments {
    static func owner(of path: String) -> String? {
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0] == "assets", !parts[1].isEmpty,
              !parts[1].contains("__"), !parts[2].isEmpty, parts[2] != ".", parts[2] != "..",
              parts[1].allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }),
              parts[2].allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == ".") }) else { return nil }
        return String(parts[1])
    }

    static func resetRestored(_ files: inout [String: NoteAttachment], body: String, now: Date) {
        for (path, file) in files where file.orphanedAt != nil && body.contains(path) {
            files[path] = NoteAttachment(resetAt: now)
        }
    }

    static func merge(_ left: [String: NoteAttachment], _ right: [String: NoteAttachment], note: Note) -> [String: NoteAttachment] {
        var files = left.merging(right) { a, b in
            let reset = [a.resetAt, b.resetAt].compactMap { $0 }.max()
            let orphan = [a.orphanedAt, b.orphanedAt].compactMap { $0 }
                .filter { $0 >= (reset ?? .distantPast) }.min()
            return NoteAttachment(orphanedAt: orphan, resetAt: reset)
        }.filter { owner(of: $0.key) == note.id }
        if !note.encrypted { resetRestored(&files, body: note.body, now: LibraryCoding.timestamp()) }
        return files
    }

    static func scan(_ files: [String: NoteAttachment], owner id: String, body: String, now: Date) -> [String: NoteAttachment] {
        var checked = files.filter { owner(of: $0.key) == id }
        resetRestored(&checked, body: body, now: now)
        for (path, file) in checked where file.orphanedAt == nil && !body.contains(path) {
            checked[path] = NoteAttachment(orphanedAt: now, resetAt: file.resetAt)
        }
        return checked
    }

    static func checkedURL(_ path: String, in directory: URL) throws -> URL? {
        guard let id = owner(of: path) else { throw CocoaError(.fileWriteInvalidFileName) }
        let assets = directory.appendingPathComponent("assets", isDirectory: true)
        for folder in [assets, assets.appendingPathComponent(id, isDirectory: true)] {
            if !FileManager.default.fileExists(atPath: folder.path) { return nil }
            let values = try folder.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            guard values.isDirectory == true, values.isSymbolicLink != true else { throw CocoaError(.fileWriteInvalidFileName) }
        }
        return directory.appendingPathComponent(path)
    }

    static func localFile(_ path: String, in directory: URL) throws -> URL {
        guard let url = try checkedURL(path, in: directory) else { throw CocoaError(.fileNoSuchFile) }
        let values = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
        guard values.isRegularFile == true, values.isSymbolicLink != true
        else { throw CocoaError(.fileReadUnsupportedScheme) }
        return url
    }

    static func remove(_ path: String, in directory: URL) throws {
        guard let target = try checkedURL(path, in: directory),
              FileManager.default.fileExists(atPath: target.path) else { return }
        try FileManager.default.removeItem(at: target)
    }
}

struct NoteAttachmentLink: Identifiable {
    let path: String
    let name: String
    var id: String { path }

    var exportName: String {
        let stored = path.split(separator: "/").last.map(String.init) ?? "Attachment"
        let unsafe = CharacterSet(charactersIn: "/\\").union(.controlCharacters)
        let safe = name.components(separatedBy: unsafe).joined(separator: "-")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !safe.isEmpty, safe != ".", safe != ".." else { return stored }
        let ext = (stored as NSString).pathExtension
        let filename = (safe as NSString).pathExtension.isEmpty && ext != "bin" && !ext.isEmpty
            ? safe + "." + ext : safe
        return filename.utf8.count <= 255 ? filename : stored
    }
}

struct Note: Codable, Identifiable, Equatable {
    var id = UUID().uuidString.lowercased()
    var body = ""
    var attachments: [String: NoteAttachment] = [:]
    var pinned = false
    var archived = false
    var trashed = false
    var readOnly = false
    var importedHTML = false
    var htmlFilename: String?
    var isReadOnly: Bool { readOnly || importedHTML || htmlFilename != nil }
    var canEditUnencryptedBody: Bool { !encrypted && !isReadOnly && !trashed }
    var encrypted = false
    var cipher: String?
    var lockedTitle: String?
    var lockedTags: [String] = []
    var created = LibraryCoding.timestamp()
    var modified = LibraryCoding.timestamp()

    enum CodingKeys: String, CodingKey {
        case id, body, pinned, archived, trashed, encrypted, cipher, created, modified, attachments
        case importedHTML = "imported_html", htmlFilename = "html_filename"
        case readOnly = "read_only", lockedTitle = "locked_title", lockedTags = "locked_tags"
    }
    init(body: String = "") { self.body = body }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        body = try c.decodeIfPresent(String.self, forKey: .body) ?? ""
        attachments = try c.decodeIfPresent([String: NoteAttachment].self, forKey: .attachments) ?? [:]
        pinned = try c.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        archived = try c.decodeIfPresent(Bool.self, forKey: .archived) ?? false
        trashed = try c.decodeIfPresent(Bool.self, forKey: .trashed) ?? false
        readOnly = try c.decodeIfPresent(Bool.self, forKey: .readOnly) ?? false
        importedHTML = try c.decodeIfPresent(Bool.self, forKey: .importedHTML) ?? false
        htmlFilename = try c.decodeIfPresent(String.self, forKey: .htmlFilename)
        encrypted = try c.decodeIfPresent(Bool.self, forKey: .encrypted) ?? false
        cipher = try c.decodeIfPresent(String.self, forKey: .cipher)
        lockedTitle = try c.decodeIfPresent(String.self, forKey: .lockedTitle)
        lockedTags = try c.decodeIfPresent([String].self, forKey: .lockedTags) ?? []
        created = try c.decodeIfPresent(Date.self, forKey: .created) ?? .distantPast
        modified = try c.decodeIfPresent(Date.self, forKey: .modified) ?? created
        if encrypted {
            guard cipher != nil else { throw LibraryError.missingCipher }
            body = ""
        }
    }
    var title: String {
        if encrypted { return lockedTitle ?? "Locked note" }
        if let htmlFilename { return htmlFilename }
        if let range = headingTitleRange {
            let heading = body[range].trimmingCharacters(in: .whitespaces)
            if !heading.isEmpty { return String(heading.prefix(120)) }
        }
        let first = body.components(separatedBy: .newlines).first { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        return first.map { String($0.drop(while: { $0 == "#" || $0 == " " }).prefix(120)) }.flatMap { $0.isEmpty ? nil : $0 } ?? "Untitled"
    }

    private var headingTitleRange: Range<String.Index>? {
        guard let start = body.firstIndex(where: { !$0.isWhitespace }) else { return nil }
        let end = body[start...].firstIndex(where: \.isNewline) ?? body.endIndex
        guard let separator = body[start..<end].firstIndex(of: " ") else { return nil }
        let marker = body[start..<separator]
        guard (1...6).contains(marker.count), marker.allSatisfy({ $0 == "#" }) else { return nil }
        return body.index(after: separator)..<end
    }

    var titleForRename: String {
        guard let range = headingTitleRange else { return title }
        return body[range].trimmingCharacters(in: .whitespaces)
    }

    func bodyWithTitle(_ title: String) -> String? {
        let title = title.components(separatedBy: .newlines).joined(separator: " ")
            .trimmingCharacters(in: .whitespaces)
        guard canEditUnencryptedBody, !title.isEmpty, title != titleForRename else { return nil }
        if let range = headingTitleRange { return body.replacingCharacters(in: range, with: title) }
        return "# \(title)\n\n" + body
    }

    func attachmentLinks(in source: String) -> [NoteAttachmentLink] {
        let text = source as NSString
        var seen = Set<String>()
        var files: [NoteAttachmentLink] = []
        let pattern = #"\[((?:\\.|[^\]\\\r\n])*)\]\((assets/[^)\r\n]+)\)"#
        for match in Markdown.matches(pattern, in: source) {
            let path = text.substring(with: match.range(at: 2))
            guard attachments[path] != nil, NoteAttachments.owner(of: path) == id,
                  seen.insert(path).inserted else { continue }
            let label = text.substring(with: match.range(at: 1))
                .replacingOccurrences(of: #"\\([\[\]\\])"#, with: "$1", options: .regularExpression)
            let name = label.isEmpty ? (path as NSString).lastPathComponent : label
            files.append(NoteAttachmentLink(path: path, name: name))
        }
        return files
    }
    var excerpt: String {
        if encrypted { return "Locked note" }
        if htmlFilename != nil { return "HTML document" }
        var lines: [String] = []
        for raw in body.components(separatedBy: .newlines).dropFirst() {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { if !lines.isEmpty { break }; continue }
            if line.hasPrefix("#") || line.hasPrefix("![") || line.hasPrefix("```") { continue }
            lines.append(line)
        }
        let rest = lines.joined(separator: " ")
        return String(rest.replacingOccurrences(of: "!\\[[^\\]]*\\]\\([^)]*\\)", with: "", options: .regularExpression)
            .replacingOccurrences(of: "(?:^|\\s)#[\\p{L}\\p{N}_/-]+", with: "", options: .regularExpression)
            .replacingOccurrences(of: "[*_`>#]", with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines).prefix(250))
    }
    var tags: [String] { encrypted ? lockedTags : (htmlFilename == nil ? Markdown.tags(in: body) : []) }
    var imagePaths: [String] { htmlFilename == nil ? Markdown.images(in: body) : [] }
    var hasTodo: Bool { htmlFilename == nil && body.range(of: #"(?m)^\s*[-*+] \[ \] "#, options: .regularExpression) != nil }
    static let welcomeID = "seed-welcome-ios"
    static var welcome: Self {
        let template = Bundle.main.url(forResource: "welcome-ios", withExtension: "md")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) }
        var note = Note(body: template ?? "# Welcome to Boar Note for iOS")
        note.id = welcomeID
        note.pinned = true
        // A fresh device must not replace the guide already edited in a synced library.
        note.created = Date(timeIntervalSince1970: 0)
        note.modified = note.created
        return note
    }
}

struct DeletedNote: Codable, Equatable { var id: String; var modified: Date }
struct LibraryFile: Codable {
    var version = 1
    var notes: [Note]
    var deleted: [DeletedNote] = []
    var tagIcons: [String: String] = [:]
    enum CodingKeys: String, CodingKey { case version, notes, deleted; case tagIcons = "tag_icons" }
    init(notes: [Note]) { self.notes = notes }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        version = try c.decodeIfPresent(Int.self, forKey: .version) ?? 1
        guard version == 1 else { throw LibraryError.unsupportedVersion }
        notes = try c.decode([Note].self, forKey: .notes)
        deleted = try c.decodeIfPresent([DeletedNote].self, forKey: .deleted) ?? []
        tagIcons = try c.decodeIfPresent([String:String].self, forKey: .tagIcons) ?? [:]
        guard Set(notes.map(\.id)).count == notes.count,
              Set(deleted.map(\.id)).count == deleted.count else { throw LibraryError.duplicateIDs }
    }
}

struct WorkspaceBackupMetadata: Codable {
    let workspace: Workspace?
}

struct WorkspaceBackupSnapshot: Encodable {
    let library: LibraryFile
    let workspace: Workspace?

    func encode(to encoder: Encoder) throws {
        try library.encode(to: encoder)
        if let workspace { try WorkspaceBackupMetadata(workspace: workspace).encode(to: encoder) }
    }
}

enum LibraryError: LocalizedError {
    case unsupportedVersion, duplicateIDs, locked, invalidAttachment, missingCipher
    var errorDescription: String? {
        switch self {
        case .unsupportedVersion: "This library uses an unsupported format."
        case .duplicateIDs: "This library contains duplicate note identifiers."
        case .locked: "This encrypted note must be unlocked in Boar Note desktop. Its encrypted content is preserved on iOS."
        case .invalidAttachment: "This attachment cannot be opened."
        case .missingCipher: "An encrypted note is missing its encrypted payload. The library has not been changed."
        }
    }
}

enum LibraryCoding {
    static func timestamp(after previous: Date = .distantPast) -> Date {
        let now = Date().timeIntervalSince1970
        let next = max((now * 1000).rounded(.down), (previous.timeIntervalSince1970 * 1000).rounded() + 1)
        return Date(timeIntervalSince1970: next / 1000)
    }

    static func decoder() -> JSONDecoder {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .custom { decoder in
            let string = try decoder.singleValueContainer().decode(String.self)
            let iso = ISO8601DateFormatter()
            iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            if let date = iso.date(from: string) { return date }
            iso.formatOptions = [.withInternetDateTime]
            guard let date = iso.date(from: string) else { throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Invalid date")) }
            return date
        }
        return decoder
    }
    static func encoder() -> JSONEncoder {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        encoder.dateEncodingStrategy = .custom { date, encoder in
            var c = encoder.singleValueContainer()
            let iso = ISO8601DateFormatter()
            iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            try c.encode(iso.string(from: date))
        }
        return encoder
    }
    static func merge(_ incoming: LibraryFile, into local: LibraryFile) -> LibraryFile {
        var result = local
        var tombstones = Dictionary(uniqueKeysWithValues: local.deleted.map { ($0.id,$0) })
        for item in incoming.deleted where item.modified > (tombstones[item.id]?.modified ?? .distantPast) { tombstones[item.id] = item }
        var notes = Dictionary(uniqueKeysWithValues: local.notes.map { ($0.id,$0) })
        for note in incoming.notes {
            let localAttachments = notes[note.id]?.attachments ?? [:]
            let content = note.cipher ?? note.body
            if let old = notes[note.id], old.modified == note.modified, (old.cipher ?? old.body) != content {
                var conflict = note
                let digest = SHA256.hash(data: Data((note.id + "\n" + String(note.modified.timeIntervalSince1970) + "\n" + content).utf8))
                conflict.id = "conflict-" + digest.map { String(format: "%02x", $0) }.joined()
                conflict.attachments = [:]
                if !conflict.encrypted { conflict.body = "# Imported conflict · \(note.title)\n\n" + note.body }
                notes[conflict.id] = notes[conflict.id] ?? conflict
            } else if note.modified > (notes[note.id]?.modified ?? .distantPast) || notes[note.id] == nil { notes[note.id] = note }
            if var current = notes[note.id] {
                current.attachments = NoteAttachments.merge(localAttachments, note.attachments, note: current)
                notes[note.id] = current
            }
        }
        result.notes = notes.values.filter { (tombstones[$0.id]?.modified ?? .distantPast) < $0.modified }.map { note in
            var current = note
            current.attachments = note.attachments.filter { tombstones[$0.key] == nil }
            return current
        }
        result.deleted = Array(tombstones.values)
        result.tagIcons.merge(incoming.tagIcons) { existing,_ in existing }
        return result
    }
}

enum SidebarFilter: String, CaseIterable {
    case today, thisWeek, thisMonth, thisYear, untagged, todo, locked, pinned

    static let defaults = [Self.today, .thisWeek, .locked, .pinned].map(\.rawValue).joined(separator: ",")

    var collection: NoteCollection {
        switch self {
        case .today: .today
        case .thisWeek: .thisWeek
        case .thisMonth: .thisMonth
        case .thisYear: .thisYear
        case .untagged: .untagged
        case .todo: .todo
        case .locked: .locked
        case .pinned: .pinned
        }
    }
}

enum NoteCollection: Hashable {
    case notes, untagged, todo, today, thisWeek, thisMonth, thisYear, locked, pinned, trash, archive, tag(String)
    static let dateFilters: [Self] = [.today, .thisWeek, .thisMonth, .thisYear]
    var title: String {
        switch self {
        case .notes: "Notes"; case .untagged: "Untagged"; case .todo: "Todo"; case .today: "Today"
        case .thisWeek: "This Week"; case .thisMonth: "This Month"; case .thisYear: "This Year"
        case .locked: "Locked"; case .pinned: "Pinned"; case .trash: "Trash"; case .archive: "Archive"; case .tag(let tag): tag
        }
    }
    var symbol: String {
        switch self {
        case .notes: "note.text"; case .untagged: "tray"; case .todo: "checklist"; case .today, .thisWeek, .thisMonth, .thisYear: "calendar"
        case .locked: "lock"; case .pinned: "pin"; case .trash: "trash"; case .archive: "archivebox"; case .tag: "number"
        }
    }
    func includes(_ note: Note, now: Date = Date()) -> Bool {
        if self == .trash { return note.trashed }
        guard !note.trashed else { return false }
        if self == .archive { return note.archived }
        guard !note.archived else { return false }
        switch self {
        case .notes: return true
        case .untagged: return note.tags.isEmpty
        case .todo: return !note.encrypted && note.hasTodo
        case .today: return includesDate(of: note, now: now, granularity: .day)
        case .thisWeek: return includesDate(of: note, now: now, granularity: .weekOfYear)
        case .thisMonth: return includesDate(of: note, now: now, granularity: .month)
        case .thisYear: return includesDate(of: note, now: now, granularity: .year)
        case .locked: return note.encrypted
        case .pinned: return note.pinned
        case .tag(let tag): return note.tags.contains { $0.caseInsensitiveCompare(tag) == .orderedSame || $0.lowercased().hasPrefix(tag.lowercased()+"/") }
        default: return false
        }
    }

    private func includesDate(of note: Note, now: Date, granularity: Calendar.Component) -> Bool {
        var calendar = Calendar(identifier: .iso8601)
        calendar.timeZone = .current
        return [note.created, note.modified].contains { calendar.isDate($0, equalTo: now, toGranularity: granularity) }
    }
}

enum Markdown {
    static let highlightPattern = #"==(?:\{(green|red|blue|yellow|purple)\})?([^=\n]+)=="#

    static func lines(_ source: String) -> [String] {
        source.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: .newlines)
    }

    enum Link: Equatable {
        case note(String)
        case web(URL)
        case heading(String)

        var url: URL {
            let scheme, key, value: String
            switch self {
            case .web(let url): return url
            case .note(let title): (scheme, key, value) = ("boarnote-note", "title", title)
            case .heading(let anchor): (scheme, key, value) = ("boarnote-heading", "anchor", anchor)
            }
            var components = URLComponents()
            components.scheme = scheme
            components.host = "open"
            components.queryItems = [URLQueryItem(name: key, value: value)]
            return components.url!
        }
    }

    static func headingAnchor(_ title: String) -> String {
        let source = NSMutableString(string: title)
        for span in links(in: title).reversed() {
            if case .note = span.target {
                source.replaceCharacters(in: span.source, with: source.substring(with: span.label))
            }
        }
        let visible = (source as String).replacingOccurrences(of: highlightPattern, with: "$2", options: .regularExpression)
        let rich = try? AttributedString(markdown: visible, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))
        var anchor = ""
        for scalar in (rich.map { String($0.characters) } ?? visible).lowercased().unicodeScalars {
            if scalar.properties.isAlphabetic || scalar.properties.numericType != nil || scalar == "_" || scalar == "-" {
                anchor.unicodeScalars.append(scalar)
            } else if scalar.properties.isWhitespace && !anchor.hasSuffix("-") {
                anchor.append("-")
            }
        }
        return anchor.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
    }

    static func headingLink(_ destination: String) -> Link? {
        guard destination.hasPrefix("#"), destination.count > 1 else { return nil }
        let fragment = String(destination.dropFirst())
        return .heading(fragment.removingPercentEncoding ?? fragment)
    }

    struct LinkSpan {
        var source: NSRange
        var label: NSRange
        var target: Link
    }

    static func matches(_ pattern: String, in source: String) -> [NSTextCheckingResult] {
        let range = NSRange(source.startIndex..., in: source)
        return (try? NSRegularExpression(pattern: pattern))?.matches(in: source, range: range) ?? []
    }

    static func links(in source: String) -> [LinkSpan] {
        let text = source as NSString
        let code = matches(#"`[^`\n]+`"#, in: source).map(\.range)
        let pattern = #"\[\[([^|\]\n]+)(?:\|([^\]\n]+))?\]\]|(?<!!)\[([^\]\n]+)\]\(([^)\n]+)\)"#
        return matches(pattern, in: source).compactMap { match in
            guard !code.contains(where: { NSIntersectionRange($0, match.range).length > 0 }) else { return nil }
            if match.range(at: 1).location != NSNotFound {
                let title = text.substring(with: match.range(at: 1)).trimmingCharacters(in: .whitespaces)
                let label = match.range(at: 2).location == NSNotFound ? match.range(at: 1) : match.range(at: 2)
                return title.isEmpty ? nil : LinkSpan(source: match.range, label: label, target: .note(title))
            }
            let destination = text.substring(with: match.range(at: 4))
            if let heading = headingLink(destination) {
                return LinkSpan(source: match.range, label: match.range(at: 3), target: heading)
            }
            guard let url = URL(string: destination),
                  ["https", "http", "mailto", "boar"].contains(url.scheme?.lowercased() ?? "") else { return nil }
            return LinkSpan(source: match.range, label: match.range(at: 3), target: .web(url))
        }
    }

    private static func referenceKey(_ label: String) -> String {
        label.split(whereSeparator: \.isWhitespace).joined(separator: " ").lowercased()
    }

    static func referenceDefinition(_ source: String) -> (String, String)? {
        let pattern = #"^\[([^\^\[\]\n][^\[\]\n]*)\]:[ \t]*(<[^<>\n]+>|[^\s<>]+)(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'|\([^)\n]*\)))?[ \t]*$"#
        guard let match = matches(pattern, in: source).first else { return nil }
        let text = source as NSString
        let key = referenceKey(text.substring(with: match.range(at: 1)))
        guard !key.isEmpty else { return nil }
        let destination = text.substring(with: match.range(at: 2))
        return (key, destination.hasPrefix("<") ? String(destination.dropFirst().dropLast()) : destination)
    }

    static func referenceLinks(
        in source: String, definitions: [String: String], excluding ranges: [NSRange]
    ) -> [(NSRange, String)] {
        guard !definitions.isEmpty else { return [] }
        let text = source as NSString
        let pattern = #"(?<![!\[\\])\[([^\^\[\]\n][^\[\]\n]*)\](?:\[([^\[\]\n]*)\]|(?![\[(\]]))"#
        return matches(pattern, in: source).compactMap { match in
            guard !ranges.contains(where: { NSIntersectionRange($0, match.range).length > 0 }) else { return nil }
            let label = text.substring(with: match.range(at: 1))
            let reference = match.range(at: 2)
            let key = referenceKey(reference.length == 0 ? label : text.substring(with: reference))
            guard let destination = definitions[key] else { return nil }
            let target = headingLink(destination)?.url.absoluteString ?? destination
            return (match.range, "[\(label)](<\(target)>)")
        }
    }

    static func tags(in text: String) -> [String] {
        var fenced = false
        let prose = text.components(separatedBy: .newlines).filter { line in
            if line.trimmingCharacters(in: .whitespaces).hasPrefix("```") || line.trimmingCharacters(in: .whitespaces).hasPrefix("~~~") { fenced.toggle(); return false }
            return !fenced
        }.joined(separator: "\n").replacingOccurrences(of: "`[^`]*`", with: "", options: .regularExpression)
        let regex = try! NSRegularExpression(pattern: #"(?:^|\s)#([\p{L}\p{N}_-]+(?:/[\p{L}\p{N}_-]+)*)"#)
        let ns = prose as NSString
        return Array(Set(regex.matches(in: prose, range: NSRange(location: 0, length: ns.length)).map { ns.substring(with: $0.range(at: 1)) })).sorted()
    }
    static func images(in text: String) -> [String] {
        let regex = try! NSRegularExpression(pattern: #"!\[[^\]]*\]\(([^)]+)\)"#)
        let ns = text as NSString
        return regex.matches(in: text, range: NSRange(location: 0, length: ns.length)).map { ns.substring(with: $0.range(at: 1)) }
    }
}

struct MarkdownTable: Equatable {
    var rows: [[String]]
    var markers: [String]
    var source: Range<Int>

    static func parse(_ lines: [String], at start: Int) -> Self? {
        guard lines.indices.contains(start + 1), let header = cells(lines[start]),
              let markers = cells(lines[start + 1]), header.count == markers.count,
              markers.allSatisfy({ $0.range(of: #"^:?-{3,}:?$"#, options: .regularExpression) != nil }) else { return nil }
        var end = start + 2
        var rows = [header]
        let leadingPipe = lines[start].trimmingCharacters(in: .whitespaces).hasPrefix("|")
        while end < lines.count, !lines[end].trimmingCharacters(in: .whitespaces).isEmpty,
              !leadingPipe || lines[end].trimmingCharacters(in: .whitespaces).hasPrefix("|"),
              let row = cells(lines[end]), row.count == markers.count {
            rows.append(row)
            end += 1
        }
        return Self(rows: rows, markers: markers, source: start..<end)
    }

    private static func cells(_ line: String) -> [String]? {
        let splits = Markdown.matches(#"(?<!\\)\|"#, in: line).map(\.range)
        guard !splits.isEmpty else { return nil }
        let text = line as NSString
        let boundaries = [-1] + splits.map(\.location) + [text.length]
        var cells = zip(boundaries, boundaries.dropFirst()).map { start, end in
            text.substring(with: NSRange(location: start + 1, length: end - start - 1))
                .trimmingCharacters(in: .whitespaces).replacingOccurrences(of: #"\|"#, with: "|")
        }
        if cells.first == "", line.trimmingCharacters(in: .whitespaces).hasPrefix("|") { cells.removeFirst() }
        if cells.last == "", line.trimmingCharacters(in: .whitespaces).hasSuffix("|") { cells.removeLast() }
        return cells.isEmpty ? nil : cells
    }

    var markdown: [String] {
        let escaped = rows.map { $0.map { $0.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "|", with: #"\|"#) } }
        return ([escaped[0], markers] + escaped.dropFirst()).map { "| " + $0.joined(separator: " | ") + " |" }
    }
}
