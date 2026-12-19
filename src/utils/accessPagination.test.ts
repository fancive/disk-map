import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AccessErrorsView, type AccessErrorsViewProps } from "../components/AccessErrorsView";
import { detectInitialLocale, I18nProvider } from "../i18n";
import { en } from "../i18n/en";
import { zhCN } from "../i18n/zh-CN";
import type { AccessError, ExcludedEntry } from "../types";
import {
  ACCESS_ERRORS_PAGE_SIZE,
  filterAccessRows,
  paginateItems,
  type AccessFilterableRow,
} from "./accessPagination";
import { formatCount } from "./format";

interface MockRow extends AccessFilterableRow {
  id: number;
}

function makeRows(count: number): MockRow[] {
  return Array.from({ length: count }, (_, idx) => {
    const n = idx + 1;
    return {
      id: n,
      path: `/private/var/folders/item-${String(n).padStart(4, "0")}`,
      statusLabel: "Inaccessible",
      reasonRaw: "permission_denied",
      reasonLabel: "Permission denied",
      detail: n % 2 === 0 ? `Operation not permitted (#${n})` : `EACCES (#${n})`,
    };
  });
}

function renderAccessView(props: Partial<AccessErrorsViewProps> = {}): string {
  return renderToStaticMarkup(
    createElement(
      I18nProvider,
      null,
      createElement(AccessErrorsView, {
        errors: [],
        excludedPaths: [],
        includeCloud: false,
        onOpenFda: () => {},
        onRefreshFull: () => {},
        onEnableIncludeCloud: () => {},
        ...props,
      }),
    ),
  );
}

describe("accessPagination", () => {
  it("handles 0, 100, and 101 item boundaries cleanly", () => {
    const empty = paginateItems([], 1);
    expect(empty).toMatchObject({
      page: 1,
      pageSize: ACCESS_ERRORS_PAGE_SIZE,
      totalItems: 0,
      totalPages: 1,
      rangeStart: 0,
      rangeEnd: 0,
      hasPrev: false,
      hasNext: false,
    });
    expect(empty.pageItems).toEqual([]);

    const exact = paginateItems(makeRows(100), 1);
    expect(exact).toMatchObject({
      page: 1,
      totalPages: 1,
      rangeStart: 1,
      rangeEnd: 100,
      hasPrev: false,
      hasNext: false,
    });
    expect(exact.pageItems).toHaveLength(100);
    expect(paginateItems(makeRows(100), 2).page).toBe(1);

    const rows101 = makeRows(101);
    expect(paginateItems(rows101, 1)).toMatchObject({
      page: 1,
      totalPages: 2,
      rangeStart: 1,
      rangeEnd: 100,
      hasPrev: false,
      hasNext: true,
    });
    const page2 = paginateItems(rows101, 2);
    expect(page2).toMatchObject({
      page: 2,
      totalPages: 2,
      rangeStart: 101,
      rangeEnd: 101,
      hasPrev: true,
      hasNext: false,
    });
    expect(page2.pageItems.map((r) => r.id)).toEqual([101]);
  });

  it("reaches 501+ items and the last matching entry across filtered pages", () => {
    const page6 = paginateItems(makeRows(501), 6);
    expect(page6).toMatchObject({
      page: 6,
      totalPages: 6,
      rangeStart: 501,
      rangeEnd: 501,
      hasPrev: true,
      hasNext: false,
    });
    expect(page6.pageItems.map((r) => r.id)).toEqual([501]);

    // 325 even rows match across 650 total -> 4 pages, last match is #650.
    const matched = filterAccessRows(makeRows(650), "operation not permitted");
    const lastPage = paginateItems(matched, 4);
    expect(lastPage).toMatchObject({
      page: 4,
      totalPages: 4,
      totalItems: 325,
      rangeStart: 301,
      rangeEnd: 325,
      hasPrev: true,
      hasNext: false,
    });
    expect(lastPage.pageItems[lastPage.pageItems.length - 1].id).toBe(650);
  });

  it("clamps pages on data shrink and invalid page numbers", () => {
    expect(paginateItems(makeRows(150), 6)).toMatchObject({
      page: 2,
      totalPages: 2,
      rangeStart: 101,
      rangeEnd: 150,
    });
    expect(paginateItems(makeRows(40), 2)).toMatchObject({
      page: 1,
      totalPages: 1,
      rangeStart: 1,
      rangeEnd: 40,
    });
    expect(paginateItems([], 3)).toMatchObject({
      page: 1,
      totalPages: 1,
      rangeStart: 0,
      rangeEnd: 0,
    });

    const rows = makeRows(120);
    for (const badPage of [0, -5, Number.NaN, Number.POSITIVE_INFINITY, 1.9]) {
      expect(paginateItems(rows, badPage).page).toBe(1);
    }
  });

  it("filters across all captured rows beyond the first 500 before paging", () => {
    const rows = makeRows(650);
    rows[586] = {
      id: 587,
      path: "/Users/alice/Library/Mail/V10/deep-mailbox-587",
      statusLabel: "Inaccessible",
      reasonRaw: "io_error",
      reasonLabel: "I/O error",
      detail: "unique-sentinel-beyond-500",
    };

    const byPath = filterAccessRows(rows, "  DEEP-MAILBOX-587 ");
    expect(byPath.map((r) => r.id)).toEqual([587]);
    expect(filterAccessRows(rows, "unique-sentinel-beyond-500").map((r) => r.id)).toEqual([587]);
    expect(filterAccessRows(rows, "io_error").map((r) => r.id)).toEqual([587]);

    const paged = paginateItems(byPath, 1);
    expect(paged).toMatchObject({ page: 1, totalPages: 1, rangeStart: 1, rangeEnd: 1 });
    expect(paged.pageItems[0].id).toBe(587);
  });
});

