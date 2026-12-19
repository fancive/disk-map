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
        let item = try Entry.scan(root)
        precondition(item.files == 2 && item.skipped == 1 && item.size == 100)
        precondition(item.children?.first?.name == "子目录")
        let previous = [root, item.children!.first!.url]
        try Data(repeating: 1, count: 12).write(to: sub.appendingPathComponent("new"))
        let refreshed = try Entry.scan(root).restoringPath(previous)
        precondition(refreshed.map(\.size) == [112, 72])
        precondition(item.restoringPath([dir, sub]).count == 1)
        try manager.removeItem(at: sub)
        try Data([1]).write(to: sub)
        let fallback = try Entry.scan(root).restoringPath(previous)
        precondition(fallback.count == 1 && fallback[0].size == 41)
        do {
            _ = try Entry.scan(root.appendingPathComponent("escape"))
            preconditionFailure("Selected root must not follow a symbolic link")
        } catch is CocoaError {}
        do {
            _ = try Entry.scan(root, depth: 256)
            preconditionFailure("Depth limit must stop traversal")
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
        print("PASS folder totals, hidden items, symlink isolation, depth limit, rescan navigation, sorting, tile areas")
    }
    static func tryScan(_ url: URL) -> Entry { try! Entry.scan(url) }
}
