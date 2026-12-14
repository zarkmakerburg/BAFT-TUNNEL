"""One-time owner workstation setup for BAFT-TUNNEL. Requires gh, JDK 17+ and a private terminal."""
import base64
import getpass
import os
from pathlib import Path
import subprocess
import sys

REPO = "github.com/zarkmakerburg/BAFT-TUNNEL"
ALIAS = "baft-operator"
PREFIX = "ANDROID_RELEASE_"


def gh(*args, value=None):
    env = dict(os.environ, GH_HOST="github.com", GH_PROMPT_DISABLED="1")
    env.pop("GH_DEBUG", None)
    return subprocess.run(["gh", *args], input=value, stdout=subprocess.PIPE,
                          check=True, env=env).stdout.decode().strip()


def names():
    return set(gh("secret", "list", "--repo", REPO, "--json", "name",
                  "--jq", ".[].name").splitlines())


def generate(path, password):
    if path.exists() or path.is_symlink():
        raise SystemExit("Choose an unused destination for the keystore.")
    env = dict(os.environ, BAFT_NEW_PASS=password)
    subprocess.run(["keytool", "-genkeypair", "-keystore", str(path),
                    "-alias", ALIAS, "-keyalg", "RSA", "-keysize", "4096",
                    "-validity", "10000", "-storetype", "PKCS12",
                    "-dname", "CN=BAFT Operator, O=BAFT, C=IR",
                    "-storepass:env", "BAFT_NEW_PASS"], check=True, env=env)
    path.chmod(0o600)
    subprocess.run(["keytool", "-list", "-v", "-alias", ALIAS, "-keystore",
                    str(path), "-storepass:env", "BAFT_NEW_PASS"], check=True, env=env)


def setup(path):
    if gh("api", "user", "--jq", ".login") != "zarkmakerburg":
        raise SystemExit("Select the repository owner account in gh.")
    if any(n.startswith(PREFIX) and n != PREFIX+"KEY_ALIAS" for n in names()):
        raise SystemExit("Existing signing material found. Refusing to overwrite.")
    password = getpass.getpass("Use a new 32+ character random password saved in your password manager: ")
    if not password.isascii() or not password.isprintable() or len(password) < 32 or password.strip()!=password:
        raise SystemExit("Expected 32+ printable ASCII characters without outer spaces.")
    if password != getpass.getpass("Confirm password: "):
        raise SystemExit("Password mismatch.")
    generate(path, password)
    print("Keep two secure offline backups. If registration fails, retain this exact key.")
    if input("Type REGISTER to set the four BAFT-TUNNEL signing secrets: ") != "REGISTER":
        raise SystemExit("Registration cancelled. The local key remains on disk.")
    data = {"KEY_ALIAS": ALIAS.encode(), "STORE_PASSWORD": password.encode(),
            "KEY_PASSWORD": password.encode(), "KEYSTORE": base64.b64encode(path.read_bytes())}
    for suffix, value in data.items():
        gh("secret", "set", PREFIX+suffix, "--repo", REPO, value=value)
    if not {PREFIX+s for s in data} <= names():
        raise SystemExit("Incomplete registration. See docs/RELEASE_ANDROID_SIGNING.md.")
    print("All four names present. Verify the signed release certificate fingerprint.")


if __name__ == "__main__":
    if not sys.stdin.isatty() or len(sys.argv)!=2:
        raise SystemExit("Run from a private terminal with one new path outside all repositories.")
    os.umask(0o077)
    target = Path(sys.argv[1]).expanduser().absolute()
    if any((parent / ".git").exists() for parent in target.resolve().parents):
        raise SystemExit("Choose a destination outside Git.")
    setup(target)
