/**
 * Links handed to the app by the system, before expo-router matches them.
 *
 *  - `dumbmonit://alerts/<fingerprint>` (home screen widget) opens the alert
 *    (`app/alert/[fingerprint].tsx`); `dumbmonit://alerts` opens the alert list;
 *  - `dumbmonit://pair?u=…&c=…&p=…` and `dumbmonit://alert/<fingerprint>` pass
 *    through unchanged (`app/pair.tsx`, `app/alert/[fingerprint].tsx`).
 */
export function redirectSystemPath({ path }: { path: string; initial: boolean }): string {
  try {
    const match = /^(?:dumbmonit:\/\/|\/)?alerts\/([^/?#]+)\/?(?:[?#].*)?$/i.exec(path.trim());
    if (match) return `/alert/${match[1]}`;
    return path;
  } catch {
    return '/';
  }
}
