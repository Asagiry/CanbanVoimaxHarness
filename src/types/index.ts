import { StageId } from './domain';
export * from './domain';

export type TaskPriority = 'low' | 'medium' | 'high' | 'critical';

export interface TodoItem {
  id: string;
  content: string;
  status: 'pending' | 'in_progress' | 'completed';
}

export type TaskStatus = 'idle' | 'running' | 'paused' | 'waiting_review' | 'waiting_subtask' | 'waiting_subagent' | 'blocked' | 'done';

export type TaskVerdict = 'NONE' | 'APPROVED' | 'APPROVED_WITH_CAVEATS' | 'CHANGES_REQUESTED';

export interface BoardDef {
  id: string;
  name: string;
  stages: PipelineStage[];
  /** @deprecated Use stages instead */
  columns?: PipelineStage[];
}

export interface TaskInput {
  title: string;
  description?: string;
  stageId?: StageId | string;
  /** @deprecated Use stageId instead */
  columnId?: string;
  boardId?: string;
  model?: string;
  attachments?: string[];
  baseBranch?: string;
  priority?: TaskPriority;
  tags?: string[];
  isSubtask?: boolean;
  parentId?: string;
}

export interface KanbanTask {
  id: string;
  title: string;
  description?: string;
  attachments?: string[];
  createdAt?: number;
  updatedAt?: number;
  completedAt?: number;
  stageEnteredAt?: number;
  priority: TaskPriority;
  stageId: StageId | string;
  /** @deprecated Use stageId instead */
  columnId?: string;
  boardId?: string;
  persona: string;
  branch?: string;
  baseBranch?: string | null;
  worktreePath?: string;
  status: TaskStatus;
  activeStageDuration: number; // in seconds
  stageDurations: Record<string, number>; // stageId -> seconds
  totalElapsed: number; // in seconds
  isTimerRunning: boolean;
  returnsCount: number;
  customFlow?: string[];
  verdict?: TaskVerdict;
  verdictNote?: string;
  model?: string;
  providerId?: string | null;
  reasoningEffort?: string | null;
  parentId?: string;
  subtaskIndex?: number;
  waitingForSubtaskId?: string;
  todos?: TodoItem[];
  tags?: string[];
  handoverSummary?: string;
  currentTokens?: number;
  skipWorktree?: boolean;
  skipBacklogHook?: boolean;
  skip_backlog_hook?: boolean;
  position?: number;
  previousStageId?: string;
  coverImage?: string;
  hookStates?: TaskHookStates;
  projectPath?: string;
  collapsed?: boolean;
}

/**
 * Authoritative boundary DTO representing task payloads from the Rust Tauri IPC backend.
 * Accommodates camelCase and snake_case properties returned across IPC boundaries.
 */
export interface BackendTaskDTO {
  id: string;
  title: string;
  description?: string;
  stageId?: string;
  stage_id?: string;
  columnId?: string;
  boardId?: string;
  board_id?: string;
  worktreePath?: string;
  worktree_path?: string;
  projectPath?: string;
  project_path?: string;
  branch?: string;
  baseBranch?: string | null;
  base_branch?: string | null;
  verdict?: string;
  customFlow?: string[];
  custom_flow?: string[];
  status?: string;
  model?: string;
  providerId?: string | null;
  provider_id?: string | null;
  reasoningEffort?: string | null;
  reasoning_effort?: string | null;
  parentId?: string;
  parent_id?: string;
  subtaskIndex?: number;
  subtask_index?: number;
  waitingForSubtaskId?: string;
  waiting_for_subtask_id?: string;
  handoverSummary?: string;
  handover_summary?: string;
  coverImage?: string;
  cover_image?: string;
  attachments?: string[];
  todos?: Array<{
    id?: string;
    content?: string;
    status?: string;
  }>;
  priority?: string;
  tags?: string[];
  currentTokens?: number;
  current_tokens?: number;
  skipWorktree?: boolean;
  skip_worktree?: boolean;
  skipBacklogHook?: boolean;
  skip_backlog_hook?: boolean;
  createdAt?: number;
  created_at?: number;
  updatedAt?: number;
  updated_at?: number;
  stageEnteredAt?: number;
  stage_entered_at?: number;
  completedAt?: number;
  completed_at?: number;
  position?: number;
  previousStageId?: string;
  previous_stage_id?: string;
  fromStage?: string;
  from_stage?: string;
  activeStageDuration?: number;
  stageDurations?: Record<string, number>;
  totalElapsed?: number;
  isTimerRunning?: boolean;
  returnsCount?: number;
  persona?: string;
  verdictNote?: string;
  hookStates?: TaskHookStates;
  hook_states?: TaskHookStates;
  collapsed?: boolean;
}

/**
 * Strict boundary type-guard validating that an incoming payload is a valid BackendTaskDTO.
 */
export function isBackendTaskDTO(raw: unknown): raw is BackendTaskDTO {
  if (!raw || typeof raw !== 'object') return false;
  const candidate = raw as Record<string, unknown>;
  return typeof candidate.id === 'string' && candidate.id.trim() !== '';
}

export * from './runtime';

export interface PipelineStage {
  id: string;
  title: string;
  color: string;
  icon: string;
  persona: string | null;
  onEnterScript?: string | null;
  // Stage = agent: autoRun triggers run_agent on entry (default: !!persona),
  // terminal marks a sink stage (task becomes done, no further promotion).
  // isIntake marks stage 0 / intake stage.
  autoRun?: boolean;
  terminal?: boolean;
  isIntake?: boolean;
  contextWindow?: number;
  modelOverride: string | null;
  temperature?: number;
  reasoningEffort?: string;
  gatekeeperSensor?: string | null;
  wipLimit?: number;
  hooks?: Record<string, HookDefinition>;
}

export type PipelineColumn = PipelineStage;
export type StageDef = PipelineStage;
export type ColumnDef = PipelineStage;

export type HookDefinition = string | {
  script: string;
  description?: string;
  timeoutSeconds?: number;
};

export function getHookScript(hook: HookDefinition | undefined | null): string | undefined {
  if (!hook) return undefined;
  if (typeof hook === 'string') return hook;
  return hook.script || (hook as { path?: string }).path || undefined;
}

export function getHookDescription(hook: HookDefinition | undefined | null): string | undefined {
  if (!hook || typeof hook === 'string') return undefined;
  return hook.description || undefined;
}

export interface HookExecutionState {
  hookName: string;
  stageId: string;
  hookType: 'on_enter' | 'on_leave';
  status: 'running' | 'success' | 'failed';
  startedAt: number;
  durationMs?: number;
  exitCode?: number | null;
  stdout?: string;
  stderr?: string;
  error?: string;
  description?: string;
}

export interface TaskHookStates {
  on_enter?: HookExecutionState;
  on_leave?: HookExecutionState;
}

export interface PipelineConfig {
  id: string;
  title: string;
  stages: PipelineStage[];
  /** @deprecated Use stages instead */
  columns?: PipelineStage[];
}
