import SwiftUI
import CoreGraphics

struct MarkdownBlock: Identifiable, Equatable {
    enum Kind: Equatable {
        case heading(Int), prose, quote, callout(Callout, String), bullet(Int), todo(Bool)
        case code(String), graphic(String), table(MarkdownTable), image(String), rule, footnote(String), ordered(Int, String)
    }
    enum Callout: String {
        case note, tip, important, warning, caution

        var symbol: String {
            switch self {
            case .note: "info.circle"
            case .tip: "sparkle"
            case .important: "exclamationmark.bubble"
            case .warning: "exclamationmark.triangle"
            case .caution: "exclamationmark.octagon"
            }
        }

        var color: Color {
            switch self {
            case .note: .blue
            case .tip: .green
            case .important: .purple
            case .warning: .orange
            case .caution: .red
            }
        }

        static func parse(_ header: String) -> (Self, String)? {
            guard header.hasPrefix("[!"), let end = header.firstIndex(of: "]"),
                  let kind = Self(rawValue: header[header.index(header.startIndex, offsetBy: 2)..<end].lowercased())
            else { return nil }
            let rest = header[header.index(after: end)...]
            guard rest.isEmpty || rest.first?.isWhitespace == true else { return nil }
            let title = rest.trimmingCharacters(in: .whitespaces)
            return (kind, title.isEmpty ? kind.rawValue.capitalized : title)
        }
    }
    let id: Int
    var text: String
    var kind: Kind
    var lineCount = 1

    func matchesHeading(_ anchor: String) -> Bool {
        if case .heading = kind { return Markdown.headingAnchor(text) == anchor }
        return false
    }

    static func parse(_ body: String) -> [MarkdownBlock] {
        let lines = Markdown.lines(body)
        var result: [MarkdownBlock] = []; var i = 0
        while i < lines.count {
            let raw = lines[i], line = raw.trimmingCharacters(in: .whitespaces)
            let source = i
            let depth = raw.prefix(while: { $0 == " " || $0 == "\t" }).reduce(0) { $0 + ($1 == "\t" ? 4 : 1) } / 2
            if line.isEmpty { i += 1; continue }
            if line.hasPrefix("```") || line.hasPrefix("~~~") {
                let fence = String(line.prefix(3)); let lang = line.dropFirst(3).trimmingCharacters(in: .whitespaces).lowercased()
                i += 1; var code: [String] = []
                while i < lines.count && !lines[i].trimmingCharacters(in: .whitespaces).hasPrefix(fence) { code.append(lines[i]); i += 1 }
                result.append(.init(id: source, text: code.joined(separator: "\n"), kind: ["math", "mermaid"].contains(lang) ? .graphic(lang) : .code(lang), lineCount: min(i + 1, lines.count) - source))
            } else if line.hasPrefix("!["), let path = Markdown.images(in: line).first {
                result.append(.init(id: source, text: "", kind: .image(path)))
            } else if let table = MarkdownTable.parse(lines, at: i) {
                i = table.source.upperBound
                result.append(.init(id: source, text: "", kind: .table(table), lineCount: table.source.count))
                continue
            } else if line == "$$", let end = lines[(i+1)...].firstIndex(where: { $0.trimmingCharacters(in: .whitespaces) == "$$" }) {
                result.append(.init(id: source, text: lines[(i+1)..<end].joined(separator: "\n"), kind: .graphic("math"), lineCount: end + 1 - source))
                i = end + 1
                continue
            } else if let match = Markdown.matches(#"^\[\^([^\]]+)\]:\s*(.*)$"#, in: line).first {
                let text = line as NSString
                let label = text.substring(with: match.range(at: 1))
                var content = [text.substring(with: match.range(at: 2))]
                i += 1
                while i < lines.count && (lines[i].hasPrefix("    ") || lines[i].hasPrefix("\t")) {
                    content.append(lines[i].trimmingCharacters(in: .whitespaces))
                    i += 1
                }
                result.append(.init(id: source, text: content.joined(separator: "\n"), kind: .footnote(label), lineCount: i - source))
                continue
            } else if ["---", "***", "___"].contains(line) { result.append(.init(id: source, text: "", kind: .rule)) }
            else {
                let hashes = line.prefix(while: { $0 == "#" }).count
                if hashes > 0 && hashes <= 6 && line.dropFirst(hashes).hasPrefix(" ") {
                    result.append(.init(id: source, text: String(line.dropFirst(hashes+1)), kind: .heading(hashes)))
                } else if line.hasPrefix(">") {
                    let quote = line.dropFirst().trimmingCharacters(in: .whitespaces)
                    let firstQuote = i == 0 || !lines[i - 1].trimmingCharacters(in: .whitespaces).hasPrefix(">")
                    if firstQuote, let (kind, title) = Callout.parse(quote) {
                        i += 1
                        var content: [String] = []
                        while i < lines.count {
                            let next = lines[i].trimmingCharacters(in: .whitespaces)
                            guard next.hasPrefix(">") else { break }
                            content.append(next.dropFirst().trimmingCharacters(in: .whitespaces))
                            i += 1
                        }
                        result.append(.init(id: source, text: content.joined(separator: "\n"), kind: .callout(kind, title), lineCount: i - source))
                        continue
                    }
                    result.append(.init(id: source, text: quote, kind: .quote))
                } else if line.range(of: #"^[-*+] \[[ xX]\] "#, options: .regularExpression) != nil {
                    result.append(.init(id: source, text: String(line.dropFirst(6)), kind: .todo(line.dropFirst(3).first != " ")))
                } else if line.range(of: #"^[-*+] "#, options: .regularExpression) != nil {
                    result.append(.init(id: source, text: String(line.dropFirst(2)), kind: .bullet(depth)))
                } else if let match = Markdown.matches(#"^(\d+[.)])\s+(.+)$"#, in: line).first {
                    let text = line as NSString
                    result.append(.init(id: source, text: text.substring(with: match.range(at: 2)),
                                        kind: .ordered(depth, text.substring(with: match.range(at: 1)))))
                } else {
                    result.append(.init(id: source, text: String(line.replacingOccurrences(of: "<br>", with: "\n")), kind: .prose))
                }
            }
            i += 1
        }
        return result
    }

}

