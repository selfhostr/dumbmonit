/** Words for what is wrong with a guided condition row (`guided.ts` names the problem). */
import { m } from '#lib/paraglide/messages.js';
import type { GuidedProblem } from './guided';

export function problemText(problem: GuidedProblem, row: number): string {
	const number = row + 1;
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
