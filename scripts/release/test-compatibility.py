"""Regression tests for the unified product source gate. No SDK or network required."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


CHECK = Path(__file__).with_name("check-compatibility.sh").resolve()
AGENT = "src/agent.rs"
PANEL = "panel-react/src/api.ts"
ANDROID = "android/operator-app/app"
CLIENT = ANDROID + "/src/main/java/io/baft/operator/agent/AgentApiClient.kt"
GRADLE = ANDROID + "/build.gradle.kts"


class Compatibility(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.write("Cargo.toml", '[package]\nname = "baft-tunnel"\nversion = "1.2.3"')
        self.write("panel-react/package.json", '{"version": "0.1.0", "private": true}')
        self.write(AGENT, 'let route = "/v1/status";')
        self.write(PANEL, "const route = '/v1/status';")
        self.write(CLIENT, 'get(port, session, "/v1/status")')
        self.write(GRADLE, 'versionCode = 1\nversionName = "0.1.0-draft"')

    def write(self, name, contents):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents + "\n", encoding="utf-8", newline="\n")

    def check(self, expected, **settings):
        env = dict(os.environ, PYTHON=sys.executable, RELEASE_VERSION_NAME="1.2.3")
        env.update(settings)
        run = subprocess.run(
            [shutil.which("bash") or "bash", CHECK.as_posix(), self.root.as_posix()],
            env=env, text=True, capture_output=True, check=False,
        )
        log = run.stdout + run.stderr
        self.assertEqual(run.returncode, expected, log)
        self.assertIn("INCOMPATIBLE:" if expected else "COMPATIBLE product=1.2.3 api=v1", log)
        return log

    def test_records_internal_version_and_allows_draft_before_override(self):
        self.assertIn("panel_internal_version=0.1.0\n", self.check(0))
        self.write(GRADLE, 'versionCode = 101002\nversionName = "1.2.3"')
        self.check(0)

    def test_ignores_comments_tests_and_non_route_strings(self):
        self.write(AGENT, 'let path = "/v1/status"; // "/v2/test"\n'
                   '#[cfg(test)]\nmod tests {\n    reject("/v9/status");\n}')
        self.write(PANEL, '/*\n  "/v2/legacy"\n*/\nconst route = "/v1/status";\n'
                   'const example = "https://example.test/v2/manual"; // "/v4/old"')
        self.write(CLIENT, 'val path = "/v1/status" // "/v3/deprecated"')
        self.check(0)

    def test_mixed_agent_versions_fail(self):
        self.write(AGENT, 'let routes = ["/v1/status", "/v2/status"];')
        self.check(1)

    def test_mixed_panel_versions_fail(self):
        for literal in ("'/v2/status'", '"/v2/status"', "`/v10/operations?${query}`"):
            with self.subTest(literal=literal):
                self.write("panel-react/src/pages/Test.tsx", f"call('GET', {literal});")
                self.check(1)

    def test_mixed_android_versions_fail(self):
        self.write(CLIENT, 'get("/v1/status")\nget("/v2/operations?id=$id")')
        self.check(1)

    def test_interpolated_api_origins_still_expose_the_route_version(self):
        self.write(PANEL, "fetch(`${base}/v2/status`);\nfetch('/v1/status');")
        self.check(1)
        self.write(PANEL, "fetch(`${base}/v1/status`);")
        self.write(CLIENT, 'get("/v1/status")\nget("$base/v2/status")')
        self.check(1)
        self.write(CLIENT, 'get("${host}/v1/status")')
        self.check(0)

    def test_no_route_evidence_fails(self):
        for file in (AGENT, PANEL, CLIENT):
            with self.subTest(file=file):
                original = (self.root / file).read_text(encoding="utf-8")
                self.write(file, '// "/v1/status"')
                self.check(1)
                self.write(file, original)

    def test_android_is_required_even_in_development(self):
        (self.root / GRADLE).unlink()
        self.check(1, ALLOW_MISSING_ANDROID="1", RELEASE_VERSION_NAME="")

    def test_version_code_must_be_a_single_positive_integer(self):
        for code in ("0", "-1", "1 + 1", "2147483648", "1\nversionCode = 2"):
            with self.subTest(code=code):
                self.write(GRADLE, f'// versionCode = 1\nversionCode = {code}\nversionName = "1.2.3"')
                self.check(1)

    def test_version_name_must_match_or_be_a_draft(self):
        self.check(1, RELEASE_VERSION_NAME="1.2.2")
        for value in ('"1.2.2"', '"1.2.3" + "-test"', '"1.2.2-draft-other"', '""'):
            with self.subTest(value=value):
                self.write(GRADLE, f'versionCode = 1\n// versionName = "1.2.3"\nversionName = {value}')
                self.check(1)

    def test_panel_dependency_cannot_stand_in_for_missing_package_version(self):
        self.write("panel-react/package.json", '{"dep": {"version": "9.0.0", "foo": true}}')
        self.check(1)

    def test_cargo_dependency_cannot_stand_in_for_missing_product_version(self):
        self.write("Cargo.toml", '[package]\nname = "baft-tunnel"\n[dependencies.example]\nversion = "1.2.3"')
        self.check(1)


if __name__ == "__main__":
    unittest.main()
