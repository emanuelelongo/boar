import Foundation
import Observation
import UIKit
import UniformTypeIdentifiers
import SwiftUI

@Observable @MainActor
final class LibraryStore {
    private(set) var library = LibraryFile(notes: [])
    var errorMessage: String?
    var loadFailed = false
    let workspace: Workspace
    let drive: CloudSync
    private var removed = false
    private var automaticSyncKey: String { "workspace.\(workspace.id).automaticSync" }
    var automaticSync: Bool {
        didSet { UserDefaults.standard.set(automaticSync, forKey: automaticSyncKey) }
    }
    var collection: NoteCollection = .notes
    var search = ""
    var selectedID: String?
    var requestedNoteLink: URL?
    var editingNoteID: String?
    private var attachmentCleanup: [String: AttachmentCleanup] = [:]
    private var syncPending = false
    private var pendingSave: Task<Void, Never>?
    let directory: URL
    private let file: URL
    private let demo: Bool

    init(workspace: Workspace = .standard) {
        self.workspace = workspace
        drive = CloudSync(workspaceID: workspace.id)
        automaticSync = UserDefaults.standard.object(forKey: "workspace.\(workspace.id).automaticSync") as? Bool ?? true
        demo = ProcessInfo.processInfo.arguments.contains("--demo")
        let test = CommandLine.arguments.contains("--ui-test")
        if test && CommandLine.arguments.contains("--ui-test-workspace-busy") { drive.busy = true }
        let root = demo ? URL.temporaryDirectory.appendingPathComponent("BoarNote-Demo", isDirectory: true) : URL.documentsDirectory.appendingPathComponent(test ? "BoarNote-UITests" : "BoarNote", isDirectory: true)
        directory = workspace.isDefault ? root : root.appendingPathComponent("workspaces", isDirectory: true).appendingPathComponent(workspace.id, isDirectory: true)
        file = directory.appendingPathComponent("library.json")
        do {
            if demo {
                try installWelcomeImage()
                library = LibraryFile(notes: [.welcome])
            }
            else if FileManager.default.fileExists(atPath: file.path) {
                library = try LibraryCoding.decoder().decode(LibraryFile.self, from: Data(contentsOf: file))
            } else {
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                if workspace.isDefault {
                    try installWelcomeImage()
                    library = LibraryFile(notes: [.welcome])
                }
                try save()
            }
        } catch { loadFailed = true; errorMessage = "Your library could not be opened. It has not been overwritten. \(error.localizedDescription)" }
        if !loadFailed { removeAttachmentFiles(library.deleted.map(\.id).filter { NoteAttachments.owner(of: $0) != nil }) }
    }
    func finishEditing() throws {
        pendingSave?.cancel()
        if !loadFailed { try save() }
    }

    func removeFromDevice() throws {
        guard !workspace.isDefault, !drive.busy else { throw CloudFailure(message: "This workspace cannot be removed right now.") }
        pendingSave?.cancel()
        if drive.connected && !drive.disconnect() { throw CloudFailure(message: drive.message) }
        if FileManager.default.fileExists(atPath: directory.path) { try FileManager.default.removeItem(at: directory) }
        removed = true
        UserDefaults.standard.removeObject(forKey: automaticSyncKey)
    }

    var notes: [Note] {
        library.notes.filter { collection.includes($0) && (search.isEmpty || (!$0.encrypted && $0.body.localizedStandardContains(search)) || $0.title.localizedStandardContains(search)) }
            .sorted { $0.pinned != $1.pinned ? $0.pinned : $0.modified > $1.modified }
    }
    var tags: [String] {
        let tags = library.notes.filter { !$0.trashed && !$0.archived }.flatMap(\.tags)
        return Array(Set(tags.flatMap { tag in
            let parts = tag.split(separator: "/")
            return (1...parts.count).map { parts.prefix($0).joined(separator: "/") }
        })).sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }
    func syncNow() async {
        guard !removed, !loadFailed, !demo, !CommandLine.arguments.contains("--ui-test") else { return }
        drive.restoreCredentials()
        guard drive.connected else { return }
        syncPending = true
        guard !drive.busy else { return }
        drive.busy = true
        // The view that requested a sync can disappear when the workspace changes.
        await Task {
            defer { drive.busy = false }
            repeat {
                syncPending = false
                await performSync()
            } while syncPending
        }.value
    }

