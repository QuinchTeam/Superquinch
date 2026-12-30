import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import App from './App.svelte';
import type { Proposal } from './native';

afterEach(() => {
  cleanup();
  clearMocks();
});

const button = (name: string) => screen.findByRole('button', { name });

function deferred<T>() {
  let resolve!: (result: T) => void;
  let reject!: (reason: string) => void;
  const promise = new Promise<T>((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

async function reviewCodex(signIn?: (command: string, args: unknown) => unknown) {
  const user = userEvent.setup();
  const saved = {
    name: 'personal',
    provider: 'codex',
    binary: '/test/codex',
    workspace: '/test/workspace',
    home: '/test/private',
    claude_key_file: null,
    approvals: false,
    sha256: '1'.repeat(64),
  };
  const proposals: Proposal[] = [];
  const connect = vi.fn();
  let configured = false;
  let registered = false;
  mockIPC((cmd, args) => {
    switch (cmd) {
      case 'desktop_appearance':
        return 'dark';
      case 'dashboard_read':
        return {
          brand: 'Superquinch',
          pid: 11,
          cursor: 0,
          profiles: registered ? [saved] : [],
          sessions: [],
          events: [],
          selected: null,
          earlier: false,
        };
      case 'chat_read':
        return { chats: [], selected: null };
      case 'harness_configured':
        return configured ? [saved] : [];
      case 'harness_scan':
        return {
          providers: [{ provider: 'codex', candidates: [{ kind: 'file', path: saved.binary }] }],
        };
      case 'harness_pick':
        return saved.workspace;
      case 'harness_review':
        proposals.push((args as { proposal: Proposal }).proposal);
        return {
          ...saved,
          id: 'review-' + proposals.length,
          resolved_binary: saved.binary,
          existing: configured,
          create_home: !configured,
          expected_version: '0.169.0',
        };
      case 'harness_connect':
        configured = true;
        connect(args);
        registered = true;
        return { ...saved, version: '0.169.0' };
      default:
        if (signIn) return signIn(cmd, args);
        throw Error(cmd);
    }
  });
  render(App);
  await user.click(await button('Connect Codex'));
  await user.click(await button('Browse for project'));
  const name = screen.getByLabelText('Profile name');
  await user.clear(name);
  await user.type(name, '  personal  ');
  await user.click(await button('Review connection'));
  return { user, proposals, connect };
}

test('the first session uses the registered name after trimming a pasted profile name', async () => {
  const { user, proposals } = await reviewCodex();
  expect(proposals[0]?.name).toBe('personal');
  await user.click(await button('Trust and connect'));
  await screen.findByText('Profile registered');
  await user.click(screen.getAllByRole('button', { name: 'New session' }).at(-1)!);
  const lead = await screen.findByRole('combobox', { name: 'Lead harness' });
  expect((lead as HTMLSelectElement).value).toBe('personal');
  expect((await button('Start session')).hasAttribute('disabled')).toBe(false);
});

test('registration failure reloads the saved home and requires a new review before retry', async () => {
  const { user, proposals, connect } = await reviewCodex();
  connect.mockImplementationOnce(() => {
    throw 'Configuration saved. Registration could not be verified.';
  });
  await user.click(await button('Trust and connect'));
  await screen.findByRole('alert');
  expect(screen.queryByRole('button', { name: 'Trust and connect' })).toBeNull();
  expect(screen.getByDisplayValue('/test/private').hasAttribute('disabled')).toBe(true);
  await user.click(await button('Review connection'));
  expect(proposals[1]?.home).toBe('/test/private');
  await user.click(await button('Trust and connect'));
  await screen.findByText('Profile registered');
  expect(connect.mock.calls).toEqual([[{ id: 'review-1' }], [{ id: 'review-2' }]]);
});

test('failed cancellation keeps polling and a late action cannot change the next sign-in', async () => {
  const first = deferred<void>();
  const second = deferred<void>();
  const prompt = deferred<{ code: string; url: string }>();
  const oldCancel = deferred<void>();
  const login = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
  const cancel = vi
    .fn()
    .mockRejectedValueOnce('Cancel failed.')
    .mockReturnValueOnce(oldCancel.promise);
  const { user } = await reviewCodex((cmd, args) => {
    if (cmd === 'harness_login') return login(args);
    if (cmd === 'harness_cancel') return cancel(args);
    if (cmd === 'harness_challenge') return login.mock.calls.length === 1 ? prompt.promise : null;
    throw Error(cmd);
  });
  await user.click(await button('Trust and connect'));
  await user.click(await button('Sign in with ChatGPT'));
  await user.click(await button('Cancel sign-in'));
  await screen.findByText('Cancel failed.');
  prompt.resolve({ code: 'FIXTURE-ONLY', url: 'https://auth.openai.com/codex/device' });
  await screen.findByText('FIXTURE-ONLY');
  await user.click(await button('Cancel sign-in'));
  first.reject('Sign-in cancelled.');
  await screen.findByText('Sign-in cancelled.');
  expect(screen.queryByText('FIXTURE-ONLY')).toBeNull();
  await user.click(await button('Sign in with ChatGPT'));
  expect(login.mock.calls[1]).not.toEqual(login.mock.calls[0]);
  expect(cancel.mock.calls[1]).toEqual(login.mock.calls[0]);
  oldCancel.reject('Late cancellation.');
  second.resolve();
  await screen.findByText(/provider confirmed sign-in/);
  expect(screen.queryByRole('alert')).toBeNull();
});
