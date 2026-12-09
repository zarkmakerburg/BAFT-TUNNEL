import type { EndpointKey } from './api';

export type RouteId = 'overview' | 'tunnels' | 'servers' | 'fleet' | 'operations' | 'monitoring' | 'setup' | 'diagnostics' | 'activity' | 'agent' | 'operators' | 'settings';
export type Group = 'operate' | 'setup' | 'troubleshoot' | 'system';

export interface Route {
  id: RouteId;
  group: Group;
  icon: string;
  tab?: boolean;
  needs: EndpointKey[];
  /** Minimum role for the page. Absent means every signed-in role may open it. */
  role?: 'viewer' | 'operator' | 'administrator' | 'owner';
}

// Same groups and order as the classic panel (ADR-0032), plus the operation ledger and the
// operator accounts that ADR-0060 and ADR-0061 add. Both pages read the Agent's own routes.
export const ROUTES: Route[] = [
  { id: 'overview', group: 'operate', icon: 'overview', tab: true, needs: ['desired', 'geo'] },
  { id: 'tunnels', group: 'operate', icon: 'tunnels', tab: true, needs: ['host'] },
  { id: 'servers', group: 'operate', icon: 'servers', needs: ['engines', 'host'] },
  { id: 'fleet', group: 'operate', icon: 'fleet', needs: ['fleet'] },
  { id: 'operations', group: 'operate', icon: 'activity', tab: true, needs: [] },
  { id: 'monitoring', group: 'operate', icon: 'monitoring', needs: [] },
  { id: 'setup', group: 'setup', icon: 'setup', tab: true, needs: ['engines'] },
  { id: 'diagnostics', group: 'troubleshoot', icon: 'diagnostics', tab: true, needs: ['diagnostics'] },
  { id: 'activity', group: 'troubleshoot', icon: 'activity', needs: [] },
  { id: 'agent', group: 'system', icon: 'agent', needs: ['engines'] },
  { id: 'operators', group: 'system', icon: 'servers', needs: [], role: 'owner' },
  { id: 'settings', group: 'system', icon: 'settings', needs: [] },
];
export const GROUPS: Group[] = ['operate', 'setup', 'troubleshoot', 'system'];

export function routeFromHash(hash: string): Route {
  const id = hash.replace(/^#\//, '');
  return ROUTES.find((r) => r.id === id) ?? (ROUTES[0] as Route);
}
