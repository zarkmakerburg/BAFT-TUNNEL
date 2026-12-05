use std::{
    fs::File,
    io::BufReader,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::{
    authorization::{ConnectionDirection, PROTOCOL_V1, PROTOCOL_V2, PROTOCOL_V3},
    engine::NoiseSettings,
    handshake::{validate_fingerprint, validate_identity},
    policy_profile::PolicyProfile,
    tls, tunnel,
    tunnel::{ForwardOptions, ServerOptions},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum EngineKind {
    #[default]
    TcpTls,
    NoiseTcp,
    /// BAFT main engine: a separate, pinned Go process configured by `baft_engine` (ADR-0019).
    Baft,
}

/// Where the pinned BAFT engine binary lives and the SHA-256 it must have (ADR-0019).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaftSettings {
    #[serde(default = "default_baft_binary")]
    pub binary: PathBuf,
    pub sha256: String,
    /// Engine store (see `baft-tunnel engine install`). When set, `binary` is ignored: the
    /// launcher runs the store's verified `current` release, which must have this `sha256`.
    #[serde(default)]
    pub store: Option<PathBuf>,
}

fn default_baft_binary() -> PathBuf {
    PathBuf::from("/usr/local/lib/baft-tunnel/baft")
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TcpTls => "tcp-tls",
            Self::NoiseTcp => "noise-tcp",
            Self::Baft => "baft",
        }
    }
}

/// Advisory settings for one tunnel (ADR-0031). Compiled in every build so a config naming a
/// profile is parsed and validated the same way with the `policy-pack` feature on or off; the
/// values themselves are applied only when the feature and `BAFT_TUNNEL_POLICY_PACK` both enable
/// the pack (ADR-0031 decision 19).
#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySettings {
    /// Versioned profile id: `balanced/1`, `gaming/1`, `trading/1`, `streaming/1` or `bulk/1`.
    /// Absent means `balanced/1`, the identity and fail-safe profile (ADR-0031 decision 16).
    #[serde(default)]
    pub profile: Option<PolicyProfile>,
    /// ADR-0056: opt in to the adaptive controller for this tunnel. Absent or false keeps the
    /// configured row for the session's lifetime. It only takes effect when the `policy-pack`
    /// feature, `BAFT_TUNNEL_POLICY_PACK` and a configured profile are all present; on its own it
    /// enables nothing (it never switches the pack on and never enables a profile).
    #[serde(default)]
    pub adaptive: bool,
}

/// ADR-0046 (Preview, non-default `udp-carrier` feature): the tunnel's datagram plane.
///
/// Absent means the data path is exactly what it was; present means this node runs a second,
/// authenticated QUIC plane beside the TCP carrier, with per-datagram boundaries preserved. The
/// plane never replaces or converts the TCP path, and a UDP failure never falls back to it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UdpSettings {
    /// Serve: the QUIC endpoint this node serves datagrams on. Forward: the user-facing UDP socket
    /// that datagrams are read from.
    #[serde(default)]
    pub listen: String,
    /// Serve only: the UDP destination each flow's datagrams are written to as single datagrams.
    #[serde(default)]
    pub target: String,
    /// Forward only: the serving peer's QUIC endpoint (`host:port`).
    #[serde(default)]
    pub remote: String,
}

/// Warn a week ahead: CRLs are renewed weekly (`baft-pki.sh renew-crl`, 30-day validity).
pub(crate) const CRL_WARNING_SECONDS: i64 = 7 * 24 * 3600;

pub(crate) fn default_max_streams() -> usize {
    8
}

fn default_protocol_version() -> u16 {
    PROTOCOL_V1
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum RuntimeConfig {
    Serve {
        listen: String,
        /// Direct: the fixed destination dialled per stream. Empty for Reverse.
        #[serde(default)]
        target: String,
        /// Reverse only (ADR-0021): the user-facing ingress listener on this (public) node.
        #[serde(default)]
        ingress: String,
        /// Reverse only: allow `ingress` on a non-loopback address (explicit, unauthenticated).
        #[serde(default)]
        allow_non_loopback_ingress: bool,
        local_id: String,
        peer_id: String,
        tunnel_id: String,
        direction: ConnectionDirection,
        /// Protocol generation; upgrade both peers together.
        #[serde(default = "default_protocol_version")]
        protocol_version: u16,
        #[serde(default)]
        peer_fingerprint: String,
        #[serde(default)]
        ca: PathBuf,
        #[serde(default)]
        crl: PathBuf,
        #[serde(default)]
        cert: PathBuf,
        key: Option<PathBuf>,
        #[serde(default)]
        key_credential: Option<String>,
        #[serde(default)]
        engine: EngineKind,
        #[serde(default)]
        noise_peer_public: Option<String>,
        #[serde(default = "default_max_streams")]
        max_streams: usize,
        #[serde(default)]
        baft: Option<BaftSettings>,
        #[serde(default)]
        policy: PolicySettings,
        /// ADR-0046: the optional datagram plane for this tunnel (Preview, feature `udp-carrier`).
        #[serde(default)]
        udp: Option<UdpSettings>,
    },
    Forward {
        /// Direct: local ingress listener. Empty for Reverse (the peer owns the ingress).
        #[serde(default)]
        listen: String,
        /// Reverse only (ADR-0021): the local service this (service) node relays streams to.
        #[serde(default)]
        target: String,
        remote: String,
        #[serde(default)]
        server_name: String,
        local_id: String,
        peer_id: String,
        tunnel_id: String,
        direction: ConnectionDirection,
        /// Protocol generation; upgrade both peers together.
        #[serde(default = "default_protocol_version")]
        protocol_version: u16,
        #[serde(default)]
        peer_fingerprint: String,
        #[serde(default)]
        ca: PathBuf,
        #[serde(default)]
        crl: PathBuf,
        #[serde(default)]
        cert: PathBuf,
        key: Option<PathBuf>,
        #[serde(default)]
        key_credential: Option<String>,
        #[serde(default)]
        engine: EngineKind,
        #[serde(default)]
        noise_peer_public: Option<String>,
        #[serde(default = "default_max_streams")]
        max_streams: usize,
        /// Allow the local forwarder to listen on a non-loopback address. Anyone who can reach
        /// that address can use the tunnel without authentication, so it must be explicit.
        #[serde(default)]
        allow_non_loopback_listen: bool,
        #[serde(default)]
        baft: Option<BaftSettings>,
        /// Alternate addresses of the same peer, tried in order after `remote` (ADR-0039). Same
        /// identity and pinned fingerprint; at most 3, no duplicates, not for the baft engine.
        #[serde(default)]
        backup_remotes: Vec<String>,
        #[serde(default)]
        policy: PolicySettings,
        /// ADR-0049: seconds after which a Direct forward session is replaced by a fresh one
        /// (make before break). 0 (default) keeps one long-lived session; otherwise 5..=3600.
        #[serde(default)]
        session_rotate_secs: u64,
        /// ADR-0046: the optional datagram plane for this tunnel (Preview, feature `udp-carrier`).
        #[serde(default)]
        udp: Option<UdpSettings>,
    },
}

/// Inputs `doctor` needs from a config (ADR-0042).
pub struct DoctorInputs<'a> {
    pub uses_certificates: bool,
    pub key: Option<&'a Path>,
    pub key_credential: bool,
    pub ca: &'a Path,
    pub crl: &'a Path,
    pub cert: &'a Path,
    pub remotes: Vec<&'a str>,
}

impl RuntimeConfig {
    pub fn validate(&self) -> Result<()> {
        self.validate_with(true)
    }

    /// Everything `validate` checks except the private key, which the local agent cannot read: it
    /// runs as its own user (SA-09) and never sees the tunnel's key file or systemd credential.
    /// The tunnel unit runs the full validation itself and fails closed.
    pub fn validate_public(&self) -> Result<()> {
        self.validate_with(false)
    }

