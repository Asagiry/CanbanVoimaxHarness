import { isIntakeStage, isTerminalStage } from '../../types/domain';
import {
  BackendTaskDTO,
  isBackendTaskDTO,
  KanbanTask,
  PipelineStage,
  PipelineColumn,
  TaskPriority,
  TaskStatus,
  TaskVerdict,
  BoardDef,
} from '../../types';
import { CANONICAL_BOARD_STAGES, DEFAULT_BOARD } from './boardConstants';
import { logEvent } from '../../lib/logger';
import { useBoardStore } from '../boardStore';

/**
 * Detects if a task belongs to a foreign project outside the current active project root.
 * Tasks with absolute worktree paths that do not start with projectRoot are flagged as foreign.
 */
export function isTaskForeign(
  task: {
    worktreePath?: string;
    worktree_path?: string;
    projectPath?: string;
    project_path?: string;
  },
  projectRoot?: string
): boolean {
  if (!projectRoot || typeof projectRoot !== 'string') return false;

  const normRoot = projectRoot.replace(/\\/g, '/').toLowerCase().replace(/\/+$/, '');

  // 1. Direct check: projectPath
  const pPath = (task.projectPath || task.project_path || '').trim();
  if (pPath) {
    const normPPath = pPath.replace(/\\/g, '/').toLowerCase().replace(/\/+$/, '');
    if (normPPath !== normRoot) {
      return true;
    }
  }

  // 2. Fallback check: absolute worktreePath
  const wt = (task.worktreePath || task.worktree_path || '').trim();
  if (!wt) return false;
  // Absolute path check (Windows drive letter C:\ or UNC \\ or Unix /)
  const isAbs = /^(?:[a-zA-Z]:[\\/]|\\\\|\/)/.test(wt);
  if (!isAbs) return false;

  const normWt = wt.replace(/\\/g, '/').toLowerCase().replace(/\/+$/, '');

  return !normWt.startsWith(normRoot + '/') && normWt !== normRoot;
}

