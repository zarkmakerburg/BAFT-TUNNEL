//! `baft-tunnel doctor` (ADR-0042): read-only checks of one config file on this host.
//! Results are PASS / WARNING / FAIL / UNKNOWN. UNKNOWN means "tried, inconclusive" and is never
//! folded into PASS. Anything that needs a live agent (integrity, link health) is listed under
//! `not_checked`, not reported as a result. No secrets are read or printed, nothing is changed.

use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use x509_parser::prelude::FromDer;

use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warning,
    Fail,
    Unknown,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warning => "WARNING",
            Self::Fail => "FAIL",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub id: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub checks: Vec<Check>,
    pub not_checked: Vec<String>,
}

const CERT_WARNING_SECONDS: i64 = 30 * 24 * 3600;
const CRL_WARNING_SECONDS: i64 = 72 * 3600;

impl Report {
    fn add(&mut self, id: &str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            id: id.to_owned(),
            status,
            detail: detail.into(),
        });
    }

    /// 1 when any check failed, else 2 when any is unknown, else 0 (warnings do not fail), so a
    /// script can never read an inconclusive run as healthy.
    pub fn exit_code(&self) -> u8 {
        if self.checks.iter().any(|c| c.status == Status::Fail) {
            1
        } else if self.checks.iter().any(|c| c.status == Status::Unknown) {
            2
        } else {
            0
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "application": "baft-tunnel",
            "exit_code": self.exit_code(),
            "checks": self.checks.iter().map(|c| json!({
                "id": c.id, "status": c.status.as_str(), "detail": c.detail
            })).collect::<Vec<_>>(),
            "not_checked": self.not_checked,
        })
    }

    pub fn human(&self) -> String {
        let mut out = String::new();
        for c in &self.checks {
            out.push_str(&format!(
                "{:<8} {:<22} {}\n",
                c.status.as_str(),
                c.id,
                c.detail
            ));
        }
        for n in &self.not_checked {
            out.push_str(&format!("-        not checked            {n}\n"));
        }
        out.push_str(&format!("exit code {}\n", self.exit_code()));
        out
    }
}

fn expiry_status(seconds: i64, warn_below: i64) -> Status {
    if seconds <= 0 {
        Status::Fail
    } else if seconds < warn_below {
        Status::Warning
    } else {
        Status::Pass
    }
}

fn check_key_permissions(report: &mut Report, key: &Path) {
    match std::fs::metadata(key) {
        Ok(meta) if meta.permissions().mode() & 0o077 == 0 => report.add(
            "key.permissions",
            Status::Pass,
            "private key is not group/other accessible",
        ),
        Ok(_) => report.add(
            "key.permissions",
            Status::Fail,
            "private key is readable by group or others; run chmod 600 on it",
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => report.add(
            "key.permissions",
            Status::Fail,
            "private key file does not exist",
        ),
        Err(e) => report.add(
            "key.permissions",
            Status::Unknown,
            format!("cannot inspect the private key as this user ({})", e.kind()),
        ),
    }
}

/// The certificate and the private key must be one pair. Nothing else offline can see a mismatch:
/// the file is present, the key is 0600, the certificate has not expired — and every TLS handshake
/// still fails because the leaf's public key is not the key's. This check derives the public key
/// from the configured private key and compares it with the leaf's SubjectPublicKeyInfo, so it
/// needs no signature round-trip and no network.
fn check_key_matches_certificate(report: &mut Report, cert: &Path, key: &Path) {
    // A missing file already fails `tls.cert` / `key.permissions`; a second failure here would just
    // be noise, and "unknown" would understate a condition the operator is already told to fix.
    if !cert.is_file() || !key.is_file() {
        return;
    }
    // The leaf is the first certificate in the configured file, as rustls reads it.
    let leaf = match crate::tls::certificates(cert) {
        Ok(chain) => match chain.into_iter().next() {
            Some(leaf) => leaf,
            None => {
                report.add(
                    "cert.keymatch",
                    Status::Unknown,
                    "the certificate file has no certificate",
                );
                return;
            }
        },
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot read the certificate: {e:#}"),
            );
            return;
        }
    };
    let expected = match x509_parser::parse_x509_certificate(leaf.as_ref()) {
        Ok((_, parsed)) => parsed.tbs_certificate.subject_pki.raw.to_vec(),
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot parse the certificate: {e}"),
            );
            return;
        }
    };
    let der = match crate::tls::private_key(key) {
        Ok(der) => der,
        Err(e) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                format!("cannot read the private key: {e:#}"),
            );
            return;
        }
    };
    let signing = match rustls::crypto::ring::sign::any_supported_type(&der) {
        Ok(signing) => signing,
        Err(_) => {
            report.add(
                "cert.keymatch",
                Status::Unknown,
                "this build cannot sign with the private key's algorithm, so the pair is not verified",
            );
            return;
        }
    };
    match signing.public_key() {
        Some(actual) if actual.as_ref() == expected.as_slice() => report.add(
            "cert.keymatch",
            Status::Pass,
            "the private key matches the certificate's public key",
        ),
        Some(_) => report.add(
            "cert.keymatch",
            Status::Fail,
            "the private key does not match the certificate; every TLS handshake fails until the pair matches",
        ),
        None => report.add(
            "cert.keymatch",
            Status::Unknown,
            "the signing key does not expose a public key, so the pair is not verified",
        ),
    }
}

