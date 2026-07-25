/**
 * Frontend configuration, read from Vite env vars (`.env` / `.env.local`).
 *
 * Everything defaults to placeholders so the app always builds and renders in
 * read-only demo mode (DESIGN.md: "App must never white-screen"). Set the
 * `VITE_*` vars to a real deployment to go live.
 */
import type { AddressBook, CasperAddress } from '@cascade/sdk';

/** Matches an Odra contract package address: `hash-<64 hex>`. */
const CONTRACT_ADDRESS_RE = /^hash-[0-9a-fA-F]{64}$/;

/** Default local RPC endpoint (cctl / NCTL node 1). */
export const DEFAULT_NODE_URL = 'http://127.0.0.1:11101/rpc';
/** Default local chain name used by cctl networks. */
export const DEFAULT_CHAIN_NAME = 'casper-net-1';

export interface Config {
  /** JSON-RPC endpoint of the Casper node. */
  readonly nodeUrl: string;
  /** Chain name for transaction building. */
  readonly chainName: string;
  /** Cascade contract package addresses. */
  readonly addresses: AddressBook;
  /** True when every core contract address is a valid `hash-<64 hex>`. */
  readonly isConfigured: boolean;
}

function readString(value: string | undefined, fallback: string): string {
  const trimmed = value?.trim() ?? '';
  return trimmed === '' ? fallback : trimmed;
}

/** Parses a JSON env var of shape `{"SYMBOL": "hash-..."}`; invalid → {}. */
function readAddressRecord(
  value: string | undefined,
  label: string,
): Record<string, CasperAddress> {
  const raw = value?.trim() ?? '';
  if (raw === '') return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
      throw new Error('not an object');
    }
    const out: Record<string, CasperAddress> = {};
    for (const [key, address] of Object.entries(parsed)) {
      if (typeof address !== 'string' || !CONTRACT_ADDRESS_RE.test(address)) {
        throw new Error(`entry "${key}" is not a hash-<64 hex> address`);
      }
      out[key] = address;
    }
    return out;
  } catch (error) {
    // Fail loudly in the console but keep the app rendering (demo mode).
    console.error(`config: ignoring invalid ${label}: ${String(error)}`);
    return {};
  }
}

function buildConfig(): Config {
  const env = import.meta.env;
  const addresses: AddressBook = {
    factory: readString(env.VITE_CASCADE_FACTORY, ''),
    router: readString(env.VITE_CASCADE_ROUTER, ''),
    lendingPool: readString(env.VITE_CASCADE_LENDING_POOL, ''),
    priceOracle: readString(env.VITE_CASCADE_PRICE_ORACLE, ''),
    tokens: readAddressRecord(env.VITE_CASCADE_TOKENS, 'VITE_CASCADE_TOKENS'),
    pairs: readAddressRecord(env.VITE_CASCADE_PAIRS, 'VITE_CASCADE_PAIRS'),
    markets: readAddressRecord(env.VITE_CASCADE_MARKETS, 'VITE_CASCADE_MARKETS'),
  };
  const core = [addresses.factory, addresses.router, addresses.lendingPool, addresses.priceOracle];
  return {
    nodeUrl: readString(env.VITE_CASPER_NODE_URL, DEFAULT_NODE_URL),
    chainName: readString(env.VITE_CASPER_CHAIN_NAME, DEFAULT_CHAIN_NAME),
    addresses,
    isConfigured: core.every((address) => CONTRACT_ADDRESS_RE.test(address)),
  };
}

/** Singleton app config (env vars are static at build time). */
export const config: Config = buildConfig();
