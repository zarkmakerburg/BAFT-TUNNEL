#!/usr/bin/env bash
set +x
set -euo pipefail
umask 077
export GH_HOST=github.com
unset GH_DEBUG GH_PROMPT_DISABLED
repo=zarkmakerburg/BAFT-TUNNEL
prefix=ANDROID_RELEASE
dir=$HOME/.baft-operator-signing
ks=$dir/release.p12
alias_name=baft-operator
if [[ -n ${TERMUX_VERSION:-} || ${PREFIX:-} == *com.termux* ]]; then
  command -v gh >/dev/null && command -v openssl >/dev/null || pkg install -y gh openssl-tool
fi
command -v gh >/dev/null && command -v openssl >/dev/null || { echo 'Install gh and openssl first.'; exit 1; }
gh auth status --hostname github.com >/dev/null 2>&1 || gh auth login --hostname github.com --web --git-protocol https
[[ $(gh api user --jq .login) == zarkmakerburg ]] || { echo 'Wrong GitHub account'; exit 1; }
names() { gh secret list --repo "$repo" --json name --jq '.[].name'; }
before=$(names)
grep -qx ANDROID_RELEASE_KEY_ALIAS <<<"$before" || { echo 'Expected alias missing'; exit 1; }
if [[ ! -e "$ks" ]]; then
  if grep -Eq '^ANDROID_RELEASE_(KEYSTORE|KEY_PASSWORD|STORE_PASSWORD)$' <<<"$before"; then
    echo 'Existing signing secrets found. Restore original release.p12 first.'; exit 1
  fi
  echo 'Only for the first signed Android release. This creates a NEW permanent signing key on this device.'
  read -r -p 'Type CREATE to continue: ' choice </dev/tty
  [[ $choice == CREATE ]] || exit 1
fi
mkdir -p "$dir"
chmod 700 "$dir"
read -r -s -p 'Keystore password (32+ ASCII letters/digits, save in password manager): ' pw </dev/tty
echo
[[ $pw =~ ^[a-zA-Z0-9]{32,}$ ]] || { echo 'Invalid password format'; exit 1; }
if [[ ! -e "$ks" ]]; then
  read -r -s -p 'Repeat password: ' again </dev/tty
  echo
  [[ $pw == "$again" ]] || exit 1
  unset again
  work=$(mktemp -d "$dir/tmp.XXXXXXXX")
  trap 'rm -rf -- "$work"' EXIT
  openssl req -new -x509 -newkey rsa:4096 -sha384 -days 10000 -subj '/CN=BAFT Operator/O=BAFT/C=IR' -passout fd:3 3<<<"$pw" -keyout "$work/key.pem" -out "$work/cert.pem"
  openssl pkcs12 -export -in "$work/cert.pem" -inkey "$work/key.pem" -name "$alias_name" -passin fd:3 -passout fd:4 3<<<"$pw" 4<<<"$pw" -out "$work/release.p12"
  ln "$work/release.p12" "$ks"
fi
openssl pkcs12 -in "$ks" -passin fd:3 3<<<"$pw" -nokeys | openssl x509 -noout -fingerprint -sha256
echo "Back up $ks offline in two secure locations. Keep the password separately."
for suffix in STORE_PASSWORD KEY_PASSWORD KEYSTORE; do
  name=${prefix}_$suffix
  if grep -qx "$name" <<<"$before"; then
    echo "Preserving $name"; continue
  fi
  if [[ $suffix == KEYSTORE ]]; then
    openssl base64 -A -in "$ks" | gh secret set "$name" --repo "$repo"
  else
    printf %s "$pw" | gh secret set "$name" --repo "$repo"
  fi
done
unset pw
after=$(names)
for suffix in KEY_ALIAS STORE_PASSWORD KEY_PASSWORD KEYSTORE; do
  grep -qx "${prefix}_$suffix" <<<"$after"
done
echo 'Four secret names verified. Signing must still pass on GitHub.'
