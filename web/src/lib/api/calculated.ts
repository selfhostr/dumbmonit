/**
 * Calculated metrics (`/calculated-metrics`) and the preview of guided alert
 * conditions. Mirrors `crates/api/src/api/calculated.rs`. Everyone reads;
 * writing needs the `monitors.manage` permission.
 */
import { request } from './client';
import type {
	Calculation,
	CalculatedMetric,
	CalculatedMetricPayload,
	CalculatedPreview,
	GuidedCondition,
	GuidedPreview
} from './types';

export function listCalculatedMetrics(signal?: AbortSignal): Promise<CalculatedMetric[]> {
	return request<CalculatedMetric[]>('/calculated-metrics', { signal });
}

export function createCalculatedMetric(payload: CalculatedMetricPayload): Promise<CalculatedMetric> {
	return request<CalculatedMetric>('/calculated-metrics', { method: 'POST', body: payload });
}

export function updateCalculatedMetric(id: number, payload: CalculatedMetricPayload): Promise<CalculatedMetric> {
	return request<CalculatedMetric>(`/calculated-metrics/${id}`, { method: 'PUT', body: payload });
}

export function deleteCalculatedMetric(id: number): Promise<void> {
	return request<void>(`/calculated-metrics/${id}`, { method: 'DELETE' });
}

/** The expression and the values a definition gives now; nothing is saved. */
export function previewCalculatedMetric(calculation: Calculation): Promise<CalculatedPreview> {
	return request<CalculatedPreview>('/calculated-metrics/preview', { method: 'POST', body: { calculation } });
}

/** The rule a guided condition produces, and the series that breach now. */
export function previewGuidedCondition(condition: GuidedCondition): Promise<GuidedPreview> {
	return request<GuidedPreview>('/alerts/conditions/preview', { method: 'POST', body: { condition } });
}
