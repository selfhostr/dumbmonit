/** Words for what is wrong with a guided condition row (`guided.ts` names the problem). */
import { m } from '#lib/paraglide/messages.js';
import type { GuidedProblem } from './guided';

/** `row` is the line of the rule; `sub`, the condition inside it when the line is a group ("2.1"). */
export function problemText(problem: GuidedProblem, row: number, sub?: number): string {
	const number = sub === undefined ? String(row + 1) : `${row + 1}.${sub + 1}`;
	switch (problem) {
		case 'empty':
			return m.alerts_guided_error_empty();
		case 'metric':
			return m.alerts_guided_error_metric({ number });
		case 'value':
			return m.alerts_guided_error_value({ number });
		case 'window':
			return m.alerts_guided_error_window({ number });
		case 'hold':
			return m.alerts_guided_error_hold({ number });
		case 'times':
			return m.alerts_guided_error_times({ number });
	}
}
