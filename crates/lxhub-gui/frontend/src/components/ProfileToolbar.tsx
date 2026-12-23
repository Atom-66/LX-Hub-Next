import { useState, type ReactNode } from "react";
import { Pencil, Plus, RotateCcw, Save, Trash2 } from "lucide-react";

import { useLanguage } from "../i18n";
import { Button, Card, Pill, SectionTitle, cn } from "./ui";

/** Minimal profile shape shared by mouse onboard profiles and audio EQ profiles. */
export interface ToolbarProfile {
  id: string;
  name: string;
  isBuiltin: boolean;
  isActive: boolean;
}

type NameDialog = { mode: "save" } | { mode: "edit"; id: string };
type Confirm =
  | { kind: "delete"; id: string; name: string }
  | { kind: "reset"; id: string; name: string }
  | { kind: "restore" };

interface ProfileToolbarProps {
  icon?: ReactNode;
  title: string;
  subtitle?: string;
  profiles: ToolbarProfile[];
  dirty?: boolean;
  dense?: boolean;
  disabled?: boolean;
  saveNewDisabled?: boolean;
  deleteDisabled?: boolean;
  saveNewLabel?: string;
  restoreConfirmText?: string;
  footer?: ReactNode;
  onSelect: (profile: ToolbarProfile) => void;
  onSaveNew?: (name: string) => void;
  onEdit?: (profile: ToolbarProfile, name: string) => void;
  onUpdate?: () => void;
  onDelete?: (profile: ToolbarProfile) => void;
  onReset?: (profile: ToolbarProfile) => void;
  onRestoreDefaults?: () => void;
}

