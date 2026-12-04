/**
 * Business services. Mirrors `crates/api/src/api/business_services.rs`.
 * Everyone reads; administrators write (the server's session guard decides).
 */
import { request } from './client';
import type { BusinessService, BusinessServiceDetail, BusinessServicePayload } from './types';

export function listBusinessServices(signal?: AbortSignal): Promise<BusinessService[]> {
	return request<BusinessService[]>('/business-services', { signal });
}

export function getBusinessService(id: number, signal?: AbortSignal): Promise<BusinessServiceDetail> {
	return request<BusinessServiceDetail>(`/business-services/${id}`, { signal });
}

export function createBusinessService(payload: BusinessServicePayload): Promise<BusinessServiceDetail> {
	return request<BusinessServiceDetail>('/business-services', { method: 'POST', body: payload });
}

export function updateBusinessService(id: number, payload: BusinessServicePayload): Promise<BusinessServiceDetail> {
	return request<BusinessServiceDetail>(`/business-services/${id}`, { method: 'PUT', body: payload });
}

export function deleteBusinessService(id: number): Promise<void> {
	return request<void>(`/business-services/${id}`, { method: 'DELETE' });
}
