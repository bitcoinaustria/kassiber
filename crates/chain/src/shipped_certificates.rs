//! Certificates Kassiber ships for listed public Electrum servers that present
//! a self-signed one (docs/reference/backends.md#built-in-defaults). A backend
//! on one of these endpoints, with no `certificate` and no `insecure` setting
//! of its own, accepts the shipped certificate exactly (in date, anchoring
//! nothing it signed), or a chain the default trust accepts, so an operator
//! can move to a publicly trusted certificate. Any other certificate is
//! refused as changed; the trust flow can then pin it in the backend's
//! `certificate`, which takes precedence. Nothing here connects.
//!
//! Each file is the leaf the server presented when it was added, captured with
//! `openssl s_client -connect <host:port>`; its SHA-256 is pinned in the tests.
use kassiber_net::TlsTrust;

/// `(host, port, PEM)` for each shipped certificate.
const SHIPPED: [(&str, u16, &str); 4] = [
    (
        "electrum.emzy.de",
        50002,
        include_str!("../certificates/electrum.emzy.de.pem"),
    ),
    (
        "bitcoin.lu.ke",
        50002,
        include_str!("../certificates/bitcoin.lu.ke.pem"),
    ),
    (
        "electrum.bitaroo.net",
        50002,
        include_str!("../certificates/electrum.bitaroo.net.pem"),
    ),
    (
        "testnet.aranguren.org",
        51002,
        include_str!("../certificates/testnet.aranguren.org.pem"),
    ),
];

fn pem(host: &str, port: u16) -> Option<&'static str> {
    SHIPPED
        .iter()
        .find(|(h, p, _)| h.eq_ignore_ascii_case(host) && *p == port)
        .map(|(_, _, pem)| *pem)
}

/// The shipped certificate for an Electrum TLS endpoint, before the default
/// trust (`TlsTrust::python_default`, bounded local reads only).
pub(crate) fn trust(host: &str, port: u16) -> Option<Result<TlsTrust, kassiber_net::Error>> {
    pem(host, port).map(|pem| TlsTrust::shipped_leaf(pem.as_bytes(), TlsTrust::python_default()?))
}

/// Whether an Electrum backend URL (`ssl://host:port`) has a shipped
/// certificate. Such a backend syncs like one with a `certificate` setting:
/// through Kassiber's own Electrum client, which can pin it.
pub fn covers(url: &str) -> bool {
    matches!(
        crate::config::socket_endpoint(url.trim()),
        Ok((host, port, true)) if pem(&host, port).is_some()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shipped_certificate_is_the_captured_leaf_as_an_exact_pin() {
        use sha2::{Digest, Sha256};
        let expected = [
            "ae52a2307cb9878024b61dbf948d3aac8fea705dfefe562cc62191b6995c48cc",
            "4bcd748eb934a116fd6e8d08d321ac2bbe0350e156b621929cca5518bca7364f",
            "4b7ea68d5e91d87ce0df8662079825410a5859c15eaeab3c3184b5e0beb26bd3",
            "1065a55969e30ef25ae7d896c3fb5b217a251104bc75c4aa7968b6dd9ace918f",
        ];
        for ((host, port, _), sha) in SHIPPED.iter().zip(expected) {
            let trust = trust(host, *port).expect("shipped").expect("parses");
            // Shipped, not a backend setting: no pin the trust flow would replace.
            assert!(
                trust.is_shipped() && trust.backend_pin_ders().is_empty(),
                "{host}"
            );
            let pem = pem(host, *port).unwrap();
            let parsed = TlsTrust::backend_pem(pem.as_bytes()).unwrap();
            let [der] = parsed.backend_pin_ders()[..] else {
                panic!("{host}: one certificate");
            };
            let digest: String = Sha256::digest(der)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(digest, sha, "{host}");
        }
    }

    #[test]
    fn only_the_listed_tls_endpoint_is_covered() {
        assert!(covers("ssl://electrum.emzy.de:50002"));
        assert!(covers("ssl://Electrum.Emzy.de:50002"));
        assert!(covers("ssl://testnet.aranguren.org:51002"));
        assert!(!covers("tcp://electrum.emzy.de:50001"));
        assert!(!covers("ssl://electrum.emzy.de:50003"));
        assert!(!covers("ssl://electrum.blockstream.info:50002"));
        assert!(!covers("https://electrum.emzy.de"));
        assert!(trust("electrum.blockstream.info", 50002).is_none());
    }
}
