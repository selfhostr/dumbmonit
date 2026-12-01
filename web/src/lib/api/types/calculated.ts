/**
 * Calculated metrics and guided alert conditions. Mirrors
 * `crates/alerting-model/src/calculated.rs` and `guided.rs`, and the routes of
 * `crates/api/src/api/calculated.rs`.
 */

export type WindowFunction = 'avg' | 'min' | 'max' | 'sum';

/** What a calculated metric computes; every input is a plain selector. */
export type Calculation =
	| { kind: 'ratio'; numerator: string; denominator: string; percent?: boolean; on?: string[] | null }
	| { kind: 'sum'; inputs: string[]; group_by?: string[] | null }
	| { kind: 'delta'; metric: string; window_secs: number; counter?: boolean }
	| { kind: 'average'; metric: string; window_secs: number; function?: WindowFunction };

export interface CalculatedMetric {
	id: number;
	name: string;
	/** What to cite in a rule or a query: `dumbmonit_calc_<name>`. */
	metric: string;
	description: string;
	unit: string;
	calculation: Calculation;
	/** The MetricsQL it stands for. */
	expression: string;
	created_at: string;
}

export interface CalculatedMetricPayload {
	name: string;
	description?: string;
	unit?: string;
	calculation: Calculation;
}

export interface PreviewSeries {
	labels: Record<string, string>;
	value: number;
	/** Condition previews only: the condition holds for this series now. */
	firing?: boolean;
}

export interface CalculatedPreview {
	expression: string;
	series: PreviewSeries[];
	total: number;
}

export type GuidedComparison = '>' | '>=' | '<' | '<=' | '==' | '!=';

/** A condition of the guided rule editor. */
export type GuidedCondition =
	| { type: 'threshold'; metric: string; operator: GuidedComparison; value: number; for_secs?: number }
	| { type: 'no_data'; metric: string; window_secs: number }
	| { type: 'changed'; metric: string; window_secs: number; min_changes?: number }
	| { type: 'count'; metric: string; operator: GuidedComparison; value: number; window_secs: number; min_count: number }
	| { type: 'all'; conditions: GuidedCondition[] }
	| { type: 'any'; conditions: GuidedCondition[] };

export interface GuidedPreview {
	query: string;
	operator: string;
	threshold: number;
	for_secs: number;
	/** The condition in one English sentence. */
	summary: string;
	series: PreviewSeries[];
	total: number;
	/** Series that breach now, before the hold duration. */
	firing: number;
}
