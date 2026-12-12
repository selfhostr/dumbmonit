/**
 * Offline cache: the last answer of each screen's request, per server, as a
 * small JSON file in the app's document folder. Nothing secret goes in (the
 * device key lives in the secure storage only); it holds what the screens show.
 */
export interface Cached<T> {
  at: number;
  data: T;
}

const safe = (text: string) => text.replace(/[^A-Za-z0-9_.-]/g, '_');

async function fileFor(serverId: string, key: string) {
  const { File, Paths } = await import('expo-file-system');
  return new File(Paths.document, `dmcache-${safe(serverId)}-${safe(key)}.json`);
}

export async function readCache<T>(serverId: string, key: string): Promise<Cached<T> | null> {
  try {
    const file = await fileFor(serverId, key);
    if (!file.exists) return null;
    const parsed = JSON.parse(await file.text()) as Cached<T>;
    return typeof parsed?.at === 'number' ? parsed : null;
  } catch {
    return null;
  }
}

export async function writeCache<T>(serverId: string, key: string, data: T): Promise<void> {
  try {
    const file = await fileFor(serverId, key);
    if (!file.exists) file.create();
    file.write(JSON.stringify({ at: Date.now(), data } satisfies Cached<T>));
  } catch {
    /* a full disk must not break a screen */
  }
}

export async function clearCache(serverId: string, keys: string[]): Promise<void> {
  for (const key of keys) {
    try {
      const file = await fileFor(serverId, key);
      if (file.exists) file.delete();
    } catch {
      /* ignore */
    }
  }
}

export const CACHE_KEYS = ['overview', 'alerts', 'monitors', 'silences'];
