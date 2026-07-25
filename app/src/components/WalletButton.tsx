/**
 * WalletButton — DESIGN.md: "top-right; shows truncated address + CSPR
 * balance when connected; 'Connect' otherwise". Without the extension it
 * links to the install page and the app stays usable read-only.
 */

import type { WalletState } from '../hooks/useWallet';
import { CSPR_DECIMALS, formatUnits, truncateKey } from '../lib/format';

const CASPER_WALLET_URL = 'https://www.casperwallet.io/';

export interface WalletButtonProps {
  readonly wallet: WalletState;
  /** CSPR balance in motes; null when unknown (no node). */
  readonly csprMotes: bigint | null;
}

export function WalletButton({ wallet, csprMotes }: WalletButtonProps): JSX.Element {
  if (!wallet.available) {
    return (
      <a className="btn" href={CASPER_WALLET_URL} target="_blank" rel="noreferrer">
        Install Casper Wallet
      </a>
    );
  }
  if (!wallet.connected || wallet.publicKey === null) {
    return (
      <span>
        <button type="button" className="btn" onClick={() => void wallet.connect()}>
          Connect
        </button>
        {wallet.error !== null && <span className="inline-note"> {wallet.error}</span>}
      </span>
    );
  }
  return (
    <button
      type="button"
      className="btn"
      title={`${wallet.publicKey} — click to disconnect`}
      onClick={() => void wallet.disconnect()}
    >
      <span className="wallet-address">{truncateKey(wallet.publicKey)}</span>
      {csprMotes !== null && (
        <span className="wallet-balance">{formatUnits(csprMotes, CSPR_DECIMALS, 2)} CSPR</span>
      )}
    </button>
  );
}
