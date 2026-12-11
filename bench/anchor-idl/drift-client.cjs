// Build the calls with the Anchor version used by Drift's tokenFaucet.ts.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { BorshAccountsCoder, BN, Program, web3 } = require("@coral-xyz/anchor");

const [idlFile, snapshotFile] = process.argv.slice(2);
const idl = JSON.parse(fs.readFileSync(idlFile, "utf8"));
const snapshot = JSON.parse(fs.readFileSync(snapshotFile, "utf8"));
const version = require("@coral-xyz/anchor/package.json").version;
assert.equal(version, "0.29.0");
const faucet = new BorshAccountsCoder(idl).decode(
  "FaucetConfig",
  Buffer.from(snapshot.accountBase64, "base64"),
);
for (const field of ["admin", "mint", "mintAuthority"]) {
  assert.equal(faucet[field].toBase58(), snapshot[field]);
}
assert.equal(faucet.mintAuthorityNonce, snapshot.mintAuthorityNonce);

const id = new web3.PublicKey(snapshot.program);
const provider = { connection: new web3.Connection("https://api.devnet.solana.com") };
const program = new Program(idl, id, provider);
const instructions = {};
for (const ix of idl.instructions) {
  // Distinct local accounts expose any change in the sequence of metas.
  const accounts = Object.fromEntries(ix.accounts.map(({ name }, i) => [
    name, new web3.PublicKey(Buffer.alloc(32, i + 1)),
  ]));
  const args = ix.name === "mintToUser" ? [new BN(513)] : [];
  const built = program.instruction[ix.name](...args, { accounts });
  assert(built.programId.equals(id));
  const roles = built.keys.map(({ pubkey, isSigner, isWritable }, i) => {
    assert(pubkey.equals(accounts[ix.accounts[i].name]));
    return [isSigner, isWritable];
  });
  instructions[ix.name] = { data: Array.from(built.data), roles };
}
assert.deepEqual(Object.keys(instructions).sort(), ["initialize", "mintToUser", "transferMintAuthority"]);
console.log(JSON.stringify({ anchorVersion: version, program: id.toBase58(), instructions }, null, 2));
