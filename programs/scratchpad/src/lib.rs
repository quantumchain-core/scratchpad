use anchor_lang::prelude::*;
#[cfg(not(feature = "local-testing"))]
use anchor_lang::solana_program::bpf_loader_upgradeable;
use anchor_lang::solana_program::{
    hash::hashv,
    instruction::{AccountMeta, Instruction},
    program::{invoke, invoke_signed},
    system_instruction,
    sysvar::rent::Rent,
};
use anchor_lang::system_program;

declare_id!("2i3siASbj338jUHEbUfJbAXBxpVGLRKhbkNSjvFkhTHE");

const TOKEN_PROGRAM_ID: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const SLOT_HASHES_ID: Pubkey = pubkey!("SysvarS1otHashes111111111111111111111111111");
const TOKEN_ACCOUNT_SIZE: usize = 165;
const REGISTRY_CAPACITY: usize = 16;
const WINNER_BATCH_SIZE: usize = 20;
const SCRATCH_BATCH_SIZE: usize = 20;
const USDC_DECIMALS: u32 = 6;
const FAUCET_AMOUNT: u64 = 100_000_000;

const PHASE_DEPOSIT: u8 = 0;
const PHASE_EXTENDED: u8 = 1;
const PHASE_LOCKED: u8 = 2;
const PHASE_DRAWN: u8 = 3;
const PHASE_WITHDRAW: u8 = 4;
const PHASE_CANCELLED: u8 = 5;
const PHASE_CLOSED: u8 = 6;

#[cfg(feature = "devnet")]
const MIN_ENTRIES: u64 = 2;
#[cfg(not(feature = "devnet"))]
const MIN_ENTRIES: u64 = 20;
#[cfg(feature = "devnet")]
const MIN_WALLETS: u64 = 1;
#[cfg(not(feature = "devnet"))]
const MIN_WALLETS: u64 = 10;

#[program]
pub mod scratchpad {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, usdc_mint: Pubkey) -> Result<()> {
        validate_upgrade_authority(
            &ctx.accounts.program_data.to_account_info(),
            ctx.program_id,
            &ctx.accounts.authority.key(),
        )?;
        require_keys_eq!(
            ctx.accounts.usdc_mint.key(),
            usdc_mint,
            ScratchpadError::InvalidMint
        );
        validate_mint(&ctx.accounts.usdc_mint.to_account_info())?;

