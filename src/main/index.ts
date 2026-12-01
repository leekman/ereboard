// MUST stay first: carries the pre-rename userData over before anything reads it.
import './legacyUserData';
import { app, BaseWindow, WebContentsView, clipboard, webContents, dialog, ipcMain, Menu, powerMonitor, powerSaveBlocker, screen, shell, Notification } from 'electron';
import { spawn } from 'node:child_process';
import {
  rmSync, existsSync, readFileSync, readdirSync, statSync, cpSync, writeFileSync,
  unlinkSync, mkdirSync, renameSync, lstatSync,
  readlinkSync, symlinkSync, realpathSync
} from 'node:fs';
import { randomUUID } from 'node:crypto';
import { join, resolve, sep, basename, dirname, isAbsolute, relative } from 'node:path';
import { homedir } from 'node:os';
import { PtyManager, type SpawnOptions } from './pty';
import { isSharedPtySpawn } from './ptyRouting';
import { resolveCommand as resolveCliCommand, isSafeCommandName } from './shellEnv';
import {
  readConfig, writeConfig, resetConfig, onConfigWritten, ensureHarnessHome, ensureClaudePermissionsAccepted,
  modelForRole, OPS_STANDUP_MISSION, HEARTBEAT_MISSION, COMPACT_MAINTENANCE_MISSION, type HarnessConfig, type ScheduledMission
} from './config';
import { listDir, readFileText, readFileBinary, writeFileText, statAbs, expandTilde } from './fs';
import { teardownPlan } from './ptyTeardown';
import { normalizeWeekly, weeklyDelayMs } from '../shared/weeklySchedule';
import {
  getBranch, runGit, getStatus, getLog, getBranches, getAheadBehind, isRepo, getDiff, mainRepoRoot,
  addWorktree, removeWorktree, worktreeHasUnintegratedWork, worktreeIsGcSafe,
  getLogGraph, getCommitFiles, getFileAtRev, compareRefs, listWorktrees, checkoutRef
} from './git';
import { readFloorScope, writeFloorScope, listTeams, saveTeam, touchTeam, forgetTeam } from './teamStore';
import { detectSubprojects, resolveWorkdir, rootHasManifest, type Subproject } from './subprojects';
import { resolveProjectInfo, worktreeCwd, type ProjectInfo } from './projectInfo';
import { linkWorktreeDeps, unlinkWorktreeDeps } from './worktreeDeps';
import type { AgentMeta, HiveMessage, HiveTask } from './hive';
import { HarnessRuntime, type WorkerRec } from './harnessRuntime';
import { HarnessRegistry } from './harnessRegistry';
import { harnessKey, normalizeHome } from './harnessKey';
import { decideFloorOpen, type FloorOpenChoice } from './floorOpen';
import { migratePausedAgents, withAutoDeliveryPaused, rekeyPausedAgents } from './agentKeys';
import { moveTargetTaken, mergeLastRun } from './hiveMove';
import { floorCloseWarning, hostCloseWarning } from './floorClose';
import { HostWindow, MIN_WIN, DEFAULT_WIN, BACKGROUND } from './hostWindow';
import { TabModel } from './tabModel';
import { serializeLayout, planRestore, type FloorLayout } from './floorLayout';
import { tabLabel, isOutside } from '../shared/tabs';
import { missionTargets, planLastRunMigration } from './missionTargets';
import type { BreakerInput } from './breaker';
import { CumulativeSampleGate, type UsageProvider } from './usage';
import type { MemoryStatus } from './memory';
import { KnowledgeManager } from './knowledge';
import { PersistStore } from './db';
import { readAgentUsage, readContextTokens, seedSessionTranscript, resolveSessionCwd, projectDir } from './transcript';
import { readConversation } from './conversation';
import { listIssues, listCIRuns } from './github';
import {
  DEFAULT_CONTEXT_TRIGGER, DEFAULT_ORG_TRIGGER,
  type ContextRule, type ContextTriggerConfig, type OrgTriggerConfig, type TriggerMode
} from '../shared/triggers';
import { TelemetryCollector } from './telemetry';
import { IntegrationBroker } from './integrationBroker';
import * as integrations from './integrations';
import { validateBaseUrl, buildAuthHeaders, resolveUpstreamUrl, secretRefFor, INTEGRATION_TEMPLATES } from '../shared/integrations';
import { RosterStore, listRepoRosters, readAllRosterAgents } from './roster';
import { migrateLegacyRoster } from './rosterMigration';
import { FloorRegistry, normalizeFloorRepo } from './floors';
import { runHiddenClaude } from './hiddenClaude';
import { releaseBackgroundSession } from './claudeBackground';
import { runAgentDraft, runTeamAnalysis, writeTeamHires, hiresDir, sanitizeAgentDraftInput, sanitizeTeamInput, TEAM_INPUT_CAPS } from './teamComposer';
import { buildTeamPrompt, type TeamPromptInput } from '../shared/teamPrompt';
import { buildWorkerLaunch } from './workerLaunch';
import { WORKER_WAKE_REPORT_MS, activityEvidenceAt, type WorkerWakeFacts } from './workerWake';
import { inboxNudgeText } from '../shared/hiveNudge';
import { ptyIdFor, isPtyIdOfHive } from '../shared/ptyIds';
import { resolveTerminalTheme } from '../shared/terminalTheme';
import { fetchHireManifest, readHireManifestFiles } from './hire';
import { parseHireDeepLink, type HireManifest } from '../shared/hire';
import { ClosingTimeController } from './closingTime';
import {
  argsWithAutoModeFlag,
  inferAgentProvider,
  isClaudeProvider,
  nonInteractiveEnvForProvider,
  providerPreset,
  installInfoForProvider,
  type AgentProvider
} from '../shared/agentProvider';
import { buildMissingCliScript, chooseInstallRung } from './cliInstall';
import { detectNodeVersion, nodeIsUsable, resolveNodeInstaller } from './nodeInstall';
import { toolCatalog, type ToolStatus } from '../shared/toolCatalog';
import { listLocalSkills, loadCatalog, installSkill, uninstallSkill, type LocalSkill } from './skills';
import { resolveRepoHarness } from './repoHarness';
import { harnessHomes, scanStorage, removeWorktrees, autoPurge } from './worktreeStorage';

/** Where new harnesses are created, and where the Storage tab looks for them. */
const HARNESS_PARENT = join(homedir(), 'ereboard');
import {
  CODEX_REMOTE_SOCKET_RELATIVE,
  codexRemoteAliasPath,
  codexRemoteEndpoint,
  codexRemoteSocketFits,
  withCodexRemoteArgs
} from '../shared/codexRemote';

const isDev = !!process.env.ELECTRON_RENDERER_URL;

// Keep the main process alive on an unexpected throw/rejection. The harness is a
// multi-agent supervisor — a single stray throw (e.g. node-pty's ConPTY console
// helper choking when a fast-exiting agent CLI's console is already gone) must
// NOT take the whole app and every running agent down with it. Log and continue
// rather than letting the default handler exit the process.
// (Restored during the #71 merge — the PR's rebase dropped these handlers.)
process.on('uncaughtException', (err) => {
  console.error('[main] uncaughtException (kept alive):', err);
});
process.on('unhandledRejection', (reason) => {
  console.error('[main] unhandledRejection (kept alive):', reason);
});

const ptyManager = new PtyManager();
// A hive's god PTY is shared by the floors of THAT hive: its output goes to
// every window bound to the PTY's hive, never to another hive's floors.
ptyManager.setBroadcastSinks((ptyId) => {
  const rt = runtimeForPty(ptyId);
  return rt ? floorSinks(rt.home) : [];
});

function runCodexDaemonCommand(
  executable: string,
  args: string[],
  env: NodeJS.ProcessEnv,
  timeoutMs = 20_000
): Promise<{ ok: boolean; error?: string }> {
  return new Promise((resolveResult) => {
    let settled = false;
    let stderr = '';
    let child: ReturnType<typeof spawn>;
    try {
      child = spawn(executable, args, {
        env,
        stdio: ['ignore', 'ignore', 'pipe'],
        windowsHide: true
      });
    } catch (e) {
      resolveResult({ ok: false, error: e instanceof Error ? e.message : String(e) });
      return;
    }
    let timer: NodeJS.Timeout;
    const finish = (result: { ok: boolean; error?: string }): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolveResult(result);
    };
    child.stderr?.on('data', (chunk) => {
      if (stderr.length < 8_000) stderr += String(chunk);
    });
    child.once('error', (e) => finish({ ok: false, error: e.message }));
    child.once('exit', (code) => {
      finish(code === 0
        ? { ok: true }
        : { ok: false, error: stderr.trim() || `Codex exited with code ${code ?? 'unknown'}` });
    });
    timer = setTimeout(() => {
      try { child.kill(); } catch { /* already exited */ }
      finish({ ok: false, error: `Codex daemon command timed out after ${timeoutMs}ms` });
    }, timeoutMs);
  });
}

/** Start/enable one managed remote-control daemon for this isolated Codex home,
 * then point the TUI at its app-server socket. Failure is non-fatal: the worker
 * still starts as a normal local Codex session. */
async function enableCodexRemoteForSpawn(
  opts: SpawnOptions & { hive?: AgentMeta },
  agentId: string
): Promise<boolean> {
  if (process.platform === 'win32') return false;
  const realHome = opts.env?.CODEX_HOME;
  if (!realHome) return false;
  try {
    const alias = codexRemoteAliasPath(realHome, agentId);
    // Bail before touching the filesystem if even the short alias would exceed
    // sun_path — the daemon would start and then die on bind, and the warning
    // below names the real reason instead of a generic readiness timeout.
    if (!codexRemoteSocketFits(alias)) {
      console.warn('[codex-remote] socket path exceeds sun_path; starting local TUI:', alias);
      return false;
    }
    const aliasRoot = dirname(alias);
    mkdirSync(aliasRoot, { recursive: true });
    if (existsSync(alias)) {
      const st = lstatSync(alias);
      if (!st.isSymbolicLink() || resolve(dirname(alias), readlinkSync(alias)) !== resolve(realHome)) {
        console.warn('[codex-remote] short home alias is occupied; starting local TUI:', alias);
        return false;
      }
    } else {
      symlinkSync(realHome, alias, 'dir');
    }

    const socket = join(alias, CODEX_REMOTE_SOCKET_RELATIVE);
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      ...(opts.env ?? {}),
      CODEX_HOME: alias
    };
    // shellEnv's resolver mirrors PtyManager's (which is private + returns
    // {path, found}); the daemon just needs the best executable path.
    const executable = resolveCliCommand(opts.command);
    const started = await runCodexDaemonCommand(
      executable,
      ['app-server', 'daemon', 'start'],
      env
    );
    if (!started.ok) {
      console.warn('[codex-remote] daemon start failed; starting local TUI:', started.error);
      return false;
    }
    const enabled = await runCodexDaemonCommand(
      executable,
      ['app-server', 'daemon', 'enable-remote-control'],
      env
    );
    if (!enabled.ok) {
      console.warn('[codex-remote] enable failed; starting local TUI:', enabled.error);
      return false;
    }
    if (!existsSync(socket)) {
      console.warn('[codex-remote] daemon returned without a control socket; starting local TUI');
      return false;
    }
    opts.env = { ...(opts.env ?? {}), CODEX_HOME: alias };
    opts.args = withCodexRemoteArgs(opts.args ?? [], codexRemoteEndpoint(alias));
    return true;
  } catch (e) {
    console.warn('[codex-remote] setup failed; starting local TUI:',
      e instanceof Error ? e.message : e);
    return false;
  }
}
/** PTY id → the spawn it should auto restart-and-continue into once a first-time
 *  CLI install finishes. The missing-CLI short-circuit runs the engine's installer
 *  in this PTY; when it exits cleanly the exit handler re-runs the SAME spawn (with
 *  install disabled) so the freshly-installed CLI launches in the SAME pty/window —
 *  no user click. Cleared the moment it's consumed, so it can never loop installs. */
const pendingInstallRelaunch = new Map<string, { opts: AgentSpawnOptions; owner: Electron.WebContents | null; bin: string; rung: string }>();

// ─── Hive runtimes ──────────────────────────────────────────────────────────
// Everything that belongs to ONE hive (hive manager, hook socket, memory,
// reflector, operator control, breaker, worker-wake watchdog, cost totals and
// the per-hive PTY/worktree/worker bookkeeping) lives on a HarnessRuntime, one
// per hive home. Each floor (window) is attached to the runtime of its hive;
// the first floor starts it, the last one to leave stops it.

/** The telemetry collector's OTLP URL once it has bound (app-global). */
let otlpEndpoint: string | null = null;

/** Live webContents of the floors bound to `home`. */
function floorSinks(home: string): Electron.WebContents[] {
  return harnesses.floorsOf(home)
    .map((id) => webContents.fromId(id))
    .filter((wc): wc is Electron.WebContents => !!wc && !wc.isDestroyed());
}

const harnesses = new HarnessRegistry<HarnessRuntime>((home) => {
  const rt = new HarnessRuntime(home, {
    sinks: () => floorSinks(home),
    getConfig: () => readConfig(),
    otlpUrl: () => otlpEndpoint,
    standingGoal: standingGoalFromRoster,
    appInfo: () => ({ version: app.getVersion(), packaged: app.isPackaged, appPath: app.getAppPath() })
  });
  wireRuntime(rt);
  return rt;
});

/** PTY id → the (normalized) home of the hive that spawned it. Filled at spawn,
 *  pruned by teardownPty and by a runtime's stop. */
const ptyHive = new Map<string, string>();

/** The runtime a floor (window) is bound to, or null (no hive yet: onboarding). */
function runtimeForSender(wc: Electron.WebContents): HarnessRuntime | null {
  return harnesses.runtimeFor(wc.id);
}

/** The runtime that spawned a PTY, or null once it is gone. */
function runtimeForPty(ptyId: string): HarnessRuntime | null {
  const home = ptyHive.get(ptyId);
  return home ? harnesses.byHome(home) : null;
}

/** The live runtime of a hive home, or null when no floor runs it. */
function runtimeForHome(home: string): HarnessRuntime | null {
  return harnesses.byHome(home);
}

/** The home a floor's hive lives in, answerable SYNCHRONOUSLY (sync IPC cannot
 *  await): while an attach is in flight it is that attach's target home — the
 *  exact home the registry is binding the floor to, so a page loading right
 *  after its window was created (`config:homeSync`, `floor:hiveKeySync`, the
 *  roster read at module load) gets its own hive, not null; otherwise the home
 *  of the runtime the floor is bound to; null when it has none (onboarding). */
function senderHomeSync(wc: Electron.WebContents): string | null {
  const pending = pendingAttach.get(wc.id);
  if (pending) return pending.home;
  return runtimeForSender(wc)?.home ?? null;
}

/** The runtime of the hive that owns PTY `id`, if that is the sending floor's
 *  hive; null otherwise — a floor never touches another hive's PTY. */
function senderPtyRuntime(wc: Electron.WebContents, id: string): HarnessRuntime | null {
  const rt = runtimeForSender(wc);
  return rt && runtimeForPty(id) === rt ? rt : null;
}

/** Agent ids a hive knows: its registry plus the agents with a live PTY in it. */
function hiveAgentIds(rt: HarnessRuntime): Set<string> {
  const ids = new Set<string>(rt.ptyToAgent.values());
  try { for (const id of Object.keys(rt.hive.registry().agents)) ids.add(id); } catch { /* unreadable registry */ }
  return ids;
}

/** The runtime an app-global agent-keyed signal (telemetry) belongs to. With the
 *  `hive.key` the agent's OTel resource carries it is exact (null when that
 *  hive is not running: never guessed into another hive). Without one (an agent
 *  spawned before the attribute existed) it is the legacy guess: the hive whose
 *  live PTY runs that agent, else the hive whose registry knows it, else the
 *  only running hive. */
function runtimeOwningAgent(agentId: string, hiveKey?: string): HarnessRuntime | null {
  const all = harnesses.all();
  if (hiveKey) return all.find((rt) => rt.key === hiveKey) ?? null;
  for (const rt of all) if (ptyForAgent(rt, agentId)) return rt;
  for (const rt of all) {
    try { if (rt.hive.registry().agents[agentId]) return rt; } catch { /* unreadable registry */ }
  }
  return all.length === 1 ? all[0] : null;
}

/** The attach in flight per floor, with its normalized target home (the
 *  registry may hand a superseded attach a stopped runtime: only the latest one
 *  counts; the home answers senderHomeSync meanwhile). */
const pendingAttach = new Map<number, { promise: Promise<HarnessRuntime | null>; home: string }>();
/** Why a floor bound to a repo has no hive (its runtime failed to start, or no
 *  hive folder could be made): read by the (re)loaded page (`floor:hiveError`),
 *  cleared by the floor's next attach, its release, or its close. */
const hiveErrors = new Map<number, string>();
/** Hive homes being moved by config:changeHome: no floor may join them meanwhile. */
const movingHomes = new Set<string>();

/** Bind a floor to the hive at `home`, starting its runtime if it is the first
 *  floor there. Resolves to the runtime, or null if the floor was detached (or
 *  re-attached elsewhere) meanwhile or the runtime failed to start. */
function attachFloor(floorId: number, home: string): Promise<HarnessRuntime | null> {
  hiveErrors.delete(floorId);
  // The home exists before the registry normalizes it, so the registry key, the
  // runtime's home and floorsOf() all resolve symlinks the same way.
  ensureHarnessHome(home); // a failure is reported by start()
  const target = normalizeHome(home);
  ensureAppServices();
  const p: Promise<HarnessRuntime | null> = harnesses.attach(floorId, home).then(
    (rt) => {
      if (harnesses.byHome(rt.home) !== rt) return null; // stopped meanwhile
      armRuntime(rt);
      return harnesses.runtimeFor(floorId) === rt ? rt : null;
    },
    (e) => {
      console.error('[hive] runtime start failed for', home, e);
      // Only the floor's latest attach speaks for it (see pendingAttach).
      if (pendingAttach.get(floorId)?.promise === p) {
        hiveErrors.set(floorId, `The hive could not start in ${home}: ${e instanceof Error ? e.message : String(e)}`);
      }
      return null;
    }
  );
  pendingAttach.set(floorId, { promise: p, home: target });
  void p.finally(() => {
    if (pendingAttach.get(floorId)?.promise === p) pendingAttach.delete(floorId);
  });
  return p;
}

/** Like runtimeForSender, but waits for an attach still in flight for this floor
 *  (a spawn racing the floor's own boot must land in its hive). */
async function runtimeForSenderReady(wc: Electron.WebContents): Promise<HarnessRuntime | null> {
  const pending = pendingAttach.get(wc.id);
  if (pending) await pending.promise;
  return runtimeForSender(wc);
}

/** Attach every window bound to a repo that has no hive yet to its repo's hive
 *  (onboarding: the first home is configured while floors may already exist). */
function attachBoundFloors(): void {
  for (const view of floorViews.values()) {
    if (view.webContents.isDestroyed()) continue;
    const id = view.webContents.id;
    const repo = floors.repoOf(id);
    if (!repo || harnesses.runtimeFor(id) || pendingAttach.has(id)) continue;
    const home = repoHive(repo);
    if (home.ok) void attachFloor(id, home.home);
    else { console.error('[hive] no hive for', repo, home.error); hiveErrors.set(id, home.error); }
  }
}

/** Onboarding has configured a home (before that no hive runs). */
function hiveConfigured(): boolean {
  return !!readConfig().harnessHome;
}

/** Homes (normalized) of the hives running right now. */
function activeHomes(): string[] {
  return harnesses.all().map((rt) => rt.home);
}

/** Runtimes whose stop must NOT run the per-PTY lifecycle teardown (app quit,
 *  home switch, reset): their PTYs are killed wholesale, like killAll used to,
 *  so no agent is archived and no worktree removed while the app goes down. */
const quietStops = new WeakSet<HarnessRuntime>();

/** Stop every runtime quietly (see quietStops) and forget all floor bindings. */
async function stopAllRuntimesQuietly(): Promise<void> {
  for (const rt of harnesses.all()) quietStops.add(rt);
  pendingAttach.clear();
  try { await harnesses.stopAll(); } catch (e) { console.error('[hive] stopAll:', e); }
}

/** Index-side wiring of a fresh runtime, before it starts: PTY release on stop,
 *  the closing-time controller fed by its router. */
function wireRuntime(rt: HarnessRuntime): void {
  rt.onStop(() => releaseRuntimePtys(rt));
  const ct = new ClosingTimeController(
    rt.hive,
    // Roster source: agents with a live PTY right now (ptyToAgent is pruned on
    // every teardown). The registry alone would include ghost workers from
    // sessions that ended with a hard quit — never archived, never able to ACK.
    () => [...new Set(rt.ptyToAgent.values())],
    () => liveWebContents(),
    () => onClosingTimeConcluded(rt),
    // #7C.2 steering — the graceful interrupt that reaches deeply busy agents
    // at their next hook boundary instead of waiting for a Stop.
    rt.control
  );
  closingTimes.set(rt, ct);
  rt.hive.setRoutedObserver((msg, targets) => ct.onRouted(msg, targets));
}

/** Per-hive work started once a runtime is up (and registered): the startup
 *  orphan archive, the ephemeral-worker watcher, the always-on beats. */
const armedRuntimes = new WeakSet<HarnessRuntime>();
function armRuntime(rt: HarnessRuntime): void {
  if (armedRuntimes.has(rt)) return;
  armedRuntimes.add(rt);
  archiveOrphanedAgents(rt); // #57/#58: archive stale archived:false entries with no live PTY
  startWorkerWatcher(rt);    // poll HIVE_ROOT/spawn-requests → ephemeral workers
  armRuntimeBeats(rt);
}

/** A stopping runtime takes its PTYs with it. A normal stop (its last floor
 *  closed) runs the full lifecycle teardown per PTY — archive, worktree cleanup,
 *  map pruning — never killAll, which would hit every hive and leave this one's
 *  maps dirty. A quiet stop (quit, home switch, reset) kills them wholesale and
 *  only drops the bookkeeping. */
function releaseRuntimePtys(rt: HarnessRuntime): void {
  const ids = [...ptyHive].filter(([, home]) => home === rt.home).map(([id]) => id);
  if (quietStops.has(rt) || appQuitting) {
    try { ptyManager.killQuietly(ids); } catch (e) { console.error('[hive] killQuietly:', e); }
    for (const id of ids) {
      try { integrationBroker.revoke(id); } catch { /* best-effort */ }
      pendingInstallRelaunch.delete(id);
    }
    rt.ptyToAgent.clear();
    rt.worktreePaths.clear();
    rt.worktreeOrigins.clear();
    rt.worktreeSubdirs.clear();
    rt.liveWorkers.clear();
  } else {
    for (const id of ids) {
      pendingInstallRelaunch.delete(id);
      try { ptyManager.kill(id); } catch { /* already gone */ }
      // Agents are archived but their isolated worktrees are KEPT (uncommitted
      // work, restore re-enters them) — like the quit path. Ephemeral workers
      // keep their own safety-gated teardown.
      teardownPty(rt, id, { keepWorktree: !workerOfPty(rt, id) });
    }
  }
  for (const id of ids) if (ptyHive.get(id) === rt.home) ptyHive.delete(id);
  syncKeepAwake();
}

// Stage 7A — the live observability tap. Receives Claude Code's first-party OTel
// over loopback OTLP/JSON and exposes the locked usage-provider seam. App-global
// (one collector); resolveCwd lets the transcript fallback find an agent's cwd
// from the registry of the hive that runs it.
const telemetry = new TelemetryCollector({
  emit: (channel, payload) => {
    const p = (payload ?? {}) as { agentId?: unknown; hiveKey?: unknown; span?: { agentId?: unknown }; sample?: { agentId?: unknown } };
    const agentId = p.agentId ?? p.span?.agentId ?? p.sample?.agentId;
    const hiveKey = typeof p.hiveKey === 'string' && p.hiveKey ? p.hiveKey : undefined;
    const rt = typeof agentId === 'string' ? runtimeOwningAgent(agentId, hiveKey) : (harnesses.all().length === 1 ? harnesses.all()[0] : null);
    rt?.emit(channel, payload);
  },
  resolveCwd: (agentId, hiveKey) => runtimeOwningAgent(agentId, hiveKey)?.hive.registry().agents[agentId]?.cwd ?? null,
  // D11: scopes the transcript fallback to this agent's own session instead of
  // summing every transcript in a (routinely shared) cwd.
  resolveSessionId: (agentId, hiveKey) => runtimeOwningAgent(agentId, hiveKey)?.hive.lastSession(agentId)
});
// Usage provider (Seam 1) — the INTEGRATION swap: Ori's telemetry collector (#7)
// IS the provider, replacing Lane A's interim StubUsageProvider. Same
// getAgentUsage(agentId) pull seam, so the breaker + cost ledger consumers are
// untouched; telemetry has a transcript fallback built in, so it works before any
// live OTel arrives.
const usageProvider: UsageProvider = telemetry;
// Grok agents are costed from a cumulative file snapshot (telemetry.ts
// `grokFallback`), so an idle one re-reads identical totals every beat. Their
// session id is real, so the liveness gate below cannot filter that — this
// does, by admitting a row only when the numbers move. Claude's live OTel path
// does not consult it.
const grokLedgerGate = new CumulativeSampleGate();
// Feed the breaker's api_error-storm trip from Ori's OTel api_error spans —
// Balin's one breaker input with no on-branch source (telemetry.onApiError seam),
// routed to the breaker of the hive that runs the agent.
telemetry.onApiError((agentId, hiveKey) => runtimeOwningAgent(agentId, hiveKey)?.breaker.recordError(agentId));
// Legacy shared roster.json: no window reads or writes it any more (each floor
// has its own per-repo roster, see `rosterForRepo`); kept for the reset archive.
// Standing goals (re-read by HookServer on every UserPromptSubmit) search every
// roster on disk, legacy included.
const roster = new RosterStore(() => readConfig().harnessHome);
/** window (webContents id) → repo. One repo = at most one open window. */
const floors = new FloorRegistry();
/** Standing goal of an agent of the hive at `home`, from its rosters. */
function standingGoalFromRoster(home: string, agentId: string): string | null {
  // Legacy roster.json comes first and per-repo rosters after, so the LAST match
  // wins: a migrated agent's current goal lives in its repo roster.
  let goal: string | null | undefined;
  for (const entry of readAllRosterAgents(home)) {
    if (!entry || typeof entry !== 'object') continue;
    const a = entry as { id?: unknown; goal?: unknown };
    if (a.id !== agentId) continue;
    goal = typeof a.goal === 'string' && a.goal.trim() ? a.goal.trim() : null;
  }
  return goal ?? null;
}
// Enterprise Knowledge Graph — file-backed store + agent CLI (default OFF).
const knowledge = new KnowledgeManager();
// Durable harness state (SQLite, main process). Phase A: window bounds (kv) +
// net-new command history. Opened in whenReady, closed in the teardown blocks.
const persist = new PersistStore();
/** Which floor sits in which host window, and the active floor of each host.
 *  Floors are keyed by their webContents.id (the same key as FloorRegistry,
 *  HarnessRegistry and the per-PTY owner). */
const tabs = new TabModel();
/** Every open host window (a BaseWindow holding floor views), by window id. */
const hosts = new Map<number, HostWindow>();
/** Every open floor's view (primary + others), by webContents.id. A registry,
 *  not a single handle, so multi-floor lifecycle (focus tracking, quit fan-out)
 *  is correct. */
const floorViews = new Map<number, Electron.WebContentsView>();
/** Pending « ask me » count per floor, keyed by the floor's webContents id. */
const askCounts = new Map<number, number>();
/** The sink for process-global events (missions, breaker, hires): the active
 *  floor of the most-recently-focused host, so global events follow the user. */
let activeFloor: Electron.WebContents | null = null;
/** The PRIMARY floor: the default session and the default PTY sink. Handed to
 *  another live floor when it closes. */
let primaryFloor: Electron.WebContents | null = null;
/** Hosts whose floors are being unloaded before the host itself closes. */
const closingHosts = new Set<number>();
/** Floors closed as a tab, out of their host but still unloading (until their
 *  webContents is destroyed): no longer a floor anywhere. */
const unloadingFloors = new Set<number>();
/** Floors whose webContents closeFloorContents is closing: their cleanup runs
 *  from its 'destroyed' handler, not from createFloor's fallback one. */
const closingFloorContents = new Set<number>();
/** kv key of the persisted tab layout (FloorLayout), next to `window.bounds`. */
const FLOOR_LAYOUT_KEY = 'floor.layout';
/** How long a closing floor's page may hold its unload before it is forced. */
const FLOOR_UNLOAD_TIMEOUT_MS = 2000;
/** Floors created with their own session partition (not the original primary):
 *  closing one is always a floor close, never the app-wide quit warning. */
const isolatedFloors = new Set<number>();
/** Monotonic floor counter → a stable, unique session partition per floor so
 *  each floor's renderer state (localStorage: agents, queues, selection) is
 *  isolated from every other window's. */
let floorSeq = 0;

/** When true, skip the quit interceptor (user already confirmed). */
let allowQuit = false;
/** True once the app is really quitting (before-quit not prevented, or
 *  teardownAndQuit): windows closing then keep their repo in `openFloors` so
 *  the next launch reopens them. */
let appQuitting = false;

/** The loopback secret broker (Phase 2). Workers reach registered integrations through
 *  it without ever seeing a credential. getRecord/getSecret are injected so the broker
 *  stays electron-free + unit-testable. Started with the app-global services; each worker is
 *  granted a per-worker capability token at spawn (revoked in teardownPty). */
const integrationBroker = new IntegrationBroker({
  getRecord: integrations.getRecord,
  getSecret: integrations.getSecret
});

/** BYOK backend model-providers whose API keys the non-Claude CLI engines
 *  (OpenCode/Crush/pi/qwen) read from standard env vars. Keys are stored
 *  WRITE-ONLY in the same encrypted secret broker as integrations, under
 *  `apikey:<backend>`, and materialized MAIN-ONLY at spawn (never over IPC). */
const BACKEND_KEY_ENV: Record<string, string> = {
  anthropic: 'ANTHROPIC_API_KEY',
  openai: 'OPENAI_API_KEY',
  google: 'GEMINI_API_KEY',
  openrouter: 'OPENROUTER_API_KEY',
  groq: 'GROQ_API_KEY'
};
const providerKeyRef = (backend: string): string => `apikey:${backend}`;

/**
 * Tear down everything tied to a PTY id: archive its hive agent, remove its
 * isolated git worktree, and drop the bookkeeping-map entries. Runs on BOTH an
 * explicit `pty:kill` AND a natural PTY exit (the child finished, crashed, or
 * was killed externally) — without this the agent stays "active" (broadcasts
 * keep mailing a dead inbox), the worktree orphans (plus a dangling `git
 * worktree` registration in the user's real repo), and the maps leak an entry
 * per dead PTY.
 *
 * Idempotent: guarded on map presence and the already-idempotent
 * `hive.setArchived`, so a double call is a harmless no-op. NOTE: an explicit
 * `ptyManager.kill()` does NOT reach here via onExit — kill() deletes the
 * session synchronously, so node-pty's later async exit callback fails the
 * session-identity guard and is swallowed. Every kill site must therefore call
 * teardownPty itself right after the kill (all of them do). Best-effort — every
 * step is wrapped so a teardown error can never crash the caller (an IPC
 * handler or node-pty's onExit).
 */
/** The live ephemeral worker running on this PTY id, if any. */
function workerOfPty(rt: HarnessRuntime, ptyId: string): WorkerRec | undefined {
  for (const rec of rt.liveWorkers.values()) if (rec.ptyId === ptyId) return rec;
  return undefined;
}

function teardownPty(rt: HarnessRuntime, id: string, opts: { keepWorktree?: boolean } = {}): void {
  // Ephemeral-worker flag, read BEFORE the cleanup below deletes the entry. All
  // worker deaths (done-release, idle/token reap, manual stop, crash) funnel
  // through here, so this is the one place their floor card gets archived
  // (workers card via the hive:agentSpawned broadcast in processSpawnRequest).
  // `id` is the PTY id (hive-qualified); liveWorkers is keyed by worker id.
  const workerRec = workerOfPty(rt, id);
  const wasWorker = !!workerRec;
  // 0) Revoke this id's broker capability (if any). Idempotent + harmless for a
  //    non-worker PTY; ensures a dead worker's token can never reach an integration.
  try { integrationBroker.revoke(id); } catch { /* best-effort */ }
  // 1) Archive the agent — retained + flagged; only live-PTY agents are active.
  const agentId = rt.ptyToAgent.get(id);
  if (agentId) {
    rt.ptyToAgent.delete(id);
    // Drop watchdog state so a dead agent can't get nudged or leak its grace.
    try { rt.workerWake.forget(agentId, id); } catch { /* best-effort */ }
    // Drop breaker state so a dead agent can't leak/zombie a tripped level.
    try { rt.breaker.forget(agentId); } catch { /* best-effort */ }
    // A replacement using this id needs a new usage counter, not the dead PTY's.
    try { telemetry.forgetAgent(agentId, rt.key); } catch { /* best-effort */ }
    // Same reason, for the Grok ledger gate: a respawned agent's first sample
    // must be admitted rather than matched against the dead one's last row.
    try { grokLedgerGate.forget(agentId, rt.key); } catch { /* best-effort */ }
    // W1 — kill this agent's proxy-bridge sidecar (qwen), if any, so a dead
    // PTY never leaves an orphan loopback listener. No-op for non-proxy agents.
    try { rt.hive.stopProxyBridge(agentId); } catch (e) { console.error('[hive] stopProxyBridge failed:', e); }
    if (rt.hive.enabled()) {
      try { rt.hive.setArchived(agentId, true); } catch (e) { console.error('[hive] setArchived failed:', e); }
    }
  }
  // 2) Remove the isolated worktree, if any. Non-blocking; errors are logged.
  const wtPath = rt.worktreePaths.get(id);
  const plan = teardownPlan({ hasWorktree: !!wtPath, isWorker: wasWorker, keepWorktree: !!opts.keepWorktree });
  if (wtPath && plan.worktree === 'keep') {
    // Mise de côté : le worktree et ses liens de dépendances restent sur le
    // disque pour une reprise ; on oublie seulement le suivi en mémoire. Les
    // entrées étant effacées, un second appel (onExit) ne trouve rien à retirer.
    rt.worktreePaths.delete(id);
    rt.worktreeOrigins.delete(id);
    rt.worktreeSubdirs.delete(id);
  } else if (wtPath) {
    const origCwd = rt.worktreeOrigins.get(id) ?? wtPath;
    rt.worktreePaths.delete(id);
    rt.worktreeOrigins.delete(id);
    const subdir = rt.worktreeSubdirs.get(id);
    rt.worktreeSubdirs.delete(id);
    // Ephemeral workers get a SAFETY-GATED teardown: never auto-remove a worktree
    // that holds unintegrated work. This sits INSIDE teardownPty so it covers ALL
    // teardown routes — a worker that finished (controller kill), crashed, or was
    // idle-reaped all land here. Normal agents keep the immediate force-remove.
    const worker = workerRec;
    if (plan.worktree === 'gated' && worker) {
      rt.liveWorkers.delete(worker.workerId);
      void finalizeWorkerWorktree(rt, wtPath, origCwd, worker, subdir);
    } else {
      void removeWorktree(origCwd, wtPath)
        .then(r => { if (!r.ok) console.error('[worktree] removeWorktree failed:', r.error); })
        .catch(e => console.error('[worktree] removeWorktree threw:', e));
    }
  }
  // A worker whose isolation failed (non-repo cwd) has no worktree to gate above —
  // still clear its tracking entry so the controller stops watching a dead PTY.
  if (workerRec) rt.liveWorkers.delete(workerRec.workerId);
  // Archive the dead worker's floor card (mirrors killAgent's voice-kill path;
  // the renderer's archiveAgent is a no-op if the card is already gone). NOT
  // done for regular agents: their kill flows already manage their own card.
  // Pas en mise de côté : le renderer archiverait l'agent et perdrait sa file.
  if (plan.archiveCard) rt.emit('hive:agentArchived', { id });
  // The PTY is gone: forget which hive it belonged to (a respawn re-records it).
  if (ptyHive.get(id) === rt.home) ptyHive.delete(id);
  syncKeepAwake();
}

/** Send an inform to the god agent (the human's proxy). The ephemeral-worker
 *  controller uses this to surface every terminal failure. */
function informGod(rt: HarnessRuntime, subject: string, body: string): void {
  try {
    rt.hive.send({ to: 'god', act: 'inform', subject, body }, 'ephemeral-worker');
  } catch (e) {
    console.error('[worker] informGod failed:', e);
  }
}

/** Gated worktree teardown for an ephemeral worker: remove it ONLY when it holds no
 *  unintegrated work; otherwise leave it (and its branch) in place and ping god, the
 *  sole integrator. Async + best-effort; on any uncertainty it KEEPS the worktree
 *  (fail-safe — never auto-discard possibly-valuable work). */
async function finalizeWorkerWorktree(rt: HarnessRuntime, wtPath: string, origCwd: string, worker: WorkerRec, subdir?: string): Promise<void> {
  try {
    const deps = await unlinkWorktreeDeps(origCwd, wtPath, subdir);
    if (!deps.ok) console.error('[worktree] dependency unlink failed:', deps.error);
    const work = await worktreeHasUnintegratedWork(wtPath, worker.baseBranch);
    if (work.keep) {
      console.warn(`[worker] PRESERVING worktree with unintegrated work: ${wtPath} (${work.detail})`);
      // Track it so the GC sweep can reclaim it (+ scratch dir) once integrated —
      // the worker is gone from liveWorkers by now, so its identity lives here.
      rt.preservedWorktrees.set(wtPath, {
        workerId: worker.workerId, wtPath, origCwd, subdir, baseBranch: worker.baseBranch,
        scratchDir: workerScratchDir(rt, worker.workerId), preservedAt: Date.now()
      });
      informGod(rt,
        `[worker worktree preserved] ${worker.workerId}`,
        `Ephemeral worker ${worker.workerId} ended but its worktree holds unintegrated work, so it was NOT auto-removed (you are the sole integrator).\n`
        + `Worktree: ${wtPath}\nBranch: ${work.branch}\nState: ${work.detail}\n`
        + `Review/merge it — it will be auto-reclaimed once its work lands in ${worker.baseBranch}, or remove it now with: git -C "${origCwd}" worktree remove "${wtPath}"`
      );
      return;
    }
    const r = await removeWorktree(origCwd, wtPath);
    if (!r.ok) { console.error('[worker] removeWorktree failed:', r.error); return; }
    // Worktree is gone (clean/integrated at teardown), but DEFER its scratch-dir
    // cleanup to the throttled GC sweep rather than deleting it synchronously here:
    // HIVE_ROOT/agents/<id> holds the worker's memory.md and the MemPalace miner
    // ingests it asynchronously, so an immediate delete can beat the miner and
    // permanently lose the worker's durable notes from the shared palace. Register
    // it (its worktree path is now absent) so the sweep's path-gone branch reclaims
    // the scratch after a window — same throttled path the preserved case uses.
    rt.preservedWorktrees.set(wtPath, {
      workerId: worker.workerId, wtPath, origCwd, subdir, baseBranch: worker.baseBranch,
      scratchDir: workerScratchDir(rt, worker.workerId), preservedAt: Date.now()
    });
  } catch (e) {
    console.error('[worker] finalizeWorkerWorktree threw (worktree left in place):', e);
  }
}

