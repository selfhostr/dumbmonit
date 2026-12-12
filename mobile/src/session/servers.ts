/**
 * The servers this phone is paired with: one record each (own device key, own
 * certificate pin), kept in the native secure storage (Keychain / Keystore)
 * as a single JSON list, plus which one is active.
 *
 * The native side (Notification Service Extension, notification actions while
 * the app is closed, widget) cannot read that list: every change is mirrored
 * into per-server keys it reads, `server:<id>:url` (base URL, no `/api`),
 * `server:<id>:token`, `server:<id>:pin` (absent: system trust store) and
 * `servers:active`. `<id>` is the server's own `server_id`, the one push
 * payloads carry.
 *
 * A tiny store with subscribers (works with `useSyncExternalStore`, no library).
 */
import { secureDelete, secureGet, secureSet } from 'dm-native';

export interface ServerRecord {
  /** The server's `server_id` (pairing response), carried by its push payloads. */
  id: string;
  /** Display name: the host, or what the user typed. */
  name: string;
  /** `https://host:port`, no trailing slash. */
  baseUrl: string;
  /** `sha256//<base64>` public key pin, or null (trusted certificate: system trust store; plain http). */
  pin: string | null;
  /** Device key `dmd_…`, never shown, never logged. */
  token: string;
  sessionId?: string;
  user?: { username: string; display_name?: string | null; role?: string };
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

export const ACTIVE_KEY = 'servers:active';
export const nativeKeys = (id: string) => ({
  url: `server:${id}:url`,
  token: `server:${id}:token`,
  pin: `server:${id}:pin`
});

async function writeNative(server: ServerRecord): Promise<void> {
  const keys = nativeKeys(server.id);
  await secureSet(keys.url, server.baseUrl);
  await secureSet(keys.token, server.token);
  if (server.pin) await secureSet(keys.pin, server.pin);
  else await secureDelete(keys.pin);
}

async function deleteNative(id: string): Promise<void> {
  const keys = nativeKeys(id);
  await secureDelete(keys.url);
  await secureDelete(keys.token);
  await secureDelete(keys.pin);
}

async function writeActive(): Promise<void> {
  if (state.activeId) await secureSet(ACTIVE_KEY, state.activeId);
  else await secureDelete(ACTIVE_KEY);
}

async function persist(): Promise<void> {
  await secureSet(KEY, JSON.stringify({ servers: state.servers, activeId: state.activeId }));
  await writeActive();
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
      // Mirror again at launch: keeps the native keys right after an update.
      for (const server of servers) await writeNative(server);
      await writeActive();
    } else {
      state = { loaded: true, servers: [], activeId: null };
    }
  } catch {
    state = { loaded: true, servers: [], activeId: null };
  }
  emit();
}

/**
 * Adds a paired server under its `server_id` and makes it the active one. A
 * record of the same server (same id) or at the same address is replaced, and
 * the native keys of a replaced record under another id are removed.
 */
export async function addServer(input: Omit<ServerRecord, 'addedAt'>): Promise<ServerRecord> {
  const record: ServerRecord = { ...input, addedAt: Date.now() };
  const replaced = state.servers.filter((s) => s.id === record.id || s.baseUrl === record.baseUrl);
  const others = state.servers.filter((s) => !replaced.includes(s));
  state = { loaded: true, servers: [...others, record], activeId: record.id };
  for (const old of replaced) if (old.id !== record.id) await deleteNative(old.id);
  await writeNative(record);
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
  await deleteNative(id);
  if (servers.length === 0) {
    await secureDelete(KEY);
    await writeActive();
  } else await persist();
  emit();
}

/** Test helper: back to an empty, loaded store (no persistence). */
export function resetForTests(): void {
  state = { loaded: true, servers: [], activeId: null };
  emit();
}