        let state = &mut ctx.accounts.state;
        state.authority = ctx.accounts.authority.key();
        state.usdc_mint = usdc_mint;
        state.bump = ctx.bumps.state;
        Ok(())
    }

    pub fn faucet(ctx: Context<Faucet>) -> Result<()> {
        require!(cfg!(feature = "devnet"), ScratchpadError::FaucetDisabled);
        require_keys_eq!(
            ctx.accounts.state.usdc_mint,
            ctx.accounts.usdc_mint.key(),
            ScratchpadError::InvalidMint
        );
        validate_mint(&ctx.accounts.usdc_mint.to_account_info())?;
        validate_mint_authority(
            &ctx.accounts.usdc_mint.to_account_info(),
            ctx.accounts.mint_authority.key(),
        )?;
        validate_token_account(
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.owner.key(),
        )?;

        let bump = [ctx.bumps.mint_authority];
        let signer_seeds: &[&[u8]] = &[b"mint_authority", &bump];
        mint_tokens(
            &ctx.accounts.usdc_mint.to_account_info(),
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.mint_authority.to_account_info(),
            &ctx.accounts.token_program.to_account_info(),
            FAUCET_AMOUNT,
            &[signer_seeds],
        )?;
        Ok(())
    }

    pub fn create_pool(ctx: Context<CreatePool>, tier: u64, lock_type: u8) -> Result<()> {
        require!(valid_tier(tier), ScratchpadError::InvalidTier);
        require!(lock_type < 4, ScratchpadError::InvalidLock);
        require_keys_eq!(
            ctx.accounts.state.authority,
            ctx.accounts.authority.key(),
            ScratchpadError::Unauthorized
        );
        require_keys_eq!(
            ctx.accounts.state.usdc_mint,
            ctx.accounts.usdc_mint.key(),
            ScratchpadError::InvalidMint
        );
        validate_mint(&ctx.accounts.usdc_mint.to_account_info())?;

        let now = Clock::get()?.unix_timestamp;
        let (deposit_duration, lock_duration, withdraw_duration) = epoch_durations(lock_type)?;
        let pool_key = ctx.accounts.pool.key();
        require_keys_neq!(
            ctx.accounts.deposit_vault.key(),
            ctx.accounts.prize_vault.key(),
            ScratchpadError::InvalidTokenAccount
        );
        let deposit_balance = validate_token_account(
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &pool_key,
        )?;
        let prize_balance = validate_token_account(
            &ctx.accounts.prize_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &pool_key,
        )?;
        require!(deposit_balance == 0, ScratchpadError::InvalidTokenAccount);

        {
            let pool = &mut ctx.accounts.pool;
            pool.tier = tier;
            pool.lock_type = lock_type;
            pool.current_epoch = 0;
            pool.prize_balance = prize_balance;
            pool.reserved_prizes = 0;
            pool.total_principal = 0;
            pool.deposit_vault = ctx.accounts.deposit_vault.key();
            pool.prize_vault = ctx.accounts.prize_vault.key();
            pool.registry_count = 0;
            pool.bump = ctx.bumps.pool;
        }

        let epoch = &mut ctx.accounts.epoch;
        epoch.pool = pool_key;
        epoch.epoch_number = 0;
        epoch.phase = PHASE_DEPOSIT;
        epoch.deposit_end = now
            .checked_add(deposit_duration)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        epoch.lock_end = epoch
            .deposit_end
            .checked_add(lock_duration)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        epoch.withdraw_end = epoch
            .lock_end
            .checked_add(withdraw_duration)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        epoch.total_entries = 0;
        epoch.unique_wallets = 0;
        epoch.total_principal = 0;
        epoch.prize_amount = 0;
        epoch.random_seed = [0; 32];
        epoch.rollover_cursor = 0;
        epoch.assignment_cursor = 0;
        epoch.assigned_entries = 0;
        epoch.winner_count = 0;
        epoch.winners_generated = 0;
        epoch.winner_nonce = 0;
        epoch.prize_claimed = 0;
        epoch.rollover_complete = true;
        epoch.entries_assigned = false;
        epoch.extension_used = false;
        epoch.bump = ctx.bumps.epoch;
        Ok(())
    }

    pub fn deposit(ctx: Context<Deposit>, units: u64) -> Result<()> {
        require!(units > 0, ScratchpadError::InvalidAmount);
        require!(
            ctx.accounts.epoch.phase == PHASE_DEPOSIT || ctx.accounts.epoch.phase == PHASE_EXTENDED,
            ScratchpadError::WrongPhase
        );
        require!(
            ctx.accounts.epoch.rollover_complete,
            ScratchpadError::RolloverIncomplete
        );
        require!(
            !ctx.accounts.epoch.entries_assigned,
            ScratchpadError::WrongPhase
        );
        require!(
            Clock::get()?.unix_timestamp < ctx.accounts.epoch.deposit_end,
            ScratchpadError::DepositClosed
        );

        let expected_registry_page = if ctx.accounts.position.registered {
            ctx.accounts.position.registry_page
        } else {
            ctx.accounts.pool.registry_count / REGISTRY_CAPACITY as u64
        };
        if ctx.accounts.registry_page.pool != Pubkey::default() {
            require_keys_eq!(
                ctx.accounts.registry_page.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                ctx.accounts.registry_page.page_index == expected_registry_page,
                ScratchpadError::InvalidRegistryPage
            );
        }

        let tier_amount = tier_amount(ctx.accounts.pool.tier)?;
        let amount = tier_amount
            .checked_mul(units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        validate_token_account(
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.owner.key(),
        )?;
        validate_token_account(
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;
        transfer_user_tokens(
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.owner.to_account_info(),
            &ctx.accounts.token_program.to_account_info(),
            amount,
        )?;

        let is_new_position = !ctx.accounts.position.registered;
        if is_new_position {
            let page = &mut ctx.accounts.registry_page;
            if page.pool == Pubkey::default() {
                page.pool = ctx.accounts.pool.key();
                page.page_index = expected_registry_page;
                page.owners = Vec::new();
                page.bump = ctx.bumps.registry_page;
            }
            require_keys_eq!(
                page.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                page.owners.len() < REGISTRY_CAPACITY,
                ScratchpadError::InvalidRegistryPage
            );
            let slot = page.owners.len();
            page.owners.push(ctx.accounts.owner.key());

            let registry_slot =
                u8::try_from(slot).map_err(|_| error!(ScratchpadError::InvalidRegistryPage))?;
            register_position(
                &mut ctx.accounts.position,
                ctx.accounts.owner.key(),
                ctx.accounts.pool.key(),
                expected_registry_page,
                registry_slot,
                ctx.bumps.position,
            );
            ctx.accounts.pool.registry_count = ctx
                .accounts
                .pool
                .registry_count
                .checked_add(1)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        } else {
            require!(
                ctx.accounts.registry_page.pool == ctx.accounts.pool.key()
                    && ctx.accounts.registry_page.page_index == expected_registry_page,
                ScratchpadError::InvalidRegistryPage
            );
            require_keys_eq!(
                ctx.accounts.position.owner,
                ctx.accounts.owner.key(),
                ScratchpadError::Unauthorized
            );
            require_keys_eq!(
                ctx.accounts.position.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidPool
            );
            let slot = usize::from(ctx.accounts.position.registry_slot);
            require!(
                ctx.accounts.registry_page.owners.get(slot) == Some(&ctx.accounts.owner.key()),
                ScratchpadError::InvalidRegistryPage
            );
        }

        let user_epoch = &mut ctx.accounts.user_epoch;
        if user_epoch.user == Pubkey::default() {
            user_epoch.user = ctx.accounts.owner.key();
            user_epoch.epoch = ctx.accounts.epoch.key();
            user_epoch.entry_start = 0;
            user_epoch.units = 0;
            user_epoch.scratch_cursor = 0;
            user_epoch.scratched = false;
            user_epoch.entry_assigned = false;
            user_epoch.prize_won = 0;
            user_epoch.refund_claimed = false;
            user_epoch.bump = ctx.bumps.user_epoch;
        }
        require_keys_eq!(
            user_epoch.user,
            ctx.accounts.owner.key(),
            ScratchpadError::Unauthorized
        );
        require_keys_eq!(
            user_epoch.epoch,
            ctx.accounts.epoch.key(),
            ScratchpadError::InvalidEpoch
        );
        if user_epoch.units == 0 {
            ctx.accounts.epoch.unique_wallets = ctx
                .accounts
                .epoch
                .unique_wallets
                .checked_add(1)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }
        user_epoch.units = user_epoch
            .units
            .checked_add(units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        user_epoch.entry_assigned = false;
        ctx.accounts.position.units = ctx
            .accounts
            .position
            .units
            .checked_add(units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;

        ctx.accounts.epoch.total_entries = ctx
            .accounts
            .epoch
            .total_entries
            .checked_add(units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.epoch.total_principal = ctx
            .accounts
            .epoch
            .total_principal
            .checked_add(amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.pool.total_principal = ctx
            .accounts
            .pool
            .total_principal
            .checked_add(amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        Ok(())
    }

    pub fn close_deposit_window(ctx: Context<CloseDepositWindow>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let epoch = &mut ctx.accounts.epoch;
        require!(
            epoch.phase == PHASE_DEPOSIT || epoch.phase == PHASE_EXTENDED,
            ScratchpadError::WrongPhase
        );
        require!(epoch.rollover_complete, ScratchpadError::RolloverIncomplete);
        require!(now >= epoch.deposit_end, ScratchpadError::DepositWindowOpen);

        if epoch.total_entries >= MIN_ENTRIES && epoch.unique_wallets >= MIN_WALLETS {
            let (_, lock_duration, withdraw_duration) =
                epoch_durations(ctx.accounts.pool.lock_type)?;
            epoch.phase = PHASE_LOCKED;
            epoch.lock_end = now
                .checked_add(lock_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            epoch.withdraw_end = epoch
                .lock_end
                .checked_add(withdraw_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            epoch.assignment_cursor = 0;
            epoch.assigned_entries = 0;
            epoch.entries_assigned = false;
        } else if epoch.phase == PHASE_DEPOSIT && !epoch.extension_used {
            let extension = deposit_duration(ctx.accounts.pool.lock_type)?
                .checked_div(2)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            epoch.deposit_end = now
                .checked_add(extension)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            epoch.extension_used = true;
            epoch.phase = PHASE_EXTENDED;
        } else {
            epoch.phase = PHASE_CANCELLED;
            epoch.entries_assigned = false;
        }
        Ok(())
    }

    pub fn assign_entries_batch(ctx: Context<AssignEntriesBatch>, page_index: u64) -> Result<()> {
        let epoch_key = ctx.accounts.epoch.key();
        let epoch = &mut ctx.accounts.epoch;
        require!(epoch.phase == PHASE_LOCKED, ScratchpadError::WrongPhase);
        require!(
            !epoch.entries_assigned,
            ScratchpadError::EntriesAlreadyAssigned
        );
        require!(
            page_index == epoch.assignment_cursor / REGISTRY_CAPACITY as u64,
            ScratchpadError::InvalidRegistryPage
        );
        require_keys_eq!(
            ctx.accounts.registry_page.pool,
            ctx.accounts.pool.key(),
            ScratchpadError::InvalidRegistryPage
        );
        require!(
            ctx.accounts.registry_page.page_index == page_index,
            ScratchpadError::InvalidRegistryPage
        );
        require!(
            ctx.remaining_accounts.len() == ctx.accounts.registry_page.owners.len(),
            ScratchpadError::InvalidRemainingAccounts
        );

        for (index, user_epoch_info) in ctx.remaining_accounts.iter().enumerate() {
            let owner = ctx.accounts.registry_page.owners[index];
            let (expected, _) = Pubkey::find_program_address(
                &[b"user_epoch", owner.as_ref(), epoch_key.as_ref()],
                ctx.program_id,
            );
            require_keys_eq!(
                *user_epoch_info.key,
                expected,
                ScratchpadError::InvalidRemainingAccounts
            );
            require_keys_eq!(
                *user_epoch_info.owner,
                *ctx.program_id,
                ScratchpadError::InvalidUserEpoch
            );

            let mut data = user_epoch_info.try_borrow_mut_data()?;
            let mut input: &[u8] = &data;
            let mut user_epoch = UserEpoch::try_deserialize(&mut input)?;
            require_keys_eq!(user_epoch.user, owner, ScratchpadError::InvalidUserEpoch);
            require_keys_eq!(
                user_epoch.epoch,
                epoch_key,
                ScratchpadError::InvalidUserEpoch
            );
            user_epoch.entry_start = epoch.assigned_entries;
            user_epoch.entry_assigned = true;
            epoch.assigned_entries = epoch
                .assigned_entries
                .checked_add(user_epoch.units)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            let mut output: &mut [u8] = &mut data;
            user_epoch.try_serialize(&mut output)?;
        }

        epoch.assignment_cursor = epoch
            .assignment_cursor
            .checked_add(ctx.accounts.registry_page.owners.len() as u64)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        if epoch.assignment_cursor >= ctx.accounts.pool.registry_count {
            require!(
                epoch.assigned_entries == epoch.total_entries,
                ScratchpadError::EntryCountMismatch
            );
            epoch.entries_assigned = true;
        }
        Ok(())
    }

    pub fn draw(ctx: Context<Draw>) -> Result<()> {
        let epoch = &mut ctx.accounts.epoch;
        require!(epoch.phase == PHASE_LOCKED, ScratchpadError::WrongPhase);
        require!(epoch.entries_assigned, ScratchpadError::EntriesNotAssigned);
        let now = Clock::get()?.unix_timestamp;
        require!(now >= epoch.lock_end, ScratchpadError::LockActive);
        require!(epoch.total_entries > 0, ScratchpadError::NoEntries);
        let actual_prize_balance = validate_token_account(
            &ctx.accounts.prize_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;
        let accounted_balance = ctx
            .accounts
            .pool
            .prize_balance
            .checked_add(ctx.accounts.pool.reserved_prizes)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        require!(
            actual_prize_balance >= accounted_balance,
            ScratchpadError::InsufficientPrizeBalance
        );
        let raw_seed: [u8; 32] = {
            #[cfg(feature = "devnet")]
            {
                latest_slot_hash(&ctx.accounts.slot_hashes.to_account_info())?
            }
            #[cfg(not(feature = "devnet"))]
            {
                return err!(ScratchpadError::SwitchboardUnavailable);
            }
        };
        let epoch_number = epoch.epoch_number.to_le_bytes();
        epoch.random_seed = hashv(&[&raw_seed, epoch.key().as_ref(), &epoch_number]).to_bytes();
        epoch.winner_count = winner_count(epoch.total_entries);
        epoch.winners_generated = 0;
        epoch.winner_nonce = 0;
        epoch.prize_claimed = 0;
        epoch.prize_amount = ctx.accounts.pool.prize_balance;
        ctx.accounts.pool.prize_balance = 0;
        ctx.accounts.pool.reserved_prizes = ctx
            .accounts
            .pool
            .reserved_prizes
            .checked_add(epoch.prize_amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        let (_, _, withdraw_duration) = epoch_durations(ctx.accounts.pool.lock_type)?;
        epoch.withdraw_end = now
            .checked_add(withdraw_duration)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        epoch.phase = PHASE_DRAWN;
        Ok(())
    }

    pub fn select_winners_batch<'info>(
        ctx: Context<'_, '_, '_, 'info, SelectWinnersBatch<'info>>,
    ) -> Result<()> {
        let epoch = &mut ctx.accounts.epoch;
        let epoch_key = epoch.key();
        require_winner_selection_open(epoch.phase)?;
        require!(
            epoch.winners_generated < epoch.winner_count,
            ScratchpadError::WinnersComplete
        );
        require!(
            !ctx.remaining_accounts.is_empty() && ctx.remaining_accounts.len() <= WINNER_BATCH_SIZE,
            ScratchpadError::InvalidRemainingAccounts
        );

        for winner_info in ctx.remaining_accounts.iter() {
            if epoch.winners_generated >= epoch.winner_count {
                break;
            }
            let nonce = epoch.winner_nonce.to_le_bytes();
            let candidate_hash = hashv(&[&epoch.random_seed, &nonce]).to_bytes();
            let ticket = u64::from_le_bytes(
                candidate_hash[..8]
                    .try_into()
                    .map_err(|_| error!(ScratchpadError::InvalidRandomness))?,
            ) % epoch.total_entries;
            let ticket_bytes = ticket.to_le_bytes();
            let (expected, bump) = Pubkey::find_program_address(
                &[b"winner", epoch_key.as_ref(), &ticket_bytes],
                ctx.program_id,
            );
            require_keys_eq!(
                *winner_info.key,
                expected,
                ScratchpadError::InvalidRemainingAccounts
            );

            if winner_info.owner == ctx.program_id {
                let data = winner_info.try_borrow_data()?;
                let mut input: &[u8] = &data;
                let existing = Winner::try_deserialize(&mut input)?;
                require_keys_eq!(existing.epoch, epoch.key(), ScratchpadError::InvalidWinner);
                require!(
                    existing.entry_index == ticket,
                    ScratchpadError::InvalidWinner
                );
            } else {
                require_keys_eq!(
                    *winner_info.owner,
                    system_program::ID,
                    ScratchpadError::InvalidWinner
                );
                let rank = epoch.winners_generated;
                let reward = winner_reward(epoch.prize_amount, epoch.winner_count, rank)?;
                let ticket_bump = [bump];
                let signer_seeds: &[&[u8]] =
                    &[b"winner", epoch_key.as_ref(), &ticket_bytes, &ticket_bump];
                create_program_account(
                    &ctx.accounts.cranker.to_account_info(),
                    winner_info,
                    &ctx.accounts.system_program.to_account_info(),
                    ctx.program_id,
                    Winner::SPACE,
                    signer_seeds,
                )?;
                let winner = Winner {
                    epoch: epoch.key(),
                    entry_index: ticket,
                    rank,
                    reward,
                    bump,
                };
                let mut data = winner_info.try_borrow_mut_data()?;
                let mut output: &mut [u8] = &mut data;
                winner.try_serialize(&mut output)?;
                epoch.winners_generated = epoch
                    .winners_generated
                    .checked_add(1)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
            }
            epoch.winner_nonce = epoch
                .winner_nonce
                .checked_add(1)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }
        Ok(())
    }

    pub fn scratch(ctx: Context<Scratch>) -> Result<()> {
        let epoch = &mut ctx.accounts.epoch;
        require!(
            epoch.phase == PHASE_DRAWN || epoch.phase == PHASE_WITHDRAW,
            ScratchpadError::WrongPhase
        );
        require!(
            epoch.winners_generated == epoch.winner_count,
            ScratchpadError::WinnersIncomplete
        );
        let user_epoch = &mut ctx.accounts.user_epoch;
        require_keys_eq!(
            user_epoch.user,
            ctx.accounts.owner.key(),
            ScratchpadError::Unauthorized
        );
        require_keys_eq!(
            user_epoch.epoch,
            epoch.key(),
            ScratchpadError::InvalidUserEpoch
        );
        require!(
            user_epoch.entry_assigned,
            ScratchpadError::EntriesNotAssigned
        );
        require!(!user_epoch.scratched, ScratchpadError::AlreadyScratched);

        let remaining = user_epoch
            .units
            .checked_sub(user_epoch.scratch_cursor)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        let batch_len = usize::try_from(remaining.min(SCRATCH_BATCH_SIZE as u64))
            .map_err(|_| error!(ScratchpadError::ArithmeticOverflow))?;
        require!(
            ctx.remaining_accounts.len() == batch_len,
            ScratchpadError::InvalidRemainingAccounts
        );

        for (offset, winner_info) in ctx.remaining_accounts.iter().enumerate() {
            let relative = user_epoch
                .scratch_cursor
                .checked_add(offset as u64)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            let ticket = user_epoch
                .entry_start
                .checked_add(relative)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            let ticket_bytes = ticket.to_le_bytes();
            let (expected, _) = Pubkey::find_program_address(
                &[b"winner", epoch.key().as_ref(), &ticket_bytes],
                ctx.program_id,
            );
            require_keys_eq!(
                *winner_info.key,
                expected,
                ScratchpadError::InvalidRemainingAccounts
            );
            if winner_info.owner == ctx.program_id {
                let data = winner_info.try_borrow_data()?;
                let mut input: &[u8] = &data;
                let winner = Winner::try_deserialize(&mut input)?;
                require_keys_eq!(winner.epoch, epoch.key(), ScratchpadError::InvalidWinner);
                require!(winner.entry_index == ticket, ScratchpadError::InvalidWinner);
                user_epoch.prize_won = user_epoch
                    .prize_won
                    .checked_add(winner.reward)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                ctx.accounts.position.winnings = ctx
                    .accounts
                    .position
                    .winnings
                    .checked_add(winner.reward)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                epoch.prize_claimed = epoch
                    .prize_claimed
                    .checked_add(winner.reward)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
            } else {
                require_keys_eq!(
                    *winner_info.owner,
                    system_program::ID,
                    ScratchpadError::InvalidWinner
                );
            }
        }

        user_epoch.scratch_cursor = user_epoch
            .scratch_cursor
            .checked_add(batch_len as u64)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        if user_epoch.scratch_cursor == user_epoch.units {
            user_epoch.scratched = true;
        }
        Ok(())
    }

    pub fn withdraw(ctx: Context<Withdraw>) -> Result<()> {
        let phase = ctx.accounts.epoch.phase;
        let now = Clock::get()?.unix_timestamp;
        let early_exit = phase == PHASE_LOCKED;
        if early_exit {
            require!(
                ctx.accounts.epoch.entries_assigned,
                ScratchpadError::EntriesNotAssigned
            );
        }
        require!(
            early_exit
                || (phase == PHASE_DRAWN || phase == PHASE_WITHDRAW)
                    && now <= ctx.accounts.epoch.withdraw_end,
            ScratchpadError::WrongPhase
        );
        if !early_exit {
            require!(
                now >= ctx.accounts.epoch.lock_end,
                ScratchpadError::LockActive
            );
            ctx.accounts.epoch.phase = PHASE_WITHDRAW;
        }

        let principal = tier_amount(ctx.accounts.pool.tier)?
            .checked_mul(ctx.accounts.position.units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        let winnings = if early_exit {
            0
        } else {
            ctx.accounts.position.winnings
        };
        require!(
            principal > 0 || winnings > 0,
            ScratchpadError::NothingToWithdraw
        );

        validate_token_account(
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.owner.key(),
        )?;
        validate_token_account(
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;
        validate_token_account(
            &ctx.accounts.prize_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;

        let mut penalty = 0;
        let mut principal_returned = principal;
        if early_exit {
            penalty = principal
                .checked_div(10)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            principal_returned = principal
                .checked_sub(penalty)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }
        let tier_bytes = ctx.accounts.pool.tier.to_le_bytes();
        let lock_type = [ctx.accounts.pool.lock_type];
        let pool_bump = [ctx.accounts.pool.bump];
        let pool_seeds: &[&[u8]] = &[b"pool", &tier_bytes, &lock_type, &pool_bump];
        let pool_signer: &[&[&[u8]]] = &[pool_seeds];

        if principal_returned > 0 {
            transfer_pool_tokens(
                &ctx.accounts.deposit_vault.to_account_info(),
                &ctx.accounts.user_tokens.to_account_info(),
                &ctx.accounts.pool.to_account_info(),
                &ctx.accounts.token_program.to_account_info(),
                principal_returned,
                pool_signer,
            )?;
        }
        if penalty > 0 {
            transfer_pool_tokens(
                &ctx.accounts.deposit_vault.to_account_info(),
                &ctx.accounts.prize_vault.to_account_info(),
                &ctx.accounts.pool.to_account_info(),
                &ctx.accounts.token_program.to_account_info(),
                penalty,
                pool_signer,
            )?;
            ctx.accounts.pool.prize_balance = ctx
                .accounts
                .pool
                .prize_balance
                .checked_add(penalty)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }
        if winnings > 0 {
            transfer_pool_tokens(
                &ctx.accounts.prize_vault.to_account_info(),
                &ctx.accounts.user_tokens.to_account_info(),
                &ctx.accounts.pool.to_account_info(),
                &ctx.accounts.token_program.to_account_info(),
                winnings,
                pool_signer,
            )?;
            ctx.accounts.pool.reserved_prizes = ctx
                .accounts
                .pool
                .reserved_prizes
                .checked_sub(winnings)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }

        ctx.accounts.pool.total_principal = ctx
            .accounts
            .pool
            .total_principal
            .checked_sub(principal)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.epoch.total_principal = ctx
            .accounts
            .epoch
            .total_principal
            .checked_sub(principal)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.position.units = 0;
        if !early_exit {
            ctx.accounts.position.winnings = 0;
        }
        if ctx.accounts.position.registered && ctx.accounts.position.units == 0 {
            remove_from_registry(
                &mut ctx.accounts.pool,
                &mut ctx.accounts.position,
                &ctx.accounts.registry_page.to_account_info(),
                &ctx.accounts.last_registry_page.to_account_info(),
                &ctx.accounts.moved_position.to_account_info(),
                ctx.program_id,
            )?;
        }
        Ok(())
    }

    pub fn claim_refund(ctx: Context<ClaimRefund>) -> Result<()> {
        require!(
            ctx.accounts.epoch.phase == PHASE_CANCELLED,
            ScratchpadError::WrongPhase
        );
        require_keys_eq!(
            ctx.accounts.user_epoch.user,
            ctx.accounts.owner.key(),
            ScratchpadError::Unauthorized
        );
        require_keys_eq!(
            ctx.accounts.user_epoch.epoch,
            ctx.accounts.epoch.key(),
            ScratchpadError::InvalidUserEpoch
        );
        require!(
            !ctx.accounts.user_epoch.refund_claimed,
            ScratchpadError::RefundAlreadyClaimed
        );

        let amount = tier_amount(ctx.accounts.pool.tier)?
            .checked_mul(ctx.accounts.user_epoch.units)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        require!(amount > 0, ScratchpadError::NothingToRefund);
        validate_token_account(
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.owner.key(),
        )?;
        validate_token_account(
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;

        if ctx.accounts.position.registered
            && (ctx.accounts.pool.current_epoch == ctx.accounts.epoch.epoch_number
                || !ctx.accounts.epoch.rollover_complete)
        {
            ctx.accounts.position.units = 0;
        }

        let tier_bytes = ctx.accounts.pool.tier.to_le_bytes();
        let lock_type = [ctx.accounts.pool.lock_type];
        let pool_bump = [ctx.accounts.pool.bump];
        let pool_seeds: &[&[u8]] = &[b"pool", &tier_bytes, &lock_type, &pool_bump];
        let pool_signer: &[&[&[u8]]] = &[pool_seeds];
        transfer_pool_tokens(
            &ctx.accounts.deposit_vault.to_account_info(),
            &ctx.accounts.user_tokens.to_account_info(),
            &ctx.accounts.pool.to_account_info(),
            &ctx.accounts.token_program.to_account_info(),
            amount,
            pool_signer,
        )?;
        ctx.accounts.pool.total_principal = ctx
            .accounts
            .pool
            .total_principal
            .checked_sub(amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.epoch.total_principal = ctx
            .accounts
            .epoch
            .total_principal
            .checked_sub(amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.user_epoch.refund_claimed = true;
        if ctx.accounts.position.registered && ctx.accounts.position.units == 0 {
            remove_from_registry(
                &mut ctx.accounts.pool,
                &mut ctx.accounts.position,
                &ctx.accounts.registry_page.to_account_info(),
                &ctx.accounts.last_registry_page.to_account_info(),
                &ctx.accounts.moved_position.to_account_info(),
                ctx.program_id,
            )?;
        }
        Ok(())
    }

    pub fn fund_prize(ctx: Context<FundPrize>, amount: u64) -> Result<()> {
        require!(amount > 0, ScratchpadError::InvalidAmount);
        validate_token_account(
            &ctx.accounts.funder_tokens.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.funder.key(),
        )?;
        validate_token_account(
            &ctx.accounts.prize_vault.to_account_info(),
            &ctx.accounts.state.usdc_mint,
            &ctx.accounts.pool.key(),
        )?;
        transfer_user_tokens(
            &ctx.accounts.funder_tokens.to_account_info(),
            &ctx.accounts.prize_vault.to_account_info(),
            &ctx.accounts.funder.to_account_info(),
            &ctx.accounts.token_program.to_account_info(),
            amount,
        )?;
        ctx.accounts.pool.prize_balance = ctx
            .accounts
            .pool
            .prize_balance
            .checked_add(amount)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        Ok(())
    }

    pub fn close_epoch(ctx: Context<CloseEpoch>, next_epoch_number: u64) -> Result<()> {
        require!(
            next_epoch_number
                == ctx
                    .accounts
                    .pool
                    .current_epoch
                    .checked_add(1)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?,
            ScratchpadError::InvalidEpoch
        );
        let now = Clock::get()?.unix_timestamp;
        let cancelled = ctx.accounts.source_epoch.phase == PHASE_CANCELLED;
        if cancelled {
            require!(
                !ctx.accounts.source_epoch.rollover_complete
                    || ctx.accounts.source_epoch.rollover_cursor == 0,
                ScratchpadError::WrongPhase
            );
        } else {
            require!(
                ctx.accounts.source_epoch.phase == PHASE_WITHDRAW
                    || ctx.accounts.source_epoch.phase == PHASE_DRAWN,
                ScratchpadError::WrongPhase
            );
            require!(
                now >= ctx.accounts.source_epoch.withdraw_end,
                ScratchpadError::WithdrawWindowOpen
            );
            require_winners_complete(
                ctx.accounts.source_epoch.winners_generated,
                ctx.accounts.source_epoch.winner_count,
            )?;
            ctx.accounts.source_epoch.phase = PHASE_CLOSED;
        }

        let unclaimed = ctx
            .accounts
            .source_epoch
            .prize_amount
            .checked_sub(ctx.accounts.source_epoch.prize_claimed)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.pool.reserved_prizes = ctx
            .accounts
            .pool
            .reserved_prizes
            .checked_sub(unclaimed)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;
        ctx.accounts.pool.prize_balance = ctx
            .accounts
            .pool
            .prize_balance
            .checked_add(unclaimed)
            .ok_or(ScratchpadError::ArithmeticOverflow)?;

        let (deposit_duration, lock_duration, withdraw_duration) =
            epoch_durations(ctx.accounts.pool.lock_type)?;
        let next = &mut ctx.accounts.next_epoch;
        next.pool = ctx.accounts.pool.key();
        next.epoch_number = next_epoch_number;
        next.phase = PHASE_DEPOSIT;
        let rollover_complete = ctx.accounts.pool.registry_count == 0;
        next.deposit_end = if rollover_complete {
            now.checked_add(deposit_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?
        } else {
            0
        };
        next.lock_end = if rollover_complete {
            next.deposit_end
                .checked_add(lock_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?
        } else {
            0
        };
        next.withdraw_end = if rollover_complete {
            next.lock_end
                .checked_add(withdraw_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?
        } else {
            0
        };
        next.total_entries = 0;
        next.unique_wallets = 0;
        next.total_principal = 0;
        next.prize_amount = 0;
        next.random_seed = [0; 32];
        next.rollover_cursor = 0;
        next.assignment_cursor = 0;
        next.assigned_entries = 0;
        next.winner_count = 0;
        next.winners_generated = 0;
        next.winner_nonce = 0;
        next.prize_claimed = 0;
        next.rollover_complete = rollover_complete;
        next.entries_assigned = false;
        next.extension_used = false;
        next.bump = ctx.bumps.next_epoch;

        ctx.accounts.source_epoch.rollover_cursor = 0;
        ctx.accounts.source_epoch.rollover_complete = ctx.accounts.pool.registry_count == 0;
        ctx.accounts.pool.current_epoch = next_epoch_number;
        Ok(())
    }

    pub fn rollover_batch<'info>(
        ctx: Context<'_, '_, '_, 'info, RolloverBatch<'info>>,
        source_epoch_number: u64,
        page_index: u64,
    ) -> Result<()> {
        let next_epoch_key = ctx.accounts.next_epoch.key();
        require!(
            source_epoch_number
                .checked_add(1)
                .ok_or(ScratchpadError::ArithmeticOverflow)?
                == ctx.accounts.pool.current_epoch,
            ScratchpadError::InvalidEpoch
        );
        require!(
            ctx.accounts.source_epoch.phase == PHASE_CLOSED
                || ctx.accounts.source_epoch.phase == PHASE_CANCELLED,
            ScratchpadError::WrongPhase
        );
        require!(
            !ctx.accounts.source_epoch.rollover_complete,
            ScratchpadError::RolloverComplete
        );

        let cancelled = ctx.accounts.source_epoch.phase == PHASE_CANCELLED;
        if cancelled {
            let last_index = ctx
                .accounts
                .pool
                .registry_count
                .checked_sub(1)
                .ok_or(ScratchpadError::InvalidRegistryPage)?;
            let expected_page = last_index / REGISTRY_CAPACITY as u64;
            require!(
                page_index == expected_page,
                ScratchpadError::InvalidRegistryPage
            );
            require_keys_eq!(
                ctx.accounts.registry_page.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                ctx.accounts.registry_page.page_index == page_index,
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                ctx.remaining_accounts.len() == 1,
                ScratchpadError::InvalidRemainingAccounts
            );

            let last_slot = usize::try_from(last_index % REGISTRY_CAPACITY as u64)
                .map_err(|_| error!(ScratchpadError::InvalidRegistryPage))?;
            require!(
                ctx.accounts.registry_page.owners.len() == last_slot + 1,
                ScratchpadError::InvalidRegistryPage
            );
            let owner = *ctx
                .accounts
                .registry_page
                .owners
                .get(last_slot)
                .ok_or(ScratchpadError::InvalidRegistryPage)?;
            let position_info = &ctx.remaining_accounts[0];
            let (expected_position, _) = Pubkey::find_program_address(
                &[
                    b"position",
                    owner.as_ref(),
                    ctx.accounts.pool.key().as_ref(),
                ],
                ctx.program_id,
            );
            require_keys_eq!(
                *position_info.key,
                expected_position,
                ScratchpadError::InvalidRemainingAccounts
            );
            require_keys_eq!(
                *position_info.owner,
                *ctx.program_id,
                ScratchpadError::InvalidPosition
            );
            let mut data = position_info.try_borrow_mut_data()?;
            let mut input: &[u8] = &data;
            let mut position = UserPosition::try_deserialize(&mut input)?;
            require_keys_eq!(position.owner, owner, ScratchpadError::InvalidPosition);
            require_keys_eq!(
                position.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidPosition
            );
            position.units = 0;
            position.registered = false;
            position.registry_page = 0;
            position.registry_slot = 0;
            let mut output: &mut [u8] = &mut data;
            position.try_serialize(&mut output)?;
            ctx.accounts
                .registry_page
                .owners
                .pop()
                .ok_or(ScratchpadError::InvalidRegistryPage)?;
            ctx.accounts.pool.registry_count = last_index;
            ctx.accounts.source_epoch.rollover_cursor = ctx
                .accounts
                .source_epoch
                .rollover_cursor
                .checked_add(1)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        } else {
            require!(
                page_index == ctx.accounts.source_epoch.rollover_cursor / REGISTRY_CAPACITY as u64,
                ScratchpadError::InvalidRegistryPage
            );
            require_keys_eq!(
                ctx.accounts.registry_page.pool,
                ctx.accounts.pool.key(),
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                ctx.accounts.registry_page.page_index == page_index,
                ScratchpadError::InvalidRegistryPage
            );
            require!(
                ctx.remaining_accounts.len() == ctx.accounts.registry_page.owners.len() * 2,
                ScratchpadError::InvalidRemainingAccounts
            );

            let unit_amount = tier_amount(ctx.accounts.pool.tier)?;
            for index in 0..ctx.accounts.registry_page.owners.len() {
                let owner = ctx.accounts.registry_page.owners[index];
                let position_info = &ctx.remaining_accounts[index * 2];
                let user_epoch_info = &ctx.remaining_accounts[index * 2 + 1];
                let (position_key, _) = Pubkey::find_program_address(
                    &[
                        b"position",
                        owner.as_ref(),
                        ctx.accounts.pool.key().as_ref(),
                    ],
                    ctx.program_id,
                );
                require_keys_eq!(
                    *position_info.key,
                    position_key,
                    ScratchpadError::InvalidRemainingAccounts
                );
                require_keys_eq!(
                    *position_info.owner,
                    *ctx.program_id,
                    ScratchpadError::InvalidPosition
                );

                let position_data = position_info.try_borrow_data()?;
                let mut position_input: &[u8] = &position_data;
                let position = UserPosition::try_deserialize(&mut position_input)?;
                require_keys_eq!(position.owner, owner, ScratchpadError::InvalidPosition);
                require_keys_eq!(
                    position.pool,
                    ctx.accounts.pool.key(),
                    ScratchpadError::InvalidPosition
                );
                let active_units = position.units;
                drop(position_data);
                if active_units == 0 {
                    continue;
                }

                let (user_epoch_key, user_epoch_bump) = Pubkey::find_program_address(
                    &[b"user_epoch", owner.as_ref(), next_epoch_key.as_ref()],
                    ctx.program_id,
                );
                require_keys_eq!(
                    *user_epoch_info.key,
                    user_epoch_key,
                    ScratchpadError::InvalidRemainingAccounts
                );
                require_keys_eq!(
                    *user_epoch_info.owner,
                    system_program::ID,
                    ScratchpadError::InvalidUserEpoch
                );
                let epoch_position = UserEpoch {
                    user: owner,
                    epoch: next_epoch_key,
                    entry_start: ctx.accounts.next_epoch.assigned_entries,
                    units: active_units,
                    scratch_cursor: 0,
                    scratched: false,
                    entry_assigned: true,
                    prize_won: 0,
                    refund_claimed: false,
                    bump: user_epoch_bump,
                };
                let bump = [user_epoch_bump];
                let signer_seeds: &[&[u8]] = &[
                    b"user_epoch",
                    owner.as_ref(),
                    next_epoch_key.as_ref(),
                    &bump,
                ];
                create_program_account(
                    &ctx.accounts.cranker.to_account_info(),
                    user_epoch_info,
                    &ctx.accounts.system_program.to_account_info(),
                    ctx.program_id,
                    UserEpoch::SPACE,
                    signer_seeds,
                )?;
                let mut data = user_epoch_info.try_borrow_mut_data()?;
                let mut output: &mut [u8] = &mut data;
                epoch_position.try_serialize(&mut output)?;

                let principal = unit_amount
                    .checked_mul(active_units)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                ctx.accounts.next_epoch.total_entries = ctx
                    .accounts
                    .next_epoch
                    .total_entries
                    .checked_add(active_units)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                ctx.accounts.next_epoch.unique_wallets = ctx
                    .accounts
                    .next_epoch
                    .unique_wallets
                    .checked_add(1)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                ctx.accounts.next_epoch.total_principal = ctx
                    .accounts
                    .next_epoch
                    .total_principal
                    .checked_add(principal)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
                ctx.accounts.next_epoch.assigned_entries = ctx
                    .accounts
                    .next_epoch
                    .assigned_entries
                    .checked_add(active_units)
                    .ok_or(ScratchpadError::ArithmeticOverflow)?;
            }
            ctx.accounts.source_epoch.rollover_cursor = ctx
                .accounts
                .source_epoch
                .rollover_cursor
                .checked_add(ctx.accounts.registry_page.owners.len() as u64)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }

        if ctx.accounts.pool.registry_count == 0
            || (!cancelled
                && ctx.accounts.source_epoch.rollover_cursor >= ctx.accounts.pool.registry_count)
        {
            ctx.accounts.source_epoch.rollover_complete = true;
            ctx.accounts.next_epoch.rollover_complete = true;
            let now = Clock::get()?.unix_timestamp;
            let (deposit_duration, lock_duration, withdraw_duration) =
                epoch_durations(ctx.accounts.pool.lock_type)?;
            ctx.accounts.next_epoch.deposit_end = now
                .checked_add(deposit_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            ctx.accounts.next_epoch.lock_end = ctx
                .accounts
                .next_epoch
                .deposit_end
                .checked_add(lock_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
            ctx.accounts.next_epoch.withdraw_end = ctx
                .accounts
                .next_epoch
                .lock_end
                .checked_add(withdraw_duration)
                .ok_or(ScratchpadError::ArithmeticOverflow)?;
        }
        Ok(())
    }
}

// TODO(mainnet): replace sponsor-funded yield simulation with Kamino lending,
// then add the planned 60/40 Kamino/Marginfi allocation.
#[allow(dead_code)]
fn kamino_yield_integration_todo() -> Result<()> {
    err!(ScratchpadError::YieldIntegrationUnavailable)
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(init, payer = authority, space = 8 + State::INIT_SPACE, seeds = [b"state"], bump)]
    pub state: Account<'info, State>,
    #[account(mut)]
    pub authority: Signer<'info>,
    /// CHECK: The upgradeable-loader ProgramData account is validated in the instruction.
    pub program_data: UncheckedAccount<'info>,
    /// CHECK: The mint's owner and decimals are checked in the instruction.
    pub usdc_mint: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Faucet<'info> {
    #[account(seeds = [b"state"], bump = state.bump, has_one = usdc_mint)]
    pub state: Account<'info, State>,
    /// CHECK: The mint's owner and decimals are checked in the instruction.
    #[account(mut)]
    pub usdc_mint: UncheckedAccount<'info>,
    /// CHECK: This PDA is validated and signs the mint CPI.
    #[account(seeds = [b"mint_authority"], bump)]
    pub mint_authority: UncheckedAccount<'info>,
    /// CHECK: Mint, owner, and token program are validated in the instruction.
    #[account(mut)]
    pub user_tokens: UncheckedAccount<'info>,
    pub owner: Signer<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(tier: u64, lock_type: u8)]
pub struct CreatePool<'info> {
    #[account(seeds = [b"state"], bump = state.bump, has_one = authority, has_one = usdc_mint)]
    pub state: Account<'info, State>,
    #[account(init, payer = authority, space = 8 + Pool::INIT_SPACE, seeds = [b"pool", tier.to_le_bytes().as_ref(), &[lock_type]], bump)]
    pub pool: Account<'info, Pool>,
    #[account(init, payer = authority, space = 8 + Epoch::INIT_SPACE, seeds = [b"epoch", pool.key().as_ref(), 0u64.to_le_bytes().as_ref()], bump)]
    pub epoch: Account<'info, Epoch>,
    /// CHECK: Caller-created token account; mint and Pool PDA authority are validated.
    #[account(mut)]
    pub deposit_vault: UncheckedAccount<'info>,
    /// CHECK: Caller-created token account; mint and Pool PDA authority are validated.
    #[account(mut)]
    pub prize_vault: UncheckedAccount<'info>,
    #[account(mut)]
    pub authority: Signer<'info>,
    /// CHECK: The mint is validated against the initialized state.
    pub usdc_mint: UncheckedAccount<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(units: u64)]
pub struct Deposit<'info> {
    #[account(seeds = [b"state"], bump = state.bump)]
    pub state: Box<Account<'info, State>>,
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Box<Account<'info, Pool>>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(
        init_if_needed,
        payer = owner,
        space = 8 + UserPosition::INIT_SPACE,
        seeds = [b"position", owner.key().as_ref(), pool.key().as_ref()],
        bump
    )]
    pub position: Box<Account<'info, UserPosition>>,
    #[account(
        init_if_needed,
        payer = owner,
        space = 8 + UserEpoch::INIT_SPACE,
        seeds = [b"user_epoch", owner.key().as_ref(), epoch.key().as_ref()],
        bump
    )]
    pub user_epoch: Box<Account<'info, UserEpoch>>,
    #[account(
        init_if_needed,
        payer = owner,
        space = RegistryPage::SPACE,
        seeds = [
            b"registry",
            pool.key().as_ref(),
            (if position.registered { position.registry_page } else { pool.registry_count / REGISTRY_CAPACITY as u64 }).to_le_bytes().as_ref()
        ],
        bump
    )]
    pub registry_page: Box<Account<'info, RegistryPage>>,
    /// CHECK: Address is constrained to the pool's deposit vault.
    #[account(mut, address = pool.deposit_vault)]
    pub deposit_vault: UncheckedAccount<'info>,
    /// CHECK: Checked for mint and Pool PDA ownership before use.
    #[account(mut)]
    pub user_tokens: UncheckedAccount<'info>,
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CloseDepositWindow<'info> {
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    pub crank: Signer<'info>,
}

#[derive(Accounts)]
#[instruction(page_index: u64)]
pub struct AssignEntriesBatch<'info> {
    #[account(seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"registry", pool.key().as_ref(), page_index.to_le_bytes().as_ref()], bump = registry_page.bump)]
    pub registry_page: Account<'info, RegistryPage>,
    pub crank: Signer<'info>,
}

#[derive(Accounts)]
pub struct Draw<'info> {
    #[account(seeds = [b"state"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    /// CHECK: Address and token account mint/authority are verified.
    #[account(address = pool.prize_vault)]
    pub prize_vault: UncheckedAccount<'info>,
    /// CHECK: SlotHashes sysvar address and serialized data are validated.
    #[account(address = SLOT_HASHES_ID)]
    pub slot_hashes: UncheckedAccount<'info>,
    pub crank: Signer<'info>,
}

#[derive(Accounts)]
pub struct SelectWinnersBatch<'info> {
    #[account(mut, seeds = [b"epoch", epoch.pool.as_ref(), epoch.epoch_number.to_le_bytes().as_ref()], bump = epoch.bump)]
    pub epoch: Account<'info, Epoch>,
    #[account(mut)]
    pub cranker: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Scratch<'info> {
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"position", owner.key().as_ref(), pool.key().as_ref()], bump = position.bump, has_one = owner, has_one = pool)]
    pub position: Account<'info, UserPosition>,
    #[account(mut, seeds = [b"user_epoch", owner.key().as_ref(), epoch.key().as_ref()], bump = user_epoch.bump)]
    pub user_epoch: Account<'info, UserEpoch>,
    pub owner: Signer<'info>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(seeds = [b"state"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"position", owner.key().as_ref(), pool.key().as_ref()], bump = position.bump, has_one = owner, has_one = pool)]
    pub position: Account<'info, UserPosition>,
    /// CHECK: Checked for mint and owner before use.
    #[account(mut, address = pool.deposit_vault)]
    pub deposit_vault: UncheckedAccount<'info>,
    /// CHECK: Checked for mint and Pool PDA ownership before use.
    #[account(mut, address = pool.prize_vault)]
    pub prize_vault: UncheckedAccount<'info>,
    /// CHECK: Validated and used only when this position is removed.
    #[account(mut)]
    pub registry_page: UncheckedAccount<'info>,
    /// CHECK: Validated and used only when this position is removed.
    #[account(mut)]
    pub last_registry_page: UncheckedAccount<'info>,
    /// CHECK: Updated if swap-remove moves another position.
    #[account(mut)]
    pub moved_position: UncheckedAccount<'info>,
    /// CHECK: Checked for mint and owner before use.
    #[account(mut)]
    pub user_tokens: UncheckedAccount<'info>,
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct ClaimRefund<'info> {
    #[account(seeds = [b"state"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), epoch.epoch_number.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"position", owner.key().as_ref(), pool.key().as_ref()], bump = position.bump, has_one = owner, has_one = pool)]
    pub position: Account<'info, UserPosition>,
    #[account(mut, seeds = [b"user_epoch", owner.key().as_ref(), epoch.key().as_ref()], bump = user_epoch.bump)]
    pub user_epoch: Account<'info, UserEpoch>,
    /// CHECK: Checked for mint and Pool PDA ownership before use.
    #[account(mut, address = pool.deposit_vault)]
    pub deposit_vault: UncheckedAccount<'info>,
    /// CHECK: Validated and used only when this position is removed.
    #[account(mut)]
    pub registry_page: UncheckedAccount<'info>,
    /// CHECK: Validated and used only when this position is removed.
    #[account(mut)]
    pub last_registry_page: UncheckedAccount<'info>,
    /// CHECK: Updated if swap-remove moves another position.
    #[account(mut)]
    pub moved_position: UncheckedAccount<'info>,
    /// CHECK: Checked for mint and owner before use.
    #[account(mut)]
    pub user_tokens: UncheckedAccount<'info>,
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct FundPrize<'info> {
    #[account(seeds = [b"state"], bump = state.bump)]
    pub state: Account<'info, State>,
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = epoch.bump, has_one = pool)]
    pub epoch: Account<'info, Epoch>,
    /// CHECK: Checked for mint and owner before use.
    #[account(mut)]
    pub funder_tokens: UncheckedAccount<'info>,
    /// CHECK: Checked for mint and Pool PDA ownership before use.
    #[account(mut, address = pool.prize_vault)]
    pub prize_vault: UncheckedAccount<'info>,
    #[account(mut)]
    pub funder: Signer<'info>,
    /// CHECK: Address is constrained to the classic SPL Token program.
    #[account(address = TOKEN_PROGRAM_ID)]
    pub token_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(next_epoch_number: u64)]
pub struct CloseEpoch<'info> {
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = source_epoch.bump, has_one = pool)]
    pub source_epoch: Account<'info, Epoch>,
    #[account(init, payer = cranker, space = 8 + Epoch::INIT_SPACE, seeds = [b"epoch", pool.key().as_ref(), next_epoch_number.to_le_bytes().as_ref()], bump)]
    pub next_epoch: Account<'info, Epoch>,
    #[account(mut)]
    pub cranker: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(source_epoch_number: u64, page_index: u64)]
