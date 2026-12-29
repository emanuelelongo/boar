import SwiftUI
import CloudKit
import UniformTypeIdentifiers

struct SettingsView: View {
    enum Page: String, Identifiable {
        case general = "Settings"
        case about = "About"
        case sidebar = "Sidebar"
        case workspaces = "Workspaces"
        case sync = "Workspace Sync"
        case openCloud = "Open from Cloud"
        var id: Self { self }
    }

    @Environment(WorkspaceManager.self) private var workspaces
    let initialPage: Page
    @State private var nextPage: Page?
    private var page: Page { nextPage ?? initialPage }
    @Bindable var store: LibraryStore
    let restoreWelcome: () -> Void
    @Environment(\.notePalette) private var palette
    @AppStorage("appearance") private var appearance = "system"
    @AppStorage("sidebarFilters") private var sidebarFilters = SidebarFilter.defaults
    @AppStorage("customPalettes") private var customPalettes = Data()
    @State private var draft: NotePalette?
    private var custom: [NotePalette] { NotePalette.custom(from: customPalettes) }
    @AppStorage("fontSize") private var fontSize = 18.0
    @AppStorage("keyboardTools") private var keyboardTools = KeyboardTool.defaults
    @Environment(\.dismiss) private var dismiss
    @State private var disconnect = false
    @State private var cloudProvider = CloudProvider.dropbox
    @State private var dropboxFolder: String?
    @State private var s3 = S3Settings()
    @State private var s3Keys = S3Keys()
    @State private var confirmWelcome = false
    @State private var removeWorkspace = false
    @State private var cloudDeletion: Workspace?
    @State private var workspaceName = ""
    @State private var invitation = ""
    @State private var workspaceShare: ICloudSharingSheet?
    @State private var discovery: CloudWorkspaceCatalog?
    @State private var discovering = false
    @State private var deletingCloudWorkspace = false
    @State private var workspaceError = ""
    @State private var exportingWorkspace = false
    @State private var importingWorkspace = false
    @State private var workspaceBackup: BackupDocument?
    var body: some View {
        NavigationStack {
            let form = Form {
                if page == .general {
                    Section {
                        Button { nextPage = .workspaces } label: { Label("Workspaces", systemImage: "square.stack") }
                        Button { nextPage = .sync } label: { Label("Workspace Sync", systemImage: "icloud") }
                        Button { nextPage = .sidebar } label: { Label("Sidebar", systemImage: "sidebar.left") }
                        Button { nextPage = .about } label: { Label("About", systemImage: "info.circle") }
                    }
                    Section("Appearance") {
                        Picker("Theme", selection: $appearance) {
                            Text("System").tag("system")
                            ForEach(NotePalette.presets + custom) { theme in Text(theme.name).tag(theme.id) }
                        }
                        HStack(spacing: 12) {
                            Text("Using " + palette.name).foregroundStyle(.secondary)
                            Button("Customize") { customizeTheme() }.buttonStyle(.borderless)
                            if custom.contains(where: { $0.id == appearance }) {
                                Button("Delete", role: .destructive) {
                                    let remaining = custom.filter { $0.id != appearance }
                                    appearance = "system"
                                    customPalettes = (try? JSONEncoder().encode(remaining)) ?? Data()
                                }.buttonStyle(.borderless)
                            }
                        }
                        VStack(alignment: .leading, spacing: 10) {
                            HStack { Text("Document text size"); Spacer(); Text("\(Int(fontSize)) pt").foregroundStyle(.secondary) }
                            Slider(value: $fontSize, in: 14...28, step: 1)
                            Text("A quiet place to write.").font(.system(size: fontSize)).padding(.vertical, 8)
                        }
                    }
                    Section("Editor") {
                        DisclosureGroup("Keyboard toolbar") {
                            ForEach(KeyboardTool.allCases, id: \.self) { tool in
                                Toggle(isOn: Binding(get: {
                                    keyboardTools.split(separator: ",").contains(Substring(tool.rawValue))
                                }, set: { enabled in
                                    var tools = Set(keyboardTools.split(separator: ",").map(String.init))
                                    if enabled { tools.insert(tool.rawValue) } else { tools.remove(tool.rawValue) }
                                    keyboardTools = KeyboardTool.allCases.map(\.rawValue).filter { tools.contains($0) }.joined(separator: ",")
                                })) { Label(tool.title, systemImage: tool.icon) }
                            }
                            Button("Reset keyboard toolbar") { keyboardTools = KeyboardTool.defaults }
                        }
                    }
                }
                if page == .workspaces {
                    Section("Workspaces") {
                        ForEach(workspaces.entries) { workspace in
                            Button {
                                do { try workspaces.open(workspace) }
                                catch { workspaceError = error.localizedDescription }
                            } label: {
                                HStack {
                                    Text(workspace.name)
                                    Spacer()
                                    if workspace.id == store.workspace.id {
                                        Image(systemName: "checkmark").accessibilityHidden(true)
                                    }
                                }
                            }.accessibilityAddTraits(workspace.id == store.workspace.id ? .isSelected : [])
                        }
                    }
                    Section(store.workspace.name) {
                        Button { nextPage = .sync } label: { Label("Workspace settings", systemImage: "gearshape") }
                        if store.workspace.isDefault {
                            Button("Restore Welcome Note", systemImage: "book.closed") { confirmWelcome = true }
                        }
                    }
                    Section("Add workspace") {
                        TextField("Name", text: $workspaceName)
                        Button("Create workspace", systemImage: "plus") {
                            do { try workspaces.add(name: workspaceName) }
                            catch { workspaceError = error.localizedDescription }
                        }.disabled(workspaceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.drive.busy)
                    }
                    Section {
                        Button("Open from Cloud…", systemImage: "icloud.and.arrow.down") {
                            workspaceError = ""
                            discovery = nil
                            cloudProvider = .dropbox
                            invitation = ""
                            dropboxFolder = nil
                            s3 = S3Settings()
                            s3Keys = S3Keys()
                            #if targetEnvironment(simulator)
                            if CommandLine.arguments.contains("--ui-test"),
                               CommandLine.arguments.contains("--ui-test-icloud-delete") {
                                discovery = .deletionTestCatalog
                            }
                            #endif
                            nextPage = .openCloud
                        }
                    }
                    Section {
                        Button("Import workspace…", systemImage: "square.and.arrow.down") {
                            workspaceError = ""
                            importingWorkspace = true
                        }
                    }
                    if !workspaceError.isEmpty { Text(workspaceError).foregroundStyle(.secondary) }
                }
                if page == .openCloud { openCloudFields }
                if page == .sync {
                    Section(store.workspace.name) {
                        Button("Export workspace…", systemImage: "square.and.arrow.up") {
                            do {
                                workspaceBackup = try BackupDocument(library: store.library, directory: store.directory, workspace: store.workspace)
                                exportingWorkspace = true
                            } catch { workspaceError = error.localizedDescription }
                        }.disabled(store.loadFailed)
                        if !store.workspace.isDefault {
                            Button("Delete workspace…", systemImage: "trash", role: .destructive) {
                                removeWorkspace = true
                            }.disabled(store.drive.busy)
                        }
                        if !workspaceError.isEmpty { Text(workspaceError).foregroundStyle(.secondary) }
                    }
                    Section {
                        if store.drive.connected { Label(store.drive.provider.rawValue, systemImage: "externaldrive.badge.icloud") }
                        if let folder = store.drive.dropboxFolder { LabeledContent("Dropbox folder", value: folder) }
                        if store.drive.busy { ProgressView(store.drive.connected ? "Syncing…" : "Connecting…") }
                        if store.drive.connected {
                            Toggle("Automatic sync", isOn: $store.automaticSync)
                            Button("Sync now", systemImage: "arrow.triangle.2.circlepath") { Task { await store.syncNow() } }.disabled(store.drive.busy)
                            if store.drive.canManageICloudShare {
                                Button("Share workspace…", systemImage: "person.badge.plus") {
                                    Task {
                                        do {
                                            let share = try await store.drive.share(store.workspace)
                                            workspaceShare = ICloudSharingSheet(share: share) { store.errorMessage = $0 }
                                        } catch { store.drive.message = error.localizedDescription; store.drive.hasSyncError = true }
                                    }
                                }.disabled(store.drive.busy || store.drive.lastSync == nil)
                            }
                            if let last = store.drive.lastSync { LabeledContent("Last sync", value: last.formatted(date: .abbreviated, time: .shortened)).font(.callout) }
                            if store.drive.hasSyncError { Text(store.drive.message).font(.callout).foregroundStyle(.secondary) }
                            Button("Disconnect", role: .destructive) { disconnect = true }.disabled(store.drive.busy)
                        } else {
                            Text(store.drive.message).font(.callout).foregroundStyle(.secondary)
                            providerFields
                                .disabled(store.drive.busy)
                            Button("Connect", systemImage: "person.crop.circle.badge.checkmark") {
                                Task {
                                    do {
                                        try await store.drive.connect(cloudProvider, s3: s3, keys: s3Keys, dropboxFolder: dropboxFolder)
                                        s3Keys = S3Keys()
                                        await store.syncNow()
                                    } catch { store.drive.message = error.localizedDescription }
                                }
                            }.disabled(store.drive.busy)
                        }
                    } header: { Text("Synchronization") } footer: {
                        Text("Use the same cloud location on each device. With iCloud, you can invite people to collaborate on a workspace.")
                    }
                }
                if page == .sidebar {
                    Section {
                        ForEach(SidebarFilter.allCases, id: \.self) { filter in
                            Toggle(filter.collection.title, isOn: Binding(get: {
                                sidebarFilters.split(separator: ",").contains(Substring(filter.rawValue))
                            }, set: { visible in
                                var shown = Set(sidebarFilters.split(separator: ",").map { String($0) })
                                if visible { shown.insert(filter.rawValue) }
                                else { shown.remove(filter.rawValue) }
                                sidebarFilters = SidebarFilter.allCases.map(\.rawValue).filter(shown.contains).joined(separator: ",")
                            }))
                            .accessibilityIdentifier("sidebar-filter-" + filter.rawValue)
                        }
                    } header: {
                        Text("Filters")
                    } footer: {
                        Text("Choose which filters appear above the tags in each workspace.")
                    }
                }
                if page == .about {
                    Section {
                        HStack(spacing: 16) {
                            Image("BoarMark").resizable().scaledToFit().frame(width: 56, height: 56)
                                .clipShape(RoundedRectangle(cornerRadius: 13))
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Boar Note").font(.title3.bold()).accessibilityAddTraits(.isHeader)
                                Text("A local-first Markdown notebook.").foregroundStyle(.secondary)
                            }
                        }.padding(.vertical, 8)
                        if let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String {
                            LabeledContent("Version", value: version)
                        }
                        if let build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String {
                            LabeledContent("Build", value: build)
                        }
                        Link("Emanuele Longo", destination: URL(string: "http://apps.0x7f.it/")!)
                    }
                    Section("Links") {
                        Link("Boar Note website", destination: URL(string: "https://boar.0x7f.it/")!)
                        Link("Source code on GitHub", destination: URL(string: "https://github.com/emanuelelongo/boar")!)
                        Link("Support", destination: URL(string: "https://github.com/emanuelelongo/boar/issues")!)
                        Link("Privacy policy", destination: URL(string: "https://boar.0x7f.it/privacy.html")!)
                        Link("License", destination: URL(string: "https://github.com/emanuelelongo/boar/blob/main/LICENSE")!)
                    }
                }
            }
            form
            .id(page)
            .navigationTitle(page.rawValue).navigationBarTitleDisplayMode(.inline)
            .fileExporter(isPresented: $exportingWorkspace, document: workspaceBackup,
                          contentType: .zip, defaultFilename: store.workspace.name + ".workspace") { result in
                if case .failure(let error) = result { workspaceError = error.localizedDescription }
                workspaceBackup = nil
            }
            .fileImporter(isPresented: $importingWorkspace, allowedContentTypes: [.zip]) { result in
                do { try workspaces.importWorkspace(result.get()) }
                catch { workspaceError = error.localizedDescription }
            }
            .toolbar {
                if nextPage != nil {
                    ToolbarItem(placement: .cancellationAction) { Button("Back") { nextPage = page == .openCloud && initialPage != .workspaces ? .workspaces : nil } }
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .task {
                if initialPage == .openCloud {
                    cloudProvider = .iCloud
                    discovering = true
                    defer { discovering = false }
                    do { discovery = try await store.drive.discover(.iCloud, s3: s3, keys: s3Keys) }
                    catch { workspaceError = error.localizedDescription }
                }
            }
            .sheet(item: $workspaceShare) { $0 }
            .sheet(item: $draft) { theme in
                PaletteEditor(theme: theme) { updated in
                    var themes = custom
                    if let index = themes.firstIndex(where: { $0.id == updated.id }) { themes[index] = updated }
                    else { themes.append(updated) }
                    customPalettes = (try? JSONEncoder().encode(themes)) ?? Data()
                    appearance = updated.id
                }
            }
            .confirmationDialog("Delete workspace?", isPresented: $removeWorkspace, titleVisibility: .visible) {
                Button("Delete workspace", role: .destructive) {
                    do { try workspaces.removeCurrent() }
                    catch { workspaceError = error.localizedDescription }
                }
            } message: { Text("“\(store.workspace.name)” and its local notes will be deleted from this device. The cloud copy is kept.") }
            .confirmationDialog("Disconnect synchronization?", isPresented: $disconnect, titleVisibility: .visible) {
                Button("Disconnect", role: .destructive) { store.drive.disconnect() }
            } message: { Text("Your local notes and the cloud copy are kept.") }
            .alert("Delete workspace from iCloud?", isPresented: Binding(
                get: { cloudDeletion != nil },
                set: { if !$0 { cloudDeletion = nil } }
            ), presenting: cloudDeletion) { workspace in
                Button("Cancel", role: .cancel) {}
                Button("Delete from iCloud", role: .destructive) {
                    guard !discovering, !deletingCloudWorkspace, let catalog = discovery else { return }
                    deletingCloudWorkspace = true
                    workspaceError = ""
                    Task {
                        defer { deletingCloudWorkspace = false }
                        do {
                            let warning = try await workspaces.deleteFromICloud(workspace, catalog: catalog)
                            discovery?.remove(workspace)
                            workspaceError = warning ?? ""
                        } catch { workspaceError = error.localizedDescription }
                    }
                }
            } message: { workspace in
                Text("This permanently deletes the cloud notes and attachments in “\(workspace.name)” and ends sharing. Copies on devices stay available.")
            }
            .confirmationDialog("Restore the welcome note?", isPresented: $confirmWelcome, titleVisibility: .visible) {
                Button("Restore Welcome Note") {
                    restoreWelcome()
                    dismiss()
                }
            } message: { Text("This replaces any changes to the welcome note.") }
        }
    }

    private var openCloudFields: some View {
        Section {
            if deletingCloudWorkspace {
                ProgressView("Deleting workspace from iCloud…")
            } else if discovering {
                ProgressView("Connecting to cloud storage…")
            } else if let discovery {
                if discovery.entries.isEmpty { Text("No workspaces found in this cloud location.") }
                ForEach(discovery.entries) { workspace in
                    let alreadyOnDevice = workspaces.entries.contains { $0.id == workspace.id }
                    HStack {
                        Button {
                            discovering = true
                            workspaceError = ""
                            Task {
                                defer { discovering = false }
                                do {
                                    try await workspaces.openFromCloud(workspace, catalog: discovery)
                                    dismiss()
                                } catch { workspaceError = error.localizedDescription }
                            }
                        } label: {
                            if alreadyOnDevice {
                                LabeledContent(workspace.name, value: "On this device")
                            } else {
                                Text(workspace.name)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .buttonStyle(.borderless)
                        .disabled(alreadyOnDevice)
                        if discovery.canDelete(workspace) {
                            Button(role: .destructive) {
                                cloudDeletion = workspace
                            } label: {
                                Image(systemName: "trash")
                                    .frame(width: 44, height: 44)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Delete \(workspace.name) from iCloud")
                        }
                    }
                }
                Button("Change cloud connection…") { self.discovery = nil }
            } else {
                providerFields
                if cloudProvider == .iCloud {
                    TextField("Invitation link (optional)", text: $invitation)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                }
                Button("Find workspaces", systemImage: "magnifyingglass") {
                    discovering = true
                    workspaceError = ""
                    Task {
                        defer { discovering = false }
                        do {
                            discovery = try await store.drive.discover(cloudProvider, s3: s3, keys: s3Keys, dropboxFolder: dropboxFolder, invitation: invitation)
                            invitation = ""
                            s3Keys = S3Keys()
                        } catch { workspaceError = error.localizedDescription }
                    }
                }
            }
            if !workspaceError.isEmpty { Text(workspaceError).foregroundStyle(.secondary) }
        }
    }

    @ViewBuilder private var providerFields: some View {
        Picker("Provider", selection: $cloudProvider) {
            ForEach(CloudProvider.allCases) { Text($0.rawValue).tag($0) }
        }.accessibilityIdentifier("cloud-provider")
        if cloudProvider == .s3 {
            Group {
                TextField("Endpoint", text: $s3.endpoint)
                TextField("Region", text: $s3.region)
                TextField("Bucket", text: $s3.bucket)
                TextField("Prefix", text: $s3.prefix)
                TextField("Access key ID", text: $s3Keys.access)
                SecureField("Secret access key", text: $s3Keys.secret).textContentType(.oneTimeCode)
            }
            .textInputAutocapitalization(.never).autocorrectionDisabled()
            Toggle("Path-style addressing", isOn: $s3.path_style)
        } else if cloudProvider == .dropbox {
            Picker("Dropbox access", selection: Binding(
                get: { dropboxFolder != nil },
                set: { full in dropboxFolder = full ? (dropboxFolder ?? "") : nil }
            )) {
                Text("App folder").tag(false)
                Text("Full Dropbox").tag(true)
            }.accessibilityIdentifier("dropbox-access")
            if dropboxFolder != nil {
                TextField("Dropbox folder", text: Binding(get: { dropboxFolder ?? "" }, set: { dropboxFolder = $0 }),
                          prompt: Text("/Shared/Team"))
                    .accessibilityLabel("Dropbox folder").accessibilityIdentifier("dropbox-folder")
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                Text("Dropbox grants access to the whole account. Boar Note syncs within the chosen folder.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    private func customizeTheme() {
        var theme = palette
        if !custom.contains(where: { $0.id == appearance }) {
            var number = 1
            while custom.contains(where: { $0.name == "Custom \(number)" }) { number += 1 }
            theme.id = UUID().uuidString
            theme.name = "Custom \(number)"
        }
        draft = theme
    }
}

private struct PaletteEditor: View {
    @State var theme: NotePalette
    let save: (NotePalette) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                TextField("Theme name", text: $theme.name)
                Picker("Appearance", selection: $theme.dark) {
                    Text("Light").tag(false)
                    Text("Dark").tag(true)
                }
                Section("Colors") {
                    ForEach(NotePalette.colorNames.indices, id: \.self) { index in
                        ColorPicker(NotePalette.colorNames[index], selection: Binding(
                            get: { Color(uiColor: theme.color(index)) },
                            set: { theme.setColor($0, at: index) }
                        ), supportsOpacity: false)
                    }
                }
            }
            .navigationTitle("Customize theme").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        theme.name = theme.name.trimmingCharacters(in: .whitespacesAndNewlines)
                        save(theme)
                        dismiss()
                    }.disabled(theme.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .preferredColorScheme(theme.dark ? .dark : .light)
        .tint(theme.accent)
    }
}


private struct ICloudSharingSheet: UIViewControllerRepresentable, Identifiable {
    let share: CKShare
    let reportError: (String) -> Void
    var id: CKRecord.ID { share.recordID }

    func makeCoordinator() -> Coordinator { Coordinator(reportError: reportError) }

    func makeUIViewController(context: Context) -> UICloudSharingController {
        let controller = UICloudSharingController(share: share, container: CKContainer(identifier: BoarCloudContainerID))
        controller.availablePermissions = [.allowPrivate, .allowReadWrite]
        controller.delegate = context.coordinator
        return controller
    }

    func updateUIViewController(_ controller: UICloudSharingController, context: Context) {}

    final class Coordinator: NSObject, UICloudSharingControllerDelegate {
        let reportError: (String) -> Void

        init(reportError: @escaping (String) -> Void) { self.reportError = reportError }

        func itemTitle(for csc: UICloudSharingController) -> String? { csc.share?[CKShare.SystemFieldKey.title] as? String }

        func cloudSharingController(_ csc: UICloudSharingController, failedToSaveShareWithError error: any Error) {
            reportError(error.localizedDescription)
        }
    }
}
