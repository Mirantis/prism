//! The process-wide TLS provider for every connection the CLI opens.

/// The `aws_lc_rs` provider offers the hybrid post-quantum group X25519MLKEM768 first,
/// and the classical groups after it for a server that does not support ML-KEM.
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

/// Installs the provider as the process default. Call it before the first TLS client is built.
/// The first call wins.
pub fn install_provider() {
    let _ = provider().install_default();
}

/// Installs the provider and returns a reqwest client builder. reqwest panics when it builds a
/// client with no process default.
pub fn http_client_builder() -> reqwest::ClientBuilder {
    install_provider();
    reqwest::Client::builder()
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;
    use rustls::crypto::CryptoProvider;

    use super::*;

    #[test]
    fn offers_post_quantum_first_then_classical() {
        let groups: Vec<NamedGroup> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups.first(), Some(&NamedGroup::X25519MLKEM768));
        assert!(groups.contains(&NamedGroup::X25519));
    }

    /// rustls has only this provider in the CLI build, so test order does not change the process
    /// default.
    #[test]
    fn installs_the_post_quantum_provider_as_process_default() {
        install_provider();
        let installed = CryptoProvider::get_default().expect("a process default provider");
        assert_eq!(installed.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
    }
}
