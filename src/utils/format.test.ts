import { describe, expect, it } from "vitest";
import {
  formatBytes,
  formatCount,
  formatDuration,
  formatPercent,
  formatTimestamp,
} from "./format";

describe("formatBytes", () => {
  it("handles zero, negative, and non-finite inputs", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(-1)).toBe("0 B");
    expect(formatBytes(-10_000)).toBe("0 B");
    expect(formatBytes(Number.NaN)).toBe("0 B");
    expect(formatBytes(Number.POSITIVE_INFINITY)).toBe("0 B");
    expect(formatBytes(Number.NEGATIVE_INFINITY)).toBe("0 B");
  });

  it("formats bytes, KB, MB, GB, and TB using base-1000 units", () => {
    expect(formatBytes(1)).toBe("1 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(999)).toBe("999 B");
    expect(formatBytes(1000)).toBe("1 KB");
    expect(formatBytes(1500)).toBe("1.5 KB");
    expect(formatBytes(1_234_567)).toBe("1.23 MB");
    expect(formatBytes(1_000_000_000)).toBe("1 GB");
    expect(formatBytes(12_345_000_000)).toBe("12.35 GB");
    expect(formatBytes(1_000_000_000_000)).toBe("1 TB");
    expect(formatBytes(2_500_000_000_000)).toBe("2.5 TB");
    expect(formatBytes(15_000_000_000_000_000)).toBe("15000 TB");
  });

  it("respects custom decimal precision", () => {
    expect(formatBytes(1_234_567, 1)).toBe("1.2 MB");
    expect(formatBytes(1_234_567, 0)).toBe("1 MB");
    expect(formatBytes(1_234_567, 3)).toBe("1.235 MB");
  });
});

describe("formatPercent", () => {
  it("handles zero or negative totals safely", () => {
    expect(formatPercent(50, 0)).toBe("0.0%");
    expect(formatPercent(50, -100)).toBe("0.0%");
  });

  it("formats percentages to one decimal place", () => {
    expect(formatPercent(0, 100)).toBe("0.0%");
    expect(formatPercent(25, 100)).toBe("25.0%");
    expect(formatPercent(1, 3)).toBe("33.3%");
    expect(formatPercent(100, 100)).toBe("100.0%");
  });
});

describe("formatDuration", () => {
  it("formats sub-second values in ms and >= 1000ms in seconds", () => {
    expect(formatDuration(0)).toBe("0 ms");
    expect(formatDuration(42)).toBe("42 ms");
    expect(formatDuration(999)).toBe("999 ms");
    expect(formatDuration(1000)).toBe("1.00 s");
    expect(formatDuration(1250)).toBe("1.25 s");
    expect(formatDuration(65_432)).toBe("65.43 s");
  });
});

describe("formatTimestamp", () => {
  it("returns a dash for zero timestamp", () => {
    expect(formatTimestamp(0)).toBe("-");
  });

  it("formats valid unix timestamps as YYYY-MM-DD HH:MM in local time", () => {
    const unixSecs = 1_700_000_000;
    const expectedDate = new Date(unixSecs * 1000);
    const y = expectedDate.getFullYear();
    const m = String(expectedDate.getMonth() + 1).padStart(2, "0");
    const day = String(expectedDate.getDate()).padStart(2, "0");
    const hh = String(expectedDate.getHours()).padStart(2, "0");
    const mm = String(expectedDate.getMinutes()).padStart(2, "0");

    const formatted = formatTimestamp(unixSecs);
    expect(formatted).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
    expect(formatted).toBe(`${y}-${m}-${day} ${hh}:${mm}`);
  });
});

describe("formatCount", () => {
  it("formats numbers across supported locales", () => {
    expect(formatCount(0)).toBe("0");
    expect(formatCount(1234567, "en")).toBe((1234567).toLocaleString("en"));
    expect(formatCount(1234567, "zh-CN")).toBe((1234567).toLocaleString("zh-CN"));
    expect(formatCount(-1000, "en")).toBe((-1000).toLocaleString("en"));
  });
});
