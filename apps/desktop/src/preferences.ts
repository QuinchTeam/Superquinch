// Requested choices are separate from the settings a running agent reports.
export interface Preference {
  model?: string;
  effort?: string;
  speed?: 'standard' | 'fast';
  subagents?: 'auto' | 'off' | { require: number };
  subagent_model?: string;
  subagent_effort?: string;
}

export interface ModelChoice {
  id: string;
  efforts: string[];
  default_effort?: string;
  tiers: string[];
  is_default: boolean;
}

export const claudeModels = ['sonnet', 'opus', 'haiku', 'fable'] as const;
export const claudeEfforts = ['low', 'medium', 'high', 'xhigh', 'max'] as const;

export interface ClaudeSettings {
  model?: (typeof claudeModels)[number];
  effort?: (typeof claudeEfforts)[number];
  subagents?: 'auto' | 'off';
  subagentModel?: ClaudeSettings['model'];
  subagentEffort?: ClaudeSettings['effort'];
}

function choice<T extends string>(value: string, allowed: readonly T[]): T {
  const option = allowed.find((entry) => entry === value);
  if (!option) throw new Error('Choose a supported Claude Code setting.');
  return option;
}

export function claudeSettings(p: Preference): ClaudeSettings | undefined {
  const settings: ClaudeSettings = {};
  if (typeof p.subagents === 'object') throw new Error('Only Codex workers can require subagents.');
  if (p.model) settings.model = choice(p.model, claudeModels);
  if (p.effort) settings.effort = choice(p.effort, claudeEfforts);
  if (p.subagents === 'off') {
    settings.subagents = 'off';
  } else {
    if (p.subagent_model) settings.subagentModel = choice(p.subagent_model, claudeModels);
    if (p.subagent_effort) settings.subagentEffort = choice(p.subagent_effort, claudeEfforts);
  }
  return Object.keys(settings).length ? settings : undefined;
}

// HTML patterns use Unicode sets, where the hyphen needs escaping.
export const settingPattern = '[A-Za-z0-9][A-Za-z0-9._\\x2d]{0,95}';
const settingId = new RegExp('^' + settingPattern + '$');
export function validSetting(value: string): boolean {
  return settingId.test(value);
}

export function validModels(p: Preference): boolean {
  return [p.model, p.subagent_model].every((id) => !id || validSetting(id));
}

export function supportsFast(model?: ModelChoice): boolean {
  return model?.tiers.some((tier) => tier === 'priority' || tier === 'fast') ?? false;
}

export function displayChoice(value: string): string {
  return value === 'xhigh' ? 'Extra high' : value.charAt(0).toUpperCase() + value.slice(1);
}

export function preferenceSummary(p: Preference, claude: boolean, lead: boolean): string {
  if (!validModels(p)) return 'Invalid model ID';
  const model = (id: string) => (claude ? displayChoice(id) : id);
  const label = [
    p.model && model(p.model),
    p.effort && displayChoice(p.effort),
    !claude && p.speed && displayChoice(p.speed),
  ];
  if (!lead && !claude && typeof p.subagents === 'object')
    label.push('Require ' + p.subagents.require);
  if (!lead && p.subagents === 'off') label.push('Subagents off');
  else if (!lead && (p.subagent_model || p.subagent_effort)) {
    label.push('Subagents ' + (p.subagent_model ? model(p.subagent_model) : 'default'));
    if (p.subagent_effort) label.push(displayChoice(p.subagent_effort));
  }
  return label.filter(Boolean).join(' · ') || 'Model & settings';
}
