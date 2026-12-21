use anchor_lang::prelude::*;
use anchor_lang::system_program;

declare_id!("F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc");

#[program]
pub mod scratchpad {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>) -> Result<()> {
        let state = &mut ctx.accounts.state;
        state.authority = ctx.accounts.authority.key();
        state.total_deposits = 0;
        state.total_yield = 0;
        state.total_scratches = 0;
        state.bump = ctx.bumps.state;
        Ok(())
    }

    pub fn create_pool(ctx: Context<CreatePool>, tier: u64, pool_id: u8) -> Result<()> {
        require!(tier == 1 || tier == 5 || tier == 10 || tier == 20 || tier == 100, ErrorCode::InvalidTier);
        require!(pool_id < 14, ErrorCode::InvalidPool);
        let pool = &mut ctx.accounts.pool;
        pool.tier = tier;
        pool.pool_id = pool_id;
        pool.total_deposits = 0;
        pool.prize_balance = 0;
        pool.bump = ctx.bumps.pool;
        Ok(())
    }

    pub fn deposit(ctx: Context<Deposit>, amount: u64) -> Result<()> {
        require!(amount > 0, ErrorCode::InvalidAmount);
        let cpi = CpiContext::new(
            ctx.accounts.system_program.key(),
            system_program::Transfer {
                from: ctx.accounts.user.to_account_info(),
                to: ctx.accounts.pool.to_account_info(),
            },
        );
        system_program::transfer(cpi, amount)?;
        let ua = &mut ctx.accounts.user_account;
        ua.owner = ctx.accounts.user.key();
        ua.pool = ctx.accounts.pool.key();
        ua.tier = ctx.accounts.pool.tier;
        ua.principal += amount;
        ua.scratches_available += 1;
        ua.bump = ctx.bumps.user_account;
        ctx.accounts.pool.total_deposits += amount;
        ctx.accounts.state.total_deposits += amount;
        Ok(())
    }

    pub fn withdraw(ctx: Context<Withdraw>) -> Result<()> {
        let amount = ctx.accounts.user_account.principal;
        require!(amount > 0, ErrorCode::InvalidAmount);
        **ctx.accounts.pool.to_account_info().try_borrow_mut_lamports()? -= amount;
        **ctx.accounts.user.to_account_info().try_borrow_mut_lamports()? += amount;
        ctx.accounts.pool.total_deposits -= amount;
        ctx.accounts.state.total_deposits -= amount;
        ctx.accounts.user_account.principal = 0;
        Ok(())
    }

    pub fn harvest_yield(ctx: Context<Harvest>, yield_amount: u64) -> Result<()> {
        require!(yield_amount > 0, ErrorCode::InvalidAmount);
        let prize = yield_amount * 50 / 100;
        let scratch_reward = yield_amount * 30 / 100;
        ctx.accounts.pool.prize_balance += prize + scratch_reward;
        ctx.accounts.state.total_yield += yield_amount;
        Ok(())
    }

    pub fn scratch(ctx: Context<Scratch>) -> Result<()> {
        require!(ctx.accounts.user_account.scratches_available > 0, ErrorCode::NoScratches);
        ctx.accounts.user_account.scratches_available -= 1;
        let clock = Clock::get()?;
        let rand = (clock.unix_timestamp as u64).wrapping_add(clock.slot).wrapping_add(ctx.accounts.user_account.principal) % 100;
        let tier_lamports = ctx.accounts.user_account.tier * 1_000_000;
        let mut reward: u64 = 0;
        if rand >= 99 { reward = tier_lamports * 50; }
        else if rand >= 90 { reward = tier_lamports * 5; }
        else if rand >= 70 { reward = tier_lamports; }
        if reward > ctx.accounts.pool.prize_balance { reward = ctx.accounts.pool.prize_balance; }
        ctx.accounts.pool.prize_balance -= reward;
        ctx.accounts.user_account.rewards_won += reward;
        ctx.accounts.state.total_scratches += 1;
        msg!("Scratch rand {} reward {}", rand, reward);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(init, payer = authority, space = 8 + 32 + 8 + 8 + 8 + 1, seeds = [b"state"], bump)]
    pub state: Account<'info, State>,
    #[account(mut)] pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(tier: u64, pool_id: u8)]
pub struct CreatePool<'info> {
    #[account(init, payer = authority, space = 8 + 8 + 1 + 8 + 8 + 1, seeds = [b"pool".as_ref(), (tier as u32).to_le_bytes().as_ref(), [pool_id].as_ref()], bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut)] pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut, seeds = [b"state"], bump = state.bump)] pub state: Account<'info, State>,
    #[account(mut)] pub pool: Account<'info, Pool>,
    #[account(init_if_needed, payer = user, space = 8 + 32 + 32 + 8 + 8 + 8 + 8 + 1, seeds = [b"user", user.key().as_ref(), pool.key().as_ref()], bump)]
    pub user_account: Account<'info, UserAccount>,
    #[account(mut)] pub user: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut, seeds = [b"state"], bump = state.bump)] pub state: Account<'info, State>,
    #[account(mut)] pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"user", user.key().as_ref(), pool.key().as_ref()], bump = user_account.bump, has_one = owner @ ErrorCode::Unauthorized)]
    pub user_account: Account<'info, UserAccount>,
    #[account(mut)] pub owner: Signer<'info>,
    /// CHECK: lamport receiver, verified by has_one = owner constraint
    #[account(mut, address = owner.key())] pub user: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Harvest<'info> {
    #[account(mut, seeds = [b"state"], bump = state.bump)] pub state: Account<'info, State>,
    #[account(mut)] pub pool: Account<'info, Pool>,
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct Scratch<'info> {
    #[account(mut, seeds = [b"state"], bump = state.bump)] pub state: Account<'info, State>,
    #[account(mut)] pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"user", user.key().as_ref(), pool.key().as_ref()], bump = user_account.bump)]
    pub user_account: Account<'info, UserAccount>,
    pub user: Signer<'info>,
}

#[account]
pub struct State { pub authority: Pubkey, pub total_deposits: u64, pub total_yield: u64, pub total_scratches: u64, pub bump: u8 }
#[account]
pub struct Pool { pub tier: u64, pub pool_id: u8, pub total_deposits: u64, pub prize_balance: u64, pub bump: u8 }
#[account]
pub struct UserAccount { pub owner: Pubkey, pub pool: Pubkey, pub tier: u64, pub principal: u64, pub scratches_available: u64, pub rewards_won: u64, pub bump: u8 }

#[error_code]
pub enum ErrorCode {
    #[msg("Invalid tier")] InvalidTier,
    #[msg("Invalid pool")] InvalidPool,
    #[msg("Invalid amount")] InvalidAmount,
    #[msg("No scratches left")] NoScratches,
    #[msg("Unauthorized")] Unauthorized,
}
