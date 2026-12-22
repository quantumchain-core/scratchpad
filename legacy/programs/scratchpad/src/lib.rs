use anchor_lang::prelude::*;
use anchor_lang::system_program;

declare_id!("F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc");

// Only this wallet can initialize / create pools / harvest.
// Playground wallet. Mainnet par apni multisig lagana.
const AUTHORITY: Pubkey = pubkey!("7HnS1JTab6UMAru6tdzv1HWPuUEySacvV44Aa6d5C4zR");

// Devnet test values. Mainnet: 86400, 604800, 2592000, 31536000
const SCRATCH_INTERVAL: i64 = 60;
const LOCK_DURATIONS: [i64; 4] = [60, 420, 1800, 21600];
// Max reward as % of prize pool, by lock type
const PRIZE_CAP_BPS: [u64; 4] = [50, 200, 1000, 5000];
// Max reward as % of user's own principal, by lock type. Kills 1-lamport hack.
const PRINCIPAL_CAP_BPS: [u64; 4] = [50, 200, 500, 2000];

#[program]
pub mod scratchpad {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>) -> Result<()> {
        require!(ctx.accounts.authority.key() == AUTHORITY, ErrorCode::Unauthorized);
        let s = &mut ctx.accounts.state;
        s.authority = ctx.accounts.authority.key();
        s.total_deposits = 0;
        s.total_yield = 0;
        s.total_scratches = 0;
        s.bump = ctx.bumps.state;
        Ok(())
    }

    pub fn create_pool(ctx: Context<CreatePool>, tier: u64, pool_id: u8) -> Result<()> {
        require!(ctx.accounts.authority.key() == AUTHORITY, ErrorCode::Unauthorized);
        require!(tier == 1 || tier == 5 || tier == 10 || tier == 20 || tier == 100, ErrorCode::InvalidTier);
        require!(pool_id < 14, ErrorCode::InvalidPool);
        let p = &mut ctx.accounts.pool;
        p.tier = tier;
        p.pool_id = pool_id;
        p.total_deposits = 0;
        p.prize_balance = 0;
        p.invested_amount = 0;
        p.bump = ctx.bumps.pool;
        let v = &mut ctx.accounts.prize_vault;
        v.pool = ctx.accounts.pool.key();
        v.bump = ctx.bumps.prize_vault;
        Ok(())
    }

    pub fn deposit(ctx: Context<Deposit>, amount: u64, lock_type: u8) -> Result<()> {
        require!(amount > 0, ErrorCode::InvalidAmount);
        require!(lock_type < 4, ErrorCode::InvalidLock);
        let now = Clock::get()?.unix_timestamp;

        system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.key(),
                system_program::Transfer {
                    from: ctx.accounts.owner.to_account_info(),
                    to: ctx.accounts.pool.to_account_info(),
                },
            ),
            amount,
        )?;

        let u = &mut ctx.accounts.user_account;
        if u.principal == 0 {
            u.owner = ctx.accounts.owner.key();
            u.pool = ctx.accounts.pool.key();
            u.tier = ctx.accounts.pool.tier;
            u.lock_type = lock_type;
            u.bump = ctx.bumps.user_account;
            u.last_scratch = now;
            u.pending_slot = 0;
        }
        u.principal = u.principal.checked_add(amount).ok_or(ErrorCode::Overflow)?;
        u.lock_end = now.checked_add(LOCK_DURATIONS[lock_type as usize]).ok_or(ErrorCode::Overflow)?;

        ctx.accounts.pool.total_deposits = ctx.accounts.pool.total_deposits.checked_add(amount).ok_or(ErrorCode::Overflow)?;
        ctx.accounts.state.total_deposits = ctx.accounts.state.total_deposits.checked_add(amount).ok_or(ErrorCode::Overflow)?;
        msg!("Deposit {} lock_type {} lock_end {}", amount, lock_type, u.lock_end);
        Ok(())
    }

    pub fn harvest_yield(ctx: Context<Harvest>, yield_amount: u64) -> Result<()> {
        require!(yield_amount > 0, ErrorCode::InvalidAmount);
        require!(ctx.accounts.authority.key() == AUTHORITY, ErrorCode::Unauthorized);

        let prize = yield_amount.checked_mul(90).ok_or(ErrorCode::Overflow)? / 100;
        let treasury = yield_amount - prize;

        system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.key(),
                system_program::Transfer {
                    from: ctx.accounts.authority.to_account_info(),
                    to: ctx.accounts.prize_vault.to_account_info(),
                },
            ),
            prize,
        )?;

        ctx.accounts.pool.prize_balance = ctx.accounts.pool.prize_balance.checked_add(prize).ok_or(ErrorCode::Overflow)?;
        ctx.accounts.state.total_yield = ctx.accounts.state.total_yield.checked_add(yield_amount).ok_or(ErrorCode::Overflow)?;
        msg!("Yield {} prize_vault {} treasury {}", yield_amount, prize, treasury);
        Ok(())
    }

    // Step 1: sirf request. Future slot store hota hai jis ka hash abhi exist nahi.
    // Simulation me reward nazar nahi ayega, grinding band.
    pub fn request_scratch(ctx: Context<Scratch>, lock_type: u8) -> Result<()> {
        require!(lock_type < 4, ErrorCode::InvalidLock);
        let clock = Clock::get()?;
        let now = clock.unix_timestamp;
        let u = &mut ctx.accounts.user_account;
        require!(u.principal > 0, ErrorCode::NoDeposit);
        require!(u.pending_slot == 0, ErrorCode::ScratchPending);
        require!(now >= u.last_scratch + SCRATCH_INTERVAL, ErrorCode::ScratchTooEarly);
        require!(now <= u.lock_end + SCRATCH_INTERVAL, ErrorCode::LockExpired);
        u.last_scratch = now;
        u.pending_slot = clock.slot + 10;
        msg!("Scratch requested, reveal after slot {}", u.pending_slot);
        Ok(())
    }

    // Step 2: usi future slot ke hash se result. Reveal na karo to scratch zaya.
    pub fn reveal_scratch(ctx: Context<Scratch>, lock_type: u8) -> Result<()> {
        require!(lock_type < 4, ErrorCode::InvalidLock);
        let clock = Clock::get()?;
        let target = ctx.accounts.user_account.pending_slot;
        require!(target > 0, ErrorCode::NoPendingScratch);
        require!(clock.slot > target, ErrorCode::RevealTooEarly);
        require!(clock.slot <= target + 400, ErrorCode::RevealExpired);
        require!(ctx.accounts.user_account.principal > 0, ErrorCode::NoDeposit);

        let data = ctx.accounts.slot_hashes.try_borrow_data()?;
        require!(data.len() >= 8, ErrorCode::InvalidRandomness);
        let count = u64::from_le_bytes(data[0..8].try_into().unwrap()) as usize;
        let mut found: Option<[u8; 32]> = None;
        for i in 0..count {
            let off = 8 + i * 40;
            if off + 40 > data.len() { break; }
            let slot = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
            if slot == target {
                let mut h = [0u8; 32];
                h.copy_from_slice(&data[off + 8..off + 40]);
                found = Some(h);
                break;
            }
        }
        let seed = found.ok_or(ErrorCode::InvalidRandomness)?;
        drop(data);

        ctx.accounts.user_account.pending_slot = 0;

        let owner_bytes = ctx.accounts.owner.key().to_bytes();
        let mut rand_input: u64 = 0;
        for i in 0..8 {
            rand_input = rand_input.wrapping_add((seed[i] as u64) << (i * 8));
            rand_input = rand_input.wrapping_add((owner_bytes[i] as u64) << (i * 8));
        }
        rand_input = rand_input.wrapping_add(ctx.accounts.state.total_scratches.wrapping_mul(0x9E3779B97F4A7C15));
        let rand = rand_input % 100;

        let prize_cap = ctx.accounts.pool.prize_balance
            .checked_mul(PRIZE_CAP_BPS[lock_type as usize]).ok_or(ErrorCode::Overflow)? / 10000;
        let principal_cap = ctx.accounts.user_account.principal
            .checked_mul(PRINCIPAL_CAP_BPS[lock_type as usize]).ok_or(ErrorCode::Overflow)? / 10000;
        let cap = prize_cap.min(principal_cap);

        // Hybrid: aksar chota, kabhi bara. Vault khali ho to reward zero.
        let mut reward: u64 = cap / 100;
        if rand >= 99 { reward = cap; }
        else if rand >= 90 { reward = cap / 2; }
        else if rand >= 70 { reward = cap / 10; }

        if reward > ctx.accounts.pool.prize_balance {
            reward = ctx.accounts.pool.prize_balance;
        }

        if reward > 0 {
            **ctx.accounts.prize_vault.to_account_info().try_borrow_mut_lamports()? -= reward;
            **ctx.accounts.owner.to_account_info().try_borrow_mut_lamports()? += reward;
            ctx.accounts.pool.prize_balance -= reward;
            ctx.accounts.user_account.rewards_won = ctx.accounts.user_account.rewards_won.checked_add(reward).ok_or(ErrorCode::Overflow)?;
        }
        ctx.accounts.state.total_scratches += 1;
        msg!("Scratch rand {} reward {} lock_type {}", rand, reward, lock_type);
        Ok(())
    }

    pub fn withdraw(ctx: Context<Withdraw>, lock_type: u8) -> Result<()> {
        require!(lock_type < 4, ErrorCode::InvalidLock);
        // TODO mainnet: require!(Clock::get()?.unix_timestamp >= ctx.accounts.user_account.lock_end, ErrorCode::LockNotEnded);
        let amount = ctx.accounts.user_account.principal;
        require!(amount > 0, ErrorCode::NoDeposit);
        **ctx.accounts.pool.to_account_info().try_borrow_mut_lamports()? -= amount;
        **ctx.accounts.owner.to_account_info().try_borrow_mut_lamports()? += amount;
        ctx.accounts.pool.total_deposits -= amount;
        ctx.accounts.state.total_deposits -= amount;
        ctx.accounts.user_account.principal = 0;
        ctx.accounts.user_account.lock_end = 0;
        ctx.accounts.user_account.pending_slot = 0;
        msg!("Withdraw principal {}", amount);
        Ok(())
    }

    // Sponsor koi bhi prize vault fund kar sakta hai, authority zaroori nahi.
    pub fn fund_prize(ctx: Context<FundPrize>, amount: u64) -> Result<()> {
        require!(amount > 0, ErrorCode::InvalidAmount);
        system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.key(),
                system_program::Transfer {
                    from: ctx.accounts.funder.to_account_info(),
                    to: ctx.accounts.prize_vault.to_account_info(),
                },
            ),
            amount,
        )?;
        ctx.accounts.pool.prize_balance = ctx.accounts.pool.prize_balance.checked_add(amount).ok_or(ErrorCode::Overflow)?;
        msg!("Prize funded {} by {}", amount, ctx.accounts.funder.key());
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(init, payer = authority, space = 8 + 32 + 8 + 8 + 8 + 1, seeds = [b"state3"], bump)]
    pub state: Account<'info, State>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(tier: u64, pool_id: u8)]
