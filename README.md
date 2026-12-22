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
- Devnet demo timings are 60 seconds to deposit, 30 seconds locked, and 120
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

For local development, install Rust, Solana CLI/SBF tools 1.18.26, Anchor CLI
0.30.1, and Node.js 20+. Anchor's IDL build needs the matching nightly for
span metadata:

```sh
rustup toolchain install nightly-2024-06-15 --profile minimal
npm install
RUSTUP_TOOLCHAIN=nightly-2024-06-15 anchor build
solana-keygen new # Create ~/.config/solana/id.json if you do not have one
RUSTUP_TOOLCHAIN=nightly-2024-06-15 anchor test -- --features local-testing
```

`anchor test` uses a local validator and mock six-decimal USDC. The integration
tests exercise a complete epoch cycle, below-minimum cancellation/refund,
early-exit penalty routing, duplicate scratch rejection, and deposit rejection
after the deposit phase. Tests wait for the configured development epoch
timers. The `local-testing` feature relaxes the upgrade-authority check only for
the local validator; never deploy an artifact built with that feature.

Devnet currently runs Agave 4.5.0 and requires SBPF v3. The 1.18.26 toolchain
is for local tests only; do not deploy its artifact. For devnet, install the
[Agave 4.5.0 CLI](https://github.com/anza-xyz/agave/releases/tag/v4.5.0) and
current stable Rust, then install and use its matching compiler:

```sh
rustup update stable
cargo +stable install cargo-build-sbf@4.5.0 --locked
cargo-build-sbf --arch v3 \
  --manifest-path programs/scratchpad/Cargo.toml \
  --sbf-out-dir target/deploy
```

The project intentionally does not depend on `anchor-spl`; token account
validation and classic SPL Token CPIs are implemented manually in the program.

## Live devnet demo

The deployed demo is devnet-only and uses a custom six-decimal **Test USDC**
mint with no real-world value. The mint authority is a program-derived address,
so the frontend faucet can mint 100 Test USDC per click without exposing an
operator key. The $1 / daily pool was initially seeded with 100 Test USDC; the
current visitor epoch retains the remaining 40 Test USDC from that seed. Other
pools are created for inspection but are not seeded.

**Live frontend:** [https://quantumchain-core.github.io/scratchpad/app/](https://quantumchain-core.github.io/scratchpad/app/)

GitHub Pages currently publishes the `main` branch root, so the static app is
served under `/app/`. The Pages Actions workflow uploads `app/` as a site-root
artifact if the repository Pages source is switched to **GitHub Actions** in
Settings → Pages.

| Resource | Address |
| --- | --- |
| Program | [2i3siASbj338jUHEbUfJbAXBxpVGLRKhbkNSjvFkhTHE](https://explorer.solana.com/address/2i3siASbj338jUHEbUfJbAXBxpVGLRKhbkNSjvFkhTHE?cluster=devnet) |
| Test USDC mint (6 decimals) | [AFcPwQQHBCEbieFsLNqUJczD1tBsbzZCGn9jC5WBtMe9](https://explorer.solana.com/address/AFcPwQQHBCEbieFsLNqUJczD1tBsbzZCGn9jC5WBtMe9?cluster=devnet) |
| Config | [EbZu5htxUKiJjV3fzPbCEw7gE9kETSneQkwqQF6c96uC](https://explorer.solana.com/address/EbZu5htxUKiJjV3fzPbCEw7gE9kETSneQkwqQF6c96uC?cluster=devnet) |
| Demo pool ($1 / daily) | [2YvU9iAmihtWS2wyxRsNjczAsBxfkK6iB79rdMG9CUL2](https://explorer.solana.com/address/2YvU9iAmihtWS2wyxRsNjczAsBxfkK6iB79rdMG9CUL2?cluster=devnet) |
| Epoch 0 (scripted walkthrough) | [AB6NsvbseN146iCpYwsde44LKp4pvteJZaR2GtFjvkFX](https://explorer.solana.com/address/AB6NsvbseN146iCpYwsde44LKp4pvteJZaR2GtFjvkFX?cluster=devnet) |
| Epoch 1 (empty epoch, cancelled by crank) | [AyajC5271EbthkwuZ8nJ2RSTLr2Xin5WVSNttBFxsfDf](https://explorer.solana.com/address/AyajC5271EbthkwuZ8nJ2RSTLr2Xin5WVSNttBFxsfDf?cluster=devnet) |
| Epoch 2 (current visitor demo) | [J8aVPZGwvnpJaQJot3DDipLHAcr5mEs3WWCBRkEYCerp](https://explorer.solana.com/address/J8aVPZGwvnpJaQJot3DDipLHAcr5mEs3WWCBRkEYCerp?cluster=devnet) |

Deployment transaction:
[3GfDnJk7YuyzG8LeGH6txa2J64G6atyFQkwy9QKeMVCsBkzK9LX3ZeA8Z2nGsHS1Eq96cYu2xn7AGqdMqUnGsTMv](https://explorer.solana.com/tx/3GfDnJk7YuyzG8LeGH6txa2J64G6atyFQkwy9QKeMVCsBkzK9LX3ZeA8Z2nGsHS1Eq96cYu2xn7AGqdMqUnGsTMv?cluster=devnet).

### Deploy and bootstrap (operator)

The fresh authority keypair is generated locally and stored under ignored
`target/`. Never commit or share its JSON file. Initialization verifies that
the signer matches the deployed program's upgrade authority; no deterministic
or public seeded authority is used. Use the Agave 4.5.0 CLI for deployment and
confirm `solana --version` reports 4.5.0.

```sh
# Use the Agave 4.5.0 CLI in PATH and include Cargo-installed tools.
export PATH="$HOME/.cargo/bin:$PATH"
solana --version # Must report 4.5.0
# For a new workspace only; never overwrite an existing deployment authority:
# solana-keygen new -o target/devnet-authority-live-2026-12-22.json
solana config set --url https://api.devnet.solana.com \
  --keypair target/devnet-authority-live-2026-12-22.json
solana config get # Confirm the RPC URL is api.devnet.solana.com
solana airdrop 2 --url https://api.devnet.solana.com
RUSTUP_TOOLCHAIN=nightly-2024-06-15 anchor build
cargo-build-sbf --arch v3 \
  --manifest-path programs/scratchpad/Cargo.toml \
  --sbf-out-dir target/deploy
solana program deploy target/deploy/scratchpad.so \
  --program-id target/deploy/scratchpad-keypair.json \
  --keypair target/devnet-authority-live-2026-12-22.json \
  --url https://api.devnet.solana.com --use-tpu-client
npm run bootstrap:devnet
```

The v3 build must be the final build before deployment; `anchor build` is run
here to generate the IDL, then the explicit v3 build is used for deployment.
The bootstrap creates a custom Test USDC mint, initializes global config,
creates all 20 pools with separate deposit/prize vaults, and seeds the first
demo epoch. The standard devnet airdrop may be rate-limited; retry later or use
a funded devnet wallet. Do not use mainnet RPC or funds.

### Scripted end-to-end verification

```sh
npm run demo:devnet
```

This uses an ignored local signer, requests 100 Test USDC from the on-chain
faucet, deposits two $1 units, closes and assigns the epoch, draws, scratches
both entries, and verifies withdrawal of principal plus prize. The verified
live run returned 62 Test USDC: 2 principal plus a 60 Test USDC prize. It runs
only once against a fresh epoch 0; the live epoch 0 has already been consumed.

### Try the demo with Phantom

1. Install Phantom and switch its network to **Devnet**.
2. Get a small amount of devnet SOL for transaction fees from the
   [Solana Devnet faucet](https://faucet.solana.com/). Faucet limits may apply.
3. Open the [live demo](https://quantumchain-core.github.io/scratchpad/app/) and
   connect Phantom. If GitHub Pages is unavailable, serve `app/` locally:

   ```sh
   python3 -m http.server 8080 --directory app
   ```

   Then open `http://localhost:8080/`.
4. Choose **$1 / Daily** and leave units at 2; the devnet minimum is two
   entries. Click **Get 100 Test USDC** and approve the transaction.
5. Click **Deposit units**. After the 60-second deposit timer, use **Advance
   pool** to close the deposit window and assign entries. Wait the 30-second
   lock, then advance the pool to draw and generate winners (advance again if
   needed).
6. Click **Scratch card**, then **Withdraw**. These tokens are test tokens only
   and cannot be redeemed or transferred to mainnet.

The deposit window is intentionally short. If it expires with no entries,
press **Advance pool** once to extend it, again after the extension to cancel
the empty epoch, and once more to open the next epoch.

### Scheduled demo crank

The `Devnet demo crank` GitHub Actions workflow checks the $1 / Daily pool
every five minutes and submits due permissionless lifecycle instructions in
order. It is bounded to 12 transactions per run and re-reads on-chain state
after each one. The workflow requires a separate, low-balance devnet-only
signer; never use the program upgrade authority or any mainnet key.
The script is pinned to crank wallet
`HZJu39FvK1c3bibth3GC9qgygkggsS7fiMrQfmXM1fvY` and refuses any other signer.

To enable automation, create a repository Actions secret named
`DEVNET_CRANK_KEYPAIR_JSON` containing the dedicated crank wallet's JSON
secret-key byte array. The operator can add it in
**Settings → Secrets and variables → Actions** or run
`gh secret set DEVNET_CRANK_KEYPAIR_JSON -R quantumchain-core/scratchpad < target/devnet-crank-wallet.json`
from a trusted local checkout. Do not paste the key into chat, workflow logs,
or source control. The local wallet file is ignored under `target/`; this
change does not upload it. The workflow skips with a warning until the secret
is configured and the wallet has enough devnet SOL for transaction fees and
account rent. A mismatched secret fails closed without signing.

GitHub Actions' five-minute schedule is slower than the deployed 60/30/120
second devnet windows. The crank can therefore advance a phase several minutes
late; it cannot guarantee a visitor will catch a complete cycle in real time.
The existing **Advance pool** button is the fastest visitor path. For a fully
scheduled demo, the smallest on-chain timing change would be a devnet-only
redeploy with substantially longer windows (for example 10-minute deposit,
5-minute lock, and 10-minute withdrawal). Do not change mainnet timing
constants to accommodate the demo.

## V1 boundaries

- Devnet uses the SlotHashes sysvar. Mainnet `draw` deliberately fails until
  Switchboard verification is integrated.
- Devnet `fund_prize(amount)` is the manual yield simulator and sponsor-funding
  path. Kamino, Marginfi, the 5% lending buffer, and the 10% treasury yield fee
  are not integrated; the contract includes a marked Kamino TODO.
- The frontend exposes Phantom connection, a 100-token devnet faucet, deposit,
  pool status, scratch, withdraw, refund, and a permissionless epoch-advance
  button. Pool initialization is performed by the bootstrap script.
- This software is unaudited and is not suitable for mainnet funds.
