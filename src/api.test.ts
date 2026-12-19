import { afterEach, describe, expect, it, vi } from "vitest";
import { searchNodes, trashPath, trashPathsBatch } from "./api";
import { demoInspectTrashTarget } from "./demo-data";

afterEach(() => vi.unstubAllGlobals());

describe("desktop command arguments", () => {
  it("forwards the complete search query for filtering before ranking", async () => {
    const invoke = vi.fn().mockResolvedValue([]);
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
    const query = "type:file >=500M <2G 中文";
    await searchNodes(query, 30);
    expect(invoke).toHaveBeenCalledWith("search_nodes", { query, limit: 30 }, undefined);
  });

  it("keeps large file identifiers bound to their reviewed paths in single and batch moves", async () => {
    const invoke = vi.fn();
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
    const first = { ...demoInspectTrashTarget("/tmp/a\nb"), identity: "1:9007199254740993" };
    const second = { ...demoInspectTrashTarget("/tmp/a"), identity: "1:9007199254740992" };
    await trashPath(first, 3, 2);
    expect(invoke).toHaveBeenCalledWith("trash_path", {
      path: first.path, identity: first.identity, currentNodeId: 3, maxDepth: 2,
    }, undefined);
    await trashPathsBatch([second, first], 3, 2);
    expect(invoke).toHaveBeenCalledWith("trash_paths_batch", {
      paths: [second.path, first.path],
      identities: { [first.path]: first.identity, [second.path]: second.identity },
      currentNodeId: 3,
      maxDepth: 2,
    }, undefined);
  });
});
