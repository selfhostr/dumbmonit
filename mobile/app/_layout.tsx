import '../src/i18n/polyfill';
import { useEffect, useState } from 'react';
import { Stack, useRouter, useSegments } from 'expo-router';
import { StatusBar } from 'expo-status-bar';
import { addNotificationOpenListener, getInitialNotification } from 'dm-native';
import { SafeAreaProvider } from 'react-native-safe-area-context';
import { setUnauthorizedHandler } from '../src/api';
import { m } from '../src/i18n/messages';
import { loadLockPref, LockGate } from '../src/lock';
import { resolveOpen, type OpenPayload } from '../src/notifications';
import { useServers } from '../src/session/hooks';
import { getState, loadServers, removeServer, setActive } from '../src/session/servers';
import { useTheme } from '../src/theme';

export default function RootLayout() {
  const router = useRouter();
  const segments = useSegments();
  const { colors, dark } = useTheme();
  const { loaded, servers } = useServers();
  const [ready, setReady] = useState(false);

  useEffect(() => {
    void Promise.all([loadServers(), loadLockPref()]).then(() => setReady(true));
    // A 401 means the device key was revoked or expired: forget that server (back to pairing if it was the last).
    setUnauthorizedHandler((server) => {
      if (server) void removeServer(server.id);
    });
    return () => setUnauthorizedHandler(null);
  }, []);

  // No paired server: pairing is the only place to be.
  useEffect(() => {
    if (!ready || !loaded) return;
    const onPair = segments[0] === 'pair';
    if (servers.length === 0 && !onPair) router.replace('/pair');
  }, [ready, loaded, servers.length, segments, router]);

  // Tap on a notification: switch to its server, open the alert.
  useEffect(() => {
    if (!ready) return;
    const open = (payload: OpenPayload | null | undefined) => {
      if (!payload) return;
      const target = resolveOpen(payload, getState().servers);
      if (!target) return;
      void (async () => {
        if (target.serverId) await setActive(target.serverId);
        router.push(`/alert/${encodeURIComponent(target.fingerprint)}`);
      })();
    };
    void getInitialNotification().then(open);
    const subscription = addNotificationOpenListener(open);
    return () => subscription.remove();
  }, [ready, router]);

  if (!ready) return null;

  return (
    <SafeAreaProvider>
      <StatusBar style={dark ? 'light' : 'dark'} />
      <LockGate>
        <Stack
          screenOptions={{
            headerStyle: { backgroundColor: colors.bg },
            headerTintColor: colors.text,
            headerShadowVisible: false,
            contentStyle: { backgroundColor: colors.bg }
          }}
        >
          <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
          <Stack.Screen name="pair" options={{ headerShown: false }} />
          <Stack.Screen name="(manage)" options={{ headerShown: false }} />
          <Stack.Screen name="alert/[fingerprint]" options={{ title: m.mobile_alert_title() }} />
          <Stack.Screen name="monitor/[id]" options={{ title: m.mobile_monitor_title() }} />
        </Stack>
      </LockGate>
    </SafeAreaProvider>
  );
}
