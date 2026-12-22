import { useEffect, useState } from "react";
import {
  Circle,
  Eye,
  EyeOff,
  FileText,
  Keyboard,
  Layers,
  Mouse,
  Pencil,
  Plus,
  RefreshCw,
  Save,
  Square,
  Trash2,
} from "lucide-react";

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
import { useLanguage } from "../i18n";
import {
  keyTokenForCode,
  layerIndex,
  modifiersFromEvent,
} from "../keys";
import { useApp } from "../store";
import type {
  KeyModifiers,
  Layer,
  MacroDefinition,
  MacroDraft,
  MacroKey,
  MacroMode,
  MacroMouseButton,
  MacroStep,
  MacroStepButton,
  MacroStepKey,
  MacroStepText,
} from "../types";

const INPUT_CLASS =
  "w-full rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60";

const MODES: MacroMode[] = ["once", "repeat", "toggle", "sequence"];

const MOUSE_BUTTONS: MacroMouseButton[] = [
  "left",
  "right",
  "middle",
  "back",
  "forward",
  "scroll_up",
  "scroll_down",
  "scroll_left",
  "scroll_right",
];

const NO_MODIFIERS: KeyModifiers = {
  ctrl: false,
  shift: false,
  alt: false,
  gui: false,
};

function emptyDraft(): MacroDraft {
  return { id: "", name: "", mode: "once", steps: [] };
}

function definitionToDraft(definition: MacroDefinition): MacroDraft {
  return {
    id: definition.id,
    name: definition.name,
    mode: definition.mode,
    steps: definition.steps.map((step) => ({ ...step })),
  };
}

function keyLabel(key: MacroKey): string {
  if (typeof key === "string") {
    return key
      .split("_")
      .map((part) => (part.length <= 2 ? part.toUpperCase() : part[0].toUpperCase() + part.slice(1)))
      .join(" ");
  }
  return `HID 0x${key.raw.toString(16).padStart(2, "0")}`;
}

function modifierPrefix(modifiers: KeyModifiers): string {
  const parts: string[] = [];
  if (modifiers.ctrl) parts.push("Ctrl");
  if (modifiers.shift) parts.push("Shift");
  if (modifiers.alt) parts.push("Alt");
  if (modifiers.gui) parts.push("Super");
  return parts.length ? `${parts.join("+")}+` : "";
}

function clampDelay(value: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed)) return 0;
  return Math.max(0, Math.min(65535, Math.round(parsed)));
}

