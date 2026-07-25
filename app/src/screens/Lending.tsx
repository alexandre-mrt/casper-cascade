/**
 * Lending screen — DESIGN.md lending table: asset, supply APY (green),
 * borrow APY (red), utilization bar, wallet position, actions. APY color is
 * reinforced by explicit "Supply APY"/"Borrow APY" headers + numbers, never
 * color alone (DESIGN.md accessibility). The Health Factor chip is driven
 * by account state (green ≥2, amber 1–2, red <1).
 */
import { PublicKey } from 'casper-js-sdk';
import { useState } from 'react';
import { type Column, DataTable } from '../components/DataTable';
import { HealthFactorChip } from '../components/HealthFactorChip';
import { TokenInput } from '../components/TokenInput';
import { UtilizationBar } from '../components/UtilizationBar';
import type { CasperState } from '../hooks/useCasper';
import type { WalletState } from '../hooks/useWallet';
import type { AccountView, MarketView } from '../lib/demo';
import { formatPercent, formatUnits, parseUnits, rayToNumber, wadToNumber } from '../lib/format';
import { signAndSubmit } from '../lib/submit';

export interface LendingProps {
  readonly casper: CasperState;
  readonly wallet: WalletState;
  readonly markets: readonly MarketView[];
  readonly account: AccountView;
}

const ACTIONS = ['supply', 'withdraw', 'borrow', 'repay'] as const;
type Action = (typeof ACTIONS)[number];

const ACTION_LABEL: Record<Action, string> = {
  supply: 'Supply',
  withdraw: 'Withdraw',
  borrow: 'Borrow',
  repay: 'Repay',
};

interface Panel {
  readonly symbol: string;
  readonly action: Action;
}

export function Lending({ casper, wallet, markets, account }: LendingProps): JSX.Element {
  const [panel, setPanel] = useState<Panel | null>(null);
  const [amountText, setAmountText] = useState('');
  const [status, setStatus] = useState<string | null>(null);

  const canTransact =
    wallet.connected && casper.nodeConnected && casper.client !== null && wallet.provider !== null;

  const openPanel = (symbol: string, action: Action): void => {
    setPanel((current) =>
      current !== null && current.symbol === symbol && current.action === action
        ? null
        : { symbol, action },
    );
    setAmountText('');
    setStatus(null);
  };

  const submit = async (market: MarketView, action: Action): Promise<void> => {
    const amount = parseUnits(amountText, market.token.decimals);
    if (!canTransact || casper.client === null || wallet.provider === null) return;
    if (wallet.publicKey === null || amount === null || amount <= 0n) return;
    const sender = wallet.publicKey;
    const senderKey = PublicKey.fromHex(sender);
    const client = casper.client;
    // Supply/repay go straight to the market; borrow/withdraw go through the
    // LendingPool so the health-factor gate applies (contract design).
    const transaction =
      action === 'supply'
        ? client.buildMarketSupply(market.market, { amount }, senderKey)
        : action === 'repay'
          ? client.buildMarketRepay(market.market, { amount }, senderKey)
          : action === 'borrow'
            ? client.buildPoolBorrow({ asset: market.token.address, amount }, senderKey)
            : client.buildPoolWithdraw({ asset: market.token.address, amount }, senderKey);
    const result = await signAndSubmit(client, wallet.provider, sender, transaction);
    setStatus(result.success ? `Submitted: ${result.data.transactionHash}` : result.error);
  };

  const columns: readonly Column<MarketView>[] = [
    {
      key: 'asset',
      header: 'Asset',
      render: (market) => (
        <span>
          <span className="pair-name">{market.token.symbol}</span>{' '}
          <span className="text-secondary">{market.token.name}</span>
        </span>
      ),
    },
    {
      key: 'totalSupply',
      header: 'Total supplied',
      align: 'right',
      render: (market) => (
        <span className="num">
          {formatUnits(market.state.totalSupply, market.token.decimals, 2)}
        </span>
      ),
    },
    {
      key: 'supplyApy',
      header: 'Supply APY',
      align: 'right',
      // Green + explicit number; column header carries the meaning too.
      render: (market) => (
        <span className="num apy-supply">{formatPercent(market.supplyApyPct)}</span>
      ),
    },
    {
      key: 'borrowApy',
      header: 'Borrow APY',
      align: 'right',
      render: (market) => (
        <span className="num apy-borrow">{formatPercent(market.borrowApyPct)}</span>
      ),
    },
    {
      key: 'utilization',
      header: 'Utilization',
      align: 'right',
      render: (market) => <UtilizationBar value={rayToNumber(market.state.utilization)} />,
    },
    {
      key: 'position',
      header: 'Your position',
      align: 'right',
      render: (market) => {
        if (market.userSupply === null && market.userBorrow === null) {
          return <span className="num text-secondary">—</span>;
        }
        const supplied = market.userSupply ?? 0n;
        const borrowed = market.userBorrow ?? 0n;
        return (
          <span className="num">
            {supplied > 0n && `+${formatUnits(supplied, market.token.decimals, 2)}`}
            {supplied > 0n && borrowed > 0n && ' / '}
            {borrowed > 0n && `−${formatUnits(borrowed, market.token.decimals, 2)}`}
            {supplied === 0n && borrowed === 0n && '0'}
          </span>
        );
      },
    },
    {
      key: 'actions',
      header: 'Actions',
      align: 'right',
      render: (market) => (
        <span className="slippage-group">
          {ACTIONS.map((action) => (
            <button
              key={action}
              type="button"
              className="btn btn-small"
              onClick={() => openPanel(market.token.symbol, action)}
            >
              {ACTION_LABEL[action]}
            </button>
          ))}
        </span>
      ),
    },
  ];

  const renderExpanded = (market: MarketView): JSX.Element => {
    const action = panel?.action ?? 'supply';
    return (
      <div>
        <div className="action-panel">
          <TokenInput
            id={`lend-${market.token.symbol}-${action}`}
            label={`${ACTION_LABEL[action]} amount`}
            amount={amountText}
            onAmountChange={setAmountText}
            tokens={[market.token]}
            selected={market.token}
          />
          <button
            type="button"
            className="btn btn-primary"
            disabled={!canTransact}
            onClick={() => void submit(market, action)}
          >
            {ACTION_LABEL[action]} {market.token.symbol}
          </button>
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
        <h1 className="screen-title">Lending</h1>
        <div className="topbar-right">
          {account.borrowValueWad > 0n && (
            <span className="inline-note">
              Collateral{' '}
              <span className="num">${wadToNumber(account.collateralValueWad).toFixed(2)}</span>
              {' · '}Borrowed{' '}
              <span className="num">${wadToNumber(account.borrowValueWad).toFixed(2)}</span>
            </span>
          )}
          <HealthFactorChip healthFactorWad={account.healthFactorWad} />
        </div>
      </div>
      <DataTable
        caption="Lending markets: rates, utilization, and your positions"
        columns={columns}
        rows={markets}
        rowKey={(market) => market.token.symbol}
        expandedKey={panel?.symbol ?? null}
        renderExpanded={renderExpanded}
      />
    </section>
  );
}
