import { createHash } from "crypto";
import { readFileSync } from "fs";
import {
  AccountMeta,
  Connection,
  Keypair,
  PublicKey,
  sendAndConfirmTransaction,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from "@solana/web3.js";

const DEVNET_RPC_URL = "https://api.devnet.solana.com";
const DEVNET_GENESIS_HASH = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
const PROGRAM_ID = new PublicKey("2i3siASbj338jUHEbUfJbAXBxpVGLRKhbkNSjvFkhTHE");
const POOL_ID = new PublicKey("2YvU9iAmihtWS2wyxRsNjczAsBxfkK6iB79rdMG9CUL2");
const CRANK_SIGNER_ID = new PublicKey("HZJu39FvK1c3bibth3GC9qgygkggsS7fiMrQfmXM1fvY");
const SLOT_HASHES_ID = new PublicKey("SysvarS1otHashes111111111111111111111111111");
const REGISTRY_CAPACITY = 16n;
const WINNER_BATCH_SIZE = 20;
const MAX_ACTIONS_PER_RUN = 12;

const connection = new Connection(DEVNET_RPC_URL, "confirmed");

interface PoolData {
  currentEpoch: bigint;
  prizeVault: PublicKey;
  registryCount: bigint;
}

interface EpochData {
  phase: number;
  depositEnd: bigint;
  lockEnd: bigint;
  withdrawEnd: bigint;
  totalEntries: bigint;
  randomSeed: Buffer;
  rolloverCursor: bigint;
  assignmentCursor: bigint;
  winnerCount: bigint;
  winnersGenerated: bigint;
  winnerNonce: bigint;
  rolloverComplete: boolean;
  entriesAssigned: boolean;
}

function u64(value: bigint): Buffer {
  const bytes = Buffer.alloc(8);
  bytes.writeBigUInt64LE(value);
  return bytes;
}

function readAccountU64(data: Buffer, offset: number): bigint {
  return data.readBigUInt64LE(offset);
}

function readAccountI64(data: Buffer, offset: number): bigint {
  return data.readBigInt64LE(offset);
}

function accountPubkey(data: Buffer, offset: number): PublicKey {
  return new PublicKey(data.subarray(offset, offset + 32));
}

function decodePool(data: Buffer): PoolData {
  return {
    currentEpoch: readAccountU64(data, 17),
    prizeVault: accountPubkey(data, 81),
    registryCount: readAccountU64(data, 113),
  };
}

function decodeEpoch(data: Buffer): EpochData {
  return {
    phase: data[48],
    depositEnd: readAccountI64(data, 49),
    lockEnd: readAccountI64(data, 57),
    withdrawEnd: readAccountI64(data, 65),
    totalEntries: readAccountU64(data, 73),
    randomSeed: data.subarray(105, 137),
    rolloverCursor: readAccountU64(data, 137),
    assignmentCursor: readAccountU64(data, 145),
    winnerCount: readAccountU64(data, 161),
    winnersGenerated: readAccountU64(data, 169),
    winnerNonce: readAccountU64(data, 177),
    rolloverComplete: data[193] === 1,
    entriesAssigned: data[194] === 1,
  };
}

function decodeRegistry(data: Buffer): PublicKey[] {
  const length = data.readUInt32LE(48);
  if (data.length < 52 + length * 32) {
    throw new Error("Registry page data is truncated.");
  }
  return Array.from({ length }, (_, index) =>
    accountPubkey(data, 52 + index * 32),
  );
}

async function accountData(address: PublicKey, label: string): Promise<Buffer> {
  const account = await connection.getAccountInfo(address, "confirmed");
  if (!account) {
    throw new Error(`${label} account ${address.toBase58()} was not found.`);
  }
  if (!account.owner.equals(PROGRAM_ID)) {
    throw new Error(`${label} account is not owned by the deployed program.`);
  }
  return account.data;
}

function epochAddress(pool: PublicKey, number: bigint): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("epoch"), pool.toBuffer(), u64(number)],
    PROGRAM_ID,
  )[0];
}

function registryAddress(pool: PublicKey, page: bigint): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("registry"), pool.toBuffer(), u64(page)],
    PROGRAM_ID,
  )[0];
}

function positionAddress(owner: PublicKey, pool: PublicKey): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("position"), owner.toBuffer(), pool.toBuffer()],
    PROGRAM_ID,
  )[0];
}

function userEpochAddress(owner: PublicKey, epoch: PublicKey): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("user_epoch"), owner.toBuffer(), epoch.toBuffer()],
    PROGRAM_ID,
  )[0];
}

function winnerAddress(epoch: PublicKey, ticket: bigint): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("winner"), epoch.toBuffer(), u64(ticket)],
    PROGRAM_ID,
  )[0];
}

