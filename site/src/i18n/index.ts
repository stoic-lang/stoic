import { en, type Strings } from './en';

// Only English today. Add a locale by adding a file with the same shape and
// listing it here and in astro.config.mjs's i18n.locales.
export const locales = { en } as const satisfies Record<string, Strings>;
export type Locale = keyof typeof locales;
export const defaultLocale: Locale = 'en';

export function strings(locale: string | undefined): Strings {
  return locales[(locale as Locale) ?? defaultLocale] ?? locales[defaultLocale];
}

export const formatNumber = (n: number, locale: Locale = defaultLocale) => new Intl.NumberFormat(locale).format(n);
