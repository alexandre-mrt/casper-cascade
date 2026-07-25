/**
 * `CascadeClient` — typed client for the Cascade protocol over casper-js-sdk v5.
 *
 * - Transaction builders return an **unsigned** `Transaction` (Casper 2.0
 *   TransactionV1 via `ContractCallBuilder`); sign with a `PrivateKey` or a
 *   wallet provider, then broadcast with {@link CascadeClient.submit}.
 * - Contract addresses are Odra addresses: `hash-<64 hex>` contract *package*
 *   hashes, so calls target the package (`byPackageHash`) and survive upgrades.
 * - Query helpers go through an injectable {@link ContractViewCaller}, so unit
 *   tests never touch the network. Production callers can implement it over
 *   speculative execution or an off-chain indexer.
 */
import {
  type Args,
  type CLValue,
  ContractCallBuilder,
  HttpHandler,
  type PublicKey,
  RpcClient,
  type Transaction,
} from 'casper-js-sdk';
import {
  allowanceArgs,
  approveArgs,
  assetArgs,
  balanceOfArgs,
  createPairArgs,
  emptyArgs,
  getAmountOutViewArgs,
  getPairArgs,
  liquidateArgs,
  marketAmountArgs,
  marketSupplyArgs,
  mintArgs,
  pairAddLiquidityArgs,
  pairRemoveLiquidityArgs,
  poolAssetAmountArgs,
  registerMarketArgs,
  routerAddLiquidityArgs,
  routerRemoveLiquidityArgs,
  setPriceArgs,
  setTwapSourceArgs,
  swapArgs,
  swapExactInArgs,
  swapExactOutArgs,
  transferArgs,
  transferFromArgs,
  userArgs,
} from './args';
import type {
  AccountLiquidity,
  AddressBook,
  ApiResponse,
  ApproveArgs,
  CasperAddress,
  CreatePairArgs,
  LiquidateArgs,
  MarketAmountArgs,
  MarketState,
  MarketSupplyArgs,
  MintArgs,
  PairAddLiquidityArgs,
  PairRemoveLiquidityArgs,
  PoolAssetAmountArgs,
  Reserves,
  RouterAddLiquidityArgs,
  RouterRemoveLiquidityArgs,
  SetPriceArgs,
  SetTwapSourceArgs,
  SwapArgs,
  SwapExactInArgs,
  SwapExactOutArgs,
  TransferArgs,
  TransferFromArgs,
  U256Like,
} from './types';
import {
  contractHashHex,
  decodeOptionAddress,
  decodeU32,
  decodeU256,
  decodeU256Pair,
} from './values';

/** Default transaction TTL: 30 minutes (node maximum for most chainspecs). */
export const DEFAULT_TTL_MS = 1_800_000;
/** Default gas payment for a contract call: 5 CSPR in motes. */
export const DEFAULT_PAYMENT_MOTES = 5_000_000_000;

/** Executes a read-only entry point and returns its CLValue result. */
export interface ContractViewCaller {
  call(contract: CasperAddress, entryPoint: string, args: Args): Promise<CLValue>;
}

/** Per-call overrides for transaction building. */
export interface CallOptions {
  /** Gas payment in motes (default {@link DEFAULT_PAYMENT_MOTES}). */
  readonly paymentMotes?: number;
  /** Time-to-live in ms (default {@link DEFAULT_TTL_MS}). */
  readonly ttlMs?: number;
}

/** Constructor options for {@link CascadeClient}. */
export interface CascadeClientOptions {
  /** Read-path implementation; without it query helpers return an error. */
  readonly viewCaller?: ContractViewCaller;
  /** Injectable RPC client (tests); defaults to a lazy `RpcClient(nodeUrl)`. */
  readonly rpcClient?: RpcClient;
}

/** Typed client over a Cascade deployment. Instantiation never dials the node. */
export class CascadeClient {
  readonly nodeUrl: string;
  readonly chainName: string;
  readonly addresses: AddressBook;
  private rpcClient: RpcClient | undefined;
  private readonly viewCaller: ContractViewCaller | undefined;

  constructor(
    nodeUrl: string,
    chainName: string,
    addresses: AddressBook,
    options: CascadeClientOptions = {},
  ) {
    this.nodeUrl = nodeUrl;
    this.chainName = chainName;
    this.addresses = addresses;
    this.rpcClient = options.rpcClient;
    this.viewCaller = options.viewCaller;
  }

