// The web API modules read `import.meta.env` and the DOM `PushSubscriptionJSON` type;
// React Native has neither. This only keeps `tsc` quiet.
interface ImportMeta {
  env: Record<string, string | undefined>;
}

interface PushSubscriptionJSON {
  endpoint?: string;
  expirationTime?: number | null;
  keys?: Record<string, string>;
}
