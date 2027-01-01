// Mirrors crates/dashboard/src/view.rs. Only this module may invoke the host.
import { invoke } from '@tauri-apps/api/core';
import type { ClaudeSettings, ModelChoice, Preference } from './preferences';

export interface Session {
  id: string;
  profile: string;
  provider: string;
  parent: string | null;
  depth: number;
  state: string;
  task: string | null;
  running: boolean;
  pending: boolean;
  queued: number;
  editor: boolean;
}

export interface Approval {
  id: string;
  task: string;
  tool: string;
  workspace: string;
  arguments: string;
  remaining_ms: number;
}

export interface PlanControl {
  id: string;
  paused: boolean;
  revision: number;
  can_change: boolean;
  affected: string[];
}

export interface Workspace {
  task: string;
  repository: string;
  branch: string;
  state: string;
  can_diff: boolean;
}

export interface Detail {
  id: string;
  can_interrupt: boolean;
  can_steer: boolean;
  can_cancel: boolean;
  can_arm: boolean;
  armed: boolean;
  approval: Approval | null;
  plan: PlanControl | null;
  metrics: { label: string; value: string }[];
  activity: string[];
  assignments: string[];
  checks: string[];
  workspaces: Workspace[];
}

export interface JournalEntry {
  cursor: number;
  kind: string;
  title: string;
  detail: string;
}

export interface Snapshot {
  brand: string;
  pid: number;
  cursor: number;
  profiles: { name: string; provider: string }[];
  sessions: Session[];
  selected: Detail | null;
  events: JournalEntry[];
  earlier: boolean;
}

export interface Patch {
  session: string;
  task: string;
  staged: string;
  unstaged: string;
  committed: string;
  truncated: boolean;
}

export interface PlanAction {
  kind: 'control_plan';
  session: string;
  plan: string;
  cursor: number;
  revision: number;
  paused: boolean;
}

export type Action =
  | PlanAction
  | { kind: 'cancel'; session: string; cursor: number }
  | { kind: 'interrupt'; session: string; task: string }
  | { kind: 'steer'; session: string; task: string; text: string }
  | { kind: 'arm'; session: string }
  | { kind: 'decide'; session: string; task: string; id: string; allow: boolean };

export const read = (selected: string | null) => invoke<Snapshot>('dashboard_read', { selected });
export const act = (action: Action) => invoke<string>('dashboard_act', { action });
export const diff = (session: string, task: string) =>
  invoke<Patch>('dashboard_diff', { session, task });

