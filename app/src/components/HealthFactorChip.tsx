/**
 * HealthFactorChip — DESIGN.md: "a persistent Health Factor chip in the
 * header when the user has a borrow (green ≥2, amber 1–2, red <1)".
 * The label "HF" + numeric value means the state is never color-only
 * (DESIGN.md accessibility).
 */
import { formatHealthFactor, healthBand } from '../lib/format';

export interface HealthFactorChipProps {
  /** WAD-scaled health factor; null hides the chip (no borrow). */
  readonly healthFactorWad: bigint | null;
}

const BAND_CLASS = {
  healthy: 'hf-healthy',
  warning: 'hf-warning',
  danger: 'hf-danger',
} as const;

const BAND_LABEL = {
  healthy: 'healthy',
  warning: 'at risk',
  danger: 'liquidatable',
} as const;

export function HealthFactorChip({ healthFactorWad }: HealthFactorChipProps): JSX.Element | null {
  if (healthFactorWad === null) return null;
  const band = healthBand(healthFactorWad);
  return (
    <span
      className={`hf-chip ${BAND_CLASS[band]}`}
      title={`Health factor ${formatHealthFactor(healthFactorWad)} — ${BAND_LABEL[band]}`}
    >
      <span className="text-secondary">HF</span>
      <span className="num hf-value">{formatHealthFactor(healthFactorWad)}</span>
    </span>
  );
}
