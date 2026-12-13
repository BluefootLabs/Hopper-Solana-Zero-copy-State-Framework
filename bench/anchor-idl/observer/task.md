# Drift faucet task

Use the assigned framework to implement the supplied token faucet on the
local validator. Start with the original crate, IDL, SDK and account snapshot.
Use the public guides and your usual development tools. Keep the existing SDK
and previously created accounts working. Leave the program address, instruction
formats and client-visible errors unchanged.

1. Build and deploy your program locally. Tell the observer when you think it is ready.
2. Use the original SDK to initialize the faucet, mint tokens and transfer mint authority.
3. Investigate the failed transfer the observer supplies. Explain what happened,
   how you found the cause and whether anything changed.
4. Upgrade the original program at its existing address. Demonstrate that the
   existing accounts still work with the original client.

Work as you normally would. If you need help, share the command or page where
you got stuck. You can stop at any point. Use only the disposable test accounts
on the supplied local validator. Keep personal keys and credentials out of the session.
