/**
 * Pairing of the mobile app: the QR link shown in Settings → Mobile app.
 * Mirrors `crates/api/src/api/mobile.rs`. The app itself exchanges the code
 * (`POST /auth/mobile/complete`) and calls the API with its device key; the
 * web UI only issues codes.
 */
import { request } from './client';
import type { MobilePairing } from './types';

/** A one-time code (valid two minutes) for the signed-in account, as a `dumbmonit://pair` link. */
export function createMobilePairing(baseUrl: string): Promise<MobilePairing> {
	return request<MobilePairing>('/auth/mobile/pairing', { method: 'POST', body: { base_url: baseUrl } });
}