pub struct CreatePool<'info> {
    #[account(mut, seeds = [b"state3"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(init, payer = authority, space = 8 + 8 + 1 + 8 + 8 + 8 + 1, seeds = [b"pool3", tier.to_le_bytes().as_ref(), &[pool_id]], bump)]
    pub pool: Account<'info, Pool>,
    #[account(init, payer = authority, space = 8 + 32 + 1, seeds = [b"prize", pool.key().as_ref()], bump)]
    pub prize_vault: Account<'info, PrizeVault>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(amount: u64, lock_type: u8)]
pub struct Deposit<'info> {
    #[account(mut, seeds = [b"state3"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool3", pool.tier.to_le_bytes().as_ref(), &[pool.pool_id]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(init_if_needed, payer = owner, space = 8 + 32 + 32 + 8 + 8 + 1 + 8 + 8 + 8 + 8 + 1, seeds = [b"user4", owner.key().as_ref(), pool.key().as_ref(), &[lock_type]], bump)]
    pub user_account: Account<'info, UserAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Harvest<'info> {
    #[account(mut, seeds = [b"state3"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool3", pool.tier.to_le_bytes().as_ref(), &[pool.pool_id]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"prize", pool.key().as_ref()], bump = prize_vault.bump)]
    pub prize_vault: Account<'info, PrizeVault>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(lock_type: u8)]
pub struct Scratch<'info> {
    #[account(mut, seeds = [b"state3"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool3", pool.tier.to_le_bytes().as_ref(), &[pool.pool_id]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"prize", pool.key().as_ref()], bump = prize_vault.bump)]
    pub prize_vault: Account<'info, PrizeVault>,
    #[account(mut, seeds = [b"user4", owner.key().as_ref(), pool.key().as_ref(), &[lock_type]], bump = user_account.bump, has_one = owner)]
    pub user_account: Account<'info, UserAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: SlotHashes sysvar, address fixed hai
    #[account(address = pubkey!("SysvarS1otHashes111111111111111111111111111"))]
    pub slot_hashes: AccountInfo<'info>,
}

