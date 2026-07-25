/**
 * Unit tests for the query helpers with a mocked view caller (no network).
 *
 * The mock returns canned CLValues shaped exactly like the Odra return types
 * (`(U256, U256)` tuples, `Option<Key>`, scalar `U256`/`u32`) and records the
 * contract / entry point / args of every call for assertion.
 */
import { describe, expect, test } from 'bun:test';
import { type Args, CLTypeKey, CLValue, Key } from 'casper-js-sdk';
import {
  type AddressBook,
  CascadeClient,
  type CasperAddress,
  type ContractViewCaller,
} from '../src';

const ACCOUNT = `account-hash-${'11'.repeat(32)}`;
const TOKEN_A = `hash-${'aa'.repeat(32)}`;
const TOKEN_B = `hash-${'bb'.repeat(32)}`;
const PAIR_AB = `hash-${'dd'.repeat(32)}`;
const MARKET_A = `hash-${'ee'.repeat(32)}`;

const ADDRESSES: AddressBook = {
  factory: `hash-${'f0'.repeat(32)}`,
  router: `hash-${'f1'.repeat(32)}`,
  lendingPool: `hash-${'f2'.repeat(32)}`,
  priceOracle: `hash-${'f3'.repeat(32)}`,
  tokens: { TKA: TOKEN_A, TKB: TOKEN_B },
  pairs: { 'TKA/TKB': PAIR_AB },
  markets: { TKA: MARKET_A },
};

const NODE_URL = 'http://localhost:7777/rpc';
const CHAIN = 'casper-net-1';

interface RecordedCall {
  readonly contract: CasperAddress;
  readonly entryPoint: string;
  readonly args: Args;
}

/** Mock view caller: routes by entry point name, records every call. */
class MockViewCaller implements ContractViewCaller {
  readonly calls: RecordedCall[] = [];
  constructor(private readonly responses: Record<string, () => CLValue>) {}

  call(contract: CasperAddress, entryPoint: string, args: Args): Promise<CLValue> {
    this.calls.push({ contract, entryPoint, args });
    const respond = this.responses[entryPoint];
    if (respond === undefined) {
      return Promise.reject(new Error(`unexpected entry point: ${entryPoint}`));
    }
    return Promise.resolve(respond());
  }
}

function client(mock: ContractViewCaller): CascadeClient {
  return new CascadeClient(NODE_URL, CHAIN, ADDRESSES, { viewCaller: mock });
}

describe('CascadeClient construction', () => {
  test('instantiates without dialing a node', () => {
    const c = new CascadeClient(NODE_URL, CHAIN, ADDRESSES);
    expect(c.chainName).toBe(CHAIN);
    expect(c.addresses.tokens.TKA).toBe(TOKEN_A);
  });

  test('queries without a view caller return a typed error, not a throw', async () => {
    const c = new CascadeClient(NODE_URL, CHAIN, ADDRESSES);
    const res = await c.getReserves(PAIR_AB);
    expect(res.success).toBe(false);
    if (!res.success) {
      expect(res.error).toContain('viewCaller');
    }
  });
});

describe('getReserves', () => {
  test('decodes a (U256, U256) tuple and targets the pair get_reserves', async () => {
    const mock = new MockViewCaller({
      get_reserves: () =>
        CLValue.newCLTuple2(CLValue.newCLUInt256('5000000'), CLValue.newCLUInt256('1250000')),
    });
    const res = await client(mock).getReserves(PAIR_AB);

    expect(res).toEqual({ success: true, data: { reserve0: 5_000_000n, reserve1: 1_250_000n } });
    expect(mock.calls).toHaveLength(1);
    expect(mock.calls[0]?.contract).toBe(PAIR_AB);
    expect(mock.calls[0]?.entryPoint).toBe('get_reserves');
    expect(mock.calls[0]?.args.args.size).toBe(0);
  });

  test('surfaces a decode error on a wrong-typed response', async () => {
    const mock = new MockViewCaller({ get_reserves: () => CLValue.newCLUInt256('1') });
    const res = await client(mock).getReserves(PAIR_AB);
    expect(res.success).toBe(false);
    if (!res.success) {
      expect(res.error).toContain('expected Tuple2');
    }
  });
});

