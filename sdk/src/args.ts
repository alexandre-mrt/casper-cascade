/**
 * Runtime `Args` builders for every Cascade entry point.
 *
 * Named-arg names and CLTypes mirror the Odra contract signatures exactly
 * (Odra generates one named arg per Rust parameter, snake_case):
 * see `contracts/{mock_token,amm,lending}/src/*.rs`.
 */
import { Args } from 'casper-js-sdk';
import type {
  ApproveArgs,
  CasperAddress,
  CreatePairArgs,
  LiquidateArgs,
  MarketAmountArgs,
  MarketSupplyArgs,
  MintArgs,
  PairAddLiquidityArgs,
  PairRemoveLiquidityArgs,
  PoolAssetAmountArgs,
  RouterAddLiquidityArgs,
  RouterRemoveLiquidityArgs,
  SetPriceArgs,
  SetTwapSourceArgs,
  SwapArgs,
  SwapExactInArgs,
  SwapExactOutArgs,
  TransferArgs,
  TransferFromArgs,
} from './types';
import { addressKey, addressList, u32, u64, u256 } from './values';

const NO_ARGS: Record<string, never> = {};

/** Args for entry points that take no parameters (views, `accrue_interest`). */
export function emptyArgs(): Args {
  return Args.fromMap(NO_ARGS);
}

// --- CEP-18 token (MockToken and the Pair's LP token share these) ---

/** `transfer(recipient: Key, amount: U256)` */
export function transferArgs(a: TransferArgs): Args {
  return Args.fromMap({
    recipient: addressKey(a.recipient, 'recipient'),
    amount: u256(a.amount, 'amount'),
  });
}

/** `approve(spender: Key, amount: U256)` */
export function approveArgs(a: ApproveArgs): Args {
  return Args.fromMap({
    spender: addressKey(a.spender, 'spender'),
    amount: u256(a.amount, 'amount'),
  });
}

/** `transfer_from(owner: Key, recipient: Key, amount: U256)` */
export function transferFromArgs(a: TransferFromArgs): Args {
  return Args.fromMap({
    owner: addressKey(a.owner, 'owner'),
    recipient: addressKey(a.recipient, 'recipient'),
    amount: u256(a.amount, 'amount'),
  });
}

/** `mint(to: Key, amount: U256)` — MockToken only. */
export function mintArgs(a: MintArgs): Args {
  return Args.fromMap({
    to: addressKey(a.to, 'to'),
    amount: u256(a.amount, 'amount'),
  });
}

/** `balance_of(address: Key)` */
export function balanceOfArgs(address: CasperAddress): Args {
  return Args.fromMap({ address: addressKey(address, 'address') });
}

/** `allowance(owner: Key, spender: Key)` */
export function allowanceArgs(owner: CasperAddress, spender: CasperAddress): Args {
  return Args.fromMap({
    owner: addressKey(owner, 'owner'),
    spender: addressKey(spender, 'spender'),
  });
}

// --- amm::Pair ---

/** `add_liquidity(amount0: U256, amount1: U256, to: Key)` */
export function pairAddLiquidityArgs(a: PairAddLiquidityArgs): Args {
  return Args.fromMap({
    amount0: u256(a.amount0, 'amount0'),
    amount1: u256(a.amount1, 'amount1'),
    to: addressKey(a.to, 'to'),
  });
}

/** `remove_liquidity(lp: U256, to: Key)` */
export function pairRemoveLiquidityArgs(a: PairRemoveLiquidityArgs): Args {
  return Args.fromMap({
    lp: u256(a.lp, 'lp'),
    to: addressKey(a.to, 'to'),
  });
}

/** `swap(amount_in: U256, token_in: Key, min_out: U256, to: Key)` */
export function swapArgs(a: SwapArgs): Args {
  return Args.fromMap({
    amount_in: u256(a.amountIn, 'amount_in'),
    token_in: addressKey(a.tokenIn, 'token_in'),
    min_out: u256(a.minOut, 'min_out'),
    to: addressKey(a.to, 'to'),
  });
}

/** `get_amount_out_view(amount_in: U256, token_in: Key)` */
export function getAmountOutViewArgs(amountIn: SwapArgs['amountIn'], tokenIn: CasperAddress): Args {
  return Args.fromMap({
    amount_in: u256(amountIn, 'amount_in'),
    token_in: addressKey(tokenIn, 'token_in'),
  });
}

// --- amm::Factory ---

/** `create_pair(token_a: Key, token_b: Key, pair: Key)` */
export function createPairArgs(a: CreatePairArgs): Args {
  return Args.fromMap({
    token_a: addressKey(a.tokenA, 'token_a'),
    token_b: addressKey(a.tokenB, 'token_b'),
    pair: addressKey(a.pair, 'pair'),
  });
}

/** `get_pair(token_a: Key, token_b: Key)` */
export function getPairArgs(tokenA: CasperAddress, tokenB: CasperAddress): Args {
  return Args.fromMap({
    token_a: addressKey(tokenA, 'token_a'),
    token_b: addressKey(tokenB, 'token_b'),
  });
}

/** `pair_at(index: u32)` */
export function pairAtArgs(index: number): Args {
  return Args.fromMap({ index: u32(index, 'index') });
}

