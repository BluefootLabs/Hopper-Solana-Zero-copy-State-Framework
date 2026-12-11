use super::original::accounts::FaucetConfig;

#[test]
fn reads_the_existing_drift_devnet_config_in_place() {
    let bytes = include_bytes!("../faucet-config.bin");
    let faucet = FaucetConfig::from_bytes(bytes).unwrap();
    assert_eq!(faucet.as_bytes().as_ptr(), bytes.as_ptr());
    assert_eq!(FaucetConfig::FIXED_LEN, bytes.len());
    assert_eq!(
        faucet.admin,
        hopper::address!("E7iAhFMa9KvwhJtaPpoqJE4wPZb16zj2Az7PM9YdWK15")
    );
    assert_eq!(
        faucet.mint,
        hopper::address!("8zGuJQqwhZafTah7Uc7Z4tXRnguqkn5KLFAP8oV6PHe2")
    );
    assert_eq!(
        faucet.mint_authority,
        hopper::address!("7GWXZ5esgVjUek9zDapKN5QAXPFLT2E7MafLb1p7zF6U")
    );
    assert_eq!(faucet.mint_authority_nonce, 255);
    assert!(FaucetConfig::from_bytes(&bytes[..bytes.len() - 1]).is_err());
}
