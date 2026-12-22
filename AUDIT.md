# Scratchpad audit map

Static source map for the current checkout. This is not a formal audit or a
test result. Line numbers refer to the current source files, using 1-based
numbering. The on-chain implementation is
[`programs/scratchpad/src/lib.rs`](programs/scratchpad/src/lib.rs); the UI is
[`app/index.html`](app/index.html). No code was changed to produce this map.

## Conventions and phases

Amounts are SPL-token base units: six decimals, so `1 USDC = 1_000_000`.
Supported pool tiers are 1, 5, 10, 20, and 100 USDC per unit. `devnet` builds
use a minimum of 2 entries / 1 wallet and 60/30/120-second deposit/lock/
withdrawal durations; non-devnet builds use a minimum of 20 entries / 10
wallets and the production durations. See `lib.rs:18-39, 1871-1903`.

| Phase value | Name | Meaning |
|---:|---|---|
| 0 | DEPOSIT | Deposits accepted until `deposit_end` |
| 1 | EXTENDED | One additional deposit window |
| 2 | LOCKED | Deposits stop; early exit can incur a penalty |
| 3 | DRAWN | Draw snapshot exists; scratch and timed withdrawal are allowed |
| 4 | WITHDRAW | Set by the first normal withdrawal; withdrawals continue |
| 5 | CANCELLED | Full principal refunds are available |
| 6 | CLOSED | Normal epoch ended; positions may roll over |

`Signer` below means an actual transaction signer, not an instruction
authorization label. Lifecycle crank instructions accept any signer; there is
no crank allowlist in the program.

## Function map: on-chain instructions

Accounts are shown as `R` (read) and `W` (written); Anchor `init`/`init_if_needed`
accounts are writes and charge their declared payer. The account-context ranges
also contain the PDA, address, signer, and token-program constraints.

