// Compare source-derived CPI candidates with archived instructions and optional Mollusk traces.
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const {execFileSync} = require("node:child_process");
const { readFileSync } = require("node:fs");
const { createRequire } = require("node:module");
const { resolve } = require("node:path");

const [escrowModule, choiceModule, tracePath, conditionalRun] = process.argv.slice(2);
if (!choiceModule) throw new Error("usage: node scripts/test-source-call-client.cjs <compiled escrow index.js> <compiled runtime-choice index.js> [escrow-cpi-traces.json] [conditional devnet receipt directory]");
const escrow = require(resolve(escrowModule));
const choice = require(resolve(choiceModule));
const { PublicKey, Message, Transaction, TransactionInstruction, TransactionMessage } =
  createRequire(resolve(escrowModule))("@solana/web3.js");
const audit = resolve(__dirname, "../audit");
const archive = resolve(audit, "devnet-evidence-2026-09-30/escrow-round12");
const load = file => JSON.parse(readFileSync(file, "utf8"));
const receipt = load(resolve(archive, "receipt.json"));
const program = new PublicKey(receipt.programId);
const token = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const compact = expr => expr.replace(/\s/g, "");

// Only the top-level message records transaction signer and writable flags.
// For inner instructions the archive records ordered keys, program, data and depth.
function archivedInstruction(lane, tx = load(resolve(archive, lane + ".transaction.json")), accounts = receipt.addresses) {
  assert.equal(tx.version, "legacy");
  assert.equal(tx.meta.err, null);
  const message = new Message(tx.transaction.message);
  const outer = TransactionMessage.decompile(message).instructions;
  assert.equal(outer.length, 1);
  const [ix] = outer;
  assert(ix.programId.equals(program));
  assert.equal(tx.meta.innerInstructions.length, 1);
  const frame = tx.meta.innerInstructions[0];
  assert.equal(frame.index, 0);
  // Decode instruction data using web3's legacy message codec.
  const decoded = new Message({ ...tx.transaction.message, instructions: frame.instructions }).compiledInstructions;
  const inner = decoded.map((call, index) => ({
    accounts: call.accountKeyIndexes.map(i => message.accountKeys[i].toBase58()),
    data: Buffer.from(call.data),
    program: message.accountKeys[call.programIdIndex].toBase58(),
    stackHeight: frame.instructions[index].stackHeight
  }));
  const key = name => new PublicKey(accounts[name]);
  const state = accounts.state ? key("state") : key("escrow_" + lane);
  const vault = accounts.vault ? key("vault") : key("vault_" + lane);
  const [vaultAuthority] = PublicKey.findProgramAddressSync([Buffer.from("escrow-vault"), state.toBuffer()], program);
  const roles = {maker: key("maker"), escrow: state, vaultAuthority, vault, mintA: key("mint_a"),
    makerRefund: key("maker_a"), tokenProgram: new PublicKey(token)};
  const rebuilt = lane === "take" ? escrow.createTakeInstruction({
    amountOffered: 1000n, amountWanted: 2000n
  }, {...roles, taker: key("taker"), mintB: key("mint_b"), takerReceive: key("taker_a"),
    takerSource: key("taker_b"), makerReceive: key("maker_b")}, program)
    : escrow.createCancelInstruction(roles, program);
  assert.deepEqual(rebuilt.keys, ix.keys, "named SDK account bindings differ from the submitted instruction");
  assert.deepEqual(rebuilt.data, ix.data, "generated payload differs from the submitted instruction");
  const vaultIndex = tx.transaction.message.accountKeys.indexOf(vault.toBase58());
  const vaultBefore = tx.meta.preTokenBalances.find(b => b.accountIndex === vaultIndex);
  assert(vaultBefore, "missing archived vault balance");
  assert.equal(vaultBefore.owner, vaultAuthority.toBase58());
  assert.equal(vaultBefore.mint, roles.mintA.toBase58());
  return { ix, inner, balance: BigInt(vaultBefore.uiTokenAmount.amount), state: roles.escrow };
}

