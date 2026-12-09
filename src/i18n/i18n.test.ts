import { describe, expect, it } from "vitest";
import { en as enMessages } from "./en";
import { localizeNodeName } from "./index";
import { zhCN as zhCNMessages } from "./zh-CN";

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function assertMatchingShape(
  enNode: unknown,
  zhNode: unknown,
  path: string,
) {
  if (isPlainObject(enNode) || isPlainObject(zhNode)) {
    expect(isPlainObject(enNode), `Expected plain object in en at ${path}`).toBe(true);
    expect(isPlainObject(zhNode), `Expected plain object in zh-CN at ${path}`).toBe(true);

    const enObj = enNode as Record<string, unknown>;
    const zhObj = zhNode as Record<string, unknown>;
    const enKeys = Object.keys(enObj).sort();
    const zhKeys = Object.keys(zhObj).sort();

    expect(zhKeys, `Key mismatch at ${path}`).toEqual(enKeys);

    for (const key of enKeys) {
      const nextPath = path ? `${path}.${key}` : key;
      assertMatchingShape(enObj[key], zhObj[key], nextPath);
    }
    return;
  }

  expect(typeof zhNode, `Leaf type mismatch at ${path}`).toBe(typeof enNode);

  if (typeof enNode === "string") {
    expect(enNode.trim().length, `Empty en string at ${path}`).toBeGreaterThan(0);
    expect((zhNode as string).trim().length, `Empty zh-CN string at ${path}`).toBeGreaterThan(0);
  } else if (typeof enNode === "function") {
    expect(typeof zhNode).toBe("function");
    const sampleArgs = ["12", 2, "3", 3];
    const enOut = (enNode as (...args: unknown[]) => unknown)(...sampleArgs);
    const zhOut = (zhNode as (...args: unknown[]) => unknown)(...sampleArgs);
    expect(typeof enOut, `Non-string result from en.${path}()`).toBe("string");
    expect(typeof zhOut, `Non-string result from zh-CN.${path}()`).toBe("string");
    expect((enOut as string).trim().length, `Empty result from en.${path}()`).toBeGreaterThan(0);
    expect((zhOut as string).trim().length, `Empty result from zh-CN.${path}()`).toBeGreaterThan(0);
  } else {
    throw new Error(`Unexpected leaf type "${typeof enNode}" at ${path}`);
  }
}

describe("i18n message dictionaries", () => {
  it("enMessages and zhCNMessages have identical recursive key shapes and leaf types", () => {
    assertMatchingShape(enMessages, zhCNMessages, "messages");
  });

  it("localizes summary and aggregated node names consistently", () => {
    expect(
      localizeNodeName(
        { kind: "directory", name: "node_modules", dir_count: 10, aggregated: true },
        enMessages,
      ),
    ).toBe("node_modules · Summary");
    expect(
      localizeNodeName(
        { kind: "directory", name: "node_modules", dir_count: 10, aggregated: true },
        zhCNMessages,
      ),
    ).toBe("node_modules · 汇总");

    expect(
      localizeNodeName({ kind: "summary", name: ".git", dir_count: 2 }, enMessages),
    ).toBe(enMessages.summary.git);
    expect(
      localizeNodeName({ kind: "summary", name: "other", dir_count: 3 }, zhCNMessages),
    ).toBe(zhCNMessages.summary.otherItems);
    expect(
      localizeNodeName({ kind: "summary", name: "files", dir_count: 0 }, enMessages),
    ).toBe(enMessages.summary.looseFiles);
    expect(
      localizeNodeName({ kind: "file", name: "archive.tar.gz", dir_count: 0 }, zhCNMessages),
    ).toBe("archive.tar.gz");
    expect(
      localizeNodeName(
        { kind: "summary", name: "anything", dir_count: 0, summary_kind: "git" },
        zhCNMessages,
      ),
    ).toBe(zhCNMessages.summary.git);
    expect(
      localizeNodeName(
        { kind: "summary", name: "anything", dir_count: 0, summary_kind: "other_items" },
        enMessages,
      ),
    ).toBe(enMessages.summary.otherItems);
    expect(
      localizeNodeName(
        { kind: "summary", name: "anything", dir_count: 9, summary_kind: "loose_files" },
        zhCNMessages,
      ),
    ).toBe(zhCNMessages.summary.looseFiles);
  });
});
