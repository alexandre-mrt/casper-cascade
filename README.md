# Cascade

A full-stack DeFi protocol on the [Casper Network](https://casper.network) (Casper 2.0 "Condor"), built with the [Odra](https://odra.dev) framework. Cascade combines a constant-product **AMM/DEX** and an over-collateralized **lending money market** into one composable system, with a TypeScript SDK and a React frontend.

> **Status:** reference implementation, tested end-to-end on the Odra in-memory VM. Unaudited — not for production/mainnet use.

## What's inside

| Layer | Package | Description |
|---|---|---|
| Contracts | `contracts/` | Rust/WASM smart contracts (Odra 2.9.0) |
| SDK | `sdk/` | TypeScript client over `casper-js-sdk` v5 |
| App | `app/` | React + Vite frontend (Swap / Pools / Lending) |
| Site | `web/` | Marketing landing page (Vite + vanilla TS) |

### Protocol

**AMM (Uniswap-v2 style)**
- `Pair` — constant-product `x·y=k` pool with a 0.3% swap fee, a CEP-18 LP token (composed from Odra's CEP-18 module), a permanently-locked minimum liquidity, a k-invariant assertion on every swap, and cumulative price accumulators (TWAP source). Reentrancy-guarded.
- `Factory` — registry of pairs keyed by the sorted token pair, with an on-chain integrity check that each registered pair actually wraps the claimed tokens. Owner-gated.
- `Router` — user entry point: ratio-preserving `add`/`remove_liquidity`, multi-hop `swap_exact_in` / `swap_exact_out`, with min-output slippage and deadline enforcement.

**Lending (Compound/Aave style)**
- `Market` — single-asset money market: interest-bearing supply shares, index-based borrow accrual, a utilization "kink" interest-rate model, and a reserve factor. All rates in RAY (1e27) fixed-point.
- `PriceOracle` — owner-set manual prices (the deterministic default) plus an AMM-TWAP adapter; reverts on missing/zero/stale reads.
- `LendingPool` — the risk engine: a thin market registry plus cross-market account liquidity, health-factor gating on borrow/withdraw (routed on-behalf so direct market calls can't bypass it), and close-factor-capped liquidations with a liquidation bonus.

**Shared (`common`)** — checked `U256`/`U512` fixed-point math (`mul_div`, `mul_div_up`, integer `sqrt`, WAD/RAY helpers, canonical `get_amount_out`/`get_amount_in`), a shared error catalogue, and composable guard modules (`Ownable`, `Pauseable`, `ReentrancyGuard`).

## Tech stack

- **Rust** + **Odra 2.9.0**, `casper-types` 6.1, `casper-contract` 5.1, `odra-modules` 2.9.0 (CEP-18, access control).
- **TypeScript** + `casper-js-sdk` 5.0.12, built with **bun** and **Biome**.
- **React 18** + **Vite 6** frontend.
- Target: Casper 2.x (`casper-node` v2.2.2). Money math is integer-only (motes / U256 / WAD / RAY) — no floating point anywhere on-chain.

## Quick start

Prerequisites: Rust (with the `wasm32-unknown-unknown` target on the pinned toolchain), [`cargo-odra`](https://odra.dev), `wabt` + `binaryen` (for `wasm-strip`/`wasm-opt`), and [`bun`](https://bun.sh).

### Contracts

```bash
cd contracts
cargo odra test          # run the full suite on the Odra in-memory VM
cargo odra build         # compile every contract to optimized WASM (-> contracts/wasm/)
```

170 tests cover AMM liquidity/swap math and the k-invariant, a live reentrancy-attack scenario, interest accrual over simulated time, the utilization rate model at and above the kink, health-factor gating, liquidation math, and a full end-to-end integration test (an AMM swap moving the TWAP oracle to push a lending position below a health factor of 1 and enable its liquidation).

### SDK

```bash
cd sdk
bun install
bun run typecheck
bun test
```

### Frontend

```bash
cd app
bun install
bun run dev              # http://localhost:5173
bun run build            # production build
```

Configure the node endpoint and deployed contract addresses via `VITE_` environment variables (see `app/src/config.ts`). With no node configured the app runs read-only against a demo dataset and shows a "no node connected" banner — it never white-screens.

## Repository layout

```
contracts/          Odra workspace
  common/           shared math, errors, guards
  mock_token/       CEP-18 token (open mint, local/test only)
  amm/              pair, factory, router
  lending/          oracle, market, pool (risk engine)
sdk/                TypeScript client (casper-js-sdk v5)
app/                React + Vite frontend (dashboard)
web/                marketing landing page (Vite + vanilla TS)
DESIGN.md           frontend design system
SECURITY.md         trust model, security notes, known limitations
```

## Security

See [`SECURITY.md`](./SECURITY.md) for the trust model, the security properties the contracts enforce (reentrancy guards, access control, checked math, k-invariant, health-factor gating, slippage/deadline), and the known limitations of this reference implementation.

**This code is unaudited.** The `mock_token` has an unrestricted public `mint` and exists only for local testing — it must never be deployed to a public network.

## License

[MIT](./LICENSE)
