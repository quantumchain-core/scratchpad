describe("Scratchpad v3 secure", () => {
  it("monthly + prize vault + 1 lamport hack fails", async function () {
    this.timeout(180000);
    const programId = new web3.PublicKey("F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc");
    const wallet = pg.wallet.publicKey;
    const SLOT_HASHES = new web3.PublicKey("SysvarS1otHashes111111111111111111111111111");
    console.log("Wallet:", wallet.toString());

    async function disc(name) {
      const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode("global:" + name));
      return Buffer.from(hash).slice(0, 8);
    }
    function u64(n) { return new BN(n).toArrayLike(Buffer, "le", 8); }
    async function send(name, data, keys) {
      const ix = new web3.TransactionInstruction({ programId, keys, data });
      const tx = new web3.Transaction().add(ix);
      const sig = await pg.connection.sendTransaction(tx, [pg.wallet.keypair]);
      await pg.connection.confirmTransaction(sig, "confirmed");
      console.log(name, "tx:", sig);
      return sig;
    }

    const [state] = web3.PublicKey.findProgramAddressSync([Buffer.from("state3")], programId);
    const tierBuf = Buffer.alloc(8);
    tierBuf.writeBigUInt64LE(BigInt(5));
    const [pool] = web3.PublicKey.findProgramAddressSync([Buffer.from("pool3"), tierBuf, Buffer.from([0])], programId);
    const [prizeVault] = web3.PublicKey.findProgramAddressSync([Buffer.from("prize"), pool.toBuffer()], programId);
    const [userMonthly] = web3.PublicKey.findProgramAddressSync([Buffer.from("user3"), wallet.toBuffer(), pool.toBuffer(), Buffer.from([2])], programId);
    const [userYearly] = web3.PublicKey.findProgramAddressSync([Buffer.from("user3"), wallet.toBuffer(), pool.toBuffer(), Buffer.from([3])], programId);
    console.log("State3:", state.toString());
    console.log("Pool3:", pool.toString());
    console.log("PrizeVault:", prizeVault.toString());

    const sys = { pubkey: web3.SystemProgram.programId, isSigner: false, isWritable: false };
    const me = { pubkey: wallet, isSigner: true, isWritable: true };
    const st = { pubkey: state, isSigner: false, isWritable: true };
    const pl = { pubkey: pool, isSigner: false, isWritable: true };
    const pv = { pubkey: prizeVault, isSigner: false, isWritable: true };

    try {
      await send("initialize", await disc("initialize"), [st, me, sys]);
    } catch (e) { console.log("initialize skip"); }

    try {
      await send("create_pool", Buffer.concat([await disc("create_pool"), u64(5), Buffer.from([0])]), [st, pl, pv, me, sys]);
    } catch (e) { console.log("create_pool skip"); }

    // Monthly deposit 0.1 SOL, lock 2
    await send("deposit_monthly", Buffer.concat([await disc("deposit"), u64(100000000), Buffer.from([2])]),
      [st, pl, { pubkey: userMonthly, isSigner: false, isWritable: true }, me, sys]);

    // HACK TRY: 1 lamport yearly, lock 3, alag account
    await send("deposit_1lamport_yearly", Buffer.concat([await disc("deposit"), u64(1), Buffer.from([3])]),
      [st, pl, { pubkey: userYearly, isSigner: false, isWritable: true }, me, sys]);

    // Harvest 0.05, 90% prize vault me jayega
    await send("harvest_yield", Buffer.concat([await disc("harvest_yield"), u64(50000000)]), [st, pl, pv, me, sys]);
    console.log("Prize vault balance:", await pg.connection.getBalance(prizeVault));
    console.log("Pool balance:", await pg.connection.getBalance(pool));

    console.log("Waiting 65s...");
    await new Promise(r => setTimeout(r, 65000));

    let before = await pg.connection.getBalance(wallet);
    await send("scratch_monthly", Buffer.concat([await disc("scratch"), Buffer.from([2])]),
      [st, pl, pv, { pubkey: userMonthly, isSigner: false, isWritable: true }, me,
       { pubkey: SLOT_HASHES, isSigner: false, isWritable: false }]);
    console.log("Monthly reward approx:", (await pg.connection.getBalance(wallet)) - before);

    before = await pg.connection.getBalance(wallet);
    await send("scratch_1lamport_hack", Buffer.concat([await disc("scratch"), Buffer.from([3])]),
      [st, pl, pv, { pubkey: userYearly, isSigner: false, isWritable: true }, me,
       { pubkey: SLOT_HASHES, isSigner: false, isWritable: false }]);
    const hackReward = (await pg.connection.getBalance(wallet)) - before;
    console.log("Hack reward approx (fee minus, 0 ya negative hona chahiye):", hackReward);

    await send("withdraw_monthly", Buffer.concat([await disc("withdraw"), Buffer.from([2])]),
      [st, pl, { pubkey: userMonthly, isSigner: false, isWritable: true }, me]);
    await send("withdraw_yearly", Buffer.concat([await disc("withdraw"), Buffer.from([3])]),
      [st, pl, { pubkey: userYearly, isSigner: false, isWritable: true }, me]);

    console.log("Prize vault balance after:", await pg.connection.getBalance(prizeVault));
    console.log("ALL V3 TESTS DONE");
  });
});
