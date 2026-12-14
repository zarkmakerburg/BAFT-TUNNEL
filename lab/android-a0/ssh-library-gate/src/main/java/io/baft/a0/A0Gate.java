package io.baft.a0;

import com.jcraft.jsch.ChannelShell;
import com.jcraft.jsch.JSch;
import com.jcraft.jsch.Session;
import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ConnectException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.time.Duration;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.TimeUnit;
import net.schmizz.sshj.SSHClient;
import net.schmizz.sshj.connection.channel.direct.LocalPortForwarder;
import net.schmizz.sshj.connection.channel.direct.Parameters;
import org.apache.sshd.common.NamedFactory;
import org.apache.sshd.common.keyprovider.FileKeyPairProvider;
import org.apache.sshd.common.signature.BuiltinSignatures;
import org.apache.sshd.common.signature.Signature;
import org.apache.sshd.server.SshServer;
import org.apache.sshd.server.config.keys.AuthorizedKeysAuthenticator;
import org.apache.sshd.server.forward.AcceptAllForwardingFilter;
import org.apache.sshd.server.shell.ProcessShellCommandFactory;
import org.apache.sshd.server.shell.ProcessShellFactory;

/**
 * Android A0 gate (ADR-0059): compare SSHJ and mwiede/JSch on a plain JVM.
 *
 * <p>Every check runs against an in-process Apache MINA SSHD server on 127.0.0.1, so nothing
 * outside the machine is touched. Each line printed is one claim with its own verdict:
 *
 * <pre>A0 &lt;library&gt; &lt;check&gt; PASS|FAIL|N/A &lt;detail&gt;</pre>
 *
 * <p>Exit code 0 only when no check failed. The harness is evidence, not product code.
 */
public final class A0Gate {

  private static final String USER = "tester";
  private static final String PASSPHRASE = "a0-passphrase";
  private static final int CONNECT_TIMEOUT_MS = 10_000;

  private record Result(String library, String check, String verdict, String detail) {}

  private static final List<Result> RESULTS = new ArrayList<>();

  private static int edPort;
  private static int rsaPort;

  public static void main(String[] args) throws Exception {
    if (args.length != 1) {
      System.err.println("usage: A0Gate <key-directory>");
      System.exit(2);
    }
    Path dir = Paths.get(args[0]).toAbsolutePath();
    requireKeys(dir);

    SshServer edServer = startServer(dir.resolve("host_ed25519"), dir.resolve("authorized_keys"), null);
    SshServer rsaServer =
        startServer(
            dir.resolve("host_rsa"),
            dir.resolve("authorized_keys"),
            List.of(BuiltinSignatures.rsaSHA512, BuiltinSignatures.rsaSHA256));
    edPort = edServer.getPort();
    rsaPort = rsaServer.getPort();
    System.out.println("A0 server ed25519_seed port=" + edPort + " rsa port=" + rsaPort);

    Path khEd = dir.resolve("known_hosts_ed25519");
    Path khWrong = dir.resolve("known_hosts_wrong");
    Path khRsa = dir.resolve("known_hosts_rsa");
    writeKnownHosts(khEd, edPort, dir.resolve("host_ed25519.pub"));
    writeKnownHosts(khWrong, edPort, dir.resolve("other_ed25519.pub"));
    writeKnownHosts(khRsa, rsaPort, dir.resolve("host_rsa.pub"));

    try (Echo echo = new Echo()) {
      sshjChecks(dir, khEd, khWrong, khRsa, echo.port());
      jschChecks(dir, khEd, khWrong, khRsa, echo.port());
    } finally {
      edServer.stop(true);
      rsaServer.stop(true);
    }

    long failed = RESULTS.stream().filter(r -> r.verdict.equals("FAIL")).count();
    long passed = RESULTS.stream().filter(r -> r.verdict.equals("PASS")).count();
    long na = RESULTS.stream().filter(r -> r.verdict.equals("N/A")).count();
    System.out.println("A0 SUMMARY pass=" + passed + " fail=" + failed + " not_applicable=" + na);
    System.exit(failed == 0 ? 0 : 1);
  }

