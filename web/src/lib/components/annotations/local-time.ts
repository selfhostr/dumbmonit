/** `datetime-local` values of the change-marker form, in the browser's zone. */
import { pad2 } from '#lib/format.js';

/** `<input type="datetime-local">` value for a date, in the browser's zone. */
export function toLocalInput(date: Date): string {
	return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}T${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
}

/** The instant a `datetime-local` value means in the browser's zone, as RFC 3339 UTC; null when unreadable. */
export function fromLocalInput(value: string): string | null {
	if (!value) return null;
	const date = new Date(value);
	return Number.isNaN(date.getTime()) ? null : date.toISOString();
}
