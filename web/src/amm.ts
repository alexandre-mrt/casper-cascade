/**
 * Display-side mirror of the contracts' constant-product math
 * (`common::get_amount_out`). Floating point is fine here: this only renders
 * a preview quote — the on-chain math is integer U256/U512.
 */

export interface Pool {
  readonly musdc: number;
  readonly wcspr: number;
}

/** Mock pool used by the hero widget and the ticker (~$2.4M a side). */
export const INITIAL_POOL: Pool = { musdc: 2_400_000, wcspr: 205_000_000 };

/** 0.30% swap fee, expressed exactly as the contracts do: 997/1000. */
export const FEE_NUMERATOR = 997;
export const FEE_DENOMINATOR = 1000;
export const SWAP_FEE = 1 - FEE_NUMERATOR / FEE_DENOMINATOR;

export const getAmountOut = (amountIn: number, reserveIn: number, reserveOut: number): number => {
  if (amountIn <= 0 || reserveIn <= 0 || reserveOut <= 0) return 0;
  const amountInWithFee = amountIn * FEE_NUMERATOR;
  return (amountInWithFee * reserveOut) / (reserveIn * FEE_DENOMINATOR + amountInWithFee);
};

/** Price impact excluding the fee, the way real swap UIs report it. */
export const priceImpact = (amountIn: number, reserveIn: number, reserveOut: number): number => {
  if (amountIn <= 0 || reserveIn <= 0 || reserveOut <= 0) return 0;
  const spotAfterFee = (reserveOut / reserveIn) * (FEE_NUMERATOR / FEE_DENOMINATOR);
  const execution = getAmountOut(amountIn, reserveIn, reserveOut) / amountIn;
  return Math.max(0, 1 - execution / spotAfterFee);
};

export const formatAmount = (value: number, maxFraction = 2, minFraction = 2): string =>
  value.toLocaleString('en-US', {
    minimumFractionDigits: minFraction,
    maximumFractionDigits: maxFraction,
  });

export const parseAmount = (raw: string): number => {
  const value = Number.parseFloat(raw.replace(/,/g, ''));
  return Number.isFinite(value) && value > 0 ? value : 0;
};

/** Log-uniform random in [min, max] — small trades common, whales rare. */
export const logRandom = (min: number, max: number): number =>
  Math.exp(Math.log(min) + Math.random() * (Math.log(max) - Math.log(min)));
