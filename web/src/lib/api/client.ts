/**
 * The single HTTP client of the interface.
 *
 * Every network access goes through here: no `fetch` may be written inside a
 * component. This guarantees uniform error handling, consistent user-facing
 * messages, and a single place to change if the API evolves.
 */

import { m } from '#lib/paraglide/messages.js';
import { shareFlight } from './flight';
import { notifyMutation } from './mutations';
import { reportNetworkFailure, reportNetworkSuccess } from './connection';

/** Normalised error, always carrying a message that can be displayed as is. */
export class ApiError extends Error {
	/** HTTP status, or 0 if the request never completed (network down, server off). */
	readonly status: number;
	/** True when the route does not exist on the server yet (404 on an anticipated endpoint). */
	readonly missing: boolean;
	/** True when the public demo refused a change (403 with `demo: true`). */
	readonly demo: boolean;
	/** Machine-readable reason the server gave (`code`), when it gave one. */
	code: string | null = null;

	/** Set on the 401 of a private status page: what the visitor has to provide. */
	access: 'password' | 'users' | null = null;

	constructor(message: string, status: number, missing = false, demo = false) {
		super(message);
		this.name = 'ApiError';
		this.status = status;
		this.missing = missing;
		this.demo = demo;
	}

	/** Concrete advice shown to the user below the error message. */
	get hint(): string {
		if (this.status === 0) {
			return m.api_hint_network();
		}
		if (this.status === 401) {
			return m.api_hint_unauthorized();
		}
		if (this.demo) {
			return m.api_hint_demo();
		}
		if (this.status === 403) {
			return m.api_hint_forbidden();
		}
		if (this.status === 404) {
			return m.api_hint_not_found();
		}
		if (this.status === 429) {
			return m.api_hint_rate_limited();
		}
		if (this.status === 409) {
			return m.api_hint_conflict();
		}
		if (this.status >= 500) {
			return m.api_hint_server();
		}
		return m.api_hint_invalid();
	}
}

/** Turns any thrown value into a displayable `ApiError`. */
export function toApiError(cause: unknown): ApiError {
	if (cause instanceof ApiError) return cause;
	if (cause instanceof Error) return new ApiError(cause.message, 0);
	return new ApiError(m.api_error_unexpected(), 0);
}

interface RequestOptions {
	method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
	body?: unknown;
	query?: Record<string, string | number | boolean | undefined>;
	signal?: AbortSignal;
	/**
	 * Marks a route not yet implemented on the server. A 404 then becomes an
	 * `ApiError` with `missing = true`, which the caller can degrade gracefully
	 * instead of displaying as an outage.
	 */
	anticipated?: boolean;
	/**
	 * Prevents the automatic redirect to the sign-in screen on a 401.
	 *
	 * Reserved for routes where a 401 is an expected business response rather
	 * than an expired session: wrong password at sign-in, wrong current password
	 * when changing it. Without this, a simple typo would kick the user out of
	 * the page they are on.
	 */
	allowUnauthorized?: boolean;
	/**
	 * Password (or authenticator code) typed again to confirm a sensitive
	 * action, already encoded for `X-DumbMonit-Confirm`. Set by the client
	 * itself when it replays a request refused with `reauth_required`.
	 */
	confirm?: string;
}

/**
 * Single reaction to a 401 received on any route.
 *
 * The auth store registers itself here at application start-up. It is the only
 * place in the interface that decides what to do with a lost session: no
 * component has to watch HTTP status codes itself.
 */
type UnauthorizedHandler = () => void;

let unauthorizedHandler: UnauthorizedHandler | null = null;

/** Installs the 401 reaction. Called once, from the auth store. */
export function setUnauthorizedHandler(handler: UnauthorizedHandler | null): void {
	unauthorizedHandler = handler;
}

/** Code of the 403 the server answers while the instance policy requires two-factor first. */
export const TOTP_SETUP_REQUIRED = 'totp_setup_required';

