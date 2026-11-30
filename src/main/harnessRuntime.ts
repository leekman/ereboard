import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { pausedAgentsOfHive } from './agentKeys';
import { expandTilde } from './fs';
import { harnessKey, normalizeHome } from './harnessKey';
import type { RuntimeLike } from './harnessRegistry';
import type { HarnessConfig } from './config';
import { HiveManager } from './hive';
import { HookServer } from './hooks';
import { MemoryManager } from './memory';
import { MemoryReflector, type ReflectSettings } from './reflect';
import { ControlRegistry } from './control';
import { CircuitBreaker } from './breaker';
import { WorkerWakeWatchdog } from './workerWake';
import { CostLedgerTotals } from './costLifetime';

/** A live god-triggered ephemeral worker, tracked from spawn to teardown. */
export interface WorkerRec {
  workerId: string;       // hive agent id (`worker-<reqId>`)
  ptyId: string;          // hive-qualified PTY id (`pty-<key>-worker-<reqId>`)
  reqId: string;          // the spawn-request id
  name?: string;          // display name (for the worker tab)
  baseBranch: string;     // the branch its worktree was cut from (for ahead-of-base)
  spawnedAt: number;      // epoch ms
  releasing?: boolean;    // kill issued; awaiting teardownPty (skip re-processing)
}

/** A worker worktree that teardown PRESERVED because it held unintegrated work.
 *  Tracked so the GC sweep can reclaim it (+ its scratch dir) once the work lands
 *  in base or the worktree is removed by hand — see gcPreservedWorktrees(). */
export interface PreservedWorktree {
  workerId: string;
  wtPath: string;
  origCwd: string;        // the parent repo to run `git worktree remove` from
  subdir?: string;        // sub-project node_modules link to unlink before the gc check
  baseBranch: string;     // re-checked against this for "integrated yet?"
  scratchDir: string | null; // HIVE_ROOT/agents/<workerId> — removed alongside the worktree
  preservedAt: number;    // epoch ms
}

/** What the app running a hive is, written into the hive at start (see
 *  HiveManager.setRuntimeInfo and the `app-start` log event). */
export interface AppRuntimeInfo {
  version: string;
  packaged: boolean;
  appPath?: string;
}

/** A renderer sink: the subset of Electron.WebContents the runtime uses. */
export type RuntimeSink = Pick<Electron.WebContents, 'send' | 'isDestroyed'>;

/** App-global state a hive runtime needs, injected by the main process so the
 *  runtime itself never reads the global config's harnessHome or the window list. */
export interface RuntimeDeps {
  /** The floors (webContents) bound to THIS hive. Events never go anywhere else. */
  sinks: () => RuntimeSink[];
  /** The app config, read live (settings changes apply on the next read). */
  getConfig: () => HarnessConfig;
  /** The telemetry collector's OTLP URL (app-global), or null when it is off.
   *  Read at start(); index.ts must call `hive.setOtelEndpoint` again if the
   *  collector binds later. */
  otlpUrl: () => string | null;
  /** Standing goal of an agent of this hive (from the rosters under `home`).
   *  Optional: without it no goal is injected by the hook server. */
  standingGoal?: (home: string, agentId: string) => string | null;
  /** App identity for the hive's runtime info and `app-start` log line.
   *  Optional: omitted in tests, then neither is written. */
  appInfo?: () => AppRuntimeInfo;
}

/** Reflect tunables from config (defaults baked in so a config.json without the
 *  keys still gets sane values). Mirrors index.ts `reflectSettings()`. */
export function reflectSettingsFrom(c: HarnessConfig): ReflectSettings {
  return {
    enabled: c.reflectEnabled !== false,
    intervalMs: c.reflectIntervalMs ?? 1_800_000,
    byteTriggerPct: c.reflectByteTriggerPct ?? 50,
    sectionTrigger: c.reflectSectionTrigger ?? 50,
    recentKeep: c.reflectRecentKeep ?? 12,
    minBytes: c.reflectMinBytes ?? 16_384
  };
}

/**
 * Everything that belongs to ONE hive (one harness home): the hive manager, its
 * hook socket, memory + reflector loops, operator control, breaker, worker-wake
 * watchdog, cost totals and the per-hive bookkeeping maps. Several runtimes run
 * side by side, one per home; each emits only to the floors bound to it.
 */
export class HarnessRuntime implements RuntimeLike {
  readonly home: string;
  readonly key: string;
  readonly hive: HiveManager;
  readonly hookServer: HookServer;
  readonly memory: MemoryManager;
  readonly reflector: MemoryReflector;
  readonly control: ControlRegistry;
  readonly breaker: CircuitBreaker;
  readonly workerWake: WorkerWakeWatchdog;
  readonly costTotals: CostLedgerTotals;
  /** Live PTY id → its hive agent id, recorded at spawn. */
  readonly ptyToAgent = new Map<string, string>();
  /** Agent/pty id → its isolated git worktree path. */
  readonly worktreePaths = new Map<string, string>();
  /** id → the original repo cwd the worktree was created from. */
  readonly worktreeOrigins = new Map<string, string>();
  /** id → sub-project (relative POSIX) carrying a node_modules link to unlink. */
  readonly worktreeSubdirs = new Map<string, string>();
  /** Live ephemeral workers by id. */
  readonly liveWorkers = new Map<string, WorkerRec>();
  /** Preserved worker worktrees awaiting integration, keyed by worktree path. */
  readonly preservedWorktrees = new Map<string, PreservedWorktree>();

