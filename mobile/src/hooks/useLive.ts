import { useCallback, useEffect, useRef, useState } from 'react';
import { AppState } from 'react-native';
import { ApiError, toApiError } from '../api/client';
import { readCache, writeCache } from '../cache';
import { useServers } from '../session/hooks';

export interface Live<T> {
  data: T | null;
  error: ApiError | null;
  /** First load, nothing to show yet. */
  loading: boolean;
  /** Pull-to-refresh in progress. */
  refreshing: boolean;
  /** Set when the server cannot be reached and `data` comes from the cache: when it was fetched. */
  staleSince: number | null;
  refresh: () => void;
}

/**
 * Loads `fetcher` for the active server, shows the cached answer first,
 * refreshes every `intervalMs` while the app is in the foreground, and keeps
 * the last good data (with `staleSince`) when the server is unreachable.
 * `key` names the cache entry; keep `fetcher` stable per key (it is read from a ref).
 */
export function useLive<T>(
  key: string,
  fetcher: (signal: AbortSignal) => Promise<T>,
  options: { intervalMs?: number; enabled?: boolean } = {}
): Live<T> {
  const { intervalMs = 30_000, enabled = true } = options;
  const { active } = useServers();
  const serverId = active?.id ?? null;
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [staleSince, setStaleSince] = useState<number | null>(null);
  const fetcherRef = useRef(fetcher);
  fetcherRef.current = fetcher;
  const fetchedAt = useRef<number | null>(null);
  const controller = useRef<AbortController | null>(null);

  const load = useCallback(
    async (manual: boolean) => {
      if (!serverId || !enabled) return;
      controller.current?.abort();
      const own = new AbortController();
      controller.current = own;
      if (manual) setRefreshing(true);
      try {
        const next = await fetcherRef.current(own.signal);
        if (own.signal.aborted) return;
        fetchedAt.current = Date.now();
        setData(next);
        setError(null);
        setStaleSince(null);
        void writeCache(serverId, key, next);
      } catch (cause) {
        if (own.signal.aborted || (cause instanceof Error && cause.name === 'AbortError')) return;
        const failure = toApiError(cause);
        setError(failure);
        if (failure.unreachable) setStaleSince(fetchedAt.current);
      } finally {
        if (!own.signal.aborted) {
          setLoading(false);
          setRefreshing(false);
        }
      }
    },
    [serverId, key, enabled]
  );

  // New server or key: forget the old data, show the cache, then fetch.
  useEffect(() => {
    setData(null);
    setError(null);
    setLoading(true);
    setStaleSince(null);
    fetchedAt.current = null;
    if (!serverId || !enabled) return;
    let alive = true;
    void readCache<T>(serverId, key).then((cached) => {
      if (alive && cached && fetchedAt.current === null) {
        fetchedAt.current = cached.at;
        setData((current) => current ?? cached.data);
        setLoading(false);
      }
    });
    void load(false);
    return () => {
      alive = false;
      controller.current?.abort();
    };
  }, [serverId, key, enabled, load]);

  useEffect(() => {
    if (!serverId || !enabled || intervalMs <= 0) return;
    let timer: ReturnType<typeof setInterval> | null = setInterval(() => void load(false), intervalMs);
    const subscription = AppState.addEventListener('change', (state) => {
      if (state === 'active') {
        void load(false);
        if (!timer) timer = setInterval(() => void load(false), intervalMs);
      } else if (timer) {
        clearInterval(timer);
        timer = null;
      }
    });
    return () => {
      if (timer) clearInterval(timer);
      subscription.remove();
    };
  }, [serverId, enabled, intervalMs, load]);

  const refresh = useCallback(() => void load(true), [load]);
  return { data, error, loading, refreshing, staleSince, refresh };
}