    private func performSync() async {
        let recovery = directory.appendingPathComponent("sync-recovery.json")
        func recoverDownloads() throws {
            if let data = try? Data(contentsOf: recovery),
               let downloaded = try? LibraryCoding.decoder().decode(LibraryFile.self, from: data) {
                library = LibraryCoding.merge(downloaded, into: library)
                try save()
            }
        }
        let cleanup = Array(attachmentCleanup.values)
        func stillEligible(_ request: AttachmentCleanup) -> Bool {
            guard let note = note(request.owner), !note.trashed else { return false }
            return note.modified == request.revision
        }
        do {
            try recoverDownloads()
            try save()
            let merged = try await drive.synchronize(library, workspace: workspace, directory: directory, cleanup: cleanup, stillEligible: stillEligible)
            library = LibraryCoding.merge(merged, into: library)
            for request in cleanup where attachmentCleanup[request.owner]?.revision == request.revision {
                attachmentCleanup.removeValue(forKey: request.owner)
            }
            try save()
            try? FileManager.default.removeItem(at: recovery)
            drive.lastSync = Date()
            drive.message = ""
            drive.hasSyncError = false
        } catch {
            drive.invalidateConnection()
            try? recoverDownloads()
            drive.hasSyncError = true
            drive.message = error.localizedDescription
        }
    }
    func note(_ id: String) -> Note? { library.notes.first { $0.id == id } }
    func followLink(_ link: Markdown.Link) {
        switch link {
        case .heading: break
        case .web(let url):
            if url.scheme?.lowercased() == "boar" {
                requestedNoteLink = url
            } else {
                UIApplication.shared.open(url)
            }
        case .note(let title):
            let candidates = [title, title.split(separator: "/").last.map(String.init) ?? title]
            for candidate in candidates {
                let found = library.notes.filter { !$0.trashed && $0.title.caseInsensitiveCompare(candidate) == .orderedSame }
                if found.count == 1 { selectedID = found[0].id; return }
                if !found.isEmpty { break }
            }
            errorMessage = "Could not find a unique note named \(title)."
        }
    }

    @discardableResult func create() -> String {
        var note = Note()
        if case .tag(let tag) = collection { note.body = "\n\n#\(tag)" }
        library.notes.append(note)
        collection = .notes; search = ""; editingNoteID = note.id; selectedID = note.id; scheduleSave()
        return note.id
    }
    func update(_ id: String, _ change: (inout Note) -> Void) {
        guard !loadFailed, let i = library.notes.firstIndex(where: { $0.id == id }) else { return }
        change(&library.notes[i]); library.notes[i].modified = LibraryCoding.timestamp(after: library.notes[i].modified); scheduleSave()
    }
    func setTrashed(_ ids: Set<String>, _ trashed: Bool) {
        update(ids) { note in
            guard note.trashed != trashed else { return false }
            note.trashed = trashed
            return true
        }
    }
    func update(_ ids: Set<String>, _ change: (inout Note) -> Bool) {
        guard !loadFailed else { return }
        var changed = false
        for index in library.notes.indices where ids.contains(library.notes[index].id) {
            guard change(&library.notes[index]) else { continue }
            library.notes[index].modified = LibraryCoding.timestamp(after: library.notes[index].modified)
            changed = true
        }
        if changed { scheduleSave() }
    }
    func writeEncrypted(_ protected: UnlockedNote, to id: String) {
        let metadata = Note(body: protected.body)
        update(id) {
            NoteAttachments.resetRestored(&$0.attachments, body: protected.body, now: LibraryCoding.timestamp())
            $0.lockedTitle = metadata.title
            $0.lockedTags = metadata.tags
            $0.cipher = protected.cipher
            $0.encrypted = true
            $0.body = ""
        }
    }
    func setBody(_ id: String, _ body: String) {
        guard let note = note(id), !note.encrypted, !note.isReadOnly, note.body != body else { return }
        update(id) {
            $0.body = body
            NoteAttachments.resetRestored(&$0.attachments, body: body, now: LibraryCoding.timestamp())
        }
    }
    func duplicate(_ id: String) -> String? {
        guard var note = note(id), !note.encrypted else { return nil }
        let original = note
        note.id = UUID().uuidString.lowercased()
        note.attachments = [:]
        do {
            for path in original.attachments.keys where NoteAttachments.owner(of: path) == id && original.body.contains(path) {
                let ext = path.hasSuffix(".excalidraw.png") ? "excalidraw.png" : URL(fileURLWithPath: path).pathExtension
                let newPath = "assets/\(note.id)/\(UUID().uuidString.lowercased()).\(ext)"
                let destination = directory.appendingPathComponent(newPath)
                try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
                guard let source = try NoteAttachments.checkedURL(path, in: directory) else {
                    throw CocoaError(.fileNoSuchFile)
                }
                let values = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
                guard values.isRegularFile == true, values.isSymbolicLink != true else {
                    throw CocoaError(.fileReadInvalidFileName)
                }
                try FileManager.default.copyItem(at: source, to: destination)
                note.attachments[newPath] = NoteAttachment()
                note.body = note.body.replacingOccurrences(of: path, with: newPath)
            }
        } catch {
            removeAttachmentFiles(Array(note.attachments.keys))
            errorMessage = "Could not duplicate attachments: \(error.localizedDescription)"
            return nil
        }
        note.created = LibraryCoding.timestamp(); note.modified = note.created
        note.trashed = false; note.archived = false; note.readOnly = false
        library.notes.append(note); scheduleSave(); return note.id
    }