/// The leaf must have been signed by a certificate in the configured CA file. A leaf from another
/// CA is present, unexpired, 0600 and matching its own key, so every earlier check passes — and
/// every peer still rejects the chain, because it cannot be built to the configured anchor.
///
/// Only a positive signature verification is a PASS. A signature that does not verify against the
/// certificate naming itself the leaf's issuer is a FAIL. When this build cannot verify the
/// algorithm, when the issuer is an intermediate carried in the certificate file (chain-building
/// beyond one level is not done here) or when the CA file cannot be read, the result is UNKNOWN
/// with the reason; nothing is inferred from the names alone.
fn check_certificate_issuer(report: &mut Report, ca: &Path, cert: &Path) {
    if !cert.is_file() || !ca.is_file() {
        return;
    }
    // `cert.expiry` already reports a certificate this build cannot read; do not repeat it.
    let chain = match crate::tls::certificates(cert) {
        Ok(chain) => chain,
        Err(_) => return,
    };
    let anchors = match crate::tls::certificates(ca) {
        Ok(anchors) => anchors,
        Err(e) => {
            report.add(
                "cert.issuer",
                Status::Unknown,
                format!("cannot read the configured CA file: {e:#}"),
            );
            return;
        }
    };
    let issuer = match x509_parser::parse_x509_certificate(chain[0].as_ref()) {
        Ok((_, leaf)) => leaf.tbs_certificate.issuer.to_string(),
        Err(_) => return,
    };

    // Anchors that name themselves the leaf's issuer are the only certificates that can prove the
    // chain offline. A matching subject from the next entry of the certificate file is an
    // intermediate: real, but not proof that the chain reaches the configured CA.
    let mut signers = Vec::new();
    for der in &anchors {
        if let Ok((_, parsed)) = x509_parser::parse_x509_certificate(der.as_ref())
            && parsed.subject().to_string() == issuer
        {
            signers.push(der.as_ref().to_vec());
        }
    }
    if signers.is_empty() {
        let intermediate = chain.iter().skip(1).any(|der| {
            x509_parser::parse_x509_certificate(der.as_ref())
                .is_ok_and(|(_, parsed)| parsed.subject().to_string() == issuer)
        });
        if intermediate {
            report.add(
                "cert.issuer",
                Status::Unknown,
                "the leaf is issued by an intermediate carried in the certificate file; verifying a chain longer than one hop is not done offline",
            );
        } else {
            report.add(
                "cert.issuer",
                Status::Fail,
                format!(
                    "no certificate in the configured CA file is named as the leaf's issuer ({issuer}); no peer can build a chain to the configured CA"
                ),
            );
        }
        return;
    }

    let leaf = match x509_parser::parse_x509_certificate(chain[0].as_ref()) {
        Ok((_, leaf)) => leaf,
        Err(_) => return,
    };
    let mut unsupported = false;
    for der in &signers {
        let Ok((_, signer)) = x509_parser::parse_x509_certificate(der) else {
            continue;
        };
        match leaf.verify_signature(Some(&signer.tbs_certificate.subject_pki)) {
            Ok(()) => {
                report.add(
                    "cert.issuer",
                    Status::Pass,
                    format!(
                        "the leaf was signed by {} from the configured CA file",
                        signer.subject()
                    ),
                );
                return;
            }
            Err(x509_parser::error::X509Error::SignatureUnsupportedAlgorithm) => unsupported = true,
            Err(_) => {}
        }
    }
    if unsupported {
        report.add(
            "cert.issuer",
            Status::Unknown,
            "this build cannot verify the leaf's signature algorithm, so its issuer is not proven",
        );
    } else {
        report.add(
            "cert.issuer",
            Status::Fail,
            "the leaf's signature does not verify against the certificate that names itself its issuer; every peer rejects this chain",
        );
    }
}

