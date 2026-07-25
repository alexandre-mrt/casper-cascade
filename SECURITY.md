# Security

Cascade is a **reference implementation**. It is thoroughly unit- and integration-tested on the Odra in-memory VM, but it has **not been audited** and must not be used to custody real value.

## Trust model

- **Admin / owner.** `Factory`, `PriceOracle`, `Market`, and `LendingPool` are owner-gated (Odra `Ownable`). The owner can register markets/pairs, set oracle prices and TWAP sources, tune interest-rate and liquidation parameters, and pause the protocol. The owner **cannot** directly transfer or mint user funds — there is no backdoor that drains balances. A production deployment should place ownership behind a multisig or governance contract.
- **Users** supply/withdraw/borrow/repay and provide liquidity. Positions are always the user's own; the `LendingPool` routes borrow/withdraw "on behalf" purely to enforce health checks — it never takes custody of positions.
- **Liquidators** are permissionless; anyone may liquidate a position whose health factor has fallen below 1.
- **Oracle.** Prices are trusted inputs. The default path is an owner-set manual price. The optional AMM-TWAP adapter derives a price from a single Cascade `Pair` and is therefore only as manipulation-resistant as that pool's depth (see limitations).

## Properties enforced

- **Reentrancy.** All state-mutating entry points that make external CEP-18 calls (swap, add/remove liquidity, supply/withdraw/borrow/repay, liquidate) use a `ReentrancyGuard` and follow checks-effects-interactions. A live reentrancy-attack test (a malicious token re-entering during a payout) is part of the suite.
- **Access control.** Administrative functions assert ownership; a bound `Market` rejects direct `borrow`/`withdraw` so health gating cannot be bypassed.
- **Pausability.** A global pause halts user mutations (withdraw/repay stay open so users can always de-risk).
- **Integer safety.** All arithmetic is checked `U256`/`U512`; products go through a `U512` intermediate (no early truncation). Rounding is always chosen in the protocol's favor (`mul_div` vs `mul_div_up` per call site).
- **AMM invariant.** Every swap asserts the constant product `reserve0·reserve1` is non-decreasing after the 0.3% fee (`Error::KInvariantViolated` otherwise). The first liquidity mint locks a minimum liquidity to defend the empty-pool share price.
- **Empty-market share price.** Mirroring the AMM pair, the first `Market` supply permanently locks `MINIMUM_SHARES` dead shares at the market's own address, and `supply` takes a `min_shares_out` slippage bound (`Error::InsufficientOutput`) — the classic first-depositor share-inflation/donation attack is neutralized and provably unprofitable (tested).
- **Risk engine.** Borrow/withdraw are gated on the hypothetical post-action health factor (`Error::InsufficientCollateral` if it would fall below 1). Liquidations require health factor < 1 (`Error::HealthyPosition` otherwise), are capped by a close factor, and seize collateral valued at the repaid debt plus a liquidation bonus, with rounding in the liquidator-safe direction.
- **Liquidation-safe valuation under oracle outages.** A collateral-only leg whose price becomes unavailable is valued at zero (the conservative direction), so a missing price can never make an insolvent account unliquidatable. Debt legs must stay priced: an unpriced debt reverts `Error::PriceUnavailable` rather than ever under-counting debt (operational invariant: never unset the price of a borrow-enabled asset).
- **Slippage & deadlines.** Every router path enforces a minimum output (`Error::InsufficientOutput`) and a deadline (`Error::Expired`).
- **Fixed-point scaling.** Token amounts are `U256`; interest indices and rates are RAY (1e27); oracle prices and health factors are WAD (1e18). The pool's value math pins the WAD/RAY convention with an explicit test.

## Known limitations

These are deliberate scope choices for a reference implementation, not oversights:

1. **`mock_token` has an unrestricted public `mint`.** It exists only to seed local/test assets and **must never be deployed to a public network**. Use a real, mint-restricted CEP-18 in production.
2. **Single-pool TWAP oracle.** The AMM-TWAP adapter reads one Cascade `Pair`; a well-capitalized actor could move a shallow pool. Production systems should use a robust external oracle (e.g. a Casper-native price feed) or deep, multi-source TWAPs. The manual-price path is the tested default.
3. **On-chain contract deployment.** Casper installs WASM via a session/transaction rather than an in-contract `new`, so the `Factory` is a *registry* of externally-deployed pairs (with an on-chain integrity check) rather than a deployer.
4. **Unaudited.** No third-party security review has been performed.

## Reporting

This is a personal reference project. Open a GitHub issue for anything you find.
