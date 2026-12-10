use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use anyhow::{Context, Result, bail, ensure};
use rustls::{
    ClientConfig, RootCertStore, ServerConfig,
    client::WebPkiServerVerifier,
    pki_types::{
        CertificateDer, CertificateRevocationListDer, PrivateKeyDer, ServerName, pem::PemObject,
    },
    server::WebPkiClientVerifier,
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use zeroize::Zeroizing;

pub(crate) fn certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let file =
        File::open(path).with_context(|| format!("open certificate file {}", path.display()))?;
    let items = CertificateDer::pem_reader_iter(BufReader::new(file))
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("parse PEM certificates")?;
    if items.is_empty() {
        bail!("certificate file contains no certificates");
    }
    Ok(items)
}

pub(crate) fn revocation_lists(path: &Path) -> Result<Vec<CertificateRevocationListDer<'static>>> {
    let file = File::open(path)
        .with_context(|| format!("open certificate revocation list {}", path.display()))?;
    let items = CertificateRevocationListDer::pem_reader_iter(BufReader::new(file))
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("parse PEM certificate revocation lists")?;
    if items.is_empty() {
        bail!("certificate revocation list file contains no CRLs");
    }
    // One list per issuer is the only shape the verifiers can honour: they keep a single CRL for
    // each issuer, so a file carrying two lists from one CA has one of them dropped without a word.
    // Such a bundle is not hypothetical — concatenating a fresh list with the installed one is how
    // an operator "adds" a newer CRL — and if the dropped list is the one naming a revoked leaf, the
    // plane looks like it is enforcing a revocation it never applied. `scripts/pki/apply-crl.sh`
    // already refuses that shape; the runtime refuses it here rather than letting the verifier pick
    // whichever list it happens to keep. Lists from *different* issuers stay supported: rotating a CA
    // leaves one list per CA in the file.
    let mut issuers: Vec<String> = Vec::with_capacity(items.len());
    for der in &items {
        use x509_parser::prelude::FromDer;
        let (_, list) =
            x509_parser::revocation_list::CertificateRevocationList::from_der(der.as_ref())
                .map_err(|error| anyhow::anyhow!("parse CRL: {error}"))?;
        let issuer = list.issuer().to_string();
        if issuers.contains(&issuer) {
            bail!(
                "certificate revocation list file {} has two CRLs from the same issuer ({issuer}): a verifier keeps one list per issuer, so one of them — and any revocation only it carries — would be silently ignored. Supply one list per issuer, as scripts/pki/apply-crl.sh requires",
                path.display()
            );
        }
        issuers.push(issuer);
    }
    Ok(items)
}

/// Seconds until the earliest CRL `nextUpdate` in the file (negative once expired).
/// Operators use this to refresh the CRL before peers start failing closed.
pub fn crl_seconds_remaining(path: &Path) -> Result<i64> {
    use x509_parser::prelude::FromDer;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_secs() as i64;
    let mut earliest: Option<i64> = None;
    for der in revocation_lists(path)? {
        let (_, crl) =
            x509_parser::revocation_list::CertificateRevocationList::from_der(der.as_ref())
                .map_err(|error| anyhow::anyhow!("parse CRL: {error}"))?;
        let next = crl
            .next_update()
            .context("CRL has no nextUpdate; refusing to treat it as fresh")?
            .timestamp();
        earliest = Some(earliest.map_or(next, |current| current.min(next)));
    }
    Ok(earliest.context("certificate revocation list file contains no CRLs")? - now)
}

/// Verify the local leaf as both a TLS server and client using the exact trust/CRL policy
/// used by tunnel connections. This is used by the root enrollment helper before activation.
pub(crate) fn verify_local_certificate(
    ca: &Path,
    crl: &Path,
    cert: &Path,
    expected_server_name: &str,
) -> Result<()> {
    use rustls::{
        client::danger::ServerCertVerifier,
        pki_types::{ServerName, UnixTime},
    };
    let chain = certificates(cert)?;
    let leaf = chain
        .first()
        .context("certificate file contains no leaf certificate")?;
    let intermediates = &chain[1..];
    let roots = Arc::new(roots(ca)?);
    let revocation = revocation_lists(crl)?;
    let server_verifier = WebPkiServerVerifier::builder(roots.clone())
        .with_crls(revocation.clone())
        .enforce_revocation_expiration()
        .build()
        .context("build server certificate verifier for local enrollment")?;
    let server_name = if let Some(ip) = expected_server_name.strip_prefix("IP:") {
        ServerName::IpAddress(
            ip.parse::<std::net::IpAddr>()
                .context("configured server IP SAN is invalid")?
                .into(),
        )
    } else if let Some(dns) = expected_server_name.strip_prefix("DNS:") {
        ServerName::try_from(dns.to_owned()).context("configured DNS SAN is invalid")?
    } else {
        bail!("expected server SAN must be DNS or IP");
    };
    server_verifier
        .verify_server_cert(leaf, intermediates, &server_name, &[], UnixTime::now())
        .context("leaf certificate failed TLS server-auth, chain, validity or CRL verification")?;

    let client_verifier = WebPkiClientVerifier::builder(roots)
        .with_crls(revocation)
        .enforce_revocation_expiration()
        .build()
        .context("build client certificate verifier for local enrollment")?;
    client_verifier
        .verify_client_cert(leaf, intermediates, UnixTime::now())
        .context("leaf certificate failed TLS client-auth, chain, validity or CRL verification")?;
    Ok(())
}

/// Seconds until the first (leaf) certificate in the file expires (negative once expired).
pub fn certificate_seconds_remaining(path: &Path) -> Result<i64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_secs() as i64;
    let certs = certificates(path)?;
    let leaf = certs
        .first()
        .context("certificate file contains no certificates")?;
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf.as_ref())
        .map_err(|_| anyhow::anyhow!("certificate is not valid X.509 DER"))?;
    Ok(parsed.validity().not_after.timestamp() - now)
}

fn der_tlv<'a>(input: &'a [u8], offset: &mut usize) -> Result<(u8, &'a [u8])> {
    ensure!(*offset < input.len(), "truncated DER tag");
    let tag = input[*offset];
    *offset += 1;
    ensure!(*offset < input.len(), "truncated DER length");
    let first = input[*offset];
    *offset += 1;
    let length = if first & 0x80 == 0 {
        first as usize
    } else {
        let count = (first & 0x7f) as usize;
        ensure!(
            count > 0 && count <= 4 && *offset + count <= input.len(),
            "invalid DER length"
        );
        let mut value = 0usize;
        for byte in &input[*offset..*offset + count] {
            value = value
                .checked_mul(256)
                .and_then(|n| n.checked_add(*byte as usize))
                .context("DER length overflow")?;
        }
        *offset += count;
        value
    };
    let end = offset.checked_add(length).context("DER offset overflow")?;
    ensure!(end <= input.len(), "truncated DER value");
    let value = &input[*offset..end];
    *offset = end;
    Ok((tag, value))
}

fn der_encode(tag: u8, value: &[u8]) -> Result<Vec<u8>> {
    let mut output = vec![tag];
    if value.len() < 128 {
        output.push(value.len() as u8);
    } else {
        let bytes = value.len().to_be_bytes();
        let first = bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(bytes.len() - 1);
        let length_bytes = &bytes[first..];
        ensure!(length_bytes.len() <= 4, "DER value is too large");
        output.push(0x80 | length_bytes.len() as u8);
        output.extend_from_slice(length_bytes);
    }
    output.extend_from_slice(value);
    Ok(output)
}

