<script lang="ts">
  import { tick } from 'svelte';
  import type { Studio } from './studio.svelte';
  import { setup, type Conversation } from './native';
  import { grant, initialTeam, memberLimit, settingsIssue, snapshot, step } from './coordination';
  import { claudeSettings } from './preferences';
  import Handoff from './Handoff.svelte';
  import { label, messageIssue, tone } from './presentation';
  import { hasReply, planFor, summaryDraft, latestReplies, subagentSummary } from './planning';
  import HarnessMark, { providerName } from './HarnessMark.svelte';
  import Reply from './Reply.svelte';
  import Team from './Team.svelte';
  import { resizeChat } from './graph';
  import Icon from './Icon.svelte';

  let { studio, room }: { studio: Studio; room: Conversation } = $props();
  let input = $state<HTMLTextAreaElement>();
  let feed: HTMLDivElement;
  let pinned = $state(true);
  let width = $state(1300);
  let pane = $state<'auto' | 'chat' | 'map'>('auto');
  const narrow = $derived(width < 780);
  const visible = $derived(narrow ? pane === 'chat' : pane !== 'map');
  const chatWidth = $derived(resizeChat(width, studio.chatWidth));
  let handle = $state<number>();
  let layout: HTMLDivElement;
  function measure(element: HTMLElement) {
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(([box]) => {
      if (box?.contentRect.width) width = box.contentRect.width;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }
  function showChat() {
    pane = 'chat';
    void tick().then(() => {
      if (pinned) bottom();
      input?.focus();
    });
  }
  function hideChat() {
    pane = 'map';
    void tick().then(() => layout.querySelector<HTMLButtonElement>('.open-chat')?.focus());
  }
  function resize(e: PointerEvent) {
    if (handle !== e.pointerId) return;
    studio.chatWidth = resizeChat(width, layout.getBoundingClientRect().right - e.clientX);
  }
  function keySize(e: KeyboardEvent) {
    const step = e.shiftKey ? 80 : 24;
    switch (e.key) {
      case 'ArrowLeft':
      case 'ArrowUp':
        studio.chatWidth = resizeChat(width, chatWidth + step);
        break;
      case 'ArrowRight':
      case 'ArrowDown':
        studio.chatWidth = resizeChat(width, chatWidth - step);
        break;
      case 'Home':
        studio.chatWidth = 320;
        break;
      case 'End':
        studio.chatWidth = width - 360;
        break;
      case 'Enter':
        studio.chatWidth = undefined;
        break;
      default:
        return;
    }
    e.preventDefault();
  }
  let config = $derived(studio.teamDrafts[room.lead]);
  const coordinator = $derived(row(room.lead)?.provider === 'codex');
  const names = $derived(room.members.map((m) => row(m.session)?.profile ?? ''));
  // Preserve unsent controls across polls. Only confirmed, appended
  // members get defaults. New accounts never inherit a different slot.
  $effect(() => {
    const leader = row(room.lead);
    if (!leader || names.some((name) => !name)) return;
    if (!config) {
      const stored =
        room.team?.config ?? initialTeam({ name: leader.profile, provider: leader.provider });
      studio.teamDrafts[room.lead] = snapshot(structuredClone(stored), names);
    } else if (config.members.length < names.length) {
      config.members = snapshot(config, names).members;
    }
  });
  const draft = $derived(studio.drafts[room.lead]);
  const recipient = $derived(draft?.recipient ?? room.lead);
  const message = $derived(draft?.message ?? '');
  const open = $derived(
    room.members.filter((m) => ['idle', 'running'].includes(row(m.session)?.state ?? '')),
  );
  // A new profile must never receive text drafted before it joined the room.
  const changed = $derived(
    recipient === 'everyone' &&
      (open.length < 2 ||
        draft?.audience?.length !== open.length ||
        open.some((m, i) => m.session !== draft?.audience?.[i])),
  );
  const recipients = $derived(
    changed ? [] : open.filter((m) => recipient === 'everyone' || recipient === m.session),
  );
  const queueing = $derived(recipients.some((m) => m.live || !!studio.current?.queued[m.session]));
  const summary = $derived(!!draft?.summary && recipient === room.lead && coordinator);
  const auto = $derived(coordinator && config?.coordinate && recipient === room.lead && !summary);
  const issue = $derived(
    messageIssue(message) ||
      settingsIssue(config) ||
      (auto && !config?.recruits.length
        ? 'Select an account in Worker access before sending.'
        : ''),
  );
  const leadOpen = $derived(open.some((m) => m.session === room.lead));
  const replies = $derived(latestReplies(room.lead, room.posts));
  const enabled = $derived(
    studio.ready &&
      message.trim() &&
      recipients.length &&
      !issue &&
      studio.before === null &&
      !!config &&
      names.every(Boolean),
  );
  const stamp = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });
  const older = $derived(room.posts[0]?.offset ?? 0);
  const pending = $derived(room.team?.pending.filter((id) => id < older) ?? []);
  let locating = $state<number>();
  $effect(() => {
    if (locating === undefined || !room.posts.some((post) => post.offset === locating)) return;
    locating = undefined;
    void tick().then(bottom);
  });
  function row(id: string) {
    return studio.sessions.find((s) => s.id === id);
  }
  function alias(id: string) {
    const index = room.members.findIndex((m) => m.session === id);
    const name = row(id)?.profile ?? id.slice(0, 6);
    return index === 0 ? name + ' · Lead' : name + ' · Worker ' + index;
  }
  function setDraft(text: string, to: string, audience?: string[], summary = false) {
    studio.drafts[room.lead] = {
      message: text,
      recipient: to,
      audience,
      summary: summary && !!text,
    };
  }
  function address(id: string) {
    setDraft(message, id, id === 'everyone' ? open.map((m) => m.session) : undefined);
    if (studio.before !== null) studio.history(null);
    showChat();
  }
  async function add(profile: string) {
    if (!config || settingsIssue(config)) return;
    const handoff = studio.direct.some((p) => p.name === profile);
    if (coordinator && !config.recruits.some((r) => r.profile === profile) && memberLimit(config)) {
      studio.problem = 'Select up to eight accounts in Worker access.';
      return;
    }
    if (handoff) {
      config.coordinate = true;
      grant(config, profile, true);
      address(room.lead);
      return;
    }
    const selected = snapshot(config, [...names, profile]);
    selected.recruits = [...selected.recruits];
    if (coordinator && (studio.current?.scope || profile === names[0])) grant(selected, profile);
    const accepted = await studio.post({
      kind: 'post',
      lead: room.lead,
      targets: [{ kind: 'spawn', profile }],
      text: null,
      ...step(selected, coordinator || !!room.team),
    });
    if (accepted) {
      config.recruits = selected.recruits;
      const [added] = accepted.sessions;
      if (added && !message) address(added);
      pinned = true;
    }
  }
  async function openClaude(profile: string) {
    if (!studio.ready || studio.locked) throw Error('Wait for the current action.');
    studio.connecting = true;
    try {
      const scope = studio.current?.scope;
      if (!scope || !studio.direct.some((p) => p.name === profile))
        throw Error('Check the selected Claude Code account.');
      const folder = await setup.folder(scope);
      const choices = config?.recruits.find((r) => r.profile === profile && r.handoff)?.settings;
      await setup.claude(
        profile,
        'new',
        null,
        folder ? room.lead : null,
        claudeSettings(choices ?? {}),
      );
    } finally {
      studio.connecting = false;
    }
  }
  async function share(assignment: number, text: string) {
    if (!leadOpen || !studio.ready) throw Error('The lead is unavailable.');
    const sent = await studio.post({
      kind: 'post',
      lead: room.lead,
      targets: [{ kind: 'member', session: room.lead }],
      text,
      step: { kind: 'report', assignment },
    });
    if (!sent) throw Error('Report could not be confirmed.');
    pinned = true;
  }
  async function send() {
    if (!enabled || !config) return;
    const sent = await studio.post({
      kind: 'post',
      lead: room.lead,
      targets: recipients.map((m) => ({ kind: 'member', session: m.session })),
      text: message,
      ...(summary
        ? { step: { kind: 'user' as const, config: snapshot(config, names), summary_only: true } }
        : step(snapshot(config, names), coordinator || !!room.team)),
    });
    if (sent) {
      setDraft('', recipient, draft?.audience);
      pinned = true;
      await tick();
      input?.focus();
    }
  }
  function prepare(text: string, session: string) {
    if (message || !studio.ready) return;
    setDraft(text, session, undefined, session === room.lead);
    // The new draft is the only copy. Never transmit or overwrite an
    // existing draft as a consequence of rendering a provider response.
    if (studio.before !== null) studio.history(null);
    showChat();
  }

  function bottom() {
    if (feed) feed.scrollTop = feed.scrollHeight;
  }
  // Follow streaming text only while the reader is at the bottom.
  $effect(() => {
    if (visible && chatWidth && room.posts.length && pinned && studio.before === null)
      void tick().then(bottom);
  });
