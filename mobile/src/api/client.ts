/**
 * The mobile HTTP client. Metro serves it in place of the web `api/client.ts`
 * (see metro.config.js), so the web API modules (`alerts_api`, `core`,
 * `overview`, `webpush`…) run unchanged on top of it.
 *
 * Differences from the web client: the transport is the native `pinnedFetch`
 * (certificate pin), authentication is the device key in `Authorization:
 * Bearer`, never a cookie, and a 401 sends the user back to pairing.
 */
import { pinnedFetch } from 'dm-native';
import { m } from '../i18n/messages';
import { findByBaseUrl, getActive, type ServerRecord } from '../session/servers';

export class ApiError extends Error {
  readonly status: number;
  readonly missing: boolean;
  readonly demo: boolean;
  code: string | null = null;
  access: 'password' | 'users' | null = null;

  constructor(message: string, status: number, missing = false, demo = false) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.missing = missing;
    this.demo = demo;
  }

  get hint(): string {
    if (this.code === 'pin_mismatch') return m.mobile_error_pin_hint();
    if (this.status === 0) return m.api_hint_network();
    if (this.status === 401) return m.api_hint_unauthorized();
    if (this.demo) return m.api_hint_demo();
    if (this.status === 403) return m.api_hint_forbidden();
    if (this.status === 404) return m.api_hint_not_found();
    if (this.status === 429) return m.api_hint_rate_limited();
    if (this.status === 409) return m.api_hint_conflict();
    if (this.status >= 500) return m.api_hint_server();
    return m.api_hint_invalid();
  }

  /** True when the phone could not reach the server at all (offline, pin refused, timeout). */
  get unreachable(): boolean {
    return this.status === 0;
  }
}

export function toApiError(cause: unknown): ApiError {
  if (cause instanceof ApiError) return cause;
  if (cause instanceof Error) return new ApiError(cause.message, 0);
  return new ApiError(m.api_error_unexpected(), 0);
}

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
  body?: unknown;
  query?: Record<string, string | number | boolean | undefined>;
  signal?: AbortSignal;
  anticipated?: boolean;
  allowUnauthorized?: boolean;
  confirm?: string;
  timeoutMs?: number;
}

/** Where a request goes: a paired server, or one being paired (no key yet). */
export interface Endpoint {
  baseUrl: string;
  pin: string | null;
  token: string | null;
}

type UnauthorizedHandler = (server: ServerRecord | null) => void;
let unauthorizedHandler: UnauthorizedHandler | null = null;

/** Installed once by the root layout: a 401 forgets that server (back to pairing if it was the last). */
export function setUnauthorizedHandler(handler: UnauthorizedHandler | null): void {
  unauthorizedHandler = handler;
}

export const TOTP_SETUP_REQUIRED = 'totp_setup_required';
export const REAUTH_REQUIRED = 'reauth_required';
export function setTotpSetupHandler(_handler: (() => void) | null): void {}
export function setReauthHandler(_handler: unknown): void {}
export function setDemoRefusalHandler(_handler: unknown): void {}

let clientView: number | null = null;
export function setClientView(id: number | null): void {
  clientView = id;
}
export function getClientView(): number | null {
  return clientView;
}
export function clientViewHeaders(): Record<string, string> {
  return clientView === null ? {} : { 'x-dumbmonit-client': String(clientView) };
}

export function buildUrl(baseUrl: string, path: string, query?: RequestOptions['query']): string {
  const url = `${baseUrl}/api${path}`;
  if (!query) return url;
  const params: string[] = [];
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== '') {
      params.push(`${encodeURIComponent(key)}=${encodeURIComponent(String(value))}`);
    }
  }
  return params.length ? `${url}?${params.join('&')}` : url;
}

function readError(status: number, text: string): { message: string; demo: boolean; code: string | null } {
  const fallback = { message: m.api_error_status({ status }), demo: false, code: null };
  try {
    if (!text) return fallback;
    const parsed: unknown = JSON.parse(text);
    if (parsed && typeof parsed === 'object' && 'error' in parsed) {
      const { error, demo, code } = parsed as { error: unknown; demo?: unknown; code?: unknown };
      if (typeof error === 'string' && error.trim()) {
        return { message: error, demo: demo === true, code: typeof code === 'string' ? code : null };
      }
    }
  } catch {
    /* fall through */
  }
  return fallback;
}

function abortError(): Error {
  const error = new Error('Aborted');
  error.name = 'AbortError';
  return error;
}

/** One call against an explicit endpoint. `request` below uses the active server. */
export async function requestOn<T>(endpoint: Endpoint, path: string, options: RequestOptions = {}): Promise<T> {
  const { method = 'GET', body, query, signal, anticipated = false, allowUnauthorized = false, confirm } = options;
  if (signal?.aborted) throw abortError();
  const headers: Record<string, string> = {
    accept: 'application/json',
    'x-requested-with': 'DumbMonit',
    ...clientViewHeaders(),
    ...(endpoint.token ? { authorization: `Bearer ${endpoint.token}` } : {}),
    ...(confirm === undefined ? {} : { 'x-dumbmonit-confirm': confirm }),
    ...(body === undefined ? {} : { 'content-type': 'application/json' })
  };
  let response: { status: number; body: string };
  try {
    response = await pinnedFetch(
      buildUrl(endpoint.baseUrl, path, query),
      { method, headers, body: body === undefined ? undefined : JSON.stringify(body), timeoutMs: options.timeoutMs ?? 20_000 },
      endpoint.pin
    );
  } catch (cause) {
    const code = (cause as { code?: string } | null)?.code;
    if (code === 'PIN_MISMATCH') {
      const error = new ApiError(m.mobile_error_pin(), 0);
      error.code = 'pin_mismatch';
      throw error;
    }
    throw new ApiError(m.api_error_unreachable(), 0);
  }
  if (signal?.aborted) throw abortError();

  const status = response.status;
  if (status < 200 || status >= 300) {
    const { message, demo, code } = readError(status, response.body);
    // Only a 401 means the key is gone (revoked, expired). A 403 is a refusal
    // of this one route (browser-only, role, step-up): the key stays.
    if (status === 401 && !allowUnauthorized && endpoint.token) {
      const server = findByBaseUrl(endpoint.baseUrl);
      unauthorizedHandler?.(server && server.token === endpoint.token ? server : null);
    }
    const missing = anticipated && status === 404;
    const error = new ApiError(message, status, missing, demo && status === 403);
    error.code = code;
    throw error;
  }
  if (status === 204 || !response.body) return undefined as T;
  try {
    return JSON.parse(response.body) as T;
  } catch {
    throw new ApiError(m.api_error_unexpected(), status);
  }
}

/** A call against the active server; no active server reads as a 401. */
export async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const server = getActive();
  if (!server) throw new ApiError(m.api_hint_unauthorized(), 401);
  return requestOn<T>({ baseUrl: server.baseUrl, pin: server.pin, token: server.token }, path, options);
}
