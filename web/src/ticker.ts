/**
 * The "cascade" motif: a calm, terminal-style live trade feed.
 * A requestAnimationFrame marquee recycles items — each line that scrolls off
 * the left edge is replaced by a freshly generated event, so the feed never
 * repeats. Frozen entirely under prefers-reduced-motion.
 */

import { formatAmount, getAmountOut, INITIAL_POOL, logRandom } from './amm';

interface TickerEvent {
  readonly verb: string;
  readonly body: string;
  readonly meta: string;
}

const SCROLL_SPEED_PX_S = 26;
const INITIAL_ITEMS = 16;
const MAX_FRAME_MS = 100;

const swapUsdcIn = (): TickerEvent => {
  const amountIn = logRandom(80, 25_000);
  const out = getAmountOut(amountIn, INITIAL_POOL.musdc, INITIAL_POOL.wcspr);
  return {
    verb: 'SWAP',
    body: `${formatAmount(amountIn, 2)} mUSDC → ${formatAmount(out, 2)} WCSPR`,
    meta: 'fee 0.30% · k ↑',
  };
};

const swapWcsprIn = (): TickerEvent => {
  const amountIn = logRandom(6_000, 2_000_000);
  const out = getAmountOut(amountIn, INITIAL_POOL.wcspr, INITIAL_POOL.musdc);
  return {
    verb: 'SWAP',
    body: `${formatAmount(amountIn, 2)} WCSPR → ${formatAmount(out, 2)} mUSDC`,
    meta: 'fee 0.30% · k ↑',
  };
};

const addLiquidity = (): TickerEvent => {
  const usdc = logRandom(200, 40_000);
  const wcspr = usdc * (INITIAL_POOL.wcspr / INITIAL_POOL.musdc);
  return {
    verb: 'ADD',
    body: `${formatAmount(usdc, 2)} mUSDC + ${formatAmount(wcspr, 2)} WCSPR`,
    meta: `LP +${formatAmount(Math.sqrt(usdc * wcspr), 2)}`,
  };
};

const supply = (): TickerEvent => ({
  verb: 'SUPPLY',
  body: `${formatAmount(logRandom(100, 60_000), 2)} mUSDC`,
  meta: `APY ${(3.6 + Math.random() * 0.5).toFixed(2)}%`,
});

const borrow = (): TickerEvent => ({
  verb: 'BORROW',
  body: `${formatAmount(logRandom(50, 12_000), 2)} mUSDC`,
  meta: `HF ${(1.35 + Math.random() * 1.3).toFixed(2)}`,
});

const nextEvent = (): TickerEvent => {
  const roll = Math.random();
  if (roll < 0.34) return swapUsdcIn();
  if (roll < 0.62) return swapWcsprIn();
  if (roll < 0.75) return addLiquidity();
  if (roll < 0.88) return supply();
  return borrow();
};

const makeItem = (): HTMLElement => {
  const event = nextEvent();
  const item = document.createElement('span');
  item.className = 'ticker-item';
  const parts: ReadonlyArray<readonly [string, string]> = [
    ['tk-verb', event.verb],
    ['tk-body', event.body],
    ['tk-meta', event.meta],
  ];
  for (const [cls, text] of parts) {
    const span = document.createElement('span');
    span.className = cls;
    span.textContent = text;
    item.append(span);
  }
  return item;
};

export const initTicker = (): void => {
  const track = document.getElementById('ticker-track');
  if (!(track instanceof HTMLElement)) return;

  for (let i = 0; i < INITIAL_ITEMS; i += 1) track.append(makeItem());

  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)');
  if (reduced.matches) return; // static feed, no motion

  let offset = 0;
  let last = performance.now();

  const step = (now: number): void => {
    if (reduced.matches) {
      track.style.transform = 'translate3d(0,0,0)';
      return; // stop the loop if the preference flips mid-session
    }
    const dt = Math.min(now - last, MAX_FRAME_MS) / 1000;
    last = now;
    offset -= SCROLL_SPEED_PX_S * dt;

    const first = track.firstElementChild;
    if (first instanceof HTMLElement && -offset >= first.offsetWidth) {
      offset += first.offsetWidth;
      first.remove();
      track.append(makeItem());
    }
    track.style.transform = `translate3d(${offset}px,0,0)`;
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
};
