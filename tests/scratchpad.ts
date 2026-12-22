import * as anchor from "@coral-xyz/anchor";
import { assert } from "chai";
import { createHash } from "crypto";
import {
  TOKEN_PROGRAM_ID,
  createAccount,
  createMint,
  getAccount,
  getOrCreateAssociatedTokenAccount,
} from "@solana/spl-token";
import {
  Keypair,
  PublicKey,
  SYSVAR_SLOT_HASHES_PUBKEY,
  SystemProgram,
} from "@solana/web3.js";

const TOKEN_DECIMALS = 6;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

interface EpochAccount {
  phase: number;
  totalEntries: anchor.BN;
  totalPrincipal: anchor.BN;
  winnerCount: anchor.BN;
  winnersGenerated: anchor.BN;
  winnerNonce: anchor.BN;
  randomSeed: number[];
}

interface UserEpochAccount {
  scratched: boolean;
}

interface PoolAccount {
  registryCount: anchor.BN;
  totalPrincipal: anchor.BN;
}

interface MethodBuilder {
  accounts(accounts: Record<string, PublicKey>): MethodBuilder;
  signers(signers: Keypair[]): MethodBuilder;
  remainingAccounts(accounts: {
    pubkey: PublicKey;
    isWritable: boolean;
    isSigner: boolean;
  }[]): MethodBuilder;
  rpc(): Promise<string>;
}

interface ScratchpadClient {
  programId: PublicKey;
  methods: {
    initialize(mint: PublicKey): MethodBuilder;
    faucet(): MethodBuilder;
    createPool(tier: anchor.BN, lockType: number): MethodBuilder;
    deposit(units: anchor.BN): MethodBuilder;
    fundPrize(amount: anchor.BN): MethodBuilder;
    closeDepositWindow(): MethodBuilder;
    assignEntriesBatch(pageIndex: anchor.BN): MethodBuilder;
    selectWinnersBatch(): MethodBuilder;
    draw(): MethodBuilder;
    scratch(): MethodBuilder;
    withdraw(): MethodBuilder;
    claimRefund(): MethodBuilder;
  };
  account: {
    epoch: { fetch(address: PublicKey): Promise<EpochAccount> };
    userEpoch: { fetch(address: PublicKey): Promise<UserEpochAccount> };
    pool: { fetch(address: PublicKey): Promise<PoolAccount> };
  };
}

