import { Stack } from 'expo-router';
import { m } from '../../src/i18n/messages';
import { useTheme } from '../../src/theme';

/** Management screens: a stack of its own with the same look as the root one. */
export default function ManageLayout() {
  const { colors } = useTheme();
  return (
    <Stack
      screenOptions={{
        headerStyle: { backgroundColor: colors.bg },
        headerTintColor: colors.text,
        headerShadowVisible: false,
        headerBackTitle: m.mobile_back(),
        contentStyle: { backgroundColor: colors.bg }
      }}
    />
  );
}
