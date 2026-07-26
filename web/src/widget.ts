/**
 * The hero swap widget. Not wired to a node — but the quote IS the real
 * constant-product formula (997/1000 fee) against a mock pool, so amounts,
 * price impact, and min-received all move consistently, like the app.
 */

import {
  formatAmount,
  getAmountOut,
  INITIAL_POOL,
  parseAmount,
  priceImpact,
  SWAP_FEE,
} from './amm';

type TokenSym = 'mUSDC' | 'WCSPR';

const SLIPPAGE = 0.005;
const BALANCES: Record<TokenSym, string> = { mUSDC: '12,480.00', WCSPR: '1,064,822.55' };
const GLYPH: Record<TokenSym, string> = {
  mUSDC: 'token-glyph glyph-musdc',
  WCSPR: 'token-glyph glyph-wcspr',
};

interface WidgetElements {
  readonly sellInput: HTMLInputElement;
  readonly buyInput: HTMLInputElement;
  readonly sellSym: HTMLElement;
  readonly buySym: HTMLElement;
  readonly sellGlyph: HTMLElement;
  readonly buyGlyph: HTMLElement;
  readonly sellBalance: HTMLElement;
  readonly buyBalance: HTMLElement;
  readonly sellUsd: HTMLElement;
  readonly buyUsd: HTMLElement;
  readonly rate: HTMLElement;
  readonly impact: HTMLElement;
  readonly minOut: HTMLElement;
  readonly feeLine: HTMLElement;
  readonly invert: HTMLElement;
}

const grab = (): WidgetElements | undefined => {
  const byId = (id: string): HTMLElement | null => document.getElementById(id);
  const sellInput = byId('sell-amount');
  const buyInput = byId('buy-amount');
  const els = {
    sellSym: byId('sell-token-sym'),
    buySym: byId('buy-token-sym'),
    sellBalance: byId('sell-balance'),
    buyBalance: byId('buy-balance'),
    sellUsd: byId('sell-usd'),
    buyUsd: byId('buy-usd'),
    rate: byId('rate'),
    impact: byId('impact'),
    minOut: byId('minout'),
    feeLine: byId('fee-line'),
    invert: byId('invert'),
  };
  if (!(sellInput instanceof HTMLInputElement) || !(buyInput instanceof HTMLInputElement)) return;
  if (Object.values(els).some((el) => el === null)) return;
  const sellGlyph = document.querySelector('#sell-token .token-glyph');
  const buyGlyph = document.querySelector('#buy-token .token-glyph');
  if (!(sellGlyph instanceof HTMLElement) || !(buyGlyph instanceof HTMLElement)) return;
  return {
    sellInput,
    buyInput,
    sellGlyph,
    buyGlyph,
    ...(els as Record<keyof typeof els, HTMLElement>),
  };
};

export const initWidget = (): void => {
  const el = grab();
  if (!el) return;

  let sellToken: TokenSym = 'mUSDC';
  let pool = INITIAL_POOL;

  const spotUsdPerWcspr = (): number => pool.musdc / pool.wcspr;
  const usdValue = (amount: number, token: TokenSym): number =>
    token === 'mUSDC' ? amount : amount * spotUsdPerWcspr();

  const recompute = (): void => {
    const buyToken: TokenSym = sellToken === 'mUSDC' ? 'WCSPR' : 'mUSDC';
    const [reserveIn, reserveOut] =
      sellToken === 'mUSDC' ? [pool.musdc, pool.wcspr] : [pool.wcspr, pool.musdc];
    const amountIn = parseAmount(el.sellInput.value);

    el.rate.textContent = `1 WCSPR = ${spotUsdPerWcspr().toFixed(6)} mUSDC`;
    if (amountIn <= 0) {
      el.buyInput.value = '0.00';
      el.sellUsd.textContent = '≈ $0.00';
      el.buyUsd.textContent = '≈ $0.00';
      el.impact.textContent = '—';
      el.minOut.textContent = '—';
      el.feeLine.textContent = '0.30%';
      return;
    }
    const out = getAmountOut(amountIn, reserveIn, reserveOut);
    el.buyInput.value = formatAmount(out, 2);
    el.sellUsd.textContent = `≈ $${formatAmount(usdValue(amountIn, sellToken), 2)}`;
    el.buyUsd.textContent = `≈ $${formatAmount(usdValue(out, buyToken), 2)}`;
    el.impact.textContent = `${(priceImpact(amountIn, reserveIn, reserveOut) * 100).toFixed(2)}%`;
    el.minOut.textContent = `${formatAmount(out * (1 - SLIPPAGE), 2)} ${buyToken}`;
    el.feeLine.textContent = `0.30% · ${formatAmount(amountIn * SWAP_FEE, 2)} ${sellToken}`;
  };

  const applyDirection = (): void => {
    const buyToken: TokenSym = sellToken === 'mUSDC' ? 'WCSPR' : 'mUSDC';
    el.sellSym.textContent = sellToken;
    el.buySym.textContent = buyToken;
    el.sellGlyph.className = GLYPH[sellToken];
    el.buyGlyph.className = GLYPH[buyToken];
    el.sellBalance.textContent = BALANCES[sellToken];
    el.buyBalance.textContent = BALANCES[buyToken];
  };

  el.sellInput.addEventListener('input', recompute);
  el.invert.addEventListener('click', () => {
    const previousOut = el.buyInput.value;
    sellToken = sellToken === 'mUSDC' ? 'WCSPR' : 'mUSDC';
    el.sellInput.value = previousOut === '0.00' ? '' : previousOut;
    applyDirection();
    recompute();
  });

  // A slow random walk on the mock reserves so the rate line reads live.
  // Value updates only — no motion — so reduced-motion users are unaffected.
  window.setInterval(() => {
    const drift = 1 + (Math.random() - 0.5) * 0.001;
    pool = { musdc: pool.musdc, wcspr: pool.wcspr * drift };
    recompute();
  }, 6000);

  applyDirection();
  recompute();
};
