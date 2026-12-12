import type { ColorValue } from 'react-native';
import Svg, { Circle, Path, Rect } from 'react-native-svg';

export type IconName = 'overview' | 'alerts' | 'monitors' | 'settings';

/** Tab-bar icons: 24 px outlines. Tabs always carry a text label too. */
export function TabIcon({ name, color, size = 24 }: { name: IconName; color: ColorValue; size?: number }) {
  const s = { stroke: color, strokeWidth: 1.8, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const, fill: 'none' };
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      {name === 'overview' && (
        <>
          <Rect x="3.5" y="3.5" width="7" height="7" rx="1.5" {...s} />
          <Rect x="13.5" y="3.5" width="7" height="7" rx="1.5" {...s} />
          <Rect x="3.5" y="13.5" width="7" height="7" rx="1.5" {...s} />
          <Rect x="13.5" y="13.5" width="7" height="7" rx="1.5" {...s} />
        </>
      )}
      {name === 'alerts' && (
        <>
          <Path d="M6 17V11a6 6 0 0 1 12 0v6l1.5 2h-15z" {...s} />
          <Path d="M10 21h4" {...s} />
        </>
      )}
      {name === 'monitors' && <Path d="M2.5 12h4l2.5-7 4 14 3-9 1.5 2h4" {...s} />}
      {name === 'settings' && (
        <>
          <Path d="M4 7h10M18 7h2M4 17h2M10 17h10" {...s} />
          <Circle cx="16" cy="7" r="2.2" {...s} />
          <Circle cx="8" cy="17" r="2.2" {...s} />
        </>
      )}
    </Svg>
  );
}
