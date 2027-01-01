import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { cleanup, render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { checkStructure } from './accessibility.test-support';
import { setup } from './native';
import { claudeSettings, validSetting } from './preferences';
import TurnControls from './TurnControls.svelte';

afterEach(() => {
  cleanup();
  clearMocks();
});

const models = [
  {
    id: 'alpha',
    efforts: ['low', 'ultra'],
    default_effort: 'low',
    tiers: ['priority'],
    is_default: true,
  },
  { id: 'beta', efforts: ['high'], tiers: [], is_default: false },
  { id: 'fast-alias', efforts: ['medium'], tiers: ['fast'], is_default: false },
];

test('model identifiers use the same bounded alphabet as the adapter', () => {
  for (const id of ['a', 'gpt-6.1_luna', 'A'.repeat(96)]) expect(validSetting(id)).toBe(true);
  for (const id of [
    '',
    '..',
    '_bad',
    '--flag',
    'two words',
    'a/b',
    'abc\n',
    '好',
    'z'.repeat(97),
  ]) {
    expect(validSetting(id)).toBe(false);
  }
});

test('an empty launch keeps the existing wire shape and Claude only receives supported fields', async () => {
  const call = vi.fn();
  mockIPC((command, args) => call(command, args));
  await setup.claude('work', 'resume', null, null, claudeSettings({}));
  expect(call).toHaveBeenLastCalledWith('claude_open', {
    name: 'work',
    operation: 'resume',
    selection: null,
    lead: null,
  });
  const prefs = {
    model: 'sonnet',
    effort: 'high',
    speed: 'fast',
    subagent_model: 'haiku',
    subagent_effort: 'low',
  } as const;
  await setup.claude('work', 'new', null, 'room', claudeSettings(prefs));
  expect(call).toHaveBeenLastCalledWith('claude_open', {
    name: 'work',
    operation: 'new',
    selection: null,
    lead: 'room',
    settings: { model: 'sonnet', effort: 'high', subagentModel: 'haiku', subagentEffort: 'low' },
  });
  expect(claudeSettings({ ...prefs, subagents: 'off' })).toEqual({
    model: 'sonnet',
    effort: 'high',
    subagents: 'off',
  });
  expect(() => claudeSettings({ model: '--print' })).toThrow(/supported Claude/);
  expect(() => claudeSettings({ subagent_effort: 'ultra' })).toThrow(/supported Claude/);
  expect(call).toHaveBeenCalledTimes(2);
});

test('Codex discovery is explicit and resets unsupported effort and Fast on a model change', async () => {
  const user = userEvent.setup();
  const call = vi.fn(() => models);
  mockIPC(call);
  render(TurnControls, { profile: 'work', provider: 'codex', lead: true });
  await user.click(screen.getByText('Model & settings'));
  expect(call).not.toHaveBeenCalled();
  expect(screen.queryByText('Subagents')).toBeNull();
  expect(screen.queryByRole('option', { name: 'Fast' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Load models' }));
  expect(call).toHaveBeenCalledTimes(1);
  expect(call).toHaveBeenCalledWith('harness_models', { profile: 'work', provider: 'codex' });
  const model = await screen.findByRole('combobox', { name: 'Model' });
  await user.selectOptions(model, 'alpha');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Reasoning effort' }), 'ultra');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Speed' }), 'fast');
  expect(screen.getByText(/Fast can use/i)).toBeTruthy();
  expect(screen.getByText(/alpha · Ultra · Fast/)).toBeTruthy();
  await user.selectOptions(model, 'beta');
  expect(screen.queryByRole('option', { name: 'Fast' })).toBeNull();
  expect(screen.queryByRole('option', { name: 'Ultra' })).toBeNull();
  expect((screen.getByRole('combobox', { name: 'Speed' }) as HTMLSelectElement).value).toBe('');
  await user.selectOptions(model, 'fast-alias');
  expect(screen.getByRole('option', { name: 'Fast' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Reset settings' }));
  expect(screen.getByText('Model & settings')).toBeTruthy();
});

test('Claude worker controls toggle subagent defaults without making any native request', async () => {
  const user = userEvent.setup();
  const call = vi.fn();
  mockIPC(call);
  render(TurnControls, { profile: 'private', provider: 'claude', lead: false });
  await user.click(screen.getByText('Model & settings'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Model' }), 'sonnet');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Reasoning effort' }), 'xhigh');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagent model' }), 'haiku');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagent effort' }), 'low');
  expect(screen.getByText(/Sonnet · Extra high · Subagents Haiku · Low/)).toBeTruthy();
  expect(screen.queryByRole('option', { name: 'Require 4' })).toBeNull();
  expect(screen.queryByRole('combobox', { name: 'Speed' })).toBeNull();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagents' }), 'off');
  expect(screen.queryByRole('combobox', { name: 'Subagent model' })).toBeNull();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Subagents' }), 'auto');
  expect(
    (screen.getByRole('combobox', { name: 'Subagent model' }) as HTMLSelectElement).value,
  ).toBe('');
  expect(call).not.toHaveBeenCalled();
});