struct MarkdownView: View {
    static let bulletIndent: CGFloat = 28
    @Environment(\.notePalette) private var palette
    let bodyText: String
    let store: LibraryStore
    let fontSize: Double
    var titlePinned: Binding<Bool> = .constant(false)
    var scrollToTopRequest = 0
    var embeddedBlock: MarkdownBlock?
    var openDrawing: ((UIImage) -> Void)?
    @Environment(\.colorScheme) private var colorScheme
    @State private var footnoteOrigins: [String: Int] = [:]

    var body: some View {
        if let embeddedBlock {
            blockView(embeddedBlock)
        } else {
            reader
        }
    }

    @ViewBuilder private var reader: some View {
        var linkDefinitions: [String: String] = [:]
        let blocks = MarkdownBlock.parse(bodyText).filter { block in
            guard case .prose = block.kind,
                  let (label, destination) = Markdown.referenceDefinition(block.text) else { return true }
            if linkDefinitions[label] == nil { linkDefinitions[label] = destination }
            return false
        }
        ScrollViewReader { reader in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 18) {
                    ForEach(blocks) { block in
                        blockView(block, linkDefinitions: linkDefinitions).frame(maxWidth: .infinity, alignment: .leading)
                            .onScrollVisibilityChange(threshold: 0.01) { visible in
                                if block.id == blocks.first?.id { titlePinned.wrappedValue = !visible }
                            }
                            .environment(\.openURL, OpenURLAction { url in
                                guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
                                      let value = parts.queryItems?.first?.value else { return .systemAction }
                                switch parts.scheme {
                                case "boarnote-note":
                                    store.followLink(.note(value))
                                case "boarnote-heading":
                                    if let target = blocks.first(where: { $0.matchesHeading(value) }) {
                                        withAnimation { reader.scrollTo(target.id, anchor: .center) }
                                    }
                                case "boarnote-footnote":
                                    if parts.host == "reference" {
                                        if let origin = footnoteOrigins[value] ?? blocks.first(where: { $0.text.contains("[^" + value + "]") })?.id {
                                            withAnimation { reader.scrollTo(origin, anchor: .center) }
                                        }
                                    } else if let target = blocks.first(where: {
                                        if case .footnote(let label) = $0.kind { return label == value }
                                        return false
                                    }) {
                                        footnoteOrigins[value] = block.id
                                        withAnimation { reader.scrollTo(target.id, anchor: .center) }
                                    }
                                default: return .systemAction
                                }
                                return .handled
                            })
                    }
                }.font(.system(size: fontSize)).lineSpacing(6).foregroundStyle(palette.text).tint(palette.links)
                    .frame(maxWidth: 720).padding(.horizontal, 26).padding(.vertical, 24).frame(maxWidth: .infinity)
            }
            .onChange(of: scrollToTopRequest) { _, _ in
                guard let first = blocks.first else { return }
                withAnimation { reader.scrollTo(first.id, anchor: .top) }
            }
        }
        .background(palette.paper)
    }

    private func inline(_ text: String, linkDefinitions: [String: String]) -> Text {
        let source = text as NSString
        let code = Markdown.matches(#"`[^`\n]+`"#, in: text).map(\.range)
        let math = Markdown.matches(#"(?<![\\$])\$([^$\n]+)\$(?!\$)"#, in: text).filter { match in
            !code.contains { NSIntersectionRange($0, match.range).length > 0 }
        }
        var result = Text("")
        var offset = 0
        for match in math {
            guard let image = MarkdownGraphic.image(source.substring(with: match.range(at: 1)), kind: "inline", dark: colorScheme == .dark, size: fontSize) else { continue }
            result = result + Text(inlineAttributes(source.substring(with: NSRange(location: offset, length: match.range.location - offset)), linkDefinitions: linkDefinitions))
                + Text(Image(uiImage: image)).baselineOffset(-2).accessibilityLabel("Mathematical formula")
            offset = NSMaxRange(match.range)
        }
        return result + Text(inlineAttributes(source.substring(from: offset), linkDefinitions: linkDefinitions))
    }

    private func inlineAttributes(_ text: String, linkDefinitions: [String: String]) -> AttributedString {
        let source = text as NSString
        let code = Markdown.matches(#"`[^`\n]+`"#, in: text).map(\.range)
        let links = Markdown.links(in: text)
        let internalLinks = links.compactMap { span -> (NSRange, String)? in
            if case .web = span.target { return nil }
            let url = span.target.url.absoluteString.replacingOccurrences(of: "(", with: "%28").replacingOccurrences(of: ")", with: "%29")
            let label = source.substring(with: span.label).replacingOccurrences(of: "[", with: "\\[").replacingOccurrences(of: "]", with: "\\]")
            return (span.source, "[\(label)](\(url))")
        }
        let footnotes = Markdown.matches(#"\[\^([^\]]+)\]"#, in: text).compactMap { match -> (NSRange, String)? in
            guard !code.contains(where: { NSIntersectionRange($0, match.range).length > 0 }),
                  !internalLinks.contains(where: { NSIntersectionRange($0.0, match.range).length > 0 }) else { return nil }
            let label = source.substring(with: match.range(at: 1))
            return (match.range, "[\(label)](\(footnoteURL(label, host: "definition").absoluteString))")
        }
        let value = NSMutableString(string: text)
        let references = Markdown.referenceLinks(in: text, definitions: linkDefinitions,
            excluding: code + links.map(\.source) + footnotes.map(\.0))
        for (range, replacement) in (internalLinks + footnotes + references).sorted(by: { $0.0.location > $1.0.location }) {
            value.replaceCharacters(in: range, with: replacement)
        }
        var rich = (try? AttributedString(markdown: value as String, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(value as String)
        for (pattern, underline) in [(#"(?<!~)~([^~\n]+)~(?!~)"#, true), (Markdown.highlightPattern, false)] {
            let plain = String(rich.characters) as NSString
            for match in Markdown.matches(pattern, in: plain as String).reversed() {
                guard let range = Range(match.range, in: rich),
                      let inner = Range(match.range(at: underline ? 1 : 2), in: rich),
                      !rich[range].runs.contains(where: { $0.inlinePresentationIntent?.contains(.code) == true }) else { continue }
                var replacement = AttributedString(rich[inner])
                if underline { replacement.underlineStyle = .single }
                else {
                    let name = match.range(at: 1)
                    let colors = palette.highlightColor(name.location == NSNotFound ? nil : plain.substring(with: name))
                    replacement.backgroundColor = Color(uiColor: colors.background)
                    replacement.foregroundColor = colors.foreground
                }
                rich.replaceSubrange(range, with: replacement)
            }
        }
        return rich
    }

    private func footnoteURL(_ label: String, host: String) -> URL {
        var url = URLComponents()
        url.scheme = "boarnote-footnote"
        url.host = host
        url.queryItems = [URLQueryItem(name: "label", value: label)]
        var result = url.url!
        if let encoded = URL(string: result.absoluteString.replacingOccurrences(of: "(", with: "%28").replacingOccurrences(of: ")", with: "%29")) {
            result = encoded
        }
        return result
    }
    @ViewBuilder private func blockView(_ block: MarkdownBlock, linkDefinitions: [String: String] = [:]) -> some View {
        let inline: (String) -> Text = { self.inline($0, linkDefinitions: linkDefinitions) }
        switch block.kind {
        case .heading(let level):
            inline(block.text).font(.system(size: fontSize * (level == 1 ? 1.65 : level == 2 ? 1.3 : 1.1), weight: .bold, design: .rounded)).padding(.top, block.id == 0 ? 0 : 13)
        case .prose:
            if block.text.hasPrefix("#"), !block.text.contains(" ") {
                Text(block.text).foregroundStyle(.secondary).padding(.horizontal, 9).padding(.vertical, 4).background(.quaternary, in: Capsule())
            } else { inline(block.text) }
        case .quote:
            HStack(alignment: .top, spacing: 12) { RoundedRectangle(cornerRadius: 2).fill(palette.accent).frame(width: 3); inline(block.text).italic().foregroundStyle(palette.muted) }.fixedSize(horizontal: false, vertical: true)
        case .callout(let kind, let title):
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Image(systemName: kind.symbol).foregroundStyle(kind.color)
                    inline(title).fontWeight(.semibold)
                }
                if !block.text.isEmpty { inline(block.text) }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(kind.color.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
            .overlay(alignment: .leading) {
                Capsule().fill(kind.color).frame(width: 3).padding(.vertical, 5)
            }
        case .bullet(let depth):
            HStack(alignment: .firstTextBaseline, spacing: 10) { Text(depth%2 == 0 ? "•" : "◦").foregroundStyle(palette.accent); inline(block.text) }.padding(.leading, CGFloat(depth) * Self.bulletIndent)
        case .todo(let done):
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: done ? "checkmark.square.fill" : "square").foregroundStyle(done ? palette.accent : .secondary)
                    .font(.system(size: max(17, fontSize * 1.05), weight: .medium))
                    .alignmentGuide(.firstTextBaseline) { dimensions in
                        (dimensions.height + UIFont.systemFont(ofSize: fontSize).capHeight) / 2
                    }
                    .accessibilityLabel(done ? "Completed" : "Incomplete")
                inline(block.text).strikethrough(done).foregroundStyle(done ? palette.muted : palette.text)
            }
        case .code(let language):
            VStack(alignment: .leading, spacing: 10) {
                HStack { Text(language.isEmpty ? "Code" : language).font(.caption).foregroundStyle(.secondary); Spacer(); Button("Copy", systemImage: "document.on.document") { UIPasteboard.general.string = block.text }.labelStyle(.iconOnly) }
                ScrollView(.horizontal) { Text(block.text).font(.system(size: fontSize*0.88, design: .monospaced)).fixedSize(horizontal: true, vertical: false) }
            }.padding(16).background(palette.code, in: RoundedRectangle(cornerRadius: 12))
        case .graphic(let kind):
            GraphicsBlock(source: block.text, kind: kind, fontSize: fontSize)
        case .footnote(let label):
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Link(label + " ↑", destination: footnoteURL(label, host: "reference")).fontWeight(.semibold)
                    .accessibilityLabel("Back to footnote " + label)
                inline(block.text)
            }.font(.callout)
        case .ordered(let depth, let marker):
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(marker).monospacedDigit().foregroundStyle(palette.accent)
                inline(block.text)
            }.padding(.leading, CGFloat(depth)*24)
        case .table(let table):
            VStack(alignment: .trailing, spacing: 8) {
                ScrollView(.horizontal) {
                    Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                        ForEach(Array(table.rows.enumerated()), id: \.offset) { index, cells in
                            GridRow { ForEach(cells.indices, id: \.self) { column in
                                inline(cells[column]).fontWeight(index == 0 ? .semibold : .regular)
                                    .frame(minWidth: 100, maxWidth: .infinity, minHeight: 44, maxHeight: .infinity, alignment: cellAlignment(table.markers[column]))
                                    .padding(.horizontal, 10)
                                    .background(index == 0 ? Color.primary.opacity(0.07) : .clear)
                                    .border(Color.primary.opacity(0.12), width: 0.5)
                            } }
                        }
                    }
                }
            }
        case .image(let path):
            if let url = store.attachment(path), let image = UIImage(contentsOfFile: url.path) {
                if path.hasSuffix(".excalidraw.png"), let openDrawing {
                    Button { openDrawing(image) } label: {
                        Image(uiImage: image).resizable().scaledToFit()
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .overlay(alignment: .bottomTrailing) {
                                Image(systemName: "arrow.up.left.and.arrow.down.right")
                                    .font(.body.weight(.semibold))
                                    .frame(width: 44, height: 44)
                                    .background(.regularMaterial, in: Circle())
                                    .padding(8)
                            }
                    }.buttonStyle(.plain).accessibilityLabel("Open Excalidraw drawing")
                } else {
                    Image(uiImage: image).resizable().scaledToFit().clipShape(RoundedRectangle(cornerRadius: 10))
                }
            }
            else { Label("Image not available on this device", systemImage: "photo").font(.callout).foregroundStyle(.secondary) }
        case .rule: Divider().padding(.vertical, 8)
        }
    }
    private func cellAlignment(_ marker: String) -> Alignment {
        if marker.hasPrefix(":") && marker.hasSuffix(":") { return .center }
        return marker.hasSuffix(":") ? .trailing : .leading
    }

}