#[derive(Accounts)]
#[instruction(lock_type: u8)]
pub struct Withdraw<'info> {
    #[account(mut, seeds = [b"state3"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool3", pool.tier.to_le_bytes().as_ref(), &[pool.pool_id]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"user4", owner.key().as_ref(), pool.key().as_ref(), &[lock_type]], bump = user_account.bump, has_one = owner)]
    pub user_account: Account<'info, UserAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
}

#[derive(Accounts)]
pub struct FundPrize<'info> {
    #[account(mut, seeds = [b"pool3", pool.tier.to_le_bytes().as_ref(), &[pool.pool_id]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"prize", pool.key().as_ref()], bump = prize_vault.bump)]
    pub prize_vault: Account<'info, PrizeVault>,
    #[account(mut)]
    pub funder: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[account]
pub struct State {
    pub authority: Pubkey,
    pub total_deposits: u64,
    pub total_yield: u64,
    pub total_scratches: u64,
    pub bump: u8,
}

#[account]
pub struct Pool {
    pub tier: u64,
    pub pool_id: u8,
    pub total_deposits: u64,
    pub prize_balance: u64,
    pub invested_amount: u64,
    pub bump: u8,
}

#[account]
pub struct PrizeVault {
    pub pool: Pubkey,
    pub bump: u8,
}