    fn validate_with(&self, check_key: bool) -> Result<()> {
        match self {
            Self::Serve {
                listen,
                target,
                ingress,
                allow_non_loopback_ingress,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key,
                key_credential,
                engine,
                noise_peer_public,
                max_streams,
                baft,
                policy,
                udp,
            } => {
                validate_udp_serve(udp, *direction, *engine)?;
                validate_common(local_id, peer_id, tunnel_id, *max_streams)?;
                validate_policy(policy, *engine)?;
                validate_protocol_version(*protocol_version, *engine)?;
                if *protocol_version == PROTOCOL_V3 && *direction == ConnectionDirection::Reverse {
                    bail!("protocol v3 (stream resume Preview) supports Direct tunnels only");
                }
                parse_socket(listen, "listen")?;
                // The baft engine keeps its previous behaviour (direction is a label there; it
                // is not part of the Rust Reverse mode, ADR-0021 Amendment 1).
                let reverse =
                    *direction == ConnectionDirection::Reverse && *engine != EngineKind::Baft;
                match reverse {
                    false => {
                        if !ingress.is_empty() {
                            bail!("ingress is only valid for reverse");
                        }
                        validate_target(parse_socket(target, "target")?)?;
                    }
                    true => {
                        if !target.is_empty() {
                            bail!("a reverse public node has no target; the service node owns it");
                        }
                        validate_forward_listen(
                            parse_socket(ingress, "ingress")?,
                            *allow_non_loopback_ingress,
                        )?;
                    }
                }
                let key_path = if check_key {
                    Some(private_key_path(key.as_deref(), key_credential.as_deref())?)
                } else {
                    None
                };
                match engine {
                    EngineKind::TcpTls => {
                        validate_fingerprint(peer_fingerprint)?;
                        require_tls_paths(&[ca, crl, cert])?;
                        reject_noise_fields(noise_peer_public.as_deref())?;
                        if let Some(key_path) = &key_path {
                            tls::server_config(ca, crl, cert, key_path)
                                .context("server TLS material is invalid")?;
                        }
                    }
                    EngineKind::NoiseTcp => {
                        validate_noise(
                            &[ca, crl, cert],
                            peer_fingerprint,
                            key_path.as_deref(),
                            noise_peer_public.as_deref(),
                        )?;
                    }
                    EngineKind::Baft => {
                        validate_baft(
                            &[ca, crl, cert],
                            peer_fingerprint,
                            false,
                            noise_peer_public.as_deref(),
                            baft.as_ref(),
                        )?;
                        if let Some(key_path) = &key_path {
                            tls::server_config(ca, crl, cert, key_path)
                                .context("server TLS material is invalid")?;
                        }
                    }
                }
            }
            Self::Forward {
                listen,
                target,
                remote,
                server_name,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key,
                key_credential,
                engine,
                noise_peer_public,
                max_streams,
                allow_non_loopback_listen,
                baft,
                backup_remotes,
                session_rotate_secs,
                policy,
                udp,
            } => {
                validate_udp_forward(udp, *direction, *engine, *allow_non_loopback_listen)?;
                validate_common(local_id, peer_id, tunnel_id, *max_streams)?;
                validate_policy(policy, *engine)?;
                validate_session_rotate(*session_rotate_secs, *direction, *engine)?;
                validate_protocol_version(*protocol_version, *engine)?;
                if *protocol_version == PROTOCOL_V3
                    && (*direction == ConnectionDirection::Reverse
                        || *session_rotate_secs > 0
                        || !backup_remotes.is_empty())
                {
                    bail!(
                        "protocol v3 (stream resume Preview) supports Direct tunnels without session rotation or backup links"
                    );
                }
                validate_backup_remotes(remote, backup_remotes, *engine)?;
                let reverse =
                    *direction == ConnectionDirection::Reverse && *engine != EngineKind::Baft;
                match reverse {
                    false => {
                        if !target.is_empty() {
                            bail!("target is only valid for reverse");
                        }
                        validate_forward_listen(
                            parse_socket(listen, "listen")?,
                            *allow_non_loopback_listen,
                        )?;
                    }
                    true => {
                        if !listen.is_empty() {
                            bail!(
                                "a reverse service node has no listener; the peer owns the ingress"
                            );
                        }
                        validate_target(parse_socket(target, "target")?)?;
                    }
                }
                validate_target(parse_socket(remote, "remote")?)?;
                let key_path = if check_key {
                    Some(private_key_path(key.as_deref(), key_credential.as_deref())?)
                } else {
                    None
                };
                match engine {
                    EngineKind::TcpTls => {
                        validate_fingerprint(peer_fingerprint)?;
                        require_tls_paths(&[ca, crl, cert])?;
                        reject_noise_fields(noise_peer_public.as_deref())?;
                        tls::server_name(server_name)?;
                        if let Some(key_path) = &key_path {
                            tls::client_config(ca, crl, cert, key_path)
                                .context("client TLS material is invalid")?;
                        }
                    }
                    EngineKind::NoiseTcp => {
                        if !server_name.is_empty() {
                            bail!("server_name is not used by the noise-tcp engine");
                        }
                        validate_noise(
                            &[ca, crl, cert],
                            peer_fingerprint,
                            key_path.as_deref(),
                            noise_peer_public.as_deref(),
                        )?;
                    }
                    EngineKind::Baft => {
                        validate_baft(
                            &[ca, crl, cert],
                            peer_fingerprint,
                            true,
                            noise_peer_public.as_deref(),
                            baft.as_ref(),
                        )?;
                        tls::server_name(server_name)?;
                        if let Some(key_path) = &key_path {
                            tls::client_config(ca, crl, cert, key_path)
                                .context("client TLS material is invalid")?;
                        }
                    }
                }
            }
        }
        if self.engine() != EngineKind::NoiseTcp {
            self.warn_if_crl_expiring();
        }
        Ok(())
    }

    fn engine(&self) -> EngineKind {
        match self {
            Self::Serve { engine, .. } | Self::Forward { engine, .. } => *engine,
        }
    }

    pub fn protocol_version(&self) -> u16 {
        match self {
            Self::Serve {
                protocol_version, ..
            }
            | Self::Forward {
                protocol_version, ..
            } => *protocol_version,
        }
    }

    fn crl_path(&self) -> &Path {
        match self {
            Self::Serve { crl, .. } | Self::Forward { crl, .. } => crl,
        }
    }

    /// Warn when the CRL is close to expiry; peers fail closed once it expires.
    fn warn_if_crl_expiring(&self) {
        match tls::crl_seconds_remaining(self.crl_path()) {
            Ok(remaining) if remaining <= 0 => eprintln!(
                "WARNING: certificate revocation list has expired; TLS connections will fail closed until it is refreshed (baft-pki.sh renew-crl, then push-crl.sh)"
            ),
            Ok(remaining) if remaining < CRL_WARNING_SECONDS => eprintln!(
                "WARNING: certificate revocation list expires in {} hours; renew it with baft-pki.sh renew-crl and distribute it with push-crl.sh",
                remaining / 3600
            ),
            Ok(_) => {}
            Err(error) => eprintln!("WARNING: could not determine CRL expiry: {error:#}"),
        }
    }

