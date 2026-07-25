/**
 * UtilizationBar — DESIGN.md lending table: "utilization bar (thin,
 * #262B33 track + accent fill)". The percentage is always rendered as a
 * number next to the bar so the value is never conveyed by the bar alone
 * (DESIGN.md accessibility).
 */
import { formatPercent } from '../lib/format';

export interface UtilizationBarProps {
  /** Utilization in [0, 1]. */
  readonly value: number;
}

export function UtilizationBar({ value }: UtilizationBarProps): JSX.Element {
  const pct = Math.min(Math.max(value, 0), 1) * 100;
  return (
    <span className="util-cell">
      <span className="num">{formatPercent(pct, 1)}</span>
      <span className="util-track" aria-hidden="true">
        <span className="util-fill" style={{ width: `${pct}%` }} />
      </span>
    </span>
  );
}
