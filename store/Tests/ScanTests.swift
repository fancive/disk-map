import CoreGraphics
import Foundation

@main
enum ScanTests {
    static func main() throws {
        let manager = FileManager.default
        let dir = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let root = dir.appendingPathComponent("root")
        let sub = root.appendingPathComponent("子目录")
        try manager.createDirectory(at: sub, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: dir) }
        precondition(tryScan(root).size == 0)
        try Data(repeating: 1, count: 40).write(to: root.appendingPathComponent(".hidden"))
        try Data(repeating: 0, count: 60).write(to: sub.appendingPathComponent("document"))
        try Data(repeating: 2, count: 1200).write(to: dir.appendingPathComponent("outside"))
        try manager.createSymbolicLink(at: root.appendingPathComponent("escape"), withDestinationURL: dir)
        var progress: [Int] = []
        let item = try Entry.scan(root) { progress.append($0) }
        precondition(progress.last == 4)
        precondition(item.files == 2 && item.skipped == 1 && item.size == 100)
        precondition(item.children?.first?.name == "子目录")
        let previous = [item.url, item.children!.first!.url]
        let filtered = FolderResults(item, query: "HiDdEn")
        precondition(filtered.matches.count == 1 && filtered.matchingBytes == 40)
        for index in 0..<83 {
            try Data([3]).write(to: sub.appendingPathComponent("file-\(index)"))
        }
        let refreshed = try Entry.scan(root).restoring(previous)
        precondition(refreshed.count == 2 && refreshed.last?.size == 143)
        let many = FolderResults(refreshed.last!, query: "file")
        precondition(many.matches.count == 83 && many.tiles.count == 80 && many.matchingBytes == 83)
        try manager.removeItem(at: sub)
        let fallback = try Entry.scan(root).restoring(previous)
        precondition(fallback.count == 1 && fallback.first?.size == 40)
        try Data([1]).write(to: sub)
        let replaced = try Entry.scan(root).restoring(previous)
        precondition(replaced.count == 1 && replaced[0].size == 41)
        do {
            _ = try Entry.scan(root.appendingPathComponent("escape"))
            preconditionFailure("Selected root must not follow a symbolic link")
        } catch is CocoaError {}
        let frame = CGRect(x: 0, y: 0, width: 400, height: 200)
        precondition(Tile.layout([0,0], in: frame).isEmpty)
        for sizes: [Int64] in [[60,40], [1,0,1], [1000,10,1], [10], [1,2,3,4,5]] {
            let result = Tile.layout(sizes, in: frame)
            precondition(result.count == sizes.filter { $0 > 0 }.count)
            for tile in result {
                let fraction = tile.rect.width * tile.rect.height / 80000
                precondition(abs(fraction - CGFloat(sizes[tile.id]) / CGFloat(sizes.reduce(0,+))) < 0.000001)
            }
        }
        print("PASS folder totals, hidden items, symlink isolation, progress, rescan navigation, filtering, sorting, tile areas")
    }
    static func tryScan(_ url: URL) -> Entry { try! Entry.scan(url) }
}