struct InlineMarkdownTable: View {
    @Environment(\.notePalette) private var palette
    private struct Cell: Hashable { var row: Int; var column: Int }
    @FocusState private var focused: Cell?
    @State private var selected = Cell(row: 0, column: 0)
    @State private var table: MarkdownTable
    let source: MarkdownTable
    let save: (MarkdownTable) -> Void
    let showSource: () -> Void
    let focusRow: (Int?) -> Void

    init(table: MarkdownTable, save: @escaping (MarkdownTable) -> Void, showSource: @escaping () -> Void, focusRow: @escaping (Int?) -> Void) {
        source = table
        _table = State(initialValue: table)
        self.save = save
        self.showSource = showSource
        self.focusRow = focusRow
    }

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            Menu {
                Button("Show Markdown", systemImage: "chevron.left.forwardslash.chevron.right") { showSource() }
                Button("Copy Markdown", systemImage: "document.on.document") { UIPasteboard.general.string = table.markdown.joined(separator: "\n") }
                Button("Copy tab-separated cells", systemImage: "tablecells") {
                    UIPasteboard.general.string = table.rows.map { $0.joined(separator: "\t") }.joined(separator: "\n")
                }
                Divider()
                Button("Insert row above", systemImage: "arrow.up") { insertRow(at: max(1, selected.row)) }.disabled(selected.row == 0)
                Button("Insert row below", systemImage: "arrow.down") { insertRow(at: selected.row + 1) }
                Button("Insert column before", systemImage: "arrow.left") { insertColumn(at: selected.column) }
                Button("Insert column after", systemImage: "arrow.right") { insertColumn(at: selected.column + 1) }
                Menu("Move") {
                    Button("Row up", systemImage: "arrow.up") { moveRow(-1) }.disabled(selected.row < 2)
                    Button("Row down", systemImage: "arrow.down") { moveRow(1) }.disabled(selected.row == 0 || selected.row == table.rows.count - 1)
                    Button("Column left", systemImage: "arrow.left") { moveColumn(-1) }.disabled(selected.column == 0)
                    Button("Column right", systemImage: "arrow.right") { moveColumn(1) }.disabled(selected.column == table.markers.count - 1)
                }
                Picker("Column alignment", selection: Binding(get: {
                    let marker = table.markers[selected.column]
                    if marker.hasPrefix(":") && marker.hasSuffix(":") { return ":---:" }
                    return marker.hasSuffix(":") ? "---:" : ":---"
                }, set: { table.markers[selected.column] = $0 })) {
                    Text("Left").tag(":---")
                    Text("Center").tag(":---:")
                    Text("Right").tag("---:")
                }
                Divider()
                Button("Delete row", systemImage: "trash", role: .destructive) {
                    focused = nil
                    table.rows.remove(at: selected.row)
                    selected.row = min(selected.row, table.rows.count - 1)
                }.disabled(selected.row == 0)
                Button("Delete column", systemImage: "trash", role: .destructive) {
                    focused = nil
                    var replacement = table
                    replacement.markers.remove(at: selected.column)
                    for row in replacement.rows.indices { replacement.rows[row].remove(at: selected.column) }
                    table = replacement
                    selected.column = min(selected.column, replacement.markers.count - 1)
                }.disabled(table.markers.count == 1)
            } label: {
                Image(systemName: "ellipsis").font(.body.weight(.semibold)).frame(width: 44, height: 44)
            }.accessibilityLabel("Table options")
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                    ForEach(table.rows.indices, id: \.self) { row in
                        GridRow {
                            ForEach(table.markers.indices, id: \.self) { column in
                                TextField(" ", text: Binding(get: {
                                    table.rows.indices.contains(row) && table.markers.indices.contains(column) ? table.rows[row][column] : ""
                                }, set: { value in
                                    if table.rows.indices.contains(row) && table.markers.indices.contains(column) {
                                        table.rows[row][column] = value
                                    }
                                }))
                                    .focused($focused, equals: Cell(row: row, column: column))
                                    .onSubmit { focused = nil }
                                    .accessibilityLabel(row == 0 ? "Header, column \(column + 1)" : "Row \(row), column \(column + 1)")
                                    .fontWeight(row == 0 ? .semibold : .regular)
                                    .multilineTextAlignment(table.markers[column].hasSuffix(":")
                                        ? (table.markers[column].hasPrefix(":") ? .center : .trailing) : .leading)
                                    .padding(.horizontal, 10).frame(width: 145, height: 48)
                                    .background(row == selected.row || column == selected.column ? palette.accent.opacity(0.12) : .clear)
                                    .border(.secondary.opacity(0.25), width: 0.5)
                            }
                        }
                    }
                }
            }
            .frame(height: CGFloat(table.rows.count) * 48)
        }
        .onChange(of: focused) { _, cell in
            if let cell { selected = cell }
            focusRow(cell?.row)
        }
        .onChange(of: source) { _, new in
            if table.markdown != new.markdown { table = new }
        }
        .onChange(of: table) { _, table in
            if table.markdown != source.markdown { save(table) }
            selected.row = min(selected.row, table.rows.count - 1)
            selected.column = min(selected.column, table.markers.count - 1)
        }
    }

    private func moveRow(_ direction: Int) {
        let target = selected.row + direction
        table.rows.swapAt(selected.row, target)
        selected.row = target
        focused = selected
    }

    private func moveColumn(_ direction: Int) {
        let target = selected.column + direction
        var replacement = table
        replacement.markers.swapAt(selected.column, target)
        for row in replacement.rows.indices { replacement.rows[row].swapAt(selected.column, target) }
        table = replacement
        selected.column = target
        focused = selected
    }

    private func insertRow(at row: Int) {
        table.rows.insert(Array(repeating: "", count: table.markers.count), at: row)
        selected.row = row
        focused = selected
    }

    private func insertColumn(at column: Int) {
        var replacement = table
        replacement.markers.insert("---", at: column)
        for row in replacement.rows.indices { replacement.rows[row].insert("", at: column) }
        table = replacement
        selected.column = column
        focused = selected
    }
}

