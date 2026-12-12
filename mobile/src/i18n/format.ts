/**
 * Message formatting for the inlang message format used by web/messages:
 * `"Hello {name}"`, or the plural form
 * `[{ declarations: ["input count", "local countPlural = count: plural"], selectors: ["countPlural"], match: { "countPlural=one": "…" } }]`.
 * Plural categories come from `Intl.PluralRules` (polyfilled for Hermes in `polyfill.ts`).
 */

export type Inputs = Record<string, unknown>;

interface Variant {
  declarations?: string[];
  selectors?: string[];
  match: Record<string, string>;
}

export type Entry = string | Variant[];

function fill(template: string, inputs: Inputs): string {
  return template.replace(/\{([A-Za-z0-9_]+)\}/g, (whole, name: string) => {
    const value = inputs[name];
    return value === undefined || value === null ? whole : String(value);
  });
}

/** `local countPlural = count: plural` -> { countPlural: 'count' }. */
function pluralBindings(declarations: string[] = []): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of declarations) {
    const match = /^local\s+(\w+)\s*=\s*(\w+)\s*:\s*plural/.exec(line.trim());
    if (match) out[match[1]] = match[2];
  }
  return out;
}

export function format(entry: Entry, inputs: Inputs, locale: string): string {
  if (typeof entry === 'string') return fill(entry, inputs);
  const variant = entry[0];
  if (!variant) return '';
  const bindings = pluralBindings(variant.declarations);
  const selectors = variant.selectors ?? [];
  const category: Record<string, string> = {};
  for (const selector of selectors) {
    const input = bindings[selector] ?? selector;
    const value = Number(inputs[input]);
    let rules: Intl.PluralRules | null = null;
    try {
      rules = new Intl.PluralRules(locale);
    } catch {
      rules = null;
    }
    category[selector] = rules && Number.isFinite(value) ? rules.select(value) : 'other';
    category[`=${selector}`] = String(value);
  }
  const keys = Object.keys(variant.match);
  // Exact numbers first (`count=1`), then categories, then the catch-all.
  for (const key of keys) {
    const parts = key.split(/\s+/);
    const ok = parts.every((part) => {
      if (part === '*') return true;
      const eq = part.indexOf('=');
      if (eq < 0) return false;
      const name = part.slice(0, eq);
      const want = part.slice(eq + 1);
      return category[name] === want || category[`=${name}`] === want;
    });
    if (ok) return fill(variant.match[key], inputs);
  }
  const fallback = keys.find((key) => key.split(/\s+/).every((p) => p.endsWith('=other') || p === '*'));
  return fallback ? fill(variant.match[fallback], inputs) : '';
}

/** Picks the catalog locale for a BCP 47 tag such as `fr-FR`, `zh-Hant-TW`, `pt-PT`. */
export function pickLocale(tag: string | undefined, available: readonly string[], fallback = 'en'): string {
  if (!tag) return fallback;
  const parts = tag.replace(/_/g, '-').split('-');
  const language = (parts[0] ?? '').toLowerCase();
  const rest = parts.slice(1).map((p) => p.toLowerCase());
  const has = (id: string) => available.includes(id);
  if (language === 'zh') {
    const traditional = rest.includes('hant') || rest.includes('tw') || rest.includes('hk') || rest.includes('mo');
    return has(traditional ? 'zh-Hant' : 'zh-Hans') ? (traditional ? 'zh-Hant' : 'zh-Hans') : fallback;
  }
  if (language === 'pt') return rest.includes('br') && has('pt-BR') ? 'pt-BR' : has('pt') ? 'pt' : fallback;
  if (language === 'nb' || language === 'nn') return fallback;
  return has(language) ? language : fallback;
}

export const RTL_LOCALES = ['ar'];