    func checkAttachments(_ id: String, unlocked: UnlockedNote? = nil) {
        guard let note = note(id), !note.trashed, !note.attachments.isEmpty else { return }
        guard !note.encrypted || (unlocked != nil && unlocked?.cipher == note.cipher) else { return }
        let body = note.encrypted ? (unlocked?.body ?? "") : note.body
        let files = note.attachments
        let now = LibraryCoding.timestamp()
        Task {
            let (checked, expired) = await Task.detached {
                let checked = NoteAttachments.scan(files, owner: id, body: body, now: now)
                let expired = checked.compactMap { path, file in
                    file.orphanedAt.map { now.timeIntervalSince($0) >= 86_400 } == true ? path : nil
                }
                return (checked, expired)
            }.value
            guard let index = library.notes.firstIndex(where: { $0.id == id }),
                  library.notes[index].modified == note.modified, library.notes[index].cipher == note.cipher,
                  library.notes[index].attachments == files,
                  !library.notes[index].trashed else { return }
            library.notes[index].attachments = checked
            if checked != files { scheduleSave() }
            guard !expired.isEmpty else { return }
            if drive.connected {
                attachmentCleanup[id] = AttachmentCleanup(owner: id, revision: note.modified, paths: expired)
            } else {
                var next = library
                for path in expired { next.notes[index].attachments.removeValue(forKey: path) }
                retireAttachments(expired, in: &next)
                commitAttachmentDeletion(next, paths: expired)
            }
        }
    }

    @discardableResult func permanentlyDelete(_ id: String) -> Bool {
        permanentlyDelete([id])
    }
    @discardableResult func permanentlyDelete(_ ids: Set<String>) -> Bool {
        guard !loadFailed else { return false }
        let notes = library.notes.filter { $0.trashed && ids.contains($0.id) }
        guard !notes.isEmpty else { return true }
        let deletedIDs = Set(notes.map(\.id))
        var next = library
        next.notes.removeAll { deletedIDs.contains($0.id) }
        next.deleted.removeAll { deletedIDs.contains($0.id) }
        next.deleted.append(contentsOf: notes.map { DeletedNote(id: $0.id, modified: LibraryCoding.timestamp(after: $0.modified)) })
        let paths = notes.flatMap { note in note.attachments.keys.filter { NoteAttachments.owner(of: $0) == note.id } }
        retireAttachments(paths, in: &next)
        guard commitAttachmentDeletion(next, paths: paths) else { return false }
        if let selectedID, deletedIDs.contains(selectedID) { self.selectedID = nil }
        return true
    }

    private func retireAttachments(_ paths: [String], in snapshot: inout LibraryFile) {
        let now = LibraryCoding.timestamp()
        let paths = Set(paths)
        snapshot.deleted.removeAll { paths.contains($0.id) }
        snapshot.deleted.append(contentsOf: paths.map { DeletedNote(id: $0, modified: now) })
    }