fn serial_hex(bytes: &[u8]) -> String {
    // Leading zero octets are DER padding, not part of the serial number.
    hex::encode(
        bytes
            .iter()
            .skip_while(|byte| **byte == 0)
            .copied()
            .collect::<Vec<_>>(),
    )
}

/// The leaf must not be listed in the configured, CA-signed revocation list: a revoked node
/// certificate fails every TLS handshake (both sides verify with a mandatory CRL), yet remains
/// present, unexpired and matched to its key. A CRL that this build cannot read or parse is left
/// to `crl.expiry`, and one that is not issued and signed by the configured CA for this leaf is
/// UNKNOWN — a foreign or unsigned list can neither revoke nor clear the certificate.
fn check_certificate_revocation(report: &mut Report, ca: &Path, crl: &Path, cert: &Path) {
    if !cert.is_file() || !ca.is_file() || !crl.is_file() {
        return;
    }
    let chain = match crate::tls::certificates(cert) {
        Ok(chain) => chain,
        Err(_) => return,
    };
    let (issuer, serial) = match x509_parser::parse_x509_certificate(chain[0].as_ref()) {
        Ok((_, leaf)) => (
            leaf.tbs_certificate.issuer.to_string(),
            serial_hex(leaf.raw_serial()),
        ),
        Err(_) => return,
    };
    let anchors = match crate::tls::certificates(ca) {
        Ok(anchors) => anchors,
        Err(e) => {
            report.add(
                "cert.revoked",
                Status::Unknown,
                format!("cannot read the configured CA file: {e:#}"),
            );
            return;
        }
    };
    // An unreadable CRL is already `crl.expiry`'s UNKNOWN; scanning it again would say it twice.
    let lists = match crate::tls::revocation_lists(crl) {
        Ok(lists) => lists,
        Err(_) => return,
    };

    let mut decision: Option<(Status, String)> = None;
    for der in &lists {
        let Ok((_, list)) =
            x509_parser::revocation_list::CertificateRevocationList::from_der(der.as_ref())
        else {
            continue;
        };
        if list.issuer().to_string() != issuer {
            continue;
        }
        let mut trusted = false;
        for anchor in &anchors {
            let Ok((_, parsed)) = x509_parser::parse_x509_certificate(anchor.as_ref()) else {
                continue;
            };
            if parsed.subject().to_string() == issuer
                && list
                    .verify_signature(&parsed.tbs_certificate.subject_pki)
                    .is_ok()
            {
                trusted = true;
                break;
            }
        }
        if !trusted {
            continue;
        }
        for revoked in list.iter_revoked_certificates() {
            if serial_hex(revoked.raw_serial()) == serial {
                decision = Some((
                    Status::Fail,
                    format!(
                        "the certificate (serial {serial}) is revoked in the configured CRL; every peer rejects it until it is replaced"
                    ),
                ));
                break;
            }
        }
        if decision.is_none() {
            decision = Some((
                Status::Pass,
                format!(
                    "the certificate (serial {serial}) is not revoked in the CRL issued by {issuer}"
                ),
            ));
        }
    }
    match decision {
        Some((status, detail)) => report.add("cert.revoked", status, detail),
        None => report.add(
            "cert.revoked",
            Status::Unknown,
            format!(
                "no revocation list in the file is issued and signed by the configured CA for this certificate's issuer ({issuer}), so revocation is not decided"
            ),
        ),
    }
}

fn check_file_exists(report: &mut Report, id: &str, path: &Path) {
    if path.is_file() {
        report.add(id, Status::Pass, "file present");
    } else {
        report.add(id, Status::Fail, "file is missing");
    }
}

