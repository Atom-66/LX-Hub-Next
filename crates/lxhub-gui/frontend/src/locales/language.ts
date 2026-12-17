export type Language = "en" | "pl";

const preferenceKey = "lxhub.language";

export function readLanguage(storage: Pick<Storage, "getItem">): Language {
  return storage.getItem(preferenceKey) === "pl" ? "pl" : "en";
}

export function saveLanguage(storage: Pick<Storage, "setItem">, language: Language) {
  storage.setItem(preferenceKey, language);
}

// English source phrases double as readable keys and as the fallback.
export function translate(
  catalog: Readonly<Partial<Record<string, string>>>,
  key: string,
  values: Record<string, string | number> = {},
): string {
  const template = Object.prototype.hasOwnProperty.call(catalog, key) ? catalog[key] : key;
  return (template ?? key).replace(/\{(\w+)\}/g, (token, name: string) =>
    String(values[name] ?? token),
  );
}
