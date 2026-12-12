import { View } from 'react-native';
import * as WebBrowser from 'expo-web-browser';
import { Stack, useRouter } from 'expo-router';
import { m } from '../i18n/messages';
import { useServers } from '../session/hooks';
import { space } from '../theme';
import { AppText, Banner, ListRow, Screen, SectionTitle } from '../ui';

interface Entry {
  route: string;
  title: () => string;
  hint: () => string;
}

const CONFIGURE: Entry[] = [
  { route: '/manage/monitors', title: () => m.mobile_tab_monitors(), hint: () => m.mobile_manage_hint_monitors() },
  { route: '/manage/rules', title: () => m.mobile_manage_rules(), hint: () => m.mobile_manage_hint_rules() },
  { route: '/manage/channels', title: () => m.mobile_manage_channels(), hint: () => m.mobile_manage_hint_channels() },
  { route: '/manage/maintenance', title: () => m.mobile_manage_windows(), hint: () => m.mobile_manage_hint_windows() },
  { route: '/manage/status-pages', title: () => m.mobile_manage_pages(), hint: () => m.mobile_manage_hint_pages() }
];

const VIEWS: Entry[] = [
  { route: '/manage/wall', title: () => m.mobile_manage_wall(), hint: () => m.mobile_manage_hint_wall() },
  { route: '/manage/topology', title: () => m.mobile_manage_topology(), hint: () => m.mobile_manage_hint_topology() },
  { route: '/manage/reports', title: () => m.mobile_manage_reports(), hint: () => m.mobile_manage_hint_reports() },
  { route: '/manage/backups', title: () => m.mobile_manage_backups(), hint: () => m.mobile_manage_hint_backups() }
];

/** The browser pages the device key cannot manage: accounts and API tokens. */
const BROWSER_ONLY: { title: () => string; path: string }[] = [
  { title: () => m.mobile_manage_accounts(), path: '/settings/team' },
  { title: () => m.mobile_manage_tokens(), path: '/settings/system' }
];

export function ManageHub() {
  const router = useRouter();
  const { active } = useServers();
  const open = (path: string) => active && void WebBrowser.openBrowserAsync(`${active.baseUrl.replace(/\/+$/, '')}${path}`);
  return (
    <Screen edges={['bottom']}>
      <Stack.Screen options={{ title: m.mobile_manage_title() }} />
      <AppText muted>{m.mobile_manage_lead()}</AppText>

      <SectionTitle>{m.mobile_manage_configure()}</SectionTitle>
      <View style={{ gap: space.sm }}>
        {CONFIGURE.map((entry) => (
          <ListRow key={entry.route} title={entry.title()} subtitle={entry.hint()} onPress={() => router.push(entry.route)} trailing={<Chevron />} />
        ))}
      </View>

      <SectionTitle>{m.mobile_manage_views()}</SectionTitle>
      <View style={{ gap: space.sm }}>
        {VIEWS.map((entry) => (
          <ListRow key={entry.route} title={entry.title()} subtitle={entry.hint()} onPress={() => router.push(entry.route)} trailing={<Chevron />} />
        ))}
      </View>

      <SectionTitle>{m.mobile_manage_browser_only()}</SectionTitle>
      <Banner tone="info">{m.mobile_manage_browser_only_why()}</Banner>
      <View style={{ gap: space.sm }}>
        {BROWSER_ONLY.map((entry) => (
          <ListRow key={entry.title()} title={entry.title()} subtitle={m.mobile_settings_open_browser()} onPress={() => open(entry.path)} trailing={<Chevron />} />
        ))}
      </View>
    </Screen>
  );
}

function Chevron() {
  return (
    <AppText muted>
      ›
    </AppText>
  );
}