/// Run every offline check; `network` adds one TCP connect per dialed remote (no data is sent).
pub fn run(path: &Path, network: bool) -> Report {
    let mut report = Report::default();
    let config = match config::load(path) {
        Ok(c) => {
            report.add("config.parse", Status::Pass, "JSON parsed, no unknown keys");
            c
        }
        Err(e) => {
            report.add("config.parse", Status::Fail, format!("{e:#}"));
            return report;
        }
    };
    match config.validate_public() {
        Ok(()) => report.add(
            "config.validate",
            Status::Pass,
            "identities, sockets and engine settings are valid",
        ),
        Err(e) => report.add("config.validate", Status::Fail, format!("{e:#}")),
    }
    let (local, peer, tunnel) = config.ids();
    report.add(
        "node.identity",
        Status::Pass,
        format!(
            "{local} -> {peer}, tunnel {tunnel}, {} / {}",
            config.direction_name(),
            config.engine_name()
        ),
    );
    report.add(
        "protocol.version",
        Status::Pass,
        format!(
            "protocol v{}; both nodes must use the same version (strict, no mixed mode)",
            config.protocol_version()
        ),
    );

    let inputs = config.doctor_inputs();
    match (inputs.key, inputs.key_credential) {
        (Some(key), _) => check_key_permissions(&mut report, key),
        (None, true) => report
            .not_checked
            .push("private key custody (systemd credential, not inspectable here)".into()),
        (None, false) => {}
    }
    if inputs.uses_certificates {
        for (id, file) in [
            ("tls.ca", inputs.ca),
            ("tls.crl", inputs.crl),
            ("tls.cert", inputs.cert),
        ] {
            check_file_exists(&mut report, id, file);
        }
        match crate::tls::certificate_seconds_remaining(inputs.cert) {
            Ok(s) => report.add(
                "cert.expiry",
                expiry_status(s, CERT_WARNING_SECONDS),
                if s <= 0 {
                    "node certificate has expired".to_owned()
                } else {
                    format!("node certificate valid for {} more days", s / 86400)
                },
            ),
            Err(e) => report.add("cert.expiry", Status::Unknown, format!("{e:#}")),
        }
        match inputs.key {
            Some(key) => check_key_matches_certificate(&mut report, inputs.cert, key),
            None => report
                .not_checked
                .push("certificate/private-key match (no key file named in the config)".into()),
        }
        check_certificate_issuer(&mut report, inputs.ca, inputs.cert);
        check_certificate_revocation(&mut report, inputs.ca, inputs.crl, inputs.cert);
        report.not_checked.push(
            "certificate identity and EKU (SAN vs node id and server name, checked by the handshake)"
                .into(),
        );
        match crate::tls::crl_seconds_remaining(inputs.crl) {
            Ok(s) => report.add(
                "crl.expiry",
                expiry_status(s, CRL_WARNING_SECONDS),
                if s <= 0 {
                    "revocation list has expired; TLS fails closed".to_owned()
                } else {
                    format!("revocation list valid for {} more hours", s / 3600)
                },
            ),
            Err(e) => report.add("crl.expiry", Status::Unknown, format!("{e:#}")),
        }
    }
    if !inputs.remotes.is_empty() {
        report.add(
            "links",
            Status::Pass,
            format!("{} link(s), in priority order", inputs.remotes.len()),
        );
        if network {
            for remote in &inputs.remotes {
                let id = format!("reach.{remote}");
                match remote.parse::<SocketAddr>() {
                    Ok(addr) => match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
                        Ok(_) => {
                            report.add(&id, Status::Pass, "TCP connect succeeded (no data sent)")
                        }
                        Err(e) => report.add(
                            &id,
                            Status::Fail,
                            format!("TCP connect failed: {}", e.kind()),
                        ),
                    },
                    Err(_) => report.add(&id, Status::Fail, "not an IP:port address"),
                }
            }
        } else {
            report
                .not_checked
                .push("network reachability (add --network)".into());
        }
    }
    report
        .not_checked
        .push("integrity evidence (needs the live agent)".into());
    report
        .not_checked
        .push("link health, RTT and loss (needs the live agent)".into());
    report
        .not_checked
        .push("agent control socket security (checked by the agent)".into());
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("baft-doctor-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exit_code_never_reads_unknown_as_healthy() {
        let mut r = Report::default();
        r.add("a", Status::Pass, "");
        r.add("b", Status::Warning, "");
        assert_eq!(r.exit_code(), 0, "warnings alone do not fail");
        r.add("c", Status::Unknown, "");
        assert_eq!(r.exit_code(), 2);
        r.add("d", Status::Fail, "");
        assert_eq!(r.exit_code(), 1, "fail wins over unknown");
    }

    #[test]
    fn expiry_thresholds() {
        assert_eq!(expiry_status(-5, 100), Status::Fail);
        assert_eq!(expiry_status(0, 100), Status::Fail);
        assert_eq!(expiry_status(50, 100), Status::Warning);
        assert_eq!(expiry_status(500, 100), Status::Pass);
    }

    #[test]
    fn key_permissions_pass_fail_missing() {
        let dir = temp("key");
        let key = dir.join("k");
        std::fs::write(&key, b"x").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut r = Report::default();
        check_key_permissions(&mut r, &key);
        assert_eq!(r.checks[0].status, Status::Pass);
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
        let mut r = Report::default();
        check_key_permissions(&mut r, &key);
        assert_eq!(r.checks[0].status, Status::Fail);
        let mut r = Report::default();
        check_key_permissions(&mut r, &dir.join("absent"));
        assert_eq!(r.checks[0].status, Status::Fail);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A real self-signed pair on disk, written the way enrollment writes them.
    fn write_pair(dir: &std::path::Path, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new(vec![format!("{name}.test")]).unwrap();
        let cert = params.self_signed(&key).unwrap();
        let cert_path = dir.join(format!("{name}.crt"));
        let key_path = dir.join(format!("{name}.key"));
        std::fs::write(&cert_path, cert.pem()).unwrap();
        std::fs::write(&key_path, key.serialize_pem()).unwrap();
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        (cert_path, key_path)
    }

    fn keymatch(report: &Report) -> Option<&Check> {
        report.checks.iter().find(|c| c.id == "cert.keymatch")
    }

    #[test]
    fn a_matching_pair_passes() {
        let dir = temp("match");
        let (cert, key) = write_pair(&dir, "node");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &key);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Pass, "{}", check.detail);
        assert_eq!(r.exit_code(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_key_from_another_certificate_fails_because_every_handshake_would_fail() {
        let dir = temp("mismatch");
        let (cert_a, _) = write_pair(&dir, "a");
        let (_, key_b) = write_pair(&dir, "b");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert_a, &key_b);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert!(check.detail.contains("does not match"), "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a mismatch must fail the run");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_side_is_unknown_not_pass_and_not_fail() {
        let dir = temp("unreadable");
        let (cert, key) = write_pair(&dir, "node");
        let garbage = dir.join("garbage.key");
        std::fs::write(&garbage, b"not a key").unwrap();
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &garbage);
        let check = keymatch(&r).expect("a keymatch result");
        assert_eq!(check.status, Status::Unknown, "{}", check.detail);
        assert_eq!(
            r.exit_code(),
            2,
            "inconclusive is never healthy and never a failure"
        );

        let empty = dir.join("empty.crt");
        std::fs::write(&empty, b"").unwrap();
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &empty, &key);
        assert_eq!(
            keymatch(&r).expect("a keymatch result").status,
            Status::Unknown
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_is_left_to_the_checks_that_already_name_it() {
        let dir = temp("missing");
        let (cert, key) = write_pair(&dir, "node");
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &cert, &dir.join("absent.key"));
        assert!(
            keymatch(&r).is_none(),
            "no duplicate failure for a missing key"
        );
        let mut r = Report::default();
        check_key_matches_certificate(&mut r, &dir.join("absent.crt"), &key);
        assert!(
            keymatch(&r).is_none(),
            "no duplicate failure for a missing cert"
        );
        // A config that names no key file at all is reported as not checked, never as a pass.
        let run_report = run(&dir.join("absent.json"), false);
        assert_eq!(run_report.checks[0].id, "config.parse");
        assert_eq!(run_report.exit_code(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_run_reports_the_pair_and_a_swapped_key_fails_the_run() {
        let dir = temp("runpair");
        let (cert, key) = write_pair(&dir, "node");
        let (_, other) = write_pair(&dir, "other");
        let empty_crl = dir.join("empty.crl");
        std::fs::write(&empty_crl, b"").unwrap();
        let cfg = dir.join("config.json");
        let write_config = |key: &std::path::Path| {
            let config = serde_json::json!({
                "mode": "forward", "listen": "127.0.0.1:18082",
                "remote": "203.0.113.10:9443", "server_name": "tunnel.example.test",
                "local_id": "node-iran", "peer_id": "node-abroad",
                "tunnel_id": "demo-tunnel", "direction": "direct",
                "peer_fingerprint": "a".repeat(64),
                "ca": cert, "cert": cert, "key": key, "crl": empty_crl,
            });
            std::fs::write(&cfg, serde_json::to_vec(&config).unwrap()).unwrap();
        };

        write_config(&key);
        let r = run(&cfg, false);
        let check = keymatch(&r).expect("the run must check the pair");
        assert_eq!(check.status, Status::Pass, "{}", check.detail);

        write_config(&other);
        let r = run(&cfg, false);
        let check = keymatch(&r).expect("the run must check the pair");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a swapped key must fail `doctor`");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Real PKI material for the chain/CRL checks: an openssl CA with its own database and CRL,
    /// leaves issued by it the way enrollment issues them. `src/tls.rs` tests already require
    /// openssl, so the hosted `rust` job has it.
    mod pki {
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicU32, Ordering};

        static N: AtomicU32 = AtomicU32::new(0);

        fn openssl(args: &[&str]) -> std::process::Output {
            std::process::Command::new("openssl")
                .args(args)
                .output()
                .expect("openssl is required for doctor PKI tests")
        }

        fn ok(args: &[&str]) -> std::process::Output {
            let out = openssl(args);
            assert!(
                out.status.success(),
                "openssl {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            out
        }

        pub struct Pki {
            pub ca: PathBuf,
            pub crl: PathBuf,
            config: PathBuf,
            dir: PathBuf,
        }

        impl Pki {
            pub fn leaf(&self, name: &str) -> (PathBuf, PathBuf) {
                let key = self.dir.join(format!("{name}.key"));
                let csr = self.dir.join(format!("{name}.csr"));
                let cert = self.dir.join(format!("{name}.pem"));
                let key_out = std::process::Command::new("openssl")
                    .args([
                        "genpkey",
                        "-algorithm",
                        "EC",
                        "-pkeyopt",
                        "ec_paramgen_curve:P-256",
                        "-out",
                    ])
                    .arg(&key)
                    .output()
                    .expect("openssl");
                assert!(key_out.status.success(), "genpkey failed");
                let csr_out = std::process::Command::new("openssl")
                    .args(["req", "-new", "-key"])
                    .arg(&key)
                    .arg("-out")
                    .arg(&csr)
                    .args(["-subj", &format!("/CN={name}")])
                    .output()
                    .expect("openssl");
                assert!(csr_out.status.success(), "req failed");
                ok(&[
                    "ca",
                    "-batch",
                    "-config",
                    self.config.to_str().unwrap(),
                    "-in",
                    csr.to_str().unwrap(),
                    "-out",
                    cert.to_str().unwrap(),
                    "-days",
                    "90",
                    "-notext",
                ]);
                (cert, key)
            }

            /// Revoke a leaf and re-issue the CRL, as `baft-pki.sh revoke` does.
            pub fn revoke(&self, cert: &Path) {
                ok(&[
                    "ca",
                    "-batch",
                    "-config",
                    self.config.to_str().unwrap(),
                    "-revoke",
                    cert.to_str().unwrap(),
                ]);
                self.reissue_crl();
            }

            fn reissue_crl(&self) {
                ok(&[
                    "ca",
                    "-batch",
                    "-config",
                    self.config.to_str().unwrap(),
                    "-gencrl",
                    "-out",
                    self.crl.to_str().unwrap(),
                ]);
            }
        }

        pub fn make(root: &Path, name: &str) -> Pki {
            let dir = root.join(format!("pki-{name}-{}", N.fetch_add(1, Ordering::SeqCst)));
            std::fs::create_dir_all(dir.join("newcerts")).unwrap();
            let ca = dir.join("ca.pem");
            let ca_key = dir.join("ca.key");
            let crl = dir.join("ca.crl");
            let config = dir.join("openssl.cnf");
            std::fs::write(dir.join("index.txt"), "").unwrap();
            std::fs::write(dir.join("serial"), "1000\n").unwrap();
            std::fs::write(dir.join("crlnumber"), "1000\n").unwrap();
            std::fs::write(
                &config,
                format!(
                    "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndatabase = {}\nnew_certs_dir = {}\ncertificate = {}\nprivate_key = {}\nserial = {}\ncrlnumber = {}\ncrl_extensions = crl_ext\ndefault_md = sha256\ndefault_crl_days = 30\npolicy = policy_any\nunique_subject = no\n[ crl_ext ]\nauthorityKeyIdentifier = keyid:always\n[ policy_any ]\ncommonName = supplied\n",
                    dir.join("index.txt").display(),
                    dir.join("newcerts").display(),
                    ca.display(),
                    ca_key.display(),
                    dir.join("serial").display(),
                    dir.join("crlnumber").display()
                ),
            )
            .unwrap();
            ok(&[
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-sha256",
                "-days",
                "3650",
                "-keyout",
                ca_key.to_str().unwrap(),
                "-out",
                ca.to_str().unwrap(),
                "-subj",
                &format!("/CN=baft-test-ca-{name}"),
            ]);
            let pki = Pki {
                ca,
                crl,
                config,
                dir,
            };
            pki.reissue_crl();
            pki
        }
    }

    fn issuer(report: &Report) -> Option<&Check> {
        report.checks.iter().find(|c| c.id == "cert.issuer")
    }

    fn revoked(report: &Report) -> Option<&Check> {
        report.checks.iter().find(|c| c.id == "cert.revoked")
    }

    #[test]
    fn a_leaf_issued_by_the_configured_ca_passes_and_an_unlisted_serial_is_not_revoked() {
        let dir = temp("chain-ok");
        let pki = pki::make(&dir, "a");
        let (cert, _) = pki.leaf("node");
        let mut r = Report::default();
        check_certificate_issuer(&mut r, &pki.ca, &cert);
        check_certificate_revocation(&mut r, &pki.ca, &pki.crl, &cert);
        let issuer_check = issuer(&r).expect("an issuer result");
        assert_eq!(issuer_check.status, Status::Pass, "{}", issuer_check.detail);
        let revoked_check = revoked(&r).expect("a revocation result");
        assert_eq!(
            revoked_check.status,
            Status::Pass,
            "{}",
            revoked_check.detail
        );
        assert_eq!(r.exit_code(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_leaf_from_another_ca_fails_because_no_peer_can_build_the_chain() {
        let dir = temp("chain-other");
        let configured = pki::make(&dir, "configured");
        let foreign = pki::make(&dir, "foreign");
        let (cert, _key) = foreign.leaf("node");
        let mut r = Report::default();
        check_certificate_issuer(&mut r, &configured.ca, &cert);
        check_certificate_revocation(&mut r, &configured.ca, &configured.crl, &cert);
        let issuer_check = issuer(&r).expect("an issuer result");
        assert_eq!(issuer_check.status, Status::Fail, "{}", issuer_check.detail);
        assert!(
            issuer_check
                .detail
                .contains("no certificate in the configured CA file"),
            "{}",
            issuer_check.detail
        );
        // The configured CRL belongs to another issuer: it cannot prove anything about this leaf,
        // so it must not be read as "not revoked" either.
        assert_eq!(
            revoked(&r).expect("a revocation result").status,
            Status::Unknown
        );
        assert_eq!(r.exit_code(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_revoked_leaf_fails_and_a_replacement_leaf_clears_it() {
        let dir = temp("revoked");
        let pki = pki::make(&dir, "a");
        let (old, _) = pki.leaf("old");
        let mut r = Report::default();
        check_certificate_revocation(&mut r, &pki.ca, &pki.crl, &old);
        assert_eq!(
            revoked(&r).expect("a revocation result").status,
            Status::Pass
        );

        pki.revoke(&old);
        let mut r = Report::default();
        check_certificate_revocation(&mut r, &pki.ca, &pki.crl, &old);
        let check = revoked(&r).expect("a revocation result");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert!(check.detail.contains("is revoked"), "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a revoked certificate must fail the run");

        // Recovery is a fresh certificate: the revoked serial stays listed, the new one passes.
        let (new, _) = pki.leaf("new");
        let mut r = Report::default();
        check_certificate_issuer(&mut r, &pki.ca, &new);
        check_certificate_revocation(&mut r, &pki.ca, &pki.crl, &new);
        assert_eq!(issuer(&r).unwrap().status, Status::Pass);
        assert_eq!(revoked(&r).unwrap().status, Status::Pass);
        assert_eq!(r.exit_code(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_revocation_list_signed_by_another_ca_is_unknown_not_pass() {
        let dir = temp("foreign-crl");
        let configured = pki::make(&dir, "configured");
        let other = pki::make(&dir, "other");
        let (cert, _) = configured.leaf("node");
        let mut r = Report::default();
        check_certificate_revocation(&mut r, &configured.ca, &other.crl, &cert);
        let check = revoked(&r).expect("a revocation result");
        assert_eq!(check.status, Status::Unknown, "{}", check.detail);
        assert_eq!(r.exit_code(), 2, "inconclusive is never healthy");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_ca_and_a_missing_crl_degrade_honestly() {
        let dir = temp("degrade");
        let pki = pki::make(&dir, "a");
        let (cert, _) = pki.leaf("node");
        let garbage = dir.join("garbage-ca.pem");
        std::fs::write(&garbage, b"not a certificate").unwrap();
        let mut r = Report::default();
        check_certificate_issuer(&mut r, &garbage, &cert);
        assert_eq!(
            issuer(&r).expect("an issuer result").status,
            Status::Unknown
        );
        // A missing CA/CRL is `tls.ca`/`tls.crl`'s failure; neither check repeats it.
        let mut r = Report::default();
        check_certificate_issuer(&mut r, &dir.join("absent.pem"), &cert);
        check_certificate_revocation(&mut r, &pki.ca, &dir.join("absent.crl"), &cert);
        assert!(issuer(&r).is_none());
        assert!(revoked(&r).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_run_reports_the_chain_and_a_foreign_ca_fails_the_run() {
        let dir = temp("run-chain");
        let configured = pki::make(&dir, "configured");
        let foreign = pki::make(&dir, "foreign");
        let (cert, key) = foreign.leaf("node");
        let cfg = dir.join("config.json");
        let config = serde_json::json!({
            "mode": "forward", "listen": "127.0.0.1:18083",
            "remote": "203.0.113.10:9443", "server_name": "tunnel.example.test",
            "local_id": "node-iran", "peer_id": "node-abroad",
            "tunnel_id": "demo-tunnel", "direction": "direct",
            "peer_fingerprint": "a".repeat(64),
            "ca": configured.ca, "cert": cert, "key": key, "crl": configured.crl,
        });
        std::fs::write(&cfg, serde_json::to_vec(&config).unwrap()).unwrap();
        let r = run(&cfg, false);
        let check = issuer(&r).expect("the run must check the chain");
        assert_eq!(check.status, Status::Fail, "{}", check.detail);
        assert_eq!(r.exit_code(), 1, "a foreign CA must fail `doctor`");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_config_fails_fast_and_lists_nothing_as_passed() {
        let dir = temp("cfg");
        let missing = run(&dir.join("nope.json"), false);
        assert_eq!(missing.exit_code(), 1);
        assert_eq!(missing.checks.len(), 1);
        let bad = dir.join("bad.json");
        std::fs::write(&bad, br#"{"mode":"forward","surprise":1}"#).unwrap();
        let r = run(&bad, false);
        assert_eq!(r.exit_code(), 1);
        assert_eq!(r.checks[0].id, "config.parse");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn json_and_human_output_agree_and_expose_not_checked() {
        let mut r = Report::default();
        r.add("x", Status::Warning, "careful");
        r.not_checked.push("integrity".into());
        let j = r.to_json();
        assert_eq!(j["exit_code"], 0);
        assert_eq!(j["checks"][0]["status"], "WARNING");
        assert_eq!(j["not_checked"][0], "integrity");
        let h = r.human();
        assert!(h.contains("WARNING") && h.contains("not checked") && h.contains("exit code 0"));
    }
}