/** The hive scratch dir for a worker (its inbox/outbox/memory): HIVE_ROOT/agents/<id>.
 *  Null when there's no hive root. */
function workerScratchDir(rt: HarnessRuntime, workerId: string): string | null {
  const root = rt.hive.root();
  return root ? join(root, 'agents', workerId) : null;
}

/** Best-effort removal of a worker's scratch (hive agent) dir. Guarded to ONLY ever
 *  delete a path that resolves to exactly HIVE_ROOT/agents/<workerId> and never a
 *  still-live worker — so a crafted/mismatched id can't escape the agents root. */
function removeWorkerScratch(rt: HarnessRuntime, workerId: string): void {
  if (rt.liveWorkers.has(workerId)) return; // never wipe a live worker's mailbox
  const dir = workerScratchDir(rt, workerId);
  const root = rt.hive.root();
  if (!dir || !root) return;
  const agentsRoot = join(root, 'agents');
  // Path-safety: the resolved dir must sit directly under agents/ with basename == id.
  if (resolve(dir) !== join(resolve(agentsRoot), basename(dir)) || basename(dir) !== workerId) return;
  try { rmSync(dir, { recursive: true, force: true }); }
  catch (e) { console.error('[worker] removeWorkerScratch failed:', e); }
}
// A natural PTY exit must run the same teardown as an explicit kill — EXCEPT when
// the PTY was the missing-CLI installer: a clean exit there means the engine CLI was
// just installed, so auto restart-and-continue by re-running the SAME spawn into the
// SAME pty/window (no user click). Provider-agnostic. Idempotent by construction: the
// relaunch carries `noAutoInstall`, so the installer can never fire (let alone loop) a
// second time — a binary that's somehow still missing just spawns and exits normally.
ptyManager.setExitHandler((id, exitCode, info) => {
  // The hive that spawned this PTY. Null once its runtime stopped (its stop
  // already tore the PTY's state down): nothing hive-side is left to do.
  const rt = runtimeForPty(id);
  // Record an ABNORMAL death before teardown — teardownPty drops the
  // pty->agent mapping, so after it runs we can no longer say WHOSE process
  // died. Only abnormal exits are recorded (recordAgentExit returns early on a
  // clean one), so this adds no noise to a normal archive.
  try {
    const dyingAgent = rt?.ptyToAgent.get(id);
    if (rt && dyingAgent) {
      rt.hive.recordAgentExit(dyingAgent, {
        exitCode,
        signal: info?.signal,
        tail: info?.tail,
        command: info?.command
      });
    }
  } catch (e) { console.error('[pty] recordAgentExit failed:', e); }

  const pending = pendingInstallRelaunch.get(id);
  if (pending) {
    pendingInstallRelaunch.delete(id);
    if (exitCode === 0 && rt) {
      // Re-arm the renderer's pooled terminal (clear the "process exited" line +
      // re-enable input) so the freshly-spawned CLI paints onto a clean, typeable
      // grid, then re-run the normal spawn — which now finds the installed binary.
      const wc = (pending.owner && !pending.owner.isDestroyed()) ? pending.owner : liveWebContents();
      try { wc?.send(`pty:relaunch:${id}`); } catch { /* window gone */ }
      void spawnAgentCore({ ...pending.opts, noAutoInstall: true }, pending.owner, rt);
      return; // an install PTY has no agent/worktree to tear down
    }
    // Non-zero exit = install failed; leave its honest manual-fix message on screen.
  }
  if (rt) teardownPty(rt, id);
  else { ptyHive.delete(id); syncKeepAwake(); }
});

/** Keep the system from suspending the harness while agents are running.
 *  Windows Modern Standby suspends desktop apps (and their child `claude`
 *  processes!) shortly after the display sleeps/locks — the whole hive froze
 *  mid-turn until unlock. `prevent-app-suspension` blocks exactly that while
 *  still letting the display turn off and the session lock. Held only while at
 *  least one PTY is alive, so an idle harness doesn't pin a laptop awake.
 *
 *  Opt-in `config.strongKeepalive` escalates to `prevent-display-sleep`, which on
 *  macOS ALSO blocks true system sleep (lid-close/idle) so timers & PTYs keep
 *  firing on time while away — at a battery cost. The default ('prevent-app-
 *  suspension') still lets the Mac truly sleep; we survive that and catch up once
 *  on resume (see onSystemResume). Re-evaluated on every call so toggling the
 *  flag while agents run swaps the blocker mode live. */
type KeepAwakeMode = 'prevent-app-suspension' | 'prevent-display-sleep';
let keepAwakeId: number | null = null;
let keepAwakeMode: KeepAwakeMode | null = null;
function syncKeepAwake(): void {
  const live = ptyManager.list().length > 0;
  const desired: KeepAwakeMode | null = live
    ? (readConfig().strongKeepalive ? 'prevent-display-sleep' : 'prevent-app-suspension')
    : null;
  if (desired === keepAwakeMode) return; // no change — avoid stop/start churn + log spam
  // Tear down the current blocker (mode change, or going idle with no agents).
  if (keepAwakeId !== null) {
    try { if (powerSaveBlocker.isStarted(keepAwakeId)) powerSaveBlocker.stop(keepAwakeId); } catch { /* noop */ }
    keepAwakeId = null;
  }
  keepAwakeMode = desired;
  if (desired) {
    keepAwakeId = powerSaveBlocker.start(desired);
    console.log(`[power] keep-awake ON (${desired}) — agents running`);
  } else {
    console.log('[power] keep-awake off — no agents');
  }
}

/** A mission's live scheduler handles: the initial `setTimeout` that waits out
 *  the time remaining until its next due fire, and the steady `setInterval`
 *  armed once it has fired. Both are tracked so shutdown can clear whichever is
 *  pending. */
interface MissionTimer {
  timeout?: NodeJS.Timeout;
  interval?: NodeJS.Timeout;
}

/** Active scheduler timers keyed by mission id. */
const missionTimers = new Map<string, MissionTimer>();

/** Clear and forget every armed mission timer (both the setTimeout and the
 *  setInterval handle). Safe to call from syncMissions and from shutdown
 *  teardown so a tick never fires into half-torn-down services. */
function clearMissionTimers(): void {
  for (const t of missionTimers.values()) {
    if (t.timeout) clearTimeout(t.timeout);
    if (t.interval) clearInterval(t.interval);
  }
  missionTimers.clear();
}

/** Snapshot of every active hive for missionTargets (non-archived agents only). */
function harnessViews(): { key: string; godId: string | null; agentIds: string[] }[] {
  return harnesses.all().map((rt) => {
    let godId: string | null = null;
    let agentIds: string[] = [];
    try {
      const reg = rt.hive.registry();
      godId = reg.godId ?? null;
      agentIds = Object.entries(reg.agents).filter(([, a]) => !a.archived).map(([id]) => id);
    } catch { /* hive not ready */ }
    return { key: rt.key, godId, agentIds };
  });
}

/** Let each hive's SCHEDULES panel refresh its "last fired" without a reload. */
function emitMissionsUpdated(): void {
  for (const rt of harnesses.all()) rt.emit('missions:updated', undefined);
}

/** Rebuild the scheduler from persisted config: clear every existing timer,
 *  then arm each enabled mission honoring its lastFiredAt — a setTimeout for the
 *  time remaining until its next due fire, which then settles into a steady
 *  interval. Each tick dispatches the mission to its target agent and stamps
 *  lastFiredAt back into config. Called on boot (after the router starts) and
 *  after every missions:save. */
function syncMissions(): void {
  clearMissionTimers();
  const missions = readConfig().missions ?? [];
  for (const m of missions) {
    if (!m.enabled) continue;
    // A weekly mission (day-of-week + time) is armed below and does NOT need an
    // interval, so the interval guard has to come after that branch — it used to
    // be folded into the line above and would have rejected every one of them.
    const weekly = m.kind === 'heartbeat' ? null : normalizeWeekly(m.weekly);
    if (!weekly && !(m.intervalMs > 0)) continue;
    // Heartbeat (Lane A #1) opts out of the fixed setInterval and self-reschedules
    // with an adaptive cadence. Registered into the same missionTimers map so
    // clearMissionTimers() tears it down identically on quit/reset.
    if (m.kind === 'heartbeat') { armHeartbeat(m); continue; }
    const fire = (): void => {
      try {
        // A 'compact' maintenance mission (maint-1) is compaction-ONLY: it carries
        // no dispatch body/target, so skip the hive.send and just fire auto-compact.
        // Gate on `kind!=='compact'` ALONE — that already excludes the compact mission;
        // we deliberately do NOT add `&& m.body`, so other (dispatch) missions keep
        // their prior behaviour, including the historical empty-body send (Dwalin N1).
        if (m.kind !== 'compact') {
          for (const t of missionTargets(m.to, harnessViews())) {
            const rt = harnesses.all().find((r) => r.key === t.key);
            if (rt?.hive.enabled()) rt.hive.send({ to: t.agentId, act: 'request', subject: m.label, body: m.body }, 'scheduler');
          }
        }
        // Auto-compact: do NOT jam /compact into busy terminals. Hand it to the
        // renderer, which queues a /compact per agent (deduped — never two at
        // once) and delivers it only when that agent goes idle (its drain loop),
        // so a working agent compacts between steps, never mid-step.
        //
        // The CADENCE now belongs to the context trigger, not to a mission — but
        // the legacy per-mission `autoCompact` flag keeps working, routed through
        // the same emit so there is exactly ONE path from main to the renderer.
        // It carries the context trigger's current rule so a mission-driven
        // compaction obeys the same pressure thresholds as a trigger-driven one.
        if (m.autoCompact || m.kind === 'compact') {
          emitContextTrigger('compact', contextRule('compact'));
        }
        const current = readConfig().missions ?? [];
        const next = current.map((x) =>
          x.id === m.id ? { ...x, lastFiredAt: Date.now() } : x
        );
        writeConfig({ missions: next });
        // Let the SCHEDULES panel refresh its "last fired" without a reload (#2.3).
        emitMissionsUpdated();
      } catch (e) {
        console.error('[scheduler] mission', m.id, e);
      }
    };
    const entry: MissionTimer = {};
    if (weekly) {
      // Weekly self-reschedules: there is no steady interval to settle into,
      // because the gap between two slots varies (Fri to Mon is not Mon to Wed,
      // and the week the clocks change is not 168 hours long).
      //
      // `justFired` is a spin guard, not a nicety. weeklyDelayMs returns 0 for a
      // slot that was missed and not yet run, and it learns "already run" from
      // the persisted lastFiredAt — so if fire()'s writeConfig ever failed, the
      // next computation would return 0 again, forever. Passing `now` as the
      // last-fired floor after a fire makes the catch-up branch unreachable, so
      // the worst case is a lost stamp rather than a hot loop.
      const rearm = (justFired: boolean): void => {
        const now = Date.now();
        const persisted = (readConfig().missions ?? []).find((x) => x.id === m.id)?.lastFiredAt ?? 0;
        const delay = weeklyDelayMs(weekly, now, justFired ? Math.max(persisted, now) : persisted);
        if (delay === null) return;
        entry.timeout = setTimeout(() => { fire(); rearm(true); }, delay);
      };
      rearm(false);
      missionTimers.set(m.id, entry);
      continue;
    }
    // Honor lastFiredAt so a partially-elapsed interval is not restarted from
    // zero on reboot or when an unrelated mission is edited: wait only the time
    // remaining until the next due fire, then settle into a steady interval.
    const remaining = Math.max(0, m.intervalMs - (Date.now() - (m.lastFiredAt ?? 0)));
    entry.timeout = setTimeout(() => {
      fire();
      entry.interval = setInterval(fire, m.intervalMs);
    }, remaining);
    missionTimers.set(m.id, entry);
  }
}

// ─── Context trigger (auto-compact / auto-clear own their own timers) ────────
// Compaction used to ride on a mission (`compact-maintenance`), which meant the
// operator had TWO competing controls for one behaviour — a schedule with an
// interval and a trigger with a cadence. The mission is retired (see the
// retirement migration in ensureDefaultMissions); these timers are the single
// remaining source of scheduled context maintenance.
//
// Main owns only the CADENCE. The pressure gate (`minContextPct`) needs each
// agent's live context usage, which only the renderer has, so the whole rule
// rides along in the event and the renderer decides which agents actually get
// the command. That split is why the payload carries the rule rather than a bare
// "go" signal.

/** Timers for the two halves, keyed by action. Same two-phase shape as
 *  `missionTimers` (a setTimeout for the remaining time, then a steady interval)
 *  so a partially-elapsed cadence survives a re-arm. */
const contextTimers = new Map<'compact' | 'clear', MissionTimer>();

/** `ContextRule` has no `lastFiredAt` (unlike `ScheduledMission`), so the last-run
 *  instants live in the durable kv store instead. Without them every re-arm —
 *  boot, a settings edit, a wake from sleep — would restart a 2h cadence from
 *  zero, and an operator who edits the rule twice a day would never see it fire. */
const CONTEXT_LAST_RUN_KV_KEY = 'triggers.context.lastRun';
/** Per-hive maps (kv `triggers.context.lastRun.<key>`), cached after first access. */
const contextLastRun = new Map<string, Record<string, number>>();
let contextLastRunMigrated = false;

/** The hive the legacy global value belongs to: the configured `harnessHome`. */
function configuredHomeKey(): string | null {
  const home = readConfig().harnessHome;
  return home ? harnessKey(home) : null;
}

/** One-time (idempotent) move of the legacy global value under the configured hive's key. */
function migrateLegacyContextLastRun(): void {
  if (contextLastRunMigrated) return;
  contextLastRunMigrated = true;
  try {
    const homeKey = configuredHomeKey();
    const plan = planLastRunMigration({
      legacy: persist.getKv<Record<string, number>>(CONTEXT_LAST_RUN_KV_KEY),
      homeKey,
      existing: homeKey ? persist.getKv<Record<string, number>>(`${CONTEXT_LAST_RUN_KV_KEY}.${homeKey}`) : undefined
    });
    if (plan.copyTo && homeKey) persist.setKv(`${CONTEXT_LAST_RUN_KV_KEY}.${homeKey}`, plan.copyTo);
    if (plan.deleteLegacy) persist.deleteKv(CONTEXT_LAST_RUN_KV_KEY);
  } catch { /* DB best-effort */ }
}

function contextRunMap(key: string): Record<string, number> {
  migrateLegacyContextLastRun();
  let map = contextLastRun.get(key);
  if (!map) {
    try { map = persist.getKv<Record<string, number>>(`${CONTEXT_LAST_RUN_KV_KEY}.${key}`) ?? {}; }
    catch { map = {}; }
    contextLastRun.set(key, map);
  }
  return map;
}

/** Keys the timers stamp: every active hive, plus the configured one (it may not be running yet). */
function contextRunKeys(): string[] {
  const keys = new Set(harnesses.all().map((rt) => rt.key));
  const home = configuredHomeKey();
  if (home) keys.add(home);
  return [...keys];
}

/** When the rule last ran (most recent across hives). An UNRECORDED half is stamped NOW rather
 *  than read as the epoch: `remaining` would otherwise clamp to 0 and compact every terminal
 *  the instant the app boots. It is the same trap `ensureDefaultMissions` avoids
 *  by stamping `lastFiredAt` when it seeds a mission — a first launch should wait
 *  a full cadence, not open with an interruption. */
function contextLastRunAt(action: 'compact' | 'clear'): number {
  let best: number | null = null;
  for (const key of contextRunKeys()) {
    const v = contextRunMap(key)[action];
    if (typeof v === 'number' && Number.isFinite(v) && (best === null || v > best)) best = v;
  }
  return best ?? stampContextRun(action);
}

function stampContextRun(action: 'compact' | 'clear', at: number = Date.now()): number {
  for (const key of contextRunKeys()) {
    const map = contextRunMap(key);
    map[action] = at;
    try { persist.setKv(`${CONTEXT_LAST_RUN_KV_KEY}.${key}`, map); } catch { /* DB best-effort */ }
  }
  return at;
}

/** The live rule for one half, deep-filled. `readConfig` already fills both
 *  halves, so the default is only a belt-and-braces fallback. */
function contextRule(action: 'compact' | 'clear'): ContextRule {
  return readConfig().contextTrigger?.[action] ?? DEFAULT_CONTEXT_TRIGGER[action];
}

/** Clear and forget both context timers (setTimeout + setInterval handles). */
function clearContextTimers(): void {
  for (const t of contextTimers.values()) {
    if (t.timeout) clearTimeout(t.timeout);
    if (t.interval) clearInterval(t.interval);
  }
  contextTimers.clear();
}

/** Ask the renderer to run one half of the context trigger.
 *
 *  Both callers funnel through here — the legacy per-mission `autoCompact` flag
 *  and the context trigger's own timer — so there is exactly one path from main
 *  to the renderer for each action. */
function emitContextTrigger(action: 'compact' | 'clear', rule: ContextRule): void {
  for (const rt of harnesses.all()) rt.emit('trigger:context', { action, rule });
  // TRANSITIONAL ALIAS: the renderer still carries the pre-Triggers
  // `mission:autoCompact` listener as a fallback. Both fire for compact until
  // every consumer has moved to `trigger:context`; then this line goes.
  if (action === 'compact') {
    for (const rt of harnesses.all()) rt.emit('mission:autoCompact', undefined);
  }
}

/** (Re)arm both context timers from persisted config. Clear-then-arm, so calling
 *  it after a settings change, on boot, or on wake from sleep can never stack
 *  duplicates. Honors elapsed-time-since-last-run exactly like mission arming:
 *  an overdue rule fires ONCE and then settles into its steady cadence. */
function syncContextTriggers(): void {
  clearContextTimers();
  for (const action of ['compact', 'clear'] as const) {
    const rule = contextRule(action);
    if (!rule.enabled || !(rule.everyMs > 0)) continue;
    const fire = (): void => {
      try {
        stampContextRun(action);
        // Re-read: the operator may have edited the message/thresholds since the
        // timer was armed, and the renderer should act on what's current.
        emitContextTrigger(action, contextRule(action));
      } catch (e) {
        console.error('[triggers] context', action, e);
      }
    };
    const remaining = Math.max(0, rule.everyMs - (Date.now() - contextLastRunAt(action)));
    const entry: MissionTimer = {};
    entry.timeout = setTimeout(() => {
      fire();
      entry.interval = setInterval(fire, rule.everyMs);
    }, remaining);
    contextTimers.set(action, entry);
  }
}

/** Startup migration (#57/#58): archive every agent entry that is `archived:false`
 *  but has NO live PTY. This runs in bootstrapHiveServices, BEFORE the renderer can
 *  respawn anything, so at this point NO agent owns a PTY — every `archived:false`
 *  entry is therefore a stale carry-over from a prior session that quit/crashed
 *  WITHOUT archiving (e.g. the pre-acc13a3 'assistant' Fili entry). Left as-is
 *  they have no live PTY, so the breaker beat steers them and the steer bounces to
 *  GOD as a requires_reply GOD can't clear → inbox flood.
 *
 *  "No live PTY" = ptyForAgent(id) === undefined (ptyToAgent is populated only at
 *  spawn and pruned on teardown). God is never archived. A user's real agents are
 *  unaffected: the "restore team" flow respawns them through ensureAgent, which
 *  re-clears `archived` — restorability does not depend on the archived flag. */
function archiveOrphanedAgents(rt: HarnessRuntime): void {
  if (!rt.hive.enabled()) return;
  try {
    const reg = rt.hive.registry();
    for (const [id, a] of Object.entries(reg.agents)) {
      if (a.archived) continue;
      if (id === reg.godId) continue;        // god is never archived
      if (ptyForAgent(rt, id)) continue;     // has a live PTY → genuinely active
      rt.hive.setArchived(id, true);         // stale archived:false orphan → archive
      console.log('[migration] archived orphaned agent (no live PTY):', id);
    }
  } catch (e) {
    console.error('[migration] archiveOrphanedAgents failed:', e);
  }
}

/** One-time migration: ensure the built-in hourly ops standup exists for installs
 *  that predate it. Guarded by `opsStandupSeeded` so a user who later deletes the
 *  mission doesn't get it re-added on every boot. Stamps lastFiredAt = now so the
 *  first standup waits a full interval instead of firing (and compacting every
 *  terminal) immediately on launch. */
function ensureDefaultMissions(): void {
  const cfg = readConfig();
  if (!cfg.opsStandupSeeded) {
    const missions = cfg.missions ?? [];
    const has = missions.some((m) => m.id === OPS_STANDUP_MISSION.id);
    writeConfig({
      missions: has ? missions : [...missions, { ...OPS_STANDUP_MISSION, lastFiredAt: Date.now() }],
      opsStandupSeeded: true
    });
  }
  // Seed the built-in heartbeat (Lane A #1) once. Shipped DISABLED, so it just
  // appears in the SCHEDULES panel for the user to turn on; lastFiredAt = now so
  // it doesn't fire on the very first launch after a user enables it.
  const cfg2 = readConfig();
  if (!cfg2.heartbeatSeeded) {
    const missions = cfg2.missions ?? [];
    const has = missions.some((m) => m.id === HEARTBEAT_MISSION.id);
    writeConfig({
      missions: has ? missions : [...missions, { ...HEARTBEAT_MISSION, lastFiredAt: Date.now() }],
      heartbeatSeeded: true
    });
  }

  // maint-1 RETIREMENT: `compact-maintenance` is no longer a mission. Scheduled
  // compaction is now the CONTEXT TRIGGER's job, so the operator has exactly one
  // control (a cadence + a pressure gate + an editable message) instead of two
  // that could disagree — a mission saying "hourly" while the trigger said "2h"
  // was a real, unresolvable conflict.
  //
  // The carry-over preserves the operator's decisions: whether compaction was ON
  // and how often. It runs at most once per install, and its guard is the
  // mission's own ABSENCE — nothing seeds `compact-maintenance` any more, so once
  // this has removed it there is nothing left to carry and a later hand-edit of
  // the trigger can never be clobbered. That keeps the `*Seeded` convention's
  // promise (exactly once, ever) without a config flag that would only ever be
  // read here; `compactMaintenanceSeeded` is left set so nothing re-seeds it.
  const cfg3 = readConfig();
  const missions3 = cfg3.missions ?? [];
  const retiring = missions3.find((m) => m.id === COMPACT_MAINTENANCE_MISSION.id);
  if (retiring) {
    const current = cfg3.contextTrigger ?? DEFAULT_CONTEXT_TRIGGER;
    writeConfig({
      missions: missions3.filter((m) => m.id !== COMPACT_MAINTENANCE_MISSION.id),
      contextTrigger: {
        ...current,
        compact: {
          ...current.compact,
          enabled: retiring.enabled,
          // A hand-tuned interval is a decision; only a missing/absurd one falls
          // back to whatever the trigger already carries.
          everyMs: retiring.intervalMs > 0 ? retiring.intervalMs : current.compact.everyMs
        }
      },
      compactMaintenanceSeeded: true
    });
    // …and its elapsed time, so retiring the mission mid-cycle doesn't restart a
    // 2h cadence from zero (the timers honour last-run exactly as arming did).
    if (typeof retiring.lastFiredAt === 'number' && retiring.lastFiredAt > 0) {
      stampContextRun('compact', retiring.lastFiredAt);
    }
    console.log('[triggers] retired the compact-maintenance mission into contextTrigger.compact',
      `(enabled: ${retiring.enabled}, everyMs: ${retiring.intervalMs})`);
  }

  // autoCompact RETIREMENT: the flag above was only ever half-removed. Retiring
  // `compact-maintenance` left `autoCompact: true` sitting on the ops standup, so
  // a default install still asked for compaction on TWO cadences — hourly from the
  // standup, 2-hourly from the trigger — which is precisely the disagreement that
  // retirement claims to have ended. (config.ts even documented a migration that
  // strips this; it did not exist.)
  //
  // Strip it wherever it survives. This is a pure de-duplication, not a behaviour
  // change: contextTrigger.compact still runs, still on the user's own cadence and
  // pressure gate, and it is what actually performed every one of these
  // compactions already — both paths have called emitContextTrigger since Triggers
  // landed. Idempotent, so it costs one no-op scan per boot once clean.
  const cfg4 = readConfig();
  const missions4 = cfg4.missions ?? [];
  if (missions4.some((m) => m.autoCompact)) {
    writeConfig({
      missions: missions4.map(({ autoCompact, ...rest }) => {
        void autoCompact;
        return rest;
      })
    });
    console.log('[triggers] dropped the legacy per-mission autoCompact flag —',
      'contextTrigger.compact is now the only schedule that compacts');
  }
}

// ─── Heartbeat (Lane A #1) + circuit-breaker beat (#6.6b) ────────────────────

/** Is the floor quiet? Derived ONLY from signals the main process owns or can
 *  stat — log.jsonl mtime (the master signal: every routed msg/drain/spawn/task
 *  append touches it), each agent's inbox + outbox/.sent mtimes, and every live
 *  PTY's lastOutputAt (an agent printing/thinking counts as activity). Crucially
 *  NOT registry.status, which is written 'idle' once at spawn and never
 *  transitions in main — reading it would see the floor quiet forever. */
function isFloorQuiet(rt: HarnessRuntime, thresholdMs: number): boolean {
  const root = rt.hive.root();
  if (!root) return false;
  const times: number[] = [];
  const pushMtime = (p: string): void => { try { times.push(statSync(p).mtimeMs); } catch { /* missing */ } };
  pushMtime(join(root, 'log.jsonl'));
  const agentsDir = join(root, 'agents');
  if (existsSync(agentsDir)) {
    for (const id of readdirSync(agentsDir)) {
      pushMtime(join(agentsDir, id, 'inbox'));
      pushMtime(join(agentsDir, id, 'outbox', '.sent'));
    }
  }
  // Only this hive's terminals: another hive's busy agents say nothing here.
  for (const t of ptyManager.list()) if (ptyHive.get(t.id) === rt.home) times.push(t.lastOutputAt);
  if (times.length === 0) return false; // nothing to judge → don't fire
  return Date.now() - Math.max(...times) > thresholdMs;
}

/** Newest coordination-file mtime for one agent (inbox + inbox/.done, outbox +
 *  outbox/.sent, memory.md) — FILES only, deliberately excluding PTY output, so
 *  "no-progress" means "not coordinating" even while the agent is busy printing
 *  tokens. inbox/.done and the outbox dir count because handling mail (moving a
 *  message to .done, drafting an outbox message) IS coordination — without them
 *  an inbox-ack turn reads as no-progress (issue #109's second trigger). */
function lastCoordinationAt(rt: HarnessRuntime, agentId: string): number {
  const root = rt.hive.root();
  if (!root) return 0;
  const times: number[] = [0];
  const pushMtime = (p: string): void => { try { times.push(statSync(p).mtimeMs); } catch { /* missing */ } };
  const dir = join(root, 'agents', agentId);
  pushMtime(join(dir, 'inbox'));
  pushMtime(join(dir, 'inbox', '.done'));
  pushMtime(join(dir, 'outbox'));
  pushMtime(join(dir, 'outbox', '.sent'));
  pushMtime(join(dir, 'memory.md'));
  return Math.max(...times);
}

/** Newest mtime of the agent's OWN WORKING DIRECTORY — the work
 *  `lastCoordinationAt` cannot see. 0 when there is nothing to read.
 *
 *  Provider neutral by construction: `cwd` is the agent's registry entry, the
 *  same field every supported CLI is spawned into, and none of the paths below
 *  is specific to any one of them. An agent whose `cwd` is not a git checkout
 *  simply falls back to the directory's own mtime; an agent with no `cwd` at
 *  all returns 0 and behaves exactly as it does today.
 *
 *  Cheap by construction: a handful of `stat` calls on fixed paths, never a
 *  directory walk. This runs for every agent on every beat, and a working
 *  directory can hold hundreds of thousands of files. Git is what makes it
 *  affordable — each of these is rewritten by ordinary work:
 *
 *    cwd                  a file or directory added or removed at the top level
 *    .git/index           any `git add`, `git status`, `git checkout`
 *    .git/logs/HEAD       the reflog: commit, checkout, reset, merge, rebase
 *    .git/FETCH_HEAD      fetch and pull
 *    .git/packed-refs     and `.git/refs/remotes`: a push updating a tracking ref
 *
 *  Its honest limit: editing a file deep in the tree while running no git
 *  command moves none of these. That case is already covered by the breaker's
 *  own distinct-tool clock, so the two signals are complementary rather than
 *  redundant — this one exists for the window where tool events do not reach
 *  the breaker but the work is unmistakably real.
 */
function lastWorkAt(rt: HarnessRuntime, agentId: string): number {
  const cwd = rt.hive.registry().agents[agentId]?.cwd;
  if (!cwd) return 0;
  const times: number[] = [0];
  const pushMtime = (p: string): void => { try { times.push(statSync(p).mtimeMs); } catch { /* missing */ } };
  pushMtime(cwd);
  const git = join(cwd, '.git');
  pushMtime(join(git, 'index'));
  pushMtime(join(git, 'logs', 'HEAD'));
  pushMtime(join(git, 'FETCH_HEAD'));
  pushMtime(join(git, 'refs', 'remotes'));
  pushMtime(join(git, 'packed-refs'));
  return Math.max(...times);
}

/** PTY id owning a given agent id, or undefined. */
function ptyForAgent(rt: HarnessRuntime, agentId: string): string | undefined {
  for (const [ptyId, a] of rt.ptyToAgent) if (a === agentId) return ptyId;
  return undefined;
}

/** "Stuck" = some worker's PTY is actively printing (recent output) while its
 *  coordination files have gone stale — working-but-not-coordinating. Tightens
 *  the heartbeat cadence so we notice a wedged agent sooner. */
function looksStuck(rt: HarnessRuntime, windowMs: number): boolean {
  const reg = rt.hive.registry();
  const now = Date.now();
  for (const [id, a] of Object.entries(reg.agents)) {
    if (a.archived || id === reg.godId) continue;
    const ptyId = ptyForAgent(rt, id);
    if (!ptyId) continue;
    const idle = ptyManager.idleFor(ptyId) ?? Infinity;
    if (idle < 15_000 && now - lastCoordinationAt(rt, id) > windowMs) return true;
  }
  return false;
}

/** Bounded digest for god — paths + counts, never full files (reference-passing,
 *  #6.2). A few hundred tokens at most. */
function buildHeartbeatDigest(rt: HarnessRuntime, quietMs: number, actionable = 0): string {
  const reg = rt.hive.registry();
  const active = Object.entries(reg.agents).filter(([id, a]) => !a.archived && id !== reg.godId);
  const names = active.map(([, a]) => a.name).join(', ') || '—';
  const boardHead = rt.hive.board().split('\n').slice(0, 10).join('\n').trim();
  const log = rt.hive.logTail(8).map((e) => { try { return JSON.stringify(e); } catch { return ''; } }).filter(Boolean).join('\n');
  const withInbox = active.filter(([id]) => rt.hive.inbox(id).length > 0).map(([, a]) => a.name);
  // When real agent/human mail is waiting, lead with an explicit call-to-action
  // instead of the "quiet" line — this beat fired BECAUSE of unread actionable
  // inbox, not because the floor went quiet, and god must read it now.
  const header = actionable > 0
    ? `Floor heartbeat — ${actionable} actionable inbox message(s) awaiting you (worker/human mail). Drain your inbox NOW and act on them.`
    : `Floor heartbeat — quiet ~${Math.round(quietMs / 60000)}m.`;
  return [
    header,
    `Active agents (${active.length}): ${names}.`,
    withInbox.length ? `Undrained inbox: ${withInbox.join(', ')}.` : 'No undrained inboxes.',
    '',
    'Board (head):',
    boardHead || '(empty)',
    '',
    'Recent log:',
    log || '(none)',
    '',
    'Re-engage anyone stalled or blocked and keep the board accurate — or rest if the work is genuinely done.'
  ].join('\n');
}

/** Senders whose mail is the scheduler's OWN noise (heartbeat beats, ops-standup
 *  via 'scheduler', breaker steers, generic 'system') — never a reason to wake
 *  god. Everything else (a worker agent id, a human reply) is real
 *  mail god must act on. Kept narrow so any future real sender counts by default. */
const SYSTEM_SENDERS = new Set(['heartbeat', 'scheduler', 'breaker', 'system']);

/** Count of UNREAD actionable messages in god's inbox — real agent/human mail,
 *  excluding the scheduler's own beats. Drives an inbox-aware re-engage so a
 *  worker's reply (or a human answer) doesn't sit unread while the floor is busy:
 *  the floor-quiet gate alone misses that case — any active agent keeps the floor
 *  "loud", so god was never re-engaged until everything else went idle. */
function godActionableInboxCount(rt: HarnessRuntime): number {
  try {
    const godId = rt.hive.registry().godId;
    if (!godId) return 0;
    return rt.hive.inbox(godId).filter((m) => !SYSTEM_SENDERS.has(m.from)).length;
  } catch { return 0; }
}

/** Re-engage a quiet floor: drop a durable digest into god's inbox. We never
 *  type directly into god's PTY here — if he's busy that would jam mid-step. The
 *  inbox message is delivered by the renderer's busy-aware inbox-wake (it nudges
 *  god to read his inbox only once he's idle), so the heartbeat defers around a
 *  working god instead of interrupting him. */
function reengageGod(rt: HarnessRuntime, digest: string): void {
  if (!rt.hive.enabled()) return;
  rt.hive.send({ to: 'god', act: 'request', subject: 'Heartbeat', body: digest }, 'heartbeat');
}

/** A native toast for breaker constrain/stop, gated on the notifications setting. */
function breakerToast(title: string, body: string): void {
  if (!readConfig().notifications) return;
  try { if (Notification.isSupported()) new Notification({ title, body }).show(); }
  catch { /* unsupported platform */ }
}

/** One circuit-breaker beat: pull a fresh usage sample per active agent, append
 *  it to the durable cost ledger (the SOLE durable cost store), tick the breaker,
 *  emit each BreakerState on control:breakerState (Seam 2), and enforce any
 *  escalation. God is in the LEDGER (cost visibility) but NOT the breaker inputs
 *  (the heartbeat manages god; we never auto-steer/kill the orchestrator). */
function runBreakerBeat(rt: HarnessRuntime, progressWindowMs: number): void {
  if (!rt.hive.enabled()) return;
  const reg = rt.hive.registry();
  const now = Date.now();
  const inputs: BreakerInput[] = [];
  for (const [id, a] of Object.entries(reg.agents)) {
    if (a.archived) continue;
    // #57/#58: skip assistant + orphaned shells. The breaker must only evaluate
    // live, real agents. An assistant entry (e.g. the pre-acc13a3 headless
    // 'Fili') or any orphaned entry left archived:false with NO live PTY would
    // otherwise be steered, and that steer bounces to GOD as a requires_reply GOD
    // can't clear → inbox flood. ptyForAgent(id) === undefined means no live PTY.
    // God is exempt from this orphan check (it keeps its own flow + the godId skip
    // below) so its ledger row is unaffected. Live real agents always own a PTY
    // (ptyToAgent is set at spawn), so their breaker behavior is unchanged.
    if (a.isAssistant) continue;
    if (id !== reg.godId && !ptyForAgent(rt, id)) continue;
    const sample = usageProvider.getAgentUsage(id, rt.key);
    // #56: only append a ledger row for a LIVE session sample. A dead/orphaned
    // agent with a frozen transcript still yields a sample via the transcript
    // fallback, but with an EMPTY sessionId (aggregateLive returns null → no live
    // OTel session). Appending it every ~30s rewrote the identical row forever
    // (2,417 dupes observed). A truthy sessionId is set only by a live session
    // (aggregateLive picks the most-recent live session id), so this gates on
    // "is there a live session" without changing any live-agent behavior.
    if (sample?.sessionId) {
      // A Grok sample's session id is always truthy, so for that provider #56's
      // duplicate-row risk moves from "is there a live session" to "did anything
      // change". Short-circuits before the gate for everyone else, leaving the
      // live-OTel path exactly as it was.
      const moved = a.provider !== 'grok' || grokLedgerGate.admits(sample, rt.key);
      if (moved) rt.hive.appendCostLedger(sample); // ledger covers everyone incl. god
    }
    // Second source for the resume key. recordSession() is otherwise reachable
    // ONLY from the hook shim, so any window where hooks don't land leaves the
    // registry with no sessionId and "Restart & Continue" refuses to continue —
    // while this very sample proves the app knew the live session id all along
    // (it was already being written to the cost ledger one line above). Same id,
    // same liveness gate; recordSession writes only on change, so this is a
    // no-op once the hooks are flowing.
    if (sample?.sessionId) rt.hive.recordSession(id, sample.sessionId);
    if (id === reg.godId) continue;            // breaker skips god
    // Progress = fresh coordination files OR a recent OTel tool span. The span
    // leg closes the background-work blind spot: subagent/Workflow tool calls
    // never reach the parent session's PostToolUse hook (so the breaker's own
    // distinct-tool clock stays stale) but their spans DO flow through the
    // collector under this agent's id — an idle parent supervising a hard-
    // working background fleet is progressing, not wedged. Observed live: the
    // one residual no-progress false positive after the #109 fixes.
    const spans = telemetry.getSpans(id, rt.key);
    const lastSpanAt = spans.length ? spans[spans.length - 1].ts : 0;
    inputs.push({
      agentId: id,
      sample,
      progressing: now - lastCoordinationAt(rt, id) < progressWindowMs || now - lastSpanAt < progressWindowMs,
      // Work, as distinct from coordination. The breaker decides what to do
      // with it; the beat only reports it.
      lastWorkAt: lastWorkAt(rt, id)
    });
  }
  for (const d of rt.breaker.tick(inputs, now)) {
    rt.emit('control:breakerState', d.state);
    if (d.action === 'none') continue;
    const name = reg.agents[d.state.agentId]?.name ?? d.state.agentId;
    const reason = d.state.reason;
    if (d.action === 'steer') {
      rt.hive.send({ to: d.state.agentId, act: 'request', subject: 'Circuit breaker: steer',
        body: `Automated guardrail: ${reason}. Re-check your approach — if you're looping or stuck, STOP repeating, summarize what you've tried, and ask god for direction.` }, 'breaker');
    } else if (d.action === 'constrain') {
      rt.hive.send({ to: d.state.agentId, act: 'request', subject: 'Circuit breaker: constrain',
        body: `Automated guardrail escalated: ${reason}. Stop active work now: switch to read-only/plan, write a short plan of your next step, and send it to god for sign-off BEFORE running more tools.` }, 'breaker');
      breakerToast(`${name} constrained`, reason);
    } else if (d.action === 'stop') {
      const ptyId = ptyForAgent(rt, d.state.agentId);
      if (ptyId) { try { ptyManager.kill(ptyId); } catch { /* already gone */ } teardownPty(rt, ptyId); }
      breakerToast(`${name} stopped by circuit breaker`, reason);
    }
  }
}