test('only Codex workers can require a count and resetting it keeps the model preference', async () => {
  const user = userEvent.setup();
  render(TurnControls, {
    provider: 'codex',
    profile: 'work',
    settings: { subagent_model: 'terra' },
  });
  await user.click(screen.getByText('Requested · Subagents terra'));
  const mode = screen.getByRole('combobox', { name: 'Subagents' });
  await user.selectOptions(mode, screen.getByRole('option', { name: 'Require 4' }));
  expect(screen.getByText('Requested · Require 4 · Subagents terra')).toBeTruthy();
  expect(screen.getByText(/additional usage/i)).toBeTruthy();
  await user.selectOptions(mode, 'auto');
  expect(screen.getByText('Requested · Subagents terra')).toBeTruthy();
  await user.selectOptions(mode, screen.getByRole('option', { name: 'Require 1' }));
  await user.selectOptions(mode, 'off');
  expect(screen.getByText('Requested · Subagents off')).toBeTruthy();
  expect(screen.queryByRole('textbox', { name: 'Subagent model ID' })).toBeNull();
});

test('custom model IDs remain usable when model discovery fails without exposing raw diagnostics', async () => {
  const user = userEvent.setup();
  mockIPC(() => {
    throw new Error('private diagnostic');
  });
  render(TurnControls, { profile: 'work', provider: 'codex' });
  await user.click(screen.getByText('Model & settings'));
  await user.click(screen.getByRole('button', { name: 'Load models' }));
  expect(await screen.findByRole('status')).toBeTruthy();
  expect(screen.queryByText(/private diagnostic/)).toBeNull();
  const field = screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement;
  await user.type(field, 'my-model.1');
  expect(field.checkValidity()).toBe(true);
  expect(screen.getByText('Requested · my-model.1')).toBeTruthy();
  await user.type(field, '/bad');
  expect(field.checkValidity()).toBe(false);
  expect(screen.queryByText(/my-model\.1\/bad/)).toBeNull();
  await user.clear(field);
  await user.type(screen.getByRole('textbox', { name: 'Subagent model ID' }), 'sub-1');
  expect(screen.getByText('Requested · Subagents sub-1')).toBeTruthy();
  await checkStructure();
});

test('a delayed model response cannot replace a different profile’s choices', async () => {
  const user = userEvent.setup();
  let complete: (catalog: typeof models) => void = () => {};
  const delayed = new Promise<typeof models>((resolve) => (complete = resolve));
  mockIPC((_cmd, args) =>
    (args as { profile: string }).profile === 'one' ? delayed : [models[1]],
  );
  const { rerender } = render(TurnControls, { profile: 'one', provider: 'codex', lead: true });
  await user.click(screen.getByText('Model & settings'));
  await user.click(screen.getByRole('button', { name: 'Load models' }));
  await rerender({ profile: 'two', provider: 'codex', lead: true });
  await user.click(screen.getByRole('button', { name: 'Load models' }));
  expect(await screen.findByRole('option', { name: 'beta' })).toBeTruthy();
  complete(models);
  await user.selectOptions(screen.getByRole('combobox', { name: 'Model' }), 'beta');
  expect(screen.queryByRole('option', { name: 'alpha' })).toBeNull();
  await rerender({ profile: 'managed', provider: 'unknown', lead: true });
  expect(screen.getByText(/managed by the provider/)).toBeTruthy();
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByRole('button')).toBeNull();
});

test('a locked picker keeps the requested values visible without loading the catalog', async () => {
  const user = userEvent.setup();
  const call = vi.fn();
  mockIPC(call);
  render(TurnControls, {
    profile: 'paused',
    provider: 'codex',
    disabled: true,
    settings: { model: 'cached', subagents: 'off' },
  });
  await user.click(screen.getByText('Requested · cached · Subagents off'));
  await user.click(screen.getByRole('button', { name: 'Load models' }));
  await user.click(screen.getByRole('button', { name: 'Reset settings' }));
  expect(screen.getByText('Requested · cached · Subagents off')).toBeTruthy();
  expect(call).not.toHaveBeenCalled();
});

test('Antigravity requests only advertised model and thinking choices without changing tool policy', async () => {
  const user = userEvent.setup();
  const call = vi
    .fn()
    .mockResolvedValueOnce(null)
    .mockResolvedValue([
      { id: 'gem-a', efforts: ['low', 'high'], default_effort: 'low', tiers: [], is_default: true },
      { id: 'gem-b', efforts: [], tiers: [], is_default: false },
    ]);
  mockIPC(call);
  render(TurnControls, { profile: 'google', provider: 'antigravity' });
  await user.click(screen.getByText('Model & settings'));
  expect(call).not.toHaveBeenCalled();
  expect(screen.getByText(/empty session/)).toBeDefined();
  const load = screen.getByRole('button', { name: 'Load models' });
  await user.click(load);
  expect(screen.queryByText(/list unavailable/)).toBeNull();
  expect(call).toHaveBeenCalledWith('harness_models', {
    profile: 'google',
    provider: 'antigravity',
  });
  await user.click(load);
  const picker = await screen.findByRole('combobox', { name: 'Model' });
  await user.selectOptions(picker, 'gem-a');
  const effort = screen.getByRole('combobox', { name: 'Thinking level' });
  await user.selectOptions(effort, 'high');
  expect(screen.getByText('Requested · gem-a · High')).toBeTruthy();
  expect(screen.queryByRole('option', { name: 'Extra' })).toBeNull();
  await user.selectOptions(picker, 'gem-b');
  expect(screen.getByText('Requested · gem-b')).toBeTruthy();
  expect(screen.queryByRole('combobox', { name: /Speed|Subagents|Mode$/ })).toBeNull();
  await checkStructure();
});