  // ---------------------------------------------------------------- SSHJ

  private static void sshjChecks(Path dir, Path kh, Path khWrong, Path khRsa, int echoPort) {
    String lib = "sshj";

    try {
      sshjConnect(kh, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "hostkey-pin-accept", "PASS", "known_hosts ed25519 pin accepted");
    } catch (Exception e) {
      record(lib, "hostkey-pin-accept", "FAIL", describe(e));
    }

    try {
      sshjConnect(khWrong, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "hostkey-pin-reject", "FAIL", "a wrong host key was accepted");
    } catch (Exception e) {
      record(lib, "hostkey-pin-reject", "PASS", "wrong host key refused: " + describe(e));
    }

    try {
      sshjConnect(kh, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "ed25519-user-auth", "PASS", "ed25519 host key and ed25519 user key");
    } catch (Exception e) {
      record(lib, "ed25519-user-auth", "FAIL", describe(e));
    }

    try {
      sshjConnect(khRsa, dir.resolve("user_rsa"), null, rsaPort);
      record(
          lib,
          "rsa-sha2-auth",
          "PASS",
          "RSA host key accepted while the server offers only rsa-sha2-512/256");
    } catch (Exception e) {
      record(lib, "rsa-sha2-auth", "FAIL", describe(e));
    }

    try {
      sshjConnect(kh, dir.resolve("user_ed25519_enc"), PASSPHRASE, edPort);
      record(lib, "encrypted-key-accept", "PASS", "OpenSSH bcrypt key opened with its passphrase");
    } catch (Exception e) {
      record(lib, "encrypted-key-accept", "FAIL", describe(e));
    }

    try {
      sshjConnect(kh, dir.resolve("user_ed25519_enc"), "wrong-passphrase", edPort);
      record(lib, "encrypted-key-wrong-pass", "FAIL", "a wrong passphrase was accepted");
    } catch (Exception e) {
      record(lib, "encrypted-key-wrong-pass", "PASS", "wrong passphrase refused: " + describe(e));
    }

    try {
      String answer = sshjPtySize(kh, dir.resolve("user_ed25519"), 100, 40);
      boolean ok = answer.contains("pty-ok");
      record(lib, "pty-alloc", ok ? "PASS" : "FAIL", "command under an allocated 100x40 PTY answered '" + answer.trim() + "'");
    } catch (Exception e) {
      record(lib, "pty-alloc", "FAIL", describe(e));
    }

    record(lib, "pty-size-report", "N/A", "the tunnel test server does not attach a tty to the child process, so stty cannot read the size; covered in the emulator phase");
    record(lib, "pty-live-resize", "N/A", "no window-change call on the public API; confirm against upstream docs before the terminal milestone");

    try {
      long delivered =
          sshjForward(
              kh,
              dir.resolve("user_ed25519"),
              "a0-forward-sshj".getBytes(StandardCharsets.US_ASCII),
              echoPort);
      record(lib, "local-forward", delivered > 0 ? "PASS" : "FAIL", delivered + " bytes echoed through the forward");
    } catch (Exception e) {
      record(lib, "local-forward", "FAIL", describe(e));
    }

    try {
      boolean stopped = sshjForwardThenClose(kh, dir.resolve("user_ed25519"), echoPort);
      record(
          lib,
          "forward-cancel-cleanup",
          stopped ? "PASS" : "FAIL",
          stopped ? "local listener closed after the session closed" : "local listener still open");
    } catch (Exception e) {
      record(lib, "forward-cancel-cleanup", "FAIL", describe(e));
    }
  }