| Instruction / lines | Caller and phase/deadline | Accounts read / written | Transfers and signer | State changes (before → after) |
|---|---|---|---|---|
| `initialize` `45-63`; context `1354-1365` | Only the deployed upgrade authority signer, except a `local-testing` build bypasses that check. State must not already exist. | R: `program_data`, `usdc_mint`; W/init: `state`; payer: `authority`. | No token transfer. Anchor creates `state` through System Program; `authority` pays rent. | `State` absent → `authority=signer`, `usdc_mint=argument`, `bump=PDA bump`. Mint must be initialized classic SPL Token with 6 decimals. |
| `faucet` `65-94`; context `1367-1385` | Anyone with an `owner` signer; only when compiled with feature `devnet`. No epoch phase. | R: `state`, mint; W: mint supply and `user_tokens`; PDA signer: `mint_authority`; token program fixed to classic SPL Token. | `MintTo(100_000_000)`; mint authority is the program-derived `mint_authority` PDA. | Mint supply and recipient token amount each increase by 100 Test USDC. No program ledger field changes. There is no per-wallet or per-period faucet limit. |
| `create_pool(tier, lock_type)` `96-177`; context `1387-1410` | Only `state.authority` signer. New pool/epoch-0 PDAs; valid tier and lock type. | R: `state`, mint, caller-supplied vault token accounts; W/init: `pool`, epoch 0; payer: `authority`. | No token transfer. Deposit and prize vaults must already be classic token accounts for the configured mint, owned by the pool PDA, and distinct. Deposit vault must have zero balance. | Initializes pool counters, vault addresses and registry count; records existing prize-vault balance as `pool.prize_balance`. Initializes epoch 0 in DEPOSIT with deadlines and zero counters. |
| `deposit(units)` `179-359`; context `1412-1460` | Position owner signer; `units>0`; phase DEPOSIT/EXTENDED, before `deposit_end`, rollover complete, entries not assigned. | R: `state`, pool, epoch, token accounts; W: pool, epoch, position, user epoch, registry page, deposit vault, user token account. Owner pays for initialized PDAs. | `user_tokens → deposit_vault`, `tier_amount(pool.tier) × units`; owner signs the SPL transfer. | Adds units and principal to position/user epoch/epoch/pool; adds one unique wallet if this user epoch previously had zero units; adds a registry owner and increments `registry_count` only for a newly registered position. Registration preserves any winnings already recorded on an unregistered position (`register_position`, `1825-1842`). |
| `close_deposit_window` `361-399`; context `1462-1470` | Anyone with `crank` signer; DEPOSIT/EXTENDED, rollover complete, `now >= deposit_end`. | R: pool lock type; W: epoch. `pool` is marked writable in the context but its data is not changed here. | No token transfer. | If minimum met: phase → LOCKED, sets lock/withdraw deadlines, resets assignment counters. If first under-minimum DEPOSIT: phase → EXTENDED, sets new deadline to `now + deposit_duration/2`, marks extension used. Otherwise phase → CANCELLED. |
| `assign_entries_batch(page_index)` `401-475`; context `1472-1481` | Anyone with `crank` signer; phase LOCKED and entries not already assigned. | R: pool, registry page and listed user epochs; W: epoch, listed user epochs, registry page account is writable in context. | No token transfer. | Each user epoch gets `entry_start=epoch.assigned_entries`, `entry_assigned=true`; assigned entries increase by that user's units. Cursor advances by page owner count. On final page, requires `assigned_entries == total_entries`, then marks entries assigned. |
| `draw` `477-529`; context `1483-1498` | Anyone with `crank` signer; phase LOCKED, entries assigned, `now >= lock_end`, `total_entries>0`. | R: state, prize vault, SlotHashes; W: pool and epoch. | No token transfer. | Requires actual prize-vault balance ≥ `pool.prize_balance + pool.reserved_prizes`. Derives random seed, winner count; snapshots free `prize_balance` to `epoch.prize_amount`, zeroes free balance, increments reserved balance, sets withdrawal deadline and phase DRAWN. Non-devnet build returns `SwitchboardUnavailable`. |
| `select_winners_batch` `531-617`; context `1500-1507` | Anyone with writable `cranker` signer; phase DRAWN/WITHDRAW and winners incomplete. Up to 20 remaining accounts per call. | R: epoch and existing winner PDAs; W: epoch, new winner PDAs; cranker pays rent. | No token transfer. System Program creates winner accounts, paid by cranker; program PDA signs allocate/assign. | For each nonce, derives a candidate ticket, skips already-existing winner PDAs, creates a winner with rank/reward, increments `winners_generated` for new winners and `winner_nonce` per processed candidate. |
| `scratch` `619-713`; context `1509-1520` | User/position owner signer; phase DRAWN/WITHDRAW; all winners generated; user epoch assigned and not fully scratched. | R: winner PDAs; W: epoch, position, user epoch. Pool is writable in context but no pool field changes here. | No token transfer. | For each entry, a matching winner adds its reward to `user_epoch.prize_won`, `position.winnings`, and `epoch.prize_claimed`. Advances scratch cursor and sets `scratched=true` when all units are processed. No `withdraw_end` time check is made by this instruction. |
| `withdraw` `715-854`; context `1522-1555` | Position owner signer. Early path: phase LOCKED and entries assigned. Normal path: phase DRAWN/WITHDRAW, `now >= lock_end` and `now <= withdraw_end`. | R: state, pool tier, epoch, position, vaults/token account; W: pool, epoch, position, token accounts and, when removing, registry pages/moved position. | Normal principal: `deposit_vault → user_tokens`, `tier_amount × position.units`. Early principal split: `deposit_vault → user_tokens` receives principal minus penalty; `deposit_vault → prize_vault` receives `principal/10`. Prize: `prize_vault → user_tokens`, `position.winnings`. Pool PDA signs all outgoing transfers; owner signer authorizes the instruction. | Normal path sets phase WITHDRAW. Both paths subtract full principal from pool/epoch totals, zero position units and remove a registered zero-unit position. Early path adds penalty to free `pool.prize_balance` and deliberately does not pay/clear winnings. Normal path subtracts winnings from `reserved_prizes` and clears winnings. |
| `claim_refund` `856-935`; context `1557-1589` | Position owner signer; referenced epoch phase CANCELLED; refund not already claimed. No expiry. | R: state, pool, cancelled epoch, position/user epoch, vault/token account; W: pool, epoch, position, user epoch, token accounts and registry pages if removing. | `deposit_vault → user_tokens`, `tier_amount × user_epoch.units`; pool PDA signs. | Subtracts amount from `pool.total_principal` and `epoch.total_principal`, sets `refund_claimed=true`, zeroes/removes position when the cancellation/rollover condition applies. |
| `fund_prize(amount)` `937-963`; context `1591-1611` | Anyone with `funder` signer and sufficient tokens; `amount>0`. No phase check. | R: state, funder token account, prize vault; W: pool and prize vault. Epoch is constrained to current epoch and marked mutable, but not changed by the handler. | `funder_tokens → prize_vault`, exact `amount`; funder signs. | Adds amount to free `pool.prize_balance`. |
| `close_epoch(next_epoch_number)` `965-1068`; context `1613-1625` | Anyone with writable `cranker` signer; new next-epoch PDA. CANCELLED source can close immediately under its cursor condition. DRAWN/WITHDRAW source requires `now >= withdraw_end` and all winners generated. | R/W: pool, source epoch, next epoch; payer: cranker; System Program creates next epoch. | No token transfer. Anchor creates next epoch; cranker pays rent. | Returns `source.prize_amount - source.prize_claimed` from reserved to free accounting; normal source becomes CLOSED. Initializes next epoch, advances `pool.current_epoch`; deposit deadlines are zero until nonempty rollover completes. Source rollover cursor resets and completion reflects whether registry is empty. |
| `rollover_batch(source_epoch_number, page_index)` `1070-1347`; context `1627-1639` | Anyone with writable `cranker` signer; source is immediately prior epoch, phase CLOSED/CANCELLED, rollover incomplete. | R/W: pool, source/next epochs, registry page; remaining position and new user-epoch accounts. Cranker pays rent for created user epochs. | No token transfer. System Program creates next-epoch UserEpoch accounts; cranker pays rent. | Normal: copies each active position's units into next-epoch user epoch, advances next epoch entry/principal/wallet counters and source cursor. Cancelled: clears last position units/registration and pops registry owner, decrementing pool registry count. On completion marks both epochs complete and starts next deposit/lock/withdraw deadlines. |

