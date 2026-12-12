import { useState } from 'react';
import { Pressable, View } from 'react-native';
import { useRouter } from 'expo-router';
import { m } from '../i18n/messages';
import { setActive } from '../session/servers';
import { useServers } from '../session/hooks';
import { isUnencrypted } from '../link';
import { radius, space, TAP, useTheme } from '../theme';
import { AppText, Button, ListRow, Sheet } from '../ui';

/** Header pill showing the active server; tapping it lists the paired servers. */
export function ServerSwitcher() {
  const { servers, active } = useServers();
  const { colors } = useTheme();
  const router = useRouter();
  const [open, setOpen] = useState(false);
  if (!active) return null;
  return (
    <>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={m.mobile_settings_servers()}
        onPress={() => setOpen(true)}
        style={{
          minHeight: TAP,
          alignSelf: 'flex-start',
          flexDirection: 'row',
          alignItems: 'center',
          gap: space.sm,
          paddingHorizontal: space.md,
          borderRadius: radius.pill,
          borderWidth: 1,
          borderColor: colors.border,
          backgroundColor: colors.surface
        }}
      >
        <AppText variant="caption" style={{ fontWeight: '600' }} numberOfLines={1}>
          {active.name}
        </AppText>
        <AppText variant="caption" muted>
          ▾
        </AppText>
      </Pressable>
      <Sheet visible={open} title={m.mobile_settings_servers()} onClose={() => setOpen(false)}>
        <View style={{ gap: space.sm }}>
          {servers.map((server) => (
            <ListRow
              key={server.id}
              title={server.name}
              subtitle={isUnencrypted(server.baseUrl) ? `${server.baseUrl} · ${m.mobile_settings_unencrypted()}` : server.baseUrl}
              selected={server.id === active.id}
              trailing={server.id === active.id ? <AppText variant="caption">✓ {m.mobile_settings_active()}</AppText> : undefined}
              onPress={() => {
                void setActive(server.id);
                setOpen(false);
              }}
            />
          ))}
          <Button
            label={m.mobile_settings_add_server()}
            variant="secondary"
            onPress={() => {
              setOpen(false);
              router.push('/pair');
            }}
          />
        </View>
      </Sheet>
    </>
  );
}