enum MarkdownGraphic {
    private static let cache = NSCache<NSString, UIImage>()

    static func image(_ source: String, kind: String, dark: Bool, size: Double) -> UIImage? {
        let scale = kind == "mermaid" ? 1.0 : 2.0
        let key = "\(kind):\(dark):\(size):\(source)" as NSString
        if let image = cache.object(forKey: key) { return image }
        var result: UIImage?
        let ok = withUnsafeMutablePointer(to: &result) { pointer in
            source.withCString { text in
                kind.withCString { language in
                    boarnote_render_graphic(text, language, dark, UInt32(size * scale), { context, bytes, count, width, height in
                        guard let provider = CGDataProvider(data: Data(bytes: bytes, count: count) as CFData),
                              let image = CGImage(width: Int(width), height: Int(height), bitsPerComponent: 8, bitsPerPixel: 32,
                                                  bytesPerRow: Int(width) * 4, space: CGColorSpaceCreateDeviceRGB(),
                                                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                                                  provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
                        else { return }
                        context.assumingMemoryBound(to: Optional<UIImage>.self).pointee = UIImage(cgImage: image)
                    }, UnsafeMutableRawPointer(pointer))
                }
            }
        }
        guard ok, let image = result?.cgImage else { return nil }
        let scaled = UIImage(cgImage: image, scale: scale, orientation: .up)
        cache.countLimit = 64
        cache.setObject(scaled, forKey: key)
        return scaled
    }
}

private struct GraphicsBlock: View {
    let source: String
    let kind: String
    let fontSize: Double
    @Environment(\.colorScheme) private var colorScheme
    @State private var image: UIImage?
    @State private var failed = false

