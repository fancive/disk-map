import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { searchNodes } from "../api";
import { localizeNodeName, useI18n } from "../i18n";
import type { SearchResult } from "../types";
import { formatBytes } from "../utils/format";

interface PathSearchProps {
  inputRef: RefObject<HTMLInputElement | null>;
  root: string;
  version: number;
  query: string;
  onChange: (value: string) => void;
  onSelect: (item: SearchResult) => void;
}

export function PathSearch({ inputRef, root, version, query, onChange, onSelect }: PathSearchProps) {
  const { messages } = useI18n();
  const listRef = useRef<HTMLDivElement>(null);
  const [focused, setFocused] = useState(false);
  const [active, setActive] = useState(0);
  const [response, setResponse] = useState<{
    query: string;
    version: number;
    items: SearchResult[];
    failed: boolean;
  } | null>(null);
  const trimmed = query.trim();
  const open = focused && trimmed.length > 0;
  const current = response?.query === trimmed && response.version === version ? response : null;
  const items = current?.items ?? [];
  const prefix = root.endsWith("/") ? root : `${root}/`;

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setActive(0);
    const timer = window.setTimeout(async () => {
      try {
        const items = await searchNodes(trimmed, 30);
        if (!cancelled) setResponse({ query: trimmed, version, items, failed: false });
      } catch {
        if (!cancelled) setResponse({ query: trimmed, version, items: [], failed: true });
      }
    }, 160);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [trimmed, version, open]);

  useLayoutEffect(() => {
    const input = inputRef.current;
    if (!open || !input) return;
    const fitDropdown = () => {
      const space = window.innerHeight - input.getBoundingClientRect().bottom - 18;
      input.parentElement?.style.setProperty("--search-space", `${Math.max(150, space)}px`);
    };
    fitDropdown();
    window.addEventListener("resize", fitDropdown);
    return () => window.removeEventListener("resize", fitDropdown);
  }, [inputRef, open]);

  useLayoutEffect(() => {
    // Scroll only the list. scrollIntoView can shift the entire desktop window.
    const list = listRef.current;
    const option = list?.children[active];
    if (!list || !option) return;
    const bounds = list.getBoundingClientRect();
    const hit = option.getBoundingClientRect();
    if (hit.top < bounds.top) list.scrollTop += hit.top - bounds.top;
    else if (hit.bottom > bounds.bottom) list.scrollTop += hit.bottom - bounds.bottom;
  }, [open, active, current]);

  function select(item: SearchResult) {
    inputRef.current?.blur();
    onSelect(item);
  }

  return (
    <div className="search-wrap">
      <svg className="search-wrap-icon" width="14" height="14" viewBox="0 0 24 24"
        fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
        <circle cx="11" cy="11" r="8" />
        <line x1="21" y1="21" x2="16.65" y2="16.65" />
      </svg>
      <input
        ref={inputRef}
        id="global-search"
        type="search"
        role="combobox"
        autoComplete="off"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={open ? "search-results" : undefined}
        aria-activedescendant={open && items[active] ? `search-hit-${active}` : undefined}
        className="global-search-input"
        placeholder={messages.toolbar.searchPlaceholder}
        aria-label={messages.toolbar.searchAria}
        value={query}
        onChange={(e) => onChange(e.target.value)}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            e.currentTarget.blur();
          } else if (open && items.length && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
            e.preventDefault();
            const step = e.key === "ArrowDown" ? 1 : -1;
            setActive((i) => (i + step + items.length) % items.length);
          } else if (open && e.key === "Enter" && items[active]) {
            e.preventDefault();
            select(items[active]);
          }
        }}
      />
      {open && (
        <div className="search-dropdown" onMouseDown={(e) => e.preventDefault()}>
          {items.length === 0 && (
            <div className="search-dropdown-empty" role="status">
              {!current ? messages.toolbar.searchLoading :
                current.failed ? messages.toolbar.searchFailed : messages.toolbar.searchEmpty}
            </div>
          )}
          <div ref={listRef} id="search-results" className="search-dropdown-list" role="listbox"
            aria-busy={!current} aria-label={messages.toolbar.searchResultsAria}>
            {items.map((item, idx) => (
              <button
                key={item.key}
                type="button"
                tabIndex={-1}
                id={`search-hit-${idx}`}
                role="option"
                aria-selected={idx === active}
                className={`search-result-item${idx === active ? " is-active" : ""}`}
                title={item.path}
                onMouseMove={() => setActive(idx)}
                onClick={() => select(item)}
              >
                <span className="search-result-kind" aria-hidden="true">
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
                    strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
                    {item.kind === "directory" ? (
                      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />
                    ) : (
                      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z M14 2v6h6" />
                    )}
                  </svg>
                </span>
                <span className="search-result-text">
                  <span className="search-result-name">
                    {localizeNodeName({ kind: item.kind, name: item.name, dir_count: 0 }, messages)}
                  </span>
                  <span className="search-result-path">
                    {item.path.startsWith(prefix) ? item.path.slice(prefix.length) : item.path}
                  </span>
                </span>
                <span className="search-result-size">{formatBytes(item.allocated_bytes)}</span>
              </button>
            ))}
          </div>
          <div className="search-dropdown-footer">
            <code>type:file &gt;=500M &lt;2G</code> · <code>type:dir</code>
            <div>{messages.toolbar.searchFooter}</div>
          </div>
        </div>
      )}
    </div>
  );
}
