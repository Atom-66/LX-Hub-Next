import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Keyboard, Layers, Mouse, Search, X } from "lucide-react";

import { api } from "../api";
import { MouseSvg } from "../components/MouseSvg";
import {
  Button,
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Page,
  SectionTitle,
  Segmented,
  Stage,
  type SegmentedOption,
} from "../components/ui";
import {
  KEY_CATALOG,
  KEY_GROUPS,
  keyMatchesQuery,
  tokenKey,
  tokensEqual,
  type CatalogKey,
  type KeyGroupId,
} from "../keyCatalog";
import {
  formatShortcutLabel,
  keyTokenForCode,
  layerIndex,
  MODIFIER_TOGGLES,
  modifiersFromEvent,
  noModifiers,
} from "../keys";
import type { Message } from "../locales/en";
import { useManualSave } from "../manualSave";
import { useApp } from "../store";
import type { ActionOptionView, KeyModifiers, KeyToken, Layer } from "../types";

/** Buckets picker options by category, preserving backend order. */
function groupActions(actions: ActionOptionView[]): Array<[string, ActionOptionView[]]> {
  const groups = new Map<string, ActionOptionView[]>();
  for (const option of actions) {
    const bucket = groups.get(option.category);
    if (bucket) {
      bucket.push(option);
    } else {
      groups.set(option.category, [option]);
    }
  }
  return Array.from(groups.entries());
}

const GROUP_TITLES = {
  alnum: "Alphanumeric",
  numpad: "Numpad",
  modifiers: "Modifiers",
  function: "Function keys",
  navigation: "Navigation & editing",
  punctuation: "Punctuation",
  media: "Media & system",
} as const satisfies Record<KeyGroupId, Message>;

function modifiersEqual(a: KeyModifiers, b: KeyModifiers): boolean {
  return a.ctrl === b.ctrl && a.shift === b.shift && a.alt === b.alt && a.gui === b.gui;
}

