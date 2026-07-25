/**
 * Data loading: real SDK queries when a configured `CascadeClient` is
 * available, demo dataset otherwise — same view-model types either way, so
 * the screens are agnostic to the source.
 *
 * Note: `CascadeClient` read helpers need a `ContractViewCaller` (speculative
 * exec or indexer). Without one they return `{ success: false }` and we fall
 * back per-entity to the demo values instead of crashing (DESIGN.md: never
 * white-screen).
 */
import type { CascadeClient, CasperAddress } from '@cascade/sdk';
import {
  type AccountView,
  DEMO_ACCOUNT,
  DEMO_MARKETS,
  DEMO_POOLS,
  DEMO_POSITIONS,
  type MarketView,
  type PoolView,
} from './demo';

/** Where the currently displayed data comes from. */
export type DataSource = 'demo' | 'node';

export interface ProtocolData {
  readonly source: DataSource;
  readonly pools: readonly PoolView[];
  readonly markets: readonly MarketView[];
}

/**
 * Loads pools + markets. When `client` is null (unconfigured or node down)
 * this resolves synchronously to the demo dataset.
 */
export async function loadProtocolData(client: CascadeClient | null): Promise<ProtocolData> {
  if (client === null) {
    return { source: 'demo', pools: DEMO_POOLS, markets: DEMO_MARKETS };
  }
  const pools = await Promise.all(
    DEMO_POOLS.map(async (pool): Promise<PoolView> => {
      const address = client.addresses.pairs[pool.name] ?? pool.pair;
      const reserves = await client.getReserves(address);
      const lpSupply = await client.totalSupply(address);
      return {
        ...pool,
        pair: address,
        reserves: reserves.success ? reserves.data : pool.reserves,
        lpTotalSupply: lpSupply.success ? lpSupply.data : pool.lpTotalSupply,
      };
    }),
  );
  const markets = await Promise.all(
    DEMO_MARKETS.map(async (market): Promise<MarketView> => {
      const address = client.addresses.markets[market.token.symbol] ?? market.market;
      const state = await client.marketState(address);
      return {
        ...market,
        market: address,
        state: state.success ? state.data : market.state,
      };
    }),
  );
  return { source: 'node', pools, markets };
}

/**
 * Loads the connected account's aggregate position (health factor chip).
 * Demo mode returns the canned position so the HF chip is exercised.
 */
export async function loadAccountView(
  client: CascadeClient | null,
  accountHash: CasperAddress | null,
): Promise<AccountView> {
  if (accountHash === null) {
    return { healthFactorWad: null, collateralValueWad: 0n, borrowValueWad: 0n };
  }
  if (client === null) {
    return DEMO_ACCOUNT;
  }
  const [hf, liquidity] = await Promise.all([
    client.healthFactor(accountHash),
    client.accountLiquidity(accountHash),
  ]);
  if (!hf.success || !liquidity.success) return DEMO_ACCOUNT;
  return {
    healthFactorWad: liquidity.data.borrowValue > 0n ? hf.data : null,
    collateralValueWad: liquidity.data.collateralValue,
    borrowValueWad: liquidity.data.borrowValue,
  };
}

/** Per-market user positions; demo values when no live read path exists. */
export async function loadPositions(
  client: CascadeClient | null,
  accountHash: CasperAddress | null,
  markets: readonly MarketView[],
): Promise<readonly MarketView[]> {
  if (accountHash === null) return markets;
  if (client === null) {
    return markets.map((market) => {
      const position = DEMO_POSITIONS[market.token.symbol];
      return position === undefined
        ? market
        : { ...market, userSupply: position.supply, userBorrow: position.borrow };
    });
  }
  return Promise.all(
    markets.map(async (market): Promise<MarketView> => {
      const [supply, borrow] = await Promise.all([
        client.supplyBalanceOf(market.market, accountHash),
        client.borrowBalanceOf(market.market, accountHash),
      ]);
      return {
        ...market,
        userSupply: supply.success ? supply.data : null,
        userBorrow: borrow.success ? borrow.data : null,
      };
    }),
  );
}