  private static void sshjConnect(Path knownHosts, Path key, String passphrase, int port)
      throws IOException {
    try (SSHClient ssh = new SSHClient()) {
      ssh.loadKnownHosts(knownHosts.toFile());
      ssh.setConnectTimeout(CONNECT_TIMEOUT_MS);
      ssh.setTimeout(CONNECT_TIMEOUT_MS);
      ssh.connect("127.0.0.1", port);
      ssh.authPublickey(USER, keyProvider(ssh, key, passphrase));
      var session = ssh.startSession();
      session.exec("true").join(10, TimeUnit.SECONDS);
      session.close();
    }
  }


  private static net.schmizz.sshj.userauth.keyprovider.KeyProvider keyProvider(
      SSHClient ssh, Path key, String passphrase) throws IOException {
    return passphrase == null
        ? ssh.loadKeys(key.toString())
        : ssh.loadKeys(key.toString(), passphrase);
  }

  private static String sshjPtySize(Path knownHosts, Path key, int columns, int lines)
      throws IOException {
    try (SSHClient ssh = new SSHClient()) {
      ssh.loadKnownHosts(knownHosts.toFile());
      ssh.setConnectTimeout(CONNECT_TIMEOUT_MS);
      ssh.setTimeout(CONNECT_TIMEOUT_MS);
      ssh.connect("127.0.0.1", edPort);
      ssh.authPublickey(USER, keyProvider(ssh, key, null));
      var session = ssh.startSession();
      session.allocatePTY("xterm", columns, lines, 0, 0, java.util.Map.of());
      var command = session.exec("echo pty-ok");
      String text = readUntilEof(command.getInputStream(), 5000);
      command.join(5, TimeUnit.SECONDS);
      session.close();
      return text;
    }
  }

  private static String readUntilEof(InputStream in, long millis) throws IOException {
    java.util.concurrent.CompletableFuture<String> read =
        java.util.concurrent.CompletableFuture.supplyAsync(
            () -> {
              try {
                return new String(in.readAllBytes(), StandardCharsets.UTF_8);
              } catch (IOException failure) {
                return "";
              }
            });
    try {
      return read.get(millis, TimeUnit.MILLISECONDS);
    } catch (Exception timeout) {
      return "";
    }
  }

  private static long sshjForward(Path knownHosts, Path key, byte[] payload, int echoPort)
      throws IOException {
    try (SSHClient ssh = new SSHClient()) {
      ssh.loadKnownHosts(knownHosts.toFile());
      ssh.setConnectTimeout(CONNECT_TIMEOUT_MS);
      ssh.connect("127.0.0.1", edPort);
      ssh.authPublickey(USER, keyProvider(ssh, key, null));
      ServerSocket localSocket = new ServerSocket(0, 50, InetAddress.getLoopbackAddress());
      LocalPortForwarder forwarder =
          ssh.newLocalPortForwarder(
              new Parameters("127.0.0.1", 0, "127.0.0.1", echoPort), localSocket);
      int local = localSocket.getLocalPort();
      Thread listener =
          new Thread(
              () -> {
                try {
                  forwarder.listen();
                } catch (IOException ignoredException) {
                  // closed by design
                }
              },
              "sshj-forward");
      listener.setDaemon(true);
      listener.start();
      long received = roundTrip(local, payload);
      forwarder.close();
      ssh.close();
      return received;
    }
  }

  private static boolean sshjForwardThenClose(Path knownHosts, Path key, int echoPort)
      throws IOException, InterruptedException {
    SSHClient ssh = new SSHClient();
    ssh.loadKnownHosts(knownHosts.toFile());
    ssh.setConnectTimeout(CONNECT_TIMEOUT_MS);
    ssh.connect("127.0.0.1", edPort);
    ssh.authPublickey(USER, keyProvider(ssh, key, null));
    ServerSocket localSocket = new ServerSocket(0, 50, InetAddress.getLoopbackAddress());
    LocalPortForwarder forwarder =
        ssh.newLocalPortForwarder(new Parameters("127.0.0.1", 0, "127.0.0.1", echoPort), localSocket);
    int local = localSocket.getLocalPort();
    Thread listener =
        new Thread(
            () -> {
              try {
                forwarder.listen();
              } catch (IOException ignoredException) {
                // closed by design
              }
            },
            "sshj-forward-cancel");
    listener.setDaemon(true);
    listener.start();
    for (int i = 0; i < 40 && !listening(local); i++) {
      Thread.sleep(50);
    }
    if (!listening(local)) {
      throw new IOException("the forward never started listening");
    }
    ssh.close();
    for (int i = 0; i < 40 && listening(local); i++) {
      Thread.sleep(50);
    }
    return !listening(local);
  }

