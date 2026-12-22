import * as anchor from "@coral-xyz/anchor";
import {
  getAccount,
  getOrCreateAssociatedTokenAccount,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import {
  Connection,
  Keypair,
  LAMPORTS_PER_SOL,
  PublicKey,
  SystemProgram,
  SYSVAR_SLOT_HASHES_PUBKEY,
  sendAndConfirmTransaction,
  Transaction,
} from "@solana/web3.js";
import { createHash } from "crypto";
import type { Scratchpad } from "../target/types/scratchpad";
import fs from "fs";
import path from "path";

const DEVNET_RPC_URL = "https://api.devnet.solana.com";
const AUTHORITY_KEYPAIR =
  process.env.DEV_AUTHORITY_KEYPAIR || "target/devnet-authority-live-2026-12-22.json";
const DEMO_WALLET_KEYPAIR = "target/devnet-demo-wallet.json";
const MINT_FILE = path.resolve("target/devnet-test-usdc-mint.txt");
const TOKEN_DECIMALS = 6;
const DEPOSIT_UNITS = 2;
const TIER = 1;
const LOCK_TYPE = 0;
const BATCH_SIZE = 20;

function loadKeypair(keypairPath: string): Keypair {
  const secretKey = JSON.parse(fs.readFileSync(path.resolve(keypairPath), "utf8"));
  return Keypair.fromSecretKey(Uint8Array.from(secretKey));
}

function loadOrCreateDemoWallet(): Keypair {
  const walletPath = path.resolve(DEMO_WALLET_KEYPAIR);
  if (fs.existsSync(walletPath)) return loadKeypair(walletPath);
  const wallet = Keypair.generate();
  fs.mkdirSync(path.dirname(walletPath), { recursive: true });
  fs.writeFileSync(walletPath, JSON.stringify(Array.from(wallet.secretKey)), {
    flag: "wx",
    mode: 0o600,
  });
  return wallet;
}

function pda(programId: PublicKey, ...seeds: Buffer[]) {
  return PublicKey.findProgramAddressSync(seeds, programId)[0];
}

async function waitUntil(unixTimestamp: number) {
  const remaining = unixTimestamp * 1_000 - Date.now();
  if (remaining > 0) await new Promise((resolve) => setTimeout(resolve, remaining + 1_000));
}

async function main() {
  if (!fs.existsSync(MINT_FILE)) {
    throw new Error("Missing test-mint address; run scripts/bootstrap-devnet.ts first.");
  }
  const authority = loadKeypair(AUTHORITY_KEYPAIR);
  const wallet = loadOrCreateDemoWallet();
  const connection = new Connection(DEVNET_RPC_URL, "confirmed");
  if ((await connection.getBalance(wallet.publicKey, "confirmed")) < LAMPORTS_PER_SOL / 10) {
    const tx = new Transaction().add(
      SystemProgram.transfer({
        fromPubkey: authority.publicKey,
        toPubkey: wallet.publicKey,
        lamports: LAMPORTS_PER_SOL / 2,
      }),
    );
    await sendAndConfirmTransaction(connection, tx, [authority], { commitment: "confirmed" });
  }

  const provider = new anchor.AnchorProvider(
    connection,
    new anchor.Wallet(wallet),
    { commitment: "confirmed", preflightCommitment: "confirmed" },
  );
  const idlPath = path.resolve("target/idl/scratchpad.json");
  const idl = JSON.parse(fs.readFileSync(idlPath, "utf8"));
  const program = new anchor.Program<Scratchpad>(idl as Scratchpad, provider);
  const mint = new PublicKey(fs.readFileSync(MINT_FILE, "utf8").trim());
  const state = pda(program.programId, Buffer.from("state"));
  const mintAuthority = pda(program.programId, Buffer.from("mint_authority"));
  const stateData = await program.account.state.fetch(state);
  if (!stateData.usdcMint.equals(mint)) {
    throw new Error(`State uses ${stateData.usdcMint.toBase58()}, not the saved Test USDC mint.`);
  }

  const tierBytes = Buffer.alloc(8);
  tierBytes.writeBigUInt64LE(BigInt(TIER));
  const pool = pda(
    program.programId,
    Buffer.from("pool"),
    tierBytes,
    Buffer.from([LOCK_TYPE]),
  );
  const poolData = await program.account.pool.fetch(pool);
  const epoch = pda(
    program.programId,
    Buffer.from("epoch"),
    pool.toBuffer(),
    Buffer.alloc(8),
  );
  const epochData = await program.account.epoch.fetch(epoch);
  if (epochData.phase !== 0 || epochData.totalEntries.toNumber() !== 0) {
    throw new Error("The demo epoch has already been used; bootstrap a fresh devnet deployment to rerun this flow.");
  }
  if (epochData.depositEnd.toNumber() <= Math.floor(Date.now() / 1_000)) {
    throw new Error("The 60-second demo deposit window has elapsed; it cannot be restarted.");
  }

  console.log(`Wallet signer connected: ${wallet.publicKey.toBase58()}`);
  const userTokens = await getOrCreateAssociatedTokenAccount(
    connection,
    wallet,
    mint,
    wallet.publicKey,
  );
  await program.methods
    .faucet()
    .accountsPartial({
      state,
      usdcMint: mint,
      mintAuthority,
      userTokens: userTokens.address,
      owner: wallet.publicKey,
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .rpc();
  const beforeDeposit = await getAccount(connection, userTokens.address, "confirmed");
  if (beforeDeposit.amount !== 100_000_000n) {
    throw new Error(`Faucet returned ${beforeDeposit.amount} base units, expected 100,000,000.`);
  }

  const position = pda(
    program.programId,
    Buffer.from("position"),
    wallet.publicKey.toBuffer(),
    pool.toBuffer(),
  );
  const userEpoch = pda(
    program.programId,
    Buffer.from("user_epoch"),
    wallet.publicKey.toBuffer(),
    epoch.toBuffer(),
  );
  const registryPage = pda(
    program.programId,
    Buffer.from("registry"),
    pool.toBuffer(),
    Buffer.alloc(8),
  );
  await program.methods
    .deposit(new anchor.BN(DEPOSIT_UNITS))
    .accountsPartial({
      state,
      pool,
      epoch,
      position,
      userEpoch,
      registryPage,
      depositVault: poolData.depositVault,
      userTokens: userTokens.address,
      owner: wallet.publicKey,
      tokenProgram: TOKEN_PROGRAM_ID,
      systemProgram: SystemProgram.programId,
    })
    .rpc();

  const depositEpoch = await program.account.epoch.fetch(epoch);
  await waitUntil(depositEpoch.depositEnd.toNumber());
  await program.methods
    .closeDepositWindow()
    .accountsPartial({ pool, epoch, crank: wallet.publicKey })
    .rpc();
  await program.methods
    .assignEntriesBatch(new anchor.BN(0))
    .accountsPartial({ pool, epoch, registryPage, crank: wallet.publicKey })
    .remainingAccounts([{ pubkey: userEpoch, isWritable: true, isSigner: false }])
    .rpc();

  const lockedEpoch = await program.account.epoch.fetch(epoch);
  await waitUntil(lockedEpoch.lockEnd.toNumber());
  await program.methods
    .draw()
    .accountsPartial({
      state,
      pool,
      epoch,
      prizeVault: poolData.prizeVault,
      slotHashes: SYSVAR_SLOT_HASHES_PUBKEY,
      crank: wallet.publicKey,
    })
    .rpc();

  for (;;) {
    const currentEpoch = await program.account.epoch.fetch(epoch);
    if (currentEpoch.winnersGenerated.gte(currentEpoch.winnerCount)) break;
    const nonceStart = currentEpoch.winnerNonce.toNumber();
    const seed = Buffer.from(currentEpoch.randomSeed);
    const remainingAccounts = Array.from({ length: BATCH_SIZE }, (_, offset) => {
      const nonce = Buffer.alloc(8);
      nonce.writeBigUInt64LE(BigInt(nonceStart + offset));
      const ticketHash = createHash("sha256").update(seed).update(nonce).digest();
      const ticket = Number(
        ticketHash.readBigUInt64LE(0) % BigInt(currentEpoch.totalEntries.toString()),
      );
      const ticketBytes = Buffer.alloc(8);
      ticketBytes.writeBigUInt64LE(BigInt(ticket));
      return {
        pubkey: pda(
          program.programId,
          Buffer.from("winner"),
          epoch.toBuffer(),
          ticketBytes,
        ),
        isWritable: true,
        isSigner: false,
      };
    });
    await program.methods
      .selectWinnersBatch()
      .accountsPartial({
        epoch,
        cranker: wallet.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .remainingAccounts(remainingAccounts)
      .rpc();
  }

  await program.methods
    .scratch()
    .accountsPartial({ pool, epoch, position, userEpoch, owner: wallet.publicKey })
    .remainingAccounts([0, 1].map((ticket) => {
      const ticketBytes = Buffer.alloc(8);
      ticketBytes.writeBigUInt64LE(BigInt(ticket));
      return {
        pubkey: pda(
          program.programId,
          Buffer.from("winner"),
          epoch.toBuffer(),
          ticketBytes,
        ),
        isWritable: false,
        isSigner: false,
      };
    }))
    .rpc();
  const positionAfterScratch = await program.account.userPosition.fetch(position);
  const userEpochAfterScratch = await program.account.userEpoch.fetch(userEpoch);
  if (!userEpochAfterScratch.scratched) {
    throw new Error("Scratch did not finish all entries.");
  }
  if (positionAfterScratch.winnings.lte(new anchor.BN(0))) {
    throw new Error("The seeded draw produced no prize for the demo wallet.");
  }

  const beforeWithdraw = await getAccount(connection, userTokens.address, "confirmed");
  const lastRegistryPage = registryPage;
  await program.methods
    .withdraw()
    .accountsPartial({
      state,
      pool,
      epoch,
      position,
      depositVault: poolData.depositVault,
      prizeVault: poolData.prizeVault,
      registryPage,
      lastRegistryPage,
      movedPosition: position,
      userTokens: userTokens.address,
      owner: wallet.publicKey,
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .rpc();
  const afterWithdraw = await getAccount(connection, userTokens.address, "confirmed");
  const prize = BigInt(positionAfterScratch.winnings.toString());
  const expected = BigInt(DEPOSIT_UNITS * TIER * 10 ** TOKEN_DECIMALS) + prize;
  const received = afterWithdraw.amount - beforeWithdraw.amount;
  if (received !== expected) {
    throw new Error(`Withdrawal returned ${received} base units; expected principal plus prize (${expected}).`);
  }

  console.log(`Faucet: 100 Test USDC`);
  console.log(`Deposited: ${DEPOSIT_UNITS} Test USDC`);
  console.log(`Prize recorded: ${Number(prize) / 10 ** TOKEN_DECIMALS} Test USDC`);
  console.log(`Withdrawn: ${Number(received) / 10 ** TOKEN_DECIMALS} Test USDC (principal plus prize)`);
  console.log(`Verified demo epoch: ${epoch.toBase58()}`);
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