function assertTokenSite(site, call, amount, pda, ix, state) {
  const transfer = amount !== null;
  assert.equal(site.builder, transfer ? "TransferChecked" : "CloseAccount");
  assert.equal(site.method, transfer ? (pda ? "invoke_signed_strict" : "invoke_strict") : "invoke_signed");
  assert.equal(site.programId, null); // The typed site's source metadata supplies no program role.
  assert.equal(call.program, token);
  assert.equal(call.stackHeight, 2);
  assert.deepEqual(site.roles.map(r => r.pubkey.toBase58()), call.accounts, "ordered inner keys differ");
  assert.deepEqual(site.roles.map(r => [r.name, r.writable, r.signer]), transfer
    ? [["from", true, false], ["mint", false, false], ["to", true, false], ["authority", false, true]]
    : [["account", true, false], ["destination", true, false], ["authority", false, true]]);
  const data = Buffer.from(call.data);
  if (transfer) {
    assert.equal(data.length, 10);
    assert.equal(data[0], 12);
    assert.equal(data.readBigUInt64LE(1), amount);
    assert.equal(data[9], 6);
  } else {
    assert.deepEqual(data, Buffer.from([9]));
  }
  const authority = site.roles.at(-1);
  assert.equal(authority.source, pda ? "vault_authority" : "taker");
  assert.equal(ix.keys.find(r => r.pubkey.equals(authority.pubkey)).isSigner, !pda);
  if (pda) {
    assert.equal(compact(site.signer.argument), "&signers");
    const bindings = Object.fromEntries(site.signer.bindings.map(b => [b.name, compact(b.expression)]));
    assert.equal(bindings.bump, "[ctx.bumps.vault_authority]");
    assert.match(bindings.seeds, /VAULT_SEED,a\.escrow\.key\(\)\.as_array\(\),&bump/);
    assert.match(bindings.signers, /Signer::from\(&seeds\)/);
    assert.equal(site.signer.bindingsTruncated, false);
    const [derived] = PublicKey.findProgramAddressSync([Buffer.from("escrow-vault"), state.toBuffer()], program);
    assert(derived.equals(authority.pubkey));
  } else {
    assert.equal(site.signer.argument, null);
    assert.deepEqual(site.signer.bindings, []);
  }
}

function checkEscrow(lane, ix, inner, vaultBalance, state) {
  const result = escrow.describeInstructionCalls(ix, program);
  assert.equal(result.instruction, lane);
  assert(result.unknowns.length > 0, "unexpanded helpers and macros must remain visible");
  const take = lane === "take";
  const sites = result.sites;
  assert.equal(sites.length, take ? 4 : 2);
  const transferAmounts = take ? ["amount_wanted", "amount_offered", "balance-amount_offered"] : ["balance"];
  const transferDecimals = take ? ["decimals_b", "decimals_a", "decimals_a"] : ["decimals"];
  if (take) assert(vaultBalance >= ix.data.readBigUInt64LE(1), "expected a funded, successful take");
  const selected = [];
  for (const [index, site] of sites.entries()) {
    if (index < transferAmounts.length) {
      assert.equal(compact(site.operands.amount), transferAmounts[index]);
      assert.equal(compact(site.operands.decimals), transferDecimals[index]);
    } else {
      assert.deepEqual(site.operands, {});
    }
    if (take && index === 2) {
      assert.deepEqual(site.guards.map(g => [compact(g.condition), g.branch]), [["balance>amount_offered", "then"]]);
      if (!(vaultBalance > ix.data.readBigUInt64LE(1))) continue;
    } else {
      assert.deepEqual(site.guards, []);
    }
    selected.push({ site, index });
  }
  assert.equal(selected.length, inner.length);
  const amounts = take
    ? [ix.data.readBigUInt64LE(9), ix.data.readBigUInt64LE(1), vaultBalance - ix.data.readBigUInt64LE(1), null]
    : [vaultBalance, null];
  for (const [i, { site, index }] of selected.entries()) {
    assertTokenSite(site, inner[i], amounts[index], !(take && index === 0), ix, state);
  }
  return result;
}