`state`, `pool`, `epoch`, `position`, `user_epoch`, `registry`, and `winner`
PDAs use the seeds validated in their corresponding account contexts. The
context declarations (`lib.rs:1354-1639`) are part of the authorization and
account-substitution checks above.

## Function map: Rust helpers

| Helper / lines | Effect and checks |
|---|---|
| `kamino_yield_integration_todo` `1349-1352` | Dead-code TODO returning `YieldIntegrationUnavailable`; no transfer or state change. |
| `register_position` `1825-1842` | Registers/re-registers a position, resetting winnings only for a zeroed new account and preserving existing unpaid winnings. |
| `require_winners_complete` `1845-1850` | Rejects epoch closure until generated winners equal the recorded winner count. |
| `require_winner_selection_open` `1853-1858` | Allows bounded winner generation during DRAWN or WITHDRAW, so a withdrawal cannot strand incomplete selection. |
| `valid_tier` `1861-1863` | Whitelist: tiers 1/5/10/20/100. |
| `tier_amount` `1865-1869` | Validates tier and computes `tier × 10^6` with checked multiplication. |
| `deposit_duration` `1871-1885` | Validates lock type; returns 60 seconds with `devnet`, otherwise lock-specific production deposit duration. |
| `epoch_durations` `1888-1903` | Validates lock type; returns devnet `(60,30,120)` or production `(deposit,lock,withdraw)` tuple. |
| `winner_count` `1906-1908` | `min(entries, max(6, floor(entries/10)))`. |
| `winner_reward` `1910-1950` | Computes rank rewards: 25% grand, 35% medium pool, 40% small pool. Uses checked arithmetic and integer division; division dust is not assigned. |
| `validate_mint` `1952-1964` | Requires classic SPL Token owner, 82-byte initialized mint layout, and six decimals. It does not identify an issuer/official USDC mint. |
| `validate_upgrade_authority` `1966-2009` | Validates ProgramData PDA/owner/upgradeable-loader state and authority key. `local-testing` returns success without validation. |
| `validate_mint_authority` `2011-2029` | Parses SPL mint authority option/key and requires the supplied PDA. Its callers first call `validate_mint`. |
| `validate_token_account` `2031-2064` | Requires classic Token Program owner, 165-byte initialized account, specified mint and token authority; returns amount. |
| `transfer_user_tokens` `2066-2095` | Classic SPL Token `Transfer` CPI; source authority must sign. |
| `mint_tokens` `2097-2127` | Classic SPL Token `MintTo` CPI signed by supplied PDA seeds. |
| `transfer_pool_tokens` `2130-2160` | Classic SPL Token `Transfer` CPI signed by pool PDA seeds. |
| `latest_slot_hash` `2163-2180` | Checks canonical SlotHashes key, minimum data length and nonzero count; reads bytes 16-47 as seed. **Does not explicitly check the account owner.** |
| `remove_from_registry` `2182-2305` | Checks indices, expected page PDAs, page owner and owner slot; swap-removes and decrements registry count, updating moved position. |
| `read_registry_page` `2307-2316` | Requires program ownership and deserializes registry page. PDA checks are performed by its caller. |
| `write_registry_page` `2318-2322` | Serializes page data; no standalone owner/PDA check, used after caller validation. |
| `update_moved_position` `2324-2347` | Validates moved position PDA, owner and pool; updates registry page/slot. |
| `create_program_account` `2349-2386` | Requires system-owned empty target, tops up rent, then System Program allocate/assign CPIs signed by caller seeds. Target-PDA validation is performed by calling instructions. |

### Account field map

| Account / lines | Fields |
|---|---|
| `State` `1643-1647` | `authority`, `usdc_mint`, `bump`. |
| `Pool` `1651-1664` | `tier`, `lock_type`, `current_epoch`, `prize_balance`, `reserved_prizes`, `total_principal`, `deposit_vault`, `prize_vault`, `registry_count`, `bump`. |
| `Epoch` `1666-1690` | Pool/epoch identity; phase/deadlines; entry/wallet/principal totals; prize snapshot/random seed; assignment/rollover cursors and flags; winner counters; prize claimed. |
| `UserPosition` `1693-1703` | Owner/pool, active units, winnings, registry page/slot, registered flag, bump. |
| `UserEpoch` `1706-1721` | User/epoch, entry range and units, scratch cursor/flags, prize won, refund flag, bump. |
| `RegistryPage` `1724-1734` | Pool, page index, bounded owner vector, bump. |
| `Winner` `1737-1742` | Epoch, entry index, rank, reward, bump. |

