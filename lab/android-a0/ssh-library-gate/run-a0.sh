#!/usr/bin/env bash
# Android A0 gate: build the SSH client comparison harness, generate test key
# material with ssh-keygen, run every check and write the SBOM.
#
# Nothing leaves this machine: the SSH server is Apache MINA SSHD inside the
# harness JVM, bound to 127.0.0.1 on an ephemeral port.
#
# Usage: ./run-a0.sh [work-dir]
# Requires: Java 21+, Maven 3.9+, ssh-keygen.
set -euo pipefail

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
work=${1:-"$here/work"}
evidence="$work/evidence"

: "${JAVA_HOME:?set JAVA_HOME to a JDK 21+}"
command -v ssh-keygen >/dev/null || { echo "ssh-keygen is required" >&2; exit 1; }
[[ -x "$here/mvnw" ]] && mvn=("$here/mvnw") || mvn=(mvn)

mkdir -p "$work" "$evidence"

gen() {
  local path=$1
  shift
  [[ -f "$path" ]] || ssh-keygen -q -C "$(basename "$path")" -f "$path" "$@"
}

gen "$work/host_ed25519" -t ed25519 -N ''
gen "$work/other_ed25519" -t ed25519 -N ''
gen "$work/host_rsa" -t rsa -b 3072 -N ''
gen "$work/user_ed25519" -t ed25519 -N ''
gen "$work/user_rsa" -t rsa -b 3072 -N ''
gen "$work/user_ed25519_enc" -t ed25519 -N 'a0-passphrase'
cat "$work/user_ed25519.pub" "$work/user_rsa.pub" "$work/user_ed25519_enc.pub" > "$work/authorized_keys"
chmod 600 "$work/authorized_keys"

"${mvn[@]}" -B -q -f "$here/pom.xml" compile
"${mvn[@]}" -B -q -f "$here/pom.xml" exec:java -Dexec.args="$work" | tee "$evidence/a0-results.txt"
[[ ${PIPESTATUS[0]} -eq 0 ]]

"${mvn[@]}" -B -q -f "$here/pom.xml" cyclonedx:makeBom
cp "$here/target/a0-sbom.json" "$evidence/a0-sbom.json"
"${mvn[@]}" -B -f "$here/pom.xml" dependency:tree > "$evidence/dependency-tree.txt" 2>&1

python3 - "$evidence/a0-sbom.json" <<'PY' | tee "$evidence/a0-licenses.txt"
import json, sys, collections
doc = json.load(open(sys.argv[1]))
lic = collections.Counter()
def lic_name(entry):
    inner = entry.get("license", entry)
    return inner.get("id") or inner.get("name") or "NOASSERTION"

for c in doc.get("components", []):
    names = [lic_name(l) for l in c.get("licenses", [])] or ["NOASSERTION"]
    for n in names:
        lic[n] += 1
print("A0 SBOM components=%d" % len(doc.get("components", [])))
for name, count in sorted(lic.items()):
    print("A0 license %s components=%d" % (name, count))
PY

echo "A0 evidence written to $evidence"
