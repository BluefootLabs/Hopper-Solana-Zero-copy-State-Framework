function buildAccountPlans<Role extends string>(
  name: string, base: TransactionInstruction, slots: Record<Role, number>, omissions: readonly (readonly Role[])[],
) {
  const result = [{name, instructions: [base]}];
  const seen = new Set([""]);
  for (const group of omissions) {
    const absent = new Map<number, Role>();
    for (const role of group) {
      if (!Object.prototype.hasOwnProperty.call(slots, role)) throw new Error("Account is not optional in " + name + ": " + role);
      const i = slots[role];
      if (!base.keys[i].pubkey.equals(base.programId)) absent.set(i, role);
    }
    const indices = Array.from(absent.keys()).sort((a, b) => a - b);
    const id = indices.join(",");
    if (seen.has(id)) continue;
    seen.add(id);
    // Preserve every other address, including PDAs that depend on this role.
    // An approved omission grants no authority to substitute a recipient.
    const keys = base.keys.map((key, i) => absent.has(i)
      ? {pubkey: base.programId, isSigner: false, isWritable: false} : {...key});
    const ix = new TransactionInstruction({programId: base.programId, data: Buffer.from(base.data), keys});
    result.push({name: name + " without " + indices.map(i => absent.get(i)).join(", "), instructions: [ix]});
  }
  return result;
}
