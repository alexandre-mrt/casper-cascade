/**
 * Unit tests for named-arg / CLValue construction (no network).
 *
 * Asserts that each builder produces the exact named args and CLTypes the
 * Odra contracts declare (see `contracts/{amm,lending,mock_token}/src`).
 */
import { describe, expect, test } from 'bun:test';
import type { Args, CLValue } from 'casper-js-sdk';
import { type CLType, CLTypeKey, CLTypeUInt32, CLTypeUInt64, CLTypeUInt256 } from 'casper-js-sdk';
import {
  CascadeSdkError,
  liquidateArgs,
  marketAmountArgs,
  mintArgs,
  pairAddLiquidityArgs,
  pairAtArgs,
  routerAddLiquidityArgs,
  swapArgs,
  swapExactInArgs,
  u64,
  u256,
} from '../src';

const ACCOUNT = `account-hash-${'11'.repeat(32)}`;
const TOKEN_A = `hash-${'aa'.repeat(32)}`;
const TOKEN_B = `hash-${'bb'.repeat(32)}`;
const TOKEN_C = `hash-${'cc'.repeat(32)}`;

function get(args: Args, name: string): CLValue {
  const value = args.getByName(name);
  if (value === undefined) {
    throw new Error(`missing named arg "${name}"`);
  }
  return value;
}

function expectType(cl: CLValue, expected: CLType): void {
  expect(cl.getType().toString()).toBe(expected.toString());
}

function u256Value(cl: CLValue): bigint {
  const inner = cl.ui256;
  if (inner === undefined) throw new Error('not a U256');
  return BigInt(inner.getValue().toString());
}

describe('pair swap args', () => {
  test('builds amount_in/token_in/min_out/to with exact names and CLTypes', () => {
    const args = swapArgs({
      amountIn: 1_000n,
      tokenIn: TOKEN_A,
      minOut: '906',
      to: ACCOUNT,
    });

    expect([...args.args.keys()].sort()).toEqual(['amount_in', 'min_out', 'to', 'token_in']);
    expectType(get(args, 'amount_in'), CLTypeUInt256);
    expectType(get(args, 'token_in'), CLTypeKey);
    expectType(get(args, 'min_out'), CLTypeUInt256);
    expectType(get(args, 'to'), CLTypeKey);

    expect(u256Value(get(args, 'amount_in'))).toBe(1_000n);
    expect(u256Value(get(args, 'min_out'))).toBe(906n);
    // Odra Address round-trip: contract -> Key::Hash, account -> Key::Account.
    expect(get(args, 'token_in').key?.toPrefixedString()).toBe(TOKEN_A);
    expect(get(args, 'to').key?.toPrefixedString()).toBe(ACCOUNT);
  });

  test('rejects negative and non-numeric amounts', () => {
    expect(() => swapArgs({ amountIn: -1n, tokenIn: TOKEN_A, minOut: 0n, to: ACCOUNT })).toThrow(
      CascadeSdkError,
    );
    expect(() =>
      swapArgs({ amountIn: 'not-a-number', tokenIn: TOKEN_A, minOut: 0n, to: ACCOUNT }),
    ).toThrow(CascadeSdkError);
  });

  test('rejects malformed addresses', () => {
    expect(() =>
      swapArgs({ amountIn: 1n, tokenIn: 'hash-tooshort', minOut: 0n, to: ACCOUNT }),
    ).toThrow(CascadeSdkError);
  });
});

describe('pair add_liquidity args', () => {
  test('builds amount0/amount1/to', () => {
    const args = pairAddLiquidityArgs({ amount0: 10_000n, amount1: '40000', to: ACCOUNT });
    expect([...args.args.keys()].sort()).toEqual(['amount0', 'amount1', 'to']);
    expectType(get(args, 'amount0'), CLTypeUInt256);
    expectType(get(args, 'amount1'), CLTypeUInt256);
    expectType(get(args, 'to'), CLTypeKey);
    expect(u256Value(get(args, 'amount1'))).toBe(40_000n);
  });
});

