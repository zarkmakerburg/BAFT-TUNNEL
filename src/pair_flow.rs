//! Automatic pairing orchestration (ADR-0050, stage 4): `pair offer` on the listening node and
//! `pair accept CODE` on the other node. Reuses `setup::init`/`setup::join`, so the resulting
//! configuration is exactly what guided setup produces; only the way the PKI files and the pairing
//! bundles reach the nodes changes. Direct, `tcp-tls`, protocol v2 (Reverse is a later stage).

use std::{
    fs,
    future::Future,
    net::{SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::{Mutex, oneshot},
    time::timeout,
};

use crate::{
    authorization::ConnectionDirection,
    config::EngineKind,
    pair_ca::{self, Member},
    pair_proto::{self, JoinRequest, JoinResponse, PairCode},
    setup::{self, Bundle, PlanRequest, Role},
};

/// Where this server is, as the user answered it. Used for defaults only; reachability is always
/// checked by the join itself, never assumed from the answer (ADR-0050 Addendum 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Iran,
    Abroad,
}

impl std::str::FromStr for Location {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "iran" => Ok(Self::Iran),
            "abroad" => Ok(Self::Abroad),
            _ => bail!("location must be iran or abroad"),
        }
    }
}

/// Tunnel direction chosen at offer time. Reverse is the tcp-tls Preview (ADR-0021/0037): the
/// listener is the public node (user ingress), the joiner is the service node that dials out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Direct,
    Reverse,
}

impl Direction {
    fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Reverse => "reverse",
        }
    }
}

impl std::str::FromStr for Direction {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "direct" => Ok(Self::Direct),
            "reverse" => Ok(Self::Reverse),
            _ => bail!("direction must be direct or reverse"),
        }
    }
}

/// Session rotation default for a Direct dialer inside Iran (ADR-0049; aged-flow throttle).
const IRAN_ROTATE_SECS: u64 = 10;

/// Add `session_rotate_secs` to the generated forward config and prove the runtime accepts it.
fn set_rotation(cfg: &Path, secs: u64) -> Result<()> {
    let mut v: serde_json::Value = serde_json::from_slice(&fs::read(cfg)?)?;
    v.as_object_mut()
        .context("configuration is not an object")?
        .insert("session_rotate_secs".into(), secs.into());
    fs::write(cfg, serde_json::to_vec_pretty(&v)?)?;
    crate::config::load(cfg)
        .context("the rotation default is not accepted by this configuration")?;
    Ok(())
}

pub struct OfferOptions {
    pub dir: PathBuf,
    pub instance: Option<String>,
    /// Human name; becomes the tunnel id and prefix of the generated node ids.
    pub name: String,
    pub service_port: u16,
    pub tunnel_port: u16,
    /// Address the other node dials; detected when absent.
    pub host: Option<String>,
    pub direction: Direction,
}

fn slug(name: &str) -> Result<String> {
    let s: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    ensure!(
        !s.is_empty() && s.len() <= 32,
        "name must be 1-32 letters, digits or dashes"
    );
    Ok(s)
}

fn short() -> String {
    use rand::RngCore;
    let mut b = [0u8; 3];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// The address this host uses to reach the internet (no packet is sent).
pub fn detect_host() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

fn gen_key_and_csr(dir: &Path, node_id: &str) -> Result<String> {
    let key = pair_ca::run(
        &[
            "genpkey",
            "-algorithm",
            "EC",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
        ],
        None,
    )?;
    let key_path = dir.join("node.key");
    pair_ca::write_private(&key_path, &key, 0o600)?;
    let csr = pair_ca::run(
        &[
            "req",
            "-new",
            "-key",
            &key_path.to_string_lossy(),
            "-subj",
            &format!("/CN={node_id}"),
        ],
        None,
    )?;
    Ok(String::from_utf8(csr)?)
}

fn install_public(dir: &Path, leaf: &str, ca: &str, crl: &str) -> Result<()> {
    for (name, body) in [("node.crt", leaf), ("ca.crt", ca), ("ca.crl", crl)] {
        pair_ca::write_private(&dir.join(name), body.as_bytes(), 0o644)?;
    }
    Ok(())
}

fn req(
    dir: &Path,
    instance: &Option<String>,
    role: Role,
    node: &str,
    peer: &str,
    code: &PairCode,
) -> PlanRequest {
    PlanRequest {
        engine: EngineKind::TcpTls,
        role,
        direction: if code.direction == "reverse" {
            ConnectionDirection::Reverse
        } else {
            ConnectionDirection::Direct
        },
        protocol_version: setup::default_protocol_for(EngineKind::TcpTls),
        node_id: node.into(),
        peer_id: peer.into(),
        tunnel_id: code.tunnel_id.clone(),
        service_port: code.service_port,
        tunnel_port: code.tunnel_port,
        peer_host: (role == Role::Forward).then(|| code.host.clone()),
        backup_peer_hosts: vec![],
        server_name: None,
        dir: dir.to_path_buf(),
        instance: instance.clone(),
    }
}

fn adopt(dir: &Path, instance: &Option<String>) -> Result<()> {
    if let Some(name) = instance {
        for line in setup::adopt_for_service(dir, &format!("{name}.json"))? {
            println!("Owner/mode set for the service: {line}");
        }
    }
    Ok(())
}

/// Files a pairing creates in the configuration directory; removed again when it fails.
const OWNED: [&str; 9] = [
    "pair-ca",
    "pair-join",
    "node.key",
    "node.crt",
    "ca.crt",
    "ca.crl",
    "bundle.json",
    "peer-bundle.json",
    "pairing.json",
];

fn precheck(dir: &Path, instance: &Option<String>) -> Result<()> {
    let mut names: Vec<String> = OWNED.iter().map(|s| s.to_string()).collect();
    names.push("config.json".into());
    if let Some(i) = instance {
        names.push(format!("{i}.json"));
    }
    for n in names {
        ensure!(
            fs::symlink_metadata(dir.join(&n)).is_err(),
            "{} already holds a configuration ({n}); pair into an empty configuration",
            dir.display()
        );
    }
    Ok(())
}

fn cleanup(dir: &Path, instance: &Option<String>) {
    for f in OWNED {
        let p = dir.join(f);
        if p.is_dir() {
            let _ = fs::remove_dir_all(&p);
        } else {
            let _ = fs::remove_file(&p);
        }
    }
    let _ = fs::remove_file(dir.join("config.json"));
    if let Some(i) = instance {
        let _ = fs::remove_file(dir.join(format!("{i}.json")));
    }
}

fn ensure_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o750)
            .create(dir)?;
    }
    Ok(())
}

// ---- privilege-separated network worker (ADR-0050, review H1) ---------------------------------
//
// The process that touches the network never sees the CA key. It receives the one-time token,
// serves the pairing exchange, and forwards the single verified join request to the parent, which
// alone holds the CA, asks the user and signs. When the helper runs as root the worker is a child
// process that drops to the service user before doing anything; otherwise it runs in-process.

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ToWorker {
    Start {
        port: u16,
        token: String,
        joiner_id: String,
        exp: u64,
    },
    Decision(JoinResponse),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FromWorker {
    Ready {
        pin: String,
    },
    Request {
        node_id: String,
        csr_pem: String,
        peer: String,
    },
    Done {
        ok: bool,
        error: Option<String>,
    },
}

const LINE_MAX: usize = 32 * 1024;

async fn send_line<W: AsyncWrite + Unpin>(w: &mut W, v: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(v)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

async fn read_line<R: AsyncBufRead + Unpin, T: for<'a> Deserialize<'a>>(
    r: &mut R,
) -> Result<Option<T>> {
    let mut buf = Vec::new();
    let n = r
        .take(LINE_MAX as u64 + 1)
        .read_until(b'\n', &mut buf)
        .await?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(
        buf.len() <= LINE_MAX && buf.ends_with(b"\n"),
        "oversized or truncated line"
    );
    Ok(Some(serde_json::from_slice(&buf)?))
}

/// The network side. Never reads CA material; its only inputs are the start message and decisions.
pub async fn worker<R, W>(mut rd: R, wr: W) -> Result<()>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let Some(ToWorker::Start {
        port,
        token,
        joiner_id,
        exp,
    }) = read_line(&mut rd).await?
    else {
        bail!("worker: expected a start message");
    };
    let scratch = std::env::temp_dir().join(format!("baft-pair-{:x}", rand::random::<u64>()));
    let identity = pair_proto::pairing_identity(&scratch);
    let _ = fs::remove_dir_all(&scratch);
    let (acceptor, pin) = identity?;
    let listener = TcpListener::bind(("0.0.0.0", port))
        .await
        .with_context(|| format!("cannot listen on port {port} (is it free?)"))?;
    let wr = Arc::new(Mutex::new(wr));
    send_line(
        &mut *wr.lock().await,
        &FromWorker::Ready { pin: pin.clone() },
    )
    .await?;

    let (dec_tx, dec_rx) = oneshot::channel::<JoinResponse>();
    tokio::spawn(async move {
        let mut dec_tx = Some(dec_tx);
        while let Ok(Some(msg)) = read_line::<_, ToWorker>(&mut rd).await {
            if let (ToWorker::Decision(d), Some(tx)) = (msg, dec_tx.take()) {
                let _ = tx.send(d);
            }
        }
    });
    let dec_rx = Arc::new(std::sync::Mutex::new(Some(dec_rx)));
    // Only token, joiner id and expiry are consulted by the server; the rest is a placeholder.
    let code = PairCode {
        v: 1,
        host: "0.0.0.0".into(),
        port,
        pin,
        token,
        tunnel_id: "worker".into(),
        direction: "direct".into(),
        listener_id: "worker".into(),
        joiner_id,
        service_port: 1024,
        tunnel_port: port,
        server_name: "IP:0.0.0.0".into(),
        exp,
    };
    let wr2 = wr.clone();
    let result = pair_proto::serve(listener, acceptor, &code, move |req: JoinRequest, peer| {
        let (wr, rx) = (wr2.clone(), dec_rx.lock().ok().and_then(|mut g| g.take()));
        async move {
            let rx = rx.context("a pairing request is already being decided")?;
            send_line(
                &mut *wr.lock().await,
                &FromWorker::Request {
                    node_id: req.node_id,
                    csr_pem: req.csr_pem,
                    peer: peer.to_string(),
                },
            )
            .await?;
            timeout(pair_proto::RESPONSE_DEADLINE, rx)
                .await
                .context("no decision in time")?
                .context("the controlling process went away")
        }
    })
    .await;
    let done = match result {
        Ok(_) => FromWorker::Done {
            ok: true,
            error: None,
        },
        Err(e) => FromWorker::Done {
            ok: false,
            error: Some(format!("{e:#}")),
        },
    };
    send_line(&mut *wr.lock().await, &done).await
}

/// Entry of the hidden `pair worker` subcommand: drop privileges, then serve over stdio.
pub async fn worker_stdio() -> Result<()> {
    drop_privileges()?;
    worker(BufReader::new(tokio::io::stdin()), tokio::io::stdout()).await
}

fn drop_privileges() -> Result<()> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Ok(());
    }
    let (uid, gid) = setup::service_ids().context("the service user does not exist")?;
    // SAFETY: plain syscalls on this process; checked below. Supplementary groups, gid, then uid.
    unsafe {
        ensure!(
            libc::setgroups(0, std::ptr::null()) == 0,
            "setgroups failed"
        );
        ensure!(libc::setgid(gid) == 0, "setgid failed");
        ensure!(libc::setuid(uid) == 0, "setuid failed");
        ensure!(libc::setuid(0) != 0, "privileges could be regained");
        ensure!(
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0,
            "no-new-privileges failed"
        );
    }
    Ok(())
}

type Transport = (
    Box<dyn AsyncWrite + Unpin + Send>,
    Box<dyn AsyncBufRead + Unpin + Send>,
    Option<tokio::process::Child>,
);

fn start_worker() -> Result<Transport> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        ensure!(
            setup::service_ids().is_some(),
            "the service user does not exist; run scripts/install.sh --binary first"
        );
        let mut child = tokio::process::Command::new(std::env::current_exe()?)
            .args(["pair", "worker"])
            .env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("cannot start the pairing network worker")?;
        let stdin = child.stdin.take().context("worker stdin")?;
        let stdout = child.stdout.take().context("worker stdout")?;
        return Ok((
            Box::new(stdin),
            Box::new(BufReader::new(stdout)),
            Some(child),
        ));
    }
    let (p2w_tx, p2w_rx) = tokio::io::duplex(64 * 1024);
    let (w2p_tx, w2p_rx) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let _ = worker(BufReader::new(p2w_rx), w2p_tx).await;
    });
    Ok((Box::new(p2w_tx), Box::new(BufReader::new(w2p_rx)), None))
}

/// A joiner waiting for the listener's user to approve.
pub struct Pending {
    pub node_id: String,
    pub peer: SocketAddr,
    /// Short fingerprint of the joiner's key; the joiner shows the same string.
    pub verify: String,
}

/// Listening node: prepare everything, print the code, wait for one approved join, write config.
/// `approve` is asked once, for the single verified request; the listener never listens as root.
pub async fn offer<A, AF>(
    opts: OfferOptions,
    mut approve: A,
    announce: impl FnOnce(&str),
) -> Result<()>
where
    A: FnMut(Pending) -> AF,
    AF: Future<Output = bool>,
{
    ensure!(
        opts.service_port >= 1024 && opts.tunnel_port >= 1024,
        "ports must be 1024-65535"
    );
    let name = slug(&opts.name)?;
    let host = match opts.host.clone().or_else(detect_host) {
        Some(h) => h,
        None => bail!("cannot detect this server's address; pass --host"),
    };
    ensure_dir(&opts.dir)?;
    precheck(&opts.dir, &opts.instance)?;
    let r = offer_inner(&opts, &name, host, &mut approve, announce).await;
    if r.is_err() {
        cleanup(&opts.dir, &opts.instance);
    }
    r
}