/// Rewrite OpenSSL's explicit-parameter SEC1 output to named-curve SEC1 with the public point.
/// This keeps legacy P-256 PKCS#8 keys compatible with ring without writing the key to disk.
fn normalize_legacy_p256_sec1(explicit_der: &[u8]) -> Result<Vec<u8>> {
    let mut offset = 0usize;
    let (sequence_tag, sequence) = der_tlv(explicit_der, &mut offset)?;
    ensure!(
        sequence_tag == 0x30 && offset == explicit_der.len(),
        "invalid EC private-key DER sequence"
    );
    let mut inner = 0usize;
    let (version_tag, version) = der_tlv(sequence, &mut inner)?;
    ensure!(
        version_tag == 0x02 && version == [1],
        "unsupported EC private-key version"
    );
    let (private_tag, private_scalar) = der_tlv(sequence, &mut inner)?;
    ensure!(
        private_tag == 0x04 && (1..=32).contains(&private_scalar.len()),
        "legacy private key is not a P-256 scalar"
    );
    // OpenSSL's explicit-parameter SEC1 encoder can omit the leading zero octet
    // from the fixed-width P-256 scalar. Restore the required 32-byte width.
    let mut padded_scalar = Zeroizing::new([0u8; 32]);
    padded_scalar[32 - private_scalar.len()..].copy_from_slice(private_scalar);
    let (parameters_tag, _parameters) = der_tlv(sequence, &mut inner)?;
    ensure!(
        parameters_tag == 0xa0,
        "legacy EC key lacks explicit curve parameters"
    );
    let (public_tag, public_field) = der_tlv(sequence, &mut inner)?;
    ensure!(
        public_tag == 0xa1 && inner == sequence.len(),
        "legacy EC key lacks a final public-key field"
    );
    let mut public_offset = 0usize;
    let (bit_string_tag, public_bits) = der_tlv(public_field, &mut public_offset)?;
    ensure!(
        bit_string_tag == 0x03
            && public_offset == public_field.len()
            && public_bits.len() == 66
            && public_bits[0] == 0
            && public_bits[1] == 0x04,
        "legacy EC public point is not an uncompressed P-256 point"
    );

    const P256_NAMED_CURVE: &[u8] = &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    let parameters = der_encode(0xa0, P256_NAMED_CURVE)?;
    let public = der_encode(0xa1, &der_encode(0x03, public_bits)?)?;
    let private_tlv = Zeroizing::new(der_encode(0x04, padded_scalar.as_ref())?);
    let mut content = Zeroizing::new(Vec::with_capacity(128));
    content.extend_from_slice(&[0x02, 0x01, 0x01]);
    content.extend_from_slice(&private_tlv);
    content.extend_from_slice(&parameters);
    content.extend_from_slice(&public);
    der_encode(0x30, &content)
}

pub(crate) fn private_key(path: &Path) -> Result<PrivateKeyDer<'static>> {
    let file =
        File::open(path).with_context(|| format!("open private key file {}", path.display()))?;
    let key =
        PrivateKeyDer::from_pem_reader(BufReader::new(file)).context("parse PEM private key")?;
    if matches!(&key, PrivateKeyDer::Pkcs8(_)) {
        // Older OpenSSL genpkey releases emitted PKCS#8 EC keys without the public-key field
        // required by ring's ECDSA parser. Normalize P-256 keys to SEC1 in memory only; never
        // write, log or export the private key. New enrollment writes SEC1 directly.
        let public = std::process::Command::new("/usr/bin/openssl")
            .args(["pkey", "-in"])
            .arg(path)
            .args(["-pubout", "-outform", "DER"])
            .output()
            .context("extract legacy EC public key for curve identification")?;
        if !public.status.success()
            || !crate::pki_helper::is_p256_subject_public_key_info(&public.stdout)
        {
            return Ok(key);
        }
        let explicit = std::process::Command::new("/usr/bin/openssl")
            .args(["ec", "-in"])
            .arg(path)
            .args(["-outform", "DER"])
            .output()
            .context("start fixed OpenSSL to read legacy P-256 private key")?;
        if !explicit.status.success() {
            bail!(
                "OpenSSL could not read the legacy P-256 private key: {}",
                String::from_utf8_lossy(&explicit.stderr).trim()
            );
        }
        let explicit_der = Zeroizing::new(explicit.stdout);
        let normalized = Zeroizing::new(normalize_legacy_p256_sec1(&explicit_der)?);
        return Ok(PrivateKeyDer::Sec1(
            rustls::pki_types::PrivateSec1KeyDer::from(normalized.as_slice().to_vec()),
        ));
    }
    Ok(key)
}

fn roots(path: &Path) -> Result<RootCertStore> {
    let mut store = RootCertStore::empty();
    for cert in certificates(path)? {
        store.add(cert).context("add CA certificate")?;
    }
    Ok(store)
}

pub fn client_config(ca: &Path, crl: &Path, cert: &Path, key: &Path) -> Result<Arc<ClientConfig>> {
    let verifier = WebPkiServerVerifier::builder(Arc::new(roots(ca)?))
        .with_crls(revocation_lists(crl)?)
        .enforce_revocation_expiration()
        .build()
        .context("build server certificate verifier with mandatory CRL checks")?;
    let mut config = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_webpki_verifier(verifier)
        .with_client_auth_cert(certificates(cert)?, private_key(key)?)
        .context("build TLS 1.3 mutual-auth client configuration")?;
    // Forwarded application data is never sent as TLS 1.3 0-RTT early data.
    config.enable_early_data = false;
    Ok(Arc::new(config))
}

/// Server TLS material that follows the files on disk (S8). A CRL, CA or certificate that was
/// replaced is picked up by the next accepted connection without restarting the unit, so
/// activating a refreshed CRL no longer drops live sessions. Sessions already established are
/// not re-evaluated: a revocation that must cut them off still needs a restart. Fail closed:
/// when the files changed and the new material does not load, connections are refused until it does.
pub struct ReloadingAcceptor {
    files: [PathBuf; 4],
    state: Mutex<AcceptorState>,
}

type FileStamp = (u64, u64, SystemTime);
type AcceptorState = (
    Vec<Option<FileStamp>>,
    std::result::Result<TlsAcceptor, String>,
);

fn stamp(path: &Path) -> Option<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.ino(), m.len(), m.modified().ok()?))
}

impl ReloadingAcceptor {
    pub fn new(ca: &Path, crl: &Path, cert: &Path, key: &Path) -> Result<Self> {
        let files: [PathBuf; 4] = [ca, crl, cert, key].map(Path::to_path_buf);
        Self::new_with_builder(files, || server_config(ca, crl, cert, key))
    }

    fn new_with_builder(
        files: [PathBuf; 4],
        build: impl FnOnce() -> Result<TlsAcceptor>,
    ) -> Result<Self> {
        // Capture stamps before loading, as in the UDP PKI reloader. A replacement
        // during loading must trigger a subsequent refresh rather than be missed.
        let stamps = files.iter().map(|f| stamp(f)).collect();
        let acceptor = build()?;
        Ok(Self {
            files,
            state: Mutex::new((stamps, Ok(acceptor))),
        })
    }

    /// The acceptor for the next connection: rebuilt only when a file changed.
    pub fn current(&self) -> Result<TlsAcceptor> {
        let now: Vec<Option<FileStamp>> = self.files.iter().map(|f| stamp(f)).collect();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 != now {
            let [ca, crl, cert, key] = &self.files;
            state.1 = server_config(ca, crl, cert, key).map_err(|e| format!("{e:#}"));
            if let Err(reason) = &state.1 {
                eprintln!("TLS material changed but does not load; refusing connections: {reason}");
            } else {
                eprintln!("TLS material changed on disk; reloaded for new connections");
            }
            state.0 = now;
        }
        state
            .1
            .clone()
            .map_err(|reason| anyhow::anyhow!("TLS material does not load: {reason}"))
    }
}

