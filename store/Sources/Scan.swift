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

    // On refresh use only entries from the new tree, stopping at the closest
    // surviving folder if a descendant was removed or replaced by a file.
    func restoringPath(_ previous: [URL]) -> [Entry] {
        var restored = [self]
        guard previous.first == url else { return restored }
        var current = self
        for next in previous.dropFirst() {
            guard let child = current.children?.first(where: { $0.folder && $0.url == next }) else { break }
            restored.append(child)
            current = child
        }
        return restored
    }

    private static let keys: [URLResourceKey] = [
        .isDirectoryKey, .isSymbolicLinkKey, .isRegularFileKey, .fileSizeKey
    ]
    private static let requestedKeys = Set(keys)

    static func scan(_ url: URL, depth: Int = 0) throws -> Entry {
        try Task.checkCancellation()
        if depth == 0 {
            // Recheck the root on every scan, even when reusing a previously chosen URL.
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            guard attributes[.type] as? FileAttributeType == .typeDirectory else {
                throw CocoaError(.fileReadInvalidFileName, userInfo: [NSFilePathErrorKey: url.path])
            }
        }
        guard depth < 256 else { throw CocoaError(.fileReadUnknown) }
        let urls = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: keys)
        var bytes: Int64 = 0
        var count = 0, missed = 0
        var entries: [Entry] = []
        for child in urls {
            try Task.checkCancellation()
            do {
                let values = try child.resourceValues(forKeys: requestedKeys)
                if values.isSymbolicLink == true { missed += 1; continue }
                let entry: Entry
                if values.isDirectory == true {
                    entry = try scan(child, depth: depth + 1)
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
