mod agent;
mod apply;
mod authorization;
#[allow(dead_code)] // the renderer API is used by tests and later phases (ADR-0019)
mod baft_engine;
mod capabilities;
mod config;
mod control_socket;
mod doctor;
mod engine;
mod engine_store;
mod fleet;
mod fleet_api;
mod fleet_ca;
mod fleet_enroll;
mod fleet_helper;
mod fleet_hub;
mod fleet_report;
mod fleet_run;
mod geoip;
mod handshake;
mod history_store;
mod integrity_probe;
pub mod key_custody;
mod link_policy;
mod noise;
mod observe;
mod pair_ca;
mod pair_flow;
mod pair_helper;
mod pair_proto;
mod pki_helper;
#[cfg(feature = "policy-pack")]
mod policy;
#[cfg(feature = "policy-pack")]
mod policy_adaptive;
#[cfg(test)]
mod policy_baseline;
mod policy_cli;
mod policy_profile;
#[cfg(feature = "policy-pack")]
mod policy_relay;
#[cfg(feature = "policy-pack")]
mod policy_sched;
mod policy_status;
mod probe_adapters;
mod probe_api;
mod probe_http;
mod resumable;
mod resume_core;
mod resume_registry;
mod resume_stream;
mod resume_tunnel;
mod resume_wire;
#[allow(dead_code)] // manifest API is consumed by packaging and the registry (ADR-0020)
mod runtime_host;
mod security_cli;
mod session_status;
mod systemd_units;
mod setup;
mod setup_helper;
mod target_guard;
mod tls;
mod transport_health;
mod tunnel;
mod tunnel_helper;
#[cfg(feature = "udp-carrier")]
#[allow(dead_code)] // Prototype surface: exercised by the gate-(c) test and fuzz target.
mod udp_carrier;
#[cfg(all(test, feature = "udp-carrier"))]
#[allow(dead_code)] // Gate-(d) harness: test-only, so no default build or test list changes.
mod udp_carrier_bench;
#[cfg(feature = "udp-carrier")]
mod udp_relay;