// --- amm::Router ---

/** `add_liquidity(token_a, token_b, amount_a_desired, amount_b_desired, amount_a_min, amount_b_min, to, deadline)` */
export function routerAddLiquidityArgs(a: RouterAddLiquidityArgs): Args {
  return Args.fromMap({
    token_a: addressKey(a.tokenA, 'token_a'),
    token_b: addressKey(a.tokenB, 'token_b'),
    amount_a_desired: u256(a.amountADesired, 'amount_a_desired'),
    amount_b_desired: u256(a.amountBDesired, 'amount_b_desired'),
    amount_a_min: u256(a.amountAMin, 'amount_a_min'),
    amount_b_min: u256(a.amountBMin, 'amount_b_min'),
    to: addressKey(a.to, 'to'),
    deadline: u64(a.deadline, 'deadline'),
  });
}

/** `remove_liquidity(token_a, token_b, lp, amount_a_min, amount_b_min, to, deadline)` */
export function routerRemoveLiquidityArgs(a: RouterRemoveLiquidityArgs): Args {
  return Args.fromMap({
    token_a: addressKey(a.tokenA, 'token_a'),
    token_b: addressKey(a.tokenB, 'token_b'),
    lp: u256(a.lp, 'lp'),
    amount_a_min: u256(a.amountAMin, 'amount_a_min'),
    amount_b_min: u256(a.amountBMin, 'amount_b_min'),
    to: addressKey(a.to, 'to'),
    deadline: u64(a.deadline, 'deadline'),
  });
}

/** `swap_exact_in(amount_in: U256, amount_out_min: U256, path: List<Key>, to: Key, deadline: u64)` */
export function swapExactInArgs(a: SwapExactInArgs): Args {
  return Args.fromMap({
    amount_in: u256(a.amountIn, 'amount_in'),
    amount_out_min: u256(a.amountOutMin, 'amount_out_min'),
    path: addressList(a.path, 'path'),
    to: addressKey(a.to, 'to'),
    deadline: u64(a.deadline, 'deadline'),
  });
}

/** `swap_exact_out(amount_out: U256, amount_in_max: U256, path: List<Key>, to: Key, deadline: u64)` */
export function swapExactOutArgs(a: SwapExactOutArgs): Args {
  return Args.fromMap({
    amount_out: u256(a.amountOut, 'amount_out'),
    amount_in_max: u256(a.amountInMax, 'amount_in_max'),
    path: addressList(a.path, 'path'),
    to: addressKey(a.to, 'to'),
    deadline: u64(a.deadline, 'deadline'),
  });
}

// --- lending::PriceOracle ---

/** `set_price(asset: Key, price: U256)` */
export function setPriceArgs(a: SetPriceArgs): Args {
  return Args.fromMap({
    asset: addressKey(a.asset, 'asset'),
    price: u256(a.price, 'price'),
  });
}

/** `set_twap_source(asset: Key, pair: Key)` */
export function setTwapSourceArgs(a: SetTwapSourceArgs): Args {
  return Args.fromMap({
    asset: addressKey(a.asset, 'asset'),
    pair: addressKey(a.pair, 'pair'),
  });
}

/** `get_price(asset: Key)` / `update_twap(asset: Key)` */
export function assetArgs(asset: CasperAddress): Args {
  return Args.fromMap({ asset: addressKey(asset, 'asset') });
}

// --- lending::Market ---

/** `withdraw/repay(amount: U256)` */
export function marketAmountArgs(a: MarketAmountArgs): Args {
  return Args.fromMap({ amount: u256(a.amount, 'amount') });
}

/** `supply(amount: U256, min_shares_out: U256)` — `minSharesOut` defaults to 0 (no minimum). */
export function marketSupplyArgs(a: MarketSupplyArgs): Args {
  return Args.fromMap({
    amount: u256(a.amount, 'amount'),
    min_shares_out: u256(a.minSharesOut ?? 0n, 'min_shares_out'),
  });
}

/** `supply_balance_of(user: Key)` / `borrow_balance_of(user: Key)` */
export function userArgs(user: CasperAddress): Args {
  return Args.fromMap({ user: addressKey(user, 'user') });
}

// --- lending::LendingPool ---

/** `register_market(market: Key)` */
export function registerMarketArgs(market: CasperAddress): Args {
  return Args.fromMap({ market: addressKey(market, 'market') });
}

/** `borrow(asset: Key, amount: U256)` / `withdraw(asset: Key, amount: U256)` */
export function poolAssetAmountArgs(a: PoolAssetAmountArgs): Args {
  return Args.fromMap({
    asset: addressKey(a.asset, 'asset'),
    amount: u256(a.amount, 'amount'),
  });
}

/** `liquidate(borrower: Key, repay_asset: Key, repay_amount: U256, collateral_asset: Key)` */
export function liquidateArgs(a: LiquidateArgs): Args {
  return Args.fromMap({
    borrower: addressKey(a.borrower, 'borrower'),
    repay_asset: addressKey(a.repayAsset, 'repay_asset'),
    repay_amount: u256(a.repayAmount, 'repay_amount'),
    collateral_asset: addressKey(a.collateralAsset, 'collateral_asset'),
  });
}
