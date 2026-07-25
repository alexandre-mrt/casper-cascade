/**
 * App shell — fixed top bar (brand + Swap/Pools/Lending tabs + HF chip +
 * wallet button), the amber no-node banner, and the routed screens.
 * Data flows through the SDK view-model types with per-entity demo
 * fallback, so the app renders identically with or without a node
 * (DESIGN.md: never white-screen).
 */
import { PublicKey, PurseIdentifier } from 'casper-js-sdk';
import { useEffect, useMemo, useState } from 'react';
import { Route, Routes } from 'react-router-dom';
import { NoNodeBanner } from './components/NoNodeBanner';
import { TopBar } from './components/TopBar';
import { useCasper } from './hooks/useCasper';
import { useWallet } from './hooks/useWallet';
import { loadAccountView, loadPositions, loadProtocolData, type ProtocolData } from './lib/data';
import { type AccountView, DEMO_MARKETS, DEMO_POOLS } from './lib/demo';
import { accountHashOf } from './lib/submit';
import { Lending } from './screens/Lending';
import { Pools } from './screens/Pools';
import { Swap } from './screens/Swap';

const EMPTY_ACCOUNT: AccountView = {
  healthFactorWad: null,
  collateralValueWad: 0n,
  borrowValueWad: 0n,
};

export function App(): JSX.Element {
  const casper = useCasper();
  const wallet = useWallet();

  // Live client only counts once the node answered the health check.
  const liveClient = casper.nodeConnected ? casper.client : null;

  const accountHash = useMemo(() => {
    if (wallet.publicKey === null) return null;
    try {
      return accountHashOf(wallet.publicKey);
    } catch {
      return null; // Malformed key from the extension: stay read-only.
    }
  }, [wallet.publicKey]);

  const [data, setData] = useState<ProtocolData>({
    source: 'demo',
    pools: DEMO_POOLS,
    markets: DEMO_MARKETS,
  });
  const [account, setAccount] = useState<AccountView>(EMPTY_ACCOUNT);
  const [csprMotes, setCsprMotes] = useState<bigint | null>(null);

  // Protocol data + user positions + account health, demo-backed fallback.
  useEffect(() => {
    let cancelled = false;
    const load = async (): Promise<void> => {
      const protocol = await loadProtocolData(liveClient);
      const markets = await loadPositions(liveClient, accountHash, protocol.markets);
      const accountView = await loadAccountView(liveClient, accountHash);
      if (!cancelled) {
        setData({ ...protocol, markets });
        setAccount(accountView);
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [liveClient, accountHash]);

  // CSPR balance for the wallet button (only reachable with a live node).
  useEffect(() => {
    if (liveClient === null || wallet.publicKey === null) {
      setCsprMotes(null);
      return;
    }
    const publicKeyHex = wallet.publicKey;
    let cancelled = false;
    const load = async (): Promise<void> => {
      try {
        const purse = PurseIdentifier.fromPublicKey(PublicKey.fromHex(publicKeyHex));
        const result = await liveClient.rpc.queryLatestBalance(purse);
        if (!cancelled) setCsprMotes(BigInt(result.balance.getValue().toString()));
      } catch {
        if (!cancelled) setCsprMotes(null); // Balance is decorative; never throw.
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [liveClient, wallet.publicKey]);

  return (
    <div className="app-shell">
      <TopBar wallet={wallet} healthFactorWad={account.healthFactorWad} csprMotes={csprMotes} />
      <NoNodeBanner visible={!casper.checking && !casper.nodeConnected} nodeUrl={casper.nodeUrl} />
      <main className="main">
        <Routes>
          <Route path="/" element={<Swap casper={casper} wallet={wallet} pools={data.pools} />} />
          <Route
            path="/pools"
            element={<Pools casper={casper} wallet={wallet} pools={data.pools} />}
          />
          <Route
            path="/lending"
            element={
              <Lending casper={casper} wallet={wallet} markets={data.markets} account={account} />
            }
          />
        </Routes>
      </main>
    </div>
  );
}