pub struct RolloverBatch<'info> {
    #[account(mut, seeds = [b"pool", pool.tier.to_le_bytes().as_ref(), &[pool.lock_type]], bump = pool.bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), source_epoch_number.to_le_bytes().as_ref()], bump = source_epoch.bump, has_one = pool)]
    pub source_epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"epoch", pool.key().as_ref(), pool.current_epoch.to_le_bytes().as_ref()], bump = next_epoch.bump, has_one = pool)]
    pub next_epoch: Account<'info, Epoch>,
    #[account(mut, seeds = [b"registry", pool.key().as_ref(), page_index.to_le_bytes().as_ref()], bump = registry_page.bump)]
    pub registry_page: Account<'info, RegistryPage>,
    #[account(mut)]
    pub cranker: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[account]
#[derive(InitSpace)]
pub struct State {
    pub authority: Pubkey,
    pub usdc_mint: Pubkey,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct Pool {
    pub tier: u64,
    pub lock_type: u8,
    pub current_epoch: u64,
    pub prize_balance: u64,
    pub reserved_prizes: u64,
    pub total_principal: u64,
    pub deposit_vault: Pubkey,
    pub prize_vault: Pubkey,
    pub registry_count: u64,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct Epoch {
    pub pool: Pubkey,
    pub epoch_number: u64,
    pub phase: u8,
    pub deposit_end: i64,
    pub lock_end: i64,
    pub withdraw_end: i64,
    pub total_entries: u64,
    pub unique_wallets: u64,
    pub total_principal: u64,
    pub prize_amount: u64,
    pub random_seed: [u8; 32],
    pub rollover_cursor: u64,
    pub assignment_cursor: u64,
    pub assigned_entries: u64,
    pub winner_count: u64,
    pub winners_generated: u64,
    pub winner_nonce: u64,
    pub prize_claimed: u64,
    pub rollover_complete: bool,
    pub entries_assigned: bool,
    pub extension_used: bool,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct UserPosition {
    pub owner: Pubkey,
    pub pool: Pubkey,
    pub units: u64,
    pub winnings: u64,
    pub registry_page: u64,
    pub registry_slot: u8,
    pub registered: bool,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct UserEpoch {
    pub user: Pubkey,
    pub epoch: Pubkey,
    pub entry_start: u64,
    pub units: u64,
    pub scratch_cursor: u64,
    pub scratched: bool,
    pub entry_assigned: bool,
    pub prize_won: u64,
    pub refund_claimed: bool,
    pub bump: u8,
}

impl UserEpoch {
    pub const SPACE: usize = 8 + Self::INIT_SPACE;
}

#[account]
pub struct RegistryPage {
    pub pool: Pubkey,
    pub page_index: u64,
    pub owners: Vec<Pubkey>,
    pub bump: u8,
}

impl RegistryPage {
    pub const SPACE: usize = 8 + 32 + 8 + 4 + REGISTRY_CAPACITY * 32 + 1;
}

#[account]
#[derive(InitSpace)]
pub struct Winner {
    pub epoch: Pubkey,
    pub entry_index: u64,
    pub rank: u64,
    pub reward: u64,
    pub bump: u8,
}

impl Winner {
    pub const SPACE: usize = 8 + Self::INIT_SPACE;
}

#[error_code]
pub enum ScratchpadError {
    #[msg("Unauthorized")]
    Unauthorized,
    #[msg("Invalid USDC mint")]
    InvalidMint,
    #[msg("Invalid tier")]
    InvalidTier,
    #[msg("Invalid lock type")]
    InvalidLock,
    #[msg("Invalid pool")]
    InvalidPool,
    #[msg("Invalid epoch")]
    InvalidEpoch,
    #[msg("Invalid amount")]
    InvalidAmount,
    #[msg("Arithmetic overflow or underflow")]
    ArithmeticOverflow,
    #[msg("Instruction is not valid in the current phase")]
    WrongPhase,
    #[msg("Deposit window has closed")]
    DepositClosed,
    #[msg("Deposit window is still open")]
    DepositWindowOpen,
    #[msg("The epoch lock is still active")]
    LockActive,
    #[msg("Rollover is not complete")]
    RolloverIncomplete,
    #[msg("Rollover is already complete")]
    RolloverComplete,
    #[msg("Invalid registry page")]
    InvalidRegistryPage,
    #[msg("Invalid remaining account list")]
    InvalidRemainingAccounts,
    #[msg("Invalid user position")]
    InvalidPosition,
    #[msg("Invalid user epoch")]
    InvalidUserEpoch,
    #[msg("Entries have already been assigned")]
    EntriesAlreadyAssigned,
    #[msg("Entry assignment is not complete")]
    EntriesNotAssigned,
    #[msg("Entry count does not match the deposit total")]
    EntryCountMismatch,
    #[msg("Epoch has no entries")]
    NoEntries,
    #[msg("Randomness is unavailable or malformed")]
    InvalidRandomness,
    #[msg("Winner account is invalid")]
    InvalidWinner,
    #[msg("Winner selection is complete")]
    WinnersComplete,
    #[msg("Winner selection is incomplete")]
    WinnersIncomplete,
    #[msg("This user epoch has already been scratched")]
    AlreadyScratched,
    #[msg("Nothing to withdraw")]
    NothingToWithdraw,
    #[msg("Cancelled epoch refund was already claimed")]
    RefundAlreadyClaimed,
    #[msg("Nothing to refund")]
    NothingToRefund,
    #[msg("Withdrawal window is still open")]
    WithdrawWindowOpen,
    #[msg("Invalid SPL token account")]
    InvalidTokenAccount,
    #[msg("Insufficient prize vault balance")]
    InsufficientPrizeBalance,
    #[msg("Yield integrations are not enabled in v1")]
    YieldIntegrationUnavailable,
    #[msg("Mainnet Switchboard randomness is not integrated in v1")]
    SwitchboardUnavailable,
    #[msg("The test-token faucet is only available in devnet builds")]
    FaucetDisabled,
}

fn register_position(
    position: &mut UserPosition,
    owner: Pubkey,
    pool: Pubkey,
    registry_page: u64,
    registry_slot: u8,
    bump: u8,
) {
    if position.owner == Pubkey::default() {
        position.winnings = 0;
    }
    position.owner = owner;
    position.pool = pool;
    position.units = 0;
    position.registry_page = registry_page;
    position.registry_slot = registry_slot;
    position.registered = true;
    position.bump = bump;
}

fn require_winners_complete(winners_generated: u64, winner_count: u64) -> Result<()> {
    require!(
        winners_generated == winner_count,
        ScratchpadError::WinnersIncomplete
    );
    Ok(())
}

fn require_winner_selection_open(phase: u8) -> Result<()> {
    require!(
        phase == PHASE_DRAWN || phase == PHASE_WITHDRAW,
        ScratchpadError::WrongPhase
    );
    Ok(())
}

fn valid_tier(tier: u64) -> bool {
    tier == 1 || tier == 5 || tier == 10 || tier == 20 || tier == 100
}

fn tier_amount(tier: u64) -> Result<u64> {
    require!(valid_tier(tier), ScratchpadError::InvalidTier);
    tier.checked_mul(10u64.pow(USDC_DECIMALS))
        .ok_or_else(|| error!(ScratchpadError::ArithmeticOverflow))
}

fn deposit_duration(lock_type: u8) -> Result<i64> {
    require!(lock_type < 4, ScratchpadError::InvalidLock);
    #[cfg(feature = "devnet")]
    {
        Ok(60)
    }
    #[cfg(not(feature = "devnet"))]
    {
        Ok([
            6 * 60 * 60,
            2 * 24 * 60 * 60,
            7 * 24 * 60 * 60,
            30 * 24 * 60 * 60,
        ][lock_type as usize])
    }
}

fn epoch_durations(lock_type: u8) -> Result<(i64, i64, i64)> {
    require!(lock_type < 4, ScratchpadError::InvalidLock);
    #[cfg(feature = "devnet")]
    {
        Ok((60, 30, 120))
    }
    #[cfg(not(feature = "devnet"))]
    {
        let durations = [
            (6 * 60 * 60, 24 * 60 * 60, 6 * 60 * 60),
            (2 * 24 * 60 * 60, 7 * 24 * 60 * 60, 24 * 60 * 60),
            (7 * 24 * 60 * 60, 30 * 24 * 60 * 60, 3 * 24 * 60 * 60),
            (30 * 24 * 60 * 60, 365 * 24 * 60 * 60, 14 * 24 * 60 * 60),
        ];
        Ok(durations[lock_type as usize])
    }
}

fn winner_count(entries: u64) -> u64 {
    entries.min(6.max(entries / 10))
}

fn winner_reward(prize_amount: u64, winners: u64, rank: u64) -> Result<u64> {
    require!(
        winners > 0 && rank < winners,
        ScratchpadError::InvalidWinner
    );
    if rank == 0 {
        return Ok(prize_amount
            .checked_mul(25)
            .ok_or(ScratchpadError::ArithmeticOverflow)?
            / 100);
    }
    let medium_count = winners
        .checked_mul(20)
        .ok_or(ScratchpadError::ArithmeticOverflow)?
        .checked_add(99)
        .ok_or(ScratchpadError::ArithmeticOverflow)?
        / 100;
    let medium_count = medium_count.min(winners.saturating_sub(1));
    if rank <= medium_count {
        let medium_pool = prize_amount
            .checked_mul(35)
            .ok_or(ScratchpadError::ArithmeticOverflow)?
            / 100;
        return Ok(medium_pool
            .checked_div(medium_count)
            .ok_or(ScratchpadError::ArithmeticOverflow)?);
    }
    let small_count = winners
        .checked_sub(1 + medium_count)
        .ok_or(ScratchpadError::ArithmeticOverflow)?;
    if small_count == 0 {
        return Ok(0);
    }
    let small_pool = prize_amount
        .checked_mul(40)
        .ok_or(ScratchpadError::ArithmeticOverflow)?
        / 100;
    small_pool
        .checked_div(small_count)
        .ok_or_else(|| error!(ScratchpadError::ArithmeticOverflow))
}

fn validate_mint(mint: &AccountInfo) -> Result<()> {
    require_keys_eq!(*mint.owner, TOKEN_PROGRAM_ID, ScratchpadError::InvalidMint);
    let data = mint.try_borrow_data()?;
    require!(
        data.len() == 82 && data[45] == 1,
        ScratchpadError::InvalidMint
    );
    require!(
        data[44] as u32 == USDC_DECIMALS,
        ScratchpadError::InvalidMint
    );
    Ok(())
}

fn validate_upgrade_authority(
    program_data: &AccountInfo,
    program_id: &Pubkey,
    authority: &Pubkey,
) -> Result<()> {
    #[cfg(feature = "local-testing")]
    {
        let _ = (program_data, program_id, authority);
        Ok(())
    }
    #[cfg(not(feature = "local-testing"))]
    {
        let (expected_program_data, _) =
            Pubkey::find_program_address(&[program_id.as_ref()], &bpf_loader_upgradeable::id());
        require_keys_eq!(
            *program_data.key,
            expected_program_data,
            ScratchpadError::Unauthorized
        );
        require_keys_eq!(
            *program_data.owner,
            bpf_loader_upgradeable::id(),
            ScratchpadError::Unauthorized
        );
        let data = program_data.try_borrow_data()?;
        require!(
            data.len() >= 45
                && u32::from_le_bytes(
                    data[0..4]
                        .try_into()
                        .map_err(|_| error!(ScratchpadError::Unauthorized))?,
                ) == 3
                && data[12] == 1,
            ScratchpadError::Unauthorized
        );
        let upgrade_authority = Pubkey::new_from_array(
            data[13..45]
                .try_into()
                .map_err(|_| error!(ScratchpadError::Unauthorized))?,
        );
        require_keys_eq!(upgrade_authority, *authority, ScratchpadError::Unauthorized);
        Ok(())
    }
}

fn validate_mint_authority(mint: &AccountInfo, authority: Pubkey) -> Result<()> {
    let data = mint.try_borrow_data()?;
    require!(
        data.len() == 82
            && u32::from_le_bytes(
                data[0..4]
                    .try_into()
                    .map_err(|_| error!(ScratchpadError::InvalidMint))?,
            ) == 1,
        ScratchpadError::InvalidMint
    );
    let mint_authority = Pubkey::new_from_array(
        data[4..36]
            .try_into()
            .map_err(|_| error!(ScratchpadError::InvalidMint))?,
    );
    require_keys_eq!(mint_authority, authority, ScratchpadError::InvalidMint);
    Ok(())
}

fn validate_token_account(account: &AccountInfo, mint: &Pubkey, authority: &Pubkey) -> Result<u64> {
    require_keys_eq!(
        *account.owner,
        TOKEN_PROGRAM_ID,
        ScratchpadError::InvalidTokenAccount
    );
    let data = account.try_borrow_data()?;
    require!(
        data.len() == TOKEN_ACCOUNT_SIZE && data[108] == 1,
        ScratchpadError::InvalidTokenAccount
    );
    let account_mint = Pubkey::new_from_array(
        data[0..32]
            .try_into()
            .map_err(|_| error!(ScratchpadError::InvalidTokenAccount))?,
    );
    let account_authority = Pubkey::new_from_array(
        data[32..64]
            .try_into()
            .map_err(|_| error!(ScratchpadError::InvalidTokenAccount))?,
    );
    require_keys_eq!(account_mint, *mint, ScratchpadError::InvalidTokenAccount);
    require_keys_eq!(
        account_authority,
        *authority,
        ScratchpadError::InvalidTokenAccount
    );
    let amount = u64::from_le_bytes(
        data[64..72]
            .try_into()
            .map_err(|_| error!(ScratchpadError::InvalidTokenAccount))?,
    );
    Ok(amount)
}

fn transfer_user_tokens<'info>(
    source: &AccountInfo<'info>,
    destination: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    amount: u64,
) -> Result<()> {
    let mut data = Vec::with_capacity(9);
    data.push(3);
    data.extend_from_slice(&amount.to_le_bytes());
    let instruction = Instruction {
        program_id: TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*source.key, false),
            AccountMeta::new(*destination.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data,
    };
    invoke(
        &instruction,
        &[
            source.clone(),
            destination.clone(),
            authority.clone(),
            token_program.clone(),
        ],
    )?;
    Ok(())
}

fn mint_tokens<'info>(
    mint: &AccountInfo<'info>,
    destination: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mut data = Vec::with_capacity(9);
    data.push(7);
    data.extend_from_slice(&amount.to_le_bytes());
    let instruction = Instruction {
        program_id: TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*mint.key, false),
            AccountMeta::new(*destination.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data,
    };
    invoke_signed(
        &instruction,
        &[
            mint.clone(),
            destination.clone(),
            authority.clone(),
            token_program.clone(),
        ],
        signer_seeds,
    )?;
    Ok(())
}

fn transfer_pool_tokens<'info>(
    source: &AccountInfo<'info>,
    destination: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mut data = Vec::with_capacity(9);
    data.push(3);
    data.extend_from_slice(&amount.to_le_bytes());
    let instruction = Instruction {
        program_id: TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*source.key, false),
            AccountMeta::new(*destination.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data,
    };
    invoke_signed(
        &instruction,
        &[
            source.clone(),
            destination.clone(),
            authority.clone(),
            token_program.clone(),
        ],
        signer_seeds,
    )?;
    Ok(())
}

fn latest_slot_hash(account: &AccountInfo) -> Result<[u8; 32]> {
    require_keys_eq!(
        *account.key,
        SLOT_HASHES_ID,
        ScratchpadError::InvalidRandomness
    );
    let data = account.try_borrow_data()?;
    require!(data.len() >= 48, ScratchpadError::InvalidRandomness);
    let count = u64::from_le_bytes(
        data[0..8]
            .try_into()
            .map_err(|_| error!(ScratchpadError::InvalidRandomness))?,
    );
    require!(count > 0, ScratchpadError::InvalidRandomness);
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&data[16..48]);
    Ok(seed)
}

