/**
 * The typed API client of the app: one import for every screen, including the
 * management screens a later agent adds under `app/(manage)/`.
 *
 * Everything here is the web interface's own API module (types and calls),
 * running on the mobile `request` (pinned transport + device key). To expose
 * another web call, add one `export { … } from '#lib/api/<module>.js'` line.
 */
export { ApiError, request, requestOn, toApiError, setUnauthorizedHandler } from './client';
export type { RequestOptions, Endpoint } from './client';

export * from '#lib/api/alerts_api.js';
export * from '#lib/api/core.js';
export { getOverviewWidgets } from '#lib/api/overview.js';
export { getPushOverview, savePushSubscription, deletePushDevice, sendPushTest } from '#lib/api/webpush.js';
// Management screens (app/(manage)).
export { listCollectors } from '#lib/api/discover.js';
export { listChannelKinds, listChannels, createChannel, updateChannel, deleteChannel, testChannel } from '#lib/api/notify_api.js';
export { listStatusPages, createStatusPage, updateStatusPage, deleteStatusPage } from '#lib/api/status_pages.js';
export type { ReportSchedule } from '#lib/api/reports.js';
export { listReportSchedules, updateReportSchedule, sendReportPreview, retryReportSend } from '#lib/api/reports.js';
export { getBackupStatus, runLocalBackup } from '#lib/api/backup.js';
export { getTopology } from '#lib/api/topology.js';
export { countsAsProblem } from '#lib/alerts-attention.js';
export type * from '#lib/api/types.js';

export { completePairing, revokeSession, forgetServer } from './pairing';
export { registerDevicePush, unregisterDevicePush, sendTestPush, hasDevicePush } from './push';
export { loadMonitorChart, availability, RANGES } from './metrics';
export type { Range, Point, MonitorChart } from './metrics';