    @discardableResult private func commitAttachmentDeletion(_ snapshot: LibraryFile, paths: [String]) -> Bool {
        do {
            try save(snapshot)
            library = snapshot
            removeAttachmentFiles(paths)
            return true
        } catch {
            errorMessage = "Could not save the deletion: \(error.localizedDescription)"
            return false
        }
    }

    private func removeAttachmentFiles(_ paths: [String]) {
        guard !paths.isEmpty else { return }
        let root = directory
        Task {
            do {
                try await Task.detached { for path in paths { try NoteAttachments.remove(path, in: root) } }.value
            } catch { errorMessage = "Could not remove attachments: \(error.localizedDescription)" }
        }
    }
    func emptyTrash() { permanentlyDelete(Set(library.notes.filter(\.trashed).map(\.id))) }
    func scheduleSave() {
        pendingSave?.cancel()
        pendingSave = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(350)) } catch { return }
            self?.flush()
        }
    }
    func flush() {
        pendingSave?.cancel()
        guard !loadFailed else { return }
        do { try save() } catch { errorMessage = "Your changes are still in memory, but could not be saved: \(error.localizedDescription)" }
    }
    func restoreWelcome() {
        guard workspace.isDefault, !loadFailed else { return }
        do { try installWelcomeImage() }
        catch {
            errorMessage = "Could not restore the welcome image: \(error.localizedDescription)"
            return
        }
        var welcome = Note.welcome
        if let existing = note(welcome.id) {
            welcome.created = existing.created
            welcome.modified = existing.modified
            welcome.attachments = NoteAttachments.scan(existing.attachments, owner: welcome.id,
                                                       body: welcome.body, now: LibraryCoding.timestamp())
        }
        let deletion = library.deleted.first { $0.id == welcome.id }?.modified ?? .distantPast
        welcome.modified = LibraryCoding.timestamp(after: max(welcome.modified, deletion))
        library.notes.removeAll { $0.id == welcome.id }
        library.deleted.removeAll { $0.id == welcome.id }
        library.notes.append(welcome)
        collection = .notes
        search = ""
        selectedID = welcome.id
        flush()
    }
    private func installWelcomeImage() throws {
        let destination = directory.appendingPathComponent("assets/boarnote-welcome.png")
        guard !FileManager.default.fileExists(atPath: destination.path) else { return }
        guard let source = Bundle.main.url(forResource: "icon_256x256", withExtension: "png") else {
            throw CocoaError(.fileNoSuchFile)
        }
        try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(contentsOf: source).write(to: destination, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
    private func save(_ snapshot: LibraryFile? = nil) throws {
        guard !demo, !removed else { return }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try LibraryCoding.encoder().encode(snapshot ?? library).write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
    func importFiles(_ urls: [URL]) {
        for url in urls {
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            do {
                switch url.pathExtension.lowercased() {
                case "zip":
                    try restoreBackup(url)
                case "md", "markdown", "txt":
                    var body = String(decoding: try Data(contentsOf: url), as: UTF8.self)
                    if !body.hasPrefix("#") { body = "# \(url.deletingPathExtension().lastPathComponent)\n\n" + body }
                    library.notes.append(Note(body: body))
                    scheduleSave()
                case "html", "htm":
                    var note = Note(body: try String(contentsOf: url, encoding: .utf8))
                    note.htmlFilename = url.deletingPathExtension().lastPathComponent
                    note.importedHTML = true
                    library.notes.append(note)
                    scheduleSave()
                default:
                    throw BackupError(message: "Choose an HTML, Markdown or text file, or a Boar Note ZIP backup.")
                }
                collection = .notes
            } catch { errorMessage = "Could not import \(url.lastPathComponent): \(error.localizedDescription)" }
        }
    }
    private func restoreBackup(_ url: URL) throws {
        guard !loadFailed else { throw BackupError(message: "The local library could not be opened.") }
        let stage = try BackupDocument.makeStage()
        defer { try? FileManager.default.removeItem(at: stage) }
        try BackupError.check(boarnote_backup_unpack(url.path, stage.path))
        let data = try Data(contentsOf: stage.appendingPathComponent("library.json"))
        if try LibraryCoding.decoder().decode(WorkspaceBackupMetadata.self, from: data).workspace != nil {
            throw BackupError(message: "Use Import Workspace in workspace settings for this backup.")
        }
        let imported = try LibraryCoding.decoder().decode(LibraryFile.self, from: data)
        let merged = LibraryCoding.merge(imported, into: library)
        try BackupError.check(boarnote_backup_install(stage.path, directory.path))
        try save(merged)
        library = merged
        removeAttachmentFiles(merged.deleted.map(\.id).filter { NoteAttachments.owner(of: $0) != nil })
        if let selectedID, note(selectedID) == nil { self.selectedID = nil }
    }
    func addImage(_ image: UIImage, to id: String) throws -> String {
        let path = try saveImage(image, to: id)
        update(id) { $0.body += "\n\n![Image](\(path))\n" }
        return path
    }

    func syncAfterAttachmentInsertion() {
        guard automaticSync else { return }
        Task { await syncNow() }
    }

    func saveImage(_ image: UIImage, to id: String, asPNG: Bool = false) throws -> String {
        guard !loadFailed, let note = note(id), !note.encrypted, !note.isReadOnly, !note.trashed else {
            throw NoteImageError.noteUnavailable
        }
        guard let data = asPNG ? image.pngData() : image.jpegData(compressionQuality: 0.9) else {
            throw NoteImageError.unreadable
        }
        let ext = asPNG ? "png" : "jpg"
        let path = "assets/\(id)/\(UUID().uuidString.lowercased()).\(ext)"
        guard NoteAttachments.owner(of: path) == id else { throw NoteImageError.noteUnavailable }
        let target = directory.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: target, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        update(id) { $0.attachments[path] = NoteAttachment() }
        return path
    }
    func attachment(_ path: String) -> URL? {
        guard !path.hasPrefix("/"), !path.contains("://") else { return nil }
        let url = directory.appendingPathComponent(path).standardizedFileURL
        guard url.path.hasPrefix(directory.standardizedFileURL.path + "/") else { return nil }
        return url
    }

    func canAddFiles(to note: Note) -> Bool {
        !loadFailed && !removed && note.canEditUnencryptedBody
            && DrawingPreview.standalonePath(in: note.body, noteID: note.id) == nil
    }

    func attachFile(_ source: URL, to id: String) async throws {
        guard let note = note(id), canAddFiles(to: note) else {
            throw CloudFailure(message: "This note can no longer accept files.")
        }
        let name = source.lastPathComponent
        let ext = source.pathExtension.lowercased()
        let suffix = !ext.isEmpty && ext.utf8.count <= 32 && ext.allSatisfy {
            $0.isASCII && ($0.isLetter || $0.isNumber)
        } ? ext : "bin"
        let path = "assets/\(id)/\(UUID().uuidString.lowercased()).\(suffix)"
        guard NoteAttachments.owner(of: path) == id else { throw LibraryError.invalidAttachment }
        let root = directory
        try await Task.detached {
            let access = source.startAccessingSecurityScopedResource()
            defer { if access { source.stopAccessingSecurityScopedResource() } }
            let values = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
            guard values.isRegularFile == true, values.isSymbolicLink != true
            else { throw CloudFailure(message: "Choose an individual file.") }
            let target = root.appendingPathComponent(path)
            _ = try NoteAttachments.checkedURL(path, in: root)
            try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
            guard let checked = try NoteAttachments.checkedURL(path, in: root) else { throw LibraryError.invalidAttachment }
            let temporary = checked.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).tmp")
            defer { try? FileManager.default.removeItem(at: temporary) }
            try FileManager.default.copyItem(at: source, to: temporary)
            try FileManager.default.moveItem(at: temporary, to: checked)
        }.value
        guard let current = self.note(id), canAddFiles(to: current) else {
            try? NoteAttachments.remove(path, in: root)
            throw CloudFailure(message: "This note can no longer accept files.")
        }
        let label = name.components(separatedBy: .newlines).joined(separator: " ")
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "[", with: "\\[")
            .replacingOccurrences(of: "]", with: "\\]")
        update(id) {
            $0.body += "\n\n[\(label)](\(path))\n"
            $0.attachments[path] = NoteAttachment()
        }
        syncAfterAttachmentInsertion()
    }
}

