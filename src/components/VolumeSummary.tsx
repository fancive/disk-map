import { useI18n } from "../i18n";
import type { VolumeSummary as VolumeSummaryData } from "../types";
import { formatBytes, formatPercent } from "../utils/format";

interface VolumeSummaryProps {
  volume: VolumeSummaryData;
  onOpenUnlocated?: () => void;
}

interface Segment {
  key: string;
  label: string;
  bytes: number;
  color: string;
}

export function VolumeSummary({ volume, onOpenUnlocated }: VolumeSummaryProps) {
  const { messages } = useI18n();
  const total = Math.max(volume.total_bytes, 1);
  const segments: Segment[] = [
    { key: "scanned", label: messages.volume.scanned, bytes: volume.scanned_bytes, color: "#90A58B" },
    { key: "unlocated", label: messages.volume.unlocated, bytes: volume.unlocated_bytes, color: "#B8B4AC" },
    { key: "system_other", label: messages.volume.systemAndOther, bytes: volume.system_and_other_bytes, color: "#CF9E85" },
    { key: "reserved", label: messages.volume.systemReserved, bytes: volume.system_reserved_bytes, color: "#CCB686" },
    { key: "available", label: messages.volume.available, bytes: volume.available_bytes, color: "#96AEBF" },
  ];

  const size = 148;
  const stroke = 20;
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;

  let offset = 0;
  const arcs = segments.map((seg) => {
    const ratio = Math.max(0, seg.bytes) / total;
    const len = ratio * circumference;
    const dashOffset = -offset;
    offset += len;
    return { ...seg, len, dashOffset };
  });

  return (
    <section className="volume-summary" aria-label={messages.volume.ariaLabel}>
      <div className="donut-wrap">
        <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="donut-svg">
          <circle
            cx={size / 2}
            cy={size / 2}
            r={radius}
            fill="none"
            stroke="var(--donut-track)"
            strokeWidth={stroke}
          />
          {arcs.map(
            (arc) =>
              arc.len > 0.5 && (
                <circle
                  key={arc.key}
                  cx={size / 2}
                  cy={size / 2}
                  r={radius}
                  fill="none"
                  stroke={arc.color}
                  strokeWidth={stroke}
                  strokeDasharray={`${arc.len} ${circumference}`}
                  strokeDashoffset={arc.dashOffset}
                  transform={`rotate(-90 ${size / 2} ${size / 2})`}
                />
              ),
          )}
        </svg>
        <div className="donut-center">
          <span className="donut-label">{messages.volume.total}</span>
          <span className="donut-total">{formatBytes(volume.total_bytes)}</span>
        </div>
      </div>

      <div className="volume-legend">
        {segments.map((seg) => {
          if (seg.key === "unlocated" && onOpenUnlocated) {
            return (
              <button
                type="button"
                className="legend-row legend-row-action"
                key={seg.key}
                onClick={onOpenUnlocated}
                title={messages.volume.viewInaccessible}
              >
                <span className="legend-swatch" style={{ backgroundColor: seg.color }} />
                <span className="legend-name legend-name-action">
                  <span>{seg.label}</span>
                  <svg
                    className="legend-chevron"
                    width="13"
                    height="13"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    aria-hidden="true"
                  >
                    <polyline points="9 18 15 12 9 6" />
                  </svg>
                </span>
                <span className="legend-bytes">{formatBytes(seg.bytes)}</span>
                <span className="legend-pct">{formatPercent(seg.bytes, total)}</span>
              </button>
            );
          }

          return (
            <div className="legend-row" key={seg.key}>
              <span className="legend-swatch" style={{ backgroundColor: seg.color }} />
              <span className="legend-name">{seg.label}</span>
              <span className="legend-bytes">{formatBytes(seg.bytes)}</span>
              <span className="legend-pct">{formatPercent(seg.bytes, total)}</span>
            </div>
          );
        })}

        {(volume.purgeable_bytes > 0 || (volume.scanned_overcount_bytes ?? 0) > 0) && (
          <div className="volume-notes">
            {volume.purgeable_bytes > 0 && (
              <span
                className="volume-purgeable-pill"
                title={messages.volume.purgeableHint}
              >
                {messages.volume.purgeablePill(formatBytes(volume.purgeable_bytes))}
              </span>
            )}
            {(volume.scanned_overcount_bytes ?? 0) > 0 && (
              <span className="volume-overcount-note">
                {messages.volume.overcountNote(
                  formatBytes(volume.scanned_overcount_bytes ?? 0),
                )}
              </span>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
