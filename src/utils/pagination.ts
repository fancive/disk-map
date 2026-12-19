export function pageBounds(count: number, requestedPage: number, pageSize: number) {
  const lastPage = Math.max(0, Math.ceil(count / pageSize) - 1);
  const page = Math.max(0, Math.min(requestedPage, lastPage));
  const start = page * pageSize;
  return { page, lastPage, start, end: Math.min(count, start + pageSize) };
}
