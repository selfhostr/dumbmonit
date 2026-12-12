/** Report schedules: the full-replacement body of a `PUT` and the file names of downloads. No React. */
import type { ReportSchedule, ReportSchedulePayload } from '#lib/api/reports.js';

/** `PUT /api/reports/schedules/{id}` replaces the schedule: send every saved value back. */
export function schedulePayload(schedule: ReportSchedule, enabled: boolean): ReportSchedulePayload {
  return {
    name: schedule.name,
    enabled,
    frequency: schedule.frequency,
    weekday: schedule.weekday,
    day_of_month: schedule.day_of_month,
    hour: schedule.hour,
    timezone: schedule.timezone,
    recipients: schedule.recipients,
    channel_id: schedule.channel_id,
    kind: schedule.kind,
    attach_pdf: schedule.attach_pdf,
    attach_csv: schedule.attach_csv,
    page_id: schedule.page_id,
    objective: schedule.objective,
    layout: schedule.layout,
    scope: schedule.scope
  };
}

/** Only an SLA report has a PDF to open. */
export function hasPdf(schedule: ReportSchedule): boolean {
  return schedule.kind === 'sla';
}

export function pdfPath(schedule: ReportSchedule): string {
  return `/reports/schedules/${schedule.id}/pdf`;
}

export function pdfName(schedule: ReportSchedule): string {
  const slug = schedule.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
  return `${slug || 'report'}-${schedule.id}.pdf`;
}
