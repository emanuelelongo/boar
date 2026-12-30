import Foundation
import CloudKit
import AuthenticationServices
import CryptoKit
import Security
import Observation
import UIKit

private struct CloudItem: Decodable, Sendable { let id: String; let name: String; var modified: Date? }
private struct RemoteNote: Codable { var version = 1; var note: Note }
private struct RemoteDeletion: Codable { var version = 1; var id: String; var modified: Date }

enum CloudProvider: String, CaseIterable, Identifiable {
    case dropbox = "Dropbox"
    case s3 = "S3-compatible storage"
    case iCloud = "iCloud"
    var id: Self { self }
}

struct S3Settings: Codable, Sendable {
    var endpoint = ""
    var region = "us-east-1"
    var bucket = ""
    var prefix = "boarnote"
    var path_style = true
}

struct S3Keys: Codable, Sendable {
    var access = ""
    var secret = ""
}

private struct ICloudLocation: Codable, Sendable {
    let workspace: String
    let owner: String
}

private struct ICloudEntry: Decodable {
    let id: String
    let name: String
    let workspace: String
    let owner: String
}

private struct CloudCredentials: Codable, Sendable {
    let provider: String
    var access: String? = nil
    var app_key: String? = nil
    var dropboxFolder: String? = nil
    var settings: S3Settings? = nil
    var keys: S3Keys? = nil
    var iCloudAccount: String? = nil
    var iCloudLocation: ICloudLocation? = nil

    var cloudProvider: CloudProvider {
        switch provider {
        case "s3": .s3
        case "icloud": .iCloud
        default: .dropbox
        }
    }
}

struct CloudWorkspaceCatalog {
    private(set) var entries: [Workspace]
    fileprivate let credentials: CloudCredentials
    fileprivate var iCloudLocations: [String: ICloudLocation] = [:]

    func canDelete(_ workspace: Workspace) -> Bool {
        credentials.cloudProvider == .iCloud && iCloudLocations[workspace.id]?.owner.isEmpty == true
    }

    mutating func remove(_ workspace: Workspace) {
        entries.removeAll { $0.id == workspace.id }
        iCloudLocations.removeValue(forKey: workspace.id)
    }

    #if targetEnvironment(simulator)
    static var deletionTestCatalog: Self {
        let owned = Workspace.standard
        let shared = Workspace(id: "0123456789abcdef0123456789abcdef", name: "Shared project")
        return Self(entries: [owned, shared], credentials: CloudCredentials(provider: "icloud"),
                    iCloudLocations: [owned.id: ICloudLocation(workspace: owned.id, owner: ""),
                                      shared.id: ICloudLocation(workspace: shared.id, owner: "another-account")])
    }
    #endif
}

private struct CloudRequest: Encodable, Sendable {
    let credentials: CloudCredentials
    let action: String
    let folder: String
    let name: String
    let existing: String?
}

struct CloudFailure: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