describe("Scratchpad epoch lifecycle", function () {
  this.timeout(900_000);

  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);
  const program = anchor.workspace.Scratchpad as unknown as ScratchpadClient;
  const PROGRAM_ID = program.programId;
  const payer = (provider.wallet as anchor.Wallet & { payer: Keypair }).payer;
  const owner = provider.wallet.publicKey;
  const [programData] = PublicKey.findProgramAddressSync(
    [PROGRAM_ID.toBuffer()],
    new PublicKey("BPFLoaderUpgradeab1e11111111111111111111111"),
  );
  let mint: PublicKey;
  let userTokens: PublicKey;
  let state: PublicKey;
  let mintAuthority: PublicKey;

  before(async () => {
    [mintAuthority] = PublicKey.findProgramAddressSync(
      [Buffer.from("mint_authority")],
      program.programId,
    );
    mint = await createMint(provider.connection, payer, mintAuthority, null, TOKEN_DECIMALS);
    const userAccount = await getOrCreateAssociatedTokenAccount(
      provider.connection,
      payer,
      mint,
      owner,
    );
    userTokens = userAccount.address;
    [state] = PublicKey.findProgramAddressSync(
      [Buffer.from("state")],
      PROGRAM_ID,
    );
    await program.methods
      .initialize(mint)
      .accounts({
        state,
        authority: owner,
        programData,
        usdcMint: mint,
        systemProgram: SystemProgram.programId,
      })
      .rpc();
    const faucetAccounts = {
      state,
      usdcMint: mint,
      mintAuthority,
      userTokens,
      owner,
      tokenProgram: TOKEN_PROGRAM_ID,
    };
    for (let i = 0; i < 20; i++) {
      await program.methods.faucet().accounts(faucetAccounts).rpc();
    }
  });

  async function createPool(tier: number, lockType = 0) {
    const tierBytes = Buffer.alloc(8);
    tierBytes.writeBigUInt64LE(BigInt(tier));
    const [pool] = PublicKey.findProgramAddressSync(
      [Buffer.from("pool"), tierBytes, Buffer.from([lockType])],
      PROGRAM_ID,
    );
    const [epoch] = epochAddress(pool, 0);
    const depositVault = await createAccount(
      provider.connection,
      payer,
      mint,
      pool,
      Keypair.generate(),
    );
    const prizeVault = await createAccount(
      provider.connection,
      payer,
      mint,
      pool,
      Keypair.generate(),
    );
    await program.methods
      .createPool(new anchor.BN(tier), lockType)
      .accounts({
        state,
        pool,
        epoch,
        depositVault,
        prizeVault,
        authority: owner,
        usdcMint: mint,
        tokenProgram: TOKEN_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .rpc();
    return {
      pool,
      epoch,
      depositVault,
      prizeVault,
      tier,
      lockType,
    };
  }

  function epochAddress(pool: PublicKey, epochNumber: number) {
    const number = Buffer.alloc(8);
    number.writeBigUInt64LE(BigInt(epochNumber));
    return PublicKey.findProgramAddressSync(
      [Buffer.from("epoch"), pool.toBuffer(), number],
      PROGRAM_ID,
    );
  }

  function positionAddress(pool: PublicKey, user = owner) {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("position"), user.toBuffer(), pool.toBuffer()],
      PROGRAM_ID,
    );
  }

  function userEpochAddress(epoch: PublicKey, user = owner) {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("user_epoch"), user.toBuffer(), epoch.toBuffer()],
      PROGRAM_ID,
    );
  }

  function registryAddress(pool: PublicKey, page = 0) {
    const pageBytes = Buffer.alloc(8);
    pageBytes.writeBigUInt64LE(BigInt(page));
    return PublicKey.findProgramAddressSync(
      [Buffer.from("registry"), pool.toBuffer(), pageBytes],
      PROGRAM_ID,
    );
  }

  function winnerAddress(epoch: PublicKey, ticket: number) {
    const ticketBytes = Buffer.alloc(8);
    ticketBytes.writeBigUInt64LE(BigInt(ticket));
    return PublicKey.findProgramAddressSync(
      [Buffer.from("winner"), epoch.toBuffer(), ticketBytes],
      PROGRAM_ID,
    );
  }

  async function deposit(poolInfo: Awaited<ReturnType<typeof createPool>>, units: number) {
    const [position] = positionAddress(poolInfo.pool);
    const [userEpoch] = userEpochAddress(poolInfo.epoch);
    const [registryPage] = registryAddress(poolInfo.pool);
    await program.methods
      .deposit(new anchor.BN(units))
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        position,
        userEpoch,
        registryPage,
        depositVault: poolInfo.depositVault,
        userTokens,
        owner,
        tokenProgram: TOKEN_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .rpc();
    return { position, userEpoch, registryPage };
  }

  async function closeDepositAndAssign(poolInfo: Awaited<ReturnType<typeof createPool>>) {
    await sleep(65_000);
    await program.methods
      .closeDepositWindow()
      .accounts({
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        crank: owner,
      })
      .rpc();
    const [registryPage] = registryAddress(poolInfo.pool);
    const [userEpoch] = userEpochAddress(poolInfo.epoch);
    await program.methods
      .assignEntriesBatch(new anchor.BN(0))
      .accounts({
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        registryPage,
        crank: owner,
      })
      .remainingAccounts([{ pubkey: userEpoch, isWritable: true, isSigner: false }])
      .rpc();
  }

  it("mints exactly 100 Test USDC per faucet call", async () => {
    const before = await getAccount(provider.connection, userTokens);
    await program.methods
      .faucet()
      .accounts({
        state,
        usdcMint: mint,
        mintAuthority,
        userTokens,
        owner,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    const after = await getAccount(provider.connection, userTokens);
    assert.equal(after.amount - before.amount, 100_000_000n);
  });

  async function generateWinners(epochKey: PublicKey) {
    for (;;) {
      const epoch = await program.account.epoch.fetch(epochKey);
      if (epoch.winnersGenerated.gte(epoch.winnerCount)) return;
      const nonceStart = epoch.winnerNonce.toNumber();
      const seed = Buffer.from(epoch.randomSeed);
      const accounts = Array.from({ length: 20 }, (_, offset) => {
        const nonce = Buffer.alloc(8);
        nonce.writeBigUInt64LE(BigInt(nonceStart + offset));
        const ticketHash = createHash("sha256").update(seed).update(nonce).digest();
        const ticket = Number(ticketHash.readBigUInt64LE(0) % BigInt(epoch.totalEntries.toString()));
        const [pubkey] = winnerAddress(epochKey, ticket);
        return { pubkey, isWritable: true, isSigner: false };
      });
      await program.methods
        .selectWinnersBatch()
        .accounts({
          epoch: epochKey,
          cranker: owner,
          systemProgram: SystemProgram.programId,
        })
        .remainingAccounts(accounts)
        .rpc();
    }
  }

  it("completes deposit, draw, scratch, and free withdrawal", async () => {
    const poolInfo = await createPool(1);
    const { userEpoch } = await deposit(poolInfo, 2);
    const prizeAmount = new anchor.BN(10 * 10 ** TOKEN_DECIMALS);
    await program.methods
      .fundPrize(prizeAmount)
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        funderTokens: userTokens,
        prizeVault: poolInfo.prizeVault,
        funder: owner,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();

    await closeDepositAndAssign(poolInfo);
    let rejected = false;
    try {
      await deposit(poolInfo, 1);
    } catch (error) {
      rejected = true;
      assert.match(String(error), /WrongPhase|phase/i);
    }
    assert.isTrue(rejected, "deposit after the deposit phase must fail");
    await sleep(35_000);
    await program.methods
      .draw()
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        prizeVault: poolInfo.prizeVault,
        slotHashes: SYSVAR_SLOT_HASHES_PUBKEY,
        crank: owner,
      })
      .rpc();
    await generateWinners(poolInfo.epoch);

    const [position] = positionAddress(poolInfo.pool);
    const scratchAccounts = [0, 1].map((ticket) => ({
      pubkey: winnerAddress(poolInfo.epoch, ticket)[0],
      isWritable: false,
      isSigner: false,
    }));
    await program.methods
      .scratch()
      .accounts({
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        position,
        userEpoch,
        owner,
      })
      .remainingAccounts(scratchAccounts)
      .rpc();
    const scratched = await program.account.userEpoch.fetch(userEpoch);
    assert.isTrue(scratched.scratched);
    rejected = false;
    try {
      await program.methods
        .scratch()
        .accounts({ pool: poolInfo.pool, epoch: poolInfo.epoch, position, userEpoch, owner })
        .remainingAccounts([])
        .rpc();
    } catch (error) {
      rejected = true;
      assert.match(String(error), /AlreadyScratched|already been scratched/i);
    }
    assert.isTrue(rejected, "a second scratch must fail");

    const [registryPage] = registryAddress(poolInfo.pool);
    const before = (await getAccount(provider.connection, userTokens)).amount;
    await program.methods
      .withdraw()
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        position,
        depositVault: poolInfo.depositVault,
        prizeVault: poolInfo.prizeVault,
        registryPage,
        lastRegistryPage: registryPage,
        movedPosition: position,
        userTokens,
        owner,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    const after = (await getAccount(provider.connection, userTokens)).amount;
    assert.isTrue(after > before);
    assert.equal((await program.account.pool.fetch(poolInfo.pool)).registryCount.toNumber(), 0);
  });

  it("cancels a below-minimum epoch and refunds all principal", async () => {
    const poolInfo = await createPool(5);
    const { position, userEpoch } = await deposit(poolInfo, 1);
    const before = (await getAccount(provider.connection, userTokens)).amount;
    await sleep(65_000);
    await program.methods
      .closeDepositWindow()
      .accounts({ pool: poolInfo.pool, epoch: poolInfo.epoch, crank: owner })
      .rpc();
    await sleep(35_000);
    await program.methods
      .closeDepositWindow()
      .accounts({ pool: poolInfo.pool, epoch: poolInfo.epoch, crank: owner })
      .rpc();
    const epoch = await program.account.epoch.fetch(poolInfo.epoch);
    assert.equal(epoch.phase, 5);

    const [registryPage] = registryAddress(poolInfo.pool);
    await program.methods
      .claimRefund()
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        position,
        userEpoch,
        depositVault: poolInfo.depositVault,
        registryPage,
        lastRegistryPage: registryPage,
        movedPosition: position,
        userTokens,
        owner,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    const after = (await getAccount(provider.connection, userTokens)).amount;
    assert.equal(after - before, BigInt(5 * 10 ** TOKEN_DECIMALS));
    const refundedPool = await program.account.pool.fetch(poolInfo.pool);
    const refundedEpoch = await program.account.epoch.fetch(poolInfo.epoch);
    assert.equal(refundedPool.registryCount.toNumber(), 0);
    assert.equal(refundedPool.totalPrincipal.toNumber(), 0);
    assert.equal(refundedEpoch.totalPrincipal.toNumber(), 0);
  });

  it("sends the early-exit penalty to the prize vault", async () => {
    const poolInfo = await createPool(10);
    const { position } = await deposit(poolInfo, 2);
    await closeDepositAndAssign(poolInfo);
    const [registryPage] = registryAddress(poolInfo.pool);
    await program.methods
      .withdraw()
      .accounts({
        state,
        pool: poolInfo.pool,
        epoch: poolInfo.epoch,
        position,
        depositVault: poolInfo.depositVault,
        prizeVault: poolInfo.prizeVault,
        registryPage,
        lastRegistryPage: registryPage,
        movedPosition: position,
        userTokens,
        owner,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    const prize = await getAccount(provider.connection, poolInfo.prizeVault);
    assert.equal(prize.amount, BigInt(2 * 10 ** TOKEN_DECIMALS));
    assert.equal((await program.account.pool.fetch(poolInfo.pool)).registryCount.toNumber(), 0);
  });
});
