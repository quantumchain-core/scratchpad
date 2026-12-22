# Scratchpad

Scratchpad is an Anchor-based Solana USDC prize-savings dApp. Users deposit
fixed-value units into one of 20 independent tier/lock pools. Principal stays
in a dedicated deposit vault; prize payouts use a separate prize vault. Users
who complete a lock can withdraw all principal. The explicit early-exit
exception is a 10% principal penalty to the prize vault while an epoch is
LOCKED.

The Anchor program is in [`programs/scratchpad/src/lib.rs`](programs/scratchpad/src/lib.rs).
The static Phantom frontend is [`app/index.html`](app/index.html); there is no
frontend build step. Product and account design is documented in
[`STRUCTURE.md`](STRUCTURE.md).

## Pools and epochs

- Tiers: $1, $5, $10, $20, and $100 per unit.
- Locks: daily, weekly, monthly, and yearly.
- Each pool has its own USDC deposit and prize token accounts.
- Each unit creates one entry; deposits from one user are assigned a
  contiguous entry range when the deposit window closes.
- Development timings are 120 seconds to deposit, 180 seconds locked, and 120
  seconds to withdraw. Mainnet timing constants are documented in
  [`STRUCTURE.md`](STRUCTURE.md).
- Minimum epoch size is 2 entries and 1 unique wallet in the development
  build; mainnet constants are 20 entries and 10 unique wallets.
- A below-minimum epoch gets one 50% extension, then is cancelled. Refunds are
  claimable without expiry.
- Positions automatically roll into the next successful epoch. A permissionless
  bounded crank processes registry pages; the next deposit timer starts only
  after rollover is complete.
- Prize draws snapshot free prize funds. Scratch claims are tracked separately
  from free pool funds; unclaimed allocation and rounding dust return to the
  pool when the epoch closes.

## Toolchain and tests

Install Rust, Solana CLI/SBF tools (1.18.26), Anchor CLI 0.30.1, and Node.js
20+ first. Anchor's IDL build needs the matching nightly for span metadata:

```sh
rustup toolchain install nightly-2024-06-15 --profile minimal
npm install
RUSTUP_TOOLCHAIN=nightly-2024-06-15 anchor build
solana-keygen new # Create ~/.config/solana/id.json if you do not have one
RUSTUP_TOOLCHAIN=nightly-2024-06-15 anchor test
```

`anchor test` uses a local validator and mock six-decimal USDC. The integration
tests exercise a complete epoch cycle, below-minimum cancellation/refund,
early-exit penalty routing, duplicate scratch rejection, and deposit rejection
after the deposit phase. Tests wait for the configured development epoch
timers.

The project intentionally does not depend on `anchor-spl`; token account
validation and classic SPL Token CPIs are implemented manually in the program.

## Deploy and bootstrap on devnet

This v1 build is for devnet only. Its development authority is a deterministic
test key (`4zvwRjXUKGfvwnParsHAS3HuSVzV5cA4McphgmoCtajS`); its seed is public by
design. Do not use it to secure valuable assets. Mainnet requires a multisig
authority, Switchboard randomness, an audited mainnet build, and the yield
integrations described below.

1. Configure a funded deployer wallet and devnet:

   ```sh
   solana config set --url https://api.devnet.solana.com
   solana airdrop 2
   ```

2. Ensure `target/deploy/scratchpad-keypair.json` exists. If it does not, create
   one, sync the program address, and rebuild:

   ```sh
   solana-keygen new -o target/deploy/scratchpad-keypair.json
   anchor keys sync
   anchor build
   ```

   After syncing, use the resulting program address in the frontend URL below.

3. Deploy the program:

   ```sh
   anchor deploy --provider.cluster devnet
   ```

4. Bootstrap global state and all 20 pools. The script creates separate
   caller-funded classic SPL token vault accounts owned by each Pool PDA. It
   uses the devnet USDC mint by default; override it only if the program was
   initialized for a different six-decimal mint:

   ```sh
   npm run bootstrap:devnet
   # Optional:
   USDC_MINT=<six-decimal-devnet-mint> npm run bootstrap:devnet
   ```

5. Serve the static page locally:

   ```sh
   python3 -m http.server 8080
   ```

   Open `http://localhost:8080/app/` in a browser with Phantom set to Devnet.
   If the program address or mint differs from the defaults, pass them as URL
   parameters:

   ```text
   http://localhost:8080/app/?programId=<deployed-program-id>&mint=<usdc-mint>
   ```

   For GitHub Pages, publish the repository and visit
   `https://<owner>.github.io/<repository>/app/` with the same optional
   parameters. Users need an account for the configured USDC mint and enough
   USDC to deposit.

## V1 boundaries

- Devnet uses the SlotHashes sysvar. Mainnet `draw` deliberately fails until
  Switchboard verification is integrated.
- Devnet `fund_prize(amount)` is the manual yield simulator and sponsor-funding
  path. Kamino, Marginfi, the 5% lending buffer, and the 10% treasury yield fee
  are not integrated; the contract includes a marked Kamino TODO.
- The frontend exposes deposit, pool status, scratch, withdraw, refund, and a
  permissionless epoch-advance button. Pool initialization is performed by
  the bootstrap script.
- This software is unaudited and is not suitable for mainnet funds.
