import { normalizeHome } from './harnessKey';

export interface RuntimeLike {
  readonly home: string;
  start(): Promise<void>;
  stop(): Promise<void>;
}

interface Entry<R> {
  runtime: R;
  floors: Set<number>;
}

/**
 * Maps floors (window ids) to hive homes to runtimes. One runtime per
 * normalized home, started on the first floor and stopped with the last.
 * Operations on a given home are serialized so attach/detach never race.
 */
export class HarnessRegistry<R extends RuntimeLike> {
  private readonly entries = new Map<string, Entry<R>>();
  private readonly floorHome = new Map<number, string>();
  private readonly floorToken = new Map<number, number>();
  private tokenSeq = 0;
  private readonly chains = new Map<string, Promise<unknown>>();

  constructor(private readonly factory: (home: string) => R) {}

  /** Run `fn` after every previously queued operation on `home` has settled. */
  private serial<T>(home: string, fn: () => Promise<T>): Promise<T> {
    const prev = this.chains.get(home) ?? Promise.resolve();
    const next = prev.then(fn, fn);
    const tail = next.catch(() => undefined);
    this.chains.set(home, tail);
    void tail.then(() => {
      if (this.chains.get(home) === tail) this.chains.delete(home);
    });
    return next;
  }

  async attach(floorId: number, home: string): Promise<R> {
    const key = normalizeHome(home);
    // Record intent synchronously: a detach (or newer attach) issued before the
    // serialized body runs invalidates this token, so the floor is never recorded.
    const token = ++this.tokenSeq;
    this.floorToken.set(floorId, token);
    const previous = this.floorHome.get(floorId);
    if (previous !== undefined && previous !== key) await this.removeFloor(floorId, previous);
    return this.serial(key, async () => {
      let entry = this.entries.get(key);
      if (!entry) {
        const runtime = this.factory(key);
        await runtime.start();
        entry = { runtime, floors: new Set() };
        this.entries.set(key, entry);
      }
      if (this.floorToken.get(floorId) !== token) {
        // Floor was detached (or re-attached elsewhere) meanwhile: do not record it.
        if (entry.floors.size === 0) {
          this.entries.delete(key);
          await entry.runtime.stop();
        }
        return entry.runtime;
      }
      entry.floors.add(floorId);
      this.floorHome.set(floorId, key);
      return entry.runtime;
    });
  }

  async detach(floorId: number): Promise<void> {
    this.floorToken.delete(floorId);
    const key = this.floorHome.get(floorId);
    if (key === undefined) return;
    await this.removeFloor(floorId, key);
  }

  private async removeFloor(floorId: number, key: string): Promise<void> {
    await this.serial(key, async () => {
      if (this.floorHome.get(floorId) !== key) return;
      this.floorHome.delete(floorId);
      const entry = this.entries.get(key);
      if (!entry) return;
      entry.floors.delete(floorId);
      if (entry.floors.size === 0) {
        this.entries.delete(key);
        await entry.runtime.stop();
      }
    });
  }

  runtimeFor(floorId: number): R | null {
    const key = this.floorHome.get(floorId);
    return key === undefined ? null : (this.entries.get(key)?.runtime ?? null);
  }

  /** Entry for `home`. Hot paths (PTY data, event emits) pass an already
   *  normalized home, so the exact key is tried before any filesystem call. */
  private entryOf(home: string): Entry<R> | undefined {
    return this.entries.get(home) ?? this.entries.get(normalizeHome(home));
  }

  byHome(home: string): R | null {
    return this.entryOf(home)?.runtime ?? null;
  }

  floorsOf(home: string): number[] {
    return [...(this.entryOf(home)?.floors ?? [])];
  }

  all(): R[] {
    return [...this.entries.values()].map((e) => e.runtime);
  }

  /** Stop every runtime and clear all state; rethrows the first stop error afterwards. */
  async stopAll(): Promise<void> {
    await Promise.all([...this.chains.values()]);
    const runtimes = this.all();
    this.entries.clear();
    this.floorHome.clear();
    this.floorToken.clear();
    const results = await Promise.allSettled(runtimes.map((r) => r.stop()));
    const failed = results.find((r): r is PromiseRejectedResult => r.status === 'rejected');
    if (failed) throw failed.reason;
  }
}
