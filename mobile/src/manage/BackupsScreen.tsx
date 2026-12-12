import { useState } from 'react';
import { View } from 'react-native';
import { Stack } from 'expo-router';
import { SafeAreaView } from 'react-native-safe-area-context';
import { getBackupStatus, runLocalBackup, toApiError, type BackupFile } from '../api';
import { formatWhen } from '../features/data';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space, useTheme } from '../theme';
import { AppText, Banner, Button, Card, ErrorState, ListRow, Loading, Screen, SectionTitle, StaleBanner } from '../ui';
import { downloadAndShare } from './files';
import { confirmAction } from './resource';

export const backupPath = (name: string): string => `/backup/local/files/${encodeURIComponent(name)}`;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function BackupsScreen() {
  const { colors } = useTheme();
  const live = useLive('manage-backup', getBackupStatus);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<{ tone: 'info' | 'error'; text: string } | null>(null);

  const guarded = async (key: string, action: () => Promise<void>) => {
    setBusy(key);
    setNote(null);
    try {
      await action();
    } catch (cause) {
      setNote({ tone: 'error', text: toApiError(cause).message });
    } finally {
      setBusy(null);
    }
  };

  const trigger = () =>
    guarded('run', async () => {
      await runLocalBackup();
      live.refresh();
      setNote({ tone: 'info', text: m.mobile_manage_backup_done() });
    });

  const share = async (file: BackupFile) => {
    if (!(await confirmAction(m.mobile_manage_backup_share_title(), m.mobile_manage_backup_share_body(), m.mobile_manage_backup_share()))) return;
    await guarded(file.name, () => downloadAndShare(backupPath(file.name), file.name, 'application/octet-stream'));
  };

  const schedule = live.data?.schedule;
  return (
    <SafeAreaView edges={['bottom']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <Stack.Screen options={{ title: m.mobile_manage_backups() }} />
      <StaleBanner since={live.staleSince} />
      {live.loading && !live.data ? (
        <Loading />
      ) : !schedule ? (
        <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />
      ) : (
        <Screen edges={[]} refreshing={live.refreshing} onRefresh={live.refresh}>
          {note ? <Banner tone={note.tone}>{note.text}</Banner> : null}
          {schedule.directory_error ? <Banner tone="error">{schedule.directory_error}</Banner> : null}
          <Card style={{ gap: space.xs }}>
            <AppText variant="heading">{schedule.enabled ? m.mobile_manage_backup_scheduled({ hours: schedule.interval_hours }) : m.mobile_manage_backup_unscheduled()}</AppText>
            {schedule.last_run ? (
              <AppText variant="caption" muted>
                {schedule.last_run.ok
                  ? m.mobile_manage_backup_last_ok({ time: formatWhen(schedule.last_run.at) })
                  : m.mobile_manage_backup_last_failed({ time: formatWhen(schedule.last_run.at) })}
              </AppText>
            ) : null}
            {schedule.last_run?.error ? <Banner tone="error">{schedule.last_run.error}</Banner> : null}
          </Card>
          <Button label={m.mobile_manage_backup_run()} onPress={() => void trigger()} busy={busy === 'run'} disabled={busy !== null} />
          <SectionTitle>{m.mobile_manage_backup_files()}</SectionTitle>
          {schedule.files.length === 0 ? <AppText muted>{m.mobile_manage_backup_none()}</AppText> : null}
          <View style={{ gap: space.sm }}>
            {schedule.files.map((file) => (
              <ListRow
                key={file.name}
                title={formatWhen(file.at) || file.name}
                subtitle={`${file.name} · ${formatBytes(file.bytes)}`}
                trailing={
                  <AppText variant="caption" style={{ fontWeight: '600' }}>
                    {busy === file.name ? '…' : m.mobile_manage_backup_share()}
                  </AppText>
                }
                onPress={() => void share(file)}
              />
            ))}
          </View>
        </Screen>
      )}
    </SafeAreaView>
  );
}
