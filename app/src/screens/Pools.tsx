/**
 * Pools screen — DESIGN.md pools table: pair, reserves, your LP, actions
 * (add/remove). Row hover is a subtle elevated fill; the action panel
 * expands inline below the row (no modal, terminal-density layout).
 */
import { PublicKey } from 'casper-js-sdk';
import { useState } from 'react';
import { type Column, DataTable } from '../components/DataTable';
import { TokenInput } from '../components/TokenInput';
import type { CasperState } from '../hooks/useCasper';
import type { WalletState } from '../hooks/useWallet';
import { applySlippage } from '../lib/amm';
import type { PoolView } from '../lib/demo';
import { formatUnits, parseUnits } from '../lib/format';
import { accountHashOf, signAndSubmit } from '../lib/submit';

/** Liquidity slippage tolerance (0.5%) and router deadline (20 min). */
const LIQUIDITY_SLIPPAGE_BPS = 50;
const DEADLINE_MS = 20 * 60 * 1000;

export interface PoolsProps {
  readonly casper: CasperState;
  readonly wallet: WalletState;
  readonly pools: readonly PoolView[];
}

type PanelMode = 'add' | 'remove';

interface Panel {
  readonly poolName: string;
  readonly mode: PanelMode;
}

export function Pools({ casper, wallet, pools }: PoolsProps): JSX.Element {
  const [panel, setPanel] = useState<Panel | null>(null);
  const [amount0Text, setAmount0Text] = useState('');
  const [amount1Text, setAmount1Text] = useState('');
  const [lpText, setLpText] = useState('');
  const [status, setStatus] = useState<string | null>(null);

  const canTransact =
    wallet.connected && casper.nodeConnected && casper.client !== null && wallet.provider !== null;

  const openPanel = (poolName: string, mode: PanelMode): void => {
    setPanel((current) =>
      current !== null && current.poolName === poolName && current.mode === mode
        ? null
        : { poolName, mode },
    );
    setAmount0Text('');
    setAmount1Text('');
    setLpText('');
    setStatus(null);
  };

  const submitAdd = async (pool: PoolView): Promise<void> => {
    const amount0 = parseUnits(amount0Text, pool.token0.decimals);
    const amount1 = parseUnits(amount1Text, pool.token1.decimals);
    if (!canTransact || casper.client === null || wallet.provider === null) return;
    if (wallet.publicKey === null || amount0 === null || amount1 === null) return;
    const sender = wallet.publicKey;
    const transaction = casper.client.buildRouterAddLiquidity(
      {
        tokenA: pool.token0.address,
        tokenB: pool.token1.address,
        amountADesired: amount0,
        amountBDesired: amount1,
        amountAMin: applySlippage(amount0, LIQUIDITY_SLIPPAGE_BPS),
        amountBMin: applySlippage(amount1, LIQUIDITY_SLIPPAGE_BPS),
        to: accountHashOf(sender),
        deadline: BigInt(Date.now() + DEADLINE_MS),
      },
      PublicKey.fromHex(sender),
    );
    const result = await signAndSubmit(casper.client, wallet.provider, sender, transaction);
    setStatus(result.success ? `Submitted: ${result.data.transactionHash}` : result.error);
  };

  const submitRemove = async (pool: PoolView): Promise<void> => {
    // LP shares use the pair's own CEP-18 decimals; token0's is the display
    // convention used across the demo book.
    const lp = parseUnits(lpText, pool.token0.decimals);
    if (!canTransact || casper.client === null || wallet.provider === null) return;
    if (wallet.publicKey === null || lp === null) return;
    const sender = wallet.publicKey;
    const transaction = casper.client.buildRouterRemoveLiquidity(
      {
        tokenA: pool.token0.address,
        tokenB: pool.token1.address,
        lp,
        amountAMin: 0n,
        amountBMin: 0n,
        to: accountHashOf(sender),
        deadline: BigInt(Date.now() + DEADLINE_MS),
      },
      PublicKey.fromHex(sender),
    );
    const result = await signAndSubmit(casper.client, wallet.provider, sender, transaction);
    setStatus(result.success ? `Submitted: ${result.data.transactionHash}` : result.error);
  };

  const columns: readonly Column<PoolView>[] = [
    {
      key: 'pair',
      header: 'Pair',
      render: (pool) => <span className="pair-name">{pool.name}</span>,
    },
    {
      key: 'reserve0',
      header: 'Reserve 0',
      align: 'right',
      render: (pool) => (
        <span className="num">
          {formatUnits(pool.reserves.reserve0, pool.token0.decimals, 2)}{' '}
          <span className="text-secondary">{pool.token0.symbol}</span>
        </span>
      ),
    },
    {
      key: 'reserve1',
      header: 'Reserve 1',
      align: 'right',
      render: (pool) => (
        <span className="num">
          {formatUnits(pool.reserves.reserve1, pool.token1.decimals, 2)}{' '}
          <span className="text-secondary">{pool.token1.symbol}</span>
        </span>
      ),
    },
    {
      key: 'lpSupply',
      header: 'LP supply',
      align: 'right',
      render: (pool) => (
        <span className="num">{formatUnits(pool.lpTotalSupply, pool.token0.decimals, 2)}</span>
      ),
    },
    {
      key: 'userLp',
      header: 'Your LP',
      align: 'right',
      render: (pool) => (
        <span className="num">
          {pool.userLp !== null ? formatUnits(pool.userLp, pool.token0.decimals, 4) : '—'}
        </span>
      ),
    },
    {
      key: 'actions',
      header: 'Actions',
      align: 'right',
      render: (pool) => (
        <span className="slippage-group">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => openPanel(pool.name, 'add')}
          >
            Add
          </button>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => openPanel(pool.name, 'remove')}
          >
            Remove
          </button>
        </span>
      ),
    },
  ];

  const renderExpanded = (pool: PoolView): JSX.Element => {
    const mode = panel?.mode ?? 'add';
    return (
      <div>
        <div className="action-panel">
          {mode === 'add' ? (
            <>
              <TokenInput
                id={`add-${pool.name}-0`}
                label={`${pool.token0.symbol} amount`}
                amount={amount0Text}
                onAmountChange={setAmount0Text}
                tokens={[pool.token0]}
                selected={pool.token0}
              />
              <TokenInput
                id={`add-${pool.name}-1`}
                label={`${pool.token1.symbol} amount`}
                amount={amount1Text}
                onAmountChange={setAmount1Text}
                tokens={[pool.token1]}
                selected={pool.token1}
              />
              <button
                type="button"
                className="btn btn-primary"
                disabled={!canTransact}
                onClick={() => void submitAdd(pool)}
              >
                Add liquidity
              </button>
            </>
          ) : (
            <>
              <TokenInput
                id={`remove-${pool.name}`}
                label="LP amount to burn"
                amount={lpText}
                onAmountChange={setLpText}
                tokens={[pool.token0]}
                selected={pool.token0}
              />
              <button
                type="button"
                className="btn btn-primary"
                disabled={!canTransact}
                onClick={() => void submitRemove(pool)}
              >
                Remove liquidity
              </button>
            </>
          )}
        </div>
        {!canTransact && (
          <p className="inline-note section-gap">
            {wallet.connected ? 'No node connected — read-only.' : 'Connect a wallet to transact.'}
          </p>
        )}
        {status !== null && <p className="inline-note section-gap num">{status}</p>}
      </div>
    );
  };

  return (
    <section>
      <div className="screen-header">
        <h1 className="screen-title">Pools</h1>
        <p className="screen-sub">{pools.length} pairs · x·y=k · LP fee 0.30%</p>
      </div>
      <DataTable
        caption="Liquidity pools: reserves, LP supply, and your position"
        columns={columns}
        rows={pools}
        rowKey={(pool) => pool.name}
        expandedKey={panel?.poolName ?? null}
        renderExpanded={renderExpanded}
      />
    </section>
  );
}
