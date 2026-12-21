describe("Scratchpad manual", () => {
  it("initialize + pool + deposit + harvest + scratch", async () => {
    const programId = new web3.PublicKey(
      "F1wTHvVKfsS14HMCiUreLSYt3n9e1xZkMkKWR2xsaxYc"
    );
    const wallet = pg.wallet.publicKey;
    console.log("Wallet:", wallet.toString());

    async function disc(name) {
      const hash = await crypto.subtle.digest(
        "SHA-256",
        new TextEncoder().encode("global:" + name)
      );
      return Buffer.from(hash).slice(0, 8);
    }
    function u64(n) {
      return new BN(n).toArrayLike(Buffer, "le", 8);
    }

    async function send(name, data, keys) {
      const ix = new web3.TransactionInstruction({ programId, keys, data });
      const tx = new web3.Transaction().add(ix);
      const sig = await pg.connection.sendTransaction(tx, [pg.wallet.keypair]);
      await pg.connection.confirmTransaction(sig, "confirmed");
      console.log(name, "tx:", sig);
      return sig;
    }

    const [state] = web3.PublicKey.findProgramAddressSync(
      [Buffer.from("state")],
      programId
    );
    const tierBuf = Buffer.alloc(4);
    tierBuf.writeUInt32LE(5);
    const [pool] = web3.PublicKey.findProgramAddressSync(
      [Buffer.from("pool"), tierBuf, Buffer.from([0])],
      programId
    );
    const [userAccount] = web3.PublicKey.findProgramAddressSync(
      [Buffer.from("user"), wallet.toBuffer(), pool.toBuffer()],
      programId
    );
    console.log("State:", state.toString());
    console.log("Pool:", pool.toString());
    console.log("User:", userAccount.toString());

    try {
      await send("initialize", await disc("initialize"), [
        { pubkey: state, isSigner: false, isWritable: true },
        { pubkey: wallet, isSigner: true, isWritable: true },
        {
          pubkey: web3.SystemProgram.programId,
          isSigner: false,
          isWritable: false,
        },
      ]);
    } catch (e) {
      console.log("initialize skip:", e.message);
    }

    try {
      const data = Buffer.concat([
        await disc("create_pool"),
        u64(5),
        Buffer.from([0]),
      ]);
      await send("create_pool", data, [
        { pubkey: pool, isSigner: false, isWritable: true },
        { pubkey: wallet, isSigner: true, isWritable: true },
        {
          pubkey: web3.SystemProgram.programId,
          isSigner: false,
          isWritable: false,
        },
      ]);
    } catch (e) {
      console.log("create_pool skip:", e.message);
    }

    await send(
      "deposit",
      Buffer.concat([await disc("deposit"), u64(10000000)]),
      [
        { pubkey: state, isSigner: false, isWritable: true },
        { pubkey: pool, isSigner: false, isWritable: true },
        { pubkey: userAccount, isSigner: false, isWritable: true },
        { pubkey: wallet, isSigner: true, isWritable: true },
        {
          pubkey: web3.SystemProgram.programId,
          isSigner: false,
          isWritable: false,
        },
      ]
    );

    await send(
      "harvest_yield",
      Buffer.concat([await disc("harvest_yield"), u64(5000000)]),
      [
        { pubkey: state, isSigner: false, isWritable: true },
        { pubkey: pool, isSigner: false, isWritable: true },
        { pubkey: wallet, isSigner: true, isWritable: false },
      ]
    );

    await send("scratch", await disc("scratch"), [
      { pubkey: state, isSigner: false, isWritable: true },
      { pubkey: pool, isSigner: false, isWritable: true },
      { pubkey: userAccount, isSigner: false, isWritable: true },
      { pubkey: wallet, isSigner: true, isWritable: false },
    ]);

        const balBefore = await pg.connection.getBalance(wallet);
    console.log("Balance before withdraw:", balBefore);

    await send("withdraw", await disc("withdraw"), [
      { pubkey: state, isSigner: false, isWritable: true },
      { pubkey: pool, isSigner: false, isWritable: true },
      { pubkey: userAccount, isSigner: false, isWritable: true },
      { pubkey: wallet, isSigner: true, isWritable: true },
      { pubkey: wallet, isSigner: false, isWritable: true },
    ]);

    const balAfter = await pg.connection.getBalance(wallet);
    console.log("Balance after withdraw:", balAfter);
    console.log("Principal returned approx:", balAfter - balBefore);

   console.log("ALL TESTS DONE");
  });
});
