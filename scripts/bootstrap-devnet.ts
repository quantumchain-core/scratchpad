import * as anchor from "@coral-xyz/anchor";
import { createAccount } from "@solana/spl-token";
import { Keypair, PublicKey, SystemProgram, LAMPORTS_PER_SOL } from "@solana/web3.js";
import fs from "fs";
import path from "path";

const DEV_AUTHORITY = Keypair.fromSeed(Buffer.alloc(32));
const DEVNET_USDC = new PublicKey("4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU");
const TOKEN_PROGRAM_ID = new PublicKey("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

async function main() {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);
  const payer = (provider.wallet as anchor.Wallet & { payer: Keypair }).payer;
  const idlPath = path.resolve("target/idl/scratchpad.json");
  const idl = JSON.parse(fs.readFileSync(idlPath, "utf8"));
  const program = new anchor.Program(idl, provider);
  const mint = new PublicKey(process.env.USDC_MINT || DEVNET_USDC);
  const [state] = PublicKey.findProgramAddressSync([Buffer.from("state")], program.programId);

  if ((await provider.connection.getBalance(DEV_AUTHORITY.publicKey)) < LAMPORTS_PER_SOL / 2) {
    const signature = await provider.connection.requestAirdrop(DEV_AUTHORITY.publicKey, 2 * LAMPORTS_PER_SOL);
    await provider.connection.confirmTransaction(signature, "confirmed");
  }
  if (!(await provider.connection.getAccountInfo(state))) {
    await program.methods
      .initialize(mint)
      .accounts({
        state,
        authority: DEV_AUTHORITY.publicKey,
        usdcMint: mint,
        systemProgram: SystemProgram.programId,
      })
      .signers([DEV_AUTHORITY])
      .rpc();
  }

  for (const tier of [1, 5, 10, 20, 100]) {
    const tierBytes = Buffer.alloc(8);
    tierBytes.writeBigUInt64LE(BigInt(tier));
    for (let lockType = 0; lockType < 4; lockType++) {
      const [pool] = PublicKey.findProgramAddressSync(
        [Buffer.from("pool"), tierBytes, Buffer.from([lockType])],
        program.programId,
      );
      if (await provider.connection.getAccountInfo(pool)) {
        console.log(`Pool $${tier}, lock ${lockType}: already initialized`);
        continue;
      }

      const [epoch] = PublicKey.findProgramAddressSync(
        [Buffer.from("epoch"), pool.toBuffer(), Buffer.alloc(8)],
        program.programId,
      );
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
          authority: DEV_AUTHORITY.publicKey,
          usdcMint: mint,
          tokenProgram: TOKEN_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
        })
        .signers([DEV_AUTHORITY])
        .rpc();
      console.log(`Pool $${tier}, lock ${lockType}: ${pool.toBase58()}`);
    }
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