    /// Read-only view for `doctor` (ADR-0042): paths and addresses, never key contents.
    pub fn doctor_inputs(&self) -> DoctorInputs<'_> {
        match self {
            Self::Serve {
                engine,
                ca,
                crl,
                cert,
                key,
                key_credential,
                ..
            } => DoctorInputs {
                uses_certificates: *engine != EngineKind::NoiseTcp,
                key: key.as_deref(),
                key_credential: key_credential.is_some(),
                ca,
                crl,
                cert,
                remotes: vec![],
            },
            Self::Forward {
                engine,
                ca,
                crl,
                cert,
                key,
                key_credential,
                remote,
                backup_remotes,
                ..
            } => DoctorInputs {
                uses_certificates: *engine != EngineKind::NoiseTcp,
                key: key.as_deref(),
                key_credential: key_credential.is_some(),
                ca,
                crl,
                cert,
                remotes: std::iter::once(remote.as_str())
                    .chain(backup_remotes.iter().map(String::as_str))
                    .collect(),
            },
        }
    }

    pub fn plan(&self) -> String {
        match self {
            Self::Serve {
                listen,
                target,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                max_streams,
                key,
                key_credential,
                engine,
                ..
            } => format!(
                "Mode: serve\nDirection: {}\nListen: {listen}\nFixed destination: {target}\nLocal identity: {local_id}\nExpected peer: {peer_id}\nTunnel: {tunnel_id}\nMax streams: {max_streams}\nPrivate key source: {}\nSecurity: {}\nHost changes: none",
                direction.as_str(),
                key_source_description(*engine, key.as_ref(), key_credential.as_deref()),
                security_description(*engine)
            ),
            Self::Forward {
                listen,
                remote,
                server_name,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                max_streams,
                key,
                key_credential,
                engine,
                ..
            } => format!(
                "Mode: forward\nDirection: {}\nLocal listener: {listen}\nRemote peer: {remote}\n{}Local identity: {local_id}\nExpected peer: {peer_id}\nTunnel: {tunnel_id}\nMax streams: {max_streams}\nPrivate key source: {}\nSecurity: {}\nHost changes: none",
                direction.as_str(),
                // Noise has no certificates and no server name: leave the line out, not blank.
                if *engine == EngineKind::NoiseTcp || server_name.is_empty() {
                    String::new()
                } else {
                    format!("TLS server name: {server_name}\n")
                },
                key_source_description(*engine, key.as_ref(), key_credential.as_deref()),
                security_description(*engine)
            ),
        }
    }

    /// The configured policy intent (ADR-0031 decision 16, ADR-0047 decision 2). The status reader
    /// reports it as *configured*; only published running evidence may be called running.
    pub fn policy_settings(&self) -> &PolicySettings {
        let (Self::Serve { policy, .. } | Self::Forward { policy, .. }) = self;
        policy
    }

    pub fn engine_name(&self) -> &'static str {
        let (Self::Serve { engine, .. } | Self::Forward { engine, .. }) = self;
        engine.as_str()
    }

    /// `direct` or `reverse`, as configured.
    pub fn direction_name(&self) -> &'static str {
        let (Self::Serve { direction, .. } | Self::Forward { direction, .. }) = self;
        direction.as_str()
    }

    /// `(crl, cert)` paths when the engine is TLS (they are empty for noise-tcp).
    pub fn tls_files(&self) -> Option<(&Path, &Path)> {
        match self {
            Self::Serve {
                engine: EngineKind::TcpTls,
                crl,
                cert,
                ..
            }
            | Self::Forward {
                engine: EngineKind::TcpTls,
                crl,
                cert,
                ..
            } => Some((crl, cert)),
            _ => None,
        }
    }

    /// `(local_id, peer_id, tunnel_id)`: node identities, not secrets.
    pub fn ids(&self) -> (&str, &str, &str) {
        match self {
            Self::Serve {
                local_id,
                peer_id,
                tunnel_id,
                ..
            }
            | Self::Forward {
                local_id,
                peer_id,
                tunnel_id,
                ..
            } => (local_id, peer_id, tunnel_id),
        }
    }

    /// The peer's tunnel socket when this node dials (`forward`); `None` when the peer dials in.
    pub fn remote(&self) -> Option<&str> {
        match self {
            Self::Serve { .. } => None,
            Self::Forward { remote, .. } => Some(remote),
        }
    }

    /// Whether this node's configuration asks for the datagram plane (ADR-0046). The agent reads
    /// it to tell "no UDP configured" apart from "UDP configured, unit says nothing".
    pub fn udp_configured(&self) -> bool {
        match self {
            Self::Serve { udp, .. } | Self::Forward { udp, .. } => udp.is_some(),
        }
    }

    pub fn listen_addr(&self) -> &str {
        match self {
            Self::Serve { listen, .. } | Self::Forward { listen, .. } => listen,
        }
    }

    pub fn support_report(&self) -> serde_json::Value {
        let (
            mode,
            local_id,
            peer_id,
            tunnel_id,
            direction,
            peer_fingerprint,
            max_streams,
            ca,
            cert,
            key_credential,
        ) = match self {
            Self::Serve {
                local_id,
                peer_id,
                tunnel_id,
                direction,
                peer_fingerprint,
                max_streams,
                ca,
                cert,
                key_credential,
                ..
            } => (
                "serve",
                local_id,
                peer_id,
                tunnel_id,
                direction,
                peer_fingerprint,
                max_streams,
                ca,
                cert,
                key_credential,
            ),
            Self::Forward {
                local_id,
                peer_id,
                tunnel_id,
                direction,
                peer_fingerprint,
                max_streams,
                ca,
                cert,
                key_credential,
                ..
            } => (
                "forward",
                local_id,
                peer_id,
                tunnel_id,
                direction,
                peer_fingerprint,
                max_streams,
                ca,
                cert,
                key_credential,
            ),
        };
        serde_json::json!({
            "application": "baft-tunnel",
            "version": env!("CARGO_PKG_VERSION"),
            "runtime": {
                "os": std::env::consts::OS,
                "architecture": std::env::consts::ARCH
            },
            "configuration": {
                "mode": mode,
                "local_identity": local_id,
                "peer_identity": peer_id,
                "tunnel_id": tunnel_id,
                "direction": direction,
                "max_streams": max_streams,
                "protocol_version": self.protocol_version(),
                "peer_certificate_pin_configured": !peer_fingerprint.is_empty(),
                "ca_file_present": ca.is_file(),
                "certificate_file_present": cert.is_file(),
                "private_key_source": if key_credential.is_some() { "systemd-credential" } else { "file" },
                "private_key_credential_id": key_credential
            },
            "crl": {
                "seconds_until_expiry": tls::crl_seconds_remaining(self.crl_path()).ok(),
                "expiry_known": tls::crl_seconds_remaining(self.crl_path()).is_ok()
            },
            "security": {
                "tls_version": "1.3",
                "mutual_certificate_authentication": true,
                "private_key_contents_included": false,
                "certificate_contents_included": false,
                "network_endpoints_included": false
            },
            "environment": {
                "host_settings_modified": false,
                "network_probe_performed": false,
                "real_host_lab": "NOT_RUN"
            }
        })
    }

    pub async fn apply(self) -> Result<()> {
        if self.engine() == EngineKind::Baft {
            return crate::baft_engine::run(self).await;
        }
        match self {
            Self::Serve {
                listen,
                target,
                ingress,
                allow_non_loopback_ingress: _,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key,
                key_credential,
                engine,
                noise_peer_public,
                max_streams,
                baft: _,
                policy,
                udp,
            } => {
                let key = private_key_path(key.as_deref(), key_credential.as_deref())?;
                let noise = noise_settings(engine, &key, noise_peer_public);
                let udp_plane = spawn_udp_serve_plane(
                    udp.as_ref(),
                    noise.as_ref(),
                    &tunnel_id,
                    &local_id,
                    &peer_id,
                    direction,
                    protocol_version,
                    &peer_fingerprint,
                    &cert,
                    &key,
                    &ca,
                    &crl,
                );
                let result = tunnel::serve_versioned(
                    ServerOptions {
                        ingress: (!ingress.is_empty()).then_some(ingress),
                        listen,
                        target,
                        local_id,
                        peer_id,
                        tunnel_id,
                        direction,
                        peer_fingerprint,
                        ca,
                        crl,
                        cert,
                        key,
                        noise,
                        max_streams,
                        profile: policy.profile,
                        adaptive: policy.adaptive,
                    },
                    protocol_version,
                )
                .await;
                stop_udp_plane(udp_plane);
                result
            }
            Self::Forward {
                listen,
                target,
                remote,
                server_name,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key,
                key_credential,
                engine,
                noise_peer_public,
                max_streams,
                allow_non_loopback_listen: _,
                baft: _,
                backup_remotes,
                session_rotate_secs,
                policy,
                udp,
            } => {
                let key = private_key_path(key.as_deref(), key_credential.as_deref())?;
                let noise = noise_settings(engine, &key, noise_peer_public);
                let udp_plane = spawn_udp_forward_plane(
                    udp.as_ref(),
                    noise.as_ref(),
                    &tunnel_id,
                    &local_id,
                    &peer_id,
                    &server_name,
                    &remote,
                    direction,
                    protocol_version,
                    &peer_fingerprint,
                    &cert,
                    &key,
                    &ca,
                    &crl,
                );
                let result = tunnel::forward_versioned(
                    ForwardOptions {
                        target: (!target.is_empty()).then_some(target),
                        listen,
                        remote,
                        server_name,
                        local_id,
                        peer_id,
                        tunnel_id,
                        direction,
                        peer_fingerprint,
                        ca,
                        crl,
                        cert,
                        key,
                        noise,
                        max_streams,
                        profile: policy.profile,
                        adaptive: policy.adaptive,
                        backup_remotes,
                        session_rotate: (session_rotate_secs > 0)
                            .then(|| std::time::Duration::from_secs(session_rotate_secs)),
                    },
                    protocol_version,
                )
                .await;
                stop_udp_plane(udp_plane);
                result
            }
        }
    }
}

