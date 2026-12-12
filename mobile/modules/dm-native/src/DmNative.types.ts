export type PinnedResponse = { status: number; headers: Record<string, string>; body: string };

export type PinnedRequestInit = {
  method?: string;
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
};

/** Codes carried by `error.code` when `pinnedFetch` rejects. */
export type PinnedFetchErrorCode = 'PIN_MISMATCH' | 'NETWORK' | 'TIMEOUT';

export type PushRegistration = {
  platform: 'ios' | 'android';
  /** APNs token (hex) or FCM registration token. */
  deviceToken: string;
  /** Uncompressed P-256 public key (65 bytes), base64url without padding. */
  p256dh: string;
  /** 16-byte auth secret, base64url without padding. */
  auth: string;
};

export type NotificationOpenData = { alertId?: string; url?: string; serverId?: string };

export type NotificationActionData = {
  action: 'ack' | 'mute';
  /** Alert fingerprint, as used by `POST /api/alerts/{fingerprint}/ack`. */
  alertId: string;
  /** `server_id` of the server that sent the alert. */
  serverId?: string;
  /** Monitor id (`target_id`), for Mute 1 h (a maintenance window on it). */
  targetId?: string;
};

export type Subscription = { remove(): void };

/**
 * What `updateWidgetSnapshot` expects (serialised with `JSON.stringify`).
 * Labels are optional so the JS side can localise them; English otherwise.
 */
export type WidgetSnapshot = {
  status: 'ok' | 'warning' | 'critical' | 'unknown';
  /** e.g. "All systems operational", "2 problems". */
  statusLabel?: string;
  openAlerts: number;
  /** Top alerts, most important first; the widget shows at most 3. */
  alerts: { id: string; title: string; severity?: 'critical' | 'warning' | 'info'; target?: string }[];
  /** Unix milliseconds. */
  updatedAt?: number;
  serverName?: string;
  labels?: { openAlerts?: string; noAlerts?: string; updated?: string };
};