  private readonly timers = new Set<NodeJS.Timeout>();
  private readonly stopCallbacks: Array<() => void | Promise<void>> = [];
  private stopping: Promise<void> | null = null;

  constructor(home: string, private readonly deps: RuntimeDeps) {
    // Create the home first so normalizeHome resolves symlinks (realpath) the
    // same way the registry and harnessKey do once it exists.
    try { mkdirSync(resolve(expandTilde(home)), { recursive: true }); } catch { /* surfaced by start() */ }
    this.home = normalizeHome(home);
    this.key = harnessKey(this.home);
    const getHome = (): string => this.home;

    this.hive = new HiveManager(getHome, (channel, payload) => this.emit(channel, payload));
    this.control = new ControlRegistry();
    this.breaker = new CircuitBreaker(() => deps.getConfig().circuitBreaker ?? {});
    this.workerWake = new WorkerWakeWatchdog();
    this.hookServer = new HookServer(
      this.hive,
      (channel, payload) => { this.emit(channel, payload); },
      () => deps.getConfig(),
      this.control,
      this.breaker,
      (agentId) => deps.standingGoal?.(this.home, agentId) ?? null,
      (agentId, event, message) => this.workerWake.noteHook(agentId, event, message)
    );
    this.memory = new MemoryManager(getHome, () => {
      const c = deps.getConfig();
      return { enabled: c.semanticMemory !== false, model: c.embeddingModel ?? 'minilm' };
    });
    this.reflector = new MemoryReflector(
      getHome,
      () => deps.getConfig().defaultCommand ?? 'claude',
      () => this.memory.env(),
      () => reflectSettingsFrom(deps.getConfig()),
      (event) => { try { this.hive.appendLog(event); } catch { /* best-effort */ } }
    );
    this.costTotals = new CostLedgerTotals();
  }

  /** Send to this hive's floors only. True when at least one floor received it. */
  emit(channel: string, payload: unknown): boolean {
    let delivered = false;
    let sinks: RuntimeSink[];
    try { sinks = this.deps.sinks(); } catch { return false; }
    for (const wc of sinks) {
      try {
        if (wc.isDestroyed()) continue;
        wc.send(channel, payload);
        delivered = true;
      } catch { /* window tore down mid-send */ }
    }
    return delivered;
  }

  /** Register a per-hive timer; stop() clears it. */
  addTimer(t: NodeJS.Timeout): void {
    if (this.stopping) { clearTimeout(t); return; }
    this.timers.add(t);
  }

  /** Clear a timer registered with addTimer and forget it (a re-arm must not
   *  leave dead handles accumulating in the runtime). */
  clearTimer(t: NodeJS.Timeout): void {
    clearTimeout(t);
    this.timers.delete(t);
  }

  /** Number of live timers registered on this runtime (diagnostics/tests). */
  timerCount(): number {
    return this.timers.size;
  }

  /** Register a cleanup run once by stop() (after the runtime's own services). */
  onStop(fn: () => void | Promise<void>): void {
    this.stopCallbacks.push(fn);
  }

  /** Bootstrap the hive and start its per-hive services (router, hook socket,
   *  memory mine loop, reflector). Mirrors the per-hive part of index.ts
   *  bootstrapHiveServices(); app-global services and index.ts timers are not here. */
  async start(): Promise<void> {
    const c = this.deps.getConfig();
    this.hive.ensureHive();
    this.hive.refreshGeneratedDocs();
    const info = this.deps.appInfo?.();
    if (info) this.hive.setRuntimeInfo(info);
    this.hive.setOrchestratorMaySpawn(c.orchestratorMaySpawn === true);
    this.hive.setOtelEndpoint(this.deps.otlpUrl());
    if (info) {
      this.hive.appendLog({
        kind: 'app-start',
        version: info.version,
        packaged: info.packaged,
        appPath: info.appPath,
        exePath: process.execPath,
        electron: process.versions.electron,
        platform: process.platform
      });
    }
    this.control.replaceAutoDeliveryPauses(pausedAgentsOfHive(this.key, c.autoDeliveryPausedAgents ?? []));
    this.hive.startRouter();
    this.hookServer.start();
    this.memory.start();
    this.reflector.start();
  }

  /** Stop everything this runtime owns. Idempotent: a second call returns the
   *  first call's promise. Each step is best-effort so one failure never leaves
   *  the rest running. */
  stop(): Promise<void> {
    if (!this.stopping) this.stopping = this.doStop();
    return this.stopping;
  }

  private async doStop(): Promise<void> {
    const step = (label: string, fn: () => void): void => {
      try { fn(); } catch (e) { console.error(`[runtime ${this.key}] ${label}:`, e); }
    };
    for (const t of this.timers) clearTimeout(t); // clearTimeout clears intervals too
    this.timers.clear();
    step('stopRouter', () => this.hive.stopRouter());
    step('hookServer.stop', () => this.hookServer.stop());
    step('memory.stop', () => this.memory.stop());
    step('reflector.stop', () => this.reflector.stop());
    step('stopAllProxyBridges', () => this.hive.stopAllProxyBridges());
    const callbacks = this.stopCallbacks.splice(0);
    for (const fn of callbacks) {
      try { await fn(); } catch (e) { console.error(`[runtime ${this.key}] onStop:`, e); }
    }
  }
}
