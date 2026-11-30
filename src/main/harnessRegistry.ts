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
    const previous = this.floorHome.get(floorId);
    if (previous !== undefined && previous !== key) await this.detach(floorId);
    return this.serial(key, async () => {
      let entry = this.entries.get(key);
      if (!entry) {
        const runtime = this.factory(key);
        await runtime.start();
        entry = { runtime, floors: new Set() };
        this.entries.set(key, entry);
      }
      entry.floors.add(floorId);
      this.floorHome.set(floorId, key);
      return entry.runtime;
    });
  }

  async detach(floorId: number): Promise<void> {
    const key = this.floorHome.get(floorId);
    if (key === undefined) return;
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

  byHome(home: string): R | null {
    return this.entries.get(normalizeHome(home))?.runtime ?? null;
  }

  floorsOf(home: string): number[] {
    return [...(this.entries.get(normalizeHome(home))?.floors ?? [])];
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
    const results = await Promise.allSettled(runtimes.map((r) => r.stop()));
    const failed = results.find((r): r is PromiseRejectedResult => r.status === 'rejected');
    if (failed) throw failed.reason;
  }
}
