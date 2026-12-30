import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct LibraryView: View {
    @Environment(\.notePalette) private var palette
    @Environment(\.scenePhase) private var scenePhase
    @Bindable var store: LibraryStore
    @Environment(WorkspaceManager.self) private var workspaces
    @State private var sidebarOpen = false
    @State private var wideLayout = false
    @State private var settings: SettingsView.Page?
    @State private var importing = false
    @State private var exporting = false
    @State private var backup: BackupDocument?
    @State private var path: [String] = []
    @State private var confirmEmpty = false
    @State private var confirmWelcome = false
    @State private var selection: Set<String>?
    @State private var deleteIDs: Set<String> = []
    @State private var confirmDelete = false
    @State private var renameID: String?
    @State private var renameTitle = ""

    var body: some View {
        libraryContent
            .alert("Rename note", isPresented: Binding(get: { renameID != nil }, set: { if !$0 { renameID = nil } }),
                   presenting: renameID) { id in
                TextField("Title", text: $renameTitle)
                Button("Rename") {
                    if let body = store.note(id)?.bodyWithTitle(renameTitle) { store.setBody(id, body) }
                }.disabled(renameTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("Cancel", role: .cancel) {}
            }
    }

    private var libraryContent: some View {
        GeometryReader { geometry in
            let wide = geometry.size.width >= 850
            ZStack(alignment: .leading) {
                HStack(spacing: 0) {
                    if wide { sidebar.frame(width: 260); Divider() }
                    NavigationStack(path: $path) {
                        noteList(wide: wide)
                            .navigationDestination(for: String.self) { id in NoteDetailView(store: store, id: id) }
                    }
                    .frame(maxWidth: wide && store.selectedID != nil ? 360 : .infinity)
                    if wide, let id = store.selectedID {
                        Divider()
                        NavigationStack { NoteDetailView(store: store, id: id) }.id(id)
                    }
                }.accessibilityHidden(sidebarOpen && !wide)
                if sidebarOpen && !wide {
                    Button {
                        withAnimation { sidebarOpen = false }
                    } label: {
                        Color.black.opacity(0.35).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Close sidebar")
                    .ignoresSafeArea()
                    .transition(.opacity)
                    .zIndex(1)
                    sidebar.frame(width: min(geometry.size.width*0.84, 340))
                        .transition(.move(edge: .leading)).shadow(radius: 24)
                        .zIndex(2)
                }
            }
            .onAppear {
                wideLayout = wide
                if wide && store.selectedID == nil { store.selectedID = store.notes.first?.id }
                if !wide, path.isEmpty, let id = store.selectedID { path = [id] }
            }
            .onChange(of: wide) { _,value in
                wideLayout = value; sidebarOpen = false
                if value && store.selectedID == nil { store.selectedID = store.notes.first?.id }
            }
            .onChange(of: store.selectedID) { _, id in
                if store.automaticSync { Task { await store.syncNow() } }
                guard !wide, let id else { return }
                if let index = path.firstIndex(of: id) { path = Array(path.prefix(through: index)) }
                else { path.append(id) }
            }
            .onChange(of: path) { _, value in
                if !wide { store.selectedID = value.last }
            }
        }
        .onChange(of: store.requestedNoteLink) { _, url in
            guard let url else { return }
            store.requestedNoteLink = nil
            workspaces.followNoteLink(url)
        }
        .background(palette.paper.ignoresSafeArea())
        .onChange(of: ICloudInvitation.shared.result != nil, initial: true) { _, ready in
            guard ready, let result = ICloudInvitation.shared.result else { return }
            ICloudInvitation.shared.result = nil
            switch result {
            case .success: settings = .openCloud
            case .failure(let error): store.errorMessage = error.localizedDescription
            }
        }
        .sheet(item: $settings) { page in SettingsView(initialPage: page, store: store, restoreWelcome: restoreWelcome) }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.plainText, .html, .zip, UTType(filenameExtension: "md") ?? .plainText], allowsMultipleSelection: true) { result in
            switch result { case .success(let urls): store.importFiles(urls); case .failure(let error): store.errorMessage = error.localizedDescription }
        }
        .fileExporter(isPresented: $exporting, document: backup, contentType: .zip, defaultFilename: "Boar Note Backup") { result in
            if case .failure(let error) = result { store.errorMessage = error.localizedDescription }
            backup = nil
        }
        .alert("Boar Note", isPresented: Binding(get: { store.errorMessage != nil }, set: { if !$0 { store.errorMessage = nil } })) {
            Button("OK") { store.errorMessage = nil }
        } message: { Text(store.errorMessage ?? "") }
        .confirmationDialog("Delete all notes in Trash permanently?", isPresented: $confirmEmpty, titleVisibility: .visible) {
            Button("Empty Trash", role: .destructive) { store.emptyTrash() }
        }
        .confirmationDialog(deleteIDs.count == 1 ? "Delete this note permanently?" : "Delete \(deleteIDs.count) notes permanently?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete permanently", role: .destructive) {
                if store.permanentlyDelete(deleteIDs) { selection = nil }
            }
        }
        .onChange(of: store.collection) { _, _ in selection = nil }
        .onChange(of: store.notes.map(\.id)) { _, ids in selection?.formIntersection(ids) }
        .confirmationDialog("Restore the welcome note?", isPresented: $confirmWelcome, titleVisibility: .visible) {
            Button("Restore Welcome Note", action: restoreWelcome)
        } message: { Text("This replaces any changes to the welcome note.") }
        .task {
            if CommandLine.arguments.contains("--sidebar") { sidebarOpen = true }
            if CommandLine.arguments.contains("--note"), let note = store.notes.first {
                if UIDevice.current.userInterfaceIdiom == .pad { store.selectedID = note.id } else { path = [note.id] }
            }
            if CommandLine.arguments.contains("--settings") { settings = .general }
        }
        .onChange(of: scenePhase, initial: true) { _, phase in
            if phase == .active {
                store.drive.restoreCredentials()
                if store.automaticSync { Task { await store.syncNow() } }
            }
        }
        .task {
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(30)) } catch { break }
                if scenePhase == .active {
                    if store.automaticSync { await store.syncNow() }
                    await workspaces.syncInactiveWorkspaces()
                }
            }
        }
    }

    private func restoreWelcome() {
        withAnimation { sidebarOpen = false }
        store.restoreWelcome()
    }

    private func select(_ collection: NoteCollection) {
        store.collection = collection; store.search = ""
        if wideLayout { store.selectedID = store.notes.first?.id }
        withAnimation(.easeInOut(duration: 0.22)) { sidebarOpen = false }
    }
    private var sidebar: some View {
        SidebarView(store: store, select: select, settings: { settings = .general }, backup: {
            do { backup = try BackupDocument(library: store.library, directory: store.directory); exporting = true }
            catch { store.errorMessage = error.localizedDescription }
        }, importing: { importing = true }, restoreWelcome: { confirmWelcome = true })
    }
    private func noteList(wide: Bool) -> some View {
        VStack(spacing: 0) {
            HStack {
                if let selection {
                    Button("Done") { self.selection = nil }
                    Spacer()
                    if store.collection == .trash {
                        Text("\(selection.count) selected").font(.headline)
                    } else {
                        selectionMenu(selection)
                    }
                    Spacer()
                } else {
                    if !wide { RoundButton(symbol: "line.3.horizontal", label: "Show sidebar") { withAnimation { sidebarOpen = true } } }
                    Spacer()
                    Menu {
                        ForEach([NoteCollection.notes, .untagged, .todo] + NoteCollection.dateFilters + [.locked, .pinned, .archive, .trash], id: \.self) { item in
                            Button(item.title, systemImage: item.symbol) { select(item) }
                        }
                        if store.collection == .trash {
                            Divider()
                            Button("Empty Trash", systemImage: "trash", role: .destructive) { confirmEmpty = true }
                        }
                    } label: {
                        HStack(spacing: 6) { Text(store.collection.title).font(.headline); Image(systemName: "chevron.down").font(.caption.weight(.semibold)) }
                    }.foregroundStyle(palette.text)
                    Spacer()
                    RoundButton(symbol: "magnifyingglass", label: "Search notes") { searching.toggle() }
                }
            }.padding(.horizontal, 20).padding(.vertical, 12)
            if searching {
                HStack { Image(systemName: "magnifyingglass"); TextField("Search notes", text: $store.search).textInputAutocapitalization(.never)
                    if !store.search.isEmpty { Button("Clear", systemImage: "xmark.circle.fill") { store.search = "" }.labelStyle(.iconOnly) }
                }.padding(12).background(.quaternary, in: RoundedRectangle(cornerRadius: 12)).padding(.horizontal, 20).padding(.bottom, 8)
            }
            if store.loadFailed {
                ContentUnavailableView("Library unavailable", systemImage: "exclamationmark.triangle", description: Text("Your saved library has been kept intact. Reopen the app or recover a backup using Files."))
            } else {
                List {
                    if store.notes.isEmpty {
                        ContentUnavailableView(store.search.isEmpty ? "No notes here" : "No matching notes", systemImage: store.collection.symbol,
                            description: Text(store.search.isEmpty ? "A little room for your next idea." : "Try another word or tag."))
                            .listRowBackground(palette.paper).listRowSeparator(.hidden)
                    }
                    ForEach(store.notes) { note in
                        Button {
                            if let selection {
                                if selection.contains(note.id) { self.selection?.remove(note.id) }
                                else { self.selection?.insert(note.id) }
                            } else if wide { store.selectedID = note.id }
                            else { path.append(note.id) }
                        } label: {
                            HStack(spacing: 12) {
                                if let selection {
                                    Image(systemName: selection.contains(note.id) ? "checkmark.square.fill" : "square")
                                        .font(.system(size: 22)).foregroundStyle(selection.contains(note.id) ? palette.accent : palette.muted)
                                        .accessibilityHidden(true)
                                }
                                NoteRow(note: note, store: store)
                            }.contentShape(Rectangle())
                        }
                            .accessibilityAddTraits(selection?.contains(note.id) == true ? .isSelected : [])
                            .buttonStyle(.plain).listRowInsets(EdgeInsets(top: 18, leading: 24, bottom: 18, trailing: 24))
                            .listRowBackground(palette.paper)
                            .contextMenu {
                                if selection == nil {
                                    Button("Select", systemImage: "checkmark.square") { selection = [note.id] }
                                    Divider()
                                    if note.canEditUnencryptedBody {
                                        Button("Rename", systemImage: "pencil") {
                                            renameTitle = note.titleForRename
                                            renameID = note.id
                                        }
                                    }
                                    NoteActions(store: store, note: note)
                                    if note.trashed {
                                        Button("Delete permanently", systemImage: "trash", role: .destructive) { confirmPermanentDeletion([note.id]) }
                                    }
                                }
                            }
                            .swipeActions(edge: .trailing) {
                                if selection == nil {
                                    if note.trashed { Button("Delete permanently", systemImage: "trash", role: .destructive) { store.permanentlyDelete(note.id) } }
                                    else { Button("Trash", systemImage: "trash", role: .destructive) { store.setTrashed([note.id], true) } }
                                }
                            }
                            .swipeActions(edge: .leading) {
                                if selection == nil {
                                    if note.trashed {
                                        Button("Restore", systemImage: "arrow.uturn.backward") { store.setTrashed([note.id], false) }.tint(palette.accent)
                                    } else {
                                        if let url = NoteLink.url(id: note.id, workspace: store.workspace.id) {
                                            Button("Copy link to note", systemImage: "link") { UIPasteboard.general.string = url.absoluteString }
                                        }
                                        Button(note.pinned ? "Unpin" : "Pin", systemImage: note.pinned ? "pin.slash" : "pin") { store.update(note.id) { $0.pinned.toggle() } }.tint(palette.accent)
                                    }
                                }
                            }
                    }
                }.listStyle(.plain).scrollContentBackground(.hidden).scrollBounceBehavior(.always).refreshable { await store.syncNow() }
                if let selection, store.collection == .trash {
                    Divider()
                    HStack {
                        Button("Restore") { setSelectionTrashed(selection, false) }
                        Spacer()
                        Button("Delete permanently", role: .destructive) { confirmPermanentDeletion(selection) }
                    }
                    .padding(16)
                    .disabled(selection.isEmpty)
                }
            }
        }
        .background(palette.paper)
        .toolbar(.hidden, for: .navigationBar)
        .overlay(alignment: .bottomTrailing) {
            if !store.loadFailed && selection == nil && store.collection != .trash {
                Button { _ = store.create() } label: {
                    Image(systemName: "square.and.pencil").font(.system(size: 25)).foregroundStyle(palette.accentText)
                        .frame(width: 62, height: 62).background(palette.accent, in: Circle()).shadow(color: .black.opacity(0.16), radius: 10, y: 4)
                }.padding(22).accessibilityLabel("New note")
            }
        }
    }
    private func selectionMenu(_ ids: Set<String>) -> some View {
        let label = ids.count == 1 ? "1 note selected" : "\(ids.count) notes selected"
        return Menu {
            Button("Move to Trash", systemImage: "trash", role: .destructive) { setSelectionTrashed(ids, true) }
            Button("Pin to top", systemImage: "pin") {
                updateSelection(ids) { note in
                    guard !note.pinned else { return false }
                    note.pinned = true
                    return true
                }
            }
            Button("Make read-only", systemImage: "lock") {
                updateSelection(ids) { note in
                    guard !note.isReadOnly else { return false }
                    note.readOnly = true
                    return true
                }
            }
            Button("Archive", systemImage: "archivebox") {
                updateSelection(ids) { note in
                    guard !note.archived else { return false }
                    note.archived = true
                    return true
                }
            }
        } label: {
            HStack(spacing: 6) {
                Text(label).font(.headline)
                Image(systemName: "chevron.down").font(.caption.weight(.semibold))
                    .accessibilityHidden(true)
            }
        }
        .accessibilityLabel(label)
        .disabled(ids.isEmpty)
    }
    private func updateSelection(_ ids: Set<String>, _ change: (inout Note) -> Bool) {
        store.update(ids) { note in
            guard !note.trashed else { return false }
            return change(&note)
        }
        if wideLayout, let id = store.selectedID, ids.contains(id), !store.notes.contains(where: { $0.id == id }) {
            store.selectedID = nil
        }
        selection = nil
    }
    private func confirmPermanentDeletion(_ ids: Set<String>) {
        deleteIDs = ids
        confirmDelete = true
    }
    private func setSelectionTrashed(_ ids: Set<String>, _ trashed: Bool) {
        store.setTrashed(ids, trashed)
        if wideLayout, let id = store.selectedID, ids.contains(id) { store.selectedID = nil }
        selection = nil
    }
    @State private var searching = false
}

