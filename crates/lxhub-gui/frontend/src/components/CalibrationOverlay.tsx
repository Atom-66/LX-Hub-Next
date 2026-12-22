import { useEffect, useRef, useState, type PointerEvent } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { MouseStage, type MouseSvgProps, type CalibrationGeometry } from "./MouseSvg";
import type { SpotView } from "../types";

type Point = [number, number];
type Handle = "anchor" | "badge";
interface Model {
  id: string;
  name: string;
  file_path: string;
  visual: { photo_url?: string | null; spots: SpotView[] };
}

export default function CalibrationOverlay({ stage, onClose }: { stage: MouseSvgProps; onClose: () => void }) {
  const [models, setModels] = useState<Model[]>([]);
  const [id, setId] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    invoke<Model[]>("list_calibration_models").then(list => {
      if (!current) return;
      setModels(list);
      setId(list.find(m => m.id === stage.modelId)?.id ?? list[0]?.id ?? "");
      if (!list.length) setError("No mouse descriptors found");
    }).catch(reason => { if (current) setError(String(reason)); });
    return () => { current = false; };
  }, [stage.modelId]);
  const model = models.find(m => m.id === id);
  const spots = model?.visual.spots ?? stage.spots;
  return <MouseStage key={id} {...stage} spots={spots} photoUrl={model ? model.visual.photo_url ?? null : stage.photoUrl}
    renderCalibration={geometry => <Editor {...geometry} spots={spots}
      model={model} models={models} choose={setId} error={error} selected={stage.selected} onClose={onClose}
      onSaved={rows => setModels(list => list.map(m => m.id === id ? { ...m, visual: { ...m.visual, spots: rows } } : m))} />} />;
}

interface Props extends CalibrationGeometry {
  model?: Model;
  models: Model[];
  choose: (id: string) => void;
  error: string;
  onSaved: (spots: SpotView[]) => void;
  spots: SpotView[];
  selected: number;
  onClose: () => void;
}

const bounded = (value: number, min: number, max: number) =>
  Math.round(Math.max(min, Math.min(max, value)) * 10) / 10;
const fixed = (value: number) => value.toFixed(1);

