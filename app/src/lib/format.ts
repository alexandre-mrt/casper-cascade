/**
 * Formatting helpers for on-chain numbers.
 *
 * Conventions (mirroring the SDK / GROUND_TRUTH_DOCS):
 * - token amounts are U256 bigints in base units (10^decimals),
 * - health factor and prices are WAD (1e18) fixed-point,
 * - rates/utilization are RAY (1e27) fixed-point.
 *
 * All rendered numbers must use the `.num` class (JetBrains Mono +
 * tabular-nums) per DESIGN.md — formatting here, styling in global.css.
 */

export const WAD = 10n ** 18n;
export const RAY = 10n ** 27n;

/** CSPR uses 9 decimals (1 CSPR = 10^9 motes). */
export const CSPR_DECIMALS = 9;

/** Above this WAD health factor we display "∞" (no meaningful risk). */
const HF_DISPLAY_CAP_WAD = 1_000n * WAD;

const INT_GROUP_RE = /\B(?=(\d{3})+(?!\d))/g;

function groupDigits(digits: string): string {
  return digits.replace(INT_GROUP_RE, ',');
}

/**
 * Formats a base-unit bigint amount as a decimal string, e.g.
 * `formatUnits(1234500000n, 9)` → `"1.2345"`. Trailing zeros trimmed.
 */
export function formatUnits(value: bigint, decimals: number, maxFraction = 4): string {
  const negative = value < 0n;
  const abs = negative ? -value : value;
  const base = 10n ** BigInt(decimals);
  const whole = abs / base;
  const fraction = abs % base;
  let fractionText = fraction.toString().padStart(decimals, '0').slice(0, maxFraction);
  fractionText = fractionText.replace(/0+$/, '');
  const wholeText = groupDigits(whole.toString());
  const sign = negative ? '-' : '';
  return fractionText === '' ? `${sign}${wholeText}` : `${sign}${wholeText}.${fractionText}`;
}

/**
 * Parses a user-typed decimal string into base units.
 * Returns null for empty/invalid input or too many fraction digits.
 */
export function parseUnits(text: string, decimals: number): bigint | null {
  const trimmed = text.trim().replace(/,/g, '');
  if (!/^\d*\.?\d*$/.test(trimmed) || trimmed === '' || trimmed === '.') return null;
  const [wholeRaw = '', fractionRaw = ''] = trimmed.split('.');
  if (fractionRaw.length > decimals) return null;
  const whole = wholeRaw === '' ? 0n : BigInt(wholeRaw);
  const fraction = fractionRaw === '' ? 0n : BigInt(fractionRaw.padEnd(decimals, '0'));
  return whole * 10n ** BigInt(decimals) + fraction;
}

/** WAD fixed-point → JS number (safe for display: 6 fraction digits kept). */
export function wadToNumber(value: bigint): number {
  return Number(value / 10n ** 12n) / 1e6;
}

/** RAY fixed-point → JS number in [0, 1] for utilization display. */
export function rayToNumber(value: bigint): number {
  return Number(value / 10n ** 21n) / 1e6;
}

/** Formats a plain percentage number, e.g. 3.1415 → "3.14%". */
export function formatPercent(value: number, digits = 2): string {
  return `${value.toFixed(digits)}%`;
}

/** Formats a WAD health factor: "1.62", or "∞" when effectively unbounded. */
export function formatHealthFactor(hf: bigint): string {
  if (hf >= HF_DISPLAY_CAP_WAD) return '∞';
  return wadToNumber(hf).toFixed(2);
}

/**
 * Health factor risk band per DESIGN.md chip rule:
 * green ≥ 2, amber 1–2, red < 1.
 */
export type HealthBand = 'healthy' | 'warning' | 'danger';

export function healthBand(hf: bigint): HealthBand {
  if (hf >= 2n * WAD) return 'healthy';
  if (hf >= WAD) return 'warning';
  return 'danger';
}

/** Truncates an Odra address: `hash-1234…cdef`. */
export function truncateAddress(address: string): string {
  if (address.length <= 16) return address;
  const dashIndex = address.lastIndexOf('-');
  const prefix = dashIndex === -1 ? '' : address.slice(0, dashIndex + 1);
  const hex = dashIndex === -1 ? address : address.slice(dashIndex + 1);
  return `${prefix}${hex.slice(0, 4)}…${hex.slice(-4)}`;
}

/** Truncates a public key hex: `0203a1b2…9f0e`. */
export function truncateKey(publicKeyHex: string): string {
  if (publicKeyHex.length <= 14) return publicKeyHex;
  return `${publicKeyHex.slice(0, 8)}…${publicKeyHex.slice(-4)}`;
}
