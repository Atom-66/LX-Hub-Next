import { useEffect, useState } from "react";
import { Keyboard, Layers, Mouse } from "lucide-react";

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
import { keyTokenForCode, layerIndex, modifiersFromEvent } from "../keys";
import { useApp } from "../store";
import type { ActionOptionView, Layer } from "../types";

const LAYER_OPTIONS: Array<SegmentedOption<Layer>> = [
  { value: "primary", label: "Primary" },
  { value: "gshift", label: "G-Shift" },
];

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

export function AssignmentsPage() {
  const { state, dispatch, call } = useApp();
  const { device, selectedButton, layer } = state;
  const [recording, setRecording] = useState(false);

  // A device without G-Shift only ever edits the primary layer.
  const activeLayer: Layer = device && device.hasGshift ? layer : "primary";
  const activeLayerIndex = layerIndex(activeLayer);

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
      const modifiers = modifiersFromEvent(event);
      setRecording(false);
      void call(api.assignKeybind(selectedButton, activeLayerIndex, key, modifiers));
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recording, call, selectedButton, activeLayerIndex]);

  if (!device || !device.connected) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Mouse size={22} />}
            title="No mouse connected"
            hint="Connect a mouse to view its physical buttons and remap them."
          />
        </Stage>
      </Page>
    );
  }

  const layerButtons = activeLayer === "gshift" ? device.gshiftButtons : device.buttons;
  const selected =
    layerButtons.find((entry) => entry.button === selectedButton) ?? layerButtons[0];
  const selectedAction = selected?.action ?? "Unassigned";
  const groups = groupActions(device.actions);
  const assign = (token: string) => {
    void call(api.assignAction(selectedButton, activeLayerIndex, token));
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Mouse size={18} />}
          title="Assignments"
          subtitle="Select a physical button, then choose the action it fires."
        />

        {device.hasGshift ? (
          <Card>
            <SectionTitle icon={<Layers size={16} />} title="Layer" />
            <Segmented<Layer>
              value={activeLayer}
              options={LAYER_OPTIONS}
              onChange={(value) => dispatch({ type: "layer", payload: value })}
            />
            <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
              {activeLayer === "gshift"
                ? "G-Shift bindings fire while the G-Shift button is held."
                : "Primary bindings apply during normal use."}
            </p>
          </Card>
        ) : (
          <p className="rounded-xl border border-line bg-card/60 px-3 py-2.5 text-[11px] leading-relaxed text-inkFaint">
            This device has no G-Shift layer; every binding lives on the primary layer.
          </p>
        )}

        <Card>
          <SectionTitle icon={<Mouse size={16} />} title="Buttons" />
          <div className="flex flex-col gap-1.5">
            {layerButtons.map((button) => {
              const active = button.button === selectedButton;
              return (
                <button
                  key={button.button}
                  type="button"
                  onClick={() => dispatch({ type: "selectButton", payload: button.button })}
                  className={cn(
                    "flex items-center justify-between gap-3 rounded-xl border px-3 py-2 text-left text-sm transition-colors",
                    active
                      ? "border-accent/60 bg-accent/10"
                      : "border-line bg-panel/50 hover:border-lineStrong",
                  )}
                >
                  <span className={cn("font-medium", active ? "text-accent" : "text-ink")}>
                    {button.label}
                  </span>
                  <span className="truncate font-mono text-[11px] text-inkMuted">
                    {button.action}
                  </span>
                </button>
              );
            })}
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Layers size={16} />}
            title={`Action for ${selected?.label ?? "button"}`}
            subtitle="Tap an action to bind it instantly."
          />
          <div className="flex flex-col gap-3">
            {groups.map(([category, options]) => (
              <div key={category}>
                <div className="mb-1.5 text-[10px] font-semibold uppercase tracking-[0.18em] text-inkFaint">
                  {category}
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {options.map((option) => (
                    <button
                      key={option.token}
                      type="button"
                      title={option.label}
                      onClick={() => assign(option.token)}
                      className="truncate rounded-lg border border-line bg-panel/50 px-2.5 py-1.5 text-left text-xs font-medium text-inkMuted transition-colors hover:border-accent/60 hover:bg-accent/10 hover:text-accent"
                    >
                      {option.label}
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
            title="Keyboard shortcut"
            subtitle="Record a key combination to bind on this button."
          />
          <Button
            type="button"
            variant={recording ? "primary" : "ghost"}
            icon={<Keyboard size={15} />}
            onClick={() => setRecording((value) => !value)}
            className="w-full"
          >
            {recording ? "Press a key combination…" : "Record shortcut"}
          </Button>
          <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
            {recording
              ? "Capturing the next key press. Press Esc to cancel."
              : "Combinations with Ctrl, Alt, Shift or Super are supported, e.g. Ctrl+Shift+C."}
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-5 px-8 py-6">
          <MouseSvg
            spots={device.spots}
            buttons={layerButtons}
            selected={selectedButton}
            onSelect={(button) => dispatch({ type: "selectButton", payload: button })}
            photoUrl={device.photoUrl}
            className="h-[380px] w-auto max-w-full"
          />
          <div className="rounded-2xl border border-accent/30 bg-card/80 px-5 py-3 text-center">
            <div className="text-[10px] uppercase tracking-[0.2em] text-inkFaint">
              {activeLayer === "gshift" ? "G-Shift binding" : "Selected binding"}
            </div>
            <div className="mt-1 text-sm font-semibold text-ink">
              {selected?.label ?? `Button ${selectedButton}`}{" "}
              <span className="text-inkFaint">→</span>{" "}
              <span className="text-accent">{selectedAction}</span>
            </div>
          </div>
        </div>
      </Stage>
    </Page>
  );
}