describe('balanceOf', () => {
  test('decodes U256 and passes the owner as a Key named "address"', async () => {
    const mock = new MockViewCaller({
      balance_of: () => CLValue.newCLUInt256('123456789000000000'),
    });
    const res = await client(mock).balanceOf(TOKEN_A, ACCOUNT);

    expect(res).toEqual({ success: true, data: 123_456_789_000_000_000n });
    const call = mock.calls[0];
    expect(call?.contract).toBe(TOKEN_A);
    expect(call?.entryPoint).toBe('balance_of');
    expect(call?.args.getByName('address')?.key?.toPrefixedString()).toBe(ACCOUNT);
  });
});

describe('getPair (Option<Key>)', () => {
  test('decodes Some(pair address)', async () => {
    const mock = new MockViewCaller({
      get_pair: () => CLValue.newCLOption(CLValue.newCLKey(Key.newKey(PAIR_AB))),
    });
    const res = await client(mock).getPair(TOKEN_A, TOKEN_B);
    expect(res).toEqual({ success: true, data: PAIR_AB });
    expect(mock.calls[0]?.contract).toBe(ADDRESSES.factory);
    expect(mock.calls[0]?.args.getByName('token_a')?.key?.toPrefixedString()).toBe(TOKEN_A);
    expect(mock.calls[0]?.args.getByName('token_b')?.key?.toPrefixedString()).toBe(TOKEN_B);
  });

  test('decodes None as null', async () => {
    const mock = new MockViewCaller({
      get_pair: () => CLValue.newCLOption(null, CLTypeKey),
    });
    const res = await client(mock).getPair(TOKEN_A, TOKEN_B);
    expect(res).toEqual({ success: true, data: null });
  });
});

describe('lending queries', () => {
  test('healthFactor decodes a WAD U256 against the pool', async () => {
    const wad = 10n ** 18n;
    const mock = new MockViewCaller({
      health_factor: () => CLValue.newCLUInt256((wad / 2n).toString()),
    });
    const res = await client(mock).healthFactor(ACCOUNT);
    expect(res).toEqual({ success: true, data: wad / 2n });
    expect(mock.calls[0]?.contract).toBe(ADDRESSES.lendingPool);
    expect(mock.calls[0]?.entryPoint).toBe('health_factor');
    expect(mock.calls[0]?.args.getByName('user')?.key?.toPrefixedString()).toBe(ACCOUNT);
  });

  test('accountLiquidity decodes the (collateral, borrow) tuple', async () => {
    const mock = new MockViewCaller({
      account_liquidity: () =>
        CLValue.newCLTuple2(CLValue.newCLUInt256('900'), CLValue.newCLUInt256('300')),
    });
    const res = await client(mock).accountLiquidity(ACCOUNT);
    expect(res).toEqual({
      success: true,
      data: { collateralValue: 900n, borrowValue: 300n },
    });
  });

  test('marketState aggregates the four scalar views of one market', async () => {
    const mock = new MockViewCaller({
      total_supply: () => CLValue.newCLUInt256('1000000'),
      total_borrows: () => CLValue.newCLUInt256('400000'),
      exchange_rate: () => CLValue.newCLUInt256((10n ** 27n).toString()),
      utilization: () => CLValue.newCLUInt256((4n * 10n ** 26n).toString()),
    });
    const res = await client(mock).marketState(MARKET_A);
    expect(res).toEqual({
      success: true,
      data: {
        totalSupply: 1_000_000n,
        totalBorrows: 400_000n,
        exchangeRate: 10n ** 27n,
        utilization: 4n * 10n ** 26n,
      },
    });
    expect(mock.calls.map((c) => c.entryPoint)).toEqual([
      'total_supply',
      'total_borrows',
      'exchange_rate',
      'utilization',
    ]);
    expect(new Set(mock.calls.map((c) => c.contract))).toEqual(new Set([MARKET_A]));
  });

  test('a failing view surfaces as ApiResponse error', async () => {
    const mock = new MockViewCaller({});
    const res = await client(mock).borrowBalanceOf(MARKET_A, ACCOUNT);
    expect(res.success).toBe(false);
    if (!res.success) {
      expect(res.error).toContain('unexpected entry point');
    }
  });
});