/** Build + write the live fleet snapshot the orchestrator reads (`<hive>/fleet.json`).
 *  Always-on (independent of the heartbeat) since `claude agents` can't see the
 *  hive's sibling sessions. PII-free; never throws (called from a timer). */
function writeFleetSnapshot(rt: HarnessRuntime): void {
  if (!rt.hive.enabled()) return;
  try {
    const reg = rt.hive.registry();
    const snap = telemetry.snapshot(rt.key);
    const usageById = new Map(snap.usage.map((u) => [u.agentId, u]));
    const now = Date.now();
    // Async + incremental; returns immediately and never throws into the timer.
    // Lifetime spend (rt.costTotals), folded from cost-ledger.jsonl: telemetry's
    // usd counter restarts at ~0 on every app restart. See costLifetime.ts.
    const hiveRoot = rt.hive.root();
    if (hiveRoot) void rt.costTotals.refresh(join(hiveRoot, 'cost-ledger.jsonl'));
    const agents = Object.entries(reg.agents)
      .filter(([, a]) => !a.archived)
      .map(([id, a]) => {
        const u = usageById.get(id);
        const spans = snap.spans[id] ?? [];
        const tokens = u ? u.input + u.output + u.cacheRead + u.cacheCreation : 0;
        // `usd` is LIFETIME (reset-corrected). Until the first fold completes we
        // fall back to the session figure rather than publishing a cold $0.
        const lifetime = rt.costTotals.usdFor(id);
        const sessionUsd = u ? Number(u.usd.toFixed(4)) : 0;
        return {
          id,
          name: a.name,
          role: a.role ?? (a.isGod ? 'orchestrator' : 'agent'),
          cwd: a.cwd,
          isGod: !!a.isGod,
          breaker: rt.breaker.levelFor(id),
          tokens,
          usd: lifetime === null ? sessionUsd : Number(lifetime.toFixed(4)),
          sessionUsd,
          lastTool: spans.length ? spans[spans.length - 1].tool : null,
          lastActiveSecAgo: u ? Math.round((now - u.ts) / 1000) : null,
          inboxBacklog: rt.hive.inboxBacklog(id),
          onHold: !!a.onHold
        };
      });
    // `hooks` is the control plane's own health (#277): god and the operator
    // can read from fleet.json whether hooks are being enforced at all.
    rt.hive.writeFleetSnapshot({ ts: now, agents, hooks: rt.hookServer.health() });
  } catch (e) {
    console.error('[fleet] snapshot failed:', e);
  }
}

/** Arm the heartbeat with an adaptive, self-rescheduling cadence (recursive
 *  setTimeout instead of a fixed setInterval). Each beat runs the cost/breaker
 *  pass, re-engages a quiet floor, stamps lastFiredAt, then re-arms: ~base on a
 *  normal beat, base/4 (min 30s) when an agent looks stuck, base*2.5 right after
 *  a re-engage. Registered into missionTimers so shutdown tears it down. */
function armHeartbeat(m: ScheduledMission): void {
  const base = m.intervalMs;
  const quiet = m.quietThresholdMs ?? 300_000;
  const beat = (): void => {
    let next = base;
    try {
      // (the breaker beat + cost ledger now run on their own always-on timer)
      // Re-engage god when the floor is quiet OR when real agent/human mail is
      // waiting in god's inbox — the latter is independent of floor-quiet so a
      // worker's reply doesn't sit unread while other agents keep the floor busy.
      // Each running hive is judged on its own floor. The shared timer backs off when any hive was re-engaged, and
      // tightens only when none was and some hive looks wedged.
      let reengaged = false;
      let stuck = false;
      for (const rt of harnesses.all()) {
        const actionable = godActionableInboxCount(rt);
        if (isFloorQuiet(rt, quiet) || actionable > 0) {
          reengageGod(rt, buildHeartbeatDigest(rt, quiet, actionable));
          reengaged = true;
        } else if (looksStuck(rt, quiet)) {
          stuck = true;
        }
      }
      if (reengaged) {
        next = Math.round(base * 2.5);            // back off after re-engaging
      } else if (stuck) {
        next = Math.max(30_000, Math.round(base / 4)); // tighten when an agent is wedged
      }
      const cur = readConfig().missions ?? [];
      writeConfig({ missions: cur.map((x) => (x.id === m.id ? { ...x, lastFiredAt: Date.now() } : x)) });
      emitMissionsUpdated();
    } catch (e) {
      console.error('[heartbeat]', e);
    }
    const entry = missionTimers.get(m.id) ?? {};
    entry.timeout = setTimeout(beat, next);
    missionTimers.set(m.id, entry);
  };
  const remaining = Math.max(0, base - (Date.now() - (m.lastFiredAt ?? 0)));
  missionTimers.set(m.id, { timeout: setTimeout(beat, remaining) });
}

/** The live renderer webContents, or null if the window is gone/destroyed.
 *  Anything that emits to the renderer from a timer/socket/child callback must
 *  route through here — during quit the window can be destroyed while those
 *  callbacks are still in flight, and `.send()` on a destroyed webContents
 *  throws "Object has been destroyed" (the main-process crash dialog). */
function liveWebContents(): Electron.WebContents | null {
  const wc = activeFloor;
  if (wc && !wc.isDestroyed()) return wc;
  // Active floor gone (closed/destroyed): fall back to any other live floor so a
  // global event still reaches a renderer instead of being silently dropped.
  for (const view of floorViews.values()) {
    if (!view.webContents.isDestroyed()) return view.webContents;
  }
  return null;
}

/** W3 — the bundled read-only `skills/` source dir copied into each agent's
 *  `.claude/skills/` at spawn. Tolerated-missing until lp-manifest (Kili)
 *  populates it (the hive copy is a no-op on an absent dir). */
function skillsResourceDir(): string {
  return app.isPackaged
    ? join(process.resourcesPath, 'skills')
    : join(app.getAppPath(), 'resources', 'skills');
}

/** The persisted main-window geometry (kv key `window.bounds`). */
interface WindowBounds { x?: number; y?: number; width: number; height: number }


/** Validate + clamp restored bounds: enforce the minimum size, and drop a
 *  position that no longer lands on any connected display (monitor unplugged) so
 *  the window can't open off-screen. Returns null for unusable input. */
function clampBounds(b: unknown): WindowBounds | null {
  if (!b || typeof b !== 'object') return null;
  const r = b as Partial<WindowBounds>;
  if (typeof r.width !== 'number' || typeof r.height !== 'number') return null;
  const width = Math.max(MIN_WIN.width, Math.round(r.width));
  const height = Math.max(MIN_WIN.height, Math.round(r.height));
  if (typeof r.x !== 'number' || typeof r.y !== 'number') return { width, height };
  const x = Math.round(r.x), y = Math.round(r.y);
  // Keep the position only if the window rect overlaps some display's work area.
  const onScreen = screen.getAllDisplays().some((d) => {
    const wa = d.workArea;
    return x < wa.x + wa.width && x + width > wa.x && y < wa.y + wa.height && y + height > wa.y;
  });
  return onScreen ? { x, y, width, height } : { width, height };
}

/** Minimal trailing-edge debounce for the move/resize flood. */
function debounce(fn: () => void, ms: number): () => void {
  let t: NodeJS.Timeout | null = null;
  return () => { if (t) clearTimeout(t); t = setTimeout(() => { t = null; fn(); }, ms); };
}

/** Cascade a new floor off `from` (default: the focused window) so it doesn't
 *  stack exactly on top, clamped on-screen (clampBounds drops an off-display
 *  position). */
function floorCascade(from?: Electron.BaseWindow): WindowBounds | null {
  const base = from
    ?? (activeFloor && hostWindowOf(activeFloor))
    ?? [...hosts.values()].map((h) => h.win).find((w) => !w.isDestroyed());
  if (!base) return null;
  const b = base.getBounds();
  const OFFSET = 36;
  return clampBounds({ x: b.x + OFFSET, y: b.y + OFFSET, width: b.width, height: b.height });
}

// ─── Shareable hires: ereboard:// deep link + file import ──────────────
// A hire manifest NEVER auto-spawns: it is validated, then handed to the
// renderer, which pre-fills the Add-Agent modal for human review. See
// src/shared/hire.ts for the spec + security model.

/** Manifests that arrived before the renderer was ready to receive them.
 *  The renderer PULLS these via hire:drainPending once its subscription is
 *  mounted — main never pushes blind, so a fast-loading packaged renderer
 *  can't lose a deep link to a startup race. */
const pendingHires: HireManifest[] = [];
let rendererReadyForHires = false;

function deliverHire(manifest: HireManifest): void {
  const target = activeFloor && !activeFloor.isDestroyed() ? activeFloor : null;
  if (rendererReadyForHires && target) {
    focusFloor(target);
    target.send('hire:import', manifest);
  } else {
    pendingHires.push(manifest);
    if (target) focusFloor(target);
  }
}

async function handleHireLink(link: string): Promise<void> {
  const src = parseHireDeepLink(link);
  if (!src) { console.warn('[hire] ignoring malformed deep link'); return; }
  const res = await fetchHireManifest(src);
  if (!res.ok) {
    console.error('[hire] deep link rejected:', res.error);
    if (activeFloor && !activeFloor.isDestroyed()) {
      activeFloor.send('hire:error', { error: res.error });
    }
    return;
  }
  deliverHire(res.manifest);
}

// Register the protocol. In dev (electron .) Windows needs the explicit
// exe+args form or the registration points at electron.exe with no entry.
if (process.defaultApp) {
  if (process.argv.length >= 2) {
    app.setAsDefaultProtocolClient('ereboard', process.execPath, [resolve(process.argv[1])]);
  }
} else {
  app.setAsDefaultProtocolClient('ereboard');
}

// Deep links on Windows/Linux arrive as the argv of a SECOND process — take the
// single-instance lock and forward them to the running instance. (macOS gets
// the 'open-url' event instead.) The lock also rules out two harnesses fighting
// over the same hive, which was previously possible but never useful.
const gotInstanceLock = app.requestSingleInstanceLock();
if (!gotInstanceLock) {
  allowQuit = true;
  app.quit();
} else {
  app.on('second-instance', (_evt, argv) => {
    if (activeFloor && !activeFloor.isDestroyed()) focusFloor(activeFloor);
    const link = argv.find((a) => a.startsWith('ereboard://'));
    if (link) void handleHireLink(link);
  });
}

app.on('open-url', (evt, url) => {
  evt.preventDefault();
  void handleHireLink(url);
});

// IPC: the renderer signals readiness and PULLS anything queued (deep links
// that arrived before the window/subscription existed, incl. cold starts).
ipcMain.handle('hire:drainPending', () => {
  rendererReadyForHires = true;
  const out = pendingHires.splice(0, pendingHires.length);
  return out;
});

// IPC: "import hires…" file picker in the Add-Agent modal. Every selected file
// is validated independently; valid neighbours survive an invalid manifest.
ipcMain.handle('hire:openFile', async () => {
  const res = await dialog.showOpenDialog({
    title: 'Import hire manifests',
    filters: [{ name: 'Hire manifest', extensions: ['json'] }],
    properties: ['openFile', 'multiSelections']
  });
  if (res.canceled || res.filePaths.length === 0) {
    return { ok: false, manifests: [], errors: [], error: 'cancelled' };
  }
  const batch = readHireManifestFiles(res.filePaths);
  return {
    ok: batch.manifests.length > 0,
    ...batch,
    error: batch.manifests.length === 0 ? 'no valid hire manifests selected' : undefined
  };
});

/** The host window holding this floor, or null (not a floor, or its host is gone). */
function hostWindowOf(wc: Electron.WebContents): Electron.BaseWindow | null {
  const id = tabs.hostOf(wc.id);
  const host = id === null ? undefined : hosts.get(id);
  return host && !host.win.isDestroyed() ? host.win : null;
}

/** Bring a floor to the user: its tab active, its host shown, restored, focused. */
function focusFloor(wc: Electron.WebContents): void {
  const view = floorViews.get(wc.id);
  const hostId = tabs.activate(wc.id);
  const host = hostId === null ? undefined : hosts.get(hostId);
  if (!view || !host || host.win.isDestroyed()) return;
  activeFloor = wc;
  host.show(view);
  refreshHost(host.id);
  if (host.win.isMinimized()) host.win.restore();
  host.win.show();
  host.win.focus();
}

/** A host's title follows its active floor; its tab bar gets the tab list. */
function refreshHost(hostId: number): void {
  const host = hosts.get(hostId);
  if (!host || host.win.isDestroyed()) return;
  const active = tabs.activeOf(hostId);
  const repo = active === null ? null : floors.repoOf(active);
  host.win.setTitle(repo ? floorTitle(repo) : 'Ereboard');
  pushTabs(hostId);
}

/** Send a host's tab list to its bar (hidden while the host holds one floor).
 *  Called after every change: tab added, removed or activated, repo bound. */
function pushTabs(hostId: number): void {
  const host = hosts.get(hostId);
  if (!host || host.win.isDestroyed()) return;
  const active = tabs.activeOf(hostId);
  host.setTabs({
    tabs: tabs.tabsOf(hostId).map((id) => ({ id, label: tabLabel(floors.repoOf(id)), askCount: askCounts.get(id) ?? 0, active: id === active }))
  });
}

/** The host window that has the focus (the bar or a floor inside it), or null. */
function focusedHost(): HostWindow | null {
  const win = BaseWindow.getFocusedWindow();
  const host = win ? hosts.get(win.id) : undefined;
  return host && !host.win.isDestroyed() ? host : null;
}

/** The host whose tab bar is this webContents, or null (not a bar). */
function hostOfBar(sender: Electron.WebContents): HostWindow | null {
  for (const host of hosts.values()) if (host.barContents === sender) return host;
  return null;
}

/** Create a host window (empty) and wire its window-level lifecycle: focus
 *  tracking, `window.bounds` persistence for the host holding the primary,
 *  close interception and the cleanup of its floors once closed. */
function createHost(geom: WindowBounds | null): HostWindow {
  const host = new HostWindow({
    bounds: {
      width: geom?.width ?? DEFAULT_WIN.width,
      height: geom?.height ?? DEFAULT_WIN.height,
      ...(geom && geom.x !== undefined && geom.y !== undefined ? { x: geom.x, y: geom.y } : {})
    },
    tabBarPreload: join(__dirname, '../preload/tabs.js'),
    tabBarUrl: isDev && process.env.ELECTRON_RENDERER_URL
      ? { url: `${process.env.ELECTRON_RENDERER_URL}/tabs.html` }
      : { file: join(__dirname, '../renderer/tabs.html') }
  });
  const win = host.win;
  hosts.set(host.id, host);
  tabs.addHost(host.id);

  // Global timer events follow the user — the active floor of the
  // most-recently-focused host.
  win.on('focus', () => {
    const active = tabs.activeOf(host.id);
    const view = active === null ? undefined : floorViews.get(active);
    if (view && !view.webContents.isDestroyed()) activeFloor = view.webContents;
  });

  // Only the host holding the primary persists geometry (kv `window.bounds`);
  // other hosts cascade fresh each launch. Skip while maximized/minimized so a
  // restore doesn't save the fullscreen rect.
  const holdsPrimary = (): boolean => !!primaryFloor && tabs.hostOf(primaryFloor.id) === host.id;
  const saveBounds = (): void => {
    if (win.isDestroyed() || win.isMinimized() || win.isMaximized() || !holdsPrimary()) return;
    try { persist.setKv('window.bounds', win.getBounds()); } catch { /* DB best-effort */ }
  };
  const saveBoundsSoon = debounce(saveBounds, 400);
  win.on('resized', saveBoundsSoon);
  win.on('moved', saveBoundsSoon);
  win.on('close', saveBounds);

  // Close interception when live PTYs exist. The red-X destroys the window;
  // intercept it the same way before-quit does so PTY users aren't surprised.
  // Floors being unloaded: the host closes again once they are all gone.
  let unloading = false;
  win.on('close', (e) => {
    if (unloading) { e.preventDefault(); return; }
    const here = tabs.tabsOf(host.id)
      .map((id) => floorViews.get(id)?.webContents)
      .filter((wc): wc is Electron.WebContents => !!wc && !wc.isDestroyed());
    if (here.length === 0) return;
    if (!allowQuit) {
      // Any host but the last one (the primary's included) closes as a floor;
      // the app-wide quit warning is only for the last window — unless that
      // window holds only floors opened later (never the primary's session).
      if (openHostCount() > 1 || here.every((wc) => isolatedFloors.has(wc.id))) {
        // A floor's close is NOT an app quit — confirm only its OWN terminals,
        // via a self-contained native dialog (no renderer modal). Confirming lets
        // the window close; its PTYs are stopped once the floor is gone.
        // Several tabs: one aggregated dialog for the whole window.
        if (!(here.length > 1 ? confirmHostClose(host, here) : confirmFloorClose(here[0]))) {
          e.preventDefault();
          return;
        }
      } else {
        // Last host: existing app-wide quit warning (renderer modal), sent to
        // its active floor.
        const count = ptyManager.list().length;
        if (count > 0) {
          e.preventDefault();
          win.focus();
          const active = tabs.activeOf(host.id);
          const target = (active !== null ? floorViews.get(active)?.webContents : undefined) ?? here[0];
          target.send('app:closeRequested', { ptyCount: count });
          return;
        }
      }
    }
    // The close goes ahead. A BaseWindow neither runs its views' beforeunload
    // nor destroys their webContents: unload every floor first (its last roster
    // flush lands while its repo is still bound), then close the host for real.
    // Holding the close cancels an app quit in progress: quit again once done.
    e.preventDefault();
    unloading = true;
    closingHosts.add(host.id);
    let left = here.length;
    for (const wc of here) {
      closeFloorContents(wc, wc.id, () => {
        if (--left > 0 || win.isDestroyed()) return;
        // Release the guard: the re-close finds no floor left and goes through.
        unloading = false;
        win.close();
        if (appQuitting) app.quit();
      });
    }
  });

  // Normally empty by now (the floors were unloaded before the close). A host
  // destroyed without its 'close' still unloads and cleans up its floors.
  win.on('closed', () => {
    hosts.delete(host.id);
    closingHosts.delete(host.id);
    const left = tabs.removeHost(host.id);
    for (const id of left) {
      const wc = floorViews.get(id)?.webContents;
      if (!wc) continue;
      if (wc.isDestroyed()) onFloorClosed(wc, id);
      else closeFloorContents(wc, id);
    }
  });

  return host;
}

/** Hosts not already on their way out (their floors unloading). */
function openHostCount(): number {
  return hosts.size - closingHosts.size;
}

/** Close a floor's webContents, running its page's beforeunload (the renderer
 *  flushes its roster mirror there), then clean the floor up from its
 *  'destroyed' event — after that flush, while its repo was still bound. A page
 *  that cancels its unload cannot wedge the close: it is forced after a delay. */
function closeFloorContents(wc: Electron.WebContents, ownerId: number, done?: () => void): void {
  let force: NodeJS.Timeout | undefined;
  let finished = false;
  closingFloorContents.add(ownerId);
  wc.once('destroyed', () => {
    if (finished) return;
    finished = true;
    closingFloorContents.delete(ownerId);
    if (force) clearTimeout(force);
    // A throw in the cleanup must not keep the host held forever.
    try { onFloorClosed(wc, ownerId); } finally { done?.(); }
  });
  force = setTimeout(() => { if (!wc.isDestroyed()) wc.close(); }, FLOOR_UNLOAD_TIMEOUT_MS);
  wc.close({ waitForBeforeUnload: true });
}

/** Confirm closing ONE floor: its own terminals, plus its hive's when it is the
 *  last floor of that hive (closing it stops the hive, orchestrator and agents
 *  included). Returns false when the user cancels. */
function confirmFloorClose(wc: Electron.WebContents): boolean {
  const ownerId = wc.id;
  const rt = harnesses.runtimeFor(ownerId);
  const lastOfHive = !!rt && harnesses.floorsOf(rt.home).every((id) => id === ownerId || isFloorLeaving(id));
  const warning = floorCloseWarning({
    owned: ptyManager.countByOwner(wc),
    lastOfHive,
    hiveLive: lastOfHive && rt ? hiveLiveCount(rt.home) : 0
  });
  if (!warning) return true;
  const options: Electron.MessageBoxSyncOptions = {
    type: 'warning',
    buttons: ['Close floor', 'Cancel'],
    defaultId: 1,
    cancelId: 1,
    ...warning
  };
  const win = hostWindowOf(wc);
  const choice = win ? dialog.showMessageBoxSync(win, options) : dialog.showMessageBoxSync(options);
  return choice !== 1;
}

/** Live PTYs of the hive at `home` (god included). */
function hiveLiveCount(home: string): number {
  return ptyManager.list().filter((p) => ptyHive.get(p.id) === home).length;
}

/** Confirm closing a host holding several floors, in ONE dialog: every floor's
 *  own terminals, plus each hive left with no floor outside this host (closing
 *  the host stops it). Returns false when the user cancels. */
function confirmHostClose(host: HostWindow, here: Electron.WebContents[]): boolean {
  const inHost = new Set(here.map((wc) => wc.id));
  const hives = new Map<string, HarnessRuntime>();
  const floorsHere = here.map((wc) => {
    const rt = harnesses.runtimeFor(wc.id);
    if (rt) hives.set(rt.key, rt);
    return { owned: ptyManager.countByOwner(wc), hiveKey: rt?.key ?? null };
  });
  const warning = hostCloseWarning({
    floors: floorsHere,
    hiveFloorsElsewhere: (key) => {
      const rt = hives.get(key);
      return rt ? harnesses.floorsOf(rt.home).filter((id) => !inHost.has(id) && !isFloorLeaving(id)).length : 0;
    },
    hiveLive: (key) => {
      const rt = hives.get(key);
      return rt ? hiveLiveCount(rt.home) : 0;
    }
  });
  if (!warning) return true;
  const options: Electron.MessageBoxSyncOptions = {
    type: 'warning',
    buttons: ['Close window', 'Cancel'],
    defaultId: 1,
    cancelId: 1,
    ...warning
  };
  return dialog.showMessageBoxSync(host.win, options) !== 1;
}

/** Close one tab. A host's only tab closes the host through its own close
 *  path (one dialog: the floor's, or the app-wide one for the last window).
 *  Otherwise: the floor's dialog, then the tab leaves its host at once (the
 *  others relayout, the next one is shown) and the floor unloads like a
 *  closing host's floors — beforeunload while its repo is still bound, the
 *  cleanup from 'destroyed'. */
function closeTab(floorId: number): void {
  const hostId = tabs.hostOf(floorId);
  const host = hostId === null ? undefined : hosts.get(hostId);
  const view = floorViews.get(floorId);
  if (!host || host.win.isDestroyed() || closingHosts.has(host.id) || !view) return;
  const wc = view.webContents;
  if (wc.isDestroyed()) return;
  if (tabs.tabsOf(host.id).length <= 1) { host.win.close(); return; }
  if (!confirmFloorClose(wc)) return;
  // Re-read after the (modal) dialog: the tab may have gone meanwhile.
  if (tabs.hostOf(floorId) !== host.id || wc.isDestroyed()) return;
  const wasActive = tabs.activeOf(host.id) === floorId;
  const removed = tabs.removeTab(floorId);
  host.detach(view);
  unloadingFloors.add(floorId);
  // The primary role moves now, not after the unload (up to 2 s).
  if (primaryFloor === wc) {
    primaryFloor = null;
    for (const w of liveFloors()) { primaryFloor = w; ptyManager.attachWebContents(w); break; }
  }
  closeFloorContents(wc, floorId);
  const next = removed?.active ?? null;
  const nextWc = next === null ? undefined : floorViews.get(next)?.webContents;
  if (wasActive && nextWc && !nextWc.isDestroyed()) focusFloor(nextWc);
  else {
    refreshHost(host.id);
    // A click on the bar took the focus: give it back to the active floor.
    if (nextWc && !nextWc.isDestroyed() && host.win.isVisible()) nextWc.focus();
  }
  // The tab is gone from the layout now (its repo leaves openFloors once it
  // has unloaded — onFloorClosed — a no-op rewrite skipped then).
  persistLayout();
}

/** A floor on its way out: closed as a tab and unloading, or held by a host
 *  that is closing (its floors unload before it goes). */
function isFloorLeaving(id: number): boolean {
  if (unloadingFloors.has(id)) return true;
  const hostId = tabs.hostOf(id);
  return hostId !== null && closingHosts.has(hostId);
}

/** Every open floor's webContents, floors on their way out excluded: unloading
 *  after a tab close, or held by a closing host. */
function liveFloors(): Electron.WebContents[] {
  return [...floorViews.entries()]
    .filter(([id]) => !isFloorLeaving(id))
    .map(([, v]) => v.webContents)
    .filter((w) => !w.isDestroyed());
}

/** Move a floor to another host (`to`), or to a new one (`'new'`: at the drop
 *  point `at` when given, sized like its current host, else cascaded off it).
 *  The floor's view changes host; its page is never reloaded, so its
 *  webContents.id (its identity for hives and terminals) stays the same. It
 *  becomes the active, focused tab of its new host. A host left empty closes
 *  without a dialog (it holds no floor to confirm). Refused while either host
 *  closes or the floor unloads. */
function moveFloor(floorId: number, to: number | 'new', at?: { x: number; y: number }): void {
  const fromId = tabs.hostOf(floorId);
  const from = fromId === null ? undefined : hosts.get(fromId);
  const view = floorViews.get(floorId);
  if (!from || from.win.isDestroyed() || closingHosts.has(from.id) || !view || unloadingFloors.has(floorId)) return;
  const wc = view.webContents;
  if (wc.isDestroyed()) return;
  let target: HostWindow | undefined;
  if (to === 'new') {
    // A new host only makes sense when the source keeps a tab.
    if (tabs.tabsOf(from.id).length < 2) return;
    const size = from.win.getBounds();
    const geom = at
      ? clampBounds({ x: at.x - 40, y: at.y - 12, width: size.width, height: size.height })
      : floorCascade(from.win);
    target = createHost(geom);
  } else {
    target = hosts.get(to);
    if (!target || target.win.isDestroyed() || closingHosts.has(target.id) || target.id === from.id) return;
  }
  const moved = tabs.move(floorId, target.id);
  if (!moved) return;
  from.detach(view);
  target.attach(view);
  // Active + shown in its new host, title + bar, activeFloor, host focused.
  focusFloor(wc);
  if (moved.fromEmpty) { from.win.close(); persistLayout(); return; }
  // The source shows its next tab (its bar hides at one tab).
  const next = tabs.activeOf(from.id);
  const nextView = next === null ? undefined : floorViews.get(next);
  if (nextView) from.show(nextView);
  refreshHost(from.id);
  persistLayout();
}

/** ⌘W: the active tab of the focused host (its only tab closes the host). */
function closeActiveTab(): void {
  const host = focusedHost();
  if (!host) return;
  const active = tabs.activeOf(host.id);
  if (active === null) host.win.close();
  else closeTab(active);
}

/** Everything a closed floor leaves behind: its repo binding, its terminals,
 *  its hive membership, the primary / active roles. Runs once the floor's
 *  webContents is destroyed (`ownerId` captured before: a destroyed
 *  webContents can no longer be read). */
function onFloorClosed(wc: Electron.WebContents, ownerId: number): void {
  floorViews.delete(ownerId);
  askCounts.delete(ownerId);
  unloadingFloors.delete(ownerId);
  if (tabs.hostOf(ownerId) !== null) tabs.removeTab(ownerId);
  const isFloor = isolatedFloors.delete(ownerId);
  // Unbind the repo; drop it from openFloors only on a deliberate close — a
  // window closing because the app quits must reopen on the next launch.
  // On Windows/Linux closing the last window IS the quit (window-all-closed →
  // teardownAndQuit runs only after this handler), so keep its repo too.
  const hadRepo = floors.repoOf(ownerId) !== null;
  const lastWindowQuits = process.platform !== 'darwin' && openHostCount() === 0;
  floors.unbind(ownerId);
  floorWritesBlocked.delete(ownerId);
  abortTeamAnalyses(ownerId);
  if (hadRepo && !appQuitting && !allowQuit && !lastWindowQuits) persistOpenFloors();
  // A closed floor must not leave its terminals running headless. (Natural
  // onExit teardown — archive + worktree cleanup — still runs per PTY.)
  // The primary closing while other windows remain is a floor close too
  // (the shared god PTY has no owner, so it survives).
  if (isFloor || openHostCount() > 0) { try { ptyManager.killByOwner(wc); } catch { /* best-effort */ } }
  // Leave the floor's hive: the last floor of a hive stops its runtime (god
  // and agents included); other hives are untouched. Not on an app quit —
  // the quit path stops every hive quietly, keeping worktrees for restore.
  pendingAttach.delete(ownerId);
  hiveErrors.delete(ownerId);
  if (!appQuitting && !allowQuit && !lastWindowQuits) {
    void harnesses.detach(ownerId).catch((e) => console.error('[hive] detach:', e));
  }
  const live = liveFloors();
  if (activeFloor === wc) activeFloor = live[0] ?? null;
  if (primaryFloor === wc) {
    primaryFloor = null;
    // Not while the app quits: the next host to close would then hold the
    // primary and overwrite the saved `window.bounds` with its own geometry.
    if (!appQuitting && !allowQuit) {
      for (const w of live) { primaryFloor = w; ptyManager.attachWebContents(w); break; }
    }
    // The layout saved above had no primary: save it with the new one.
    if (!lastWindowQuits) persistLayout();
  }
  syncKeepAwake();
}

/**
 * Create a floor (a repo page) as a WebContentsView in a host window. The
 * PRIMARY floor (no opts) uses the default session, is the default PTY sink,
 * and its host restores saved geometry. A non-primary floor (`{ floor: true }`)
 * gets its own persistent session partition — isolating its renderer state
 * (agents/queues/selection) from every other floor — its new host cascades,
 * and on close it stops only its OWN terminals while the app keeps running.
 * `host`: an existing host id, or 'new' (default) for a host of its own.
 * `savedBounds`: a new host takes the saved `window.bounds` even for a
 * non-primary floor (restoring the primary's host, see restoreLayout).
 */
function createFloor(opts: { floor?: boolean; repoRoot?: string; host?: number | 'new'; savedBounds?: boolean } = {}): Electron.WebContents {
  const isFloor = opts.floor === true;

  // Primary restores saved geometry; floors cascade off the focused host. A
  // restored host that will hold the primary (`savedBounds`) restores it too,
  // even when its first tab is not the primary.
  let geom: WindowBounds | null = null;
  const existing = typeof opts.host === 'number' ? hosts.get(opts.host) : undefined;
  if (!existing) {
    if (isFloor && !opts.savedBounds) geom = floorCascade();
    else { try { geom = clampBounds(persist.getKv('window.bounds')); } catch { geom = null; } }
  }

  const view = new WebContentsView({
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      // Keep Chromium's OS renderer sandbox active; privileged work stays behind
      // the narrow contextBridge/IPC surface owned by the main process.
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      // The renderer runs the hive's heartbeat loops (inbox nudge, message
      // flush, telemetry polls). Chromium throttles timers in occluded windows
      // — incl. behind the LOCK SCREEN — which silently stalls the hive while
      // the user is away. Don't.
      backgroundThrottling: false,
      // Each floor gets its OWN persistent session partition → isolated
      // localStorage so floors never share or stomp each other's office state.
      // The primary keeps the DEFAULT session so existing persisted state loads.
      ...(isFloor ? { partition: `persist:floor-${++floorSeq}` } : {})
    }
  });
  // Dark by default (fork perso), matching the splash — no cream flash at boot.
  view.setBackgroundColor(BACKGROUND);

  // The webContents is the floor's identity and the per-PTY ownership key; it
  // stays valid until the floor's cleanup closes it.
  const wc = view.webContents;
  const ownerId = wc.id;

  floorViews.set(ownerId, view);
  if (isFloor) isolatedFloors.add(ownerId);
  // Bind the floor's repo BEFORE the page loads: the renderer reads its roster
  // synchronously at module load, routed by this binding. A bound floor is
  // attached to its repo's hive (starting that runtime if it is the first floor
  // there), also before the load so its sync reads see their hive. A floor
  // with no repo (the picker) has no hive until a repo is chosen.
  if (opts.repoRoot) {
    const bound = floors.bind(ownerId, opts.repoRoot);
    if (!bound.ok) console.error('[floors] repo already open in another window:', opts.repoRoot);
    else {
      // Before onboarding (no home configured yet) nothing runs; onboarding
      // attaches the bound floors (attachBoundFloors).
      if (hiveConfigured()) {
        const target = repoHive(opts.repoRoot);
        if (target.ok) void attachFloor(ownerId, target.home);
        else {
          console.error('[hive] no hive for', opts.repoRoot, target.error);
          hiveErrors.set(ownerId, target.error);
        }
      }
    }
  }
  // A webContents destroyed outside closeFloorContents (which cleans up from
  // its own 'destroyed' handler) still leaves no floor behind: cleaned up once,
  // out of its host (which closes if left empty, else shows its active tab).
  wc.once('destroyed', () => {
    if (closingFloorContents.has(ownerId) || !floorViews.has(ownerId)) return;
    const hostId = tabs.hostOf(ownerId);
    onFloorClosed(wc, ownerId);
    const host = hostId === null ? undefined : hosts.get(hostId);
    if (!host || host.win.isDestroyed() || closingHosts.has(host.id)) return;
    host.detach(view);
    if (tabs.tabsOf(host.id).length === 0) { host.win.close(); return; }
    const next = tabs.activeOf(host.id);
    const nextView = next === null ? undefined : floorViews.get(next);
    if (nextView) host.show(nextView);
    refreshHost(host.id);
    persistLayout();
  });
  // The page <title> never names the host: it shows the floor's repo.
  wc.on('page-title-updated', () => {
    const hostId = tabs.hostOf(ownerId);
    if (hostId !== null) refreshHost(hostId);
  });
  // The primary is also seeded synchronously so boot events route now.
  if (!isFloor) activeFloor = wc;

  // Permission gate for the renderer (our own trusted, local content). The voice
  // features (Free Flow dictation, Realtime voice) were removed, so nothing needs
  // the microphone: media capture is always denied. Every other permission keeps
  // the app's prior permissive behavior (e.g. clipboard for xterm/editor copy).
  const ses = wc.session;
  ses.setPermissionRequestHandler((_wc, permission, callback) => {
    callback(permission !== 'media');
  });
  ses.setPermissionCheckHandler((_wc, permission) => permission !== 'media');

  // Never opens a window; hands the URL to the OS browser instead.
  //
  // Scheme-checked, because this is now reachable from AUTHOR-CONTROLLED markup:
  // a release drop's iframe has `allow-popups`, so a target="_blank" link in a
  // release body arrives here. http(s) only — an unguarded openExternal will
  // happily launch file://, or a registered custom scheme, on the user's machine.
  wc.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) shell.openExternal(url);
    return { action: 'deny' };
  });

  // The primary is the default PTY sink; floors route purely by per-PTY owner.
  if (!isFloor) { primaryFloor = wc; ptyManager.attachWebContents(wc); }

  // A main-frame reload unmounts the renderer's hire subscription — queue again
  // until the fresh renderer drains. Guard on isMainFrame: a stray sub-frame
  // navigation must NOT flip readiness off (the renderer only drains on mount,
  // so a later deep link would otherwise queue and sit until a full reload).
  wc.on('did-start-navigation', (details) => {
    if (details.isMainFrame) rendererReadyForHires = false;
    // A reload drops the renderer awaiting its team analysis: abort it.
    if (details.isMainFrame && !details.isSameDocument) abortTeamAnalyses(ownerId);
  });

  // Into its host. A new host stays hidden until its first floor has loaded
  // (BaseWindow has no ready-to-show): no flash at boot.
  const host = existing ?? createHost(geom);
  tabs.addTab(host.id, ownerId, { activate: true });
  host.attach(view);
  host.show(view);
  refreshHost(host.id);
  if (!existing) {
    const reveal = (): void => {
      wc.off('did-finish-load', reveal);
      wc.off('did-fail-load', reveal);
      if (!host.win.isDestroyed()) host.win.show();
    };
    wc.once('did-finish-load', reveal);
    wc.once('did-fail-load', reveal);
  }

  if (isDev && process.env.ELECTRON_RENDERER_URL) {
    void wc.loadURL(process.env.ELECTRON_RENDERER_URL);
  } else {
    void wc.loadFile(join(__dirname, '../renderer/index.html'));
  }

  return wc;
}

/** Reopen the floors of the last session, grouped in their host windows as
 *  they were (`plan` from planRestore). Each window's first floor opens its
 *  host, the others join it as tabs, in order. The primary floor keeps the
 *  default session; every other floor gets its own partition. The primary's
 *  host restores the saved bounds, the others cascade. Each host then shows
 *  its saved active tab, and once every floor has loaded the focus ends on
 *  the primary's host. */
