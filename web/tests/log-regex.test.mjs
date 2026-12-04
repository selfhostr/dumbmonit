import { test } from 'node:test';
import assert from 'node:assert/strict';
import { badRegex, joinRegex, splitRegex } from '../src/lib/components/alerts/rules/logRegex.ts';

test('a message regex round-trips through the stored query', () => {
	const query = joinRegex('service:=syslog', 'Failed password for (invalid user )?\\w+ from "x"');
	assert.equal(query, 'service:=syslog _msg:~"Failed password for (invalid user )?\\\\w+ from \\"x\\""');
	assert.deepEqual(splitRegex(query), {
		filter: 'service:=syslog',
		regex: 'Failed password for (invalid user )?\\w+ from "x"'
	});
});

test('a query without regex keeps its filter, and a regex alone is a whole query', () => {
	assert.deepEqual(splitRegex('service:=trap level:warn'), { filter: 'service:=trap level:warn', regex: '' });
	assert.equal(joinRegex('  service:=trap ', '   '), 'service:=trap');
	assert.equal(joinRegex('', 'link ?down'), '_msg:~"link ?down"');
	assert.deepEqual(splitRegex('_msg:~"link ?down"'), { filter: '', regex: 'link ?down' });
});

test('an unreadable expression is flagged', () => {
	assert.equal(badRegex('(unclosed'), true);
	assert.equal(badRegex('ok|fine'), false);
	assert.equal(badRegex(''), false);
});
