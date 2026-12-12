/** The management sections: one `ResourceConfig` each, used by the list and `[id]` routes. */
import { listAlertRules, listChannels, listReportSchedules, listSilences, listStatusPages, listTargets, type AlertRule, type Channel, type ReportSchedule, type Silence, type StatusPage, type Target } from '../api';
import { monitorStatus } from '../features/data';
import { m } from '../i18n/messages';
import { ChannelEditor } from './ChannelEditor';
import { MonitorEditor } from './MonitorEditor';
import { ReportEditor, scheduleSubtitle } from './ReportEditor';
import { RuleEditor } from './RuleEditor';
import { SilenceEditor, stateLabel } from './SilenceEditor';
import { StatusPageEditor } from './StatusPageEditor';
import { windowState } from './maintenance';
import type { ResourceConfig } from './resource';

export const monitorsSection: ResourceConfig<Target> = {
  cacheKey: 'manage-monitors',
  title: () => m.mobile_tab_monitors(),
  routeBase: '/manage/monitors',
  load: (signal) => listTargets(signal),
  idOf: (target) => String(target.id),
  row: (target) => ({
    title: target.name,
    subtitle: `${target.kind} · ${target.address}`,
    status: monitorStatus(target, undefined)
  }),
  search: (target) => `${target.name} ${target.address} ${target.kind} ${target.group_name ?? ''}`,
  Editor: MonitorEditor,
  emptyTitle: () => m.mobile_monitors_empty(),
  newLabel: () => m.mobile_manage_monitor_new()
};

export const rulesSection: ResourceConfig<AlertRule> = {
  cacheKey: 'manage-rules',
  title: () => m.mobile_manage_rules(),
  routeBase: '/manage/rules',
  load: (signal) => listAlertRules(signal),
  idOf: (rule) => String(rule.id),
  row: (rule) => ({
    title: rule.name,
    subtitle: `${rule.enabled ? m.mobile_manage_enabled() : m.mobile_manage_disabled()} · ${rule.builtin ? m.mobile_manage_rule_builtin_tag() : rule.kind}`,
    status: !rule.enabled ? 'paused' : rule.severity === 'critical' ? 'critical' : rule.severity === 'warning' ? 'warning' : 'info'
  }),
  search: (rule) => `${rule.name} ${rule.description ?? ''} ${rule.query}`,
  Editor: RuleEditor,
  emptyTitle: () => m.mobile_manage_none_yet(),
  newLabel: () => m.mobile_manage_rule_new()
};

export const channelsSection: ResourceConfig<Channel> = {
  cacheKey: 'manage-channels',
  title: () => m.mobile_manage_channels(),
  routeBase: '/manage/channels',
  load: (signal) => listChannels(signal),
  idOf: (channel) => String(channel.id),
  row: (channel) => ({
    title: channel.name,
    subtitle: `${channel.kind} · ${channel.enabled ? m.mobile_manage_enabled() : m.mobile_manage_disabled()}`,
    status: !channel.enabled ? 'paused' : channel.last_error ? 'degraded' : 'up'
  }),
  search: (channel) => `${channel.name} ${channel.kind}`,
  Editor: ChannelEditor,
  emptyTitle: () => m.mobile_manage_none_yet(),
  newLabel: () => m.mobile_manage_channel_new()
};

export const windowsSection: ResourceConfig<Silence> = {
  cacheKey: 'manage-windows',
  title: () => m.mobile_manage_windows(),
  routeBase: '/manage/maintenance',
  load: (signal) => listSilences(signal),
  idOf: (silence) => String(silence.id),
  row: (silence) => {
    const state = windowState(silence);
    return {
      title: silence.name,
      subtitle: stateLabel(state),
      status: state === 'active' ? 'info' : state === 'upcoming' ? 'unknown' : 'paused'
    };
  },
  search: (silence) => `${silence.name} ${silence.comment}`,
  Editor: SilenceEditor,
  emptyTitle: () => m.mobile_manage_none_yet(),
  newLabel: () => m.mobile_manage_win_new()
};

export const pagesSection: ResourceConfig<StatusPage> = {
  cacheKey: 'manage-pages',
  title: () => m.mobile_manage_pages(),
  routeBase: '/manage/status-pages',
  load: (signal) => listStatusPages(signal),
  idOf: (page) => String(page.id),
  row: (page) => ({
    title: page.title,
    subtitle: `/${page.slug} · ${page.published ? m.mobile_manage_page_published() : m.mobile_manage_page_draft()}`,
    status: page.published ? 'up' : 'paused'
  }),
  Editor: StatusPageEditor,
  emptyTitle: () => m.mobile_manage_none_yet(),
  newLabel: () => m.mobile_manage_page_new()
};

export const reportsSection: ResourceConfig<ReportSchedule> = {
  cacheKey: 'manage-reports',
  title: () => m.mobile_manage_reports(),
  routeBase: '/manage/reports',
  load: (signal) => listReportSchedules(signal),
  idOf: (schedule) => String(schedule.id),
  row: (schedule) => ({
    title: schedule.name,
    subtitle: scheduleSubtitle(schedule),
    status: !schedule.enabled ? 'paused' : schedule.last_error ? 'degraded' : 'up'
  }),
  Editor: ReportEditor,
  emptyTitle: () => m.mobile_manage_none_yet()
};