function meta(
  pubkey: PublicKey,
  isWritable = false,
  isSigner = false,
): AccountMeta {
  return { pubkey, isWritable, isSigner };
}

function instruction(
  name: string,
  args: Buffer[],
  keys: AccountMeta[],
): TransactionInstruction {
  const discriminator = createHash("sha256")
    .update(`global:${name}`)
    .digest()
    .subarray(0, 8);
  return new TransactionInstruction({
    programId: PROGRAM_ID,
    keys,
    data: Buffer.concat([discriminator, ...args]),
  });
}

async function crankSigner(): Promise<Keypair> {
  const secretJson = process.env.DEVNET_CRANK_KEYPAIR_JSON;
  const keypairPath =
    process.env.DEVNET_CRANK_KEYPAIR_FILE ??
    "target/devnet-crank-wallet.json";
  const secret = secretJson
    ? JSON.parse(secretJson)
    : JSON.parse(readFileSync(keypairPath, "utf8"));
  if (
    !Array.isArray(secret) ||
    secret.some((byte) => !Number.isInteger(byte) || byte < 0 || byte > 255)
  ) {
    throw new Error("Crank keypair must be a JSON array of secret-key bytes.");
  }
  return Keypair.fromSecretKey(Uint8Array.from(secret));
}

async function sendCrank(
  signer: Keypair,
  name: string,
  ix: TransactionInstruction,
): Promise<void> {
  const signature = await sendAndConfirmTransaction(
    connection,
    new Transaction().add(ix),
    [signer],
    { commitment: "confirmed", preflightCommitment: "confirmed" },
  );
  console.log(
    `${name}: https://explorer.solana.com/tx/${signature}?cluster=devnet`,
  );
}

function phaseName(phase: number): string {
  return (
    ["DEPOSIT", "EXTENDED", "LOCKED", "DRAWN", "WITHDRAW", "CANCELLED", "CLOSED"][
      phase
    ] ?? `UNKNOWN(${phase})`
  );
}

async function logState(): Promise<void> {
  const pool = decodePool(await accountData(POOL_ID, "Pool"));
  const epoch = decodeEpoch(
    await accountData(epochAddress(POOL_ID, pool.currentEpoch), "Current epoch"),
  );
  console.log(
    `State: epoch=${pool.currentEpoch} phase=${phaseName(epoch.phase)} ` +
      `entries=${epoch.totalEntries} registry=${pool.registryCount} ` +
      `rolloverComplete=${epoch.rolloverComplete}`
  );
}

