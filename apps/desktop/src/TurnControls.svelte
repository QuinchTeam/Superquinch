<script lang="ts">
  import Icon from './Icon.svelte';
  import { setup } from './native';
  import {
    claudeEfforts,
    claudeModels,
    displayChoice,
    preferenceSummary,
    settingPattern,
    supportsFast,
    type ModelChoice,
    type Preference,
  } from './preferences';

  let {
    profile,
    provider,
    scope = '',
    lead = false,
    settings = $bindable(),
    disabled = false,
  }: {
    profile: string;
    provider: string;
    scope?: string;
    lead?: boolean;
    settings?: Preference;
    disabled?: boolean;
  } = $props();

  let open = $state(false);
  let catalog = $state.raw<{
    profile: string;
    provider: string;
    pending: boolean;
    models: ModelChoice[];
  }>();
  const codex = $derived(provider === 'codex');
  const google = $derived(provider === 'antigravity');
  const claude = $derived(provider === 'claude');
  const current = $derived(settings ?? {});
  const subject = $derived(scope ? scope + ' · ' + profile : profile);
  const summary = $derived(preferenceSummary(current, claude, lead));
  const list = $derived(
    catalog?.provider === provider && catalog?.profile === profile ? catalog : undefined,
  );
  const models = $derived(list?.models ?? []);
  const ids = $derived(claude ? claudeModels : models.map((m) => m.id));
  const fallbackEfforts = $derived(
    google
      ? ['none', 'low', 'medium', 'high', 'extra', 'max']
      : ['none', 'minimal', 'low', 'medium', 'high', 'xhigh'],
  );
  const main = $derived(findModel(current.model));

  function effortOptions(row?: ModelChoice) {
    if (claude) return claudeEfforts;
    if (!row || (google && !row.efforts.length)) return fallbackEfforts;
    return row.efforts;
  }

  function findModel(id?: string) {
    return models.find((m) => (id ? m.id === id : m.is_default));
  }

  async function loadModels() {
    if (
      (provider !== 'codex' && provider !== 'antigravity') ||
      !profile ||
      list?.pending ||
      disabled
    )
      return;
    const prior = list;
    const request = { profile, provider, pending: true, models };
    catalog = request;
    let rows: ModelChoice[] = [];
    try {
      const response = await setup.models(profile, provider);
      if (response === null) {
        if (catalog === request) catalog = prior;
        return;
      }
      rows = response;
    } catch {
      // Keep provider diagnostics and account data out of the interface.
    }
    if (catalog === request) {
      catalog =
        profile === request.profile && provider === request.provider
          ? { ...request, pending: false, models: rows }
          : undefined;
    }
  }

  function change(field: keyof Preference, value: string) {
    const next: Preference = { ...current, [field]: value };
    if (!value) delete next[field];
    if (field === 'subagents' && codex && /^[1-6]$/.test(value)) {
      next.subagents = { require: Number(value) };
    }
    if (next.subagents === 'auto') delete next.subagents;
    if (lead || next.subagents === 'off') {
      if (lead) delete next.subagents;
      delete next.subagent_model;
      delete next.subagent_effort;
    }
    if (field === 'model' || field === 'subagent_model') {
      const model = findModel(value);
      const effort = field === 'model' ? 'effort' : 'subagent_effort';
      if (model && next[effort] && !model.efforts.includes(next[effort])) delete next[effort];
      if (field === 'model' && next.speed === 'fast' && !supportsFast(model)) delete next.speed;
    }
    settings = next;
  }
</script>