describe("AccessErrorsView contract and states", () => {
  const locale = detectInitialLocale();
  const msg = locale === "zh-CN" ? zhCN : en;
  const esc = (s: string) =>
    s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

  const exclusions: ExcludedEntry[] = [
    { path: "/Users/alice/Desktop", reason: "cloud_sync" },
    { path: "/Users/alice/Library/Caches/disk-map", reason: "self_cache" },
  ];

  it("defaults omitted optional props to settled state", () => {
    const html = renderAccessView();
    expect(html).toContain(esc(msg.errors.emptyAllAccessible));
    expect(html).not.toContain("errors-pagination");
  });

  it("renders compact loading, failed, and scanning states without duplicate empty tables or false success", () => {
    const loadingEmpty = renderAccessView({ errorsLoading: true });
    expect(loadingEmpty).toContain(esc(msg.errors.bannerTitleLoading));
    expect(loadingEmpty).not.toContain(esc(msg.errors.emptyAllAccessible));
    expect(loadingEmpty).not.toContain("<table");

    const failedEmpty = renderAccessView({ errorsFailed: true, onRetryErrors: () => {} });
    expect(failedEmpty).toContain(esc(msg.errors.bannerTitleFailed));
    expect(failedEmpty).toContain(esc(msg.errors.retryLoad));
    expect(failedEmpty).not.toContain(esc(msg.errors.emptyAllAccessible));
    expect(failedEmpty).not.toContain("<table");

    const scanningEmpty = renderAccessView({ scanning: true });
    expect(scanningEmpty).toContain(esc(msg.errors.bannerTitleScanning));
    expect(scanningEmpty).not.toContain(esc(msg.errors.emptyAllAccessible));
    expect(scanningEmpty).not.toContain("<table");
  });

  it("keeps known exclusions visible and filterable during loading and failure", () => {
    const loadingWithExcl = renderAccessView({ errorsLoading: true, excludedPaths: exclusions });
    expect(loadingWithExcl).toContain("/Users/alice/Desktop");
    expect(loadingWithExcl).toContain("access-status-excluded");
    expect(loadingWithExcl).not.toContain(esc(msg.errors.emptyAllAccessible));

    const failedWithExcl = renderAccessView({
      errorsFailed: true,
      excludedPaths: exclusions,
      onRetryErrors: () => {},
    });
    expect(failedWithExcl).toContain("/Users/alice/Desktop");
    expect(failedWithExcl).toContain("access-status-excluded");
    expect(failedWithExcl).toContain(esc(msg.errors.retryLoad));
    expect(failedWithExcl).not.toContain(esc(msg.errors.emptyAllAccessible));
  });

  it("bounds 501+ items to 100 rows/page, renders range once, and shows accessible pager", () => {
    const errors: AccessError[] = Array.from({ length: 501 }, (_, i) => ({
      path: `/System/Restricted/item-${String(i + 1).padStart(4, "0")}`,
      reason: "permission_denied",
      detail: `Permission denied (#${i + 1})`,
    }));
    const html = renderAccessView({ errors, excludedPaths: exclusions });

    const rowMatches = html.match(/<tr[^>]*><td class="error-path-cell">/g) ?? [];
    expect(rowMatches).toHaveLength(100);
    expect(html).toContain("access-status-excluded");
    expect(html).toContain("access-status-error");

    const expectedRange = esc(
      msg.errors.rangeCount(
        formatCount(1, locale),
        formatCount(100, locale),
        formatCount(503, locale),
      ),
    );
    expect(html.split(expectedRange)).toHaveLength(2);
    expect(html).toContain(`aria-label="${esc(msg.errors.paginationAria)}"`);
    expect(html).toContain(
      esc(msg.errors.pageIndicator(formatCount(1, locale), formatCount(6, locale))),
    );
    expect(html).toContain(esc(msg.errors.includeCloudButton));
  });

  it("provides bilingual startup recovery and natural localized pagination strings", () => {
    expect(en.loading.failedTitle).toBeTruthy();
    expect(en.loading.retry).toBeTruthy();
    expect(zhCN.loading.failedTitle).toBeTruthy();
    expect(zhCN.loading.retry).toBeTruthy();

    expect(zhCN.errors.bannerTitleFailed).toBe("访问错误列表加载失败");
    expect(en.errors.rangeCount("1", "100", "501")).toBe("Showing 1–100 of 501");
    expect(zhCN.errors.rangeCount("1", "100", "501")).toBe("显示第 1–100 条，共 501 条");
    expect(en.errors.filteredRangeCount("1–1", "1", "650", 1)).toBe(
      "Showing 1–1 of 1 match (650 total)",
    );
    expect(zhCN.errors.filteredRangeCount("101–200", "250", "650", 250)).toBe(
      "显示第 101–200 条，共 250 条匹配（总计 650 条）",
    );
  });
});