/// A running datagram plane: the shutdown signal the TCP tunnel owns, and its task.
type UdpPlaneTask = Option<(
    tokio::sync::watch::Sender<bool>,
    tokio::task::JoinHandle<()>,
)>;

/// Stop the datagram plane when the TCP carrier ends, so a tunnel is up or down as one unit.
fn stop_udp_plane(plane: UdpPlaneTask) {
    if let Some((shutdown, handle)) = plane {
        let _ = shutdown.send(true);
        handle.abort();
    }
}

#[cfg(feature = "udp-carrier")]
#[allow(clippy::too_many_arguments)]
fn spawn_udp_serve_plane(
    udp: Option<&UdpSettings>,
    noise: Option<&crate::engine::NoiseSettings>,
    tunnel_id: &str,
    local_id: &str,
    peer_id: &str,
    direction: ConnectionDirection,
    protocol_version: u16,
    peer_fingerprint: &str,
    cert: &std::path::Path,
    key: &std::path::Path,
    ca: &std::path::Path,
    crl: &std::path::Path,
) -> UdpPlaneTask {
    let udp = udp?;
    if noise.is_some() {
        return None;
    }
    let listen = parse_socket(&udp.listen, "udp.listen").ok()?;
    let target = parse_socket(&udp.target, "udp.target").ok()?;
    let (shutdown, shutdown_rx) = tokio::sync::watch::channel(false);
    let params = crate::udp_relay::ServeParams {
        listen,
        target,
        tunnel_id: tunnel_id.to_string(),
        local_id: local_id.to_string(),
        peer_id: peer_id.to_string(),
        reverse: direction == ConnectionDirection::Reverse,
        protocol_version,
        peer_fingerprint: peer_fingerprint.to_string(),
        cert: cert.to_path_buf(),
        key: key.to_path_buf(),
        ca: ca.to_path_buf(),
        crl: Some(crl.to_path_buf()),
        flow_idle: crate::udp_relay::FLOW_IDLE,
        shutdown: shutdown_rx,
    };
    Some((
        shutdown,
        tokio::spawn(async move {
            if let Err(error) = crate::udp_relay::serve(params).await {
                eprintln!("udp carrier: serve plane stopped: {error:#}");
            }
        }),
    ))
}

#[cfg(not(feature = "udp-carrier"))]
#[allow(clippy::too_many_arguments)]
fn spawn_udp_serve_plane(
    _udp: Option<&UdpSettings>,
    _noise: Option<&crate::engine::NoiseSettings>,
    _tunnel_id: &str,
    _local_id: &str,
    _peer_id: &str,
    _direction: ConnectionDirection,
    _protocol_version: u16,
    _peer_fingerprint: &str,
    _cert: &std::path::Path,
    _key: &std::path::Path,
    _ca: &std::path::Path,
    _crl: &std::path::Path,
) -> UdpPlaneTask {
    None
}

#[cfg(feature = "udp-carrier")]
#[allow(clippy::too_many_arguments)]
fn spawn_udp_forward_plane(
    udp: Option<&UdpSettings>,
    noise: Option<&crate::engine::NoiseSettings>,
    tunnel_id: &str,
    local_id: &str,
    peer_id: &str,
    server_name: &str,
    _remote: &str,
    direction: ConnectionDirection,
    protocol_version: u16,
    peer_fingerprint: &str,
    cert: &std::path::Path,
    key: &std::path::Path,
    ca: &std::path::Path,
    crl: &std::path::Path,
) -> UdpPlaneTask {
    let udp = udp?;
    if noise.is_some() {
        return None;
    }
    let listen = parse_socket(&udp.listen, "udp.listen").ok()?;
    let remote = parse_socket(&udp.remote, "udp.remote").ok()?;
    // The datagram plane authenticates the peer with the same certificate the TCP carrier dials
    // with, so its server name comes from the same field (required for Direct tunnels).
    let server_name = server_name.to_string();
    let (shutdown, shutdown_rx) = tokio::sync::watch::channel(false);
    let params = crate::udp_relay::ForwardParams {
        listen,
        remote,
        server_name,
        tunnel_id: tunnel_id.to_string(),
        peer_id: peer_id.to_string(),
        local_id: local_id.to_string(),
        reverse: direction == ConnectionDirection::Reverse,
        protocol_version,
        peer_fingerprint: peer_fingerprint.to_string(),
        cert: cert.to_path_buf(),
        key: key.to_path_buf(),
        ca: ca.to_path_buf(),
        crl: Some(crl.to_path_buf()),
        flow_idle: crate::udp_relay::FLOW_IDLE,
        shutdown: shutdown_rx,
    };
    Some((
        shutdown,
        tokio::spawn(async move {
            if let Err(error) = crate::udp_relay::forward(params).await {
                eprintln!("udp carrier: forward plane stopped: {error:#}");
            }
        }),
    ))
}

#[cfg(not(feature = "udp-carrier"))]
#[allow(clippy::too_many_arguments)]
fn spawn_udp_forward_plane(
    _udp: Option<&UdpSettings>,
    _noise: Option<&crate::engine::NoiseSettings>,
    _tunnel_id: &str,
    _local_id: &str,
    _peer_id: &str,
    _server_name: &str,
    _remote: &str,
    _direction: ConnectionDirection,
    _protocol_version: u16,
    _peer_fingerprint: &str,
    _cert: &std::path::Path,
    _key: &std::path::Path,
    _ca: &std::path::Path,
    _crl: &std::path::Path,
) -> UdpPlaneTask {
    None
}

fn udp_compiled() -> bool {
    cfg!(feature = "udp-carrier")
}

/// ADR-0046 decisions 8 and 11: the datagram plane is Preview and opt-in, and its rules are checked
/// before anything binds. Absent `udp` changes nothing at all.
fn validate_udp_plane(
    udp: &Option<UdpSettings>,
    direction: ConnectionDirection,
    engine: EngineKind,
) -> Result<()> {
    let Some(_udp) = udp else { return Ok(()) };
    if !udp_compiled() {
        bail!(
            "udp is configured but this build was compiled without the `udp-carrier` feature; rebuild with --features udp-carrier (ADR-0046 decision 8)"
        );
    }
    if engine != EngineKind::TcpTls {
        bail!(
            "udp applies to the tcp-tls engine only: the datagram plane authenticates with the tunnel's certificate identity (CA, CRL and pinned fingerprint)"
        );
    }
    // ADR-0058: Reverse mode is now permitted. The socket ownership split is the same as Direct:
    // serve side (public node) owns the QUIC endpoint + target, forward side (service node)
    // owns the user-facing socket + remote. The reverse flag is carried in the control hello
    // and verified by both sides (udp_relay: hello.reverse == params.reverse).
    // Mode-specific field validation (listen/target vs listen/remote) is handled by
    // validate_udp_serve and validate_udp_forward respectively, which already enforce
    // "no target socket on the service side" and "no remote on the serve side".
    let _ = direction;
    Ok(())
}

fn validate_udp_serve(
    udp: &Option<UdpSettings>,
    direction: ConnectionDirection,
    engine: EngineKind,
) -> Result<()> {
    validate_udp_plane(udp, direction, engine)?;
    let Some(udp) = udp else { return Ok(()) };
    if udp.listen.is_empty() || udp.target.is_empty() {
        bail!("udp.listen and udp.target are both required in serve mode");
    }
    if !udp.remote.is_empty() {
        bail!(
            "udp.remote belongs to forward mode; a serving node names its destination with udp.target"
        );
    }
    let listen = parse_socket(&udp.listen, "udp.listen")?;
    let target = parse_socket(&udp.target, "udp.target")?;
    if listen == target {
        bail!("udp.listen and udp.target must differ");
    }
    validate_target(target)?;
    Ok(())
}

