import { useState } from 'react';
import { View } from 'react-native';
import { retryReportSend, sendReportPreview, updateReportSchedule, type ReportSchedule } from '../api';
import { formatWhen } from '../features/data';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { AppText, Banner, Button, Card, SwitchRow } from '../ui';
import { downloadAndShare } from './files';
import { hasPdf, pdfName, pdfPath, schedulePayload } from './reports';
import { EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

const frequencyLabel = (frequency: string): string =>
  frequency === 'daily' ? m.mobile_manage_freq_daily() : frequency === 'weekly' ? m.mobile_manage_freq_weekly() : frequency === 'monthly' ? m.mobile_manage_freq_monthly() : frequency;

export const scheduleSubtitle = (schedule: ReportSchedule): string =>
  `${frequencyLabel(schedule.frequency)} · ${schedule.last_sent_at ? m.mobile_manage_report_last({ time: formatWhen(schedule.last_sent_at) }) : m.mobile_manage_report_never()}`;

/** Reports: read, send now, download the PDF; creating and changing the schedule stays in the browser. */
export function ReportEditor({ item, onSaved }: EditorProps<ReportSchedule>) {
  const guard = useGuard();
  const [note, setNote] = useState<string | null>(null);
  const [enabled, setEnabled] = useState(item?.enabled ?? false);
  if (!item) return null;

  const send = async () => {
    setNote(null);
    await guard.run(async () => {
      const result = await sendReportPreview(item.id);
      setNote(m.mobile_manage_report_sent({ sent: result.sent, failed: result.failed }));
    });
  };
  const retry = async () => {
    setNote(null);
    const ok = await guard.run(async () => {
      const result = await retryReportSend(item.id);
      setNote(m.mobile_manage_report_sent({ sent: result.sent, failed: result.failed }));
    });
    if (ok) onSaved();
  };
  const toggle = async (next: boolean) => {
    setEnabled(next);
    const ok = await guard.run(async () => {
      await updateReportSchedule(item.id, schedulePayload(item, next));
    });
    if (ok) onSaved();
    else setEnabled(!next);
  };
  const download = () => guard.run(() => downloadAndShare(pdfPath(item), pdfName(item), 'application/pdf', '%PDF'));

  return (
    <EditorScroll>
      <EditorHeader title={item.name} error={guard.error} />
      {item.last_error ? <Banner tone="error">{item.last_error}</Banner> : null}
      {note ? <Banner tone="info">{note}</Banner> : null}
      <Card style={{ gap: space.xs }}>
        <AppText>{frequencyLabel(item.frequency)}</AppText>
        <AppText variant="caption" muted>
          {m.mobile_manage_report_recipients({ count: item.recipients.length })}
        </AppText>
        {item.next_run_at ? (
          <AppText variant="caption" muted>
            {m.mobile_manage_report_next({ time: formatWhen(item.next_run_at) })}
          </AppText>
        ) : null}
      </Card>
      <SwitchRow label={m.mobile_manage_enabled()} value={enabled} disabled={guard.busy} onValueChange={(on) => void toggle(on)} />
      <View style={{ gap: space.sm }}>
        {hasPdf(item) ? <Button label={m.mobile_manage_report_pdf()} onPress={() => void download()} busy={guard.busy} /> : null}
        <Button label={m.mobile_manage_report_send()} variant="secondary" onPress={() => void send()} disabled={guard.busy} />
        {item.last_error ? <Button label={m.mobile_manage_report_retry()} variant="secondary" onPress={() => void retry()} disabled={guard.busy} /> : null}
      </View>
    </EditorScroll>
  );
}