/// TLS 1.3 server for the Fleet Join bootstrap (ADR-0051): server authentication only.
/// This listener is distinct from the persistent mandatory-mTLS Fleet Report listener.
#[allow(dead_code)] // activated by the per-offer listener in the next enrollment slice
pub(crate) fn fleet_join_acceptor(cert: &Path, key: &Path) -> Result<TlsAcceptor> {
    let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(certificates(cert)?, private_key(key)?)
        .context("build TLS 1.3 Fleet Join server configuration")?;
    config.max_early_data_size = 0;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// TLS 1.3 server for the one-shot pairing exchange (ADR-0050): no client certificate; the
/// joiner authenticates with a one-time token and the server by the pin carried in the code.
pub fn pairing_acceptor(cert: &Path, key: &Path) -> Result<TlsAcceptor> {
    let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(certificates(cert)?, private_key(key)?)
        .context("build TLS 1.3 pairing server configuration")?;
    config.max_early_data_size = 0;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub fn server_config(ca: &Path, crl: &Path, cert: &Path, key: &Path) -> Result<TlsAcceptor> {
    let verifier = WebPkiClientVerifier::builder(Arc::new(roots(ca)?))
        .with_crls(revocation_lists(crl)?)
        .enforce_revocation_expiration()
        .build()
        .context("build client certificate verifier with mandatory CRL checks")?;
    let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_client_cert_verifier(verifier)
        .with_single_cert(certificates(cert)?, private_key(key)?)
        .context("build TLS 1.3 mutual-auth server configuration")?;
    // Keep server-side TLS 1.3 early data disabled for all tunnel traffic.
    config.max_early_data_size = 0;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Setup helper: after checking the node identity URI SAN against `node_id`, return the
/// certificate's SHA-256 pin (hex) and its first DNS or IPv4 server name, if any.
pub fn node_certificate_summary(cert: &Path, node_id: &str) -> Result<(String, Option<String>)> {
    use sha2::{Digest, Sha256};
    use x509_parser::extensions::GeneralName;
    let certs = certificates(cert)?;
    crate::handshake::verify_peer_identity(Some(&certs), node_id)?;
    let leaf = certs
        .first()
        .context("certificate file contains no certificates")?;
    let pin = hex::encode(Sha256::digest(leaf.as_ref()));
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf.as_ref())
        .map_err(|_| anyhow::anyhow!("node certificate is not valid X.509 DER"))?;
    let mut name = None;
    if let Some(san) = parsed
        .subject_alternative_name()
        .context("parse subject alternative name")?
    {
        for entry in &san.value.general_names {
            match entry {
                GeneralName::DNSName(dns) => {
                    name = Some((*dns).to_owned());
                    break;
                }
                GeneralName::IPAddress(bytes) if bytes.len() == 4 && name.is_none() => {
                    name = Some(format!(
                        "{}.{}.{}.{}",
                        bytes[0], bytes[1], bytes[2], bytes[3]
                    ));
                }
                _ => {}
            }
        }
    }
    Ok((pin, name))
}

pub fn server_name(value: &str) -> Result<ServerName<'static>> {
    ServerName::try_from(value.to_owned()).context("invalid TLS server name")
}

pub fn connector(config: Arc<ClientConfig>) -> TlsConnector {
    TlsConnector::from(config)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::handshake::{client_handshake, server_handshake, verify_peer_fingerprint};
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
        IsCa, Issuer, KeyPair, KeyUsagePurpose, SanType, string::Ia5String,
    };
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        time::{Duration as StdDuration, SystemTime, UNIX_EPOCH},
    };
    use tokio::{io::duplex, time::timeout};

    #[test]
    fn normalizes_p256_scalar_when_openssl_omits_leading_zero_octet() {
        const P256_NAMED_CURVE: &[u8] =
            &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
        let mut content = vec![0x02, 0x01, 0x01];
        content.extend_from_slice(&der_encode(0x04, &[1u8; 31]).unwrap());
        content.extend_from_slice(&der_encode(0xa0, P256_NAMED_CURVE).unwrap());
        let mut public_bits = vec![0u8, 0x04];
        public_bits.extend_from_slice(&[2u8; 64]);
        let bit_string = der_encode(0x03, &public_bits).unwrap();
        content.extend_from_slice(&der_encode(0xa1, &bit_string).unwrap());
        let explicit = der_encode(0x30, &content).unwrap();

        let normalized = normalize_legacy_p256_sec1(&explicit).unwrap();
        let mut offset = 0;
        let (_, sequence) = der_tlv(&normalized, &mut offset).unwrap();
        let mut inner = 0;
        let _ = der_tlv(sequence, &mut inner).unwrap();
        let (_, scalar) = der_tlv(sequence, &mut inner).unwrap();
        assert_eq!(scalar.len(), 32);
        assert_eq!(scalar[0], 0);
        assert_eq!(&scalar[1..], &[1u8; 31]);
    }

    #[test]
    fn legacy_openssl_pkcs8_ec_keys_are_normalized_for_rustls_ring_in_memory() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "baft-legacy-pkcs8-{}-{}.pem",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let status = std::process::Command::new("/usr/bin/openssl")
            .args([
                "genpkey",
                "-algorithm",
                "EC",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-out",
            ])
            .arg(&path)
            .status()
            .expect("openssl is required for legacy PKCS#8 compatibility test");
        assert!(status.success());
        let original = std::fs::read_to_string(&path).unwrap();
        assert!(original.starts_with("-----BEGIN PRIVATE KEY-----"));
        let normalized = private_key(&path).unwrap();
        assert!(matches!(normalized, PrivateKeyDer::Sec1(_)));
        assert!(rustls::crypto::ring::sign::any_supported_type(&normalized).is_ok());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn tls13_enforces_mtls_pins_identity_and_certificate_validity() {
        let directory = std::env::temp_dir().join(format!(
            "baft-tunnel-mtls-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();

        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let ca_key = KeyPair::generate().unwrap();
        let ca_key_pem = ca_key.serialize_pem();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let issuer = Issuer::new(ca_params, ca_key);

        let mut server_params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        server_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        server_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        server_params.use_authority_key_identifier_extension = true;
        server_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from("urn:baft-tunnel:node:abroad").unwrap(),
        ));
        let server_key = KeyPair::generate().unwrap();
        let server_cert = server_params.signed_by(&server_key, &issuer).unwrap();

        let mut client_params =
            CertificateParams::new(vec!["baft-test-client".to_owned()]).unwrap();
        client_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        client_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ClientAuth,
            ExtendedKeyUsagePurpose::ServerAuth,
        ];
        client_params.use_authority_key_identifier_extension = true;
        client_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from("urn:baft-tunnel:node:iran").unwrap(),
        ));
        let client_key = KeyPair::generate().unwrap();
        let client_cert = client_params.signed_by(&client_key, &issuer).unwrap();

        let ca_path = directory.join("ca.pem");
        let crl_path = directory.join("ca.crl");
        let openssl_db = directory.join("index.txt");
        let new_certs = directory.join("newcerts");
        fs::create_dir_all(&new_certs).unwrap();
        fs::write(&openssl_db, "").unwrap();
        fs::write(directory.join("serial"), "1000\n").unwrap();
        fs::write(directory.join("crlnumber"), "1000\n").unwrap();
        let openssl_config = format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndatabase = {}\nnew_certs_dir = {}\ncertificate = {}\nprivate_key = {}\nserial = {}\ncrlnumber = {}\ncrl_extensions = crl_ext\ndefault_md = sha256\ndefault_crl_days = 2\npolicy = policy_any\n[ crl_ext ]\nauthorityKeyIdentifier = keyid:always\n[ policy_any ]\ncommonName = supplied\n",
            openssl_db.display(),
            new_certs.display(),
            directory.join("ca.pem").display(),
            directory.join("ca.key").display(),
            directory.join("serial").display(),
            directory.join("crlnumber").display()
        );
        fs::write(directory.join("openssl.cnf"), openssl_config).unwrap();
        let server_cert_path = directory.join("server.pem");
        let server_key_path = directory.join("server.key");
        let client_cert_path = directory.join("client.pem");
        let client_key_path = directory.join("client.key");
        fs::write(&ca_path, ca_cert.pem()).unwrap();
        fs::write(directory.join("ca.key"), ca_key_pem).unwrap();
        let crl_status = std::process::Command::new("openssl")
            .args(["ca", "-gencrl", "-batch", "-config"])
            .arg(directory.join("openssl.cnf"))
            .arg("-out")
            .arg(&crl_path)
            .status()
            .expect("openssl is required for CRL integration tests");
        assert!(crl_status.success(), "openssl failed to generate test CRL");

        // Generate a syntactically valid CRL whose validity window is long expired.
        // Verify expiration enforcement independently on both TLS roles below.
        let expired_crl_path = directory.join("expired-ca.crl");
        let expired_crl_status = std::process::Command::new("openssl")
            .args(["ca", "-gencrl", "-batch", "-config"])
            .arg(directory.join("openssl.cnf"))
            .args([
                "-crl_lastupdate",
                "20200101000000Z",
                "-crl_nextupdate",
                "20200102000000Z",
                "-out",
            ])
            .arg(&expired_crl_path)
            .status()
            .expect("openssl is required for expired-CRL integration tests");
        assert!(
            expired_crl_status.success(),
            "openssl failed to generate expired test CRL"
        );

        fs::write(&server_cert_path, server_cert.pem()).unwrap();
        fs::write(&server_key_path, server_key.serialize_pem()).unwrap();
        fs::write(&client_cert_path, client_cert.pem()).unwrap();
        fs::write(&client_key_path, client_key.serialize_pem()).unwrap();

        let server_pin = hex::encode(Sha256::digest(server_cert.der().as_ref()));
        let client_pin = hex::encode(Sha256::digest(client_cert.der().as_ref()));
        let acceptor =
            server_config(&ca_path, &crl_path, &server_cert_path, &server_key_path).unwrap();
        let client_tls_config =
            client_config(&ca_path, &crl_path, &client_cert_path, &client_key_path).unwrap();
        assert!(!client_tls_config.enable_early_data);
        let initial_connector = connector(client_tls_config);

        let (client_io, server_io) = duplex(64 * 1024);
        let server_task = tokio::spawn(async move {
            let mut secure = timeout(StdDuration::from_secs(5), acceptor.accept(server_io))
                .await
                .unwrap()
                .unwrap();
            verify_peer_fingerprint(secure.get_ref().1.peer_certificates(), &client_pin).unwrap();
            crate::handshake::verify_peer_identity(secure.get_ref().1.peer_certificates(), "iran")
                .unwrap();
            assert!(
                crate::handshake::verify_peer_identity(
                    secure.get_ref().1.peer_certificates(),
                    "unexpected-node",
                )
                .is_err()
            );
            server_handshake(
                &mut secure,
                "abroad",
                "iran",
                "test-tunnel",
                crate::authorization::ConnectionDirection::Direct,
            )
            .await
            .unwrap();
        });

        let mut secure = timeout(
            StdDuration::from_secs(5),
            initial_connector.connect(server_name("localhost").unwrap(), client_io),
        )
        .await
        .unwrap()
        .unwrap();
        verify_peer_fingerprint(secure.get_ref().1.peer_certificates(), &server_pin).unwrap();
        assert!(
            verify_peer_fingerprint(secure.get_ref().1.peer_certificates(), &"00".repeat(32),)
                .is_err()
        );
        // Rollover window: the real pin is accepted in either position next to a stale one,
        // while two wrong pins and three pins are rejected.
        let stale = "00".repeat(32);
        let certs = secure.get_ref().1.peer_certificates();
        verify_peer_fingerprint(certs, &format!("{stale},{server_pin}")).unwrap();
        verify_peer_fingerprint(certs, &format!("{server_pin},{stale}")).unwrap();
        assert!(verify_peer_fingerprint(certs, &format!("{stale},{}", "11".repeat(32))).is_err());
        assert!(
            verify_peer_fingerprint(certs, &format!("{stale},{},{server_pin}", "11".repeat(32)))
                .is_err()
        );
        assert!(
            crate::handshake::verify_peer_identity(
                secure.get_ref().1.peer_certificates(),
                "unexpected-node",
            )
            .is_err()
        );
        crate::handshake::verify_peer_identity(secure.get_ref().1.peer_certificates(), "abroad")
            .unwrap();
        client_handshake(
            &mut secure,
            "iran",
            "abroad",
            "test-tunnel",
            crate::authorization::ConnectionDirection::Direct,
        )
        .await
        .unwrap();
        server_task.await.unwrap();

        // An expired CRL must fail closed when verifying a client certificate (server role).
        let expired_crl_acceptor = server_config(
            &ca_path,
            &expired_crl_path,
            &server_cert_path,
            &server_key_path,
        )
        .unwrap();
        let current_crl_connector = connector(
            client_config(&ca_path, &crl_path, &client_cert_path, &client_key_path).unwrap(),
        );
        let (expired_server_client_io, expired_server_io) = duplex(64 * 1024);
        let expired_server_task = tokio::spawn(async move {
            timeout(
                StdDuration::from_secs(5),
                expired_crl_acceptor.accept(expired_server_io),
            )
            .await
        });
        let expired_server_client_result = timeout(
            StdDuration::from_secs(5),
            current_crl_connector
                .connect(server_name("localhost").unwrap(), expired_server_client_io),
        )
        .await;
        let expired_server_result = timeout(StdDuration::from_secs(5), expired_server_task)
            .await
            .unwrap()
            .unwrap();
        let expired_server_client_failed = expired_server_client_result
            .as_ref()
            .map_or(true, |handshake| handshake.is_err());
        let expired_server_failed = expired_server_result
            .as_ref()
            .map_or(true, |handshake| handshake.is_err());
        assert!(
            expired_server_client_failed || expired_server_failed,
            "server must reject client authentication when its configured CRL is expired"
        );

        // An expired CRL must also fail closed when verifying the server certificate (client role).
        let current_crl_acceptor =
            server_config(&ca_path, &crl_path, &server_cert_path, &server_key_path).unwrap();
        let expired_crl_connector = connector(
            client_config(
                &ca_path,
                &expired_crl_path,
                &client_cert_path,
                &client_key_path,
            )
            .unwrap(),
        );
        let (expired_client_io, expired_client_server_io) = duplex(64 * 1024);
        let expired_client_server_task = tokio::spawn(async move {
            timeout(
                StdDuration::from_secs(5),
                current_crl_acceptor.accept(expired_client_server_io),
            )
            .await
        });
        let expired_client_result = timeout(
            StdDuration::from_secs(5),
            expired_crl_connector.connect(server_name("localhost").unwrap(), expired_client_io),
        )
        .await;
        let expired_client_server_result =
            timeout(StdDuration::from_secs(5), expired_client_server_task)
                .await
                .unwrap()
                .unwrap();
        let expired_client_failed = expired_client_result
            .as_ref()
            .map_or(true, |handshake| handshake.is_err());
        let expired_client_server_failed = expired_client_server_result
            .as_ref()
            .map_or(true, |handshake| handshake.is_err());
        assert!(
            expired_client_failed || expired_client_server_failed,
            "client must reject server authentication when its configured CRL is expired"
        );

        // S8: the listener follows the files: a replaced CRL is used by the next connection,
        // an unloadable replacement refuses connections, and restoring the file recovers.
        let live_crl = directory.join("live.crl");
        fs::copy(&crl_path, &live_crl).unwrap();
        let reloading =
            ReloadingAcceptor::new(&ca_path, &live_crl, &server_cert_path, &server_key_path)
                .unwrap();
        let first = reloading.current().unwrap();
        assert!(Arc::ptr_eq(
            first.config(),
            reloading.current().unwrap().config()
        ));
        fs::copy(&expired_crl_path, &live_crl).unwrap();
        let second = reloading.current().unwrap();
        assert!(!Arc::ptr_eq(first.config(), second.config()));
        fs::write(&live_crl, "not a crl").unwrap();
        assert!(
            reloading.current().is_err(),
            "unloadable material must fail closed"
        );
        fs::copy(&crl_path, &live_crl).unwrap();
        assert!(reloading.current().is_ok(), "restoring the file recovers");

        // Deterministically model replacement during the initial material load.
        // The next current() must observe the replacement and refuse invalid material.
        let race_crl = directory.join("initial-reload.crl");
        fs::copy(&crl_path, &race_crl).unwrap();
        let files = [&ca_path, &race_crl, &server_cert_path, &server_key_path]
            .map(|path| path.to_path_buf());
        let racing = ReloadingAcceptor::new_with_builder(files, || {
            let acceptor = server_config(&ca_path, &race_crl, &server_cert_path, &server_key_path)?;
            fs::write(&race_crl, "not a crl")?;
            Ok(acceptor)
        })
        .unwrap();
        assert!(
            racing.current().is_err(),
            "material replaced during initialization must be reloaded and refused"
        );
        fs::copy(&crl_path, &race_crl).unwrap();
        assert!(racing.current().is_ok(), "restoring the file recovers");

        // A certificate signed by a different CA must not pass client authentication.
        let mut rogue_ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        rogue_ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        rogue_ca_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let rogue_ca_key = KeyPair::generate().unwrap();
        let rogue_ca_key_pem = rogue_ca_key.serialize_pem();
        let rogue_ca_cert = rogue_ca_params.self_signed(&rogue_ca_key).unwrap();
        let rogue_issuer = Issuer::new(rogue_ca_params, rogue_ca_key);

        let rogue_pki_dir = directory.join("rogue-pki");
        let rogue_new_certs = rogue_pki_dir.join("newcerts");
        fs::create_dir_all(&rogue_new_certs).unwrap();
        let rogue_ca_path = rogue_pki_dir.join("ca.pem");
        let rogue_ca_key_path = rogue_pki_dir.join("ca.key");
        let rogue_crl_path = rogue_pki_dir.join("ca.crl");
        fs::write(&rogue_ca_path, rogue_ca_cert.pem()).unwrap();
        fs::write(&rogue_ca_key_path, rogue_ca_key_pem).unwrap();
        fs::write(rogue_pki_dir.join("index.txt"), "").unwrap();
        fs::write(rogue_pki_dir.join("serial"), "1000\n").unwrap();
        fs::write(rogue_pki_dir.join("crlnumber"), "1000\n").unwrap();
        let rogue_openssl_config = format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndatabase = {}\nnew_certs_dir = {}\ncertificate = {}\nprivate_key = {}\nserial = {}\ncrlnumber = {}\ncrl_extensions = crl_ext\ndefault_md = sha256\ndefault_crl_days = 2\npolicy = policy_any\n[ crl_ext ]\nauthorityKeyIdentifier = keyid:always\n[ policy_any ]\ncommonName = supplied\n",
            rogue_pki_dir.join("index.txt").display(),
            rogue_new_certs.display(),
            rogue_ca_path.display(),
            rogue_ca_key_path.display(),
            rogue_pki_dir.join("serial").display(),
            rogue_pki_dir.join("crlnumber").display()
        );
        fs::write(rogue_pki_dir.join("openssl.cnf"), rogue_openssl_config).unwrap();
        let rogue_crl_status = std::process::Command::new("openssl")
            .args(["ca", "-gencrl", "-batch", "-config"])
            .arg(rogue_pki_dir.join("openssl.cnf"))
            .arg("-out")
            .arg(&rogue_crl_path)
            .status()
            .expect("openssl is required for CRL issuer-mismatch tests");
        assert!(
            rogue_crl_status.success(),
            "openssl failed to generate rogue CRL"
        );

        // A parseable CRL from the wrong issuer must not turn unknown status into trust.
        let wrong_crl_acceptor = server_config(
            &ca_path,
            &rogue_crl_path,
            &server_cert_path,
            &server_key_path,
        )
        .unwrap();
        let valid_crl_connector = connector(
            client_config(&ca_path, &crl_path, &client_cert_path, &client_key_path).unwrap(),
        );
        let (wrong_crl_client_io, wrong_crl_server_io) = duplex(64 * 1024);
        let wrong_crl_server_task =
            tokio::spawn(async move { wrong_crl_acceptor.accept(wrong_crl_server_io).await });
        let wrong_crl_client_result = timeout(
            StdDuration::from_secs(5),
            valid_crl_connector.connect(server_name("localhost").unwrap(), wrong_crl_client_io),
        )
        .await;
        let wrong_crl_server_result = timeout(StdDuration::from_secs(5), wrong_crl_server_task)
            .await
            .unwrap()
            .unwrap();
        assert!(
            wrong_crl_client_result.is_err() || wrong_crl_server_result.is_err(),
            "a CRL signed by the wrong issuer must fail closed on the server"
        );

        let valid_crl_acceptor =
            server_config(&ca_path, &crl_path, &server_cert_path, &server_key_path).unwrap();
        let wrong_crl_connector = connector(
            client_config(
                &ca_path,
                &rogue_crl_path,
                &client_cert_path,
                &client_key_path,
            )
            .unwrap(),
        );
        let (wrong_crl_server_client_io, wrong_crl_server_io) = duplex(64 * 1024);
        let wrong_crl_client_server_task =
            tokio::spawn(async move { valid_crl_acceptor.accept(wrong_crl_server_io).await });
        let wrong_crl_server_client_result = timeout(
            StdDuration::from_secs(5),
            wrong_crl_connector.connect(
                server_name("localhost").unwrap(),
                wrong_crl_server_client_io,
            ),
        )
        .await
        .unwrap();
        assert!(
            wrong_crl_server_client_result.is_err(),
            "a CRL signed by the wrong issuer must fail closed on the client"
        );
        let _ = timeout(StdDuration::from_secs(5), wrong_crl_client_server_task).await;

        let mut rogue_client_params =
            CertificateParams::new(vec!["baft-rogue-client".to_owned()]).unwrap();
        rogue_client_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        rogue_client_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ClientAuth,
            ExtendedKeyUsagePurpose::ServerAuth,
        ];
        rogue_client_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from("urn:baft-tunnel:node:iran").unwrap(),
        ));
        let rogue_client_key = KeyPair::generate().unwrap();
        let rogue_client_cert = rogue_client_params
            .signed_by(&rogue_client_key, &rogue_issuer)
            .unwrap();
        let rogue_client_cert_path = directory.join("rogue-client.pem");
        let rogue_client_key_path = directory.join("rogue-client.key");
        fs::write(&rogue_client_cert_path, rogue_client_cert.pem()).unwrap();
        fs::write(&rogue_client_key_path, rogue_client_key.serialize_pem()).unwrap();
        let trusted_acceptor =
            server_config(&ca_path, &crl_path, &server_cert_path, &server_key_path).unwrap();
        let rogue_connector = connector(
            client_config(
                &ca_path,
                &crl_path,
                &rogue_client_cert_path,
                &rogue_client_key_path,
            )
            .unwrap(),
        );
        let (rogue_client_io, rogue_server_io) = duplex(64 * 1024);
        let rogue_server_task =
            tokio::spawn(async move { trusted_acceptor.accept(rogue_server_io).await });
        let rogue_client_result = timeout(
            StdDuration::from_secs(5),
            rogue_connector.connect(server_name("localhost").unwrap(), rogue_client_io),
        )
        .await;
        let rogue_server_result = timeout(StdDuration::from_secs(5), rogue_server_task)
            .await
            .unwrap()
            .unwrap();
        assert!(
            rogue_client_result.is_err() || rogue_server_result.is_err(),
            "an untrusted client certificate must be rejected"
        );

        // A CA-signed but expired client certificate must be rejected by the server.
        let mut expired_client_params =
            CertificateParams::new(vec!["baft-expired-client".to_owned()]).unwrap();
        expired_client_params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        expired_client_params.not_after = rcgen::date_time_ymd(2020, 1, 2);
        expired_client_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        expired_client_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ClientAuth,
            ExtendedKeyUsagePurpose::ServerAuth,
        ];
        expired_client_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from("urn:baft-tunnel:node:iran").unwrap(),
        ));
        let expired_client_key = KeyPair::generate().unwrap();
        let expired_client_cert = expired_client_params
            .signed_by(&expired_client_key, &issuer)
            .unwrap();
        let expired_client_cert_path = directory.join("expired-client.pem");
        let expired_client_key_path = directory.join("expired-client.key");
        fs::write(&expired_client_cert_path, expired_client_cert.pem()).unwrap();
        fs::write(&expired_client_key_path, expired_client_key.serialize_pem()).unwrap();
        let expired_client_acceptor =
            server_config(&ca_path, &crl_path, &server_cert_path, &server_key_path).unwrap();
        let expired_client_connector = connector(
            client_config(
                &ca_path,
                &crl_path,
                &expired_client_cert_path,
                &expired_client_key_path,
            )
            .unwrap(),
        );
        let (expired_client_io, expired_server_io) = duplex(64 * 1024);
        let expired_server_task =
            tokio::spawn(async move { expired_client_acceptor.accept(expired_server_io).await });
        let expired_client_result = timeout(
            StdDuration::from_secs(5),
            expired_client_connector.connect(server_name("localhost").unwrap(), expired_client_io),
        )
        .await;
        let expired_server_result = timeout(StdDuration::from_secs(5), expired_server_task)
            .await
            .unwrap()
            .unwrap();
        assert!(
            expired_client_result.is_err() || expired_server_result.is_err(),
            "an expired client certificate must be rejected"
        );

        // The client must reject both expired and untrusted server certificates.
        let mut expired_server_params =
            CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        expired_server_params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        expired_server_params.not_after = rcgen::date_time_ymd(2020, 1, 2);
        expired_server_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        expired_server_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        expired_server_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from("urn:baft-tunnel:node:abroad").unwrap(),
        ));
        let expired_server_key = KeyPair::generate().unwrap();
        let expired_server_cert = expired_server_params
            .signed_by(&expired_server_key, &issuer)
            .unwrap();
        let expired_server_cert_path = directory.join("expired-server.pem");
        let expired_server_key_path = directory.join("expired-server.key");
        fs::write(&expired_server_cert_path, expired_server_cert.pem()).unwrap();
        fs::write(&expired_server_key_path, expired_server_key.serialize_pem()).unwrap();
        let expired_acceptor = server_config(
            &ca_path,
            &crl_path,
            &expired_server_cert_path,
            &expired_server_key_path,
        )
        .unwrap();
        let trusted_connector = connector(
            client_config(&ca_path, &crl_path, &client_cert_path, &client_key_path).unwrap(),
        );
        let (expired_server_client_io, expired_server_io) = duplex(64 * 1024);
        let expired_server_task =
            tokio::spawn(async move { expired_acceptor.accept(expired_server_io).await });
        let expired_server_result = timeout(
            StdDuration::from_secs(5),
            trusted_connector.connect(server_name("localhost").unwrap(), expired_server_client_io),
        )
        .await
        .unwrap();
        assert!(
            expired_server_result.is_err(),
            "an expired server certificate must be rejected by the client"
        );
        let _ = timeout(StdDuration::from_secs(5), expired_server_task).await;

        let rogue_server_params = {
            let mut params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
            params.key_usages.push(KeyUsagePurpose::DigitalSignature);
            params.extended_key_usages = vec![
                ExtendedKeyUsagePurpose::ServerAuth,
                ExtendedKeyUsagePurpose::ClientAuth,
            ];
            params.subject_alt_names.push(SanType::URI(
                Ia5String::try_from("urn:baft-tunnel:node:abroad").unwrap(),
            ));
            params
        };
        let rogue_server_key = KeyPair::generate().unwrap();
        let rogue_server_cert = rogue_server_params
            .signed_by(&rogue_server_key, &rogue_issuer)
            .unwrap();
        let rogue_server_cert_path = directory.join("rogue-server.pem");
        let rogue_server_key_path = directory.join("rogue-server.key");
        fs::write(&rogue_server_cert_path, rogue_server_cert.pem()).unwrap();
        fs::write(&rogue_server_key_path, rogue_server_key.serialize_pem()).unwrap();
        let rogue_server_acceptor = server_config(
            &ca_path,
            &crl_path,
            &rogue_server_cert_path,
            &rogue_server_key_path,
        )
        .unwrap();
        let rogue_server_connector = connector(
            client_config(&ca_path, &crl_path, &client_cert_path, &client_key_path).unwrap(),
        );
        let (rogue_server_client_io, rogue_server_io) = duplex(64 * 1024);
        let rogue_server_task =
            tokio::spawn(async move { rogue_server_acceptor.accept(rogue_server_io).await });
        let rogue_server_result = timeout(
            StdDuration::from_secs(5),
            rogue_server_connector
                .connect(server_name("localhost").unwrap(), rogue_server_client_io),
        )
        .await
        .unwrap();
        assert!(
            rogue_server_result.is_err(),
            "an untrusted server certificate must be rejected by the client"
        );
        let _ = timeout(StdDuration::from_secs(5), rogue_server_task).await;

        let missing_crl = directory.join("missing.crl");
        assert!(
            client_config(&ca_path, &missing_crl, &client_cert_path, &client_key_path).is_err()
        );
        let malformed_crl = directory.join("malformed.crl");
        fs::write(&malformed_crl, "not a PEM CRL").unwrap();
        assert!(
            server_config(
                &ca_path,
                &malformed_crl,
                &server_cert_path,
                &server_key_path,
            )
            .is_err()
        );

        fs::remove_dir_all(directory).unwrap();
    }

    pub(crate) struct TestCa {
        pub(crate) ca_pem: std::path::PathBuf,
        pub(crate) crl_pem: std::path::PathBuf,
        pub(crate) issuer: Issuer<'static, KeyPair>,
    }

    pub(crate) fn make_ca(dir: &Path, name: &str) -> TestCa {
        let dir = dir.join(name);
        fs::create_dir_all(dir.join("newcerts")).unwrap();
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        // Distinct subjects: CRLs are matched to their issuing CA by name.
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, format!("baft-test-ca-{name}"));
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let key = KeyPair::generate().unwrap();
        let key_pem = key.serialize_pem();
        let cert = params.self_signed(&key).unwrap();
        let issuer = Issuer::new(params, key);
        let (ca_pem, ca_key, crl_pem) =
            (dir.join("ca.pem"), dir.join("ca.key"), dir.join("ca.crl"));
        fs::write(&ca_pem, cert.pem()).unwrap();
        fs::write(&ca_key, key_pem).unwrap();
        fs::write(dir.join("index.txt"), "").unwrap();
        fs::write(dir.join("serial"), "1000\n").unwrap();
        fs::write(dir.join("crlnumber"), "1000\n").unwrap();
        let config = format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndatabase = {}\nnew_certs_dir = {}\ncertificate = {}\nprivate_key = {}\nserial = {}\ncrlnumber = {}\ncrl_extensions = crl_ext\ndefault_md = sha256\ndefault_crl_days = 2\npolicy = policy_any\n[ crl_ext ]\nauthorityKeyIdentifier = keyid:always\n[ policy_any ]\ncommonName = supplied\n",
            dir.join("index.txt").display(),
            dir.join("newcerts").display(),
            ca_pem.display(),
            ca_key.display(),
            dir.join("serial").display(),
            dir.join("crlnumber").display()
        );
        fs::write(dir.join("openssl.cnf"), config).unwrap();
        let status = std::process::Command::new("openssl")
            .args(["ca", "-gencrl", "-batch", "-config"])
            .arg(dir.join("openssl.cnf"))
            .arg("-out")
            .arg(&crl_pem)
            .status()
            .expect("openssl is required for CRL integration tests");
        assert!(status.success(), "openssl failed to generate test CRL");
        TestCa {
            ca_pem,
            crl_pem,
            issuer,
        }
    }

    /// The verifier keeps one list per issuer, so a CRL file with two lists from the same CA has one
    /// of them dropped without a word — a bundle of [unrevoked, revoked] would look enforced while
    /// the revocation was ignored. `scripts/pki/apply-crl.sh` refuses that shape; the loader refuses
    /// it too, and keeps accepting one list per issuer, which is what rotating a CA produces.
    #[test]
    fn a_crl_file_with_two_lists_from_one_issuer_is_refused() {
        let dir = std::env::temp_dir().join(format!("baft-crl-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = make_ca(&dir, "one");
        let second = make_ca(&dir, "two");
        let first_text = fs::read_to_string(&first.crl_pem).unwrap();
        let second_text = fs::read_to_string(&second.crl_pem).unwrap();

        let duplicate = dir.join("duplicate.crl");
        fs::write(&duplicate, format!("{first_text}{first_text}")).unwrap();
        let error = revocation_lists(&duplicate)
            .expect_err("a CRL file with two lists from one issuer was accepted");
        let message = format!("{error:#}");
        assert!(
            message.contains("two CRLs from the same issuer"),
            "the refusal does not name the duplicate issuer: {message}"
        );

        let mixed = dir.join("mixed.crl");
        fs::write(&mixed, format!("{first_text}{second_text}")).unwrap();
        assert_eq!(
            revocation_lists(&mixed)
                .expect("one list per issuer must still load")
                .len(),
            2,
            "a file with two different issuers was not read as two lists"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    pub(crate) fn leaf(
        dir: &Path,
        name: &str,
        uri: &str,
        issuer: &Issuer<'static, KeyPair>,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        // tcp-tls test handshakes dial "localhost"; BAFT leaves carry the fixed listener name.
        let server_name = uri
            .strip_prefix("urn:baft:node:")
            .map(|node_id| format!("{node_id}.baft-tunnel.invalid"))
            .unwrap_or_else(|| "localhost".to_owned());
        leaf_with_server_name(dir, name, uri, &server_name, issuer)
    }

    pub(crate) fn leaf_with_server_name(
        dir: &Path,
        name: &str,
        uri: &str,
        server_name: &str,
        issuer: &Issuer<'static, KeyPair>,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.distinguished_name = DistinguishedName::new();
        let node_id = uri.rsplit(':').next().unwrap_or("node");
        params.distinguished_name.push(DnType::CommonName, node_id);
        if let Ok(ip) = server_name.parse::<std::net::IpAddr>() {
            params.subject_alt_names.push(SanType::IpAddress(ip));
        } else {
            params.subject_alt_names.push(SanType::DnsName(
                Ia5String::try_from(server_name.to_owned()).unwrap(),
            ));
        }
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages.push(KeyUsagePurpose::DigitalSignature);
        params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        params.use_authority_key_identifier_extension = true;
        params
            .subject_alt_names
            .push(SanType::URI(Ia5String::try_from(uri.to_owned()).unwrap()));
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, issuer).unwrap();
        let (cert_path, key_path) = (
            dir.join(format!("{name}.pem")),
            dir.join(format!("{name}.key")),
        );
        fs::write(&cert_path, cert.pem()).unwrap();
        fs::write(&key_path, key.serialize_pem()).unwrap();
        (cert_path, key_path)
    }

    async fn mtls_handshake_succeeds(
        acceptor: TlsAcceptor,
        client_config: Arc<ClientConfig>,
    ) -> bool {
        let (client_io, server_io) = duplex(64 * 1024);
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let Ok(mut stream) = acceptor.accept(server_io).await else {
                return false;
            };
            let mut byte = [0_u8; 1];
            stream.read_exact(&mut byte).await.is_ok() && stream.write_all(&byte).await.is_ok()
        });
        let client = timeout(
            StdDuration::from_secs(5),
            connector(client_config).connect(server_name("localhost").unwrap(), client_io),
        )
        .await;
        let mut client_ok = false;
        if let Ok(Ok(mut stream)) = client {
            // TLS 1.3 client-auth failures surface on first use, so exchange one byte.
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut byte = [0_u8; 1];
            client_ok = stream.write_all(b"x").await.is_ok()
                && matches!(
                    timeout(StdDuration::from_secs(2), stream.read_exact(&mut byte)).await,
                    Ok(Ok(_))
                );
        }
        let server_ok = timeout(StdDuration::from_secs(5), server)
            .await
            .map(|joined| joined.unwrap_or(false))
            .unwrap_or(false);
        client_ok && server_ok
    }

    #[tokio::test]
    async fn ca_bundle_with_per_ca_crls_supports_rollover_overlap() {
        let dir = std::env::temp_dir().join(format!(
            "baft-tunnel-dual-ca-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let old = make_ca(&dir, "old");
        let new = make_ca(&dir, "new");
        let unknown = make_ca(&dir, "unknown");

        // Overlap window: trust bundle holds both CAs and one CRL per CA.
        let bundle_ca = dir.join("bundle-ca.pem");
        let bundle_crl = dir.join("bundle.crl");
        let cat = |paths: &[&Path], out: &Path| {
            let mut text = String::new();
            for path in paths {
                text.push_str(&fs::read_to_string(path).unwrap());
            }
            fs::write(out, text).unwrap();
        };
        cat(&[&old.ca_pem, &new.ca_pem], &bundle_ca);
        cat(&[&old.crl_pem, &new.crl_pem], &bundle_crl);

        let (server_cert, server_key) =
            leaf(&dir, "server", "urn:baft-tunnel:node:abroad", &old.issuer);
        let accept_with =
            |crl: &Path| server_config(&bundle_ca, crl, &server_cert, &server_key).unwrap();
        let client_for = |ca: &TestCa, name: &str, trust_crl: &Path| {
            let (cert, key) = leaf(&dir, name, "urn:baft-tunnel:node:iran", &ca.issuer);
            client_config(&bundle_ca, trust_crl, &cert, &key).unwrap()
        };

        // Old-CA and new-CA client certificates both authenticate during the overlap.
        assert!(
            mtls_handshake_succeeds(
                accept_with(&bundle_crl),
                client_for(&old, "old-client", &bundle_crl)
            )
            .await
        );
        assert!(
            mtls_handshake_succeeds(
                accept_with(&bundle_crl),
                client_for(&new, "new-client", &bundle_crl)
            )
            .await
        );

        // A CA outside the bundle is rejected.
        assert!(
            !mtls_handshake_succeeds(
                accept_with(&bundle_crl),
                client_for(&unknown, "unknown-client", &bundle_crl)
            )
            .await
        );

        // Fail closed: with only the old CA's CRL loaded, new-CA certificates have unknown
        // revocation status and are rejected until the new CRL is activated.
        let old_crl_only = dir.join("old-only.crl");
        cat(&[&old.crl_pem], &old_crl_only);
        assert!(
            !mtls_handshake_succeeds(
                accept_with(&old_crl_only),
                client_for(&new, "new-client-2", &bundle_crl)
            )
            .await
        );
        assert!(
            mtls_handshake_succeeds(
                accept_with(&old_crl_only),
                client_for(&old, "old-client-2", &bundle_crl)
            )
            .await
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn fleet_key_csr(dir: &Path, id: &str) -> (PathBuf, String) {
        let key_path = dir.join(format!("{id}.key"));
        let key = crate::pair_ca::run(
            &["ecparam", "-name", "prime256v1", "-genkey", "-noout"],
            None,
        )
        .unwrap();
        fs::write(&key_path, key).unwrap();
        let csr = crate::pair_ca::run(
            &[
                "req",
                "-new",
                "-key",
                &key_path.to_string_lossy(),
                "-subj",
                &format!("/CN={id}"),
            ],
            None,
        )
        .unwrap();
        (key_path, String::from_utf8(csr).unwrap())
    }

    fn fleet_member_cert_with_dns(ca_dir: &Path, id: &str, csr: &str, dns: &str) -> String {
        let ext_path = ca_dir.join(format!("{id}.test.ext"));
        let csr_path = ca_dir.join(format!("{id}.test.csr"));
        fs::write(
            &ext_path,
            format!(
                "[node_ext]\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth,{}\nsubjectAltName=DNS:{dns},URI:{}\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid,issuer\n",
                crate::fleet::EKU_FLEET_NODE,
                crate::fleet_ca::node_uri(id),
            ),
        )
        .unwrap();
        fs::write(&csr_path, csr).unwrap();
        let cert = crate::pair_ca::run(
            &[
                "ca",
                "-batch",
                "-notext",
                "-config",
                &ca_dir.join("openssl.cnf").to_string_lossy(),
                "-extfile",
                &ext_path.to_string_lossy(),
                "-extensions",
                "node_ext",
                "-days",
                "30",
                "-in",
                &csr_path.to_string_lossy(),
                "-out",
                "/dev/stdout",
            ],
            None,
        )
        .unwrap();
        String::from_utf8(cert).unwrap()
    }

    async fn fleet_mtls_handshake(
        ca: &Path,
        crl: &Path,
        hub_cert: &Path,
        hub_key: &Path,
        member_cert: &Path,
        member_key: &Path,
        tls_name: &str,
    ) -> Result<()> {
        let acceptor = server_config(ca, crl, hub_cert, hub_key)
            .context("build standard WebPKI client verifier")?;
        let client = client_config(ca, crl, member_cert, member_key)
            .context("build standard WebPKI server verifier")?;
        let (client_io, server_io) = duplex(64 * 1024);
        let server = tokio::spawn(async move {
            match timeout(StdDuration::from_secs(5), acceptor.accept(server_io)).await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(error)) => Err(format!("server handshake: {error:?}")),
                Err(_) => Err("server handshake timed out".to_owned()),
            }
        });
        // Keep the client stream alive until the server has observed the client's Finished.
        let client_stream = match timeout(
            StdDuration::from_secs(5),
            connector(client).connect(server_name(tls_name)?, client_io),
        )
        .await
        {
            Ok(Ok(stream)) => Some(stream),
            Ok(Err(_)) | Err(_) => None,
        };
        let server_result = match timeout(StdDuration::from_secs(5), server).await {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => Err(format!("server task join error: {error}")),
            Err(_) => Err("server task timed out".to_owned()),
        };
        let client_ok = client_stream.is_some();
        drop(client_stream);
        if client_ok && server_result.is_ok() {
            Ok(())
        } else {
            anyhow::bail!("client_ok={client_ok}; server={server_result:?}")
        }
    }

    #[tokio::test]
    async fn fleet_webpki_accepts_dns_constrained_fleet_hub_and_member_certificates() {
        let dir = std::env::temp_dir().join(format!(
            "baft-fleet-webpki-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let ca_dir = dir.join("fleet-ca");
        crate::fleet_ca::create(&ca_dir, "BAFT Fleet CA").unwrap();
        let ca_path = ca_dir.join("ca.crt");
        let crl_path = ca_dir.join("ca.crl");

        let (hub_key, hub_csr) = fleet_key_csr(&dir, "hub-1");
        let hub_cert_pem = crate::fleet_ca::sign_hub(&ca_dir, "hub-1", &hub_csr).unwrap();
        let hub_cert = dir.join("hub.crt");
        fs::write(&hub_cert, &hub_cert_pem).unwrap();

        let (member_key, member_csr) = fleet_key_csr(&dir, "node-1");
        let member_cert_pem = crate::fleet_ca::sign(&ca_dir, "node-1", &member_csr).unwrap();
        let member_cert = dir.join("member.crt");
        fs::write(&member_cert, &member_cert_pem).unwrap();

        // Both standard WebPKI verifier roles must accept the actual Fleet CA's DNS constraint.
        let valid_handshake = fleet_mtls_handshake(
            &ca_path,
            &crl_path,
            &hub_cert,
            &hub_key,
            &member_cert,
            &member_key,
            "hub-1.fleet.baft.invalid",
        )
        .await;
        assert!(
            valid_handshake.is_ok(),
            "valid DNS-constrained Hub and Member certificates must complete mTLS: {valid_handshake:?}"
        );
        let hub_der = certificates(&hub_cert).unwrap()[0].as_ref().to_vec();
        let member_der = certificates(&member_cert).unwrap()[0].as_ref().to_vec();
        crate::fleet_report::verify_hub_identity(&hub_der, "hub-1").unwrap();
        assert_eq!(
            crate::fleet_hub::peer_identity(&member_der)
                .unwrap()
                .node_id,
            "node-1"
        );

        // The WebPKI server verifier rejects the wrong Hub SNI.
        assert!(
            fleet_mtls_handshake(
                &ca_path,
                &crl_path,
                &hub_cert,
                &hub_key,
                &member_cert,
                &member_key,
                "other.fleet.baft.invalid",
            )
            .await
            .is_err(),
            "wrong Hub SNI must fail closed",
        );

        // The WebPKI client verifier rejects a leaf whose DNS SAN is outside the CA subtree,
        // even though its URI application identity is otherwise well-formed.
        let (outside_key, outside_csr) = fleet_key_csr(&dir, "node-outside");
        let outside_pem =
            fleet_member_cert_with_dns(&ca_dir, "node-outside", &outside_csr, "attacker.example");
        let outside_cert = dir.join("outside-member.crt");
        fs::write(&outside_cert, outside_pem).unwrap();
        assert!(
            fleet_mtls_handshake(
                &ca_path,
                &crl_path,
                &hub_cert,
                &hub_key,
                &outside_cert,
                &outside_key,
                "hub-1.fleet.baft.invalid",
            )
            .await
            .is_err(),
            "out-of-namespace DNS SAN must fail WebPKI client authentication",
        );

        // Revoke the valid Member certificate and ensure the next mTLS handshake fails.
        let updated_crl = crate::fleet_ca::revoke(&ca_dir, &member_cert_pem).unwrap();
        fs::write(&crl_path, updated_crl).unwrap();
        assert!(
            fleet_mtls_handshake(
                &ca_path,
                &crl_path,
                &hub_cert,
                &hub_key,
                &member_cert,
                &member_key,
                "hub-1.fleet.baft.invalid",
            )
            .await
            .is_err(),
            "revoked Member certificate must fail WebPKI client authentication",
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// S5 control-plane proof, end to end: a Member certificate the Fleet CA has revoked is refused
    /// at the running Hub's TLS boundary — before any HTTP request is exchanged, so no acceptance
    /// rule can run — and the attempt leaves the inventory exactly as it was. The control assertions
    /// show the refusal is about that certificate and not a broken listener or CRL: the refreshed
    /// CRL loads and a still-valid Member still completes the handshake against the same listener.
    #[tokio::test]
    async fn revoked_member_is_refused_by_the_live_hub_and_the_inventory_is_unchanged() {
        use crate::fleet::Hub;
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        /// One report attempt. `Ok(status)` means the TLS session completed and the Hub answered;
        /// `Err` means the connection did not reach the Hub's HTTP layer at all.
        async fn report(
            address: std::net::SocketAddr,
            ca: &Path,
            crl: &Path,
            cert: &Path,
            key: &Path,
            tls_name: &str,
            seq: u64,
        ) -> Result<u16> {
            let config = client_config(ca, crl, cert, key)?;
            let tcp = tokio::net::TcpStream::connect(address).await?;
            let mut tls = timeout(
                StdDuration::from_secs(5),
                connector(config).connect(server_name(tls_name)?, tcp),
            )
            .await
            .context("Hub handshake timed out")??;
            let body = format!(r#"{{"schema":"node.status.v1","seq":{seq},"instances":[]}}"#);
            let head = format!(
                "POST {} HTTP/1.1\r\nHost: hub\r\nContent-Length: {}\r\n\r\n",
                crate::fleet_hub::REPORT_PATH,
                body.len()
            );
            tls.write_all(head.as_bytes()).await?;
            tls.write_all(body.as_bytes()).await?;
            let mut out = Vec::new();
            let _ = tls.read_to_end(&mut out).await;
            String::from_utf8_lossy(&out)
                .split(' ')
                .nth(1)
                .and_then(|code| code.parse::<u16>().ok())
                .context("no HTTP status from the Hub")
        }

        async fn handshake_succeeds(
            address: std::net::SocketAddr,
            ca: &Path,
            crl: &Path,
            cert: &Path,
            key: &Path,
            tls_name: &str,
        ) -> bool {
            let Ok(config) = client_config(ca, crl, cert, key) else {
                return false;
            };
            let Ok(tcp) = tokio::net::TcpStream::connect(address).await else {
                return false;
            };
            matches!(
                timeout(
                    StdDuration::from_secs(5),
                    connector(config).connect(server_name(tls_name).unwrap(), tcp)
                )
                .await,
                Ok(Ok(_))
            )
        }

        let dir = std::env::temp_dir().join(format!(
            "baft-hub-revocation-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let ca_dir = dir.join("fleet-ca");
        crate::fleet_ca::create(&ca_dir, "BAFT Fleet CA").unwrap();
        let ca = ca_dir.join("ca.crt");
        let crl = ca_dir.join("ca.crl");
        let tls_name = "hub-1.fleet.baft.invalid";

        let (hub_key, hub_csr) = fleet_key_csr(&dir, "hub-1");
        let hub_cert = dir.join("hub.crt");
        fs::write(
            &hub_cert,
            crate::fleet_ca::sign_hub(&ca_dir, "hub-1", &hub_csr).unwrap(),
        )
        .unwrap();

        let (revoked_key, revoked_csr) = fleet_key_csr(&dir, "node-revoked");
        let revoked_pem = crate::fleet_ca::sign(&ca_dir, "node-revoked", &revoked_csr).unwrap();
        let revoked_cert = dir.join("node-revoked.crt");
        fs::write(&revoked_cert, &revoked_pem).unwrap();

        let (keeper_key, keeper_csr) = fleet_key_csr(&dir, "node-keeper");
        let keeper_pem = crate::fleet_ca::sign(&ca_dir, "node-keeper", &keeper_csr).unwrap();
        let keeper_cert = dir.join("node-keeper.crt");
        fs::write(&keeper_cert, &keeper_pem).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let hub = Arc::new(Mutex::new(Hub::default()));
        let acceptor = Arc::new(ReloadingAcceptor::new(&ca, &crl, &hub_cert, &hub_key).unwrap());
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let server = tokio::spawn(crate::fleet_hub::serve(
            listener,
            acceptor,
            hub.clone(),
            stop_rx,
        ));

        // Before revocation the Member is accepted and its first sequence is recorded.
        assert_eq!(
            report(address, &ca, &crl, &revoked_cert, &revoked_key, tls_name, 1)
                .await
                .unwrap(),
            204
        );
        assert_eq!(
            hub.lock()
                .unwrap()
                .nodes()
                .find(|node| node.node_id == "node-revoked")
                .expect("the accepted report must create a row")
                .last_seq,
            1
        );

        // Revoke it and activate the refreshed CRL on disk; the listener reloads it per connection.
        let refreshed = crate::fleet_ca::revoke(&ca_dir, &revoked_pem).unwrap();
        fs::write(&crl, refreshed).unwrap();

        let refused = report(address, &ca, &crl, &revoked_cert, &revoked_key, tls_name, 2).await;
        assert!(
            refused.is_err(),
            "a revoked Member must be refused before the Hub's rules run: {refused:?}"
        );

        // Control: the refreshed CRL loads and a still-valid Member still completes the handshake.
        assert!(
            handshake_succeeds(address, &ca, &crl, &keeper_cert, &keeper_key, tls_name).await,
            "a non-revoked Member must still reach the Hub after the CRL refresh"
        );

        {
            let hub = hub.lock().unwrap();
            assert_eq!(
                hub.nodes()
                    .find(|node| node.node_id == "node-revoked")
                    .expect("the refused attempt must not delete the row either")
                    .last_seq,
                1,
                "a refused report must not advance the inventory"
            );
            assert!(
                hub.nodes().all(|node| node.node_id != "node-keeper"),
                "a handshake that sent no report must not create a row"
            );
        }

        drop(stop);
        let _ = server.await;
        let _ = fs::remove_dir_all(&dir);
    }
}
