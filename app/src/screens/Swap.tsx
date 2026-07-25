/**
 * Swap screen — DESIGN.md swap card: token-in / token-out fields with
 * pickers, an invert button between them, price + price-impact line,
 * slippage setting, a single full-width red CTA, disabled when no
 * wallet / no node.
 */
import { PublicKey } from 'casper-js-sdk';
import { useMemo, useState } from 'react';
import { TokenInput } from '../components/TokenInput';
import type { CasperState } from '../hooks/useCasper';
import type { WalletState } from '../hooks/useWallet';
import { applySlippage, getAmountOut, midPrice, priceImpactPct } from '../lib/amm';
import { DEMO_TOKENS, type PoolView, type TokenInfo } from '../lib/demo';
import { formatPercent, formatUnits, parseUnits } from '../lib/format';
import { accountHashOf, signAndSubmit } from '../lib/submit';

/** Slippage tolerance presets in basis points. */
const SLIPPAGE_PRESETS_BPS = [10, 50, 100] as const;
/** Router deadline: 20 minutes from submission. */
const DEADLINE_MS = 20 * 60 * 1000;

export interface SwapProps {
  readonly casper: CasperState;
  readonly wallet: WalletState;
  readonly pools: readonly PoolView[];
}

interface TxStatus {
  readonly kind: 'ok' | 'error';
  readonly message: string;
}

/** Finds the direct pool for a token pair and orients its reserves. */
function findRoute(
  pools: readonly PoolView[],
  tokenIn: TokenInfo,
  tokenOut: TokenInfo,
): { pool: PoolView; reserveIn: bigint; reserveOut: bigint } | null {
  for (const pool of pools) {
    if (pool.token0.symbol === tokenIn.symbol && pool.token1.symbol === tokenOut.symbol) {
      return { pool, reserveIn: pool.reserves.reserve0, reserveOut: pool.reserves.reserve1 };
    }
    if (pool.token1.symbol === tokenIn.symbol && pool.token0.symbol === tokenOut.symbol) {
      return { pool, reserveIn: pool.reserves.reserve1, reserveOut: pool.reserves.reserve0 };
    }
  }
  return null;
}

