/**
 * The servers this phone is paired with: one record each (own device key, own
 * certificate pin), kept in the native secure storage (Keychain / Keystore)
 * as a single JSON list, plus which one is active.
 *
 * A tiny store with subscribers (works with `useSyncExternalStore`, no library).
 */
import { secureDelete, secureGet, secureSet } from 'dm-native';

export interface ServerRecord {
  /** Local id (random), carried in notification links. */
  id: string;
  /** Display name: the host, or what the user typed. */
  name: string;
  /** `https://host:port`, no trailing slash. */
  baseUrl: string;
  /** SHA-256 of the server certificate (lower-case hex) or null (public CA / plain http). */
  pin: string | null;
  /** Device key `dmd_…`, never shown, never logged. */
  token: string;
  sessionId?: string;
  user?: { username: string; display_name?: string; role?: string };
  addedAt: number;
}

interface State {
  loaded: boolean;
  servers: ServerRecord[];
  activeId: string | null;
}

const KEY = 'dm.servers.v1';
let state: State = { loaded: false, servers: [], activeId: null };
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

async function persist(): Promise<void> {
  await secureSet(KEY, JSON.stringify({ servers: state.servers, activeId: state.activeId }));
}

export function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function getState(): State {
  return state;
}

export function getActive(): ServerRecord | null {
  return state.servers.find((s) => s.id === state.activeId) ?? null;
}

export function findByBaseUrl(baseUrl: string): ServerRecord | null {
  return state.servers.find((s) => s.baseUrl === baseUrl) ?? null;
}

/** Reads the secure storage once at launch. */
export async function loadServers(): Promise<void> {
  try {
    const raw = await secureGet(KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as { servers?: ServerRecord[]; activeId?: string | null };
      const servers = Array.isArray(parsed.servers) ? parsed.servers.filter((s) => s && s.token && s.baseUrl) : [];
      const activeId = servers.some((s) => s.id === parsed.activeId) ? (parsed.activeId ?? null) : (servers[0]?.id ?? null);
      state = { loaded: true, servers, activeId };
    } else {
      state = { loaded: true, servers: [], activeId: null };
    }
  } catch {
    state = { loaded: true, servers: [], activeId: null };
  }
  emit();
}

function randomId(): string {
  return `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 10)}`;
}

/** Adds (or replaces, same base URL) a paired server and makes it the active one. */
export async function addServer(input: Omit<ServerRecord, 'id' | 'addedAt'>): Promise<ServerRecord> {
  const existing = findByBaseUrl(input.baseUrl);
  const record: ServerRecord = { ...input, id: existing?.id ?? randomId(), addedAt: Date.now() };
  const others = state.servers.filter((s) => s.id !== record.id);
  state = { loaded: true, servers: [...others, record], activeId: record.id };
  await persist();
  emit();
  return record;
}

export async function setActive(id: string): Promise<void> {
  if (!state.servers.some((s) => s.id === id) || state.activeId === id) return;
  state = { ...state, activeId: id };
  await persist();
  emit();
}

/** Forgets a server (after the logout call, or when its key is refused). */
export async function removeServer(id: string): Promise<void> {
  const servers = state.servers.filter((s) => s.id !== id);
  const activeId = state.activeId === id ? (servers[0]?.id ?? null) : state.activeId;
  state = { ...state, servers, activeId };
  if (servers.length === 0) await secureDelete(KEY);
  else await persist();
  emit();
}

/** Test helper: back to an empty, loaded store (no persistence). */
export function resetForTests(): void {
  state = { loaded: true, servers: [], activeId: null };
  emit();
}