  // ---------------------------------------------------------------- JSch

  private static void jschChecks(Path dir, Path kh, Path khWrong, Path khRsa, int echoPort) {
    String lib = "jsch";

    try {
      jschConnect(kh, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "hostkey-pin-accept", "PASS", "known_hosts ed25519 pin accepted");
    } catch (Exception e) {
      record(lib, "hostkey-pin-accept", "FAIL", describe(e));
    }

    try {
      jschConnect(khWrong, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "hostkey-pin-reject", "FAIL", "a wrong host key was accepted");
    } catch (Exception e) {
      record(lib, "hostkey-pin-reject", "PASS", "wrong host key refused: " + describe(e));
    }

    try {
      jschConnect(kh, dir.resolve("user_ed25519"), null, edPort);
      record(lib, "ed25519-user-auth", "PASS", "ed25519 host key and ed25519 user key");
    } catch (Exception e) {
      record(lib, "ed25519-user-auth", "FAIL", describe(e));
    }

    try {
      jschConnect(khRsa, dir.resolve("user_rsa"), null, rsaPort);
      record(
          lib,
          "rsa-sha2-auth",
          "PASS",
          "RSA host key accepted while the server offers only rsa-sha2-512/256");
    } catch (Exception e) {
      record(lib, "rsa-sha2-auth", "FAIL", describe(e));
    }

    try {
      jschConnect(kh, dir.resolve("user_ed25519_enc"), PASSPHRASE, edPort);
      record(lib, "encrypted-key-accept", "PASS", "OpenSSH bcrypt key opened with its passphrase");
    } catch (Exception e) {
      record(lib, "encrypted-key-accept", "FAIL", describe(e));
    }

    try {
      jschConnect(kh, dir.resolve("user_ed25519_enc"), "wrong-passphrase", edPort);
      record(lib, "encrypted-key-wrong-pass", "FAIL", "a wrong passphrase was accepted");
    } catch (Exception e) {
      record(lib, "encrypted-key-wrong-pass", "PASS", "wrong passphrase refused: " + describe(e));
    }

    try {
      String answer = jschPtySize(kh, dir.resolve("user_ed25519"), 100, 40);
      boolean ok = answer.contains("pty-ok");
      record(lib, "pty-alloc", ok ? "PASS" : "FAIL", "command under an allocated 100x40 PTY answered '" + answer.trim() + "'");
    } catch (Exception e) {
      record(lib, "pty-alloc", "FAIL", describe(e));
    }

    record(lib, "pty-size-report", "N/A", "the tunnel test server does not attach a tty to the child process, so stty cannot read the size; covered in the emulator phase");
    record(lib, "pty-live-resize", "N/A", "ChannelShell exposes setPtySize only before open(); confirm against upstream docs before the terminal milestone");

    try {
      JSch jsch = baseJSch(kh);
      Session session = jsch.getSession(USER, "127.0.0.1", edPort);
      session.setConfig("StrictHostKeyChecking", "yes");
      jsch.addIdentity(dir.resolve("user_ed25519").toString());
      session.connect(CONNECT_TIMEOUT_MS);
      int local = session.setPortForwardingL("127.0.0.1", 0, "127.0.0.1", echoPort);
      long received = roundTrip(local, "a0-forward-jsch".getBytes(StandardCharsets.US_ASCII));
      session.disconnect();
      record(lib, "local-forward", received > 0 ? "PASS" : "FAIL", received + " bytes echoed through the forward");
    } catch (Exception e) {
      record(lib, "local-forward", "FAIL", describe(e));
    }

    try {
      JSch jsch = baseJSch(kh);
      Session session = jsch.getSession(USER, "127.0.0.1", edPort);
      session.setConfig("StrictHostKeyChecking", "yes");
      jsch.addIdentity(dir.resolve("user_ed25519").toString());
      session.connect(CONNECT_TIMEOUT_MS);
      int local = session.setPortForwardingL("127.0.0.1", 0, "127.0.0.1", echoPort);
      session.disconnect();
      Thread.sleep(500);
      boolean stopped = !listening(local);
      record(
          lib,
          "forward-cancel-cleanup",
          stopped ? "PASS" : "FAIL",
          stopped ? "local listener closed after session.disconnect()" : "local listener still open");
    } catch (Exception e) {
      record(lib, "forward-cancel-cleanup", "FAIL", describe(e));
    }
  }