const take = archivedInstruction("take");
const cancel = archivedInstruction("cancel");
checkEscrow("take", take.ix, take.inner, take.balance, take.state);
checkEscrow("cancel", cancel.ix, cancel.inner, cancel.balance, cancel.state);
assert.throws(() => escrow.describeInstructionCalls(take.ix, new PublicKey(token)));
// Reverse the two writable payment accounts. Their privilege set stays identical.
const reversed = new TransactionInstruction({ ...take.ix, keys: [...take.ix.keys] });
const payerRole = reversed.keys.findIndex(m => m.pubkey.toBase58() === receipt.addresses.taker_b);
const receiverRole = reversed.keys.findIndex(m => m.pubkey.toBase58() === receipt.addresses.maker_b);
assert(payerRole >= 0 && receiverRole >= 0 && payerRole !== receiverRole);
assert(reversed.keys[payerRole].isWritable && reversed.keys[receiverRole].isWritable);
assert(!reversed.keys[payerRole].isSigner && !reversed.keys[receiverRole].isSigner);
[reversed.keys[payerRole], reversed.keys[receiverRole]] = [reversed.keys[receiverRole], reversed.keys[payerRole]];
assert.throws(() => checkEscrow("take", reversed, take.inner, take.balance, take.state), /ordered inner keys differ/);

if (tracePath) {
  const trace = load(resolve(tracePath));
  assert.equal(trace.program, program.toBase58());
  assert.deepEqual(Buffer.from(trace.takeData), take.ix.data);
  assert.deepEqual(trace.outerAccounts, take.ix.keys.map(m => ({
    key: m.pubkey.toBase58(), signer: m.isSigner, writable: m.isWritable
  })));
  assert.deepEqual(trace.executions.map(e => e.donation), [0, 37]);
  for (const run of trace.executions) {
    const balance = BigInt(run.vaultBalanceBefore);
    assert.equal(balance, take.ix.data.readBigUInt64LE(1) + BigInt(run.donation));
    checkEscrow("take", take.ix, run.innerInstructions, balance, take.state);
  }
}

const branchArchive = resolve(audit, "call-footprint-2026-11-28");
const branches = load(resolve(branchArchive, "escrow-devnet.json"));
assert.equal(branches.program, program.toBase58());
let firstDescription;
for (const donation of [0, 37]) {
  const tx = load(resolve(branchArchive, `escrow-take-${donation}.transaction.json`));
  const message = tx.transaction.message;
  assert.deepEqual({header:message.header, accountKeys:message.accountKeys, instructions:message.instructions},
    branches.takeMessageWithoutBlockhash);
  assert.equal(tx.transaction.signatures[0], branches.steps[`take-${donation}`].signature);
  const settled = archivedInstruction("take", tx, branches.restoredAccounts);
  assert.equal(settled.balance, 1000n + BigInt(donation));
  assert.equal(settled.inner.length, donation === 0 ? 3 : 4);
  const description = checkEscrow("take", settled.ix, settled.inner, settled.balance, settled.state);
  if (firstDescription) assert.deepEqual(description, firstDescription);
  firstDescription = description;
}

const proof = load(resolve(audit, "runtime-choice-2026-11-28/devnet.json"));
const assignment = new PublicKey(proof.program);
const merchant = new PublicKey(proof.merchant);
const feed = new PublicKey(proof.feed);
const pages = choice.planIndexedWrites("StockPage", assignment, merchant, [0n, 1n], 2);
const receive = choice.createReceiveInstruction({ first: 0n, second: 1n, quantity: 13n },
  { merchant, producer: assignment, feed }, assignment, pages);
assert.equal(receive.data.toString("hex"), proof.receiveDataHex);
const described = choice.describeInstructionCalls(receive, assignment);
assert.equal(described.instruction, "receive");
assert.equal(described.sites.length, 1);
const provider = described.sites[0];
assert.equal(provider.builder, "InstructionView");
assert.equal(provider.method, "invoke");
assert.equal(provider.programSource, "producer");
assert.deepEqual(provider.guards, []);
assert.equal(provider.signer.argument, null);
assert.deepEqual(provider.roles.map(r => [r.source, r.signer, r.writable]), [["feed", false, false]]);
assert.equal(compact(provider.operands.data), "&[0]");
for (const label of ["receive-zero", "receive-one"]) {
  const step = proof.steps[label];
  assert.equal(step.error, null);
  assert.equal(step.instruction.program, receive.programId.toBase58());
  assert.deepEqual(receive.keys.map(r => r.pubkey.toBase58()), step.instruction.accounts);
  assert.equal(provider.programId.toBase58(), step.innerInstruction.program);
  assert.deepEqual(provider.roles.map(r => r.pubkey.toBase58()), step.innerInstruction.accounts);
  assert.equal(step.innerInstruction.dataBase58, "1"); // One zero discriminator byte.
}
const read = choice.createReadAssignmentInstruction({ feed }, assignment);
const leaf = choice.describeInstructionCalls(read, assignment);
assert.equal(leaf.instruction, "read_assignment");
assert.deepEqual(leaf.sites, []);

