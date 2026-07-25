/**
 * Shared types for the Cascade SDK.
 *
 * Numeric conventions (mirroring `contracts/GROUND_TRUTH_DOCS.md`):
 * - token amounts / LP / prices are `U256` on-chain -> `bigint | string` here,
 * - deadlines / block times are `u64` milliseconds,
 * - interest and health-factor values are WAD (1e18) or RAY (1e27) fixed-point `U256`.
 */

/**
 * An on-chain Odra `Address` in prefixed string form.
 *
 * Odra serializes `Address` as a CLValue `Key`:
 * - accounts:  `account-hash-<64 hex>`  (`Key::Account`)
 * - contracts: `hash-<64 hex>`          (`Key::Hash` of the contract *package* hash)
 */
export type CasperAddress = string;

/** A U256 amount: `bigint` or a base-10 string. */
export type U256Like = bigint | string;

/** A u64 value (deadline in unix ms, index, ...): `bigint` or safe `number`. */
export type U64Like = bigint | number;

/** Deployed contract package addresses for one Cascade deployment. */
export interface AddressBook {
  /** AMM pair registry. */
  readonly factory: CasperAddress;
  /** AMM periphery router. */
  readonly router: CasperAddress;
  /** Lending risk engine / market registry. */
  readonly lendingPool: CasperAddress;
  /** Manual/TWAP price oracle. */
  readonly priceOracle: CasperAddress;
  /** CEP-18 token addresses, keyed by symbol. */
  readonly tokens: Readonly<Record<string, CasperAddress>>;
  /** Pair addresses, keyed by a display name such as "TKA/TKB". */
  readonly pairs: Readonly<Record<string, CasperAddress>>;
  /** Lending market addresses, keyed by underlying symbol. */
  readonly markets: Readonly<Record<string, CasperAddress>>;
}

/** Uniform result wrapper for network-touching SDK calls. */
export type ApiResponse<T> = { success: true; data: T } | { success: false; error: string };

// ---------------------------------------------------------------------------
// CEP-18 token entry point args (MockToken delegates the standard set)
// ---------------------------------------------------------------------------

/** `transfer(recipient, amount)` */
export interface TransferArgs {
  readonly recipient: CasperAddress;
  readonly amount: U256Like;
}

/** `approve(spender, amount)` */
export interface ApproveArgs {
  readonly spender: CasperAddress;
  readonly amount: U256Like;
}

/** `transfer_from(owner, recipient, amount)` */
export interface TransferFromArgs {
  readonly owner: CasperAddress;
  readonly recipient: CasperAddress;
  readonly amount: U256Like;
}

/** `mint(to, amount)` — MockToken only (test/local). */
export interface MintArgs {
  readonly to: CasperAddress;
  readonly amount: U256Like;
}

// ---------------------------------------------------------------------------
// AMM: Pair / Factory / Router
// ---------------------------------------------------------------------------

/** Pair `add_liquidity(amount0, amount1, to)` */
export interface PairAddLiquidityArgs {
  readonly amount0: U256Like;
  readonly amount1: U256Like;
  readonly to: CasperAddress;
}

/** Pair `remove_liquidity(lp, to)` */
export interface PairRemoveLiquidityArgs {
  readonly lp: U256Like;
  readonly to: CasperAddress;
}

/** Pair `swap(amount_in, token_in, min_out, to)` */
export interface SwapArgs {
  readonly amountIn: U256Like;
  readonly tokenIn: CasperAddress;
  readonly minOut: U256Like;
  readonly to: CasperAddress;
}

/** Factory `create_pair(token_a, token_b, pair)` */
export interface CreatePairArgs {
  readonly tokenA: CasperAddress;
  readonly tokenB: CasperAddress;
  readonly pair: CasperAddress;
}

/** Router `add_liquidity(token_a, token_b, ..., to, deadline)` */
export interface RouterAddLiquidityArgs {
  readonly tokenA: CasperAddress;
  readonly tokenB: CasperAddress;
  readonly amountADesired: U256Like;
  readonly amountBDesired: U256Like;
  readonly amountAMin: U256Like;
  readonly amountBMin: U256Like;
  readonly to: CasperAddress;
  /** Unix time in milliseconds (`env.get_block_time()` unit). */
  readonly deadline: U64Like;
}

/** Router `remove_liquidity(token_a, token_b, lp, ..., to, deadline)` */
export interface RouterRemoveLiquidityArgs {
  readonly tokenA: CasperAddress;
  readonly tokenB: CasperAddress;
  readonly lp: U256Like;
  readonly amountAMin: U256Like;
  readonly amountBMin: U256Like;
  readonly to: CasperAddress;
  readonly deadline: U64Like;
}

/** Router `swap_exact_in(amount_in, amount_out_min, path, to, deadline)` */
export interface SwapExactInArgs {
  readonly amountIn: U256Like;
  readonly amountOutMin: U256Like;
  /** Token addresses along the route, length >= 2. */
  readonly path: readonly CasperAddress[];
  readonly to: CasperAddress;
  readonly deadline: U64Like;
}

/** Router `swap_exact_out(amount_out, amount_in_max, path, to, deadline)` */
export interface SwapExactOutArgs {
  readonly amountOut: U256Like;
  readonly amountInMax: U256Like;
  readonly path: readonly CasperAddress[];
  readonly to: CasperAddress;
  readonly deadline: U64Like;
}

// ---------------------------------------------------------------------------
// Lending: PriceOracle / Market / LendingPool
// ---------------------------------------------------------------------------

/** PriceOracle `set_price(asset, price)` — price is WAD-scaled. */
export interface SetPriceArgs {
  readonly asset: CasperAddress;
  readonly price: U256Like;
}

/** PriceOracle `set_twap_source(asset, pair)` */
export interface SetTwapSourceArgs {
  readonly asset: CasperAddress;
  readonly pair: CasperAddress;
}

/** Market `withdraw/repay(amount)` */
export interface MarketAmountArgs {
  readonly amount: U256Like;
}

/**
 * Market `supply(amount, min_shares_out)`. `minSharesOut` is a slippage bound
 * that reverts if fewer shares would be minted; omit (or `0`) for no minimum.
 */
export interface MarketSupplyArgs {
  readonly amount: U256Like;
  readonly minSharesOut?: U256Like;
}

/** LendingPool `borrow/withdraw(asset, amount)` — `asset` is the underlying token. */
export interface PoolAssetAmountArgs {
  readonly asset: CasperAddress;
  readonly amount: U256Like;
}

/** LendingPool `liquidate(borrower, repay_asset, repay_amount, collateral_asset)` */
export interface LiquidateArgs {
  readonly borrower: CasperAddress;
  readonly repayAsset: CasperAddress;
  readonly repayAmount: U256Like;
  readonly collateralAsset: CasperAddress;
}

// ---------------------------------------------------------------------------
// Query results
// ---------------------------------------------------------------------------

/** Pair reserves in canonical (token0, token1) order. */
export interface Reserves {
  readonly reserve0: bigint;
  readonly reserve1: bigint;
}

/** WAD-scaled aggregate position values from `account_liquidity(user)`. */
export interface AccountLiquidity {
  readonly collateralValue: bigint;
  readonly borrowValue: bigint;
}

/** Snapshot of a lending market's global state (all U256 / RAY-scaled rates). */
export interface MarketState {
  readonly totalSupply: bigint;
  readonly totalBorrows: bigint;
  /** RAY-scaled shares -> underlying exchange rate. */
  readonly exchangeRate: bigint;
  /** RAY-scaled utilization in [0, 1]. */
  readonly utilization: bigint;
}
