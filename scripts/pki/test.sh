#!/usr/bin/env bash
set -Eeuo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
PKI="$ROOT/scripts/pki/baft-pki.sh"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/baft-pki-test.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
umask 077

# Refuse occupied output paths before generating either file, including dangling links.
for output in node.key node.csr; do
  for kind in regular symlink dangling; do
    case_dir="$TMP/output-$output-$kind"
    node_dir="$case_dir/node"
    target="$case_dir/target"
    mkdir -p "$node_dir"
    printf 'keep-existing-output\n' > "$case_dir/expected"
    case "$kind" in
      regular) cp "$case_dir/expected" "$node_dir/$output" ;;
      symlink) cp "$case_dir/expected" "$target"; ln -s "$target" "$node_dir/$output" ;;
      dangling) ln -s "$target" "$node_dir/$output" ;;
    esac
    status=0
    "$PKI" new-node output-test "$node_dir" > "$case_dir/result.log" 2>&1 || status=$?
    [[ "$status" == 2 ]] || {
      echo "new-node $output $kind returned $status, expected refusal (2)" >&2; exit 1;
    }
    grep -Fq 'baft-pki: node key or CSR already exists; refusing to overwrite' "$case_dir/result.log"
    if [[ "$kind" == regular ]]; then
      [[ ! -L "$node_dir/$output" ]]
      cmp -s "$case_dir/expected" "$node_dir/$output"
    else
      [[ -L "$node_dir/$output" && "$(readlink "$node_dir/$output")" == "$target" ]]
      if [[ "$kind" == dangling ]]; then
        [[ ! -e "$target" && ! -L "$target" ]]
      else
        cmp -s "$case_dir/expected" "$target"
      fi
    fi
    sibling=node.key
    [[ "$output" != node.key ]] || sibling=node.csr
    [[ ! -e "$node_dir/$sibling" && ! -L "$node_dir/$sibling" ]] || {
      echo "new-node created $sibling while refusing $output $kind" >&2; exit 1;
    }
  done
done
echo "BAFT_PKI_OUTPUT_GUARD=PASS (6 existing-file and symlink cases)"

CA="$TMP/ca"
NODE="$TMP/iran"
REVOKED="$TMP/revoked"
mkdir -p "$CA/newcerts"
: > "$CA/index.txt"
printf '1000\n' > "$CA/serial"
printf '1000\n' > "$CA/crlnumber"
openssl req -x509 -newkey rsa:3072 -nodes -keyout "$CA/ca.key" -out "$CA/ca.crt" \
  -days 2 -sha256 -subj "/CN=BAFT-TUNNEL Test CA" \
  -addext "basicConstraints=critical,CA:TRUE,pathlen:0" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" >/dev/null 2>&1
cat > "$CA/openssl.cnf" <<EOF
[ ca ]
default_ca = CA_default
[ CA_default ]
database = "$CA/index.txt"
new_certs_dir = "$CA/newcerts"
certificate = "$CA/ca.crt"
private_key = "$CA/ca.key"
serial = "$CA/serial"
crlnumber = "$CA/crlnumber"
default_md = sha256
default_days = 30
default_crl_days = 2
policy = policy_node
unique_subject = no
copy_extensions = none
crl_extensions = crl_ext
[ policy_node ]
commonName = supplied
[ crl_ext ]
authorityKeyIdentifier = keyid:always
EOF
openssl ca -gencrl -batch -config "$CA/openssl.cnf" -out "$CA/ca.crl" >/dev/null 2>&1

"$PKI" new-node iran "$NODE"
if stat -c '%a' "$NODE/node.key" >/dev/null 2>&1; then
  key_mode="$(stat -c '%a' "$NODE/node.key")"
else
  key_mode="$(stat -f '%Lp' "$NODE/node.key")"
fi
[[ "$key_mode" == "600" ]] || { echo "node private key mode is $key_mode, expected 600" >&2; exit 1; }
[[ ! -e "$NODE/ca.key" ]]
"$PKI" issue-node "$CA" iran "$NODE/node.csr" "$NODE" tunnel.iran.example.test 30
"$PKI" verify-node "$CA" "$NODE/ca.crl" "$NODE/node.crt" iran tunnel.iran.example.test >/dev/null
openssl x509 -in "$NODE/node.crt" -noout -ext subjectAltName | grep -Fq 'URI:urn:baft-tunnel:node:iran'
openssl x509 -in "$NODE/node.crt" -noout -ext subjectAltName | grep -Fq 'DNS:tunnel.iran.example.test'
if "$PKI" verify-node "$CA" "$NODE/ca.crl" "$NODE/node.crt" iran other.iran.example.test >/dev/null 2>&1; then
  echo "certificate was accepted for the wrong server DNS name" >&2
  exit 1
fi
ABROAD="$TMP/abroad"
"$PKI" new-node abroad "$ABROAD"
"$PKI" issue-node "$CA" abroad "$ABROAD/node.csr" "$ABROAD" 192.0.2.10 30
"$PKI" verify-node "$CA" "$ABROAD/ca.crl" "$ABROAD/node.crt" abroad 192.0.2.10 >/dev/null
openssl x509 -in "$ABROAD/node.crt" -noout -ext subjectAltName | grep -Fq 'IP Address:192.0.2.10'
[[ ! -e "$NODE/ca.key" ]] || { echo "CA private key leaked into node bundle" >&2; exit 1; }