export function normalizeKanbanTask(
  raw: BackendTaskDTO | unknown,
  context?: {
    boards?: BoardDef[];
    activeBoardId?: string;
    stages?: PipelineStage[];
    columns?: PipelineColumn[];
    tasks?: KanbanTask[];
    activeProjectRoot?: string;
  }
): KanbanTask | null {
  if (!isBackendTaskDTO(raw)) return null;

  if (context?.activeProjectRoot && isTaskForeign(raw, context.activeProjectRoot)) {
    return null;
  }

  const storeState = typeof useBoardStore?.getState === 'function' ? useBoardStore.getState() : undefined;
  const boards = context?.boards ?? storeState?.boards ?? [DEFAULT_BOARD];
  const activeBoardId = context?.activeBoardId ?? storeState?.activeBoardId ?? 'development';
  const currentColumns = context?.stages ?? context?.columns ?? storeState?.stages ?? storeState?.columns ?? CANONICAL_BOARD_STAGES;
  const existingTasks = context?.tasks ?? storeState?.tasks ?? [];

  // Dynamic board resolution:
  // If a task's boardId is missing or doesn't match any board, fallback to activeBoardId (or first board).
  const rawBoardId = typeof raw.boardId === 'string' ? raw.boardId.trim() : (typeof raw.board_id === 'string' ? raw.board_id.trim() : '');
  const hasMatchingBoard = rawBoardId !== '' && boards.some((b) => b.id === rawBoardId);
  const boardId = hasMatchingBoard
    ? rawBoardId
    : (activeBoardId || boards[0]?.id || 'development');

  // Determine target board's columns to validate stageId
  const targetBoard = boards.find((b) => b.id === boardId);
  const targetBoardStages = targetBoard?.stages ?? targetBoard?.columns;
  const targetColumns = targetBoardStages && targetBoardStages.length > 0
    ? targetBoardStages
    : (currentColumns && currentColumns.length > 0 ? currentColumns : CANONICAL_BOARD_STAGES);

  const rawId: string | undefined = raw.stageId || raw.stage_id || raw.columnId;

  // ZERO INVISIBLE TASKS (§ 2.18): Ensure stageId and boardId are mutually consistent.
  // If rawId does not exist in targetBoard, but exists in active board columns, heal boardId to activeBoardId.
  let effectiveBoardId = boardId;
  let effectiveColumns = targetColumns;
  let knownCol = effectiveColumns.find((c) => c.id === rawId || c.id.toLowerCase() === rawId?.toLowerCase());

  if (!knownCol && activeBoardId && activeBoardId !== boardId) {
    const activeBoardDef = boards.find((b) => b.id === activeBoardId);
    const activeBoardStages = activeBoardDef?.stages ?? activeBoardDef?.columns;
    const activeCols = activeBoardStages && activeBoardStages.length > 0 ? activeBoardStages : currentColumns;
    const colInActive = activeCols.find((c) => c.id === rawId || c.id.toLowerCase() === rawId?.toLowerCase());
    if (colInActive) {
      effectiveBoardId = activeBoardId;
      effectiveColumns = activeCols;
      knownCol = colInActive;
    }
  }

  // Alias matching fallback (dev <-> development, backlog <-> intake, ready <-> terminal)
  const matchedCol = knownCol ?? effectiveColumns.find((c) => {
    if (!rawId) return false;
    const cid = c.id.toLowerCase();
    const rid = rawId.toLowerCase();
    if ((rid === 'dev' || rid === 'development') && (cid === 'dev' || cid === 'development')) return true;
    if (isIntakeStage(rid) && isIntakeStage(cid)) return true;
    if (isTerminalStage(rid) && isTerminalStage(cid)) return true;
    return false;
  });

  const stageId = matchedCol?.id ?? (rawId && effectiveColumns.some((c) => c.id === rawId) ? rawId : (effectiveColumns[0]?.id ?? 'backlog'));
  const col = effectiveColumns.find((c) => c.id === stageId);
  const isTerminalTask = isTerminalStage(col || stageId);
  const effectiveWaitingForSubtaskId = isTerminalTask
    ? undefined
    : (raw.waitingForSubtaskId ?? raw.waiting_for_subtask_id ?? undefined);

  const rawStatus = (raw.status as TaskStatus) || undefined;
  let status: TaskStatus = rawStatus ?? (isTerminalTask
    ? 'done'
    : col?.persona
    ? 'running'
    : 'idle');
  if (status === 'waiting_subtask' && isTerminalTask) {
    status = 'done';
  }
  if (effectiveWaitingForSubtaskId && status === 'idle' && rawStatus === 'done') {
    status = 'done';
  }
  const rawStageDurations = raw.stageDurations ?? (raw as any).stage_durations;
  const stageDurations: Record<string, number> =
    rawStageDurations && typeof rawStageDurations === 'object' && !Array.isArray(rawStageDurations)
      ? { ...(rawStageDurations as Record<string, number>) }
      : {};
  const createdAt = typeof raw.createdAt === 'number' && Number.isFinite(raw.createdAt)
    ? raw.createdAt
    : (typeof raw.created_at === 'number' && Number.isFinite(raw.created_at) ? raw.created_at : Date.now());
  const updatedAt = typeof raw.updatedAt === 'number' && Number.isFinite(raw.updatedAt)
    ? raw.updatedAt
    : (typeof raw.updated_at === 'number' && Number.isFinite(raw.updated_at) ? raw.updated_at : Date.now());
  const stageEnteredAt = typeof raw.stageEnteredAt === 'number' && Number.isFinite(raw.stageEnteredAt)
    ? raw.stageEnteredAt
    : (typeof raw.stage_entered_at === 'number' && Number.isFinite(raw.stage_entered_at)
      ? raw.stage_entered_at
      : createdAt);
  const completedAt = typeof raw.completedAt === 'number' && Number.isFinite(raw.completedAt)
    ? raw.completedAt
    : (typeof raw.completed_at === 'number' && Number.isFinite(raw.completed_at) ? raw.completed_at : undefined);

  const activeStageDuration = typeof raw.activeStageDuration === 'number' && Number.isFinite(raw.activeStageDuration) && raw.activeStageDuration > 0
    ? raw.activeStageDuration
    : (typeof stageDurations[stageId] === 'number' && stageDurations[stageId] > 0 ? stageDurations[stageId] : 0);

  const sumStageDurations = Object.values(stageDurations).reduce(
    (acc, v) => acc + (typeof v === 'number' && Number.isFinite(v) ? v : 0),
    0
  );

  const rawTotalElapsed = typeof raw.totalElapsed === 'number' && Number.isFinite(raw.totalElapsed)
    ? raw.totalElapsed
    : (typeof (raw as any).total_elapsed === 'number' && Number.isFinite((raw as any).total_elapsed)
      ? (raw as any).total_elapsed
      : undefined);

  const totalElapsed = typeof rawTotalElapsed === 'number' && rawTotalElapsed > 0
    ? rawTotalElapsed
    : (sumStageDurations > 0 ? sumStageDurations : 0);

  const returnsCount = typeof raw.returnsCount === 'number' && Number.isFinite(raw.returnsCount)
    ? raw.returnsCount
    : 0;

  const rawParentId = (typeof raw.parentId === 'string' && raw.parentId.trim() !== '')
    ? raw.parentId.trim()
    : (typeof raw.parent_id === 'string' && raw.parent_id.trim() !== ''
      ? raw.parent_id.trim()
      : (typeof raw.id === 'string' && raw.id.includes('.') ? raw.id.split('.')[0] : undefined));

  const parentTask = rawParentId ? existingTasks.find((t) => t.id === rawParentId) : undefined;

  const skipWorktree = Boolean(
    raw.skipWorktree ?? raw.skip_worktree ?? raw.skipBacklogHook ?? raw.skip_backlog_hook ?? parentTask?.skipWorktree ?? false
  );
  const branch = (typeof raw.branch === 'string' && raw.branch.trim() !== '')
    ? raw.branch.trim()
    : parentTask?.branch;
  const rawBaseBranch = raw.baseBranch ?? raw.base_branch;
  const baseBranch = (typeof rawBaseBranch === 'string' && rawBaseBranch.trim() !== '')
    ? rawBaseBranch.trim()
    : parentTask?.baseBranch;
  const worktreePath = (typeof raw.worktreePath === 'string' && raw.worktreePath.trim() !== '')
    ? raw.worktreePath.trim()
    : ((typeof raw.worktree_path === 'string' && raw.worktree_path.trim() !== '')
      ? raw.worktree_path.trim()
      : parentTask?.worktreePath);
  const rawPersona = typeof raw.persona === 'string' && raw.persona.trim() !== '' ? raw.persona.trim() : undefined;
  const workingCols = effectiveColumns.filter(
    (c) => !c.isIntake && c.id !== 'backlog' && !c.terminal && c.id !== 'ready' && c.id !== 'done'
  );

  const prevStageId = typeof raw.previousStageId === 'string' && raw.previousStageId.trim() !== ''
    ? raw.previousStageId.trim()
    : (typeof raw.previous_stage_id === 'string' && raw.previous_stage_id.trim() !== ''
      ? raw.previous_stage_id.trim()
      : (typeof raw.fromStage === 'string' && raw.fromStage.trim() !== ''
        ? raw.fromStage.trim()
        : (typeof raw.from_stage === 'string' && raw.from_stage.trim() !== '' ? raw.from_stage.trim() : undefined)));
  const prevCol = prevStageId ? effectiveColumns.find((c) => c.id === prevStageId) : undefined;

  const isTerminalCol = Boolean(col?.terminal || stageId === 'ready' || stageId === 'done');

  let effectivePersona: string;
  if (col?.persona) {
    effectivePersona = col.persona;
  } else if (isTerminalCol && !rawParentId) {
    // Root parent task in terminal column represents the first working pipeline stage (e.g. planner)
    effectivePersona = workingCols[0]?.persona ?? rawPersona ?? 'general';
  } else if (isTerminalCol && rawParentId) {
    // Child subtask in terminal column (if ever moved there) resolves to its previous stage persona or raw persona
    effectivePersona = prevCol?.persona ?? rawPersona ?? workingCols[0]?.persona ?? 'general';
  } else {
    // Columns without explicit persona (e.g. intake / backlog)
    effectivePersona = rawPersona ?? workingCols[0]?.persona ?? 'general';
  }

  return {
    id: raw.id,
    title: typeof raw.title === 'string' && raw.title.trim() !== '' ? raw.title : raw.id,
    description: typeof raw.description === 'string' && raw.description !== '' ? raw.description : undefined,
    attachments: Array.isArray(raw.attachments) ? raw.attachments.filter((a: unknown) => typeof a === 'string') : undefined,
    createdAt,
    updatedAt,
    completedAt,
    stageEnteredAt,
    priority: (raw.priority as TaskPriority) || 'high',
    stageId,
    columnId: stageId,
    boardId: effectiveBoardId,
    persona: effectivePersona,
    branch,
    baseBranch,
    worktreePath,
    status,
    activeStageDuration,
    stageDurations,
    totalElapsed,
    isTimerRunning: typeof raw.isTimerRunning === 'boolean' ? raw.isTimerRunning : status === 'running',
    returnsCount,
    customFlow: raw.customFlow || raw.custom_flow,
    verdict: (raw.verdict as TaskVerdict) || 'NONE',
    verdictNote: raw.verdictNote,
    model: raw.model || undefined,
    providerId: raw.providerId ?? raw.provider_id ?? undefined,
    reasoningEffort: raw.reasoningEffort ?? raw.reasoning_effort ?? undefined,
    parentId: rawParentId,
    subtaskIndex: raw.subtaskIndex ?? raw.subtask_index ?? undefined,
    waitingForSubtaskId: effectiveWaitingForSubtaskId,
    todos: Array.isArray(raw.todos)
      ? raw.todos.map((item, idx: number) => ({
          id: typeof item?.id === 'string' && item.id.trim() !== '' ? item.id : `todo-${idx + 1}`,
          content: typeof item?.content === 'string' ? item.content : '',
          status: item?.status === 'completed' || item?.status === 'in_progress' ? item.status : 'pending',
        }))
      : undefined,
    handoverSummary: typeof raw.handoverSummary === 'string'
      ? raw.handoverSummary
      : (typeof raw.handover_summary === 'string' ? raw.handover_summary : undefined),
    currentTokens: typeof raw.currentTokens === 'number'
      ? raw.currentTokens
      : (typeof raw.current_tokens === 'number' ? raw.current_tokens : undefined),
    skipWorktree,
    position: typeof raw.position === 'number' && Number.isFinite(raw.position) ? raw.position : undefined,
    previousStageId: typeof raw.previousStageId === 'string' && raw.previousStageId.trim() !== ''
      ? raw.previousStageId.trim()
      : (typeof raw.previous_stage_id === 'string' && raw.previous_stage_id.trim() !== ''
        ? raw.previous_stage_id.trim()
        : (typeof raw.fromStage === 'string' && raw.fromStage.trim() !== ''
          ? raw.fromStage.trim()
          : (typeof raw.from_stage === 'string' && raw.from_stage.trim() !== '' ? raw.from_stage.trim() : undefined))),
    hookStates: (raw.hookStates || raw.hook_states) && typeof (raw.hookStates || raw.hook_states) === 'object'
      ? (raw.hookStates || raw.hook_states)
      : undefined,
    projectPath: raw.projectPath || raw.project_path || context?.activeProjectRoot,
    collapsed: typeof raw.collapsed === 'boolean' ? raw.collapsed : undefined,
  };
}

export function mapBackendTaskToKanban(
  t: BackendTaskDTO | unknown,
  context?: {
    boards?: BoardDef[];
    activeBoardId?: string;
    stages?: PipelineStage[];
    columns?: PipelineColumn[];
    tasks?: KanbanTask[];
    activeProjectRoot?: string;
  }
): KanbanTask | null {
  const normalized = normalizeKanbanTask(t, context);
  if (normalized) return normalized;

  logEvent(
    'WARN',
    'BOARD_STORE',
    'Dropped invalid backend task payload without valid ID',
    typeof t === 'object' && t !== null ? JSON.stringify(t).slice(0, 300) : String(t)
  );
  return null;
}
