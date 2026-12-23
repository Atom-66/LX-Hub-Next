import type { ButtonHTMLAttributes, ReactNode } from "react";

/** Joins conditional class names. */
export function cn(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(" ");
}

export function Card({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return <div className={cn("card p-4", className)}>{children}</div>;
}

export function SectionTitle({
  icon,
  title,
  subtitle,
  right,
}: {
  icon?: ReactNode;
  title: string;
  subtitle?: string;
  right?: ReactNode;
}) {
  return (
    <div className="mb-3 flex items-start justify-between gap-3">
      <div className="flex min-w-0 items-start gap-2.5">
        {icon ? <div className="icon-tile">{icon}</div> : null}
        <div>
          <h2 className="text-sm font-semibold tracking-wide text-ink">{title}</h2>
          {subtitle ? (
            <p className="mt-0.5 text-xs leading-relaxed text-inkFaint">{subtitle}</p>
          ) : null}
        </div>
      </div>
      {right}
    </div>
  );
}

type ButtonVariant = "primary" | "ghost" | "subtle" | "danger";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  icon?: ReactNode;
}

const BUTTON_STYLES: Record<ButtonVariant, string> = {
  primary: "bg-accent text-void hover:bg-accentSoft shadow-glow",
  ghost:
    "border border-line bg-panel/70 text-ink hover:border-accent/60 hover:text-accent",
  subtle: "bg-card text-inkMuted hover:text-ink",
  danger: "border border-danger/40 text-danger hover:bg-danger/10",
};

export function Button({
  variant = "ghost",
  icon,
  children,
  className,
  ...rest
}: ButtonProps) {
  return (
    <button
      {...rest}
      className={cn(
        "inline-flex items-center justify-center gap-2 rounded-xl px-3.5 py-2 text-sm font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40",
        BUTTON_STYLES[variant],
        className,
      )}
    >
      {icon}
      {children}
    </button>
  );
}

export interface SegmentedOption<T extends string | number> {
  value: T;
  label: string;
}

export function Segmented<T extends string | number>({
  value,
  options,
  onChange,
  disabled,
  className,
}: {
  value: T;
  options: Array<SegmentedOption<T>>;
  onChange: (value: T) => void;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("flex flex-wrap gap-2", className)}>
      {options.map((option) => {
        const active = option.value === value;
        return (
          <button
            key={String(option.value)}
            type="button"
            disabled={disabled}
            onClick={() => onChange(option.value)}
            className={cn(
              "rounded-lg border px-3 py-1.5 text-xs font-semibold tracking-wide transition-colors",
              active
                ? "border-accent/70 bg-accent/15 text-accent"
                : "border-line bg-panel/60 text-inkMuted hover:border-lineStrong hover:text-ink",
              disabled && "cursor-not-allowed opacity-40",
            )}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

export function Pill({
  icon,
  children,
  tone = "default",
  className,
}: {
  icon?: ReactNode;
  children: ReactNode;
  tone?: "default" | "accent" | "success" | "danger";
  className?: string;
}) {
  const toneClass =
    tone === "accent"
      ? "border-accent/40 bg-accent/10 text-accent"
      : tone === "success"
        ? "border-success/30 bg-success/10 text-success"
        : tone === "danger"
          ? "border-danger/30 bg-danger/10 text-danger"
          : "text-inkMuted";
  return (
    <span className={cn("pill", toneClass, className)}>
      {icon}
      {children}
    </span>
  );
}

/** A small labelled row used on the stage panels. */
export function EmptyState({
  icon,
  title,
  hint,
}: {
  icon?: ReactNode;
  title: string;
  hint?: string;
}) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center">
      {icon ? <div className="icon-tile h-12 w-12 rounded-2xl">{icon}</div> : null}
      <p className="text-sm font-medium text-inkMuted">{title}</p>
      {hint ? <p className="max-w-sm text-xs leading-relaxed text-inkFaint">{hint}</p> : null}
    </div>
  );
}

/** The 3-pane page wrapper: a settings panel on the left, stage on the right. */
export function Page({ children }: { children: ReactNode }) {
  return <div className="flex h-full min-h-0">{children}</div>;
}

export function LeftPanel({ children }: { children: ReactNode }) {
  return (
    <aside className="flex w-[360px] shrink-0 flex-col gap-4 overflow-y-auto border-r border-line bg-panel/60 p-5">
      {children}
    </aside>
  );
}

export function Stage({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <section
      className={cn(
        "stage-spotlight relative flex min-w-0 flex-1 flex-col overflow-hidden",
        className,
      )}
    >
      {children}
    </section>
  );
}

export function Metric({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="rounded-xl border border-line bg-card/70 px-4 py-3">
      <div className="text-[10px] uppercase tracking-widest text-inkFaint">{label}</div>
      <div className="mt-1 font-mono text-sm font-semibold text-ink">{value}</div>
    </div>
  );
}

/** An accessible on/off toggle styled for the dark hardware-studio palette. */
export function Switch({
  checked,
  onChange,
  disabled,
  label,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors",
        checked ? "border-accent bg-accent/80" : "border-lineStrong bg-card",
        disabled && "cursor-not-allowed opacity-40",
      )}
    >
      <span
        className={cn(
          "inline-block h-4 w-4 rounded-full bg-ink shadow transition-transform",
          checked ? "translate-x-[22px]" : "translate-x-[3px]",
        )}
      />
    </button>
  );
}