fn validate_udp_forward(
    udp: &Option<UdpSettings>,
    direction: ConnectionDirection,
    engine: EngineKind,
    allow_non_loopback_listen: bool,
) -> Result<()> {
    validate_udp_plane(udp, direction, engine)?;
    let Some(udp) = udp else { return Ok(()) };
    if udp.listen.is_empty() || udp.remote.is_empty() {
        bail!("udp.listen and udp.remote are both required in forward mode");
    }
    if !udp.target.is_empty() {
        bail!("udp.target belongs to serve mode; a forwarding node names its peer with udp.remote");
    }
    let listen = parse_socket(&udp.listen, "udp.listen")?;
    let remote = parse_socket(&udp.remote, "udp.remote")?;
    if listen == remote {
        bail!("udp.listen and udp.remote must differ");
    }
    validate_forward_listen(listen, allow_non_loopback_listen)?;
    validate_target(remote)?;
    Ok(())
}

/// ADR-0031 decision 17: profiles are realised on the Rust engines' Yamux sessions. The baft
/// engine host (ADR-0019) keeps its previous behaviour, so a profile there is refused rather than
/// silently ignored.
fn validate_policy(policy: &PolicySettings, engine: EngineKind) -> Result<()> {
    if policy.profile.is_some() && !matches!(engine, EngineKind::TcpTls | EngineKind::NoiseTcp) {
        bail!(
            "policy.profile applies to tcp-tls and noise-tcp tunnels only; the baft engine is out of scope (ADR-0031 decision 17)"
        );
    }
    Ok(())
}

/// ADR-0049: session rotation applies to the Direct forward dialer only and stays inside a sane range.
fn validate_session_rotate(
    secs: u64,
    direction: ConnectionDirection,
    engine: EngineKind,
) -> Result<()> {
    if secs == 0 {
        return Ok(());
    }
    if !(5..=3600).contains(&secs) {
        bail!("session_rotate_secs must be 0 (off) or between 5 and 3600");
    }
    if direction != ConnectionDirection::Direct {
        bail!("session_rotate_secs applies to Direct tunnels only");
    }
    if engine == EngineKind::Baft {
        bail!("session_rotate_secs is not supported by the baft engine");
    }
    Ok(())
}

/// ADR-0039: alternate addresses of the same peer. Identity never changes per link, so the
/// pinned fingerprint and CA already bind every address; a different server fails TLS.
fn validate_backup_remotes(remote: &str, backups: &[String], engine: EngineKind) -> Result<()> {
    if backups.is_empty() {
        return Ok(());
    }
    if engine == EngineKind::Baft {
        bail!("backup_remotes is not supported by the baft engine");
    }
    if backups.len() >= crate::link_policy::MAX_LINKS {
        bail!(
            "at most {} backup_remotes are allowed",
            crate::link_policy::MAX_LINKS - 1
        );
    }
    let mut seen = vec![parse_socket(remote, "remote")?];
    for backup in backups {
        let address = parse_socket(backup, "backup_remotes")?;
        validate_target(address)?;
        if seen.contains(&address) {
            bail!("backup_remotes must not repeat remote or each other");
        }
        seen.push(address);
    }
    Ok(())
}

fn noise_settings(
    engine: EngineKind,
    key: &Path,
    peer_public: Option<String>,
) -> Option<NoiseSettings> {
    match (engine, peer_public) {
        (EngineKind::NoiseTcp, Some(peer_public)) => Some(NoiseSettings {
            private_key: key.to_path_buf(),
            peer_public,
        }),
        _ => None,
    }
}

pub(crate) fn private_key_path(key: Option<&Path>, credential_id: Option<&str>) -> Result<PathBuf> {
    match (key, credential_id) {
        (Some(path), None) => Ok(path.to_path_buf()),
        (None, Some(identifier)) => crate::key_custody::systemd_credential_path(identifier),
        (Some(_), Some(_)) => bail!("configure exactly one of key or key_credential"),
        (None, None) => bail!("configure exactly one of key or key_credential"),
    }
}

fn validate_baft(
    paths: &[&PathBuf],
    peer_fingerprint: &str,
    is_dialer: bool,
    noise_peer_public: Option<&str>,
    baft: Option<&BaftSettings>,
) -> Result<()> {
    require_tls_paths(paths)?;
    reject_noise_fields(noise_peer_public)?;
    if !peer_fingerprint.is_empty() {
        if !is_dialer {
            bail!(
                "peer_fingerprint is not used by a baft listener (it admits clients by CA, identity allowlist and revocation)"
            );
        }
        if peer_fingerprint.contains(',') {
            bail!(
                "the baft engine pins exactly one listener certificate; a rollover list is not supported"
            );
        }
        validate_fingerprint(peer_fingerprint)?;
    }
    let settings = baft.context("engine baft requires a baft {binary, sha256} section")?;
    if !settings.binary.is_absolute() {
        bail!("baft.binary must be an absolute path");
    }
    if settings.store.as_ref().is_some_and(|s| !s.is_absolute()) {
        bail!("baft.store must be an absolute path");
    }
    if settings.sha256.len() != 64 || !settings.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("baft.sha256 must be a 64-digit hexadecimal SHA-256");
    }
    Ok(())
}

fn security_description(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::TcpTls => "TLS 1.3 + mutual certificate auth + SHA-256 peer pin",
        EngineKind::NoiseTcp => {
            "Noise IK (X25519/ChaChaPoly/BLAKE2s) + pinned peer static key, no certificates"
        }
        EngineKind::Baft => {
            "BAFT/1 over HTTP/2 + TLS 1.3 mutual auth + URI identity allowlist + revocation on both sides + optional single listener certificate pin, separate Go process"
        }
    }
}

fn key_source_description(
    engine: EngineKind,
    key: Option<&PathBuf>,
    credential_id: Option<&str>,
) -> String {
    match (key, credential_id) {
        // `setup init` writes the Noise static key itself (mode 0600, service user only);
        // that is the supported path for noise-tcp, not a LAB shortcut.
        (Some(_), None) if engine == EngineKind::NoiseTcp => {
            "Noise static key file (mode 0600, readable by the service only)".to_owned()
        }
        (Some(_), None) => "filesystem (LAB compatibility)".to_owned(),
        (None, Some(identifier)) => format!("systemd credential ({identifier})"),
        _ => "invalid (configure exactly one source)".to_owned(),
    }
}

pub fn load(path: &Path) -> Result<RuntimeConfig> {
    let file = File::open(path).with_context(|| format!("open config file {}", path.display()))?;
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("parse JSON config {}", path.display()))
}

fn parse_socket(value: &str, field: &str) -> Result<SocketAddr> {
    value
        .parse()
        .with_context(|| format!("{field} must be an IP:port socket address"))
}

fn validate_forward_listen(address: SocketAddr, allow_non_loopback: bool) -> Result<()> {
    if address.port() == 0 {
        bail!("listen must have a non-zero port");
    }
    if !address.ip().is_loopback() && !allow_non_loopback {
        bail!(
            "forward listen address must be loopback; unauthenticated clients could use the tunnel. Set allow_non_loopback_listen (--allow-non-loopback-listen) to accept this risk"
        );
    }
    Ok(())
}

fn validate_target(address: SocketAddr) -> Result<()> {
    if address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast() {
        bail!("target must be a specific unicast IP address with a non-zero port");
    }
    Ok(())
}

fn require_tls_paths(paths: &[&PathBuf]) -> Result<()> {
    if paths.iter().any(|path| path.as_os_str().is_empty()) {
        bail!("engine tcp-tls requires ca, crl and cert");
    }
    Ok(())
}

fn reject_noise_fields(noise_peer_public: Option<&str>) -> Result<()> {
    if noise_peer_public.is_some() {
        bail!("noise_peer_public is only valid with engine noise-tcp");
    }
    Ok(())
}

