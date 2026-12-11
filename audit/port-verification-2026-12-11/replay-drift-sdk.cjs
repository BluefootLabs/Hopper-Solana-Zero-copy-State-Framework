const assert = require("node:assert/strict");
const { createRequire } = require("node:module");

const sdkRequire = createRequire(require.resolve("@drift-labs/sdk/package.json"));
const { TokenFaucet } = sdkRequire("./lib/node/tokenFaucet");
const { BN } = sdkRequire("@coral-xyz/anchor");
const { PublicKey, SYSVAR_RENT_PUBKEY, SystemProgram } = sdkRequire("@solana/web3.js");
const { TOKEN_PROGRAM_ID } = sdkRequire("@solana/spl-token");
const snapshot = require("../drift-faucet-config-2026-12-11.json");
const reference = require("../drift-faucet-client-2026-12-11.json");

async function main() {
  const version = sdkRequire("./package.json").version;
  assert.equal(version, "2.163.0-beta.0");
  const programId = new PublicKey(snapshot.program);
  const mint = new PublicKey(snapshot.mint);
  const admin = new PublicKey(snapshot.admin);
  const recipient = new PublicKey(Buffer.alloc(32, 19));
  const reads = [];
  const transactions = [];
  const connection = {
    async getAccountInfoAndContext(key) {
      assert.equal(key.toBase58(), snapshot.config);
      reads.push(key.toBase58());
      return {
        context: { slot: snapshot.slot },
        value: { owner: programId, data: Buffer.from(snapshot.accountBase64, "base64") },
      };
    },
  };
  // Capture the wallet's outbound instruction before any signing or network call.
  const context = {
    connection: { toConnection: () => connection },
    async sendTransaction(tx) {
      assert.equal(tx.instructions.length, 1);
      transactions.push(tx.instructions[0]);
      return "captured";
    },
  };
  const faucet = new TokenFaucet(connection, { publicKey: admin }, programId, mint,
    { commitment: "finalized" }, context);
  const [config, bump] = await faucet.getFaucetConfigPublicKeyAndNonce();
  assert.equal(config.toBase58(), snapshot.config);
  assert.equal(bump, snapshot.configBump);
  const authority = await faucet.getMintAuthority();
  assert.equal(authority.toBase58(), snapshot.mintAuthority);
  const state = await faucet.fetchState();
  for (const field of ["admin", "mint", "mintAuthority"]) {
    assert.equal(state[field].toBase58(), snapshot[field]);
  }
  assert.equal(state.mintAuthorityNonce, snapshot.mintAuthorityNonce);
  assert.deepEqual(reads, [snapshot.config]);

  await faucet.initialize();
  await faucet.mintToUser(recipient, new BN(513));
  await faucet.transferMintAuthority();
  const expectedKeys = {
    initialize: [config, admin, mint, SYSVAR_RENT_PUBKEY, SystemProgram.programId, TOKEN_PROGRAM_ID],
    mintToUser: [config, mint, recipient, authority, TOKEN_PROGRAM_ID],
    transferMintAuthority: [config, admin, mint, authority, TOKEN_PROGRAM_ID],
  };
  assert.equal(transactions.length, Object.keys(expectedKeys).length);
  const calls = {};
  for (const [i, [name, keys]] of Object.entries(expectedKeys).entries()) {
    const ix = transactions[i];
    const expected = reference.instructions[name];
    assert(ix.programId.equals(programId));
    assert.deepEqual([...ix.data], expected.data);
    assert.deepEqual(ix.keys.map(meta => meta.pubkey.toBase58()), keys.map(key => key.toBase58()));
    assert.deepEqual(ix.keys.map(meta => [meta.isSigner, meta.isWritable]), expected.roles);
    calls[name] = {
      data: ix.data.toString("hex"),
      keys: ix.keys.map(meta => meta.pubkey.toBase58()),
      roles: ix.keys.map(meta => [meta.isSigner, meta.isWritable]),
    };
  }
  console.log(JSON.stringify({
    sdkVersion: version, node: process.version, program: snapshot.program, accountSlot: snapshot.slot,
    config: config.toBase58(), configBump: bump, mintAuthority: authority.toBase58(), calls,
  }, null, 2));
}

main().catch(error => { console.error(error); process.exitCode = 1; });