fn remove_from_registry(
    pool: &mut Account<Pool>,
    position: &mut Account<UserPosition>,
    registry_page_info: &AccountInfo,
    last_registry_page_info: &AccountInfo,
    moved_position_info: &AccountInfo,
    program_id: &Pubkey,
) -> Result<()> {
    let last_index = pool
        .registry_count
        .checked_sub(1)
        .ok_or(ScratchpadError::InvalidRegistryPage)?;
    let removal_index = position
        .registry_page
        .checked_mul(REGISTRY_CAPACITY as u64)
        .and_then(|index| index.checked_add(u64::from(position.registry_slot)))
        .ok_or(ScratchpadError::ArithmeticOverflow)?;
    require!(
        removal_index <= last_index,
        ScratchpadError::InvalidRegistryPage
    );

    let removal_page_number = position.registry_page;
    let removal_slot = usize::from(position.registry_slot);
    let last_page_number = last_index / REGISTRY_CAPACITY as u64;
    let last_slot = usize::try_from(last_index % REGISTRY_CAPACITY as u64)
        .map_err(|_| error!(ScratchpadError::InvalidRegistryPage))?;
    let (expected_removal_page, _) = Pubkey::find_program_address(
        &[
            b"registry",
            pool.key().as_ref(),
            &removal_page_number.to_le_bytes(),
        ],
        program_id,
    );
    let (expected_last_page, _) = Pubkey::find_program_address(
        &[
            b"registry",
            pool.key().as_ref(),
            &last_page_number.to_le_bytes(),
        ],
        program_id,
    );
    require_keys_eq!(
        *registry_page_info.key,
        expected_removal_page,
        ScratchpadError::InvalidRegistryPage
    );
    require_keys_eq!(
        *last_registry_page_info.key,
        expected_last_page,
        ScratchpadError::InvalidRegistryPage
    );

    let mut removal_page = read_registry_page(registry_page_info, program_id)?;
    require_keys_eq!(
        removal_page.pool,
        pool.key(),
        ScratchpadError::InvalidRegistryPage
    );
    require!(
        removal_page.owners.get(removal_slot) == Some(&position.owner),
        ScratchpadError::InvalidRegistryPage
    );
    let removed_is_last = removal_index == last_index;

    if removal_page_number == last_page_number {
        require!(
            removal_page.owners.len() > last_slot,
            ScratchpadError::InvalidRegistryPage
        );
        if !removed_is_last {
            let moved_owner = removal_page.owners[last_slot];
            removal_page.owners[removal_slot] = moved_owner;
            update_moved_position(
                moved_position_info,
                moved_owner,
                pool.key(),
                removal_page_number,
                removal_slot,
                program_id,
            )?;
        }
        removal_page
            .owners
            .pop()
            .ok_or(ScratchpadError::InvalidRegistryPage)?;
        write_registry_page(registry_page_info, &removal_page)?;
    } else {
        require!(!removed_is_last, ScratchpadError::InvalidRegistryPage);
        let mut last_page = read_registry_page(last_registry_page_info, program_id)?;
        require_keys_eq!(
            last_page.pool,
            pool.key(),
            ScratchpadError::InvalidRegistryPage
        );
        require!(
            last_page.owners.len() == last_slot + 1,
            ScratchpadError::InvalidRegistryPage
        );
        let moved_owner = last_page.owners[last_slot];
        removal_page.owners[removal_slot] = moved_owner;
        last_page
            .owners
            .pop()
            .ok_or(ScratchpadError::InvalidRegistryPage)?;
        update_moved_position(
            moved_position_info,
            moved_owner,
            pool.key(),
            removal_page_number,
            removal_slot,
            program_id,
        )?;
        write_registry_page(registry_page_info, &removal_page)?;
        write_registry_page(last_registry_page_info, &last_page)?;
    }

    pool.registry_count = last_index;
    position.registered = false;
    position.registry_page = 0;
    position.registry_slot = 0;
    Ok(())
}

