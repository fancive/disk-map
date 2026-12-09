import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import type { TreemapNodeView } from "../types";
import { en, type Messages } from "./en";
import { zhCN } from "./zh-CN";

export type Locale = "en" | "zh-CN";

export type { Messages };

const STORAGE_KEY = "disk-map-locale";

const DICTIONARIES: Record<Locale, Messages> = {
  en,
  "zh-CN": zhCN,
};

export function detectInitialLocale(): Locale {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === "en" || stored === "zh-CN") {
      return stored;
    }
  } catch {
    // Ignore storage access failures in restricted environments.
  }

  if (typeof navigator !== "undefined" && navigator.language.toLowerCase().startsWith("zh")) {
    return "zh-CN";
  }

  return "en";
}

export function localizeNodeName(
  node: Pick<TreemapNodeView, "kind" | "name" | "dir_count" | "aggregated" | "summary_kind">,
  messages: Messages,
): string {
  if (node.kind === "directory" && node.aggregated) {
    return `${node.name} · ${messages.summary.suffix}`;
  }
  if (node.summary_kind === "git") {
    return messages.summary.git;
  }
  if (node.summary_kind === "other_items") {
    return messages.summary.otherItems;
  }
  if (node.summary_kind === "loose_files") {
    return messages.summary.looseFiles;
  }
  if (node.kind === "summary") {
    if (node.name.startsWith(".git")) {
      return messages.summary.git;
    }
    if (node.dir_count > 0) {
      return messages.summary.otherItems;
    }
    return messages.summary.looseFiles;
  }
  return node.name;
}

interface I18nContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  messages: Messages;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocale] = useState<Locale>(detectInitialLocale);

  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      window.localStorage.setItem(STORAGE_KEY, locale);
    } catch {
      // Ignore storage write failures in restricted environments.
    }
  }, [locale]);

  const value = useMemo<I18nContextValue>(
    () => ({
      locale,
      setLocale,
      messages: DICTIONARIES[locale],
    }),
    [locale],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error("useI18n must be used within an I18nProvider");
  }
  return ctx;
}
