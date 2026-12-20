import CoreGraphics
import Foundation

struct Entry: Identifiable {
    var id: URL { url }
    let url: URL
    let size: Int64
    let files: Int
    let skipped: Int
    let children: [Entry]?
    var name: String { url.lastPathComponent }
    var folder: Bool { children != nil }

    // Only reuse the navigation URLs. Every displayed entry must come from the new scan.
    func restoring(_ previous: [URL]) -> [Entry] {
        var path = [self]
        guard previous.first == url else { return path }
        for destination in previous.dropFirst() {
            guard let next = path.last?.children?.first(where: { $0.folder && $0.url == destination })
            else { break }
            path.append(next)
        }
        return path
    }

    private static let keys: [URLResourceKey] = [.isDirectoryKey, .isSymbolicLinkKey, .isRegularFileKey, .fileSizeKey]
    private static let keySet = Set(keys)

    static func scan(_ url: URL, onProgress: (Int) -> Void = { _ in }) throws -> Entry {
        try Task.checkCancellation()
        // Recheck a previously selected URL in case the directory became a link.
        let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
        guard attributes[.type] as? FileAttributeType == .typeDirectory else {
            throw CocoaError(.fileReadInvalidFileName, userInfo: [NSFilePathErrorKey: url.path])
        }
        var visited = 0
        var lastUpdate = ContinuousClock.now
        let tree = try readDirectory(url, depth: 0) {
            visited += 1
            if visited.isMultiple(of: 256), lastUpdate.duration(to: .now) >= .milliseconds(120) {
                lastUpdate = .now
                onProgress(visited)
            }
        }
        try Task.checkCancellation()
        onProgress(visited)
        return tree
    }

    private static func readDirectory(_ url: URL, depth: Int, visit: () -> Void) throws -> Entry {
        try Task.checkCancellation()
        guard depth < 256 else { throw CocoaError(.fileReadUnknown) }
        let urls = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: keys)
        var bytes: Int64 = 0
        var count = 0, missed = 0
        var entries: [Entry] = []
        for child in urls {
            try Task.checkCancellation()
            visit()
            do {
                let values = try child.resourceValues(forKeys: keySet)
                if values.isSymbolicLink == true { missed += 1; continue }
                let entry: Entry
                if values.isDirectory == true {
                    entry = try readDirectory(child, depth: depth + 1, visit: visit)
                } else if values.isRegularFile == true, let size = values.fileSize {
                    entry = Entry(url: child, size: Int64(size), files: 1, skipped: 0, children: nil)
                } else { missed += 1; continue }
                bytes += entry.size
                count += entry.files
                missed += entry.skipped
                entries.append(entry)
            } catch is CancellationError { throw CancellationError() }
            catch { missed += 1 }
        }
        try Task.checkCancellation()
        entries.sort { $0.size == $1.size ? $0.name < $1.name : $0.size > $1.size }
        return Entry(url: url, size: bytes, files: count, skipped: missed, children: entries)
    }
}

struct FolderResults {
    let matches: [Entry]
    let tiles: [Entry]
    let matchingBytes: Int64

    init(_ folder: Entry, query: String) {
        let children = folder.children ?? []
        matches = query.isEmpty ? children : children.filter { $0.name.localizedCaseInsensitiveContains(query) }
        tiles = Array(matches.prefix(80).prefix { $0.size > 0 })
        matchingBytes = query.isEmpty ? folder.size : matches.reduce(0) { $0 + $1.size }
    }
}

struct Tile: Identifiable {
    let id: Int
    let rect: CGRect

    // Partition near half of the local weight along the longest dimension.
    static func layout(_ sizes: [Int64], in rect: CGRect) -> [Tile] {
        let weights = sizes.map { CGFloat(max(0, $0)) }
        var tiles: [Tile] = []
        func split(_ slice: ArraySlice<CGFloat>, _ box: CGRect) {
            guard !slice.isEmpty, box.width > 0, box.height > 0 else { return }
            let total = slice.reduce(0, +)
            guard total > 0 else { return }
            if slice.count == 1 {
                tiles.append(Tile(id: slice.startIndex, rect: box))
                return
            }
            var sum: CGFloat = 0, i = slice.startIndex
            while i < slice.endIndex - 1 && sum < total / 2 {
                if sum > 0 && sum + slice[i] - total / 2 > total / 2 - sum { break }
                sum += slice[i]
                i += 1
            }
            let wide = box.width >= box.height
            let pair = box.divided(atDistance: (wide ? box.width : box.height) * sum / total,
                                   from: wide ? .minXEdge : .minYEdge)
            split(slice[..<i], pair.slice)
            split(slice[i...], pair.remainder)
        }
        split(weights[...], rect)
        return tiles
    }
}
