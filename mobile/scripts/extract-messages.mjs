// Builds src/i18n/generated/<locale>.json: only the keys the app uses.
//  - keys used in app/ and src/ as `m.<key>(`, plus KEEP_PREFIXES (keys the web API modules use);
//  - texts from web/messages/<locale>.json (web keys, localized in every web language);
//  - `mobile_*` texts from src/i18n/mobile/<locale>.json, English when a language has none.
// Fails when a used key does not exist in English. Plain Node, no dependency.
import { readFileSync, readdirSync, writeFileSync, mkdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const webMessages = resolve(root, '../web/messages');
const mobileMessages = join(root, 'src/i18n/mobile');
const out = join(root, 'src/i18n/generated');
const KEEP_PREFIXES = ['api_hint_', 'api_error_'];
const LOCALES = ['en', 'fr', 'de', 'es', 'it', 'pt', 'pt-BR', 'ru', 'zh-Hans', 'zh-Hant', 'ja', 'ko', 'nl', 'pl', 'tr', 'ar', 'uk'];

function walk(dir, files = []) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, files);
    else if (/\.(ts|tsx)$/.test(name)) files.push(path);
  }
  return files;
}

const used = new Set();
for (const dir of [join(root, 'app'), join(root, 'src')]) {
  for (const file of walk(dir)) {
    const text = readFileSync(file, 'utf8');
    for (const match of text.matchAll(/\bm\.([A-Za-z0-9_]+)\(/g)) used.add(match[1]);
  }
}

const readJson = (path) => {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch {
    return {};
  }
};

const webEn = readJson(join(webMessages, 'en.json'));
const mobileEn = readJson(join(mobileMessages, 'en.json'));
const keysFor = (web) => {
  const keys = new Set(used);
  for (const key of Object.keys(web)) if (KEEP_PREFIXES.some((p) => key.startsWith(p))) keys.add(key);
  return keys;
};
const wanted = keysFor(webEn);

const missing = [...wanted].filter((key) => !(key in webEn) && !(key in mobileEn));
if (missing.length) {
  console.error(`Missing in English: ${missing.join(', ')}`);
  process.exit(1);
}

mkdirSync(out, { recursive: true });
for (const locale of LOCALES) {
  const web = readJson(join(webMessages, `${locale}.json`));
  const mobile = readJson(join(mobileMessages, `${locale}.json`));
  const table = {};
  for (const key of [...wanted].sort()) {
    table[key] = mobile[key] ?? web[key] ?? mobileEn[key] ?? webEn[key];
  }
  writeFileSync(join(out, `${locale}.json`), JSON.stringify(table, null, 1) + '\n');
}
console.log(`${wanted.size} keys, ${LOCALES.length} locales`);