# BAFT engine profile: exactly one URI SAN urn:baft:node:<id>; tcp-tls verification refuses it.
BNODE="$TMP/baft-node"
"$PKI" new-node bnode "$BNODE"
"$PKI" issue-baft-node "$CA" bnode "$BNODE/node.csr" "$BNODE" bnode.example.test 30 >/dev/null
"$PKI" verify-baft-node "$CA" "$BNODE/ca.crl" "$BNODE/node.crt" bnode bnode.example.test >/dev/null
[[ "$(openssl x509 -in "$BNODE/node.crt" -noout -ext subjectAltName | grep -o 'URI:[^,]*' | tr -d ' ')" == "URI:urn:baft:node:bnode" ]] ||
  { echo "baft certificate must carry exactly the baft node URI" >&2; exit 1; }
if "$PKI" verify-node "$CA" "$BNODE/ca.crl" "$BNODE/node.crt" bnode bnode.example.test >/dev/null 2>&1; then
  echo "baft-profile certificate was accepted as a tcp-tls node certificate" >&2; exit 1
fi
if "$PKI" verify-baft-node "$CA" "$NODE/ca.crl" "$NODE/node.crt" iran tunnel.iran.example.test >/dev/null 2>&1; then
  echo "tcp-tls certificate was accepted as a baft node certificate" >&2; exit 1
fi

if "$PKI" issue-node "$CA" abroad "$NODE/node.csr" "$TMP/wrong-cn" tunnel.abroad.example.test 30 >/dev/null 2>&1; then
  echo "CSR subject mismatch was accepted" >&2
  exit 1
fi
if "$PKI" new-node ../escape "$TMP/invalid" >/dev/null 2>&1; then
  echo "path-like node ID was accepted" >&2
  exit 1
fi
if "$PKI" verify-node "$CA" "$NODE/ca.crl" "$NODE/node.crt" abroad tunnel.iran.example.test >/dev/null 2>&1; then
  echo "certificate was accepted for the wrong node ID" >&2
  exit 1
fi

"$PKI" revoke-node "$CA" "$NODE/node.crt" "$REVOKED" >/dev/null
if "$PKI" verify-node "$CA" "$REVOKED/ca.crl" "$NODE/node.crt" iran tunnel.iran.example.test >/dev/null 2>&1; then
  echo "revoked certificate was accepted" >&2
  exit 1
fi
openssl crl -in "$REVOKED/ca.crl" -noout -text | grep -q 'Revoked Certificates'
# renew-crl: new CRL number, requested validity (beats default_crl_days = 2), revocations kept.
before="$(openssl crl -in "$REVOKED/ca.crl" -noout -crlnumber | cut -d= -f2)"
"$PKI" renew-crl "$CA" "$TMP/renewed" 30 >/dev/null
after="$(openssl crl -in "$TMP/renewed/ca.crl" -noout -crlnumber | cut -d= -f2)"
(( after > before )) || { echo "renew-crl did not increase the CRL number ($before -> $after)" >&2; exit 1; }
next="$(openssl crl -in "$TMP/renewed/ca.crl" -noout -nextupdate | cut -d= -f2)"
next_epoch="$(date -d "$next" +%s 2>/dev/null || date -j -f '%b %e %T %Y %Z' "$next" +%s)"
left_days=$(( (next_epoch - $(date +%s)) / 86400 ))
(( left_days >= 29 && left_days <= 30 )) || { echo "renewed CRL validity is $left_days days, expected 30" >&2; exit 1; }
"$ROOT/scripts/pki/crl-status.sh" "$TMP/renewed/ca.crl" 72 >/dev/null || { echo "crl-status rejected the renewed CRL" >&2; exit 1; }
if "$PKI" verify-node "$CA" "$TMP/renewed/ca.crl" "$NODE/node.crt" iran tunnel.iran.example.test >/dev/null 2>&1; then
  echo "renewed CRL dropped an earlier revocation" >&2
  exit 1
fi
"$PKI" verify-node "$CA" "$TMP/renewed/ca.crl" "$ABROAD/node.crt" abroad 192.0.2.10 >/dev/null
cmp -s "$CA/ca.crt" "$TMP/renewed/ca.crt" || { echo "renew-crl did not copy ca.crt" >&2; exit 1; }
[[ ! -e "$TMP/renewed/ca.key" ]] || { echo "CA private key leaked by renew-crl" >&2; exit 1; }
"$PKI" renew-crl "$CA" "$TMP/default-days" >/dev/null
for bad in 1 91 abc; do
  if "$PKI" renew-crl "$CA" "$TMP/bad-$bad" "$bad" >/dev/null 2>&1; then
    echo "renew-crl accepted validity $bad" >&2
    exit 1
  fi
done
if "$PKI" renew-crl "$CA" "$TMP/renewed" 30 >/dev/null 2>&1; then
  echo "renew-crl overwrote an existing ca.crl" >&2
  exit 1
fi

mkdir -p "$TMP/not-empty"
: > "$TMP/not-empty/keep"
if "$PKI" init-ca "$TMP/not-empty" </dev/null >/dev/null 2>&1; then
  echo "init-ca overwrote a non-empty directory" >&2
  exit 1
fi

if "$PKI" init-ca "$TMP/bad-name-ca" 'bad/name' </dev/null >/dev/null 2>&1; then
  echo "init-ca accepted an invalid CA name" >&2
  exit 1
fi
[[ ! -e "$TMP/bad-name-ca/ca.key" ]] || { echo "init-ca created a CA for an invalid name" >&2; exit 1; }
echo "BAFT_PKI_TEST=PASS (P-256 node CSR, CA signing, URI/DNS/IP SANs, 0600 node key, CA isolation, revocation, CRL renewal, mismatch rejection)"