## Off-chain helper inventory

These are client/operator functions, not on-chain authorization. The deployed
program remains authoritative.

| File and lines | Helpers |
|---|---|
| `app/index.html:100-119` | `ui`, `setStatus`, `log`, `meta`, `u64`, `readU64`, `readI64`, `readPubkey`, `concat`: DOM, account-meta, integer and byte helpers. |
| `app/index.html:121-135` | `discriminator`, `instruction`, `send`: Anchor-compatible instruction discriminator and Phantom transaction submission/confirmation. |
| `app/index.html:138-161` | `poolAddress`, `epochAddress`, `positionAddress`, `userEpochAddress`, `registryAddress`, `winnerAddress`, `associatedTokenAddress`: PDA derivation. |
| `app/index.html:163-225` | `decodePool`, `decodeEpoch`, `decodePosition`, `decodeUserEpoch`, `decodeRegistry`: decode account bytes. |
| `app/index.html:226-250` | `accountData`, `getPoolSelection`: RPC fetches and current selection PDAs. |
| `app/index.html:251-279` | `asUsdc`, `updateView`, `refresh`, `connect`: display, RPC refresh and Phantom connection. |
| `app/index.html:281-296` | `poolKeysWritable`, `ensureUserAta`: construct account metas and create/fetch the user's associated token account. |
| `app/index.html:297-335` | `doFaucet`, `doDeposit`: frontend handlers for `faucet` and `deposit`. |
| `app/index.html:336-356` | `doScratch`: passes the user's entry winner PDAs to `scratch`. |
| `app/index.html:357-421` | `registryRemovalAccounts`, `doWithdraw`, `doRefund`: calculate swap-remove accounts and submit `withdraw`/`claim_refund`. |
| `app/index.html:422-525` | `doCrank`: submits one due lifecycle instruction per click; prepares assignment, winner and rollover remaining accounts. |
| `app/index.html:539-553` | `run`: disables buttons while running, catches errors for display, restores controls. |
| `scripts/bootstrap-devnet.ts:31-34,36-51,53-63,65-83,85-250` | `loadKeypair`, `requestAirdropWithRetry`, `ensureAuthoritySol`, `loadOrCreateTestMint`, `main`: operator bootstrap, authority funding, mint/config/pools and prize seeding. |
| `scripts/demo-devnet.ts:33-36,38-48,50-52,54-57,59-300` | `loadKeypair`, `loadOrCreateDemoWallet`, `pda`, `waitUntil`, `main`: scripted faucet/deposit/lifecycle/scratch/withdraw verification. |
| `scripts/crank-devnet.ts:48-425` | `u64`, `readAccountU64`, `readAccountI64`, `accountPubkey`, `decodePool`, `decodeEpoch`, `decodeRegistry`, `accountData`, `epochAddress`, `registryAddress`, `positionAddress`, `userEpochAddress`, `winnerAddress`, `meta`, `instruction`, `crankSigner`, `sendCrank`, `phaseName`, `logState`, `main`: pinned-devnet, bounded 12-transaction crank. It checks devnet genesis and the dedicated signer public key before signing. |

## Money flow

### One USDC of principal

1. **Deposit:** the owner signs `deposit`; classic SPL Token transfers
   `1_000_000` base units from the owner's validated token account to the
   pool's `deposit_vault` (`lib.rs:179-359`, transfer helper
   `2066-2095`). The vault is a classic token account with the configured mint
   and Pool PDA authority. `pool.total_principal` and epoch principal increase
   by the same amount.
2. **During the epoch:** the token remains physically in `deposit_vault`.
   Assignment, draw, scratch, close and rollover update accounts/accounting;
   none transfers principal. Rollover carries position units, not tokens.
3. **Normal exit:** after lock and during DRAWN/WITHDRAW, `withdraw` transfers
   the full `tier_amount × position.units` from `deposit_vault` to the owner's
   validated token account. The Pool PDA signs. The pool/epoch principal
   counters decrease by the full principal.
4. **Cancelled exit:** after `close_deposit_window` puts the epoch in
   CANCELLED, `claim_refund` transfers `tier_amount × user_epoch.units` from
   `deposit_vault` to the owner. The Pool PDA signs; refund is one-shot and
   has no expiry.
5. **Early exit:** in LOCKED after entry assignment, `withdraw` sends
   `principal / 10` from `deposit_vault` to `prize_vault` and
   `principal - principal/10` to the owner. For a 1-USDC principal, that is
   0.1 USDC penalty and 0.9 USDC returned. The penalty is added to free
   `pool.prize_balance`; the full principal is removed from principal
   accounting.

The program has no other handler that transfers tokens out of
`deposit_vault`. `create_pool` requires its initial balance to be zero.

### One USDC of prize money

1. **Funding:** `fund_prize` moves tokens from a funder's validated token
   account to `prize_vault`, signed by the funder, then increments free
   `pool.prize_balance` (`lib.rs:937-963`).
