<script lang="ts">
  import { onDestroy } from 'svelte';
  import { failure } from './dashboard.svelte';
  import type { Studio } from './studio.svelte';
  import {
    setup,
    type Provider,
    type Candidate,
    type Configured,
    type Connected,
    type Preview,
    type LoginPrompt,
  } from './native';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Icon from './Icon.svelte';
  import ClaudeActions from './ClaudeActions.svelte';

  let { studio }: { studio: Studio } = $props();
  const types: Provider[] = ['codex', 'claude', 'antigravity'];
  const descriptions: Record<Provider, string> = {
    codex: 'Use your ChatGPT account for team chats.',
    claude: 'Open Claude Code with a personal or work subscription.',
    antigravity: 'Sign in with Google for team chats.',
  };
  let provider = $state<Provider | null>(null);
  let existing = $state.raw<Configured | undefined>();
  let candidates = $state.raw<Candidate[]>([]);
  let name = $state('');
  let binary = $state('');
  let problem = $state('');
  let loading = $state('');
  let review = $state.raw<Preview | null>(null);
  let registered = $state.raw<Connected | null>(null);
  let signedIn = $state(false);
  let signing = $state(false);
  let cancelling = $state(false);
  let challenge = $state.raw<LoginPrompt | null>(null);
  let stopped = false;
  let lastRequest = 0;
  const busy = $derived(!!loading || signing);
  const label = $derived(provider ? providerName(provider) : 'Harness');
  const validName = $derived(/^[A-Za-z0-9_-]{1,64}$/.test(name.trim()));
  const valid = $derived(!!provider && validName && !!binary.trim());
  const duplicate = $derived(
    !existing && provider === 'claude' && studio.direct.some((p) => p.name === name.trim()),
  );

  onDestroy(() => {
    stopped = true;
    if (signing && review) void setup.cancel(review.id, lastRequest).catch(() => {});
  });

  async function run(message: string, operation: () => Promise<void>) {
    if (busy) return;
    problem = '';
    loading = message;
    studio.connecting = true;
    try {
      await operation();
    } catch (error) {
      problem = failure(error, 'Could not complete setup. Check your selection and try again.');
    } finally {
      loading = '';
      studio.connecting = false;
    }
  }

  function loadProfile(type: Provider, saved?: Configured) {
    existing = saved;
    name = saved?.name ?? (type === 'claude' ? suggestedName() : type);
    binary = saved?.binary ?? candidates[0]?.path ?? '';
    registered = null;
    signedIn = false;
    review = null;
    provider = type;
  }

  function suggestedName() {
    const used = new Set([...studio.profiles, ...studio.direct].map((p) => p.name));
    return (
      [
        'claude-personal',
        'claude-work',
        ...Array.from({ length: 8 }, (_, i) => 'claude-' + (i + 1)),
      ].find((label) => !used.has(label)) ?? ''
    );
  }

  async function select(type: Provider, account?: string) {
    // Registration updates the profile list before sign-in. Keep setup mounted.
    if (studio.page !== 'harnesses') studio.navigate('harnesses');
    await run('Checking installed harnesses…', async () => {
      const saved = (await studio.accounts()).find(
        (p) => p.provider === type && (type !== 'claude' || (p.direct && p.name === account)),
      );
      if (account && !saved) throw 'Account unavailable. Reopen Harnesses.';
      candidates = [];
      if (!saved) {
        const inventory = await setup.scan();
        candidates = inventory.providers.find((p) => p.provider === type)?.candidates ?? [];
      }
      loadProfile(type, saved);
    });
  }

  function back() {
    if (busy) return;
    problem = '';
    if (review && !registered) review = null;
    else {
      provider = null;
      registered = null;
      review = null;
    }
  }

  async function browse() {
    await run('Waiting for selection…', async () => {
      const path = await setup.pick();
      if (path !== null) binary = path;
    });
  }

  function inspect() {
    if (!provider || !valid || duplicate || !studio.ready) return;
    const proposal = { name: name.trim(), provider, binary };
    void run('Checking files and calculating fingerprint…', async () => {
      review = await setup.review(proposal);
    });
  }

  async function connect() {
    if (!review || !studio.ready) return;
    const current = review;
    await run('Waiting for trust confirmation and version check…', async () => {
      try {
        registered = await setup.connect(current.id);
      } catch (error) {
        // Saving the profile can succeed even if service registration fails.
        // Discard the stale approval and re-read the exact saved profile.
        review = null;
        const saved = (await studio.accounts().catch(() => [])).find(
          (p) => p.name === current.name && p.provider === current.provider,
        );
        if (saved) loadProfile(current.provider, saved);
        throw error;
      }
      await studio.desk.refresh();
      await studio.accounts();
    });
  }

  async function login() {
    if (!review || busy) return;
    const id = review.id;
    const attempt = ++lastRequest;
    const active = () => !stopped && signing && attempt === lastRequest;
    signing = true;
    studio.connecting = true;
    problem = '';
    let timeout: ReturnType<typeof setTimeout> | undefined;
    async function poll() {
      if (!active()) return;
      try {
        const next = await setup.challenge(id, attempt);
        if (!active()) return;
        if (next) {
          challenge = next;
          return;
        }
        timeout = setTimeout(() => void poll(), 300);
      } catch {
        if (active()) problem = 'Unable to read the sign-in prompt. Cancel and try again.';
      }
    }
    try {
      const result = setup.login(id, attempt);
      void poll();
      await result;
      if (active()) {
        problem = '';
        signedIn = true;
      }
    } catch (e) {
      if (active()) problem = failure(e, 'Sign-in could not be verified.');
    } finally {
      clearTimeout(timeout);
      challenge = null;
      cancelling = false;
      signing = false;
      studio.connecting = false;
    }
  }

  async function challengeAction(action: 'cancel' | 'open') {
    if (!review || !signing || cancelling) return;
    const attempt = lastRequest;
    problem = '';
    if (action === 'cancel') cancelling = true;
    try {
      await setup[action](review.id, attempt);
    } catch (e) {
      if (stopped || !signing || attempt !== lastRequest) return;
      if (action === 'cancel') cancelling = false;
      problem = failure(e, 'Could not complete that sign-in action.');
    }
  }

  function useProfile(profile: string, direct = false) {
    studio.directName = direct ? profile : '';
    if (!direct) studio.preferred = profile;
    studio.navigate('new');
  }