function restoreLayout(plan: FloorLayout): void {
  const created: Electron.WebContents[] = [];
  const activeOfHost: Electron.WebContents[] = [];
  let primaryActive: Electron.WebContents | null = null;
  plan.windows.forEach((w, wi) => {
    const holdsPrimary = plan.primary?.window === wi;
    let hostId: number | 'new' = 'new';
    const here: Electron.WebContents[] = [];
    w.repos.forEach((repoRoot, ti) => {
      const isPrimary = holdsPrimary && plan.primary?.tab === ti;
      const wc = createFloor({
        ...(isPrimary ? {} : { floor: true }),
        repoRoot,
        host: hostId,
        ...(hostId === 'new' && holdsPrimary ? { savedBounds: true } : {})
      });
      here.push(wc);
      created.push(wc);
      if (hostId === 'new') hostId = tabs.hostOf(wc.id) ?? 'new';
    });
    const active = here[w.active] ?? here[0];
    const view = active ? floorViews.get(active.id) : undefined;
    const host = typeof hostId === 'number' ? hosts.get(hostId) : undefined;
    if (!active || !view || !host || host.win.isDestroyed()) return;
    tabs.activate(active.id);
    host.show(view);
    refreshHost(host.id);
    activeOfHost.push(active);
    if (holdsPrimary) primaryActive = active;
  });
  // Global events follow the primary's host at boot.
  const target: Electron.WebContents | null = primaryActive ?? activeOfHost[0] ?? null;
  if (!target) return;
  activeFloor = target;
  // Every host reveals itself (and takes the focus) once its first floor has
  // loaded: hand the focus back to the primary's host after the last one.
  let pending = created.length;
  const settle = (): void => {
    if (--pending > 0) return;
    if (!target.isDestroyed() && floorViews.has(target.id) && !unloadingFloors.has(target.id)) focusFloor(target);
  };
  for (const wc of created) {
    let done = false;
    const once = (): void => {
      if (done) return;
      done = true;
      wc.off('did-finish-load', once);
      wc.off('did-fail-load', once);
      settle();
    };
    wc.once('did-finish-load', once);
    wc.once('did-fail-load', once);
  }
}

/** Open a new floor in a host of its own — gated by the multiWindow flag.
 *  Returns the floor's webContents, or null when the feature is off (the entry
 *  points are hidden in that case, but the IPC stays defensive). */
function openFloor(): Electron.WebContents | null {
  if (!readConfig().multiWindow) return null;
  return createFloor({ floor: true });
}

/** Open a new floor (the repo picker) as a tab — of `hostId`, else of the
 *  focused host, else in a host of its own. Gated by the multiWindow flag. The
 *  new tab becomes the active, focused one. */
function openTab(hostId?: number): Electron.WebContents | null {
  if (!readConfig().multiWindow) return null;
  const target = hostId ?? focusedHost()?.id;
  const host = target === undefined ? undefined : hosts.get(target);
  const usable = !!host && !host.win.isDestroyed() && !closingHosts.has(host.id);
  const wc = createFloor({ floor: true, host: usable ? host.id : 'new' });
  // A new host shows itself once its floor has loaded (no early flash).
  if (usable) focusFloor(wc);
  return wc;
}

/** The active floor of the focused host (never the tab bar), or null. */
function focusedFloor(): Electron.WebContents | null {
  const host = focusedHost();
  const id = host ? tabs.activeOf(host.id) : null;
  const wc = id === null ? undefined : floorViews.get(id)?.webContents;
  return wc && !wc.isDestroyed() ? wc : null;
}

/** The View menu, spelled out: Electron's reload / forcereload roles act only on
 *  a focused BrowserWindow and toggledevtools on its owner BrowserWindow — a
 *  host is a BaseWindow, so they do nothing. Every item acts on the focused
 *  host's ACTIVE floor (the zoom roles would hit the tab bar when it holds the
 *  focus). */
function viewMenu(isMac: boolean): Electron.MenuItemConstructorOptions {
  const onFloor = (fn: (wc: Electron.WebContents) => void) => (): void => {
    const wc = focusedFloor();
    if (wc) fn(wc);
  };
  return {
    label: 'View',
    submenu: [
      { label: 'Reload', accelerator: 'CmdOrCtrl+R', click: onFloor((wc) => wc.reload()) },
      { label: 'Force Reload', accelerator: 'CmdOrCtrl+Shift+R', click: onFloor((wc) => wc.reloadIgnoringCache()) },
      { label: 'Toggle Developer Tools', accelerator: isMac ? 'Alt+CmdOrCtrl+I' : 'Ctrl+Shift+I', click: onFloor((wc) => wc.toggleDevTools()) },
      { type: 'separator' },
      { label: 'Actual Size', accelerator: 'CmdOrCtrl+0', click: onFloor((wc) => wc.setZoomLevel(0)) },
      { label: 'Zoom In', accelerator: 'CmdOrCtrl+Plus', click: onFloor((wc) => wc.setZoomLevel(wc.getZoomLevel() + 0.5)) },
      { label: 'Zoom Out', accelerator: 'CmdOrCtrl+-', click: onFloor((wc) => wc.setZoomLevel(wc.getZoomLevel() - 0.5)) },
      { type: 'separator' },
      { role: 'togglefullscreen' }
    ]
  };
}

/** Build + install the application menu, with or without multiWindow (then no
 *  New Tab / New Window / Close Tab, but a Close Window). Never Electron's
 *  default menu: its View roles are broken on a BaseWindow (see viewMenu).
 *  Role-based items elsewhere so copy/paste/quit/etc. work per-platform. */
function installAppMenu(multiWindow: boolean): void {
  const isMac = process.platform === 'darwin';
  const fileItems: Electron.MenuItemConstructorOptions[] = multiWindow
    ? [
      // Off macOS, plain Ctrl+T / Ctrl+W belong to the floors' terminals.
      { label: 'New Tab', accelerator: isMac ? 'CmdOrCtrl+T' : 'Ctrl+Shift+T', click: () => { openTab(); } },
      { label: 'New Window', accelerator: 'CmdOrCtrl+Shift+N', click: () => { openFloor(); } },
      { type: 'separator' },
      // The focused HOST's active tab — not the focused webContents, which may be
      // the tab bar.
      { label: 'Close Tab', accelerator: isMac ? 'CmdOrCtrl+W' : 'Ctrl+Shift+W', click: () => { closeActiveTab(); } }
    ]
    : [
      // Off macOS, plain Ctrl+W belongs to the floor's terminals.
      { label: 'Close Window', accelerator: isMac ? 'CmdOrCtrl+W' : 'Ctrl+Shift+W', click: () => { focusedHost()?.win.close(); } }
    ];
  const template: Electron.MenuItemConstructorOptions[] = [
    ...(isMac ? [{ role: 'appMenu' as const }] : []),
    {
      label: 'File',
      submenu: isMac ? fileItems : [...fileItems, { type: 'separator' as const }, { role: 'quit' as const }]
    },
    // The Edit menu is spelled out rather than `{ role: 'editMenu' }` for one
    // reason: `registerAccelerator: false` on the clipboard items.
    //
    // A registered accelerator is claimed by the MENU, which then replays the
    // action through `webContents.paste()` — an async hop that runs a beat after
    // the keystroke. Dictation tools (Muesli, Wispr Flow, …) insert text by
    // stashing the clipboard, writing the transcript, sending the paste key, and
    // restoring the old clipboard immediately; the menu's late paste therefore
    // read the RESTORED clipboard and typed the user's previous copy instead of
    // what they had just said. It hit the terminal and the composer alike,
    // because both were downstream of the same replay.
    //
    // With registerAccelerator false the item still shows its shortcut, but the
    // key is left for the focused element to handle inline — xterm's own paste
    // handler and the textarea's native paste event both read the clipboard
    // synchronously, inside the keystroke, before any restore can land.
    {
      label: 'Edit',
      submenu: [
        { role: 'undo' as const, registerAccelerator: false },
        { role: 'redo' as const, registerAccelerator: false },
        { type: 'separator' as const },
        { role: 'cut' as const, registerAccelerator: false },
        { role: 'copy' as const, registerAccelerator: false },
        { role: 'paste' as const, registerAccelerator: false },
        { role: 'selectAll' as const, registerAccelerator: false }
      ]
    },
    viewMenu(isMac),
    // Off macOS the Window role menu carries role 'close' with a registered
    // Ctrl+W: it would take plain Ctrl+W from the terminals and close the host.
    isMac
      ? { role: 'windowMenu' }
      : { label: 'Window', submenu: [{ role: 'minimize' }, { role: 'zoom' }] }
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}


// ─── IPC: pty lifecycle ─────────────────────────────────────────────────────
/** Codex stores its rollout transcripts under a PER-AGENT CODEX_HOME
 *  (<hive>/agents/<id>/.codex/sessions/<Y>/<M>/<D>/rollout-*-<sessionId>.jsonl).
 *  A NEWLY added agent gets an empty CODEX_HOME, so `codex resume <sid>` finds
 *  nothing and silently opens a BLANK session — which is exactly what the Add
 *  Agent "resume session" field looked like it was doing. Find the agent whose
 *  CODEX_HOME owns this rollout and RETURN that home so the resumed agent can be
 *  pointed at it (the rollout AND its state_5.sqlite index live there together). */
function findCodexHomeForSession(sessionId: string, siblingsRoot: string): string | null {
  try {
    if (!sessionId || !/^[0-9a-fA-F][0-9a-fA-F-]{15,}$/.test(sessionId)) return null;
    let fallbackHome: string | null = null;
    // Walk each sibling agent's CODEX_HOME (<agent>/.codex) looking for the
    // rollout that owns this session. We RETURN that home rather than copy the
    // rollout out of it: Codex indexes sessions in its state_5.sqlite, so a lone
    // rollout file in a fresh home is invisible to `codex resume`. Pointing the
    // resumed agent at the OWNING home gives it the rollout AND the index.
    let agents: Array<{ name: string; isDirectory(): boolean }>;
    try {
      agents = readdirSync(siblingsRoot, { withFileTypes: true }) as unknown as Array<{ name: string; isDirectory(): boolean }>;
    } catch { return null; }
    for (const a of agents) {
      if (!a.isDirectory()) continue;
      const home = join(siblingsRoot, a.name, '.codex');
      const sessions = join(home, 'sessions');
      if (!existsSync(sessions)) continue;
      const stack = [sessions];
      let hasRollout = false;
      while (stack.length && !hasRollout) {
        const d = stack.pop() as string;
        let ents: Array<{ name: string; isDirectory(): boolean; isFile(): boolean }>;
        try {
          ents = readdirSync(d, { withFileTypes: true }) as unknown as Array<{ name: string; isDirectory(): boolean; isFile(): boolean }>;
        } catch { continue; }
        for (const e of ents) {
          const pth = join(d, e.name);
          if (e.isDirectory()) stack.push(pth);
          else if (e.isFile() && e.name.endsWith('.jsonl') && e.name.includes(sessionId)) { hasRollout = true; break; }
        }
      }
      if (!hasRollout) continue;
      // Prefer the home whose Codex state DB actually INDEXES this session — a
      // fresh/seeded home may carry only a stray rollout copy (no index), which
      // `codex resume` can't open. Match the id as raw bytes in state_5.sqlite
      // (+ its WAL). Homes with the rollout but no index are a last-resort fallback.
      const idBuf = Buffer.from(sessionId);
      let indexed = false;
      for (const db of ['state_5.sqlite', 'state_5.sqlite-wal']) {
        try { if (readFileSync(join(home, db)).includes(idBuf)) { indexed = true; break; } } catch { /* no db */ }
      }
      if (indexed) return home;
      if (!fallbackHome) fallbackHome = home;
    }
    return fallbackHome;
  } catch (e) {
    console.error('[resume] findCodexHomeForSession failed:', e);
    return null;
  }
}

/** A spawn that did not start a PTY must not leave its hive recorded for the id
 *  (unless an earlier PTY with that id is still alive). */
function forgetDeadPtyHive(id: string, rt: HarnessRuntime): void {
  if (ptyHive.get(id) === rt.home && !ptyManager.list().some((p) => p.id === id)) ptyHive.delete(id);
}

/** Undo what a spawn did for a hive that stopped before its PTY started: the
 *  fresh isolated worktree (no work in it yet), the agent's proxy sidecar, the
 *  bookkeeping, and the PTY's hive record. */
async function rollBackStoppedHiveSpawn(id: string, rt: HarnessRuntime): Promise<void> {
  const agentId = rt.ptyToAgent.get(id);
  rt.ptyToAgent.delete(id);
  if (agentId) { try { rt.hive.stopProxyBridge(agentId); } catch { /* best-effort */ } }
  const wtPath = rt.worktreePaths.get(id);
  const origCwd = rt.worktreeOrigins.get(id) ?? wtPath;
  const subdir = rt.worktreeSubdirs.get(id);
  rt.worktreePaths.delete(id);
  rt.worktreeOrigins.delete(id);
  rt.worktreeSubdirs.delete(id);
  forgetDeadPtyHive(id, rt);
  if (wtPath && origCwd) {
    try {
      await unlinkWorktreeDeps(origCwd, wtPath, subdir);
      const r = await removeWorktree(origCwd, wtPath);
      if (!r.ok) console.error('[worktree] rollback removeWorktree failed:', r.error);
    } catch (e) { console.error('[worktree] rollback threw:', e); }
  }
  console.warn(`[hive] spawn of ${id} abandoned: its hive (${rt.key}) stopped meanwhile`);
}

/** The floor of `rt` that owns a god-hired worker: the one whose repo contains
 *  the worker's cwd, else the hive's first floor. Its terminal and its card
 *  live there only. */
function workerOwnerFloor(rt: HarnessRuntime, cwd: string): Electron.WebContents | null {
  const sinks = floorSinks(rt.home);
  const real = (p: string): string => { try { return realpathSync(p); } catch { return resolve(p); } };
  const target = real(cwd);
  for (const wc of sinks) {
    const repo = floors.repoOf(wc.id);
    if (!repo) continue;
    const root = real(repo);
    if (target === root || target.startsWith(root + sep)) return wc;
  }
  return sinks[0] ?? null;
}

/** Spawn options shared by the `pty:spawn` IPC handler and the god-triggered
 *  ephemeral-worker watcher. */
type AgentSpawnOptions = SpawnOptions & { hive?: AgentMeta; isolate?: boolean; reuseWorktree?: boolean; resume?: boolean; requireResume?: boolean; resumeSessionId?: string; provider?: AgentProvider; noAutoInstall?: boolean };

ipcMain.handle('pty:spawn', async (evt, opts: AgentSpawnOptions) => {
  if (!opts || typeof opts.id !== 'string' || typeof opts.cwd !== 'string' || typeof opts.command !== 'string') {
    return { ok: false, error: 'invalid SpawnOptions' };
  }
  // A page about to be replaced (repo bind, dev home switch) must not spawn:
  // its config / floor are stale, and the reloaded page boots its own agents.
  if (floorWritesBlocked.has(evt.sender.id)) return { ok: false, error: 'window reloading' };
  // A floor closed as a tab (out of its host, unloading) or not a floor at all:
  // its PTY would have no owner and route to the primary, maybe another hive.
  if (!floorViews.has(evt.sender.id) || unloadingFloors.has(evt.sender.id)) return { ok: false, error: 'no window' };
  // Record the spawning window as the PTY's owner so its output routes ONLY back
  // to that floor, then run the shared spawn core.
  const owner = hostWindowOf(evt.sender) ? evt.sender : null;
  // The PTY belongs to the floor's hive. A floor with no hive yet (onboarding)
  // has nothing to spawn into.
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, error: 'no hive' };
  // A floor spawns only into its own hive's id space: an id of another hive
  // could take over that hive's live PTY (its ptyHive record).
  if (!isPtyIdOfHive(opts.id, rt.key)) return { ok: false, error: 'pty id of another hive' };
  return spawnAgentCore(opts, owner, rt);
});

/** Core agent-spawn logic — provider inference, the missing-CLI installer
 *  short-circuit, git-worktree isolation, hive provisioning, model/resume flags,
 *  and the final PTY spawn. Extracted VERBATIM from the `pty:spawn` IPC handler so
 *  it can ALSO be invoked by the god-triggered ephemeral-worker watcher (which has
 *  no renderer `evt`). `owner` is the window that should receive this PTY's output
 *  (null → the primary window). `rt` is the hive the agent joins: its env
 *  (HIVE_ROOT, HIVE_SOCK, AGENT_DIR, palace, worktree root) all come from it. */
async function spawnAgentCore(opts: AgentSpawnOptions, owner: Electron.WebContents | null, rt: HarnessRuntime): Promise<{ ok: boolean; error?: string; cwd?: string; worktreePath?: string; resumeNotFound?: boolean; resumed?: boolean; seedPrompt?: string }> {
  // ── cwd INGESTION — expand `~` exactly once, here ───────────────────────────
  // This is the single door every agent spawn comes through (`pty:spawn` IPC and
  // the god-triggered ephemeral-worker watcher), so it is where a user-typed
  // `~/dev/foo` becomes an absolute path. Only a shell expands `~`; Node treats it
  // as a literal dir, so without this every downstream existsSync/statSync fails
  // with `cwd does not exist`. Expanding BEFORE hive provisioning is what makes the
  // registry store an ABSOLUTE cwd (and `cwdValid: true`). The resolved value is
  // returned to the caller so the renderer records the same absolute path.
  opts.cwd = expandTilde(opts.cwd);
  if (opts.hive) opts.hive = { ...opts.hive, cwd: expandTilde(opts.hive.cwd) };
  // The god is owner-less: every floor of his hive sees him and no floor close
  // kills him.
  const sharedPty = isSharedPtySpawn(opts);
  // A live PTY of another hive keeps its id: re-recording it here would hand
  // its output, exit and teardown to this hive.
  const recorded = ptyHive.get(opts.id);
  if (recorded && recorded !== rt.home && ptyManager.list().some((p) => p.id === opts.id)) {
    return { ok: false, error: 'pty id in use by another hive' };
  }
  // Record the PTY's hive before it can produce output or exit: routing of a
  // shared PTY, the exit handler and every teardown resolve the hive from it.
  ptyHive.set(opts.id, rt.home);
  // Which CLI is this? Explicit wins; else inferred from the binary
  // (claude/codex/grok/agy). Non-Claude providers skip every Claude-only spawn step
  // below. Persist the resolved provider onto opts (+ hive meta) so the registry
  // record and downstream provider-aware steps agree on one value.
  const provider = inferAgentProvider(opts.command, opts.provider ?? opts.hive?.provider);
  const claudeProvider = isClaudeProvider(provider);
  opts.provider = provider;
  if (opts.hive) opts.hive = { ...opts.hive, provider };
  // ── Missing engine CLI → run its installer visibly (pre-spawn) ───────────────
  // If the agent's engine binary (claude/codex/…) isn't installed, spawning it
  // just dies with "— process exited (code 1) —" and the user has no idea why.
  // Detect the absent binary BEFORE spawning and, in this SAME terminal, print a
  // banner + RUN the provider's install command so the user can watch it (and
  // complete any interactive sign-in). On a CLEAN install exit the PTY-exit handler
  // auto restart-and-continues — it re-runs THIS spawn (with noAutoInstall) so the
  // freshly-installed CLI launches in the SAME pty/window, no user click. STRICTLY
  // pre-spawn: a non-zero exit from a CLI that DID start never reaches here, so there
  // is no install loop; and the relaunch's noAutoInstall guarantees the installer
  // can't fire twice. Providers with no known installer get a manual hint only (and
  // are NOT armed for relaunch) — nothing arbitrary is ever auto-run. We short-circuit
  // BEFORE worktree/hive/Claude-flag setup: ptyToAgent + worktreePaths stay unset for
  // this id, so when the install PTY exits teardownPty is a harmless no-op (the agent
  // isn't archived and no worktree is torn down) before the relaunch takes over.
  {
    const bin = opts.command.trim().split(/\s+/)[0] || opts.command;
    if (bin && !opts.noAutoInstall && !ptyManager.isCommandAvailable(bin)) {
      // The installer commands are `npm install -g …`. Probe for npm the same way
      // we probe for the engine CLI, so a no-Node machine gets the node-free rung
      // (or an honest manual hint) instead of watching `npm: not found` scroll by.
      // An npm whose Node is BELOW the floor counts as unavailable: founder rule
      // (2026-08-07) is "their Node newer than ours → leave it alone; absent or
      // older → install the latest stable for them".
      const npmAvailable =
        ptyManager.isCommandAvailable('npm') &&
        nodeIsUsable(detectNodeVersion(ptyManager.commandPath('node')));
      // Only reach the network when we actually need to (npm missing/too old);
      // resolveNodeInstaller is timeout-bounded and returns null offline, which
      // simply drops the ladder to the native/manual rung.
      const nodeInstaller = npmAvailable ? null : await resolveNodeInstaller();
      const rung = chooseInstallRung(installInfoForProvider(provider), npmAvailable, nodeInstaller);
      if (runtimeForHome(rt.home) !== rt) { forgetDeadPtyHive(opts.id, rt); return { ok: false, error: 'hive stopped' }; }
      const res = ptyManager.spawn(
        {
          id: opts.id,
          cwd: opts.cwd,
          command: bin,
          cols: opts.cols,
          rows: opts.rows,
          shellScript: buildMissingCliScript(bin, provider, npmAvailable, process.platform, nodeInstaller)
        },
        owner,
        sharedPty
      );
      // Arm auto restart-and-continue: when this installer PTY exits cleanly, the
      // exit handler re-runs the spawn so the just-installed CLI launches in place
      // (no user click). Only when an installer actually RAN (a provider with no
      // bundled installer just prints a manual hint and exits 0 — relaunching there
      // would spawn the still-missing binary and die) and the PTY actually started.
      // …keyed on the RUNG, not on `installCommand`: the manual rung prints a hint
      // and exits 0, and relaunching there would just respawn the still-missing
      // binary and die with the bare "process exited (code 1)" this whole path exists
      // to replace.
      if (res.ok && rung.command) {
        pendingInstallRelaunch.set(opts.id, { opts, owner, bin, rung: rung.kind });
      }
      if (!res.ok) forgetDeadPtyHive(opts.id, rt);
      syncKeepAwake();
      return res;
    }
  }
  // Git isolation: when requested and the cwd is a real repo, give this agent
  // its own worktree on an `agent/<id>` branch so it can't clobber other agents'
  // (or the user's) working tree. Best-effort — a failure falls back to the
  // shared cwd rather than blocking the spawn.
  // NOTE (tracked, not yet hardened): the restore flow passes isolate:false and
  // re-enters the existing worktree by cwd, so it never reaches here. But a stale
  // `isolate:true` recipe spawned against an already-existing worktree path would
  // make addWorktree below conflict (path/branch exists) and fall back to the base
  // cwd — reuse-existing-worktree handling here is the follow-up.
  let baseBranchHint: string | undefined;
  if (opts.isolate === true && await isRepo(opts.cwd)) {
    try {
      const origCwd = opts.cwd;
      const wtRoot = join(rt.home, 'worktrees');
      // The id is renderer-supplied (validated only as a string). Slugify it so a
      // crafted id can't inject path separators, then assert the resolved path
      // stays under the worktrees root (defends against bare '..' that slugify
      // leaves intact). If it would escape, bail isolation → fall back to cwd.
      const seg = (opts.hive?.id ?? opts.id).replace(/[^A-Za-z0-9._-]/g, '-');
      const wtPath = join(wtRoot, seg);
      if (!resolve(wtPath).startsWith(resolve(wtRoot) + sep)) {
        console.error('[worktree] refusing unsafe worktree path for id:', opts.hive?.id ?? opts.id);
      } else {
        const [br, top] = await Promise.all([
          getBranch(origCwd),
          runGit(origCwd, ['rev-parse', '--show-toplevel'])
        ]);
        const baseBranch = 'current' in br && br.current ? br.current : 'main';
        baseBranchHint = baseBranch;
        // Anchor on the checkout the agent was launched in (its toplevel: works for a
        // linked worktree, bare layout, submodule), main repo root only as fallback, and
        // today's behaviour (origCwd) if both fail. The agent then starts in the same
        // sub-folder it was asked to work in.
        let realOrig = origCwd;
        try { realOrig = realpathSync(origCwd); } catch { /* keep as is */ }
        let repoRoot = top.ok && top.stdout.trim() ? top.stdout.trim() : (await mainRepoRoot(origCwd)) ?? origCwd;
        try { repoRoot = realpathSync(repoRoot); } catch { /* keep as is */ }
        const wt = await addWorktree(repoRoot, wtPath, baseBranch, { reuseBranch: opts.reuseWorktree === true });
        if (wt.ok) {
          // Fall back to the worktree root if the sub-folder isn't tracked (absent from the checkout).
          const startCwd = worktreeCwd(wtPath, repoRoot, realOrig);
          opts.cwd = existsSync(startCwd) ? startCwd : wtPath;
          const subdir = relative(wtPath, opts.cwd).split(sep).join('/');
          rt.worktreePaths.set(opts.id, wtPath);
          rt.worktreeOrigins.set(opts.id, repoRoot);
          if (subdir) rt.worktreeSubdirs.set(opts.id, subdir);
          const deps = await linkWorktreeDeps(repoRoot, wtPath, subdir || undefined);
          if (!deps.ok) console.error('[worktree] dependency link failed:', deps.error);
        } else {
          console.error('[worktree] addWorktree failed:', wt.error);
        }
      }
    } catch (e) {
      console.error('[worktree] isolation failed:', e);
    }
  }
  // Proxy-tier CLIs (qwen/crush) route their LLM traffic through a loopback sidecar
  // whose UPSTREAM comes from the preset's bridge.baseUrlEnv. For the local-LLM path,
  // feed the user's configured base URL as that upstream so the proxy forwards to
  // their endpoint (Ollama/LM Studio/vLLM): handed to ensureAgent and put in THIS
  // spawn's env only (never process.env, which every later spawn — of any hive —
  // would inherit). The hive's own env then points the CLI at the loopback proxy.
  // (Crush's baseUrlEnv is an inert sentinel used ONLY as this upstream source; its
  // real routing is the per-agent CRUSH_GLOBAL_CONFIG base_url.)
  let proxyUpstream: string | undefined;
  if (opts.hive && (provider === 'crush' || provider === 'qwen')) {
    const bridge = providerPreset(provider).bridge;
    const baseUrl = readConfig().providerBaseUrls?.[provider];
    if (bridge && bridge.kind === 'proxy' && baseUrl) {
      proxyUpstream = baseUrl;
      opts.env = { ...(opts.env ?? {}), [bridge.baseUrlEnv]: baseUrl };
    }
  }
  // If the agent carries hive metadata, provision its workspace and add
  // provider-specific spawn injection. Non-Claude providers get shared AGENT_*
  // env only; Claude Code also gets prompt/settings hook args.
  // Protocol seed that must be TYPED into a bare TUI after boot (Crush —
  // seedDelivery:'type-into-tui') rather than passed on argv. Surfaced in the spawn
  // result so the renderer types it through the per-pty write-chain. (ondev-b)
  let seedPrompt: string | undefined;
  if (opts.hive && rt.hive.enabled()) {
    try {
      // Never blocks the spawn: any failure just omits the Projet block.
      let project: ProjectInfo | undefined;
      if (!opts.hive.isGod) {
        try { project = await resolveProjectInfo(opts.cwd, { baseBranch: baseBranchHint }); } catch { /* spawn without project */ }
      }
      const inj = await rt.hive.ensureAgent(
        { ...opts.hive, cwd: opts.cwd, provider, project },
        {
          semanticMemory: rt.memory.active(),
          knowledgeGraph: knowledge.active(),
          // Bake the ABSOLUTE KG CLI path into the agent's prompt. The prompt used
          // to spell it `$KG_CLI`, which is POSIX-only: under cmd.exe/PowerShell it
          // expands to nothing, so every knowledge-graph instruction was dead on a
          // Windows floor. Empty when the KG is off (the line isn't emitted then).
          kgCliPath: knowledge.env().KG_CLI,
          theme: resolveTerminalTheme(readConfig().terminalTheme),
          // W3 — default-MCP consent state + the bundled skills source dir.
          mcpDefaults: readConfig().mcpDefaults,
          skillsDir: skillsResourceDir(),
          // The shared palace is mutated by the agent's own `mempalace` calls, so
          // the OS sandbox must let it through (empty when memory is off).
          extraWritableDirs: [rt.memory.env().MEMPALACE_PALACE_PATH].filter((p): p is string => !!p),
          upstreamBaseUrl: proxyUpstream
        }
      );
      opts.args = [...(opts.args ?? []), ...inj.args];
      seedPrompt = inj.seedPrompt;
      // A degraded spawn (proxy bridge never bound) is told to the user the same
      // way breaker escalations are: a native toast, gated on the notifications
      // setting. The hive already logged it and pushed hive:degraded to the floor.
      if (inj.degraded) breakerToast('Agent running degraded', inj.degraded);
      // Point the agent's mempalace CLI at the shared palace + the `kg` CLI at the
      // enterprise knowledge store (both no-ops / empty when their flags are off).
      opts.env = { ...(opts.env ?? {}), ...inj.env, ...rt.memory.env(), ...knowledge.env() };
      // Telemetry is one app-global collector: tag every sample with its hive.
      if (opts.env.OTEL_RESOURCE_ATTRIBUTES) {
        opts.env.OTEL_RESOURCE_ATTRIBUTES = [opts.env.OTEL_RESOURCE_ATTRIBUTES, `hive.key=${rt.key}`].join(',');
      }
    } catch (e) {
      // Hive provisioning is best-effort; never block a spawn on it.
      console.error('[hive] ensureAgent failed:', e);
    }
  }
  // Long-run guardrails + tiering (Lane A #6.4/#6.6). All additive to the args
  // already assembled (incl. the hive injection); an explicit choice always wins.
  // Set when an explicit Add Agent "resume session" id couldn't be located and we
  // silently fell back to a fresh session — returned so the dialog can surface it.
  let resumeNotFound = false;
  // Set when `--resume` was actually attached (explicit id or restore-on-restart),
  // so the renderer can skip re-orienting a god/assistant that resumed its thread.
  let didResume = false;
  // Claude-only — these are Claude Code flags; other CLIs carry their own flags
  // in the command string the renderer already built.
  if (opts.hive && claudeProvider) {
    const cfg = readConfig();
    // Permission posture (D9): only a GUI hire (Add Agent) builds its command
    // through buildSpawnCommand, which bakes autoMode's bypass flag into the
    // command STRING before this function ever sees it. A main-only spawn (the
    // ephemeral-worker watcher, a voice hire) skips that step entirely, so it
    // previously reached here with neither the flag nor any equivalent — every
    // other Claude spawn path got the user's autoMode posture and this one
    // didn't. argsWithAutoModeFlag is idempotent (a GUI spawn's args already has
    // the flag, so this is a no-op for it) and is the SAME check spawnAgentCore
    // already applies for opencode/crush et al a few lines below via
    // HIVE_AUTO_APPROVE — one global toggle, one posture, every spawn path.
    // Confirmed live: a worker spawned without this flag deadlocked — a
    // cross-session message to it came back "held for the recipient user's
    // approval" with no surface for anyone to ever grant that approval.
    const args = argsWithAutoModeFlag(opts.args ?? [], cfg.autoMode, provider);
    // Model precedence: an explicit per-agent --model (from the renderer) wins;
    // else the user's global defaultModel; else the role-based default tier. The
    // GOD is special-cased: it has its own engine config (godProvider/godModel), so
    // modelForRole resolves it and that wins over the worker-oriented defaultModel.
    if (!args.includes('--model')) {
      const m = opts.hive.isGod
        ? modelForRole(opts.hive, cfg)
        : cfg.defaultModel ?? modelForRole(opts.hive, cfg);
      if (m) args.push('--model', m);
    }
    // Name the Remote Control session after the agent (Durin, Balin, Dev1…) so it
    // is identifiable in claude.ai / the mobile app. Otherwise Claude defaults the
    // prefix to the machine hostname (e.g. "vyapaks-macbook-pro-…"), which is
    // opaque when several agents run at once — especially with remoteControlAtStartup
    // on, where RC auto-enables for every session. Slugify the friendly name into a
    // single safe token; Claude still appends its own random suffix for uniqueness.
    if (!args.includes('--remote-control-session-name-prefix')) {
      const label = (opts.hive.name || opts.hive.id || '')
        .trim().replace(/[^A-Za-z0-9._-]+/g, '-').replace(/^-+|-+$/g, '');
      if (label) args.push('--remote-control-session-name-prefix', label);
    }
    // Coarse runaway cap.
    if (typeof cfg.maxTurns === 'number' && cfg.maxTurns > 0 && !args.includes('--max-turns')) {
      args.push('--max-turns', String(cfg.maxTurns));
    }
    // Resume: an explicit session id (Add Agent "resume session" field, #2) wins,
    // else this agent's last recorded session (#1 restore-on-restart / #6.6a).
    // Seed the transcript into the target cwd's Claude project dir first — Claude
    // keys sessions by cwd, so a session started elsewhere is invisible until its
    // `.jsonl` is copied across. Only attach `--resume` if the transcript is
    // actually present (already or after the copy); otherwise fall back to a fresh
    // session rather than launching a `--resume` against a missing id.
    const explicitSid = typeof opts.resumeSessionId === 'string' ? opts.resumeSessionId.trim() : '';
    const sid = explicitSid || (opts.resume === true ? rt.hive.lastSession(opts.hive.id) : undefined);
    if (sid && !args.includes('--resume')) {
      if (seedSessionTranscript(opts.cwd, sid)) {
        // Le démon d'arrière-plan de Claude Code peut encore tenir cette session
        // (terminal fermé avec l'app) : `--resume` sortirait alors en code 1.
        const bin = opts.command.trim().split(/\s+/)[0] || opts.command;
        if (await releaseBackgroundSession(resolveCliCommand(bin), sid)) {
          console.warn(`[resume] session "${sid}" tenue en arrière-plan par Claude Code — arrêtée avant reprise`);
        }
        args.push('--resume', sid);
        didResume = true;
      } else if (explicitSid) {
        // The user typed a session id in the Add Agent dialog but it isn't in any
        // Claude project dir — we fall back to a FRESH session rather than a broken
        // `--resume`. Make that non-silent: warn on the floor and flag it back to
        // the renderer so the dialog can tell the user 'started fresh'.
        console.warn(`[resume] session "${explicitSid}" not found in any Claude project dir — starting a fresh session`);
        resumeNotFound = true;
      }
    }
    opts.args = args;
  }
  // Idempotent session resume on respawn (#6.6a) — provider-aware: Claude
  // `--resume <sid>`, Grok `--resume <sid>`, Antigravity `--conversation <id>`.
  // The recorded session id comes from hook payloads, so
  // a restored worker continues its prior CLI session. Only when requested AND a
  // prior id exists for this agent.
  // Claude resume — incl. transcript seeding + only-attach-when-present — is
  // handled in the Claude-only block above; this generic flag path covers the
  // other CLIs (it must not blindly attach `--resume` when the seed failed).
  if (opts.hive && !claudeProvider) {
    const preset = providerPreset(provider);
    const rf = preset.resumeFlag;
    const rsub = preset.resumeSubcommand;
    // An id typed into Add Agent's "resume session" field wins; otherwise fall
    // back to this agent's own recorded session (restart-in-place). Previously
    // resumeSessionId was read ONLY in the Claude branch, so a Codex agent
    // silently ignored it and started a brand-new empty session.
    const typedSid = typeof opts.resumeSessionId === 'string' ? opts.resumeSessionId.trim() : '';
    const sid = typedSid || (opts.resume === true ? rt.hive.lastSession(opts.hive.id) : undefined);
    if (sid && rf) {
      const args = opts.args ?? [];
      if (!args.includes(rf)) { args.push(rf, sid); opts.args = args; didResume = true; }
    } else if (sid && rsub) {
      // Subcommand form (Codex): `codex resume [OPTIONS] [SESSION_ID]` — the
      // subcommand MUST be argv[0], the id trails the flags. Codex indexes
      // sessions in state_5.sqlite, so a fresh agent's empty CODEX_HOME can't
      // resume by id. If this agent's own home already has the session, resume in
      // place; otherwise point CODEX_HOME at the agent home that OWNS it (that
      // home has both the rollout and the sqlite index).
      const myHome = (opts.env ?? {}).CODEX_HOME;
      const agentsRoot = myHome ? dirname(dirname(myHome)) : '';
      const ownerHome = agentsRoot ? findCodexHomeForSession(sid, agentsRoot) : null;
      if (!ownerHome) {
        console.warn(`[resume] codex session "${sid}" not found in any agent CODEX_HOME - starting fresh`);
        if (typedSid) resumeNotFound = true;
      } else {
        if (ownerHome !== myHome) opts.env = { ...(opts.env ?? {}), CODEX_HOME: ownerHome };
        const args = opts.args ?? [];
        // Positional order matters: `codex resume [OPTIONS] [SESSION_ID] [PROMPT]`.
        // The hive identity prompt rides in `args` as a POSITIONAL (codex has no
        // prompt flag), so the id must come BEFORE it — appending the id last made
        // codex read the prompt as SESSION_ID ("No saved session found with ID
        // You are \"Dev2\"…") and the id as the prompt.
        if (args[0] !== rsub) { opts.args = [rsub, sid, ...args]; didResume = true; }
        console.log('[resume] codex resume', sid, 'in', ownerHome);
      }
    }
  }
  if (opts.requireResume === true && !didResume) {
    forgetDeadPtyHive(opts.id, rt);
    return {
      ok: false,
      error: 'Existing session could not be resumed; no replacement process was started.',
      ...(resumeNotFound ? { resumeNotFound: true } : {})
    };
  }
  // Remember which agent owns this PTY so closing the tab can archive it. A
  // live terminal means active — ensureAgent above already cleared `archived`.
  if (opts.hive?.id) {
    rt.ptyToAgent.set(opts.id, opts.hive.id);
    // Worker inbox-wake watchdog (#151): boot grace starts at spawn so the
    // initial orientation prompt is never mistaken for an idle agent.
    rt.workerWake.noteSpawn(opts.id);
  }
  // Pre-accept Claude Code's bypass-mode warning + folder-trust dialog so the
  // agent (spawned with --permission-mode bypassPermissions) doesn't stall on an
  // interactive prompt it can't answer and exit code 1. Best-effort, never blocks.
  // Claude-only — other CLIs handle their own permission UX.
  if (claudeProvider) {
    try { ensureClaudePermissionsAccepted(opts.cwd); } catch { /* never block spawn */ }
  }
  // Suppress first-run interactive prompts for providers that need it (e.g. Codex
  // directory-trust gate via CODEX_NON_INTERACTIVE). Merges into any env already
  // set on opts.
  const nonInteractiveEnv = nonInteractiveEnvForProvider(provider);
  if (Object.keys(nonInteractiveEnv).length > 0) {
    opts.env = { ...(opts.env ?? {}), ...nonInteractiveEnv };
  }
  // ── BYOK keys + per-provider config for the non-Claude CLI engines (v0.3.1) ──
  // OpenCode / Crush / pi / qwen read BYOK API keys from standard env vars and, for
  // the local-LLM path, a per-provider base URL. Keys are write-only in the broker
  // (read MAIN-ONLY here, never logged); base URLs ride HarnessConfig. Claude/codex
  // use their own login, so they skip this. Dwalin guardrails #3/#4/#5.
  if (opts.hive && (provider === 'opencode' || provider === 'crush' || provider === 'pi' || provider === 'qwen')) {
    const cfg = readConfig();
    const extra: Record<string, string> = {};
    // 1) BYOK keys — LEAST-PRIVILEGE (Dwalin/Balin NIT-2): inject ONLY the key for the
    //    spawned model's provider prefix when we can identify it; fall back to all
    //    stored keys when the model/prefix is unknown (default model, qwen slugs,
    //    custom). Reduces the blast radius vs handing every CLI all keys.
    const modelIdx = (opts.args ?? []).indexOf('--model');
    const modelSlug = modelIdx >= 0 ? (opts.args?.[modelIdx + 1] ?? '') : '';
    const prefix = modelSlug.includes('/') ? modelSlug.split('/')[0].toLowerCase() : '';
    const PREFIX_BACKEND: Record<string, string> = {
      anthropic: 'anthropic', openai: 'openai', google: 'google', gemini: 'google', groq: 'groq', openrouter: 'openrouter'
    };
    const scoped = PREFIX_BACKEND[prefix];
    const backends = scoped ? [scoped] : Object.keys(BACKEND_KEY_ENV);
    for (const backend of backends) {
      const key = integrations.getSecret(providerKeyRef(backend));
      if (!key) continue;
      extra[BACKEND_KEY_ENV[backend]] = key;
      // OpenCode/AI-SDK's Google provider reads GOOGLE_GENERATIVE_AI_API_KEY, not
      // GEMINI_API_KEY — inject both so google/* authenticates (Balin NIT #1).
      if (backend === 'google') extra.GOOGLE_GENERATIVE_AI_API_KEY = key;
    }
    // 2) Floor auto-state for pi's bundled extension auto-allow (guardrail #5): it
    //    only auto-approves tool calls when this is '1' (i.e. floor auto mode on).
    extra.HIVE_AUTO_APPROVE = cfg.autoMode ? '1' : '0';
    // 3) OpenCode's auto-approve + local provider live in its single config-injection
    //    env var, built dynamically so permission:allow is GATED on autoMode (#2).
    if (provider === 'opencode') {
      const oc: Record<string, unknown> = { autoupdate: false };
      if (cfg.autoMode) oc.permission = { edit: 'allow', bash: 'allow', webfetch: 'allow' };
      const baseUrl = cfg.providerBaseUrls?.opencode;
      if (baseUrl) {
        // Register the model id the user actually selects (the part after 'local/')
        // so `--model local/<id>` resolves; default to 'local'. Without this the
        // dropdown's `local/llama3` failed against a config that only declared model
        // 'local' (Balin verify-opencode MUST-FIX #2).
        const localModel = (prefix === 'local' && modelSlug.slice(6)) || 'local';
        oc.provider = {
          local: { npm: '@ai-sdk/openai-compatible', name: 'Local (self-hosted)', options: { baseURL: baseUrl }, models: { [localModel]: { name: localModel } } }
        };
      }
      extra.OPENCODE_CONFIG_CONTENT = JSON.stringify(oc);
    }
    opts.env = { ...(opts.env ?? {}), ...extra };
  }
  // Codex Remote is daemon-based (there is no `/remote-control` slash command).
  // Start/enable the daemon under this agent's isolated CODEX_HOME and connect
  // the TUI to it so the thread is visible in ChatGPT mobile. Best-effort: an
  // unavailable/older Codex install still gets a normal local terminal.
  if (provider === 'codex' && opts.hive?.id) {
    await enableCodexRemoteForSpawn(opts, opts.hive.id);
  }
  // The hive may have stopped while this spawn awaited (worktree, provisioning,
  // session release, Codex daemon): its PTYs were already released, so a PTY
  // started now would run headless with nobody to reap it.
  if (runtimeForHome(rt.home) !== rt) {
    await rollBackStoppedHiveSpawn(opts.id, rt);
    return { ok: false, error: 'hive stopped' };
  }
  const res = ptyManager.spawn(opts, owner, sharedPty);
  if (!res.ok) forgetDeadPtyHive(opts.id, rt);
  syncKeepAwake(); // arm the power-save blocker while ≥1 agent PTY is alive (#18)
  // Hand the resolved worktree path back to the renderer so it can persist it on
  // the agent (only set when isolation actually provisioned a worktree above).
  // The restore flow re-enters this exact worktree (cwd = worktreePath) so a
  // restored isolated agent resumes in the CORRECT checkout, not the base repo.
  const worktreePath = rt.worktreePaths.get(opts.id);
  // `cwd` echoes back the TILDE-EXPANDED absolute path so the renderer's agent
  // record matches what the registry and the PTY actually used.
  return { ...res, cwd: opts.cwd, ...(worktreePath ? { worktreePath } : {}), ...(resumeNotFound ? { resumeNotFound: true } : {}), ...(didResume ? { resumed: true } : {}), ...(seedPrompt ? { seedPrompt } : {}) };
}
// pty:* act only on a PTY of the SENDING floor's hive (senderPtyRuntime): a
// floor can never write to, resize, kill or park another hive's terminal. No
// Ready wait here — a PTY only exists once its floor's attach has resolved.
ipcMain.handle('pty:write', (evt, id: string, data: string) => {
  if (typeof id !== 'string' || typeof data !== 'string') return { ok: false, error: 'invalid args' };
  if (!senderPtyRuntime(evt.sender, id)) return { ok: false, error: 'not this hive' };
  return ptyManager.write(id, data);
});
ipcMain.handle('pty:resize', (evt, id: string, cols: number, rows: number) => {
  if (typeof id !== 'string' || typeof cols !== 'number' || typeof rows !== 'number') return { ok: false, error: 'invalid args' };
  if (!senderPtyRuntime(evt.sender, id)) return { ok: false, error: 'not this hive' };
  return ptyManager.resize(id, cols, rows);
});
ipcMain.handle('pty:redraw', (evt, id: string) => {
  if (typeof id !== 'string') return { ok: false, error: 'invalid id' };
  if (!senderPtyRuntime(evt.sender, id)) return { ok: false, error: 'not this hive' };
  return ptyManager.redraw(id);
});
ipcMain.handle('pty:kill', (evt, id: string) => {
  if (typeof id !== 'string') return { ok: false, error: 'invalid id' };
  // Kill the process, then run the shared lifecycle teardown (archive the agent,
  // remove its isolated worktree, drop the maps). teardownPty is idempotent, so
  // node-pty firing onExit once the child actually dies is a harmless no-op.
  const rt = senderPtyRuntime(evt.sender, id);
  if (!rt) return { ok: false, error: 'not this hive' };
  const res = ptyManager.kill(id);
  teardownPty(rt, id);
  return res;
});
// Mettre un agent de côté : tue le process mais CONSERVE son worktree (et ses
// node_modules liés) pour une reprise ultérieure.
// N'émet pas `hive:agentArchived` : l'ordre `await parkPty(id); parkAgents([id])`
// comme l'inverse est sûr (la file et l'entrée ne sont jamais archivées).
ipcMain.handle('pty:park', (evt, id: string) => {
  if (typeof id !== 'string') return { ok: false, error: 'invalid id' };
  const rt = senderPtyRuntime(evt.sender, id);
  if (!rt) return { ok: false, error: 'not this hive' };
  const res = ptyManager.kill(id);
  teardownPty(rt, id, { keepWorktree: true });
  return res;
});
// Only the PTYs of the sender's hive. Read at floor load (god auto-spawn), so it
// waits for the floor's own attach rather than answering "nothing runs".
ipcMain.handle('pty:list', async (evt) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return [];
  return ptyManager.list().filter((p) => runtimeForPty(p.id) === rt);
});

