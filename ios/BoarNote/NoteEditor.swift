import SwiftUI
import UIKit
import PhotosUI
import QuickLook
import UniformTypeIdentifiers
import WebKit

private struct HTMLNoteView: UIViewRepresentable {
    let source: String
    let findRequest: Int

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        let view = WKWebView(frame: .zero, configuration: config)
        view.allowsLinkPreview = false
        view.isFindInteractionEnabled = true
        view.navigationDelegate = context.coordinator
        let coordinator = context.coordinator
        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "boarnote-html-note",
            encodedContentRuleList: #"""
                [
                    {"trigger":{"url-filter":".*"},"action":{"type":"block"}},
                    {"trigger":{"url-filter":"^about:"},"action":{"type":"ignore-previous-rules"}},
                    {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}}
                ]
                """#
        ) { [weak view, weak coordinator] rules, _ in
            Task { @MainActor in
                guard let view, let coordinator else { return }
                guard let rules else {
                    view.loadHTMLString("<p>The HTML reader could not start.</p>", baseURL: nil)
                    return
                }
                view.configuration.userContentController.add(rules)
                coordinator.ready = true
                coordinator.loadPage(in: view)
            }
        }
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        let coordinator = context.coordinator
        coordinator.source = source
        coordinator.loadPage(in: view)
        if coordinator.findRequest != findRequest {
            coordinator.findRequest = findRequest
            if findRequest > 0 { view.findInteraction?.presentFindNavigator(showingReplace: false) }
        }
    }

    final class Coordinator: NSObject, WKNavigationDelegate {
        var ready = false
        var source = ""
        var findRequest = 0
        private var loaded: String?

        func loadPage(in view: WKWebView) {
            guard ready, loaded != source else { return }
            loaded = source
            view.loadHTMLString(source, baseURL: nil)
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            decisionHandler(action.request.url?.scheme == "about" ? .allow : .cancel)
        }
    }
}

struct NoteDetailView: View {
    @Environment(\.notePalette) private var palette
    @Bindable var store: LibraryStore
    let id: String
    @AppStorage("fontSize") private var fontSize = 18.0
    @State private var focusOnAppear = false
    @State private var findRequest = 0
    @State private var titlePinned = false
    @State private var scrollToTopRequest = 0
    @AppStorage("keyboardTools") private var keyboardTools = MarkdownAccessoryView.defaults
    @State private var confirmDelete = false
    @State private var showPassword = false
    @State private var confirmUnprotect = false
    @State private var unlocked: UnlockedNote?
    @State private var drawingPreview: DrawingPreview?
    @State private var drawingFitRequest = 0
    @State private var showAttachments = false
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        Group {
            if let note = store.note(id) {
                let canRead = !note.encrypted || (unlocked != nil && unlocked?.cipher == note.cipher)
                let canEdit = canRead && !note.trashed && !note.isReadOnly
                let visibleBody = note.encrypted ? unlocked?.body ?? "" : note.body
                let canvasPath = canRead ? DrawingPreview.standalonePath(in: visibleBody, noteID: id) : nil
                let canvasURL = canvasPath.flatMap { path -> URL? in
                    guard !path.isEmpty, let url = store.attachment(path),
                          FileManager.default.fileExists(atPath: url.path) else { return nil }
                    return url
                }
                VStack(spacing: 0) {
                    if !canRead {
                        ContentUnavailableView {
                            Label("Locked note", systemImage: "lock")
                        } description: {
                            Text(note.trashed ? "Restore this note to unlock it." : "Enter this note’s password to open it.")
                        } actions: {
                            if !note.trashed {
                                Button("Unlock note") { showPassword = true }.buttonStyle(.borderedProminent)
                            }
                        }
                    } else if let canvasPath {
                        if let canvasURL, let image = UIImage(contentsOfFile: canvasURL.path) {
                            DrawingCanvas(image: image, fitRequest: drawingFitRequest,
                                          viewportKey: "drawingViewport.\(store.workspace.id).\(id)").id(canvasURL)
                        } else {
                            ContentUnavailableView(canvasPath.isEmpty ? "Empty drawing" : "Drawing not available",
                                                   systemImage: "scribble")
                        }
                    } else if note.htmlFilename != nil {
                        HTMLNoteView(source: visibleBody, findRequest: findRequest)
                    } else if canEdit {
                        MarkdownEditor(
                            text: Binding(get: { note.encrypted ? unlocked?.body ?? "" : store.note(id)?.body ?? "" }, set: writeBody),
                            titlePinned: $titlePinned, scrollToTopRequest: scrollToTopRequest,
                            fontSize: fontSize, focusOnAppear: focusOnAppear, findRequest: findRequest,
                            keyboardTools: keyboardTools, store: store, noteID: id,
                            allowsImageInsertion: !note.encrypted, followLink: { store.followLink($0) },
                            openDrawing: { drawingPreview = DrawingPreview(image: $0) }
                        )
                    } else {
                        MarkdownView(bodyText: visibleBody, store: store, fontSize: fontSize,
                                     titlePinned: $titlePinned, scrollToTopRequest: scrollToTopRequest,
                                     openDrawing: { drawingPreview = DrawingPreview(image: $0) })
                    }
                }
                .navigationTitle(canRead && (note.htmlFilename != nil || canvasPath != nil) ? note.title : "")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if canRead && note.htmlFilename == nil && titlePinned {
                        ToolbarItem(placement: .principal) {
                            Button {
                                scrollToTopRequest += 1
                            } label: {
                                Text(note.title)
                                    .font(.headline)
                                    .foregroundStyle(palette.text)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                    .frame(minHeight: 44)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("Sticky note title")
                            .accessibilityHint("Scroll to top")
                        }
                    }
                    ToolbarItemGroup(placement: .topBarTrailing) {
                        if let canvasURL {
                            Button("Fit drawing", systemImage: "arrow.down.right.and.arrow.up.left") { drawingFitRequest += 1 }
                                .labelStyle(.iconOnly)
                            ShareLink(item: canvasURL) { Image(systemName: "square.and.arrow.up") }.accessibilityLabel("Share drawing")
                        } else if canRead && !note.trashed && canvasPath == nil {
                            ShareLink(item: visibleBody, preview: SharePreview(note.title)) { Image(systemName: "square.and.arrow.up") }.accessibilityLabel("Share note")
                        }
                        Menu {
                            NoteActions(store: store, note: note)
                            if note.trashed {
                                Button("Delete permanently", systemImage: "trash", role: .destructive) { confirmDelete = true }
                            } else {
                                if canvasPath == nil && (canEdit || (canRead && note.htmlFilename != nil)) {
                                    Button("Find in note", systemImage: "magnifyingglass") { findRequest += 1 }
                                }
                                if note.encrypted && canRead {
                                    Button("Lock note", systemImage: "lock") { lock() }
                                    Button("Remove password", systemImage: "lock.open") { confirmUnprotect = true }
                                } else if !note.encrypted && canEdit {
                                    Button("Lock note", systemImage: "lock") { showPassword = true }
                                }
                                if canRead && (store.canAddFiles(to: note) || !note.attachmentLinks(in: visibleBody).isEmpty) {
                                    Button("Attachments", systemImage: "paperclip") { showAttachments = true }
                                }
                                Divider()
                                if note.htmlFilename == nil {
                                    Text("\(visibleBody.split(whereSeparator: \.isWhitespace).count) words")
                                }
                                if note.modified.timeIntervalSince1970 > 0 {
                                    Text("Edited \(note.modified.formatted(date: .abbreviated, time: .shortened))")
                                }
                            }
                        } label: { Image(systemName: "ellipsis.circle") }.accessibilityLabel("Note options")
                    }
                }
                .onChange(of: canEdit) { _, _ in titlePinned = false }
                .onAppear {
                    focusOnAppear = store.editingNoteID == id || (!note.encrypted && note.body.isEmpty) || CommandLine.arguments.contains("--focus-editor")
                    if store.editingNoteID == id { store.editingNoteID = nil }
                    store.checkAttachments(id, unlocked: unlocked)
                }
                .sheet(isPresented: $showPassword) {
                    NotePasswordView(store: store, note: note) {
                        unlocked = $0
                        store.checkAttachments(id, unlocked: $0)
                    }
                }
                .confirmationDialog("Remove this note’s password?", isPresented: $confirmUnprotect, titleVisibility: .visible) {
                    Button("Remove password", role: .destructive) {
                        guard let unlocked, note.cipher == unlocked.cipher else { return }
                        store.update(id) {
                            $0.body = unlocked.body
                            $0.encrypted = false
                            $0.cipher = nil
                            $0.lockedTitle = nil
                            $0.lockedTags = []
                        }
                        lock()
                        store.flush()
                    }
                } message: { Text("The note will be readable without a password on your synced devices.") }
                .confirmationDialog("Delete this note permanently?", isPresented: $confirmDelete, titleVisibility: .visible) {
                    Button("Delete permanently", role: .destructive) { if store.permanentlyDelete(id) { dismiss() } }
                }
            } else { ContentUnavailableView("Note unavailable", systemImage: "note.text", description: Text("This note may have been deleted on another device.")) }
        }.background(palette.paper)
            .fullScreenCover(item: $drawingPreview) { DrawingPreviewView(image: $0.image) }
            .sheet(isPresented: $showAttachments) {
                NoteAttachmentsView(store: store, noteID: id, unlocked: unlocked)
            }
            .onDisappear { store.checkAttachments(id, unlocked: unlocked); lock(); store.flush() }
            .onChange(of: scenePhase) { _, phase in if phase == .background { store.checkAttachments(id, unlocked: unlocked); lock(); store.flush() } }
    }

    private func lock() {
        if unlocked != nil {
            findRequest = 0
            titlePinned = false
            showAttachments = false
        }
        unlocked = nil
        showPassword = false
    }

    private func writeBody(_ body: String) {
        guard let note = store.note(id), !note.trashed, !note.isReadOnly else { return }
        guard note.encrypted else { store.setBody(id, body); return }
        guard var current = unlocked, current.cipher == note.cipher, current.body != body else { return }
        do {
            try current.seal(body)
            unlocked = current
            store.writeEncrypted(current, to: id)
        } catch { store.errorMessage = error.localizedDescription }
    }
}

private struct NoteAttachmentsView: View {
    let store: LibraryStore
    let noteID: String
    let unlocked: UnlockedNote?
    @Environment(\.dismiss) private var dismiss
    @State private var importing = false
    @State private var importingFile = false
    @State private var previewURL: URL?
    @State private var exportURL: URL?
    @State private var exporting = false
    @State private var error: String?

    private var files: [NoteAttachmentLink] {
        guard let note = store.note(noteID), !note.trashed else { return [] }
        if !note.encrypted { return note.attachmentLinks(in: note.body) }
        guard let unlocked, unlocked.cipher == note.cipher else { return [] }
        return note.attachmentLinks(in: unlocked.body)
    }

    var body: some View {
        NavigationStack {
            List {
                if files.isEmpty {
                    ContentUnavailableView("No attachments", systemImage: "paperclip")
                }
                ForEach(files) { file in
                    HStack {
                        Button { open(file) } label: {
                            Label(file.name, systemImage: "doc")
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.borderless)
                        Button("Save \(file.name) to Files", systemImage: "square.and.arrow.down") { export(file) }
                            .labelStyle(.iconOnly)
                            .buttonStyle(.borderless)
                            .frame(minWidth: 44, minHeight: 44)
                    }
                }
                if importingFile { ProgressView("Adding file…") }
            }
            .navigationTitle("Attachments")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
                if let note = store.note(noteID), store.canAddFiles(to: note) {
                    ToolbarItem(placement: .primaryAction) {
                        Button("Add file", systemImage: "plus") { importing = true }
                            .disabled(importingFile)
                    }
                }
            }
            .fileImporter(isPresented: $importing, allowedContentTypes: [.item]) { result in
                importingFile = true
                Task {
                    defer { importingFile = false }
                    do { try await store.attachFile(result.get(), to: noteID) }
                    catch { self.error = error.localizedDescription }
                }
            }
            .quickLookPreview($previewURL)
            .sheet(isPresented: $exporting, onDismiss: clearExport) {
                if let exportURL { AttachmentFileExporter(url: exportURL) { exporting = false } }
            }
            .alert("Attachment", isPresented: Binding(get: { error != nil }, set: { if !$0 { error = nil } })) {
                Button("OK", role: .cancel) {}
            } message: { Text(error ?? "") }
        }
    }

    private func localURL(_ file: NoteAttachmentLink) throws -> URL {
        guard files.contains(where: { $0.path == file.path })
        else { throw LibraryError.invalidAttachment }
        do { return try NoteAttachments.localFile(file.path, in: store.directory) }
        catch { throw CloudFailure(message: "This attachment is not available on this device.") }
    }

    private func open(_ file: NoteAttachmentLink) {
        do {
            let url = try localURL(file)
            guard QLPreviewController.canPreview(url as NSURL)
            else { throw CloudFailure(message: "This file cannot be previewed. Use Save to Files to open it in another app.") }
            previewURL = url
        } catch { self.error = error.localizedDescription }
    }

    private func export(_ file: NoteAttachmentLink) {
        do {
            let source = try localURL(file)
            let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            let target = folder.appendingPathComponent(file.exportName)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            do { try FileManager.default.copyItem(at: source, to: target) }
            catch {
                try? FileManager.default.removeItem(at: folder)
                throw error
            }
            exportURL = target
            exporting = true
        } catch { self.error = error.localizedDescription }
    }

    private func clearExport() {
        if let exportURL { try? FileManager.default.removeItem(at: exportURL.deletingLastPathComponent()) }
        exportURL = nil
    }
}

private struct AttachmentFileExporter: UIViewControllerRepresentable {
    let url: URL
    let finish: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(finish: finish) }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ controller: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let finish: () -> Void
        init(finish: @escaping () -> Void) { self.finish = finish }
        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) { finish() }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { finish() }
    }
}

struct MarkdownEditor: UIViewRepresentable {
    @Environment(\.notePalette) private var palette
    @Binding var text: String
    @Binding var titlePinned: Bool
    let scrollToTopRequest: Int
    let fontSize: Double
    let focusOnAppear: Bool
    let findRequest: Int
    let keyboardTools: String
    let store: LibraryStore
    let noteID: String
    let allowsImageInsertion: Bool
    let followLink: (Markdown.Link) -> Void
    let openDrawing: (UIImage) -> Void
    func makeCoordinator() -> Coordinator { Coordinator(self) }
    func makeUIView(context: Context) -> MarkdownEditorContainer {
        let container = MarkdownEditorContainer()
        container.onLayout = { [weak coordinator = context.coordinator] in coordinator?.layoutBlocks() }
        context.coordinator.container = container
        let view = container.textView
        view.delegate = context.coordinator
        view.onPasteImage = { [weak coordinator = context.coordinator] image in
            coordinator?.pasteImage(image)
        }
        view.backgroundColor = palette.color(0)
        view.tintColor = UIColor(palette.accent)
        view.textContainerInset = UIEdgeInsets(top: 24, left: 26, bottom: 40, right: 22)
        // SwiftUI already places the editor inside the safe area.
        view.contentInsetAdjustmentBehavior = .never
        view.alwaysBounceVertical = true
        view.isFindInteractionEnabled = true
        view.keyboardDismissMode = .interactive
        view.adjustsFontForContentSizeCategory = true
        view.accessibilityLabel = "Note text"
        configureToolbar(container, coordinator: context.coordinator)
        let tap = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.followTappedLink(_:)))
        tap.delegate = context.coordinator
        view.addGestureRecognizer(tap)
        return container
    }
    func updateUIView(_ container: MarkdownEditorContainer, context: Context) {
        context.coordinator.container = container
        let view = container.textView
        view.allowsImagePaste = allowsImageInsertion
        context.coordinator.parent = self
        configureToolbar(container, coordinator: context.coordinator)
        view.backgroundColor = palette.color(0)
        view.tintColor = palette.color(3)
        guard view.markedTextRange == nil else { return }
        if view.text != text { let selected = view.selectedRange; view.text = text; view.selectedRange = NSRange(location: min(selected.location, (text as NSString).length), length: 0) }
        context.coordinator.style(view)
        context.coordinator.revealAddedImage(in: view)
        container.updateHeadingControl()
        context.coordinator.scrollToTopIfRequested(view)
        context.coordinator.focusIfNeeded(view)
        context.coordinator.findIfRequested(view)
    }
    private func configureToolbar(_ container: MarkdownEditorContainer, coordinator: Coordinator) {
        container.updateToolbar(keyboardTools, palette: palette, allowsImageInsertion: allowsImageInsertion) { [weak coordinator] in
            coordinator?.chooseImage()
        }
    }
    static func dismantleUIView(_ container: MarkdownEditorContainer, coordinator: Coordinator) {
        container.onLayout = nil
        container.textView.delegate = nil
        coordinator.container = nil
        coordinator.removeBlocks(except: [])
    }

    final class Coordinator: NSObject, UITextViewDelegate, UIGestureRecognizerDelegate, PHPickerViewControllerDelegate {
        var parent: MarkdownEditor
        weak var container: MarkdownEditorContainer?
        private var addedImagePath: String?

        func pasteImage(_ image: UIImage) {
            guard parent.allowsImageInsertion, let view = container?.textView else { return }
            do {
                let path = try parent.store.saveImage(image, to: parent.noteID, asPNG: true)
                view.insertText("\n\n![Image](\(path))\n\n")
                parent.store.syncAfterAttachmentInsertion()
            } catch {
                parent.store.errorMessage = "Could not paste the image: \(error.localizedDescription)"
            }
        }

        func chooseImage() {
            guard parent.allowsImageInsertion, let presenter = container?.hostingParent else { return }
            var configuration = PHPickerConfiguration()
            configuration.filter = .images
            let picker = PHPickerViewController(configuration: configuration)
            picker.delegate = self
            presenter.present(picker, animated: true)
        }

        func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            let noteID = parent.noteID
            let store = parent.store
            picker.dismiss(animated: true) {
                guard let provider = results.first?.itemProvider else { return }
                provider.loadObject(ofClass: UIImage.self) { [weak self] object, error in
                    Task { @MainActor in
                        do {
                            if let error { throw error }
                            guard let image = object as? UIImage else {
                                throw NoteImageError.unreadable
                            }
                            let path = try store.addImage(image, to: noteID)
                            store.syncAfterAttachmentInsertion()
                            if self?.parent.noteID == noteID { self?.addedImagePath = path }
                        } catch {
                            store.errorMessage = "Could not add the image: \(error.localizedDescription)"
                        }
                    }
                }
            }
        }

        func revealAddedImage(in view: UITextView) {
            guard let path = addedImagePath else { return }
            let match = (view.text as NSString).range(of: "![Image](\(path))", options: .backwards)
            guard match.location != NSNotFound else { return }
            addedImagePath = nil
            view.scrollRangeToVisible(NSRange(location: match.location, length: 1))
        }
        private var styledText: String?
        private var styledSize: Double?
        private var styledSelection: NSRange?
        private var styledPalette: NotePalette?
        private var styling = false
        private var didFocus = false
        private var pendingTouchSelection = false
        private var touchSelection: NSRange?
        private var lastFindRequest = 0
        private var lastScrollToTopRequest: Int
        private var titleBottom = CGFloat.infinity
        private var titlePinned = false
        private struct Overlay {
            let block: MarkdownBlock
            let rawTable: Bool
            let controller: UIHostingController<AnyView>
            var height: CGFloat
        }
        private var overlays: [Int: Overlay] = [:]
        private var entries: [(block: MarkdownBlock, range: NSRange)] = []
        private var parsedSource: [UInt16] = []
        private var rawTables: Set<Int> = []
        private var styledWidth: CGFloat = 0
        private var viewportHeight: CGFloat = 0
        private var focusedCell: (table: Int, row: Int)?

        func layoutBlocks() {
            guard let view = container?.textView, view.bounds.width > 0 else { return }
            style(view)
            positionBlocks(in: view)
            if viewportHeight != view.bounds.height {
                viewportHeight = view.bounds.height
                revealFocusedCell(in: view)
            }
        }

        private func focusCell(table: Int, row: Int?) {
            if let row {
                focusedCell = (table, row)
                if let view = container?.textView { revealFocusedCell(in: view) }
            } else if focusedCell?.table == table {
                focusedCell = nil
            }
        }

        private func revealFocusedCell(in view: UITextView) {
            guard let focusedCell, let overlay = overlays[focusedCell.table], !overlay.rawTable else { return }
            let top = overlay.controller.view.frame.minY + CGFloat(focusedCell.row + 1) * 48
            let bottom = top + 48
            let visible = view.bounds.height
            let delta = top < 0 ? top - 8 : max(0, bottom - visible + 8)
            guard delta != 0 else { return }
            let minY = -view.adjustedContentInset.top
            let maxY = max(minY, view.contentSize.height - visible + view.adjustedContentInset.bottom)
            view.contentOffset.y = min(maxY, max(minY, view.contentOffset.y + delta))
        }

        private func parseBlocks(_ view: UITextView, source: NSString) {
            let utf16 = Array(view.text.utf16)
            guard utf16 != parsedSource else { return }
            if !rawTables.isEmpty {
                let prefix = zip(parsedSource, utf16).prefix { $0 == $1 }.count
                let suffix = zip(parsedSource.dropFirst(prefix).reversed(), utf16.dropFirst(prefix).reversed())
                    .prefix { $0 == $1 }.count
                let oldEnd = parsedSource.count - suffix
                let delta = utf16.count - parsedSource.count
                rawTables = Set(rawTables.compactMap { anchor in
                    if anchor < prefix || (anchor == prefix && oldEnd > prefix) { return anchor }
                    if anchor >= oldEnd { return anchor + delta }
                    return nil
                })
            }
            parsedSource = utf16
            var starts = [0]
            while let start = starts.last, start < source.length {
                starts.append(NSMaxRange(source.lineRange(for: NSRange(location: start, length: 0))))
            }
            entries = MarkdownBlock.parse(view.text).compactMap { block in
                guard starts.indices.contains(block.id), starts.indices.contains(block.id + block.lineCount) else { return nil }
                let location = starts[block.id]
                return (block, NSRange(location: location, length: starts[block.id + block.lineCount] - location))
            }
        }

        private func syncBlocks(in view: UITextView, storage: NSTextStorage, source: NSString, refresh: Bool) {
            guard let container, let hostingParent = container.hostingParent else { styledWidth = 0; return }
            let width = view.bounds.width - view.textContainerInset.left - view.textContainerInset.right - 2 * view.textContainer.lineFragmentPadding
            guard width > 0 else { return }
            var shown: Set<Int> = []
            for (block, range) in entries {
                let rawTable = rawTables.contains(range.location)
                let render: Bool
                switch block.kind {
                case .table: render = true
                case .graphic, .callout, .image, .rule:
                    render = !isEditing(range, in: view)
                default: render = false
                }
                guard render else { continue }
                shown.insert(block.id)
                let height: CGFloat
                if let overlay = overlays[block.id], overlay.block == block, overlay.rawTable == rawTable, !refresh {
                    height = overlay.height
                } else {
                    let root = blockView(block, range: range, rawTable: rawTable)
                    let controller: UIHostingController<AnyView>
                    if let existing = overlays[block.id] {
                        controller = existing.controller
                        controller.rootView = root
                    } else {
                        controller = UIHostingController(rootView: root)
                        controller.safeAreaRegions = []
                        controller.view.backgroundColor = .clear
                        hostingParent.addChild(controller)
                        container.blockLayer.addSubview(controller.view)
                        controller.didMove(toParent: hostingParent)
                    }
                    if rawTable { height = 0 }
                    else if case .table(let table) = block.kind { height = CGFloat(table.rows.count + 1) * 48 }
                    else {
                        height = ceil(controller.sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude)).height)
                    }
                    overlays[block.id] = Overlay(block: block, rawTable: rawTable, controller: controller, height: height)
                }
                if rawTable { continue }
                let collapsed = NSMutableParagraphStyle()
                collapsed.minimumLineHeight = 1
                collapsed.maximumLineHeight = 1
                storage.setAttributes([.font: UIFont.systemFont(ofSize: 0.1), .foregroundColor: UIColor.clear,
                                       .paragraphStyle: collapsed], range: range)
                let space = NSMutableParagraphStyle()
                space.minimumLineHeight = max(height, 1)
                space.maximumLineHeight = max(height, 1)
                space.paragraphSpacing = 8
                let firstLine = source.lineRange(for: NSRange(location: range.location, length: 0))
                storage.addAttribute(.paragraphStyle, value: space, range: firstLine)
            }
            removeBlocks(except: shown)
        }

        func removeBlocks(except shown: Set<Int>) {
            for id in Set(overlays.keys).subtracting(shown) {
                guard let controller = overlays.removeValue(forKey: id)?.controller else { continue }
                if focusedCell?.table == id { focusedCell = nil }
                controller.willMove(toParent: nil)
                controller.view.removeFromSuperview()
                controller.removeFromParent()
            }
        }

        private func positionBlocks(in view: UITextView) {
            guard !overlays.isEmpty, view.bounds.width > 0 else { return }
            let layout = view.layoutManager
            let width = view.bounds.width - view.textContainerInset.left - view.textContainerInset.right - 2 * view.textContainer.lineFragmentPadding
            guard width > 0 else { return }
            layout.ensureLayout(for: view.textContainer)
            for (block, range) in entries {
                guard let overlay = overlays[block.id], range.location < view.textStorage.length else { continue }
                let glyph = layout.glyphIndexForCharacter(at: range.location)
                let line = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
                var origin = CGPoint(x: view.textContainerInset.left + view.textContainer.lineFragmentPadding,
                                     y: view.textContainerInset.top + line.minY - view.contentOffset.y)
                var size = CGSize(width: width, height: overlay.height)
                if overlay.rawTable {
                    size = CGSize(width: 44, height: 44)
                    origin.x += width - size.width
                    origin.y -= 8
                }
                overlay.controller.view.frame = CGRect(origin: origin, size: size)
                container?.blockLayer.bringSubviewToFront(overlay.controller.view)
            }
        }

        private func blockView(_ block: MarkdownBlock, range: NSRange, rawTable: Bool) -> AnyView {
            let size = parent.fontSize
            let palette = parent.palette
            let content: AnyView
            if case .table(let table) = block.kind {
                if rawTable {
                    content = AnyView(Menu {
                        Button("Show Table", systemImage: "tablecells") { [weak self] in self?.toggleTable(block.id) }
                    } label: {
                        Image(systemName: "ellipsis").font(.body.weight(.semibold))
                            .frame(width: 44, height: 44).background(palette.paper, in: Circle())
                    }.accessibilityLabel("Table options"))
                } else {
                    content = AnyView(InlineMarkdownTable(table: table, save: { [weak self] updated in
                        self?.replaceTable(block.id, expected: table, with: updated)
                    }, showSource: { [weak self] in self?.toggleTable(block.id) },
                    focusRow: { [weak self] row in self?.focusCell(table: block.id, row: row) }))
                }
            } else if case .graphic(let kind) = block.kind {
                if let image = MarkdownGraphic.image(block.text, kind: kind, dark: palette.dark, size: size) {
                    content = AnyView(Image(uiImage: image).resizable().aspectRatio(contentMode: .fit)
                        .frame(maxWidth: image.size.width).accessibilityLabel(kind == "mermaid" ? "Mermaid diagram" : "Mathematical formula"))
                } else {
                    content = AnyView(Text(block.text).font(.system(.footnote, design: .monospaced)))
                }
            } else {
                content = AnyView(MarkdownView(bodyText: "", store: parent.store, fontSize: size, embeddedBlock: block,
                                               openDrawing: parent.openDrawing)
                    .environment(\.openURL, OpenURLAction { [weak self] url in
                        guard let value = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first?.value else { return .systemAction }
                        switch url.scheme {
                        case "boarnote-note": self?.parent.followLink(.note(value))
                        case "boarnote-heading": self?.jumpToHeading(value)
                        default: return .systemAction
                        }
                        return .handled
                    }))
            }
            let interactive: AnyView
            if case .table = block.kind { interactive = content }
            else if case .image(let path) = block.kind, path.hasSuffix(".excalidraw.png") { interactive = content }
            else {
                interactive = AnyView(content.contentShape(Rectangle()).onTapGesture { [weak self] in
                    self?.placeCaret(at: range.location)
                })
            }
            return AnyView(interactive
                .frame(maxWidth: .infinity, alignment: .leading)
                .font(.system(size: size)).foregroundStyle(palette.text).tint(palette.links)
                .environment(\.notePalette, palette)
                .environment(\.colorScheme, palette.dark ? .dark : .light))
        }

        private func placeCaret(at offset: Int) {
            guard let view = container?.textView else { return }
            view.selectedRange = NSRange(location: min(offset, view.textStorage.length), length: 0)
            view.becomeFirstResponder()
            style(view)
            view.scrollRangeToVisible(view.selectedRange)
        }

        private func toggleTable(_ id: Int) {
            guard let view = container?.textView, let entry = entries.first(where: { $0.block.id == id }) else { return }
            let location = entry.range.location
            if rawTables.remove(location) != nil {
                if NSLocationInRange(view.selectedRange.location, entry.range) {
                    view.selectedRange = NSRange(location: NSMaxRange(entry.range), length: 0)
                }
            } else {
                if focusedCell?.table == id { focusedCell = nil }
                rawTables.insert(location)
                placeCaret(at: location)
            }
            styledSelection = nil
            style(view)
        }

        private func replaceTable(_ id: Int, expected: MarkdownTable, with new: MarkdownTable) {
            guard let view = container?.textView,
                  let entry = entries.first(where: { $0.block.id == id }),
                  case .table(let current) = entry.block.kind, current == expected else { return }
            let existing = (view.text as NSString).substring(with: entry.range)
            let trailing = existing.hasSuffix("\r\n") ? "\r\n" : existing.last.map { $0.isNewline ? String($0) : "" } ?? ""
            let replacement = new.markdown.joined(separator: existing.contains("\r\n") ? "\r\n" : "\n") + trailing
            guard existing != replacement else { return }
            replace(entry.range, in: view, with: replacement)
        }

        private func replace(_ source: NSRange, in view: UITextView, with text: String) {
            let selection = view.selectedRange
            let length = text.utf16.count
            func updated(_ position: Int) -> Int {
                if position < source.location { return position }
                if position >= NSMaxRange(source) { return position + length - source.length }
                return source.location + min(position - source.location, length)
            }
            // Editing a grid cell must leave its field as the first responder.
            view.textStorage.replaceCharacters(in: source, with: text)
            if selection.location != NSNotFound {
                let start = updated(selection.location)
                let end = updated(NSMaxRange(selection))
                view.selectedRange = NSRange(location: start, length: end - start)
            }
            textViewDidChange(view)
        }
        init(_ parent: MarkdownEditor) {
            self.parent = parent
            lastScrollToTopRequest = parent.scrollToTopRequest
        }

        func textViewDidChange(_ view: UITextView) {
            guard view.markedTextRange == nil else { return }
            parent.text = view.text
            style(view)
            container?.updateHeadingControl()
        }
        func textViewDidChangeSelection(_ textView: UITextView) {
            if pendingTouchSelection {
                touchSelection = textView.selectedRange
                pendingTouchSelection = false
            } else if touchSelection != textView.selectedRange {
                touchSelection = nil
            }
            style(textView)
            container?.updateHeadingControl()
        }
        func scrollViewDidScroll(_ scrollView: UIScrollView) {
            container?.updateHeadingControl()
            reportTitlePinning(in: scrollView)
            if let view = scrollView as? UITextView, !styling { positionBlocks(in: view) }
        }

        private func measureTitleBottom(in view: UITextView, source: NSString) {
            titleBottom = .infinity
            if let start = entries.first?.range.location, view.bounds.width > 0 {
                var end = start
                source.getLineStart(nil, end: nil, contentsEnd: &end, for: NSRange(location: start, length: 0))
                let layout = view.layoutManager
                let glyphs = layout.glyphRange(forCharacterRange: NSRange(location: start, length: end - start), actualCharacterRange: nil)
                titleBottom = layout.boundingRect(forGlyphRange: glyphs, in: view.textContainer).maxY + view.textContainerInset.top
            }
            reportTitlePinning(in: view)
        }

        private func reportTitlePinning(in view: UIScrollView) {
            let pinned = view.contentOffset.y >= titleBottom
            guard pinned != titlePinned else { return }
            titlePinned = pinned
            // TextKit can report scrolling while SwiftUI is updating the editor.
            DispatchQueue.main.async { [weak self] in
                guard let self, self.container != nil, self.parent.titlePinned != self.titlePinned else { return }
                self.parent.titlePinned = self.titlePinned
            }
        }

        func scrollToTopIfRequested(_ view: UITextView) {
            guard lastScrollToTopRequest != parent.scrollToTopRequest else { return }
            lastScrollToTopRequest = parent.scrollToTopRequest
            view.setContentOffset(CGPoint(x: view.contentOffset.x, y: -view.adjustedContentInset.top), animated: true)
        }
        func focusIfNeeded(_ view: UITextView) {
            guard parent.focusOnAppear, !didFocus else { return }
            didFocus = true
            DispatchQueue.main.async { [weak view] in view?.becomeFirstResponder() }
        }
        func findIfRequested(_ view: UITextView) {
            guard lastFindRequest != parent.findRequest else { return }
            lastFindRequest = parent.findRequest
            DispatchQueue.main.async { [weak view] in
                view?.findInteraction?.presentFindNavigator(showingReplace: false)
            }
        }

        private enum TapTarget {
            case link(Markdown.Link)
            case checkbox(NSRange)
            case footnote(String, Int, Bool)
        }
        private var targets: [(NSRange, TapTarget)] = []
        private var pendingTap: TapTarget?
        private var footnoteOrigins: [String: Int] = [:]

        private func jumpToHeading(_ anchor: String) {
            guard let view = container?.textView,
                  let target = entries.first(where: { $0.block.matchesHeading(anchor) }) else { return }
            view.scrollRangeToVisible(target.range)
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let view = gestureRecognizer.view as? UITextView else { return false }
            pendingTouchSelection = true
            let point = gestureRecognizer.location(in: view)
            let local = CGPoint(x: point.x - view.textContainerInset.left, y: point.y - view.textContainerInset.top)
            let layout = view.layoutManager
            pendingTap = targets.first { range, _ in
                let glyphs = layout.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
                var hit = false
                layout.enumerateEnclosingRects(forGlyphRange: glyphs, withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0),
                                               in: view.textContainer) { rect, stop in
                    if rect.insetBy(dx: -2, dy: -3).contains(local) { hit = true; stop.pointee = true }
                }
                return hit
            }?.1
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                self?.pendingTouchSelection = false
            }
            return pendingTap != nil
        }

        @objc func followTappedLink(_ gestureRecognizer: UITapGestureRecognizer) {
            guard let target = pendingTap, let view = gestureRecognizer.view as? UITextView else { return }
            pendingTap = nil
            pendingTouchSelection = false
            switch target {
            case .link(.heading(let anchor)): jumpToHeading(anchor)
            case .link(let link): parent.followLink(link)
            case .checkbox(let range):
                let checked = (view.text as NSString).substring(with: range).lowercased() == "x"
                replace(range, in: view, with: checked ? " " : "x")
            case .footnote(let label, let location, let isDefinition):
                let destination: Int?
                if isDefinition {
                    destination = footnoteOrigins[label] ?? targets.first { _, target in
                        if case .footnote(let key, _, false) = target { return key == label }
                        return false
                    }?.0.location
                } else {
                    destination = entries.first { entry in
                        if case .footnote(let key) = entry.block.kind { return key == label }
                        return false
                    }?.range.location
                    footnoteOrigins[label] = location
                }
                if let destination {
                    let range = NSRange(location: min(destination, view.textStorage.length), length: 0)
                    view.scrollRangeToVisible(range)
                }
            }
        }

        private func isEditing(_ range: NSRange, in view: UITextView) -> Bool {
            guard view.isFirstResponder else { return false }
            if touchSelection == view.selectedRange { return false }
            return view.selectedRange.length == 0 ? NSLocationInRange(view.selectedRange.location, range)
                : NSIntersectionRange(view.selectedRange, range).length > 0
        }

        func textViewDidBeginEditing(_ view: UITextView) {
            container?.showToolbar(true)
            container?.updateHeadingControl()
            styledSelection = nil
            style(view)
        }

        func textViewDidEndEditing(_ view: UITextView) {
            container?.showToolbar(false)
            container?.updateHeadingControl()
            parent.store.flush()
            styledSelection = nil
            style(view)
        }

        func style(_ view: UITextView) {
            guard view.markedTextRange == nil, !styling else { return }
            let ns = (view.text ?? "") as NSString
            let selected = view.selectedRange
            guard styledText != view.text || styledSize != parent.fontSize ||
                  styledSelection != selected || styledPalette != parent.palette || styledWidth != view.bounds.width else { return }
            styling = true; defer { styling = false }
            let refreshBlocks = styledWidth != view.bounds.width || styledSize != parent.fontSize || styledPalette != parent.palette
            styledText = view.text
            styledSize = parent.fontSize
            styledSelection = selected
            styledWidth = view.bounds.width
            styledPalette = parent.palette
            let palette = parent.palette
            let whole = NSRange(location: 0, length: ns.length)
            let font = UIFont.preferredFont(forTextStyle: .body).withSize(parent.fontSize)
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineSpacing = 5
            paragraph.paragraphSpacing = 7
            let attributes: [NSAttributedString.Key:Any] = [.font: font, .foregroundColor: palette.color(1), .paragraphStyle: paragraph]
            let storage = view.textStorage
            storage.beginEditing()
            storage.setAttributes(attributes, range: whole)
            targets = []
            parseBlocks(view, source: ns)
            // Keep the source in TextKit. Visual replacements never rewrite the note.
            do {
                let activeLine = ns.lineRange(for: NSRange(location: min(selected.location, ns.length), length: 0))
                let code = Markdown.matches(#"(?ms)^ {0,3}(?:```|~~~)[^\n]*\n.*?(?:^ {0,3}(?:```|~~~)[^\n]*$|\z)"#, in: ns as String).map(\.range)
                func hide(_ range: NSRange) {
                    storage.setAttributes([.font: UIFont.systemFont(ofSize: 0.1), .foregroundColor: UIColor.clear,
                                           .paragraphStyle: paragraph], range: range)
                }
                for range in code {
                    storage.addAttributes([.font: UIFont.monospacedSystemFont(ofSize: parent.fontSize*0.9, weight: .regular),
                                           .backgroundColor: UIColor(palette.code)], range: range)
                    ns.enumerateSubstrings(in: range, options: [.byLines, .substringNotRequired]) { _, line, _, _ in
                        let text = ns.substring(with: line).trimmingCharacters(in: .whitespaces)
                        if (text.hasPrefix("```") || text.hasPrefix("~~~")) && NSIntersectionRange(line, activeLine).length == 0 {
                            hide(line)
                        }
                    }
                }
                for match in Markdown.matches(#"(?m)^( {0,3}#{1,6} )(.+)$"#, in: ns as String)
                    where !code.contains(where: { NSLocationInRange(match.range.location, $0) }) {
                    let marker = match.range(at: 1)
                    let level = ns.substring(with: marker).filter { $0 == "#" }.count
                    let size = parent.fontSize * [1.50, 1.30, 1.18, 1.10, 1.05, 1][level - 1]
                    storage.addAttribute(.font, value: UIFont.systemFont(ofSize: size, weight: .bold), range: match.range)
                    if !isEditing(marker, in: view) { hide(marker) }
                }
                let marks: [(String, [NSAttributedString.Key: Any])] = [
                    (#"(\*\*)([^*\n]+)(\*\*)"#, [.font: UIFont.boldSystemFont(ofSize: parent.fontSize)]),
                    (#"(?<!\*)(\*)([^*\n]+)(\*)(?!\*)"#, [.font: UIFont.italicSystemFont(ofSize: parent.fontSize)]),
                    (#"(?<!\w)(_)([^_\n]+)(_)(?!\w)"#, [.font: UIFont.italicSystemFont(ofSize: parent.fontSize)]),
                    (#"(~~)([^~\n]+)(~~)"#, [.strikethroughStyle: NSUnderlineStyle.single.rawValue]),
                    (#"(?<!~)(~)([^~\n]+)(~)(?!~)"#, [.underlineStyle: NSUnderlineStyle.single.rawValue]),
                    (#"(`)([^`\n]+)(`)"#, [.font: UIFont.monospacedSystemFont(ofSize: parent.fontSize*0.92, weight: .regular),
                                            .backgroundColor: UIColor(palette.code)])
                ]
                let inlineCode = Markdown.matches(#"`[^`\n]+`"#, in: ns as String).map(\.range)
                for (pattern, style) in marks {
                    for match in Markdown.matches(pattern, in: ns as String)
                        where !code.contains(where: { NSLocationInRange(match.range.location, $0) }) &&
                        (pattern.hasPrefix("(`") || !inlineCode.contains(where: { NSIntersectionRange(match.range, $0).length > 0 })) {
                        storage.addAttributes(style, range: match.range(at: 2))
                        if !isEditing(match.range, in: view) {
                            hide(match.range(at: 1)); hide(match.range(at: 3))
                        }
                    }
                }
                for match in Markdown.matches(Markdown.highlightPattern, in: ns as String)
                    where !code.contains(where: { NSLocationInRange(match.range.location, $0) }) &&
                    !inlineCode.contains(where: { NSIntersectionRange(match.range, $0).length > 0 }) {
                    let name = match.range(at: 1)
                    let content = match.range(at: 2)
                    let colors = palette.highlightColor(name.location == NSNotFound ? nil : ns.substring(with: name))
                    storage.addAttributes([.backgroundColor: colors.background, .foregroundColor: UIColor(colors.foreground)], range: content)
                    if !isEditing(match.range, in: view) {
                        hide(NSRange(location: match.range.location, length: content.location - match.range.location))
                        hide(NSRange(location: NSMaxRange(content), length: 2))
                    }
                }
                for link in Markdown.links(in: ns as String) where !code.contains(where: { NSLocationInRange(link.source.location, $0) }) {
                    storage.addAttribute(.foregroundColor, value: palette.color(6), range: link.label)
                    if !isEditing(link.source, in: view) {
                        hide(NSRange(location: link.source.location, length: link.label.location - link.source.location))
                        hide(NSRange(location: NSMaxRange(link.label), length: NSMaxRange(link.source) - NSMaxRange(link.label)))
                        targets.append((link.label, .link(link.target)))
                    }
                }
                func decorate(_ range: NSRange, with image: UIImage, width: CGFloat? = nil, paragraph lineStyle: NSParagraphStyle? = nil) {
                    let anchor = NSRange(location: range.location, length: 1)
                    hide(range)
                    let markerStyle = lineStyle ?? paragraph
                    let markerFont = UIFont.systemFont(ofSize: max(0.1, image.size.height > font.lineHeight ? image.size.height : 0.1))
                    storage.addAttributes([.liveMarkdownImage: image, .kern: width ?? image.size.width,
                                           .paragraphStyle: markerStyle, .font: markerFont], range: anchor)
                    if lineStyle != nil || image.size.height < font.lineHeight {
                        storage.addAttribute(.liveMarkdownImageCapHeight, value: font.capHeight, range: anchor)
                    }
                    if let lineStyle {
                        storage.addAttribute(.paragraphStyle, value: lineStyle, range: ns.lineRange(for: range))
                    }
                }
                for (block, range) in entries {
                    let raw = ns.substring(with: range)
                    let match: NSTextCheckingResult?
                    let symbol: String
                    switch block.kind {
                    case .bullet(let depth):
                        match = Markdown.matches(#"^[ \t]*([-*+] )"#, in: raw).first
                        symbol = depth % 2 == 0 ? "circle.fill" : "circle"
                    case .todo(let done):
                        match = Markdown.matches(#"^[ \t]*([-*+] \[([ xX])\] )"#, in: raw).first
                        symbol = done ? "checkmark.square.fill" : "square"
                    case .quote:
                        match = Markdown.matches(#"^[ \t]*(> ?)"#, in: raw).first
                        symbol = "line.vertical"
                    default: continue
                    }
                    guard let match else { continue }
                    let local = match.range(at: 1)
                    let marker = NSRange(location: range.location + local.location, length: local.length)
                    guard !isEditing(marker, in: view) else { continue }
                    let pointSize: CGFloat
                    switch block.kind {
                    case .bullet: pointSize = 7
                    case .todo: pointSize = max(17, parent.fontSize * 1.05)
                    default: pointSize = 17
                    }
                    guard let image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: pointSize, weight: .medium))?
                        .withTintColor(palette.color(3), renderingMode: .alwaysOriginal) else { continue }
                    let column = max(21, ceil(image.size.width) + 6)
                    let indent = paragraph.mutableCopy() as! NSMutableParagraphStyle
                    if case .bullet(let depth) = block.kind, depth > 0 {
                        hide(NSRange(location: range.location, length: local.location))
                        indent.firstLineHeadIndent = CGFloat(depth) * MarkdownView.bulletIndent
                        indent.headIndent = indent.firstLineHeadIndent + column + 1
                    } else {
                        indent.headIndent = CGFloat(local.location) * 4 + column + 1
                    }
                    decorate(marker, with: image, width: column, paragraph: indent)
                    if match.numberOfRanges == 3 {
                        let check = match.range(at: 2)
                        targets.append((NSRange(location: marker.location, length: 1),
                                        .checkbox(NSRange(location: range.location + check.location, length: check.length))))
                    }
                }
                for match in Markdown.matches(#"(?<![\\$])\$([^$\n]+)\$(?!\$)"#, in: view.text)
                    where !isEditing(match.range, in: view) &&
                    !code.contains(where: { NSLocationInRange(match.range.location, $0) }) &&
                    !inlineCode.contains(where: { NSIntersectionRange(match.range, $0).length > 0 }) {
                    if let image = MarkdownGraphic.image(ns.substring(with: match.range(at: 1)), kind: "inline", dark: palette.dark, size: parent.fontSize) {
                        decorate(match.range, with: image)
                    }
                }
                for match in Markdown.matches(#"\[\^([^\]\n]+)\]"#, in: view.text)
                    where !isEditing(match.range, in: view) &&
                    !code.contains(where: { NSLocationInRange(match.range.location, $0) }) &&
                    !inlineCode.contains(where: { NSIntersectionRange(match.range, $0).length > 0 }) {
                    let label = match.range(at: 1)
                    let end = NSMaxRange(match.range)
                    let isDefinition = end < ns.length && ns.character(at: end) == 58
                    hide(NSRange(location: match.range.location, length: 2))
                    hide(NSRange(location: NSMaxRange(label), length: isDefinition ? 2 : 1))
                    storage.addAttributes([.foregroundColor: palette.color(6), .font: UIFont.boldSystemFont(ofSize: parent.fontSize * 0.75),
                                           .baselineOffset: isDefinition ? 0 : 4], range: label)
                    targets.append((label, .footnote(ns.substring(with: label), label.location, isDefinition)))
                }
                for match in Markdown.matches(#"(?:^|\s)(#[\p{L}\p{N}_/-]+)"#, in: ns as String)
                    where !code.contains(where: { NSLocationInRange(match.range.location, $0) }) {
                    storage.addAttribute(.foregroundColor, value: UIColor(palette.accent), range: match.range(at: 1))
                }
            }
            syncBlocks(in: view, storage: storage, source: ns, refresh: refreshBlocks)
            storage.endEditing()
            positionBlocks(in: view)
            measureTitleBottom(in: view, source: ns)
            if view.selectedRange != selected { view.selectedRange = selected }
            view.typingAttributes = attributes
        }
        func textView(_ view: UITextView, shouldChangeTextIn range: NSRange, replacementText replacement: String) -> Bool {
            guard replacement == "\n", view.markedTextRange == nil else { return true }
            let ns = view.text as NSString
            let lineRange = ns.lineRange(for: NSRange(location: range.location, length: 0))
            let line = ns.substring(with: lineRange).trimmingCharacters(in: .newlines)
            if range.length == 0, range.location > lineRange.location,
               let marker = Markdown.matches(MarkdownEditorContainer.headingPattern, in: line).first?.range,
               range.location <= lineRange.location + NSMaxRange(marker),
               entries.contains(where: {
                   guard $0.range.location == lineRange.location, case .heading = $0.block.kind else { return false }
                   return true
               }) {
                view.selectedRange = NSRange(location: lineRange.location, length: marker.length)
                view.insertText("\n" + (line as NSString).substring(with: marker))
                return false
            }
            guard let regex = try? NSRegularExpression(pattern: #"^(\s*)([-*+] (?:\[[ xX]\] )?|\d+\. )"#), let match = regex.firstMatch(in: line, range: NSRange(location: 0, length: (line as NSString).length)) else { return true }
            let marker = (line as NSString).substring(with: match.range)
            if line.trimmingCharacters(in: .whitespaces) == marker.trimmingCharacters(in: .whitespaces) {
                view.textStorage.replaceCharacters(in: NSRange(location: lineRange.location, length: match.range.length), with: "")
                view.selectedRange = NSRange(location: lineRange.location, length: 0)
            } else {
                var next = marker.replacingOccurrences(of: "[x]", with: "[ ]").replacingOccurrences(of: "[X]", with: "[ ]")
                if let numberRange = next.range(of: #"\d+(?=\. )"#, options: .regularExpression), let n = Int(next[numberRange]) { next.replaceSubrange(numberRange, with: String(n+1)) }
                view.textStorage.replaceCharacters(in: range, with: "\n"+next)
                view.selectedRange = NSRange(location: range.location+1+(next as NSString).length, length: 0)
            }
            textViewDidChange(view)
            return false
        }
    }
}

private extension NSAttributedString.Key {
    static let liveMarkdownImage = Self("BoarNote.MarkdownImage")
    static let liveMarkdownImageCapHeight = Self("BoarNote.MarkdownImageCapHeight")
}

private final class MarkdownEditorLayoutManager: NSLayoutManager {
    override func drawGlyphs(forGlyphRange glyphs: NSRange, at origin: CGPoint) {
        super.drawGlyphs(forGlyphRange: glyphs, at: origin)
        guard let storage = textStorage, glyphs.length > 0 else { return }
        let characters = characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        storage.enumerateAttribute(.liveMarkdownImage, in: characters) { value, range, _ in
            guard let image = value as? UIImage else { return }
            let glyph = glyphIndexForCharacter(at: range.location)
            let line = lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
            let glyphLocation = location(forGlyphAt: glyph)
            let advance = storage.attribute(.kern, at: range.location, effectiveRange: nil) as? CGFloat ?? image.size.width
            let centerY: CGFloat
            if let capHeight = storage.attribute(.liveMarkdownImageCapHeight, at: range.location, effectiveRange: nil) as? CGFloat {
                centerY = line.minY + glyphLocation.y - capHeight / 2
            } else {
                centerY = line.midY
            }
            image.draw(at: CGPoint(x: origin.x + line.minX + glyphLocation.x + (advance - image.size.width) / 2,
                                   y: origin.y + centerY - image.size.height / 2))
        }
    }
}

private final class MarkdownBlockLayer: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}

final class MarkdownTextView: UITextView {
    var allowsImagePaste = false
    var onPasteImage: ((UIImage) -> Void)?

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)), isEditable, allowsImagePaste, UIPasteboard.general.hasImages {
            return true
        }
        return super.canPerformAction(action, withSender: sender)
    }

    override func paste(_ sender: Any?) {
        if isEditable, allowsImagePaste, UIPasteboard.general.hasImages,
           let image = UIPasteboard.general.image, let onPasteImage {
            onPasteImage(image)
            return
        }
        super.paste(sender)
    }
}

final class MarkdownEditorContainer: UIView, UIGestureRecognizerDelegate {
    static let headingPattern = #"^[ \t]*(#{1,6})[ \t]+"#
    let textView: MarkdownTextView

    override init(frame: CGRect) {
        let storage = NSTextStorage()
        let layout = MarkdownEditorLayoutManager()
        storage.addLayoutManager(layout)
        let textContainer = NSTextContainer(size: CGSize(width: frame.width, height: .greatestFiniteMagnitude))
        textContainer.widthTracksTextView = true
        layout.addTextContainer(textContainer)
        textView = MarkdownTextView(frame: .zero, textContainer: textContainer)
        super.init(frame: frame)
        configure()
    }
    var onLayout: (() -> Void)?
    let blockLayer: UIView = MarkdownBlockLayer()
    private var blockPanStart: CGFloat = 0
    private var toolbarHeight: NSLayoutConstraint!
    private let headingButton = UIButton(type: .system)
    private var headingLevel: Int?

    private let toolbar = UIView()

    func showToolbar(_ visible: Bool) {
        toolbar.isHidden = !visible
        toolbarHeight.constant = visible ? 54 : 0
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        onLayout?()
        updateHeadingControl()
    }

    var hostingParent: UIViewController? {
        var responder: UIResponder? = self
        while let current = responder {
            if let controller = current as? UIViewController { return controller }
            responder = current.next
        }
        return nil
    }
    private var configuredTools: String?
    private var configuredPalette: NotePalette?
    private var configuredImageInsertion = false

    func updateToolbar(_ tools: String, palette: NotePalette, allowsImageInsertion: Bool, addImage: @escaping () -> Void) {
        guard configuredTools != tools || configuredPalette != palette || configuredImageInsertion != allowsImageInsertion else { return }
        configuredTools = tools
        configuredPalette = palette
        configuredImageInsertion = allowsImageInsertion
        toolbar.subviews.forEach { $0.removeFromSuperview() }
        let controls = MarkdownAccessoryView(textView: textView, tools: tools, palette: palette, addImage: allowsImageInsertion ? addImage : nil)
        controls.translatesAutoresizingMaskIntoConstraints = false
        toolbar.addSubview(controls)
        NSLayoutConstraint.activate([
            controls.leadingAnchor.constraint(equalTo: toolbar.leadingAnchor),
            controls.trailingAnchor.constraint(equalTo: toolbar.trailingAnchor),
            controls.topAnchor.constraint(equalTo: toolbar.topAnchor),
            controls.bottomAnchor.constraint(equalTo: toolbar.bottomAnchor)
        ])
    }

    private func configure() {
        textView.translatesAutoresizingMaskIntoConstraints = false
        addSubview(textView)
        blockLayer.translatesAutoresizingMaskIntoConstraints = false
        blockLayer.clipsToBounds = true
        addSubview(blockLayer)
        let pan = UIPanGestureRecognizer(target: self, action: #selector(scrollFromBlock(_:)))
        pan.delegate = self
        blockLayer.addGestureRecognizer(pan)
        toolbar.translatesAutoresizingMaskIntoConstraints = false
        addSubview(toolbar)
        toolbarHeight = toolbar.heightAnchor.constraint(equalToConstant: 0)
        toolbar.isHidden = true
        NSLayoutConstraint.activate([
            toolbar.leadingAnchor.constraint(equalTo: leadingAnchor),
            toolbar.trailingAnchor.constraint(equalTo: trailingAnchor),
            toolbar.bottomAnchor.constraint(equalTo: bottomAnchor),
            toolbarHeight,
            textView.leadingAnchor.constraint(equalTo: leadingAnchor),
            textView.trailingAnchor.constraint(equalTo: trailingAnchor),
            textView.topAnchor.constraint(equalTo: topAnchor),
            textView.bottomAnchor.constraint(equalTo: toolbar.topAnchor),
            blockLayer.leadingAnchor.constraint(equalTo: textView.leadingAnchor),
            blockLayer.trailingAnchor.constraint(equalTo: textView.trailingAnchor),
            blockLayer.topAnchor.constraint(equalTo: textView.topAnchor),
            blockLayer.bottomAnchor.constraint(equalTo: textView.bottomAnchor)
        ])
        headingButton.configuration = .plain()
        headingButton.configuration?.image = nil
        headingButton.configuration?.imagePlacement = .trailing
        headingButton.configuration?.imagePadding = 3
        headingButton.configuration?.contentInsets = .zero
        headingButton.backgroundColor = .secondarySystemBackground
        headingButton.layer.cornerRadius = 8
        headingButton.isHidden = true
        headingButton.showsMenuAsPrimaryAction = true
        addSubview(headingButton)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return true }
        let velocity = pan.velocity(in: blockLayer)
        return abs(velocity.y) > abs(velocity.x)
    }

    @objc private func scrollFromBlock(_ pan: UIPanGestureRecognizer) {
        if pan.state == .began { blockPanStart = textView.contentOffset.y }
        guard pan.state == .began || pan.state == .changed || pan.state == .ended else { return }
        let momentum = pan.state == .ended ? pan.velocity(in: blockLayer).y * 0.12 : 0
        let minY = -textView.adjustedContentInset.top
        let maxY = max(minY, textView.contentSize.height - textView.bounds.height + textView.adjustedContentInset.bottom)
        let offset = max(minY, min(maxY, blockPanStart - pan.translation(in: blockLayer).y - momentum))
        textView.setContentOffset(CGPoint(x: textView.contentOffset.x, y: offset), animated: pan.state == .ended)
    }

    func updateHeadingControl() {
        guard textView.isFirstResponder else { headingButton.isHidden = true; return }
        let source = textView.text as NSString
        let cursor = min(textView.selectedRange.location, source.length)
        let lineRange = source.lineRange(for: NSRange(location: cursor, length: 0))
        let line = source.substring(with: lineRange)
        guard let match = Markdown.matches(Self.headingPattern, in: line).first else {
            headingLevel = nil
            headingButton.isHidden = true
            return
        }
        let level = match.range(at: 1).length
        if headingLevel != level {
            headingLevel = level
            headingButton.configuration?.title = "H\(level)"
            headingButton.menu = UIMenu(children: (1...6).map { value in
                UIAction(title: "Heading \(value)", state: value == level ? .on : .off) { [weak self] _ in self?.setHeading(value) }
            } + [UIAction(title: "Body text") { [weak self] _ in self?.setHeading(0) }])
        }
        // The hidden Markdown prefix can have a smaller font than the heading.
        let contentStart = NSMaxRange(match.range)
        let hasTitle = contentStart < lineRange.length
            && !(line as NSString).substring(from: contentStart).trimmingCharacters(in: .newlines).isEmpty
        let start = lineRange.location + (hasTitle ? contentStart : match.range(at: 1).location)
        guard let font = textView.textStorage.attribute(.font, at: start, effectiveRange: nil) as? UIFont else {
            headingButton.isHidden = true
            return
        }
        let layout = textView.layoutManager
        layout.ensureLayout(for: textView.textContainer)
        let glyph = layout.glyphIndexForCharacter(at: start)
        let lineRect = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        let baseline = lineRect.minY + layout.location(forGlyphAt: glyph).y
        let anchor = CGPoint(x: textView.textContainerInset.left,
                             y: textView.textContainerInset.top + baseline - font.capHeight / 2)
        guard textView.bounds.contains(anchor) else { headingButton.isHidden = true; return }
        let center = textView.convert(anchor, to: self)
        headingButton.frame = CGRect(x: 2, y: center.y - 16, width: 28, height: 32)
        headingButton.isHidden = false
    }

    private func setHeading(_ level: Int) {
        let source = textView.text as NSString
        let cursor = min(textView.selectedRange.location, source.length)
        let lineRange = source.lineRange(for: NSRange(location: cursor, length: 0))
        let line = source.substring(with: lineRange)
        guard let regex = try? NSRegularExpression(pattern: #"^(\s*)(#{1,6}\s+)?"#) else { return }
        guard let match = regex.firstMatch(in: line, range: NSRange(location: 0, length: (line as NSString).length)) else { return }
        let indent = (line as NSString).substring(with: match.range(at: 1))
        let prefix = indent + (level == 0 ? "" : String(repeating: "#", count: level) + " ")
        let replaced = NSRange(location: lineRange.location, length: match.range.length)
        textView.selectedRange = replaced
        textView.insertText(prefix)
        textView.selectedRange = NSRange(location: lineRange.location + (prefix as NSString).length, length: 0)
        updateHeadingControl()
    }
}

enum KeyboardTool: String, CaseIterable {
    case heading, bold, italic, list, task, insert, number, underline, highlight

    var icon: String {
        switch self {
        case .heading: "textformat.size"
        case .bold: "bold"
        case .italic: "italic"
        case .list: "list.bullet"
        case .task: "checklist"
        case .insert: "plus.circle"
        case .number: "list.number"
        case .underline: "underline"
        case .highlight: "highlighter"
        }
    }

    var title: String {
        switch self {
        case .list: "Bullet list"
        case .task: "Checklist"
        case .insert: "Insert Markdown"
        case .number: "Numbered list"
        default: rawValue.capitalized
        }
    }

    static let defaults = "heading,bold,italic,list,task,insert"
}

private final class MarkdownAccessoryView: UIView {
    static let defaults = KeyboardTool.defaults
    private let palette: NotePalette
    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: 54) }

    init(textView: UITextView, tools: String, palette: NotePalette, addImage: (() -> Void)?) {
        self.palette = palette
        super.init(frame: .zero)
        backgroundColor = palette.color(0)

        let scroll = UIScrollView()
        scroll.showsHorizontalScrollIndicator = false
        let controls = UIStackView()
        let enabled = Set(tools.split(separator: ",").map(String.init))
        for tool in KeyboardTool.allCases where enabled.contains(tool.rawValue) {
            let item = button(tool.icon, title: tool.title)
            if tool == .insert {
                item.showsMenuAsPrimaryAction = true
                var actions = Self.inserts.map { title, icon, prefix, suffix in
                    UIAction(title: title, image: UIImage(systemName: icon)) { [weak textView] _ in
                        if let textView { Self.wrap(textView, prefix, suffix) }
                    }
                }
                if let addImage {
                    actions.insert(UIAction(title: "Add image", image: UIImage(systemName: "photo")) { _ in addImage() }, at: 2)
                }
                item.menu = UIMenu(children: actions)
            } else {
                item.addAction(UIAction { [weak textView] _ in
                    guard let textView else { return }
                    switch tool {
                    case .heading: Self.prefix(textView, "## ")
                    case .list: Self.list(textView, checklist: false)
                    case .task: Self.list(textView, checklist: true)
                    case .number: Self.prefix(textView, "1. ")
                    case .bold: Self.wrap(textView, "**", "**")
                    case .italic: Self.wrap(textView, "*", "*")
                    case .underline: Self.wrap(textView, "~", "~")
                    case .highlight: Self.wrap(textView, "==", "==")
                    case .insert: break
                    }
                }, for: .touchUpInside)
            }
            controls.addArrangedSubview(item)
        }

        let done = button("keyboard.chevron.compact.down", title: "Hide keyboard")
        done.addAction(UIAction { [weak textView] _ in textView?.resignFirstResponder() }, for: .touchUpInside)
        let bar = UIStackView(arrangedSubviews: [scroll, done])
        addSubview(bar)
        scroll.addSubview(controls)
        bar.translatesAutoresizingMaskIntoConstraints = false
        controls.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            bar.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
            bar.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            bar.topAnchor.constraint(equalTo: topAnchor, constant: 5),
            bar.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -5),
            controls.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            controls.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            controls.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            controls.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            controls.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor)
        ])
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func button(_ icon: String, title: String) -> UIButton {
        let button = UIButton(type: .system)
        button.tintColor = UIColor(palette.accent)
        button.setImage(UIImage(systemName: icon), for: .normal)
        button.setPreferredSymbolConfiguration(.init(pointSize: 19, weight: .medium), forImageIn: .normal)
        button.accessibilityLabel = title
        button.widthAnchor.constraint(equalToConstant: 46).isActive = true
        return button
    }

    private static let inserts = [
        ("Note link", "doc.text", "[[", "]]"), ("Web link", "link", "[", "](https://)"),
        ("Inline code", "chevron.left.forwardslash.chevron.right", "`", "`"),
        ("Code block", "curlybraces", "\n```\n", "\n```\n"),
        ("Strikethrough", "strikethrough", "~~", "~~"), ("Quote", "quote.opening", "\n> ", ""),
        ("Callout", "exclamationmark.bubble", "\n> [!NOTE]\n> ", ""),
        ("Table", "tablecells", "\n| Column 1 | Column 2 |\n| --- | --- |\n| ", " | |\n"),
        ("Footnote", "text.badge.plus", "[^", "]"), ("Inline math", "function", "$", "$"),
        ("Mermaid", "point.3.connected.trianglepath.dotted", "\n```mermaid\n", "\n```\n")
    ]

    private static func wrap(_ view: UITextView, _ prefix: String, _ suffix: String) {
        let selection = view.selectedRange
        let selected = (view.text as NSString).substring(with: selection)
        view.insertText(prefix + selected + suffix)
        view.selectedRange = NSRange(location: selection.location + prefix.utf16.count, length: selection.length)
    }

    private static func list(_ view: UITextView, checklist: Bool) {
        let source = view.text as NSString
        let selection = view.selectedRange
        let line = source.lineRange(for: NSRange(location: selection.location, length: 0))
        let item = source.substring(with: line).trimmingCharacters(in: .newlines)
        guard let match = Markdown.matches(#"^[ \t]*[-*+]([ \t]+|$)(\[[ xX]\](?:[ \t]+|$))?"#, in: item).first else {
            prefix(view, checklist ? "- [ ] " : "- ")
            return
        }
        let isChecklist = match.range(at: 2).location != NSNotFound
        if isChecklist == checklist {
            if !checklist { prefix(view, "  ") }
            return
        }
        let start = line.location + match.range(at: 1).location
        let end = line.location + NSMaxRange(match.range)
        let marker = checklist ? " [ ] " : " "
        func moved(_ position: Int) -> Int {
            position < start ? position : start + marker.utf16.count + max(0, position - end)
        }
        let selectionStart = moved(selection.location)
        let selectionEnd = moved(NSMaxRange(selection))
        view.selectedRange = NSRange(location: start, length: end - start)
        view.insertText(marker)
        view.selectedRange = NSRange(location: selectionStart, length: selectionEnd - selectionStart)
    }

    private static func prefix(_ view: UITextView, _ prefix: String) {
        let selection = view.selectedRange
        let line = (view.text as NSString).lineRange(for: NSRange(location: selection.location, length: 0))
        view.selectedRange = NSRange(location: line.location, length: 0)
        view.insertText(prefix)
        view.selectedRange = NSRange(location: selection.location + prefix.utf16.count, length: selection.length)
    }
}
