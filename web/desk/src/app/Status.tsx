// Status as word, icon and tint together, never colour alone (the stack's design, "Status").
import type { ReactNode } from "react";
import { Icon, type IconName, STATUS_ICON } from "../design/Icon.tsx";

/** The stack's four status words, and `neutral` for a state without one: grey text. */
export type Tone = keyof typeof STATUS_ICON | "neutral";

const TINT: Record<Tone, string> = {
  critical: "bg-[var(--critical-fill)] text-[var(--critical)]",
  soon: "bg-[var(--soon-fill)] text-[var(--soon)]",
  done: "bg-[var(--done-fill)] text-[var(--done)]",
  info: "bg-[var(--info-fill)] text-[var(--info)]",
  neutral: "bg-[var(--fill)] text-[var(--text-2)]",
};

/** A status as a chip: its icon and word on the tint. `icon` overrides the status's own. */
export function StatusChip({
  tone,
  icon,
  className = "",
  children,
}: {
  tone: Tone;
  icon?: IconName;
  className?: string;
  children: ReactNode;
}) {
  const name = icon ?? (tone === "neutral" ? undefined : STATUS_ICON[tone]);
  return (
    <span
      className={`inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 text-callout font-semibold ${TINT[tone]} ${className}`}
    >
      {name ? <Icon name={name} size={14} /> : null}
      {children}
    </span>
  );
}

/**
 * A status's icon in running text, before its word; it takes the text's colour and is hidden
 * from screen readers, because the word says it.
 */
export function Mark({ tone, icon }: { tone?: Exclude<Tone, "neutral">; icon?: IconName }) {
  const name = icon ?? (tone ? STATUS_ICON[tone] : "info");
  return <Icon name={name} size={14} className="me-1 inline-block shrink-0 align-text-bottom" />;
}
