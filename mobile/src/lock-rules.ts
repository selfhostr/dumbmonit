export const LOCK_AFTER_MS = 5 * 60 * 1000;

/** True when the app was away long enough that it must ask for the biometric check again. */
export function lockDue(awayMs: number): boolean {
  return awayMs >= LOCK_AFTER_MS;
}