2. **Draw:** no token moves. `draw` snapshots the free balance into
   `epoch.prize_amount`, zeroes `pool.prize_balance`, and increases
   `pool.reserved_prizes` (`477-529`).
3. **Award and scratch:** `select_winners_batch` creates Winner PDAs with
   rank/reward; `scratch` records the reward in the user's position and
   increments `epoch.prize_claimed`. Neither transfers tokens (`531-713`).
4. **Payout:** `withdraw` sends recorded `position.winnings` from
   `prize_vault` to the owner, signed by the Pool PDA, and subtracts it from
   `reserved_prizes` (`715-854`).
5. **Unclaimed allocation:** `close_epoch` returns
   `prize_amount - prize_claimed` from reserved to free accounting. It does
   not move physical tokens; the tokens remain in `prize_vault` for future
   draws (`965-1068`). Claimed-but-unwithdrawn prizes remain reserved.

The reward schedule uses integer division and may leave rounding dust or
unallocated portions; these return to free accounting only when the epoch
closes. A 1-USDC penalty enters this same prize path after being transferred
from the deposit vault. A 1-USDC penalty corresponds to 10 USDC of principal;
one USDC of principal incurs 0.1 USDC penalty.

### Unsolicited vault transfers

External token transfers directly into a vault do not update program
accounting. A post-creation direct donation to `prize_vault` increases physical
balance but not `pool.prize_balance`; `draw` checks that the physical balance
is sufficient but snapshots only the accounted free balance. There is no
sync/sweep instruction. A direct transfer to `deposit_vault` likewise does
not increase recorded principal. Such surplus is not allocated by the
program's normal accounting paths. A prize-vault balance present before
`create_pool` is different: that handler records the initial balance.

## Connection map

### Required lifecycle order

```text
initialize (operator, once)
  └─ create_pool (operator; epoch 0)
       ├─ optional fund_prize (operator/sponsor)
       └─ visitor deposit(s)
            └─ close_deposit_window (after deposit deadline)
                 ├─ under minimum, first close: extend once
                 ├─ under minimum, second close: CANCELLED
                 │    ├─ claim_refund (each owner, any time)
                 │    └─ close_epoch → rollover_batch (if registry nonempty)
                 └─ minimum met: LOCKED
                      └─ assign_entries_batch (every registry page)
                           └─ draw (after lock_end)
                                └─ select_winners_batch (until complete)
                                     ├─ scratch (each user, batches as needed)
                                     └─ withdraw (until withdraw_end)
                                          └─ close_epoch
                                               └─ rollover_batch (every page)
                                                    └─ next deposit window starts
```

Early `withdraw` is a side path from LOCKED, but it requires entries already
assigned. `fund_prize` is phase-independent. `close_epoch` is permissionless
and does not itself run rollover batches. Winner selection may continue during
WITHDRAW if a user withdraws before it completes; `close_epoch` is gated on
selection completion.

### Frontend buttons and instructions

| Frontend control | Handler / lines | Instruction(s) |
|---|---|---|
| Connect Phantom | `connect`, `273-279` | No program instruction. |
| Refresh pool / tier / lock changes | `refresh`, `268-271`; listeners `528,535-536` | Read-only RPC account fetches. |
| Get 100 Test USDC | `doFaucet`, `297-314`; listener `529` | Optional ATA creation, then `faucet`. |
| Deposit units | `doDeposit`, `316-335`; listener `530` | Optional ATA creation, then `deposit`. |
| Scratch card | `doScratch`, `336-356`; listener `531` | `scratch`; repeats in batches until all entries scratched. |
| Withdraw | `doWithdraw`, `374-386`; listener `532` | Optional ATA creation, then `withdraw`. |
| Claim cancelled refund | `doRefund`, `388-420`; listener `533` | Finds a cancelled user epoch, then `claim_refund`. |
| Advance pool | `doCrank`, `422-525`; listener `534` | One due call: `close_deposit_window`, `assign_entries_batch`, `draw`, `select_winners_batch`, `close_epoch`, or `rollover_batch`. |

### Operator scripts and scheduled crank

- `scripts/bootstrap-devnet.ts:85-250`: `initialize` if needed, faucet to the
  authority's token account, `create_pool` for 20 combinations, then
  `fund_prize` to seed the $1/daily pool.
- `scripts/demo-devnet.ts:59-300`: one-time epoch-0 walkthrough:
  `faucet → deposit → close_deposit_window → assign_entries_batch → draw →
  select_winners_batch → scratch → withdraw`.
- `scripts/crank-devnet.ts:225-425` and
  `.github/workflows/devnet-crank.yml`: scheduled every five minutes and
  manually dispatchable. Each run rereads on-chain state after a successful
  instruction, processes due actions in order, and stops after 12
  transactions. The signer is pinned to the dedicated devnet public key.
  GitHub cron cadence is longer than the current 60/30/120-second timings.

## Invariants and enforcement