// Resolve a pasted Claude session id to the cwd it originally ran in, so the Add
// Agent dialog can auto-fill the folder for a resume (#2 zero-step resume). Reads
// the cwd from a transcript record; null when the id is invalid/unknown.
ipcMain.handle('session:resolveCwd', (_evt, sessionId: unknown) =>
  (typeof sessionId === 'string' ? resolveSessionCwd(sessionId) : null));

// ─── IPC: clipboard ─────────────────────────────────────────────────────────
ipcMain.handle('app:copyToClipboard', (_evt, text: unknown) => {
  if (typeof text !== 'string') return { ok: false, error: 'invalid text' };
  try { clipboard.writeText(text); return { ok: true }; }
  catch (e) { return { ok: false, error: e instanceof Error ? e.message : String(e) }; }
});
ipcMain.handle('app:readClipboard', () => {
  try { return clipboard.readText(); } catch { return ''; }
});
// Same read, SYNCHRONOUS, for the terminal's paste shortcut.
//
// Dictation tools (muesli.works, Wispr Flow, …) type by stashing the user's
// clipboard, writing the transcript, sending the paste key, then restoring the
// old clipboard immediately. An `invoke` read returns a tick or two later — by
// which point the restore has already landed and we paste the PREVIOUS text.
// A `sendSync` read completes inside the keydown handler, before the tool gets
// a chance to put the old contents back.
ipcMain.on('app:readClipboardSync', (evt) => {
  try { evt.returnValue = clipboard.readText(); } catch { evt.returnValue = ''; }
});
// NOTE: the terminal theme is mirrored into each agent's per-session Claude
// settings at spawn (hive.ensureAgent theme option) — deliberately NOT via
// `claude config set -g theme`, which would also restyle the user's own
// Claude sessions outside the app.

// ─── IPC: folder picker ─────────────────────────────────────────────────────
ipcMain.handle('dialog:chooseFolder', async (evt) => {
  const win = hostWindowOf(evt.sender);
  if (!win) return { ok: false as const, error: 'no window' };
  const res = await dialog.showOpenDialog(win, {
    properties: ['openDirectory', 'createDirectory'],
    title: 'Pick a folder'
  });
  if (res.canceled || res.filePaths.length === 0) return { ok: false as const, error: 'cancelled' };
  return { ok: true as const, path: res.filePaths[0] };
});

// ─── IPC: Terminal.app at a folder ──────────────────────────────────────────
ipcMain.handle('terminal:openAtFolder', async (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string' || cwd.length === 0) return { ok: false, error: 'invalid cwd' };
  return new Promise<{ ok: boolean; error?: string }>((resolve) => {
    const p = spawn('open', ['-a', 'Terminal', cwd]);
    let err = '';
    p.stderr.on('data', (d) => { err += d.toString(); });
    p.on('error', (e) => resolve({ ok: false, error: e.message }));
    p.on('close', (code) => {
      if (code === 0) resolve({ ok: true });
      else resolve({ ok: false, error: err.trim() || `open exited ${code}` });
    });
  });
});

// ─── IPC: integrations (Phase 2 registry — backend for Bombur's Settings UI) ────
// Records are metadata only (config-backed); secrets are encrypted at rest and NEVER
// returned over IPC. `list` redacts secretRef to a `hasSecret` boolean.
ipcMain.handle('integrations:list', () => integrations.listRecordsRedacted());
ipcMain.handle('integrations:templates', () => INTEGRATION_TEMPLATES);
ipcMain.handle('integrations:upsert', (_evt, record: unknown) => integrations.upsertRecord(record));
ipcMain.handle('integrations:setSecret', (_evt, payload: unknown) => {
  const p = (payload ?? {}) as { id?: unknown; secret?: unknown };
  if (typeof p.id !== 'string' || !p.id) return { ok: false, error: 'id required' };
  if (typeof p.secret !== 'string' || !p.secret) return { ok: false, error: 'secret required' };
  return integrations.setSecret(secretRefFor(p.id), p.secret);
});
ipcMain.handle('integrations:remove', (_evt, payload: unknown) => {
  const p = (payload ?? {}) as { id?: unknown };
  if (typeof p.id !== 'string' || !p.id) return { ok: false, error: 'id required' };
  return integrations.removeRecord(p.id);
});
// ─── IPC: per-CLI-provider BYOK keys (write-only) ────────────────────────────
// API keys for the backend model-providers the non-Claude CLIs use are stored
// WRITE-ONLY under `apikey:<backend>` in the same encrypted broker. The renderer
// can SET a key and ASK whether one is set (boolean) — it can never read the
// plaintext back. Keys are materialized MAIN-ONLY at spawn (spawnAgentCore). Base
// URLs are non-secret and ride HarnessConfig.providerBaseUrls (normal config save).
ipcMain.handle('providerKey:set', (_evt, payload: unknown) => {
  const p = (payload ?? {}) as { backend?: unknown; key?: unknown };
  if (typeof p.backend !== 'string' || !(p.backend in BACKEND_KEY_ENV)) return { ok: false, error: 'unknown backend' };
  if (typeof p.key !== 'string' || !p.key) return { ok: false, error: 'key required' };
  return integrations.setSecret(providerKeyRef(p.backend), p.key);
});
ipcMain.handle('providerKey:has', (_evt, backend: unknown) =>
  typeof backend === 'string' ? integrations.hasSecret(providerKeyRef(backend)) : false);
ipcMain.handle('providerKey:clear', (_evt, backend: unknown) => {
  if (typeof backend !== 'string' || !(backend in BACKEND_KEY_ENV)) return { ok: false, error: 'unknown backend' };
  try { integrations.deleteSecret(providerKeyRef(backend)); return { ok: true }; }
  catch (e) { return { ok: false, error: e instanceof Error ? e.message : String(e) }; }
});
// Probe an integration's reachability through the broker's own auth path (admin-only;
// runs in main, so the secret is used but never returned — only the upstream status).
ipcMain.handle('integrations:test', async (_evt, payload: unknown) => {
  const p = (payload ?? {}) as { id?: unknown; path?: unknown };
  if (typeof p.id !== 'string' || !p.id) return { ok: false, error: 'id required' };
  const rec = integrations.getRecord(p.id);
  if (!rec) return { ok: false, error: 'unknown integration' };
  const probe = validateBaseUrl(rec.baseUrl);
  if (!probe.ok) return { ok: false, error: probe.error };
  // Confine the probe path through the SAME gate as the worker forward() path, so an
  // absolute URL / backslash-host / traversal in p.path can't override the origin and
  // exfiltrate the secret to an attacker host. Resolve (and reject) BEFORE the secret
  // is ever materialized, so a bad path never even decrypts it.
  const target = resolveUpstreamUrl(rec.baseUrl, typeof p.path === 'string' ? p.path : '');
  if (!target) return { ok: false, error: 'path escapes the integration baseUrl', code: 'bad_request' };
  const secret = integrations.getSecret(rec.secretRef);
  const headers = buildAuthHeaders(rec.authType, rec.authHeader, secret);
  try {
    const ac = new AbortController();
    const timer = setTimeout(() => ac.abort(), 15_000);
    const r = await fetch(target, { method: 'GET', headers, redirect: 'manual', signal: ac.signal });
    clearTimeout(timer);
    return { ok: r.ok, status: r.status };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
});

// ─── IPC: config ────────────────────────────────────────────────────────────
/** `config` as the floor `wc` sees it: global settings, but `harnessHome` is the
 *  home of the floor's OWN hive (null: none yet), and `recentHives` is
 *  normalized the same way so the current hive compares equal to its entry. */
function floorConfigView(config: HarnessConfig, wc: Electron.WebContents): HarnessConfig {
  const recents = config.recentHives
    ? [...new Set(config.recentHives.filter((h) => typeof h === 'string' && h).map((h) => normalizeHome(h)))]
    : config.recentHives;
  return { ...config, harnessHome: senderHomeSync(wc), recentHives: recents };
}
/** The per-floor config view (floorConfigView), after the floor's in-flight
 *  attach, so a just-opened floor never reads "no home" and shows onboarding. */
async function configForSender(wc: Electron.WebContents): Promise<HarnessConfig> {
  await runtimeForSenderReady(wc);
  return floorConfigView(readConfig(), wc);
}
ipcMain.handle('config:get', (evt): Promise<HarnessConfig> => configForSender(evt.sender));
ipcMain.handle('config:update', (evt, patch: Partial<HarnessConfig>) => {
  // FIRST RUN: every hive-bound service lives on the runtime a floor is attached
  // to, and a fresh install boots with no harnessHome — so no floor has a hive.
  // Onboarding then sets harnessHome through THIS handler; before this hook
  // existed nothing started afterwards, so the hook server, message router,
  // telemetry collector and mission scheduler all stayed dead for the session.
  //
  // Symptom: agents spawn and run (the PTY is not hive-bound), but no hook ever
  // reaches the app — no `hooks.sock` on disk, so no SessionStart, which means
  // recordSession() is never called and "Restart & Continue" fails with "No
  // recorded session ID"; the cards also sit on "ctx no status tick yet" and 0
  // tool calls. Everything healed on the next app launch, which is what hid it.
  //
  // So on the null → set transition the floors already bound to a repo are
  // attached to their repo's hive. Gated on the transition so ordinary config
  // writes never re-enter it.
  const hadHome = !!readConfig().harnessHome;
  // Once a home is configured, harnessHome is main's (the last-used hive): a
  // floor's config view carries ITS hive's home, which must never be written
  // back as the global default.
  if (hadHome && patch && typeof patch === 'object' && 'harnessHome' in patch) {
    const rest: Partial<HarnessConfig> = { ...patch };
    delete rest.harnessHome;
    patch = rest;
  }
  const next = writeConfig(patch);
  // Keep each hive's mirror of the spawn gate current. The queue itself reads
  // config per tick so it gates immediately; this is for the PROMPT, which is
  // built per spawn, so flipping the toggle reaches god the next time he starts.
  if (typeof patch?.orchestratorMaySpawn === 'boolean') {
    for (const rt of harnesses.all()) rt.hive.setOrchestratorMaySpawn(patch.orchestratorMaySpawn);
  }
  if (!hadHome && next.harnessHome) {
    console.log('[hive] harnessHome configured — starting the hive of every bound floor');
    try { attachBoundFloors(); } catch (e) { console.error('[hive] attach after onboarding:', e); }
  }
  // Same floor-scoped view as config:get.
  return configForSender(evt.sender);
});
ipcMain.handle('config:ensureHome', (_evt, path: unknown) => {
  if (typeof path !== 'string' || path.length === 0) return { ok: false, error: 'invalid path' };
  return ensureHarnessHome(path);
});

// Move the SENDER floor's hive to another folder. Every derived path (hive
// root, palace, sock, agent dirs) hangs off the runtime's home, so the work is:
// stop that hive, optionally copy its data, relink its repos, start it again at
// the new home and reload its floors. Other hives keep running. mode: 'move'
// copies the data (old kept as a safety net), 'fresh' just re-points and
// bootstraps an empty home.
ipcMain.handle('config:changeHome', async (evt, payload: unknown) => {
  const p = (payload ?? {}) as { newHome?: unknown; mode?: unknown };
  if (typeof p.newHome !== 'string' || !p.newHome) return { ok: false, error: 'invalid newHome' };
  const mode: 'move' | 'fresh' = p.mode === 'fresh' ? 'fresh' : 'move';
  return moveHiveHome(evt.sender, p.newHome, mode);
});

/** True when `a` and `b` are distinct folders, one inside the other. */
function homesNested(a: string, b: string): boolean {
  if (a === b) return false;
  return (a + sep).startsWith(b + sep) || (b + sep).startsWith(a + sep);
}

/** Re-point the sender's hive (all its floors, all repos linked to it) at
 *  `rawNewHome`: stop it, optionally copy, relink, re-attach, reload. A sender
 *  with no hive (its runtime failed to start) moves alone to the new home. */
async function moveHiveHome(
  sender: Electron.WebContents,
  rawNewHome: string,
  mode: 'move' | 'fresh'
): Promise<{ ok: true } | { ok: false; error?: string }> {
  // expandTilde BEFORE resolve: both UI callers feed a folder-dialog result
  // (always absolute), but the hive picker's recents list can serve a literal
  // "~/…" persisted by a pre-#140 build — resolve() would anchor that at cwd.
  const newRaw = resolve(expandTilde(rawNewHome));
  const rt = await runtimeForSenderReady(sender);
  const oldHome = rt?.home ?? null;
  if (oldHome && movingHomes.has(oldHome)) return { ok: false, error: 'This hive is already moving.' };

  // The floors that move: every floor of this hive — attached, or with an
  // attach to it still in flight — the sender included.
  const floorIds = oldHome ? harnesses.floorsOf(oldHome) : [];
  if (oldHome) for (const [id, { home }] of pendingAttach) if (home === oldHome && !floorIds.includes(id)) floorIds.push(id);
  if (!floorIds.includes(sender.id)) floorIds.push(sender.id);
  const movedRepos = floorIds.map((id) => floors.repoOf(id)).filter((r): r is string => !!r);

  // 'move' copies over the target's hive data: a folder that already holds a
  // hive, or that another (closed) hive's repos are linked to, would lose it.
  // Checked before anything is created.
  if (mode === 'move' && oldHome) {
    const target = normalizeHome(newRaw);
    if (target !== oldHome && moveTargetTaken(target, {
      oldHome,
      movingRepos: movedRepos,
      links: readConfig().repoHarnesses ?? {},
      normalize: normalizeHome,
      holdsHarnessData: existsSync(newRaw) && looksLikeHarness(newRaw) && readdirSync(newRaw).length > 0
    })) {
      return { ok: false, error: 'That folder already holds another hive. Pick an empty folder.' };
    }
  }

  // The guards compare normalized homes, so the folder must exist first.
  const ensured = ensureHarnessHome(newRaw);
  if (!ensured.ok) return ensured;
  const newHome = normalizeHome(newRaw);

  // Guard against same-folder / nested-folder (a move would self-copy forever).
  if (oldHome) {
    if (newHome === oldHome) return { ok: false, error: 'That is already the current home folder.' };
    if (homesNested(newHome, oldHome)) {
      return { ok: false, error: 'Pick a folder that is not inside (or a parent of) the current home.' };
    }
  }
  // Another running (or moving) hive, in both modes: copying over it would
  // corrupt its live data, re-pointing at it would merge two hives with no way
  // back, and a folder inside (or around) it would mix them.
  for (const other of new Set([...activeHomes(), ...movingHomes])) {
    if (other === oldHome) continue;
    if (other === newHome) {
      return { ok: false, error: 'That folder is the hive of other open floors. Pick another folder.' };
    }
    if (homesNested(newHome, other)) {
      return { ok: false, error: 'Pick a folder that is not inside (or a parent of) another open hive.' };
    }
  }

  // No floor may join either home until the move is over (chooseRepo refuses
  // them).
  if (oldHome) movingHomes.add(oldHome);
  movingHomes.add(newHome);
  try {
    return await moveFloorsHome(rt, oldHome, newHome, mode, floorIds, movedRepos);
  } finally {
    if (oldHome) movingHomes.delete(oldHome);
    movingHomes.delete(newHome);
  }
}

/** moveHiveHome, past its guards: stop, copy, relink, re-attach, reload. */
async function moveFloorsHome(
  rt: HarnessRuntime | null,
  oldHome: string | null,
  newHome: string,
  mode: 'move' | 'fresh',
  floorIds: number[],
  movedRepos: string[]
): Promise<{ ok: true } | { ok: false; error?: string }> {
  // Stop THIS hive before copying, so nothing writes mid-copy — a live git
  // commit into hive/.git would otherwise be copied as a half-written object
  // and corrupt the moved repo. Detaching its last floor stops the runtime
  // (router, hook socket, memory, reflector, beats, worker watcher); quietly,
  // so its agents are not archived and their worktrees are kept for the
  // restore. The floors' writes are refused until they reload.
  for (const id of floorIds) {
    floorWritesBlocked.add(id);
    pendingAttach.delete(id);
  }
  if (rt) quietStops.add(rt);
  await Promise.all(floorIds.map((id) => harnesses.detach(id).catch((e) => console.error('[hive] detach:', e))));

  if (mode === 'move' && oldHome) {
    try {
      // roster.json + its backups ride along with hive/palace: the roster is the
      // renderer's half of the same state, and leaving it behind would move the
      // agents' sessions and memory to the new home while their names, notes and
      // worktree paths stayed at the old one.
      for (const sub of ['hive', 'palace', 'roster.json', 'roster-backups', 'rosters']) {
        const src = join(oldHome, sub);
        if (!existsSync(src)) continue;
        // cpSync copies the whole tree incl. .git and is cross-device safe (unlike
        // renameSync, which throws EXDEV across volumes). We COPY, never delete —
        // the old folder stays as a safety net the user removes manually.
        cpSync(src, join(newHome, sub), { recursive: true, force: true, dereference: false });
      }
    } catch (e) {
      // Copy failed: recover in place against the unchanged old home (links
      // never repointed) so the user loses nothing. The floors reload: their
      // agents were stopped, so no card may stay "live".
      const error = `Could not copy data: ${e instanceof Error ? e.message : String(e)}`;
      console.error('[hive] changeHome:', error);
      await reattachAndReload(floorIds, oldHome);
      return { ok: false, error };
    }
  }

  // 'move': the data was copied, so every repo of the old home (open or not)
  // now works in the new one. 'fresh': only the moving floors' repos follow —
  // closed repos stay linked to the old home, whose data is still theirs.
  if (mode === 'move') {
    relinkHive(oldHome, newHome);
    if (oldHome) rekeyHiveState(oldHome, newHome);
  }
  for (const repo of movedRepos) setRepoHarness(repo, newHome);
  writeConfig({ harnessHome: newHome }); // last-used hive
  await migrateLegacyRosterOfHome();
  return reattachAndReload(floorIds, newHome);
}

/** 'move': the hive's key is a hash of its home, so it changes with it. The
 *  per-agent state keyed by the old key follows (paused auto-delivery, command
 *  history, context-trigger last runs), or the moved hive would silently lose it. */
function rekeyHiveState(oldHome: string, newHome: string): void {
  const oldKey = harnessKey(oldHome);
  const newKey = harnessKey(newHome);
  if (oldKey === newKey) return;
  try {
    const paused = readConfig().autoDeliveryPausedAgents ?? [];
    const next = rekeyPausedAgents(paused, oldKey, newKey);
    if (next.length !== paused.length || next.some((e, i) => e !== paused[i])) writeConfig({ autoDeliveryPausedAgents: next });
  } catch (e) { console.error('[hive] rekey paused agents:', e); }
  try { persist.rekeyHistory(oldKey, newKey); } catch (e) { console.error('[hive] rekey command_history:', e); }
  try {
    const merged = mergeLastRun(contextRunMap(oldKey), contextRunMap(newKey));
    contextLastRun.set(newKey, merged);
    persist.setKv(`${CONTEXT_LAST_RUN_KV_KEY}.${newKey}`, merged);
  } catch (e) { console.error('[hive] rekey context last runs:', e); }
}

/** Point every `config.repoHarnesses` entry of `oldHome` at `newHome`. */
function relinkHive(oldHome: string | null, newHome: string): void {
  if (!oldHome) return;
  try {
    const cur = readConfig().repoHarnesses ?? {};
    const next = { ...cur };
    let changed = false;
    for (const [repo, home] of Object.entries(cur)) {
      if (typeof home !== 'string' || normalizeHome(home) !== oldHome) continue;
      next[repo] = newHome;
      changed = true;
    }
    if (changed) writeConfig({ repoHarnesses: next });
  } catch (e) { console.error('[floors] relink repoHarnesses:', e); }
}

/** Attach the floors (those bound to a repo) to the hive at `home` and reload
 *  them all. A write still in flight from an old page is refused until each
 *  reload lands. Resolves to an error when the hive could not start. */
async function reattachAndReload(floorIds: number[], home: string): Promise<{ ok: true } | { ok: false; error: string }> {
  const waits: Promise<HarnessRuntime | null>[] = [];
  for (const id of floorIds) {
    const wc = webContents.fromId(id);
    if (!wc || wc.isDestroyed()) { floorWritesBlocked.delete(id); continue; }
    if (floors.repoOf(id)) waits.push(attachFloor(id, home));
    floorWritesBlocked.add(id);
    const unblock = (): void => { floorWritesBlocked.delete(id); };
    wc.once('did-finish-load', unblock);
    wc.once('did-fail-load', unblock);
    wc.reload();
  }
  const started = await Promise.all(waits);
  if (started.some((r) => !r)) return { ok: false, error: `The hive could not start in ${home}.` };
  return { ok: true };
}

/** Save `repo → home` (config.repoHarnesses). */
function setRepoHarness(repo: string, home: string): void {
  try {
    const cur = readConfig().repoHarnesses ?? {};
    if (cur[repo] === home) return;
    writeConfig({ repoHarnesses: { ...cur, [repo]: home } });
  } catch (e) { console.error('[floors] repoHarnesses:', e); }
}

// ─── IPC: filesystem (sandboxed to a root) ──────────────────────────────────
ipcMain.handle('fs:listDir', (_evt, root: unknown, rel: unknown) => {
  if (typeof root !== 'string' || typeof rel !== 'string') return { ok: false, error: 'invalid args' };
  return listDir(root, rel);
});
ipcMain.handle('fs:readFile', (_evt, root: unknown, rel: unknown) => {
  if (typeof root !== 'string' || typeof rel !== 'string') return { ok: false, error: 'invalid args' };
  return readFileText(root, rel);
});
// Raw bytes for files the text reader refuses (images). The renderer cannot
// load them off disk itself — the CSP has no `file:` source and no file
// protocol is registered — so the bytes come through here and become a `blob:`
// URL on the other side. Same root confinement as every other fs handler.
ipcMain.handle('fs:readBinary', (_evt, root: unknown, rel: unknown) => {
  if (typeof root !== 'string' || typeof rel !== 'string') return { ok: false, error: 'invalid args' };
  return readFileBinary(root, rel);
});
ipcMain.handle('fs:writeFile', (_evt, root: unknown, rel: unknown, content: unknown) => {
  if (typeof root !== 'string' || typeof rel !== 'string' || typeof content !== 'string') {
    return { ok: false, error: 'invalid args' };
  }
  return writeFileText(root, rel, content);
});
// v0.3.4: existence check for the terminal ⌘-click markdown flow (metadata only).
ipcMain.handle('fs:statAbs', (_evt, p: unknown) => {
  if (typeof p !== 'string' || p.length > 4096 || p.includes('\0')) {
    return { exists: false, isFile: false, path: '' };
  }
  return statAbs(p);
});

/** Reveal a path in the OS file browser — Finder, Explorer, or whatever the
 *  Linux desktop registers. Backs ⌘-click on a terminal path we cannot open
 *  ourselves (an image, an archive, an unknown extension).
 *
 *  `showItemInFolder`, NEVER `shell.openPath`, for a file. The path arrives
 *  from agent output, and openPath hands an arbitrary file to its default
 *  application: a printed `installer.dmg` or `.desktop` would be one click from
 *  executing. Revealing only ever opens a file browser, so the worst an agent
 *  can achieve by printing a path is a window at a folder the user could
 *  already open themselves.
 *
 *  openPath IS used for a directory, and only after statAbs has confirmed it is
 *  one — a directory has no default application to launch, so the execution
 *  argument above does not apply, and revealing a folder inside its parent is
 *  not what "open this folder" means to anyone. */
ipcMain.handle('fs:revealPath', async (_evt, p: unknown) => {
  if (typeof p !== 'string' || !p.length || p.length > 4096 || p.includes('\0')) {
    return { ok: false, error: 'bad request' };
  }
  const st = await statAbs(p);
  if (!st.exists) return { ok: false, error: 'not found' };
  if (st.isFile) { shell.showItemInFolder(st.path); return { ok: true }; }
  const err = await shell.openPath(st.path);
  return err ? { ok: false, error: err } : { ok: true };
});

// ─── IPC: git ───────────────────────────────────────────────────────────────
ipcMain.handle('git:isRepo', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return false;
  return isRepo(cwd);
});

// The repo a cwd belongs to, following a linked worktree back to its main
// checkout — the renderer groups the agent roster by this.
ipcMain.handle('git:mainRepo', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string' || !cwd) return null;
  return mainRepoRoot(cwd);
});
ipcMain.handle('git:branch', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid cwd' };
  return getBranch(cwd);
});
ipcMain.handle('git:status', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid cwd' };
  return getStatus(cwd);
});
ipcMain.handle('git:log', (_evt, cwd: unknown, n: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid cwd' };
  const count = typeof n === 'number' ? Math.min(500, Math.max(1, n)) : 50;
  return getLog(cwd, count);
});
ipcMain.handle('git:branches', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid cwd' };
  return getBranches(cwd);
});
ipcMain.handle('git:aheadBehind', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid cwd' };
  return getAheadBehind(cwd);
});
ipcMain.handle('git:diff', (_evt, cwd: unknown, relPath: unknown) => {
  if (typeof cwd !== 'string' || typeof relPath !== 'string') {
    return { ok: false, error: 'invalid args' };
  }
  return getDiff(cwd, relPath);
});
// ─── v0.3.4: history / compare / checkout (git visualization) ───────────────
ipcMain.handle('git:logGraph', (_evt, cwd: unknown, n: unknown, skip: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid args' };
  const count = Math.min(500, Math.max(1, typeof n === 'number' ? n : 200));
  const off = Math.max(0, typeof skip === 'number' ? skip : 0);
  return getLogGraph(cwd, count, off);
});
ipcMain.handle('git:commitFiles', (_evt, cwd: unknown, sha: unknown) => {
  if (typeof cwd !== 'string' || typeof sha !== 'string') return { error: 'invalid args' };
  return getCommitFiles(cwd, sha);
});
ipcMain.handle('git:showFile', (_evt, cwd: unknown, rev: unknown, relPath: unknown) => {
  if (typeof cwd !== 'string' || typeof rev !== 'string' || typeof relPath !== 'string') {
    return { ok: false, error: 'invalid args' };
  }
  return getFileAtRev(cwd, rev, relPath);
});
ipcMain.handle('git:compareRefs', (_evt, cwd: unknown, base: unknown, head: unknown, mode: unknown) => {
  if (typeof cwd !== 'string' || typeof base !== 'string' || typeof head !== 'string') {
    return { error: 'invalid args' };
  }
  return compareRefs(cwd, base, head, mode === 'two' ? 'two' : 'three');
});
// ─── IPC: storage (Settings → Storage) ──────────────────────────────────────
// Disk usage of every harness's worktrees, and their removal. Measured only when
// asked (the tab opening or "refresh"); the state is re-checked here before any
// removal, never taken from the renderer.
function storageHomes(): string[] {
  return harnessHomes(HARNESS_PARENT, readConfig().repoHarnesses ?? {});
}
function liveCwds(): string[] {
  const running = ptyManager.list().map((p) => p.cwd);
  // A spawn in progress already owns its fresh worktree before its PTY starts.
  const spawning = harnesses.all().flatMap((rt) => [...rt.worktreePaths.values()]);
  return [...running, ...spawning].filter((c): c is string => typeof c === 'string' && c.length > 0);
}
/** Startup purge (opt-in): late enough for restored agents to be running, so
 *  their worktrees read as active. The result is shown in the Storage tab. */
const AUTO_PURGE_DELAY_MS = 2 * 60_000;
let lastAutoPurge: { at: number; count: number; freedBytes: number } | null = null;
function scheduleAutoPurge(): void {
  setTimeout(() => {
    if (appQuitting || readConfig().autoPurgeWorktrees !== true) return;
    void autoPurge(storageHomes(), liveCwds)
      .then((r) => {
        lastAutoPurge = { at: Date.now(), count: r.removed.length, freedBytes: r.freedBytes };
        console.log(`[storage] auto-purge: ${r.removed.length} worktree(s) removed, ${r.freedBytes} bytes freed`);
      })
      .catch((e) => console.error('[storage] auto-purge failed:', e));
  }, AUTO_PURGE_DELAY_MS).unref?.();
}
ipcMain.handle('storage:lastAutoPurge', () => lastAutoPurge);
ipcMain.handle('storage:scan', async () => {
  try { return await scanStorage(storageHomes(), liveCwds()); }
  catch (e) { return { error: String(e) }; }
});
ipcMain.handle('storage:remove', async (_evt, paths: unknown, confirmed: unknown) => {
  const strings = (v: unknown): v is string[] => Array.isArray(v) && v.every((x) => typeof x === 'string');
  if (!strings(paths) || !strings(confirmed)) return { error: 'invalid args' };
  try { return await removeWorktrees(paths, { homes: storageHomes(), confirmed, liveCwds }); }
  catch (e) { return { error: String(e) }; }
});

ipcMain.handle('git:worktrees', (_evt, cwd: unknown) => {
  if (typeof cwd !== 'string') return { error: 'invalid args' };
  return listWorktrees(cwd);
});
ipcMain.handle('git:checkout', async (_evt, cwd: unknown, ref: unknown, detach: unknown) => {
  if (typeof cwd !== 'string' || typeof ref !== 'string') return { ok: false, error: 'invalid args' };
  // Guard: never swap files under an actively-working agent. Objective signal
  // owned by main — any live pty whose cwd sits in this tree and emitted output
  // in the last 10s is treated as mid-run. (Idle-but-open terminals are fine:
  // checkoutRef additionally requires a clean tree, and TUIs redraw on fs
  // changes gracefully.)
  const busy = ptyManager.list().find((p) =>
    (p.cwd === cwd || p.cwd.startsWith(cwd.endsWith('/') ? cwd : `${cwd}/`)) &&
    Date.now() - p.lastOutputAt < 10_000
  );
  if (busy) {
    return { ok: false, error: `an agent is actively working in this repo (${busy.id}) — try again when it goes quiet` };
  }
  return checkoutRef(cwd, ref, detach === true);
});