export function Swap({ casper, wallet, pools }: SwapProps): JSX.Element {
  const [inSymbol, setInSymbol] = useState('mWCSPR');
  const [outSymbol, setOutSymbol] = useState('mUSDC');
  const [amountText, setAmountText] = useState('');
  const [slippageBps, setSlippageBps] = useState<number>(50);
  const [status, setStatus] = useState<TxStatus | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const tokenIn = DEMO_TOKENS.find((t) => t.symbol === inSymbol) ?? DEMO_TOKENS[0];
  const tokenOut = DEMO_TOKENS.find((t) => t.symbol === outSymbol) ?? DEMO_TOKENS[1];
  if (tokenIn === undefined || tokenOut === undefined) {
    // Unreachable: DEMO_TOKENS is a non-empty constant; guard for strict indexing.
    throw new Error('Swap: demo token list is empty');
  }

  const route = useMemo(() => findRoute(pools, tokenIn, tokenOut), [pools, tokenIn, tokenOut]);
  const amountIn = parseUnits(amountText, tokenIn.decimals);
  const amountOut =
    route !== null && amountIn !== null && amountIn > 0n
      ? getAmountOut(amountIn, route.reserveIn, route.reserveOut)
      : null;
  const minOut = amountOut !== null ? applySlippage(amountOut, slippageBps) : null;
  const impactPct =
    route !== null && amountIn !== null && amountIn > 0n
      ? priceImpactPct(amountIn, route.reserveIn, route.reserveOut)
      : null;
  const price =
    route !== null
      ? midPrice(route.reserveIn, route.reserveOut, tokenIn.decimals, tokenOut.decimals)
      : null;

  const invert = (): void => {
    setInSymbol(outSymbol);
    setOutSymbol(inSymbol);
    setStatus(null);
  };

  const selectIn = (symbol: string): void => {
    if (symbol === outSymbol) setOutSymbol(inSymbol);
    setInSymbol(symbol);
    setStatus(null);
  };

  const selectOut = (symbol: string): void => {
    if (symbol === inSymbol) setInSymbol(outSymbol);
    setOutSymbol(symbol);
    setStatus(null);
  };

  // CTA gating per DESIGN.md: disabled when no wallet or no node.
  const ctaLabel = ((): string => {
    if (route === null) return 'No direct pool for this pair';
    if (amountIn === null || amountIn <= 0n) return 'Enter an amount';
    if (!wallet.available) return 'Casper Wallet not installed';
    if (!wallet.connected) return 'Connect wallet to swap';
    if (!casper.nodeConnected || casper.client === null) return 'No node — read-only';
    return `Swap ${tokenIn.symbol} for ${tokenOut.symbol}`;
  })();
  const ctaEnabled =
    route !== null &&
    amountIn !== null &&
    amountIn > 0n &&
    wallet.connected &&
    casper.nodeConnected &&
    casper.client !== null &&
    !submitting;

  const submit = async (): Promise<void> => {
    if (
      !ctaEnabled ||
      casper.client === null ||
      wallet.provider === null ||
      wallet.publicKey === null ||
      amountIn === null ||
      minOut === null
    ) {
      return;
    }
    setSubmitting(true);
    setStatus(null);
    try {
      const sender = wallet.publicKey;
      const transaction = casper.client.buildSwapExactIn(
        {
          amountIn,
          amountOutMin: minOut,
          path: [tokenIn.address, tokenOut.address],
          to: accountHashOf(sender),
          deadline: BigInt(Date.now() + DEADLINE_MS),
        },
        PublicKey.fromHex(sender),
      );
      const result = await signAndSubmit(casper.client, wallet.provider, sender, transaction);
      setStatus(
        result.success
          ? { kind: 'ok', message: `Submitted: ${result.data.transactionHash}` }
          : { kind: 'error', message: result.error },
      );
    } catch (cause) {
      setStatus({
        kind: 'error',
        message: cause instanceof Error ? cause.message : 'Swap submission failed',
      });
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <section>
      <div className="screen-header">
        <h1 className="screen-title">Swap</h1>
        <p className="screen-sub">Constant-product AMM · 0.30% fee</p>
      </div>
      <div className="card card-narrow">
        <div className="swap-fields">
          <TokenInput
            id="swap-in"
            label="You pay"
            amount={amountText}
            onAmountChange={(value) => {
              setAmountText(value);
              setStatus(null);
            }}
            tokens={DEMO_TOKENS}
            selected={tokenIn}
            onSelectToken={selectIn}
          />
          <div className="invert-row">
            <button
              type="button"
              className="btn btn-ghost btn-small"
              onClick={invert}
              aria-label="Invert swap direction"
            >
              ↓↑
            </button>
          </div>
          <TokenInput
            id="swap-out"
            label="You receive (estimated)"
            amount={amountOut !== null ? formatUnits(amountOut, tokenOut.decimals, 6) : ''}
            onAmountChange={() => undefined}
            tokens={DEMO_TOKENS}
            selected={tokenOut}
            onSelectToken={selectOut}
            readOnly
            placeholder="0.0"
          />
        </div>

        <div className="swap-meta">
          <div className="meta-row">
            <span>Price</span>
            <span className="num">
              {price !== null
                ? `1 ${tokenIn.symbol} = ${price.toLocaleString('en-US', { maximumFractionDigits: 6 })} ${tokenOut.symbol}`
                : '—'}
            </span>
          </div>
          <div className="meta-row">
            <span>Price impact (incl. fee)</span>
            <span className="num">{impactPct !== null ? formatPercent(impactPct) : '—'}</span>
          </div>
          <div className="meta-row">
            <span>Minimum received</span>
            <span className="num">
              {minOut !== null
                ? `${formatUnits(minOut, tokenOut.decimals, 6)} ${tokenOut.symbol}`
                : '—'}
            </span>
          </div>
          <div className="meta-row">
            <span>Slippage tolerance</span>
            <span className="slippage-group">
              {SLIPPAGE_PRESETS_BPS.map((bps) => (
                <button
                  key={bps}
                  type="button"
                  className={bps === slippageBps ? 'slippage-btn selected' : 'slippage-btn'}
                  aria-pressed={bps === slippageBps}
                  onClick={() => setSlippageBps(bps)}
                >
                  {(bps / 100).toFixed(1)}%
                </button>
              ))}
            </span>
          </div>
        </div>

        <div className="section-gap">
          <button
            type="button"
            className="btn btn-primary btn-full"
            disabled={!ctaEnabled}
            onClick={() => void submit()}
          >
            {submitting ? 'Submitting…' : ctaLabel}
          </button>
          {!casper.nodeConnected && (
            <p className="cta-note">Read-only: connect a Casper node to enable swaps.</p>
          )}
          {status !== null && (
            <p className={`tx-status ${status.kind === 'ok' ? 'ok' : 'error'}`}>{status.message}</p>
          )}
        </div>
      </div>
    </section>
  );
}
