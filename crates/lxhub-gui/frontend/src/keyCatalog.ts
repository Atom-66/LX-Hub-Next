import type { KeyToken } from "./types";

export type KeyGroupId =
  | "alnum"
  | "numpad"
  | "modifiers"
  | "function"
  | "navigation"
  | "punctuation"
  | "media";

export interface CatalogKey {
  /** Token sent to the backend: a serde `Key` name or `{ raw: usage }`. */
  token: KeyToken;
  /** Canonical display label shared with the Rust action labels. */
  label: string;
  group: KeyGroupId;
  /** Extra lowercase search aliases (e.g. "keypad", "k1"). */
  aliases?: string[];
  /** Media entries bind through `assign_action` instead of `assign_keybind`. */
  action?: string;
}

export const KEY_GROUPS: KeyGroupId[] = [
  "alnum",
  "numpad",
  "modifiers",
  "function",
  "navigation",
  "punctuation",
  "media",
];

const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("");
const DIGITS = "0123456789".split("");

const NUMPAD_USAGES: Record<string, number> = {
  "Numpad 0": 0x62,
  "Numpad 1": 0x59,
  "Numpad 2": 0x5a,
  "Numpad 3": 0x5b,
  "Numpad 4": 0x5c,
  "Numpad 5": 0x5d,
  "Numpad 6": 0x5e,
  "Numpad 7": 0x5f,
  "Numpad 8": 0x60,
  "Numpad 9": 0x61,
  "Numpad +": 0x57,
  "Numpad -": 0x56,
  "Numpad *": 0x55,
  "Numpad /": 0x54,
  "Numpad Enter": 0x58,
  "Numpad .": 0x63,
  "Numpad =": 0x67,
  "Num Lock": 0x53,
};

const NUMPAD_ALIASES: Record<string, string[]> = {
  "Numpad 0": ["keypad 0", "kp 0", "kp0"],
  "Numpad 1": ["keypad 1", "kp 1", "kp1"],
  "Numpad 2": ["keypad 2", "kp 2", "kp2"],
  "Numpad 3": ["keypad 3", "kp 3", "kp3"],
  "Numpad 4": ["keypad 4", "kp 4", "kp4"],
  "Numpad 5": ["keypad 5", "kp 5", "kp5"],
  "Numpad 6": ["keypad 6", "kp 6", "kp6"],
  "Numpad 7": ["keypad 7", "kp 7", "kp7"],
  "Numpad 8": ["keypad 8", "kp 8", "kp8"],
  "Numpad 9": ["keypad 9", "kp 9", "kp9"],
  "Numpad +": ["keypad add", "keypad plus", "kp add", "kp plus"],
  "Numpad -": ["keypad subtract", "keypad minus", "kp subtract", "kp minus"],
  "Numpad *": ["keypad multiply", "keypad star", "kp multiply"],
  "Numpad /": ["keypad divide", "kp divide", "kp slash"],
  "Numpad Enter": ["keypad enter", "kp enter"],
  "Numpad .": ["keypad decimal", "keypad comma", "kp decimal", "kp period"],
  "Numpad =": ["keypad equals", "kp equal"],
  "Num Lock": ["numlock", "keypad lock"],
};

const PUNCTUATION: Array<[string, number, string[]]> = [
  ["-", 0x2d, ["minus", "dash"]],
  ["=", 0x2e, ["equal", "equals"]],
  ["[", 0x2f, ["left bracket", "open bracket"]],
  ["]", 0x30, ["right bracket", "close bracket"]],
  ["\\", 0x31, ["backslash"]],
  [";", 0x33, ["semicolon"]],
  ["'", 0x34, ["quote", "apostrophe"]],
  [",", 0x36, ["comma"]],
  [".", 0x37, ["period", "dot"]],
  ["/", 0x38, ["slash"]],
  ["`", 0x35, ["backtick", "grave"]],
];