enum NoteImageError: LocalizedError {
    case noteUnavailable, unreadable
    var errorDescription: String? {
        switch self {
        case .noteUnavailable: "This note can no longer accept images."
        case .unreadable: "The selected photo could not be read."
        }
    }
}

private struct BackupError: LocalizedError {
    let message: String
    var errorDescription: String? { message }

    static func check(_ error: UnsafeMutablePointer<CChar>?) throws {
        guard let error else { return }
        defer { boarnote_backup_free_error(error) }
        throw BackupError(message: String(cString: error))
    }
}

final class BackupDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.zip] }
    private let archive: URL

    init(library: LibraryFile, directory: URL, workspace: Workspace? = nil) throws {
        let stage = try Self.makeStage()
        do {
            let json = stage.appendingPathComponent("library.json")
            let url = stage.appendingPathComponent("Boar Note Backup.zip")
            var snapshot = library
            for index in snapshot.notes.indices where snapshot.notes[index].encrypted {
                snapshot.notes[index].body = ""
            }
            try LibraryCoding.encoder().encode(WorkspaceBackupSnapshot(library: snapshot, workspace: workspace))
                .write(to: json, options: [.completeFileProtectionUntilFirstUserAuthentication])
            try BackupError.check(boarnote_backup_write(url.path, json.path, directory.path))
            archive = url
        } catch {
            try? FileManager.default.removeItem(at: stage)
            throw error
        }
    }

    init(configuration: ReadConfiguration) throws {
        let stage = try Self.makeStage()
        let url = stage.appendingPathComponent("Boar Note Backup.zip")
        do {
            try configuration.file.write(to: url, options: .atomic, originalContentsURL: nil)
            archive = url
        } catch {
            try? FileManager.default.removeItem(at: stage)
            throw error
        }
    }

    deinit {
        try? FileManager.default.removeItem(at: archive.deletingLastPathComponent())
    }

    static func makeStage() throws -> URL {
        let url = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        return url
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        try FileWrapper(url: archive, options: [])
    }
}