struct NoteRow: View {
    @Environment(\.notePalette) private var palette
    let note: Note
    let store: LibraryStore
    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(note.title).font(.system(.headline, design: .rounded)).foregroundStyle(palette.text).lineLimit(2)
            if DrawingPreview.standalonePath(in: note.body, noteID: note.id) != nil {
                Text("Excalidraw drawing").font(.body).foregroundStyle(palette.muted)
            } else {
                details
            }
        }.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
    }

    @ViewBuilder private var details: some View {
        if !note.excerpt.isEmpty { Text(note.excerpt).font(.body).foregroundStyle(palette.muted).lineLimit(2).lineSpacing(3) }
        let paths = Array(note.imagePaths.prefix(3))
        if !paths.isEmpty {
            HStack(spacing: 9) {
                ForEach(paths, id: \.self) { path in
                    if let url = store.attachment(path), let image = UIImage(contentsOfFile: url.path) {
                        Image(uiImage: image).resizable().scaledToFill().frame(width: 100, height: 68).clipShape(RoundedRectangle(cornerRadius: 7))
                    }
                }
            }.padding(.vertical, 3)
        }
        HStack(spacing: 7) {
            if note.pinned {
                Image(systemName: "pin").font(.system(size: 15, weight: .medium)).foregroundStyle(palette.accent).padding(.trailing, 4)
                    .accessibilityLabel("Pinned")
            }
            if note.encrypted { Image(systemName: "lock").font(.system(size: 15, weight: .medium)).accessibilityLabel("Locked") }
            if note.modified.timeIntervalSince1970 > 0 {
                Text(Date().timeIntervalSince(note.modified) < 60 ? "Just now" : note.modified.formatted(.relative(presentation: .named, unitsStyle: .abbreviated)))
            }
        }.font(.caption).foregroundStyle(palette.muted).padding(.top, 8)
    }
}