</script>

<section class="hub launch-stage">
  <div class={['hub-inner', { configuring: provider }]}>
    {#if !provider}
      <div class="intro">
        <div class="constellation" aria-hidden="true">
          <svg viewBox="0 0 208 80" fill="none">
            <path
              d="M5 41h35c15 0 19-20 36-20h56c17 0 21 20 36 20h35M29 64h18c12 0 21-15 35-15h44c14 0 23 15 35 15h18"
              stroke="currentColor"
            />
            <g fill="currentColor">
              <circle cx="6" cy="41" r="3" /><circle cx="28" cy="64" r="3" /><circle
                cx="202"
                cy="41"
                r="3"
              /><circle cx="180" cy="64" r="3" />
            </g>
          </svg>
          <img src="/mark.svg" width="62" height="62" alt="" />
        </div>
        <h1>{studio.accountCount ? 'Your harnesses' : 'Connect your first harness'}</h1>
        <p>
          {studio.accountCount
            ? 'Choose an account now. Pick a project when you start a session.'
            : 'Bring your coding agents together in one local workspace.'}
        </p>
      </div>
      <div class="harness-list">
        {#each types as type (type)}
          {const profile = $derived(studio.profiles.find((p) => p.provider === type))}
          {const multiple = $derived(type === 'claude' && studio.direct.length > 0)}
          <div class="harness-row">
            <HarnessMark provider={type} large />
            <div class="harness-copy">
              <h2>{providerName(type)}</h2>
              {#if profile}
                <span class="profile-indicator">
                  <i class="dot positive"></i>{profile.name} · Registered
                </span>
              {:else}<p>{descriptions[type]}</p>{/if}
            </div>
            {#if profile}
              <button
                class="link"
                disabled={!studio.ready || busy}
                onclick={() => useProfile(profile.name)}
              >
                Use as lead
              </button>
            {/if}
            <button
              class="connect-button"
              disabled={!studio.ready || busy}
              aria-label={multiple
                ? 'Add Claude Code account'
                : `${profile ? 'Manage' : 'Connect'} ${providerName(type)}`}
              onclick={() => select(type)}
            >
              {multiple ? 'Add account' : profile ? 'Manage' : 'Connect'}<Icon
                name="chevron"
                size={15}
              />
            </button>
          </div>
          {#if multiple}
            <ul class="direct-accounts" aria-label="Claude Code accounts">
              {#each studio.direct as account (account.name)}
                <li>
                  <span>{account.name}</span>
                  <button
                    class="link"
                    disabled={!studio.ready || busy}
                    aria-label={'Open ' + account.name}
                    onclick={() => useProfile(account.name, true)}
                  >
                    Open<Icon name="external" size={14} />
                  </button>
                  <button
                    disabled={!studio.ready || busy}
                    aria-label={'Manage ' + account.name}
                    onclick={() => select('claude', account.name)}
                  >
                    Manage
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        {/each}
      </div>
      <p class="sent-note">
        <Icon name="lock" size={14} />Connect checks local installations. You review the exact
        program before it runs.
      </p>
    {:else}
      <button class="link" disabled={busy || studio.connecting} onclick={back}>
        <Icon name="back" />{review && !registered ? 'Edit connection' : 'All harnesses'}
      </button>
      <div class="setup-heading">
        <HarnessMark {provider} large />
        <div>
          <h1>
            {registered
              ? label
              : review
                ? 'Review ' + label
                : existing
                  ? 'Manage ' + label
                  : 'Connect ' + label}
          </h1>
          <p>
            {registered ? registered.name + ' · ' + registered.version : descriptions[provider]}
          </p>
        </div>
      </div>
      {#if !review}
        <form
          class="setup-form"
          onsubmit={(event) => {
            event.preventDefault();
            inspect();
          }}
        >
          <label>
            Profile name
            <input
              required
              maxlength="64"
              placeholder="personal"
              bind:value={name}
              aria-invalid={!validName}
              aria-describedby={!validName ? 'profile-name-hint' : undefined}
              disabled={!!existing || busy}
            />
          </label>
          {#if duplicate}
            <p class="hint" role="alert">That account is already saved. Choose another name.</p>
          {:else if !validName}
            <p class="hint" id="profile-name-hint">
              Use 1–64 letters (A–Z), numbers, hyphens or underscores.
            </p>
          {/if}
          <div class="path-field">
            <label for="binary">Harness executable</label>
            <div>
              <input
                id="binary"
                required
                bind:value={binary}
                disabled={!!existing || busy}
                placeholder="Select the installed command-line program"
                spellcheck="false"
                list="installations"
              />
              <datalist id="installations">
                {#each candidates as candidate (candidate.path)}<option value={candidate.path}>
                    {candidate.kind}
                  </option>{/each}
              </datalist>
              {#if !existing}<button
                  type="button"
                  aria-label="Browse for program"
                  disabled={busy}
                  onclick={browse}
                >
                  <Icon name="folder" />Browse
                </button>{/if}
            </div>
            {#if !existing}
              <p class="hint">
                {candidates.length
                  ? 'Unverified local installation. Confirm the publisher before continuing.'
                  : 'No eligible program found on PATH. Select a trusted installation outside Git checkouts.'}
              </p>
            {/if}
          </div>
          {#if provider === 'claude'}
            <p class="hint">
              Claude Code handles sign-in in its own terminal window. No commands to type. Add
              personal and work accounts separately.
            </p>
          {/if}
          <div class="form-actions">
            <button
              type="submit"
              class="primary"
              disabled={!valid || duplicate || !studio.ready || busy}
            >
              Review connection<Icon name="arrow" />
            </button>
          </div>
        </form>
      {:else if !registered}
        <div class="review-sheet">
          <p>Check the publisher and installation before allowing it to run.</p>
          <dl>
            <dt>Profile</dt>
            <dd>{review.name}</dd>
            <dt>Executable</dt>
            <dd><code>{review.resolved_binary}</code></dd>
            {#if review.resolved_binary !== review.binary}<dt>Selected link</dt>
              <dd><code>{review.binary}</code></dd>{/if}
            <dt>Required version</dt>
            <dd>{review.expected_version}</dd>
            <dt>SHA-256</dt>
            <dd><code>{review.sha256}</code></dd>
            <dt>Use</dt>
            <dd>{provider === 'claude' ? 'Directly in Claude Code' : 'Superquinch chat'}</dd>
            {#if provider !== 'claude'}
              <dt>Tool approvals</dt>
              <dd>{review.approvals ? 'Ask when supported' : 'Disabled'}</dd>
            {/if}
          </dl>
          <p class="hint">
            Superquinch checks the version and saves the installation on this device. No chat is
            sent.
          </p>
          <div class="form-actions">
            <button disabled={busy} onclick={back}>Back</button>
            <button
              class="primary"
              disabled={busy || !studio.ready || studio.connecting}
              onclick={connect}
            >
              Trust and connect<Icon name="arrow" />
            </button>
          </div>
        </div>
      {:else}
        <div class="review-sheet">
          <div class="success-line">
            <Icon name="check" />{provider === 'claude' ? 'Account saved' : 'Profile registered'}
          </div>
          {#if provider === 'claude'}
            <p>
              Sign in directly with Claude Code. Choose your personal or company account in the
              browser, then check sign-in here.
            </p>
            <ClaudeActions {studio} name={registered.name} access />
          {:else if signedIn}
            <p>The provider confirmed sign-in. You can start a session.</p>
          {:else if signing}
            {#if cancelling}
              <p role="status">Stopping sign-in…</p>
            {:else if challenge?.code}
              <p>Open the official ChatGPT device page. Enter this one-time code yourself.</p>
              <code class="device-code">{challenge.code}</code>
              <button class="primary" onclick={() => challengeAction('open')}>
                Open sign-in page<Icon name="external" />
              </button>
              <p class="hint">{challenge.url}</p>
            {:else if challenge && provider === 'antigravity'}
              <p>Confirm sign-in in the browser opened by Antigravity. Waiting for the provider…</p>
            {:else}<p>Checking the dedicated account and requesting sign-in…</p>{/if}
            <button disabled={cancelling} onclick={() => challengeAction('cancel')}>
              Cancel sign-in
            </button>
          {:else}
            <p>
              {provider === 'codex'
                ? 'Sign in with ChatGPT using a one-time device code. Enable device login for your account first.'
                : 'Antigravity opens your browser. Choose the Google account with your plan and review the permissions there.'}
            </p>
            <button class="primary" disabled={!studio.ready} onclick={login}>
              {provider === 'codex' ? 'Sign in with ChatGPT' : 'Sign in with Google'}<Icon
                name="external"
              />
            </button>
            {#if problem}
              <button
                disabled={busy || !studio.ready || studio.connecting}
                onclick={() => provider && select(provider)}
              >
                Review again
              </button>
            {/if}
            <p class="hint">
              If you already authorized this dedicated profile, you can continue. Registration alone
              does not confirm sign-in.
            </p>
          {/if}
          {#if !signing}
            <div class="form-actions">
              <button disabled={busy || studio.connecting} onclick={back}>Another harness</button>
              <button
                class="primary"
                disabled={busy || !studio.ready || studio.connecting}
                onclick={() => registered && useProfile(registered.name, provider === 'claude')}
              >
                New session<Icon name="arrow" />
              </button>
            </div>
          {/if}
        </div>
      {/if}
    {/if}
    {#if loading}<p class="setup-status" role="status">{loading}</p>{/if}
    {#if problem}<div class="setup-error" role="alert"><Icon name="error" />{problem}</div>{/if}
  </div>
</section>
