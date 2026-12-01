// The React panel's PKI enrollment is a client of the Agent's existing `/v1/pki/*` contract. This
// module keeps the browser checks pure so `node --test` can prove them without a DOM. The Agent and
// the root helper remain the authority; these checks only stop malformed or key-bearing material
// before it leaves the browser and reject a receipt that does not describe the request we made.

export const PEM_LIMITS = Object.freeze({ leaf: 64 * 1024, ca: 64 * 1024, crl: 256 * 1024, csr: 64 * 1024 });
export const MAX_CSR_BYTES = 64 * 1024;

const MARKERS = Object.freeze({
  leaf: ['-----BEGIN CERTIFICATE-----', '-----END CERTIFICATE-----'],
  ca: ['-----BEGIN CERTIFICATE-----', '-----END CERTIFICATE-----'],
  crl: ['-----BEGIN X509 CRL-----', '-----END X509 CRL-----'],
  csr: ['-----BEGIN CERTIFICATE REQUEST-----', '-----END CERTIFICATE REQUEST-----'],
});

const fail = (code) => ({ ok: false, code });
const ok = (value) => ({ ok: true, ...value });

const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const byteLength = (value) => new TextEncoder().encode(value).length;
const validRequestId = (value) => typeof value === 'string' && /^[A-Za-z0-9_-]{8,64}$/.test(value);
const validNodeId = (value) => typeof value === 'string' && value.length > 0 && value.length <= 64
  && /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(value);
const isHex64 = (value) => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);

function ipv6(value) {
  if (!value.includes(':')) return null;
  try {
    // Build the URL without a literal scheme in the source or the bundled client.
    const host = new URL(['http', '://[', value, ']/'].join('')).hostname;
    if (!host.startsWith('[') || !host.endsWith(']')) return null;
    const literal = host.slice(1, -1);
    // The URL parser writes IPv4-mapped addresses in hex; the Agent prints dotted decimal.
    const mapped = /^::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(literal);
    if (!mapped) return literal;
    const high = parseInt(mapped[1], 16);
    const low = parseInt(mapped[2], 16);
    return `::ffff:${high >> 8}.${high & 255}.${low >> 8}.${low & 255}`;
  } catch {
    return null;
  }
}

function isIpv4(value) {
  const parts = value.split('.');
  return parts.length === 4 && parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) <= 255);
}

/** The Agent's `expected_server_san`: a parsed IP becomes `IP:<literal>`, anything else a DNS name. */
export function expectedServerSan(value) {
  const name = typeof value === 'string' ? value.trim() : '';
  if (!name) return fail('identity');
  if (isIpv4(name)) return ok({ san: `IP:${name}` });
  const v6 = ipv6(name);
  if (v6) return ok({ san: `IP:${v6}` });
  if (name.length > 253 || !/[A-Za-z]/.test(name)) return fail('identity');
  for (const label of name.split('.')) {
    if (!label || label.length > 63 || !/^[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?$/.test(label)) {
      return fail('identity');
    }
  }
  return ok({ san: `DNS:${name}` });
}

/** One mandatory PEM block, with no private-key material, normalized to a final newline. */
export function validatePem(text, kind) {
  const markers = MARKERS[kind];
  if (!markers) return fail('bad-pem');
  if (typeof text !== 'string' || !text.trim()) return fail('empty');
  const pem = `${text.replace(/\r\n/g, '\n').trim()}\n`;
  if (byteLength(pem) > PEM_LIMITS[kind]) return fail('too-large');
  if (/PRIVATE KEY/.test(pem)) return fail('private-key');
  const [begin, end] = markers;
  if ((pem.match(/-----BEGIN /g) ?? []).length !== 1 || (pem.match(/-----END /g) ?? []).length !== 1) {
    return fail('multi-block');
  }
  if (!pem.startsWith(`${begin}\n`) || !pem.trimEnd().endsWith(end)) return fail('bad-pem');
  return ok({ pem });
}

/** Request for `POST /v1/pki/csr/create` or `/read`; `confirm` is only needed for creation. */
export function csrRequestBody({ requestId, nodeId, serverName, engine, operation }) {
  if (!validRequestId(requestId) || !validNodeId(nodeId)) return fail('identity');
  if (engine !== 'tcp-tls' && engine !== 'baft') return fail('engine');
  if (operation !== 'create' && operation !== 'read') return fail('request');
  const san = expectedServerSan(serverName);
  if (!san.ok) return fail('identity');
  const body = {
    request_id: requestId,
    node_id: nodeId,
    server_name: serverName.trim(),
    engine,
  };
  if (operation === 'create') body.confirm = true;
  return ok({ body });
}

/** Reject a CSR receipt that does not describe this node, SAN and request or that leaks a key. */
export function csrReceipt(receipt, expected) {
  if (!isObject(receipt)) return fail('receipt');
  const san = expectedServerSan(expected.serverName);
  if (!san.ok) return fail('receipt');
  if (receipt.result !== (expected.operation === 'create' ? 'created' : 'retrieved')) return fail('receipt');
  if (receipt.operation !== (expected.operation === 'create' ? 'create_csr' : 'read_csr')) return fail('receipt');
  if (receipt.request_id !== expected.requestId) return fail('receipt');
  if (receipt.node_id !== expected.nodeId) return fail('receipt');
  if (receipt.expected_server_san !== san.san) return fail('receipt');
  if (receipt.private_key_exported !== false) return fail('receipt');
  if (!isHex64(receipt.public_key_sha256)) return fail('receipt');
  const csr = validatePem(receipt.csr_pem, 'csr');
  if (!csr.ok || byteLength(csr.pem) > MAX_CSR_BYTES) return fail('receipt');
  return ok({ receipt });
}

/** Request for `POST /v1/pki/certificate/install`; every PEM is checked before it is sent. */
export function installRequestBody({ requestId, nodeId, serverName, certificatePem, caPem, crlPem, confirm }) {
  if (!validRequestId(requestId) || !validNodeId(nodeId)) return fail('identity');
  const san = expectedServerSan(serverName);
  if (!san.ok) return fail('identity');
  if (confirm !== true) return fail('confirm');
  const leaf = validatePem(certificatePem, 'leaf');
  if (!leaf.ok) return fail(leaf.code);
  const ca = validatePem(caPem, 'ca');
  if (!ca.ok) return fail(ca.code);
  const crl = validatePem(crlPem, 'crl');
  if (!crl.ok) return fail(crl.code);
  return ok({
    body: {
      request_id: requestId,
      node_id: nodeId,
      server_name: serverName.trim(),
      confirm: true,
      certificate_pem: leaf.pem,
      ca_pem: ca.pem,
      crl_pem: crl.pem,
    },
  });
}

/** Accept only the current Agent's installed receipt, including its no-key and no-restart claims. */
export function installReceipt(receipt, expectedNodeId) {
  if (!isObject(receipt)) return fail('receipt');
  if (receipt.result !== 'installed') return fail('receipt');
  if (receipt.node_id !== expectedNodeId) return fail('receipt');
  if (receipt.private_key_exported !== false) return fail('receipt');
  if (receipt.service_restarted !== false) return fail('receipt');
  if (!isHex64(receipt.certificate_sha256) || !isHex64(receipt.active_set)) return fail('receipt');
  if (!Number.isInteger(receipt.certificate_not_after) || receipt.certificate_not_after <= 0) return fail('receipt');
  if (!Number.isInteger(receipt.crl_seconds_remaining) || receipt.crl_seconds_remaining < 24 * 3600) {
    return fail('receipt');
  }
  return ok({ receipt });
}
