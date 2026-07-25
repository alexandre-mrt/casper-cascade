/**
 * Client-side constant-product math, mirroring the Pair contract exactly
 * (x·y=k with a 0.3% fee: amount_in_with_fee = amount_in · 997 / 1000).
 * Used for quoting; on-chain `get_amount_out_view` is authoritative when a
 * node is connected.
 */

const FEE_NUMERATOR = 997n;
const FEE_DENOMINATOR = 1000n;
/** Basis-points denominator for slippage math. */
export const BPS = 10_000n;

/** Output amount for a swap of `amountIn` against (reserveIn, reserveOut). */
export function getAmountOut(amountIn: bigint, reserveIn: bigint, reserveOut: bigint): bigint {
  if (amountIn <= 0n || reserveIn <= 0n || reserveOut <= 0n) return 0n;
  const amountInWithFee = amountIn * FEE_NUMERATOR;
  return (amountInWithFee * reserveOut) / (reserveIn * FEE_DENOMINATOR + amountInWithFee);
}

/**
 * Price impact in percent (includes the 0.3% fee): how much worse the
 * execution price is vs the spot price `reserveOut/reserveIn`.
 */
export function priceImpactPct(amountIn: bigint, reserveIn: bigint, reserveOut: bigint): number {
  if (amountIn <= 0n || reserveIn <= 0n || reserveOut <= 0n) return 0;
  const spotOut = (amountIn * reserveOut) / reserveIn;
  if (spotOut === 0n) return 0;
  const execOut = getAmountOut(amountIn, reserveIn, reserveOut);
  const impactBps = ((spotOut - execOut) * BPS) / spotOut;
  return Number(impactBps) / 100;
}

/** Minimum acceptable output after applying slippage tolerance in bps. */
export function applySlippage(amountOut: bigint, slippageBps: number): bigint {
  return (amountOut * (BPS - BigInt(slippageBps))) / BPS;
}

/**
 * Mid price of `tokenOut` per `tokenIn`, as a float for display only
 * (never used for on-chain amounts).
 */
export function midPrice(
  reserveIn: bigint,
  reserveOut: bigint,
  decimalsIn: number,
  decimalsOut: number,
): number {
  if (reserveIn === 0n) return 0;
  // Scale to 6 decimal places of precision before converting to Number.
  const scaled =
    (reserveOut * 10n ** BigInt(6 + decimalsIn)) / (reserveIn * 10n ** BigInt(decimalsOut));
  return Number(scaled) / 1e6;
}