@Observable @MainActor
final class CloudSync: NSObject, ASWebAuthenticationPresentationContextProviding {
    private(set) var connected = false
    private(set) var provider = CloudProvider.dropbox
    var busy = false
    var hasSyncError = false
    var message = "Not connected"
    var lastSync: Date? {
        didSet { UserDefaults.standard.set(lastSync, forKey: lastSyncKey) }
    }
    private var saved: CloudCredentials?
    private var accessToken: (value: String, expires: Date)?
    private var metadataCache: [String: Data] = [:]
    private var pendingAuthorization: ASWebAuthenticationSession?
    private var publishedWorkspace = false
    private var folders: (notes: String, tombstones: String, assets: String)?
    private let appKey = "59qh3xe6m24i4i0"
    var dropboxFolder: String? { saved?.dropboxFolder }
    var canManageICloudShare: Bool { connected && provider == .iCloud && (saved?.iCloudLocation?.owner.isEmpty ?? true) }
    private let service: String
    private let workspaceID: String
    private var lastSyncKey: String { "workspace.\(workspaceID).lastSync" }
    private var keychainQuery: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
         kSecAttrAccount as String: "credentials"]
    }

    init(workspaceID: String) {
        self.workspaceID = workspaceID
        service = workspaceID == Workspace.defaultID ? "app.boarnote.ios.cloud" : "app.boarnote.ios.cloud." + workspaceID
        super.init()
        lastSync = UserDefaults.standard.object(forKey: lastSyncKey) as? Date
        restoreCredentials()
    }

    func restoreCredentials() {
        guard saved == nil, !busy else { return }
        #if targetEnvironment(simulator)
        if CommandLine.arguments.contains("--ui-test"), CommandLine.arguments.contains("--ui-test-sync-error") {
            hasSyncError = workspaceID == Workspace.defaultID
            message = hasSyncError ? "Network unavailable" : "Not connected"
            return
        }
        #endif
        var query = keychainQuery
        query[kSecReturnData as String] = true
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecSuccess,
           let data = item as? Data, let credentials = try? JSONDecoder().decode(CloudCredentials.self, from: data) {
            saved = credentials
            provider = credentials.cloudProvider
            connected = true
            hasSyncError = false
            message = ""
        } else if status != errSecItemNotFound {
            hasSyncError = true
            message = status == errSecSuccess
                ? "The saved cloud credentials could not be read."
                : "Keychain is unavailable (\(status)). Unlock the device and try again."
        }
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap { $0.windows }.first { $0.isKeyWindow } ?? ASPresentationAnchor()
    }

    func connect(_ provider: CloudProvider, s3: S3Settings, keys: S3Keys, dropboxFolder: String? = nil) async throws {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        let credentials: CloudCredentials
        switch provider {
        case .dropbox:
            let session = try await dropboxSession(folder: dropboxFolder)
            credentials = session.saved
            if let access = session.live.access { accessToken = (access, session.expires) }
        case .s3:
            credentials = CloudCredentials(provider: "s3", settings: s3, keys: keys)
            _ = try await cloud("check", credentials, name: workspaceID == Workspace.defaultID ? "" : workspaceID)
        case .iCloud:
            let account = String(decoding: try await iCloud("account"), as: UTF8.self)
            credentials = CloudCredentials(provider: "icloud", iCloudAccount: account,
                iCloudLocation: ICloudLocation(workspace: workspaceID, owner: ""))
            _ = try await cloud("create", credentials)
        }
        try persist(credentials)
    }

    private func persist(_ credentials: CloudCredentials) throws {
        let data = try JSONEncoder().encode(credentials)
        var record = keychainQuery
        record[kSecValueData as String] = data
        record[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(record as CFDictionary, nil)
        guard status == errSecSuccess || (status == errSecDuplicateItem &&
            SecItemUpdate(keychainQuery as CFDictionary, [kSecValueData as String: data] as CFDictionary) == errSecSuccess) else {
            throw CloudFailure(message: "Could not save your cloud credentials in Keychain.")
        }
        saved = credentials
        provider = credentials.cloudProvider
        connected = true
        hasSyncError = false
        message = ""
    }

    func discover(_ provider: CloudProvider, s3: S3Settings, keys: S3Keys, dropboxFolder: String? = nil,
                  invitation: String = "") async throws -> CloudWorkspaceCatalog {
        let saved: CloudCredentials
        let live: CloudCredentials
        switch provider {
        case .dropbox:
            let session = try await dropboxSession(folder: dropboxFolder)
            saved = session.saved
            live = session.live
        case .s3:
            saved = CloudCredentials(provider: "s3", settings: s3, keys: keys)
            live = saved
        case .iCloud:
            let account = String(decoding: try await iCloud("account"), as: UTF8.self)
            let invitation = invitation.trimmingCharacters(in: .whitespacesAndNewlines)
            if !invitation.isEmpty { _ = try await iCloud("accept", account: account, name: invitation) }
            let bytes = try await iCloud("catalog", account: account)
            let found = try JSONDecoder().decode([ICloudEntry].self, from: bytes)
            var locations: [String: ICloudLocation] = [:]
            var entries: [Workspace] = []
            for entry in found where Workspace.validID(entry.id) && Workspace.validID(entry.workspace) {
                guard locations[entry.id] == nil, !entry.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                locations[entry.id] = ICloudLocation(workspace: entry.workspace, owner: entry.owner)
                entries.append(Workspace(id: entry.id, name: entry.name))
            }
            entries.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            return CloudWorkspaceCatalog(entries: entries,
                credentials: CloudCredentials(provider: "icloud", iCloudAccount: account), iCloudLocations: locations)
        }
        let root = try await catalogRoot(live)
        let action = provider == .dropbox ? "list_optional" : "list"
        let files = try LibraryCoding.decoder().decode([CloudItem].self, from: try await cloud(action, live, folder: root))
        let suffix = ".workspace.json"
        var entries: [Workspace] = []
        for file in files where file.name.hasSuffix(suffix) {
            let id = String(file.name.dropLast(suffix.count))
            guard Workspace.validID(id) else { continue }
            let bytes = try await cloud("download", live, name: file.id)
            guard let workspace = try? JSONDecoder().decode(Workspace.self, from: bytes),
                  workspace.id == id, !workspace.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
            entries.append(workspace)
        }
        entries.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        return CloudWorkspaceCatalog(entries: entries, credentials: saved)
    }

    func link(_ catalog: CloudWorkspaceCatalog) async throws {
        guard !busy else { throw CloudFailure(message: "Wait for synchronization to finish.") }
        busy = true
        defer { busy = false }
        if catalog.credentials.provider == "s3" {
            _ = try await cloud("check", catalog.credentials, name: workspaceID == Workspace.defaultID ? "" : workspaceID)
        }
        var credentials = catalog.credentials
        if credentials.provider == "icloud" {
            guard let location = catalog.iCloudLocations[workspaceID] else {
                throw CloudFailure(message: "This iCloud workspace is unavailable.")
            }
            credentials.iCloudLocation = location
            _ = try await cloud("prepare", credentials)
        }
        try persist(credentials)
    }

    func deleteFromICloud(_ workspace: Workspace, catalog: CloudWorkspaceCatalog) async throws -> String? {
        guard catalog.canDelete(workspace), let location = catalog.iCloudLocations[workspace.id],
              let account = catalog.credentials.iCloudAccount, !account.isEmpty else {
            throw CloudFailure(message: "Only the iCloud workspace owner can delete it.")
        }
        guard !busy else { throw CloudFailure(message: "Wait for synchronization to finish.") }
        busy = true
        defer { busy = false }
        _ = try await iCloud("delete_workspace", account: account, location: location)
        if connected, saved?.iCloudAccount == account, let linked = saved?.iCloudLocation,
           linked.owner.isEmpty, linked.workspace == location.workspace, !disconnect() {
            return "Deleted from iCloud. Could not disconnect the local copy."
        }
        return nil
    }

    func share(_ workspace: Workspace) async throws -> CKShare {
        guard canManageICloudShare, let account = saved?.iCloudAccount, lastSync != nil else {
            throw CloudFailure(message: "Sync this iCloud workspace before sharing it.")
        }
        busy = true
        defer { busy = false }
        let remoteWorkspace = saved?.iCloudLocation?.workspace ?? workspace.id
        return try await withCheckedThrowingContinuation { continuation in
            BoarCloudShare(account, remoteWorkspace, workspace.name) { share, error in
                if let share { continuation.resume(returning: share) }
                else { continuation.resume(throwing: error ?? CloudFailure(message: "Could not open iCloud sharing.")) }
            }
        }
    }

    private func iCloud(_ action: String, account: String = "", location: ICloudLocation? = nil, folder: String = "",
                        name: String = "", existing: String? = nil, bytes: Data = Data()) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            BoarCloudRequest([
                "action": action, "account": account, "workspace": location?.workspace ?? "", "owner": location?.owner ?? "",
                "folder": folder, "name": name, "existing": existing ?? ""
            ], bytes) { data, error in
                if let data { continuation.resume(returning: data) }
                else { continuation.resume(throwing: error ?? CloudFailure(message: "The iCloud request ended unexpectedly.")) }
            }
        }
    }

    private func catalogRoot(_ credentials: CloudCredentials) async throws -> String {
        if credentials.provider == "dropbox" { return "\(credentials.dropboxFolder ?? "")/BoarNote/workspaces" }
        let root = String(decoding: try await cloud("folder", credentials, name: "BoarNote"), as: UTF8.self)
        return root + "/workspaces"
    }

    @discardableResult
    func disconnect() -> Bool {
        let status = SecItemDelete(keychainQuery as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            hasSyncError = true
            message = "Could not remove your cloud credentials from Keychain."
            return false
        }
        saved = nil
        accessToken = nil
        folders = nil
        publishedWorkspace = false
        metadataCache.removeAll()
        lastSync = nil
        connected = false
        hasSyncError = false
        message = "Disconnected."
        return true
    }

    private func dropboxSession(folder: String?) async throws -> (saved: CloudCredentials, live: CloudCredentials, expires: Date) {
        let key: String
        if let folder {
            guard folder.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("/") else {
                throw CloudFailure(message: "Enter a Dropbox folder path such as /Shared/Team.")
            }
            guard let configured = Bundle.main.object(forInfoDictionaryKey: "BoarNoteDropboxFullAppKey") as? String,
                  !configured.isEmpty, configured.utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0) }) else {
                throw CloudFailure(message: "Full Dropbox is not configured in this build.")
            }
            key = configured
        } else {
            key = appKey
        }
        let token = try await authorizeDropbox(appKey: key)
        var live = CloudCredentials(provider: "dropbox", access: token.access, app_key: key)
        if let folder {
            live.dropboxFolder = String(decoding: try await cloud("check_folder", live, folder: folder), as: UTF8.self)
        }
        var saved = live
        saved.access = token.refresh
        return (saved, live, Date().addingTimeInterval(max(0, token.expires - 60)))
    }

    private func authorizeDropbox(appKey: String) async throws -> (access: String, refresh: String, expires: TimeInterval) {
        guard pendingAuthorization == nil else { throw CloudFailure(message: "Dropbox sign-in is already in progress.") }
        let scheme = "db-\(appKey)"
        let redirect = "\(scheme)://2/token"
        let verifier = UUID().uuidString + UUID().uuidString
        let state = UUID().uuidString
        let challenge = Data(SHA256.hash(data: Data(verifier.utf8))).base64URLEncodedString()
        var url = URLComponents(string: "https://www.dropbox.com/oauth2/authorize")!
        let parameters = ["client_id": appKey, "redirect_uri": redirect, "response_type": "code",
                          "token_access_type": "offline", "state": state, "code_challenge": challenge,
                          "code_challenge_method": "S256"]
        url.queryItems = parameters.map { URLQueryItem(name: $0.key, value: $0.value) }
        defer { pendingAuthorization = nil }
        let callback: URL = try await withCheckedThrowingContinuation { continuation in
            let session = ASWebAuthenticationSession(url: url.url!, callbackURLScheme: scheme) { callback, error in
                if let callback { continuation.resume(returning: callback) }
                else { continuation.resume(throwing: error ?? CloudFailure(message: "Dropbox sign-in was cancelled.")) }
            }
            session.presentationContextProvider = self
            pendingAuthorization = session
            if !session.start() { continuation.resume(throwing: CloudFailure(message: "Could not open Dropbox sign-in.")) }
        }
        let values = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard values.first(where: { $0.name == "state" })?.value == state,
              let code = values.first(where: { $0.name == "code" })?.value else {
            throw CloudFailure(message: "Dropbox did not authorize this sign-in.")
        }
        var form = URLComponents()
        form.queryItems = ["grant_type": "authorization_code", "code": code, "client_id": appKey,
                           "code_verifier": verifier, "redirect_uri": redirect].map { URLQueryItem(name: $0.key, value: $0.value) }
        var request = URLRequest(url: URL(string: "https://api.dropboxapi.com/oauth2/token")!)
        request.httpMethod = "POST"
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        request.httpBody = form.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B").data(using: .utf8)
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let token = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let access = token["access_token"] as? String, let refresh = token["refresh_token"] as? String else {
            throw CloudFailure(message: "Dropbox did not return offline credentials.")
        }
        return (access, refresh, (token["expires_in"] as? NSNumber)?.doubleValue ?? 3600)
    }

    private nonisolated func cloud(_ action: String, _ credentials: CloudCredentials, folder: String = "",
                       name: String = "", existing: String? = nil, bytes: Data = Data()) async throws -> Data {
        if credentials.provider == "icloud" {
            guard let account = credentials.iCloudAccount, let location = credentials.iCloudLocation else {
                throw CloudFailure(message: "Reconnect this workspace to iCloud.")
            }
            return try await iCloud(action, account: account, location: location, folder: folder,
                                    name: name, existing: existing, bytes: bytes)
        }
        let request = CloudRequest(credentials: credentials, action: action, folder: folder, name: name, existing: existing)
        return try await Task.detached {
            let input = String(decoding: try JSONEncoder().encode(request), as: UTF8.self)
            var output = Data()
            let error = withUnsafeMutablePointer(to: &output) { context in
                bytes.withUnsafeBytes { bytes in
                    boarnote_cloud_request(input, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, { context, bytes, count in
                        context.assumingMemoryBound(to: Data.self).pointee = Data(bytes: bytes, count: count)
                    }, context)
                }
            }
            if let error {
                defer { boarnote_backup_free_error(error) }
                throw CloudFailure(message: String(cString: error))
            }
            return output
        }.value
    }

    private func readRecords<T: Decodable>(
        _ type: T.Type, files: [CloudItem], credentials: CloudCredentials,
        read: (CloudItem, T) throws -> Void
    ) async throws {
        for start in stride(from: 0, to: files.count, by: 4) {
            let batch = files[start..<min(start + 4, files.count)]
            let missing = batch.filter { metadataCache[$0.id] == nil }
            let downloads = await withTaskGroup(of: (String, Result<Data, Error>).self) { group in
                for id in Set(missing.map(\.id)) {
                    group.addTask {
                        do { return (id, .success(try await self.cloud("download", credentials, name: id))) }
                        catch { return (id, .failure(error)) }
                    }
                }
                var results: [String: Result<Data, Error>] = [:]
                for await (id, result) in group { results[id] = result }
                return results
            }
            for file in batch {
                guard let data = try metadataCache[file.id] ?? downloads[file.id]?.get() else {
                    throw CloudFailure(message: "A cloud record could not be loaded.")
                }
                let value = try LibraryCoding.decoder().decode(type, from: data)
                metadataCache[file.id] = data
                try read(file, value)
            }
        }
    }

    @discardableResult
    private func upload(_ credentials: CloudCredentials, _ data: Data, name: String, folder: String, existing: CloudItem?) async throws -> String {
        let revision = try await cloud("upload", credentials, folder: folder, name: name, existing: existing?.id, bytes: data)
        return String(decoding: revision, as: UTF8.self)
    }

    func invalidateConnection() { accessToken = nil; folders = nil; publishedWorkspace = false }

    func synchronize(_ local: LibraryFile, workspace: Workspace, directory: URL, cleanup: [AttachmentCleanup],
                     stillEligible: (AttachmentCleanup) -> Bool) async throws -> LibraryFile {
        let start = ProcessInfo.processInfo.systemUptime
        var previous = start
        let trace = ProcessInfo.processInfo.environment["BOARNOTE_SYNC_TIMING"] != nil
        func timing(_ label: String) {
            let now = ProcessInfo.processInfo.systemUptime
            if trace { print("Sync \(label): \(Int((now - previous) * 1000)) ms (\(Int((now - start) * 1000)) ms total)") }
            previous = now
        }
        guard var live = saved else { throw CloudFailure(message: "Connect a cloud provider first.") }
        if live.provider == "dropbox" {
            if let token = accessToken, token.expires > Date() {
                live.access = token.value
            } else {
                let data = try await cloud("refresh", live)
                let token = String(decoding: data, as: UTF8.self)
                live.access = token
                accessToken = (token, Date().addingTimeInterval(300))
            }
        }
        let credentials = live
        timing("authentication")
        @Sendable func folder(_ name: String, _ parent: String) async throws -> String {
            String(decoding: try await cloud("folder", credentials, folder: parent, name: name), as: UTF8.self)
        }
        let notesFolder: String, deletedFolder: String, assetsFolder: String
        if credentials.provider == "icloud" {
            _ = try await cloud("prepare", credentials)
            (notesFolder, deletedFolder, assetsFolder) = ("notes", "tombstones", "assets")
        } else if let folders {
            (notesFolder, deletedFolder, assetsFolder) = folders
        } else {
            var root = try await folder("BoarNote", credentials.dropboxFolder ?? "")
            if workspaceID != Workspace.defaultID {
                root = try await folder("workspaces", root)
                root = try await folder(workspaceID, root)
            }
            let parent = root
            async let notes = folder("notes", parent)
            async let tombstones = folder("tombstones", parent)
            async let assets = folder("assets", parent)
            (notesFolder, deletedFolder, assetsFolder) = try await (notes, tombstones, assets)
            folders = (notesFolder, deletedFolder, assetsFolder)
        }
        timing("folders")
        @Sendable func list(_ folder: String) async throws -> [CloudItem] {
            try LibraryCoding.decoder().decode([CloudItem].self, from: try await cloud("list", credentials, folder: folder))
        }
        async let notes = list(notesFolder)
        async let deletions = list(deletedFolder)
        async let assetFiles = list(assetsFolder)
        let (noteFiles, deletedFiles, assets) = try await (notes, deletions, assetFiles)
        func safeID(_ id: String) -> String {
            String(id.map { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") ? $0 : "_" })
        }
        timing("listing")
        let recordIDs = Set((noteFiles + deletedFiles).map(\.id))
        metadataCache = metadataCache.filter { recordIDs.contains($0.key) }
        var remote = LibraryFile(notes:[])
        var noteItems: [String:CloudItem] = [:], deletedItems: [String:CloudItem] = [:]
        var previousNotes: [String:Note] = [:]
        try await readRecords(RemoteNote.self, files: noteFiles.filter { $0.name.hasSuffix(".json") && $0.name != "manifest.json" }, credentials: credentials) { file, value in
            guard value.version == 1, noteItems[value.note.id] == nil else { throw CloudFailure(message: "The cloud library contains an unsupported or duplicate note.") }
            remote.notes.append(value.note); noteItems[value.note.id] = file
            previousNotes[value.note.id] = value.note
        }
        try await readRecords(RemoteDeletion.self, files: deletedFiles.filter { $0.name.hasSuffix(".json") }, credentials: credentials) { file, value in
            guard value.version == 1, deletedItems[value.id] == nil else { throw CloudFailure(message: "The cloud library contains an unsupported or duplicate deletion.") }
            remote.deleted.append(.init(id:value.id,modified:value.modified)); deletedItems[value.id] = file
        }
        timing("record downloads")
        var merged = LibraryCoding.merge(remote,into:local)
        // Save downloaded content before attempting any cloud writes.
        try LibraryCoding.encoder().encode(merged).write(to:directory.appendingPathComponent("sync-recovery.json"),options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])
        let now = Date()
        for request in cleanup where stillEligible(request) {
            guard let index = merged.notes.firstIndex(where: { $0.id == request.owner && $0.modified == request.revision && !$0.trashed }) else { continue }
            for path in request.paths where NoteAttachments.owner(of: path) == request.owner {
                let note = merged.notes[index]
                guard let since = note.attachments[path]?.orphanedAt, now.timeIntervalSince(since) >= 86_400,
                      note.encrypted || !note.body.contains(path) else { continue }
                merged.notes[index].attachments.removeValue(forKey: path)
                merged.deleted.append(DeletedNote(id: path, modified: LibraryCoding.timestamp()))
            }
        }
        timing("merge")
        let previousDeletions = Dictionary(uniqueKeysWithValues: remote.deleted.map { ($0.id, $0) })
        for tomb in merged.deleted {
            if previousDeletions[tomb.id] == tomb { continue }
            let data = try LibraryCoding.encoder().encode(RemoteDeletion(id: tomb.id, modified: tomb.modified))
            let suffix = NoteAttachments.owner(of: tomb.id) == nil ? ".json" : ".asset.json"
            let revision = try await upload(credentials, data, name: safeID(tomb.id) + suffix, folder: deletedFolder, existing: deletedItems[tomb.id])
            metadataCache[revision] = data
        }
        let retired = Set(merged.deleted.map(\.id))
        let isRetired: (String) -> Bool = { path in
            guard let owner = NoteAttachments.owner(of: path) else { return false }
            return retired.contains(path) || retired.contains(owner)
        }
        for asset in assets {
            let path = asset.name.replacingOccurrences(of:"__",with:"/")
            guard !path.hasPrefix("/"), !path.split(separator:"/",omittingEmptySubsequences:false).contains(where: { $0 == ".." || $0 == "." || $0.isEmpty }), !path.contains("\\") else { continue }
            if isRetired("assets/" + path) {
                _ = try await cloud("delete", credentials, name: asset.id)
                continue
            }
            let destination = directory.appendingPathComponent("assets", isDirectory: true).appendingPathComponent(path).standardizedFileURL
            guard destination.path.hasPrefix(directory.appendingPathComponent("assets").path+"/") else { continue }
            if !FileManager.default.fileExists(atPath:destination.path) {
                try FileManager.default.createDirectory(at:destination.deletingLastPathComponent(),withIntermediateDirectories:true)
                try await cloud("download", credentials, name: asset.id).write(to:destination,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])
            }
        }
        let localAssets = directory.appendingPathComponent("assets").resolvingSymlinksInPath().standardizedFileURL
        let remoteAssetNames = Set(assets.map(\.name))
        if let files = FileManager.default.enumerator(at: localAssets, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey], options: [.skipsHiddenFiles]) {
            let paths = files.allObjects.compactMap { $0 as? URL }
            for file in paths {
                let properties = try file.resourceValues(forKeys:[.isRegularFileKey,.isSymbolicLinkKey])
                guard properties.isRegularFile == true, properties.isSymbolicLink != true else { continue }
                let path = file.resolvingSymlinksInPath().standardizedFileURL.path
                guard path.hasPrefix(localAssets.path + "/") else { continue }
                let relative = String(path.dropFirst(localAssets.path.count + 1))
                if isRetired("assets/" + relative) {
                    try NoteAttachments.remove("assets/" + relative, in: directory)
                    continue
                }
                let name = relative.replacingOccurrences(of:"/",with:"__")
                if !remoteAssetNames.contains(name) {
                    try await upload(credentials, Data(contentsOf:file),name:name,folder:assetsFolder,existing:nil)
                }
            }
        }
        timing("attachments and deletions")
        // Publish note revisions only after their attachments are available.
        for note in merged.notes {
            if previousNotes[note.id] == note { continue }
            let data = try LibraryCoding.encoder().encode(RemoteNote(note: note))
            let revision = try await upload(credentials, data, name: safeID(note.id) + ".json", folder: notesFolder, existing: noteItems[note.id])
            metadataCache[revision] = data
        }
        if !publishedWorkspace {
            if credentials.provider == "icloud" {
                if credentials.iCloudLocation?.owner.isEmpty == true {
                    _ = try await cloud("publish", credentials, name: workspace.name)
                }
            } else {
                let root = try await catalogRoot(credentials)
                if credentials.provider == "dropbox" {
                    _ = try await folder("workspaces", "\(credentials.dropboxFolder ?? "")/BoarNote")
                }
                let name = workspace.id + ".workspace.json"
                let descriptors = try await list(root)
                if !descriptors.contains(where: { $0.name.caseInsensitiveCompare(name) == .orderedSame }) {
                    try await upload(credentials, JSONEncoder().encode(workspace), name: name, folder: root, existing: nil)
                }
            }
            publishedWorkspace = true
        }
        timing("note uploads")
        return merged
    }
}

@Observable @MainActor
final class ICloudInvitation {
    static let shared = ICloudInvitation()
    var result: Result<Void, Error>?

    func accept(_ metadata: CKShare.Metadata) {
        BoarCloudAccept(metadata) { _, error in
            Task { @MainActor in
                self.result = error.map { .failure($0) } ?? .success(())
            }
        }
    }
}

final class ICloudAppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, configurationForConnecting session: UISceneSession,
                     options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let config = UISceneConfiguration(name: nil, sessionRole: session.role)
        config.delegateClass = ICloudSceneDelegate.self
        return config
    }
}

final class ICloudSceneDelegate: NSObject, UIWindowSceneDelegate {
    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        if let metadata = options.cloudKitShareMetadata { ICloudInvitation.shared.accept(metadata) }
    }

    func windowScene(_ windowScene: UIWindowScene, userDidAcceptCloudKitShareWith metadata: CKShare.Metadata) {
        ICloudInvitation.shared.accept(metadata)
    }
}

private extension Data {
    func base64URLEncodedString() -> String {
        base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }
}