    var body: some View {
        let title = kind == "mermaid" ? "Mermaid diagram" : "Mathematical formula"
        let dark = colorScheme == .dark
        Group {
            if let image {
                Image(uiImage: image).resizable().aspectRatio(contentMode: .fit)
                    .frame(maxWidth: image.size.width).accessibilityLabel(title)
            } else if failed {
                Label("Could not render \(title.lowercased())", systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.secondary)
                Text(source).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
            } else { ProgressView().accessibilityLabel(title) }
        }
        .task(id: "\(dark):\(fontSize):\(kind):\(source)") {
            failed = false
            let rendered = await Task.detached { MarkdownGraphic.image(source, kind: kind, dark: dark, size: fontSize) }.value
            guard !Task.isCancelled else { return }
            image = rendered
            failed = rendered == nil
        }
    }
}

struct DrawingPreview: Identifiable {
    let id = UUID()
    let image: UIImage

    static func standalonePath(in body: String, noteID: String) -> String? {
        guard body.hasPrefix("# "), let newline = body.firstIndex(of: "\n") else { return nil }
        let marker = body[body.index(after: newline)...].trimmingCharacters(in: .whitespacesAndNewlines)
        let prefix = "![Drawing canvas]("
        guard marker.hasPrefix(prefix), marker.hasSuffix(")") else { return nil }
        let path = String(marker.dropFirst(prefix.count).dropLast())
        guard path.isEmpty || (path.hasSuffix(".excalidraw.png") && NoteAttachments.owner(of: path) == noteID)
        else { return nil }
        return path
    }
}

struct DrawingPreviewView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var fitRequest = 0
    let image: UIImage

