import SwiftUI

struct NotePalette: Codable, Equatable, Identifiable {
    var id: String
    var name: String
    var dark: Bool
    var colors: [UInt32]

    static let presets: [Self] = [
        .init(id: "Graphite", name: "Moss", dark: false, colors: [0xFAF9F4, 0x30352C, 0x5C6258, 0x2F7246, 0x2D342F, 0xD3DAD0, 0x256843, 0xD9ECAF]),
        .init(id: "Graphite Dark", name: "Moss Dark", dark: true, colors: [0x20251F, 0xDEE4DA, 0xB8C2B3, 0xA5C778, 0x282F26, 0xC6CFC1, 0xB4D895, 0x4A6038]),
        .init(id: "GitHub Light", name: "Slate Blue", dark: false, colors: [0xFFFFFF, 0x444444, 0x606060, 0x1158A7, 0x2E3235, 0xD1D1D1, 0x1158A7, 0xD3FFA4]),
        .init(id: "Solarized Light", name: "Solarized Light", dark: false, colors: [0xFDF6E3, 0x24434D, 0x485A59, 0x14618A, 0xEDE4CD, 0x3B514F, 0x145F88, 0xF5E0A2]),
        .init(id: "Catppuccin Latte", name: "Catppuccin Latte", dark: false, colors: [0xEFF1F5, 0x34374B, 0x4B5068, 0x6C348E, 0xDCE0E8, 0x454962, 0x5D3286, 0xF3DFAD]),
        .init(id: "One Dark", name: "One Dark", dark: true, colors: [0x282C34, 0xE5E9F0, 0xC0C9D7, 0x76BBF2, 0x21252B, 0xC3CCDA, 0x88C7F8, 0x584B32]),
        .init(id: "Dracula", name: "Dracula", dark: true, colors: [0x282A36, 0xF8F8F2, 0xCBCDE6, 0xBD93F9, 0x1F202A, 0xD1D1EA, 0x8BE9FD, 0x544463]),
        .init(id: "Synthwave 80", name: "Synthwave 80", dark: true, colors: [0x251B37, 0xF8EEFF, 0xDECDEB, 0xFF82DC, 0x1C142C, 0xE0CDF1, 0x7EF8E6, 0x5C3C56])
    ]
    static let colorNames = ["Paper", "Text", "Secondary text", "Accent", "Sidebar", "Sidebar text", "Links", "Highlight"]

    static func custom(from data: Data) -> [Self] {
        let themes = (try? JSONDecoder().decode([Self].self, from: data)) ?? []
        return themes.filter { $0.colors.count == colorNames.count }
    }

    var paper: Color { Color(uiColor: color(0)) }
    var text: Color { Color(uiColor: color(1)) }
    var muted: Color { Color(uiColor: color(2)) }
    var accent: Color { Color(uiColor: color(3)) }
    var sidebar: Color { Color(uiColor: color(4)) }
    var sidebarText: Color { Color(uiColor: color(5)) }
    var links: Color { Color(uiColor: color(6)) }
    var highlight: Color { Color(uiColor: color(7)) }
    var highlightText: Color { readable(on: colors[7]) }

    func highlightColor(_ name: String?) -> (background: UIColor, foreground: Color) {
        let value: UInt32
        switch name {
        case "green": value = dark ? 0x2F5B3D : 0xBDEBB6
        case "red": value = dark ? 0x78373E : 0xFFC9CA
        case "blue": value = dark ? 0x324F7D : 0xC6DEFF
        case "yellow": value = dark ? 0x664F1E : 0xFFE998
        case "purple": value = dark ? 0x573C78 : 0xE5CFFF
        default: return (color(7), highlightText)
        }
        return (UIColor(red: CGFloat(value >> 16 & 255) / 255, green: CGFloat(value >> 8 & 255) / 255,
                        blue: CGFloat(value & 255) / 255, alpha: 1), readable(on: value))
    }

    var accentText: Color { readable(on: colors[3]) }
    var code: Color { text.opacity(0.08) }

    func color(_ index: Int) -> UIColor {
        let value = colors[index]
        return UIColor(red: CGFloat(value >> 16 & 255) / 255, green: CGFloat(value >> 8 & 255) / 255,
                       blue: CGFloat(value & 255) / 255, alpha: 1)
    }

    mutating func setColor(_ color: Color, at index: Int) {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        guard UIColor(color).getRed(&r, green: &g, blue: &b, alpha: &a) else { return }
        colors[index] = (UInt32(clamping: Int(r * 255)) << 16) | (UInt32(clamping: Int(g * 255)) << 8) | UInt32(clamping: Int(b * 255))
    }

    private func readable(on value: UInt32) -> Color {
        let channels = [16, 8, 0].map {
            let channel = Double(value >> $0 & 255) / 255
            return channel <= 0.04045 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
        }
        let luminance = channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722
        return luminance > 0.179 ? .black : .white
    }
}

extension EnvironmentValues {
    @Entry var notePalette = NotePalette.presets[0]
}

struct RoundButton: View {
    let symbol: String
    let label: String
    var size: CGFloat = 44
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 18, weight: .regular))
                .frame(width: size, height: size)
                .background(.regularMaterial, in: Circle())
                .overlay(Circle().strokeBorder(.primary.opacity(0.08)))
                .contentShape(Circle())
        }.buttonStyle(.plain).accessibilityLabel(label)
    }
}

@main
struct BoarNoteApp: App {
    @UIApplicationDelegateAdaptor(ICloudAppDelegate.self) private var appDelegate
    @State private var workspaces = WorkspaceManager()
    @AppStorage("appearance") private var appearance = "system"
    @AppStorage("customPalettes") private var customPalettes = Data()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        let selected = (NotePalette.presets + NotePalette.custom(from: customPalettes)).first { $0.id == appearance }
        WindowGroup {
            ThemedLibrary(store: workspaces.store, selected: selected)
                .id(workspaces.store.workspace.id)
                .environment(workspaces)
                .onOpenURL { workspaces.followNoteLink($0) }
                .preferredColorScheme(CommandLine.arguments.contains("--dark") ? .dark : selected.map { $0.dark ? .dark : .light })
                .onChange(of: phase) { _, value in if value != .active { workspaces.store.flush() } }
        }
    }
}

private struct ThemedLibrary: View {
    let store: LibraryStore
    let selected: NotePalette?
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let palette = selected ?? NotePalette.presets[scheme == .dark ? 1 : 0]
        LibraryView(store: store).tint(palette.accent).environment(\.notePalette, palette)
    }
}
