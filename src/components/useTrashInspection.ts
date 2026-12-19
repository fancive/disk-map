import { useEffect, useState } from "react";
import { inspectTrashBatch, inspectTrashTarget } from "../api";
import type { TrashPreflight } from "../types";

interface Inspection {
  paths: string[];
  reports: TrashPreflight[];
  error?: string;
}

// Only the exact selection and review session that requested a report may use it.
export function useTrashInspection(paths: string[] | null, busy: boolean) {
  const [inspection, setInspection] = useState<Inspection | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [forceWithHandles, setForceWithHandles] = useState(false);

  useEffect(() => {
    setForceWithHandles(false);
    if (!paths?.length) return;
    let cancelled = false;
    const request = paths.length === 1
      ? inspectTrashTarget(paths[0]).then((report) => [report])
      : inspectTrashBatch(paths);
    request.then(
      (reports) => {
        if (!cancelled) setInspection({ paths, reports });
      },
      (err) => {
        const error = err instanceof Error ? err.message : String(err);
        if (!cancelled) setInspection({ paths, reports: [], error });
      },
    );
    return () => { cancelled = true; };
  }, [paths, attempt]);

  function recheck() {
    setInspection(null);
    setForceWithHandles(false);
    setAttempt((n) => n + 1);
  }

  return {
    ...inspectionStatus(paths, inspection, busy, forceWithHandles),
    forceWithHandles,
    setForceWithHandles,
    recheck,
  };
}

export function inspectionStatus(
  paths: string[] | null,
  inspection: Inspection | null,
  busy: boolean,
  forceWithHandles: boolean,
) {
  const current = inspection?.paths === paths ? inspection : null;
  const reports = current?.reports ?? [];
  const complete = Boolean(
    paths?.length &&
    reports.length === paths.length &&
    reports.every((report, i) => report.path === paths[i]),
  );
  const hasActiveHandles = reports.some((report) => report.active_handles.length > 0);
  return {
    reports,
    checking: !current,
    incomplete: Boolean(current && !complete),
    error: current?.error,
    hasActiveHandles,
    confirmDisabled: busy || !complete || (hasActiveHandles && !forceWithHandles),
  };
}