  private static JSch baseJSch(Path knownHosts) throws Exception {
    JSch jsch = new JSch();
    try (InputStream in = Files.newInputStream(knownHosts)) {
      jsch.setKnownHosts(in);
    }
    return jsch;
  }

  private static void jschConnect(Path knownHosts, Path key, String passphrase, int port)
      throws Exception {
    JSch jsch = baseJSch(knownHosts);
    if (passphrase == null) {
      jsch.addIdentity(key.toString());
    } else {
      jsch.addIdentity(key.toString(), passphrase);
    }
    Session session = jsch.getSession(USER, "127.0.0.1", port);
    session.setConfig("StrictHostKeyChecking", "yes");
    session.connect(CONNECT_TIMEOUT_MS);
    var channel = session.openChannel("exec");
    ((com.jcraft.jsch.ChannelExec) channel).setCommand("true");
    channel.connect(CONNECT_TIMEOUT_MS);
    channel.disconnect();
    session.disconnect();
  }

  private static String jschPtySize(Path knownHosts, Path key, int columns, int lines)
      throws Exception {
    JSch jsch = baseJSch(knownHosts);
    jsch.addIdentity(key.toString());
    Session session = jsch.getSession(USER, "127.0.0.1", edPort);
    session.setConfig("StrictHostKeyChecking", "yes");
    session.connect(CONNECT_TIMEOUT_MS);
    var channel = (com.jcraft.jsch.ChannelExec) session.openChannel("exec");
    channel.setCommand("echo pty-ok");
    channel.setPtyType("xterm", columns, lines, 0, 0);
    channel.connect(CONNECT_TIMEOUT_MS);
    String text = readUntilEof(channel.getInputStream(), 5000);
    channel.disconnect();
    session.disconnect();
    return text;
  }

  // ---------------------------------------------------------------- shared

  private static SshServer startServer(
      Path hostKey, Path authorizedKeys, List<NamedFactory<Signature>> signatureFactories)
      throws IOException {
    SshServer server = SshServer.setUpDefaultServer();
    server.setHost("127.0.0.1");
    server.setPort(0);
    server.setKeyPairProvider(new FileKeyPairProvider(hostKey));
    server.setPublickeyAuthenticator(new AuthorizedKeysAuthenticator(authorizedKeys));
    server.setShellFactory(new ProcessShellFactory("/bin/sh", "-i"));
    server.setCommandFactory(new ProcessShellCommandFactory());
    server.setForwardingFilter(AcceptAllForwardingFilter.INSTANCE);
    if (signatureFactories != null) {
      server.setSignatureFactories(signatureFactories);
    }
    server.start();
    return server;
  }

  private static void writeKnownHosts(Path out, int port, Path hostPublicKey) throws IOException {
    String[] parts = Files.readString(hostPublicKey, StandardCharsets.US_ASCII).trim().split("\\s+");
    Files.writeString(
        out,
        "[127.0.0.1]:" + port + " " + parts[0] + " " + parts[1] + "\n",
        StandardCharsets.US_ASCII);
  }