{#snippet modelControls(sub: boolean)}
  {const key = $derived(sub ? 'subagent_model' : 'model')}
  {const model = $derived(current[key])}
  {const row = $derived(findModel(model))}
  {const effortKey = $derived(sub ? 'subagent_effort' : 'effort')}
  {const effort = $derived(current[effortKey])}
  {const efforts = $derived(effortOptions(row))}
  {const label = $derived(sub ? 'Subagent model' : 'Model')}
  {#if ids.length}
    <label>
      {label}
      <select value={model ?? ''} onchange={(event) => change(key, event.currentTarget.value)}>
        <option value="">Provider default</option>
        {#if model && !ids.some((id) => id === model)}
          <option value={model}>{model} (custom)</option>
        {/if}
        {#each ids as id (id)}
          <option value={id}>{claude ? displayChoice(id) : id}</option>
        {/each}
      </select>
    </label>
  {:else}
    <label>
      {label} ID
      <input
        type="text"
        spellcheck="false"
        autocomplete="off"
        placeholder="Provider default"
        pattern={settingPattern}
        aria-label={label + ' ID'}
        value={model ?? ''}
        oninput={(event) => {
          change(key, event.currentTarget.value);
        }}
        onkeydown={(event) => {
          if (event.key === 'Enter') event.preventDefault();
        }}
      />
      <span class="invalid">
        Use 1–96 letters, digits, dots, hyphens or underscores. Start with a letter or digit.
      </span>
    </label>
  {/if}
  <label>
    {sub ? 'Subagent effort' : google ? 'Thinking level' : 'Reasoning effort'}
    <select value={effort ?? ''} onchange={(event) => change(effortKey, event.currentTarget.value)}>
      <option value="">
        Default{row?.default_effort ? ' · ' + displayChoice(row.default_effort) : ''}
      </option>
      {#if effort && !efforts.some((level) => level === effort)}
        <option value={effort}>{displayChoice(effort)} (unlisted)</option>
      {/if}
      {#each efforts as level (level)}
        <option value={level}>{displayChoice(level)}</option>
      {/each}
    </select>
  </label>
{/snippet}

{#if codex || claude || google}
  <details bind:open>
    <summary title={summary} aria-label={`${summary} for ${subject}`}>
      <Icon name="cpu" size={14} />
      <span>
        {summary === 'Model & settings' || summary === 'Invalid model ID'
          ? summary
          : 'Requested · ' + summary}
      </span>
      <Icon name={open ? 'down' : 'chevron'} size={14} />
    </summary>
    {#if open}
      <fieldset {disabled}>
        <legend class="sr">Settings for {subject}</legend>
        <div class="control-actions">
          {#if codex || google}
            <button
              class="link"
              type="button"
              onclick={loadModels}
              disabled={!profile || list?.pending}
            >
              <Icon name="refresh" size={13} />
              {list?.pending ? 'Loading…' : models.length ? 'Refresh models' : 'Load models'}
            </button>
          {/if}
          {#if summary !== 'Model & settings'}
            <button type="button" class="link" onclick={() => (settings = {})}>
              Reset settings
            </button>
          {/if}
        </div>
        {#if claude}
          <p>Available models and effort levels depend on your Claude plan and organization.</p>
        {:else if list && !list.pending && !models.length}
          <p role="status">Model list unavailable. Enter an ID or use the provider default.</p>
        {/if}
        {#if google}
          <p>
            Loading models opens an empty session and requests its closure after confirmation.
            Antigravity may keep it in history.
          </p>
          {#if !main?.efforts.length}
            <p>
              Thinking levels vary by model. An unavailable choice stops the turn before sending
              your prompt.
            </p>
          {/if}
        {/if}
        {@render modelControls(false)}
        {#if codex}
          <label>
            Speed
            <select
              value={current.speed ?? ''}
              onchange={(event) => change('speed', event.currentTarget.value)}
            >
              <option value="">Default</option>
              <option value="standard">Standard</option>
              {#if supportsFast(main)}
                <option value="fast">Fast</option>
              {:else if current.speed === 'fast'}
                <option value="fast" disabled>Fast (unconfirmed)</option>
              {/if}
            </select>
          </label>
          {#if current.speed === 'fast' || supportsFast(main)}
            <p class="fast-notice" role="status">Fast can use more of your plan allowance.</p>
          {/if}
        {/if}
        {#if !lead && !google}
          <label>
            Subagents
            <select
              value={typeof current.subagents === 'object'
                ? String(current.subagents.require)
                : (current.subagents ?? 'auto')}
              onchange={(event) => change('subagents', event.currentTarget.value)}
            >
              <option value="auto">Worker decides</option>
              {#if codex}
                {#each [1, 2, 3, 4, 5, 6] as count (count)}
                  <option value={String(count)}>Require {count}</option>
                {/each}
              {/if}
              <option value="off">Off</option>
            </select>
          </label>
          {#if codex && typeof current.subagents === 'object'}
            <p class="fast-notice">
              Each turn requests {current.subagents.require} new
              {current.subagents.require === 1 ? 'subagent' : 'subagents'}. This can incur
              additional usage. Missing results are flagged without automatic retries.
            </p>
          {/if}
          {#if current.subagents !== 'off'}
            {@render modelControls(true)}
          {/if}
        {/if}
      </fieldset>
    {/if}
  </details>
{:else}
  <p class="managed">Model and effort managed by the provider</p>
{/if}

<style>
  details,
  .managed {
    min-width: 0;
    text-align: left;
    color: var(--muted);
    font-size: 0.84rem;
  }
  summary,
  .control-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  summary {
    list-style: none;
    min-height: 30px;
    border-radius: 5px;
    font-weight: 560;
  }
  summary::-webkit-details-marker {
    display: none;
  }
  summary:hover,
  details[open] summary {
    color: var(--accent);
  }
  summary span {
    min-width: 0;
    overflow-wrap: anywhere;
    text-wrap: balance;
    line-height: 1.45;
    flex: 1;
  }
  fieldset {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(148px, 100%), 1fr));
    gap: 9px;
    margin: 0;
    min-width: 0;
    padding: 4px 0 10px;
    border: 0;
  }
  .control-actions,
  fieldset p {
    grid-column: 1 / -1;
  }
  .control-actions {
    justify-content: space-between;
    flex-wrap: wrap;
  }
  .control-actions:empty {
    display: none;
  }
  .control-actions button {
    font-size: inherit;
  }
  label {
    display: grid;
    min-width: 0;
    gap: 4px;
  }
  select,
  input {
    width: 100%;
    min-width: 0;
    min-height: 32px;
    padding: 4px 6px;
    font-size: 0.89rem;
    color: var(--ink);
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  select {
    appearance: auto;
  }
  .fast-notice {
    color: var(--warn);
  }
  .invalid {
    display: none;
  }
  input:invalid {
    border-color: var(--danger);
  }
  input:invalid + .invalid {
    display: block;
    color: var(--danger);
  }
</style>
