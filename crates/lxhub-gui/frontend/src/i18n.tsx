import { createContext, useContext, useEffect, useState, type ReactNode } from "react";

import type { Message } from "./locales/en";
import { deviceText } from "./locales/deviceText";
import { readLanguage, saveLanguage, translate, type Language } from "./locales/language";
import { polish } from "./locales/pl";

type Fields<S extends string> = S extends `${string}{${infer Name}}${infer Rest}`
  ? Name | Fields<Rest>
  : never;
type Translate = <K extends Message>(key: K, ...args: [Fields<K>] extends [never]
  ? [] : [Record<Fields<K>, string | number>]) => string;

interface LanguageContextValue {
  language: Language;
  setLanguage: (language: Language) => void;
  t: Translate;
  profileName: (name: string) => string;
  deviceName: (name: string) => string;
  deviceText: (text: string) => string;
}

const LanguageContext = createContext<LanguageContextValue | null>(null);

export function LanguageProvider({ children }: { children: ReactNode }) {
  const [language, updateLanguage] = useState(() => readLanguage(window.localStorage));
  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);

  const setLanguage = (next: Language) => {
    saveLanguage(window.localStorage, next);
    updateLanguage(next);
  };
  const t: Translate = (key, ...[values]) => translate(language === "pl" ? polish : {}, key, values);
  const displayText = (text: string) => deviceText(language, text);
  const profileName = (name: string) => /^Profile \d+$/.test(name) ? displayText(name) : name;
  const deviceName = (name: string) =>
    ["Unknown device", "Unknown audio device", "Unknown keyboard"].includes(name) ? displayText(name) : name;
  return (
    <LanguageContext.Provider value={{ language, setLanguage, t, deviceText: displayText, profileName, deviceName }}>
      {children}
    </LanguageContext.Provider>
  );
}

export function useLanguage() {
  const context = useContext(LanguageContext);
  if (!context) throw new Error("useLanguage requires LanguageProvider");
  return context;
}