fn read_registry_page(info: &AccountInfo, program_id: &Pubkey) -> Result<RegistryPage> {
    require_keys_eq!(
        *info.owner,
        *program_id,
        ScratchpadError::InvalidRegistryPage
    );
    let data = info.try_borrow_data()?;
    let mut input: &[u8] = &data;
    RegistryPage::try_deserialize(&mut input).map_err(Into::into)
}

fn write_registry_page(info: &AccountInfo, page: &RegistryPage) -> Result<()> {
    let mut data = info.try_borrow_mut_data()?;
    let mut output: &mut [u8] = &mut data;
    page.try_serialize(&mut output).map_err(Into::into)
}

fn update_moved_position(
    info: &AccountInfo,
    owner: Pubkey,
    pool: Pubkey,
    page_number: u64,
    slot: usize,
    program_id: &Pubkey,
) -> Result<()> {
    let (expected, _) =
        Pubkey::find_program_address(&[b"position", owner.as_ref(), pool.as_ref()], program_id);
    require_keys_eq!(*info.key, expected, ScratchpadError::InvalidPosition);
    require_keys_eq!(*info.owner, *program_id, ScratchpadError::InvalidPosition);
    let mut data = info.try_borrow_mut_data()?;
    let mut input: &[u8] = &data;
    let mut position = UserPosition::try_deserialize(&mut input)?;
    require_keys_eq!(position.owner, owner, ScratchpadError::InvalidPosition);
    require_keys_eq!(position.pool, pool, ScratchpadError::InvalidPosition);
    position.registry_page = page_number;
    position.registry_slot =
        u8::try_from(slot).map_err(|_| error!(ScratchpadError::InvalidRegistryPage))?;
    let mut output: &mut [u8] = &mut data;
    position.try_serialize(&mut output)?;
    Ok(())
}

