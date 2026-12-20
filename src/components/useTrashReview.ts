import { useEffect, useMemo, useState } from "react";
import { inspectTrashBatch, inspectTrashTarget } from "../api";
import { useI18n } from "../i18n";
import type { TrashPreflight } from "../types";

type Review = {
  request: { paths: string[] | null; attempt: number };
  results: TrashPreflight[];
  error: string | null;
  acknowledged: boolean;
};

// The caller memoizes paths for the lifetime of a selection. A fresh review,
// changed selection or retry must never inherit a previous acknowledgement.
export function useTrashReview(paths: string[] | null, busy: boolean) {
  const { messages } = useI18n();
  const [attempt, setAttempt] = useState(0);
  const request = useMemo(() => ({ paths, attempt }), [paths, attempt]);
  const [review, setReview] = useState<Review | null>(null);
  const mismatch = messages.trashModal.mismatch;

  useEffect(() => {
    if (!paths?.length) {
      setReview(null);
      return;
    }
    let cancelled = false;
    async function inspect(targets: string[]) {
      try {
        const results = targets.length === 1
          ? [await inspectTrashTarget(targets[0])]
          : await inspectTrashBatch(targets);
        if (!matchesSelection(targets, results)) {
          throw new Error(mismatch);
        }
        if (!cancelled) setReview({ request, results, error: null, acknowledged: false });
      } catch (err) {
        const error = err instanceof Error ? err.message : String(err);
        if (!cancelled) setReview({ request, results: [], error: error || mismatch, acknowledged: false });
      }
    }
    void inspect(paths);
    return () => { cancelled = true; };
  }, [request, paths, mismatch]);

  return {
    ...reviewStatus(request, review, busy),
    setForceWithHandles: (acknowledged: boolean) => {
      if (review?.request === request) setReview({ ...review, acknowledged });
    },
    recheck: () => setAttempt((n) => n + 1),
  };
}

export function reviewStatus(request: Review["request"], review: Review | null, busy: boolean) {
  const current = review?.request === request ? review : null;
  const preflights = current?.results ?? [];
  const hasActiveHandles = preflights.some((item) => item.active_handles.length > 0);
  const forceWithHandles = current?.acknowledged ?? false;
  return {
    preflights,
    checking: !current,
    preflightError: current?.error,
    hasActiveHandles,
    forceWithHandles,
    confirmDisabled: busy || !preflights.length || (hasActiveHandles && !forceWithHandles),
  };
}

export function matchesSelection(paths: string[], results: TrashPreflight[]) {
  return paths.length > 0 && results.length === paths.length &&
    results.every((report, i) => Boolean(report.identity) && report.path === paths[i]);
}
