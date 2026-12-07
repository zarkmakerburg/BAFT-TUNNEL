#!/usr/bin/env python3
"""Real UDP/TCP probe for the two-host datagram-carrier acceptance (ADR-0046 gate (e)).

Two roles:

  echo   runs on the exit host: a UDP echo of every datagram it receives (one reply per datagram,
         byte-for-byte) plus a TCP echo for the concurrent-stream row. A datagram whose payload
         starts with ``DROP:`` is subject to a deterministic loss/jitter policy (every Nth dropped,
         up to N ms of delay) so loss and jitter can be measured **on a real flow through the
         tunnel** without touching the hosts' network configuration.

  run    runs on the entry host and exercises the rows below against the product's own UDP listener
         and TCP listener. It prints one ``UDP_LAB_ROW<k> {json}`` line per row, so the stage script
         can copy the numbers verbatim into the evidence without parsing prose.

  real-path  runs a real-path loss and jitter measurement (M3): sends normal (non-injected)
         datagrams through the tunnel and measures actual path RTT, loss and jitter. No endpoint
         injection is used; every loss or delay is attributable to the Iran↔abroad path.

Rows: 1 send/receive, 2 reply path, 3 concurrent TCP+UDP, 4 oversize refusal, 5 loss and jitter
(endpoint-injected, labelled), 6 no UDP outside tunnel, 7 post-cut recovery, 8 status file,
M3 real-path loss and jitter (not injected).
"""

import argparse
import hashlib
import json
import math
import random
import socket
import struct
import sys
import threading
import time


def emit(row, payload):
    print(f"UDP_LAB_ROW{row} " + json.dumps(payload, sort_keys=True), flush=True)


def echo_server(udp_port, tcp_port):
    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    udp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    udp.bind(("0.0.0.0", udp_port))
    tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    tcp.bind(("0.0.0.0", tcp_port))
    tcp.listen(16)

    def tcp_loop():
        while True:
            conn, _ = tcp.accept()
            threading.Thread(target=tcp_conn, args=(conn,), daemon=True).start()

    def tcp_conn(conn):
        with conn:
            while True:
                data = conn.recv(65536)
                if not data:
                    return
                conn.sendall(data)

    threading.Thread(target=tcp_loop, daemon=True).start()
    print(f"UDP_LAB_ECHO udp_port={udp_port} tcp_port={tcp_port}", flush=True)
    seen = 0
    while True:
        data, addr = udp.recvfrom(65536)
        if data.startswith(b"DROP:"):
            seen += 1
            if seen % 5 == 0:
                continue  # deterministic loss of every fifth marked datagram
            time.sleep((seen % 7) * 0.005)  # 0-30 ms of deterministic jitter
        udp.sendto(data, addr)