fn create_program_account<'info>(
    payer: &AccountInfo<'info>,
    target: &AccountInfo<'info>,
    system: &AccountInfo<'info>,
    owner: &Pubkey,
    space: usize,
    signer_seeds: &[&[u8]],
) -> Result<()> {
    require_keys_eq!(
        *target.owner,
        system_program::ID,
        ScratchpadError::InvalidWinner
    );
    require!(target.data_len() == 0, ScratchpadError::InvalidWinner);
    let rent_minimum = Rent::get()?.minimum_balance(space);
    let top_up = rent_minimum.saturating_sub(target.lamports());
    if top_up > 0 {
        invoke(
            &system_instruction::transfer(payer.key, target.key, top_up),
            &[payer.clone(), target.clone(), system.clone()],
        )?;
    }
    invoke_signed(
        &system_instruction::allocate(target.key, space as u64),
        &[target.clone(), system.clone()],
        &[signer_seeds],
    )?;
    invoke_signed(
        &system_instruction::assign(target.key, owner),
        &[target.clone(), system.clone()],
        &[signer_seeds],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registering_existing_position_preserves_unpaid_winnings() {
        let owner = Pubkey::new_unique();
        let pool = Pubkey::new_unique();
        let mut position = UserPosition {
            owner,
            pool,
            units: 0,
            winnings: 25,
            registry_page: 0,
            registry_slot: 0,
            registered: false,
            bump: 0,
        };

        register_position(&mut position, owner, pool, 2, 4, 9);

        assert_eq!(position.winnings, 25);
        assert!(position.registered);
    }

    #[test]
    fn close_requires_all_winners_to_be_generated() {
        assert!(require_winners_complete(2, 3).is_err());
        assert!(require_winners_complete(3, 3).is_ok());
    }

    #[test]
    fn winner_selection_can_finish_during_withdraw_phase() {
        assert!(require_winner_selection_open(PHASE_DRAWN).is_ok());
        assert!(require_winner_selection_open(PHASE_WITHDRAW).is_ok());
        assert!(require_winner_selection_open(PHASE_CLOSED).is_err());
    }
}