const NAVIGATION: Array<[string, string, string[]?]> = [
  ["Enter", "enter", ["return"]],
  ["Space", "space", ["spacebar"]],
  ["Tab", "tab"],
  ["Esc", "escape", ["escape"]],
  ["Backspace", "backspace"],
  ["Delete", "delete", ["del"]],
  ["Insert", "insert", ["ins"]],
  ["Home", "home"],
  ["End", "end"],
  ["Page Up", "page_up", ["pgup"]],
  ["Page Down", "page_down", ["pgdn"]],
  ["↑", "arrow_up", ["up", "arrow up"]],
  ["↓", "arrow_down", ["down", "arrow down"]],
  ["←", "arrow_left", ["left", "arrow left"]],
  ["→", "arrow_right", ["right", "arrow right"]],
  ["Caps Lock", "caps_lock", ["capslock"]],
];

const MODIFIERS: Array<[string, string, string[]]> = [
  ["Left Ctrl", "left_ctrl", ["l-ctrl", "lctrl", "control"]],
  ["Right Ctrl", "right_ctrl", ["r-ctrl", "rctrl"]],
  ["Left Shift", "left_shift", ["l-shift", "lshift"]],
  ["Right Shift", "right_shift", ["r-shift", "rshift"]],
  ["Left Alt", "left_alt", ["l-alt", "lalt", "option"]],
  ["Right Alt", "right_alt", ["r-alt", "ralt", "altgr"]],
  ["Left Super", "left_gui", ["meta", "win", "left meta"]],
  ["Right Super", "right_gui", ["meta", "win", "right meta"]],
];

export const KEY_CATALOG: CatalogKey[] = [
  ...LETTERS.map((letter): CatalogKey => ({
    token: letter.toLowerCase(),
    label: letter,
    group: "alnum",
    aliases: [`letter ${letter.toLowerCase()}`],
  })),
  ...DIGITS.map((digit): CatalogKey => ({
    token: `num${digit}`,
    label: digit,
    group: "alnum",
    aliases: [`digit ${digit}`],
  })),
  ...Object.entries(NUMPAD_USAGES).map(([label, usage]): CatalogKey => ({
    token: { raw: usage },
    label,
    group: "numpad",
    aliases: NUMPAD_ALIASES[label] ?? ["keypad", "numpad"],
  })),
  ...MODIFIERS.map(([label, token, aliases]): CatalogKey => ({
    token,
    label,
    group: "modifiers",
    aliases,
  })),
  ...Array.from({ length: 24 }, (_, index) => index + 1).map((number): CatalogKey => ({
    token: `f${number}`,
    label: `F${number}`,
    group: "function",
  })),
  ...NAVIGATION.map(([label, token, aliases]): CatalogKey => ({
    token,
    label,
    group: "navigation",
    aliases,
  })),
  ...PUNCTUATION.map(([label, usage, aliases]): CatalogKey => ({
    token: { raw: usage },
    label,
    group: "punctuation",
    aliases,
  })),
  { token: "print_screen", label: "Print Screen", group: "media", aliases: ["prtsc"] },
  { token: "pause", label: "Pause", group: "media", aliases: ["break"] },
  { token: "scroll_lock", label: "Scroll Lock", group: "media", aliases: ["scrolllock"] },
  { token: "media.volume_up", label: "Volume Up", group: "media", action: "media.volume_up" },
  {
    token: "media.volume_down",
    label: "Volume Down",
    group: "media",
    action: "media.volume_down",
  },
  { token: "media.mute", label: "Mute", group: "media", action: "media.mute" },
  {
    token: "media.play_pause",
    label: "Play / Pause",
    group: "media",
    action: "media.play_pause",
  },
  { token: "media.next", label: "Next Track", group: "media", action: "media.next" },
  {
    token: "media.previous",
    label: "Previous Track",
    group: "media",
    action: "media.previous",
  },
];

const LABELS = new Map<string, string>();
for (const entry of KEY_CATALOG) {
  LABELS.set(tokenKey(entry.token), entry.label);
}

