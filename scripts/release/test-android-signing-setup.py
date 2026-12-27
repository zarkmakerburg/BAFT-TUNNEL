"""Offline registration test with a disposable key and an in-memory GitHub substitute."""
import base64
import importlib.util
import secrets
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("signing", Path(__file__).with_name("setup-android-signing.py"))
signing = importlib.util.module_from_spec(spec)
spec.loader.exec_module(signing)


class SetupTest(unittest.TestCase):
    def test_owner_only(self):
        with patch.object(signing, "gh", return_value="other"), self.assertRaisesRegex(SystemExit, "owner"):
            signing.setup(None)

    def test_refuse_rotation(self):
        with patch.object(signing, "gh", side_effect=["zarkmakerburg", "ANDROID_RELEASE_KEYSTORE"]), self.assertRaisesRegex(SystemExit, "overwrite"):
            signing.setup(None)

    def test_local_key_and_four_secrets(self):
        stored = {}
        def fake(*args, value=None):
            if args[0]=="api":
                return "zarkmakerburg"
            self.assertEqual(args[-1] if args[1]=="set" else args[3], signing.REPO)
            if args[1]=="list":
                return "\n".join(stored)
            self.assertEqual(args[1],"set")
            stored[args[2]] = value
        password = secrets.token_hex(32)
        with tempfile.TemporaryDirectory() as td, patch.object(signing,"gh",side_effect=fake), \
                patch.object(signing.getpass,"getpass",return_value=password), patch("builtins.input",return_value="REGISTER"):
            path = Path(td)/"test.p12"
            signing.setup(path)
            self.assertEqual(len(stored),4)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertTrue(base64.b64decode(stored["ANDROID_RELEASE_KEYSTORE"]) == path.read_bytes())
            self.assertTrue(stored["ANDROID_RELEASE_KEY_PASSWORD"] == stored["ANDROID_RELEASE_STORE_PASSWORD"] == password.encode())
            with self.assertRaises(SystemExit):
                signing.generate(path,password)


if __name__ == "__main__":
    unittest.main()
