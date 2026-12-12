import { NativeModule, requireNativeModule } from 'expo';

import type {
  NotificationActionData,
  NotificationOpenData,
  PinnedRequestInit,
  PinnedResponse,
  PushRegistration,
} from './DmNative.types';

type DmNativeEvents = {
  onNotificationOpen: (data: NotificationOpenData) => void;
  onNotificationAction: (data: NotificationActionData) => void;
};

declare class DmNativeModule extends NativeModule<DmNativeEvents> {
  pinnedFetch(url: string, init: PinnedRequestInit, pinSha256: string | null): Promise<PinnedResponse>;
  secureSet(key: string, value: string): Promise<void>;
  secureGet(key: string): Promise<string | null>;
  secureDelete(key: string): Promise<void>;
  registerPush(): Promise<PushRegistration>;
  unregisterPush(): Promise<void>;
  getInitialNotification(): Promise<NotificationOpenData | null>;
  updateWidgetSnapshot(json: string): Promise<void>;
}

export default requireNativeModule<DmNativeModule>('DmNative');
