# Scratchpad: Product Structure v1

## Concept
No-loss prize savings on Solana. Users deposit USDC, principal stays
theirs, yield funds prizes, scratch card reveals results.

## Pools
- 20 pools: 5 tiers ($1, $5, $10, $20, $100) x 4 locks
  (daily, weekly, monthly, yearly)
- Each pool is separate: own deposit vault, own prize vault
- Fixed amount per unit. More money = more units = more entries
- No per-user entry limit
- No pool capacity cap. Epochs close by time

## Epoch Cycle
| Pool    | Deposit Window | Lock     | Draw    |
|---------|----------------|----------|---------|
| Daily   | 6 hours        | 1 day    | Daily   |
| Weekly  | 2 days         | 7 days   | Weekly  |
| Monthly | 7 days         | 30 days  | Monthly |
| Yearly  | 30 days        | 365 days | Yearly  |

- After draw: withdraw window, then auto-roll into next epoch
  if the user does nothing

## Minimum Requirement
- Minimum 20 entries AND 10 unique wallets per epoch
- If not reached: extend deposit window by 50%, once
- Still short: epoch cancelled
    - 100% principal refund, claimable forever, no penalty
    - Yield from cancelled epoch rolls into next epoch prize pool

## Prizes
- Funded only by yield, never by principal
- No promised fixed prize amount
- Winners: 10% of entries, minimum 6
- Prize split:
    - Grand: 1 winner, 25% of prize pool
    - Medium: next 20% of winners, share 35%
    - Small: remaining winners, share 40%
- Winnings auto-add to user balance
- Winnings withdrawable in the withdraw window
- Sponsor funding allowed into any pool prize vault

## Withdraw Rules
- Free during withdraw window after each epoch
- Early exit anytime with 10% principal penalty
- Penalty goes to that pool's prize vault

## Yield
- Phase 1: 100% Kamino USDC lending
- Phase 2 (after ~$50k TVL): 60% Kamino, 40% Marginfi
- Always keep 5% liquid buffer in deposit vault
- Protocol fee: 10% of yield to treasury, 90% to prizes

## Randomness
- Switchboard verifiable randomness, one draw per pool epoch
- Slot hash commit-reveal only for devnet testing

## Trust Rules
- Principal never touches prize vault
- Refunds never expire and are never taken by the protocol
- Winner selection is publicly verifiable
- Prize payout can never exceed actual yield earned