async fn offer_inner<A, AF>(
    opts: &OfferOptions,
    name: &str,
    host: String,
    approve: &mut A,
    announce: impl FnOnce(&str),
) -> Result<()>
where
    A: FnMut(Pending) -> AF,
    AF: Future<Output = bool>,
{
    let server_name = if host.parse::<std::net::IpAddr>().is_ok() {
        format!("IP:{host}")
    } else {
        format!("DNS:{host}")
    };
    let (listener_id, joiner_id) = (
        format!("{name}-s-{}", short()),
        format!("{name}-f-{}", short()),
    );
    let members = [
        Member {
            node_id: listener_id.clone(),
            san: server_name.clone(),
        },
        Member {
            node_id: joiner_id.clone(),
            san: format!("DNS:{joiner_id}.pair.invalid"),
        },
    ];
    let dir = &opts.dir;
    let ca_dir = dir.join("pair-ca");
    let ca_pem = pair_ca::create(&ca_dir, &format!("BAFT pair {name}"), &members)?;
    let csr = gen_key_and_csr(dir, &listener_id)?;
    let leaf = pair_ca::sign(&ca_dir, &listener_id, &csr)?;
    let crl = fs::read_to_string(ca_dir.join("ca.crl"))?;
    install_public(dir, &leaf, &ca_pem, &crl)?;

    let token = pair_proto::new_token();
    let exp = pair_proto::now_secs() + pair_proto::CODE_TTL_SECS;
    let (mut to_worker, mut from_worker, _child) = start_worker()?;
    send_line(
        &mut to_worker,
        &ToWorker::Start {
            port: opts.tunnel_port,
            token: token.clone(),
            joiner_id: joiner_id.clone(),
            exp,
        },
    )
    .await?;
    let pin = match timeout(
        Duration::from_secs(30),
        read_line::<_, FromWorker>(&mut from_worker),
    )
    .await
    {
        Ok(Ok(Some(FromWorker::Ready { pin }))) => pin,
        Ok(Ok(Some(FromWorker::Done { error: Some(e), .. }))) => bail!(e),
        _ => bail!("the pairing network worker did not start"),
    };
    let code = PairCode {
        v: 1,
        host,
        port: opts.tunnel_port,
        pin,
        token,
        tunnel_id: name.to_string(),
        direction: opts.direction.label().into(),
        listener_id: listener_id.clone(),
        joiner_id: joiner_id.clone(),
        service_port: opts.service_port,
        tunnel_port: opts.tunnel_port,
        server_name,
        exp,
    };
    setup::init(
        &req(
            dir,
            &opts.instance,
            Role::Serve,
            &listener_id,
            &joiner_id,
            &code,
        ),
        None,
    )?;
    let own_bundle = fs::read_to_string(dir.join("bundle.json"))?;
    announce(&code.encode()?);

    let mut joiner_bundle: Option<Bundle> = None;
    let mut seen_request = false;
    loop {
        match read_line::<_, FromWorker>(&mut from_worker).await? {
            None => bail!("the pairing network worker stopped"),
            Some(FromWorker::Ready { .. }) => bail!("unexpected worker message"),
            Some(FromWorker::Done { ok: true, .. }) => break,
            Some(FromWorker::Done { ok: false, error }) => {
                bail!(error.unwrap_or_else(|| "pairing failed".into()))
            }
            Some(FromWorker::Request {
                node_id,
                csr_pem,
                peer,
            }) => {
                // One request per pairing, and only for the joiner id fixed in the code.
                ensure!(
                    !seen_request && node_id == joiner_id,
                    "unexpected pairing request"
                );
                seen_request = true;
                let denied = JoinResponse {
                    ok: false,
                    reason: Some("pairing refused".into()),
                    ..Default::default()
                };
                let decision = match (
                    peer.parse::<SocketAddr>(),
                    pair_ca::csr_fingerprint(&csr_pem),
                ) {
                    (Ok(peer), Ok(verify)) => {
                        if approve(Pending {
                            node_id: node_id.clone(),
                            peer,
                            verify,
                        })
                        .await
                        {
                            match sign_join(
                                dir,
                                &ca_dir,
                                &code,
                                &node_id,
                                &csr_pem,
                                &ca_pem,
                                &own_bundle,
                            ) {
                                Ok((resp, bundle)) => {
                                    joiner_bundle = Some(bundle);
                                    resp
                                }
                                Err(_) => denied,
                            }
                        } else {
                            denied
                        }
                    }
                    _ => denied,
                };
                send_line(&mut to_worker, &ToWorker::Decision(decision)).await?;
            }
        }
    }
    let bundle = joiner_bundle.context("pairing finished without a joiner bundle")?;
    let path = dir.join("peer-bundle.json");
    fs::write(&path, serde_json::to_vec_pretty(&bundle)?)?;
    let cfg = setup::join(dir, &path, &bundle.checksum())?;
    let _ = fs::remove_file(&path);
    println!("Configuration written: {}", cfg.display());
    adopt(dir, &opts.instance)?;
    let _ = fs::remove_dir_all(dir.join("pair-join"));
    Ok(())
}

fn sign_join(
    dir: &Path,
    ca_dir: &Path,
    code: &PairCode,
    node_id: &str,
    csr_pem: &str,
    ca_pem: &str,
    own_bundle: &str,
) -> Result<(JoinResponse, Bundle)> {
    let leaf = pair_ca::sign(ca_dir, node_id, csr_pem)?;
    let work = dir.join("pair-join");
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&work)?;
    }
    let crt = work.join("joiner.crt");
    let _ = fs::remove_file(&crt);
    fs::write(&crt, &leaf)?;
    let (pin, _) = crate::tls::node_certificate_summary(&crt, node_id)?;
    let bundle = Bundle {
        version: 1,
        tunnel_id: code.tunnel_id.clone(),
        engine: "tcp-tls".into(),
        direction: code.direction.clone(),
        protocol_version: setup::default_protocol_for(EngineKind::TcpTls),
        role: Role::Forward,
        node_id: code.joiner_id.clone(),
        peer_id: code.listener_id.clone(),
        service_port: code.service_port,
        tunnel_port: code.tunnel_port,
        public: pin,
        server_name: None,
        engine_sha256: None,
    };
    let resp = JoinResponse {
        ok: true,
        certificate_pem: Some(leaf),
        ca_pem: Some(ca_pem.to_string()),
        crl_pem: Some(fs::read_to_string(ca_dir.join("ca.crl"))?),
        peer_bundle: Some(own_bundle.to_string()),
        reason: None,
    };
    Ok((resp, bundle))
}

/// Other node: decode the code, enroll through the listener, write config. `on_verify` receives the
/// short key fingerprint before the request is sent; the listener's user compares it.
pub async fn accept(
    code_text: &str,
    dir: &Path,
    instance: Option<String>,
    location: Option<Location>,
    on_verify: impl FnOnce(&str),
) -> Result<()> {
    let code = PairCode::decode(code_text)?;
    ensure_dir(dir)?;
    precheck(dir, &instance)?;
    let r = accept_inner(&code, dir, &instance, location, on_verify).await;
    if r.is_err() {
        cleanup(dir, &instance);
    }
    r
}