</script>

<div
  class={[
    'chat-layout',
    { 'chat-only': narrow && visible, resizing: handle !== undefined, paused: studio.pauseMotion },
  ]}
  bind:this={layout}
  {@attach measure}
>
  <Team
    {studio}
    {room}
    message={address}
    {add}
    bind:config
    showChat={visible ? undefined : showChat}
  />
  {#if !narrow && visible}
    <div
      class="width-handle"
      role="slider"
      aria-label="Chat width"
      aria-controls="session-chat"
      aria-valuenow={chatWidth}
      aria-valuetext={chatWidth + ' pixels'}
      aria-valuemin="320"
      aria-valuemax={Math.round(width - 360)}
      tabindex="0"
      title="Drag to resize chat. Double-click to reset."
      onkeydown={keySize}
      onpointerdown={(e) => {
        if (e.isPrimary && e.button === 0) {
          handle = e.pointerId;
          e.currentTarget.setPointerCapture(e.pointerId);
        }
      }}
      onpointermove={resize}
      onlostpointercapture={() => (handle = undefined)}
      ondblclick={() => (studio.chatWidth = undefined)}
    ></div>
  {/if}
  <section
    id="session-chat"
    class="conversation"
    aria-label="Session chat"
    hidden={!visible}
    style:width={narrow ? '100%' : chatWidth + 'px'}
  >
    <div class="chat-title">
      <h2><Icon name="message" size={17} />Chat</h2>
      <span class="lead-label"><Icon name="lead" size={14} />Lead</span>
      <span class="lead-name">
        {row(room.lead)?.profile ?? providerName(row(room.lead)?.provider ?? '')}
      </span>
      <button
        class="icon-button chat-toggle"
        aria-label={narrow ? 'Show team map' : 'Hide chat'}
        title={narrow ? 'Show team map' : 'Hide chat'}
        onclick={hideChat}
      >
        <Icon name={narrow ? 'map' : 'panel'} size={18} />
      </button>
    </div>
    <div
      class="messages"
      bind:this={feed}
      onscroll={() => (pinned = feed.scrollHeight - feed.scrollTop - feed.clientHeight < 64)}
    >
      <div class="message-stack">
        {#if older > 0}
          <button
            class="link older"
            disabled={studio.updating || studio.locked}
            onclick={() => {
              pinned = false;
              studio.history(older);
              feed.scrollTop = 0;
            }}
          >
            <Icon name="clock" size={14} />Earlier posts ({older})
          </button>
        {/if}
        {#if !room.posts.some((p) => p.text) && !older}
          <div class="chat-empty">
            <Icon name="message" size={28} />
            <h2>Your team is ready</h2>
            <p>Message the lead, a worker or everyone. Each harness keeps its own conversation.</p>
          </div>
        {/if}
        {#each room.posts as post (post.offset)}
          {#if post.step?.kind === 'handoff' && post.text}
            {const handoff = $derived(post.step)}
            <Handoff
              profile={handoff.profile}
              brief={post.text}
              disabled={!studio.ready || !leadOpen || studio.locked}
              submitted={room.team?.reported.includes(post.offset) ?? false}
              open={() => openClaude(handoff.profile)}
              report={(text) => share(post.offset, text)}
            />
          {:else if !post.text}
            <p class="joined">
              <Icon name="people" size={15} />
              {post.deliveries.map((d) => alias(d.session)).join(', ')} joined
            </p>
          {:else}
            {const plan = $derived(planFor(post))}
            {const addressed = $derived(post.deliveries.filter((d) => d.status !== 'added'))}
            <article class="chat-post">
              {#if post.step?.kind === 'assignment'}
                <details class="sent-job" open>
                  <summary>
                    <Icon name="lead" size={14} />Lead assigned {addressed
                      .map((d) => alias(d.session))
                      .join(', ')}
                  </summary>
                  <p class="plain">{post.text}</p>
                </details>
              {:else if post.step?.kind === 'review'}
                <p class="joined">
                  <Icon name="network" size={15} />Worker reports prepared for the lead
                </p>
              {:else}
                <div class="author user-author">
                  <strong>
                    {post.step?.kind === 'report' ? 'You · Shared Claude report' : 'You'}
                  </strong><span>
                    to {addressed.map((d) => alias(d.session)).join(', ')}
                  </span>
                  <time datetime={new Date(post.created_ms).toISOString()}>
                    {stamp.format(post.created_ms)}
                  </time>
                </div>
                <div class="user-message plain">{plan?.objective ?? post.text}</div>
                {#if plan}<details class="planning-note user-brief">
                    <summary>Lead plans first · View sent instructions</summary>
                    <p class="plain">{post.text}</p>
                  </details>{/if}
              {/if}
              {#each addressed as d (d.session)}
                {const owner = $derived(row(d.session))}
                {const live = $derived(d.status === 'running')}
                <section class="answer" aria-label={alias(d.session)}>
                  <div class="author">
                    <HarnessMark provider={owner?.provider ?? ''} />
                    <strong>{alias(d.session)}</strong>
                    <span class={['state', tone(d.status), { pulsing: live }]}>
                      <i class="dot"></i>{label(d.status)}
                    </span>
                  </div>
                  <div class="answer-body">
                    {#if d.subagents}
                      <div
                        class={[
                          'subtree-label',
                          { attention: d.status === 'subagents_incomplete' },
                        ]}
                      >
                        <Icon name="branch" size={14} />{subagentSummary(d.subagents)}
                      </div>
                    {/if}
                    {#if plan?.tasks && d.session === room.lead}
                      <div class="suggestions">
                        <strong>Suggested assignments</strong>
                        <p class="hint">
                          Review each draft before sending it. Workers cannot see the rest of this
                          chat.
                        </p>
                        {#each plan.tasks as suggestion (suggestion.session)}
                          <div class="suggestion">
                            <strong>{alias(suggestion.session)}</strong>
                            <p class="plain">{suggestion.text}</p>
                            <button
                              class="link"
                              disabled={!!message ||
                                !studio.ready ||
                                !open.some((m) => m.session === suggestion.session)}
                              aria-label={'Draft assignment for ' + alias(suggestion.session)}
                              onclick={() => prepare(suggestion.text, suggestion.session)}
                            >
                              Review draft<Icon name="arrow" size={14} />
                            </button>
                          </div>
                        {/each}
                        <details class="planning-note">
                          <summary>Original reply</summary>
                          <p class="plain">{d.body}</p>
                        </details>
                      </div>
                    {:else if d.body}
                      {#if live || hasReply(d)}
                        <Reply body={d.body} />
                      {:else}
                        <p class="plain">{d.body}</p>
                      {/if}
                      {#if plan && d.status === 'completed'}
                        <p class="hint">
                          No separate assignments found. Select a worker below to write your own.
                        </p>
                      {/if}
                    {/if}
                    {#if live && !d.body}
                      <p class="hint">
                        {room.members.find((m) => m.session === d.session)?.activity ??
                          'Waiting for provider output…'}
                      </p>
                    {:else if d.status === 'queued'}
                      <div class="queued-action">
                        <span>Waiting for the next available turn</span>
                        <button
                          class="link"
                          disabled={!studio.ready}
                          onclick={() =>
                            studio.post({
                              kind: 'withdraw',
                              lead: room.lead,
                              offset: post.offset,
                              session: d.session,
                            })}
                        >
                          Withdraw
                        </button>
                      </div>
                    {:else if d.status === 'unsent'}
                      <div class="queued-action">
                        <span>
                          Not sent. This session closed, the service restarted or a limit was
                          reached.
                        </span>
                        {#if !message && (!post.step || post.step.kind === 'user') && open.some((m) => m.session === d.session)}
                          <button
                            class="link"
                            onclick={() => {
                              address(d.session);
                              setDraft(
                                post.text ?? '',
                                d.session,
                                undefined,
                                post.step?.kind === 'user' && !!post.step.summary_only,
                              );
                            }}
                          >
                            Restore draft
                          </button>
                        {/if}
                      </div>
                    {:else if hasReply(d) && d.session !== room.lead && d.body && leadOpen}
                      <button
                        class="link quote"
                        title="Prepare an editable draft. Nothing is sent until you press Send."
                        disabled={!!message || !studio.ready}
                        onclick={() => prepare(summaryDraft([d], alias), room.lead)}
                      >
                        <Icon name="quote" size={14} />Quote for lead
                      </button>
                    {/if}
                  </div>
                </section>
              {/each}
            </article>
          {/if}
        {/each}
      </div>
    </div>
    <div class="reply-area">
      {#if pending.length && leadOpen}
        <button
          class="link consolidate"
          disabled={studio.updating || studio.locked}
          onclick={() => {
            const offset = pending.at(-1);
            if (offset !== undefined) {
              locating = offset;
              studio.history(offset + 1);
            }
          }}
        >
          <Icon name="clock" size={14} />Review earlier Claude handoff ({pending.length} pending)
        </button>
      {/if}
      {#if studio.before !== null}
        <button
          class="primary"
          disabled={studio.updating || studio.locked}
          onclick={() => {
            pinned = true;
            studio.history(null);
          }}
        >
          Back to latest<Icon name="down" />
        </button>
      {:else if !open.length}
        <div class="closed">
          <p>All sessions in this chat are closed. The history remains available.</p>
          <button class="primary" onclick={() => studio.navigate('new')}>
            Start a new session
          </button>
        </div>
      {:else}
        {#if leadOpen && !auto && replies.length > 1 && !message}
          <button
            class="link consolidate"
            disabled={!studio.ready}
            title="Use the latest completed reply per worker on this page. Review the draft before sending."
            onclick={() => prepare(summaryDraft(replies, alias), room.lead)}
          >
            <Icon name="lead" size={15} />Draft a summary request for the lead · {replies.length} replies
          </button>
        {/if}
        <form
          class="compose-panel"
          onsubmit={(e) => {
            e.preventDefault();
            void send();
          }}
        >
          <textarea
            rows={message.length > 140 || message.includes('\n') ? 5 : 2}
            aria-label="Message"
            bind:this={input}
            placeholder={auto
              ? 'Describe the work. The lead will choose workers…'
              : 'Send a message or a follow-up…'}
            disabled={studio.posting}
            value={message}
            oninput={(e) => setDraft(e.currentTarget.value, recipient, draft?.audience, summary)}
            onkeydown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
                e.preventDefault();
                void send();
              }
            }}></textarea>
          <div class="compose-bar">
            <label class="to-picker">
              <span>To</span>
              <select
                aria-label="Send to"
                value={changed ? '' : recipient}
                disabled={studio.posting}
                onchange={(event) => address(event.currentTarget.value)}
              >
                {#if changed}<option value="" disabled>Team changed · choose again</option>{/if}
                {#each room.members as m (m.session)}
                  <option value={m.session} disabled={!open.some((o) => o.session === m.session)}>
                    {alias(m.session)}
                  </option>
                {/each}
                {#if open.length > 1}<option value="everyone">
                    Everyone open ({open.length})
                  </option>{/if}
              </select>
            </label>
            <button class="primary" type="submit" disabled={!enabled}>
              {queueing ? 'Queue' : 'Send'}<Icon name="send" size={15} />
            </button>
          </div>
        </form>
        {#if issue}<p class="invalid" role="alert">{issue}</p>
        {:else}
          <p class="composer-hint">
            {!recipients.length
              ? 'Choose an open recipient.'
              : summary
                ? 'Summary only. The lead cannot assign new work from this message.'
                : queueing
                  ? 'Busy agents receive this on their next turn.'
                  : recipient === 'everyone'
                    ? 'Every open member receives your message separately.'
                    : auto
                      ? 'The lead can delegate to ' +
                        config?.recruits
                          .map((r) => r.profile + (r.handoff ? ' (manual)' : ''))
                          .join(', ') +
                        '. Reports return here.'
                      : 'Only your selected agent receives this message.'}
          </p>
        {/if}
      {/if}
    </div>
  </section>
</div>
