import { execFile } from 'node:child_process';

/** Libère une session Claude Code tenue par le démon d'arrière-plan.
 *
 *  Depuis les sessions d'arrière-plan de Claude Code (`claude --bg`, `claude
 *  agents`), une conversation peut rester attachée à un processus du démon après
 *  la fermeture de son terminal. `claude --resume <id>` refuse alors de démarrer
 *  (« That session is running in the background… ») et sort en code 1 : l'agent
 *  apparaît comme planté au relancement de l'app.
 *
 *  `claude stop` arrête le processus mais garde la conversation, donc on le fait
 *  avant d'attacher `--resume`. Best-effort : une CLI trop ancienne (sans
 *  `agents --json`) ou une erreur quelconque laisse simplement le spawn suivre son
 *  cours. Renvoie true si une session a été arrêtée. */
export async function releaseBackgroundSession(claudeBin: string, sessionId: string): Promise<boolean> {
  const out = await run(claudeBin, ['agents', '--json']);
  if (!out) return false;
  let sessions: unknown;
  try { sessions = JSON.parse(out); } catch { return false; }
  if (!Array.isArray(sessions)) return false;
  const held = sessions.find((s): s is { id?: string; sessionId?: string; kind?: string; pid?: number | null } =>
    !!s && typeof s === 'object'
    && (s as { sessionId?: unknown }).sessionId === sessionId
    && (s as { kind?: unknown }).kind === 'background'
    && typeof (s as { pid?: unknown }).pid === 'number');
  if (!held) return false;
  const stopped = await run(claudeBin, ['stop', held.id || sessionId]);
  return stopped !== null;
}

function run(bin: string, args: string[]): Promise<string | null> {
  return new Promise((resolve) => {
    try {
      execFile(bin, args, { timeout: 8000, encoding: 'utf8' }, (err, stdout) => {
        resolve(err ? null : stdout);
      });
    } catch {
      resolve(null);
    }
  });
}