| Invariant | Enforcement and line references |
|---|---|
| Deposits are priced as tier × six-decimal units and do not enter prize vault. | `tier_amount` checks tier and multiplication (`1865-1869`); `deposit` uses that amount and transfers only to the constrained deposit vault (`179-244`). |
| `deposit_vault` is the stored vault, configured mint, and Pool PDA authority. | Address constraint plus `validate_token_account` in deposit/withdraw/refund (`1412-1460`, `1522-1555`, `1557-1589`, `2031-2064`). Create-pool also checks zero initial deposit balance (`96-140`). |
| Deposit principal is covered by the deposit-vault balance. | No global `actual_balance >= total_principal` assertion. Accounting is maintained inductively by deposit transfer and withdrawals/refunds; an SPL transfer fails if a requested payout exceeds available tokens. **NOT ENFORCED as a direct global assertion.** |
| `pool.prize_balance + pool.reserved_prizes` is covered by physical prize-vault tokens at draw. | Explicit checked sum and `actual_prize_balance >= accounted_balance` in `draw` (`487-503`). There is no corresponding check on every accounting mutation. |
| Deposited units are reflected in epoch/user counters. | `deposit` increments `UserEpoch.units`, `Epoch.total_entries`, `Epoch.total_principal`, and `Pool.total_principal` (`179-359`). `assign_entries_batch` checks final `assigned_entries == total_entries` (`461-472`). |
| Entry ranges are contiguous and one user epoch cannot be re-scratched after completion. | Assignment sets `entry_start` to the previous assigned total (`435-458`); scratch uses cursor/units, exact remaining-account count, ticket PDAs, and `scratched` (`619-713`). |
| `winners_generated` cannot exceed `winner_count` through normal instruction flow. | Selection checks incomplete phase and breaks when count reached; increments only for new winner PDAs (`531-617`). |
| Total prize claims do not exceed the epoch prize allocation. | Reward is derived from rank and prize amount (`1910-1950`); scratch only visits assigned tickets and increments `prize_claimed` (`619-713`). `close_epoch` additionally uses checked subtraction `prize_amount - prize_claimed` (`1005`). There is **no direct `prize_claimed <= prize_amount` check in `scratch`**. |
| Reserved-prize accounting decreases when a prize is paid. | `withdraw` transfers `position.winnings` and checked-subtracts it from `pool.reserved_prizes` (`811-822`). |
| A cancelled refund cannot be replayed by the same user epoch. | Owner/epoch PDA relationships and `refund_claimed` check/set (`856-935`, context `1557-1589`). |
| `pool.registry_count` equals the total registry owners. | Updated on new registration, swap-remove, and cancelled rollover (`deposit: 244-273`; `remove_from_registry: 2182-2305`; `rollover_batch: 1094-1170`). No global recount/assertion is performed. **NOT ENFORCED as a global equality check.** |
| Cancelled refund principal is reflected in per-pool and per-epoch principal accounting. | `claim_refund` checked-subtracts the refund amount from both counters (`911-922`). |
| A new position preserves any existing unsettled winnings. | `register_position` resets winnings only for an uninitialized position and otherwise preserves the stored claim (`1825-1842`); deposit calls it for new registry entries (`260-266`). |

## Leakage check

### Principal and prize exits

- **Can principal leave `deposit_vault` outside `withdraw`, `claim_refund`, or
  the penalty leg of `withdraw`?** No such program path was found. All
  `transfer_pool_tokens` call sites are in those handlers (`785-819`,
  `903-910`). The vault address, mint and Pool PDA authority are checked before
  transfer. No arbitrary user-supplied destination is accepted: the recipient
  token account must be owned by the signing position owner and use the
  configured mint.
- **Can `prize_vault` pay more than the epoch prize allocation?** No direct
  overpayment path was found. Awards are created by the program's rank/reward
  calculation; scratch is restricted to assigned entry tickets; payout is
  the recorded position winnings and checked against `reserved_prizes`.
  However, `scratch` does not explicitly compare the incremented
  `prize_claimed` to `prize_amount`; this bound follows from the generated
  winner set/reward formula, and `close_epoch` fails checked subtraction if
  the counter is too high.
- **Any state/accounting loss path from re-registering a position?** The
  previously identified prize-loss path is fixed: `register_position`
  preserves `position.winnings` on an existing unregistered account
  (`1825-1842`), while a newly initialized zeroed account starts at zero.

### Signers, mint/owner/phase checks, and account substitution

- User-token outflows require the position owner signer and validate token
  account mint/authority. User-token inflows require the source owner/funder
  signer. Pool-vault transfers use only the Pool PDA as SPL authority.
- Lifecycle cranks intentionally accept any signer. Their phase, deadline,
  PDA and cursor checks are in the individual handlers; there is no
  permissioned-cranker check.
- State, pool, epoch, position, user-epoch, registry and winner accounts are
  PDA-constrained in contexts or explicitly verified before use. Vaults are
  fixed to the stored pool vaults on withdraw/refund; remaining winner and
  assignment accounts are checked against expected PDAs.
