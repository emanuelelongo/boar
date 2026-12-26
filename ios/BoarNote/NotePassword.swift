import CryptoKit
import Foundation
import Security
import SwiftUI

struct UnlockedNote {
    var body: String
    var cipher: String
    private let salt: Data
    private let key: SymmetricKey

    enum PasswordError: LocalizedError {
        case damaged, key, wrongPassword

        var errorDescription: String? {
            switch self {
            case .damaged: "This note’s password data is damaged."
            case .key: "Could not derive a note encryption key."
            case .wrongPassword: "That password does not open this note."
            }
        }
    }

    init(password: String, body: String, existing: String?) throws {
        if let existing {
            let parts = existing.split(separator: ".", omittingEmptySubsequences: false)
            guard parts.count == 3, let salt = Data(base64Encoded: String(parts[0])), salt.count >= 8,
                  let nonce = Data(base64Encoded: String(parts[1])), nonce.count == 12,
                  let payload = Data(base64Encoded: String(parts[2])), payload.count >= 16,
                  let box = try? AES.GCM.SealedBox(combined: nonce + payload) else { throw PasswordError.damaged }
            let key = try Self.derive(password, salt: salt)
            guard let opened = try? AES.GCM.open(box, using: key),
                  let text = String(data: opened, encoding: .utf8) else { throw PasswordError.wrongPassword }
            self.body = text
            self.cipher = existing
            self.key = key
            self.salt = salt
        } else {
            var salt = [UInt8](repeating: 0, count: 16)
            guard SecRandomCopyBytes(kSecRandomDefault, salt.count, &salt) == errSecSuccess else { throw PasswordError.key }
            self.salt = Data(salt)
            self.key = try Self.derive(password, salt: self.salt)
            self.body = body
            self.cipher = ""
            try seal(body)
        }
    }

    mutating func seal(_ body: String) throws {
        let box = try AES.GCM.seal(Data(body.utf8), using: key)
        cipher = [salt, Data(box.nonce), box.ciphertext + box.tag].map { $0.base64EncodedString() }.joined(separator: ".")
        self.body = body
    }

    private static func derive(_ password: String, salt: Data) throws -> SymmetricKey {
        guard !password.isEmpty else { throw PasswordError.key }
        let bytes = Array(password.utf8)
        var key = [UInt8](repeating: 0, count: 32)
        let success = salt.withUnsafeBytes { buffer in
            guard let address = buffer.bindMemory(to: UInt8.self).baseAddress else { return false }
            return boarnote_derive_note_key(bytes, bytes.count, address, salt.count, &key)
        }
        guard success else { throw PasswordError.key }
        return SymmetricKey(data: key)
    }
}

struct NotePasswordView: View {
    let store: LibraryStore
    let note: Note
    let unlocked: (UnlockedNote?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var password = ""
    @State private var confirmation = ""
    @State private var message: String?
    @State private var task: Task<Void, Never>?

    var body: some View {
        NavigationStack {
            Form {
                SecureField("Password", text: $password)
                if !note.encrypted {
                    SecureField("Confirm password", text: $confirmation)
                    Text("The password protects the note text. Attachments are stored separately.").font(.footnote).foregroundStyle(.secondary)
                }
                if let message { Text(message).foregroundStyle(.red) }
                if task != nil { ProgressView() }
            }
            .navigationTitle(note.encrypted ? "Unlock note" : "Encrypt note").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(note.encrypted ? "Unlock" : "Encrypt") { submit() }
                        .disabled(password.isEmpty || (!note.encrypted && password != confirmation) || task != nil)
                }
            }
            .onDisappear { task?.cancel(); password = ""; confirmation = "" }
        }
    }

    private func submit() {
        let password = password
        task = Task {
            defer { task = nil }
            do {
                let result = try await Task.detached {
                    try UnlockedNote(password: password, body: note.body, existing: note.cipher)
                }.value
                guard !Task.isCancelled, store.note(note.id) == note else {
                    if !Task.isCancelled { message = "This note changed. Close this sheet and try again." }
                    return
                }
                if note.encrypted {
                    unlocked(result)
                } else {
                    store.writeEncrypted(result, to: note.id)
                    store.flush()
                    unlocked(nil)
                }
                dismiss()
            } catch {
                if !Task.isCancelled { message = error.localizedDescription }
            }
        }
    }
}
