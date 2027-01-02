import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Circle,
  Eye,
  EyeOff,
  FileText,
  Keyboard,
  Layers,
  Mouse,
  Pencil,
  Play,
  Plus,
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
import { keyTokenLabel } from "../keyCatalog";
import { keyTokenForCode, layerIndex, modifiersFromEvent } from "../keys";
import type { Message } from "../locales/en";
import { useManualSave, useManualSaveController } from "../manualSave";
import { useApp } from "../store";
import type {
  KeyModifiers,
  Layer,
  MacroDefinition,
  MacroDraft,
  MacroKey,
  MacroMode,
  MacroMouseButton,
  MacroSequence,
  MacroStep,
  MacroStepButton,
  MacroStepDelay,
  MacroStepKey,
  MacroStepText,
} from "../types";

const INPUT_CLASS =
  "w-full min-w-0 rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60";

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
const NO_MODIFIERS: KeyModifiers = { ctrl: false, shift: false, alt: false, gui: false };

type SequencePhase = "onPress" | "onHold" | "onRelease";
type StepKind = "key" | "keyDown" | "keyUp" | "button" | "scroll" | "delay" | "text";
type RecordDelayChoice = "actual" | "fixed";

function emptySequence(steps: MacroStep[] = []): MacroSequence {
  return { onPress: steps, onHold: [], onRelease: [] };
}

function emptyDraft(): MacroDraft {
  return { id: "", name: "", mode: "once", steps: [], sequence: null };
}

function sequenceOf(draft: MacroDraft): MacroSequence {
  const sequence = draft.sequence ?? emptySequence(draft.steps);
  return {
    onPress: sequence.onPress ?? [],
    onHold: sequence.onHold ?? [],
    onRelease: sequence.onRelease ?? [],
  };
}

function definitionToDraft(definition: MacroDefinition): MacroDraft {
  const steps = definition.steps.map((step) => ({ ...step }));
  const sequence =
    definition.mode === "sequence"
      ? {
          onPress: (definition.sequence?.onPress ?? definition.steps).map((step) => ({ ...step })),
          onHold: (definition.sequence?.onHold ?? []).map((step) => ({ ...step })),
          onRelease: (definition.sequence?.onRelease ?? []).map((step) => ({ ...step })),
        }
      : null;
  return { id: definition.id, name: definition.name, mode: definition.mode, steps, sequence };
}

