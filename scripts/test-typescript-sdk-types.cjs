// node scripts/test-typescript-sdk-types.cjs <generated TypeScript SDK directory>
//
// Type-checks every file of a generated TypeScript SDK under `strict`, then
// profiles one message of each kind through its transactions module. Put the
// SDK where Node finds `typescript`, `@types/node` and `@solana/web3.js`: a
// directory next to a `node_modules` that has them.
//
//   hopper compile --emit ts "@program.manifest.json" --out-dir check/sdk
//   node scripts/test-typescript-sdk-types.cjs check/sdk
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const path = require("node:path");

const sdk = path.resolve(process.argv[2] ?? "");
assert(fs.existsSync(path.join(sdk, "transactions.ts")), "usage: test-typescript-sdk-types.cjs <SDK directory>");
const deps = createRequire(path.join(sdk, "index.ts"));
const ts = deps("typescript");
const web3 = deps("@solana/web3.js");

const files = fs
  .readdirSync(sdk)
  .filter((name) => name.endsWith(".ts"))
  .map((name) => path.join(sdk, name));
const program = ts.createProgram(files, {
  strict: true,
  target: ts.ScriptTarget.ES2022,
  module: ts.ModuleKind.CommonJS,
  moduleResolution: ts.ModuleResolutionKind.Node10,
  esModuleInterop: true,
  skipLibCheck: true,
  typeRoots: [path.dirname(path.dirname(deps.resolve("@types/node/package.json")))],
  types: ["node"],
});
const emitted = new Map();
const result = program.emit(undefined, (file, text) => emitted.set(path.basename(file), text));
const diagnostics = [...ts.getPreEmitDiagnostics(program), ...result.diagnostics];
const report = ts.formatDiagnostics(diagnostics, {
  getCanonicalFileName: (name) => name,
  getCurrentDirectory: () => sdk,
  getNewLine: () => "\n",
});
assert.equal(diagnostics.length, 0, report);

// The transactions module imports nothing of the SDK, so it loads alone.
const loaded = { exports: {} };
new Function("require", "module", "exports", emitted.get("transactions.js"))(deps, loaded, loaded.exports);
const { profileMessage } = loaded.exports;

const { PublicKey, SystemProgram, TransactionMessage } = web3;
const payer = new PublicKey(new Uint8Array(32).fill(8));
const to = new PublicKey(new Uint8Array(32).fill(7));
const transfer = SystemProgram.transfer({ fromPubkey: payer, toPubkey: to, lamports: 5 });
const message = new TransactionMessage({
  payerKey: payer,
  recentBlockhash: new PublicKey(new Uint8Array(32).fill(3)).toBase58(),
  instructions: [transfer],
});
const shape = (profile) => ({
  accounts: profile.accounts.map((a) => [a.pubkey.toBase58(), a.isSigner, a.isWritable]),
  instructions: profile.instructions.map((i) => [
    i.programId.toBase58(),
    i.keys.map((k) => k.pubkey.toBase58()),
    [...i.data],
  ]),
});

const compiled = message.compileToV0Message();
const expected = shape(profileMessage({ message: compiled }));
assert.deepEqual(expected.accounts, [
  [payer.toBase58(), true, true],
  [to.toBase58(), false, true],
  [SystemProgram.programId.toBase58(), false, false],
]);
assert.deepEqual(shape(profileMessage({ message: message.compileToLegacyMessage() })), expected);
const kinds = ["legacy", "version 0"];

// web3.js has a version 1 message of its own from 1.99.0.
if (web3.MessageV1 !== undefined) {
  const own = new web3.MessageV1({
    header: compiled.header,
    staticAccountKeys: compiled.staticAccountKeys,
    recentBlockhash: compiled.recentBlockhash,
    compiledInstructions: compiled.compiledInstructions,
  });
  assert.equal(own.version, 1);
  assert.deepEqual(shape(profileMessage({ message: own })), expected);
  kinds.push("version 1 of web3.js");
}

// Kit's compiled version 1 message, by its shape.
const kit = {
  version: 1,
  numStaticAccounts: 3,
  numInstructions: 1,
  staticAccounts: [payer.toBase58(), to.toBase58(), SystemProgram.programId.toBase58()],
  header: { numSignerAccounts: 1, numReadonlySignerAccounts: 0, numReadonlyNonSignerAccounts: 1 },
  instructionHeaders: [
    { programAccountIndex: 2, numInstructionAccounts: 2, numInstructionDataBytes: transfer.data.length },
  ],
  instructionPayloads: [{ instructionAccountIndices: [0, 1], instructionData: Uint8Array.from(transfer.data) }],
};
assert.deepEqual(shape(profileMessage({ message: kit })), expected);
assert.throws(
  () => profileMessage({ message: { ...kit, numStaticAccounts: 4 } }),
  /Invalid v1 account or instruction header/,
);
kinds.push("version 1 of Kit");

const version = deps("@solana/web3.js/package.json").version;
console.log(`${files.length} files type-check under strict with web3.js ${version}; profiled alike: ${kinds.join(", ")}.`);
