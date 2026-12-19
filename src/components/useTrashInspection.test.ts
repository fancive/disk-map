import { describe, expect, it } from "vitest";
import { demoInspectTrashTarget } from "../demo-data";
import { inspectionStatus } from "./useTrashInspection";

describe("Trash confirmation", () => {
  const paths = ["/example/a", "/example/b"];
  const reports = paths.map(demoInspectTrashTarget);
  const inspection = { paths, reports };

  it("rejects pending, closed, and previous sessions even with identical names", () => {
    expect(inspectionStatus(paths, null, false, false).confirmDisabled).toBe(true);
    expect(inspectionStatus(null, inspection, false, false).confirmDisabled).toBe(true);
    const reopened = inspectionStatus([...paths], inspection, false, true);
    expect(reopened).toMatchObject({ checking: true, confirmDisabled: true, reports: [] });
  });

  it("requires a matching report for every item, even after acknowledging handles", () => {
    for (const invalid of [[], [reports[0]], [reports[0], reports[0]], [...reports].reverse()]) {
      const status = inspectionStatus(paths, { paths, reports: invalid }, false, true);
      expect(status).toMatchObject({ incomplete: true, confirmDisabled: true });
    }
  });

  it("allows only a completed, idle review with acknowledged open files", () => {
    const open = {
      paths,
      reports: [
        reports[0],
        { ...reports[1], active_handles: [{ pid: "10", command: "editor", path: paths[1] }] },
      ],
    };
    expect(inspectionStatus(paths, inspection, false, false).confirmDisabled).toBe(false);
    expect(inspectionStatus(paths, open, false, false).confirmDisabled).toBe(true);
    expect(inspectionStatus(paths, open, false, true).confirmDisabled).toBe(false);
    expect(inspectionStatus(paths, open, true, true).confirmDisabled).toBe(true);
  });
});
