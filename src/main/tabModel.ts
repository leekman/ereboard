// Pure model of which floor (repo window) lives in which host window, and which
// floor is active in each host. No Electron imports: callers own the windows.

export type HostId = number;
export type FloorId = number;

interface HostState {
  tabs: FloorId[];
  active: FloorId | null;
}

export class TabModel {
  // Map preserves insertion order, which is what hosts() promises.
  private readonly hostStates = new Map<HostId, HostState>();
  private readonly floorHost = new Map<FloorId, HostId>();

  addHost(host: HostId): void {
    if (!this.hostStates.has(host)) this.hostStates.set(host, { tabs: [], active: null });
  }

  /** Returns the floors the host held, in tab order; they become hostless. */
  removeHost(host: HostId): FloorId[] {
    const state = this.hostStates.get(host);
    if (!state) return [];
    for (const floor of state.tabs) this.floorHost.delete(floor);
    this.hostStates.delete(host);
    return [...state.tabs];
  }

  /**
   * An unknown host is added implicitly. A floor already present in another (or
   * the same) host is detached first, so a floor is in at most one host.
   */
  addTab(host: HostId, floor: FloorId, opts: { activate?: boolean; index?: number } = {}): void {
    if (this.floorHost.has(floor)) this.detach(floor);
    this.addHost(host);
    const state = this.hostStates.get(host)!;
    const index = opts.index === undefined ? state.tabs.length : Math.max(0, Math.min(opts.index, state.tabs.length));
    state.tabs.splice(index, 0, floor);
    this.floorHost.set(floor, host);
    if (opts.activate ?? true) state.active = floor;
    else if (state.active === null) state.active = floor;
  }

  removeTab(floor: FloorId): { host: HostId; empty: boolean; active: FloorId | null } | null {
    const host = this.floorHost.get(floor);
    if (host === undefined) return null;
    this.detach(floor);
    const state = this.hostStates.get(host)!;
    return { host, empty: state.tabs.length === 0, active: state.active };
  }

  move(floor: FloorId, to: HostId): { from: HostId; fromEmpty: boolean } | null {
    const from = this.floorHost.get(floor);
    if (from === undefined || from === to) return null;
    this.detach(floor);
    const fromEmpty = this.hostStates.get(from)!.tabs.length === 0;
    this.addTab(to, floor, { activate: true });
    return { from, fromEmpty };
  }

  activate(floor: FloorId): HostId | null {
    const host = this.floorHost.get(floor);
    if (host === undefined) return null;
    this.hostStates.get(host)!.active = floor;
    return host;
  }

  hostOf(floor: FloorId): HostId | null {
    return this.floorHost.get(floor) ?? null;
  }

  tabsOf(host: HostId): FloorId[] {
    return [...(this.hostStates.get(host)?.tabs ?? [])];
  }

  activeOf(host: HostId): FloorId | null {
    return this.hostStates.get(host)?.active ?? null;
  }

  hosts(): HostId[] {
    return [...this.hostStates.keys()];
  }

  // Removes the floor from its host; if it was active, the right neighbour (else
  // the left one) becomes active.
  private detach(floor: FloorId): void {
    const host = this.floorHost.get(floor)!;
    const state = this.hostStates.get(host)!;
    const i = state.tabs.indexOf(floor);
    state.tabs.splice(i, 1);
    this.floorHost.delete(floor);
    if (state.active === floor) state.active = state.tabs[i] ?? state.tabs[i - 1] ?? null;
  }
}