- `user_tokens` is not required to be an associated token account, but it is
  checked to be a classic token account for the configured mint and owned by
  the signing user. This is an allowed substitution, not a different-owner
  payout.
- `withdraw`/`claim_refund` registry accounts are unchecked in their Anchor
  contexts but are only used through `remove_from_registry`, which checks the
  expected registry PDAs, page owner, owner slot, and moved-position PDA
  (`2182-2347`). When no removal is needed those accounts are not used.
- `rollover_batch` validates position PDAs/owners/pool and next user-epoch PDAs
  for active positions (`1125-1259`). For a zero-unit position the paired
  user-epoch account is not used after the position read; its supplied key is
  not checked in that branch.
- `latest_slot_hash` checks the canonical SlotHashes address and data shape,
  but **does not explicitly check the sysvar account owner** (`2163-2180`).
  The account context also pins the canonical address (`1490-1495`); no
  attacker-chosen key can satisfy that address constraint.
- `validate_mint` checks classic SPL ownership, initialized state and six
  decimals, not an issuer or official-USDC identity (`1952-1964`). The
  configured devnet mint is Test USDC. **Official USDC identity is NOT
  ENFORCED by this program.**
- Phase checks exist for the lifecycle and money-moving paths. `fund_prize`
  is intentionally phase-independent. `scratch` checks DRAWN/WITHDRAW and
  winner completion but has no deadline check; a user can scratch after
  `withdraw_end` but before someone closes the epoch. `close_epoch` now
  requires `winners_generated == winner_count` after the withdrawal deadline
  (`994-997`), so an incomplete DRAWN epoch cannot be closed and strand
  winner selection.
- `local-testing` bypasses upgrade-authority validation in
  `validate_upgrade_authority` (`1966-2009`); it must not be used for a
  deployment artifact.

### Arithmetic and rounding

- Tier multiplication, principal totals, counters, cursor changes, timestamps,
  reward multiplication and subtractions use checked operations at their
  call sites. Insufficient token balances fail in the SPL Token CPI.
- Penalty is integer `principal / 10`, reward pools are integer percentages
  and divisions floor. Supported tier units are multiples of 1,000,000 base
  units, so a 10% penalty on supported unit amounts has no fractional
  remainder. Reward rounding/unallocated portions remain in prize accounting
  and are returned to free balance at close.
- There is no apparent attacker-controlled unchecked arithmetic path in the
  audited amount/counter operations. A checked operation can still fail and
  halt that instruction; this does not silently transfer extra funds.

### If crank or user actions never happen

- If no crank closes an expired DEPOSIT window, the epoch remains DEPOSIT:
  deposits are rejected after the deadline, but normal withdrawal/refund is
  not enabled. Principal stays in `deposit_vault` until a permissionless
  lifecycle instruction runs. If entries are LOCKED but not assigned, early
  withdrawal is also blocked by `entries_assigned`.
- A CANCELLED epoch's principal remains refundable indefinitely, but if no
  user calls `claim_refund`, it remains physically in `deposit_vault` and in
  principal accounting.
- If a user never scratches, their unclaimed allocation is included in
  `prize_amount - prize_claimed` at close and returns to free pool accounting;
  that user cannot scratch after the epoch becomes CLOSED.
- If a user never withdraws active principal in a successful epoch, the
  position remains registered and is rolled into the next epoch when the
  permissionless rollover runs; tokens do not move. If a user scratched a
  prize but never withdraws it, the amount remains reserved and in
  `position.winnings` until a later eligible withdrawal, including across
  position removal and re-registration.
- If close/rollover never runs, the next epoch's deposit clock may not start;
  funds remain in their vaults, with progress dependent on permissionless
  instructions rather than an automatic timer.

## External connections, CPIs, sysvars and hardcoded addresses

### On-chain CPIs and system calls

| Call site | External program / operation | Purpose |
|---|---|---|
| `lib.rs:2085-2093` | Classic SPL Token `Transfer` via `invoke` | User/funder-signed token inflows (`deposit`, `fund_prize`). |
| `lib.rs:2117-2126` | Classic SPL Token `MintTo` via `invoke_signed` | Devnet faucet, mint-authority PDA signs. |
| `lib.rs:2150-2159` | Classic SPL Token `Transfer` via `invoke_signed` | Pool-PDA-signed principal, penalty and prize outflows. |
| `lib.rs:2366-2370` | System Program `Transfer` via `invoke` | Tops up rent for a new program account, paid by crank signer. |
| `lib.rs:2371-2382` | System Program `Allocate` and `Assign` via `invoke_signed` | Creates program-owned winner/UserEpoch accounts. |
| `lib.rs:1354-1639` | Anchor account initialization / `init_if_needed` | System Program account creation for State, Pool, Epoch, Position, UserEpoch, RegistryPage; declared payer signs. |