function keyLabel(key: MacroKey): string {
  return keyTokenLabel(key);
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

function isKeyStep(step: MacroStep): step is MacroStepKey {
  return step.kind === "key" || step.kind === "keyDown" || step.kind === "keyUp";
}

function isScrollAction(action: MacroMouseButton): boolean {
  return action.startsWith("scroll_");
}

/** Mirrors the backend clean_steps helper: merges consecutive pauses and drops 0 ms ones. */
function cleanDelays(steps: MacroStep[]): MacroStep[] {
  const out: MacroStep[] = [];
  for (const step of steps) {
    if (step.kind === "delay") {
      if (step.delayMs === 0) continue;
      const last = out[out.length - 1];
      if (last && last.kind === "delay") {
        last.delayMs = Math.min(65535, last.delayMs + step.delayMs);
        continue;
      }
      out.push({ ...step });
      continue;
    }
    out.push({ ...step });
  }
  return out;
}

function validateSteps(steps: MacroStep[]): Message | null {
  for (const step of steps) {
    if (isKeyStep(step)) {
      if (typeof step.binding.key === "string" && !step.binding.key.trim()) {
        return "Choose a key for every key step.";
      }
      continue;
    }
    if (step.kind === "text") {
      if (!step.text) return "A text step cannot be empty.";
      if (/[^\t\n\x20-\x7e]/.test(step.text)) {
        return "Text supports printable US ASCII, tab and newline.";
      }
    }
  }
  return null;
}

function validationError(draft: MacroDraft): Message | null {
  if (!draft.name.trim()) return "Macro name is required.";
  if (draft.mode === "sequence") {
    const sequence = sequenceOf(draft);
    const all = [...sequence.onPress, ...sequence.onHold, ...sequence.onRelease];
    if (all.length === 0) return "Add at least one step before saving.";
    return (
      validateSteps(sequence.onPress) ??
      validateSteps(sequence.onHold) ??
      validateSteps(sequence.onRelease)
    );
  }
  if (draft.steps.length === 0) return "Add at least one step before saving.";
  return validateSteps(draft.steps);
}

export function MacrosPage() {
  const { t, deviceText } = useLanguage();
  const { state, dispatch, call, callOk } = useApp();
  const { requestGuarded } = useManualSaveController();
  const { device, macros, macroCapture, spyButtons } = state;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [draft, setDraft] = useState<MacroDraft>(emptyDraft);
  const [baseline, setBaseline] = useState<MacroDraft>(emptyDraft);
  const [pendingBindings, setPendingBindings] = useState<
    Array<
      | { button: number; layer: number; kind: "assign"; macroId: string }
      | { button: number; layer: number; kind: "unbind" }
    >
  >([]);
  const [phase, setPhase] = useState<SequencePhase>("onPress");
  const [capturingKeyIndex, setCapturingKeyIndex] = useState<number | null>(null);
  const [bindButton, setBindButton] = useState(1);
  const [bindLayer, setBindLayer] = useState<Layer>("primary");
  const [recordDelayChoice, setRecordDelayChoice] = useState<RecordDelayChoice>("actual");
  const [fixedDelay, setFixedDelay] = useState(50);
  const [pendingNewName, setPendingNewName] = useState<string | null>(null);
  const [saveAttempted, setSaveAttempted] = useState(false);
  const knownIdsRef = useRef<Set<string>>(new Set());
  const editorCardRef = useRef<HTMLDivElement | null>(null);

  const macroState = macros;
  const macroIssues = macroState?.issues ?? {};
  const libraryLocked = macroState?.libraryLocked ?? false;
  const recording = macroState?.recording ?? false;
  const spyEnabled = macroState?.spyEnabled ?? false;
  const trigger = macroState?.trigger ?? null;
  const library = macroState?.macros ?? [];

  useEffect(() => {
    void call(api.listMacros());
  }, [call]);

  useEffect(() => {
    if (pendingNewName) {
      const created = library.find(
        (entry) => !knownIdsRef.current.has(entry.id) && entry.name === pendingNewName,
      );
      if (created) {
        const next = definitionToDraft(created);
        setSelectedId(created.id);
        setDraft(next);
        setBaseline(next);
        setPendingNewName(null);
      }
    }
    knownIdsRef.current = new Set(library.map((entry) => entry.id));
  }, [library, pendingNewName]);

  useEffect(() => {
    if (!macroCapture) return;
    setSelectedId(null);
    setPhase("onPress");
    const recorded: MacroDraft = {
      id: "",
      name: t("Recorded macro"),
      mode: "once",
      steps: macroCapture.steps,
      sequence: null,
    };
    setDraft(recorded);
    setBaseline(emptyDraft());
    dispatch({ type: "clearMacroCapture" });
  }, [macroCapture, dispatch, t]);

  const activeSteps = draft.mode === "sequence" ? sequenceOf(draft)[phase] : draft.steps;

  const setActiveSteps = (updater: (steps: MacroStep[]) => MacroStep[]) => {
    setDraft((current) => {
      if (current.mode === "sequence") {
        const sequence = sequenceOf(current);
        const nextPhase = updater(sequence[phase]);
        const nextSequence = { ...sequence, [phase]: nextPhase };
        return { ...current, sequence: nextSequence, steps: nextSequence.onPress };
      }
      return { ...current, steps: updater(current.steps) };
    });
  };

  const updateStep = (index: number, updater: (step: MacroStep) => MacroStep) => {
    setActiveSteps((steps) => steps.map((step, i) => (i === index ? updater(step) : step)));
  };

  const moveStep = (index: number, delta: -1 | 1) => {
    setActiveSteps((steps) => {
      const target = index + delta;
      if (target < 0 || target >= steps.length) return steps;
      const next = [...steps];
      [next[index], next[target]] = [next[target], next[index]];
      return next;
    });
  };

  const removeStep = (index: number) => {
    setActiveSteps((steps) => steps.filter((_, i) => i !== index));
    if (capturingKeyIndex === index) setCapturingKeyIndex(null);
  };

  const changeMode = (mode: MacroMode) => {
    setDraft((current) => {
      if (mode === current.mode) return current;
      if (mode === "sequence") {
        const sequence = current.sequence ?? emptySequence(current.steps);
        return { ...current, mode, sequence, steps: sequence.onPress };
      }
      const steps = current.mode === "sequence" ? sequenceOf(current).onPress : current.steps;
      return { ...current, mode, steps, sequence: null };
    });
    if (mode !== "sequence") setPhase("onPress");
    setCapturingKeyIndex(null);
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
      const binding = { modifiers: modifiersFromEvent(event), key };
      updateStep(capturingKeyIndex, (step) =>
        isKeyStep(step) ? { ...step, binding } : step,
      );
      setCapturingKeyIndex(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [capturingKeyIndex, phase, draft.mode]);

  const openMacro = (definition: MacroDefinition) => {
    const next = definitionToDraft(definition);
    setSelectedId(definition.id);
    setDraft(next);
    setBaseline(next);
    setPhase("onPress");
    setCapturingKeyIndex(null);
    setSaveAttempted(false);
  };

  const selectMacro = (definition: MacroDefinition) => {
    if (definition.id === selectedId) return;
    requestGuarded(() => openMacro(definition));
  };

  const openNewMacro = () => {
    setSelectedId(null);
    setDraft(emptyDraft());
    setBaseline(emptyDraft());
    setPhase("onPress");
    setCapturingKeyIndex(null);
    setPendingNewName(null);
    setSaveAttempted(false);
    window.setTimeout(() => {
      editorCardRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    }, 60);
  };

  const newMacro = () => {
    requestGuarded(openNewMacro);
  };

  const draftDirty = JSON.stringify(draft) !== JSON.stringify(baseline);

  const saveDraft = async (): Promise<boolean> => {
    setSaveAttempted(true);
    const error = validationError(draft);
    if (error || libraryLocked) return false;
    const name = draft.name.trim();
    const sequence = draft.mode === "sequence" ? sequenceOf(draft) : null;
    const payload: MacroDraft = {
      ...draft,
      name,
      sequence,
      steps: sequence ? sequence.onPress : draft.steps,
    };
    if (!draft.id) setPendingNewName(name);
    const ok = await callOk(api.saveMacro(payload));
    if (!ok) {
      if (!draft.id) setPendingNewName(null);
      return false;
    }
    setDraft(payload);
    setBaseline(payload);
    return true;
  };

  const discardChanges = () => {
    setDraft(baseline);
    setPendingBindings([]);
    setPendingNewName(null);
    setSaveAttempted(false);
    setCapturingKeyIndex(null);
  };

  const dirty = draftDirty || pendingBindings.length > 0;
  const draftError = validationError(draft);
  const canSave =
    dirty && !libraryLocked && (!draftDirty || draftError === null);

  const saveChanges = async (): Promise<boolean> => {
    if (draftDirty) {
      const ok = await saveDraft();
      if (!ok) return false;
    }
    let remaining = [...pendingBindings];
    for (const binding of pendingBindings) {
      const ok =
        binding.kind === "assign"
          ? await callOk(
              api.assignAction(
                binding.button,
                binding.layer,
                `macro:${binding.macroId}`,
              ),
            )
          : await callOk(api.unbindMacro(binding.button, binding.layer));
      if (!ok) {
        setPendingBindings(remaining);
        return false;
      }
      remaining = remaining.filter((entry) => entry !== binding);
    }
    setPendingBindings([]);
    return true;
  };

  useManualSave("macros", {
    dirty,
    save: saveChanges,
    discard: discardChanges,
    canSave,
  });

  const deleteMacro = (id: string) => {
    setSaveAttempted(false);
    void call(api.deleteMacro(id));
    if (selectedId === id) {
      setSelectedId(null);
      setDraft(emptyDraft());
      setBaseline(emptyDraft());
      setPhase("onPress");
    }
    setPendingBindings((current) =>
      current.filter(
        (entry) => !(entry.kind === "assign" && entry.macroId === id),
      ),
    );
  };

  const deleteSelected = () => {
    if (!selectedId) return;
    deleteMacro(selectedId);
  };

  const addStep = (kind: StepKind) => {
    const step: MacroStep = (() => {
      if (kind === "key" || kind === "keyDown" || kind === "keyUp") {
        const next: MacroStepKey = {
          kind,
          binding: { modifiers: NO_MODIFIERS, key: "space" },
          delayMs: 50,
        };
        return next;
      }
      if (kind === "button") {
        const next: MacroStepButton = { kind: "button", action: "left", delayMs: 50 };
        return next;
      }
      if (kind === "scroll") {
        const next: MacroStepButton = { kind: "button", action: "scroll_up", delayMs: 50 };
        return next;
      }
      if (kind === "delay") {
        const next: MacroStepDelay = { kind: "delay", delayMs: 100 };
        return next;
      }
      const next: MacroStepText = { kind: "text", text: "", delayMs: 50 };
      return next;
    })();
    setActiveSteps((steps) => [...steps, step]);
  };

  const cleanCurrent = () => setActiveSteps((steps) => cleanDelays(steps));

  const modeLabel = (mode: MacroMode) =>
    mode === "once"
      ? t("No Repeat")
      : mode === "repeat"
        ? t("Repeat While Holding")
        : mode === "toggle"
          ? t("Toggle")
          : t("Sequence");

  const modeOptions: Array<SegmentedOption<MacroMode>> = MODES.map((mode) => ({
    value: mode,
    label: modeLabel(mode),
  }));

  const modeHelp =
    draft.mode === "once"
      ? t("Plays the macro once per press.")
      : draft.mode === "repeat"
        ? t("Repeats while the button is held down.")
        : draft.mode === "toggle"
          ? t("Starts and stops the loop on each press.")
          : t("Runs separate actions on press, while held, and on release.");

  const layerOptions: Array<SegmentedOption<Layer>> = [
    { value: "primary", label: t("Primary") },
    { value: "gshift", label: "G-Shift" },
  ];
  const phaseOptions: Array<SegmentedOption<SequencePhase>> = [
    { value: "onPress", label: t("On Press") },
    { value: "onHold", label: t("While Held") },
    { value: "onRelease", label: t("On Release") },
  ];

  const activeLayer: Layer = device?.hasGshift ? bindLayer : "primary";
  const layerButtons = device?.connected
    ? activeLayer === "gshift"
      ? device.gshiftButtons
      : device.buttons
    : [];
  const activeBindButton = layerButtons.some((button) => button.button === bindButton)
    ? bindButton
    : layerButtons[0]?.button ?? 1;
  const activeLayerIndex = layerIndex(activeLayer);
  const activePendingBinding =
    [...pendingBindings]
      .reverse()
      .find(
        (entry) =>
          entry.button === activeBindButton && entry.layer === activeLayerIndex,
      ) ?? null;
  const selectedButtonView = layerButtons.find((button) => button.button === activeBindButton) ?? null;
  const selectedSaved = library.find((entry) => entry.id === selectedId) ?? null;
  const boundMacroId = activePendingBinding
    ? activePendingBinding.kind === "assign"
      ? activePendingBinding.macroId
      : null
    : selectedButtonView?.macroId ?? null;
  const boundMacro = boundMacroId
    ? library.find((entry) => entry.id === boundMacroId) ?? null
    : null;

  const queueBinding = (
    binding:
      | { button: number; layer: number; kind: "assign"; macroId: string }
      | { button: number; layer: number; kind: "unbind" },
  ) => {
    setPendingBindings((current) => [
      ...current.filter(
        (entry) =>
          !(entry.button === binding.button && entry.layer === binding.layer),
      ),
      binding,
    ]);
  };

  const bindMacro = () => {
    if (!selectedSaved || !device?.connected) return;
    queueBinding({
      button: activeBindButton,
      layer: activeLayerIndex,
      kind: "assign",
      macroId: selectedSaved.id,
    });
  };

  const unbindMacro = () => {
    if (!device?.connected || !boundMacroId) return;
    queueBinding({
      button: activeBindButton,
      layer: activeLayerIndex,
      kind: "unbind",
    });
  };

  const toggleSpy = () => {
    void call(api.setButtonSpyEnabled(!spyEnabled));
  };

  const startRecording = () => {
    void call(
      api.startMacroRecording({
        delayMode:
          recordDelayChoice === "fixed" ? { fixed: Math.max(0, Math.min(65535, fixedDelay)) } : "actual",
      }),
    );
  };

  const mouseButtonShort = (action: MacroMouseButton) => {
    switch (action) {
      case "left":
        return t("Left");
      case "right":
        return t("Right");
      case "middle":
        return t("Middle");
      case "back":
        return t("Back");
      case "forward":
        return t("Forward");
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

  const stepKindLabel = (step: MacroStep) => {
    if (step.kind === "key") return t("Key tap");
    if (step.kind === "keyDown") return t("Key down");
    if (step.kind === "keyUp") return t("Key up");
    if (step.kind === "button") {
      return isScrollAction(step.action) ? t("Scroll") : t("Mouse button");
    }
    if (step.kind === "delay") return t("Delay");
    return t("Text");
  };

  const draftErrorText = draftError
    ? (t as unknown as (key: Message) => string)(draftError)
    : null;
  const draftTouched =
    saveAttempted || draft.name.trim().length > 0 || activeSteps.length > 0;
  const canBind =
    Boolean(device?.connected) &&
    selectedSaved !== null &&
    selectedButtonView !== null &&
    boundMacroId !== selectedSaved.id;
  const alreadyBound = selectedSaved !== null && boundMacroId === selectedSaved.id;
  const triggerCount = trigger?.boundTriggers ?? 0;
  const needsInputAccess = Boolean(
    macroState &&
      (macroState.input.message ||
        macroState.uinput.message ||
        macroState.trigger.message ||
        (triggerCount > 0 && !trigger?.ready)),
  );
  const stepInputClass = cn(INPUT_CLASS, "w-24 text-right font-mono");
  const miniButtonClass =
    "inline-flex items-center justify-center gap-1.5 rounded-lg border border-line bg-panel/60 px-2 py-1.5 text-[11px] font-medium text-inkMuted transition-colors hover:border-accent/60 hover:text-accent disabled:cursor-not-allowed disabled:opacity-40";

  const boundButtonCount = useMemo(() => {
    if (!device?.connected) return 0;
    return [...device.buttons, ...device.gshiftButtons].filter((button) => button.macroId).length;
  }, [device]);

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Keyboard size={18} />}
          title={t("Macros")}
          subtitle={t("Record, edit and bind application macros.")}
        />

        {macroState ? (
          <Card
            className={cn(
              triggerCount > 0 && trigger?.ready
                ? "border-accent/40 bg-accent/5"
                : triggerCount > 0
                  ? "border-warning/35 bg-warning/5"
                  : undefined,
            )}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold text-ink">{t("Playback engine")}</span>
              <span
                className={cn(
                  "shrink-0 rounded-md border px-2 py-0.5 text-[10px] font-semibold uppercase tracking-[0.12em]",
                  triggerCount > 0 && trigger?.ready
                    ? "border-accent/50 bg-accent/10 text-accent"
                    : triggerCount > 0
                      ? "border-warning/40 bg-warning/10 text-warning"
                      : "border-line bg-panel/70 text-inkFaint",
                )}
              >
                {triggerCount > 0 && trigger?.ready
                  ? t("Ready")
                  : triggerCount > 0
                    ? t("Not ready")
                    : t("Idle")}
              </span>
            </div>
            <p className="mt-1.5 text-[11px] leading-relaxed text-inkFaint">
              {triggerCount > 0 && trigger?.ready
                ? t("Macro triggers are active ({count}).", { count: triggerCount })
                : triggerCount > 0 && trigger?.message
                  ? deviceText(trigger.message)
                  : t("Bind a macro to a mouse button to enable trigger playback.")}
            </p>
            <p className="mt-1 text-[10px] leading-relaxed text-inkFaint">
              {t("Bound buttons: {count}", { count: boundButtonCount })}
            </p>
            <button
              type="button"
              onClick={() => void call(api.stopAllMacros())}
              className="mt-2 inline-flex w-full items-center justify-center gap-1.5 rounded-lg border border-danger/50 bg-danger/10 px-2.5 py-1.5 text-[11px] font-semibold text-danger transition-colors hover:border-danger hover:bg-danger/20"
              title={t("Emergency stop — stops all macros and releases keys (Ctrl+Alt+Shift+F12)")}
            >
              <Square size={12} fill="currentColor" />
              {t("Stop macros")}
            </button>
          </Card>
        ) : null}

        {macroState?.error ? (
          <Card className="border-danger/40">
            <p className="text-xs font-semibold text-danger">{t("Macro library unavailable")}</p>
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
            <div className="flex max-h-56 flex-col gap-1.5 overflow-y-auto pr-0.5">
              {library.map((definition) => {
                const active = definition.id === selectedId;
                return (
                  <div
                    key={definition.id}
                    className={cn(
                      "flex min-w-0 items-center gap-1.5 rounded-xl border px-2 py-1.5 transition-colors",
                      active
                        ? "border-accent/60 bg-accent/10"
                        : "border-line bg-panel/50 hover:border-lineStrong",
                    )}
                  >
                    <button
                      type="button"
                      onClick={() => selectMacro(definition)}
                      title={macroIssues[definition.id]}
                      className="flex min-w-0 flex-1 items-center justify-between gap-2 rounded-lg px-1 py-0.5 text-left"
                    >
                      <span
                        className={cn(
                          "min-w-0 truncate text-xs font-medium",
                          active ? "text-accent" : "text-ink",
                        )}
                      >
                        {definition.name}
                      </span>
                      <span
                        className={cn(
                          "shrink-0 font-mono text-[10px]",
                          macroIssues[definition.id] ? "text-warning" : "text-inkFaint",
                        )}
                      >
                        {macroIssues[definition.id] ? t("Damaged") : modeLabel(definition.mode)}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => void call(api.playMacro(definition.id))}
                      title={t("Play macro")}
                      className="shrink-0 rounded-lg border border-line bg-panel/70 p-1.5 text-inkFaint transition-colors hover:border-accent/60 hover:text-accent"
                    >
                      <Play size={12} />
                    </button>
                    <button
                      type="button"
                      onClick={() => deleteMacro(definition.id)}
                      title={t("Delete macro")}
                      aria-label={t("Delete macro")}
                      disabled={libraryLocked}
                      className="inline-flex shrink-0 items-center gap-1 rounded-lg border border-danger/40 bg-danger/10 px-1.5 py-1.5 text-[10px] font-semibold text-danger transition-colors hover:border-danger hover:bg-danger/20 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <Trash2 size={12} />
                      {t("Delete")}
                    </button>
                  </div>
                );
              })}
            </div>
          )}
        </Card>

        <Card>
          <SectionTitle
            icon={<Layers size={16} />}
            title={t("Macro binding")}
            subtitle={t("Assign a saved macro to any physical button on Primary or G-Shift.")}
          />
          {device?.connected ? (
            <div className="flex min-w-0 flex-col gap-3">
              {device.hasGshift ? (
                <Segmented<Layer>
                  value={activeLayer}
                  options={layerOptions}
                  onChange={(layer) => {
                    setBindLayer(layer);
                    setCapturingKeyIndex(null);
                  }}
                />
              ) : null}

              <div>
                <div className="mb-1.5 text-[11px] text-inkFaint">{t("Physical button")}</div>
                <div className="grid grid-cols-2 gap-1.5">
                  {layerButtons.map((button) => {
                    const active = button.button === activeBindButton;
                    const pendingForButton =
                      [...pendingBindings]
                        .reverse()
                        .find(
                          (entry) =>
                            entry.button === button.button &&
                            entry.layer === activeLayerIndex,
                        ) ?? null;
                    const displayMacroId = pendingForButton
                      ? pendingForButton.kind === "assign"
                        ? pendingForButton.macroId
                        : null
                      : button.macroId;
                    const buttonMacro = displayMacroId
                      ? library.find((entry) => entry.id === displayMacroId)
                      : null;
                    const spyActive = spyEnabled && spyButtons.includes(button.button);
                    return (
                      <button
                        key={button.button}
                        type="button"
                        onClick={() => setBindButton(button.button)}
                        className={cn(
                          "min-w-0 rounded-xl border px-2.5 py-2 text-left transition-colors",
                          active
                            ? "border-accent/70 bg-accent/10"
                            : "border-line bg-panel/50 hover:border-lineStrong",
                          spyActive && "ring-1 ring-accent/60",
                        )}
                      >
                        <div className="flex min-w-0 items-center justify-between gap-1.5">
                          <span
                            className={cn(
                              "min-w-0 truncate text-xs font-semibold",
                              active ? "text-accent" : "text-ink",
                            )}
                          >
                            {deviceText(button.label)}
                          </span>
                          {displayMacroId ? (
                            <span className="shrink-0 rounded border border-accent/40 bg-accent/10 px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-wide text-accent">
                              {t("Macro")}
                            </span>
                          ) : null}
                        </div>
                        <div className="mt-0.5 truncate text-[10px] text-inkFaint">
                          {displayMacroId
                            ? buttonMacro?.name ?? displayMacroId
                            : deviceText(button.action)}
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="rounded-xl border border-line bg-panel/50 p-3">
                <div className="text-[10px] uppercase tracking-[0.14em] text-inkFaint">
                  {t("Current binding")}
                </div>
                <div className="mt-1 min-w-0 break-words text-xs font-semibold text-ink">
                  {deviceText(selectedButtonView?.label ?? t("Physical button"))}
                </div>
                {boundMacroId ? (
                  <>
                    <div className="mt-1 text-[11px] text-accent">
                      {boundMacro
                        ? boundMacro.name
                        : t("Missing macro: {id}", { id: boundMacroId })}
                    </div>
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <span className="rounded-md border border-accent/40 bg-accent/10 px-2 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-accent">
                        {t("Assigned")}
                      </span>
                      <Button
                        type="button"
                        variant="ghost"
                        onClick={unbindMacro}
                        className="px-2.5 py-1.5 text-[11px]"
                      >
                        {t("Unbind")}
                      </Button>
                    </div>
                  </>
                ) : (
                  <div className="mt-1 text-[11px] text-inkFaint">
                    {t("Hardware action: {action}", {
                      action: deviceText(selectedButtonView?.action ?? "Unassigned"),
                    })}
                  </div>
                )}
              </div>

              <div className="rounded-xl border border-line bg-card/70 p-3">
                <div className="text-[10px] uppercase tracking-[0.14em] text-inkFaint">
                  {t("Assign macro")}
                </div>
                <div className="mt-1 min-w-0 break-words text-xs font-semibold text-ink">
                  {selectedSaved ? selectedSaved.name : t("No macro selected")}
                </div>
                <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
                  {selectedSaved
                    ? alreadyBound
                      ? t("This macro is already assigned to the selected button.")
                      : t("Assigns the selected macro to the chosen physical button.")
                    : t("Select a saved macro above, then assign it to a physical button.")}
                </p>
                <Button
                  type="button"
                  variant="primary"
                  icon={<Layers size={15} />}
                  onClick={bindMacro}
                  disabled={!canBind}
                  className="mt-2 w-full"
                >
                  {!selectedSaved
                    ? t("Select a macro first")
                    : alreadyBound
                      ? t("Assigned")
                      : boundMacroId
                        ? t("Replace assignment")
                        : t("Assign to button")}
                </Button>
              </div>
            </div>
          ) : (
            <p className="text-[11px] leading-relaxed text-inkFaint">
              {t("Connect a mouse to bind macros to physical buttons.")}
            </p>
          )}
        </Card>

        <div ref={editorCardRef}>
        <Card>
          <SectionTitle
            icon={<Pencil size={16} />}
            title={selectedId ? t("Edit macro") : t("New macro")}
            subtitle={t("Steps run in order; delay is the pause after each step.")}
          />
          {libraryLocked ? (
            <p className="rounded-xl border border-line bg-panel/50 px-3 py-2 text-[11px] leading-relaxed text-inkFaint">
              {t("Macro library is read-only until the file is repaired.")}
            </p>
          ) : (
            <div className="flex min-w-0 flex-col gap-3">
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
                <div className="grid grid-cols-2 gap-1.5">
                  {modeOptions.map((option) => {
                    const active = option.value === draft.mode;
                    return (
                      <button
                        key={option.value}
                        type="button"
                        aria-pressed={active}
                        onClick={() => changeMode(option.value)}
                        className={cn(
                          "min-w-0 rounded-lg border px-2 py-1.5 text-[11px] font-semibold leading-tight transition-colors",
                          active
                            ? "border-accent/70 bg-accent/15 text-accent"
                            : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
                        )}
                      >
                        {option.label}
                      </button>
                    );
                  })}
                </div>
                <p className="mt-1.5 text-[10px] leading-relaxed text-inkFaint">{modeHelp}</p>
              </div>

              {draft.mode === "sequence" ? (
                <div>
                  <div className="mb-1.5 text-[11px] text-inkFaint">{t("Phase")}</div>
                  <div className="grid grid-cols-3 gap-1.5">
                    {phaseOptions.map((option) => {
                      const active = option.value === phase;
                      return (
                        <button
                          key={option.value}
                          type="button"
                          aria-pressed={active}
                          onClick={() => {
                            setPhase(option.value);
                            setCapturingKeyIndex(null);
                          }}
                          className={cn(
                            "min-w-0 rounded-lg border px-1.5 py-1.5 text-[11px] font-semibold leading-tight transition-colors",
                            active
                              ? "border-accent/70 bg-accent/15 text-accent"
                              : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
                          )}
                        >
                          {option.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ) : null}

              <div className="min-w-0">
                <div className="mb-1.5 flex items-center justify-between gap-2">
                  <span className="text-[11px] text-inkFaint">
                    {t("Steps")}
                    <span className="ml-1.5 font-mono text-[10px] text-inkMuted">
                      {activeSteps.length}
                    </span>
                  </span>
                  <button
                    type="button"
                    onClick={cleanCurrent}
                    disabled={activeSteps.length === 0}
                    className={miniButtonClass}
                  >
                    {t("Clean delays")}
                  </button>
                </div>

                {activeSteps.length === 0 ? (
                  <p className="rounded-xl border border-dashed border-line px-3 py-3 text-[11px] text-inkFaint">
                    {t("No steps yet. Add a key, mouse button, scroll, delay or text step.")}
                  </p>
                ) : (
                  <div className="flex min-w-0 flex-col gap-2">
                    {activeSteps.map((step, index) => {
                      const stepDelay = step.kind === "delay" ? step.delayMs : step.delayMs;
                      return (
                        <div
                          key={`${step.kind}-${index}`}
                          className="min-w-0 rounded-xl border border-line bg-card/80 p-2.5"
                        >
                          <div className="mb-2 flex min-w-0 items-center justify-between gap-2">
                            <div className="flex min-w-0 items-center gap-2">
                              <span className="font-mono text-[10px] text-inkFaint">
                                {String(index + 1).padStart(2, "0")}
                              </span>
                              <span className="truncate rounded-md border border-line bg-panel/70 px-2 py-0.5 text-[10px] font-semibold uppercase tracking-[0.12em] text-accent">
                                {stepKindLabel(step)}
                              </span>
                            </div>
                            <div className="flex shrink-0 items-center gap-0.5">
                              <button
                                type="button"
                                onClick={() => moveStep(index, -1)}
                                disabled={index === 0}
                                title={t("Move up")}
                                className="rounded-md p-1 text-inkFaint transition-colors hover:bg-panel hover:text-ink disabled:opacity-30"
                              >
                                <ArrowUp size={13} />
                              </button>
                              <button
                                type="button"
                                onClick={() => moveStep(index, 1)}
                                disabled={index === activeSteps.length - 1}
                                title={t("Move down")}
                                className="rounded-md p-1 text-inkFaint transition-colors hover:bg-panel hover:text-ink disabled:opacity-30"
                              >
                                <ArrowDown size={13} />
                              </button>
                              <button
                                type="button"
                                onClick={() => removeStep(index)}
                                title={t("Remove step")}
                                className="rounded-md p-1 text-inkFaint transition-colors hover:bg-danger/10 hover:text-danger"
                              >
                                <Trash2 size={13} />
                              </button>
                            </div>
                          </div>

                          {isKeyStep(step) ? (
                            <div className="flex min-w-0 flex-col gap-2">
                              <div className="break-all font-mono text-xs text-ink">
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
                            <div className="grid grid-cols-3 gap-1.5">
                              {MOUSE_BUTTONS.map((button) => (
                                <button
                                  key={button}
                                  type="button"
                                  onClick={() =>
                                    updateStep(index, (current) =>
                                      current.kind === "button"
                                        ? { ...current, action: button }
                                        : current,
                                    )
                                  }
                                  className={cn(
                                    "min-w-0 truncate rounded-lg border px-1.5 py-1 text-[10px] font-semibold transition-colors",
                                    step.action === button
                                      ? "border-accent/70 bg-accent/15 text-accent"
                                      : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
                                  )}
                                >
                                  {mouseButtonShort(button)}
                                </button>
                              ))}
                            </div>
                          ) : null}

                          {step.kind === "text" ? (
                            <div>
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
                              <p className="mt-1 text-[10px] leading-relaxed text-inkFaint">
                                {t("Text supports printable US ASCII, tab and newline.")}
                              </p>
                            </div>
                          ) : null}

                          {step.kind === "delay" ? (
                            <label className="flex items-center justify-between gap-3 text-[11px] text-inkFaint">
                              {t("Standalone pause")}
                              <input
                                type="number"
                                min={0}
                                max={65535}
                                value={step.delayMs}
                                onChange={(event) => {
                                  const delayMs = clampDelay(event.target.value);
                                  updateStep(index, (current) => ({ ...current, delayMs }));
                                }}
                                className={stepInputClass}
                              />
                            </label>
                          ) : (
                            <label className="mt-2 flex items-center justify-between gap-3 text-[11px] text-inkFaint">
                              {t("Delay after step (ms)")}
                              <input
                                type="number"
                                min={0}
                                max={65535}
                                value={stepDelay}
                                onChange={(event) => {
                                  const delayMs = clampDelay(event.target.value);
                                  updateStep(index, (current) => ({ ...current, delayMs }));
                                }}
                                className={stepInputClass}
                              />
                            </label>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}

                <div className="mt-2">
                  <div className="mb-1.5 text-[11px] text-inkFaint">{t("Add step")}</div>
                  <div className="flex flex-wrap gap-1.5">
                    {(
                      [
                        ["key", t("Key tap")],
                        ["keyDown", t("Key down")],
                        ["keyUp", t("Key up")],
                        ["button", t("Mouse button")],
                        ["scroll", t("Scroll")],
                        ["delay", t("Delay")],
                        ["text", t("Text")],
                      ] as Array<[StepKind, string]>
                    ).map(([kind, label]) => (
                      <button
                        key={kind}
                        type="button"
                        onClick={() => addStep(kind)}
                        className={miniButtonClass}
                      >
                        <Plus size={12} />
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              {draftErrorText ? (
                draftTouched ? (
                  <p className="rounded-xl border border-warning/35 bg-warning/5 px-3 py-2 text-[11px] leading-relaxed text-warning">
                    {draftErrorText}
                  </p>
                ) : (
                  <p className="text-[10px] leading-relaxed text-inkFaint">{draftErrorText}</p>
                )
              ) : null}

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  variant="primary"
                  icon={<Save size={15} />}
                  onClick={() => void saveChanges()}
                  disabled={!dirty || !canSave}
                  className="min-w-0 flex-1"
                >
                  {t("Save macro")}
                </Button>
                {draft.id ? (
                  <Button
                    type="button"
                    variant="ghost"
                    icon={<Play size={14} />}
                    onClick={() => void call(api.playMacro(draft.id))}
                    disabled={Boolean(draftError)}
                    title={t("Test playback")}
                  >
                    {t("Play")}
                  </Button>
                ) : null}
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
          )}
        </Card>
        </div>

        <Card>
          <SectionTitle
            icon={<Circle size={16} />}
            title={t("Recording")}
            subtitle={t("Capture keys, mouse buttons and wheel input passively.")}
          />
          <div className="mb-2">
            <div className="mb-1.5 text-[11px] text-inkFaint">{t("Recording delay mode")}</div>
            <Segmented<RecordDelayChoice>
              value={recordDelayChoice}
              options={[
                { value: "actual", label: t("Actual delays") },
                { value: "fixed", label: t("Fixed delay") },
              ]}
              onChange={setRecordDelayChoice}
              disabled={recording}
            />
            {recordDelayChoice === "fixed" ? (
              <label className="mt-2 flex items-center justify-between gap-3 text-[11px] text-inkFaint">
                {t("Fixed delay (ms)")}
                <input
                  type="number"
                  min={0}
                  max={65535}
                  value={fixedDelay}
                  disabled={recording}
                  onChange={(event) => setFixedDelay(clampDelay(event.target.value))}
                  className={stepInputClass}
                />
              </label>
            ) : null}
          </div>
          <div className="flex gap-2">
            <Button
              type="button"
              variant={recording ? "primary" : "ghost"}
              icon={<Circle size={14} />}
              onClick={startRecording}
              disabled={recording || libraryLocked}
              className="min-w-0 flex-1"
            >
              {t("Record")}
            </Button>
            <Button
              type="button"
              variant={recording ? "danger" : "ghost"}
              icon={<Square size={13} />}
              onClick={() => void call(api.stopMacroRecording())}
              disabled={!recording}
              className="min-w-0 flex-1"
            >
              {t("Stop")}
            </Button>
          </div>
          <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
            {recording
              ? t("Recording input. Press Pause to finish without capturing a click.")
              : t("Global input can contain sensitive text. Recorded steps stay local until you save.")}
          </p>
          {macroState?.input.message ? (
            <p className="mt-2 rounded-xl border border-danger/30 bg-danger/5 px-3 py-2 text-[11px] leading-relaxed text-danger">
              {macroState.input.permissionDenied
                ? t("Macro recording needs optional input access. The LX-Hub-Next package installs the udev rule automatically; reconnect the mouse after installing or updating.")
                : t("Input recording is unavailable on this system.")}
            </p>
          ) : null}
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
            className="w-full"
          >
            {spyEnabled ? t("Disable Button Spy") : t("Enable Button Spy")}
          </Button>
          {spyEnabled ? (
            <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
              {t("Click a physical mouse button while Button Spy is on to pick it.")}
            </p>
          ) : null}
          {macroState?.input.message && !spyEnabled ? (
            <p className="mt-2 text-[11px] leading-relaxed text-danger">
              {t("Button Spy needs optional input access; the package udev rule grants it automatically. Reconnect the mouse after installing or updating.")}
            </p>
          ) : null}
        </Card>

        {macroState && needsInputAccess ? (
          <Card className="border-warning/30 bg-warning/5">
            <p className="text-xs font-semibold text-warning">{t("Playback permissions")}</p>
            <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
              {t("Basic mouse controls and button assignments work through HID++ over hidraw. Software macros and recording use optional virtual input.")}
            </p>
            <p className="mt-1 text-[11px] leading-relaxed text-inkFaint">
              {t("Optional input access is installed automatically by the LX-Hub-Next package udev rule; reconnect the mouse after installing or updating.")}
            </p>
            {macroState.input.message ? (
              <p className="mt-1 break-words font-mono text-[10px] leading-relaxed text-inkFaint">
                {t("Trigger input")}: {deviceText(macroState.input.message)}
              </p>
            ) : null}
            {macroState.uinput.message ? (
              <p className="mt-1 break-words font-mono text-[10px] leading-relaxed text-inkFaint">
                {t("Virtual input")}: {deviceText(macroState.uinput.message)}
              </p>
            ) : null}
            {macroState.trigger.message ? (
              <p className="mt-1 break-words font-mono text-[10px] leading-relaxed text-inkFaint">
                {deviceText(macroState.trigger.message)}
              </p>
            ) : null}
          </Card>
        ) : null}
      </LeftPanel>

      <Stage>
        {device?.connected ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-5 overflow-y-auto px-6 py-6">
            <MouseSvg
              spots={device.spots}
              buttons={layerButtons}
              selected={activeBindButton}
              onSelect={(button) => setBindButton(button)}
              modelId={import.meta.env.DEV ? device.modelId : undefined}
              photoUrl={device.visual.photoUrl}
              visual={device.visual}
              spyButtons={spyEnabled ? spyButtons : []}
              className="h-[clamp(220px,42vh,340px)] w-auto max-w-full"
            />
            <div className="w-full max-w-xl rounded-2xl border border-accent/30 bg-card/80 px-5 py-4 text-center">
              <div className="text-[10px] uppercase tracking-[0.2em] text-inkFaint">
                {selectedSaved ? t("Selected macro") : t("No macro selected")}
              </div>
              <div className="mt-1 break-words text-sm font-semibold text-ink">
                {selectedSaved ? selectedSaved.name : t("Choose a macro from the list")}
                <span className="mx-2 text-inkFaint">→</span>
                <span className="text-accent">
                  {deviceText(selectedButtonView?.label ?? t("Physical button"))}
                </span>
              </div>
              <div className="mt-2 text-[11px] text-inkMuted">
                {boundMacroId ? (
                  <>
                    {t("Current binding")}:{" "}
                    <span className="font-semibold text-accent">
                      {boundMacro ? boundMacro.name : t("Missing macro: {id}", { id: boundMacroId })}
                    </span>
                  </>
                ) : (
                  <>
                    {t("Hardware action: {action}", {
                      action: deviceText(selectedButtonView?.action ?? "Unassigned"),
                    })}
                  </>
                )}
              </div>
              <div className="mt-3 flex items-center justify-center gap-2 text-[11px] text-inkMuted">
                {spyEnabled ? (
                  <>
                    <Eye size={13} />
                    {spyButtons.length > 0
                      ? t("Pressed buttons: {buttons}", { buttons: spyButtons.join(", ") })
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
