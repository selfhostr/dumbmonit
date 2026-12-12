import { Tabs } from 'expo-router';
import { m } from '../../src/i18n/messages';
import { useTheme } from '../../src/theme';
import { TabIcon } from '../../src/ui/icons';

export default function TabsLayout() {
  const { colors } = useTheme();
  return (
    <Tabs
      screenOptions={{
        headerShown: false,
        tabBarActiveTintColor: colors.accent,
        tabBarInactiveTintColor: colors.muted,
        tabBarStyle: { backgroundColor: colors.surface, borderTopColor: colors.border, minHeight: 56 },
        tabBarLabelStyle: { fontSize: 12, fontWeight: '600' }
      }}
    >
      <Tabs.Screen name="index" options={{ title: m.mobile_tab_overview(), tabBarIcon: ({ color }) => <TabIcon name="overview" color={color} /> }} />
      <Tabs.Screen name="alerts" options={{ title: m.mobile_tab_alerts(), tabBarIcon: ({ color }) => <TabIcon name="alerts" color={color} /> }} />
      <Tabs.Screen name="monitors" options={{ title: m.mobile_tab_monitors(), tabBarIcon: ({ color }) => <TabIcon name="monitors" color={color} /> }} />
      <Tabs.Screen name="settings" options={{ title: m.mobile_tab_settings(), tabBarIcon: ({ color }) => <TabIcon name="settings" color={color} /> }} />
    </Tabs>
  );
}
