// The operations page must read the Agent's ledger contracts exactly (ADR-0061). These tests pin
// the query it sends, the page it reads, and the states it must never show as success.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { OP_KINDS, OP_STATES, dateToUnix, durationSeconds, isFinal, operationsPage, operationsQuery, resultSummary, stateKind } from '../src/operations-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('the query carries only parameters the Agent accepts', () => {
  assert.equal(operationsQuery({}), 'limit=25');
  assert.equal(
    operationsQuery({ limit: 10, offset: 20, kind: 'tunnel.edit', state: 'failed', target: 'edge-1' }),
    'limit=10&offset=20&kind=tunnel.edit&state=failed&target=edge-1',
  );
  // Values the Agent would refuse are left out, not sent.
  assert.equal(operationsQuery({ kind: 'shell.exec', state: 'done', target: 'a b' }), 'limit=25');
  assert.equal(operationsQuery({ limit: 0 }), 'limit=1');
  assert.equal(operationsQuery({ limit: 500 }), 'limit=100');
  assert.equal(operationsQuery({ offset: -5 }), 'limit=25');
});

test('a date input becomes the unix instant the Agent compares', () => {
  assert.equal(dateToUnix('2026-12-09'), Date.parse('2026-12-09T00:00:00Z') / 1000);
  assert.equal(dateToUnix(''), null);
  assert.equal(dateToUnix('09-12-2026'), null);
  assert.equal(dateToUnix('2026-13-01'), null);
  assert.equal(operationsQuery({ since: '2026-12-01', until: '2026-12-09' }), `limit=25&since=${Date.parse('2026-12-01T00:00:00Z') / 1000}&until=${Date.parse('2026-12-09T00:00:00Z') / 1000}`);
});

test('a page keeps the Agent counts and paging cursor', () => {
  const body = { operations: [{ id: 'a' }, { id: 'b' }], total: 7, returned: 2, limit: 2, offset: 2, next_offset: 4 };
  const page = operationsPage(body);
  assert.equal(page.items.length, 2);
  assert.equal(page.total, 7);
  assert.equal(page.offset, 2);
  assert.equal(page.nextOffset, 4);
  assert.equal(page.error, '');
  // The last page has no next cursor.
  assert.equal(operationsPage({ ...body, next_offset: null }).nextOffset, null);
  // A body that is not the Agent shape is an error, not an empty list.
  assert.equal(operationsPage(null).error, 'shape');
  assert.equal(operationsPage({ nope: true }).error, 'shape');
  // A record without an id is not a record.
  assert.equal(operationsPage({ operations: [{ state: 'running' }, { id: 'ok' }], total: 1 }).items.length, 1);
});

test('no state but the Agent outcome reads as success', () => {
  assert.equal(stateKind('succeeded'), 'ok');
  assert.equal(stateKind('failed'), 'bad');
  assert.equal(stateKind('cancelled'), 'warn');
  assert.equal(stateKind('interrupted'), 'warn');
  assert.equal(stateKind('running'), 'info');
  assert.equal(stateKind('queued'), 'unknown');
  assert.equal(stateKind('done'), 'unknown');
  assert.equal(isFinal('succeeded'), true);
  assert.equal(isFinal('failed'), true);
  assert.equal(isFinal('running'), false);
  assert.equal(isFinal('interrupted'), false);
});

test('duration and summary come from the record, not from a guess', () => {
  assert.equal(durationSeconds({ duration_s: 40 }), 40);
  assert.equal(durationSeconds({ duration_s: -1 }), null);
  assert.equal(durationSeconds({}), null);
  assert.equal(durationSeconds(null), null);
  assert.equal(resultSummary({ detail: 'unit refused' }), 'unit refused');
  assert.equal(resultSummary({ result: { error: 'unit refused' } }), 'unit refused');
  assert.equal(resultSummary({ result: { result: 'started' } }), 'started');
  assert.equal(resultSummary({}), '');
  assert.equal(resultSummary({ result: {} }), '');
});

test('the page reads the real ledger route and offers every Agent filter', () => {
  const page = source('pages/Operations.tsx');
  assert.match(page, /\/v1\/operations\?\$\{query\}/);
  for (const kind of OP_KINDS) assert.ok(kind.includes('.'));
  for (const state of OP_STATES) assert.ok(state.length > 0);
  // Nothing is generated locally: no sample rows, no timers that invent records.
  assert.doesNotMatch(page, /Math\.random|setInterval/);
});

test('the operations page is reachable to a viewer and hidden from nobody', () => {
  const routes = source('routes.ts');
  assert.match(routes, /id: 'operations'/);
  // An owner-only page states its role; the operations page has none.
  const ops = routes.slice(routes.indexOf("id: 'operations'"), routes.indexOf("id: 'monitoring'"));
  assert.doesNotMatch(ops, /role:/);
  assert.match(routes, /id: 'operators'[^\n]*role: 'owner'/);
});
