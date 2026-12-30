// Mirrors crates/dashboard/src/view.rs. Only this module may invoke the host.
import { invoke } from '@tauri-apps/api/core';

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
