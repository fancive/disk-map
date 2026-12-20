// Convert comparisons to inclusive integer bounds for the preview, matching the native parser.
// Shift decimal digits directly so e.g. >1.001K doesn't round down to >=1001.
export function parseSearchQuery(raw: string) {
  let minBytes: number | undefined;
  let maxBytes: number | undefined;
  const words: string[] = [];
  for (const token of raw.trim().split(/\s+/).filter(Boolean)) {
    const match = /^(>=?|<=?)(\d+)(?:\.(\d+))?([kmgt]?)b?$/i.exec(token);
    if (match) {
      const [, op, whole, fraction = "", unit] = match;
      const digits = ["", "K", "M", "G", "T"].indexOf(unit.toUpperCase()) * 3;
      const floor = Number(whole + fraction.slice(0, digits).padEnd(digits, "0"));
      const ceil = floor + Number(/[1-9]/.test(fraction.slice(digits)));
      const bound = op === ">" ? floor + 1 : op === ">=" ? ceil : op === "<" ? ceil - 1 : floor;
      if (Number.isSafeInteger(bound)) {
        if (op.startsWith(">")) minBytes = Math.max(minBytes ?? 0, bound);
        else maxBytes = Math.min(maxBytes ?? Infinity, bound);
        continue;
      }
    }
    words.push(token);
  }
  return { query: words.join(" "), minBytes, maxBytes };
}
