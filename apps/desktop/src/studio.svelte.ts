import { Dashboard, failure } from './dashboard.svelte';
import {
  chatAct,
  chatRead,
  setup,
  type ChatAction,
  type ChatReceipt,
  type Configured,
  type Conversations,
  type TeamConfig,
  type Theme,
} from './native';

type Page = 'auto' | 'new' | 'chat' | 'harnesses' | 'inspect';

export class Studio {
  desk = new Dashboard();
  page = $state<Page>('auto');
  lead = $state<string | null>(null);
  preferred = $state('');
  directName = $state('');
  private catalog = $state.raw<Configured[]>([]);
  private catalogRevision = 0;
  direct = $derived(this.catalog.filter((p) => p.provider === 'claude' && p.direct));
  title = $state('');
  objective = $state('');
  workers = $state<string[]>([]);
  assembly = $state<{ name: string; config: TeamConfig }>();
  teamDrafts = $state<Record<string, TeamConfig>>({});
  drafts = $state<
    Record<string, { message: string; recipient: string; audience?: string[]; summary?: boolean }>
  >({});
  chatWidth = $state<number>();
  pauseMotion = $state(false);
  before = $state<number | null>(null);
  listing = $state.raw<Conversations | null>(null);
  theme = $state<Theme>('dark');
  serviceBusy = $state(false);
  posting = $state(false);
  updating = $state(false);
  readError = $state('');
  problem = $state('');
  connecting = $state(false);
  legacy = $derived(this.readError.includes('(-32601)'));
  chats = $derived(this.listing?.chats ?? []);
  current = $derived(this.chats.find((c) => c.lead === this.lead));
  room = $derived(this.listing?.selected?.lead === this.lead ? this.listing.selected : null);
  profiles = $derived(
    this.desk.snapshot?.profiles.filter(
      (p) => p.provider === 'codex' || p.provider === 'antigravity',
    ) ?? [],
  );
  accountCount = $derived(this.profiles.length + this.direct.length);
  stoppedLocally = $state(false);
  sessions = $derived(this.desk.snapshot?.sessions ?? []);
  ready = $derived(
    this.desk.connected && !this.readError && !this.posting && !this.serviceBusy && !this.desk.busy,
  );
  locked = $derived(this.posting || this.serviceBusy || this.desk.busy || this.connecting);
  private generation = 0;
  private queued = false;
  private stopped = false;
  private initialized = false;
  private preferenceRevision = 0;

  start() {
    this.stopped = false;
    const stopDesk = this.desk.start();
    void this.loadTheme();
    void this.accounts().catch(() => {
      // An unavailable catalog must not stop monitoring. Setup retries on demand.
    });
    void this.refresh();
    const timer = setInterval(() => {
      if (!this.updating && this.desk.connected && !this.serviceBusy) void this.refresh();
    }, 1000);
    return () => {
      this.stopped = true;
      this.generation++;
      stopDesk();
      clearInterval(timer);
    };
  }

  async accounts() {
    const revision = ++this.catalogRevision;
    const next = await setup.configured();
    if (!this.stopped && revision === this.catalogRevision) this.catalog = next;
    return next;
  }

  private async loadTheme() {
    try {
      const selected = await setup.appearance();
      if (this.preferenceRevision === 0) this.theme = selected;
    } catch {
      /* A missing preference never blocks launch. */
    }
  }

  async switchTheme() {
    const next = this.theme === 'dark' ? 'light' : 'dark';
    const revision = ++this.preferenceRevision;
    this.theme = next;
    try {
      await setup.appearance(next);
    } catch {
      if (revision === this.preferenceRevision)
        this.problem = 'The theme changed for this window only.';
    }
  }

  async stopService() {
    const current = this.desk.snapshot;
    if (!this.ready || this.locked || !current) return;
    this.serviceBusy = true;
    this.generation++;
    this.queued = false;
    this.problem = '';
    try {
      if (await setup.stop(current.pid, current.cursor)) {
        this.stoppedLocally = true;
        await this.desk.refresh();
      }
    } catch (error) {
      this.problem = failure(
        error,
        'Could not confirm shutdown. Check the service before trying again.',
      );
    } finally {
      this.serviceBusy = false;
    }
  }

  async service(replace = false) {
    if (this.serviceBusy) return;
    this.serviceBusy = true;
    this.generation++;
    this.queued = false;
    this.problem = '';
    try {
      if (replace && this.desk.snapshot) await setup.upgrade(this.desk.snapshot.pid);
      else await setup.start();
      this.stoppedLocally = false;
      await this.accounts().catch(() => {});
      await this.desk.refresh();
      await this.refresh(true);
    } catch (e) {
      this.problem = failure(e, 'Could not connect to the local service.');
    } finally {
      this.serviceBusy = false;
    }
  }

  get view(): Page {
    if (this.page !== 'auto') return this.page;
    if (!this.desk.snapshot) return 'auto';
    return this.sessions.length ? 'inspect' : this.accountCount ? 'new' : 'harnesses';
  }

  // One outstanding read, even if the user switches rooms mid-poll. Never
  // attach a late transcript or result to a different selection.
  async refresh(fromService = false) {
    if (this.stopped || (this.serviceBusy && !fromService)) return;
    if (this.updating) {
      this.queued = true;
      return;
    }
    this.updating = true;
    const generation = this.generation;
    try {
      const next = await chatRead(this.lead, this.before);
      if (generation !== this.generation) return;
      if ((next.selected?.lead ?? null) !== this.lead) throw 'Session changed. Select it again.';
      this.listing = next;
      this.stoppedLocally = false;
      this.readError = '';
      if (!this.initialized && this.page === 'auto' && next.chats[0]) {
        this.lead = next.chats[0].lead;
        this.page = 'chat';
        this.queued = true;
      }
      this.initialized = true;
    } catch (e) {
      if (generation === this.generation) this.readError = failure(e, 'Cannot read conversations.');
    } finally {
      this.updating = false;
      if (this.queued) {
        this.queued = false;
        void this.refresh(true);
      }
    }
  }

  navigate(page: Exclude<Page, 'auto'>, id: string | null = null) {
    if (this.locked) return;
    this.generation++;
    this.problem = '';
    this.page = page;
    this.before = null;
    this.lead =
      page === 'chat'
        ? id
        : page === 'inspect'
          ? (this.chats.find((c) => id && c.members.includes(id))?.lead ?? null)
          : null;
    if (page === 'inspect') this.desk.select(id);
    else if (this.desk.detail?.armed || this.desk.detail?.approval) this.desk.select(this.lead);
    void this.refresh();
  }

  history(before: number | null) {
    if (this.locked) return;
    this.generation++;
    this.before = before;
    void this.refresh();
  }

  async post(action: ChatAction, selection?: string): Promise<ChatReceipt | null> {
    if (!this.ready) return null;
    this.problem = '';
    this.posting = true;
    try {
      const receipt = await chatAct(action, selection);
      if (this.stopped) return null;
      this.generation++;
      this.lead = receipt.lead;
      this.before = null;
      this.page = 'chat';
      this.initialized = true;
      await Promise.all([this.desk.refresh(), this.refresh()]);
      return receipt;
    } catch (e) {
      this.problem = failure(
        e,
        'Delivery could not be confirmed. Check the session before resending.',
      );
      return null;
    } finally {
      this.posting = false;
    }
  }
}