    var body: some View {
        NavigationStack {
            DrawingCanvas(image: image, fitRequest: fitRequest)
                .navigationTitle("Drawing")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Done") { dismiss() }
                    }
                    ToolbarItem(placement: .primaryAction) {
                        Button("Fit drawing", systemImage: "arrow.down.right.and.arrow.up.left") { fitRequest += 1 }
                            .labelStyle(.iconOnly)
                    }
                }
        }
    }
}

struct DrawingCanvas: UIViewRepresentable {
    let image: UIImage
    let fitRequest: Int
    var viewportKey: String? = nil

    func makeUIView(context: Context) -> Canvas {
        let view = Canvas(image: image, viewportKey: viewportKey)
        view.fitRequest = fitRequest
        return view
    }

    func updateUIView(_ view: Canvas, context: Context) {
        guard view.fitRequest != fitRequest else { return }
        view.fitRequest = fitRequest
        view.fit()
    }

    static func dismantleUIView(_ view: Canvas, coordinator: ()) { view.rememberViewport() }

    final class Canvas: UIView, UIScrollViewDelegate {
        private struct Viewport {
            let center: CGPoint
            let zoom: CGFloat
        }

        private let scroll = UIScrollView()
        private let drawing: UIImageView
        private let map: UIImageView
        private let viewport = UIView()
        private var mapImageRect = CGRect.zero
        private var laidOutSize = CGSize.zero
        private let viewportKey: String?
        private var applyingViewport = false
        var fitRequest = 0

