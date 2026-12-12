/**
 * Downloads a file from the paired server (a report PDF, a local backup) and opens the share sheet.
 *
 * The native transport (`pinnedFetch`) returns text only, so binary files go through
 * `expo-file-system` with the same device key. That download uses the system trust store: a server
 * with a self-signed certificate (pinned pairing) cannot serve files this way, the error says so.
 */
import { ApiError } from '../api';
import { m } from '../i18n/messages';
import { getActive } from '../session/servers';

/** A file name safe on both platforms: letters, digits, dot, dash, underscore. */
export function safeFileName(name: string, fallback: string): string {
  const cleaned = name.replace(/[^A-Za-z0-9._-]/g, '_').replace(/^\.+/, '');
  return cleaned || fallback;
}

/** `https://host` + `/api/...` for the active server; `null` without one. */
export function downloadUrl(baseUrl: string, apiPath: string): string {
  return `${baseUrl.replace(/\/+$/, '')}/api${apiPath.startsWith('/') ? '' : '/'}${apiPath}`;
}

/** `prefix`: what a real file starts with (`%PDF`); an error body the server saved instead is refused. */
export async function downloadAndShare(apiPath: string, fileName: string, mimeType: string, prefix?: string): Promise<void> {
  const server = getActive();
  if (!server) throw new ApiError(m.api_hint_unauthorized(), 401);
  const { File, Paths } = await import('expo-file-system');
  const Sharing = await import('expo-sharing');
  const target = new File(Paths.cache, safeFileName(fileName, 'dumbmonit-file'));
  let saved;
  try {
    saved = await File.downloadFileAsync(downloadUrl(server.baseUrl, apiPath), target, {
      headers: { authorization: `Bearer ${server.token}`, 'x-requested-with': 'DumbMonit' },
      idempotent: true
    });
  } catch {
    throw new ApiError(server.pin ? m.mobile_manage_download_pinned() : m.api_error_unreachable(), 0);
  }
  if (!saved.exists || saved.size === 0) throw new ApiError(m.mobile_manage_download_failed(), 0);
  if (prefix && !(await saved.text()).startsWith(prefix)) throw new ApiError(m.mobile_manage_download_failed(), 0);
  if (!(await Sharing.isAvailableAsync())) throw new ApiError(m.mobile_manage_share_unavailable(), 0);
  await Sharing.shareAsync(saved.uri, { mimeType });
}