// ─── IPC: roster mirror (shared between dev and a packaged build) ───────────
// The renderer's store is built synchronously at module load, before any async
// IPC could resolve, so the read is `ipcMain.on` + `returnValue` — one blocking
// round trip at boot, in exchange for the roster being correct on first paint
// instead of flashing an empty floor and then filling in.
//
// Each window is a FLOOR bound to one repo (`floors`), and its roster IPC is
// routed by the sender to that repo's own `rosters/<slug>.json`. An unbound
// window (no repo chosen yet) reads null and can never write a roster.
//
// The roster lives in the floor's OWN hive (`<home>/rosters/<slug>.json`). These
// are read at module load, before the floor's attach may have resolved, so the
// home comes from senderHomeSync (the attach target while it is in flight).
ipcMain.on('roster:readSync', (evt) => { evt.returnValue = senderRoster(evt.sender)?.read() ?? null; });
ipcMain.on('config:homeSync', (evt) => { evt.returnValue = senderHomeSync(evt.sender); });
/** The floor's hive key (8 hex), synchronously — the renderer builds its PTY ids
 *  from it at module load (see config:homeSync for why sync is safe). */
ipcMain.on('floor:hiveKeySync', (evt) => {
  const home = senderHomeSync(evt.sender);
  evt.returnValue = home ? harnessKey(home) : null;
});
ipcMain.handle('roster:read', (evt) => senderRoster(evt.sender)?.read() ?? null);
ipcMain.handle('roster:write', (evt, snap: unknown) => {
  const store = senderRoster(evt.sender);
  if (!store || floorWritesBlocked.has(evt.sender.id)) return { ok: false, error: 'no floor repo' };
  return store.write(snap);
});

// ─── Floors: window ↔ repo ──────────────────────────────────────────────────
/** One RosterStore per (hive home, repo) for the whole run: the empty-guard's
 *  "has this run written yet" state must survive renderer reloads, exactly like
 *  the legacy one. */
const repoRosters = new Map<string, RosterStore>();
function rosterForRepo(home: string, repoRoot: string): RosterStore {
  const k = `${home}\0${repoRoot}`;
  let store = repoRosters.get(k);
  if (!store) {
    store = new RosterStore(() => home, repoRoot);
    repoRosters.set(k, store);
  }
  return store;
}
/** The roster of the sender's floor, in the sender's hive; null when the window
 *  has no repo or no hive. */
function senderRoster(wc: Electron.WebContents): RosterStore | null {
  const repo = floors.repoOf(wc.id);
  const home = senderHomeSync(wc);
  return repo && home ? rosterForRepo(home, repo) : null;
}
/** Windows just bound by `floor:chooseRepo`, until their reload finishes: a
 *  write still in flight from the old, unbound page must not land in the newly
 *  chosen repo's roster. */
const floorWritesBlocked = new Set<number>();
function floorTitle(repoRoot: string): string {
  return `${basename(repoRoot)} — Ereboard`;
}
/** Persist the open floors: the flat `openFloors` list (config, only when the
 *  set of repos changed) and the tab layout (see persistLayout). */
function persistOpenFloors(): void {
  try {
    const next = floors.openRepos();
    const cur = readConfig().openFloors ?? [];
    if (!(cur.length === next.length && cur.every((r, i) => r === next[i]))) writeConfig({ openFloors: next });
  } catch (e) { console.error('[floors] persist openFloors:', e); }
  persistLayout();
}
/** The tab layout (which repos in which host, their order, the active tab,
 *  the primary) goes to the durable kv store like `window.bounds` — not to the
 *  config, whose writes re-render every floor. Hosts closing and floors
 *  unloading are on their way out: not part of it. No write when unchanged,
 *  and never while the app quits (the layout at the quit reopens next launch). */
/** JSON of the layout last read from / written to the kv store (null: not read yet). */
let lastLayoutJson: string | null = null;
function persistLayout(): void {
  if (appQuitting || allowQuit) return;
  try {
    const primaryId = primaryFloor && !primaryFloor.isDestroyed() ? primaryFloor.id : null;
    const snapshots = tabs.hosts()
      .filter((hostId) => !closingHosts.has(hostId))
      .map((hostId) => {
        const ids = tabs.tabsOf(hostId).filter((id) => !unloadingFloors.has(id));
        const primaryIndex = primaryId === null ? -1 : ids.indexOf(primaryId);
        const active = tabs.activeOf(hostId);
        return {
          repos: ids.map((id) => floors.repoOf(id)),
          activeIndex: active === null ? 0 : Math.max(0, ids.indexOf(active)),
          hasPrimary: primaryIndex >= 0,
          primaryIndex
        };
      });
    const layout = serializeLayout(snapshots);
    // Compared against the last value read or written (no kv read per tab click).
    const json = JSON.stringify(layout);
    if (lastLayoutJson === null) lastLayoutJson = JSON.stringify(persist.getKv(FLOOR_LAYOUT_KEY) ?? null);
    if (lastLayoutJson === json) return;
    persist.setKv(FLOOR_LAYOUT_KEY, layout);
    lastLayoutJson = json;
  } catch (e) { console.error('[floors] persist layout:', e); }
}
function focusOwner(ownerId: number): void {
  const wc = webContents.fromId(ownerId);
  if (wc && !wc.isDestroyed()) focusFloor(wc);
}
/** Reject non-string / blank input up front: `normalizeFloorRepo('')` would
 *  resolve to the process cwd. */
async function floorRepoFromInput(path: unknown): Promise<string | null> {
  if (typeof path !== 'string' || !path.trim()) return null;
  try { return await normalizeFloorRepo(path, mainRepoRoot); } catch { return null; }
}
/** Migration resolver: an agent's live worktree, else its cwd, canonicalised the
 *  same way as a chosen floor so the slugs match. */
async function resolveAgentRepo(a: { cwd?: string; worktreePath?: string }): Promise<string | null> {
  const p = a.worktreePath && existsSync(a.worktreePath) ? a.worktreePath : a.cwd;
  if (!p || !existsSync(p)) return null;
  return normalizeFloorRepo(p, mainRepoRoot);
}

/** One-time split of the current home's legacy shared roster.json into
 *  per-repo rosters. Idempotent (marker file) and never throws. */
async function migrateLegacyRosterOfHome(): Promise<void> {
  try {
    const home = readConfig().harnessHome;
    if (!home) return;
    // Fallbacks for agents whose folder is gone: a registered repo matching
    // their project name, else the harness home itself (the "no repo" floor).
    const registeredRepos = (await Promise.all((readConfig().registeredRepos ?? []).map(floorRepoFromInput)))
      .filter((r): r is string => !!r);
    const homeFloor = (await floorRepoFromInput(home)) ?? home;
    const res = await migrateLegacyRoster(home, resolveAgentRepo, { home: homeFloor, registeredRepos });
    if (res.migrated) console.log('[floors] legacy roster migrated to', res.repos.length, 'repo roster(s)');
  } catch (e) { console.error('[floors] legacy roster migration failed:', e); }
}

ipcMain.on('floor:repoSync', (evt) => { evt.returnValue = floors.repoOf(evt.sender.id); });


// ─── Compose the team: hidden analysis + hire manifests on disk ─────────────
// One analysis per repo at a time. The repo is always the SENDER's bound floor
// (the renderer's path is ignored) and every input is capped.
// Each run remembers the window that started it: closing or reloading that
// window (or quitting) aborts it, so the lock never outlives its renderer.
const teamAnalyses = new Map<string, { ctl: AbortController; ownerId: number }>();
function abortTeamAnalyses(ownerId?: number): void {
  for (const a of teamAnalyses.values()) {
    if (ownerId === undefined || a.ownerId === ownerId) a.ctl.abort();
  }
}
function teamRepoOf(sender: Electron.WebContents): string | null {
  const root = floors.repoOf(sender.id);
  return root && existsSync(root) ? root : null;
}
type SubprojectScan = { items: Subproject[]; truncated: boolean; rootHasManifest: boolean };
/** Holds the PROMISE, so concurrent callers share one scan. */
const subprojectsCache = new Map<string, Promise<SubprojectScan>>();
function subprojectsOf(repo: string, refresh = false): Promise<SubprojectScan> {
  const hit = refresh ? undefined : subprojectsCache.get(repo);
  if (hit) return hit;
  const p = detectSubprojects(repo).then((r) => ({ ...r, rootHasManifest: rootHasManifest(repo) }));
  subprojectsCache.set(repo, p);
  p.catch(() => { if (subprojectsCache.get(repo) === p) subprojectsCache.delete(repo); });
  return p;
}
async function teamInput(raw: unknown, repoRoot: string): Promise<TeamPromptInput | null> {
  const allowedScope = new Set((await subprojectsOf(repoRoot)).items.map((i) => i.path));
  return sanitizeTeamInput(raw, repoRoot, readConfig().defaultModel ?? undefined, allowedScope);
}
ipcMain.handle('floor:subprojects', async (evt, arg: unknown) => {
  const repo = teamRepoOf(evt.sender);
  if (!repo) return { items: [], truncated: false, rootHasManifest: true };
  const refresh = !!arg && typeof arg === 'object' && (arg as { refresh?: unknown }).refresh === true;
  return subprojectsOf(repo, refresh);
});
/** Starting folder of a hire: checked against the SENDER's floor repo, never a sent path. */
ipcMain.handle('floor:resolveWorkdir', async (evt, rel: unknown) => {
  const repo = teamRepoOf(evt.sender);
  return repo ? resolveWorkdir(repo, rel) : null;
});
/** Scope/teams storage: repo is always the sender's floor, home the sender's
 *  hive (after its in-flight attach), scope validated in teamStore. */
async function scopeCtx(evt: Electron.IpcMainInvokeEvent): Promise<{ repo: string; home: string } | null> {
  const repo = teamRepoOf(evt.sender);
  const home = (await runtimeForSenderReady(evt.sender))?.home;
  return repo && home ? { repo, home } : null;
}
ipcMain.handle('scope:get', async (evt) => {
  const c = await scopeCtx(evt);
  return c ? readFloorScope(c.home, c.repo) : null;
});
ipcMain.handle('scope:set', async (evt, s: unknown) => {
  const c = await scopeCtx(evt);
  if (!c || !s || typeof s !== 'object') return { ok: false, error: 'no floor repo' };
  try {
    const { enabled, scope, teamId } = s as { enabled?: unknown; scope?: unknown; teamId?: unknown };
    // teamId is validated (id regex) by writeFloorScope; absent/null clears it.
    writeFloorScope(c.home, c.repo, {
      enabled: enabled === true,
      scope: scope as string[],
      ...(teamId === undefined || teamId === null ? {} : { teamId: teamId as string })
    });
    return { ok: true };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
});
ipcMain.handle('teams:list', async (evt, scope: unknown) => {
  const c = await scopeCtx(evt);
  if (!c) return [];
  try { return listTeams(c.home, c.repo, scope as string[]); } catch { return []; }
});
ipcMain.handle('teams:save', async (evt, raw: unknown) => {
  const c = await scopeCtx(evt);
  if (!c) return { ok: false, error: 'no floor repo' };
  try {
    if (!raw || typeof raw !== 'object') throw new Error('invalid team');
    return { ok: true, team: saveTeam(c.home, c.repo, raw as Parameters<typeof saveTeam>[2]) };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
});
ipcMain.handle('teams:touch', async (evt, scope: unknown, id: unknown) => {
  const c = await scopeCtx(evt);
  if (!c) return;
  try { touchTeam(c.home, c.repo, scope as string[], id as string); } catch { /* invalid input: ignore */ }
});
ipcMain.handle('teams:forget', async (evt, scope: unknown, id: unknown) => {
  const c = await scopeCtx(evt);
  if (!c) return false;
  try { return forgetTeam(c.home, c.repo, scope as string[], id as string); } catch { return false; }
});
ipcMain.handle('team:analyze', async (evt, raw: unknown) => {
  const repo = teamRepoOf(evt.sender);
  if (!repo) return { kind: 'error', error: 'no floor repo' };
  const input = await teamInput(raw, repo);
  if (!input) return { kind: 'error', error: 'invalid input' };
  if (teamAnalyses.has(repo)) return { kind: 'error', error: 'analysis already running' };
  const ctl = new AbortController();
  teamAnalyses.set(repo, { ctl, ownerId: evt.sender.id });
  // A never-used repo would stall the hidden session on the folder-trust prompt.
  try { ensureClaudePermissionsAccepted(repo); } catch { /* best-effort */ }
  try {
    // A fresh session id per run (the retry gets its own): the answer is read
    // from that exact transcript, never from an agent working in the same repo.
    return await runTeamAnalysis(input, (prompt) => runHiddenClaude(prompt, {
      model: readConfig().defaultModel ?? 'claude-fable-5',
      cwd: repo, idleMs: 15000, timeoutMs: 600000, signal: ctl.signal,
      sessionId: randomUUID(),
      // Read-only: bypassPermissions + Bash could still write to the repo.
      disallowedTools: ['Edit', 'Write', 'NotebookEdit', 'Bash']
    }));
  } finally {
    if (teamAnalyses.get(repo)?.ctl === ctl) teamAnalyses.delete(repo);
  }
});
// Add Agent → "describe it": one hidden read-only run per window drafts a
// single hire manifest from the user's description. Runs in the floor repo
// when there is one (so the goal can cite real paths), else in the harness home.
const agentDrafts = new Map<number, AbortController>();
ipcMain.handle('team:draftAgent', async (evt, raw: unknown) => {
  const ownerId = evt.sender.id;
  const repo = teamRepoOf(evt.sender);
  const input = sanitizeAgentDraftInput(raw, repo, readConfig().defaultModel ?? undefined);
  if (!input) return { kind: 'error', error: 'invalid input' };
  const cwd = repo ?? (await runtimeForSenderReady(evt.sender))?.home;
  if (!cwd || !existsSync(cwd)) return { kind: 'error', error: 'no folder to run in' };
  if (agentDrafts.has(ownerId)) return { kind: 'error', error: 'draft already running' };
  const ctl = new AbortController();
  agentDrafts.set(ownerId, ctl);
  const onGone = (): void => ctl.abort();
  evt.sender.once('destroyed', onGone);
  try { ensureClaudePermissionsAccepted(cwd); } catch { /* best-effort */ }
  try {
    return await runAgentDraft(input, (prompt) => runHiddenClaude(prompt, {
      model: readConfig().defaultModel ?? 'claude-fable-5',
      cwd, idleMs: 15000, timeoutMs: 300000, signal: ctl.signal,
      sessionId: randomUUID(),
      disallowedTools: ['Edit', 'Write', 'NotebookEdit', 'Bash']
    }));
  } finally {
    if (!evt.sender.isDestroyed()) evt.sender.removeListener('destroyed', onGone);
    if (agentDrafts.get(ownerId) === ctl) agentDrafts.delete(ownerId);
  }
});
ipcMain.handle('team:draftAgentCancel', async (evt) => {
  agentDrafts.get(evt.sender.id)?.abort();
});
ipcMain.handle('team:cancel', async (evt) => {
  const root = teamRepoOf(evt.sender);
  if (root) teamAnalyses.get(root)?.ctl.abort();
});
ipcMain.handle('team:prompt', async (evt, raw: unknown) => {
  const repo = teamRepoOf(evt.sender);
  const input = repo ? await teamInput(raw, repo) : null;
  return input ? buildTeamPrompt(input) : '';
});
ipcMain.handle('team:write', async (evt, _repo: unknown, manifests: unknown) => {
  const root = teamRepoOf(evt.sender);
  const home = (await runtimeForSenderReady(evt.sender))?.home;
  if (!root || !home) return { written: [], errors: ['no floor repo'], manifests: [] };
  if (!Array.isArray(manifests)) return { written: [], errors: ['invalid manifests'], manifests: [] };
  if (manifests.length > TEAM_INPUT_CAPS.manifests) return { written: [], errors: ['too many manifests'], manifests: [] };
  return writeTeamHires(home, root, manifests as HireManifest[]);
});
ipcMain.handle('team:openFolder', async (evt) => {
  const root = teamRepoOf(evt.sender);
  const home = (await runtimeForSenderReady(evt.sender))?.home;
  if (!root || !home) return;
  const dir = hiresDir(home, root);
  try { mkdirSync(dir, { recursive: true }); } catch { /* openPath reports it */ }
  await shell.openPath(dir);
});

/** A harness with no team at all yet (no legacy roster, no per-repo roster). */
function harnessUnused(home: string): boolean {
  if (existsSync(join(home, 'roster.json'))) return false;
  try { return readdirSync(join(home, 'rosters')).every((f) => !f.endsWith('.json')); } catch { return true; }
}
/** An existing folder that may be adopted as a harness: already one, or empty. */
function looksLikeHarness(path: string): boolean {
  if (['hive', 'roster.json', 'rosters'].some((f) => existsSync(join(path, f)))) return true;
  try { return readdirSync(path).length === 0; } catch { return false; }
}
/** The harness `repo` works in (saved link, adopted, or to create). */
function harnessForRepo(repo: string): { harness: string; create: boolean } {
  const cfg = readConfig();
  const abs = (h: string): string => resolve(expandTilde(h));
  return resolveRepoHarness(repo, {
    mapping: cfg.repoHarnesses ?? {},
    current: cfg.harnessHome ? abs(cfg.harnessHome) : null,
    recents: (cfg.recentHives ?? []).map(abs),
    exists: existsSync,
    isUnused: harnessUnused,
    looksLikeHarness,
    defaultParent: HARNESS_PARENT
  });
}

/** The repo's saved hive (normalized), when that folder still exists. */
function linkedHome(repo: string): string | null {
  const linked = (readConfig().repoHarnesses ?? {})[repo];
  if (typeof linked !== 'string' || !linked) return null;
  const abs = resolve(expandTilde(linked));
  return existsSync(abs) ? normalizeHome(abs) : null;
}
/** Create the hive folder `home` if needed; its normalized form (the registry key). */
function prepareHome(home: string): { ok: true; home: string } | { ok: false; error: string } {
  const abs = resolve(expandTilde(home));
  if (!existsSync(abs)) {
    const made = ensureHarnessHome(abs);
    if (!made.ok) return { ok: false, error: made.error ?? 'could not create the hive folder' };
  }
  return { ok: true, home: normalizeHome(abs) };
}
/** The hive a repo opens in when nobody is asked (boot restore, a new window
 *  for a repo, onboarding): its saved link, else its own hive — created if
 *  needed and linked. */
function repoHive(repo: string): { ok: true; home: string } | { ok: false; error: string } {
  const linked = linkedHome(repo);
  if (linked) { setRepoHarness(repo, linked); return { ok: true, home: linked }; }
  const stale = (readConfig().repoHarnesses ?? {})[repo];
  if (stale) console.log('[floors] linked hive folder is gone, relinking', repo, '(was', stale + ')');
  const prepared = prepareHome(harnessForRepo(repo).harness);
  if (prepared.ok) setRepoHarness(repo, prepared.home);
  return prepared;
}
/** The repos of a running hive, for "join the hive of …": its open floors
 *  first, then the other repos linked to it. */
function reposOfHive(home: string): string[] {
  const out = new Set<string>();
  for (const id of harnesses.floorsOf(home)) {
    const repo = floors.repoOf(id);
    if (repo) out.add(repo);
  }
  for (const [repo, h] of Object.entries(readConfig().repoHarnesses ?? {})) {
    if (typeof h === 'string' && h && normalizeHome(h) === home) out.add(repo);
  }
  return [...out];
}

// Choosing a repo opens it in its hive, next to the hives already running
// (several run at once; nothing switches, nothing closes, nothing relaunches).
// A linked repo opens in its hive. An unlinked one opens in its own hive when
// none runs; otherwise the renderer first gets `chooseHive` — its own hive or
// one of the running ones — and calls again with `{ hive }`. Only THIS window
// is attached and reloaded.
ipcMain.handle('floor:chooseRepo', async (evt, path: unknown, opts: unknown) => {
  const repo = await floorRepoFromInput(path);
  if (!repo) return { ok: false, error: 'folder not found' };
  const senderId = evt.sender.id;
  const owner = floors.ownerOf(repo);
  if (owner !== null && owner !== senderId) {
    focusOwner(owner);
    return { ok: false, focused: true };
  }
  if (!hostWindowOf(evt.sender)) return { ok: false, error: 'no window' };

  // A chosen hive is only taken when it is one of the running hives
  // (decideFloorOpen), never as an arbitrary path from the renderer.
  const rawHive = typeof opts === 'object' && opts !== null ? (opts as { hive?: unknown }).hive : undefined;
  const choice: FloorOpenChoice | undefined = rawHive === 'own'
    ? { hive: 'own' }
    : typeof rawHive === 'string' && rawHive ? { hive: normalizeHome(rawHive) } : undefined;
  const decision = decideFloorOpen(repo, linkedHome(repo), activeHomes(), choice, (r) => harnessForRepo(r).harness);
  if (decision.kind === 'ask') {
    return { ok: false, chooseHive: decision.activeHomes.map((home) => ({ home, repos: reposOfHive(home) })) };
  }
  const prepared = prepareHome(decision.home);
  if (!prepared.ok) return { ok: false, error: prepared.error };
  const home = prepared.home;
  if (movingHomes.has(home)) return { ok: false, error: 'This hive is moving to another folder; try again in a moment.' };

  // From the bind on, a write still in flight from the old (unbound) page
  // would reach the chosen repo's roster: refused until the reload lands.
  floorWritesBlocked.add(senderId);
  const bound = floors.bind(senderId, repo);
  if (!bound.ok) {
    floorWritesBlocked.delete(senderId);
    focusOwner(bound.ownerId);
    return { ok: false, focused: true };
  }
  const rt = await attachFloor(senderId, home);
  if (!rt) {
    // The hive did not start: the window stays on the picker, free to pick again.
    floorWritesBlocked.delete(senderId);
    floors.unbind(senderId);
    hiveErrors.delete(senderId); // answered right here, on the picker
    void harnesses.detach(senderId).catch(() => { /* never attached */ });
    console.error('[floors] hive did not start for', repo, 'in', home);
    return { ok: false, error: `The hive could not start in ${home}.` };
  }
  setRepoHarness(repo, home);
  if (readConfig().harnessHome !== home) writeConfig({ harnessHome: home }); // last-used hive
  persistOpenFloors();
  try {
    const repos = readConfig().registeredRepos ?? [];
    writeConfig({ registeredRepos: [repo, ...repos.filter((r) => r !== repo)] });
  } catch (e) { console.error('[floors] registeredRepos:', e); }
  if (evt.sender.isDestroyed()) return { ok: true };
  // The reloaded page reports its own « ask me » count: no stale badge meanwhile.
  askCounts.delete(senderId);
  const hostId = tabs.hostOf(senderId);
  if (hostId !== null) refreshHost(hostId);
  const unblock = (): void => { floorWritesBlocked.delete(senderId); };
  evt.sender.once('did-finish-load', unblock);
  evt.sender.once('did-fail-load', unblock);
  evt.sender.reload();
  return { ok: true };
});

/** The sender floor's hive and how many OTHER floors share it (they follow a
 *  move of the hive's folder), for the header switcher. */
ipcMain.handle('floor:harnessInfo', async (evt) => {
  const rt = await runtimeForSenderReady(evt.sender);
  return {
    harness: rt?.home ?? null,
    otherFloors: rt ? harnesses.floorsOf(rt.home).filter((id) => id !== evt.sender.id).length : 0,
    /** Homes of the other running hives: the switcher cannot re-point at them. */
    runningHives: activeHomes().filter((h) => h !== rt?.home)
  };
});

ipcMain.handle('floor:listRepos', async () => {
  const cfg = readConfig();
  // `harness` = the repo's linked harness (null: not linked yet). agentCount is
  // known for the repos rostered in a running hive (or the last-used one),
  // counted in the repo's own hive when it is linked.
  const links = cfg.repoHarnesses ?? {};
  const linkedTo = new Map<string, string>();
  for (const [repo, h] of Object.entries(links)) if (typeof h === 'string' && h) linkedTo.set(repo, normalizeHome(h));
  const homes = new Set(activeHomes());
  if (cfg.harnessHome) homes.add(normalizeHome(cfg.harnessHome));
  const out = new Map<string, { repoRoot: string; agentCount: number; open: boolean; harness: string | null }>();
  for (const home of homes) {
    for (const r of listRepoRosters(home)) {
      if (out.has(r.repoRoot)) continue;
      const own = linkedTo.get(r.repoRoot);
      if (own && own !== home) continue;
      out.set(r.repoRoot, { repoRoot: r.repoRoot, agentCount: r.agentCount, open: floors.ownerOf(r.repoRoot) !== null, harness: links[r.repoRoot] ?? null });
    }
  }
  // Normalized in parallel (each may spawn git); order is kept.
  const registered = await Promise.all((cfg.registeredRepos ?? []).map(floorRepoFromInput));
  for (const repo of registered) {
    if (repo && !out.has(repo)) out.set(repo, { repoRoot: repo, agentCount: 0, open: floors.ownerOf(repo) !== null, harness: links[repo] ?? null });
  }
  return [...out.values()];
});

// Why this floor (bound to a repo) has no hive, after its in-flight attach;
// null when it has one or never tried. Read by the page at load.
ipcMain.handle('floor:hiveError', async (evt) => {
  await runtimeForSenderReady(evt.sender);
  return hiveErrors.get(evt.sender.id) ?? null;
});
// Give this window's repo back and reload it onto the repo picker (a floor
// whose hive could not start picks again). Refused while the floor has a hive.
ipcMain.handle('floor:release', async (evt) => {
  const id = evt.sender.id;
  if (await runtimeForSenderReady(evt.sender)) return { ok: false, error: 'this floor has a hive' };
  floorWritesBlocked.add(id);
  floors.unbind(id);
  hiveErrors.delete(id);
  try { await harnesses.detach(id); } catch { /* never attached */ }
  persistOpenFloors();
  // Back on the picker: no « ask me » badge left on its tab.
  askCounts.delete(id);
  const hostId = tabs.hostOf(id);
  if (hostId !== null) refreshHost(hostId);
  const unblock = (): void => { floorWritesBlocked.delete(id); };
  evt.sender.once('did-finish-load', unblock);
  evt.sender.once('did-fail-load', unblock);
  evt.sender.reload();
  return { ok: true };
});

// ─── IPC: hive (multi-agent coordination) ───────────────────────────────────
// Every hive:* handler resolves the hive of the SENDING floor (after its
// in-flight attach). No hive → reads answer the type's empty value, writes
// `{ ok: false, error: 'no hive' }`.
ipcMain.handle('hive:registry', async (evt) => (await runtimeForSenderReady(evt.sender))?.hive.registry() ?? { godId: null, agents: {} });
ipcMain.handle('hive:renameAgent', async (evt, id: unknown, name: unknown) => {
  if (typeof id !== 'string' || typeof name !== 'string') {
    return { ok: false, error: 'Invalid rename request' };
  }
  return (await runtimeForSenderReady(evt.sender))?.hive.renameAgent(id, name) ?? { ok: false, error: 'no hive' };
});
ipcMain.handle('hive:setAgentHold', async (evt, id: unknown, hold: unknown) => {
  if (typeof id !== 'string' || typeof hold !== 'boolean') {
    return { ok: false, error: 'Invalid hold request' };
  }
  return (await runtimeForSenderReady(evt.sender))?.hive.setAgentHold(id, hold) ?? { ok: false, error: 'no hive' };
});
ipcMain.handle('hive:board', async (evt) => (await runtimeForSenderReady(evt.sender))?.hive.board() ?? '');
ipcMain.handle('hive:tasks', async (evt) => (await runtimeForSenderReady(evt.sender))?.hive.tasks() ?? { tasks: [] });
ipcMain.handle('hive:log', async (evt, n: unknown) => (await runtimeForSenderReady(evt.sender))?.hive.logTail(typeof n === 'number' ? n : 200) ?? []);
ipcMain.handle('hive:memory', async (evt, id: unknown) => (typeof id === 'string' ? (await runtimeForSenderReady(evt.sender))?.hive.memory(id) ?? '' : ''));
ipcMain.handle('hive:inbox', async (evt, id: unknown) => (typeof id === 'string' ? (await runtimeForSenderReady(evt.sender))?.hive.inbox(id) ?? [] : []));
ipcMain.handle('hive:inboxMessages', async (evt, id: unknown, ids: unknown) => (
  typeof id === 'string' && Array.isArray(ids)
    ? (await runtimeForSenderReady(evt.sender))?.hive.inboxMessagesById(id, ids.filter((x): x is string => typeof x === 'string')) ?? []
    : []
));
ipcMain.handle('hive:send', async (evt, partial: Partial<HiveMessage>, from: unknown) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  const sender = typeof from === 'string' ? from : 'system';
  const msg = rt.hive.send(partial ?? {}, sender);
  return { ok: true, message: msg };
});
ipcMain.handle('hive:addTask', async (evt, task: unknown) => {
  if (!task || typeof task !== 'object' || Array.isArray(task)
    || typeof (task as { id?: unknown }).id !== 'string') {
    return { ok: false, error: 'invalid task' };
  }
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  return { ok: rt.hive.addTask(task as HiveTask) };
});
ipcMain.handle('hive:patchTask', async (evt, id: unknown, patch: unknown) => {
  if (typeof id !== 'string' || !id || !patch || typeof patch !== 'object' || Array.isArray(patch)) {
    return { ok: false, error: 'invalid task patch' };
  }
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  return { ok: rt.hive.patchTask(id, patch as Partial<Omit<HiveTask, 'id'>>) };
});
ipcMain.handle('hive:deleteTask', async (evt, id: unknown) => {
  if (typeof id !== 'string' || !id) return { ok: false, error: 'invalid task id' };
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  return { ok: rt.hive.deleteTask(id) };
});
ipcMain.handle('hive:setArchived', async (evt, id: unknown, archived: unknown) => {
  if (typeof id !== 'string') return { ok: false, error: 'invalid id' };
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  rt.hive.setArchived(id, archived === true);
  return { ok: true };
});
ipcMain.handle('hive:patchAgentRole', async (evt, id: unknown, role: unknown) => {
  if (typeof id !== 'string') return { ok: false, error: 'invalid id' };
  if (typeof role !== 'string') return { ok: false, error: 'invalid role' };
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt?.hive.enabled()) return { ok: false, error: 'no hive' };
  return rt.hive.patchAgentRole(id, role);
});

// ─── IPC: skills (installed locally, and the browsable catalog) ─────────────
/** Skills the CLIs on this machine can already use. Scans the registered repos
 *  plus the agent's own cwd, so a project-scoped skill shows up where it applies. */
ipcMain.handle('skills:local', (_evt, cwd: unknown): LocalSkill[] => {
  const cfg = readConfig();
  const cwds = [
    ...(typeof cwd === 'string' && cwd ? [cwd] : []),
    ...(cfg.registeredRepos ?? [])
  ];
  try {
    return listLocalSkills({ cwds, bundledDir: skillsResourceDir() });
  } catch (e) {
    console.error('[skills] local scan failed:', e);
    return [];
  }
});
/** The skills catalog, parsed from its README and cached in userData.
 *  `force` is the explicit refresh button; everything else is served from a
 *  day-old cache so opening the tab never waits on the network. */
ipcMain.handle('skills:catalog', async (_evt, force: unknown) => {
  const cachePath = join(app.getPath('userData'), 'skill-catalog.json');
  return loadCatalog(cachePath, { force: force === true });
});

/** Install one catalog skill into ~/.claude/skills. Structured refusals, never a
 *  throw: the UI distinguishes "not installable" from "install failed". */
ipcMain.handle('skills:install', async (_evt, url: unknown, name: unknown) => {
  if (typeof url !== 'string' || typeof name !== 'string') {
    return { ok: false as const, error: 'bad request' };
  }
  return installSkill(url, name);
});
/** Delete an installed skill. The guard rails live in uninstallSkill — it refuses
 *  any path it cannot prove is a skill folder inside a skills root. */
ipcMain.handle('skills:uninstall', (_evt, path: unknown) => {
  if (typeof path !== 'string') return { ok: false as const, error: 'bad request' };
  const cfg = readConfig();
  return uninstallSkill(path, { cwds: cfg.registeredRepos ?? [] });
});
/** Reveal a skill on disk. `openExternal` is deliberately https-only, so a
 *  file:// URL cannot (and should not) be smuggled through it. */
ipcMain.handle('skills:reveal', (_evt, path: unknown) => {
  if (typeof path !== 'string' || !path.trim()) return { ok: false, error: 'bad request' };
  const skillRoots = [join(homedir(), '.claude', 'skills'), join(homedir(), '.config', 'opencode')];
  const target = resolve(path);
  const inRoot = skillRoots.some((r) => target.startsWith(resolve(r) + sep))
    || (readConfig().registeredRepos ?? []).some((c) => target.startsWith(resolve(c) + sep));
  if (!inRoot) return { ok: false, error: 'outside a managed skills directory' };
  shell.showItemInFolder(target);
  return { ok: true };
});

// ─── IPC: setup catalog (which external tools are actually here) ────────────
/**
 * Probe every catalog row against THIS machine.
 *
 * Presence is a PATH resolution, not a spawn: running each candidate to read a
 * --version would be a dozen process launches on every panel open, and several of
 * these CLIs boot a TUI when invoked bare. `resolveCommand` returns its input
 * unchanged when it finds nothing, so "resolved to a real, existing path that is
 * not just the bare name" is the found test.
 *
 * mempalace is the one row that does NOT come from PATH: the memory subsystem
 * already resolves it (including uv/pip locations PATH may not carry for a
 * Finder-launched app) and knows whether the palace is initialised, so it is
 * authoritative and reused rather than re-probed differently here.
 */
ipcMain.handle('tools:status', async (evt): Promise<ToolStatus[]> => {
  const win = process.platform === 'win32';
  // mempalace is probed through the sender floor's hive.
  const rt = await runtimeForSenderReady(evt.sender);
  const mem = (() => {
    const m = rt?.memory;
    if (!m) return null;
    try { m.resetBinCache(); return m.status(); } catch { return null; }
  })();
  return toolCatalog().map((spec): ToolStatus => {
    const installCommand = win ? spec.install.win32 : spec.install.posix;
    if (spec.id === 'mempalace') {
      return {
        ...spec,
        installCommand,
        found: !!mem?.available,
        path: mem?.bin ?? null,
        detail: mem?.available
          ? (mem.initialized ? 'palace initialised' : 'installed — palace not built yet')
          : undefined
      };
    }
    if (!spec.bin) return { ...spec, installCommand, found: false, path: null };
    let path: string | null = null;
    try {
      const resolved = resolveCliCommand(spec.bin);
      if (resolved !== spec.bin && existsSync(resolved)) path = resolved;
    } catch { /* a probe must never take the panel down */ }
    return { ...spec, installCommand, found: !!path, path };
  });
});

// ─── IPC: semantic memory (MemPalace CLI) ───────────────────────────────────
// refresh() = resetBinCache + an idempotent start(). The poll is the one thing
// that reliably notices mempalace being installed after boot, so it is what arms
// the mine loop that boot's start() had to skip — otherwise the pill reads
// "getting ready" until the app is restarted.
// The memory handlers resolve the sender floor's hive.
/** Memory status of a floor with no hive: nothing is active. */
function noHiveMemoryStatus(): MemoryStatus {
  const c = readConfig();
  return {
    available: false, enabled: c.semanticMemory !== false, active: false, initialized: false,
    palacePath: null, model: c.embeddingModel ?? 'minilm', bin: null
  };
}
ipcMain.handle('hive:memoryStatus', async (evt) => (await runtimeForSenderReady(evt.sender))?.memory.refresh() ?? noHiveMemoryStatus());
ipcMain.handle('hive:searchMemory', async (evt, query: unknown, wing: unknown) => {
  if (typeof query !== 'string' || !query.trim()) return { ok: false, output: '', error: 'empty query' };
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, output: '', error: 'no hive' };
  return rt.memory.search(query, { wing: typeof wing === 'string' ? wing : undefined });
});
ipcMain.handle('hive:memoryWakeUp', async (evt, wing: unknown) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, output: '', error: 'no hive' };
  return rt.memory.wakeUp(typeof wing === 'string' ? wing : undefined);
});
ipcMain.handle('hive:mineNow', async (evt) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, error: 'no hive' };
  rt.memory.mineNow();
  return { ok: true };
});
// Condense memory.md on demand: an explicit id condenses that one agent (skips
// the size trigger — a "condense now" button); no id runs a full threshold scan.
ipcMain.handle('memory:reflectNow', async (evt, id: unknown) =>
  (await runtimeForSenderReady(evt.sender))?.reflector.reflectNow(typeof id === 'string' && id ? id : undefined) ?? []);

// ─── IPC: enterprise Knowledge Graph (multimodal context for agents) ─────────
ipcMain.handle('kg:status', () => knowledge.status());
ipcMain.handle('kg:list', () => knowledge.list());
ipcMain.handle('kg:search', (_evt, query: unknown, limit: unknown) => {
  if (typeof query !== 'string' || !query.trim()) return [];
  return knowledge.search(query, typeof limit === 'number' ? limit : undefined);
});
ipcMain.handle('kg:get', (_evt, id: unknown) =>
  (typeof id === 'string' && id ? knowledge.get(id) : null));
ipcMain.handle('kg:remove', (_evt, id: unknown) =>
  ({ ok: typeof id === 'string' && id ? knowledge.remove(id) : false }));