async function main(): Promise<void> {
  const genesisHash = await connection.getGenesisHash();
  if (genesisHash !== DEVNET_GENESIS_HASH) {
    throw new Error("RPC is not Solana devnet; refusing to sign transactions.");
  }

  const signer = await crankSigner();
  if (!signer.publicKey.equals(CRANK_SIGNER_ID)) {
    throw new Error(
      `Configured signer must be the dedicated devnet crank wallet ${CRANK_SIGNER_ID.toBase58()}.`,
    );
  }
  console.log(`Devnet crank signer: ${signer.publicKey.toBase58()}`);

  for (let action = 0; action < MAX_ACTIONS_PER_RUN; action++) {
    const pool = decodePool(await accountData(POOL_ID, "Pool"));
    const epochKey = epochAddress(POOL_ID, pool.currentEpoch);
    const epoch = decodeEpoch(await accountData(epochKey, "Current epoch"));
    const now = BigInt(Math.floor(Date.now() / 1000));

    if (!epoch.rolloverComplete) {
      if (pool.currentEpoch === 0n) {
        throw new Error("Epoch zero cannot have an incomplete prior rollover.");
      }
      const sourceNumber = pool.currentEpoch - 1n;
      const sourceKey = epochAddress(POOL_ID, sourceNumber);
      const source = decodeEpoch(await accountData(sourceKey, "Rollover source"));
      const cancelled = source.phase === 5;
      if (!cancelled && source.phase !== 6) {
        throw new Error("Rollover source is neither CLOSED nor CANCELLED.");
      }
      if (cancelled && pool.registryCount === 0n) {
        throw new Error("Cancelled rollover is incomplete despite an empty registry.");
      }

      const pageIndex = cancelled
        ? (pool.registryCount - 1n) / REGISTRY_CAPACITY
        : source.rolloverCursor / REGISTRY_CAPACITY;
      const pageKey = registryAddress(POOL_ID, pageIndex);
      const owners = decodeRegistry(
        await accountData(pageKey, "Rollover registry page"),
      );
      const remainingAccounts: AccountMeta[] = [];
      if (cancelled) {
        const lastOwner = owners[owners.length - 1];
        if (!lastOwner) {
          throw new Error("Cancelled rollover registry page has no last owner.");
        }
        remainingAccounts.push(meta(positionAddress(lastOwner, POOL_ID), true));
      } else {
        for (const owner of owners) {
          remainingAccounts.push(meta(positionAddress(owner, POOL_ID), true));
          remainingAccounts.push(meta(userEpochAddress(owner, epochKey), true));
        }
      }
      if (remainingAccounts.length === 0) {
        throw new Error("Rollover page produced no remaining accounts.");
      }

      const ix = instruction(
        "rollover_batch",
        [u64(sourceNumber), u64(pageIndex)],
        [
          meta(POOL_ID, true),
          meta(sourceKey, true),
          meta(epochKey, true),
          meta(pageKey, true),
          meta(signer.publicKey, true, true),
          meta(SystemProgram.programId),
          ...remainingAccounts,
        ],
      );
      await sendCrank(signer, "rollover_batch", ix);
      continue;
    }

    if (
      (epoch.phase === 0 || epoch.phase === 1) &&
      now >= epoch.depositEnd
    ) {
      const ix = instruction("close_deposit_window", [], [
        meta(POOL_ID, true),
        meta(epochKey, true),
        meta(signer.publicKey, false, true),
      ]);
      await sendCrank(signer, "close_deposit_window", ix);
      continue;
    }

    if (epoch.phase === 2 && !epoch.entriesAssigned) {
      const pageIndex = epoch.assignmentCursor / REGISTRY_CAPACITY;
      const pageKey = registryAddress(POOL_ID, pageIndex);
      const owners = decodeRegistry(
        await accountData(pageKey, "Assignment registry page"),
      );
      if (owners.length === 0) {
        throw new Error("Entry assignment registry page is empty.");
      }
      const remainingAccounts = owners.map((owner) =>
        meta(userEpochAddress(owner, epochKey), true),
      );
      const ix = instruction(
        "assign_entries_batch",
        [u64(pageIndex)],
        [
          meta(POOL_ID),
          meta(epochKey, true),
          meta(pageKey, true),
          meta(signer.publicKey, false, true),
          ...remainingAccounts,
        ],
      );
      await sendCrank(signer, "assign_entries_batch", ix);
      continue;
    }

    if (
      epoch.phase === 2 &&
      epoch.entriesAssigned &&
      now >= epoch.lockEnd
    ) {
      const stateKey = PublicKey.findProgramAddressSync(
        [Buffer.from("state")],
        PROGRAM_ID,
      )[0];
      const ix = instruction("draw", [], [
        meta(stateKey),
        meta(POOL_ID, true),
        meta(epochKey, true),
        meta(pool.prizeVault),
        meta(SLOT_HASHES_ID),
        meta(signer.publicKey, false, true),
      ]);
      await sendCrank(signer, "draw", ix);
      continue;
    }

    if (
      (epoch.phase === 3 || epoch.phase === 4) &&
      epoch.winnersGenerated < epoch.winnerCount
    ) {
      if (epoch.totalEntries === 0n) {
        throw new Error("Cannot select winners for an epoch with no entries.");
      }
      const winners = [];
      for (let offset = 0; offset < WINNER_BATCH_SIZE; offset++) {
        const nonce = epoch.winnerNonce + BigInt(offset);
        const digest = createHash("sha256")
          .update(epoch.randomSeed)
          .update(u64(nonce))
          .digest();
        const ticket = digest.readBigUInt64LE(0) % epoch.totalEntries;
        winners.push(meta(winnerAddress(epochKey, ticket), true));
      }
      const ix = instruction("select_winners_batch", [], [
        meta(epochKey, true),
        meta(signer.publicKey, true, true),
        meta(SystemProgram.programId),
        ...winners,
      ]);
      await sendCrank(signer, "select_winners_batch", ix);
      continue;
    }

    if (
      epoch.phase === 5 ||
      ((epoch.phase === 3 || epoch.phase === 4) &&
        now >= epoch.withdrawEnd)
    ) {
      const nextEpochNumber = pool.currentEpoch + 1n;
      const nextEpochKey = epochAddress(POOL_ID, nextEpochNumber);
      const ix = instruction(
        "close_epoch",
        [u64(nextEpochNumber)],
        [
          meta(POOL_ID, true),
          meta(epochKey, true),
          meta(nextEpochKey, true),
          meta(signer.publicKey, true, true),
          meta(SystemProgram.programId),
        ],
      );
      await sendCrank(signer, "close_epoch", ix);
      continue;
    }

    console.log("No permissionless crank action is due.");
    await logState();
    return;
  }

  console.warn(
    `Reached the ${MAX_ACTIONS_PER_RUN}-transaction bound; the next scheduled run can continue.`,
  );
  await logState();
}

main().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
});
