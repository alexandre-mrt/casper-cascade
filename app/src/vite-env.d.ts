/// <reference types="vite/client" />

/** Typed Vite env vars — all optional; the app falls back to demo mode. */
interface ImportMetaEnv {
  readonly VITE_CASPER_NODE_URL?: string;
  readonly VITE_CASPER_CHAIN_NAME?: string;
  readonly VITE_CASCADE_FACTORY?: string;
  readonly VITE_CASCADE_ROUTER?: string;
  readonly VITE_CASCADE_LENDING_POOL?: string;
  readonly VITE_CASCADE_PRICE_ORACLE?: string;
  /** JSON: {"SYMBOL": "hash-<64 hex>"} */
  readonly VITE_CASCADE_TOKENS?: string;
  /** JSON: {"TKA/TKB": "hash-<64 hex>"} */
  readonly VITE_CASCADE_PAIRS?: string;
  /** JSON: {"SYMBOL": "hash-<64 hex>"} */
  readonly VITE_CASCADE_MARKETS?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
