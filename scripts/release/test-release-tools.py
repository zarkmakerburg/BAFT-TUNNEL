"""Regression tests for the shell operations used on release runners."""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


TOOLS = Path(__file__).with_name("release-tools.sh").resolve()


class ReleaseToolsTest(unittest.TestCase):
    def shell(self, command, *args, data="", ok=True):
        result = subprocess.run(
            [shutil.which("bash"), "-euo", "pipefail", "-c", 'source "$0"; ' + command,
             TOOLS.as_posix(), *args],
            text=True, input=data, capture_output=True, timeout=15,
        )
        self.assertEqual(result.returncode == 0, ok, result.stderr or result.stdout)
        return result.stdout.strip()

    def test_release_identity(self):
        for tag in ("v0.6.2", "v0.6.2-rc.1"):
            self.assertEqual(self.shell('release_version "$1" false 812', tag,
                                        data='[package]\nversion = "0.6.2"\n'), "0.6.2")
        for tag in ("v0.6.1", "v0.6.20-rc.1", "v0.6.2-dryrun.812", "v0.6.2-rc.",
                    "v0.6.2-rc.0", "v0.6.2-dev"):
            self.shell('release_version "$1" false 812', tag,
                       data='[package]\nversion = "0.6.2"\n', ok=False)
        self.shell("release_version v0.6.2 false 812",
                   data='[dependencies.example]\nversion = "0.6.2"\n', ok=False)

    def test_dry_run_uses_the_package_version(self):
        self.assertEqual(self.shell("release_version feature true 812",
                                    data='[package]\nversion = "1.2.3"\n'), "1.2.3")

    def test_binary_check_with_large_tail_and_null_bytes(self):
        with tempfile.TemporaryDirectory() as d:
            binary = Path(d) / "binary"
            binary.write_bytes(b"\0baft-udp-datagram/1\0" + b"x" * 2_000_000)
            self.shell('check_datagram "$1"', binary.as_posix())
            binary.write_bytes(b"\0baft-udp-datagram/2\0")
            self.shell('check_datagram "$1"', binary.as_posix(), ok=False)

    def test_only_ignore_the_license_producers_sigpipe(self):
        for status in (0, 7):
            self.shell('manager() { read -r answer; [[ "$answer" == y ]]; return "$1"; }; '
                       'accept_licenses manager "$1"', str(status), ok=status == 0)

    def test_android_distribution_version(self):
        self.assertEqual(self.shell("android_version_code 0.6.2"), "106002")
        self.assertEqual(self.shell("android_version_code 1.0.0"), "1100000")
        for version in ("0.6.1000", "0.1000.1", "2100.0.0", "1.02.3", "1.2.x"):
            self.shell('android_version_code "$1"', version, ok=False)

    def test_read_back_built_apk_metadata(self):
        row = "package: name='io.baft.operator' versionCode='106002' versionName='0.6.2'"
        self.shell("verify_badging 0.6.2", data=row + " platformBuildVersionCode='35'\n")
        for bad in (row.replace("operator", "debug"), row.replace("106002", "1"),
                    row.replace("0.6.2", "0.6.20"), row + "\napplication-debuggable", ""):
            self.shell("verify_badging 0.6.2", data=bad + "\n", ok=False)


if __name__ == "__main__":
    unittest.main()
