// --- Browser scenarios (`browser`) -------------------------------------------
// Mirrors `BrowserRun` and `BrowserLastRun` in `crates/server/src/api/openapi.yaml`.

import type { Credential, TargetId } from './targets.js';

/** Why a run failed: from the sidecar, or `config`, `unreachable`, `error` when nothing was played. */
export type BrowserErrorKind = 'assertion' | 'navigation' | 'timeout' | 'blocked' | 'config' | 'unreachable' | 'error';

/** The result of one step; `ok: null` is a step that was not played. */
export interface BrowserStepResult {
	/** Position, from 1. */
	index: number;
	action?: string;
	ok: boolean | null;
	duration_ms: number;
	name?: string;
	url?: string;
	status?: number;
	error?: string;
}

export interface BrowserBlockedRequest {
	url: string;
	/** `deny_cidr`, `scheme` or `navigation_scheme`. */
	reason: string;
}

/** A run played now (`POST /targets/{id}/browser/run`, `POST /browser/test`). Never an HTTP error. */
export interface BrowserRun {
	ok: boolean;
	ran_at: string;
	duration_ms: number;
	failed_step: number | null;
	error: { kind: BrowserErrorKind; message: string } | null;
	steps: BrowserStepResult[];
	blocked_requests: BrowserBlockedRequest[];
	final_url: string | null;
	has_screenshot: boolean;
	/** Test runs only: the failure screenshot, inline (nothing is stored). */
	screenshot?: { mime: string; base64: string } | null;
}

/** The stored latest run of a monitor (`GET /targets/{id}/browser/last`). */
export interface BrowserLastRun {
	ran_at: string;
	ok: boolean;
	duration_ms: number;
	failed_step: number | null;
	error_kind: string | null;
	error: string | null;
	steps: BrowserStepResult[];
	final_url: string | null;
	has_screenshot: boolean;
	screenshot_taken_at: string | null;
	screenshot_step: number | null;
}

/** Body of `POST /browser/test`: an unsaved scenario. */
export interface BrowserTestRequest {
	address: string;
	steps: Record<string, unknown>[];
	/** Omitted: the saved credential of `target_id` is reused when address, steps and `insecure_tls` are unchanged. */
	credential?: Credential;
	options?: Record<string, string | number | boolean>;
	target_id?: TargetId | null;
}