def payload(size, tag):
    body = hashlib.sha256(struct.pack(">II", size, tag)).digest()
    return (body * ((size // len(body)) + 1))[:size]


def warm_up(sock, entry, budget=8.0):
    """Wait until the plane answers at all.

    A datagram sent into a plane that has not finished establishing its session is dropped by
    design (the plane never queues or retries). Warm-up is therefore part of the client's own
    behaviour, not a hidden retry inside the product, and its result is reported.
    """
    started = time.monotonic()
    while time.monotonic() - started < budget:
        probe = b"WARMUP"
        sock.sendto(probe, entry)
        try:
            reply, _ = sock.recvfrom(65536)
        except socket.timeout:
            continue
        if reply == probe:
            return True
    return False


def udp_round_trips(entry, sizes, count, timeout=1.5, retries=2):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(timeout)
    warmed = warm_up(sock, entry)
    results = {}
    for size in sizes:
        sent = 0
        received = 0
        exact = 0
        retried = 0
        samples = []
        for tag in range(count):
            expected = payload(size, tag)
            for _attempt in range(retries + 1):
                sock.sendto(expected, entry)
                sent += 1
                try:
                    reply, _ = sock.recvfrom(65536)
                except socket.timeout:
                    retried += 1
                    continue
                received += 1
                samples.append(len(reply))
                if reply == expected:
                    exact += 1
                    break
                # A stale reply from an earlier sample is dropped and the sample is retried.
                retried += 1
        results[size] = {
            "delivered": count,
            "sent": sent,
            "received": received,
            "byte_exact": exact,
            "retried": retried,
            "reply_lengths": sorted(set(samples)),
        }
    sock.close()
    return warmed, results


def loss_jitter(entry, count, size=512):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(0.5)
    sent = 0
    received = 0
    exact = 0
    rtts = []
    for tag in range(count):
        expected = b"DROP:" + payload(size, tag)
        started = time.monotonic()
        sock.sendto(expected, entry)
        sent += 1
        while True:
            try:
                reply, _ = sock.recvfrom(65536)
            except socket.timeout:
                break
            received += 1
            rtts.append((time.monotonic() - started) * 1000.0)
            if reply == expected:
                exact += 1
            break
    sock.close()
    jitter = 0.0
    if len(rtts) > 1:
        mean = sum(rtts) / len(rtts)
        jitter = (sum((value - mean) ** 2 for value in rtts) / len(rtts)) ** 0.5
    return {
        "mode": "endpoint-injected-drop-every-5-with-0-30ms-jitter",
        "sent": sent,
        "received": received,
        "byte_exact": exact,
        "lost": sent - received,
        "loss_pct": round(100.0 * (sent - received) / sent, 1) if sent else 0.0,
        "rtt_stdev_ms": round(jitter, 2),
    }


def real_path_measurement(entry, count, size=512, timeout=2.0):
    """M3: measure real path loss and jitter (NOT endpoint-injected).

    Sends ``count`` normal (non-DROP) datagrams of ``size`` bytes through the tunnel
    and records per-datagram RTT.  No loss or jitter is injected at either endpoint;
    every timeout or delay is attributable to the Iran↔abroad path (and the tunnel's
    own QUIC/TCP carrier behaviour).

    Returns a dict with:
      - sent, received, lost, loss_pct
      - rtt_min_ms, rtt_max_ms, rtt_mean_ms, rtt_stdev_ms (jitter)
      - rtts_ms: list of per-datagram RTTs (only received ones)
      - mode: "real-path-no-injection"
      - evidence_level: "LAB"
    """
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(timeout)
    warmed = warm_up(sock, entry)

    sent = 0
    received = 0
    exact = 0
    rtts = []
    for tag in range(count):
        expected = payload(size, tag)
        started = time.monotonic()
        sock.sendto(expected, entry)
        sent += 1
        try:
            reply, _ = sock.recvfrom(65536)
        except socket.timeout:
            continue
        rtt_ms = (time.monotonic() - started) * 1000.0
        received += 1
        rtts.append(rtt_ms)
        if reply == expected:
            exact += 1

    sock.close()

    lost = sent - received
    loss_pct = round(100.0 * lost / sent, 2) if sent else 0.0

    if rtts:
        mean = sum(rtts) / len(rtts)
        variance = sum((v - mean) ** 2 for v in rtts) / len(rtts)
        stdev = math.sqrt(variance)
        rtt_min = min(rtts)
        rtt_max = max(rtts)
    else:
        mean = 0.0
        stdev = 0.0
        rtt_min = 0.0
        rtt_max = 0.0

    return {
        "mode": "real-path-no-injection",
        "evidence_level": "LAB",
        "injection": "none",
        "warmed_up": warmed,
        "sent": sent,
        "received": received,
        "lost": lost,
        "loss_pct": loss_pct,
        "byte_exact": exact,
        "rtt_min_ms": round(rtt_min, 2),
        "rtt_max_ms": round(rtt_max, 2),
        "rtt_mean_ms": round(mean, 2),
        "rtt_stdev_ms": round(stdev, 2),
        "jitter_ms": round(stdev, 2),
        "rtt_samples": len(rtts),
    }


def tcp_bulk(entry, mib):
    """Send a deterministic stream through the tunnel's TCP carrier and verify the echo."""
    total = mib << 20
    block = b"".join(hashlib.sha256(struct.pack(">I", i)).digest() for i in range(512))  # 16 KiB
    sent = bytearray()
    sock = socket.create_connection(entry, timeout=30)
    sock.settimeout(60)

    def writer():
        remaining = total
        while remaining:
            chunk = block[: min(len(block), remaining)]
            sock.sendall(chunk)
            sent.extend(chunk)
            remaining -= len(chunk)

    thread = threading.Thread(target=writer)
    started = time.monotonic()
    thread.start()
    received = bytearray()
    while len(received) < total:
        chunk = sock.recv(65536)
        if not chunk:
            break
        received.extend(chunk)
    thread.join(timeout=30)
    elapsed = time.monotonic() - started
    sock.close()
    return {
        "mib": mib,
        "bytes_expected": total,
        "bytes_received": len(received),
        "byte_exact": bytes(received) == bytes(sent),
        "seconds": round(elapsed, 3),
    }


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="role", required=True)

    echo = sub.add_parser("echo")
    echo.add_argument("--udp-port", type=int, required=True)
    echo.add_argument("--tcp-port", type=int, required=True)

    run = sub.add_parser("run")
    run.add_argument("--udp-entry", required=True)
    run.add_argument("--tcp-entry", required=True)
    run.add_argument("--sizes", default="64,512,1181")
    run.add_argument("--count", type=int, default=20)
    run.add_argument("--oversize", type=int, default=1300)
    run.add_argument("--loss-count", type=int, default=100)
    run.add_argument("--bulk-mib", type=int, default=8)

    cut = sub.add_parser("after-cut")
    cut.add_argument("--udp-entry", required=True)
    cut.add_argument("--sizes", default="512")
    cut.add_argument("--count", type=int, default=20)

    rp = sub.add_parser("real-path")
    rp.add_argument("--udp-entry", required=True)
    rp.add_argument("--count", type=int, default=200)
    rp.add_argument("--size", type=int, default=512)
    rp.add_argument("--timeout", type=float, default=2.0)

    args = parser.parse_args()
    if args.role == "echo":
        echo_server(args.udp_port, args.tcp_port)
        return

    udp_entry = tuple(args.udp_entry.split(":"))
    udp_entry = (udp_entry[0], int(udp_entry[1]))

    if args.role == "after-cut":
        sizes = [int(value) for value in args.sizes.split(",")]
        warmed, results = udp_round_trips(udp_entry, sizes, args.count)
        emit(7, {"warmed_up": warmed, "after_restart": results})
        return

    if args.role == "real-path":
        result = real_path_measurement(udp_entry, args.count, args.size, args.timeout)
        print("UDP_LAB_ROW_M3 " + json.dumps(result, sort_keys=True), flush=True)
        print("UDP_LAB_REAL_PATH " + json.dumps(result, sort_keys=True), flush=True)
        return

    sizes = [int(value) for value in args.sizes.split(",")]
    warmed, results = udp_round_trips(udp_entry, sizes, args.count)
    emit(1, {"warmed_up": warmed, "sizes": results})
    emit(2, {"replies_byte_exact": all(v["byte_exact"] == v["delivered"] for v in results.values()), "warmed_up": warmed})

    # Row 3: the same tunnel's TCP carrier must work while datagrams flow.
    bulk_result = {}

    def bulk():
        host, port = args.tcp_entry.split(":")
        bulk_result.update(tcp_bulk((host, int(port)), args.bulk_mib))

    thread = threading.Thread(target=bulk)
    thread.start()
    _, concurrent = udp_round_trips(udp_entry, [1181], 50)
    thread.join()
    emit(3, {"tcp": bulk_result, "udp_concurrent": concurrent})

    # Row 4: a datagram above the 1181-byte payload ceiling must be refused, not truncated.
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(1.5)
    oversize = payload(args.oversize, 0)
    for _ in range(3):
        sock.sendto(oversize, udp_entry)
    replied = False
    try:
        sock.recvfrom(65536)
        replied = True
    except socket.timeout:
        pass
    sock.close()
    emit(4, {"size": args.oversize, "replied": replied, "refused": not replied})

    # Row 5: loss and jitter on a real datagram flow through the tunnel.
    emit(5, loss_jitter(udp_entry, args.loss_count))


if __name__ == "__main__":
    sys.exit(main())
