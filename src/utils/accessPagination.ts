export const ACCESS_ERRORS_PAGE_SIZE = 100;

export interface AccessFilterableRow {
  path: string;
  statusLabel: string;
  reasonRaw: string;
  reasonLabel: string;
  detail: string;
}

export interface PaginationResult<T> {
  page: number;
  pageSize: number;
  totalItems: number;
  totalPages: number;
  rangeStart: number;
  rangeEnd: number;
  hasPrev: boolean;
  hasNext: boolean;
  pageItems: T[];
}

export function filterAccessRows<T extends AccessFilterableRow>(
  rows: readonly T[],
  query: string,
): readonly T[] {
  const q = query.trim().toLowerCase();
  if (!q) {
    return rows;
  }
  return rows.filter(
    (row) =>
      row.path.toLowerCase().includes(q) ||
      row.statusLabel.toLowerCase().includes(q) ||
      row.reasonRaw.toLowerCase().includes(q) ||
      row.reasonLabel.toLowerCase().includes(q) ||
      row.detail.toLowerCase().includes(q),
  );
}

export function paginateItems<T>(
  items: readonly T[],
  requestedPage: number,
  pageSize: number = ACCESS_ERRORS_PAGE_SIZE,
): PaginationResult<T> {
  const safeSize =
    Number.isFinite(pageSize) && pageSize >= 1
      ? Math.floor(pageSize)
      : ACCESS_ERRORS_PAGE_SIZE;
  const totalItems = items.length;

  if (totalItems === 0) {
    return {
      page: 1,
      pageSize: safeSize,
      totalItems: 0,
      totalPages: 1,
      rangeStart: 0,
      rangeEnd: 0,
      hasPrev: false,
      hasNext: false,
      pageItems: [],
    };
  }

  const totalPages = Math.ceil(totalItems / safeSize);
  const page =
    !Number.isFinite(requestedPage) || requestedPage < 1
      ? 1
      : Math.min(Math.floor(requestedPage), totalPages);
  const startIndex = (page - 1) * safeSize;
  const endIndex = Math.min(startIndex + safeSize, totalItems);

  return {
    page,
    pageSize: safeSize,
    totalItems,
    totalPages,
    rangeStart: startIndex + 1,
    rangeEnd: endIndex,
    hasPrev: page > 1,
    hasNext: page < totalPages,
    pageItems: items.slice(startIndex, endIndex),
  };
}
