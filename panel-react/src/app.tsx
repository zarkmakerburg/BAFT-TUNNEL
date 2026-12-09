import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { BASE, api, load, savedToken, saveToken, setUnauthorizedHandler, store, type EndpointKey, type Loaded } from './api';
import { LANGS, translate, type Lang, type Vars } from './i18n';
import type { TFn } from './derive';
import { authFailure, can, identityView, sessionOutcome, shouldRenew, type IdentityView } from './session-view.mjs';

export type Theme = 'dark' | 'light' | 'auto';
export type NavMode = 'full' | 'rail';

export interface Toast { id: number; text: string; kind: 'ok' | 'bad' | '' }

/** One session lifetime, as the Agent defines it (ADR-0061). Used only to renew early. */
const SESSION_LIFETIME_S = 12 * 60 * 60;

export interface SignInResult { ok: boolean; key?: string; vars?: Record<string, string | number> }

export interface AppCtx {
  token: string;
  /** What the Agent says about this credential; null until it answers, or when it has no auth routes. */
  identity: IdentityView | null;
  /** The role the Agent reported, or '' when it did not report one. */
  role: string;
  /** Hides what a role cannot do. Never a permission: the Agent still decides each request. */
  can(need: string): boolean;
  lang: Lang;
  theme: Theme;
  nav: NavMode;
  t: TFn;
  setLang(l: Lang): void;
  setTheme(t: Theme): void;
  setNav(n: NavMode): void;
  signIn(token: string): Promise<'ok' | 'bad' | 'offline' | 'fail'>;
  signInOperator(operator: string, password: string): Promise<SignInResult>;
  renew(): Promise<boolean>;
  signOut(): void;
  call(method: 'GET' | 'POST', path: string, body?: unknown): ReturnType<typeof api>;
  toast(text: string, kind?: 'ok' | 'bad'): void;
  toasts: Toast[];
  /** Marks an operation in flight so the 5 s refresh never replaces content under the operator. */
  hold(on: boolean): void;
}

const Ctx = createContext<AppCtx | null>(null);
export const useApp = (): AppCtx => {
  const c = useContext(Ctx);
  if (!c) throw new Error('AppProvider missing');
  return c;
};

const asLang = (v: string | null): Lang => (v === 'en' || v === 'fa' ? v : 'fa');
const asTheme = (v: string | null): Theme => (v === 'light' || v === 'auto' || v === 'dark' ? v : 'dark');

