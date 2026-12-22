# Scratchpad: Product and Contract Structure

## Product

Scratchpad is a no-loss USDC prize-savings dApp on Solana. Users deposit
fixed-value units into one of 20 independent pools: five tiers ($1, $5, $10,
$20, and $100) multiplied by four lock periods (daily, weekly, monthly, and
yearly). Every deposited unit earns one entry. Principal is held separately
from prize funds; prizes are funded by yield or voluntary sponsors.

The program uses the classic SPL Token program and manual token CPI calls.
The development build uses slot hashes for draw randomness and a shortened
epoch schedule. Mainnet randomness is intended to use Switchboard, and yield
is intended to use Kamino USDC lending first, then a 60/40 Kamino/Marginfi
split. These integrations are not part of v1.

## Pool and epoch accounts

- `State`, PDA seeds `["state"]`: configured authority and USDC mint. On
  deployment, initialization verifies the signer's authority against the
  program's upgrade authority; there is no hardcoded devnet key.
- `Pool`, PDA seeds `["pool", tier, lock_type]`: tier and lock identifiers,
  active epoch number, prize balance, deposit/prize token vault addresses,
  active position registry count, and rollover cursor.
- `Epoch`, PDA seeds `["epoch", pool, epoch_number]`: phase, time boundaries,
  entry and unique-wallet totals, principal total, prize snapshot, random seed,
  and rollover progress.
- `UserPosition`, PDA seeds `["position", user, pool]`: active units, winnings,
  and position-registry location.
- `UserEpoch`, PDA seeds `["user_epoch", user, epoch]`: contiguous entry start,
  units, scratch/refund flags, and prize won.
- Registry pages hold a bounded set of position owners. Permissionless batch
  rollover uses these pages to process an unbounded total population over
  multiple transactions. The next epoch remains unavailable for deposits and
  drawing until all registered positions have been processed.

The selected rollover implementation adds registry pages and a permissionless
`rollover_batch` crank, because Solana programs cannot enumerate an unbounded
set of user accounts in one transaction. Each batch creates the next epoch's
`UserEpoch` records and assigns contiguous entry ranges. The next epoch's
deposit clock starts only when rollover finishes. Zero-unit positions are not
rolled forward. Full withdrawal and refund remove a position from the registry
with swap-remove, updating the moved position's page and slot. The next
epoch's unique-wallet counter is initialized from rolled active positions, so
an additional deposit by a rolled user does not count that wallet twice.

`create_pool` receives the two classic SPL token vault accounts from its
caller. It verifies both accounts use the configured USDC mint and the Pool
PDA as token authority, then stores their addresses. Later instructions require
the stored vault addresses and recheck token mint and authority.

## Epoch lifecycle

| Phase | Value | Behavior |
|---|---:|---|
| DEPOSIT | 0 | Deposits accepted until the deposit deadline |
| EXTENDED | 1 | One 50% deposit-window extension |
| LOCKED | 2 | Deposits stop; early withdrawal has a 10% penalty |
| DRAWN | 3 | Draw randomness and prize amount are fixed |
| WITHDRAW | 4 | Free principal and winnings withdrawal |
| CANCELLED | 5 | Principal refunds remain claimable without expiry |
| CLOSED | 6 | Withdrawal period ended; next epoch rollover starts |

Devnet epochs use 60-second deposit, 30-second lock, and 120-second withdrawal
windows. Mainnet durations are:

| Lock | Deposit | Lock | Withdrawal |
|---|---:|---:|---:|
| Daily | 6 hours | 1 day | 6 hours |
| Weekly | 2 days | 7 days | 1 day |
| Monthly | 7 days | 30 days | 3 days |
| Yearly | 30 days | 365 days | 14 days |

