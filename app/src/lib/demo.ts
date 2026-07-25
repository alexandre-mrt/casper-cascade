/**
 * Read-only demo dataset, shown when no node / no deployment is configured
 * (DESIGN.md: the app must render all three screens and never white-screen).
 *
 * The shapes flow through the SDK's own types (`Reserves`, `MarketState`,
 * `AddressBook`), so swapping in live `CascadeClient` query results is a
 * drop-in replacement — see `lib/data.ts`.
 */
import type { AddressBook, CasperAddress, MarketState, Reserves } from '@cascade/sdk';
import { RAY, WAD } from './format';

export interface TokenInfo {
  readonly symbol: string;
  readonly name: string;
  readonly decimals: number;
  readonly address: CasperAddress;
  /** WAD-scaled USD price (oracle convention). */
  readonly priceWad: bigint;
}

export interface PoolView {
  /** Display name, e.g. "mWCSPR/mUSDC" (AddressBook pair key). */
  readonly name: string;
  readonly pair: CasperAddress;
  readonly token0: TokenInfo;
  readonly token1: TokenInfo;
  readonly reserves: Reserves;
  readonly lpTotalSupply: bigint;
  /** Connected user's LP balance; null when unknown (no wallet). */
  readonly userLp: bigint | null;
}

export interface MarketView {
  readonly token: TokenInfo;
  readonly market: CasperAddress;
  readonly state: MarketState;
  /** Annualized rates in percent (derived from the kink rate model). */
  readonly supplyApyPct: number;
  readonly borrowApyPct: number;
  /** Connected user's balances in underlying units; null when unknown. */
  readonly userSupply: bigint | null;
  readonly userBorrow: bigint | null;
}

export interface AccountView {
  /** WAD health factor; null when the user has no borrow (chip hidden). */
  readonly healthFactorWad: bigint | null;
  readonly collateralValueWad: bigint;
  readonly borrowValueWad: bigint;
}

/** Deterministic fake package hashes for the demo book (not real contracts). */
function demoHash(seed: string): CasperAddress {
  return `hash-${seed.repeat(64).slice(0, 64)}`;
}

export const DEMO_TOKENS: readonly TokenInfo[] = [
  {
    symbol: 'mWCSPR',
    name: 'Mock Wrapped CSPR',
    decimals: 9,
    address: demoHash('a1'),
    priceWad: 45n * 10n ** 15n, // $0.045
  },
  {
    symbol: 'mUSDC',
    name: 'Mock USD Coin',
    decimals: 6,
    address: demoHash('b2'),
    priceWad: WAD, // $1.00
  },
  {
    symbol: 'mWETH',
    name: 'Mock Wrapped Ether',
    decimals: 18,
    address: demoHash('c3'),
    priceWad: 2_540n * WAD, // $2540
  },
] as const;

export function tokenBySymbol(symbol: string): TokenInfo {
  const token = DEMO_TOKENS.find((t) => t.symbol === symbol);
  if (token === undefined) {
    throw new Error(`demo dataset: unknown token symbol "${symbol}"`);
  }
  return token;
}

const WCSPR = tokenBySymbol('mWCSPR');
const USDC = tokenBySymbol('mUSDC');
const WETH = tokenBySymbol('mWETH');

export const DEMO_POOLS: readonly PoolView[] = [
  {
    name: 'mWCSPR/mUSDC',
    pair: demoHash('d4'),
    token0: WCSPR,
    token1: USDC,
    // 12.4M CSPR ≈ $558k against 558k USDC — consistent with the $0.045 price.
    reserves: { reserve0: 12_400_000n * 10n ** 9n, reserve1: 558_000n * 10n ** 6n },
    lpTotalSupply: 2_630_000n * 10n ** 9n,
    userLp: null,
  },
  {
    name: 'mWETH/mUSDC',
    pair: demoHash('e5'),
    token0: WETH,
    token1: USDC,
    // 92.5 WETH against 235k USDC ≈ $2540/WETH.
    reserves: { reserve0: 925n * 10n ** 17n, reserve1: 235_000n * 10n ** 6n },
    lpTotalSupply: 4_663n * 10n ** 15n,
    userLp: null,
  },
] as const;

/** Kink interest-rate model params (mirrors the contracts' linear-kink model). */
const RATE_MODEL = {
  basePct: 1.0,
  slope1Pct: 6.0,
  slope2Pct: 120.0,
  kink: 0.8,
} as const;

/** Borrow APR (%) for a utilization in [0, 1] under the kink model. */
export function borrowAprPct(utilization: number): number {
  const { basePct, slope1Pct, slope2Pct, kink } = RATE_MODEL;
  if (utilization <= kink) return basePct + (utilization / kink) * slope1Pct;
  return basePct + slope1Pct + ((utilization - kink) / (1 - kink)) * slope2Pct;
}

/** Supply APR (%) = borrow APR × utilization × (1 − reserve factor 10%). */
export function supplyAprPct(utilization: number): number {
  return borrowAprPct(utilization) * utilization * 0.9;
}

function demoMarket(
  token: TokenInfo,
  seed: string,
  totalSupply: bigint,
  utilizationPct: number,
): MarketView {
  const utilization = utilizationPct / 100;
  const totalBorrows = (totalSupply * BigInt(utilizationPct)) / 100n;
  const state: MarketState = {
    totalSupply,
    totalBorrows,
    exchangeRate: RAY + RAY / 50n, // 1.02: some interest already accrued
    utilization: (RAY * BigInt(utilizationPct)) / 100n,
  };
  return {
    token,
    market: demoHash(seed),
    state,
    supplyApyPct: supplyAprPct(utilization),
    borrowApyPct: borrowAprPct(utilization),
    userSupply: null,
    userBorrow: null,
  };
}

export const DEMO_MARKETS: readonly MarketView[] = [
  demoMarket(WCSPR, 'f6', 48_000_000n * 10n ** 9n, 62),
  demoMarket(USDC, 'a7', 1_250_000n * 10n ** 6n, 84),
  demoMarket(WETH, 'b8', 310n * WAD, 41),
] as const;

/**
 * Demo account position, used once a wallet is connected while in demo mode:
 * a live-looking borrow so the Health Factor chip is exercised (amber band).
 */
export const DEMO_ACCOUNT: AccountView = {
  healthFactorWad: 1_620n * 10n ** 15n, // 1.62 → amber (1–2) per DESIGN.md
  collateralValueWad: 1_240n * WAD,
  borrowValueWad: 510n * WAD,
} as const;

/** Demo per-token wallet positions (underlying units), keyed by symbol. */
export const DEMO_POSITIONS: Readonly<Record<string, { supply: bigint; borrow: bigint }>> = {
  mWCSPR: { supply: 18_500n * 10n ** 9n, borrow: 0n },
  mUSDC: { supply: 0n, borrow: 510n * 10n ** 6n },
  mWETH: { supply: 0n, borrow: 0n },
};

/** AddressBook mirroring the demo entities (used to build a demo client). */
export const DEMO_ADDRESS_BOOK: AddressBook = {
  factory: demoHash('1a'),
  router: demoHash('2b'),
  lendingPool: demoHash('3c'),
  priceOracle: demoHash('4d'),
  tokens: Object.fromEntries(DEMO_TOKENS.map((t) => [t.symbol, t.address])),
  pairs: Object.fromEntries(DEMO_POOLS.map((p) => [p.name, p.pair])),
  markets: Object.fromEntries(DEMO_MARKETS.map((m) => [m.token.symbol, m.market])),
};
