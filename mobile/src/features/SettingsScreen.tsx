import { useCallback, useEffect, useState } from 'react';
import { Alert, View } from 'react-native';
import Constants from 'expo-constants';
import * as WebBrowser from 'expo-web-browser';
import { useRouter } from 'expo-router';
import { forgetServer, hasDevicePush, registerDevicePush, sendTestPush, toApiError, unregisterDevicePush } from '../api';
import { m } from '../i18n/messages';
import { isUnencrypted } from '../link';
import { lockAvailable, setLockEnabled, useLockEnabled } from '../lock';
import { useServers } from '../session/hooks';
import { setActive, type ServerRecord } from '../session/servers';
import { space } from '../theme';
import { AppText, Banner, Button, Card, ListRow, Screen, SectionTitle, SwitchRow } from '../ui';

export function SettingsScreen() {
  const router = useRouter();
  const { servers, active } = useServers();
  const lockOn = useLockEnabled();
  const [pushOn, setPushOn] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ tone: 'info' | 'error'; text: string } | null>(null);

  useEffect(() => {
    setPushOn(false);
    if (active) void hasDevicePush().then(setPushOn, () => setPushOn(false));
  }, [active?.id]);

  const guarded = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    setNote(null);
    try {
      await action();
    } catch (cause) {
      setNote({ tone: 'error', text: toApiError(cause).message });
    } finally {
      setBusy(false);
    }
  }, []);

  const togglePush = () =>
    guarded(async () => {
      if (pushOn) {
        await unregisterDevicePush();
        setPushOn(false);
      } else {
        await registerDevicePush();
        setPushOn(true);
      }
    });

  const testPush = () =>
    guarded(async () => {
      const report = await sendTestPush();
      setNote({ tone: report.delivered > 0 ? 'info' : 'error', text: report.delivered > 0 ? m.mobile_settings_notif_test_done({ count: report.delivered }) : report.message });
    });

  const toggleLock = (next: boolean) =>
    guarded(async () => {
      if (next && !(await lockAvailable())) {
        setNote({ tone: 'error', text: m.mobile_settings_biometric_unavailable() });
        return;
      }
      await setLockEnabled(next);
    });

  const forget = (server: ServerRecord) => {
    Alert.alert(m.mobile_settings_logout({ server: server.name }), m.mobile_settings_logout_confirm(), [
      { text: m.mobile_cancel(), style: 'cancel' },
      {
        text: m.mobile_settings_remove(),
        style: 'destructive',
        onPress: () =>
          void guarded(async () => {
            // Stops its push, revokes the key on the server, then forgets it here.
            await forgetServer(server, true);
          })
      }
    ]);
  };

  return (
    <Screen>
      <AppText variant="title">{m.mobile_tab_settings()}</AppText>
      {note ? <Banner tone={note.tone}>{note.text}</Banner> : null}

      <SectionTitle>{m.mobile_settings_servers()}</SectionTitle>
      {servers.map((server) => (
        <Card key={server.id} style={{ gap: space.sm }}>
          <ListRow
            title={server.name}
            subtitle={server.user ? m.mobile_settings_signed_in({ user: server.user.display_name || server.user.username }) : server.baseUrl}
            selected={server.id === active?.id}
            trailing={server.id === active?.id ? <AppText variant="caption">✓ {m.mobile_settings_active()}</AppText> : undefined}
            onPress={() => void setActive(server.id)}
          />
          <AppText variant="caption" muted>
            {server.baseUrl}
          </AppText>
          {isUnencrypted(server.baseUrl) ? <Banner tone="warn">{m.mobile_settings_unencrypted()}</Banner> : null}
          <View style={{ flexDirection: 'row', gap: space.sm, flexWrap: 'wrap' }}>
            <Button label={m.mobile_settings_open_browser()} variant="secondary" onPress={() => void WebBrowser.openBrowserAsync(server.baseUrl)} />
            <Button label={m.mobile_settings_logout({ server: server.name })} variant="ghost" onPress={() => forget(server)} />
          </View>
        </Card>
      ))}
      <Button label={m.mobile_settings_add_server()} variant="secondary" onPress={() => router.push('/pair')} />

      {active ? (
        <>
          <SectionTitle>{m.mobile_settings_notifications()}</SectionTitle>
          <Card style={{ gap: space.sm }}>
            <SwitchRow
              label={pushOn ? m.mobile_settings_notif_on() : m.mobile_settings_notif_off()}
              value={pushOn}
              disabled={busy}
              onValueChange={() => void togglePush()}
            />
            {pushOn ? <Button label={m.mobile_settings_notif_test()} variant="secondary" busy={busy} onPress={() => void testPush()} /> : null}
          </Card>
        </>
      ) : null}

      {active ? (
        <>
          <SectionTitle>{m.mobile_manage_title()}</SectionTitle>
          <ListRow title={m.mobile_manage_title()} subtitle={m.mobile_manage_lead()} onPress={() => router.push('/manage')} />
        </>
      ) : null}

      <SectionTitle>{m.mobile_settings_security()}</SectionTitle>
      <Card>
        <SwitchRow label={m.mobile_settings_biometric()} hint={m.mobile_settings_biometric_lead()} value={lockOn} disabled={busy} onValueChange={(v) => void toggleLock(v)} />
      </Card>

      <AppText variant="caption" muted style={{ textAlign: 'center', marginTop: space.lg }}>
        {m.mobile_settings_version({ version: Constants.expoConfig?.version ?? '' })}
      </AppText>
    </Screen>
  );
}