/** Stable lookup key for string and raw HID key tokens. */
export function tokenKey(token: KeyToken): string {
  return typeof token === "string" ? token : `raw:${token.raw}`;
}

/**
 * Non-modifier DOM `KeyboardEvent.code` values that map to named `Key`
 * variants. Modifier codes are intentionally absent so a bare Ctrl/Shift press
 * never commits a binding on its own.
 */
const NAMED_CODES: Record<string, string> = {
  Space: "space",
  Enter: "enter",
  Backspace: "backspace",
  Escape: "escape",
  Tab: "tab",
  CapsLock: "caps_lock",
  ArrowUp: "arrow_up",
  ArrowDown: "arrow_down",
  ArrowLeft: "arrow_left",
  ArrowRight: "arrow_right",
  Home: "home",
  End: "end",
  PageUp: "page_up",
  PageDown: "page_down",
  Insert: "insert",
  Delete: "delete",
  PrintScreen: "print_screen",
  ScrollLock: "scroll_lock",
  Pause: "pause",
};

/**
 * Numpad and punctuation codes are sent as raw HID usage codes so they stay
 * distinct from top-row digits, plain Enter and other named keys.
 */
const RAW_HID_CODES: Record<string, number> = {
  Numpad0: 0x62,
  Numpad1: 0x59,
  Numpad2: 0x5a,
  Numpad3: 0x5b,
  Numpad4: 0x5c,
  Numpad5: 0x5d,
  Numpad6: 0x5e,
  Numpad7: 0x5f,
  Numpad8: 0x60,
  Numpad9: 0x61,
  NumpadAdd: 0x57,
  NumpadSubtract: 0x56,
  NumpadMultiply: 0x55,
  NumpadDivide: 0x54,
  NumpadEnter: 0x58,
  NumpadDecimal: 0x63,
  NumpadEqual: 0x67,
  NumLock: 0x53,
  Minus: 0x2d,
  Equal: 0x2e,
  BracketLeft: 0x2f,
  BracketRight: 0x30,
  Backslash: 0x31,
  Semicolon: 0x33,
  Quote: 0x34,
  Comma: 0x36,
  Period: 0x37,
  Slash: 0x38,
  Backquote: 0x35,
};

/**
 * Translates a DOM key `code` into a serde `Key` token (e.g. `"KeyA"` -> `"a"`,
 * `"ArrowUp"` -> `"arrow_up"`, `"Numpad1"` -> `{ raw: 0x59 }`). Returns `null`
 * for modifier-only or unmapped keys.
 */
export function keyTokenForCode(code: string): KeyToken | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code[3].toLowerCase();
  }
  if (/^Digit[0-9]$/.test(code)) {
    return `num${code[5]}`;
  }
  const fn = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code);
  if (fn) {
    return `f${fn[1]}`;
  }
  if (code in RAW_HID_CODES) {
    return { raw: RAW_HID_CODES[code] };
  }
  return NAMED_CODES[code] ?? null;
}

/** Compares two key tokens regardless of separator/object identity. */
export function tokensEqual(a: KeyToken | null | undefined, b: KeyToken | null | undefined): boolean {
  if (a == null || b == null) return false;
  return tokenKey(a) === tokenKey(b);
}

/** Human label for any key token, falling back to readable forms. */
export function keyTokenLabel(token: KeyToken): string {
  const known = LABELS.get(tokenKey(token));
  if (known) return known;
  if (typeof token !== "string") return `HID 0x${token.raw.toString(16).padStart(2, "0")}`;
  return token
    .split("_")
    .map((part) => (part.length <= 2 ? part.toUpperCase() : part[0].toUpperCase() + part.slice(1)))
    .join(" ");
}

/** Search predicate over label, aliases and group. */
export function keyMatchesQuery(entry: CatalogKey, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  const haystack = [entry.label, entry.group, ...(entry.aliases ?? [])]
    .join(" ")
    .toLowerCase();
  return needle.split(/\s+/).every((word) => haystack.includes(word));
}
