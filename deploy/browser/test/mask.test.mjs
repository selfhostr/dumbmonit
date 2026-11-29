// Masquage des secrets et URL rapportées, sans navigateur.
import test from 'node:test';
import assert from 'node:assert/strict';
import { bareUrl, makeMasker, secretForms } from '../src/run.mjs';

const SECRET = `p@ss w'rd!(x)~&<"é>`;

test('le secret est masqué sous toutes ses formes', () => {
  const mask = makeMasker([
    { action: 'fill', selector: '#p', value: SECRET, secret: true },
    { action: 'fill', selector: '#u', value: 'alice' },
  ]);
  const forms = [
    SECRET,
    encodeURIComponent(SECRET),
    encodeURIComponent(SECRET).replace(/%20/g, '+'),
    new URLSearchParams({ p: SECRET }).toString().slice(2),
    encodeURIComponent(SECRET).replace(/%[0-9A-F]{2}/g, (m) => m.toLowerCase()),
    'p@ss w&#39;rd!(x)~&amp;&lt;&quot;é&gt;',
    'p@ss w&#x27;rd!(x)~&amp;&lt;&quot;é&gt;',
  ];
  for (const f of forms) assert.equal(mask(`before ${f} after`), 'before *** after', f);
  // La forme formulaire encode !'()~ et met + pour l'espace.
  assert.ok([...secretForms(SECRET)].some((f) => f.includes('+') && f.includes('%21') && f.includes('%7E')));
  assert.equal(mask('alice'), 'alice');
});

test('bareUrl : ni requête, ni fragment, ni identifiants', () => {
  assert.equal(bareUrl('https://u:p@app.test:8443/home?token=abc#x'), 'https://app.test:8443/home');
  assert.equal(bareUrl('http://app.test/a/b?c=d'), 'http://app.test/a/b');
  assert.equal(bareUrl('about:blank'), 'about:blank');
  assert.equal(bareUrl('data:text/html,<p>secret</p>'), 'data:');
  assert.equal(bareUrl('not a url?x=1'), 'not a url');
});
