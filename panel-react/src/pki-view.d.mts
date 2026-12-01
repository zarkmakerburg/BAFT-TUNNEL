/** Types for `pki-view.mjs`. */

export type PkiFailure = { ok: false; code: string };
export type PkiPemKind = 'leaf' | 'ca' | 'crl' | 'csr';
export type PkiOperation = 'create' | 'read';

export const PEM_LIMITS: Readonly<Record<PkiPemKind, number>>;
export const MAX_CSR_BYTES: number;

export function expectedServerSan(value: string): { ok: true; san: string } | PkiFailure;
export function validatePem(text: string, kind: PkiPemKind): { ok: true; pem: string } | PkiFailure;

export function csrRequestBody(input: {
  requestId: string;
  nodeId: string;
  serverName: string;
  engine: string;
  operation: PkiOperation;
}): { ok: true; body: Record<string, unknown> } | PkiFailure;

export function csrReceipt(
  receipt: unknown,
  expected: { requestId: string; nodeId: string; serverName: string; operation: PkiOperation },
): { ok: true; receipt: any } | PkiFailure;

export function installRequestBody(input: {
  requestId: string;
  nodeId: string;
  serverName: string;
  certificatePem: string;
  caPem: string;
  crlPem: string;
  confirm: boolean;
}): { ok: true; body: Record<string, unknown> } | PkiFailure;

export function installReceipt(
  receipt: unknown,
  expectedNodeId: string,
): { ok: true; receipt: any } | PkiFailure;
