/**
 * TRIGGERS — every way the God orchestrator gets woken up without a human typing.
 *
 * This module is the single contract shared by main, preload and renderer. Three
 * trigger types live under one roof:
 *
 *   schedules  — recurring dispatched missions (the pre-existing `ScheduledMission`;
 *                still owned by config.missions, surfaced under Triggers)
 *   context    — auto-compaction / auto-clearing of agent terminal context
 *   org        — inbound peer messages from teammates' clone nodes (UI only for now)
 *
 * The org type admits an outside party, so it carries a `TriggerMode` gate.
 */

/* ────────────────────────────── behaviour gate ───────────────────────────── */

/**
 * How much an external sender is trusted.
 *
 *   strict              — every inbound message waits for the operator's approval.
 *   allow-all           — everything flows straight through: messages, directives
 *                         and communication alike.
 *   communication-only  — informational traffic flows; anything that asks the hive
 *                         to *act* (a directive) waits for approval.
 */
export type TriggerMode = 'strict' | 'allow-all' | 'communication-only';

export const TRIGGER_MODES: { value: TriggerMode; label: string; blurb: string }[] = [
  { value: 'strict', label: 'strict', blurb: 'Ask me before anything reaches the hive.' },
  { value: 'allow-all', label: 'allow all', blurb: 'Messages, directives and communication all flow.' },
  { value: 'communication-only', label: 'communication only', blurb: 'Chatter flows; directives need my approval.' }
];

export const DEFAULT_TRIGGER_MODE: TriggerMode = 'strict';

/* ──────────────────────────── context trigger ────────────────────────────── */

/**
 * One half of the context trigger (compact, or clear). Both the *message* sent to
 * the agent and the *conditions* that fire it are user-editable — that is the whole
 * point of surfacing this as a trigger rather than leaving it hardcoded.
 *
 * A run fires for an agent when BOTH conditions hold:
 *   - at least `everyMs` has elapsed since the last run, and
 *   - that agent's context is at least `minContextPct` full.
 * `minContextPct` of 0 disables the pressure gate (time alone fires it).
 */
export interface ContextRule {
  enabled: boolean;
  /** Minimum wall-clock gap between runs. */
  everyMs: number;
  /** Percent (0-100) of the context window that must be used before firing. */
  minContextPct: number;
  /**
   * Separate, lower bar for very large context windows (~1M tokens), where a
   * smaller *fraction* is still an enormous absolute amount of text.
   */
  minContextPctLargeWindow: number;
  /**
   * For `compact`: extra focus text appended to the provider's compaction command,
   * on the providers that read trailing text (codex and opencode ignore it, so it
   * is dropped for them rather than typed as stray input).
   *
   * For `clear`: a literal command that OVERRIDES the provider's own clear verb.
   * That override doubles as the escape hatch for providers we deliberately map to
   * nothing — Crush (palette-only), Copilot (print mode), and custom binaries —
   * where the operator knows their CLI and we don't.
   *
   * Empty string = send the provider's bare command.
   */
  message: string;
}

export interface ContextTriggerConfig {
  compact: ContextRule;
  clear: ContextRule;
}

/**
 * The focus text that has always ridden along with `/compact`. Preserved verbatim
 * as the default so upgrading users see no behaviour change beyond the cadence.
 */
export const DEFAULT_COMPACTION_FOCUS =
  'Keep the current task, recent decisions, open questions, and file paths in play. Drop resolved tangents.';

/**
 * Defaults are deliberately TWICE the old cadence and TWICE the previously
 * documented pressure bar.
 *
 * History: `main/config.ts` documented a 30% / 20% context gate that was never
 * actually implemented — every live agent got compacted on every tick, hourly.
 * This makes the gate real and sets it at 2x, so compaction now costs an agent
 * half as many interruptions.
 *
 * Auto-clear ships DISABLED. `/clear` is destructive — it discards context rather
 * than summarising it, and the codebase already gates the manual verb behind a
 * spoken confirm word. Turning it on is an explicit operator choice.
 */
export const DEFAULT_CONTEXT_TRIGGER: ContextTriggerConfig = {
  compact: {
    enabled: true,
    everyMs: 7_200_000, // 2h — was 1h
    minContextPct: 60, // was a documented-but-unenforced 30
    minContextPctLargeWindow: 40, // was a documented-but-unenforced 20
    message: DEFAULT_COMPACTION_FOCUS
  },
  clear: {
    enabled: false,
    everyMs: 7_200_000,
    minContextPct: 90,
    minContextPctLargeWindow: 80,
    message: ''
  }
};

/* ────────────────────────── organisation trigger ─────────────────────────── */

/**
 * Peer-to-peer messaging between teammates' installs. Each teammate runs their own
 * Ereboard; setting an org key lets their instance address yours.
 *
 * UI + persistence only for now — the transport service does not exist yet, so
 * nothing reads `apiKey` beyond the settings surfaces that display it.
 */
export interface OrgTriggerConfig {
  apiKey: string;
  enabled: boolean;
  mode: TriggerMode;
}

export const DEFAULT_ORG_TRIGGER: OrgTriggerConfig = {
  apiKey: '',
  enabled: false,
  mode: DEFAULT_TRIGGER_MODE
};

/** Copy shown under the org key field. Kept here so Settings and Triggers agree. */
export const CLONE_NODE_BLURB =
  'Set an organisation key and your teammates can message your clone node — the copy of '
  + 'Ereboard running on your machine. Each teammate runs their own, so an org key '
  + 'is how two installs find each other.';
