import SwiftUI
import AppKit

func tr(_ en: String, _ zh: String) -> String {
    Locale.preferredLanguages.first?.hasPrefix("zh") == true ? zh : en
}
func bytes(_ n: Int64) -> String { ByteCountFormatter.string(fromByteCount: n, countStyle: .file) }

@MainActor
final class Model: ObservableObject {
    @Published var path: [Entry] = []
    @Published var busy = false
    @Published var visited = 0
    @Published var error: String?
    @Published var query = ""
    private var scan: Task<Entry, Error>?
    private var generation = 0

    func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = tr("Scan Folder", "扫描文件夹")
        if panel.runModal() == .OK, let url = panel.url { start(url) }
    }
    func stop() {
        generation += 1
        scan?.cancel()
        scan = nil
        busy = false
    }
    func start(_ url: URL, restoring: Bool = false) {
        stop()
        let token = generation
        let previous = restoring ? path.map(\.url) : []
        visited = 0
        busy = true
        error = nil
        let job = Task.detached(priority: .userInitiated) {
            try Entry.scan(url) { count in
                Task { @MainActor in
                    if token == self.generation && self.busy { self.visited = count }
                }
            }
        }
        scan = job
        Task {
            let result = await job.result
            guard token == generation else { return }
            busy = false
            scan = nil
            switch result {
            case .success(let tree):
                path = tree.restoring(previous)
                if path.last?.url != previous.last { query = "" }
            case .failure(let reason): error = reason.localizedDescription
            }
        }
    }
    func enter(_ item: Entry) {
        if item.folder { path.append(item); query = "" }
        else { NSWorkspace.shared.activateFileViewerSelecting([item.url]) }
    }
    func up() {
        if path.count > 1 { path.removeLast(); query = "" }
    }
}

struct MapView: View {
    let entries: [Entry]
    let open: (Entry) -> Void
    @State private var hover: URL?
    let palette = [0x994630, 0x356761, 0xA36B35, 0x675575, 0x45647E, 0x7E594B, 0x536B45]
    func color(_ index: Int) -> Color {
        let c = palette[index % palette.count]
        return Color(red: Double(c >> 16)/255, green: Double(c >> 8 & 255)/255, blue: Double(c & 255)/255)
    }
    var body: some View {
        GeometryReader { proxy in
            let tiles = Tile.layout(entries.map(\.size), in: CGRect(origin: .zero, size: proxy.size))
            ZStack(alignment: .topLeading) {
                ForEach(tiles) { tile in
                    let item = entries[tile.id]
                    let w = tile.rect.width, h = tile.rect.height
                    Button { open(item) } label: {
                        ZStack(alignment: .topLeading) {
                            RoundedRectangle(cornerRadius: 7)
                                .fill(color(tile.id).opacity(hover == item.url ? 0.8 : 1))
                            if w > 70 && h > 38 {
                                VStack(alignment: .leading, spacing: 5) {
                                    if h > 96 {
                                        Image(systemName: item.folder ? "folder.fill" : "doc.fill").opacity(0.7)
                                    }
                                    Text(item.name).font(.system(size: w > 190 ? 17 : 12, weight: .semibold))
                                        .lineLimit(1).truncationMode(.middle)
                                    if h > 60 { Text(bytes(item.size)).font(.callout).opacity(0.9) }
                                }.padding(10)
                            }
                        }.foregroundStyle(.white).frame(width: max(0,w-4), height: max(0,h-4)).clipped()
                    }
                    .buttonStyle(.plain).position(x: tile.rect.midX, y: tile.rect.midY)
                    .accessibilityLabel(item.name + ", " + bytes(item.size))
                    .help(item.name + " · " + bytes(item.size))
                    .onHover { hover = $0 ? item.url : nil }
                }
            }
        }
    }
}

