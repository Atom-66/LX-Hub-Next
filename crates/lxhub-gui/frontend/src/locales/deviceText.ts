import { devicePolish } from "./devicePl.ts";
import { translate, type Language } from "./language.ts";

// Match only known messages from the worker. Captured paths, model names and
// diagnostic details are inserted verbatim into the translated template.
const patterns = Object.keys(devicePolish).filter(key => key.includes("{")).map(key => {
  const pattern = key.split(/(\{\w+\})/).map(part =>
    part.startsWith("{")
      ? `(?<${part.slice(1, -1)}>.+?)`
      : part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"),
  ).join("");
  return { key, regex: new RegExp(`^${pattern}$`, "s") };
});

export function deviceText(language: Language, text: string): string {
  if (language === "en") return text;
  if (Object.prototype.hasOwnProperty.call(devicePolish, text)) return devicePolish[text];
  for (const { key, regex } of patterns) {
    const groups = regex.exec(text)?.groups;
    if (groups) {
      // Worker messages can wrap another known error or status label.
      if (groups.error) groups.error = deviceText(language, groups.error);
      if (groups.message) groups.message = deviceText(language, groups.message);
      if (groups.battery) groups.battery = deviceText(language, groups.battery);
      if (groups.connection) groups.connection = deviceText(language, groups.connection);
      return translate(devicePolish, key, groups);
    }
  }
  return text;
}