@Observable @MainActor
final class WorkspaceManager {
    private struct Registry: Codable {
        var active: String
        var entries: [Workspace]
    }

    private let key: String
    private(set) var entries: [Workspace]
    private(set) var store: LibraryStore
    private var libraries: [String: LibraryStore] = [:]
    private var syncingInactive = false
    func hasSyncError(in workspace: Workspace) -> Bool { libraries[workspace.id]?.drive.hasSyncError == true }

    init() {
        let test = CommandLine.arguments.contains("--ui-test")
        let demo = CommandLine.arguments.contains("--demo")
        let registryKey = test ? "workspaceRegistry.uiTest" : (demo ? "workspaceRegistry.demo" : "workspaceRegistry")
        key = registryKey
        if test && CommandLine.arguments.contains("--ui-test-reset") {
            UserDefaults.standard.removeObject(forKey: registryKey)
            try? FileManager.default.removeItem(at: URL.documentsDirectory.appendingPathComponent("BoarNote-UITests", isDirectory: true))
        }
        let saved = demo ? nil : UserDefaults.standard.data(forKey: registryKey).flatMap { try? JSONDecoder().decode(Registry.self, from: $0) }
        var ids: Set<String> = [Workspace.defaultID]
        let items: [Workspace] = [.standard] + (saved?.entries.filter { Workspace.validID($0.id) && ids.insert($0.id).inserted } ?? [])
        let active = items.first { $0.id == saved?.active } ?? .standard
        entries = items
        let initialStore = LibraryStore(workspace: active)
        store = initialStore
        libraries[active.id] = initialStore
    }

    func open(_ workspace: Workspace) throws {
        guard workspace.id != store.workspace.id else { return }
        try store.finishEditing()
        let destination = library(for: workspace)
        if !entries.contains(where: { $0.id == workspace.id }) { entries.append(workspace) }
        store = destination
        try persist()
    }