        init(image: UIImage, viewportKey: String?) {
            drawing = UIImageView(image: image)
            map = UIImageView(image: image)
            self.viewportKey = viewportKey
            super.init(frame: .zero)
            backgroundColor = .secondarySystemBackground
            scroll.delegate = self
            scroll.minimumZoomScale = 1
            scroll.maximumZoomScale = 12
            scroll.contentInsetAdjustmentBehavior = .never
            scroll.addSubview(drawing)
            addSubview(scroll)

            map.backgroundColor = .systemBackground
            map.contentMode = .scaleAspectFit
            map.layer.cornerRadius = 6
            map.layer.borderWidth = 1.5
            map.layer.borderColor = UIColor.systemGray.cgColor
            map.clipsToBounds = true
            map.isUserInteractionEnabled = true
            map.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(recenter(_:))))
            map.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(recenter(_:))))
            viewport.backgroundColor = UIColor.systemBlue.withAlphaComponent(0.18)
            viewport.layer.borderWidth = 2
            viewport.layer.borderColor = UIColor.systemBlue.cgColor
            viewport.isUserInteractionEnabled = false
            map.addSubview(viewport)
            addSubview(map)

            let zoom = UITapGestureRecognizer(target: self, action: #selector(doubleTap(_:)))
            zoom.numberOfTapsRequired = 2
            scroll.addGestureRecognizer(zoom)
            scroll.accessibilityLabel = "Excalidraw drawing"
            scroll.accessibilityCustomActions = [
                UIAccessibilityCustomAction(name: "Zoom in") { [weak self] _ in
                    guard let self else { return false }
                    scroll.setZoomScale(min(scroll.zoomScale * 2, scroll.maximumZoomScale), animated: true)
                    return true
                },
                UIAccessibilityCustomAction(name: "Zoom out") { [weak self] _ in
                    guard let self else { return false }
                    scroll.setZoomScale(max(scroll.zoomScale / 2, scroll.minimumZoomScale), animated: true)
                    return true
                }
            ]
        }

        required init?(coder: NSCoder) { nil }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard bounds.width > 0, bounds.height > 0, bounds.size != laidOutSize,
                  let image = drawing.image else { return }
            let previous = laidOutSize == .zero ? storedViewport() : visibleViewport()
            laidOutSize = bounds.size
            scroll.frame = bounds
            layoutDrawing(restoring: previous)
            let mapScale = min(136 / image.size.width, 100 / image.size.height)
            let thumbnail = CGSize(width: image.size.width * mapScale, height: image.size.height * mapScale)
            let mapSize = CGSize(width: max(44, thumbnail.width), height: max(44, thumbnail.height))
            map.frame = CGRect(x: bounds.maxX - mapSize.width - 16, y: bounds.maxY - mapSize.height - 16,
                               width: mapSize.width, height: mapSize.height)
            mapImageRect = CGRect(x: (mapSize.width - thumbnail.width) / 2,
                                  y: (mapSize.height - thumbnail.height) / 2,
                                  width: thumbnail.width, height: thumbnail.height)
            updateMap()
        }

        func fit() {
            layoutDrawing(restoring: nil)
            rememberViewport()
        }

        private func layoutDrawing(restoring previous: Viewport?) {
            guard let image = drawing.image, scroll.bounds.width > 0, scroll.bounds.height > 0 else { return }
            applyingViewport = true
            defer { applyingViewport = false }
            scroll.setZoomScale(1, animated: false)
            let scale = min(scroll.bounds.width / image.size.width, scroll.bounds.height / image.size.height)
            let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
            drawing.frame = CGRect(origin: .zero, size: size)
            scroll.contentSize = size
            if let previous { scroll.setZoomScale(previous.zoom, animated: false) }
            centerDrawing()
            scrollToCenter(previous?.center ?? CGPoint(x: 0.5, y: 0.5))
            updateMap()
        }

        private func storedViewport() -> Viewport? {
            guard let viewportKey,
                  let values = UserDefaults.standard.array(forKey: viewportKey) as? [Double],
                  values.count == 3, values.allSatisfy(\.isFinite),
                  (0...1).contains(values[0]), (0...1).contains(values[1]),
                  (Double(scroll.minimumZoomScale)...Double(scroll.maximumZoomScale)).contains(values[2])
            else { return nil }
            return Viewport(center: CGPoint(x: values[0], y: values[1]), zoom: CGFloat(values[2]))
        }

        private func visibleViewport() -> Viewport? {
            let size = scroll.contentSize
            guard size.width > 0, size.height > 0 else { return nil }
            let x = (scroll.contentOffset.x + scroll.bounds.width / 2) / size.width
            let y = (scroll.contentOffset.y + scroll.bounds.height / 2) / size.height
            return Viewport(center: CGPoint(x: min(max(x, 0), 1), y: min(max(y, 0), 1)),
                            zoom: min(max(scroll.zoomScale, scroll.minimumZoomScale), scroll.maximumZoomScale))
        }

        func rememberViewport() {
            guard !applyingViewport, let viewportKey, let view = visibleViewport() else { return }
            UserDefaults.standard.set([Double(view.center.x), Double(view.center.y), Double(view.zoom)], forKey: viewportKey)
        }

        private func scrollToCenter(_ center: CGPoint) {
            let size = scroll.contentSize
            let bounds = scroll.bounds
            let inset = scroll.contentInset
            let x = center.x * size.width - bounds.width / 2
            let y = center.y * size.height - bounds.height / 2
            scroll.contentOffset = CGPoint(x: min(max(x, -inset.left), size.width - bounds.width + inset.right),
                                          y: min(max(y, -inset.top), size.height - bounds.height + inset.bottom))
        }

        private func centerDrawing() {
            let x = max(0, (scroll.bounds.width - scroll.contentSize.width) / 2)
            let y = max(0, (scroll.bounds.height - scroll.contentSize.height) / 2)
            scroll.contentInset = UIEdgeInsets(top: y, left: x, bottom: y, right: x)
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? { drawing }

        func scrollViewDidZoom(_ scrollView: UIScrollView) {
            centerDrawing()
            updateMap()
        }

        func scrollViewDidScroll(_ scrollView: UIScrollView) { updateMap() }
        func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
            if !decelerate { rememberViewport() }
        }
        func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { rememberViewport() }
        func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) { rememberViewport() }

        private func updateMap() {
            let size = scroll.contentSize
            map.isHidden = scroll.zoomScale <= 1.01
            guard !map.isHidden, size.width > 0, size.height > 0 else { return }
            let visible = CGRect(origin: scroll.contentOffset, size: scroll.bounds.size)
                .intersection(CGRect(origin: .zero, size: size))
            guard !visible.isNull else { return }
            let sx = mapImageRect.width / size.width
            let sy = mapImageRect.height / size.height
            viewport.frame = CGRect(x: mapImageRect.minX + visible.minX * sx,
                                    y: mapImageRect.minY + visible.minY * sy,
                                    width: visible.width * sx, height: visible.height * sy)
        }

        @objc private func recenter(_ gesture: UIGestureRecognizer) {
            let point = gesture.location(in: map)
            scrollToCenter(CGPoint(x: (point.x - mapImageRect.minX) / mapImageRect.width,
                                   y: (point.y - mapImageRect.minY) / mapImageRect.height))
            if gesture.state == .ended { rememberViewport() }
        }

        @objc private func doubleTap(_ gesture: UITapGestureRecognizer) {
            if scroll.zoomScale > 1.01 {
                scroll.setZoomScale(1, animated: true)
            } else {
                let point = gesture.location(in: drawing)
                let size = CGSize(width: scroll.bounds.width / 3, height: scroll.bounds.height / 3)
                scroll.zoom(to: CGRect(x: point.x - size.width / 2, y: point.y - size.height / 2,
                                       width: size.width, height: size.height), animated: true)
            }
        }
    }
}
