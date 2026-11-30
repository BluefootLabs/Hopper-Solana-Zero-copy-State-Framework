const assert = require("node:assert/strict");

// A policy authorizes one builder for a package. Require agreement by two
// builders and let each registry entry choose the pair of policies it trusts.
module.exports = function quorumFixture({
  reviewer, certifier, publisher, reviewerId, quorumId, publicationId,
  fee, builder, secondBuilder, key, history, prefix, memoId, policyLayout,
  entryLayout, pkg, layoutBytes, fixture, makeRelease, seq, digest, TransactionInstruction, v0Size,
}) {
  const policyB = key("second review policy");
  const policyC = key("second policy for original builder");
  const policyD = key("other policy for second builder");
  const entries = Array.from({ length: 17 }, (_, i) => ({
    shared: key("quorum shared " + i),
    direct: key("quorum direct " + i),
    joint: key("quorum joint " + i),
    ...(i === 0 ? { manual: key("quorum joint manual") } : {}),
  }));

  function entryBytes(n) {
    return layoutBytes(entryLayout, {
      first_policy: pkg.policy.toBytes(), second_policy: policyB.toBytes(),
      sequence: seq(n), digest: n ? digest(0, n) : Buffer.alloc(64),
    });
  }
  function genesis() {
    const rows = [[policyB, secondBuilder], [policyC, builder], [policyD, secondBuilder]].map(([address, signer]) =>
      fixture(address, reviewerId, layoutBytes(policyLayout, {
        package: pkg.name, maintainer: fee.toBytes(), builder: signer.toBytes(), enabled: 1,
      })));
    for (const entry of entries) {
      for (const address of Object.values(entry)) rows.push(fixture(address, publicationId, entryBytes(0)));
    }
    return rows;
  }

  function draft(n, { direct = false, count = 1, right = {}, reverse = false, prepend = false } = {}) {
    const a = makeRelease(0, n);
    const b = makeRelease(0, n, false, { builder: secondBuilder, policy: policyB, ...right });
    const reviews = Buffer.alloc(4, 0xff);
    const decision = certifier.createCertifyInstruction({ reviews }, { instructions: history }, quorumId);
    const publications = entries.slice(0, count).map(entry => {
      const accounts = { instructions: history, entry: direct ? entry.direct : entry.shared };
      return direct
        ? publisher.createPublishDirectInstruction({ reviews }, accounts, publicationId)
        : publisher.createPublishInstruction({ decisionAt: 65535 }, accounts, publicationId);
    });
    const order = reverse ? [b.memo, a.memo, b.review, a.review] : [a.memo, b.memo, a.review, b.review];
    const left = [a.review, a.memo], rightBranch = [b.review, b.memo];
    const approved = [decision, left, rightBranch];
    const instructions = [...(prepend ? [prefix] : []), ...order, ...(direct ? [] : [decision]), ...publications];
    const bindings = publications.map(ix => direct
      ? { contract: publisher.accountFacts.DIRECT, tree: [ix, left, rightBranch] }
      : { contract: publisher.accountFacts.PUBLISH, tree: [ix, approved] });
    const linked = publisher.linkAccountFacts(instructions, bindings, fee);
    return { instructions, linked, bindings, a, b, decision, publications };
  }

  const packetSizes = [];
  function cases() {
    const out = [];
    function add(label, instructions, options = {}) {
      out.push({ label, instructions, version: 0, updates: [], payments: 0, error: null, ...options });
    }
    const fail = (at, reason = "InvalidArgument") => ({ error: { InstructionError: [at, reason] } });
    function success(label, n, direct, count = 1, version = 0, options = {}) {
      const tx = draft(n, { direct, count, ...options });
      add(label, tx.linked, { version, publication: { n, count, variant: direct ? "direct" : "shared" } });
      return tx;
    }
    success("two reviews checked directly", 1, true);
    const first = success("two reviews certified and published", 1, false);
    const expectation = certifier.bindAccountFact(certifier.accountFacts.AGREEMENT,
      ...[4, 2, 0, 3, 1].map(i => first.linked[i]));
    assert.equal(certifier.findAccountFact(first.linked, 5, expectation, fee), 4);
    assert.equal(first.decision.data.readUInt16LE(1), 65535);
    assert.equal(first.decision.data.readUInt16LE(3), 65535);
    success("reverse branch order and prepend budget", 2, false, 1, 0, { reverse: true, prepend: true });

    for (const [label, policy] of [["first", pkg.policy], ["second", policyB]]) {
      const tx = draft(3);
      const disable = reviewer.createConfigureInstruction({ enabled: false }, { maintainer: fee, policy }, reviewerId);
      const insert = list => [...list.slice(0, 5), disable, list[5]];
      assert.throws(() => publisher.linkAccountFacts(insert(tx.instructions), tx.bindings, fee), RangeError);
      const linked = insert(tx.linked);
      const expected = certifier.bindAccountFact(certifier.accountFacts.AGREEMENT, ...[4,2,0,3,1].map(i => linked[i]));
      assert.equal(certifier.findAccountFact(linked, 6, expected, fee), undefined);
      add(label + " policy changed after certification", linked, fail(6, "InvalidAccountData"));
    }
    add("builders reported different digests", draft(3, { right: { digest: digest(0, 4) } }).linked, fail(4));
    add("same builder under a second policy", draft(3, { right: { builder, policy: policyC } }).linked, fail(4));
    add("valid agreement from unselected second policy", draft(3, { right: { policy: policyD } }).linked, fail(5));
    const wrongOrder = draft(3);
    const reversed = [wrongOrder.publications[0], wrongOrder.decision, wrongOrder.b.review, wrongOrder.b.memo,
      wrongOrder.a.review, wrongOrder.a.memo];
    add("valid agreement with swapped policy roles", publisher.linkAccountFacts(wrongOrder.instructions,
      [{ contract: publisher.accountFacts.PUBLISH, chain: reversed }], fee), fail(5));

    const duplicate = draft(3);
    const repeated = [duplicate.publications[0], duplicate.decision,
      duplicate.a.review, duplicate.a.memo, duplicate.a.review, duplicate.a.memo];
    assert.throws(() => publisher.linkAccountFacts(duplicate.instructions,
      [{ contract: publisher.accountFacts.PUBLISH, chain: repeated }], fee), RangeError);
    // Identical preorder, wrong grouping. The wallet checks each declared edge.
    const malformed = [duplicate.publications[0], [duplicate.decision,
      [duplicate.a.review, duplicate.a.memo, duplicate.b.review], duplicate.b.memo]];
    assert.throws(() => publisher.linkAccountFacts(duplicate.instructions,
      [{ contract: publisher.accountFacts.PUBLISH, tree: malformed }], fee), RangeError);
    const raw = duplicate.linked;
    raw[4].data.writeUInt16LE(2, 3);
    add("same review occupies both slots", raw, fail(4));
    const forward = draft(3).linked;
    forward[4].data.writeUInt16LE(5, 3);
    add("second review references a later instruction", forward, fail(4));
    success("eight entries checked directly on v1", 4, true, 8, 1);
    success("eight entries share certification on v1", 4, false, 8, 1);
    function jointDraft(n, count = 1, { separateOrigins = false, sameBuilder = false, secondRole = 2, manual = false } = {}) {
      const accounts = [fee, builder, sameBuilder ? builder : secondBuilder]
        .map(pubkey => ({ pubkey, isSigner: true, isWritable: false }));
      const makeMemo = () => new TransactionInstruction({ programId: memoId, keys: accounts, data: makeRelease(0,n).memo.data });
      const firstMemo = makeMemo(), secondMemo = separateOrigins ? makeMemo() : firstMemo;
      const review = (policy, builderRole) => reviewer.createReviewJointInstruction(
        { memoAt: 65535, builderRole }, { instructions: history, policy }, reviewerId);
      const first = review(pkg.policy, 1), second = review(sameBuilder ? policyC : policyB, secondRole);
      const create = manual ? publisher.createPublishJointManualInstruction : publisher.createPublishJointInstruction;
      const pubs = entries.slice(0, count).map(entry => create(
        { reviews: Buffer.alloc(4, 0xff) }, { instructions: history, entry: manual ? entry.manual : entry.joint }, publicationId));
      const unsigned = [firstMemo, ...(separateOrigins ? [secondMemo] : []), first, second, ...pubs];
      const refs = pubs.map(pub => ({ contract: manual ? publisher.accountFacts.JOINT_MANUAL : publisher.accountFacts.JOINT,
        tree: [pub, [first, firstMemo], [second, secondMemo]] }));
      if (separateOrigins && !manual) {
        assert.throws(() => publisher.linkAccountFacts(unsigned, refs, fee), RangeError);
        // Submit the mismatched signed indices directly to check on-chain refusal too.
        first.data.writeUInt16LE(0, 1);
        second.data.writeUInt16LE(1, 1);
        for (const pub of pubs) {
          pub.data.writeUInt16LE(2, 1);
          pub.data.writeUInt16LE(3, 3);
        }
        return unsigned;
      }
      return publisher.linkAccountFacts(unsigned, refs, fee);
    }
    add("two policies on one original memo", jointDraft(1), { publication: { n:1, count:1, variant:"joint" } });
    add("shared memo traversed twice manually", jointDraft(1,1,{manual:true}), { publication:{n:1,count:1,variant:"manual"} });
    add("two equal memos at different signed positions", jointDraft(2,1,{separateOrigins:true}), fail(4));
    add("one builder in both signed slots", jointDraft(2,1,{sameBuilder:true}), fail(3));
    add("policy selects wrong joint signer", jointDraft(2,1,{secondRole:1}), fail(2));
    const stale = jointDraft(2);
    const disable = reviewer.createConfigureInstruction({enabled:false}, {maintainer:fee,policy:policyB}, reviewerId);
    add("second joint policy revoked before publication", [...stale.slice(0,3),disable,stale[3]], fail(4,"InvalidAccountData"));
    for (let count = 1; count <= entries.length; count++) {
      packetSizes.push({ entries:count, separate:v0Size(draft(5,{direct:true,count}).linked), joint:v0Size(jointDraft(5,count)) });
    }
    const boundary = packetSizes.filter(row => row.joint <= 1232).at(-1).entries;
    assert(boundary < entries.length && packetSizes[boundary - 1].separate > 1232);
    const joint = jointDraft(5,boundary);
    assert(v0Size(joint) <= 1232);
    success("separate memos beyond v0 limit", 5, true, boundary, 1);
    add("one memo at v0 packet boundary", joint, {publication:{n:5,count:boundary,variant:"joint"}});
    return out;
  }

  function advance(rows, test) {
    if (!test.publication) return;
    const { n, count, variant } = test.publication;
    for (const entry of entries.slice(0, count)) {
      rows.find(row => row.key === entry[variant].toBase58()).dataHex = entryBytes(n).toString("hex");
    }
  }

  // Walk the signed offsets independently of the generated linker.
  function checkPublication(tx, at) {
    const publish = tx.instructions[at];
    const joint = publish.data[0] === 2 || publish.data[0] === 3;
    const direct = publish.data[0] === 1 || joint;
    const decisionAt = direct ? at : publish.data.readUInt16LE(1);
    if (!direct) assert(decisionAt < at);
    const decision = tx.instructions[decisionAt];
    assert.equal(tx.keys[decision.program], (direct ? publicationId : quorumId).toBase58());
    assert.equal(decision.data.length, 5);
    const indices = [decision.data.readUInt16LE(1), decision.data.readUInt16LE(3)];
    assert.notEqual(indices[0], indices[1]);
    const origins = [];
    const memos = indices.map((i, branch) => {
      assert(i < decisionAt);
      const review = tx.instructions[i];
      assert.equal(tx.keys[review.program], reviewerId.toBase58());
      assert.equal(tx.keys[review.accounts[1]], [pkg.policy, policyB][branch].toBase58());
      const origin = review.data.readUInt16LE(1);
      assert(origin < i);
      origins.push(origin);
      const memo = tx.instructions[origin];
      assert.equal(tx.keys[memo.program], memoId.toBase58());
      const role = joint ? review.data[3] : 1;
      assert.equal(tx.keys[memo.accounts[role]], [builder, secondBuilder][branch].toBase58());
      return memo.data;
    });
    assert.deepEqual(memos[0], memos[1]);
    if (joint) assert.equal(origins[0], origins[1]);
  }
  return { genesis, cases, advance, checkPublication, packetSizes };
};
