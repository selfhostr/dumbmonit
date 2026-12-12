import { useWindowDimensions, useColorScheme } from 'react-native';

/**
 * Design tokens. A calm instrument panel: near-black blue in dark mode, cool
 * paper in light mode, one green accent, and status colours that always come
 * with a shape and a word (see ui/status.tsx).
 */
export interface Colors {
  bg: string;
  surface: string;
  raised: string;
  border: string;
  text: string;
  muted: string;
  accent: string;
  accentText: string;
  ok: string;
  warn: string;
  crit: string;
  info: string;
  paused: string;
  overlay: string;
}

export const DARK: Colors = {
  bg: '#0D1117',
  surface: '#151B23',
  raised: '#1D2530',
  border: '#2A3441',
  text: '#E8EDF2',
  muted: '#93A1B1',
  accent: '#4FC3A1',
  accentText: '#06231B',
  ok: '#4FC3A1',
  warn: '#F0B449',
  crit: '#F2675E',
  info: '#6FA3F5',
  paused: '#93A1B1',
  overlay: 'rgba(0,0,0,0.6)'
};

export const LIGHT: Colors = {
  bg: '#F4F6F8',
  surface: '#FFFFFF',
  raised: '#EBEFF3',
  border: '#D5DCE4',
  text: '#14202B',
  muted: '#566676',
  accent: '#0E7C61',
  accentText: '#FFFFFF',
  ok: '#0E7C61',
  warn: '#8F5B00',
  crit: '#C02A2A',
  info: '#2457C5',
  paused: '#566676',
  overlay: 'rgba(10,20,30,0.45)'
};

export const space = { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 } as const;
export const radius = { sm: 8, md: 12, lg: 16, pill: 999 } as const;
/** Minimum touch target. */
export const TAP = 44;
/** Width from which lists and details sit side by side. */
export const WIDE_BREAKPOINT = 768;

export interface Theme {
  colors: Colors;
  dark: boolean;
}

export function useTheme(): Theme {
  const scheme = useColorScheme();
  const dark = scheme !== 'light';
  return { colors: dark ? DARK : LIGHT, dark };
}

export function useIsWide(): boolean {
  return useWindowDimensions().width >= WIDE_BREAKPOINT;
}