export function AssignmentsPage() {
  const { deviceText, t } = useLanguage();
  const LAYER_OPTIONS: Array<SegmentedOption<Layer>> = [
    { value: "primary", label: t("Primary") },
    { value: "gshift", label: "G-Shift" },
  ];
  const { state, dispatch, callOk } = useApp();
  const { device, selectedButton, layer } = state;
  const [recording, setRecording] = useState(false);
  const [query, setQuery] = useState("");
  const [group, setGroup] = useState<"all" | KeyGroupId>("all");
  const [modifiers, setModifiers] = useState<KeyModifiers>(noModifiers);
  const [pending, setPending] = useState<
    Record<
      string,
      | { kind: "action"; token: string }
      | { kind: "keybind"; key: KeyToken; modifiers: KeyModifiers }
    >
  >({});

  // A device without G-Shift only ever edits the primary layer.
  const activeLayer: Layer = device && device.hasGshift ? layer : "primary";
  const activeLayerIndex = layerIndex(activeLayer);
  const pendingKey = (button: number, layerIndexValue: number) =>
    `${layerIndexValue}:${button}`;

  const layerButtons =
    device && device.connected
      ? activeLayer === "gshift"
        ? device.gshiftButtons
        : device.buttons
      : [];
  const selected =
    layerButtons.find((entry) => entry.button === selectedButton) ?? layerButtons[0];
  const pendingSelected = pending[pendingKey(selectedButton, activeLayerIndex)];
  const selectedKeyboard =
    pendingSelected?.kind === "keybind"
      ? { key: pendingSelected.key, modifiers: pendingSelected.modifiers }
      : selected?.keyboard ?? null;
  const selectedActionToken =
    pendingSelected?.kind === "action"
      ? pendingSelected.token
      : selected?.action ?? "disabled";
  const bindingSignature = selectedKeyboard
    ? `${tokenKey(selectedKeyboard.key)}|${selectedKeyboard.modifiers.ctrl ? 1 : 0}${selectedKeyboard.modifiers.shift ? 1 : 0}${selectedKeyboard.modifiers.alt ? 1 : 0}${selectedKeyboard.modifiers.gui ? 1 : 0}`
    : "none";

  // Reflect the selected button's stored shortcut in the modifier toggles.
  useEffect(() => {
    if (selectedKeyboard) {
      setModifiers({ ...selectedKeyboard.modifiers });
    } else {
      setModifiers(noModifiers());
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedButton, activeLayerIndex, bindingSignature]);

  useEffect(() => {
    if (!recording) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.code === "Escape") {
        setRecording(false);
        return;
      }
      const key = keyTokenForCode(event.code);
      if (!key) {
        return;
      }
      const captured = modifiersFromEvent(event);
      setRecording(false);
      setPending((current) => ({
        ...current,
        [pendingKey(selectedButton, activeLayerIndex)]: {
          kind: "keybind",
          key,
          modifiers: captured,
        },
      }));
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recording, selectedButton, activeLayerIndex]);

  const dirty = Object.keys(pending).length > 0;
  const discard = () => setPending({});
  const save = async (): Promise<boolean> => {
    let remaining = { ...pending };
    for (const [key, binding] of Object.entries(pending)) {
      const [layerNumber, button] = key.split(":").map(Number);
      const ok =
        binding.kind === "action"
          ? await callOk(api.assignAction(button, layerNumber, binding.token))
          : await callOk(
              api.assignKeybind(
                button,
                layerNumber,
                binding.key,
                binding.modifiers,
              ),
            );
      if (!ok) {
        setPending(remaining);
        return false;
      }
      delete remaining[key];
    }
    setPending({});
    return true;
  };
  useManualSave("assignments", { dirty, save, discard, canSave: dirty });

  if (!device || !device.connected) {
    const empty = <EmptyState
      icon={<Mouse size={22} />}
      title={t("No mouse connected")}
      hint={t("Connect a mouse to view its physical buttons and remap them.")}
    />;
    return (
      <Page>
        <Stage>
          {import.meta.env.DEV
            ? <MouseSvg offlinePlaceholder={empty} spots={[]} buttons={[]} selected={0} onSelect={() => {}} className="h-full w-full" />
            : empty}
        </Stage>
      </Page>
    );
  }

  const pendingActionLabel = (binding: (typeof pending)[string] | undefined) => {
    if (!binding) return null;
    if (binding.kind === "keybind") {
      return formatShortcutLabel(binding.modifiers, binding.key);
    }
    const option = device.actions.find((entry) => entry.token === binding.token);
    if (option) return deviceText(option.label);
    return binding.token === "disabled" ? t("Unassigned") : binding.token;
  };
  const selectedAction = selectedActionToken;
  const groups = groupActions(device.actions);
  const assign = (token: string) => {
    setPending((current) => ({
      ...current,
      [pendingKey(selectedButton, activeLayerIndex)]: { kind: "action", token },
    }));
  };

  const filtered = KEY_CATALOG.filter(
    (entry) =>
      (group === "all" || entry.group === group) && keyMatchesQuery(entry, query),
  );
  const visibleGroups = KEY_GROUPS.filter((id) =>
    filtered.some((entry) => entry.group === id),
  );

  const bindEntry = (entry: CatalogKey) => {
    if (entry.action) {
      assign(entry.action);
      return;
    }
    setPending((current) => ({
      ...current,
      [pendingKey(selectedButton, activeLayerIndex)]: {
        kind: "keybind",
        key: entry.token,
        modifiers,
      },
    }));
  };

  const bindingLabel = selectedKeyboard
    ? formatShortcutLabel(selectedKeyboard.modifiers, selectedKeyboard.key)
    : pendingActionLabel(
        pendingSelected?.kind === "action" ? pendingSelected : undefined,
      ) ?? deviceText(selectedAction);

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Mouse size={18} />}
          title={t("Assignments")}
          subtitle={t("Select a physical button, then choose the action it fires.")}
        />

        {device.hasGshift ? (
          <Card>
            <SectionTitle icon={<Layers size={16} />} title={t("Layer")} />
            <Segmented<Layer>
              value={activeLayer}
              options={LAYER_OPTIONS}
              onChange={(value) => dispatch({ type: "layer", payload: value })}
            />
            <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
              {activeLayer === "gshift"
                ? t("G-Shift bindings fire while the G-Shift button is held.")
                : t("Primary bindings apply during normal use.")}
            </p>
          </Card>
        ) : null}

        <Card>
          <SectionTitle icon={<Mouse size={16} />} title={t("Buttons")} />
          <div className="flex flex-col gap-1.5">
            {layerButtons.map((button) => {
              const active = button.button === selectedButton;
              return (
                <button
                  key={button.button}
                  type="button"
                  onClick={() => dispatch({ type: "selectButton", payload: button.button })}
                  className={cn(
                    "flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-left text-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
                    active
                      ? "border-accent/60 bg-accent/10"
                      : "border-line bg-panel/50 hover:border-lineStrong",
                  )}
                >
                  <span className={cn("font-medium", active ? "text-accent" : "text-ink")}>
                    {deviceText(button.label)}
                  </span>
                  <span className="truncate font-mono text-[11px] text-inkMuted">
                    {pendingActionLabel(pending[pendingKey(button.button, activeLayerIndex)]) ??
                      deviceText(button.action)}
                  </span>
                </button>
              );
            })}
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Layers size={16} />}
            title={selected ? t("Action for {button}", { button: deviceText(selected.label) }) : t("Button action")}
            subtitle={t("Tap an action to bind it instantly.")}
          />
          <div className="flex flex-col gap-3">
            {groups.map(([category, options]) => (
              <div key={category}>
                <div className="mb-1.5 text-[10px] font-semibold uppercase tracking-[0.18em] text-inkFaint">
                  {deviceText(category)}
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {options.map((option) => (
                    <button
                      key={option.token}
                      type="button"
                      title={deviceText(option.label)}
                      onClick={() => assign(option.token)}
                      className="truncate rounded-lg border border-line bg-panel/50 px-2.5 py-1.5 text-left text-xs font-medium text-inkMuted transition-colors hover:border-accent/60 hover:bg-accent/10 hover:text-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
                    >
                      {deviceText(option.label)}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Keyboard size={16} />}
            title={t("Keyboard shortcut")}
            subtitle={t("Choose a key to bind instantly — no recording required.")}
          />
          <div className="flex flex-col gap-3">
            <div
              data-testid="current-binding"
              className="rounded-xl border border-line bg-panel/60 px-3 py-2"
            >
              <div className="text-[10px] font-semibold uppercase tracking-[0.18em] text-inkFaint">
                {t("Current binding")}
              </div>
              <div className="mt-1 flex items-center justify-between gap-2">
                <span
                  data-testid="current-binding-label"
                  className={cn(
                    "min-w-0 break-words font-mono text-xs font-semibold",
                    selectedKeyboard ? "text-accent" : "text-inkMuted",
                  )}
                >
                  {bindingLabel}
                </span>
                <button
                  type="button"
                  data-testid="clear-binding"
                  disabled={!selected}
                  onClick={() => assign("disabled")}
                  title={t("Clear binding")}
                  className="inline-flex shrink-0 items-center gap-1 rounded-lg border border-danger/40 px-2 py-1 text-[11px] font-medium text-danger transition-colors hover:bg-danger/10 disabled:cursor-not-allowed disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
                >
                  <X size={12} />
                  {t("Clear")}
                </button>
              </div>
            </div>

            <div>
              <div className="mb-1.5 text-[10px] font-semibold uppercase tracking-[0.18em] text-inkFaint">
                {t("Modifier keys")}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {MODIFIER_TOGGLES.map(({ key, label }) => {
                  const active = modifiers[key];
                  return (
                    <button
                      key={key}
                      type="button"
                      role="checkbox"
                      aria-checked={active}
                      data-modifier={key}
                      onClick={() =>
                        setModifiers((current) => ({ ...current, [key]: !current[key] }))
                      }
                      className={cn(
                        "rounded-lg border px-2.5 py-1 text-xs font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
                        active
                          ? "border-accent/70 bg-accent/15 text-accent"
                          : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
                      )}
                    >
                      {label}
                    </button>
                  );
                })}
              </div>
              <p className="mt-1.5 text-[11px] leading-relaxed text-inkFaint">
                {t("Hold Ctrl, Shift, Alt or Super, then choose a key.")}
              </p>
            </div>

            <div className="relative">
              <Search
                size={14}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-inkFaint"
              />
              <input
                type="search"
                data-testid="key-search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={t("Search keys…")}
                aria-label={t("Search keys…")}
                className="w-full rounded-xl border border-line bg-panel/60 py-2 pl-8 pr-2.5 text-xs text-ink placeholder:text-inkFaint focus:border-accent/60 focus:outline-none focus:ring-2 focus:ring-accent/30"
              />
            </div>

            <div className="flex flex-wrap gap-1.5" role="tablist" aria-label={t("Key categories")}>
              {(["all", ...KEY_GROUPS] as Array<"all" | KeyGroupId>).map((id) => {
                const active = group === id;
                return (
                  <button
                    key={id}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-group={id}
                    onClick={() => setGroup(id)}
                    className={cn(
                      "rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
                      active
                        ? "border-accent/70 bg-accent/15 text-accent"
                        : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
                    )}
                  >
                    {id === "all" ? t("All keys") : t(GROUP_TITLES[id])}
                  </button>
                );
              })}
            </div>

            <div
              data-testid="key-list"
              className="max-h-64 overflow-y-auto overflow-x-hidden rounded-xl border border-line bg-panel/40 p-2"
            >
              {visibleGroups.map((id) => (
                <div key={id} className="mb-2 last:mb-0">
                  <div className="mb-1.5 px-1 text-[10px] font-semibold uppercase tracking-[0.18em] text-inkFaint">
                    {t(GROUP_TITLES[id])}
                  </div>
                  <div className="grid grid-cols-3 gap-1.5">
                    {filtered
                      .filter((entry) => entry.group === id)
                      .map((entry) => {
                        const active =
                          selectedKeyboard != null &&
                          tokensEqual(selectedKeyboard.key, entry.token) &&
                          modifiersEqual(selectedKeyboard.modifiers, modifiers);
                        return (
                          <button
                            key={tokenKey(entry.token)}
                            type="button"
                            title={entry.label}
                            data-key={tokenKey(entry.token)}
                            aria-pressed={active}
                            onClick={() => bindEntry(entry)}
                            className={cn(
                              "min-w-0 break-words rounded-lg border px-1.5 py-1.5 text-center text-[11px] font-medium leading-tight transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
                              active
                                ? "border-accent/70 bg-accent/15 text-accent"
                                : "border-line bg-panel/50 text-inkMuted hover:border-accent/60 hover:bg-accent/10 hover:text-accent",
                            )}
                          >
                            {entry.label}
                          </button>
                        );
                      })}
                  </div>
                </div>
              ))}
              {filtered.length === 0 ? (
                <div className="px-2 py-5 text-center text-xs text-inkFaint">
                  {t("No matching keys")}
                </div>
              ) : null}
            </div>

            <div className="border-t border-line pt-3">
              <Button
                type="button"
                variant={recording ? "primary" : "ghost"}
                icon={<Keyboard size={15} />}
                onClick={() => setRecording((value) => !value)}
                className="w-full"
                data-testid="record-shortcut"
              >
                {recording ? t("Press a key combination…") : t("Record shortcut (optional)")}
              </Button>
              <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
                {recording
                  ? t("Capturing the next key press. Press Esc to cancel.")
                  : t("Recording is optional — pick a key above or press Record.")}
              </p>
            </div>
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-5 px-8 py-6">
          <MouseSvg
            spots={device.spots}
            buttons={layerButtons}
            selected={selectedButton}
            onSelect={(button) => dispatch({ type: "selectButton", payload: button })}
            modelId={import.meta.env.DEV ? device.modelId : undefined}
            photoUrl={device.visual.photoUrl}
            visual={device.visual}
            className="h-[clamp(240px,48vh,380px)] w-auto max-w-full"
          />
          <div className="rounded-2xl border border-accent/30 bg-card/80 px-5 py-3 text-center">
            <div className="text-[10px] uppercase tracking-[0.2em] text-inkFaint">
              {activeLayer === "gshift" ? t("G-Shift binding") : t("Selected binding")}
            </div>
            <div className="mt-1 text-sm font-semibold text-ink">
              {selected ? deviceText(selected.label) : t("Physical button")}{" "}
              <span className="text-inkFaint">→</span>{" "}
              <span className="text-accent">{bindingLabel}</span>
            </div>
          </div>
        </div>
      </Stage>
    </Page>
  );
}
