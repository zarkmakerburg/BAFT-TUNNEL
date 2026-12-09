/** Types for `operations-view.mjs`. */

export const OP_STATES: string[];
export const OP_KINDS: string[];
export const PAGE_SIZES: number[];

export interface OperationsFilter {
  limit?: number;
  offset?: number;
  kind?: string;
  state?: string;
  target?: string;
  since?: string;
  until?: string;
}

export interface OperationsPage {
  items: any[];
  total: number;
  returned: number;
  limit: number;
  offset: number;
  nextOffset: number | null;
  error: string;
}

export function isFinal(state: unknown): boolean;
export function stateKind(state: unknown): 'ok' | 'bad' | 'warn' | 'info' | 'unknown';
export function dateToUnix(value: unknown): number | null;
export function operationsQuery(filter: OperationsFilter | null | undefined): string;
export function operationsPage(body: any): OperationsPage;
export function durationSeconds(record: any): number | null;
export function resultSummary(record: any): string;