No Kamino, Marginfi, Switchboard, treasury, or other lending/oracle CPI is
implemented. `kamino_yield_integration_todo` is an unused error stub
(`1349-1352`); non-devnet draw returns `SwitchboardUnavailable` (`505-509`).

### Sysvar and loader reads

| Read | Lines | Use |
|---|---|---|
| `Clock::get()?.unix_timestamp` | `111`, `194`, `362`, `481`, `717`, `976`, `1323` | Pool/epoch deadlines, lock, withdrawal and rollover timing. |
| SlotHashes account | account constraint `1490-1495`; parse `2163-2180` | Devnet draw seed uses the latest hash. |
| `Rent::get()` | `2363` | Minimum balance for created program accounts. |
| Upgradeable-loader ProgramData | context `1354-1365`; validation `1966-2009` | Checks initializer against program upgrade authority, except local-testing. |

### Hardcoded addresses and endpoints

| Address/configuration | Location | Use |
|---|---|---|
| Program ID `2i3siASbj338jUHEbUfJbAXBxpVGLRKhbkNSjvFkhTHE` | `lib.rs:13`; `app/index.html:87`; `scripts/crank-devnet.ts:16`; `Anchor.toml` | Program identity. Frontend also allows `?programId=` override. |
| Classic SPL Token `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | `lib.rs:15`; `app/index.html:89`; SDK token constants in scripts | Token CPI/program account. |
| SlotHashes `SysvarS1otHashes111111111111111111111111111` | `lib.rs:16`; `app/index.html:91`; crank script `19`; SDK constant in demo script | Devnet randomness input. |
| Test USDC mint `AFcPwQQHBCEbieFsLNqUJczD1tBsbzZCGn9jC5WBtMe9` | Frontend default `app/index.html:88`; bootstrap persists actual mint under ignored `target/` | Frontend default; on-chain mint is configured in State, not compiled as a fixed mint. Frontend allows `?mint=` override. |
| Associated Token Program `ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL` | `app/index.html:90` | Browser-side ATA derivation/creation. |
| Devnet RPC `https://api.devnet.solana.com` | `app/index.html:95`; bootstrap `19`; demo `22`; crank `14` | Direct browser/script RPC connection; no application RPC proxy. |
| Web3.js CDN `https://unpkg.com/@solana/web3.js@1.98.0/...` | `app/index.html:7` | Browser dependency loaded from unpkg. |
| Upgradeable BPF Loader `BPFLoaderUpgradeab1e11111111111111111111111` | `bootstrap-devnet.ts:27-29`; program validation uses SDK loader ID at `lib.rs:1979` | ProgramData PDA derivation/validation. |
| System Program `11111111111111111111111111111111` | SDK `System::program`, `system_program::ID`, and frontend `SystemProgram.programId` | Account creation, rent transfers, allocation/assignment. |
| Clock `SysvarC1ock11111111111111111111111111111111`; Rent `SysvarRent111111111111111111111111111111111` | Loaded through `Clock::get()` and `Rent::get()` (`lib.rs:111,194,362,481,717,976,1323,2363`); not literal program constants | Runtime time and rent sysvar data. |
| Demo pool `2YvU9iAmihtWS2wyxRsNjczAsBxfkK6iB79rdMG9CUL2` and crank signer `HZJu39FvK1c3bibth3GC9qgygkggsS7fiMrQfmXM1fvY` | `scripts/crank-devnet.ts:17-18` | Crank is pinned to the deployed devnet pool and dedicated signer. |
| Devnet genesis hash `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG` | `scripts/crank-devnet.ts:15` | Crank refuses to sign unless RPC reports devnet. |
| Solana Explorer links | Frontend `app/index.html:134`; crank `scripts/crank-devnet.ts:201` | Display transaction links; not a transaction authority or RPC. |

The deployed config/State is `EbZu5htxUKiJjV3fzPbCEw7gE9kETSneQkwqQF6c96uC`;
the current $1/daily epoch PDA at this audit snapshot is
`J8aVPZGwvnpJaQJot3DDipLHAcr5mEs3WWCBRkEYCerp`. These are seed-derived
deployment addresses, not extra compiled constants; the epoch address changes
as `pool.current_epoch` advances.

The bootstrap/dev-demo scripts also submit a devnet SOL transfer from the
authority to the demo wallet when the demo wallet balance is below 0.1 SOL:
0.5 SOL is transferred (`scripts/demo-devnet.ts:68-78`). Bootstrap requests
devnet airdrops for its authority (`scripts/bootstrap-devnet.ts:36-63`).
These are client-side System Program transactions, not USDC vault movements
or on-chain CPIs.

The browser uses Phantom as the signing provider and submits directly to
devnet. `bootstrap-devnet.ts` and `demo-devnet.ts` read local keypair files
under ignored `target/`; the scheduled crank reads
`DEVNET_CRANK_KEYPAIR_JSON` and rejects a signer other than the pinned devnet
public key. No mainnet endpoint is hardcoded in these frontend/operator flows.