function checkRefundChoice(programId, accounts, finalized) {
  const key = name => new PublicKey(accounts[name]);
  const escrowKey = key(accounts.state ? "state" : "escrow_take");
  const args = { amountOffered: 1000n, amountWanted: 2000n };
  const roles = {
    taker: key("taker"), maker: key("maker"), escrow: escrowKey,
    vaultAuthority: PublicKey.findProgramAddressSync([Buffer.from("escrow-vault"), escrowKey.toBuffer()], programId)[0],
    vault: key(accounts.vault ? "vault" : "vault_take"), mintA: key("mint_a"), mintB: key("mint_b"),
    takerReceive: key("taker_a"), takerSource: key("taker_b"), makerReceive: key("maker_b"),
    tokenProgram: new PublicKey(token)
  };
  const build = extras => escrow.createTakeInstruction(args, {...roles, ...extras}, programId);
  const full = build({makerRefund: key("maker_a")});
  const narrow = build({});
  assert.deepEqual(build({makerRefund: null}), narrow);
  assert.deepEqual(build({makerRefund: programId}), narrow);
  assert.deepEqual(full.data, narrow.data);
  assert.deepEqual(narrow.keys[10], {pubkey: programId, isSigner: false, isWritable: false});
  assert(!narrow.keys.some(m => m.pubkey.equals(key("maker_a"))));
  assert.deepEqual(full.keys.filter((_,i) => i !== 10), narrow.keys.filter((_,i) => i !== 10));
  const refundKey = key("maker_a");
  for (const [ix, supplied] of [[narrow, null], [full, key("maker_a")]]) {
    const description = escrow.describeInstructionCalls(ix, programId);
    assert.equal(description.accountConditions.length, 1);
    const [rule] = description.accountConditions;
    assert.equal(rule.role, "maker_refund");
    assert.equal(compact(rule.condition), "balance>amount_offered");
    assert.deepEqual(rule.pubkey, supplied);
    assert.deepEqual(description.sites[2].roles.find(r => r.name === "to").pubkey, supplied);
    assert.equal(description.sites[2].guards.at(-1).condition, rule.condition);
  }
  const malformed = new TransactionInstruction({...narrow, keys: narrow.keys.map((m,i) =>
    i === 10 ? {...m, isWritable:true} : m)});
  assert.throws(() => escrow.describeInstructionCalls(malformed, programId), /placeholder/);
  if (finalized) {
    const evidence = load(resolve(finalized, "evidence.json"));
    const preview = load(resolve(finalized, "signed-preview.json"));
    const donation = load(resolve(finalized, "donate-37.transaction.json"));
    assert.equal(preview.value.err, null);
    assert.equal(preview.value.innerInstructions.flatMap(f => f.instructions).length, 3);
    assert.equal(preview.context.slot, evidence.presigned.simulationSlot);
    assert(preview.context.slot < donation.slot);
    const read = load(resolve(finalized, "observe-refund.transaction.json"));
    const overlap = load(resolve(finalized, "observer-locks.json"));
    const reader = new Message(read.transaction.message);
    assert.equal(read.meta.err, null);
    assert.equal(read.transaction.signatures[0], overlap.signature);
    const [assertion] = TransactionMessage.decompile(reader).instructions;
    assert.equal(assertion.programId.toBase58(), "L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95");
    assert.deepEqual(assertion.keys, [{pubkey:refundKey, isSigner:false, isWritable:false}]);
    assert.deepEqual([...assertion.data.subarray(0,3)], [9,1,2]);
    assert.equal(assertion.data.length, 12);
    assert.equal(assertion.data.readBigUInt64LE(3), BigInt(overlap.amount));
    assert.equal(assertion.data[11], 0);
    function conflicts(msg) {
      return msg.accountKeys.filter((k, i) => {
        const j = reader.accountKeys.findIndex(address => address.equals(k));
        return j >= 0 && (msg.isAccountWritable(i) || reader.isAccountWritable(j));
      }).map(k => k.toBase58());
    }
    for (const [label, ix] of [["take-control-0",full], ["take-0",narrow], ["stale-37",narrow], ["take-37",full]]) {
      const tx = load(resolve(finalized, label + ".transaction.json"));
      const msg = new Message(tx.transaction.message);
      assert.deepEqual(conflicts(msg), ix === full ? [refundKey.toBase58()] : []);
      if (label === "take-0") {
        // Composed-message control. Another instruction that requests the same
        // write restores the conflict that the narrow take alone removed.
        const otherWrite = new TransactionInstruction({programId, keys:[
          {pubkey:refundKey, isSigner:false, isWritable:true}
        ], data:Buffer.alloc(0)});
        const combined = TransactionMessage.decompile(msg);
        combined.instructions.push(otherWrite);
        assert.deepEqual(conflicts(combined.compileToLegacyMessage()), [refundKey.toBase58()]);
      }
      const [actual] = TransactionMessage.decompile(msg).instructions;
      assert.deepEqual(actual, ix);
      if (process.env.HOPPER_TOPOLOGY) {
        const entryInstruction = {programId:programId.toBase58(), dataHex:ix.data.toString("hex"),
          keys:ix.keys.map(({pubkey,isSigner,isWritable}) => ({pubkey:pubkey.toBase58(),isSigner,isWritable}))};
        const manifest = resolve(__dirname, "../examples/hopper-escrow/hopper.manifest.json");
        const physical = JSON.parse(execFileSync(process.env.HOPPER_TOPOLOGY,
          ["call-footprint","-",programId.toBase58() + "=" + manifest], {encoding:"utf8",
            input:JSON.stringify({caller:programId.toBase58(),feePayer:msg.accountKeys[0].toBase58(),
              maxAccounts:64,entryInstruction})}));
        const byKey = new Map(physical.accounts.map(a => [a.pubkey, [a.signer, a.writable]]));
        assert.equal(byKey.size, msg.accountKeys.length);
        msg.accountKeys.forEach((key,i) => assert.deepEqual(byKey.get(key.toBase58()),
          [msg.isAccountSigner(i), msg.isAccountWritable(i)]));
      }
      const writes = msg.accountKeys.filter((_, i) => msg.isAccountWritable(i));
      assert.equal(writes.some(k => k.equals(key("maker_a"))), ix === full);
      assert.deepEqual(tx.meta.err, label === "stale-37" ? {InstructionError:[0,"NotEnoughAccountKeys"]} : null);
      assert.equal(tx.transaction.signatures[0], evidence.steps[label].signature);
      if (label === "stale-37") {
        assert(donation.slot < tx.slot);
        assert.deepEqual((tx.meta.innerInstructions ?? []).flatMap(f => f.instructions), []);
        assert.deepEqual(tx.meta.preTokenBalances, tx.meta.postTokenBalances);
        const wire = Transaction.populate(msg, tx.transaction.signatures).serialize();
        assert.equal(createHash("sha256").update(wire).digest("hex"), evidence.presigned.wireSha256);
        assert.equal(tx.transaction.signatures[0], evidence.presigned.signature);
      }
    }
  }
}
checkRefundChoice(program, receipt.addresses);
if (conditionalRun) {
  const evidence = load(resolve(conditionalRun, "evidence.json"));
  checkRefundChoice(new PublicKey(evidence.program), evidence.restoredAccounts, conditionalRun);
}
console.log("Matched six September escrow CPIs, seven CPIs across both November takes, and the provider call in both finalized receives." +
  (tracePath ? " Matched both local refund branches." : "") +
  (conditionalRun ? " Matched four public conditional-account messages." : ""));
