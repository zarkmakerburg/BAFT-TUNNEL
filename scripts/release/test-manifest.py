#!/usr/bin/env python3
"""Exercise the release CLI with isolated, local artifacts and no signing keys."""

import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile


HERE = Path(__file__).resolve().parent
CLI = "scripts/release/make-release-manifest.sh"
BASH = "bash"
if os.name == "nt":  # Use Git Bash, not the Windows WSL launcher.
    BASH = next(p / "bin/bash.exe" for p in Path(shutil.which("git")).parents
                if (p / "bin/bash.exe").exists())
ELF = b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\0\x3e\0" + bytes(44)
ENGINE = ELF + b"engine"


class ManifestTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        # Share only the checkout's read-only revision lookup. All fixture files
        # and CLI outputs live in the temporary tree.
        def revision(flag):
            return subprocess.check_output(["git", "rev-parse", flag], cwd=HERE, text=True).strip()

        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith("ART_") and k not in ("DRY_RUN", "SIGNATURE_VERIFICATION_STATUS")}
        self.env.update(GIT_DIR=revision("--absolute-git-dir"), MAIN_SHA=revision("HEAD"),
                        PYTHON=Path(sys.executable).as_posix(), DIST_DIR="dist", CI_RUN_ID="123",
                        CI_RUN_ATTEMPT="2", BUILD_TIMESTAMP="2026-12-09T00:00:00Z",
                        ART_PANEL="panel-react/dist")
        for path in ["scripts/release", "dist", "panel-react/dist", "src", "release",
                     "android/operator-app/app"]:
            (self.root / path).mkdir(parents=True)
        for name in ["make-release-manifest.sh", "manifest.py", "verify-handover.sh"]:
            if (HERE / name).exists():
                shutil.copy(HERE / name, self.root / "scripts/release")
        (self.root / "Cargo.toml").write_text('[package]\nname = "baft-tunnel"\nversion = "1.2.3"\n')
        (self.root / "src/agent.rs").write_text('const ROUTE: &str = "/v1/status";\n')
        (self.root / "panel-react/package.json").write_text('{"version": "0.1.0",\n "private": true}')
        self.index = self.root / "panel-react/dist/index.html"
        self.index.write_bytes(b"panel")
        (self.root / "android/operator-app/app/build.gradle.kts").write_text('versionName = "0.1.0-draft"')
        self.pin = self.root / "release/engine-manifest.json"
        self.pin.write_text(json.dumps({"engines": [
            {"id": "baft", "version": "0.5.0+pin", "artifact_sha256": hashlib.sha256(ENGINE).hexdigest()}
        ]}))
        self.stage("v1.2.3")

    def stage(self, tag):
        dist = self.root / "dist"
        self.env.update(TAG=tag, ART_ANDROID=f"baft-operator-{tag}-android.apk")
        self.output = dist / f"release-manifest-{tag}.json"
        self.binary = dist / f"baft-tunnel-{tag}-linux-x86_64"
        self.binary.write_bytes(ELF + b"tunnel")
        self.installer = dist / f"{self.binary.name}.tar.gz"
        with tarfile.open(self.installer, "w:gz") as archive:
            info = tarfile.TarInfo(f"{self.binary.name}/baft-tunnel")
            info.size = self.binary.stat().st_size
            archive.addfile(info, io.BytesIO(self.binary.read_bytes()))
        self.apk = dist / self.env["ART_ANDROID"]
        with zipfile.ZipFile(self.apk, "w") as archive:
            archive.writestr("AndroidManifest.xml", b"fixture")
        self.engine = dist / f"baft-engine-{tag}-linux-amd64"
        self.engine.write_bytes(ENGINE)
        self.staged_pin = dist / f"engine-manifest-{tag}.json"
        shutil.copy(self.pin, self.staged_pin)

    def invoke(self, *args, success=True, **env):
        result = subprocess.run([BASH, CLI, *args], cwd=self.root, env=self.env | env,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_handover_rejects_missing_extra_and_changed_downloads_before_checksums(self):
        self.invoke()
        dist = self.root / "dist"
        checksums = dist / "SHA256SUMS"

        def verify(ok=False):
            result = subprocess.run([BASH, "scripts/release/verify-handover.sh"], cwd=self.root,
                                    env=self.env | {"DRY_RUN": "false"},
                                    text=True, capture_output=True)
            self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)
            self.assertEqual(checksums.exists(), ok)

        (dist / "baft-engine-v1.2.3-licenses.tar.gz").write_bytes(b"licenses")
        verify()
        (dist / "baft-tunnel-v1.2.3.sbom.cdx.json").write_bytes(b"{}")
        extra = dist / ".extra"
        extra.touch()
        verify()
        extra.unlink()
        original = self.binary.read_bytes()
        self.binary.write_bytes(original + b"changed")
        verify()
        self.binary.write_bytes(original)
        verify(ok=True)
        self.assertEqual(len(checksums.read_text().splitlines()), 8)

    def test_release_binds_six_components_to_pinned_versions_and_bytes(self):
        self.invoke("dist/" + self.output.name)
        record = json.loads(self.output.read_text())
        self.assertEqual(record["main_sha"], self.env["MAIN_SHA"])
        self.assertEqual(record["product_version"], "1.2.3")
        self.assertEqual(record["api_compatibility_version"], "v1")
        parts = {p["name"]: p for p in record["components"]}
        self.assertEqual(set(parts), {"tunnel-engine", "agent", "installer", "web-panel",
                                      "android-app", "baft-engine"})
        self.assertEqual(parts["baft-engine"]["version"], "0.5.0+pin")
        self.assertEqual(parts["web-panel"]["version"], "0.1.0")
        # GNU sha256sum lines, sorted by relative path, then hashed again.
        self.assertEqual(parts["web-panel"]["sha256"],
                         "819ae3bab5bd25c72d57368b4a886ca04472140d8ac044cadbd3f9c18b372cc1")
        self.assertEqual(parts["android-app"]["version"], "1.2.3")
        self.assertEqual(parts["android-app"]["sha256"], hashlib.sha256(self.apk.read_bytes()).hexdigest())
        self.assertEqual(parts["agent"]["sha256"], parts["tunnel-engine"]["sha256"])
        self.assertIn("SHA256SUMS", record["signature_verification"])
        self.assertIn("cosign", record["signature_verification"])

    def test_check_does_not_rewrite_or_require_original_clock(self):
        self.stage("v1.2.3-rc.1")
        self.invoke()
        original = self.output.read_bytes()
        del self.env["BUILD_TIMESTAMP"]
        self.invoke("--check", "dist/" + self.output.name)
        self.assertEqual(self.output.read_bytes(), original)
        self.assertFalse((self.root / "--check").exists())

    def test_dry_run_is_unsigned_and_bound_to_run(self):
        self.stage("v1.2.3-dryrun.123")
        self.invoke(DRY_RUN="true")
        self.assertIn("unsigned", json.loads(self.output.read_text())["signature_verification"])
        self.invoke("--check")
        self.invoke(success=False, DRY_RUN="false")
        self.invoke(success=False, CI_RUN_ID="456")

    def test_reject_inconsistent_build_identity(self):
        for overrides in [{"MAIN_SHA": "0" * 40}, {"MAIN_SHA": "bad"}, {"DRY_RUN": "true"},
                          {"CI_RUN_ATTEMPT": "0"}, {"CI_RUN_ID": ""}, {"BUILD_TIMESTAMP": "invalid"},
                          {"SIGNATURE_VERIFICATION_STATUS": "verified"}]:
            with self.subTest(overrides=overrides):
                self.invoke(success=False, **overrides)
                self.assertFalse(self.output.exists())

    def test_reject_wrong_version_and_unknown_tag_channels(self):
        for tag in ["v2.0.0", "v2.0.0-rc.1", "v1.2.3-rc.x", "v1.2.3-other"]:
            with self.subTest(tag=tag):
                self.stage(tag)
                self.invoke(success=False)

    def test_reject_missing_and_empty_artifacts(self):
        for path in [self.engine, self.binary, self.apk, self.installer, self.index, self.staged_pin]:
            with self.subTest(artifact=path.name):
                data = path.read_bytes()
                path.unlink()
                self.invoke(success=False)
                path.write_bytes(b"")
                self.invoke(success=False)
                path.write_bytes(data)

    def test_reject_invalid_artifact_or_different_pin(self):
        for path in [self.engine, self.binary, self.apk, self.installer, self.staged_pin]:
            with self.subTest(artifact=path.name):
                data = path.read_bytes()
                path.write_bytes(ELF + b"different" if path == self.engine else b"broken")
                self.invoke(success=False)
                path.write_bytes(data)

    def test_installer_must_ship_the_staged_binary_in_its_package_directory(self):
        data = self.binary.read_bytes()
        self.binary.write_bytes(ELF + b"other release")
        self.invoke(success=False)
        self.binary.write_bytes(data)
        with tarfile.open(self.installer, "w:gz") as archive:
            archive.add(self.binary, arcname="wrong-directory/baft-tunnel")
        self.invoke(success=False)

    def test_panel_tree_cannot_be_replaced_by_a_file(self):
        self.index.unlink()
        self.index.parent.rmdir()
        self.index.parent.write_bytes(b"not a panel directory")
        self.invoke(success=False)

    def test_reject_ambiguous_json(self):
        self.invoke()
        original = self.output.read_text()
        self.output.write_text('{"tag": "v9.9.9",' + original[1:])
        self.invoke("--check", success=False)

    def test_reject_path_escape_and_links(self):
        shutil.copy(self.apk, self.root / "other.apk")
        self.invoke(success=False, ART_ANDROID="../other.apk")
        if os.name != "nt":
            self.apk.unlink()
            self.apk.symlink_to("../other.apk")
            self.invoke(success=False)

    def test_check_rejects_changed_run_and_panel(self):
        self.invoke()
        self.invoke("--check", success=False, CI_RUN_ATTEMPT="3")
        self.index.write_bytes(b"different")
        self.invoke("--check", success=False)

    def test_check_rejects_modified_metadata_or_changed_component(self):
        self.invoke()
        del self.env["BUILD_TIMESTAMP"]
        record = json.loads(self.output.read_text())
        for key, value in [("tag", "v1.2.3-rc.1"), ("main_sha", "a" * 40),
                           ("signature_verification", "verified"), ("product_version", "9.0.0"),
                           ("build_timestamp", "2026-02-31T00:00:00Z"),
                           ("components", record["components"][:-1])]:
            with self.subTest(key=key):
                self.output.write_text(json.dumps(record | {key: value}))
                self.invoke("--check", success=False)
        self.output.write_text(json.dumps(record))
        with zipfile.ZipFile(self.apk, "a") as archive:
            archive.writestr("classes.dex", b"changed")
        self.invoke("--check", success=False)

    def test_reject_mixed_agent_versions(self):
        (self.root / "src/agent.rs").write_text('"/v1/status" | "/v2/info"')
        self.invoke(success=False)


if __name__ == "__main__":
    unittest.main()
