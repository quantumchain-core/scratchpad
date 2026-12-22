import * as anchor from "@coral-xyz/anchor";
import {
  createAccount,
  createMint,
  getOrCreateAssociatedTokenAccount,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import {
  Connection,
  Keypair,
  LAMPORTS_PER_SOL,
  PublicKey,
  SystemProgram,
} from "@solana/web3.js";
import type { Scratchpad } from "../target/types/scratchpad";
import fs from "fs";
import path from "path";

const DEVNET_RPC_URL = "https://api.devnet.solana.com";
const AUTHORITY_KEYPAIR =
  process.env.DEV_AUTHORITY_KEYPAIR || "target/devnet-authority-live-2026-12-22.json";
const MINT_FILE = path.resolve("target/devnet-test-usdc-mint.txt");
const TARGET_PRIZE = 100_000_000;
const DEMO_TIER = 1;
const DEMO_LOCK_TYPE = 0;
const TOKEN_DECIMALS = 6;
const BPF_UPGRADEABLE_LOADER = new PublicKey(
  "BPFLoaderUpgradeab1e11111111111111111111111",
);

function loadKeypair(keypairPath: string): Keypair {
  const secretKey = JSON.parse(fs.readFileSync(path.resolve(keypairPath), "utf8"));
  return Keypair.fromSecretKey(Uint8Array.from(secretKey));
}

async function requestAirdropWithRetry(connection: Connection, address: PublicKey) {
  let lastError: unknown;
  for (let attempt = 0; attempt < 5; attempt++) {
    try {
      const signature = await connection.requestAirdrop(address, 2 * LAMPORTS_PER_SOL);
      await connection.confirmTransaction(signature, "confirmed");
      return;
    } catch (error) {
      lastError = error;
      if (attempt < 4) {
        await new Promise((resolve) => setTimeout(resolve, 5_000 * (attempt + 1)));
      }
    }
  }
  throw new Error(`Devnet airdrop failed after 5 attempts: ${String(lastError)}`);
}

async function ensureAuthoritySol(connection: Connection, authority: PublicKey) {
  for (let attempt = 0; attempt < 3; attempt++) {
    const balance = await connection.getBalance(authority, "confirmed");
    if (balance >= LAMPORTS_PER_SOL) return;
    await requestAirdropWithRetry(connection, authority);
  }
  const balance = await connection.getBalance(authority, "confirmed");
  if (balance < LAMPORTS_PER_SOL) {
    throw new Error(`Devnet authority needs 1 SOL for bootstrap; balance is ${balance / LAMPORTS_PER_SOL} SOL.`);
  }
}

async function loadOrCreateTestMint(
  connection: Connection,
  payer: Keypair,
  mintAuthority: PublicKey,
) {
  if (fs.existsSync(MINT_FILE)) {
    return new PublicKey(fs.readFileSync(MINT_FILE, "utf8").trim());
  }
  const mint = await createMint(
    connection,
    payer,
    mintAuthority,
    null,
    TOKEN_DECIMALS,
  );
  fs.mkdirSync(path.dirname(MINT_FILE), { recursive: true });
  fs.writeFileSync(MINT_FILE, `${mint.toBase58()}\n`, { flag: "wx" });
  return mint;
}

async function main() {
  const authority = loadKeypair(AUTHORITY_KEYPAIR);
  const connection = new Connection(DEVNET_RPC_URL, "confirmed");
  await ensureAuthoritySol(connection, authority.publicKey);
  const provider = new anchor.AnchorProvider(
    connection,
    new anchor.Wallet(authority),
    { commitment: "confirmed", preflightCommitment: "confirmed" },
  );
  anchor.setProvider(provider);

  const payer = authority;
  const idlPath = path.resolve("target/idl/scratchpad.json");
  const idl = JSON.parse(fs.readFileSync(idlPath, "utf8"));
  const program = new anchor.Program<Scratchpad>(idl as Scratchpad, provider);
  const [state] = PublicKey.findProgramAddressSync(
    [Buffer.from("state")],
    program.programId,
  );
  const [programData] = PublicKey.findProgramAddressSync(
    [program.programId.toBuffer()],
    BPF_UPGRADEABLE_LOADER,
  );
  const [mintAuthority] = PublicKey.findProgramAddressSync(
    [Buffer.from("mint_authority")],
    program.programId,
  );
  const mint = await loadOrCreateTestMint(connection, payer, mintAuthority);

  if (await connection.getAccountInfo(state, "confirmed")) {
    const initialized = await program.account.state.fetch(state);
    if (!initialized.authority.equals(authority.publicKey)) {
      throw new Error(`Global state authority is ${initialized.authority.toBase58()}, not the fresh devnet authority.`);
    }
    if (!initialized.usdcMint.equals(mint)) {
      throw new Error(`Global state uses mint ${initialized.usdcMint.toBase58()}, not ${mint.toBase58()}.`);
    }
  } else {
    await program.methods
      .initialize(mint)
      .accountsPartial({
        state,
        authority: authority.publicKey,
        programData,
        usdcMint: mint,
        systemProgram: SystemProgram.programId,
      })
      .rpc();
  }

  const authorityTokens = await getOrCreateAssociatedTokenAccount(
    connection,
    payer,
    mint,
    authority.publicKey,
  );
  await program.methods
    .faucet()
    .accountsPartial({
      state,
      usdcMint: mint,
      mintAuthority,
      userTokens: authorityTokens.address,
      owner: authority.publicKey,
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .rpc();

  const pools = [1, 5, 10, 20, 100].flatMap((tier) =>
    [0, 1, 2, 3].map((lockType) => ({ tier, lockType })),
  );
  pools.sort((left, right) => {
    const leftIsDemo = left.tier === DEMO_TIER && left.lockType === DEMO_LOCK_TYPE;
    const rightIsDemo = right.tier === DEMO_TIER && right.lockType === DEMO_LOCK_TYPE;
    return Number(leftIsDemo) - Number(rightIsDemo);
  });

  for (const { tier, lockType } of pools) {
    const tierBytes = Buffer.alloc(8);
    tierBytes.writeBigUInt64LE(BigInt(tier));
    const [pool] = PublicKey.findProgramAddressSync(
      [Buffer.from("pool"), tierBytes, Buffer.from([lockType])],
      program.programId,
    );
    if (await connection.getAccountInfo(pool, "confirmed")) {
      console.log(`Pool $${tier}, lock ${lockType}: already initialized`);
      continue;
    }

    const [epoch] = PublicKey.findProgramAddressSync(
      [Buffer.from("epoch"), pool.toBuffer(), Buffer.alloc(8)],
      program.programId,
    );
    const depositVault = await createAccount(
      connection,
      payer,
      mint,
      pool,
      Keypair.generate(),
    );
    const prizeVault = await createAccount(
      connection,
      payer,
      mint,
      pool,
      Keypair.generate(),
    );
    await program.methods
      .createPool(new anchor.BN(tier), lockType)
      .accountsPartial({
        state,
        pool,
        epoch,
        depositVault,
        prizeVault,
        authority: authority.publicKey,
        usdcMint: mint,
        tokenProgram: TOKEN_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .rpc();
    console.log(`Pool $${tier}, lock ${lockType}: ${pool.toBase58()}`);
  }

  const demoTierBytes = Buffer.alloc(8);
  demoTierBytes.writeBigUInt64LE(BigInt(DEMO_TIER));
  const [demoPool] = PublicKey.findProgramAddressSync(
    [Buffer.from("pool"), demoTierBytes, Buffer.from([DEMO_LOCK_TYPE])],
    program.programId,
  );
  const [demoEpoch] = PublicKey.findProgramAddressSync(
    [Buffer.from("epoch"), demoPool.toBuffer(), Buffer.alloc(8)],
    program.programId,
  );
  const demoPoolData = await program.account.pool.fetch(demoPool);
  const outstandingPrize = Math.max(0, TARGET_PRIZE - demoPoolData.prizeBalance.toNumber());
  if (outstandingPrize > 0) {
    await program.methods
      .fundPrize(new anchor.BN(outstandingPrize))
      .accountsPartial({
        state,
        pool: demoPool,
        epoch: demoEpoch,
        funderTokens: authorityTokens.address,
        prizeVault: demoPoolData.prizeVault,
        funder: authority.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
  }
  const demoEpochData = await program.account.epoch.fetch(demoEpoch);
  if (demoEpochData.phase !== 0 || demoEpochData.depositEnd.toNumber() <= Math.floor(Date.now() / 1000)) {
    throw new Error("The demo epoch deposit window has elapsed; it cannot be restarted by bootstrap.");
  }

  console.log(`Program: ${program.programId.toBase58()}`);
  console.log(`Test USDC mint (6 decimals): ${mint.toBase58()}`);
  console.log(`Config: ${state.toBase58()}`);
  console.log(`Demo pool ($1 / daily): ${demoPool.toBase58()}`);
  console.log(`Demo epoch 0: ${demoEpoch.toBase58()}`);
  console.log(`Demo prize vault seeded: ${TARGET_PRIZE / 10 ** TOKEN_DECIMALS} Test USDC`);
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