struct NoteActions: View {
    let store: LibraryStore
    let note: Note
    var body: some View {
        if note.trashed {
            Button("Restore from Trash", systemImage: "arrow.uturn.backward") { store.setTrashed([note.id], false) }
        } else {
            Button(note.pinned ? "Unpin" : "Pin to top", systemImage: "pin") { store.update(note.id) { $0.pinned.toggle() } }
            if !note.encrypted {
                Button("Duplicate note", systemImage: "plus.square.on.square") { _ = store.duplicate(note.id) }
                if !note.importedHTML && note.htmlFilename == nil {
                    Button(note.readOnly ? "Allow editing" : "Make read-only", systemImage: "pencil.slash") { store.update(note.id) { $0.readOnly.toggle() } }
                }
            }
            Button(note.archived ? "Unarchive" : "Archive", systemImage: "archivebox") { store.update(note.id) { $0.archived.toggle() } }
            Button("Move to Trash", systemImage: "trash", role: .destructive) { store.setTrashed([note.id], true) }
        }
    }
}

struct SidebarView: View {
    @Environment(\.notePalette) private var palette
    @Environment(WorkspaceManager.self) private var workspaces
    @Bindable var store: LibraryStore
    let select: (NoteCollection) -> Void
    let settings: () -> Void
    let backup: () -> Void
    let importing: () -> Void
    let restoreWelcome: () -> Void
    @State private var workspaceExpanded = true
    @State private var collapsed: Set<String> = []
    @AppStorage("tagOrder") private var tagOrder = "ascending"
    @AppStorage("sidebarFilters") private var sidebarFilters = SidebarFilter.defaults
    private var tags: [String] { tagOrder == "descending" ? store.tags.reversed() : store.tags }
    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 3) {
                    ForEach(workspaces.entries) { workspace in
                        workspaceRow(workspace)
                        if workspace.id == store.workspace.id && workspaceExpanded {
                            let shown = sidebarFilters.split(separator: ",")
                            ForEach(SidebarFilter.allCases.filter { shown.contains(Substring($0.rawValue)) }, id: \.self) { filter in
                                row(filter.collection).padding(.leading, 16)
                            }
                            Text("Tags").font(.subheadline.weight(.semibold))
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.leading, 28).padding(.top, 10)
                                .accessibilityAddTraits(.isHeader)
                            if tags.isEmpty {
                                Text("No tags yet").font(.footnote)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(.leading, 28).padding(.vertical, 6)
                            }
                            ForEach(tags.filter(visible), id: \.self) { tag in
                                HStack(spacing: 0) {
                                    row(.tag(tag), label: tag.split(separator: "/").last.map(String.init))
                                    if store.tags.contains(where: { $0.hasPrefix(tag + "/") }) {
                                        Button { withAnimation { if !collapsed.insert(tag).inserted { collapsed.remove(tag) } } } label: {
                                            Image(systemName: collapsed.contains(tag) ? "chevron.right" : "chevron.down")
                                                .font(.caption).frame(width: 44, height: 44)
                                        }.accessibilityLabel("Toggle \(tag)")
                                    }
                                }.padding(.leading, CGFloat(tag.filter { $0 == "/" }.count + 1) * 16)
                            }
                        }
                    }
                    row(.trash).padding(.top, 7)
                }.foregroundStyle(palette.sidebarText).padding(.horizontal, 14).padding(.vertical, 12)
            }
            Rectangle().fill(palette.sidebarText.opacity(0.18)).frame(height: 1)
                .padding(.horizontal, 14).accessibilityHidden(true)
            HStack {
                Button { select(.archive) } label: {
                    Label("Archive", systemImage: "archivebox")
                        .frame(minHeight: 44).contentShape(Rectangle())
                }
                Spacer()
                Menu {
                    Button("Settings", systemImage: "gearshape") { settings() }
                    Button("Backup all notes", systemImage: "square.and.arrow.up") { backup() }
                    Button("Import notes or backup", systemImage: "square.and.arrow.down") { importing() }
                    if store.workspace.isDefault { Button("Restore Welcome Note", systemImage: "book.closed") { restoreWelcome() } }
                    Divider()
                    Picker("Tags list sorting", selection: $tagOrder) { Text("A to Z").tag("ascending"); Text("Z to A").tag("descending") }
                    Button("Expand all tags", systemImage: "list.bullet.indent") { collapsed = [] }
                    Button("Collapse all tags", systemImage: "list.bullet") { collapsed = Set(store.tags) }
                } label: {
                    Label("Settings", systemImage: "gearshape")
                        .frame(minHeight: 44).contentShape(Rectangle())
                } primaryAction: {
                    settings()
                }
                .accessibilityLabel("Settings")
            }.font(.subheadline).foregroundStyle(palette.sidebarText)
                .padding(.horizontal, 20).padding(.vertical, 8)
        }.frame(maxHeight: .infinity).background(palette.sidebar)
    }

    private func workspaceRow(_ workspace: Workspace) -> some View {
        let active = workspace.id == store.workspace.id
        let syncError = workspaces.hasSyncError(in: workspace)
        return HStack(spacing: 0) {
            Button {
                if active { select(.notes) }
                else {
                    do { try workspaces.open(workspace) }
                    catch { store.errorMessage = error.localizedDescription }
                }
            } label: {
                Label(workspace.name, systemImage: "square.stack")
                    .font(.body).lineLimit(1)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).padding(.horizontal, 12)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("workspace-" + workspace.id)
            .accessibilityValue(syncError ? "Sync error" : "")
            .accessibilityAddTraits(active ? .isSelected : [])
            if active {
                Button { withAnimation { workspaceExpanded.toggle() } } label: {
                    Image(systemName: workspaceExpanded ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold)).frame(width: 44, height: 44)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(workspaceExpanded ? "Collapse workspace" : "Expand workspace")
            }
            if syncError { syncErrorBadge.padding(.trailing, 12) }
        }
        .background(active && store.collection == .notes ? palette.accent.opacity(0.22) : .clear,
                    in: RoundedRectangle(cornerRadius: 10))
    }

    private var syncErrorBadge: some View {
        Image(systemName: "exclamationmark")
            .font(.system(size: 10, weight: .bold))
            .foregroundStyle(.white)
            .frame(width: 15, height: 15)
            .background(Color(red: 0.78, green: 0.15, blue: 0.24), in: Circle())
            .overlay(Circle().strokeBorder(Color(red: 1, green: 0.60, blue: 0.64), lineWidth: 1))
            .accessibilityHidden(true)
    }

    private func row(_ collection: NoteCollection, label: String? = nil) -> some View {
        Button { select(collection) } label: {
            Label(label ?? collection.title, systemImage: collection.symbol)
                .font(.body).frame(maxWidth: .infinity, minHeight: 42, alignment: .leading).padding(.horizontal, 12)
                .foregroundStyle(palette.sidebarText)
                .background(store.collection == collection ? palette.accent.opacity(0.2) : .clear, in: RoundedRectangle(cornerRadius: 10))
        }.buttonStyle(.plain).accessibilityIdentifier("collection-" + collection.title)
    }
    private func visible(_ tag: String) -> Bool {
        !collapsed.contains { parent in tag.hasPrefix(parent+"/") }
    }
}
