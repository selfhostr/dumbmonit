import { m } from '#lib/paraglide/messages.js';

/** The name of a step action; an action this build does not know is shown as it is. */
export function actionLabel(action: string): string {
	switch (action) {
		case 'goto':
			return m.browser_action_goto();
		case 'click':
			return m.browser_action_click();
		case 'fill':
			return m.browser_action_fill();
		case 'press':
			return m.browser_action_press();
		case 'select':
			return m.browser_action_select();
		case 'wait_for':
			return m.browser_action_wait_for();
		case 'assert_text':
			return m.browser_action_assert_text();
		case 'assert_url':
			return m.browser_action_assert_url();
		case 'sleep':
			return m.browser_action_sleep();
		default:
			return action;
	}
}

/** Why a run failed, in a few words; a kind this build does not know is shown as it is. */
export function errorKindLabel(kind: string): string {
	switch (kind) {
		case 'assertion':
			return m.browser_error_assertion();
		case 'navigation':
			return m.browser_error_navigation();
		case 'timeout':
			return m.browser_error_timeout();
		case 'blocked':
			return m.browser_error_blocked();
		case 'config':
			return m.browser_error_config();
		case 'unreachable':
			return m.browser_error_unreachable();
		case 'error':
			return m.browser_error_error();
		default:
			return kind;
	}
}