  /** Lazily constructed RPC client (no connection is opened until first use). */
  get rpc(): RpcClient {
    if (this.rpcClient === undefined) {
      this.rpcClient = new RpcClient(new HttpHandler(this.nodeUrl));
    }
    return this.rpcClient;
  }

  /** Builds an unsigned contract-call `Transaction` against a package hash. */
  buildContractCall(
    contract: CasperAddress,
    entryPoint: string,
    args: Args,
    sender: PublicKey,
    opts: CallOptions = {},
  ): Transaction {
    return new ContractCallBuilder()
      .from(sender)
      .byPackageHash(contractHashHex(contract, entryPoint))
      .entryPoint(entryPoint)
      .runtimeArgs(args)
      .chainName(this.chainName)
      .ttl(opts.ttlMs ?? DEFAULT_TTL_MS)
      .payment(opts.paymentMotes ?? DEFAULT_PAYMENT_MOTES)
      .build();
  }

  /** Broadcasts a signed transaction. */
  async submit(signed: Transaction): Promise<ApiResponse<{ transactionHash: string }>> {
    try {
      const result = await this.rpc.putTransaction(signed);
      return { success: true, data: { transactionHash: result.transactionHash.toHex() } };
    } catch (error) {
      return { success: false, error: describe(error) };
    }
  }

  // --- CEP-18 tokens (MockToken; the Pair exposes the same LP entry points) ---

  /** `transfer(recipient, amount)` on `token`. */
  buildTokenTransfer(
    token: CasperAddress,
    a: TransferArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(token, 'transfer', transferArgs(a), sender, opts);
  }

  /** `approve(spender, amount)` on `token`. */
  buildTokenApprove(
    token: CasperAddress,
    a: ApproveArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(token, 'approve', approveArgs(a), sender, opts);
  }

  /** `transfer_from(owner, recipient, amount)` on `token`. */
  buildTokenTransferFrom(
    token: CasperAddress,
    a: TransferFromArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(token, 'transfer_from', transferFromArgs(a), sender, opts);
  }

  /** `mint(to, amount)` on the MockToken (test/local only). */
  buildTokenMint(
    token: CasperAddress,
    a: MintArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(token, 'mint', mintArgs(a), sender, opts);
  }

  // --- amm::Pair ---

  /** `add_liquidity(amount0, amount1, to)` on `pair` (approve the pair first). */
  buildPairAddLiquidity(
    pair: CasperAddress,
    a: PairAddLiquidityArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(pair, 'add_liquidity', pairAddLiquidityArgs(a), sender, opts);
  }

  /** `remove_liquidity(lp, to)` on `pair`. */
  buildPairRemoveLiquidity(
    pair: CasperAddress,
    a: PairRemoveLiquidityArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(
      pair,
      'remove_liquidity',
      pairRemoveLiquidityArgs(a),
      sender,
      opts,
    );
  }

  /** `swap(amount_in, token_in, min_out, to)` on `pair`. */
  buildPairSwap(
    pair: CasperAddress,
    a: SwapArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(pair, 'swap', swapArgs(a), sender, opts);
  }

  // --- amm::Factory / amm::Router ---