/// Fail closed on ambiguous configuration: a Noise tunnel must not also carry TLS material.
fn validate_noise(
    tls_paths: &[&PathBuf],
    peer_fingerprint: &str,
    key_path: Option<&Path>,
    noise_peer_public: Option<&str>,
) -> Result<()> {
    if tls_paths.iter().any(|path| !path.as_os_str().is_empty()) || !peer_fingerprint.is_empty() {
        bail!("ca, crl, cert and peer_fingerprint must be omitted with engine noise-tcp");
    }
    let peer = noise_peer_public.context("engine noise-tcp requires noise_peer_public")?;
    let Some(key_path) = key_path else {
        return Ok(());
    };
    crate::engine::NoiseSettings {
        private_key: key_path.to_path_buf(),
        peer_public: peer.to_owned(),
    }
    .validate()
}

fn validate_protocol_version(version: u16, engine: EngineKind) -> Result<()> {
    if ![PROTOCOL_V1, PROTOCOL_V2, PROTOCOL_V3].contains(&version) {
        bail!("protocol_version must be 1, 2 or 3");
    }
    // ADR-0040 Preview: stream resume runs on the Rust tcp-tls engine only.
    if version == PROTOCOL_V3 && engine != EngineKind::TcpTls {
        bail!("protocol v3 (stream resume Preview) requires the tcp-tls engine");
    }
    if version == PROTOCOL_V2 && engine == EngineKind::Baft {
        bail!("protocol v2 is not supported by the external BAFT engine");
    }
    Ok(())
}