An epoch requires at least 20 entries and 10 unique wallets (2 entries and 1
wallet in the development build). If the minimum is not met, a permissionless
crank extends the window once by 50%; if it is still short, the epoch is cancelled. Cancelled principal remains
available for full refund, and its unspent prize balance stays in the pool for
a later epoch. `draw` sets phase DRAWN and starts the withdrawal deadline from
the actual draw time; scratch and free withdrawal are allowed in DRAWN and
WITHDRAW without a separate transition crank.

## Deposits, yield, and prizes

Each unit costs its tier in USDC, using six token decimals. A 5% liquid-buffer
target is reserved for yield strategy design; v1 does not invest funds.
`fund_prize(amount)` accepts sponsor USDC into the prize vault. Devnet yield
simulation uses the same instruction. The planned protocol yield split is 10%
to treasury and 90% to prizes; a marked TODO documents the future Kamino
integration.

The number of winners is the greater of six or 10% of entries, capped by the
entry count. Unique entries are selected by hashing the draw seed and a nonce,
then taking modulo total entries and skipping duplicates. One grand winner
receives 25% of the prize allocation, the next 20% of winners share 35%, and
remaining winners share 40%. Individual claims are recorded on the user's
position; all payments are bounded by the prize vault balance.

Principal is transferred between the user's token account and the deposit
vault. Prize payouts only use the prize vault. The explicit early-exit
exception is a 10% principal penalty transferred from the deposit vault to the
prize vault in LOCKED; users who complete the lock retain all principal.
Withdrawals during the withdrawal window are free. Cancelled epochs refund
100%.

At draw, the epoch snapshots the current free `pool.prize_balance` and moves
that amount into reserved prize accounting. Scratch records claims on the
epoch and user position. At `close_epoch`, unclaimed allocations and integer
rounding dust return to the free prize balance; claimed but unwithdrawn
winnings remain reserved.

## Randomness and security

Devnet draws use the SlotHashes sysvar. Mainnet draws are intended to use
Switchboard verifiable randomness. Vault token accounts must match the
configured USDC mint and be owned by the Pool PDA. Pool-signed token CPIs use
the pool's tier and lock seeds. Amount calculations use checked arithmetic.
The devnet program was initialized with its deployment upgrade authority.
Never use that authority as a crank signer or expose it to automation; scheduled
cranking must use a separate, low-balance devnet-only wallet.

## Instructions

- `initialize(usdc_mint)` — initialize global state; the signer must be the
  deployed program's upgrade authority (except in local-testing builds).
- `create_pool(tier, lock_type)` — create pool vaults and epoch zero.
- `deposit(units)` — deposit exact tier-priced USDC in the deposit phase.
- `close_deposit_window()` — permissionless minimum check / extension crank.
- `draw()` — permissionless draw after the lock deadline.
- `assign_entries_batch()` — permissionless bounded assignment of contiguous
  entry ranges before drawing.
- `select_winners_batch()` — permissionless bounded winner generation after
  draw, avoiding unbounded work in one Solana transaction. Selection may
  continue during WITHDRAW if a user withdraws before it completes.
- `scratch()` — once per user and epoch; record any prize won.
- `withdraw()` — withdraw during the withdrawal window or exit the lock with
  the 10% principal penalty.
- `claim_refund()` — claim full principal from a cancelled epoch, with no
  expiry.
- `fund_prize(amount)` — sponsor prize funding.
- `close_epoch()` — close after the withdrawal window and create the next
  epoch, only after all winners have been generated.
- `rollover_batch()` — permissionless bounded processing of registered
  positions into the next epoch.

## Frontend

`app/index.html` is a single static GitHub Pages-compatible page using the
Solana web3.js CDN and Phantom wallet provider. It provides wallet connection,
tier/lock selection, unit deposits, pool phase/entry/prize/countdown state,
scratch reveal, withdrawal, and cancelled-epoch refunds.

## Known v1 boundaries

- No Kamino, Marginfi, treasury yield routing, or Switchboard CPI is included.
- Mainnet authority and timing configuration require a reviewed deployment
  build; the development build is not suitable for mainnet.
- Prize draw execution and registry rollover require permissionless cranks.
