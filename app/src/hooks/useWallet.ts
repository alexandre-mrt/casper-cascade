/**
 * useWallet — detects the injected Casper Wallet extension
 * (`window.CasperWalletProvider`) and manages the connect flow.
 *
 * Never throws: without the extension, `available` is false and the app
 * stays fully usable read-only (DESIGN.md wallet button spec).
 */
import { useCallback, useEffect, useMemo, useState } from 'react';

/** Result of `provider.sign` per the Casper Wallet provider API. */
export interface WalletSignResult {
  readonly cancelled: boolean;
  readonly signatureHex?: string;
  readonly signature?: Uint8Array;
}

/** Injected provider surface we rely on (Casper Wallet extension API). */
export interface CasperWalletProviderApi {
  requestConnection(): Promise<boolean>;
  disconnectFromSite(): Promise<boolean>;
  isConnected(): Promise<boolean>;
  getActivePublicKey(): Promise<string>;
  sign(deployJson: string, signingPublicKeyHex: string): Promise<WalletSignResult>;
}

declare global {
  interface Window {
    /** Factory injected by the Casper Wallet browser extension. */
    CasperWalletProvider?: (options?: { timeout?: number }) => CasperWalletProviderApi;
  }
}

export interface WalletState {
  /** True when the Casper Wallet extension is installed. */
  readonly available: boolean;
  readonly connected: boolean;
  /** Active account public key hex, when connected. */
  readonly publicKey: string | null;
  /** Last connect error, for inline display (never thrown). */
  readonly error: string | null;
  readonly connect: () => Promise<void>;
  readonly disconnect: () => Promise<void>;
  /** Raw provider for transaction signing (null when unavailable). */
  readonly provider: CasperWalletProviderApi | null;
}

export function useWallet(): WalletState {
  const provider = useMemo<CasperWalletProviderApi | null>(() => {
    if (typeof window === 'undefined' || typeof window.CasperWalletProvider !== 'function') {
      return null;
    }
    try {
      return window.CasperWalletProvider();
    } catch {
      return null;
    }
  }, []);

  const [publicKey, setPublicKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Restore an existing site connection on mount (no prompt, best-effort).
  useEffect(() => {
    if (provider === null) return;
    let cancelled = false;
    const restore = async (): Promise<void> => {
      try {
        if (await provider.isConnected()) {
          const key = await provider.getActivePublicKey();
          if (!cancelled) setPublicKey(key);
        }
      } catch {
        // Not connected yet — fine, stay read-only.
      }
    };
    void restore();
    return () => {
      cancelled = true;
    };
  }, [provider]);

  const connect = useCallback(async (): Promise<void> => {
    if (provider === null) return;
    setError(null);
    try {
      const approved = await provider.requestConnection();
      if (!approved) {
        setError('Connection request rejected');
        return;
      }
      setPublicKey(await provider.getActivePublicKey());
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'Wallet connection failed');
    }
  }, [provider]);

  const disconnect = useCallback(async (): Promise<void> => {
    setPublicKey(null);
    setError(null);
    if (provider === null) return;
    try {
      await provider.disconnectFromSite();
    } catch {
      // Local state is already cleared; extension-side failure is non-fatal.
    }
  }, [provider]);

  return {
    available: provider !== null,
    connected: publicKey !== null,
    publicKey,
    error,
    connect,
    disconnect,
    provider,
  };
}