use anyhow::{Result, bail};
use authorization::ConnectionDirection;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "baft-tunnel",
    version,
    about = "Authenticated BAFT-TUNNEL TCP forwarding"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Accept authenticated peers and forward streams to one fixed destination.
    Serve {
        #[arg(long)]
        listen: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        local_id: String,
        #[arg(long)]
        peer_id: String,
        #[arg(long)]
        tunnel_id: String,
        #[arg(long, value_enum)]
        direction: ConnectionDirection,
        #[arg(long)]
        peer_fingerprint: String,
        #[arg(long)]
        ca: PathBuf,
        #[arg(long)]
        crl: PathBuf,
        #[arg(long)]
        cert: PathBuf,
        #[arg(long)]
        key: PathBuf,
        #[arg(long, default_value_t = 8)]
        max_streams: usize,
    },
    /// Listen locally and open authenticated multiplexed streams to a remote peer.
    Forward {
        #[arg(long)]
        listen: String,
        #[arg(long)]
        remote: String,
        #[arg(long)]
        server_name: String,
        #[arg(long)]
        local_id: String,
        #[arg(long)]
        peer_id: String,
        #[arg(long)]
        tunnel_id: String,
        #[arg(long, value_enum)]
        direction: ConnectionDirection,
        #[arg(long)]
        peer_fingerprint: String,
        #[arg(long)]
        ca: PathBuf,
        #[arg(long)]
        crl: PathBuf,
        #[arg(long)]
        cert: PathBuf,
        #[arg(long)]
        key: PathBuf,
        #[arg(long, default_value_t = 8)]
        max_streams: usize,
        /// Permit a non-loopback --listen address (unauthenticated local clients can then use the tunnel).
        #[arg(long)]
        allow_non_loopback_listen: bool,
    },
    /// Trust state of the local agent's engine, read-only: the certificate and CRL states the agent
    /// publishes on `GET /v1/security`, with the seconds it reports. Exits 0 healthy or warning,
    /// 1 when a state needs action now, 2 when the agent did not publish a state this build reads.
    Security {
        /// Local agent origin; must be loopback.
        #[arg(long, default_value = policy_cli::DEFAULT_AGENT)]
        agent: String,
        /// Agent token file (default: the installed agent's token).
        #[arg(long)]
        token_file: Option<PathBuf>,
        /// Machine-readable output: the agent's object plus this command's ranking.
        #[arg(long)]
        json: bool,
    },
    /// Read-only checks of one config file on this host (PASS/WARNING/FAIL/UNKNOWN).
    Doctor {
        #[arg(long)]
        config: PathBuf,
        /// Also try one TCP connect to each dialed remote (no data is sent).
        #[arg(long)]
        network: bool,
        /// Machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Validate or preview a JSON configuration without opening network listeners.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Start a validated JSON configuration; requires an explicit --confirm.
    Apply {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        confirm: bool,
    },
    /// Guided setup (slice S1: plan only; writes nothing and opens no sockets).
    Setup {
        #[command(subcommand)]
        command: SetupCommand,
    },
    /// Operator surface of the adaptive policy pack (ADR-0057): enable or disable the pack on the
    /// tunnel's unit, select one of the five versioned profiles, or reset to Balanced. A thin
    /// client of the local agent: it writes nothing itself and reports the agent's receipt.
    Policy {
        #[command(subcommand)]
        command: PolicyCommand,
    },
    /// Automatic pairing (ADR-0050): `offer` on the listening server prints a one-time code,
    /// `accept CODE` on the other server enrolls it. No file is copied between the servers.
    Pair {
        #[command(subcommand)]
        command: PairCommand,
    },
    /// Fleet (ADR-0051): root helper that signs fleet-node certificates for the panel.
    Fleet {
        #[command(subcommand)]
        command: FleetCommand,
    },
    /// Install, verify, upgrade and roll back pinned engine binaries (nothing is downloaded).
    Engine {
        #[command(subcommand)]
        command: EngineCommand,
    },
    /// Create a Noise static keypair: the private key is written to --out (mode 0600, never
    /// overwritten); the public key is printed for enrolment in the peer's config.
    NoiseKeygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// Print a redacted diagnostic bundle; never includes key material or network endpoints.
    SupportBundle {
        #[arg(long)]
        config: PathBuf,
    },
    /// Create a random API token file for the local agent (mode 0600, never overwritten).
    AgentToken {
        #[arg(long)]
        out: PathBuf,
    },
    /// Interactive menu (Persian/English) over the install, setup and service commands.
    /// Runs scripts/menu.sh installed next to the binary (PREFIX/lib/baft-tunnel).
    Menu {
        /// Passed to the menu, for example `--lang fa` or `--plain`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Run the local API (loopback only, bearer token): status, and validated desired state storage. Never starts a tunnel; its only writes are the state directory and the confirmed local setup stages of `POST /v1/setup/apply`.
    Agent {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        token_file: PathBuf,
        #[arg(long, default_value = "127.0.0.1:18080")]
        listen: String,
        /// Directory (must exist) for desired.json and audit.log; enables PUT/GET /v1/desired.
        #[arg(long)]
        state_dir: Option<PathBuf>,
        /// systemd instance (`baft-tunnel@NAME`) to report on: unit state, authorized session,
        /// traffic counters and last failure stage from /run/baft-tunnel/NAME.
        #[arg(long)]
        instance: Option<String>,
        /// Run although the effective user is root. Not recommended: the agent is designed for
        /// the unprivileged `baft-tunnel` user (see docs/SECURITY_ASSESSMENT.md, SA-01).
        #[arg(long)]
        allow_root: bool,
        /// Fleet (ADR-0045 F1, read-only, Preview): JSON file naming the certificate files for a
        /// hub listener and/or a member reporter. Off unless given; see docs/ADR-0045.
        #[arg(long)]
        fleet_config: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum FleetCommand {
    /// Run by `baft-tunnel-control-fleet@NAME.service` as root: sign one requested certificate.
    Helper {
        #[arg(long)]
        instance: String,
    },
}

#[derive(Debug, clap::Args)]
struct PolicyTarget {
    /// systemd instance (`baft-tunnel@NAME`) to change.
    #[arg(long)]
    instance: String,
    /// Local agent origin; must be loopback.
    #[arg(long, default_value = policy_cli::DEFAULT_AGENT)]
    agent: String,
    /// Agent token file (default: the installed agent's token).
    #[arg(long)]
    token_file: Option<PathBuf>,
    /// Machine-readable receipt.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum PolicyCommand {
    /// Write the managed drop-in that sets BAFT_TUNNEL_POLICY_PACK=sched (the pack's gate).
    Enable(PolicyTarget),
    /// Remove that drop-in; refused when the switch belongs to operator-owned configuration.
    Disable(PolicyTarget),
    /// Set policy.profile to a versioned id; policy.adaptive is preserved.
    Select {
        /// `balanced/1`, `gaming/1`, `trading/1`, `streaming/1` or `bulk/1`.
        profile: String,
        #[command(flatten)]
        target: PolicyTarget,
    },
    /// Clear policy.profile and policy.adaptive, returning to the schema defaults.
    Reset(PolicyTarget),
    /// Read the pack's status: state, configured and running profile, switch, adaptive, the
    /// per-tuple claims and the metrics, exactly as `GET /v1/status` reports them (ADR-0047).
    Status(PolicyTarget),
}

#[derive(Debug, Subcommand)]
enum PairCommand {
    /// Run on the server that accepts the tunnel connection. Prints a code, waits (15 minutes)
    /// for the other server, asks you to approve it, then writes this server's configuration.
    Offer {
        /// Tunnel name (letters, digits, dashes).
        #[arg(long)]
        name: String,
        /// Port of the service on this server that the tunnel exposes.
        #[arg(long)]
        service_port: u16,
        #[arg(long, default_value_t = 8443)]
        tunnel_port: u16,
        /// Address the other server dials; detected when omitted.
        #[arg(long)]
        host: Option<String>,
        /// `direct` (the service runs on this server) or `reverse` (the service runs on the other
        /// server, which dials out; tcp-tls Preview).
        #[arg(long, default_value = "direct")]
        direction: pair_flow::Direction,
        #[arg(long, default_value = "/etc/baft-tunnel")]
        dir: PathBuf,
        /// systemd instance name (`baft-tunnel@NAME`).
        #[arg(long)]
        instance: Option<String>,
        /// Approve the joining server without asking (the code itself is the secret).
        #[arg(long)]
        yes: bool,
    },
    /// Root helper run by `baft-tunnel-control-pair@NAME.service` (panel-driven pairing).
    Helper {
        #[arg(long)]
        instance: String,
    },
    /// Network side of a pairing (internal; started by `offer`/the helper, drops privileges).
    #[command(hide = true)]
    Worker,
    /// Run on the other server with the code printed by `offer`. Use `-` to read the code from
    /// standard input (keeps it out of the process list).
    Accept {
        code: String,
        #[arg(long, default_value = "/etc/baft-tunnel")]
        dir: PathBuf,
        #[arg(long)]
        instance: Option<String>,
        /// Where this server is: `iran` or `abroad`. An Iran server that dials out gets a 10 s
        /// session rotation default; nothing else changes.
        #[arg(long)]
        location: Option<pair_flow::Location>,
    },
}

#[derive(Debug, Subcommand)]
enum SetupCommand {
    /// Show the configuration and files setup would create. Changes nothing.
    Plan {
        #[arg(long, value_enum)]
        engine: config::EngineKind,
        #[arg(long, value_enum)]
        role: setup::Role,
        #[arg(long, value_enum)]
        direction: ConnectionDirection,
        /// Protocol generation; both nodes must select the same value (1 or 2).
        /// Default: 2 for Rust engines, 1 for the external BAFT engine.
        #[arg(long)]
        protocol_version: Option<u16>,
        #[arg(long)]
        node_id: String,
        #[arg(long)]
        peer_id: String,
        #[arg(long)]
        tunnel_id: String,
        /// The one port you choose: the service exposed through the tunnel.
        #[arg(long)]
        service_port: u16,
        #[arg(long, default_value_t = setup::DEFAULT_TUNNEL_PORT)]
        tunnel_port: u16,
        #[arg(long)]
        peer_host: Option<String>,
        /// Backup peer IP, repeatable (max 3): dialed on the tunnel port when the primary fails.
        #[arg(long = "backup-peer-host")]
        backup_peer_hosts: Vec<String>,
        #[arg(long)]
        server_name: Option<String>,
        #[arg(long, default_value = "/etc/baft-tunnel")]
        dir: PathBuf,
        /// systemd instance name: write NAME.json (read by baft-tunnel@NAME) instead of config.json.
        #[arg(long)]
        instance: Option<String>,
        /// Print only the configuration template as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Create this node's key and a public pairing bundle (noise-tcp). Never overwrites.
    Init {
        #[arg(long, value_enum)]
        engine: config::EngineKind,
        #[arg(long, value_enum)]
        role: setup::Role,
        #[arg(long, value_enum)]
        direction: ConnectionDirection,
        /// Protocol generation; both nodes must select the same value (1 or 2).
        /// Default: 2 for Rust engines, 1 for the external BAFT engine.
        #[arg(long)]
        protocol_version: Option<u16>,
        #[arg(long)]
        node_id: String,
        #[arg(long)]
        peer_id: String,
        #[arg(long)]
        tunnel_id: String,
        #[arg(long)]
        service_port: u16,
        #[arg(long, default_value_t = setup::DEFAULT_TUNNEL_PORT)]
        tunnel_port: u16,
        #[arg(long)]
        peer_host: Option<String>,
        /// Backup peer IP, repeatable (max 3): dialed on the tunnel port when the primary fails.
        #[arg(long = "backup-peer-host")]
        backup_peer_hosts: Vec<String>,
        #[arg(long, default_value = "/etc/baft-tunnel")]
        dir: PathBuf,
        /// systemd instance name: write NAME.json (read by baft-tunnel@NAME) instead of config.json.
        #[arg(long)]
        instance: Option<String>,
        /// Where to write the public bundle (default: DIR/bundle.json).
        #[arg(long)]
        bundle_out: Option<PathBuf>,
    },
    /// Check the peer's bundle (and the checksum you compared out of band) and write config.json.
    Join {
        #[arg(long, default_value = "/etc/baft-tunnel")]
        dir: PathBuf,
        #[arg(long)]
        bundle: PathBuf,
        /// Checksum printed by `setup init` on the peer node.
        #[arg(long)]
        checksum: String,
    },
    /// Root setup helper (ADR-0026): the fixed command of baft-tunnel-control-setup@NAME.service.
    /// Reads and removes /run/baft-tunnel/control/NAME.setup, runs init or join for NAME in
    /// /etc/baft-tunnel and writes the receipt to NAME.setup-result. Not for interactive use.
    #[command(hide = true)]
    Helper {
        #[arg(long)]
        instance: String,
    },
    /// Root-only PKI helper (ADR-0027): fixed CSR create/read operations for one instance.
    #[command(hide = true)]
    PkiHelper {
        #[arg(long)]
        instance: String,
    },
    /// Root-only tunnel helper (ADR-0055), socket-activated for one manage request from instance NAME.
    /// It verifies SO_PEERCRED and the exact agent systemd cgroup before changing files.
    #[command(hide = true)]
    ManageHelper {
        #[arg(long)]
        instance: String,
    },
}

#[derive(Debug, Subcommand)]
enum EngineCommand {
    /// Check a binary against the manifest's pinned SHA-256 (touches nothing).
    Check {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        binary: PathBuf,
    },
    /// Verify and install a binary; the previous current release is kept for rollback.
    Install {
        #[arg(long)]
        store: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        binary: PathBuf,
    },
    /// Re-verify the installed current release.
    Verify {
        #[arg(long)]
        store: PathBuf,
        #[arg(long)]
        id: String,
    },
    /// Switch back to the previous release (verified first).
    Rollback {
        #[arg(long)]
        store: PathBuf,
        #[arg(long)]
        id: String,
    },
    /// Print the engine manifest this binary was built with (the pins guided setup uses).
    Manifest,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Validate identities, sockets, certificates and keys.
    Validate {
        #[arg(long)]
        config: PathBuf,
    },
    /// Show the effective configuration plan without applying it.
    Plan {
        #[arg(long)]
        config: PathBuf,
    },
}

/// Print errors as one readable line (with their causes) and never a backtrace, even when
/// RUST_BACKTRACE is set: operators see `Error: ...`, not Rust internals.
#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// `PREFIX/lib/baft-tunnel/scripts/menu.sh` for a binary in `PREFIX/bin`, else the default prefix.
fn menu_script() -> PathBuf {
    let installed = std::env::current_exe().ok().and_then(|exe| {
        let prefix = exe.parent()?.parent()?.to_path_buf();
        Some(prefix.join("lib/baft-tunnel/scripts/menu.sh"))
    });
    match installed {
        Some(path) if path.is_file() => path,
        _ => PathBuf::from("/usr/local/lib/baft-tunnel/scripts/menu.sh"),
    }
}

async fn run() -> Result<()> {
    match Cli::parse().command {
        Command::Menu { args } => {
            use std::os::unix::process::CommandExt;
            let script = menu_script();
            if !script.is_file() {
                bail!(
                    "menu not installed ({}); reinstall with scripts/install.sh --binary PATH",
                    script.display()
                );
            }
            let error = std::process::Command::new("bash")
                .arg(&script)
                .args(&args)
                .exec();
            bail!("could not start the menu: {error}")
        }
        Command::Serve {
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
            max_streams,
        } => {
            let config = config::RuntimeConfig::Serve {
                udp: None,
                listen,
                target,
                ingress: String::new(),
                allow_non_loopback_ingress: false,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version: authorization::PROTOCOL_V1,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key: Some(key),
                key_credential: None,
                engine: config::EngineKind::TcpTls,
                noise_peer_public: None,
                max_streams,
                baft: None,
                policy: config::PolicySettings::default(),
            };
            config.validate()?;
            config.apply().await
        }
        Command::Forward {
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
            max_streams,
            allow_non_loopback_listen,
        } => {
            let config = config::RuntimeConfig::Forward {
                udp: None,
                listen,
                target: String::new(),
                remote,
                server_name,
                local_id,
                peer_id,
                tunnel_id,
                direction,
                protocol_version: authorization::PROTOCOL_V1,
                peer_fingerprint,
                ca,
                crl,
                cert,
                key: Some(key),
                key_credential: None,
                engine: config::EngineKind::TcpTls,
                noise_peer_public: None,
                max_streams,
                allow_non_loopback_listen,
                baft: None,
                backup_remotes: vec![],
                session_rotate_secs: 0,
                policy: config::PolicySettings::default(),
            };
            config.validate()?;
            config.apply().await
        }
        Command::Doctor {
            config,
            network,
            json,
        } => {
            let report = doctor::run(&config, network);
            if json {
                println!("{}", report.to_json());
            } else {
                print!("{}", report.human());
            }
            std::process::exit(i32::from(report.exit_code()));
        }
        Command::Config {
            command: ConfigCommand::Validate { config: path },
        } => {
            config::load(&path)?.validate()?;
            println!("Configuration valid. No network listeners opened; no host settings changed.");
            Ok(())
        }
        Command::Config {
            command: ConfigCommand::Plan { config: path },
        } => {
            let config = config::load(&path)?;
            config.validate()?;
            println!("{}", config.plan());
            Ok(())
        }
        Command::Apply {
            config: path,
            confirm,
        } => {
            if !confirm {
                bail!("apply requires explicit --confirm; run config plan first");
            }
            let config = config::load(&path)?;
            config.validate()?;
            eprintln!(
                "Applying validated tunnel configuration; no firewall or system settings will be changed."
            );
            config.apply().await
        }
        Command::Setup {
            command:
                SetupCommand::Plan {
                    engine,
                    role,
                    direction,
                    protocol_version,
                    node_id,
                    peer_id,
                    tunnel_id,
                    service_port,
                    tunnel_port,
                    peer_host,
                    backup_peer_hosts,
                    server_name,
                    dir,
                    instance,
                    json,
                },
        } => {
            let plan = setup::plan(&setup::PlanRequest {
                engine,
                role,
                direction,
                protocol_version: protocol_version
                    .unwrap_or_else(|| setup::default_protocol_for(engine)),
                node_id,
                peer_id,
                tunnel_id,
                service_port,
                tunnel_port,
                peer_host,
                backup_peer_hosts,
                server_name,
                dir,
                instance,
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&plan.config)?);
            } else {
                println!("Setup plan (nothing is written or started):");
                println!("{}", serde_json::to_string_pretty(&plan.config)?);
                println!("Files that setup will create or expect:");
                for file in &plan.files {
                    println!("  {} [{}] {}", file.path.display(), file.mode, file.note);
                }
                println!("Still needed before the tunnel can start:");
                for item in &plan.pending {
                    println!("  - {item}");
                }
            }
            Ok(())
        }
        Command::Setup {
            command:
                SetupCommand::Init {
                    engine,
                    role,
                    direction,
                    protocol_version,
                    node_id,
                    peer_id,
                    tunnel_id,
                    service_port,
                    tunnel_port,
                    peer_host,
                    backup_peer_hosts,
                    dir,
                    instance,
                    bundle_out,
                },
        } => {
            let result = setup::init(
                &setup::PlanRequest {
                    engine,
                    role,
                    direction,
                    protocol_version: protocol_version
                        .unwrap_or_else(|| setup::default_protocol_for(engine)),
                    node_id,
                    peer_id,
                    tunnel_id,
                    service_port,
                    tunnel_port,
                    peer_host,
                    backup_peer_hosts,
                    server_name: None,
                    dir: dir.clone(),
                    instance: instance.clone(),
                },
                bundle_out.as_deref(),
            )?;
            println!("Key created (mode 0600, never exported).");
            if let Some(name) = &instance {
                for line in setup::adopt_for_service(&dir, &format!("{name}.json"))? {
                    println!("Owner/mode set for the service: {line}");
                }
            }
            println!("Public bundle: {}", result.bundle_path.display());
            println!(
                "Checksum (compare with the other node out of band): {}",
                result.checksum
            );
            Ok(())
        }
        Command::Setup {
            command: SetupCommand::ManageHelper { instance },
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                bail!("the tunnel helper runs as root from its systemd unit only");
            }
            let unit_roots: Vec<std::path::PathBuf> = tunnel_helper::SYSTEMD_UNIT_ROOTS
                .iter()
                .map(std::path::PathBuf::from)
                .collect();
            let receipt = tunnel_helper::serve(
                &instance,
                &tunnel_helper::Dirs {
                    control: std::path::Path::new(tunnel_helper::SOCKET_DIR),
                    config: std::path::Path::new("/etc/baft-tunnel"),
                    backups: std::path::Path::new(tunnel_helper::BACKUP_ROOT),
                    run: std::path::Path::new(tunnel_helper::RUN_ROOT),
                    units: std::path::Path::new(tunnel_helper::UNIT_ROOT),
                    unit_roots: &unit_roots,
                    service: &tunnel_helper::SystemService,
                },
            )?;
            // Journal line without secrets: operation, key and result only.
            println!(
                "tunnel helper for {instance}: op={} id={} result={}",
                receipt["op"].as_str().unwrap_or("-"),
                receipt["id"].as_str().unwrap_or("-"),
                receipt["result"].as_str().unwrap_or("-"),
            );
            Ok(())
        }
        Command::Setup {
            command: SetupCommand::Helper { instance },
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                bail!("the setup helper runs as root from its systemd unit only");
            }
            let receipt = setup_helper::run(
                &instance,
                std::path::Path::new(apply::CONTROL_DIR),
                std::path::Path::new("/etc/baft-tunnel"),
                std::path::Path::new(setup_helper::HELPER_RECEIPTS),
            )?;
            // Journal line without secrets: stage, key and result only.
            println!(
                "setup helper for {instance}: stage={} id={} result={}",
                receipt["stage"].as_str().unwrap_or("-"),
                receipt["id"].as_str().unwrap_or("-"),
                receipt["result"].as_str().unwrap_or("-")
            );
            Ok(())
        }
        Command::Setup {
            command: SetupCommand::PkiHelper { instance },
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                bail!("the PKI helper runs as root from its systemd unit only");
            }
            let receipt = pki_helper::run(
                &instance,
                std::path::Path::new(apply::CONTROL_DIR),
                std::path::Path::new("/etc/baft-tunnel"),
                std::path::Path::new(pki_helper::RECEIPTS_DIR),
            )?;
            println!(
                "PKI helper for {instance}: operation={} id={} result={}",
                receipt["operation"].as_str().unwrap_or("-"),
                receipt["request_id"].as_str().unwrap_or("-"),
                receipt["result"].as_str().unwrap_or("-")
            );
            Ok(())
        }
        Command::Setup {
            command:
                SetupCommand::Join {
                    dir,
                    bundle,
                    checksum,
                },
        } => {
            let path = setup::join(&dir, &bundle, &checksum)?;
            println!("Configuration written: {}", path.display());
            // An instance configuration (`NAME.json`) is read by baft-tunnel@NAME as the service user.
            let file = path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or_default();
            if file != "config.json" {
                for line in setup::adopt_for_service(&dir, file)? {
                    println!("Owner/mode set for the service: {line}");
                }
            }
            println!(
                "Review it with: baft-tunnel config plan --config {}",
                path.display()
            );
            Ok(())
        }
        Command::Pair {
            command:
                PairCommand::Offer {
                    name,
                    service_port,
                    tunnel_port,
                    host,
                    direction,
                    dir,
                    instance,
                    yes,
                },
        } => {
            pair_flow::offer(
                pair_flow::OfferOptions {
                    dir,
                    instance,
                    name,
                    service_port,
                    tunnel_port,
                    host,
                    direction,
                },
                |p: pair_flow::Pending| async move {
                    eprintln!("Server {} connects from {}. Its key fingerprint: {}", p.node_id, p.peer, p.verify);
                    eprintln!("Check that the other server shows the same fingerprint.");
                    if yes {
                        return true;
                    }
                    tokio::task::spawn_blocking(|| {
                        eprint!("Approve? [y/N] ");
                        let mut line = String::new();
                        std::io::stdin().read_line(&mut line).is_ok()
                            && matches!(line.trim(), "y" | "Y" | "yes")
                    })
                    .await
                    .unwrap_or(false)
                },
                |code| {
                    println!("On the other server run (valid 15 minutes, single use):\n\n  baft-tunnel pair accept {code}\n\nWaiting for it. Open TCP port tunnel-port on this server's firewall yourself; BAFT-TUNNEL never changes firewall rules.");
                },
            )
            .await
        }
        Command::Security {
            agent,
            token_file,
            json,
        } => {
            let token = token_file.unwrap_or_else(|| PathBuf::from(policy_cli::DEFAULT_TOKEN));
            let security = match security_cli::read(&agent, &token).await {
                Ok(security) => security,
                Err(error) => {
                    // A read that did not happen is inconclusive, never a healthy report.
                    eprintln!("security: {error:#}");
                    std::process::exit(2);
                }
            };
            let (level, findings) = security_cli::verdict(&security);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&security_cli::render_json(
                        &security, level, &findings
                    ))?
                );
            } else {
                print!("{}", security_cli::render(&security, level, &findings));
            }
            std::process::exit(level.exit_code());
        }
        Command::Policy { command } => {
            if let PolicyCommand::Status(target) = &command {
                let token = target
                    .token_file
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(policy_cli::DEFAULT_TOKEN));
                // ADR-0047 decision 9: an unknown reading is still a successful read, so the
                // command exits 0 for it; an unreachable or mismatched agent is exit 2.
                return match policy_cli::status(&target.agent, &token, &target.instance).await {
                    Ok(policy) => {
                        if target.json {
                            println!("{}", serde_json::to_string_pretty(&policy)?);
                        } else {
                            print!("{}", policy_cli::render_status(&policy));
                        }
                        Ok(())
                    }
                    Err(error) => {
                        eprintln!("policy status: {error:#}");
                        std::process::exit(2);
                    }
                };
            }
            let (action, profile, target) = match command {
                PolicyCommand::Enable(target) => (policy_cli::Action::Enable, None, target),
                PolicyCommand::Disable(target) => (policy_cli::Action::Disable, None, target),
                PolicyCommand::Select { profile, target } => {
                    (policy_cli::Action::Select, Some(profile), target)
                }
                PolicyCommand::Reset(target) => (policy_cli::Action::Reset, None, target),
                // Returned above: the read has no receipt to render.
                PolicyCommand::Status(_) => unreachable!("status is handled before the write"),
            };
            let token = target
                .token_file
                .unwrap_or_else(|| PathBuf::from(policy_cli::DEFAULT_TOKEN));
            let receipt = policy_cli::apply(
                &target.agent,
                &token,
                &target.instance,
                action,
                profile.as_deref(),
            )
            .await?;
            if target.json {
                println!("{}", serde_json::to_string_pretty(&receipt)?);
            } else {
                print!("{}", policy_cli::render(&receipt));
            }
            Ok(())
        }
        Command::Fleet {
            command: FleetCommand::Helper { instance },
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                bail!("the Fleet helper runs as root from its systemd unit only");
            }
            let status = fleet_helper::run(
                &instance,
                std::path::Path::new(apply::CONTROL_DIR),
                std::path::Path::new(fleet_helper::CA_DIR),
            )?;
            println!("fleet helper for {instance}: state={}", status["state"].as_str().unwrap_or("-"));
            Ok(())
        }
        Command::Pair {
            command: PairCommand::Helper { instance },
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                bail!("the pairing helper runs as root from its systemd unit only");
            }
            let status = pair_helper::run(
                &instance,
                std::path::Path::new(apply::CONTROL_DIR),
                std::path::Path::new("/etc/baft-tunnel"),
            )
            .await?;
            println!("pairing helper for {instance}: state={}", status["state"].as_str().unwrap_or("-"));
            Ok(())
        }
        Command::Pair {
            command:
                PairCommand::Accept {
                    code,
                    dir,
                    instance,
                    location,
                },
        } => {
            let code = if code == "-" {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                line.trim().to_string()
            } else {
                code
            };
            pair_flow::accept(&code, &dir, instance, location, |v| {
                eprintln!("Key fingerprint: {v} (the other server asks you to compare it)");
            })
            .await
        }
        Command::Pair {
            command: PairCommand::Worker,
        } => pair_flow::worker_stdio().await,
        Command::NoiseKeygen { out } => {
            let public = engine::write_noise_keypair(&out)?;
            println!("{public}");
            Ok(())
        }
        Command::AgentToken { out } => {
            agent::write_token(&out)?;
            println!("Token written: {}", out.display());
            Ok(())
        }
        Command::Agent {
            config: path,
            token_file,
            listen,
            state_dir,
            instance,
            allow_root,
            fleet_config,
        } => {
            // SAFETY: geteuid has no preconditions and cannot fail.
            if unsafe { libc::geteuid() } == 0 && !allow_root {
                anyhow::bail!(
                    "refusing to run the agent as root: run it as the baft-tunnel-agent user, as the installed baft-tunnel-agent@NAME service does (for example `setpriv --reuid=baft-tunnel-agent --regid=baft-tunnel-agent --init-groups baft-tunnel agent ...`), or pass --allow-root to accept the risk"
                );
            }
            // Setup mode (ADR-0026): an installed instance without NAME.json yet still gets its
            // agent, which then offers only the pairing routes until `setup join` writes it.
            let config = if instance.is_some() && !path.exists() {
                eprintln!(
                    "{} does not exist yet: starting in setup mode (pairing routes only)",
                    path.display()
                );
                None
            } else {
                let config = config::load(&path)?;
                // The agent runs as its own user and cannot read the tunnel's private key (SA-09);
                // the tunnel unit validates the key itself and fails closed.
                config.validate_public()?;
                Some(config)
            };
            let token = agent::read_token(&token_file)?;
            let fleet = fleet_config
                .as_deref()
                .map(fleet_run::FleetConfig::load)
                .transpose()?;
            agent::run(
                config,
                agent::parse_listen(&listen)?,
                token,
                state_dir,
                instance,
                fleet,
            )
            .await
        }
        Command::Engine { command } => {
            match command {
                EngineCommand::Check {
                    manifest,
                    id,
                    binary,
                } => {
                    let sha = engine_store::check(&manifest, &id, &binary)?;
                    println!("engine {id}: binary matches pinned sha256 {sha}");
                }
                EngineCommand::Install {
                    store,
                    manifest,
                    id,
                    binary,
                } => {
                    let sha = engine_store::install(&store, &manifest, &id, &binary)?;
                    println!("engine {id}: installed and current = {sha}");
                }
                EngineCommand::Verify { store, id } => {
                    let bin = engine_store::verify_current(&store, &id)?;
                    println!("engine {id}: current verified: {}", bin.display());
                }
                EngineCommand::Manifest => {
                    print!("{}", baft_engine::PINNED_MANIFEST);
                }
                EngineCommand::Rollback { store, id } => {
                    let sha = engine_store::rollback(&store, &id)?;
                    println!("engine {id}: rolled back, current = {sha}");
                }
            }
            Ok(())
        }
        Command::SupportBundle { config: path } => {
            let config = config::load(&path)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&config.support_report())?
            );
            Ok(())
        }
    }
}