export type Provider = 'codex' | 'claude' | 'antigravity';
export type Profile = Snapshot['profiles'][number];
export type Theme = 'dark' | 'light';
export interface Candidate {
  path: string;
  kind: 'file' | 'link';
}
export interface Inventory {
  providers: { provider: Provider; candidates: Candidate[] }[];
}
export interface Configured {
  name: string;
  provider: Provider;
  binary: string;
  direct: boolean;
  approvals: boolean;
  sha256: string | null;
}
export interface Proposal {
  provider: Provider;
  name: string;
  binary: string;
}
export interface ProjectChoice {
  id: string;
  path: string;
}
export type ClaudeIntent = 'sign_in' | 'check' | 'new' | 'resume';
export interface Preview extends Proposal {
  approvals: boolean;
  id: string;
  existing: boolean;
  resolved_binary: string;
  expected_version: string;
  sha256: string;
}
export interface Connected {
  name: string;
  provider: Provider;
  version: string;
  sha256: string;
}
export interface LoginPrompt {
  url: string | null;
  code: string | null;
}
export const setup = {
  start: () => invoke<number>('service_start'),
  stop: (pid: number, cursor: number) => invoke<boolean>('service_stop', { pid, cursor }),
  upgrade: (pid: number) => invoke<number>('service_upgrade', { pid }),
  appearance: (theme: Theme | null = null) => invoke<Theme>('desktop_appearance', { theme }),
  scan: () => invoke<Inventory>('harness_scan'),
  configured: () => invoke<Configured[]>('harness_configured'),
  pick: () => invoke<string | null>('harness_pick'),
  chooseFolder: () => invoke<ProjectChoice | null>('project_pick'),
  folder: (scope: string) => invoke<string | null>('project_name', { scope }),
  models: (profile: string, provider: 'codex' | 'antigravity') =>
    invoke<ModelChoice[] | null>('harness_models', { profile, provider }),
  claude: (
    name: string,
    operation: ClaudeIntent,
    selection: string | null = null,
    lead: string | null = null,
    settings?: ClaudeSettings,
  ) =>
    invoke<boolean | null>('claude_open', {
      name,
      operation,
      selection,
      lead,
      ...(settings ? { settings } : {}),
    }),
  review: (proposal: Proposal) => invoke<Preview>('harness_review', { proposal }),
  connect: (id: string) => invoke<Connected>('harness_connect', { id }),
  login: (id: string, attempt: number) => invoke<void>('harness_login', { id, attempt }),
  challenge: (id: string, attempt: number) =>
    invoke<LoginPrompt | null>('harness_challenge', { id, attempt }),
  open: (id: string, attempt: number) => invoke<void>('harness_open_device', { id, attempt }),
  cancel: (id: string, attempt: number) => invoke<void>('harness_cancel', { id, attempt }),
};
export interface Settings {
  model?: string;
  reasoning_effort?: string;
  service_tier?: string;
  fast_mode?: string;
}
export interface Agent {
  index: number;
  parent: number | null;
  status: string;
  settings: Settings;
}
export interface Member {
  session: string;
  live: boolean;
  task: string | null;
  approval: boolean;
  preview: string | null;
  agents: Agent[];
  settings: Settings;
  input: string | null;
  output: string | null;
  omitted: number;
  activity: string | null;
}
export interface Delivery {
  session: string;
  spawned: boolean;
  subagents?: { started: number; completed: number; required?: number };
  status:
    | 'added'
    | 'queued'
    | 'running'
    | 'dispatched'
    | 'completed'
    | 'subagents_incomplete'
    | 'failed'
    | 'interrupted'
    | 'unsent'
    | 'withdrawn'
    | 'disconnected';
  task: string | null;
  body: string | null;
}
export interface Recruit {
  profile: string;
  handoff: boolean;
  settings: Preference;
}
export interface TeamConfig {
  coordinate: boolean;
  limit: number;
  members: Preference[];
  recruits: Recruit[];
}
export type TeamRequest =
  | { kind: 'user'; config: TeamConfig; summary_only?: boolean }
  | { kind: 'report'; assignment: number };
export type TeamStep =
  | { kind: 'user'; summary_only?: boolean }
  | { kind: 'assignment' | 'review'; source: number }
  | { kind: 'handoff'; source: number; profile: string }
  | { kind: 'report'; assignment: number };
export interface Post {
  step?: TeamStep | null;
  offset: number;
  created_ms: number;
  text: string | null;
  deliveries: Delivery[];
}
export interface ChatSummary {
  scope?: string;
  lead: string;
  title?: string;
  total: number;
  members: string[];
  updated_ms: number;
  queued: Record<string, number>;
}
export interface Conversation {
  team?: { config: TeamConfig; reported: number[]; pending: number[] } | null;
  lead: string;
  total: number;
  members: Member[];
  posts: Post[];
}
export interface Conversations {
  chats: ChatSummary[];
  selected: Conversation | null;
}
export type Target =
  { kind: 'spawn' | 'join'; profile: string } | { kind: 'member'; session: string };
export type ChatAction =
  | {
      kind: 'post';
      lead: string | null;
      targets: Target[];
      text: string | null;
      title?: string;
      step?: TeamRequest;
    }
  | { kind: 'withdraw'; lead: string; offset: number; session: string };
export const chatRead = (lead: string | null, before: number | null) =>
  invoke<Conversations>('chat_read', { lead, before });
export interface ChatReceipt {
  lead: string;
  sessions: string[];
}
export const chatAct = (action: ChatAction, selection?: string) =>
  invoke<ChatReceipt>('chat_act', selection ? { action, selection } : { action });