async fn accept_inner(
    code: &PairCode,
    dir: &Path,
    instance: &Option<String>,
    location: Option<Location>,
    on_verify: impl FnOnce(&str),
) -> Result<()> {
    let csr = gen_key_and_csr(dir, &code.joiner_id)?;
    on_verify(&pair_ca::csr_fingerprint(&csr)?);
    let (resp, session) = pair_proto::join(code, &csr).await?;
    let (Some(leaf), Some(ca), Some(crl), Some(peer), Some(session)) = (
        resp.certificate_pem,
        resp.ca_pem,
        resp.crl_pem,
        resp.peer_bundle,
        session,
    ) else {
        bail!("the other server refused the pairing (code used, expired or not approved)");
    };
    let installed = (|| -> Result<()> {
        install_public(dir, &leaf, &ca, &crl)?;
        crate::tls::verify_local_certificate(
            &dir.join("ca.crt"),
            &dir.join("ca.crl"),
            &dir.join("node.crt"),
            &format!("DNS:{}.pair.invalid", code.joiner_id),
        )?;
        setup::init(
            &req(
                dir,
                instance,
                Role::Forward,
                &code.joiner_id,
                &code.listener_id,
                code,
            ),
            None,
        )?;
        let bundle: Bundle = serde_json::from_str(&peer).context("peer bundle is invalid")?;
        ensure!(
            bundle.node_id == code.listener_id && bundle.tunnel_id == code.tunnel_id,
            "peer bundle does not match the code"
        );
        let path = dir.join("peer-bundle.json");
        fs::write(&path, &peer)?;
        let cfg = setup::join(dir, &path, &bundle.checksum())?;
        let _ = fs::remove_file(&path);
        println!("Configuration written: {}", cfg.display());
        if location == Some(Location::Iran) && code.direction == "direct" {
            set_rotation(&cfg, IRAN_ROTATE_SECS)?;
            println!(
                "Session rotation set to {IRAN_ROTATE_SECS} s (this server is in Iran and dials out)."
            );
        }
        adopt(dir, instance)
    })();
    // The listener commits only after this acknowledgement.
    let _ = session.ack(installed.is_ok()).await;
    installed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("pair-flow-{tag}-{:x}", rand::random::<u64>()))
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// `session.json` and `health.json` are one record per *unit process*, so a test that asserts on
    /// them must own its process: `cargo test` runs the whole library in one process with many tests
    /// holding authorized sessions. This re-runs the current test as an isolated child (`--exact`,
    /// its own `RUNTIME_DIRECTORY`) and returns that directory in the child. In the parent it asserts
    /// the child ran this exact test and passed, then returns `None`.
    fn own_process(name: &str, tag: &str) -> Option<PathBuf> {
        const ISOLATED: &str = "BAFT_PAIR_FLOW_OWN_PROCESS";
        if std::env::var_os(ISOLATED).is_some() {
            return Some(PathBuf::from(
                std::env::var_os("RUNTIME_DIRECTORY").expect("the isolated run owns a runtime dir"),
            ));
        }
        let dir = tmp(tag);
        fs::create_dir_all(&dir).expect("the isolated run's runtime directory");
        let exe = std::env::current_exe().expect("the test binary's own path");
        let out = std::process::Command::new(exe)
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(ISOLATED, "1")
            .env("RUNTIME_DIRECTORY", &dir)
            .output()
            .expect("the isolated run of this test");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        // Flush immediately: a later assertion can panic before the buffered stdout is
        // written, which hid the child's real failure in CI (issue: failing Rust test).
        print!("{stdout}{stderr}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let _ = std::io::Write::flush(&mut std::io::stderr());
        let _ = fs::remove_dir_all(&dir);
        assert!(
            out.status.success(),
            "the isolated run of this test failed (status {:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
            out.status.code()
        );
        assert!(
            stdout.contains("1 passed"),
            "the isolated run did not execute this test; its name and the filter drifted: {name}"
        );
        None
    }

    fn read_json_file(path: &std::path::Path) -> Option<serde_json::Value> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn process_alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    fn is_live_state(state: &str) -> bool {
        matches!(
            state,
            "authenticated" | "healthy" | "degraded" | "recovering"
        )
    }

    /// A real service-side process for the reverse restart test. It is killed with SIGKILL and
    /// reaped, so [`Self::stop`] can prove the old pid is gone; `Drop` makes sure a failing test
    /// does not leave the helper running.
    struct SideProcess {
        child: std::process::Child,
        log: PathBuf,
    }

    impl SideProcess {
        fn pid(&self) -> u32 {
            self.child.id()
        }

        fn exited(&mut self) -> Option<std::process::ExitStatus> {
            self.child.try_wait().expect("the service side is waitable")
        }

        fn stop(mut self) -> std::process::ExitStatus {
            let _ = self.child.kill();
            self.child.wait().expect("the service side is reaped")
        }

        fn log(&self) -> String {
            fs::read_to_string(&self.log).unwrap_or_default()
        }
    }

    impl Drop for SideProcess {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Start a reverse side in its own process from the config pairing wrote. The child test loads
    /// that config through the product's loader and calls `apply`. `target` is only the harness's
    /// local-service substitution for the dialing side; the carrier address stays exactly what
    /// pairing wrote.
    fn spawn_side(
        config: &std::path::Path,
        runtime: &std::path::Path,
        entry: &str,
        target: Option<&str>,
    ) -> SideProcess {
        fs::create_dir_all(runtime).expect("the side's runtime directory");
        let log = runtime.join("side.log");
        let log_file = fs::File::create(&log).expect("the side's log file");
        let exe = std::env::current_exe().expect("the test binary's own path");
        let mut command = std::process::Command::new(exe);
        command
            .args(["--exact", entry, "--nocapture", "--test-threads=1"])
            .env("BAFT_PAIR_FLOW_SIDE_CONFIG", config)
            .env("RUNTIME_DIRECTORY", runtime)
            .env_remove("BAFT_PAIR_FLOW_OWN_PROCESS")
            .stdout(std::process::Stdio::from(
                log_file.try_clone().expect("the side's stdout file"),
            ))
            .stderr(std::process::Stdio::from(log_file));
        if let Some(target) = target {
            command.env("BAFT_PAIR_FLOW_SIDE_TARGET", target);
        }
        let child = command.spawn().expect("the reverse side process starts");
        SideProcess { child, log }
    }

    fn spawn_service_side(
        config: &std::path::Path,
        runtime: &std::path::Path,
        target: &str,
    ) -> SideProcess {
        spawn_side(
            config,
            runtime,
            "pair_flow::tests::reverse_service_side_process",
            Some(target),
        )
    }

    fn spawn_public_side(config: &std::path::Path, runtime: &std::path::Path) -> SideProcess {
        spawn_side(
            config,
            runtime,
            "pair_flow::tests::reverse_public_side_process",
            None,
        )
    }

    /// Entry point for the reverse service node's child process. Without the coordinator's
    /// environment it is a no-op, so the ordinary suite runs it as an empty test; with it, the test
    /// binary is re-executed with `--exact` and this runs the real `apply` until the coordinator
    /// kills the process.
    #[test]
    fn reverse_service_side_process() {
        let Ok(config) = std::env::var("BAFT_PAIR_FLOW_SIDE_CONFIG") else {
            return;
        };
        let target = std::env::var("BAFT_PAIR_FLOW_SIDE_TARGET")
            .expect("the service side's harness echo target");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("the service side's runtime");
        runtime.block_on(async move {
            let mut config = crate::config::load(std::path::Path::new(&config))
                .expect("the service side's paired config loads");
            match &mut config {
                crate::config::RuntimeConfig::Forward { target: t, .. } => *t = target,
                _ => panic!("the reverse service side is a forward config"),
            }
            config
                .validate()
                .expect("the service side's config validates");
            if let Err(error) = config.apply().await {
                eprintln!("the reverse service side stopped: {error:#}");
                std::process::exit(1);
            }
        });
    }

    /// Entry point for the reverse public (agent-side) node's child process. Its paired config is
    /// used exactly as pairing wrote it: the carrier listener and ingress are the product's. Only
    /// the harness's echo peer sits behind the service node.
    #[test]
    fn reverse_public_side_process() {
        let Ok(config) = std::env::var("BAFT_PAIR_FLOW_SIDE_CONFIG") else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("the public side's runtime");
        runtime.block_on(async move {
            let config = crate::config::load(std::path::Path::new(&config))
                .expect("the public side's paired config loads");
            assert!(
                matches!(&config, crate::config::RuntimeConfig::Serve { .. }),
                "the reverse public side is a serve config"
            );
            config
                .validate()
                .expect("the public side's config validates");
            if let Err(error) = config.apply().await {
                eprintln!("the reverse public side stopped: {error:#}");
                std::process::exit(1);
            }
        });
    }

    #[tokio::test]
    async fn offer_and_accept_produce_matching_working_configs() {
        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let (da, db) = (tmp("a"), tmp("b"));
        let port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let offer_task = tokio::spawn({
            let da = da.clone();
            async move {
                offer(
                    OfferOptions {
                        dir: da,
                        instance: None,
                        name: "Demo Tunnel".into(),
                        service_port: 9000,
                        tunnel_port: port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Direct,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            }
        });
        let code = rx.await.unwrap();
        assert!(code.starts_with("BAFT1-"));
        let shown = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let s2 = shown.clone();
        accept(&code, &db, None, None, move |v| {
            *s2.lock().unwrap() = v.to_string()
        })
        .await
        .unwrap();
        assert_eq!(shown.lock().unwrap().len(), 14, "verification string shown");
        offer_task.await.unwrap().unwrap();
        let ca: serde_json::Value =
            serde_json::from_slice(&fs::read(da.join("config.json")).unwrap()).unwrap();
        let cb: serde_json::Value =
            serde_json::from_slice(&fs::read(db.join("config.json")).unwrap()).unwrap();
        assert_eq!(ca["mode"], "serve");
        assert_eq!(cb["mode"], "forward");
        assert_eq!(cb["remote"], format!("127.0.0.1:{port}"));
        // each side pins the other's real leaf and its own CA never left its host
        assert!(ca["peer_fingerprint"].as_str().unwrap().len() == 64);
        assert!(cb["peer_fingerprint"].as_str().unwrap().len() == 64);
        assert!(da.join("pair-ca/ca.key").exists());
        assert!(!db.join("pair-ca").exists() && !db.join("ca.key").exists());
        let _ = fs::remove_dir_all(&da);
        let _ = fs::remove_dir_all(&db);
    }

    #[tokio::test]
    async fn unapproved_join_leaves_no_files_on_the_joiner() {
        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let (da, db) = (tmp("na"), tmp("nb"));
        let port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let t = tokio::spawn({
            let da = da.clone();
            async move {
                let _ = offer(
                    OfferOptions {
                        dir: da,
                        instance: None,
                        name: "x".into(),
                        service_port: 9000,
                        tunnel_port: port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Direct,
                    },
                    |_p| async { false },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await;
            }
        });
        let code = rx.await.unwrap();
        assert!(accept(&code, &db, None, None, |_| {}).await.is_err());
        for f in ["node.key", "node.crt", "config.json"] {
            assert!(!db.join(f).exists(), "{f}");
        }
        t.abort();
        let _ = fs::remove_dir_all(&da);
        let _ = fs::remove_dir_all(&db);
    }

    #[tokio::test]
    async fn an_existing_configuration_is_never_overwritten() {
        let d = tmp("pre");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("config.json"), b"{}").unwrap();
        let err = offer(
            OfferOptions {
                dir: d.clone(),
                instance: None,
                name: "x".into(),
                service_port: 9000,
                tunnel_port: 18443,
                host: Some("127.0.0.1".into()),
                direction: Direction::Direct,
            },
            |_p| async { true },
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(format!("{err:#}").contains("already holds"));
        assert_eq!(fs::read(d.join("config.json")).unwrap(), b"{}", "untouched");
        let _ = fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn an_iran_dialer_gets_session_rotation_and_others_do_not() {
        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        for (loc, want) in [
            (Some(Location::Iran), Some(10)),
            (Some(Location::Abroad), None),
        ] {
            let (da, db) = (tmp("la"), tmp("lb"));
            let port = free_port();
            let (tx, rx) = tokio::sync::oneshot::channel::<String>();
            let t = tokio::spawn({
                let da = da.clone();
                async move {
                    offer(
                        OfferOptions {
                            dir: da,
                            instance: None,
                            name: "loc".into(),
                            service_port: 9000,
                            tunnel_port: port,
                            host: Some("127.0.0.1".into()),
                            direction: Direction::Direct,
                        },
                        |_p| async { true },
                        |code| {
                            let _ = tx.send(code.to_string());
                        },
                    )
                    .await
                }
            });
            let code = rx.await.unwrap();
            accept(&code, &db, None, loc, |_| {}).await.unwrap();
            t.await.unwrap().unwrap();
            let cb: serde_json::Value =
                serde_json::from_slice(&fs::read(db.join("config.json")).unwrap()).unwrap();
            assert_eq!(cb["session_rotate_secs"].as_u64(), want, "{loc:?}");
            let ca: serde_json::Value =
                serde_json::from_slice(&fs::read(da.join("config.json")).unwrap()).unwrap();
            assert!(
                ca.get("session_rotate_secs").is_none(),
                "listener never rotates"
            );
            let _ = fs::remove_dir_all(&da);
            let _ = fs::remove_dir_all(&db);
        }
    }

    #[tokio::test]
    async fn reverse_pairing_puts_the_ingress_on_the_listener_and_the_target_on_the_dialer() {
        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let (da, db) = (tmp("ra"), tmp("rb"));
        let port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let t = tokio::spawn({
            let da = da.clone();
            async move {
                offer(
                    OfferOptions {
                        dir: da,
                        instance: None,
                        name: "rev".into(),
                        service_port: 9000,
                        tunnel_port: port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Reverse,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            }
        });
        let code = rx.await.unwrap();
        assert_eq!(PairCode::decode(&code).unwrap().direction, "reverse");
        // an Iran answer must not add rotation, which Reverse cannot use
        accept(&code, &db, None, Some(Location::Iran), |_| {})
            .await
            .unwrap();
        t.await.unwrap().unwrap();
        let read = |d: &Path| -> serde_json::Value {
            serde_json::from_slice(&fs::read(d.join("config.json")).unwrap()).unwrap()
        };
        let (ca, cb) = (read(&da), read(&db));
        assert_eq!(ca["mode"], "serve");
        assert_eq!(ca["ingress"], "127.0.0.1:9000");
        assert!(ca.get("target").is_none());
        assert_eq!(cb["mode"], "forward");
        assert_eq!(cb["target"], "127.0.0.1:9000");
        assert!(cb.get("listen").is_none());
        assert!(cb.get("session_rotate_secs").is_none());
        assert_eq!(cb["remote"], format!("127.0.0.1:{port}"));
        let _ = fs::remove_dir_all(&da);
        let _ = fs::remove_dir_all(&db);
    }

    /// The pairing half and the runtime half must be the same configuration. The tests above read
    /// the two written `config.json` files as raw JSON and check their shape; nothing loaded them
    /// through `config::load`, validated them, or started a tunnel from them, so a pairing write the
    /// runtime cannot read (or a mode/port/pin the two sides disagree on) would pass every test and
    /// only fail on a real host. This one closes that loop in a single process: real pairing, real
    /// loader, real validator, both sides started from the loaded configs, and a byte-exact echo
    /// through the tunnel.
    ///
    /// One harness substitution, because the two hosts of a real pair are two machines: the exit
    /// side's local service (pairing's `target`) is this test's own echo peer, so its address is
    /// replaced after load. Every other field, including the forwarder's `listen` and the tunnel
    /// port it dials, is exactly what pairing wrote.
    ///
    /// It also covers the interruption contract, because a tunnel that only works until the peer
    /// restarts once is not a usable direct pair. After the first byte-exact echo the exit side is
    /// stopped mid-stream and started again from the same file through the same loader, with only
    /// the echo-peer substitution re-applied. The guarantee this asserts is deliberately narrow:
    ///
    /// - the forwarder keeps its listen address and never stops redialing while the exit side is
    ///   away, so recovery is the product's own reconnect path, not a restart of the test;
    /// - the stream that was live at the cut is **not** migrated or resumed — pairing writes
    ///   protocol v2, whose capabilities carry no `ResumeStreams`, so that stream and anything
    ///   written to it after the cut are expected to fail or be dropped and are never asserted to
    ///   complete;
    /// - new traffic after the exit side is back must complete: a second, independent round trip on
    ///   the same forwarder listen address has to be byte-exact.
    ///
    /// The forwarder's own restart is covered the same way, because that is the operator's other
    /// crash path: the whole process goes away and starts again from its file. Nothing is
    /// substituted there — the reloaded forward config is used exactly as pairing wrote it — and a
    /// third byte-exact round trip on the same listen address is required, while the exit side, which
    /// was never stopped, keeps serving. Again no active stream is expected to survive the cut.
    ///
    /// No fallback hides a broken path: if recovery never happens the later round trips are never
    /// attempted successfully and this test fails.
    ///
    /// # Link state across the interruption
    ///
    /// A tunnel an operator cannot trust the status of is not usable either, so this test also reads
    /// the unit's own link-state surface — `health.json` (ADR-0041), the record the agent reports and
    /// the panel shows — at the moments that matter, and requires it to describe the link as it is:
    ///
    /// - while an authorized session is carrying traffic it must be a live state (`authenticated`,
    ///   or a quality state on top of it), never the `connecting` it had before the session existed;
    /// - when the exit side is stopped the surface must become `unavailable` **because the session
    ///   ended**, not because the 5 s publisher tick happened to fire, and it must keep saying so for
    ///   as long as no session exists — a redial loop may not advertise a link it does not have;
    /// - only after a new session is authorized and a post-recovery round trip completes may it report
    ///   a live link again, and `healthy` still requires a real kernel sample (no invented quality).
    ///
    /// Interruption still migrates nothing: the stream live at the cut is expected to fail or be
    /// dropped and is never asserted to complete, while new traffic after recovery must be byte-exact.
    ///
    /// `health.json` is one record per unit process, covering every session that process holds, so it
    /// can only be observed truthfully in a process that owns no other session. `cargo test` runs the
    /// whole library in one process with many tests holding authorized sessions, so this test re-runs
    /// itself as an isolated child (`--exact`, its own `RUNTIME_DIRECTORY`); the assertions below then
    /// describe this pair and nothing else, and the child's result is what the parent asserts.
    #[tokio::test]
    async fn paired_configs_load_through_the_runtime_carry_echoes_recover_and_report_honest_link_state()
     {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }

        const NAME: &str = "pair_flow::tests::paired_configs_load_through_the_runtime_carry_echoes_recover_and_report_honest_link_state";
        // The child owns the unit's runtime directory, so its published link state is this pair's.
        let Some(runtime_dir) = own_process(NAME, "health-own-process") else {
            return;
        };
        let health = || -> Option<serde_json::Value> {
            serde_json::from_slice(&fs::read(runtime_dir.join("health.json")).ok()?).ok()
        };
        let (da, db) = (tmp("la"), tmp("lb"));
        let tunnel_port = free_port();
        // Pairing writes this same port on both sides: the forwarder's user-facing listener and the
        // service node's local target. On two hosts that is no conflict; here the target is
        // substituted below.
        let service_port = free_port();

        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let offer_task = tokio::spawn({
            let da = da.clone();
            async move {
                offer(
                    OfferOptions {
                        dir: da,
                        instance: None,
                        name: "loader loop".into(),
                        service_port,
                        tunnel_port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Direct,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            }
        });
        let code = match rx.await {
            Ok(c) => c,
            Err(_) => {
                // Surface the worker's real failure instead of a bare RecvError.
                let r = tokio::time::timeout(Duration::from_secs(5), offer_task)
                    .await
                    .map(|r| r.unwrap())
                    .unwrap_or_else(|_| panic!("offer hung before announcing the code"));
                panic!("offer failed before announcing the code: {r:?}");
            }
        };
        accept(&code, &db, None, None, |_| {})
            .await
            .expect("pairing accepted");
        offer_task.await.unwrap().expect("pairing offered");

        // The files pairing wrote, read by the loader the runtime itself uses.
        let mut serve = crate::config::load(&da.join("config.json"))
            .expect("the service node's paired config loads through config::load");
        let forward = crate::config::load(&db.join("config.json"))
            .expect("the forwarder's paired config loads through config::load");

        // Loaded values are what pairing emitted, not fields the loader silently defaulted.
        match (&serve, &forward) {
            (
                crate::config::RuntimeConfig::Serve {
                    listen,
                    target,
                    local_id,
                    peer_id,
                    tunnel_id,
                    protocol_version,
                    peer_fingerprint,
                    ca,
                    crl,
                    cert,
                    key,
                    ..
                },
                crate::config::RuntimeConfig::Forward {
                    listen: forward_listen,
                    remote,
                    server_name,
                    local_id: forward_local,
                    peer_id: forward_peer,
                    tunnel_id: forward_tunnel,
                    protocol_version: forward_protocol,
                    peer_fingerprint: forward_pin,
                    ..
                },
            ) => {
                assert_eq!(listen, &format!("0.0.0.0:{tunnel_port}"), "serve listen");
                assert_eq!(target, &format!("127.0.0.1:{service_port}"), "serve target");
                assert_eq!(
                    forward_listen,
                    &format!("127.0.0.1:{service_port}"),
                    "forward listen"
                );
                assert_eq!(
                    remote,
                    &format!("127.0.0.1:{tunnel_port}"),
                    "forward remote"
                );
                assert_eq!(local_id, forward_peer, "ids are mirrored");
                assert_eq!(peer_id, forward_local, "ids are mirrored");
                assert_eq!(tunnel_id, forward_tunnel, "one tunnel");
                assert_eq!(protocol_version, forward_protocol, "one protocol");
                assert_eq!(*protocol_version, crate::authorization::PROTOCOL_V2);
                assert!(!server_name.is_empty(), "forward pins a server name");
                // Each side pins the other's leaf, so both are 64-char digests but not equal.
                assert_eq!(peer_fingerprint.len(), 64);
                assert_eq!(forward_pin.len(), 64);
                assert_ne!(peer_fingerprint, forward_pin);
                let key = key.as_ref().expect("pairing wrote a key path");
                for path in [ca, crl, cert, key] {
                    assert!(
                        path.is_absolute(),
                        "{} is absolute as written",
                        path.display()
                    );
                    assert!(path.exists(), "{} exists as written", path.display());
                }
            }
            _ => panic!("pairing wrote modes other than serve/forward"),
        }

        // The runtime validates before it starts; a pairing write the validator rejects is a bug.
        serve
            .validate()
            .expect("the paired service config passes the runtime validator");
        forward
            .validate()
            .expect("the paired forward config passes the runtime validator");

        // One-process substitution: the exit side's local service is this echo peer.
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut conn, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    loop {
                        match conn.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if conn.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        if let crate::config::RuntimeConfig::Serve { target, .. } = &mut serve {
            *target = echo_addr.to_string();
        }
        serve
            .validate()
            .expect("retargeted service config still validates");

        // Start both sides exactly the way the units do: `apply` on the loaded config.
        let serve_task = tokio::spawn(serve.apply());
        let forward_task = tokio::spawn(forward.apply());

        // Connect to the address pairing gave clients, retrying while the pair comes up.
        let mut client = None;
        for _ in 0..200 {
            match TcpStream::connect(("127.0.0.1", service_port)).await {
                Ok(stream) => {
                    client = Some(stream);
                    break;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        let mut client = client.expect("the paired forwarder did not accept on its listen address");

        let payload: Vec<u8> = (0..32 * 1024).map(|i| (i % 251) as u8).collect();
        let exchange = async {
            client.write_all(&payload).await?;
            client.flush().await?;
            client.shutdown().await?;
            let mut echoed = Vec::new();
            client.read_to_end(&mut echoed).await?;
            Ok::<Vec<u8>, std::io::Error>(echoed)
        };
        let echoed = tokio::time::timeout(Duration::from_secs(30), exchange)
            .await
            .expect("the echo came back through the paired tunnel")
            .expect("the tunnel carried the exchange");
        assert_eq!(echoed.len(), payload.len(), "every byte came back");
        assert_eq!(echoed, payload, "the echo is byte-exact");

        // The published link state, read the way the operator surface reads it. A working tunnel must
        // not still be described by the state it had before the session existed.
        let up = health().expect("the unit publishes health.json while a session is up");
        assert_eq!(
            up["pid"].as_u64(),
            Some(u64::from(std::process::id())),
            "the record belongs to this unit"
        );
        let up_state = up["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            matches!(
                up_state.as_str(),
                "authenticated" | "healthy" | "degraded" | "recovering"
            ),
            "a paired tunnel carrying traffic is published as {up_state:?}, not a live link: {up}"
        );

        // A stream that is live when the exit side disappears. It is not expected to survive: the
        // paired protocol is v2, which has no resume capability, so nothing below may claim it does.
        let mut live = TcpStream::connect(("127.0.0.1", service_port))
            .await
            .expect("the forwarder still accepts while a session is attached");
        live.write_all(&payload[..1024])
            .await
            .expect("the live stream carries its first bytes");
        live.flush().await.expect("the live stream flushes");

        // Synchronise with the unit's own publish clock: the periodic writer runs every 5 s and stamps
        // `sampled_unix`, so waiting for one write to land guarantees the next one is almost a full
        // period away. A state change seen in the second after the cut therefore cannot be the timer —
        // it can only be the session ending. That is the difference between a live surface and one
        // that is merely stale.
        let tick = |h: &serde_json::Value| h["sampled_unix"].clone();
        let first_write = health().map(|h| tick(&h));
        let aligned = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                if let Some(h) = health() {
                    if !first_write.as_ref().is_some_and(|seen| *seen == tick(&h)) {
                        return;
                    }
                }
            }
        })
        .await;
        assert!(
            aligned.is_ok(),
            "the unit did not republish health.json for 7 s; the timer this test synchronises with is gone"
        );
        // Interrupt mid-stream: stop the exit side only. The forwarder is left running on purpose,
        // because recovery has to be its own redial, not a fresh start of the whole pair.
        let cut_at = std::time::Instant::now();
        serve_task.abort();
        let _ = serve_task.await;
        assert!(
            !forward_task.is_finished(),
            "the forwarder must keep running and keep its listen address when the exit side stops"
        );

        // One second of headroom, with the next periodic write ~5 s away: no timer can be the cause.
        let mut dead = None;
        while cut_at.elapsed() < Duration::from_secs(2) {
            if let Some(h) = health() {
                if h["state"] == "unavailable" {
                    dead = Some((h, cut_at.elapsed()));
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (dead, flipped_after) = dead.unwrap_or_else(|| {
            let now = health().map_or_else(|| "<no health.json>".to_owned(), |h| h["state"].to_string());
            panic!(
                "health kept reporting {now} {} ms after the exit side was gone, while no timer could \
                 have rewrote it yet",
                cut_at.elapsed().as_millis()
            )
        });
        let why = dead["reasons"].to_string();
        assert!(
            why.contains("link is down"),
            "an unavailable link must say why: {why}"
        );
        // No session exists now, so no sample may be republished as a fresh "all good", and repeated
        // reads must keep telling the truth while the forwarder redials into nothing.
        for _ in 0..5 {
            let h = health().expect("health.json keeps being published during the outage");
            assert_eq!(
                h["state"], "unavailable",
                "the surface claims a live link ({}) while no session exists",
                h["state"]
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        // The active stream is not migrated. Written post-cut, its bytes must not come back as a
        // completed round trip; a clean failure or a dropped connection is the documented outcome.
        let marker = b"written-after-the-cut";
        let after_cut = async {
            let _ = live.write_all(marker).await;
            let mut back = Vec::new();
            let _ = live.read_to_end(&mut back).await;
            back
        };
        let back = tokio::time::timeout(Duration::from_secs(10), after_cut)
            .await
            .expect("the dead stream ends instead of hanging the client");
        assert!(
            !back.ends_with(marker),
            "a stream cut mid-flight must not be resumed or echo traffic written after the cut"
        );

        // Start the exit side again from the very same file, through the same loader, with only the
        // harness's echo-peer substitution re-applied. Nothing about reconnect is hand-wired here.
        let mut restarted = crate::config::load(&da.join("config.json"))
            .expect("the paired config still loads after the interruption");
        if let crate::config::RuntimeConfig::Serve { target, .. } = &mut restarted {
            *target = echo_addr.to_string();
        }
        restarted
            .validate()
            .expect("the reloaded service config still validates");
        let restarted_task = tokio::spawn(restarted.apply());

        // The obligation is on new traffic: retry real round trips on the same listen address until
        // one completes byte-exactly, and fail if that never happens. Each attempt is an actual
        // connection, write and read; nothing here papers over a session that does not come back.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut attempts = 0usize;
        let recovered = loop {
            attempts += 1;
            let attempt = async {
                let mut client = TcpStream::connect(("127.0.0.1", service_port)).await?;
                client.write_all(&payload).await?;
                client.flush().await?;
                client.shutdown().await?;
                let mut echoed = Vec::new();
                client.read_to_end(&mut echoed).await?;
                Ok::<Vec<u8>, std::io::Error>(echoed)
            };
            if let Ok(Ok(echoed)) = tokio::time::timeout(Duration::from_secs(15), attempt).await {
                if echoed == payload {
                    break Some(echoed);
                }
            }
            assert!(
                !forward_task.is_finished(),
                "the forwarder stopped after {attempts} attempts; it must keep redialing"
            );
            if std::time::Instant::now() >= deadline {
                break None;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let echoed = recovered.unwrap_or_else(|| {
            panic!("no byte-exact echo after the exit side restarted: {attempts} attempts in 60s")
        });
        assert_eq!(
            echoed.len(),
            payload.len(),
            "every byte came back after recovery"
        );
        assert_eq!(echoed, payload, "the post-recovery echo is byte-exact");
        assert!(
            !restarted_task.is_finished(),
            "the restarted exit side serves the recovered session"
        );

        // Only now — after a new session carried a real round trip — may the surface report a live
        // link, and it may not report quality it has no sample for.
        let recovered = health().expect("the unit publishes health.json after recovery");
        let state = recovered["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            matches!(
                state.as_str(),
                "authenticated" | "healthy" | "degraded" | "recovering"
            ),
            "after recovered traffic the surface still reports {state:?}: {recovered}"
        );
        assert!(
            state != "healthy" || recovered["rtt_ms"].is_number(),
            "healthy without a kernel sample would be invented quality: {recovered}"
        );
        eprintln!(
            "link state: carrying traffic -> {up_state}; {} ms after the cut -> unavailable; after the \
             recovered echo -> {state}",
            flipped_after.as_millis()
        );

        // The forwarder's own crash path: the whole process goes away and starts again from its
        // file while the exit side keeps running. A fresh forwarder has no session at all, so this
        // exercises `apply`'s startup route rather than the redial loop, and the file is used exactly
        // as pairing wrote it — nothing is substituted on this side.
        forward_task.abort();
        let _ = forward_task.await;
        assert!(
            !restarted_task.is_finished(),
            "the exit side keeps serving when the forwarder stops"
        );
        let forward_again = crate::config::load(&db.join("config.json"))
            .expect("the forwarder's paired config still loads after its own restart");
        forward_again
            .validate()
            .expect("the reloaded forward config still validates");
        let forward_again_task = tokio::spawn(forward_again.apply());

        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut attempts = 0usize;
        let recovered = loop {
            attempts += 1;
            let attempt = async {
                let mut client = TcpStream::connect(("127.0.0.1", service_port)).await?;
                client.write_all(&payload).await?;
                client.flush().await?;
                client.shutdown().await?;
                let mut echoed = Vec::new();
                client.read_to_end(&mut echoed).await?;
                Ok::<Vec<u8>, std::io::Error>(echoed)
            };
            if let Ok(Ok(echoed)) = tokio::time::timeout(Duration::from_secs(15), attempt).await {
                if echoed == payload {
                    break Some(echoed);
                }
            }
            assert!(
                !forward_again_task.is_finished(),
                "the restarted forwarder stopped after {attempts} attempts"
            );
            assert!(
                !restarted_task.is_finished(),
                "the exit side stopped while the forwarder was restarting"
            );
            if std::time::Instant::now() >= deadline {
                break None;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let echoed = recovered.unwrap_or_else(|| {
            panic!("no byte-exact echo after the forwarder restarted: {attempts} attempts in 60s")
        });
        assert_eq!(
            echoed.len(),
            payload.len(),
            "every byte came back after the forwarder restart"
        );
        assert_eq!(
            echoed, payload,
            "the echo after the forwarder restart is byte-exact"
        );

        // Every serve handle was stopped and awaited above; clean up the rest.
        restarted_task.abort();
        forward_again_task.abort();
        echo_task.abort();
        let _ = restarted_task.await;
        let _ = forward_again_task.await;
        let _ = echo_task.await;
        let _ = fs::remove_dir_all(&da);
        let _ = fs::remove_dir_all(&db);
    }

    /// `session.json` (ADR-0022) is the unit's own answer to "is a peer session authorized right
    /// now". A record that names a session which has already ended is worse than no record: an
    /// operator reads a `tunnel_id`/`peer_id` next to a count and takes it for a live connection.
    /// This test pins the two ways that used to happen:
    ///
    /// - a session ended while another one on the same unit survived, and the record was rewritten
    ///   from the *departing* mark, so it carried that session's ids next to the surviving count —
    ///   identity and count described different sessions;
    /// - the exit side kept its session mark until after it had drained the leftover streams of a
    ///   carrier that was already gone, so a dead carrier still counted as a session.
    ///
    /// Two independent direct `tcp-tls` pairs are created with the product's own pairing, every
    /// generated file is loaded through `config::load`, and a byte-exact echo is carried through
    /// each. One pair is then stopped completely while the other keeps running: the live record has
    /// to name the surviving pair and count exactly the sessions that are still held. Next the
    /// survivor's forwarder is stopped mid-stream: nothing may be named once that carrier is gone,
    /// and only after the forwarder is back and a fresh byte-exact echo has flowed may a live session
    /// be named again.
    ///
    /// Interruption migrates nothing: pairing writes protocol v2, whose capabilities carry no
    /// `ResumeStreams`, so the stream live at a cut is expected to fail or be dropped and is never
    /// asserted to complete, while the post-recovery round trip must be byte-exact.
    #[tokio::test]
    async fn paired_configs_publish_only_sessions_that_are_still_there() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        const NAME: &str =
            "pair_flow::tests::paired_configs_publish_only_sessions_that_are_still_there";
        // The child owns the unit's runtime directory, so its session record is these pairs'.
        let Some(runtime_dir) = own_process(NAME, "session-own-process") else {
            return;
        };
        let record = || -> Option<serde_json::Value> {
            serde_json::from_slice(&fs::read(runtime_dir.join("session.json")).ok()?).ok()
        };
        let pid = u64::from(std::process::id());

        // The product's own pairing, twice: two tunnels served by this one unit process.
        async fn pair(da: &Path, db: &Path, name: &str, tunnel_port: u16, service_port: u16) {
            let (tx, rx) = tokio::sync::oneshot::channel::<String>();
            let offered = {
                let da = da.to_path_buf();
                let name = name.to_owned();
                tokio::spawn(async move {
                    offer(
                        OfferOptions {
                            dir: da,
                            instance: None,
                            name,
                            service_port,
                            tunnel_port,
                            host: Some("127.0.0.1".into()),
                            direction: Direction::Direct,
                        },
                        |_p| async { true },
                        |code| {
                            let _ = tx.send(code.to_string());
                        },
                    )
                    .await
                })
            };
            let code = rx.await.unwrap();
            accept(&code, db, None, None, |_| {})
                .await
                .expect("pairing accepted");
            offered.await.unwrap().expect("pairing offered");
        }

        let (ka, kb, pa, pb) = (tmp("ka"), tmp("kb"), tmp("pa"), tmp("pb"));
        let (keeper_tunnel_port, keeper_service_port) = (free_port(), free_port());
        let (parting_tunnel_port, parting_service_port) = (free_port(), free_port());
        pair(
            &ka,
            &kb,
            "keeper loop",
            keeper_tunnel_port,
            keeper_service_port,
        )
        .await;
        pair(
            &pa,
            &pb,
            "parting loop",
            parting_tunnel_port,
            parting_service_port,
        )
        .await;

        // The files pairing wrote, read by the loader the runtime itself uses.
        let mut keeper_serve = crate::config::load(&ka.join("config.json"))
            .expect("the surviving service node's paired config loads");
        let keeper_forward = crate::config::load(&kb.join("config.json"))
            .expect("the surviving forwarder's paired config loads");
        let mut parting_serve = crate::config::load(&pa.join("config.json"))
            .expect("the departing service node's paired config loads");
        let parting_forward = crate::config::load(&pb.join("config.json"))
            .expect("the departing forwarder's paired config loads");
        for config in [
            &keeper_serve,
            &keeper_forward,
            &parting_serve,
            &parting_forward,
        ] {
            config
                .validate()
                .expect("a paired config passes the runtime validator");
        }
        let keeper_tunnel = match &keeper_serve {
            crate::config::RuntimeConfig::Serve { tunnel_id, .. } => tunnel_id.clone(),
            _ => panic!("pairing wrote a forward mode for the service node"),
        };
        let parting_tunnel = match &parting_serve {
            crate::config::RuntimeConfig::Serve { tunnel_id, .. } => tunnel_id.clone(),
            _ => panic!("pairing wrote a forward mode for the service node"),
        };
        assert_ne!(
            keeper_tunnel, parting_tunnel,
            "two pairings are two tunnels; the record cannot name the survivor otherwise"
        );

        // The one harness substitution, because the two hosts of a real pair are two machines: each
        // exit side's local service is this process's echo peer.
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut conn, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    loop {
                        match conn.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if conn.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        for config in [&mut keeper_serve, &mut parting_serve] {
            if let crate::config::RuntimeConfig::Serve { target, .. } = config {
                *target = echo_addr.to_string();
            }
            config
                .validate()
                .expect("a retargeted service config still validates");
        }

        // Real round trips on the address pairing gave clients, retried while a pair comes up. Each
        // attempt is an actual connection, write and read; nothing here papers over a dead path.
        async fn round_trip(port: u16, payload: &[u8]) -> std::io::Result<Vec<u8>> {
            let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
            client.write_all(payload).await?;
            client.flush().await?;
            client.shutdown().await?;
            let mut echoed = Vec::new();
            client.read_to_end(&mut echoed).await?;
            Ok(echoed)
        }
        async fn byte_exact_echo(port: u16, payload: &[u8]) -> Vec<u8> {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                if let Ok(Ok(echoed)) =
                    tokio::time::timeout(Duration::from_secs(15), round_trip(port, payload)).await
                {
                    if echoed == payload {
                        return echoed;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "no byte-exact echo on the paired forwarder's listen address within 60 s"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }

        let payload: Vec<u8> = (0..8 * 1024).map(|i| (i % 251) as u8).collect();
        let keeper_serve_task = tokio::spawn(keeper_serve.apply());
        let keeper_forward_task = tokio::spawn(keeper_forward.apply());
        let parting_serve_task = tokio::spawn(parting_serve.apply());
        let parting_forward_task = tokio::spawn(parting_forward.apply());
        assert_eq!(
            byte_exact_echo(keeper_service_port, &payload).await,
            payload,
            "the surviving pair carries a byte-exact echo"
        );
        assert_eq!(
            byte_exact_echo(parting_service_port, &payload).await,
            payload,
            "the departing pair carries a byte-exact echo"
        );

        // Both pairs are live, so the unit holds four authorized sessions: the forwarder and the exit
        // side of each.
        let both = record().expect("session.json is published while sessions are authorized");
        assert_eq!(
            both["pid"].as_u64(),
            Some(pid),
            "the record belongs to this unit"
        );
        assert_eq!(both["state"], "authorized");
        assert_eq!(
            both["authorized_sessions"], 4,
            "both pairs hold two sessions each: {both}"
        );

        // Stop the departing pair completely. Its marks are released while the other pair's two stay
        // held, which is exactly the case the record used to get wrong. A stopped forwarder's session
        // task only notices its carrier died once the socket is gone, so let the record settle on the
        // sessions that remain; after that nothing rewrites the file until a session changes again, so
        // what is read here is what an operator would read.
        parting_serve_task.abort();
        parting_forward_task.abort();
        let _ = parting_serve_task.await;
        let _ = parting_forward_task.await;
        let settle = std::time::Instant::now() + Duration::from_secs(5);
        let mut survived = record();
        while std::time::Instant::now() < settle {
            if survived
                .as_ref()
                .is_some_and(|published| published["authorized_sessions"] == 2)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            survived = record();
        }
        let survived = survived.unwrap_or_else(|| {
            panic!("session.json disappeared while the surviving pair still holds two sessions")
        });
        assert_eq!(survived["pid"].as_u64(), Some(pid));
        assert_eq!(survived["state"], "authorized");
        assert_eq!(
            survived["authorized_sessions"], 2,
            "the count is the sessions that are still held: {survived}"
        );
        assert_eq!(
            survived["tunnel_id"],
            keeper_tunnel.as_str(),
            "the record names a session that has left: {survived}"
        );
        assert!(
            survived["peer_id"]
                .as_str()
                .is_some_and(|peer| !peer.is_empty()),
            "the surviving session's identity is published with its count: {survived}"
        );

        // A stream that is live when the surviving pair's carrier dies. v2 pairing has no resume
        // capability, so this stream is expected to fail; it must not carry traffic after the cut.
        let mut live = TcpStream::connect(("127.0.0.1", keeper_service_port))
            .await
            .expect("the surviving forwarder still accepts");
        live.write_all(&payload[..1024])
            .await
            .expect("the live stream carries its first bytes");
        live.flush().await.expect("the live stream flushes");
        let mut first = vec![0u8; 1024];
        tokio::time::timeout(Duration::from_secs(15), live.read_exact(&mut first))
            .await
            .expect("the live stream echoes before the cut")
            .expect("the live stream carries its echo");
        assert_eq!(
            first,
            payload[..1024],
            "the live stream is byte-exact before the cut"
        );

        // The exit side is the part that has to let go: stopping the forwarder kills the carrier the
        // exit node is serving, so that node's own mark has to be released before it drains the
        // carrier's leftover streams. No session is left, so no record may be left either.
        keeper_forward_task.abort();
        let _ = keeper_forward_task.await;
        let mut left_behind = None;
        let quiet = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < quiet {
            match record() {
                None => {
                    left_behind = None;
                    break;
                }
                Some(published) => left_behind = Some(published),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if let Some(published) = left_behind {
            panic!("session.json still names a session after both carriers were gone: {published}");
        }

        // The stream cut mid-flight is not migrated: bytes written to it after the cut must not come
        // back as a completed round trip; a clean failure or a dropped connection is the outcome.
        let marker = b"written-after-the-cut";
        let after_cut = async {
            let _ = live.write_all(marker).await;
            let mut back = Vec::new();
            let _ = live.read_to_end(&mut back).await;
            back
        };
        let back = tokio::time::timeout(Duration::from_secs(10), after_cut)
            .await
            .expect("the dead stream ends instead of hanging the client");
        assert!(
            !back.ends_with(marker),
            "a stream cut mid-flight must not be resumed or echo traffic written after the cut"
        );

        // The forwarder comes back from the very same file through the same loader; the exit side,
        // which was never stopped, keeps serving. The obligation is on new traffic.
        let keeper_again = crate::config::load(&kb.join("config.json"))
            .expect("the surviving forwarder's config still loads after its own restart");
        keeper_again
            .validate()
            .expect("the reloaded forward config still validates");
        let keeper_again_task = tokio::spawn(keeper_again.apply());
        assert_eq!(
            byte_exact_echo(keeper_service_port, &payload).await,
            payload,
            "the post-recovery echo is byte-exact"
        );

        // Only now — once a session is back and has carried a real round trip — may the record name a
        // live session again, and it must name only the pair that is still there.
        let after = record().expect("session.json is published again once a session is back");
        assert_eq!(after["pid"].as_u64(), Some(pid));
        assert_eq!(after["state"], "authorized");
        assert_eq!(
            after["tunnel_id"],
            keeper_tunnel.as_str(),
            "the recovered record names the surviving pair: {after}"
        );
        assert_eq!(
            after["authorized_sessions"], 2,
            "the exit side and the forwarder hold one session each again: {after}"
        );
        eprintln!(
            "session record: two pairs -> {} sessions; after the departing pair left -> {} session \
             named {} (survivor {}); after the recovered echo -> {} sessions named {}",
            both["authorized_sessions"],
            survived["authorized_sessions"],
            survived["tunnel_id"],
            keeper_tunnel,
            after["authorized_sessions"],
            after["tunnel_id"]
        );

        keeper_serve_task.abort();
        keeper_again_task.abort();
        echo_task.abort();
        let _ = keeper_serve_task.await;
        let _ = keeper_again_task.await;
        let _ = echo_task.await;
        for dir in [&ka, &kb, &pa, &pb] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// `session.json` (ADR-0022) is the unit's own answer to "is a peer session authorized right
    /// now". The direct test above pins that for direct pairs; Reverse (ADR-0021) publishes the same
    /// record from a different pair of code paths: the public node's *ingress* loop opens a mark on
    /// the carrier the service node dialed out, and the service node's supervisor
    /// (`supervise_reverse_service`) opens a mark and hands it to the serving loop. Nothing started a
    /// reverse pair from paired configs and read the published surface, so a reverse unit could
    /// still name a session whose carrier is gone.
    ///
    /// This test pairs one reverse `tcp-tls` tunnel with the product's own `offer`/`accept`, loads
    /// both written configs through `config::load`, starts both sides with the real `apply`, and
    /// carries a byte-exact echo from the public node's `ingress` port to the service node's
    /// `target`. With the pair live the record must name this tunnel and count both sides' sessions.
    /// The link in the middle of the carrier path is then cut mid-stream while both units stay
    /// alive, which is what a network loss looks like: the record must stop naming this session —
    /// identity and count agree, and nothing survives, so nothing may be named — and it may name a
    /// live session again only after the link is back, the service node has redialed on its own,
    /// *and* a fresh post-recovery echo has actually flowed, with both sides' sessions counted
    /// again.
    ///
    /// Because this reverse pair is the unit's only pair, the departing session has no survivor to
    /// be republished from; the survivor-republication case belongs to the direct test above.
    ///
    /// Interruption migrates nothing: pairing writes protocol v2, whose capabilities carry no
    /// `ResumeStreams`, so the stream live at the cut is expected to fail or be dropped and is never
    /// asserted to complete — a byte written to it after the cut may not come back. Traffic during
    /// the outage is likewise expected to fail while no carrier exists, while the post-recovery
    /// round trip must be byte-exact.
    ///
    /// Two harness substitutions, because the two hosts of a real pair are two machines and their
    /// network is not: the service node's local service (pairing's `target`) is this test's own echo
    /// peer, and the carrier path (pairing's `remote`) is a link this test can cut. Every other
    /// field, including the public node's `ingress` and `listen` and the service node's identity, is
    /// exactly what pairing wrote.
    ///
    /// `session.json` is one record per unit process, covering every session that process holds, so
    /// it can only be observed truthfully in a process that owns no other session; like the direct
    /// test, this one re-runs itself as an isolated child (`own_process`) and asserts the child ran
    /// this exact test and passed.
    #[tokio::test]
    async fn paired_reverse_configs_publish_only_sessions_that_still_have_a_carrier() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        const NAME: &str = "pair_flow::tests::paired_reverse_configs_publish_only_sessions_that_still_have_a_carrier";
        // The child owns the unit's runtime directory, so its session record is this pair's.
        let Some(runtime_dir) = own_process(NAME, "reverse-session-own-process") else {
            return;
        };
        let record = || -> Option<serde_json::Value> {
            serde_json::from_slice(&fs::read(runtime_dir.join("session.json")).ok()?).ok()
        };
        let pid = u64::from(std::process::id());

        // The product's own pairing, in Reverse: the public node owns the ingress listener, the
        // service node dials out and owns the target.
        let (public_dir, service_dir) = (tmp("rpub"), tmp("rsvc"));
        let carrier_port = free_port();
        let ingress_port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let offered = {
            let dir = public_dir.clone();
            tokio::spawn(async move {
                offer(
                    OfferOptions {
                        dir,
                        instance: None,
                        name: "reverse loop".into(),
                        service_port: ingress_port,
                        tunnel_port: carrier_port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Reverse,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            })
        };
        let code = rx.await.unwrap();
        assert_eq!(
            PairCode::decode(&code).unwrap().direction,
            "reverse",
            "the pairing code is a reverse one"
        );
        accept(&code, &service_dir, None, None, |_| {})
            .await
            .expect("reverse pairing accepted");
        offered.await.unwrap().expect("reverse pairing offered");

        // The files pairing wrote, read by the loader the runtime itself uses.
        let public = crate::config::load(&public_dir.join("config.json"))
            .expect("the reverse public node's paired config loads");
        let mut service = crate::config::load(&service_dir.join("config.json"))
            .expect("the reverse service node's paired config loads");
        for config in [&public, &service] {
            config
                .validate()
                .expect("a paired reverse config passes the runtime validator");
        }
        let tunnel_id = match &public {
            crate::config::RuntimeConfig::Serve {
                tunnel_id,
                ingress,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert_eq!(
                    ingress,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the user-facing ingress on the public node"
                );
                tunnel_id.clone()
            }
            _ => panic!("reverse pairing wrote a forward mode for the public node"),
        };
        match &service {
            crate::config::RuntimeConfig::Forward {
                target,
                listen,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert!(
                    listen.is_empty(),
                    "a reverse service node has no ingress listener"
                );
                assert_eq!(
                    target,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the local service on the dialing node"
                );
            }
            _ => panic!("reverse pairing wrote a serve mode for the service node"),
        }

        // The harness substitutions: the service node's local service is this process's echo peer,
        // and the carrier path runs through a link this test can cut (below).
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut conn, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    loop {
                        match conn.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if conn.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        // A cuttable link in the middle of the carrier path. Bytes are relayed verbatim; a cut
        // closes both halves at once while both units stay alive, so the outage is a network loss
        // and the recovery is the product's own reconnect path.
        let proxy_addr = free_port();
        let (link_up, _link_up_rx) = tokio::sync::watch::channel(true);
        let (cut, _cut_rx) = tokio::sync::broadcast::channel::<()>(8);
        let carrier = std::net::SocketAddr::from(([127, 0, 0, 1], carrier_port));
        let proxy_task = {
            let link_up = link_up.clone();
            let mut up = link_up.subscribe();
            let cuts = cut.clone();
            tokio::spawn(async move {
                loop {
                    if !*up.borrow() {
                        if up.changed().await.is_err() {
                            break;
                        }
                        continue;
                    }
                    let listener = loop {
                        match TcpListener::bind(("127.0.0.1", proxy_addr)).await {
                            Ok(listener) => break listener,
                            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                        }
                    };
                    let mut crossed = cuts.subscribe();
                    loop {
                        tokio::select! {
                            accepted = listener.accept() => {
                                let Ok((mut inbound, _)) = accepted else { continue };
                                // Subscribe before checking the link: a cut is always a `false`
                                // followed by a broadcast, so either the check sees it or the
                                // broadcast reaches this relay.
                                let mut cut_here = cuts.subscribe();
                                let up_here = link_up.subscribe();
                                tokio::spawn(async move {
                                    if !*up_here.borrow() {
                                        return;
                                    }
                                    let Ok(mut outbound) = TcpStream::connect(carrier).await else {
                                        return;
                                    };
                                    tokio::select! {
                                        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {},
                                        _ = cut_here.recv() => {},
                                    }
                                });
                            }
                            _ = crossed.recv() => break,
                        }
                    }
                }
            })
        };
        if let crate::config::RuntimeConfig::Forward { target, remote, .. } = &mut service {
            *target = echo_addr.to_string();
            *remote = format!("127.0.0.1:{proxy_addr}");
        }
        service
            .validate()
            .expect("a retargeted reverse service config still validates");

        // Real round trips on the address pairing gave users, retried while a carrier comes up.
        async fn round_trip(port: u16, payload: &[u8]) -> std::io::Result<Vec<u8>> {
            let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
            client.write_all(payload).await?;
            client.flush().await?;
            client.shutdown().await?;
            let mut echoed = Vec::new();
            client.read_to_end(&mut echoed).await?;
            Ok(echoed)
        }
        async fn byte_exact_echo(port: u16, payload: &[u8]) -> Vec<u8> {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                if let Ok(Ok(echoed)) =
                    tokio::time::timeout(Duration::from_secs(15), round_trip(port, payload)).await
                {
                    if echoed == payload {
                        return echoed;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "no byte-exact echo on the reverse pair's ingress within 60 s"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }

        let payload: Vec<u8> = (0..8 * 1024).map(|i| (i % 251) as u8).collect();
        let public_task = tokio::spawn(public.apply());
        let service_task = tokio::spawn(service.apply());
        assert_eq!(
            byte_exact_echo(ingress_port, &payload).await,
            payload,
            "the reverse pair carries a byte-exact echo"
        );

        // Both sides of the live pair hold one session each: the public node's ingress loop and the
        // service node's supervisor.
        let live =
            record().expect("session.json is published while reverse sessions are authorized");
        assert_eq!(
            live["pid"].as_u64(),
            Some(pid),
            "the record belongs to this unit"
        );
        assert_eq!(live["state"], "authorized");
        assert_eq!(
            live["tunnel_id"],
            tunnel_id.as_str(),
            "the record names this reverse tunnel: {live}"
        );
        assert_eq!(
            live["authorized_sessions"], 2,
            "the public ingress and the service node hold one session each: {live}"
        );
        assert!(
            live["peer_id"]
                .as_str()
                .is_some_and(|peer| !peer.is_empty()),
            "identity is published with the count: {live}"
        );

        // A stream that is live when the carrier dies. v2 pairing has no resume capability, so this
        // stream is expected to fail; it must not carry traffic after the cut.
        let mut live_stream = TcpStream::connect(("127.0.0.1", ingress_port))
            .await
            .expect("the reverse ingress still accepts");
        live_stream
            .write_all(&payload[..1024])
            .await
            .expect("the live stream carries its first bytes");
        live_stream.flush().await.expect("the live stream flushes");
        let mut first = vec![0u8; 1024];
        tokio::time::timeout(Duration::from_secs(15), live_stream.read_exact(&mut first))
            .await
            .expect("the live stream echoes before the cut")
            .expect("the live stream carries its echo");
        assert_eq!(
            first,
            payload[..1024],
            "the live stream is byte-exact before the cut"
        );

        // The carrier ends mid-stream: the link stops carrying bytes and both ends see it close.
        // Both units stay alive, so each one's own loop has to let go of its mark instead of
        // publishing a carrier that no longer exists.
        let _ = link_up.send(false);
        let _ = cut.send(());
        let mut left_behind = None;
        let quiet = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < quiet {
            match record() {
                None => {
                    left_behind = None;
                    break;
                }
                Some(published) => left_behind = Some(published),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if let Some(published) = left_behind {
            panic!(
                "session.json still names a reverse session after its only carrier was gone: \
                 {published}"
            );
        }

        // The stream cut mid-flight is not migrated: bytes written to it after the cut must not come
        // back as a completed round trip; a clean failure or a dropped connection is the outcome.
        let marker = b"written-after-the-cut";
        let after_cut = async {
            let _ = live_stream.write_all(marker).await;
            let mut back = Vec::new();
            let _ = live_stream.read_to_end(&mut back).await;
            back
        };
        let back = tokio::time::timeout(Duration::from_secs(10), after_cut)
            .await
            .expect("the dead stream ends instead of hanging the client");
        // The pre-cut write read back before the cut is the only traffic this carrier ever carried,
        // so nothing may return here at all: a partial echo is as much a post-cut delivery as a
        // complete one.
        assert!(
            back.is_empty(),
            "a stream cut mid-flight must not be resumed or echo traffic written after the cut: \
             {back:?}"
        );

        // The link comes back. The service node, which was never stopped, redials through its own
        // supervisor and the public node accepts a fresh carrier; nothing is restarted by the test.
        // The obligation is on new traffic.
        let _ = link_up.send(true);
        assert_eq!(
            byte_exact_echo(ingress_port, &payload).await,
            payload,
            "the post-recovery echo is byte-exact"
        );

        // Only now — once a session is back and has carried a real round trip — may the record name a
        // live session again, and it must count both sides of the reverse pair.
        let after = record().expect("session.json is published again once a session is back");
        assert_eq!(after["pid"].as_u64(), Some(pid));
        assert_eq!(after["state"], "authorized");
        assert_eq!(
            after["tunnel_id"],
            tunnel_id.as_str(),
            "the recovered record names this reverse tunnel: {after}"
        );
        assert_eq!(
            after["authorized_sessions"], 2,
            "the public ingress and the service node hold one session each again: {after}"
        );
        assert!(
            after["peer_id"]
                .as_str()
                .is_some_and(|peer| !peer.is_empty()),
            "identity is published with the recovered count: {after}"
        );
        eprintln!(
            "reverse session record: live pair -> {} sessions named {}; after the carrier was cut \
             -> nothing named; after the recovered echo -> {} sessions named {}",
            live["authorized_sessions"],
            live["tunnel_id"],
            after["authorized_sessions"],
            after["tunnel_id"]
        );

        public_task.abort();
        service_task.abort();
        echo_task.abort();
        proxy_task.abort();
        let _ = public_task.await;
        let _ = service_task.await;
        let _ = echo_task.await;
        let _ = proxy_task.await;
        for dir in [&public_dir, &service_dir] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// The reverse pair above proves that `session.json` follows a *carrier* that comes and goes
    /// while both units stay alive, but it never restarts a process and never reads `health.json`.
    /// The reverse service node is the dialing (forwarder) side, so its crash and restart is the
    /// process-level interruption an operator actually sees: the carrier socket dies with the
    /// process and the public node must stop claiming a link, then accept a fresh one.
    ///
    /// This test runs that service node as a real child process with its own `RUNTIME_DIRECTORY`,
    /// so its `session.json`/`health.json` are its own, and proves the restart is real: the old pid
    /// is killed with SIGKILL and reaped, the new pid is different and alive, and the public node's
    /// records move through the whole cycle. Nothing is hand-wired for recovery: the child loads the
    /// paired config through the product's loader, `apply` is the product's own path, and pairing's
    /// carrier address is used unchanged (only the harness's echo peer is substituted).
    ///
    /// The public node's `health.json` is the record the agent and panel read. It is asserted at the
    /// three moments that matter:
    ///
    /// - with an authorized session carrying traffic: a live state, never `connecting`;
    /// - after the service process is gone: `unavailable` with `link is down` within one second,
    ///   synchronized against the 5 s publisher tick so the timer cannot be the cause, and it keeps
    ///   saying so while no session exists; `session.json` may not name the dead session;
    /// - only after the restarted process has established a new session and carried a fresh
    ///   byte-exact echo: a live state again, and `healthy` still requires a real kernel sample.
    ///
    /// The dead process's last files are still on disk; the test proves the reader rejects them
    /// (`observe::read` checks that the writer pid is alive), so a stale `authenticated` record is
    /// not mistaken for a live link. The public unit's cumulative `sessions_total` must also count
    /// the recovered session, proving the counter moved rather than the test only reading old state.
    ///
    /// Scope: single host, loopback carrier, self-signed pairing material created by `offer`/`accept`
    /// in temp dirs. This is not two-host evidence, not a real certificate deployment and not a LAB
    /// run; it is the same process-level restart semantics on one machine.
    #[tokio::test]
    async fn paired_reverse_configs_recover_and_report_honest_link_state_after_the_service_process_restarts()
     {
        use std::os::unix::process::ExitStatusExt;
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        const NAME: &str = "pair_flow::tests::paired_reverse_configs_recover_and_report_honest_link_state_after_the_service_process_restarts";
        // The public node stays in this process and owns the runtime directory, so its record is
        // this pair's. The service node gets its own directory inside it.
        let Some(runtime_dir) = own_process(NAME, "reverse-restart-own-process") else {
            return;
        };
        let record =
            || -> Option<serde_json::Value> { read_json_file(&runtime_dir.join("session.json")) };
        let health =
            || -> Option<serde_json::Value> { read_json_file(&runtime_dir.join("health.json")) };
        let pid = u64::from(std::process::id());

        // The product's own pairing, in Reverse: the public node owns the ingress listener, the
        // service node dials out and owns the target.
        let (public_dir, service_dir) = (tmp("rrs-pub"), tmp("rrs-svc"));
        let carrier_port = free_port();
        let ingress_port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let offered = {
            let dir = public_dir.clone();
            tokio::spawn(async move {
                offer(
                    OfferOptions {
                        dir,
                        instance: None,
                        name: "reverse restart loop".into(),
                        service_port: ingress_port,
                        tunnel_port: carrier_port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Reverse,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            })
        };
        let code = rx.await.unwrap();
        assert_eq!(
            PairCode::decode(&code).unwrap().direction,
            "reverse",
            "the pairing code is a reverse one"
        );
        accept(&code, &service_dir, None, None, |_| {})
            .await
            .expect("reverse pairing accepted");
        offered.await.unwrap().expect("reverse pairing offered");

        // The files pairing wrote, read by the loader the runtime itself uses.
        let public = crate::config::load(&public_dir.join("config.json"))
            .expect("the reverse public node's paired config loads");
        let service = crate::config::load(&service_dir.join("config.json"))
            .expect("the reverse service node's paired config loads");
        for config in [&public, &service] {
            config
                .validate()
                .expect("a paired reverse config passes the runtime validator");
        }
        let tunnel_id = match &public {
            crate::config::RuntimeConfig::Serve {
                tunnel_id,
                ingress,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert_eq!(
                    ingress,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the user-facing ingress on the public node"
                );
                tunnel_id.clone()
            }
            _ => panic!("reverse pairing wrote a forward mode for the public node"),
        };
        match &service {
            crate::config::RuntimeConfig::Forward {
                target,
                remote,
                listen,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert!(
                    listen.is_empty(),
                    "a reverse service node has no ingress listener"
                );
                assert_eq!(
                    target,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the local service on the dialing node"
                );
                assert_eq!(
                    remote,
                    &format!("127.0.0.1:{carrier_port}"),
                    "pairing points the service node at the public carrier"
                );
            }
            _ => panic!("reverse pairing wrote a serve mode for the service node"),
        }

        // Only the service node's local target is substituted: the echo peer is this test's, not a
        // service a real host would run. Its carrier address is used exactly as pairing wrote it.
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut conn, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    loop {
                        match conn.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if conn.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });

        // Real round trips on the address pairing gave users, retried while a carrier comes up.
        async fn round_trip(port: u16, payload: &[u8]) -> std::io::Result<Vec<u8>> {
            let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
            client.write_all(payload).await?;
            client.flush().await?;
            client.shutdown().await?;
            let mut echoed = Vec::new();
            client.read_to_end(&mut echoed).await?;
            Ok(echoed)
        }
        async fn byte_exact_echo(port: u16, payload: &[u8]) -> Vec<u8> {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                if let Ok(Ok(echoed)) =
                    tokio::time::timeout(Duration::from_secs(15), round_trip(port, payload)).await
                {
                    if echoed == payload {
                        return echoed;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "no byte-exact echo on the reverse pair's ingress within 60 s"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }

        let payload: Vec<u8> = (0..8 * 1024).map(|i| (i % 251) as u8).collect();
        let public_task = tokio::spawn(public.apply());
        let service_runtime = runtime_dir.join("service-side");
        let mut service_side = spawn_service_side(
            &service_dir.join("config.json"),
            &service_runtime,
            &echo_addr.to_string(),
        );
        let old_pid = service_side.pid();
        assert_ne!(
            u64::from(old_pid),
            pid,
            "the service node is a different process from the public node"
        );
        // A child that cannot even load its config should fail now, with its log, instead of
        // turning into a 60 s echo timeout.
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Some(status) = service_side.exited() {
            panic!(
                "the reverse service side exited during startup ({status:?}):\n{}",
                service_side.log()
            );
        }

        assert_eq!(
            byte_exact_echo(ingress_port, &payload).await,
            payload,
            "the reverse pair carries a byte-exact echo"
        );

        // Both units publish their own record. In separate processes each holds exactly the one
        // session of its own side: the public node's ingress loop, the service node's supervisor.
        let live = record().expect("session.json is published while the reverse pair is up");
        assert_eq!(
            live["pid"].as_u64(),
            Some(pid),
            "the public record belongs to this unit"
        );
        assert_eq!(live["state"], "authorized");
        assert_eq!(
            live["tunnel_id"],
            tunnel_id.as_str(),
            "the public record names this reverse tunnel: {live}"
        );
        assert_eq!(
            live["authorized_sessions"], 1,
            "the public node's ingress holds its only session: {live}"
        );
        assert!(
            live["peer_id"]
                .as_str()
                .is_some_and(|peer| !peer.is_empty()),
            "identity is published with the count: {live}"
        );
        let service_live = read_json_file(&service_runtime.join("session.json"))
            .expect("the service node publishes its own session.json");
        assert_eq!(
            service_live["pid"].as_u64(),
            Some(u64::from(old_pid)),
            "the service record belongs to the service process: {service_live}"
        );
        assert_eq!(service_live["state"], "authorized");
        assert_eq!(
            service_live["authorized_sessions"], 1,
            "the service node's supervisor holds its only session: {service_live}"
        );

        let up = health().expect("the public unit publishes health.json while a session is up");
        assert_eq!(
            up["pid"].as_u64(),
            Some(pid),
            "the health record belongs to this unit"
        );
        let up_state = up["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&up_state),
            "a reverse pair carrying traffic is published as {up_state:?}, not a live link: {up}"
        );
        let service_up = read_json_file(&service_runtime.join("health.json"))
            .expect("the service node publishes its own health.json");
        assert_eq!(
            service_up["pid"].as_u64(),
            Some(u64::from(old_pid)),
            "the service health record belongs to the service process"
        );
        let service_up_state = service_up["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&service_up_state),
            "the service node's own link is published as {service_up_state:?}: {service_up}"
        );

        // Synchronise with the public unit's publish clock: the periodic writer runs every 5 s and
        // stamps `sampled_unix`, so waiting for one write to land guarantees the next one is almost
        // a full period away. A state change seen in the second after the kill therefore cannot be
        // the timer — it can only be the session ending.
        let tick = |h: &serde_json::Value| h["sampled_unix"].clone();
        let first_write = health().map(|h| tick(&h));
        let aligned = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                if let Some(h) = health() {
                    if !first_write.as_ref().is_some_and(|seen| *seen == tick(&h)) {
                        return;
                    }
                }
            }
        })
        .await;
        assert!(
            aligned.is_ok(),
            "the unit did not republish health.json for 7 s; the timer this test synchronises with is gone"
        );

        // Kill the dialing process. Nothing else is stopped: the public node keeps running and has
        // to notice on its own that the carrier is gone.
        let cut_at = std::time::Instant::now();
        let status = service_side.stop();
        assert_eq!(
            status.signal(),
            Some(libc::SIGKILL),
            "the harness killed the service process with SIGKILL: {status:?}"
        );
        assert!(
            !process_alive(old_pid),
            "the old service process (pid {old_pid}) must be gone, not merely disconnected"
        );

        // The dead process's last files are still on disk and still say `authorized`/a live state.
        // The agent's reader is the thing that must not believe them.
        let stale = crate::observe::read(&service_runtime, None);
        assert!(
            stale.session.is_none(),
            "a reader must reject the dead service process's session.json"
        );
        assert!(
            stale.health.is_none(),
            "a reader must reject the dead service process's health.json"
        );
        if let Some(stale_health) = read_json_file(&service_runtime.join("health.json")) {
            assert_eq!(
                stale_health["pid"].as_u64(),
                Some(u64::from(old_pid)),
                "the stale record names the pid that died: {stale_health}"
            );
        }

        // One second of headroom, with the next periodic write ~5 s away: no timer can be the cause.
        let mut dead = None;
        while cut_at.elapsed() < Duration::from_secs(2) {
            if let Some(h) = health() {
                if h["state"] == "unavailable" {
                    dead = Some((h, cut_at.elapsed()));
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (dead, flipped_after) = dead.unwrap_or_else(|| {
            let now =
                health().map_or_else(|| "<no health.json>".to_owned(), |h| h["state"].to_string());
            panic!(
                "health kept reporting {now} {} ms after the service process was gone, while no \
                 timer could have rewritten it yet",
                cut_at.elapsed().as_millis()
            )
        });
        let why = dead["reasons"].to_string();
        assert!(
            why.contains("link is down"),
            "an unavailable link must say why: {why}"
        );
        // No session exists now, so the record may not name one, and repeated reads must keep
        // telling the truth while the public node waits for a carrier it does not have.
        for _ in 0..5 {
            let h = health().expect("health.json keeps being published during the outage");
            assert_eq!(
                h["state"], "unavailable",
                "the surface claims a live link ({}) while the service process is gone",
                h["state"]
            );
            assert!(
                !runtime_dir.join("session.json").exists(),
                "session.json still names a session while the service process is gone"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        // Start the dialing node again from the very same paired file. `apply` is the product's own
        // path; nothing about reconnect is hand-wired here.
        let mut restarted = spawn_service_side(
            &service_dir.join("config.json"),
            &service_runtime,
            &echo_addr.to_string(),
        );
        let new_pid = restarted.pid();
        assert_ne!(
            new_pid, old_pid,
            "a restart must be a new OS process, not the old one still running"
        );
        assert!(
            process_alive(new_pid),
            "the restarted service process (pid {new_pid}) is running"
        );
        assert!(
            byte_exact_echo(ingress_port, &payload).await == payload,
            "the restarted service process re-establishes a byte-exact echo"
        );
        assert!(
            restarted.exited().is_none(),
            "the restarted service process is still running after the recovered echo"
        );

        // Only now — after a new session carried a real round trip — may the public record name a
        // live session again, and the new process must be the one publishing the service record.
        let after = record().expect("session.json is published again after the service restarted");
        assert_eq!(after["pid"].as_u64(), Some(pid));
        assert_eq!(after["state"], "authorized");
        assert_eq!(
            after["tunnel_id"],
            tunnel_id.as_str(),
            "the recovered record names this reverse tunnel: {after}"
        );
        assert_eq!(
            after["authorized_sessions"], 1,
            "the public ingress holds the recovered session: {after}"
        );
        let recovered = health().expect("the public unit publishes health.json after recovery");
        let recovered_state = recovered["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&recovered_state),
            "after recovered traffic the surface still reports {recovered_state:?}: {recovered}"
        );
        assert!(
            recovered_state != "healthy" || recovered["rtt_ms"].is_number(),
            "healthy without a kernel sample would be invented quality: {recovered}"
        );
        let service_after = read_json_file(&service_runtime.join("session.json"))
            .expect("the restarted service node publishes its session.json");
        assert_eq!(
            service_after["pid"].as_u64(),
            Some(u64::from(new_pid)),
            "the recovered service record belongs to the new process: {service_after}"
        );
        assert_eq!(service_after["state"], "authorized");
        assert_eq!(service_after["authorized_sessions"], 1);
        let service_recovered = read_json_file(&service_runtime.join("health.json"))
            .expect("the restarted service node publishes its health.json");
        assert_eq!(
            service_recovered["pid"].as_u64(),
            Some(u64::from(new_pid)),
            "the recovered service health record belongs to the new process"
        );
        let service_recovered_state = service_recovered["state"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(
            is_live_state(&service_recovered_state),
            "the restarted service node reports {service_recovered_state:?}: {service_recovered}"
        );

        // The cumulative session count is process state, not a timer-derived value; the public
        // unit must have counted the recovered session too, or this is only old evidence.
        let counted = tokio::time::timeout(Duration::from_secs(7), async {
            loop {
                if let Some(c) = read_json_file(&runtime_dir.join("counters.json")) {
                    if c["pid"].as_u64() == Some(pid)
                        && c["sessions_total"].as_u64().is_some_and(|n| n >= 2)
                    {
                        return c;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the public unit's counters never counted the recovered session: {:?}",
                read_json_file(&runtime_dir.join("counters.json"))
            )
        });
        eprintln!(
            "reverse restart: pid {old_pid} -> {new_pid}; public health {up_state} -> \
             unavailable {} ms after SIGKILL -> {recovered_state}; public sessions_total {}; \
             service health {service_up_state} -> {service_recovered_state}",
            flipped_after.as_millis(),
            counted["sessions_total"]
        );

        public_task.abort();
        echo_task.abort();
        let _ = public_task.await;
        let _ = echo_task.await;
        // Dropping the guard kills and reaps the restarted child if it is somehow still alive.
        drop(restarted);
        for dir in [&public_dir, &service_dir] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// The companion to the service-process restart test above, and the gap PR #591 left open: the
    /// **public/agent-side** node is the process that dies and restarts while the
    /// **service/forwarder** node keeps running. In Reverse the public node owns the carrier
    /// listener and the user-facing ingress, while the service node dials out; a crash of the
    /// listener is exactly the interruption that must not leave the surviving service node
    /// advertising a link it no longer has.
    ///
    /// The public node runs as a real child process with its own `RUNTIME_DIRECTORY`, loaded from
    /// the config pairing wrote and run by the product's `apply`; the service node runs in the
    /// coordinator, because its `health.json`/`session.json` are the surviving view this test reads.
    /// Only the service node's local target is substituted with the harness echo peer; its carrier
    /// address is pairing's. The public child is SIGKILLed and reaped, and the test proves the
    /// restart is real: `status.signal() == SIGKILL`, the old pid is gone (`kill(pid, 0)`), the new
    /// pid differs and is alive, and the dead process's last `session.json`/`health.json` are
    /// rejected by `observe::read` rather than read as a live link.
    ///
    /// While the public process is gone the surviving service node's `health.json` must become
    /// `unavailable` with `link is down` inside one second — synchronized against its 5 s publisher
    /// tick so the timer cannot be the cause — and its `session.json` may not name a session for the
    /// whole window. After the restart, a new session must carry a fresh byte-exact echo before the
    /// service surface may report a live link again; the public child's records must name the new
    /// pid, and the service node's cumulative `sessions_total` must reach 2, so the counter moved
    /// rather than the test re-reading old evidence.
    ///
    /// Scope: single host, loopback carrier, temporary pairing material. This is not two-host or LAB
    /// evidence, does not exercise systemd supervision/backoff, and uses no real certificates.
    #[tokio::test]
    async fn paired_reverse_configs_recover_and_report_honest_link_state_after_the_public_process_restarts()
     {
        use std::os::unix::process::ExitStatusExt;
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        // As root the worker needs the service user, which exists only on installed hosts.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        const NAME: &str = "pair_flow::tests::paired_reverse_configs_recover_and_report_honest_link_state_after_the_public_process_restarts";
        // The service node stays in this process and owns the runtime directory, so its health and
        // session records are this pair's surviving view. The public node gets its own directory.
        let Some(runtime_dir) = own_process(NAME, "reverse-public-restart-own-process") else {
            return;
        };
        let service_record = || read_json_file(&runtime_dir.join("session.json"));
        let service_health = || read_json_file(&runtime_dir.join("health.json"));
        let pid = u64::from(std::process::id());

        // The product's own pairing, in Reverse: the public node owns the ingress listener, the
        // service node dials out and owns the target.
        let (public_dir, service_dir) = (tmp("rrp-pub"), tmp("rrp-svc"));
        let carrier_port = free_port();
        let ingress_port = free_port();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let offered = {
            let dir = public_dir.clone();
            tokio::spawn(async move {
                offer(
                    OfferOptions {
                        dir,
                        instance: None,
                        name: "reverse public restart loop".into(),
                        service_port: ingress_port,
                        tunnel_port: carrier_port,
                        host: Some("127.0.0.1".into()),
                        direction: Direction::Reverse,
                    },
                    |_p| async { true },
                    |code| {
                        let _ = tx.send(code.to_string());
                    },
                )
                .await
            })
        };
        let code = rx.await.unwrap();
        assert_eq!(
            PairCode::decode(&code).unwrap().direction,
            "reverse",
            "the pairing code is a reverse one"
        );
        accept(&code, &service_dir, None, None, |_| {})
            .await
            .expect("reverse pairing accepted");
        offered.await.unwrap().expect("reverse pairing offered");

        // The files pairing wrote, read by the loader the runtime itself uses.
        let public = crate::config::load(&public_dir.join("config.json"))
            .expect("the reverse public node's paired config loads");
        let mut service = crate::config::load(&service_dir.join("config.json"))
            .expect("the reverse service node's paired config loads");
        for config in [&public, &service] {
            config
                .validate()
                .expect("a paired reverse config passes the runtime validator");
        }
        let tunnel_id = match &public {
            crate::config::RuntimeConfig::Serve {
                tunnel_id,
                ingress,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert_eq!(
                    ingress,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the user-facing ingress on the public node"
                );
                tunnel_id.clone()
            }
            _ => panic!("reverse pairing wrote a forward mode for the public node"),
        };
        match &service {
            crate::config::RuntimeConfig::Forward {
                target,
                remote,
                listen,
                direction,
                ..
            } => {
                assert_eq!(
                    *direction,
                    crate::authorization::ConnectionDirection::Reverse
                );
                assert!(
                    listen.is_empty(),
                    "a reverse service node has no ingress listener"
                );
                assert_eq!(
                    target,
                    &format!("127.0.0.1:{ingress_port}"),
                    "pairing put the local service on the dialing node"
                );
                assert_eq!(
                    remote,
                    &format!("127.0.0.1:{carrier_port}"),
                    "pairing points the service node at the public carrier"
                );
            }
            _ => panic!("reverse pairing wrote a serve mode for the service node"),
        }

        // Only the service node's local target is substituted: the echo peer is this test's, not a
        // service a real host would run. The public config is used exactly as pairing wrote it.
        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut conn, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    loop {
                        match conn.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if conn.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        if let crate::config::RuntimeConfig::Forward { target, .. } = &mut service {
            *target = echo_addr.to_string();
        }
        service
            .validate()
            .expect("a retargeted reverse service config still validates");

        // Real round trips on the address pairing gave users, retried while a carrier comes up.
        async fn round_trip(port: u16, payload: &[u8]) -> std::io::Result<Vec<u8>> {
            let mut client = TcpStream::connect(("127.0.0.1", port)).await?;
            client.write_all(payload).await?;
            client.flush().await?;
            client.shutdown().await?;
            let mut echoed = Vec::new();
            client.read_to_end(&mut echoed).await?;
            Ok(echoed)
        }
        async fn byte_exact_echo(port: u16, payload: &[u8]) -> Vec<u8> {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                if let Ok(Ok(echoed)) =
                    tokio::time::timeout(Duration::from_secs(15), round_trip(port, payload)).await
                {
                    if echoed == payload {
                        return echoed;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "no byte-exact echo on the reverse pair's ingress within 60 s"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }

        let payload: Vec<u8> = (0..8 * 1024).map(|i| (i % 251) as u8).collect();
        let service_task = tokio::spawn(service.apply());
        let public_runtime = runtime_dir.join("public-side");
        let mut public_side = spawn_public_side(&public_dir.join("config.json"), &public_runtime);
        let old_pid = public_side.pid();
        assert_ne!(
            u64::from(old_pid),
            pid,
            "the public node is a different process from the service node"
        );
        // A child that cannot load or bind should fail now, with its log, instead of turning into a
        // 60 s echo timeout.
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Some(status) = public_side.exited() {
            panic!(
                "the reverse public side exited during startup ({status:?}):\n{}",
                public_side.log()
            );
        }

        assert_eq!(
            byte_exact_echo(ingress_port, &payload).await,
            payload,
            "the reverse pair carries a byte-exact echo"
        );

        // Both units publish their own record. In separate processes each holds exactly the one
        // session of its own side: the public node's ingress loop, the service node's supervisor.
        let public_live = read_json_file(&public_runtime.join("session.json"))
            .expect("the public node publishes its own session.json");
        assert_eq!(
            public_live["pid"].as_u64(),
            Some(u64::from(old_pid)),
            "the public record belongs to the public process: {public_live}"
        );
        assert_eq!(public_live["state"], "authorized");
        assert_eq!(
            public_live["tunnel_id"],
            tunnel_id.as_str(),
            "the public record names this reverse tunnel: {public_live}"
        );
        assert_eq!(
            public_live["authorized_sessions"], 1,
            "the public node's ingress holds its only session: {public_live}"
        );
        assert!(
            public_live["peer_id"]
                .as_str()
                .is_some_and(|peer| !peer.is_empty()),
            "identity is published with the count: {public_live}"
        );
        let service_live =
            service_record().expect("the service node publishes its own session.json");
        assert_eq!(
            service_live["pid"].as_u64(),
            Some(pid),
            "the service record belongs to this unit: {service_live}"
        );
        assert_eq!(service_live["state"], "authorized");
        assert_eq!(
            service_live["tunnel_id"],
            tunnel_id.as_str(),
            "the service record names this reverse tunnel: {service_live}"
        );
        assert_eq!(
            service_live["authorized_sessions"], 1,
            "the service node's supervisor holds its only session: {service_live}"
        );

        let public_up = read_json_file(&public_runtime.join("health.json"))
            .expect("the public node publishes its own health.json");
        assert_eq!(
            public_up["pid"].as_u64(),
            Some(u64::from(old_pid)),
            "the public health record belongs to the public process"
        );
        let public_up_state = public_up["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&public_up_state),
            "the public node's own link is published as {public_up_state:?}: {public_up}"
        );
        let up =
            service_health().expect("the service unit publishes health.json while a session is up");
        assert_eq!(
            up["pid"].as_u64(),
            Some(pid),
            "the service health record belongs to this unit"
        );
        let up_state = up["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&up_state),
            "a reverse pair carrying traffic is published as {up_state:?}, not a live link: {up}"
        );

        // Synchronise with the surviving service unit's publish clock: the periodic writer runs
        // every 5 s and stamps `sampled_unix`, so waiting for one write to land guarantees the next
        // one is almost a full period away. A state change seen in the second after the kill
        // therefore cannot be the timer — it can only be the session ending.
        let tick = |h: &serde_json::Value| h["sampled_unix"].clone();
        let first_write = service_health().map(|h| tick(&h));
        let aligned = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                if let Some(h) = service_health() {
                    if !first_write.as_ref().is_some_and(|seen| *seen == tick(&h)) {
                        return;
                    }
                }
            }
        })
        .await;
        assert!(
            aligned.is_ok(),
            "the unit did not republish health.json for 7 s; the timer this test synchronises with is gone"
        );

        // Kill the public/agent-side process. The service node keeps running and has to notice on
        // its own that the carrier and its listener are gone.
        let cut_at = std::time::Instant::now();
        let status = public_side.stop();
        assert_eq!(
            status.signal(),
            Some(libc::SIGKILL),
            "the harness killed the public process with SIGKILL: {status:?}"
        );
        assert!(
            !process_alive(old_pid),
            "the old public process (pid {old_pid}) must be gone, not merely disconnected"
        );

        // The dead process's last files are still on disk and still say `authorized`/a live state.
        // The agent's reader is the thing that must not believe them.
        let stale = crate::observe::read(&public_runtime, None);
        assert!(
            stale.session.is_none(),
            "a reader must reject the dead public process's session.json"
        );
        assert!(
            stale.health.is_none(),
            "a reader must reject the dead public process's health.json"
        );
        if let Some(stale_health) = read_json_file(&public_runtime.join("health.json")) {
            assert_eq!(
                stale_health["pid"].as_u64(),
                Some(u64::from(old_pid)),
                "the stale record names the pid that died: {stale_health}"
            );
        }

        // One second of headroom, with the next periodic write ~5 s away: no timer can be the cause.
        let mut dead = None;
        while cut_at.elapsed() < Duration::from_secs(2) {
            if let Some(h) = service_health() {
                if h["state"] == "unavailable" {
                    dead = Some((h, cut_at.elapsed()));
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (dead, flipped_after) = dead.unwrap_or_else(|| {
            let now = service_health()
                .map_or_else(|| "<no health.json>".to_owned(), |h| h["state"].to_string());
            panic!(
                "the service node kept reporting {now} {} ms after the public process was gone, \
                 while no timer could have rewritten it yet",
                cut_at.elapsed().as_millis()
            )
        });
        let why = dead["reasons"].to_string();
        assert!(
            why.contains("link is down"),
            "an unavailable link must say why: {why}"
        );
        // No session exists now, so the surviving service record may not name one, and no reader
        // may accept the dead public process's record either. Repeated reads must keep telling the
        // truth while the service node waits for a carrier it does not have.
        for _ in 0..5 {
            let h = service_health().expect("health.json keeps being published during the outage");
            assert_eq!(
                h["state"], "unavailable",
                "the service surface claims a live link ({}) while the public process is gone",
                h["state"]
            );
            assert!(
                !runtime_dir.join("session.json").exists(),
                "the service session.json still names a session while the public process is gone"
            );
            assert!(
                crate::observe::read(&public_runtime, None)
                    .session
                    .is_none(),
                "a reader accepted the dead public process's session.json during the outage"
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        // Start the public/agent-side node again from the very same paired file. `apply` is the
        // product's own path; the service node has to redial through its own supervisor.
        let mut restarted = spawn_public_side(&public_dir.join("config.json"), &public_runtime);
        let new_pid = restarted.pid();
        assert_ne!(
            new_pid, old_pid,
            "a restart must be a new OS process, not the old one still running"
        );
        assert!(
            process_alive(new_pid),
            "the restarted public process (pid {new_pid}) is running"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Some(status) = restarted.exited() {
            panic!(
                "the restarted public side exited during startup ({status:?}):\n{}",
                restarted.log()
            );
        }
        assert!(
            byte_exact_echo(ingress_port, &payload).await == payload,
            "the restarted public process re-establishes a byte-exact echo"
        );
        assert!(
            restarted.exited().is_none(),
            "the restarted public process is still running after the recovered echo"
        );

        // Only now — after a new session carried a real round trip — may the surviving service
        // record name a live session again, and the new public process must be the one publishing
        // the public records.
        let service_after =
            service_record().expect("session.json is published again after the public restarted");
        assert_eq!(service_after["pid"].as_u64(), Some(pid));
        assert_eq!(service_after["state"], "authorized");
        assert_eq!(
            service_after["tunnel_id"],
            tunnel_id.as_str(),
            "the recovered service record names this reverse tunnel: {service_after}"
        );
        assert_eq!(
            service_after["authorized_sessions"], 1,
            "the service supervisor holds the recovered session: {service_after}"
        );
        let recovered =
            service_health().expect("the service unit publishes health.json after recovery");
        let recovered_state = recovered["state"].as_str().unwrap_or_default().to_owned();
        assert!(
            is_live_state(&recovered_state),
            "after recovered traffic the service surface still reports {recovered_state:?}: {recovered}"
        );
        assert!(
            recovered_state != "healthy" || recovered["rtt_ms"].is_number(),
            "healthy without a kernel sample would be invented quality: {recovered}"
        );
        let public_after = read_json_file(&public_runtime.join("session.json"))
            .expect("the restarted public node publishes its session.json");
        assert_eq!(
            public_after["pid"].as_u64(),
            Some(u64::from(new_pid)),
            "the recovered public record belongs to the new process: {public_after}"
        );
        assert_eq!(public_after["state"], "authorized");
        assert_eq!(public_after["authorized_sessions"], 1);
        let public_recovered = read_json_file(&public_runtime.join("health.json"))
            .expect("the restarted public node publishes its health.json");
        assert_eq!(
            public_recovered["pid"].as_u64(),
            Some(u64::from(new_pid)),
            "the recovered public health record belongs to the new process"
        );
        let public_recovered_state = public_recovered["state"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(
            is_live_state(&public_recovered_state),
            "the restarted public node reports {public_recovered_state:?}: {public_recovered}"
        );

        // The service node survives the public restart, so its cumulative session count is the
        // process state that proves a second session was really established rather than old
        // evidence being re-read.
        let counted = tokio::time::timeout(Duration::from_secs(7), async {
            loop {
                if let Some(c) = read_json_file(&runtime_dir.join("counters.json")) {
                    if c["pid"].as_u64() == Some(pid)
                        && c["sessions_total"].as_u64().is_some_and(|n| n >= 2)
                    {
                        return c;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the service unit's counters never counted the recovered session: {:?}",
                read_json_file(&runtime_dir.join("counters.json"))
            )
        });
        eprintln!(
            "reverse public restart: pid {old_pid} -> {new_pid}; service health {up_state} -> \
             unavailable {} ms after SIGKILL -> {recovered_state}; service sessions_total {}; \
             public health {public_up_state} -> {public_recovered_state}",
            flipped_after.as_millis(),
            counted["sessions_total"]
        );

        service_task.abort();
        echo_task.abort();
        let _ = service_task.await;
        let _ = echo_task.await;
        // Dropping the guard kills and reaps the restarted child if it is somehow still alive.
        drop(restarted);
        for dir in [&public_dir, &service_dir] {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