describe('router args', () => {
  test('add_liquidity carries all eight args, deadline as u64', () => {
    const args = routerAddLiquidityArgs({
      tokenA: TOKEN_A,
      tokenB: TOKEN_B,
      amountADesired: 10_000n,
      amountBDesired: 40_000n,
      amountAMin: 9_900n,
      amountBMin: 39_600n,
      to: ACCOUNT,
      deadline: 1_753_000_000_000n,
    });
    expect([...args.args.keys()].sort()).toEqual([
      'amount_a_desired',
      'amount_a_min',
      'amount_b_desired',
      'amount_b_min',
      'deadline',
      'to',
      'token_a',
      'token_b',
    ]);
    expectType(get(args, 'deadline'), CLTypeUInt64);
    expect(get(args, 'deadline').ui64?.toString()).toBe('1753000000000');
    expectType(get(args, 'token_a'), CLTypeKey);
    expectType(get(args, 'amount_b_min'), CLTypeUInt256);
  });

  test('swap_exact_in builds path as List<Key> preserving order', () => {
    const args = swapExactInArgs({
      amountIn: 5_000n,
      amountOutMin: 4_900n,
      path: [TOKEN_A, TOKEN_B, TOKEN_C],
      to: ACCOUNT,
      deadline: 1_753_000_000_000n,
    });
    expect([...args.args.keys()].sort()).toEqual([
      'amount_in',
      'amount_out_min',
      'deadline',
      'path',
      'to',
    ]);
    const path = get(args, 'path');
    const elements = path.list?.elements ?? [];
    expect(elements).toHaveLength(3);
    expect(elements.map((cl) => cl.key?.toPrefixedString())).toEqual([TOKEN_A, TOKEN_B, TOKEN_C]);
    for (const element of elements) {
      expectType(element, CLTypeKey);
    }
  });
});

describe('lending args', () => {
  test('market supply args carry a single U256 amount', () => {
    const args = marketAmountArgs({ amount: 1_000_000_000n });
    expect([...args.args.keys()]).toEqual(['amount']);
    expectType(get(args, 'amount'), CLTypeUInt256);
    expect(u256Value(get(args, 'amount'))).toBe(1_000_000_000n);
  });

  test('liquidate args mirror pool.liquidate exactly', () => {
    const args = liquidateArgs({
      borrower: ACCOUNT,
      repayAsset: TOKEN_A,
      repayAmount: 5_000n,
      collateralAsset: TOKEN_B,
    });
    expect([...args.args.keys()].sort()).toEqual([
      'borrower',
      'collateral_asset',
      'repay_amount',
      'repay_asset',
    ]);
    expectType(get(args, 'borrower'), CLTypeKey);
    expectType(get(args, 'repay_asset'), CLTypeKey);
    expectType(get(args, 'repay_amount'), CLTypeUInt256);
    expectType(get(args, 'collateral_asset'), CLTypeKey);
    expect(get(args, 'repay_asset').key?.toPrefixedString()).toBe(TOKEN_A);
    expect(get(args, 'collateral_asset').key?.toPrefixedString()).toBe(TOKEN_B);
  });

  test('mint args (mock token) build to/amount', () => {
    const args = mintArgs({ to: ACCOUNT, amount: '123456789' });
    expectType(get(args, 'to'), CLTypeKey);
    expect(u256Value(get(args, 'amount'))).toBe(123_456_789n);
  });
});

describe('scalar CLValue helpers', () => {
  test('u256 accepts the full range and rejects overflow', () => {
    const max = (1n << 256n) - 1n;
    expect(u256(max).ui256?.getValue().toString()).toBe(max.toString());
    expect(() => u256(max + 1n)).toThrow(CascadeSdkError);
  });

  test('u64 rejects out-of-range and unsafe numbers', () => {
    expectType(u64(0), CLTypeUInt64);
    expect(() => u64(-1)).toThrow(CascadeSdkError);
    expect(() => u64((1n << 64n) + 1n)).toThrow(CascadeSdkError);
    expect(() => u64(Number.MAX_SAFE_INTEGER + 2)).toThrow(CascadeSdkError);
  });

  test('u32 type is used for factory pair_at index', () => {
    const args = pairAtArgs(7);
    expectType(get(args, 'index'), CLTypeUInt32);
    expect(get(args, 'index').ui32?.toNumber()).toBe(7);
  });
});