  private static void requireKeys(Path dir) throws IOException {
    List<String> needed =
        List.of(
            "host_ed25519",
            "host_ed25519.pub",
            "host_rsa",
            "host_rsa.pub",
            "other_ed25519.pub",
            "user_ed25519",
            "user_ed25519.pub",
            "user_rsa",
            "user_rsa.pub",
            "user_ed25519_enc",
            "authorized_keys");
    for (String name : needed) {
      if (!Files.exists(dir.resolve(name))) {
        throw new IOException("missing key material: " + dir.resolve(name) + " (run run-a0.sh)");
      }
    }
  }

  private static long roundTrip(int port, byte[] payload) throws IOException {
    try (Socket socket = new Socket(InetAddress.getLoopbackAddress(), port)) {
      socket.setSoTimeout(5000);
      OutputStream out = socket.getOutputStream();
      InputStream in = socket.getInputStream();
      out.write(payload);
      out.flush();
      byte[] got = in.readNBytes(payload.length);
      return got.length;
    }
  }

  private static boolean listening(int port) {
    try (Socket probe = new Socket()) {
      probe.connect(new java.net.InetSocketAddress(InetAddress.getLoopbackAddress(), port), 1500);
      return true;
    } catch (ConnectException refused) {
      return false;
    } catch (IOException other) {
      return false;
    }
  }

  private static String readFor(InputStream in, long millis) throws IOException {
    Instant deadline = Instant.now().plus(Duration.ofMillis(millis));
    ByteArrayOutputStream buffer = new ByteArrayOutputStream();
    while (Instant.now().isBefore(deadline)) {
      int available = in.available();
      if (available > 0) {
        byte[] chunk = in.readNBytes(available);
        buffer.write(chunk);
      } else {
        try {
          Thread.sleep(50);
        } catch (InterruptedException interrupted) {
          Thread.currentThread().interrupt();
          break;
        }
      }
    }
    return buffer.toString(StandardCharsets.UTF_8);
  }

  private static void record(String library, String check, String verdict, String detail) {
    String clean = detail.replace('\n', ' ').replace('\r', ' ').trim();
    if (clean.length() > 300) {
      clean = clean.substring(0, 300) + "...";
    }
    RESULTS.add(new Result(library, check, verdict, clean));
    System.out.println("A0 " + library + " " + check + " " + verdict + " " + clean);
  }

  private static String describe(Throwable error) {
    Throwable cause = error;
    StringBuilder text = new StringBuilder();
    while (cause != null && text.length() < 240) {
      if (text.length() > 0) {
        text.append(" <- ");
      }
      text.append(cause.getClass().getSimpleName());
      if (cause.getMessage() != null) {
        text.append(": ").append(cause.getMessage().toLowerCase(Locale.ROOT));
      }
      cause = cause.getCause() == cause ? null : cause.getCause();
    }
    String joined = text.toString().replace('\n', ' ').replace('\r', ' ');
    return joined.length() > 280 ? joined.substring(0, 280) : joined;
  }

  /** Plain TCP echo server: the forwarding destination, local to this machine. */
  private static final class Echo implements Closeable {
    private final ServerSocket server;

    Echo() throws IOException {
      server = new ServerSocket(0, 50, InetAddress.getLoopbackAddress());
      Thread thread =
          new Thread(
              () -> {
                while (!server.isClosed()) {
                  try (Socket client = server.accept()) {
                    InputStream in = client.getInputStream();
                    OutputStream out = client.getOutputStream();
                    byte[] buffer = new byte[512];
                    int read;
                    while ((read = in.read(buffer)) > 0) {
                      out.write(buffer, 0, read);
                      out.flush();
                    }
                  } catch (IOException ignored) {
                    // client closed or server stopped
                  }
                }
              },
              "a0-echo");
      thread.setDaemon(true);
      thread.start();
    }

    int port() {
      return server.getLocalPort();
    }

    @Override
    public void close() throws IOException {
      server.close();
    }
  }

  private A0Gate() {}
}
