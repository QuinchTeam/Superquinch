import { act, read, type Action, type PlanAction, type Snapshot } from './native';
import { steeringError } from './presentation';

const POLL_MS = 1_500;
const STALE_MS = 5_000;

export const failure = (reason: unknown, fallback: string) =>
  typeof reason === 'string' && reason.trim() ? reason : fallback;

// One read at a time, at most one follow-up. A read also changes the host's
// approval listener, so superseded selections must reach the host in order.
export class Dashboard {
  snapshot = $state.raw<Snapshot | null>(null);
  target = $state<string | null>(null);
  fetching = $state(false);
  busy = $state(false);
  error = $state('');
  feedback = $state<{ message: string; failed: boolean } | null>(null);
  session = $derived(this.snapshot?.sessions.find((s) => s.id === this.target));
  detail = $derived(this.snapshot?.selected?.id === this.target ? this.snapshot?.selected : null);
  private now = $state(performance.now());
  private freshUntil = $state(0);
  private deadline = $state(0);
  private awaitingRead = $state(true);
  private decided = $state<string | null>(null);
  private generation = 0;
  private queued = false;
  private stopped = false;

  connected = $derived(!!this.snapshot && !this.error && this.now < this.freshUntil);
  ready = $derived(this.connected && !this.busy && !this.awaitingRead && !!this.detail);
  remaining = $derived(Math.max(0, Math.ceil((this.deadline - this.now) / 1000)));
  canDecide = $derived(
    this.ready &&
      !!this.detail?.approval &&
      this.remaining > 0 &&
      this.decided !== this.detail.approval.id,
  );

  start() {
    this.stopped = false;
    void this.refresh();
    const poll = setInterval(() => {
      if (!this.fetching) void this.refresh();
    }, POLL_MS);
    const clock = setInterval(() => {
      this.now = performance.now();
    }, 250);
    return () => {
      this.stopped = true;
      this.generation++;
      clearInterval(poll);
      clearInterval(clock);
    };
  }

  select(id: string | null) {
    if (this.busy || this.stopped) return;
    this.generation++;
    this.target = id;
    this.feedback = null;
    this.awaitingRead = true;
    void this.refresh();
  }

  async refresh() {
    if (this.stopped || this.busy) return;
    if (this.fetching) {
      this.queued = true;
      return;
    }
    this.fetching = true;
    const generation = this.generation;
    const started = performance.now();
    try {
      const next = await read(this.target);
      if (generation !== this.generation) return;
      const id = next.selected?.id ?? null;
      if (!Number.isSafeInteger(next.cursor) || (id && !next.sessions.some((s) => s.id === id))) {
        throw 'The dashboard received an inconsistent session snapshot.';
      }
      const approval = next.selected?.approval;
      // Use request start as a conservative clock. Polling cannot lengthen a
      // previously reviewed grant, even when an older countdown is returned.
      const expires = started + (approval?.remaining_ms ?? 0);
      this.deadline =
        approval && approval.id === this.detail?.approval?.id
          ? Math.min(this.deadline, expires)
          : expires;
      this.target = id;
      this.snapshot = next;
      this.error = '';
      this.now = performance.now();
      this.freshUntil = started + STALE_MS;
      this.awaitingRead = false;
    } catch (reason) {
      if (generation !== this.generation) return;
      this.error = failure(reason, 'Could not reach the local daemon.');
      this.awaitingRead = true;
      if (this.snapshot?.selected) {
        this.snapshot = {
          ...this.snapshot,
          selected: { ...this.snapshot.selected, armed: false, approval: null },
        };
      }
    } finally {
      this.fetching = false;
      if (this.queued) {
        this.queued = false;
        void this.refresh();
      }
    }
  }

  canControlPlan(action: PlanAction) {
    const plan = this.detail?.plan;
    return (
      !!plan?.can_change &&
      plan.id === action.plan &&
      plan.revision === action.revision &&
      plan.paused !== action.paused &&
      this.snapshot?.cursor === action.cursor &&
      this.target === action.session &&
      plan.affected.includes(action.session)
    );
  }

  private permitted(action: Action) {
    const detail = this.detail;
    const session = this.session;
    const time = performance.now();
    if (
      !this.ready ||
      this.stopped ||
      time >= this.freshUntil ||
      !detail ||
      !session ||
      session.id !== action.session
    )
      return false;
    switch (action.kind) {
      case 'control_plan':
        return this.canControlPlan(action);
      case 'cancel':
        return detail.can_cancel && action.cursor === this.snapshot?.cursor;
      case 'steer':
        return detail.can_steer && action.task === session.task && !steeringError(action.text);
      case 'interrupt':
        return detail.can_interrupt && action.task === session.task;
      case 'arm':
        return detail.can_arm && !detail.armed && !detail.approval;
      case 'decide':
        return (
          this.canDecide &&
          time < this.deadline &&
          detail.approval?.id === action.id &&
          detail.approval.task === action.task
        );
    }
  }

  async send(action: Action) {
    if (!this.permitted(action)) return;
    this.generation++;
    this.busy = true;
    this.awaitingRead = true;
    this.feedback = null;
    if (action.kind === 'decide') this.decided = action.id;
    try {
      const message = await act(action);
      this.feedback = { message, failed: false };
    } catch (reason) {
      this.feedback = {
        message: failure(reason, 'Outcome unknown. Check the timeline before acting again.'),
        failed: true,
      };
    } finally {
      this.busy = false;
      // A failed response is never grounds to retry a mutation.
      await this.refresh();
    }
  }
}
