import type { Recruit, TeamConfig, TeamRequest } from './native';
import { validModels, type Preference } from './preferences';

export type Account = { name: string; provider: string; direct?: boolean };

export function recruit(profile: string, handoff = false): Recruit {
  return { profile, handoff, settings: {} };
}

export function initialTeam(lead: Account): TeamConfig {
  const coordinate = lead.provider === 'codex';
  return { coordinate, limit: 3, members: [{}], recruits: coordinate ? [recruit(lead.name)] : [] };
}

export function grant(config: TeamConfig, profile: string, handoff = false) {
  if (!config.recruits.some((r) => r.profile === profile) && config.recruits.length < 8) {
    config.recruits.push(recruit(profile, handoff));
  }
}

export function defaults(config: TeamConfig, name: string): Preference {
  return { ...config.recruits.find((r) => !r.handoff && r.profile === name)?.settings };
}

// Snapshots follow the immutable join order. Incoming automatic workers inherit
// their own account's defaults, never a different member's unsent edits.
export function snapshot(config: TeamConfig, profiles: string[]): TeamConfig {
  return {
    ...config,
    members: profiles.map((name, i) => config.members[i] ?? defaults(config, name)),
  };
}

// A draft may contain a partially typed identifier. Block every submission
// carrying it, including keyboard submits outside the settings panel.
export function settingsIssue(config?: TeamConfig): string {
  if (!config) return '';
  const index = config.members.findIndex((member) => !validModels(member));
  if (index >= 0) return 'Fix the model ID for ' + (index ? 'Worker ' + index : 'the lead') + '.';
  const recruit = config.recruits.find((item) => !validModels(item.settings));
  return recruit ? 'Fix the model ID for ' + recruit.profile + ' in Worker access.' : '';
}

export function step(config: TeamConfig, required = false): { step?: TeamRequest } {
  if (
    !required &&
    !config.coordinate &&
    !config.recruits.length &&
    !config.members.some((p) => Object.keys(p).length)
  )
    return {};
  return { step: { kind: 'user', config } };
}

export function memberLimit(config: TeamConfig) {
  return config.recruits.length >= 8;
}