export function MacrosPage() {
  const { t, deviceText } = useLanguage();
  const { state, dispatch, call } = useApp();
  const { device, macros, macroCapture, spyButtons } = state;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [draft, setDraft] = useState<MacroDraft>(emptyDraft);
  const [capturingKeyIndex, setCapturingKeyIndex] = useState<number | null>(null);
  const [textInput, setTextInput] = useState("");
  const [bindButton, setBindButton] = useState(1);
  const [bindLayer, setBindLayer] = useState<Layer>("primary");

  const macroState = macros;
  const inputAvailable = macroState?.input.available ?? false;
  const libraryLocked = macroState?.libraryLocked ?? false;
  const recording = macroState?.recording ?? false;
  const spyEnabled = macroState?.spyEnabled ?? false;
  const library = macroState?.macros ?? [];

  useEffect(() => {
    void call(api.listMacros());
  }, [call]);

  useEffect(() => {
    if (!macroCapture) return;
    setSelectedId(null);
    setDraft({
      id: "",
      name: t("Recorded macro"),
      mode: "once",
      steps: macroCapture.steps,
    });
    dispatch({ type: "clearMacroCapture" });
  }, [macroCapture, dispatch, t]);

  const updateStep = (index: number, updater: (step: MacroStep) => MacroStep) => {
    setDraft((current) => ({
      ...current,
      steps: current.steps.map((step, stepIndex) =>
        stepIndex === index ? updater(step) : step,
      ),
    }));
  };

  useEffect(() => {
    if (capturingKeyIndex === null) return;
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.code === "Escape") {
        setCapturingKeyIndex(null);
        return;
      }
      const key = keyTokenForCode(event.code);
      if (!key) return;
      const binding = {
        modifiers: modifiersFromEvent(event),
        key,
      };
      setDraft((current) => ({
        ...current,
        steps: current.steps.map((step, index) =>
          index === capturingKeyIndex && step.kind === "key"
            ? { ...step, binding }
            : step,
        ),
      }));
      setCapturingKeyIndex(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [capturingKeyIndex]);

  const selectMacro = (definition: MacroDefinition) => {
    setSelectedId(definition.id);
    setDraft(definitionToDraft(definition));
  };

  const newMacro = () => {
    setSelectedId(null);
    setDraft(emptyDraft());
  };

  const saveMacro = () => {
    if (!draft.name.trim() || draft.steps.length === 0 || libraryLocked) return;
    void call(api.saveMacro({ ...draft, name: draft.name.trim() }));
  };

  const deleteSelected = () => {
    if (!selectedId) return;
    void call(api.deleteMacro(selectedId));
    setSelectedId((current) => (current === selectedId ? null : current));
    setDraft((current) => (current.id === selectedId ? emptyDraft() : current));
  };

  const addStep = (kind: "key" | "button" | "text") => {
    setDraft((current) => {
      if (kind === "key") {
        const step: MacroStepKey = {
          kind: "key",
          binding: { modifiers: NO_MODIFIERS, key: "space" },
          delayMs: 50,
        };
        return { ...current, steps: [...current.steps, step] };
      }
      if (kind === "button") {
        const step: MacroStepButton = {
          kind: "button",
          action: "left",
          delayMs: 50,
        };
        return { ...current, steps: [...current.steps, step] };
      }
      const step: MacroStepText = {
        kind: "text",
        text: textInput,
        delayMs: 50,
      };
      return { ...current, steps: [...current.steps, step] };
    });
  };

  const appendTextStep = () => {
    if (!textInput) return;
    addStep("text");
    setTextInput("");
  };

  const layerOptions: Array<SegmentedOption<Layer>> = [
    { value: "primary", label: t("Primary") },
    { value: "gshift", label: "G-Shift" },
  ];
  const modeOptions: Array<SegmentedOption<MacroMode>> = MODES.map((mode) => ({
    value: mode,
    label:
      mode === "once"
        ? t("Once")
        : mode === "repeat"
          ? t("Repeat")
          : mode === "toggle"
            ? t("Toggle")
            : t("Sequence"),
  }));

  const activeLayer: Layer = device?.hasGshift ? bindLayer : "primary";
  const layerButtons = device?.connected
    ? activeLayer === "gshift"
      ? device.gshiftButtons
      : device.buttons
    : [];
  const activeBindButton = layerButtons.some((button) => button.button === bindButton)
    ? bindButton
    : layerButtons[0]?.button ?? 1;
  const selectedSaved = library.find((entry) => entry.id === selectedId) ?? null;
  const canBind =
    Boolean(device?.connected) &&
    selectedSaved !== null &&
    layerButtons.some((button) => button.button === activeBindButton);

  const bindMacro = () => {
    if (!selectedSaved || !canBind) return;
    void call(
      api.assignAction(
        activeBindButton,
        layerIndex(activeLayer),
        `macro:${selectedSaved.id}`,
      ),
    );
  };

  const toggleSpy = () => {
    void call(api.setButtonSpyEnabled(!spyEnabled));
  };

  const mouseButtonLabel = (button: MacroMouseButton) => {
    switch (button) {
      case "left":
        return t("Left mouse button");
      case "right":
        return t("Right mouse button");
      case "middle":
        return t("Middle mouse button");
      case "back":
        return t("Back mouse button");
      case "forward":
        return t("Forward mouse button");
      case "scroll_up":
        return t("Scroll up");
      case "scroll_down":
        return t("Scroll down");
      case "scroll_left":
        return t("Scroll left");
      default:
        return t("Scroll right");
    }
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Keyboard size={18} />}
          title={t("Macros")}
          subtitle={t("Record, edit and bind application macros.")}
        />

        <Card className="border-warning/30 bg-warning/5">
          <p className="text-[11px] leading-relaxed text-warning">
            {t("Macro playback is not implemented yet. Saved macros can be recorded, edited and bound, but LX-Hub-Next does not execute them or grab input.")}
          </p>
        </Card>

        {macroState?.error ? (
          <Card className="border-danger/40">
            <p className="text-xs font-semibold text-danger">
              {t("Macro library unavailable")}
            </p>
            <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
              {deviceText(macroState.error)}
            </p>
            <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
              {t("The existing file is left untouched until it is repaired.")}
            </p>
          </Card>
        ) : null}

        <Card>
          <SectionTitle
            icon={<FileText size={16} />}
            title={t("Saved macros")}
            subtitle={t("Create a macro to edit its steps.")}
            right={
              <Button
                type="button"
                variant="ghost"
                icon={<Plus size={14} />}
                onClick={newMacro}
                disabled={libraryLocked}
              >
                {t("New")}
              </Button>
            }
          />
          {macroState === null ? (
            <p className="text-xs text-inkFaint">{t("Loading macros...")}</p>
          ) : library.length === 0 ? (
            <p className="text-xs text-inkFaint">{t("No saved macros yet.")}</p>
          ) : (
            <div className="flex flex-col gap-1.5">
              {library.map((definition) => {
                const active = definition.id === selectedId;
                return (
                  <button
                    key={definition.id}
                    type="button"
                    onClick={() => selectMacro(definition)}
                    className={cn(
                      "flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-left text-sm transition-colors",
                      active
                        ? "border-accent/60 bg-accent/10"
                        : "border-line bg-panel/50 hover:border-lineStrong",
                    )}
                  >
                    <span className={cn("truncate font-medium", active ? "text-accent" : "text-ink")}>
                      {definition.name}
                    </span>
                    <span className="shrink-0 font-mono text-[10px] text-inkFaint">
                      {definition.mode}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </Card>

        <Card>
          <SectionTitle
            icon={<Keyboard size={16} />}
            title={selectedId ? t("Edit macro") : t("New macro")}
            subtitle={t("Steps run in order; delay is the pause after each step.")}
          />
          <div className="flex flex-col gap-3">
            <label className="flex flex-col gap-1.5 text-[11px] text-inkFaint">
              {t("Macro name")}
              <input
                value={draft.name}
                onChange={(event) =>
                  setDraft((current) => ({ ...current, name: event.target.value }))
                }
                placeholder={t("Macro name")}
                className={INPUT_CLASS}
              />
            </label>

            <div>
              <div className="mb-1.5 text-[11px] text-inkFaint">{t("Mode")}</div>
              <Segmented<MacroMode>
                value={draft.mode}
                options={modeOptions}
                onChange={(mode) => setDraft((current) => ({ ...current, mode }))}
              />
            </div>

            <div>
              <div className="mb-1.5 text-[11px] text-inkFaint">{t("Steps")}</div>
              {draft.steps.length === 0 ? (
                <p className="rounded-xl border border-dashed border-line px-3 py-3 text-[11px] text-inkFaint">
                  {t("No steps yet. Add a key, mouse button or text step.")}
                </p>
              ) : (
                <div className="flex flex-col gap-2">
                  {draft.steps.map((step, index) => (
                    <div
                      key={`${step.kind}-${index}`}
                      className="rounded-xl border border-line bg-card/80 p-3"
                    >
                      <div className="mb-2 flex items-center justify-between gap-2">
                        <span className="rounded-md border border-line bg-panel/70 px-2 py-0.5 text-[10px] font-semibold uppercase tracking-[0.14em] text-accent">
                          {step.kind === "key"
                            ? t("Key")
                            : step.kind === "button"
                              ? t("Button")
                              : t("Text")}
                        </span>
                        <button
                          type="button"
                          onClick={() => {
                            setDraft((current) => ({
                              ...current,
                              steps: current.steps.filter((_, stepIndex) => stepIndex !== index),
                            }));
                            if (capturingKeyIndex === index) setCapturingKeyIndex(null);
                          }}
                          title={t("Remove step")}
                          className="rounded-lg p-1 text-inkFaint transition-colors hover:bg-danger/10 hover:text-danger"
                        >
                          <Trash2 size={14} />
                        </button>
                      </div>

                      {step.kind === "key" ? (
                        <div className="flex flex-col gap-2">
                          <div className="font-mono text-xs text-ink">
                            {modifierPrefix(step.binding.modifiers)}
                            {keyLabel(step.binding.key)}
                          </div>
                          <Button
                            type="button"
                            variant={capturingKeyIndex === index ? "primary" : "ghost"}
                            icon={<Keyboard size={14} />}
                            onClick={() =>
                              setCapturingKeyIndex((current) =>
                                current === index ? null : index,
                              )
                            }
                          >
                            {capturingKeyIndex === index
                              ? t("Press a key or combination…")
                              : t("Capture key")}
                          </Button>
                          {capturingKeyIndex === index ? (
                            <p className="text-[10px] leading-relaxed text-inkFaint">
                              {t("Press Esc to cancel the key capture.")}
                            </p>
                          ) : null}
                        </div>
                      ) : null}

                      {step.kind === "button" ? (
                        <select
                          value={step.action}
                          onChange={(event) =>
                            updateStep(index, (current) =>
                              current.kind === "button"
                                ? { ...current, action: event.target.value as MacroMouseButton }
                                : current,
                            )
                          }
                          className={INPUT_CLASS}
                        >
                          {MOUSE_BUTTONS.map((button) => (
                            <option key={button} value={button}>
                              {mouseButtonLabel(button)}
                            </option>
                          ))}
                        </select>
                      ) : null}

                      {step.kind === "text" ? (
                        <textarea
                          value={step.text}
                          rows={2}
                          onChange={(event) =>
                            updateStep(index, (current) =>
                              current.kind === "text"
                                ? { ...current, text: event.target.value }
                                : current,
                            )
                          }
                          placeholder={t("Text to type")}
                          className={cn(INPUT_CLASS, "resize-y font-mono")}
                        />
                      ) : null}

                      <label className="mt-2 flex items-center justify-between gap-3 text-[11px] text-inkFaint">
                        {t("Delay (ms)")}
                        <input
                          type="number"
                          min={0}
                          max={65535}
                          value={step.delayMs}
                          onChange={(event) => {
                            const delayMs = clampDelay(event.target.value);
                            updateStep(index, (current) => {
                              if (current.kind === "key") return { ...current, delayMs };
                              if (current.kind === "button") return { ...current, delayMs };
                              return { ...current, delayMs };
                            });
                          }}
                          className={cn(INPUT_CLASS, "w-28 text-right font-mono")}
                        />
                      </label>
                    </div>
                  ))}
                </div>
              )}
              <div className="mt-2 grid grid-cols-3 gap-1.5">
                <Button
                  type="button"
                  variant="ghost"
                  icon={<Plus size={13} />}
                  onClick={() => addStep("key")}
                  className="px-2 text-[11px]"
                >
                  {t("Key")}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  icon={<Plus size={13} />}
                  onClick={() => addStep("button")}
                  className="px-2 text-[11px]"
                >
                  {t("Button")}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  icon={<Plus size={13} />}
                  onClick={() => addStep("text")}
                  className="px-2 text-[11px]"
                >
                  {t("Text")}
                </Button>
              </div>
            </div>

            <div>
              <label className="flex flex-col gap-1.5 text-[11px] text-inkFaint">
                {t("Text macro")}
                <textarea
                  value={textInput}
                  rows={2}
                  onChange={(event) => setTextInput(event.target.value)}
                  placeholder={t("Type text to append as a step")}
                  className={cn(INPUT_CLASS, "resize-y font-mono")}
                />
              </label>
              <Button
                type="button"
                variant="ghost"
                icon={<Plus size={14} />}
                onClick={appendTextStep}
                disabled={!textInput}
                className="mt-2 w-full"
              >
                {t("Append text step")}
              </Button>
              <p className="mt-1.5 text-[10px] leading-relaxed text-inkFaint">
                {t("Text supports printable US ASCII, tab and newline.")}
              </p>
            </div>

            <div className="flex items-center gap-2">
              <Button
                type="button"
                variant="primary"
                icon={<Save size={15} />}
                onClick={saveMacro}
                disabled={
                  !draft.name.trim() || draft.steps.length === 0 || libraryLocked
                }
                className="flex-1"
              >
                {t("Save macro")}
              </Button>
              {selectedId ? (
                <Button
                  type="button"
                  variant="danger"
                  icon={<Trash2 size={15} />}
                  onClick={deleteSelected}
                  disabled={libraryLocked}
                >
                  {t("Delete")}
                </Button>
              ) : null}
            </div>
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Circle size={16} />}
            title={t("Recording")}
            subtitle={t("Capture keys, mouse buttons and wheel input passively.")}
          />
          <div className="flex gap-2">
            <Button
              type="button"
              variant={recording ? "primary" : "ghost"}
              icon={<Circle size={14} />}
              onClick={() => void call(api.startMacroRecording())}
              disabled={recording || !inputAvailable}
              className="flex-1"
            >
              {t("Record")}
            </Button>
            <Button
              type="button"
              variant={recording ? "danger" : "ghost"}
              icon={<Square size={13} />}
              onPointerDown={(event) => {
                if (!recording) return;
                event.preventDefault();
                void call(api.stopMacroRecording());
              }}
              onClick={() => {
                if (recording) {
                  void call(api.stopMacroRecording());
                }
              }}
              disabled={!recording}
              className="flex-1"
            >
              {t("Stop")}
            </Button>
          </div>
          <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
            {recording
              ? t("Recording input. Press Pause to finish without capturing a click.")
              : t("Global input can contain sensitive text. Recorded steps stay local until you save.")}
          </p>
          {!inputAvailable && macroState ? (
            <p className="mt-2 rounded-xl border border-danger/30 bg-danger/5 px-3 py-2 text-[11px] leading-relaxed text-danger">
              {macroState.input.permissionDenied
                ? t("Input recording is unavailable. Add your user to the input group or install the LX-Hub-Next udev rules.")
                : t("Input recording is unavailable on this system.")}
            </p>
          ) : null}
        </Card>

        <Card>
          <SectionTitle
            icon={<RefreshCw size={16} />}
            title={t("Macro binding")}
            subtitle={t("Store this macro on a button slot for future playback.")}
          />
          {device?.connected ? (
            <div className="flex flex-col gap-3">
              {device.hasGshift ? (
                <Segmented<Layer>
                  value={activeLayer}
                  options={layerOptions}
                  onChange={setBindLayer}
                />
              ) : null}
              <label className="flex flex-col gap-1.5 text-[11px] text-inkFaint">
                {t("Button")}
                <select
                  value={activeBindButton}
                  onChange={(event) => setBindButton(Number(event.target.value))}
                  className={INPUT_CLASS}
                >
                  {layerButtons.map((button) => (
                    <option key={button.button} value={button.button}>
                      {deviceText(button.label)}
                    </option>
                  ))}
                </select>
              </label>
              <Button
                type="button"
                variant="primary"
                icon={<Layers size={15} />}
                onClick={bindMacro}
                disabled={!canBind}
                className="w-full"
              >
                {selectedSaved
                  ? t("Bind {name}", { name: selectedSaved.name })
                  : t("Select a saved macro first")}
              </Button>
            </div>
          ) : (
            <p className="text-[11px] leading-relaxed text-inkFaint">
              {t("Connect a mouse to bind macros to physical buttons.")}
            </p>
          )}
        </Card>

        <Card>
          <SectionTitle
            icon={spyEnabled ? <Eye size={16} /> : <EyeOff size={16} />}
            title={t("Button Spy")}
            subtitle={t("Highlight physical mouse buttons as they are pressed.")}
          />
          <Button
            type="button"
            variant={spyEnabled ? "primary" : "ghost"}
            icon={spyEnabled ? <Eye size={15} /> : <EyeOff size={15} />}
            onClick={toggleSpy}
            disabled={!spyEnabled && !inputAvailable}
            className="w-full"
          >
            {spyEnabled ? t("Disable Button Spy") : t("Enable Button Spy")}
          </Button>
          {macroState && !macroState.input.available && !spyEnabled ? (
            <p className="mt-2 text-[11px] leading-relaxed text-danger">
              {t("Button Spy needs readable input devices.")}
            </p>
          ) : null}
        </Card>

        {macroState && !macroState.uinput.available ? (
          <Card className="border-danger/30">
            <p className="text-xs font-semibold text-danger">
              {t("uinput access is unavailable")}
            </p>
            <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
              {t("Input injection is not wired to macro playback yet. This permission check is informational until playback is implemented.")}
            </p>
            {macroState.uinput.message ? (
              <p className="mt-1 font-mono text-[10px] leading-relaxed text-inkFaint">
                {deviceText(macroState.uinput.message)}
              </p>
            ) : null}
          </Card>
        ) : null}
      </LeftPanel>

      <Stage>
        {device?.connected ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-5 px-8 py-6">
            <MouseSvg
              spots={device.spots}
              buttons={layerButtons}
              selected={activeBindButton}
              onSelect={(button) => setBindButton(button)}
              modelId={import.meta.env.DEV ? device.modelId : undefined}
              photoUrl={device.visual.photoUrl}
            visual={device.visual}
              spyButtons={spyEnabled ? spyButtons : []}
              className="h-[clamp(220px,45vh,360px)] w-auto max-w-full"
            />
            <div className="rounded-2xl border border-accent/30 bg-card/80 px-5 py-3 text-center">
              <div className="text-[10px] uppercase tracking-[0.2em] text-inkFaint">
                {selectedSaved ? t("Selected macro") : t("No macro selected")}
              </div>
              <div className="mt-1 text-sm font-semibold text-ink">
                {selectedSaved ? selectedSaved.name : t("Choose a macro from the list")}
                <span className="mx-2 text-inkFaint">→</span>
                <span className="text-accent">
                  {deviceText(
                    layerButtons.find((button) => button.button === activeBindButton)?.label ??
                      t("Physical button"),
                  )}
                </span>
              </div>
              <div className="mt-2 flex items-center justify-center gap-2 text-[11px] text-inkMuted">
                {spyEnabled ? (
                  <>
                    <Eye size={13} />
                    {spyButtons.length > 0
                      ? t("Pressed buttons: {buttons}", {
                          buttons: spyButtons.join(", "),
                        })
                      : t("Waiting for a mouse button press")}
                  </>
                ) : (
                  <>
                    <Mouse size={13} />
                    {t("Button Spy is off")}
                  </>
                )}
              </div>
            </div>
            <div className="flex max-w-lg items-start gap-2 rounded-xl border border-line bg-card/70 px-4 py-3 text-[11px] leading-relaxed text-inkFaint">
              <Pencil size={14} className="mt-0.5 shrink-0 text-accent" />
              <span>
                {t("While recording, press Pause to stop without adding a click. The Stop button also discards its own pending click.")}
              </span>
            </div>
          </div>
        ) : (
          <EmptyState
            icon={<Mouse size={22} />}
            title={t("No mouse connected")}
            hint={t("Connect a mouse to bind macros and preview Button Spy on the mouse stage.")}
          />
        )}
      </Stage>
    </Page>
  );
}
