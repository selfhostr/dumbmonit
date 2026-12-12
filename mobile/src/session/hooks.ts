import { useSyncExternalStore } from 'react';
import { getState, subscribe, type ServerRecord } from './servers';

export function useServers(): { loaded: boolean; servers: ServerRecord[]; active: ServerRecord | null } {
  const state = useSyncExternalStore(subscribe, getState, getState);
  return { loaded: state.loaded, servers: state.servers, active: state.servers.find((s) => s.id === state.activeId) ?? null };
}