  /** `create_pair(token_a, token_b, pair)` on the factory (admin). */
  buildCreatePair(a: CreatePairArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.factory,
      'create_pair',
      createPairArgs(a),
      sender,
      opts,
    );
  }

  /** Router `add_liquidity(...deadline)` (approve the router on both tokens). */
  buildRouterAddLiquidity(
    a: RouterAddLiquidityArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(
      this.addresses.router,
      'add_liquidity',
      routerAddLiquidityArgs(a),
      sender,
      opts,
    );
  }

  /** Router `remove_liquidity(...)` (approve the router on the pair LP token). */
  buildRouterRemoveLiquidity(
    a: RouterRemoveLiquidityArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(
      this.addresses.router,
      'remove_liquidity',
      routerRemoveLiquidityArgs(a),
      sender,
      opts,
    );
  }

  /** Router `swap_exact_in(amount_in, amount_out_min, path, to, deadline)`. */
  buildSwapExactIn(a: SwapExactInArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.router,
      'swap_exact_in',
      swapExactInArgs(a),
      sender,
      opts,
    );
  }

  /** Router `swap_exact_out(amount_out, amount_in_max, path, to, deadline)`. */
  buildSwapExactOut(a: SwapExactOutArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.router,
      'swap_exact_out',
      swapExactOutArgs(a),
      sender,
      opts,
    );
  }

  // --- lending ---

  /** Oracle `set_price(asset, price)` (admin, WAD price). */
  buildSetPrice(a: SetPriceArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.priceOracle,
      'set_price',
      setPriceArgs(a),
      sender,
      opts,
    );
  }

  /** Oracle `set_twap_source(asset, pair)` (admin). */
  buildSetTwapSource(a: SetTwapSourceArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.priceOracle,
      'set_twap_source',
      setTwapSourceArgs(a),
      sender,
      opts,
    );
  }

  /** Market `supply(amount, min_shares_out)` (approve the market on the underlying first). */
  buildMarketSupply(
    market: CasperAddress,
    a: MarketSupplyArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(market, 'supply', marketSupplyArgs(a), sender, opts);
  }

  /** Market `withdraw(amount)` (direct path; HF-gated via the pool if set). */
  buildMarketWithdraw(
    market: CasperAddress,
    a: MarketAmountArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(market, 'withdraw', marketAmountArgs(a), sender, opts);
  }

  /** Market `repay(amount)` (approve the market on the underlying first). */
  buildMarketRepay(
    market: CasperAddress,
    a: MarketAmountArgs,
    sender: PublicKey,
    opts?: CallOptions,
  ): Transaction {
    return this.buildContractCall(market, 'repay', marketAmountArgs(a), sender, opts);
  }

  /** Pool `register_market(market)` (admin). */
  buildRegisterMarket(market: CasperAddress, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.lendingPool,
      'register_market',
      registerMarketArgs(market),
      sender,
      opts,
    );
  }

  /** Pool `borrow(asset, amount)` — the HF-gated borrow entry point. */
  buildPoolBorrow(a: PoolAssetAmountArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.lendingPool,
      'borrow',
      poolAssetAmountArgs(a),
      sender,
      opts,
    );
  }

  /** Pool `withdraw(asset, amount)` — the HF-gated withdraw entry point. */
  buildPoolWithdraw(a: PoolAssetAmountArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.lendingPool,
      'withdraw',
      poolAssetAmountArgs(a),
      sender,
      opts,
    );
  }

  /** Pool `liquidate(borrower, repay_asset, repay_amount, collateral_asset)`. */
  buildLiquidate(a: LiquidateArgs, sender: PublicKey, opts?: CallOptions): Transaction {
    return this.buildContractCall(
      this.addresses.lendingPool,
      'liquidate',
      liquidateArgs(a),
      sender,
      opts,
    );
  }

  // --- queries (via the injected ContractViewCaller) ---

  /** Pair `get_reserves() -> (U256, U256)`. */
  getReserves(pair: CasperAddress): Promise<ApiResponse<Reserves>> {
    return this.view(pair, 'get_reserves', emptyArgs(), (cl) => {
      const [reserve0, reserve1] = decodeU256Pair(cl, 'get_reserves');
      return { reserve0, reserve1 };
    });
  }

  /** CEP-18 `balance_of(address) -> U256` (works for tokens and pair LP). */
  balanceOf(token: CasperAddress, owner: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(token, 'balance_of', balanceOfArgs(owner), (cl) =>
      decodeU256(cl, 'balance_of'),
    );
  }

  /** CEP-18 `total_supply() -> U256`. */
  totalSupply(token: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(token, 'total_supply', emptyArgs(), (cl) => decodeU256(cl, 'total_supply'));
  }

  /** CEP-18 `allowance(owner, spender) -> U256`. */
  allowance(
    token: CasperAddress,
    owner: CasperAddress,
    spender: CasperAddress,
  ): Promise<ApiResponse<bigint>> {
    return this.view(token, 'allowance', allowanceArgs(owner, spender), (cl) =>
      decodeU256(cl, 'allowance'),
    );
  }

  /** Pair `get_amount_out_view(amount_in, token_in) -> U256` (0.3% fee quote). */
  getAmountOut(
    pair: CasperAddress,
    amountIn: U256Like,
    tokenIn: CasperAddress,
  ): Promise<ApiResponse<bigint>> {
    return this.view(pair, 'get_amount_out_view', getAmountOutViewArgs(amountIn, tokenIn), (cl) =>
      decodeU256(cl, 'get_amount_out_view'),
    );
  }

  /** Factory `get_pair(token_a, token_b) -> Option<Address>`. */
  getPair(
    tokenA: CasperAddress,
    tokenB: CasperAddress,
  ): Promise<ApiResponse<CasperAddress | null>> {
    return this.view(this.addresses.factory, 'get_pair', getPairArgs(tokenA, tokenB), (cl) =>
      decodeOptionAddress(cl, 'get_pair'),
    );
  }

  /** Factory `all_pairs_length() -> u32`. */
  allPairsLength(): Promise<ApiResponse<number>> {
    return this.view(this.addresses.factory, 'all_pairs_length', emptyArgs(), (cl) =>
      decodeU32(cl, 'all_pairs_length'),
    );
  }

  /** Oracle `get_price(asset) -> U256` (WAD). */
  getPrice(asset: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(this.addresses.priceOracle, 'get_price', assetArgs(asset), (cl) =>
      decodeU256(cl, 'get_price'),
    );
  }

  /** Market `supply_balance_of(user) -> U256` (underlying units). */
  supplyBalanceOf(market: CasperAddress, user: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(market, 'supply_balance_of', userArgs(user), (cl) =>
      decodeU256(cl, 'supply_balance_of'),
    );
  }

  /** Market `borrow_balance_of(user) -> U256` (underlying units). */
  borrowBalanceOf(market: CasperAddress, user: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(market, 'borrow_balance_of', userArgs(user), (cl) =>
      decodeU256(cl, 'borrow_balance_of'),
    );
  }

  /** Pool `health_factor(user) -> U256` (WAD; < 1e18 means liquidatable). */
  healthFactor(user: CasperAddress): Promise<ApiResponse<bigint>> {
    return this.view(this.addresses.lendingPool, 'health_factor', userArgs(user), (cl) =>
      decodeU256(cl, 'health_factor'),
    );
  }

  /** Pool `account_liquidity(user) -> (collateral_value, borrow_value)` (WAD). */
  accountLiquidity(user: CasperAddress): Promise<ApiResponse<AccountLiquidity>> {
    return this.view(this.addresses.lendingPool, 'account_liquidity', userArgs(user), (cl) => {
      const [collateralValue, borrowValue] = decodeU256Pair(cl, 'account_liquidity');
      return { collateralValue, borrowValue };
    });
  }

  /** Aggregates a market's global state from its four scalar views. */
  async marketState(market: CasperAddress): Promise<ApiResponse<MarketState>> {
    const caller = this.viewCaller;
    if (caller === undefined) {
      return { success: false, error: NO_VIEW_CALLER };
    }
    try {
      const read = async (entryPoint: string): Promise<bigint> =>
        decodeU256(await caller.call(market, entryPoint, emptyArgs()), entryPoint);
      return {
        success: true,
        data: {
          totalSupply: await read('total_supply'),
          totalBorrows: await read('total_borrows'),
          exchangeRate: await read('exchange_rate'),
          utilization: await read('utilization'),
        },
      };
    } catch (error) {
      return { success: false, error: describe(error) };
    }
  }

  /** Runs one view call and decodes it into an `ApiResponse`. */
  private async view<T>(
    contract: CasperAddress,
    entryPoint: string,
    args: Args,
    decode: (cl: CLValue) => T,
  ): Promise<ApiResponse<T>> {
    if (this.viewCaller === undefined) {
      return { success: false, error: NO_VIEW_CALLER };
    }
    try {
      const cl = await this.viewCaller.call(contract, entryPoint, args);
      return { success: true, data: decode(cl) };
    } catch (error) {
      return { success: false, error: describe(error) };
    }
  }
}

const NO_VIEW_CALLER =
  'no ContractViewCaller configured: pass options.viewCaller (e.g. a speculative-execution ' +
  'or indexer-backed implementation) to enable state queries';

/** Normalizes unknown throwables into an error message. */
function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
