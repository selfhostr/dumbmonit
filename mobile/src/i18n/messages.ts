/**
 * `m`: the app's translated texts. Metro serves this file for the web code's
 * `#lib/paraglide/messages.js`, so web modules calling `m.api_hint_network()`
 * and the app's own screens share one lookup.
 *
 * The catalogs in ./generated are produced by `npm run messages`
 * (scripts/extract-messages.mjs): only the keys the app uses, taken from
 * web/messages/<locale>.json, plus the mobile-only keys of ./mobile/<locale>.json.
 */
import { format, pickLocale, type Entry, type Inputs } from './format';
import de from './generated/de.json';
import en from './generated/en.json';
import es from './generated/es.json';
import fr from './generated/fr.json';
import it from './generated/it.json';
import pt from './generated/pt.json';

type Catalog = Record<string, Entry>;

export const CATALOGS: Record<string, Catalog> = {
  en, fr, de, es, it, pt
} as unknown as Record<string, Catalog>;

export const LOCALES = Object.keys(CATALOGS);

export type Message = (inputs?: Inputs) => string;

let current = 'en';

function detect(): string {
  try {
    return pickLocale(Intl.DateTimeFormat().resolvedOptions().locale, LOCALES);
  } catch {
    return 'en';
  }
}

current = detect();

export function getLocale(): string {
  return current;
}

/** Forces a language (settings, tests). Screens re-render on their next update. */
export function setLocale(locale: string): void {
  current = LOCALES.includes(locale) ? locale : 'en';
}

export function translate(key: string, inputs: Inputs = {}, locale: string = current): string {
  const entry = CATALOGS[locale]?.[key] ?? CATALOGS.en[key];
  return entry === undefined ? key : format(entry, inputs, locale);
}

const cache = new Map<string, Message>();

export const m: Record<string, Message> = new Proxy({} as Record<string, Message>, {
  get(_target, key) {
    if (typeof key !== 'string') return undefined;
    let message = cache.get(key);
    if (!message) {
      message = (inputs?: Inputs) => translate(key, inputs ?? {});
      cache.set(key, message);
    }
    return message;
  }
});
