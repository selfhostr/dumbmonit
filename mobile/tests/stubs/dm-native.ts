// Stand-in for the native module in unit tests; tests replace `handlers.pinnedFetch`.
export type PinnedResponse = { status: number; headers: Record<string, string>; body: string };
export const calls: unknown[][] = [];
export const handlers = {
  pinnedFetch: async (..._args: unknown[]): Promise<PinnedResponse> => ({ status: 200, headers: {}, body: '{}' })
};
export async function pinnedFetch(url: string, init: unknown, pin: string | null): Promise<PinnedResponse> {
  calls.push([url, init, pin]);
  return handlers.pinnedFetch(url, init, pin);
}
export const store = new Map<string, string>();
export async function secureSet(key: string, value: string): Promise<void> {
  store.set(key, value);
}
export async function secureGet(key: string): Promise<string | null> {
  return store.get(key) ?? null;
}
export async function secureDelete(key: string): Promise<void> {
  store.delete(key);
}
export async function registerPush() {
  return { platform: 'ios' as const, deviceToken: 't', p256dh: 'p', auth: 'a' };
}
export async function unregisterPush(): Promise<void> {}
export function addNotificationOpenListener() {
  return { remove() {} };
}
export function addNotificationActionListener() {
  return { remove() {} };
}
export async function updateWidgetSnapshot(_json: string): Promise<void> {}
export async function getInitialNotification() {
  return null;
}