/**
 * Single reaction to that 403, installed by the auth store: the session is
 * held at two-factor enrolment, and the layout shows only that.
 */
let totpSetupHandler: (() => void) | null = null;

export function setTotpSetupHandler(handler: (() => void) | null): void {
	totpSetupHandler = handler;
}

/**
 * Code of the 403 the server answers when a sensitive action (backup export,
 * write token, new administrator, sign-in settings…) needs the password again.
 */
export const REAUTH_REQUIRED = 'reauth_required';

/**
 * Asks the user to confirm a sensitive action. Resolves to what they typed
 * (password, or authenticator code), or `null` when they give up. `retry` is
 * true when the previous secret was refused; `message` is the server's.
 */
export type ReauthHandler = (message: string, retry: boolean) => Promise<string | null>;

let reauthHandler: ReauthHandler | null = null;

/** Installs the confirmation dialog. Called once, by the dialog mounted in the root layout. */
export function setReauthHandler(handler: ReauthHandler | null): void {
	reauthHandler = handler;
}

/** Encodes a secret for `X-DumbMonit-Confirm`: base64 of its UTF-8 bytes. */
export function encodeConfirm(secret: string): string {
	let binary = '';
	for (const byte of new TextEncoder().encode(secret)) binary += String.fromCharCode(byte);
	return btoa(binary);
}

const BASE = '/api';

/**
 * Static demo build (`VITE_STATIC_DEMO=1`): calls are answered from recorded
 * JSON instead of the network. A build-time constant, so a normal build drops
 * the branch and never bundles `static-demo.ts`.
 */
const STATIC_DEMO = import.meta.env.VITE_STATIC_DEMO === '1';

/**
 * MSP mode: the client picked in the header, sent with every request. The
 * server narrows lists to it for the MSP administrator, and never widens
 * anyone's access with it.
 */
let clientView: number | null = null;

export function setClientView(id: number | null): void {
	clientView = id;
}

export function getClientView(): number | null {
	return clientView;
}

/** The header carrying the picked client, to spread into a `fetch` made by hand. */
export function clientViewHeaders(): Record<string, string> {
	return clientView === null ? {} : { 'x-dumbmonit-client': String(clientView) };
}

/** Builds the final URL, skipping query parameters that are not set. */
function buildUrl(path: string, query?: RequestOptions['query']): string {
	const url = `${BASE}${path}`;
	if (!query) return url;
	const params = new URLSearchParams();
	for (const [key, value] of Object.entries(query)) {
		if (value !== undefined && value !== '') params.set(key, String(value));
	}
	const encoded = params.toString();
	return encoded ? `${url}?${encoded}` : url;
}

/**
 * Single reaction to a change refused by the public demo (403 with `demo: true`).
 *
 * Installed by the demo store: every refused action says why, even on the
 * paths whose caller would otherwise swallow the error.
 */
type DemoRefusalHandler = (message: string) => void;

let demoRefusalHandler: DemoRefusalHandler | null = null;

/** Installs the demo refusal reaction. Called once, from the demo store. */
export function setDemoRefusalHandler(handler: DemoRefusalHandler | null): void {
	demoRefusalHandler = handler;
}

/** What the network answered: status and body, read once so that callers can share it. */
interface Settled {
	ok: boolean;
	status: number;
	text: string;
}

async function fetchSettled(url: string, init: RequestInit): Promise<Settled> {
	const response = await fetch(url, init);
	return { ok: response.ok, status: response.status, text: response.status === 204 ? '' : await response.text() };
}

