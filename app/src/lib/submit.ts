/**
 * Wallet-sign-and-submit path: SDK builds the unsigned Transaction, the
 * Casper Wallet extension signs it, `CascadeClient.submit` broadcasts it.
 * Verified against casper-js-sdk@5.0.12 d.ts: `Transaction.toJSON()`,
 * `Transaction.setSignature(Uint8Array, PublicKey)`, `PublicKey.fromHex`.
 */
import type { ApiResponse, CascadeClient } from '@cascade/sdk';
import { PublicKey, type Transaction } from 'casper-js-sdk';
import type { CasperWalletProviderApi } from '../hooks/useWallet';

function hexToBytes(hex: string): Uint8Array {
  const clean = hex.startsWith('0x') ? hex.slice(2) : hex;
  const bytes = new Uint8Array(clean.length / 2);
  for (let i = 0; i < bytes.length; i += 1) {
    bytes[i] = Number.parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return bytes;
}

/** Public-key hex → Odra account address (`account-hash-<64 hex>`). */
export function accountHashOf(publicKeyHex: string): string {
  return PublicKey.fromHex(publicKeyHex).accountHash().toPrefixedString();
}

/**
 * Signs `transaction` with the wallet's active key and broadcasts it.
 * All failure modes come back as `{ success: false, error }` — never throws.
 *
 * Note: exercising this end-to-end requires a live Casper node and the Casper
 * Wallet extension; it cannot be covered by the offline unit tests.
 */
export async function signAndSubmit(
  client: CascadeClient,
  provider: CasperWalletProviderApi,
  publicKeyHex: string,
  transaction: Transaction,
): Promise<ApiResponse<{ transactionHash: string }>> {
  try {
    const result = await provider.sign(JSON.stringify(transaction.toJSON()), publicKeyHex);
    if (result.cancelled) {
      return { success: false, error: 'Signature request cancelled in wallet' };
    }
    const signature =
      result.signature ??
      (result.signatureHex !== undefined ? hexToBytes(result.signatureHex) : null);
    if (signature === null) {
      return { success: false, error: 'Wallet returned no signature' };
    }
    transaction.setSignature(signature, PublicKey.fromHex(publicKeyHex));
    return await client.submit(transaction);
  } catch (cause) {
    return { success: false, error: cause instanceof Error ? cause.message : String(cause) };
  }
}
