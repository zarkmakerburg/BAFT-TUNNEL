#!/usr/bin/env python3
"""Generate or check the BAFT-TUNNEL release manifest (unified policy §6)."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import zipfile


def require(condition, message):
    if not condition:
        raise ValueError(message)


def regular(path):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size,
            f"missing, empty or invalid file: {path}")
    return path


def read_object(path):
    def unique(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs), f"duplicate JSON key in {path}")
        return obj

    obj = json.loads(regular(path).read_text(encoding="utf-8"), object_pairs_hook=unique)
    require(isinstance(obj, dict), f"expected JSON object in {path}")
    return obj


def digest(stream):
    h = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        h.update(chunk)
    return h.hexdigest()


def file_hash(path):
    with regular(path).open("rb") as stream:
        return digest(stream)


def panel_hash(panel):
    require(panel.is_dir() and not panel.is_symlink(), f"invalid panel directory: {panel}")
    regular(panel / "index.html")
    # Keep the original LC_ALL=C sorted SHA256SUMS digest for panel-react/dist.
    h = hashlib.sha256()
    for path in sorted(panel.rglob("*"), key=lambda f: f.as_posix().encode()):
        require(not path.is_symlink(), f"link in panel: {path}")
        if path.is_dir():
            continue
        name = path.relative_to(panel).as_posix()
        require(not re.search(r"[\\\n\r]", name), "invalid panel path")
        h.update(f"{file_hash(path)}  ./{name}\n".encode())
    return h.hexdigest()


def artifact(dist, name):
    require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.+-]*", name), f"invalid artifact name: {name!r}")
    return regular(dist / name)


def check_binary(path):
    with path.open("rb") as stream:
        header = stream.read(64)
    require(len(header) == 64 and header.startswith(b"\x7fELF\x02\x01\x01")
            and header[18:20] == b"\x3e\x00", f"expected x86-64 ELF binary: {path}")


def check_installer(path, binary_name, binary_hash):
    # Read the packaged executable without unpacking any archive paths.
    matches = 0
    with tarfile.open(path, "r|gz") as archive:
        for member in archive:
            if member.name == f"{binary_name}/baft-tunnel":
                matches += 1
                require(member.isfile() and digest(archive.extractfile(member)) == binary_hash,
                        "installer contains a different binary")
    require(matches == 1, "installer must contain exactly one baft-tunnel binary")


def components(dist, tag, version):
    binary_name = os.getenv("ART_TUNNEL", f"baft-tunnel-{tag}-linux-x86_64")
    tunnel = artifact(dist, binary_name)
    agent = artifact(dist, os.getenv("ART_AGENT", binary_name))
    installer = artifact(dist, os.getenv("ART_INSTALLER", f"baft-tunnel-{tag}-linux-x86_64.tar.gz"))
    apk = artifact(dist, os.getenv("ART_ANDROID", f"baft-operator-{tag}-android.apk"))
    engine = artifact(dist, os.getenv("ART_ENGINE", f"baft-engine-{tag}-linux-amd64"))
    check_binary(tunnel)
    tunnel_hash = file_hash(tunnel)
    if agent != tunnel:
        check_binary(agent)
    check_installer(installer, binary_name, tunnel_hash)
    # The Android build separately verifies signing identity and embedded version.
    with zipfile.ZipFile(apk) as archive:
        require(archive.getinfo("AndroidManifest.xml").file_size > 0, "missing Android manifest")

    pin_path = Path("release/engine-manifest.json")
    require(file_hash(pin_path) == file_hash(dist / f"engine-manifest-{tag}.json"),
            "staged engine manifest differs from the checkout")
    pins = [p for p in read_object(pin_path)["engines"] if p["id"] == "baft"]
    require(len(pins) == 1, "expected exactly one BAFT engine pin")
    pin = pins[0]
    engine_hash = file_hash(engine)
    require(engine_hash == pin["artifact_sha256"], "engine digest differs from its pin")

    panel_name = os.getenv("ART_PANEL", "panel-react/dist")
    panel_digest = (panel_hash(Path(panel_name)) if panel_name == "panel-react/dist"
                    else file_hash(artifact(dist, panel_name)))
    panel_version = read_object(Path("panel-react/package.json"))["version"]

    def component(name, component_version, source, path, sha):
        require(isinstance(component_version, str) and component_version.strip(),
                f"missing {name} version")
        return {"name": name, "version": component_version, "source": source,
                "artifact": path, "sha256": sha}

    return [
        component("tunnel-engine", version, "src/", tunnel.name, tunnel_hash),
        component("agent", version, "src/agent.rs", agent.name,
                  tunnel_hash if agent == tunnel else file_hash(agent)),
        component("web-panel", panel_version, "panel-react/", panel_name, panel_digest),
        component("android-app", version, "android/operator-app/", apk.name, file_hash(apk)),
        component("installer", version, "scripts/", installer.name, file_hash(installer)),
        component("baft-engine", pin["version"], pin_path.as_posix(), engine.name, engine_hash),
    ]


def identity():
    cargo = Path("Cargo.toml").read_text(encoding="utf-8")
    package = re.search(r"(?ms)^\[package\]\s*\n(.*?)(?=^\[|\Z)", cargo)
    require(package, "Cargo.toml missing [package]")
    versions = re.findall(r'(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"\s*$', package[1])
    require(len(versions) == 1, "expected one X.Y.Z package version in Cargo.toml")
    version = versions[0]
    tag = os.getenv("TAG", f"v{version}")
    run = os.getenv("CI_RUN_ID", os.getenv("GITHUB_RUN_ID", ""))
    attempt = os.getenv("CI_RUN_ATTEMPT", os.getenv("GITHUB_RUN_ATTEMPT", ""))
    for name, value in [("CI_RUN_ID", run), ("CI_RUN_ATTEMPT", attempt)]:
        require(re.fullmatch(r"[1-9][0-9]*", value), f"invalid {name}")
    dry = tag == f"v{version}-dryrun.{run}"
    require(dry or re.fullmatch(rf"v{re.escape(version)}(-rc\.[1-9][0-9]*)?", tag),
            f"unexpected tag {tag!r} for {version} run {run}")
    require(os.getenv("DRY_RUN", str(dry).lower()) == str(dry).lower(), "DRY_RUN and tag disagree")
    require("SIGNATURE_VERIFICATION_STATUS" not in os.environ, "cannot override signature verification")
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    require(re.fullmatch("[0-9a-f]{40}", head) and head == os.getenv("MAIN_SHA", head),
            "MAIN_SHA must equal the full checked-out commit SHA")
    agent = Path("src/agent.rs").read_text(encoding="utf-8")
    require(set(re.findall(r'"/(v[0-9]+)/', agent)) == {"v1"}, "expected only v1 Agent routes")

    # SHA256SUMS covers this manifest itself. Never rewrite it after signing or
    # claim success here. The publish gate verifies the bundle and every hash.
    verification = ("unsigned dry run" if dry else
                    "required before publication: cosign verify-blob SHA256SUMS "
                    "--bundle SHA256SUMS.cosign.bundle and sha256sum -c SHA256SUMS")
    return {"product_name": "BAFT-TUNNEL", "product_version": version, "tag": tag,
            "main_sha": head, "api_compatibility_version": "v1", "ci_run_id": run,
            "ci_run_attempt": attempt, "signature_verification": verification}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare to the existing manifest, read only")
    parser.add_argument("out", nargs="?", type=Path)
    args = parser.parse_args()
    expected = identity()
    dist = Path(os.getenv("DIST_DIR", "dist"))
    require(dist.is_dir() and not dist.is_symlink(), f"invalid DIST_DIR: {dist}")
    tag = expected["tag"]
    out = args.out or dist / f"release-manifest-{tag}.json"
    actual = read_object(out) if args.check else None
    timestamp = os.getenv("BUILD_TIMESTAMP")
    if timestamp is None:
        timestamp = (actual["build_timestamp"] if args.check else
                     datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"))
    fmt = "%Y-%m-%dT%H:%M:%SZ"
    require(datetime.strptime(timestamp, fmt).strftime(fmt) == timestamp, "invalid build timestamp")
    expected["build_timestamp"] = timestamp
    expected["components"] = components(dist, tag, expected["product_version"])
    if args.check:
        require(actual == expected, "release manifest differs from this build or its artifacts")
        print(f"verified {out}")
    else:
        require(not out.is_symlink(), "manifest output is a symlink")
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(expected, indent=2) + "\n", encoding="utf-8")
        print(f"wrote {out}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, EOFError, subprocess.CalledProcessError,
            tarfile.TarError, zipfile.BadZipFile) as exc:
        sys.exit(f"::error::release manifest: {exc}")
