describe("Scratchpad v4 commit-reveal", () => {
  it("monthly + hack fail + fund_prize", async function () {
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
    const sleep = (ms) => new Promise(r => setTimeout(r, ms));

    const [state] = web3.PublicKey.findProgramAddressSync([Buffer.from("state3")], programId);
    const tierBuf = Buffer.alloc(8);
    tierBuf.writeBigUInt64LE(BigInt(5));
    const [pool] = web3.PublicKey.findProgramAddressSync([Buffer.from("pool3"), tierBuf, Buffer.from([0])], programId);
    const [prizeVault] = web3.PublicKey.findProgramAddressSync([Buffer.from("prize"), pool.toBuffer()], programId);
    const [userMonthly] = web3.PublicKey.findProgramAddressSync([Buffer.from("user4"), wallet.toBuffer(), pool.toBuffer(), Buffer.from([2])], programId);
    const [userYearly] = web3.PublicKey.findProgramAddressSync([Buffer.from("user4"), wallet.toBuffer(), pool.toBuffer(), Buffer.from([3])], programId);
    console.log("Pool:", pool.toString());
    console.log("PrizeVault:", prizeVault.toString());

    const sys = { pubkey: web3.SystemProgram.programId, isSigner: false, isWritable: false };
    const me = { pubkey: wallet, isSigner: true, isWritable: true };
    const st = { pubkey: state, isSigner: false, isWritable: true };
    const pl = { pubkey: pool, isSigner: false, isWritable: true };
    const pv = { pubkey: prizeVault, isSigner: false, isWritable: true };
    const sh = { pubkey: SLOT_HASHES, isSigner: false, isWritable: false };
    const um = { pubkey: userMonthly, isSigner: false, isWritable: true };
    const uy = { pubkey: userYearly, isSigner: false, isWritable: true };

    // Monthly deposit 0.1 SOL lock 2, aur 1 lamport yearly hack lock 3
    await send("deposit_monthly", Buffer.concat([await disc("deposit"), u64(100000000), Buffer.from([2])]), [st, pl, um, me, sys]);
    await send("deposit_1lamport_yearly", Buffer.concat([await disc("deposit"), u64(1), Buffer.from([3])]), [st, pl, uy, me, sys]);

    // Sponsor test: fund_prize 0.01 SOL, authority check nahi hai is me
    await send("fund_prize", Buffer.concat([await disc("fund_prize"), u64(10000000)]), [pl, pv, me, sys]);
    console.log("Prize vault balance:", await pg.connection.getBalance(prizeVault));

    console.log("Waiting 65s for scratch interval...");
    await sleep(65000);

    // Monthly: request, phir reveal
    await send("request_monthly", Buffer.concat([await disc("request_scratch"), Buffer.from([2])]), [st, pl, pv, um, me, sh]);

    // Double request fail hona chahiye
    try {
      await send("request_again_should_fail", Buffer.concat([await disc("request_scratch"), Buffer.from([2])]), [st, pl, pv, um, me, sh]);
      console.log("ERROR: double request pass ho gaya!");
    } catch (e) { console.log("Double request correctly blocked"); }

    console.log("Waiting 7s for reveal slot...");
    await sleep(7000);
    let before = await pg.connection.getBalance(wallet);
    await send("reveal_monthly", Buffer.concat([await disc("reveal_scratch"), Buffer.from([2])]), [st, pl, pv, um, me, sh]);
    console.log("Monthly reward approx (fee minus):", (await pg.connection.getBalance(wallet)) - before);

    // Hack: 1 lamport yearly, reward 0 hona chahiye
    await send("request_hack", Buffer.concat([await disc("request_scratch"), Buffer.from([3])]), [st, pl, pv, uy, me, sh]);
    await sleep(7000);
    before = await pg.connection.getBalance(wallet);
    await send("reveal_hack", Buffer.concat([await disc("reveal_scratch"), Buffer.from([3])]), [st, pl, pv, uy, me, sh]);
    console.log("Hack reward approx (sirf fee negative hona chahiye):", (await pg.connection.getBalance(wallet)) - before);

    await send("withdraw_monthly", Buffer.concat([await disc("withdraw"), Buffer.from([2])]), [st, pl, um, me]);
    await send("withdraw_yearly", Buffer.concat([await disc("withdraw"), Buffer.from([3])]), [st, pl, uy, me]);

    console.log("Prize vault balance after:", await pg.connection.getBalance(prizeVault));
    console.log("ALL V4 TESTS DONE");
  });
});