// Ingest one or more files from disk. Best-effort per file; returns per-file
// results so the UI can report partial success.
ipcMain.handle('kg:ingestFiles', (_evt, payload: unknown) => {
  const p = (payload ?? {}) as { paths?: unknown; tags?: unknown };
  const paths = Array.isArray(p.paths) ? p.paths.filter((x): x is string => typeof x === 'string') : [];
  const tags = Array.isArray(p.tags) ? p.tags.filter((x): x is string => typeof x === 'string') : undefined;
  const results = paths.map((srcPath) => {
    try {
      const r = knowledge.ingestFile(srcPath, { tags });
      return { ok: true as const, srcPath, docId: r.docId, chunkCount: r.chunkCount };
    } catch (e) {
      return { ok: false as const, srcPath, error: e instanceof Error ? e.message : String(e) };
    }
  });
  return { results };
});
// Open a multi-file picker and ingest the chosen artifacts in one round-trip.
ipcMain.handle('kg:addFiles', async (evt) => {
  const win = hostWindowOf(evt.sender);
  if (!win) return { ok: false as const, error: 'no window' };
  const res = await dialog.showOpenDialog(win, {
    properties: ['openFile', 'multiSelections'],
    title: 'Add documents to the Knowledge Graph'
  });
  if (res.canceled || res.filePaths.length === 0) return { ok: false as const, error: 'cancelled' };
  const results = res.filePaths.map((srcPath) => {
    try {
      const r = knowledge.ingestFile(srcPath);
      return { ok: true as const, srcPath, docId: r.docId, chunkCount: r.chunkCount };
    } catch (e) {
      return { ok: false as const, srcPath, error: e instanceof Error ? e.message : String(e) };
    }
  });
  return { ok: true as const, results };
});

// ─── IPC: composer attachments (images + arbitrary files, attached by PATH) ──
// The message queue pipes raw text into a Claude CLI PTY, so attachments travel
// as a file PATH the agent reads with its Read tool.
// Picker offers an Images group + All Files.
ipcMain.handle('dialog:attachFiles', async (evt) => {
  const win = hostWindowOf(evt.sender);
  if (!win) return { ok: false as const, error: 'no window' };
  const res = await dialog.showOpenDialog(win, {
    properties: ['openFile', 'multiSelections'],
    title: 'Attach images or files',
    filters: [
      { name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg', 'heic', 'tiff', 'avif'] },
      { name: 'All Files', extensions: ['*'] }
    ]
  });
  if (res.canceled || res.filePaths.length === 0) return { ok: false as const, error: 'cancelled' };
  return { ok: true as const, files: res.filePaths.map((p) => ({ path: p, name: basename(p) })) };
});

// Persist the current native clipboard image to a temp PNG so a pasted
// screenshot can be attached by PATH. Returns an error result when the
// clipboard holds no image (e.g. a normal text paste).
ipcMain.handle('clipboard:saveImage', async () => {
  try {
    const img = clipboard.readImage();
    if (img.isEmpty()) return { ok: false as const, error: 'no image in clipboard' };
    const dir = join(app.getPath('temp'), 'cth-pastes');
    mkdirSync(dir, { recursive: true });
    const name = `paste-${Date.now()}.png`;
    const dest = join(dir, name);
    writeFileSync(dest, img.toPNG());
    return { ok: true as const, file: { path: dest, name } };
  } catch (e) {
    return { ok: false as const, error: e instanceof Error ? e.message : String(e) };
  }
});

// ─── IPC: command history (SQLite — every prompt submitted to an agent) ──────
// The hive is the sender's (never a renderer-supplied value).
ipcMain.handle('history:add', (evt, payload: unknown) => {
  const p = (payload ?? {}) as { agentId?: unknown; cwd?: unknown; text?: unknown };
  if (typeof p.agentId !== 'string' || typeof p.text !== 'string') return { ok: false, error: 'invalid args' };
  const rt = runtimeForSender(evt.sender);
  if (!rt) return { ok: false, error: 'no hive' };
  try {
    persist.addHistory({ harness: rt.key, agentId: p.agentId, cwd: typeof p.cwd === 'string' ? p.cwd : null, text: p.text });
    return { ok: true };
  } catch (e) { return { ok: false, error: e instanceof Error ? e.message : String(e) }; }
});
ipcMain.handle('history:list', (evt, agentId: unknown, limit: unknown) => {
  const rt = runtimeForSender(evt.sender);
  return !rt ? [] : persist.listHistory(
    rt.key,
    typeof agentId === 'string' && agentId ? agentId : undefined,
    typeof limit === 'number' ? limit : undefined
  );
});
ipcMain.handle('history:search', (evt, query: unknown, limit: unknown) => {
  const rt = runtimeForSender(evt.sender);
  return !rt ? [] : persist.searchHistory(rt.key, typeof query === 'string' ? query : '', typeof limit === 'number' ? limit : undefined);
});

// ─── IPC: quit confirmation ─────────────────────────────────────────────────
/** Tear the harness down and quit. Shared by the hard "kill all & quit" path
 *  and the closing-time conclusion (after the god confirmed the floor saved). */
function teardownAndQuit(): void {
  allowQuit = true;
  appQuitting = true;
  // Each teardown step is best-effort: a throw here (e.g. a dying child or a
  // half-torn-down socket) must never abort the quit or pop a crash dialog.
  try { abortTeamAnalyses(); } catch (e) { console.error('[quit] abortTeamAnalyses:', e); }
  try { clearMissionTimers(); } catch (e) { console.error('[quit] clearMissionTimers:', e); }
  try { clearContextTimers(); } catch (e) { console.error('[quit] clearContextTimers:', e); }
  try { integrationBroker.stop(); } catch (e) { console.error('[quit] broker.stop:', e); }
  // Every hive: stop() runs its synchronous part right here (timers, router,
  // hook socket, memory, reflector, proxy sidecars) and kills its PTYs quietly
  // (appQuitting) — no archive storm, no worktree removal while we go down.
  stopRuntimesForQuit();
  try { telemetry.stop(); } catch (e) { console.error('[quit] telemetry.stop:', e); }
  try { persist.close(); } catch (e) { console.error('[quit] persist.close:', e); }
  // Final sweep for a PTY no hive claimed (none expected): the app is exiting.
  try { ptyManager.killAll(); } catch (e) { console.error('[quit] killAll:', e); }
  app.quit();
}

/** Stop every hive for an app exit. Synchronous where it matters: each
 *  runtime's stop() does its service shutdown before its first await, and the
 *  registry is then cleared. Idempotent (stop() is memoized). */
function stopRuntimesForQuit(): void {
  for (const rt of harnesses.all()) {
    quietStops.add(rt);
    try { void rt.stop(); } catch (e) { console.error('[quit] runtime stop:', e); }
  }
  pendingAttach.clear();
  void harnesses.stopAll().catch((e) => console.error('[quit] stopAll:', e));
}
ipcMain.handle('app:confirmClose', () => {
  // A hard quit overrides a closing time in progress, in every hive.
  for (const rt of harnesses.all()) closingTimes.get(rt)?.cancel();
  teardownAndQuit();
});
ipcMain.handle('app:cancelClose', () => {
  // The modal closes on the renderer side; main has nothing to undo.
});

// Open a new floor (independent office window). Gated by the multiWindow flag
// inside openFloor(); returns whether a window opened so a renderer button can
// reflect availability. The app-menu "New Floor" item calls openFloor() directly.
ipcMain.handle('window:newFloor', () => {
  const floor = openFloor();
  return { ok: floor != null };
});
// Open a new floor as a tab of the sender floor's host (multiWindow-gated).
ipcMain.handle('window:newTab', (evt) => {
  const floor = openTab(tabs.hostOf(evt.sender.id) ?? undefined);
  return { ok: floor != null };
});

// A floor reports its pending « ask me » count: badge on its tab.
ipcMain.on('floor:askCount', (evt, n: unknown) => {
  const id = evt.sender.id;
  if (!floorViews.has(id)) return;
  if (typeof n !== 'number' || !Number.isInteger(n) || n < 0 || n > 9999) return;
  if ((askCounts.get(id) ?? 0) === n) return;
  askCounts.set(id, n);
  const hostId = tabs.hostOf(id);
  if (hostId !== null) pushTabs(hostId);
});

// The tab bar of a host. The host is always the SENDING bar's: a floor id is
// only honoured when it is a tab of that host.
ipcMain.on('tabs:activate', (evt, id: unknown) => {
  const host = hostOfBar(evt.sender);
  if (!host || typeof id !== 'number' || tabs.hostOf(id) !== host.id) return;
  const wc = floorViews.get(id)?.webContents;
  if (!wc || wc.isDestroyed()) return;
  focusFloor(wc);
  persistLayout();
});
ipcMain.on('tabs:close', (evt, id: unknown) => {
  const host = hostOfBar(evt.sender);
  if (!host || typeof id !== 'number' || tabs.hostOf(id) !== host.id) return;
  closeTab(id);
});
ipcMain.on('tabs:new', (evt) => {
  const host = hostOfBar(evt.sender);
  if (!host) return;
  openTab(host.id);
});
ipcMain.on('tabs:contextMenu', (evt, id: unknown) => {
  const host = hostOfBar(evt.sender);
  if (!host || typeof id !== 'number' || tabs.hostOf(id) !== host.id) return;
  const others = [...hosts.values()]
    .filter((h) => h.id !== host.id && !h.win.isDestroyed() && !closingHosts.has(h.id));
  const items: Electron.MenuItemConstructorOptions[] = [];
  if (tabs.tabsOf(host.id).length > 1) {
    items.push({ label: 'Detach to New Window', click: () => moveFloor(id, 'new') });
  }
  if (others.length > 0) {
    items.push({
      label: 'Move to Window',
      submenu: others.map((h) => ({ label: h.win.getTitle(), click: () => moveFloor(id, h.id) }))
    });
  }
  if (items.length > 0) items.push({ type: 'separator' });
  items.push({ label: 'Close Tab', click: () => closeTab(id) });
  Menu.buildFromTemplate(items).popup({ window: host.win });
});
// A tab dropped outside its host's window leaves it for a new window there.
ipcMain.on('tabs:dragEnd', (evt, id: unknown, screenX: unknown, screenY: unknown) => {
  const host = hostOfBar(evt.sender);
  if (!host || typeof id !== 'number' || tabs.hostOf(id) !== host.id) return;
  if (typeof screenX !== 'number' || typeof screenY !== 'number' || !Number.isFinite(screenX) || !Number.isFinite(screenY)) return;
  if (tabs.tabsOf(host.id).length < 2) return;
  if (!isOutside({ x: screenX, y: screenY }, host.win.getBounds())) return;
  moveFloor(id, 'new', { x: screenX, y: screenY });
});

// ─── IPC: closing time (graceful, data-loss-free shutdown) ──────────────────
// The third quit-dialog button. The god broadcasts closing time, every worker
// saves its memory and ACKs, the god concludes with CLOSING-TIME-COMPLETE —
// only then does the harness tear down. See closingTime.ts for the protocol.
// One controller per hive (each has its own god): see wireRuntime. The app
// quits once every hive's god has concluded.
const closingTimes = new WeakMap<HarnessRuntime, ClosingTimeController>();
/** Hives whose god concluded closing time and are only waiting for the others. */
const closingTimeDone = new WeakSet<HarnessRuntime>();

function onClosingTimeConcluded(rt: HarnessRuntime): void {
  closingTimeDone.add(rt);
  const pending = harnesses.all().some((r) => closingTimes.get(r)?.isActive() && !closingTimeDone.has(r));
  if (!pending) teardownAndQuit();
}

ipcMain.handle('app:startClosingTime', () => {
  const runtimes = harnesses.all();
  if (runtimes.length === 0) {
    return { ok: false, error: 'No orchestrator is running — closing time needs the god agent to collect the reports.' };
  }
  const started: HarnessRuntime[] = [];
  for (const rt of runtimes) {
    const ct = closingTimes.get(rt);
    if (!ct) continue;
    const res = ct.start();
    if (!res.ok) {
      // A hive that cannot run the protocol (no live god) makes the whole
      // graceful quit impossible: stand the others back up, fall back to the
      // hard quit in the UI.
      for (const r of started) closingTimes.get(r)?.cancel();
      return res;
    }
    closingTimeDone.delete(rt);
    started.push(rt);
  }
  return { ok: true };
});
ipcMain.handle('app:cancelClosingTime', () => {
  for (const rt of harnesses.all()) closingTimes.get(rt)?.cancel();
});

// ─── IPC: full reset (wipe data + config, relaunch into onboarding) ──────────
ipcMain.handle('app:resetAll', async () => {
  allowQuit = true;
  // What to erase, read off the running hives before they stop.
  const runtimes = harnesses.all();
  const wipe = runtimes.flatMap((rt) => [rt.hive.root(), rt.memory.palacePath()]);
  // Tear everything down first so nothing writes back into the dirs we wipe.
  try { clearMissionTimers(); } catch (e) { console.error('[reset] clearMissionTimers:', e); }
  try { clearContextTimers(); } catch (e) { console.error('[reset] clearContextTimers:', e); }
  try { integrationBroker.stop(); } catch (e) { console.error('[reset] broker.stop:', e); }
  // Stops each hive's router, hook socket, memory, reflector, worker watcher,
  // beats, and kills its PTYs quietly.
  await stopAllRuntimesQuietly();
  try { telemetry.stop(); } catch (e) { console.error('[reset] telemetry.stop:', e); }
  try { persist.close(); } catch (e) { console.error('[reset] persist.close:', e); }
  try { ptyManager.killAll(); } catch (e) { console.error('[reset] killAll:', e); }
  for (const rt of runtimes) {
    try { rt.hive.removeExposedCodexData(); } catch (e) { console.error('[reset] removeExposedCodexData:', e); }
  }
  // Erase the hive (the orchestrator's + every agent's memory, inboxes, tasks, board,
  // git history) and the semantic-memory palace. Only these harness-created
  // subdirs are removed — never the user's whole harnessHome folder.
  for (const dir of wipe) {
    if (!dir) continue;
    try { rmSync(dir, { recursive: true, force: true }); }
    catch (e) { console.error('[reset] rm', dir, e); }
  }
  // The roster is the renderer's half of the same state, so it retires with the
  // hive — archived into roster-backups/ rather than deleted, and cleared as the
  // active file so re-selecting this folder later doesn't resurrect agents whose
  // sessions and memory are gone.
  try { roster.archive(); }
  catch (e) { console.error('[reset] roster.archive:', e); }
  // Same for every per-repo roster (rosters/<slug>.json → its backups folder).
  // Every hive that was running, plus the last-used one.
  try {
    const homes = new Set(runtimes.map((rt) => rt.home));
    const last = readConfig().harnessHome;
    if (last) homes.add(normalizeHome(last));
    for (const home of homes) for (const r of listRepoRosters(home)) rosterForRepo(home, r.repoRoot).archive();
  } catch (e) { console.error('[reset] repo rosters archive:', e); }
  // Back to first-run defaults, then relaunch clean so all in-memory services
  // re-bootstrap from scratch and the renderer lands on onboarding.
  resetConfig();
  app.relaunch();
  app.exit(0);
});

// ─── IPC: token telemetry (real usage + est. cost from CC transcripts) ───────
// Reconciler/fallback path: per-cwd transcript sum, now priced PER MODEL (cost
// bug #1 fixed in pricing.ts). Kept for back-compat with the existing UsageRow.
// Only a cwd an agent of the sender's hive runs in (registry cwd or isolated
// worktree): the renderer's path is never trusted on its own.
ipcMain.handle('hive:agentUsage', async (evt, cwd: unknown) => {
  if (typeof cwd !== 'string' || !cwd) return null;
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return null;
  let known = [...rt.worktreePaths.values()].includes(cwd);
  if (!known) {
    try { known = Object.values(rt.hive.registry().agents).some((a) => a?.cwd === cwd); } catch { /* unreadable registry */ }
  }
  return known ? readAgentUsage(cwd) : null;
});
// Current context size (tokens) of an agent's LIVE session — the transcript
// path is learned from the agent's hook payloads (SessionStart fires right at
// spawn), so this works even when several agents share one cwd. Null until the
// first hook fires; a known-but-empty transcript reads as 0 so a freshly
// (re)started session zeroes the gauge instead of leaving a stale value up.
ipcMain.handle('hive:agentContext', async (evt, agentId: unknown) => {
  if (typeof agentId !== 'string') return null;
  const tp = (await runtimeForSenderReady(evt.sender))?.hookServer.transcriptPath(agentId);
  if (!tp) return null;
  return readContextTokens(tp) ?? 0;
});

// Conversation view of an agent's Claude session (the chat-style Terminal tab).
// The transcript is the one the agent's hooks reported; before any hook has
// fired (e.g. right after an app restart) fall back to the last recorded session
// id in the agent's cwd. The renderer polls with the offset it was handed, and
// starts over whenever `path` changes (a /clear or a respawn opens a new file).
ipcMain.handle('hive:agentConversation', async (evt, agentId: unknown, offset: unknown, knownPath: unknown) => {
  if (typeof agentId !== 'string') return null;
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return null;
  let tp = rt.hookServer.transcriptPath(agentId);
  if (!tp) {
    const sid = rt.hive.lastSession(agentId);
    const cwd = rt.hive.registry().agents[agentId]?.cwd;
    if (sid && cwd && /^[A-Za-z0-9_-]+$/.test(sid)) tp = join(projectDir(cwd), `${sid}.jsonl`);
  }
  if (!tp) return null;
  const from = typeof offset === 'number' && Number.isFinite(offset) && knownPath === tp ? offset : -1;
  const chunk = readConversation(tp, from);
  return chunk ? { path: tp, ...chunk } : null;
});

// ─── IPC: live telemetry (the OTel collector — the locked usage-provider seam) ─
// The fleet grid + span waterfall (#7B) read these; Lane A's breaker (#6)
// consumes getAgentUsage in-process via the provider, not over IPC.
// The collector is app-global and keys agents `key:agentId`; a floor reads its
// own hive's entries (the sender's runtime key) and only agents that hive knows.
ipcMain.handle('telemetry:usage', async (evt, agentId: unknown) => {
  if (typeof agentId !== 'string') return null;
  const rt = await runtimeForSenderReady(evt.sender);
  return rt && hiveAgentIds(rt).has(agentId) ? telemetry.getAgentUsage(agentId, rt.key) : null;
});
ipcMain.handle('telemetry:spans', async (evt, agentId: unknown) => {
  if (typeof agentId !== 'string') return [];
  const rt = await runtimeForSenderReady(evt.sender);
  return rt && hiveAgentIds(rt).has(agentId) ? telemetry.getSpans(agentId, rt.key) : [];
});
ipcMain.handle('telemetry:snapshot', async (evt) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { usage: [], spans: {} };
  const ids = hiveAgentIds(rt);
  const snap = telemetry.snapshot(rt.key);
  return {
    usage: snap.usage.filter((u) => ids.has(u.agentId)),
    spans: Object.fromEntries(Object.entries(snap.spans).filter(([id]) => ids.has(id)))
  };
});

// ─── IPC: circuit-breaker state (Lane A #6 policy → this lane's avatars/meter) ─
// Lane A's breaker calls this with a BreakerState; we fan it out to the renderer
// on `control:breakerState`, where the avatar adapter gives it precedence over
// hook-derived status (#5C looping/zombie). Defined here so the channel exists
// before Balin's policy lands; he produces, this lane consumes.
ipcMain.handle('control:setBreakerState', async (evt, state: unknown) => {
  // Echoed to every floor of the sender's hive, never to another hive.
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, error: 'no hive' };
  rt.emit('control:breakerState', state);
  return { ok: true };
});

// ─── IPC: operator control over agents (#7C.1–7C.3) ─────────────────────────
// All return the agent's fresh control snapshot so the UI can reflect state.
// Every control:* handler resolves the sender floor's hive.
ipcMain.handle('control:pause', async (evt, agentId: unknown, on: unknown) => {
  const ctl = (await runtimeForSenderReady(evt.sender))?.control;
  if (typeof agentId !== 'string' || !ctl) return null;
  ctl.pause(agentId, on === true);
  return ctl.snapshot(agentId);
});
ipcMain.handle('control:autoDelivery', async (evt, agentId: unknown, paused: unknown) => {
  const rt = await runtimeForSenderReady(evt.sender);
  if (typeof agentId !== 'string' || !rt) return null;
  const on = paused === true;
  rt.control.pauseAutoDelivery(agentId, on);
  // Persisted qualified (`key:agentId`): `god` of another hive is untouched.
  writeConfig({ autoDeliveryPausedAgents: withAutoDeliveryPaused(rt.key, agentId, on, readConfig().autoDeliveryPausedAgents ?? []) });
  return rt.control.snapshot(agentId);
});
ipcMain.handle('control:resume', async (evt, agentId: unknown) => {
  const ctl = (await runtimeForSenderReady(evt.sender))?.control;
  if (typeof agentId !== 'string' || !ctl) return null;
  ctl.resume(agentId);
  return ctl.snapshot(agentId);
});
ipcMain.handle('control:gateTool', async (evt, agentId: unknown, tool: unknown, on: unknown) => {
  const ctl = (await runtimeForSenderReady(evt.sender))?.control;
  if (typeof agentId !== 'string' || typeof tool !== 'string' || !ctl) return null;
  ctl.gateTool(agentId, tool, on === true);
  return ctl.snapshot(agentId);
});
ipcMain.handle('control:steer', async (evt, agentId: unknown, text: unknown) => {
  const ctl = (await runtimeForSenderReady(evt.sender))?.control;
  if (typeof agentId !== 'string' || typeof text !== 'string' || !ctl) return null;
  ctl.steer(agentId, text);
  return ctl.snapshot(agentId);
});
ipcMain.handle('control:halt', async (evt, agentId: unknown) => {
  const ctl = (await runtimeForSenderReady(evt.sender))?.control;
  if (typeof agentId !== 'string' || !ctl) return null;
  ctl.halt(agentId);
  return ctl.snapshot(agentId);
});
ipcMain.handle('control:snapshot', async (evt, agentId: unknown) =>
  typeof agentId === 'string' ? (await runtimeForSenderReady(evt.sender))?.control.snapshot(agentId) ?? null : null);

// ─── IPC: scheduled missions (recurring auto-dispatch) ──────────────────────
ipcMain.handle('missions:list', () => readConfig().missions ?? []);
ipcMain.handle('missions:save', (_evt, missions) => {
  // lastFiredAt is scheduler-owned. The renderer loads missions once and later
  // sends back a STALE array, so a wholesale write would clobber every
  // lastFiredAt the scheduler has stamped since. Merge by id and keep the newer
  // lastFiredAt (almost always the persisted one) so the UI can never erase it.
  const incoming = (Array.isArray(missions) ? missions : []) as ScheduledMission[];
  const persistedById = new Map(
    (readConfig().missions ?? []).map((m) => [m.id, m] as const)
  );
  const merged = incoming.map((m) => {
    const prevLastFired = persistedById.get(m.id)?.lastFiredAt ?? 0;
    const lastFiredAt = Math.max(m.lastFiredAt ?? 0, prevLastFired) || undefined;
    return { ...m, lastFiredAt };
  });
  writeConfig({ missions: merged });
  syncMissions();
  return { ok: true };
});

// ─── IPC: full-text search across hive files (board, tasks, memory) ──────────
ipcMain.handle('hive:textSearch', async (evt, query: unknown) => {
  if (typeof query !== 'string' || !query.trim()) return { ok: false, results: [] };
  const root = (await runtimeForSenderReady(evt.sender))?.hive.root();
  if (!root) return { ok: false, results: [] };
  const q = query.toLowerCase();
  const results: Array<{ source: string; excerpt: string }> = [];
  // Each target file is (path, readable label). agents/<id>/memory.md is expanded below.
  const targets: Array<{ path: string; source: string }> = [
    { path: join(root, 'board.md'), source: 'board.md' },
    { path: join(root, 'tasks.json'), source: 'tasks.json' }
  ];
  const agentsDir = join(root, 'agents');
  if (existsSync(agentsDir)) {
    for (const id of readdirSync(agentsDir)) {
      targets.push({ path: join(agentsDir, id, 'memory.md'), source: `${id}/memory.md` });
    }
  }
  for (const { path, source } of targets) {
    if (!existsSync(path)) continue;
    let hits = 0;
    for (const line of readFileSync(path, 'utf8').split('\n')) {
      if (hits >= 3) break;
      const idx = line.toLowerCase().indexOf(q);
      if (idx === -1) continue;
      // ~40 chars of context on either side of the match.
      const excerpt = line.slice(Math.max(0, idx - 40), idx + q.length + 40).trim();
      results.push({ source, excerpt });
      hits++;
    }
  }
  return { ok: true, results };
});

// ─── IPC: GitHub issue ingestion (gh CLI) ────────────────────────────────────
ipcMain.handle('github:issues', (_evt, cwd: unknown) =>
  typeof cwd === 'string' ? listIssues(cwd) : { ok: false, error: 'no cwd' }
);

// ─── IPC: GitHub CI status watcher (gh CLI) ──────────────────────────────────
ipcMain.handle('github:ciRuns', (_evt, cwd: unknown) =>
  typeof cwd === 'string' ? listCIRuns(cwd) : { ok: false, error: 'no cwd' }
);

// ─── IPC: desktop notifications toggle ──────────────────────────────────────
ipcMain.handle('app:setNotifications', (_evt, val) => writeConfig({ notifications: val === true }));

// ─── IPC: onboarding reliability — open Settings deep-link + login-item toggle ─
/** Open a System Settings deep-link (or https URL) in the OS default handler.
 *  Restricted to Settings panes / https so the renderer can't shell arbitrary
 *  schemes. macOS uses `x-apple.systempreferences:`, Windows uses `ms-settings:`
 *  (Linux has no universal settings URI, so the renderer never sends one there).
 *  Used by the onboarding "Permissions & reliability" step. */
ipcMain.handle('app:openExternal', async (_evt, url: unknown) => {
  if (typeof url !== 'string' || !/^(x-apple\.systempreferences:|ms-settings:|https:\/\/)/.test(url)) {
    return { ok: false, error: 'blocked url' };
  }
  await shell.openExternal(url);
  return { ok: true };
});
/** Toggle macOS "Open at Login" — fully programmatic, no permission prompt.
 *  Returns the resulting state so the renderer toggle reflects reality. */
ipcMain.handle('app:setLoginItem', (_evt, enabled: unknown) => {
  app.setLoginItemSettings({ openAtLogin: enabled === true });
  return app.getLoginItemSettings().openAtLogin;
});

// ─── IPC: Triggers — context (auto-compact / auto-clear) ────────────────────
ipcMain.handle('triggers:getContext', () => readConfig().contextTrigger ?? DEFAULT_CONTEXT_TRIGGER);
ipcMain.handle('triggers:setContext', (_evt, arg: unknown) => {
  const current = readConfig().contextTrigger ?? DEFAULT_CONTEXT_TRIGGER;
  const p = (arg ?? {}) as Partial<ContextTriggerConfig>;
  const next: ContextTriggerConfig = {
    compact: sanitizeContextRule(p.compact, current.compact),
    clear: sanitizeContextRule(p.clear, current.clear)
  };
  writeConfig({ contextTrigger: next });
  // The timers ARE the setting — a cadence saved but not re-armed would keep
  // firing on the old rhythm until the next boot.
  syncContextTriggers();
  return next;
});

/** Clamp one half of the context trigger. The renderer is not trusted with the
 *  arming maths: a zero/negative/NaN `everyMs` would arm a runaway timer, and an
 *  out-of-range percentage would silently disable (or permanently trip) the
 *  pressure gate. */
function sanitizeContextRule(patch: Partial<ContextRule> | undefined, current: ContextRule): ContextRule {
  const p = (patch ?? {}) as Partial<ContextRule>;
  const num = (v: unknown, fallback: number, min: number, max: number): number =>
    typeof v === 'number' && Number.isFinite(v) ? Math.min(max, Math.max(min, v)) : fallback;
  return {
    enabled: typeof p.enabled === 'boolean' ? p.enabled : current.enabled,
    everyMs: num(p.everyMs, current.everyMs, 60_000, 86_400_000),
    minContextPct: num(p.minContextPct, current.minContextPct, 0, 100),
    minContextPctLargeWindow: num(p.minContextPctLargeWindow, current.minContextPctLargeWindow, 0, 100),
    message: typeof p.message === 'string' ? p.message : current.message
  };
}

function isTriggerMode(v: unknown): v is TriggerMode {
  return v === 'strict' || v === 'allow-all' || v === 'communication-only';
}

// ─── IPC: Triggers — organisation (persistence only; no transport yet) ──────
ipcMain.handle('org:getTrigger', () => readConfig().orgTrigger ?? DEFAULT_ORG_TRIGGER);
ipcMain.handle('org:setTrigger', (_evt, arg: unknown) => {
  const current = readConfig().orgTrigger ?? DEFAULT_ORG_TRIGGER;
  const p = (arg ?? {}) as Partial<OrgTriggerConfig>;
  // PERSIST ONLY — the peer messaging service does not exist yet, so nothing
  // reads `apiKey` beyond the settings surface that shows it. Deliberately no
  // start/stop, no network, no side effect of any kind.
  const next: OrgTriggerConfig = {
    apiKey: typeof p.apiKey === 'string' ? p.apiKey.trim() : current.apiKey,
    enabled: typeof p.enabled === 'boolean' ? p.enabled : current.enabled,
    mode: isTriggerMode(p.mode) ? p.mode : current.mode
  };
  writeConfig({ orgTrigger: next });
  return next;
});