fn validate_common(local: &str, peer: &str, tunnel: &str, streams: usize) -> Result<()> {
    validate_identity(local)?;
    validate_identity(peer)?;
    validate_identity(tunnel)?;
    if local == peer {
        bail!("local and peer identities must differ");
    }
    if !(1..=8).contains(&streams) {
        bail!("max_streams must be between 1 and 8");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_stream_count_is_bounded() {
        assert!(validate_common("node-a", "node-b", "tunnel", 1).is_ok());
        assert!(validate_common("node-a", "node-b", "tunnel", 8).is_ok());
        assert!(validate_common("node-a", "node-b", "tunnel", 9).is_err());
    }

    #[test]
    fn config_rejects_unknown_fields_and_defaults_stream_limit() {
        let valid = r#"{
            "mode":"serve","direction":"direct","listen":"127.0.0.1:9443","target":"127.0.0.1:8080",
            "local_id":"abroad","peer_id":"iran","tunnel_id":"demo",
            "peer_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "ca":"ca.pem","crl":"ca.crl","cert":"server.pem","key":"server-key.pem"
        }"#;
        let parsed: RuntimeConfig = serde_json::from_str(valid).unwrap();
        match parsed {
            RuntimeConfig::Serve { max_streams, .. } => assert_eq!(max_streams, 8),
            RuntimeConfig::Forward { .. } => panic!("expected serve config"),
        }
        let with_unknown = valid.replace(
            "\"mode\":\"serve\"",
            "\"mode\":\"serve\",\"unexpected\":true",
        );
        assert!(serde_json::from_str::<RuntimeConfig>(&with_unknown).is_err());
        let without_direction = valid.replace("\"direction\":\"direct\",", "");
        assert!(serde_json::from_str::<RuntimeConfig>(&without_direction).is_err());
        // A missing CRL must still fail closed for the TLS engine (at validation).
        let without_crl = valid.replace("\"crl\":\"ca.crl\",", "");
        let parsed: RuntimeConfig = serde_json::from_str(&without_crl).unwrap();
        assert!(parsed.validate().is_err());
    }

    #[test]
    fn protocol_generation_defaults_to_v1_and_v2_is_explicit_and_bounded() {
        let valid = r#"{
            "mode":"serve","direction":"direct","listen":"127.0.0.1:9443","target":"127.0.0.1:8080",
            "local_id":"abroad","peer_id":"iran","tunnel_id":"demo",
            "peer_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "ca":"ca.pem","crl":"ca.crl","cert":"server.pem","key":"server-key.pem"
        }"#;
        let v1: RuntimeConfig = serde_json::from_str(valid).unwrap();
        assert_eq!(v1.protocol_version(), PROTOCOL_V1);
        let v2_json = valid.replace(
            "\"mode\":\"serve\"",
            "\"mode\":\"serve\",\"protocol_version\":2",
        );
        let v2: RuntimeConfig = serde_json::from_str(&v2_json).unwrap();
        assert_eq!(v2.protocol_version(), PROTOCOL_V2);
        assert!(validate_protocol_version(4, EngineKind::TcpTls).is_err());
        assert!(validate_protocol_version(PROTOCOL_V2, EngineKind::Baft).is_err());
        // v3 (resume Preview) is selectable on tcp-tls only, never by default.
        assert!(validate_protocol_version(PROTOCOL_V3, EngineKind::TcpTls).is_ok());
        assert!(validate_protocol_version(PROTOCOL_V3, EngineKind::NoiseTcp).is_err());
        assert!(validate_protocol_version(PROTOCOL_V3, EngineKind::Baft).is_err());
    }

    #[test]
    fn reverse_config_assigns_ingress_and_target_to_the_right_node() {
        let dir = std::env::temp_dir().join(format!("baft-rev-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("k.noise");
        let _ = std::fs::remove_file(&key);
        let public = crate::engine::write_noise_keypair(&key).unwrap();
        let cfg = |mode: &str, fields: &str| {
            let text = format!(
                r#"{{"mode":"{mode}","engine":"noise-tcp","direction":"reverse",{fields},"local_id":"abroad","peer_id":"iran","tunnel_id":"demo","key":"{}","noise_peer_public":"{public}"}}"#,
                key.display()
            );
            serde_json::from_str::<RuntimeConfig>(&text)
                .unwrap()
                .validate()
        };
        let remote = r#""remote":"203.0.113.7:9443""#;
        // Public node: tunnel listener plus ingress, no target.
        cfg(
            "serve",
            r#""listen":"0.0.0.0:9443","ingress":"127.0.0.1:8080""#,
        )
        .unwrap();
        assert!(cfg("serve", r#""listen":"0.0.0.0:9443""#).is_err());
        assert!(
            cfg(
                "serve",
                r#""listen":"0.0.0.0:9443","ingress":"127.0.0.1:8080","target":"127.0.0.1:1""#
            )
            .is_err()
        );
        assert!(
            cfg(
                "serve",
                r#""listen":"0.0.0.0:9443","ingress":"0.0.0.0:8080""#
            )
            .is_err()
        );
        // Service node: dials out and relays to the local service, no listener.
        cfg("forward", &format!(r#""target":"127.0.0.1:8080",{remote}"#)).unwrap();
        assert!(cfg("forward", remote).is_err());
        assert!(
            cfg(
                "forward",
                &format!(r#""listen":"127.0.0.1:8080","target":"127.0.0.1:8080",{remote}"#)
            )
            .is_err()
        );
        // Direct keeps rejecting the reverse-only fields.
        let direct = format!(
            r#"{{"mode":"serve","engine":"noise-tcp","direction":"direct","listen":"0.0.0.0:9443","target":"127.0.0.1:8080","ingress":"127.0.0.1:9","local_id":"abroad","peer_id":"iran","tunnel_id":"demo","key":"{}","noise_peer_public":"{public}"}}"#,
            key.display()
        );
        assert!(
            serde_json::from_str::<RuntimeConfig>(&direct)
                .unwrap()
                .validate()
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn noise_engine_config_is_strict_about_ambiguous_material() {
        let dir = std::env::temp_dir().join(format!("baft-noise-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("k.noise");
        let _ = std::fs::remove_file(&key);
        let public = crate::engine::write_noise_keypair(&key).unwrap();
        let base = |extra: &str| {
            format!(
                r#"{{"mode":"serve","engine":"noise-tcp","direction":"direct","listen":"127.0.0.1:9443","target":"127.0.0.1:8080","local_id":"abroad","peer_id":"iran","tunnel_id":"demo","key":"{}"{extra}}}"#,
                key.display()
            )
        };
        let ok = base(&format!(r#","noise_peer_public":"{public}""#));
        serde_json::from_str::<RuntimeConfig>(&ok)
            .unwrap()
            .validate()
            .unwrap();
        // Missing peer key, TLS material mixed in, bad key length: all rejected.
        assert!(
            serde_json::from_str::<RuntimeConfig>(&base(""))
                .unwrap()
                .validate()
                .is_err()
        );
        let mixed = base(&format!(r#","noise_peer_public":"{public}","ca":"ca.pem""#));
        assert!(
            serde_json::from_str::<RuntimeConfig>(&mixed)
                .unwrap()
                .validate()
                .is_err()
        );
        let short = base(r#","noise_peer_public":"abcd""#);
        assert!(
            serde_json::from_str::<RuntimeConfig>(&short)
                .unwrap()
                .validate()
                .is_err()
        );
        // The TLS engine must not accept a stray Noise key.
        let stray = ok.replace("noise-tcp", "tcp-tls");
        assert!(
            serde_json::from_str::<RuntimeConfig>(&stray)
                .unwrap()
                .validate()
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn config_parse_and_validate_never_panic_on_mutated_input() {
        let valid = r#"{
            "mode":"serve","direction":"direct","listen":"127.0.0.1:9443","target":"127.0.0.1:8080",
            "local_id":"abroad","peer_id":"iran","tunnel_id":"demo",
            "peer_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "ca":"ca.pem","crl":"ca.crl","cert":"server.pem","key":"server-key.pem"
        }"#;
        let mut state = 0x1234_5678_9abc_def1_u64;
        for _case in 0..2048 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let mut bytes = valid.as_bytes().to_vec();
            for i in 0..(1 + (state as usize) % 4) {
                let pos = ((state >> (7 * i)) as usize) % bytes.len();
                match (state >> 5) % 3 {
                    0 => bytes[pos] = (state >> (2 * i)) as u8,
                    1 => {
                        bytes.remove(pos);
                    }
                    _ => bytes.insert(pos, (state >> i) as u8),
                }
            }
            if let Ok(text) = std::str::from_utf8(&bytes)
                && let Ok(config) = serde_json::from_str::<RuntimeConfig>(text)
            {
                let _ = config.validate();
            }
        }
    }

    #[test]
    fn support_report_redacts_paths_fingerprints_and_network_endpoints() {
        let config: RuntimeConfig = serde_json::from_str(
            r#"{
                "mode":"serve","direction":"direct","listen":"198.51.100.10:9443","target":"10.0.0.8:8080",
                "local_id":"abroad","peer_id":"iran","tunnel_id":"private-tunnel",
                "peer_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "ca":"/secret/ca.pem","crl":"/secret/ca.crl","cert":"/secret/node.pem","key":"/secret/private-key.pem"
            }"#,
        ).unwrap();
        let report = config.support_report().to_string();
        assert!(report.contains("private-tunnel"));
        assert!(!report.contains("198.51.100.10"));
        assert!(!report.contains("10.0.0.8"));
        assert!(!report.contains("aaaaaaaaaaaaaaaa"));
        assert!(!report.contains("/secret/"));
        assert!(!report.contains("private-key.pem"));
    }

    #[test]
    fn key_source_requires_exactly_one_configured_source() {
        assert!(private_key_path(None, None).is_err());
        assert!(private_key_path(Some(Path::new("node.key")), Some("node-key")).is_err());
        assert_eq!(
            key_source_description(
                EngineKind::TcpTls,
                Some(&PathBuf::from("hidden/path")),
                None
            ),
            "filesystem (LAB compatibility)"
        );
        assert_eq!(
            key_source_description(
                EngineKind::NoiseTcp,
                Some(&PathBuf::from("hidden/path")),
                None
            ),
            "Noise static key file (mode 0600, readable by the service only)"
        );
        assert_eq!(
            key_source_description(EngineKind::TcpTls, None, Some("node-key")),
            "systemd credential (node-key)"
        );
    }

    #[test]
    fn config_accepts_systemd_credential_without_a_key_path() {
        let valid = r#"{
            "mode":"serve","direction":"direct","listen":"127.0.0.1:9443","target":"127.0.0.1:8080",
            "local_id":"abroad","peer_id":"iran","tunnel_id":"demo",
            "peer_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "ca":"ca.pem","crl":"ca.crl","cert":"server.pem","key_credential":"node-key"
        }"#;
        let parsed: RuntimeConfig = serde_json::from_str(valid).unwrap();
        assert!(parsed.plan().contains("systemd credential (node-key)"));
        let report = parsed.support_report();
        assert_eq!(
            report["configuration"]["private_key_source"],
            "systemd-credential"
        );
        assert_eq!(
            report["configuration"]["private_key_credential_id"],
            "node-key"
        );
        match parsed {
            RuntimeConfig::Serve {
                key,
                key_credential,
                ..
            } => {
                assert!(key.is_none());
                assert_eq!(key_credential.as_deref(), Some("node-key"));
            }
            RuntimeConfig::Forward { .. } => panic!("expected serve config"),
        }
    }

    #[test]
    fn target_must_be_specific_unicast() {
        assert!(validate_target("127.0.0.1:8080".parse().unwrap()).is_ok());
        assert!(validate_target("0.0.0.0:8080".parse().unwrap()).is_err());
        assert!(validate_target("224.0.0.1:8080".parse().unwrap()).is_err());
        assert!(validate_target("127.0.0.1:0".parse().unwrap()).is_err());
    }

    #[test]
    fn forward_listen_must_be_loopback_unless_explicitly_allowed() {
        let loopback: SocketAddr = "127.0.0.1:18080".parse().unwrap();
        let loopback6: SocketAddr = "[::1]:18080".parse().unwrap();
        let public: SocketAddr = "0.0.0.0:18080".parse().unwrap();
        assert!(validate_forward_listen(loopback, false).is_ok());
        assert!(validate_forward_listen(loopback6, false).is_ok());
        assert!(validate_forward_listen(public, false).is_err());
        assert!(validate_forward_listen(public, true).is_ok());
        assert!(validate_forward_listen("127.0.0.1:0".parse().unwrap(), true).is_err());
    }

    #[test]
    fn backup_remotes_are_bounded_unique_socket_addresses_and_not_for_baft() {
        let ok = vec!["127.0.0.2:7000".to_owned(), "127.0.0.3:7000".to_owned()];
        assert!(validate_backup_remotes("127.0.0.1:7000", &ok, EngineKind::TcpTls).is_ok());
        assert!(validate_backup_remotes("127.0.0.1:7000", &[], EngineKind::Baft).is_ok());
        assert!(validate_backup_remotes("127.0.0.1:7000", &ok, EngineKind::Baft).is_err());
        let dup = vec!["127.0.0.1:7000".to_owned()];
        assert!(validate_backup_remotes("127.0.0.1:7000", &dup, EngineKind::TcpTls).is_err());
        let repeated = vec!["127.0.0.2:7000".to_owned(), "127.0.0.2:7000".to_owned()];
        assert!(validate_backup_remotes("127.0.0.1:7000", &repeated, EngineKind::TcpTls).is_err());
        let bad = vec!["not-an-address".to_owned()];
        assert!(validate_backup_remotes("127.0.0.1:7000", &bad, EngineKind::TcpTls).is_err());
        let zero_port = vec!["127.0.0.2:0".to_owned()];
        assert!(validate_backup_remotes("127.0.0.1:7000", &zero_port, EngineKind::TcpTls).is_err());
        let too_many: Vec<String> = (2..=5).map(|n| format!("127.0.0.{n}:7000")).collect();
        assert!(validate_backup_remotes("127.0.0.1:7000", &too_many, EngineKind::TcpTls).is_err());
    }

    #[test]
    fn session_rotate_is_off_or_in_range_and_direct_only() {
        use crate::authorization::ConnectionDirection::{Direct, Reverse};
        assert!(validate_session_rotate(0, Reverse, EngineKind::Baft).is_ok());
        assert!(validate_session_rotate(60, Direct, EngineKind::TcpTls).is_ok());
        assert!(validate_session_rotate(5, Direct, EngineKind::NoiseTcp).is_ok());
        assert!(validate_session_rotate(4, Direct, EngineKind::TcpTls).is_err());
        assert!(validate_session_rotate(3601, Direct, EngineKind::TcpTls).is_err());
        assert!(validate_session_rotate(60, Reverse, EngineKind::TcpTls).is_err());
        assert!(validate_session_rotate(60, Direct, EngineKind::Baft).is_err());
    }

    /// A complete Direct serve config, with `policy` appended verbatim.
    fn serve_json(policy: &str) -> String {
        let mut text = String::from(
            "{\"mode\":\"serve\",\"direction\":\"direct\",\"listen\":\"127.0.0.1:9443\",\"target\":\"127.0.0.1:8080\",\"local_id\":\"abroad\",\"peer_id\":\"iran\",\"tunnel_id\":\"demo\",\"peer_fingerprint\":\"",
        );
        text.push_str(&"a".repeat(64));
        text.push_str(
            "\",\"ca\":\"ca.pem\",\"crl\":\"ca.crl\",\"cert\":\"server.pem\",\"key\":\"server-key.pem\"",
        );
        text.push_str(policy);
        text.push('}');
        text
    }

    fn serve_policy(text: &str) -> PolicySettings {
        match serde_json::from_str::<RuntimeConfig>(text).expect("config parses") {
            RuntimeConfig::Serve { policy, .. } => policy,
            RuntimeConfig::Forward { .. } => panic!("expected a serve config"),
        }
    }

    #[test]
    fn policy_profile_is_read_from_the_tunnel_config() {
        let policy = serve_policy(&serve_json(r#","policy":{"profile":"trading/1"}"#));
        assert_eq!(policy.profile, Some(PolicyProfile::Trading));
    }

    #[test]
    fn a_tunnel_without_a_profile_keeps_the_identity_default() {
        assert_eq!(serve_policy(&serve_json("")).profile, None);
        assert_eq!(PolicySettings::default().profile, None);
        assert_eq!(PolicyProfile::default(), PolicyProfile::Balanced);
        assert!(
            !PolicySettings::default().adaptive,
            "adaptation is off by default"
        );
        assert!(!serve_policy(&serve_json("")).adaptive);
    }

    /// ADR-0056 decision 10: `policy.adaptive` is the tunnel's opt-in and it only ever opts in —
    /// parsing it does not enable the pack or supply a profile.
    #[test]
    fn adaptation_is_an_explicit_opt_in_that_supplies_nothing_else() {
        let policy = serve_policy(&serve_json(
            r#","policy":{"profile":"gaming/1","adaptive":true}"#,
        ));
        assert!(policy.adaptive);
        assert_eq!(policy.profile, Some(PolicyProfile::Gaming));
        let alone = serve_policy(&serve_json(r#","policy":{"adaptive":true}"#));
        assert!(alone.adaptive);
        assert_eq!(alone.profile, None, "adaptation never supplies a profile");
    }

    #[test]
    fn an_unsupported_profile_is_refused_with_the_accepted_values() {
        let text = serve_json(r#","policy":{"profile":"turbo/1"}"#);
        let error = serde_json::from_str::<RuntimeConfig>(&text)
            .expect_err("an unknown profile must not parse")
            .to_string();
        for accepted in crate::policy_profile::ACCEPTED_PROFILES {
            assert!(error.contains(accepted), "{error}");
        }
        let unknown_field = serve_json(r#","policy":{"mode":"turbo"}"#);
        assert!(serde_json::from_str::<RuntimeConfig>(&unknown_field).is_err());
    }

    #[test]
    fn a_profile_only_applies_to_the_rust_engines() {
        let policy = PolicySettings {
            profile: Some(PolicyProfile::Gaming),
            adaptive: false,
        };
        assert!(validate_policy(&policy, EngineKind::TcpTls).is_ok());
        assert!(validate_policy(&policy, EngineKind::NoiseTcp).is_ok());
        let error = validate_policy(&policy, EngineKind::Baft)
            .expect_err("the baft engine is out of scope")
            .to_string();
        assert!(error.contains("baft"), "{error}");
        assert!(validate_policy(&PolicySettings::default(), EngineKind::Baft).is_ok());
    }
    #[cfg(feature = "udp-carrier")]
    #[test]
    fn udp_reverse_mode_is_permitted_on_tcp_tls() {
        // ADR-0058: Reverse mode UDP validation must not refuse.
        let udp = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: String::new(),
        });
        assert!(validate_udp_plane(&udp, ConnectionDirection::Reverse, EngineKind::TcpTls).is_ok());
        // Forward side.
        let udp_fwd = Some(UdpSettings {
            listen: "127.0.0.1:9443".to_string(),
            target: String::new(),
            remote: "203.0.113.7:9443".to_string(),
        });
        assert!(
            validate_udp_plane(&udp_fwd, ConnectionDirection::Reverse, EngineKind::TcpTls).is_ok()
        );
    }

    #[cfg(feature = "udp-carrier")]
    #[test]
    fn udp_reverse_serve_validates_listen_and_target() {
        let udp = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: String::new(),
        });
        assert!(validate_udp_serve(&udp, ConnectionDirection::Reverse, EngineKind::TcpTls).is_ok());
        // Missing target rejected.
        let no_target = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: String::new(),
            remote: String::new(),
        });
        assert!(
            validate_udp_serve(&no_target, ConnectionDirection::Reverse, EngineKind::TcpTls)
                .is_err()
        );
        // Remote on serve side rejected (socket split).
        let with_remote = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: "203.0.113.7:9443".to_string(),
        });
        assert!(
            validate_udp_serve(
                &with_remote,
                ConnectionDirection::Reverse,
                EngineKind::TcpTls
            )
            .is_err()
        );
    }

    #[cfg(feature = "udp-carrier")]
    #[test]
    fn udp_reverse_forward_validates_listen_and_remote() {
        let udp = Some(UdpSettings {
            listen: "127.0.0.1:9443".to_string(),
            target: String::new(),
            remote: "203.0.113.7:9443".to_string(),
        });
        assert!(
            validate_udp_forward(&udp, ConnectionDirection::Reverse, EngineKind::TcpTls, true)
                .is_ok()
        );
        // Missing remote rejected.
        let no_remote = Some(UdpSettings {
            listen: "127.0.0.1:9443".to_string(),
            target: String::new(),
            remote: String::new(),
        });
        assert!(
            validate_udp_forward(
                &no_remote,
                ConnectionDirection::Reverse,
                EngineKind::TcpTls,
                true
            )
            .is_err()
        );
        // Target on forward side rejected (socket split: no target socket on service side).
        let with_target = Some(UdpSettings {
            listen: "127.0.0.1:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: "203.0.113.7:9443".to_string(),
        });
        assert!(
            validate_udp_forward(
                &with_target,
                ConnectionDirection::Reverse,
                EngineKind::TcpTls,
                true
            )
            .is_err()
        );
    }

    #[cfg(feature = "udp-carrier")]
    #[test]
    fn udp_reverse_requires_tcp_tls_engine() {
        let udp = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: String::new(),
        });
        assert!(
            validate_udp_plane(&udp, ConnectionDirection::Reverse, EngineKind::NoiseTcp).is_err()
        );
        assert!(validate_udp_plane(&udp, ConnectionDirection::Reverse, EngineKind::Baft).is_err());
    }

    #[cfg(feature = "udp-carrier")]
    #[test]
    fn udp_direct_mode_behavior_preserved() {
        // Direct mode still works as before.
        let udp = Some(UdpSettings {
            listen: "0.0.0.0:9443".to_string(),
            target: "127.0.0.1:8080".to_string(),
            remote: String::new(),
        });
        assert!(validate_udp_plane(&udp, ConnectionDirection::Direct, EngineKind::TcpTls).is_ok());
        assert!(validate_udp_serve(&udp, ConnectionDirection::Direct, EngineKind::TcpTls).is_ok());
        // None is always ok.
        assert!(
            validate_udp_plane(&None, ConnectionDirection::Reverse, EngineKind::TcpTls).is_ok()
        );
    }
}
