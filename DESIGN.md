# DESIGN.md — Cascade Frontend

Ground-truth for all UI work. Every frontend task must cite this and self-review against it. No generic AI-slop aesthetics: no purple→blue gradients, no glow/box-shadow bloom, no glassmorphism-for-its-own-sake.

## Art direction
**"Precision instrument for on-chain liquidity."** Dense, calm, data-first — reads like a professional trading terminal, not a marketing landing page. Casper's brand is red (`#FF0012`-ish) on near-black; we borrow the restraint, not the loudness.

## Palette (dark-first)
- Background: `#0B0D10` (near-black), surface `#14171C`, elevated surface `#1B1F26`.
- Text: primary `#E7EAEE`, secondary `#9BA3AE`, muted `#5B636E`.
- Accent (actions, active): Casper red `#E4002B`; hover `#FF2445`.
- Positive `#3FB950` (supply APY, healthy HF), negative `#F85149` (borrow APY, HF<1.5 warning), warning `#D29922`.
- Borders: hairline `#262B33` (1px). Never rely on shadow for separation — use borders + spacing.

## Type
- UI/sans: **Inter** (or system-ui fallback), tight tracking on headings.
- **Numbers/data: a monospaced face (JetBrains Mono / IBM Plex Mono)** with `font-variant-numeric: tabular-nums` — every balance, price, APY, reserve, health factor is tabular so columns align. This is the single most important detail.
- Scale: 12/13/14/16/20/28. Body 14. Data tables 13 mono.

## Layout
- Left rail nav (Swap · Pools · Lending) or a top segmented control — pick one, keep it fixed.
- Max content width ~1100px, centered. Generous vertical rhythm (8px grid).
- Cards: `#14171C` surface, 1px `#262B33` border, 10px radius, 20px padding. No drop shadows.

## Components
- **Swap card**: token-in / token-out fields with token pickers, an invert button between them, price + price-impact line, slippage setting, a single full-width red CTA. Disabled state when no wallet/no node.
- **Pools table**: pair, reserves, your LP, actions (add/remove). Row hover = subtle `#1B1F26` fill, no lift.
- **Lending table**: asset, supply APY (green), borrow APY (red), utilization bar (thin, `#262B33` track + accent fill), wallet position, actions. A persistent **Health Factor** chip in the header when the user has a borrow (green ≥2, amber 1–2, red <1).
- **Wallet button**: top-right; shows truncated address + CSPR balance when connected; "Connect" otherwise.
- **No-node banner**: slim amber strip "No Casper node connected — read-only" when RPC is unreachable. App must never white-screen.

## Motion
- Transitions ≤150ms, ease-out, opacity/transform only. Numbers update without flashing. No entrance animations on data. Respect `prefers-reduced-motion`.

## Accessibility
- Contrast ≥ 4.5:1 for text. Focus rings visible (2px accent). All actions keyboard-reachable. APY/HF never conveyed by color alone — always a label/number too.

## Anti-goals
Gradients as decoration · glow · emoji in UI chrome · skeuomorphic coins · animated backgrounds · rounded-everything · centered marketing hero. This is a tool.