/** Extracts the error message from the `{ "error": "..." }` body returned by the server. */
function readError(settled: Settled): {
	message: string;
	demo: boolean;
	access: 'password' | 'users' | null;
	code: string | null;
} {
	const fallback = { message: m.api_error_status({ status: settled.status }), demo: false, access: null, code: null };
	try {
		const text = settled.text;
		if (!text) return fallback;
		const parsed: unknown = JSON.parse(text);
		if (parsed && typeof parsed === 'object' && 'error' in parsed) {
			const { error: message, demo, access, code } = parsed as {
				error: unknown;
				demo?: unknown;
				access?: unknown;
				code?: unknown;
			};
			if (typeof message === 'string' && message.trim()) {
				return {
					message,
					demo: demo === true,
					access: access === 'password' || access === 'users' ? access : null,
					code: typeof code === 'string' ? code : null
				};
			}
		}
		return fallback;
	} catch {
		return fallback;
	}
}

/**
 * Executes a request and returns the decoded body.
 *
 * `T` is `void` for 204 responses (deletion), which have no body.
 */
export async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
	const {
		method = 'GET',
		body,
		query,
		signal,
		anticipated = false,
		allowUnauthorized = false,
		confirm
	} = options;

	const url = buildUrl(path, query);
	const headers: Record<string, string> = {
		// Proof of origin for cookie-authenticated writes (anti-CSRF): a
		// third-party page cannot add this header without CORS consent.
		'x-requested-with': 'DumbMonit',
		...clientViewHeaders(),
		...(confirm === undefined ? {} : { 'x-dumbmonit-confirm': confirm }),
		...(body === undefined
			? {}
			: { 'content-type': body instanceof Blob ? 'application/octet-stream' : 'application/json' })
	};
	const settle = (target: string, init: RequestInit): Promise<Settled> =>
		STATIC_DEMO
			? import('./static-demo.js').then((demoData) =>
					demoData.staticFetch(target, init.method ?? 'GET', anticipated)
				)
			: fetchSettled(target, init);
	let response: Settled;
	try {
		response =
			method === 'GET' && body === undefined
				? // The same read asked again while it is in flight costs no new request.
					await shareFlight(
						`${url}\n${headers['x-dumbmonit-client'] ?? ''}`,
						(shared) => settle(url, { method, signal: shared, headers }),
						signal
					)
				: await settle(url, {
						method,
						signal,
						headers,
						// A file is sent as is (an upload); anything else travels as JSON.
						body: body === undefined ? undefined : body instanceof Blob ? body : JSON.stringify(body)
					});
	} catch (cause) {
		// A cancelled request is not an outage: propagate it as is so the caller
		// can ignore it silently.
		if (cause instanceof DOMException && cause.name === 'AbortError') throw cause;
		reportNetworkFailure();
		throw new ApiError(m.api_error_unreachable(), 0);
	}
	// Any answer, even an error status, proves the server is reachable.
	reportNetworkSuccess();

	if (!response.ok) {
		const { message, demo, access, code } = readError(response);
		// The session has expired, or the instance has just been protected: notify
		// once, at the client level, rather than screen by screen.
		if (response.status === 401 && !allowUnauthorized) unauthorizedHandler?.();
		const refusedByDemo = demo && response.status === 403;
		if (refusedByDemo) demoRefusalHandler?.(message);
		if (response.status === 403 && code === TOTP_SETUP_REQUIRED) totpSetupHandler?.();
		// A sensitive action: ask for the password, then replay the same request
		// with it. A wrong one asks again; giving up throws the refusal below.
		if (response.status === 403 && code === REAUTH_REQUIRED && reauthHandler) {
			const secret = await reauthHandler(message, confirm !== undefined);
			if (secret !== null) return request<T>(path, { ...options, confirm: encodeConfirm(secret) });
		}
		const failure = new ApiError(message, response.status, anticipated && response.status === 404, refusedByDemo);
		failure.access = access;
		failure.code = code;
		throw failure;
	}

	notifyMutation(path, method);

	if (response.status === 204) return undefined as T;

	const text = response.text;
	if (!text) return undefined as T;
	try {
		return JSON.parse(text) as T;
	} catch {
		throw new ApiError(m.api_error_unreadable(), response.status);
	}
}
