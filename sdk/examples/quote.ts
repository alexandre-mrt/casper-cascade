/**
 * Example: build (and optionally sign) a router `swap_exact_in` transaction.
 *
 * Runs fully offline — nothing here dials a node until `client.submit`.
 * Run with: `bun run examples/quote.ts`
 */
import { KeyAlgorithm, PrivateKey } from 'casper-js-sdk';
import { type AddressBook, CascadeClient, DEFAULT_TTL_MS } from '../src';

// Addresses come from your deployment artifacts (contract *package* hashes).
const addresses: AddressBook = {
  factory: `hash-${'f0'.repeat(32)}`,
  router: `hash-${'f1'.repeat(32)}`,
  lendingPool: `hash-${'f2'.repeat(32)}`,
  priceOracle: `hash-${'f3'.repeat(32)}`,
  tokens: {
    TKA: `hash-${'aa'.repeat(32)}`,
    TKB: `hash-${'bb'.repeat(32)}`,
  },
  pairs: { 'TKA/TKB': `hash-${'dd'.repeat(32)}` },
  markets: {},
};

const client = new CascadeClient('http://localhost:7777/rpc', 'casper-net-1', addresses);

// Ephemeral key for the example; a real dApp signs via the Casper Wallet.
const signer = await PrivateKey.generate(KeyAlgorithm.ED25519);

// Swap 1_000 TKA for at least 906 TKB (0.3% fee quote), 30-minute deadline.
const swap = client.buildSwapExactIn(
  {
    amountIn: 1_000n,
    amountOutMin: 906n,
    path: [addresses.tokens.TKA ?? '', addresses.tokens.TKB ?? ''],
    to: `account-hash-${signer.publicKey.accountHash().toHex()}`,
    deadline: BigInt(Date.now() + DEFAULT_TTL_MS),
  },
  signer.publicKey,
);

swap.sign(signer);

console.log('entry point:', 'swap_exact_in');
console.log('transaction hash:', swap.hash.toHex());
console.log('signed transaction:', JSON.stringify(swap.toJSON(), null, 2).slice(0, 600), '...');

// To broadcast against a live node:
//   const res = await client.submit(swap);
//   if (res.success) console.log('submitted:', res.data.transactionHash);
