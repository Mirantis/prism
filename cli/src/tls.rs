//! The process-wide TLS provider for every connection the CLI opens.

/// The `aws_lc_rs` provider offers the hybrid post-quantum group X25519MLKEM768 first,
/// and the classical groups after it for a server that does not support ML-KEM.
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

/// Installs the provider as the process default. Call it before the first connection.
/// The first call wins.
pub fn install_provider() {
    let _ = provider().install_default();
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;

    use super::*;

    #[test]
    fn offers_post_quantum_first_then_classical() {
        let groups: Vec<NamedGroup> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups.first(), Some(&NamedGroup::X25519MLKEM768));
        assert!(groups.contains(&NamedGroup::X25519));
    }
}