#[account]
pub struct UserAccount {
    pub owner: Pubkey,
    pub pool: Pubkey,
    pub principal: u64,
    pub tier: u64,
    pub lock_type: u8,
    pub lock_end: i64,
    pub last_scratch: i64,
    pub rewards_won: u64,
    pub pending_slot: u64,
    pub bump: u8,
}

#[error_code]
pub enum ErrorCode {
    #[msg("Invalid tier")]
    InvalidTier,
    #[msg("Invalid pool")]
    InvalidPool,
    #[msg("Invalid amount")]
    InvalidAmount,
    #[msg("Invalid lock type")]
    InvalidLock,
    #[msg("Unauthorized")]
    Unauthorized,
    #[msg("No deposit")]
    NoDeposit,
    #[msg("Scratch too early, wait for interval")]
    ScratchTooEarly,
    #[msg("Lock expired, deposit again")]
    LockExpired,
    #[msg("Arithmetic overflow")]
    Overflow,
    #[msg("Randomness unavailable")]
    InvalidRandomness,
    #[msg("Scratch already pending")]
    ScratchPending,
    #[msg("No pending scratch")]
    NoPendingScratch,
    #[msg("Reveal too early")]
    RevealTooEarly,
    #[msg("Reveal expired, scratch wasted")]
    RevealExpired,
}
