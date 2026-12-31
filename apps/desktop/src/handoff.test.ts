import { afterEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { mount, tick, unmount } from 'svelte';
import { fromStore, writable } from 'svelte/store';
import { checkStructure } from './accessibility.test-support';
import Handoff from './Handoff.svelte';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const brief = 'Check **this**\n<img src="https://example.invalid">';
const button = (name: string) => screen.getByRole<HTMLButtonElement>('button', { name });
const draft = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Report for lead' });

function setup() {
  const user = userEvent.setup();
  const write = vi.spyOn(navigator.clipboard, 'writeText');
  const read = vi.spyOn(navigator.clipboard, 'readText');
  const open = vi.fn(async () => {});
  const report = vi.fn<(text: string) => Promise<void>>().mockResolvedValue(undefined);
  const { rerender } = render(Handoff, { profile: 'Review', brief, open, report });
  return { user, open, report, write, read, rerender };
}

test('opening the terminal, copying a literal brief and sending a report are separate actions', async () => {
  const { user, open, report, write, read } = setup();
  const field = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Worker brief' });
  expect(field.value).toBe(brief);
  expect(field.readOnly).toBe(true);
  expect(document.querySelector('img, a')).toBeNull();
  expect(write).not.toHaveBeenCalled();
  expect(open).not.toHaveBeenCalled();
  expect(report).not.toHaveBeenCalled();
  await checkStructure();

  button('Open Claude Code').focus();
  await user.keyboard('{Enter}');
  expect(open.mock.calls).toEqual([[]]);
  expect(write).not.toHaveBeenCalled();
  await user.click(button('Copy brief'));
  expect(write.mock.calls).toEqual([[brief]]);
  expect(draft().value).toBe('');
  await user.type(draft(), 'Reviewed.{Enter}  No changes.');
  expect(report).not.toHaveBeenCalled();
  await user.click(button('Send report to lead'));
  expect(report.mock.calls).toEqual([['Reviewed.\n  No changes.']]);
  expect(read).not.toHaveBeenCalled();
  expect(screen.getByText('Report submitted to lead')).toBeDefined();
  expect(screen.queryByRole('textbox', { name: 'Report for lead' })).toBeNull();
});

test('allows exactly 4,096 UTF-8 bytes and blocks blank or invalid reports', async () => {
  const { user, report } = setup();
  const send = button('Send report to lead');
  for (const value of ['', '   \n ', '\u202ebidi', '😀'.repeat(1024) + 'a']) {
    await fireEvent.input(draft(), { target: { value } });
    expect(send.disabled).toBe(true);
    await user.click(send);
  }
  expect(report).not.toHaveBeenCalled();
  expect(screen.getByRole('alert').textContent).toContain('4,096 UTF-8 bytes');
  await fireEvent.input(draft(), { target: { value: '😀'.repeat(1024) } });
  await user.click(send);
  expect(report).toHaveBeenCalledWith('😀'.repeat(1024));
});

test('keeps the draft and allows an explicit retry after a failed or delayed submission', async () => {
  const { user, report, open } = setup();
  let fail!: () => void;
  report.mockImplementationOnce(
    () =>
      new Promise<void>((_, reject) => {
        fail = () => reject(Error('private diagnostic'));
      }),
  );
  await user.type(draft(), 'Check history first.');
  const send = button('Send report to lead');
  await user.click(send);
  await user.click(send);
  await user.click(button('Open Claude Code'));
  expect(open).not.toHaveBeenCalled();
  expect(report).toHaveBeenCalledTimes(1);
  fail();
  await waitFor(() => expect(send.disabled).toBe(false));
  expect(screen.getByRole('alert').textContent).not.toContain('private diagnostic');
  expect(draft().value).toBe('Check history first.');
  await user.click(send);
  expect(report).toHaveBeenCalledTimes(2);
});

test('handles unavailable clipboard access and a rejected launch without sending anything', async () => {
  const { user, write, open, report, read } = setup();
  write.mockRejectedValueOnce(Error('not permitted'));
  await user.click(button('Copy brief'));
  const field = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Worker brief' });
  expect(document.activeElement).toBe(field);
  expect(field.selectionStart).toBe(0);
  expect(field.selectionEnd).toBe(brief.length);
  open.mockRejectedValueOnce(Error('private diagnostic'));
  await user.click(button('Open Claude Code'));
  expect(screen.getByRole('alert').textContent).not.toContain('private diagnostic');
  expect(report).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
});

test('disabled and already submitted handoffs do not transfer data', async () => {
  const { user, rerender, open, report, write } = setup();
  await user.type(draft(), 'Draft for the first worker.');
  await rerender({ disabled: true });
  for (const control of screen.getAllByRole('button')) await user.click(control);
  await rerender({ disabled: false, profile: 'Another account' });
  expect(draft().value).toBe('');
  await rerender({ submitted: true });
  expect(screen.queryByRole('button', { name: 'Send report to lead' })).toBeNull();
  expect(screen.getByText('Report submitted to lead')).toBeDefined();
  expect(open).not.toHaveBeenCalled();
  expect(report).not.toHaveBeenCalled();
  expect(write).not.toHaveBeenCalled();
});

test('a late submission cannot clear or complete a replacement brief', async () => {
  const { user, rerender, report } = setup();
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => {
    finish = resolve;
  });
  report.mockReturnValueOnce(pending);
  await user.type(draft(), 'First report');
  await user.click(button('Send report to lead'));
  await rerender({ brief: 'Another review' });
  expect(draft().value).toBe('');
  await user.type(draft(), 'Second report');
  finish();
  await pending;
  expect(draft().value).toBe('Second report');
  expect(button('Send report to lead').disabled).toBe(false);
  expect(report.mock.calls).toEqual([['First report']]);
});

test('refreshing the selected chat keeps the draft for an unchanged assignment', async () => {
  const latest = writable({ profile: 'Review', brief });
  const selected = fromStore(latest);
  const component = mount(Handoff, {
    target: document.body,
    props: {
      get profile() {
        return selected.current.profile;
      },
      get brief() {
        return selected.current.brief;
      },
      open: async () => {},
      report: async () => {},
    },
  });
  try {
    await fireEvent.input(draft(), { target: { value: 'Still reviewing' } });
    latest.update((assignment) => ({ ...assignment }));
    await tick();
    expect(draft().value).toBe('Still reviewing');
    latest.set({ profile: 'Review', brief: 'Another task' });
    await tick();
    expect(draft().value).toBe('');
  } finally {
    await unmount(component);
  }
});

test('a withdrawn submission reopens the report editor after a successful send', async () => {
  const { user, rerender, report } = setup();
  await rerender({ submitted: false });
  await user.type(draft(), 'Initial findings');
  await user.click(button('Send report to lead'));
  await rerender({ submitted: true });
  expect(screen.getByText('Report submitted to lead')).toBeDefined();
  await rerender({ submitted: false });
  await user.type(draft(), 'Updated findings');
  await user.click(button('Send report to lead'));
  expect(report.mock.calls).toEqual([['Initial findings'], ['Updated findings']]);
});