export function ProfileToolbar({
  icon,
  title,
  subtitle,
  profiles,
  dirty = false,
  dense = false,
  disabled = false,
  saveNewDisabled = false,
  deleteDisabled = false,
  saveNewLabel,
  restoreConfirmText,
  footer,
  onSelect,
  onSaveNew,
  onEdit,
  onUpdate,
  onDelete,
  onReset,
  onRestoreDefaults,
}: ProfileToolbarProps) {
  const { t } = useLanguage();
  const [dialog, setDialog] = useState<NameDialog | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [nameDraft, setNameDraft] = useState("");
  const active = profiles.find((profile) => profile.isActive) ?? null;
  const customActive = active && !active.isBuiltin ? active : null;
  const displayName = (profile: ToolbarProfile) =>
    profile.isBuiltin
      ? profile.name === "Flat"
        ? t("Flat")
        : profile.name === "Bass"
          ? t("Bass")
          : profile.name === "Voice"
            ? t("Voice")
            : profile.name
      : profile.name;

  const closeDialog = () => {
    setDialog(null);
    setNameDraft("");
  };

  const submitDialog = () => {
    const name = nameDraft.trim();
    if (!name || !dialog) return;
    if (dialog.mode === "save") {
      onSaveNew?.(name);
    } else if (onEdit) {
      const profile = profiles.find((item) => item.id === dialog.id);
      if (profile) onEdit(profile, name);
    }
    closeDialog();
  };

  const acceptConfirm = () => {
    if (!confirm) return;
    if (confirm.kind === "delete" && onDelete) {
      const profile = profiles.find((item) => item.id === confirm.id);
      if (profile) onDelete(profile);
    } else if (confirm.kind === "reset" && onReset) {
      const profile = profiles.find((item) => item.id === confirm.id);
      if (profile) onReset(profile);
    } else if (confirm.kind === "restore") {
      onRestoreDefaults?.();
    }
    setConfirm(null);
  };

  const buttonClass = dense ? "justify-start px-2.5 py-1.5 text-xs" : undefined;
  return (
    <Card className={dense ? "!rounded-xl !bg-card/70 !p-3.5" : undefined}>
      <SectionTitle
        icon={icon}
        title={title}
        subtitle={subtitle}
        right={
          // Always reserve the badge height/width so toggling `dirty` while a
          // slider is dragged never reflows the heading.
          <Pill tone="accent" className={dirty ? undefined : "invisible"} aria-hidden={!dirty}>
            {t("Unsaved changes")}
          </Pill>
        }
      />
      <div className="flex flex-wrap gap-1.5">
        {profiles.map((profile) => {
          const activeProfile = profile.id === active?.id;
          return (
            <button
              key={profile.id}
              type="button"
              aria-pressed={activeProfile}
              disabled={disabled}
              onClick={() => {
                if (!activeProfile) onSelect(profile);
              }}
              className={cn(
                "inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40",
                activeProfile
                  ? "border-accent/70 bg-accent/15 text-accent"
                  : "border-lineStrong bg-panel/60 text-ink hover:border-accent/50 hover:text-accentSoft",
              )}
            >
              <span className="max-w-[130px] truncate">
                {displayName(profile)}
              </span>
              <span
                className={cn(
                  "rounded border px-1 py-0.5 font-mono text-[9px] font-medium",
                  profile.isBuiltin
                    ? "border-lineStrong bg-panel/70 text-inkMuted"
                    : "border-accent/30 bg-accent/10 text-accent",
                )}
              >
                {profile.isBuiltin ? t("Built-in") : t("Custom")}
              </span>
            </button>
          );
        })}
      </div>

      <div className="mt-3 grid grid-cols-2 gap-2">
        {onSaveNew ? (
          <Button
            variant="ghost"
            className={buttonClass}
            disabled={disabled || saveNewDisabled}
            icon={<Plus size={14} />}
            onClick={() => {
              setConfirm(null);
              setDialog({ mode: "save" });
              setNameDraft("");
            }}
          >
            {saveNewLabel ?? t("Save as new")}
          </Button>
        ) : null}
        {onEdit && customActive ? (
          <Button
            variant="ghost"
            className={buttonClass}
            disabled={disabled || !customActive}
            icon={<Pencil size={14} />}
            onClick={() => {
              if (!customActive) return;
              setConfirm(null);
              setDialog({ mode: "edit", id: customActive.id });
              setNameDraft(customActive.name);
            }}
          >
            {t("Edit / Rename")}
          </Button>
        ) : null}
        {onUpdate && customActive ? (
          <Button
            variant="ghost"
            className={buttonClass}
            disabled={disabled || !customActive || !dirty}
            icon={<Save size={14} />}
            onClick={() => onUpdate()}
          >
            {t("Update saved")}
          </Button>
        ) : null}
        {onDelete && customActive ? (
          <Button
            variant="danger"
            className={buttonClass}
            disabled={disabled || deleteDisabled || !customActive}
            icon={<Trash2 size={14} />}
            onClick={() => {
              if (!customActive) return;
              setDialog(null);
              setConfirm({
                kind: "delete",
                id: customActive.id,
                name: displayName(customActive),
              });
            }}
          >
            {t("Delete")}
          </Button>
        ) : null}
        {onReset && customActive ? (
          <Button
            variant="ghost"
            className={buttonClass}
            disabled={disabled || !active}
            icon={<RotateCcw size={14} />}
            onClick={() => {
              if (!active) return;
              setDialog(null);
              setConfirm({
                kind: "reset",
                id: active.id,
                name: displayName(active),
              });
            }}
          >
            {t("Reset profile")}
          </Button>
        ) : null}
        {onRestoreDefaults ? (
          <Button
            variant="ghost"
            className={buttonClass}
            disabled={disabled}
            icon={<RotateCcw size={14} />}
            onClick={() => {
              setDialog(null);
              setConfirm({ kind: "restore" });
            }}
          >
            {t("Restore all presets")}
          </Button>
        ) : null}
      </div>

      {footer ? (
        <div className="mt-2 text-[11px] text-inkFaint">{footer}</div>
      ) : null}

      {dialog ? (
        <div className="mt-3 rounded-xl border border-line bg-panel/70 p-3">
          <div className="text-[10px] uppercase tracking-widest text-inkFaint">
            {dialog.mode === "save" ? t("New profile") : t("Edit / Rename")}
          </div>
          <input
            autoFocus
            value={nameDraft}
            spellCheck={false}
            onChange={(event) => setNameDraft(event.target.value)}
            placeholder={t("Profile name")}
            aria-label={t("Profile name")}
            className="mt-2 w-full rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60"
          />
          <div className="mt-2 grid grid-cols-2 gap-2">
            <Button variant="subtle" onClick={closeDialog}>
              {t("Cancel")}
            </Button>
            <Button
              variant="primary"
              disabled={nameDraft.trim().length === 0}
              onClick={submitDialog}
            >
              {dialog.mode === "save" ? t("Save") : t("Rename")}
            </Button>
          </div>
        </div>
      ) : null}

      {confirm ? (
        <div className="mt-3 rounded-xl border border-danger/40 bg-danger/5 p-3">
          <p className="text-xs text-inkMuted">
            {confirm.kind === "delete"
              ? t("Delete profile {name}? This cannot be undone.", {
                  name: confirm.name,
                })
              : confirm.kind === "reset"
                ? t(
                    "Reset {name} to default? Unsaved band changes are discarded.",
                    { name: confirm.name },
                  )
                : (restoreConfirmText ??
                  t(
                    "Restore default profiles? Custom profiles are deleted and built-in presets return to factory values.",
                  ))}
          </p>
          <div className="mt-2 grid grid-cols-2 gap-2">
            <Button variant="subtle" onClick={() => setConfirm(null)}>
              {t("Cancel")}
            </Button>
            <Button variant="danger"
            className={buttonClass} onClick={acceptConfirm}>
              {confirm.kind === "delete"
                ? t("Delete")
                : confirm.kind === "reset"
                  ? t("Reset")
                  : t("Restore")}
            </Button>
          </div>
        </div>
      ) : null}
    </Card>
  );
}
