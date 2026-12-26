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

    var body: some View {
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
        SidebarView(store: store, select: select, settings: { settings = .general },
                    syncSettings: { settings = .sync }, manageWorkspaces: { settings = .workspaces }, backup: {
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
                        ForEach([NoteCollection.notes, .untagged, .todo, .today, .locked, .pinned, .archive, .trash], id: \.self) { item in
                            Button(item.title, systemImage: item.symbol) { select(item) }
                        }
                        if store.collection == .trash {
                            Divider()
                            Button("Empty Trash…", systemImage: "trash", role: .destructive) { confirmEmpty = true }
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
                                    NoteActions(store: store, note: note)
                                    if note.trashed {
                                        Button("Delete permanently…", systemImage: "trash", role: .destructive) { confirmPermanentDeletion([note.id]) }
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
        }.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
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
    let syncSettings: () -> Void
    let manageWorkspaces: () -> Void
    let backup: () -> Void
    let importing: () -> Void
    let restoreWelcome: () -> Void
    @State private var choosingWorkspace = false
    @State private var notesExpanded = true
    @State private var collapsed: Set<String> = []
    @AppStorage("tagOrder") private var tagOrder = "ascending"
    private var tags: [String] { tagOrder == "descending" ? store.tags.reversed() : store.tags }
    var body: some View {
        VStack(spacing: 16) {
            HStack {
                Menu {
                    Button("Settings", systemImage: "gearshape") { settings() }
                    Button("Backup all notes", systemImage: "square.and.arrow.up") { backup() }
                    Button("Import notes or backup", systemImage: "square.and.arrow.down") { importing() }
                    if store.workspace.isDefault { Button("Restore Welcome Note", systemImage: "book.closed") { restoreWelcome() } }
                    Divider()
                    Picker("Tags list sorting", selection: $tagOrder) { Text("A to Z").tag("ascending"); Text("Z to A").tag("descending") }
                    Button("Expand all tags", systemImage: "list.bullet.indent") { collapsed = [] }
                    Button("Collapse all tags", systemImage: "list.bullet") { collapsed = Set(store.tags) }
                } label: { Image(systemName: "ellipsis").font(.title3).frame(width: 44, height: 44).background(palette.sidebarText.opacity(0.12), in: Circle()) }
                .accessibilityLabel("Library options")
                Spacer()
                Button { choosingWorkspace = true } label: {
                    Image(systemName: "square.stack").font(.title3)
                        .frame(width: 44, height: 44).background(palette.sidebarText.opacity(0.12), in: Circle())
                }.accessibilityLabel("Workspace: " + store.workspace.name).accessibilityIdentifier("workspace-selector")
                    .popover(isPresented: $choosingWorkspace, arrowEdge: .top) {
                        workspacePicker
                            .presentationBackground(palette.paper)
                            .presentationCompactAdaptation(.popover)
                    }
                Button { syncSettings() } label: {
                    Image(systemName: store.drive.hasSyncError ? "exclamationmark.icloud" : store.drive.connected ? "icloud" : "icloud.slash").font(.title3)
                        .frame(width: 44, height: 44).background(palette.sidebarText.opacity(0.12), in: Circle())
                }.accessibilityLabel(store.drive.hasSyncError ? "Synchronization error. Open synchronization settings" : "Synchronization settings")
                    .accessibilityIdentifier("workspace-sync")
            }.foregroundStyle(palette.sidebarText).padding(.horizontal, 20).padding(.top, 12)
            Text(store.workspace.name).font(.caption.weight(.semibold))
                .foregroundStyle(palette.sidebarText).lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 22)
            ScrollView {
                VStack(spacing: 3) {
                    HStack(spacing: 0) {
                        row(.notes)
                        Button { withAnimation { notesExpanded.toggle() } } label: {
                            Image(systemName: notesExpanded ? "chevron.down" : "chevron.right").font(.caption.weight(.semibold)).padding(14)
                        }.accessibilityLabel(notesExpanded ? "Collapse Notes" : "Expand Notes")
                    }.foregroundStyle(palette.sidebarText).background(store.collection == .notes ? palette.accent.opacity(0.22) : .clear, in: RoundedRectangle(cornerRadius: 11))
                    if notesExpanded { ForEach([NoteCollection.untagged, .todo, .today, .locked, .pinned], id: \.self) { row($0).padding(.leading, 22) } }
                    row(.trash).padding(.top, 7)
                    VStack(spacing: 3) {
                        ForEach(tags.filter(visible), id: \.self) { tag in
                            HStack(spacing: 0) {
                                row(.tag(tag), label: tag.split(separator: "/").last.map(String.init))
                                if store.tags.contains(where: { $0.hasPrefix(tag+"/") }) {
                                    Button { withAnimation { if !collapsed.insert(tag).inserted { collapsed.remove(tag) } } } label: {
                                        Image(systemName: collapsed.contains(tag) ? "chevron.right" : "chevron.down").font(.caption).padding(10)
                                    }.accessibilityLabel("Toggle \(tag)")
                                }
                            }.padding(.leading, CGFloat(tag.filter { $0 == "/" }.count)*16)
                        }
                    }.padding(.top, 18)
                }.padding(.horizontal, 14)
            }
            HStack {
                Button("Archive", systemImage: "archivebox") { select(.archive) }.font(.subheadline)
                Spacer()
                RoundButton(symbol: "slider.horizontal.3", label: "Settings", size: 52, action: settings)
            }.foregroundStyle(palette.sidebarText).padding(20)
        }.frame(maxHeight: .infinity).background(palette.sidebar)
    }

    private var workspacePicker: some View {
        VStack(spacing: 0) {
            ViewThatFits(in: .vertical) {
                workspaceRows.fixedSize(horizontal: false, vertical: true)
                ScrollView { workspaceRows }
            }
            .frame(maxHeight: 300)
            Divider().padding(.horizontal, 16)
            Button {
                choosingWorkspace = false
                manageWorkspaces()
            } label: {
                workspaceRow("Manage workspaces…", symbol: "gearshape")
            }.buttonStyle(.plain)
        }
        .padding(.vertical, 6)
        .frame(width: 250)
        .foregroundStyle(palette.text)
    }

    private var workspaceRows: some View {
        VStack(spacing: 0) {
            ForEach(workspaces.entries) { workspace in
                let selected = workspace.id == store.workspace.id
                Button {
                    choosingWorkspace = false
                    do { try workspaces.open(workspace) }
                    catch { store.errorMessage = error.localizedDescription }
                } label: {
                    workspaceRow(workspace.name, symbol: selected ? "checkmark" : nil)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
    }

    private func workspaceRow(_ title: String, symbol: String?) -> some View {
        HStack(spacing: 12) {
            Text(title)
            Spacer(minLength: 0)
            Color.clear.frame(width: 20, height: 20)
                .overlay {
                    if let symbol {
                        Image(systemName: symbol)
                            .foregroundStyle(symbol == "checkmark" ? palette.accent : palette.muted)
                    }
                }
                .accessibilityHidden(true)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
    }
    private func row(_ collection: NoteCollection, label: String? = nil) -> some View {
        Button { select(collection) } label: {
            Label(label ?? collection.title, systemImage: collection.symbol)
                .font(.body).frame(maxWidth: .infinity, minHeight: 42, alignment: .leading).padding(.horizontal, 12)
                .foregroundStyle(palette.sidebarText)
                .background(store.collection == collection && collection != .notes ? palette.accent.opacity(0.2) : .clear, in: RoundedRectangle(cornerRadius: 10))
        }.buttonStyle(.plain).accessibilityIdentifier("collection-" + collection.title)
    }
    private func visible(_ tag: String) -> Bool {
        !collapsed.contains { parent in tag.hasPrefix(parent+"/") }
    }
}
