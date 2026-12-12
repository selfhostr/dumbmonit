/**
 * Optional biometric lock (Settings > Lock the app): asks for Face ID / Touch ID /
 * fingerprint, or the device passcode, when the app opens and after 5 minutes in
 * the background. The preference lives in the secure storage.
 */
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { AppState, View } from 'react-native';
import * as LocalAuthentication from 'expo-local-authentication';
import { secureGet, secureSet } from 'dm-native';
import { m } from './i18n/messages';
import { lockDue } from './lock-rules';
import { space, useTheme } from './theme';
import { AppText, Button } from './ui';

const KEY = 'dm.prefs.lock';

let enabled = false;
let loaded = false;
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => listeners.delete(fn);
};
const snapshot = () => enabled;

export async function loadLockPref(): Promise<boolean> {
  try {
    enabled = (await secureGet(KEY)) === '1';
  } catch {
    enabled = false;
  }
  loaded = true;
  listeners.forEach((fn) => fn());
  return enabled;
}

export function useLockEnabled(): boolean {
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

export async function lockAvailable(): Promise<boolean> {
  try {
    return (await LocalAuthentication.hasHardwareAsync()) && (await LocalAuthentication.isEnrolledAsync());
  } catch {
    return false;
  }
}

/** Turns the lock on (after one successful check, so the user cannot lock themselves out) or off. */
export async function setLockEnabled(next: boolean): Promise<boolean> {
  if (next) {
    if (!(await lockAvailable())) return false;
    const result = await LocalAuthentication.authenticateAsync({ promptMessage: m.mobile_lock_reason() });
    if (!result.success) return false;
  }
  enabled = next;
  await secureSet(KEY, next ? '1' : '0');
  listeners.forEach((fn) => fn());
  return true;
}

export function LockGate({ children }: { children: ReactNode }) {
  const lockOn = useLockEnabled();
  const { colors } = useTheme();
  const [locked, setLocked] = useState(true);
  const backgroundAt = useRef<number | null>(null);
  const prompting = useRef(false);

  const unlock = useCallback(async () => {
    if (prompting.current) return;
    prompting.current = true;
    try {
      const result = await LocalAuthentication.authenticateAsync({ promptMessage: m.mobile_lock_reason() });
      if (result.success) setLocked(false);
    } finally {
      prompting.current = false;
    }
  }, []);

  // Launch: locked until the check passes (only when the lock is on).
  useEffect(() => {
    if (!loaded) return;
    if (!lockOn) {
      setLocked(false);
      return;
    }
    void unlock();
  }, [lockOn, unlock]);

  useEffect(() => {
    const subscription = AppState.addEventListener('change', (state) => {
      if (state === 'background') backgroundAt.current = Date.now();
      if (state === 'active' && lockOn && backgroundAt.current !== null) {
        const away = Date.now() - backgroundAt.current;
        backgroundAt.current = null;
        if (lockDue(away)) {
          setLocked(true);
          void unlock();
        }
      }
    });
    return () => subscription.remove();
  }, [lockOn, unlock]);

  if (lockOn && locked) {
    return (
      <View style={{ flex: 1, backgroundColor: colors.bg, alignItems: 'center', justifyContent: 'center', gap: space.lg, padding: space.xl }}>
        <AppText variant="title" style={{ textAlign: 'center' }}>
          {m.mobile_lock_title()}
        </AppText>
        <Button label={m.mobile_lock_unlock()} onPress={() => void unlock()} />
      </View>
    );
  }
  return <>{children}</>;
}