// App self-knowledge (Settings hero card) — version + the newest CHANGELOG
// sections. Read-only; ships CHANGELOG.md with the app.
ipcMain.handle('app:info', () => {
  let changelog = '';
  for (const p of [join(app.getAppPath(), 'CHANGELOG.md'), join(process.cwd(), 'CHANGELOG.md')]) {
    try { changelog = readFileSync(p, 'utf8'); if (changelog) break; } catch { /* try next */ }
  }
  const top = changelog
    ? changelog.split(/\n## /).slice(1, 3).map((s) => `## ${s}`).join('\n').slice(0, 8000)
    : '';
  return { version: app.getVersion(), changelog: top };
});

// ─── god-triggered ephemeral workers ──────────────────────────────────
// god drops a spawn-request JSON into HIVE_ROOT/spawn-requests/; MAIN polls that
// queue (same cadence + atomic-rename archival as the hive router — reliability
// over latency, no fs.watch/dedup needed), spins up a FRESH ISOLATED worker via
// the shared spawnAgentCore, dispatches the objective through the standard inbox
// path, then watches each worker for a terminal `act:"done"` (success → release)
// or excessive idleness (reap). All teardown flows through teardownPty's
// safety-gate, so a worker's worktree is never auto-removed while it holds
// unintegrated work. Every terminal failure informs god.

/** A spawn-request god drops into HIVE_ROOT/spawn-requests/<id>.json. god authors
 *  these directly; `objective` and `cwd` are the only required fields. */
interface SpawnRequest {
  id?: string;
  objective?: string;
  command?: string;                                   // engine CLI; default = config.defaultCommand
  provider?: AgentProvider;                           // optional explicit provider
  model?: string;                                     // optional --model override (Claude)
  cwd?: string;                                        // repo the worker (and its worktree) runs in
  name?: string;                                       // display name
  isolate?: boolean;                                   // default true (fresh worktree)
  // Appearance on the office floor. Both optional and both validated renderer-side
  // against the real cast and accent lists, so a bad value degrades to the default
  // rather than breaking the card.
  //
  // Naming a worker after a cast member ALREADY gets you their avatar: the floor
  // card infers it from the name. These two exist for the case that inference
  // cannot express, an agent called something else that should still look like a
  // particular character, and picking the accent instead of taking the one hashed
  // from the worker id.
  character?: string;
  accent?: string;
}

/** Polling cadence — matches the hive router. */
const WORKER_TICK_MS = 1500;

/** Per-hive state of the ephemeral-worker controller. */
interface WorkerWatchState {
  /** Re-entrancy guard so a slow tick (await spawn / git checks) never overlaps. */
  tickRunning: boolean;
  lastGcSweepAt: number;
  gcSweepRunning: boolean;
}
const workerWatch = new WeakMap<HarnessRuntime, WorkerWatchState>();
function workerWatchOf(rt: HarnessRuntime): WorkerWatchState {
  let st = workerWatch.get(rt);
  if (!st) { st = { tickRunning: false, lastGcSweepAt: 0, gcSweepRunning: false }; workerWatch.set(rt, st); }
  return st;
}

/** HIVE_ROOT/spawn-requests — the queue dir god drops requests into. */
function spawnRequestsDir(rt: HarnessRuntime): string | null {
  const root = rt.hive.root();
  return root ? join(root, 'spawn-requests') : null;
}

/** Move a processed request out of the queue so it's never reprocessed. */
function archiveRequest(rt: HarnessRuntime, filePath: string, sub: '.done' | '.failed'): void {
  const queue = spawnRequestsDir(rt);
  try {
    if (!queue) throw new Error('no hive root');
    const dir = join(queue, sub);
    mkdirSync(dir, { recursive: true });
    renameSync(filePath, join(dir, basename(filePath)));
  } catch (e) {
    // Last resort: delete it so a poison file can't loop forever.
    try { unlinkSync(filePath); } catch { /* noop */ }
    console.error('[worker] archiveRequest failed:', e);
  }
}

/** When did this worker post its terminal `act:"done"` — or null when it has
 *  not yet. Scans its own outbox AND outbox/.sent (the router archives delivered
 *  mail there ~every 1.5s), so the signal is caught whether or not it's been
 *  routed out yet. The timestamp (the newest done, if several) is the cut-off
 *  for settling its inbox: mail that arrived after it is still pending.
 *
 *  Stale-done guard: agent dirs persist after teardown, so REUSING a reqId would
 *  leave a PRIOR worker's `done` sitting in this same dir. Without a guard that
 *  stale signal would release the new worker on its very first tick — before it
 *  does anything or replies — causing a silent hang. So we only count a
 *  `done` authored AFTER this worker spawned: by its `created_at` (the message's
 *  own timestamp), falling back to the file's mtime when `created_at` is missing
 *  or unparseable. When neither yields a usable timestamp we DON'T count it
 *  (fail toward keeping the worker alive — the idle reaper is the backstop). */
function workerDoneAt(rt: HarnessRuntime, workerId: string, spawnedAt: number): number | null {
  const root = rt.hive.root();
  if (!root) return null;
  const base = join(root, 'agents', workerId, 'outbox');
  let doneAt: number | null = null;
  for (const dir of [base, join(base, '.sent')]) {
    if (!existsSync(dir)) continue;
    let files: string[];
    try { files = readdirSync(dir); } catch { continue; }
    for (const f of files) {
      if (!f.endsWith('.json')) continue;
      const fp = join(dir, f);
      try {
        const msg = JSON.parse(readFileSync(fp, 'utf8')) as { act?: string; created_at?: string };
        if (msg.act !== 'done') continue;
        let ts = Date.parse(msg.created_at ?? '');
        if (!Number.isFinite(ts)) {
          try { ts = statSync(fp).mtimeMs; } catch { ts = NaN; }
        }
        if (Number.isFinite(ts) && ts > spawnedAt && (doneAt === null || ts > doneAt)) doneAt = ts;
      } catch { /* skip unreadable/partial */ }
    }
  }
  return doneAt;
}

/** Spin up one ephemeral worker from a spawn-request. Terminal failures (bad
 *  request, missing CLI, spawn error) archive to .failed and inform god. On success the worker is
 *  registered (for done-scan / reaping / safe teardown) and dispatched its
 *  objective via the standard inbox path. */
async function processSpawnRequest(rt: HarnessRuntime, filePath: string): Promise<void> {
  let raw: SpawnRequest;
  try {
    raw = JSON.parse(readFileSync(filePath, 'utf8')) as SpawnRequest;
  } catch (e) {
    console.error('[worker] unparseable spawn-request:', filePath, e);
    informGod(rt, '[worker spawn rejected] unparseable request', `Could not parse spawn-request ${basename(filePath)} — ${String(e)}`);
    archiveRequest(rt, filePath, '.failed');
    return;
  }
  const fail = (reason: string): void => {
    informGod(rt, `[worker spawn rejected] ${reason}`, `Spawn-request ${basename(filePath)} rejected: ${reason}.`);
    archiveRequest(rt, filePath, '.failed');
  };

  const objective = typeof raw.objective === 'string' ? raw.objective.trim() : '';
  if (!objective) { fail('missing "objective"'); return; }

  const reqId = (typeof raw.id === 'string' && raw.id.trim() ? raw.id.trim() : basename(filePath).replace(/\.json$/i, ''))
    .replace(/[^A-Za-z0-9._-]/g, '-');
  const workerId = `worker-${reqId}`;
  // PTY id qualified by hive: two hives may each run a `worker-<reqId>`.
  const workerPtyId = ptyIdFor(rt.key, workerId);
  if (rt.liveWorkers.has(workerId)) { fail(`worker "${workerId}" already running`); return; }

  // Worker request files are hand/LLM-authored, so `~/…` shows up here too — expand
  // before the existence check (Node reads `~` literally).
  const cwd = typeof raw.cwd === 'string' && raw.cwd.trim() ? expandTilde(raw.cwd) : '';
  if (!cwd || !existsSync(cwd)) { fail(`"cwd" missing or not found (${cwd || 'unset'})`); return; }

  // Request line → executable + argv (auto-mode inheritance, tokenization,
  // model-flag dedupe). Pure and unit-tested — see workerLaunch.ts for why this
  // translation earned a test.
  const cfgSpawn = readConfig();
  const launch = buildWorkerLaunch({
    requestCommand: raw.command,
    requestProvider: raw.provider,
    requestModel: raw.model,
    defaultCommand: cfgSpawn.defaultCommand,
    autoMode: !!cfgSpawn.autoMode
  });
  const bin = launch.bin;
  // Validate the executable name on the spawn path. A spawn-request file is
  // untrusted input (authored by the orchestrator, reachable by anything that can
  // write HIVE_ROOT/spawn-requests), so the bin must be a plain command token or
  // an absolute path — never a string a downstream shell `which`/`where` could
  // reinterpret. Rejected here, before any resolution; the resolver guards behind
  // it validate the same thing in depth.
  if (!isSafeCommandName(bin) && !isAbsolute(bin)) {
    fail(`refusing spawn: engine command "${bin}" is not a plain command name or an absolute path`);
    return;
  }
  // Missing-CLI → FAIL FAST. A headless worker has no human to watch an installer,
  // so we never run the cc49e1e install banner here — we reject and tell god.
  if (!ptyManager.isCommandAvailable(bin)) { fail(`engine CLI "${bin}" is not installed`); return; }

  const isolate = raw.isolate !== false; // default true
  // Base branch the worktree will be cut from (for the ahead-of-base safety check).
  let baseBranch = 'main';
  try { const br = await getBranch(cwd); if ('current' in br && br.current) baseBranch = br.current; } catch { /* keep default */ }

  const meta: AgentMeta = {
    id: workerId,
    name: typeof raw.name === 'string' && raw.name.trim() ? raw.name.trim() : `Worker ${reqId.slice(0, 12)}`,
    provider: raw.provider,
    role: 'worker',
    cwd
  };
  // Phase 2: grant this worker a broker capability over the currently-enabled
  // integrations and inject the broker URL + a per-worker capability TOKEN (a handle,
  // never a secret) into its env, so it can reach registered REST integrations through
  // the loopback secret broker without ever seeing a credential. Only when the broker
  // is up; the grant is revoked in teardownPty (and below if the spawn fails).
  const brokerEnv: Record<string, string> = {};
  if (integrationBroker.running()) {
    const token = integrationBroker.grant(workerPtyId, integrations.enabledIds());
    brokerEnv.EB_BROKER_URL = integrationBroker.url();
    brokerEnv.EB_BROKER_TOKEN = token;
  }
  const spawnOpts: AgentSpawnOptions = {
    id: workerPtyId, cwd, command: bin, cols: 120, rows: 32,
    args: launch.args,
    hive: meta, isolate, provider: raw.provider, env: brokerEnv
  };

  // Owned by the floor of THIS hive whose repo holds the worker's cwd (else its
  // first floor), never the focused window of another hive. The same floor
  // gets the card below.
  const workerOwner = workerOwnerFloor(rt, cwd);
  let res: { ok: boolean; error?: string; cwd?: string; worktreePath?: string };
  try {
    res = await spawnAgentCore(spawnOpts, workerOwner, rt);
  } catch (e) {
    res = { ok: false, error: String(e) };
  }
  if (!res.ok) { integrationBroker.revoke(workerPtyId); fail(`spawn failed — ${res.error ?? 'unknown error'}`); return; }

  // A god-hired worker is a MAIN-initiated spawn, so the renderer would never
  // card it on its own (same reason as the voice-spawn broadcast): without this
  // the worker is invisible on the floor, never enters the roster, and after a
  // restart nothing offers to restore it. The card rides the normal agent
  // lifecycle from here — teardownPty broadcasts the matching archive. A card
  // RESTORED after an app quit revives through the renderer's normal spawn path
  // and never re-enters liveWorkers: ephemerality is a property of the hiring,
  // not of the card, so a restored worker is a regular agent (no reaping).
  try {
    // Only the owning floor cards it (and persists it in its roster): the
    // other floors of the hive do not run its terminal.
    if (workerOwner && !workerOwner.isDestroyed()) workerOwner.send('hive:agentSpawned', {
      id: workerId,
      ptyId: workerPtyId,
      name: meta.name,
      provider: raw.provider ?? 'claude',
      cwd: res.cwd ?? res.worktreePath ?? cwd,
      command: launch.command,
      role: meta.role,
      worktreePath: res.worktreePath,
      character: typeof raw.character === 'string' ? raw.character : undefined,
      accent: typeof raw.accent === 'string' ? raw.accent : undefined,
      // A god-hired worker: a scope switch leaves it on the floor.
      ephemeral: true
    });
  } catch { /* window torn down */ }

  // Register for done-scan / idle-reap / safe teardown (keyed by workerId; the PTY id is rec.ptyId).
  rt.liveWorkers.set(workerId, { workerId, ptyId: workerPtyId, reqId, name: meta.name, baseBranch, spawnedAt: Date.now() });

  // Dispatch the objective via the standard inbox path (zero new transport),
  // with an autonomy preamble. `from: god` so the worker treats it as a god
  // dispatch per its protocol.
  try {
    const prefix = '[AUTONOMOUS WORKER TASK — no interactive human is watching. Work autonomously; do not ask interactive questions.] The task starts now: ';
    const suffix = `\n\n[CAPABILITIES] Before you start, consult your capability catalog — run the \`/capabilities\` skill (or read \`$AGENT_DIR/.claude/skills/capabilities/SKILL.md\`). It lists your temporal date-range skills (\`/today\`, \`/last30Days\`, \`/lastQuarter\`, …) and the integrations available to you (reached via the loopback broker) and how to call each. For any time-scoped work, resolve the dates with those skills instead of computing them by hand.\n\n[WORKER COMPLETION] When finished, signal done by sending ONE outbox message to god with "act":"done" and a short result summary — that releases this ephemeral worker (terminal closed; your branch is handed to god). Do NOT push to any remote; god is the sole integrator.`;
    rt.hive.send({ to: workerId, conversation: `worker-${reqId}`, act: 'request', subject: meta.name, body: `${prefix}${objective}${suffix}` }, 'god');
  } catch (e) {
    console.error('[worker] dispatch send failed:', e);
  }

  console.log(`[worker] spawned ${workerId} (cwd=${cwd}, base=${baseBranch})`);
  archiveRequest(rt, filePath, '.done');
}

/** Total tokens (input+output+cache) a worker has burned so far, from the usage
 *  provider — 0 when unknown. Mirrors the breaker's `tokensOf`. Used only by the
 *  (default-off) per-worker token cap. */
function workerTokensUsed(rt: HarnessRuntime, workerId: string): number {
  // Only a worker of this hive, read under this hive's telemetry key.
  if (!rt.liveWorkers.has(workerId)) return 0;
  const s = usageProvider.getAgentUsage(workerId, rt.key);
  return s ? s.input + s.output + s.cacheRead + s.cacheCreation : 0;
}

/** Throttle for the GC sweep — git checks are cheap but pointless every 1.5s tick. */
const GC_SWEEP_MS = 60_000;

/** Reclaim preserved worker worktrees (+ their scratch dirs) whose work is now
 *  integrated, or whose worktree was already removed by hand. Fail-safe: a worktree
 *  is removed ONLY when `worktreeIsGcSafe` proves it clean AND integrated; any doubt
 *  KEEPS it (never discards un-integrated work — god is the sole integrator). Runs
 *  inside the worker tick, throttled to GC_SWEEP_MS, and is a no-op when nothing is
 *  preserved (the common case → zero cost). */
async function gcPreservedWorktrees(rt: HarnessRuntime): Promise<void> {
  const st = workerWatchOf(rt);
  if (st.gcSweepRunning || rt.preservedWorktrees.size === 0) return;
  st.gcSweepRunning = true;
  try {
    for (const [key, e] of [...rt.preservedWorktrees]) {
      // A worker id that is live again (reqId reuse) → never GC its worktree or
      // scratch out from under the new run; leave the stale entry for a later sweep.
      if (rt.liveWorkers.has(e.workerId)) continue;
      // (a) Worktree already gone (removed at clean teardown, or god removed it by
      //     hand per the preserve note) → just reclaim the scratch dir + drop tracking.
      if (!existsSync(e.wtPath)) {
        removeWorkerScratch(rt, e.workerId);
        rt.preservedWorktrees.delete(key);
        console.log(`[worker gc] ${e.workerId}: worktree already gone — reclaimed scratch`);
        continue;
      }
      // (b) Still on disk → reclaim ONLY when provably integrated + clean.
      const deps = await unlinkWorktreeDeps(e.origCwd, e.wtPath, e.subdir);
      if (!deps.ok) { console.error('[worker gc] dependency unlink failed (keeping):', deps.error); continue; }
      let safe: { gc: boolean; detail: string };
      try { safe = await worktreeIsGcSafe(e.wtPath, e.baseBranch); }
      catch (err) { console.error('[worker gc] gc-safe check threw (keeping):', err); continue; }
      if (!safe.gc) continue; // keep — fail-safe
      const r = await removeWorktree(e.origCwd, e.wtPath);
      if (!r.ok) { console.error(`[worker gc] removeWorktree failed (keeping ${e.workerId}):`, r.error); continue; }
      removeWorkerScratch(rt, e.workerId);
      rt.preservedWorktrees.delete(key);
      console.log(`[worker gc] reclaimed ${e.workerId} (${safe.detail})`);
      informGod(rt,
        `[worker worktree reclaimed] ${e.workerId}`,
        `The preserved worktree for ${e.workerId} is now integrated (${safe.detail}), so it and its scratch dir were garbage-collected.\nWorktree: ${e.wtPath}`
      );
    }
  } finally {
    st.gcSweepRunning = false;
  }
}

/** One controller tick: (1) finish/reap live workers (frees slots), then (2) pull
 *  new requests up to the concurrency cap. Order matters so a freed slot is reused
 *  the same tick. */
async function ephemeralWorkerTick(rt: HarnessRuntime): Promise<void> {
  const st = workerWatchOf(rt);
  if (st.tickRunning) return;
  st.tickRunning = true;
  try {
    const cfg = readConfig();
    // Global setting, applied PER HIVE: counted against this hive's workers.
    const maxWorkers = Math.max(1, cfg.maxConcurrentWorkers ?? 4);
    const idleTimeoutMs = Math.max(1, cfg.workerIdleTimeoutMinutes ?? 20) * 60_000;

    // (1) Finish or reap. Each release calls teardownPty EXPLICITLY after the
    //     kill, like every other kill site: ptyManager.kill() deletes the session
    //     synchronously, so when node-pty's async onExit later fires it fails the
    //     session-identity guard and the global exit handler (→ teardownPty)
    //     never runs. Relying on onExit here left released workers un-torn-down:
    //     no hive archive, no hive:agentArchived, frozen floor cards, and god
    //     kept mailing dead agents (seen live 2026-08-16 with worker-business/
    //     worker-qa/worker-bizreview). A double teardown is a harmless no-op.
    for (const [workerId, rec] of [...rt.liveWorkers]) {
      if (rec.releasing) continue;
      const doneAt = workerDoneAt(rt, workerId, rec.spawnedAt);
      if (doneAt !== null) {
        // Success: the worker already replied in-thread; just release it.
        rec.releasing = true;
        console.log(`[worker] ${workerId} signaled done — releasing`);
        // Its mailbox is finished with too. Workers seldom file their own work
        // order before signaling done, and the id is reused on every re-hire of
        // the same name, so anything left unread here would greet the next
        // incarnation as "pending" work (seen live 2026-09-07: 13 of 30 worker
        // inboxes carried finished orders; a re-hired worker spent its first
        // turns re-triaging yesterday's, and the watchdog read it as mail
        // unanswered for 21h). Only the DONE path settles — an idle/token-cap
        // reap never signaled completion, so its unread mail stays pending —
        // and only mail from BEFORE the done signal: a follow-up that crossed
        // the worker's done is still nobody's, so it stays pending. God hears
        // which requests/queries were filed unread, so none vanishes silently.
        const settled = rt.hive.settleInbox(workerId, doneAt);
        if (settled.moved > 0) console.log(`[worker] ${workerId}: filed ${settled.moved} unread inbox message(s) under inbox/.done`);
        if (settled.kept > 0) console.log(`[worker] ${workerId}: left ${settled.kept} message(s) that arrived after its done signal pending`);
        // The worker's own work order is dispatched in conversation
        // `worker-<reqId>` (processSpawnRequest) and is exactly what it just
        // completed: reporting it "filed unread" on every release would cost
        // god a turn each time for nothing. Only OTHER requests/queries count.
        // Subjects are agent-written: keep each on its own line.
        const unanswered = settled.unanswered.filter((m) => m.conversation !== `worker-${rec.reqId}`);
        if (unanswered.length > 0) {
          const oneLine = (s: string): string => s.replace(/[\r\n]+/g, ' ');
          const lines = unanswered.map((m) => `- ${m.act} ${oneLine(m.id)} from ${oneLine(m.from)}: "${oneLine(m.subject)}"`);
          informGod(rt,
            `[worker released — mail filed unread] ${workerId}`,
            `Worker ${workerId} signaled done and was released. These messages were still unread in its inbox and were filed under inbox/.done without an answer:\n`
            + lines.join('\n')
            + `\nIf one of them is not the order it just completed, nobody is working on it — resend it to another agent or re-hire the worker.`
          );
        }
        ptyManager.kill(rec.ptyId);
        teardownPty(rt, rec.ptyId);
        continue;
      }
      const idleMs = ptyManager.idleFor(rec.ptyId);
      if (idleMs === undefined) continue; // PTY already gone; teardownPty cleans up
      if (idleMs > idleTimeoutMs) {
        rec.releasing = true;
        console.warn(`[worker] reaping idle ${workerId} (${Math.round(idleMs / 60000)}min idle)`);
        informGod(rt,
          `[worker reaped — idle] ${workerId}`,
          `Worker ${workerId} produced no output for ${Math.round(idleMs / 60000)} min (> the ${Math.round(idleTimeoutMs / 60000)} min cap) and never signaled done, so it was reaped. Any committed work on its branch is preserved for you.`
        );
        ptyManager.kill(rec.ptyId);
        teardownPty(rt, rec.ptyId);
      }
    }

    // (2) Process new requests, honoring the concurrency cap (backpressure: leave
    //     the rest in the queue for a later tick).
    //
    //     Gated on config.orchestratorMaySpawn (default OFF): letting the
    //     orchestrator spin up agents unprompted is a SPEND decision, so the
    //     operator opts in. The gate sits HERE, on intake, and not on the watcher
    //     itself, because step (1) above owns the lifecycle of workers that are
    //     already running — reaping, teardown, the failure notice — and
    //     turning the toggle off mid-flight must not strand them.
    //
    //     Declining also means declining to CONSUME. A request dropped in while
    //     this is off stays in the queue and runs when it is turned on, rather
    //     than being eaten and failed for a reason god never asked about.
    const dir = readConfig().orchestratorMaySpawn ? spawnRequestsDir(rt) : null;
    if (dir && existsSync(dir)) {
      let files: string[] = [];
      try { files = readdirSync(dir).filter(f => f.endsWith('.json')).sort(); } catch { /* dir vanished */ }
      for (const f of files) {
        if (rt.liveWorkers.size >= maxWorkers) break;
        await processSpawnRequest(rt, join(dir, f));
      }
    }

    // (3) GC preserved worktrees whose work has since integrated. Throttled to
    //     GC_SWEEP_MS and a no-op when nothing is preserved (the common case).
    const now = Date.now();
    if (rt.preservedWorktrees.size > 0 && now - st.lastGcSweepAt >= GC_SWEEP_MS) {
      st.lastGcSweepAt = now;
      await gcPreservedWorktrees(rt);
    }
  } catch (e) {
    console.error('[worker] tick error:', e);
  } finally {
    st.tickRunning = false;
  }
}

/** Poll this hive's spawn-requests queue. The timer belongs to the runtime:
 *  its stop() clears it. */
function startWorkerWatcher(rt: HarnessRuntime): void {
  if (!rt.hive.enabled()) return;
  const dir = spawnRequestsDir(rt);
  if (dir) { try { mkdirSync(dir, { recursive: true }); } catch { /* noop */ } }
  rt.addTimer(setInterval(() => { void ephemeralWorkerTick(rt); }, WORKER_TICK_MS));
}

/** Snapshot of one live ephemeral worker for the renderer Workers tab. */
interface WorkerSnapshot {
  workerId: string;
  reqId: string;
  name: string;
  baseBranch: string;
  spawnedAt: number;
  ageMs: number;
  idleMs: number | null;        // null = PTY already gone
  tokensUsed: number;
  releasing: boolean;
  status: 'releasing' | 'working';
}
/** Snapshot of a preserved-but-not-yet-GC'd worktree for the tab. */
interface PreservedSnapshot {
  workerId: string;
  wtPath: string;
  baseBranch: string;
  preservedAt: number;
}

/** List live ephemeral workers (+ preserved worktrees awaiting GC) for the tab. */
ipcMain.handle('workers:list', async (evt): Promise<{ live: WorkerSnapshot[]; preserved: PreservedSnapshot[]; maxWorkers: number }> => {
  const cfg = readConfig();
  const rt = await runtimeForSenderReady(evt.sender);
  const now = Date.now();
  const live: WorkerSnapshot[] = rt ? [...rt.liveWorkers.values()].map((rec) => {
    const idle = ptyManager.idleFor(rec.ptyId);
    return {
      workerId: rec.workerId,
      reqId: rec.reqId,
      name: rec.name ?? rec.workerId,
      baseBranch: rec.baseBranch,
      spawnedAt: rec.spawnedAt,
      ageMs: Math.max(0, now - rec.spawnedAt),
      idleMs: idle === undefined ? null : idle,
      tokensUsed: workerTokensUsed(rt, rec.workerId),
      releasing: !!rec.releasing,
      status: rec.releasing ? 'releasing' : 'working'
    };
  }) : [];
  const preserved: PreservedSnapshot[] = rt ? [...rt.preservedWorktrees.values()].map((e) => ({
    workerId: e.workerId, wtPath: e.wtPath, baseBranch: e.baseBranch, preservedAt: e.preservedAt
  })) : [];
  return { live, preserved, maxWorkers: Math.max(1, cfg.maxConcurrentWorkers ?? 4) };
});

/** Manually stop a live ephemeral worker. Mirrors the done-release path: mark
 *  releasing, then kill + teardownPty runs the SAFETY-GATED worktree teardown
 *  (committed work is preserved, never force-discarded). Idempotent. teardownPty
 *  is called explicitly (D10) rather than left to the PTY's natural exit: kill()
 *  frees the manager's id slot synchronously, so by the time the process's real
 *  exit arrives the exit-handler's stale-id guard already misreads it as a
 *  reclaimed id and skips teardown — the worker would stay "live" in registry.json
 *  and fleet.json forever after this call. */
ipcMain.handle('workers:stop', async (evt, workerId: string): Promise<{ ok: boolean; error?: string }> => {
  if (typeof workerId !== 'string' || !workerId) return { ok: false, error: 'invalid worker id' };
  const rt = await runtimeForSenderReady(evt.sender);
  if (!rt) return { ok: false, error: 'no hive' };
  const rec = rt.liveWorkers.get(workerId);
  if (!rec) return { ok: false, error: 'no such live worker' };
  if (rec.releasing) return { ok: true }; // already stopping
  rec.releasing = true;
  console.log(`[worker] manual stop requested for ${workerId}`);
  try { ptyManager.kill(rec.ptyId); } catch (e) { return { ok: false, error: String(e) }; }
  teardownPty(rt, rec.ptyId);
  return { ok: true };
});

/** App-global services, started once the first hive starts (a fresh install
 *  with no harnessHome runs none of them, as before): the integration broker,
 *  the telemetry collector, and the mission / context-trigger schedulers
 *  (which iterate over the running hives when they fire). The per-hive part of
 *  the old bootstrap lives in HarnessRuntime.start() and armRuntime(). */
let appServicesStarted = false;
function ensureAppServices(): void {
  if (appServicesStarted) return;
  appServicesStarted = true;
  // Phase 2: the loopback secret broker. Bind it BEFORE workers spawn so each spawn can
  // be granted a capability token + the broker URL in its env. Loopback-only, idempotent.
  void integrationBroker.start().then((r) => {
    if (r.ok) console.log('[broker] integration broker listening on', integrationBroker.url());
    else console.error('[broker] failed to start:', r.error);
  });
  try {
    ensureDefaultMissions(); // one-time: seed the built-in hourly ops standup
    syncMissions(); // arm recurring auto-dispatch missions
    syncContextTriggers(); // …and the context trigger's own compact/clear cadences
  } catch (e) { console.error('[scheduler] arm:', e); }
  // Bind the telemetry collector BEFORE the renderer spawns any agent, then point
  // every hive at it so each subsequent spawn is instrumented (a runtime started
  // later reads otlpEndpoint in its start()). Best-effort — a bind failure just
  // leaves telemetry off (transcript reconciler stays). No breaker.start(): the
  // breaker is POLICY-only, ticked by the breaker beat.
  void telemetry.start().then((r) => {
    if (r.ok && r.endpoint) {
      otlpEndpoint = r.endpoint;
      for (const rt of harnesses.all()) rt.hive.setOtelEndpoint(r.endpoint);
      console.log('[telemetry] collector listening', r.endpoint);
    } else console.error('[telemetry] collector failed to start:', r.error);
  });
}

/** Cadence of the worker inbox-wake watchdog (#151). Well under the renderer's
 *  own nudge cooldown so a throttled window is caught within ~15s of a stall. */
const WORKER_WAKE_POLL_MS = 15_000;
/** How often the beat verifies the hook socket is bound AND still ours (#277). */
const HOOK_HEALTH_MS = 15_000;

/** Type the renderer's guarded nudge into one worker's PTY — text first, Enter a
 *  tick later (the exact submitToPty pattern: a single-chunk write would land the
 *  "\r" inside the input box and never submit). Best-effort + never throws. */
function nudgeWorker(rt: HarnessRuntime, ptyId: string, ids: string[] = []): void {
  // The PTY must still belong to this hive (a respawn may have reused the id).
  if (ptyHive.get(ptyId) !== rt.home) return;
  // Same text the renderer queues (#187's inboxNudgeText), so the two wake paths
  // produce byte-identical nudges: the queue's one-pending rule recognises either
  // via isInboxNudge, and a watchdog nudge names its ids so the agent can still
  // tell "I filed this last turn" from "woken for nothing".
  const wrote = ptyManager.write(ptyId, inboxNudgeText(ids));
  if (!wrote.ok) { console.warn(`[worker-wake] write failed for ${ptyId}: ${wrote.error}`); return; }
  setTimeout(() => {
    try {
      const submitted = ptyManager.write(ptyId, '\r');
      if (!submitted.ok) console.warn(`[worker-wake] submit failed for ${ptyId}: ${submitted.error}`);
    } catch (e) { console.error('[worker-wake] submit threw:', e); }
  }, 140);
}

/** Main-process inbox-wake beat (issue #151, fix A): the renderer's idle nudge
 *  (useHive.ts) is the only path that wakes a worker parked on an undrained
 *  inbox — and it lives on a setInterval in the renderer, which a throttled or
 *  occluded window stops honoring. This beat is the renderer-INDEPENDENT fallback:
 *  it gathers live-worker facts (PTY quiescence, inbox depth, control flags) and
 *  lets WorkerWakeWatchdog.decide apply the exact renderer guards (idle-only,
 *  post-boot-grace, not paused/halted, no pending HITL, cooldown), then types the
 *  same nudge the renderer would have. God is never a candidate (its heartbeat
 *  path already re-engages it). */
function runWorkerWakeBeat(rt: HarnessRuntime): void {
  if (!rt.hive.enabled()) return;
  const reg = rt.hive.registry();
  if (!reg?.agents || !reg.godId) return;
  const now = Date.now();
  const facts: WorkerWakeFacts[] = [];
  for (const [agentId, a] of Object.entries(reg.agents)) {
    if (agentId === reg.godId || a?.archived) continue;
    const ptyId = ptyForAgent(rt, agentId);
    if (!ptyId) continue;
    const snap = rt.control.snapshot(agentId);
    const mail = rt.hive.inbox(agentId);
    // Oldest pending message: the stall rule measures how long the worker has
    // ignored its mail, and telemetry says whether it has done ANY turn since.
    let oldestMailAt = 0;
    for (const m of mail) {
      const t = Date.parse(m.created_at ?? '');
      if (Number.isFinite(t) && (oldestMailAt === 0 || t < oldestMailAt)) oldestMailAt = t;
    }
    // One telemetry read per worker per beat: with no live OTel the collector
    // falls back to the transcript (registry + transcript directory reads).
    const usage = telemetry.getAgentUsage(agentId, rt.key);
    facts.push({
      agentId,
      isGod: agentId === reg.godId,
      ptyId,
      lastOutputAt: ptyManager.lastOutputAt(ptyId) ?? 0,
      inboxIds: mail.map((message) => message.id).filter(Boolean),
      autoDeliveryPaused: snap.autoDeliveryPaused,
      paused: snap.paused,
      halted: snap.halted,
      // A turn the CLI demonstrably took: a tool span, or a usage sample WITH
      // tokens. The zero-token sample stamped at session start is not one —
      // but it does prove the CLI exports telemetry (Claude Code only), which
      // is what lets the stall rule read "no turn" as evidence. Other engines
      // show their turns through hook events, which the watchdog hears itself.
      lastActivityAt: activityEvidenceAt({ usage, spans: telemetry.getSpans(agentId, rt.key) }),
      hasTelemetry: usage !== null,
      oldestMailAt
    });
  }
  const nudged = new Set(rt.workerWake.decide(facts, now));
  for (const agentId of nudged) {
    const ptyId = ptyForAgent(rt, agentId);
    if (!ptyId) continue;
    // Re-read at delivery time, not from the facts snapshot: the agent may have
    // drained the mail during the beat, and a nudge naming ids it already filed
    // is the exact staleness #187 exists to stop.
    const ids = rt.hive.inbox(agentId).map((m) => m.id).filter(Boolean);
    if (!ids.length) { console.log(`[worker-wake] ${agentId} drained before delivery, skipping`); continue; }
    console.log(`[worker-wake] nudging ${agentId} on ${ptyId} (${ids.length} pending)`);
    nudgeWorker(rt, ptyId, ids);
  }
  // A worker sitting on old mail without a nudge is the failure this watchdog
  // exists for — say WHY it is being held, once per cooldown, so the log can
  // never again read "nothing happened" while a worker starves on its inbox.
  for (const f of facts) {
    if (nudged.has(f.agentId) || f.inboxIds.length === 0) continue;
    const mailAge = f.oldestMailAt && f.oldestMailAt > 0 ? now - f.oldestMailAt : 0;
    if (mailAge < WORKER_WAKE_REPORT_MS) continue;
    if (!rt.workerWake.shouldReportHold(f.agentId, now)) continue;
    const hold = rt.workerWake.explain(f, now);
    const quiet = f.lastOutputAt > 0 ? `${Math.round((now - f.lastOutputAt) / 1000)}s` : 'never';
    const activeAt = Math.max(f.lastActivityAt ?? 0, rt.workerWake.turnHookAt(f.agentId));
    const active = activeAt > 0 ? `${Math.round((now - activeAt) / 1000)}s ago` : 'never';
    console.warn(`[worker-wake] holding ${f.agentId}: ${hold} (mail pending ${Math.round(mailAge / 1000)}s, pty quiet ${quiet}, last activity ${active})`);
  }
}

/** A runtime's always-on beat handles, kept so a re-arm can clear them. */
interface RuntimeBeats { fleet: NodeJS.Timeout; breaker: NodeJS.Timeout; wake: NodeJS.Timeout; hooks: NodeJS.Timeout }
const runtimeBeats = new WeakMap<HarnessRuntime, RuntimeBeats>();

/** (Re)arm one hive's always-on beats (decoupled from the optional heartbeat):
 *  the live fleet snapshot the orchestrator reads (~8s), the breaker/cost-ledger beat
 *  (~30s), the worker inbox-wake watchdog and the hook-socket health check.
 *  Registered on the runtime (its stop() clears them) and clear-then-set, so a
 *  powerMonitor resume can't stack duplicates — these are setInterval handles
 *  that freeze during true system sleep and must be re-armed on wake. */
function armRuntimeBeats(rt: HarnessRuntime): void {
  const prev = runtimeBeats.get(rt);
  if (prev) for (const t of Object.values(prev)) rt.clearTimer(t);
  writeFleetSnapshot(rt);
  const beats: RuntimeBeats = {
    fleet: setInterval(() => writeFleetSnapshot(rt), 8_000),
    breaker: setInterval(() => { try { runBreakerBeat(rt, 300_000); } catch (e) { console.error('[breaker beat]', e); } }, 30_000),
    wake: setInterval(() => { try { runWorkerWakeBeat(rt); } catch (e) { console.error('[worker-wake beat]', e); } }, WORKER_WAKE_POLL_MS),
    // The hook socket is the whole control plane; a session where it is silently
    // unbound looks exactly like "no workers have spawned yet" (#277). Verify it
    // — bound, and the path still ours — and re-bind when it is not.
    hooks: setInterval(() => { rt.hookServer.ensureListening().catch((e) => console.error('[hooks beat]', e)); }, HOOK_HEALTH_MS)
  };
  runtimeBeats.set(rt, beats);
  for (const t of Object.values(beats)) rt.addTimer(t);
  runWorkerWakeBeat(rt); // catch-up on arm — power-resume re-arms and drains the backlog
}

/** Wall-clock instant we last observed the machine suspend or lock, so a resume
 *  can report how long we were out. Best-effort context for the renderer follow-on
 *  (auto-revive); null until the first suspend/lock of the session. */
let lastSuspendAt: number | null = null;
/** Single pending post-resume PTY health check, so overlapping resume+unlock
 *  events collapse to ONE check (the latest) instead of stacking. */
let resumeHealthTimer: NodeJS.Timeout | null = null;

/** After the machine wakes, probe each live PTY for liveness and surface any that
 *  didn't survive. macOS can wedge a child `claude` process/socket across a long
 *  sleep while node-pty still holds the fd (its exit event never fired) — so a
 *  dead PTY can linger in our list. `process.kill(pid, 0)` is a pure existence
 *  probe (signal 0 never touches the process); ESRCH means the process is gone.
 *  We only LOG + NOTIFY here (no auto-kill/respawn — true revive is renderer-owned
 *  via pty:spawn) and emit `power:resume` as the integration point for the
 *  follow-on renderer auto-revive card. */
function healthCheckPtys(rt: HarnessRuntime, reason: string, awayMs: number | null): void {
  // This hive's terminals only; its floors get its own dead list.
  const ptys = ptyManager.list().filter((p) => ptyHive.get(p.id) === rt.home);
  const dead: string[] = [];
  for (const p of ptys) {
    if (typeof p.pid === 'number' && p.pid > 0) {
      try { process.kill(p.pid, 0); }   // liveness probe only — never kills
      catch { dead.push(p.id); }        // ESRCH: process gone but PTY still registered
    }
  }
  const away = awayMs != null ? ` (away ~${Math.round(awayMs / 1000)}s)` : '';
  if (dead.length) {
    console.warn(`[power] ${reason}${away} (${rt.key}): ${dead.length}/${ptys.length} PTY(s) look wedged (process gone):`, dead.join(', '));
    breakerToast('Agents need a restart', `${dead.length} agent terminal(s) didn't survive sleep — re-open them to resume.`);
  } else {
    console.log(`[power] ${reason}${away} (${rt.key}): ${ptys.length} PTY(s) healthy`);
  }
  // Single integration point for the (separate) renderer auto-revive card: it can
  // listen for 'power:resume' and respawn the `dead` PTYs with --resume. ONE
  // window per hive (two floors reviving the shared god would race): the
  // focused window when it belongs to this hive, else the hive's first floor.
  const focused = liveWebContents();
  const sinks = floorSinks(rt.home);
  const target = focused && sinks.includes(focused) ? focused : sinks[0];
  try { target?.send('power:resume', { reason, awayMs, dead, total: ptys.length }); } catch { /* window gone */ }
}

/** Re-arm everything that runs on a frozen libuv timer after the machine slept,
 *  and surface any PTY that didn't survive. macOS pauses setTimeout/setInterval
 *  during true system sleep (the monotonic clock halts) — on wake they resume
 *  where they paused, shifted by the whole sleep, so missions due during sleep
 *  never fired and never replay. We rebuild the scheduler (syncMissions reuses its
 *  remaining=max(0,…) semantics → each overdue mission fires exactly ONCE then
 *  re-settles, never N replays), re-arm the always-on beats, re-evaluate the
 *  power blocker, then — after a short grace for PTYs to wake their pipes —
 *  health-check the terminals. Idempotent: overlapping resume+unlock events
 *  collapse safely (clear-then-arm everywhere; at most one catch-up fire). */
function onSystemResume(reason: string): void {
  console.log(`[power] ${reason} — re-arming scheduler, beats, router, keep-awake`);
  try { syncMissions(); } catch (e) { console.error('[power] syncMissions on resume', e); }
  // Same freeze, same catch-up: the context timers honour elapsed-time-since-last-
  // run, so a compact/clear that came due while the machine slept fires ONCE here
  // rather than being lost or replayed N times.
  try { syncContextTriggers(); } catch (e) { console.error('[power] syncContextTriggers on resume', e); }
  for (const rt of harnesses.all()) {
    try { armRuntimeBeats(rt); } catch (e) { console.error('[power] armRuntimeBeats on resume', e); }
  }
  // The hive message router (outbox→inbox drain) is a setInterval that freezes
  // during true system sleep exactly like the beats above — but it was the one
  // always-on timer never re-armed on wake. Symptom: after a long sleep the
  // scheduler→god path recovered (it injects straight into god's inbox), while
  // every agent's outbox silently stopped draining, so god→worker and
  // worker↔worker mail piled up undelivered. Re-arm the poll loop (clear-then-set,
  // idempotent) and immediately drain the backlog that accrued while we were out
  // instead of waiting for the first post-wake tick. The renderer's idle inbox-wake
  // nudge (useHive.ts) then wakes each parked recipient once its mail lands.
  for (const rt of harnesses.all()) {
    try {
      rt.hive.stopRouter();
      rt.hive.startRouter();
      const drained = rt.hive.routeOnce();
      if (drained > 0) console.log(`[power] ${reason} — flushed ${drained} queued hive message(s) (${rt.key})`);
    } catch (e) { console.error('[power] router re-arm on resume', e); }
  }
  try { syncKeepAwake(); } catch (e) { console.error('[power] syncKeepAwake on resume', e); }
  const awayMs = lastSuspendAt != null ? Date.now() - lastSuspendAt : null;
  // Give PTYs a beat to resume their pipes before judging them wedged; reset any
  // pending check so a resume quickly followed by unlock runs the probe just once.
  if (resumeHealthTimer) clearTimeout(resumeHealthTimer);
  resumeHealthTimer = setTimeout(() => {
    resumeHealthTimer = null;
    for (const rt of harnesses.all()) healthCheckPtys(rt, reason, awayMs);
  }, 15_000);
}

/** Boot-time, once, before any runtime starts: the per-agent stores that were
 *  keyed by bare agent id (paused auto-delivery, command history) are attributed
 *  to the one hive they could have belonged to, `config.harnessHome`. No
 *  configured home → nothing to attribute to, data untouched. Idempotent. */
function migrateAgentKeyedStores(): void {
  const home = readConfig().harnessHome;
  if (!home) return;
  const legacyKey = harnessKey(home);
  try {
    const paused = readConfig().autoDeliveryPausedAgents;
    if (paused?.length) {
      const migrated = migratePausedAgents(paused, legacyKey);
      if (migrated.length !== paused.length || migrated.some((e, i) => e !== paused[i])) writeConfig({ autoDeliveryPausedAgents: migrated });
    }
  } catch (e) { console.error('[migrate] autoDeliveryPausedAgents:', e); }
  try { persist.migrateCommandHistoryHarness(legacyKey); } catch (e) { console.error('[migrate] command_history:', e); }
}

app.whenReady().then(async () => {
  // A cold-start deep link (Windows/Linux) rides in on OUR argv.
  const startupHireLink = process.argv.find((a) => a.startsWith('ereboard://'));
  if (startupHireLink) void handleHireLink(startupHireLink);

  // Open the durable store first — createFloor() reads the saved window bounds.
  // Guarded: a DB failure (e.g. a bad native build) must degrade to defaults,
  // never block app startup.
  try { persist.open(); } catch (e) { console.error('[db] open failed:', e); }
  migrateAgentKeyedStores();
  // Each hive starts with the first window bound to one of its repos — see
  // createFloor / attachFloor.
  // Survive sleep/lock. macOS freezes libuv timers during true system sleep, so a
  // locked/idle/slept Mac stops firing schedules and can wedge PTYs. On wake we
  // re-arm the scheduler (catching up missed missions ONCE) + beats + keep-awake,
  // then health-check terminals. App-lifetime listeners — powerMonitor outlives
  // every window, so there is nothing to tear down on quit.
  powerMonitor.on('resume', () => onSystemResume('resume'));
  powerMonitor.on('unlock-screen', () => onSystemResume('unlock-screen'));
  powerMonitor.on('suspend', () => { lastSuspendAt = Date.now(); console.log('[power] suspend — system sleeping'); });
  powerMonitor.on('lock-screen', () => { lastSuspendAt = Date.now(); console.log('[power] lock-screen'); });
  // The app menu; multi-window floors (opt-in) add New Tab / New Window /
  // Close Tab. Never Electron's default menu (its View roles are broken on a
  // BaseWindow host).
  installAppMenu(readConfig().multiWindow === true);
  // One-time split of the legacy shared roster.json into per-repo rosters, done
  // BEFORE any window reads its roster. Never blocks startup.
  await migrateLegacyRosterOfHome();
  // Reopen the floors that were open at the last quit (folders that still
  // exist), grouped in their windows as tabs (kv `floor.layout`; openFloors left
  // out of it open in windows of their own), each in its own hive (createFloor
  // attaches it to its repo's hive). None → one unbound primary window, which
  // shows the repo picker and runs no hive.
  let plan: FloorLayout = { windows: [], primary: null };
  try {
    let saved: unknown = null;
    try { saved = persist.getKv(FLOOR_LAYOUT_KEY); } catch { saved = null; }
    const cfg = readConfig();
    plan = planRestore(saved, cfg.openFloors ?? [], existsSync);
  }
  catch (e) { console.error('[floors] read openFloors:', e); }
  if (plan.windows.length === 0) createFloor({});
  else restoreLayout(plan);
  persistOpenFloors();
  scheduleAutoPurge();
  app.on('activate', () => {
    if (BaseWindow.getAllWindows().length === 0) createFloor({});
  });
});

// before-quit covers Cmd-Q / dock-quit; the per-window close handler covers
// the red close button. Both routes hit the same warning UX.
app.on('before-quit', (e) => {
  if (allowQuit) { appQuitting = true; return; }
  const count = ptyManager.list().length;
  if (count === 0) { appQuitting = true; stopRuntimesForQuit(); return; }
  e.preventDefault();
  if (activeFloor && !activeFloor.isDestroyed()) {
    focusFloor(activeFloor);
    activeFloor.send('app:closeRequested', { ptyCount: count });
  }
});

// Every window loads the config once at start-up, so tell them all when a
// setting is saved — a floor left out would keep showing what it opened with.
onConfigWritten((config) => {
  for (const view of floorViews.values()) {
    const wc = view.webContents;
    if (wc.isDestroyed()) continue;
    // Per-floor view: the raw global harnessHome must never replace a floor's own.
    wc.send('config:changed', floorConfigView(config, wc));
  }
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    // Full teardown, not a bare killAll: this path must also stop the proxy
    // sidecars and helper servers — on Windows a child is NOT killed when its
    // parent exits, so anything skipped here outlives the app.
    teardownAndQuit();
  }
});