    func followNoteLink(_ url: URL) {
        guard let link = NoteLink(url) else { return }
        do {
            if let workspaceID = link.workspace {
                guard let workspace = entries.first(where: { $0.id == workspaceID }) else {
                    throw CloudFailure(message: "Workspace not found.")
                }
                try open(workspace)
            }
            guard let note = store.note(link.id) else { throw CloudFailure(message: "Note not found.") }
            store.collection = note.trashed ? .trash : (note.archived ? .archive : .notes)
            store.search = ""
            store.selectedID = note.id
        } catch {
            store.errorMessage = error.localizedDescription
        }
    }

    func add(name: String) throws {
        let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty else { throw CloudFailure(message: "Enter a workspace name.") }
        let workspace = Workspace(id: Workspace.newID(), name: title)
        try open(workspace)
    }

    func importWorkspace(_ url: URL) throws {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        let stage = try BackupDocument.makeStage()
        defer { try? FileManager.default.removeItem(at: stage) }
        try BackupError.check(boarnote_backup_unpack(url.path, stage.path))
        let libraryURL = stage.appendingPathComponent("library.json")
        let data = try Data(contentsOf: libraryURL)
        let decoder = LibraryCoding.decoder()
        guard let source = try decoder.decode(WorkspaceBackupMetadata.self, from: data).workspace else {
            throw BackupError(message: "Choose a workspace backup ZIP.")
        }
        let title = source.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard Workspace.validID(source.id), !title.isEmpty else {
            throw BackupError(message: "The backup has an invalid workspace identity.")
        }
        guard !entries.contains(where: {
            $0.id == source.id || $0.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == title.lowercased()
        }) else {
            throw BackupError(message: "Workspace “\(title)” already exists.")
        }
        let library = try decoder.decode(LibraryFile.self, from: data)
        try LibraryCoding.encoder().encode(library).write(to: libraryURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        let root = store.workspace.isDefault ? store.directory.appendingPathComponent("workspaces") : store.directory.deletingLastPathComponent()
        let workspace = Workspace(id: Workspace.newID(), name: title)
        let destination = root.appendingPathComponent(workspace.id)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try FileManager.default.moveItem(at: stage, to: destination)
        entries.append(workspace)
        do {
            try persist()
        } catch {
            entries.removeLast()
            try? FileManager.default.removeItem(at: destination)
            throw error
        }
    }

    func openFromCloud(_ workspace: Workspace, catalog: CloudWorkspaceCatalog) async throws {
        guard !entries.contains(where: { $0.id == workspace.id }) else {
            throw CloudFailure(message: "This workspace is already on this device. Use the workspace selector to open it.")
        }
        let destination = library(for: workspace)
        guard !destination.drive.connected else {
            throw CloudFailure(message: "This workspace is already linked on this device.")
        }
        try await destination.drive.link(catalog)
        destination.automaticSync = true
        try open(workspace)
    }

    func deleteFromICloud(_ workspace: Workspace, catalog: CloudWorkspaceCatalog) async throws -> String? {
        let drive: CloudSync
        if let local = entries.first(where: { $0.id == workspace.id }) {
            drive = library(for: local).drive
            drive.restoreCredentials()
        } else {
            drive = CloudSync(workspaceID: workspace.id)
        }
        return try await drive.deleteFromICloud(workspace, catalog: catalog)
    }

    func removeCurrent() throws {
        let id = store.workspace.id
        try store.removeFromDevice()
        entries.removeAll { $0.id == id }
        libraries.removeValue(forKey: id)
        store = library(for: .standard)
        try persist()
    }

    private func library(for workspace: Workspace) -> LibraryStore {
        if let library = libraries[workspace.id] { return library }
        let library = LibraryStore(workspace: workspace)
        libraries[workspace.id] = library
        return library
    }

    func syncInactiveWorkspaces() async {
        guard !syncingInactive, !CommandLine.arguments.contains("--demo"),
              !CommandLine.arguments.contains("--ui-test") else { return }
        syncingInactive = true
        defer { syncingInactive = false }
        for workspace in entries where workspace.id != store.workspace.id {
            if Task.isCancelled { return }
            let library = library(for: workspace)
            if library.automaticSync { await library.syncNow() }
        }
    }

    private func persist() throws {
        let registry = Registry(active: store.workspace.id, entries: entries)
        UserDefaults.standard.set(try JSONEncoder().encode(registry), forKey: key)
    }
}