function Editor({ model, models, choose, error, onSaved, spots, mouseH, leftPad, rightPad, sideBadgeY, selected, onClose }: Props) {
  const [initial, setInitial] = useState(() => spots.map(spot => {
    const sideY = sideBadgeY.get(spot.button);
    const badge: Point = spot.badge ?? (sideY === undefined ? [spot.x, spot.y] : [-14.5, sideY * 100 / mouseH]);
    return { ...spot, badge };
  }));
  const [draft, setDraft] = useState(initial);
  const [button, select] = useState(initial.find(s => s.button === selected)?.button ?? initial[0]?.button);
  const active = draft.find(s => s.button === button);
  const [saving, setSaving] = useState(false);
  const dirty = draft.some((s, i) => s.x !== initial[i].x || s.y !== initial[i].y || s.badge.some((v, j) => v !== initial[i].badge[j]));
  const [status, setStatus] = useState("");
  useEffect(() => {
    if (!status) return;
    const timer = window.setTimeout(() => setStatus(""), 1600);
    return () => window.clearTimeout(timer);
  }, [status]);

  const drag = useRef<{ id: number; button: number; handle: Handle; dx: number; dy: number } | null>(null);
  function point(event: PointerEvent<SVGElement>) {
    const matrix = event.currentTarget.ownerSVGElement?.getScreenCTM();
    if (!matrix) return null;
    const p = new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse());
    return { x: p.x, y: p.y * 100 / mouseH };
  }
  function start(event: PointerEvent<SVGElement>, id: number, handle: Handle, [x, y]: Point) {
    const p = point(event);
    if (!p || saving || drag.current || event.button !== 0) return;
    select(id);
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { id: event.pointerId, button: id, handle, dx: x - p.x, dy: y - p.y };
  }
  function move(event: PointerEvent<SVGGElement>) {
    const d = drag.current;
    if (!d || d.id !== event.pointerId) return;
    const p = point(event);
    if (!p) return;
    const anchor = d.handle === "anchor";
    const x = bounded(p.x + d.dx, anchor ? 0 : -leftPad + 2.7, anchor ? 100 : 100 + rightPad - 2.7);
    const y = bounded(p.y + d.dy, 0, 100);
    setDraft(rows => rows.map(s => s.button !== d.button ? s : anchor ? { ...s, x, y } : { ...s, badge: [x, y] }));
  }
  async function save() {
    if (!model || saving) return;
    setSaving(true);
    try {
      const rows = draft.map(s => ({ ...s, x: Number(fixed(s.x)), y: Number(fixed(s.y)),
        badge: s.badge.map(v => Number(fixed(v))) as Point }));
      const message = await invoke<string>("save_calibration_spots", { modelId: model.id, spots: rows });
      setInitial(rows);
      setDraft(rows);
      onSaved(rows);
      setStatus(message);
    } catch (reason) {
      setStatus(String(reason));
    } finally {
      setSaving(false);
    }
  }
  async function copy() {
    const toml = draft.map(s => [
      "[[visual.spots]]", `button = ${s.button}`, `label = ${JSON.stringify(s.label).replace(/\x7f/g, "\\u007f")}`,
      `x = ${fixed(s.x)}`, `y = ${fixed(s.y)}`, `side = "${s.side}"`, `badge = [${s.badge.map(fixed).join(", ")}]`,
    ].join("\n")).join("\n\n");
    try {
      await navigator.clipboard.writeText(toml + "\n");
      setStatus("Copied!");
    } catch {
      setStatus("Copy failed");
    }
  }

  return <>
    <g style={{ touchAction: "none", userSelect: "none" }} onPointerMove={move}
      onLostPointerCapture={event => { if (drag.current?.id === event.pointerId) drag.current = null; }}>
      {draft.map(s => {
        const [bx, by] = s.badge;
        const cy = s.y * mouseH / 100;
        const badgeY = by * mouseH / 100;
        const color = s.button === button ? "#22d3ee" : "#cbd5e1";
        return <g key={s.button} cursor="grab">
          <line x1={s.x} y1={cy} x2={bx} y2={badgeY} stroke={color} strokeWidth=".65" />
          <g onPointerDown={e => start(e, s.button, "badge", s.badge)}>
            <circle cx={bx} cy={badgeY} r="2.7" fill="#101925" stroke={color} strokeWidth=".7" />
            <text x={bx} y={badgeY} dominantBaseline="central" textAnchor="middle" fill="white" fontSize="2.5">{s.button}</text>
          </g>
          <circle cx={s.x} cy={cy} r="1.1" fill="#fbbf24" stroke="#101925" strokeWidth=".35"
            onPointerDown={e => start(e, s.button, "anchor", [s.x, s.y])} />
        </g>;
      })}
    </g>
    {createPortal(<aside aria-label="Mouse calibration" className="fixed bottom-4 right-4 z-50 grid gap-2 rounded-xl border border-lineStrong bg-panel p-3 text-xs text-ink shadow-lg">
      <label>Model <select className="rounded border border-lineStrong bg-panel" value={model?.id ?? ""} disabled={saving || !models.length}
        onChange={e => { if (!dirty || window.confirm("Discard unsaved changes?")) choose(e.target.value); }}>
        {models.map(m => <option key={m.id} value={m.id}>{m.name}</option>)}
      </select></label>
      {error && <span role="alert">{error}</span>}
      <label>Spot <select className="rounded border border-lineStrong bg-panel" value={button ?? ""} onChange={e => select(Number(e.target.value))}>
        {draft.map(s => <option key={s.button} value={s.button}>{s.button} · {s.label}</option>)}
      </select></label>
      {active && <output className="font-mono">x {fixed(active.x)} · y {fixed(active.y)} · badge [{active.badge.map(fixed).join(", ")}]</output>}
      <div className="flex gap-3">
        <button className="rounded bg-accent px-2 py-1 text-black" disabled={!model || !dirty || saving} onClick={save}>Save changes</button>
        <button disabled={!active || saving} onClick={() => setDraft(rows => rows.map((s, i) => s.button === button ? initial[i] : s))}>Reset spot</button>
        <button disabled={!active} className="text-accent" onClick={copy} aria-live="polite">Copy TOML</button>
        <button onClick={onClose}>Close</button>
      </div>
      {(status || dirty) && <output aria-live="polite">{[dirty && "Unsaved changes", status].filter(Boolean).join(" · ")}</output>}
    </aside>, document.body)}
  </>;
}
