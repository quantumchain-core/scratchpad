# Scratchpad
**Live Demo:** https://quantumchain-core.github.io/scratchpad/ (Phantom wallet, Devnet mode)
No-loss prize savings + scratch cards on Solana.

Deposit into a tier pool, your principal is always withdrawable. Yield generated on pooled deposits funds prizes and scratch card rewards. Every deposit earns a scratch card.

## Live on Devnet

- Program ID: `F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc`
- Explorer: https://explorer.solana.com/address/F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc?cluster=devnet
- Framework: Anchor 1.1.2 (Rust), built and deployed via Solana Playground

## How it works

1. **Deposit** into a tier pool: $1 / $5 / $10 / $20 / $100 tiers, 14 pools
2. **Yield** is harvested and split: 50% prize pool, 30% scratch rewards, 20% treasury
3. **Scratch** a card: 70% no win, 20% win 1x tier, 9% win 5x, 1% jackpot 50x
4. **Withdraw** principal anytime, no loss

## Instructions

| Instruction | Description |
|---|---|
| `initialize` | Create global state PDA |
| `create_pool(tier, pool_id)` | Create tier pool PDA, pool_id 0-13 |
| `deposit(amount)` | Deposit, earn 1 scratch card |
| `withdraw` | Withdraw full principal |
| `harvest_yield(amount)` | Split yield 50/30/20 into prize pool |
| `scratch` | Reveal scratch card, win from prize pool |

## Verified Devnet transactions

- initialize: `CREeTbjBT56neErzLGVqoXDppXoFhFHfbpBfghkAc6pvpstUQWp1eDvCZxpiouKu9zscFcWiRu39Dqdny2gHa6n`
- create_pool: `4u2Lvh7UqoBJ9iZBhDndGL3FuLfGTKcPCBTCtkC2PuJUp1N152NTW87oNrXx5qCMh5jW7q61ev3PbXkXjkVn6JyV`
- deposit: `5t7okCkQeEEgF4nzJZAYg92LJGFNEBBzBSCa1TVXJ96vHeVBuQnbiTFrjsVi6TPExRvakoFKHDRctWZRrbeRstG1`
- harvest_yield: `4WRsRmpW4n9ZYF2urRLSrAcPxTnWj4jytCLbhTx2vmYGZw7Cvx1pymu9JmLgBmAgvjbKmetBGtRacbdhMdJNgSeL`
- scratch: `2WAndrZ8VivfwWfZcXnGttjw34xgxPE8B1kKgPgzcEQkbq3mtz94LizEdukf6kZbPrAHuGxyCRk3tscaAxyyHjuU`
- withdraw: `5fn5Z5db7RhB3N3nLV9AQXvLVz1CKaFRawAfoyXEK3oj3QMFdc8MbZpGC67ZzrhQ2v5xBi87Q2P6Pk114XxBszUN`
  
  All tests passing: initialize + create_pool + deposit + harvest_yield + scratch.

## Roadmap

- [ ] Kamino USDC yield integration (mock yield in v1)
- [ ] Switchboard VRF for scratch randomness (mock random in v1)
- [ ] USDC deposits via SPL token vault
- [ ] Frontend: wallet connect, pools, scratch UI
- [ ] Mainnet audit and launch

## Author

Touqeer Ahmad, Rust L1 protocol engineer. Quantumchain QTC PoS, veloDAG PoW, post-quantum cryptography.
