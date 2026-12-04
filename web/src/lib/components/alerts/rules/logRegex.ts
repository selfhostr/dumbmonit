/**
 * A log-pattern rule keeps one LogsQL filter. The rule editor shows the
 * regular expression on the message apart from the rest of the filter: it is
 * stored at the end of the query as `_msg:~"…"`, the LogsQL regexp filter, and
 * split back out when the rule is opened again. Pure helpers, no DOM.
 */

/** A trailing `_msg:~"…"`, with the escapes of a LogsQL quoted string. */
const TAIL = /\s*_msg:~"((?:[^"\\]|\\.)*)"\s*$/;

/** The filter and the message regex of a stored query. */
export function splitRegex(query: string): { filter: string; regex: string } {
	const found = TAIL.exec(query);
	if (!found) return { filter: query.trim(), regex: '' };
	const regex = found[1].replace(/\\(.)/g, '$1');
	return { filter: query.slice(0, found.index).trim(), regex };
}

/** The query to store: the filter, then the regex as a quoted LogsQL regexp filter. */
export function joinRegex(filter: string, regex: string): string {
	const pattern = regex.trim();
	if (!pattern) return filter.trim();
	const quoted = pattern.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
	return `${filter.trim()} _msg:~"${quoted}"`.trim();
}

/** True when the browser cannot read the expression (RE2, which LogsQL uses, is close enough). */
export function badRegex(regex: string): boolean {
	if (!regex.trim()) return false;
	try {
		new RegExp(regex);
		return false;
	} catch {
		return true;
	}
}

/** The dedup keys a log-pattern rule can group by, as the server names them. */
export const GROUP_KEYS = ['none', 'host', 'origin', 'trap_oid', 'message'] as const;
export type LogGroupBy = (typeof GROUP_KEYS)[number];
