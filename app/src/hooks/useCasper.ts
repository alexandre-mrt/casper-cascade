/**
 * useCasper — lazily instantiates the CascadeClient from config and health-
 * checks the node. Never throws: a missing/unreachable node just yields
 * `nodeConnected: false`, which drives the amber read-only banner
 * (DESIGN.md: "App must never white-screen").
 */
import { CascadeClient } from '@cascade/sdk';
import { useEffect, useMemo, useState } from 'react';
import { config } from '../config';

/** Health-check cadence and per-attempt timeout. */
const HEALTH_INTERVAL_MS = 30_000;
const HEALTH_TIMEOUT_MS = 4_000;

export interface CasperState {
  /** Null until a real deployment is configured via env vars. */
  readonly client: CascadeClient | null;
  /** True when the RPC endpoint answered `info_get_status`. */
  readonly nodeConnected: boolean;
  /** True while the very first health check is in flight. */
  readonly checking: boolean;
  readonly isConfigured: boolean;
  readonly nodeUrl: string;
}

/**
 * Pings the node with a bare JSON-RPC `info_get_status`. Uses fetch directly
 * (not RpcClient) so a dead node costs one aborted request, nothing thrown.
 */
async function pingNode(nodeUrl: string): Promise<boolean> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), HEALTH_TIMEOUT_MS);
  try {
    const response = await fetch(nodeUrl, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'info_get_status', params: [] }),
      signal: controller.signal,
    });
    return response.ok;
  } catch {
    // Unreachable node is an expected state, not an error to surface.
    return false;
  } finally {
    clearTimeout(timer);
  }
}

export function useCasper(): CasperState {
  const [nodeConnected, setNodeConnected] = useState(false);
  const [checking, setChecking] = useState(true);

  // CascadeClient instantiation never dials the node (see sdk/client.ts), so
  // building it eagerly-on-config is safe; queries stay demo-backed until a
  // ContractViewCaller-equipped deployment exists.
  const client = useMemo(
    () =>
      config.isConfigured
        ? new CascadeClient(config.nodeUrl, config.chainName, config.addresses)
        : null,
    [],
  );

  useEffect(() => {
    let cancelled = false;
    const check = async (): Promise<void> => {
      const up = await pingNode(config.nodeUrl);
      if (!cancelled) {
        setNodeConnected(up);
        setChecking(false);
      }
    };
    void check();
    const interval = setInterval(() => void check(), HEALTH_INTERVAL_MS);
    return () => {
      cancelled = true;
      clearInterval(interval);
    };
  }, []);

  return {
    client,
    nodeConnected,
    checking,
    isConfigured: config.isConfigured,
    nodeUrl: config.nodeUrl,
  };
}
