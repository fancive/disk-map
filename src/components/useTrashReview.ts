import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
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
  const dialogRef = useRef<HTMLDivElement>(null);
  const open = Boolean(paths?.length);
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
        if (results.length !== targets.length || results.some((r, i) => !r.identity || r.path !== targets[i])) {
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

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !dialog) return;
    const previous = document.activeElement;
    dialog.querySelector<HTMLElement>(".modal-actions .btn-secondary")?.focus();
    function keepFocus(event: KeyboardEvent) {
      if (event.key !== "Tab" || !dialog) return;
      const controls = dialog.querySelectorAll<HTMLElement>("button:enabled, input:enabled");
      const first = controls[0];
      const last = controls[controls.length - 1];
      const outside = !dialog.contains(document.activeElement);
      if (outside || document.activeElement === (event.shiftKey ? first : last)) {
        event.preventDefault();
        (event.shiftKey ? last : first)?.focus();
      }
    }
    window.addEventListener("keydown", keepFocus, true);
    return () => {
      window.removeEventListener("keydown", keepFocus, true);
      if (previous instanceof HTMLElement) previous.focus();
    };
  }, [open]);

  const current = review?.request === request ? review : null;
  const preflights = current?.results ?? [];
  const hasActiveHandles = preflights.some((item) => item.active_handles.length > 0);
  const forceWithHandles = current?.acknowledged ?? false;
  return {
    dialogRef,
    preflights,
    checking: !current,
    preflightError: current?.error,
    hasActiveHandles,
    forceWithHandles,
    setForceWithHandles: (acknowledged: boolean) => {
      if (current) setReview({ ...current, acknowledged });
    },
    recheck: () => setAttempt((n) => n + 1),
    confirmDisabled: busy || !preflights.length || (hasActiveHandles && !forceWithHandles),
  };
}