export function AppProvider({ children }: { children: ReactNode }) {
  const [token, setToken] = useState(savedToken());
  const [identity, setIdentity] = useState<IdentityView | null>(null);
  const [lang, setLangState] = useState<Lang>(asLang(store('lang')));
  const [theme, setThemeState] = useState<Theme>(asTheme(store('theme')));
  const [nav, setNavState] = useState<NavMode>(store('nav') === 'rail' ? 'rail' : 'full');
  const [toasts, setToasts] = useState<Toast[]>([]);
  const seq = useRef(0);

  useEffect(() => {
    document.documentElement.lang = lang;
    document.documentElement.dir = LANGS[lang].dir;
    store('lang', lang);
  }, [lang]);
  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    store('theme', theme);
  }, [theme]);
  useEffect(() => { store('nav', nav); }, [nav]);

  const signOut = useCallback(() => {
    // End the session on the Agent first, so a copied token stops working. Best effort: the panel
    // clears its own copy even when the Agent cannot be reached.
    if (token) void api('POST', '/v1/auth/logout', token, undefined, true).catch(() => undefined);
    saveToken(null);
    setToken('');
    setIdentity(null);
  }, [token]);

  useEffect(() => {
    setUnauthorizedHandler(signOut);
    return () => setUnauthorizedHandler(null);
  }, [signOut]);

  // Ask the Agent who this credential is. An Agent without the auth routes answers 404 and the
  // panel keeps working as it did before, with no role shown.
  useEffect(() => {
    let alive = true;
    if (!token) { setIdentity(null); return; }
    void api('GET', '/v1/auth/whoami', token, undefined, true)
      .then((r) => {
        if (!alive) return;
        if (r.status === 200) setIdentity(identityView(r.body));
        else if (r.status === 401) signOut();
        else setIdentity(null);
      })
      .catch(() => { if (alive) setIdentity(null); });
    return () => { alive = false; };
  }, [token, signOut]);

  const t = useCallback<TFn>((key: string, vars?: Vars) => translate(lang, key, vars), [lang]);

  const toast = useCallback((text: string, kind: 'ok' | 'bad' | '' = '') => {
    const id = ++seq.current;
    setToasts((l) => [...l, { id, text, kind: kind as Toast['kind'] }]);
    window.setTimeout(() => setToasts((l) => l.filter((x) => x.id !== id)), 3500);
  }, []);

  const signIn = useCallback(async (candidate: string) => {
    try {
      const r = await api('GET', '/v1/status', candidate, undefined, true);
      if (r.status === 200) {
        saveToken(candidate);
        setToken(candidate);
        return 'ok' as const;
      }
      return r.status === 401 ? ('bad' as const) : ('fail' as const);
    } catch {
      return 'offline' as const;
    }
  }, []);

  const signInOperator = useCallback(async (operator: string, password: string): Promise<SignInResult> => {
    try {
      const r = await api('POST', '/v1/auth/login', '', { operator, password }, true);
      const outcome = sessionOutcome(r);
      if (!outcome.ok) {
        const failure = authFailure(r.status, r.body);
        return { ok: false, key: failure.key, vars: failure.vars };
      }
      saveToken(outcome.token);
      setToken(outcome.token);
      setIdentity({
        kind: 'operator_session',
        operator: outcome.operator,
        role: outcome.role,
        permissions: [],
        mayApprove: outcome.role === 'owner',
        expires: outcome.expires,
      });
      return { ok: true };
    } catch {
      return { ok: false, key: 'ui.login.offline' };
    }
  }, []);

  const renew = useCallback(async () => {
    if (!token) return false;
    try {
      const r = await api('POST', '/v1/auth/renew', token, undefined, true);
      const outcome = sessionOutcome(r);
      if (!outcome.ok) {
        if (r.status === 401) signOut();
        return false;
      }
      saveToken(outcome.token);
      setToken(outcome.token);
      setIdentity((prev) => (prev ? { ...prev, expires: outcome.expires } : prev));
      return true;
    } catch {
      return false;
    }
  }, [token, signOut]);

  // Renew before the session runs out. The Agent caps every renewal at the session's hard limit.
  useEffect(() => {
    if (!identity || identity.kind !== 'operator_session') return;
    const id = window.setInterval(() => {
      if (shouldRenew(identity, Math.floor(Date.now() / 1000), SESSION_LIFETIME_S)) void renew();
    }, 60_000);
    return () => window.clearInterval(id);
  }, [identity, renew]);

  const role = identity ? identity.role || (identity.kind === 'agent_token' ? 'owner' : '') : '';
  const holds = useRef(0);
  const value = useMemo<AppCtx>(() => ({
    token, identity, role, lang, theme, nav, t, toasts, toast, signOut, signIn, signInOperator, renew,
    can: (need: string) => (identity ? can(role, need) : true),
    setLang: setLangState, setTheme: setThemeState, setNav: setNavState,
    call: (m, p, b) => api(m, p, token, b),
    hold: (on) => { holds.current += on ? 1 : -1; (window as any).__baftHold = holds.current; },
  }), [token, identity, role, lang, theme, nav, t, toasts, toast, signOut, signIn, signInOperator, renew]);

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export interface Feed {
  data: Loaded | null;
  fetchedAt: number;
  loading: boolean;
  refresh(): void;
}

/** Loads the endpoints a route needs, then refreshes every 5 s unless an operation is in flight or the tab is hidden. */
export function useFeed(needs: EndpointKey[]): Feed {
  const { token } = useApp();
  // A loopback-only fixture token lets the explicit DEV preview load sample data without
  // asking for or persisting an Agent credential. Production builds cannot enter this path.
  const localPreview = import.meta.env.DEV && new URLSearchParams(window.location.search).get('preview') === '1';
  const feedToken = token || (localPreview ? 'local-preview' : '');
  const [data, setData] = useState<Loaded | null>(null);
  const [fetchedAt, setFetchedAt] = useState(0);
  const [loading, setLoading] = useState(true);
  const key = needs.join(',');
  const gen = useRef(0);

  const run = useCallback(async (force: boolean) => {
    if (!feedToken) { setLoading(false); return; }
    if (!force && ((window as any).__baftHold > 0 || document.visibilityState !== 'visible')) return;
    const mine = ++gen.current;
    const list = [...BASE, ...(key ? (key.split(',') as EndpointKey[]) : [])].filter((k, i, a) => a.indexOf(k) === i);
    const d = await load(feedToken, list);
    if (mine !== gen.current) return;
    setData(d);
    if (d.status) setFetchedAt(Math.floor(Date.now() / 1000));
    setLoading(false);
  }, [feedToken, key]);

  useEffect(() => {
    setLoading(true);
    void run(true);
    const id = window.setInterval(() => void run(false), 5000);
    return () => { window.clearInterval(id); gen.current++; };
  }, [run]);

  return { data, fetchedAt, loading, refresh: () => void run(true) };
}