struct Browser: View {
    @ObservedObject var model: Model
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 14) {
                Button { model.up() } label: { Image(systemName: "chevron.left") }
                    .keyboardShortcut("[", modifiers: .command).disabled(model.path.count < 2 || model.busy)
                    .help(tr("Up one level","返回上级"))
                VStack(alignment: .leading, spacing: 3) {
                    Text(model.path.last?.name ?? "Disk Map").font(.title2.bold()).lineLimit(1)
                    if let root = model.path.last {
                        Text(root.url.path).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    }
                }
                Spacer()
                if let root = model.path.first, !model.busy {
                    Button { model.start(root.url, restoring: true) } label: { Label(tr("Rescan", "重新扫描"), systemImage: "arrow.clockwise") }
                        .keyboardShortcut("r", modifiers: .command)
                }
                Button { model.choose() } label: { Label(tr("Choose Folder", "选择文件夹"), systemImage: "folder.badge.plus") }
                    .buttonStyle(.borderedProminent).keyboardShortcut("o", modifiers: .command).disabled(model.busy)
            }.padding(20)
            Divider()
            if model.busy {
                Spacer()
                ProgressView(tr("Reading folder sizes…", "正在统计文件夹大小…"))
                if model.visited > 0 {
                    Text(tr("\(model.visited.formatted()) items checked", "已检查 \(model.visited.formatted()) 项"))
                        .monospacedDigit().foregroundStyle(.secondary).padding(.top, 6)
                }
                Button(tr("Cancel","取消")) { model.stop() }.keyboardShortcut(.cancelAction).padding()
                Spacer()
            } else if let current = model.path.last {
                contents(current)
            } else {
                Spacer()
                Image(systemName: "rectangle.3.group.fill").font(.system(size: 60)).foregroundStyle(Color.accentColor)
                Text(tr("Where does the space go?", "空间都用在哪里了？")).font(.largeTitle.bold()).padding(.top)
                Text(tr("Choose a folder to see its largest items. Files stay on your Mac.",
                        "选择文件夹，查看占用空间最多的项目。文件始终留在这台 Mac 上。"))
                    .foregroundStyle(.secondary).padding(10)
                Button(tr("Choose Folder…", "选择文件夹…")) { model.choose() }.controlSize(.large)
                Spacer()
            }
            if let error = model.error { Text(error).foregroundStyle(.red).padding() }
        }
        .frame(minWidth: 860, minHeight: 550)
        .tint(Color(red: 0.65, green: 0.29, blue: 0.19))
    }
    func contents(_ folder: Entry) -> some View {
        let results = FolderResults(folder, query: model.query)
        return VStack(spacing: 0) {
            HStack(spacing: 20) {
                Text(bytes(folder.size)).font(.system(size: 30, weight: .semibold, design: .rounded))
                Text(tr("\(folder.files) files", "\(folder.files) 个文件")).foregroundStyle(.secondary)
                if folder.skipped > 0 {
                    Text(tr("\(folder.skipped) skipped", "跳过 \(folder.skipped) 项"))
                        .help(tr("Links and unreadable items are skipped.", "跳过链接和无法读取的项目。"))
                }
                Spacer()
                TextField(tr("Filter this folder", "筛选当前文件夹"), text: $model.query)
                    .textFieldStyle(.roundedBorder).frame(width: 260)
            }.padding(20)
            HStack(spacing: 16) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(tr("SPACE MAP","空间地图")).font(.caption.bold()).foregroundStyle(.secondary)
                    if results.tiles.isEmpty {
                        Text(tr("No matching items with a positive size", "没有匹配的非空项目"))
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else { MapView(entries: results.tiles, open: model.enter) }
                }
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text(tr("LARGEST FIRST","按大小排列")).bold()
                        Spacer()
                        Text(tr("\(results.matches.count.formatted()) items · \(bytes(results.matchingBytes))",
                                "\(results.matches.count.formatted()) 项 · \(bytes(results.matchingBytes))"))
                            .monospacedDigit()
                    }.font(.caption).foregroundStyle(.secondary)
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(results.matches) { item in
                                Button { model.enter(item) } label: {
                                    HStack {
                                        Image(systemName: item.folder ? "folder.fill" : "doc")
                                            .foregroundStyle(.secondary).frame(width: 18)
                                        Text(item.name).lineLimit(1).truncationMode(.middle)
                                        Spacer()
                                        Text(bytes(item.size)).monospacedDigit().foregroundStyle(.secondary)
                                        Image(systemName: item.folder ? "chevron.right" : "magnifyingglass")
                                            .font(.caption).foregroundStyle(.tertiary)
                                    }.padding(.vertical, 11).contentShape(Rectangle())
                                }.buttonStyle(.plain).help(item.name)
                                Divider()
                            }
                        }.padding(.trailing, 8)
                    }.id(folder.url)
                }.frame(width: 310)
            }.padding(.horizontal, 20).padding(.bottom, 14)
            Divider()
            HStack {
                Text(tr("Open folders to explore. Click a file to reveal it in Finder.",
                        "点按文件夹查看下一级，点按文件在访达中显示。"))
                Spacer()
                Text(tr("File sizes · Map shows the largest 80 matches", "按文件大小统计 · 地图最多显示前 80 项"))
            }.font(.caption).foregroundStyle(.secondary).padding(14)
        }
    }
}

#if !PREVIEW
@main
struct DiskMapStore: App {
    @StateObject private var model = Model()
    var body: some Scene {
        Window("Disk Map", id: "main") { Browser(model: model) }
            .defaultSize(width: 1120, height: 720)
    }
}
#endif
