/**
 * CLValue construction and decoding helpers.
 *
 * Verified against the installed `casper-js-sdk@5.0.12` type declarations:
 * - `CLValue.newCLUInt256 / newCLUint64 / newCLUInt32 / newCLString`
 * - `CLValue.newCLKey(Key)` with `Key.newKey('<prefixed string>')`
 * - `CLValue.newCLList(CLTypeKey, CLValue[])`
 *
 * Odra `Address` maps to CLType `Key`: `Key::Account(account-hash-...)` for
 * accounts and `Key::Hash(<contract package hash>)` (`hash-...`) for contracts.
 */
import { CLTypeKey, CLValue, Key } from 'casper-js-sdk';
import type { CasperAddress, U64Like, U256Like } from './types';

/** Largest representable U256. */
export const U256_MAX = (1n << 256n) - 1n;
/** Largest representable u64. */
export const U64_MAX = (1n << 64n) - 1n;
/** Largest representable u32. */
export const U32_MAX = 0xffff_ffff;

const ACCOUNT_HASH_PREFIX = 'account-hash-';
const CONTRACT_HASH_PREFIX = 'hash-';
const ADDRESS_RE = /^(account-hash-|hash-)[0-9a-fA-F]{64}$/;

/** Error thrown when SDK inputs cannot be encoded / decoded. */
export class CascadeSdkError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'CascadeSdkError';
  }
}

/** Parses a U256-like value, failing fast on negatives, overflow, or garbage. */
export function toU256BigInt(value: U256Like, label: string): bigint {
  let parsed: bigint;
  try {
    parsed = typeof value === 'bigint' ? value : BigInt(value);
  } catch {
    throw new CascadeSdkError(`${label}: not a base-10 integer string: "${value}"`);
  }
  if (parsed < 0n) {
    throw new CascadeSdkError(`${label}: U256 cannot be negative (got ${parsed})`);
  }
  if (parsed > U256_MAX) {
    throw new CascadeSdkError(`${label}: exceeds U256::MAX`);
  }
  return parsed;
}

/** Builds a `U256` CLValue from a bigint or base-10 string. */
export function u256(value: U256Like, label = 'amount'): CLValue {
  return CLValue.newCLUInt256(toU256BigInt(value, label).toString());
}

/** Builds a `u64` CLValue (deadlines, timestamps in ms). */
export function u64(value: U64Like, label = 'value'): CLValue {
  const parsed = typeof value === 'bigint' ? value : BigInt(Math.trunc(value));
  if (typeof value === 'number' && !Number.isSafeInteger(value)) {
    throw new CascadeSdkError(`${label}: not a safe integer number; pass a bigint`);
  }
  if (parsed < 0n || parsed > U64_MAX) {
    throw new CascadeSdkError(`${label}: out of u64 range (got ${parsed})`);
  }
  return CLValue.newCLUint64(parsed.toString());
}

/** Builds a `u32` CLValue (indices, counters). */
export function u32(value: number, label = 'index'): CLValue {
  if (!Number.isInteger(value) || value < 0 || value > U32_MAX) {
    throw new CascadeSdkError(`${label}: out of u32 range (got ${value})`);
  }
  return CLValue.newCLUInt32(value);
}

/** Validates a prefixed Odra address string (`account-hash-...` or `hash-...`). */
export function assertAddress(address: CasperAddress, label = 'address'): CasperAddress {
  if (!ADDRESS_RE.test(address)) {
    throw new CascadeSdkError(
      `${label}: expected "account-hash-<64 hex>" (account) or "hash-<64 hex>" ` +
        `(contract package hash), got "${address}"`,
    );
  }
  return address;
}

/** Builds a `Key` CLValue from a prefixed Odra address string. */
export function addressKey(address: CasperAddress, label = 'address'): CLValue {
  return CLValue.newCLKey(Key.newKey(assertAddress(address, label)));
}

/** Builds a `List<Key>` CLValue from a swap path of addresses. */
export function addressList(addresses: readonly CasperAddress[], label = 'path'): CLValue {
  const elements = addresses.map((address, i) => addressKey(address, `${label}[${i}]`));
  return CLValue.newCLList(CLTypeKey, elements);
}

/** The bare 64-hex contract package hash of a contract address (`hash-...`). */
export function contractHashHex(address: CasperAddress, label = 'contract'): string {
  assertAddress(address, label);
  if (!address.startsWith(CONTRACT_HASH_PREFIX) || address.startsWith(ACCOUNT_HASH_PREFIX)) {
    throw new CascadeSdkError(
      `${label}: expected a contract address ("hash-<64 hex>"), got "${address}"`,
    );
  }
  return address.slice(CONTRACT_HASH_PREFIX.length);
}

// ---------------------------------------------------------------------------
// Decoding (query results)
// ---------------------------------------------------------------------------

/** Decodes a `U256` CLValue to a bigint. */
export function decodeU256(cl: CLValue, label = 'result'): bigint {
  if (cl.ui256 === undefined) {
    throw new CascadeSdkError(`${label}: expected U256, got ${cl.getType().toString()}`);
  }
  return BigInt(cl.ui256.getValue().toString());
}

/** Decodes a `u32` CLValue to a number. */
export function decodeU32(cl: CLValue, label = 'result'): number {
  if (cl.ui32 === undefined) {
    throw new CascadeSdkError(`${label}: expected u32, got ${cl.getType().toString()}`);
  }
  return cl.ui32.toNumber();
}

/** Decodes a `(U256, U256)` tuple CLValue. */
export function decodeU256Pair(cl: CLValue, label = 'result'): [bigint, bigint] {
  if (cl.tuple2 === undefined) {
    throw new CascadeSdkError(`${label}: expected Tuple2, got ${cl.getType().toString()}`);
  }
  const [first, second] = cl.tuple2.value();
  return [decodeU256(first, `${label}.0`), decodeU256(second, `${label}.1`)];
}

/** Decodes a `Key` CLValue back to a prefixed Odra address string. */
export function decodeAddress(cl: CLValue, label = 'result'): CasperAddress {
  if (cl.key === undefined) {
    throw new CascadeSdkError(`${label}: expected Key, got ${cl.getType().toString()}`);
  }
  return cl.key.toPrefixedString();
}

/** Decodes an `Option<Key>` CLValue to an address string or null. */
export function decodeOptionAddress(cl: CLValue, label = 'result'): CasperAddress | null {
  if (cl.option === undefined) {
    throw new CascadeSdkError(`${label}: expected Option, got ${cl.getType().toString()}`);
  }
  const inner = cl.option.value();
  return inner === null ? null : decodeAddress(inner, label);
}
