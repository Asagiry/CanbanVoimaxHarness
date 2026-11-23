import { useState, memo } from 'react';
import { GitFork, ChevronDown, MessageSquare, RotateCcw } from 'lucide-react';
import { KanbanTask } from '../../types';
import { useTranslation } from '../../stores/languageStore';
import { useBoardStore } from '../../stores/boardStore';
import { useDrawerStore } from '../../stores/drawerStore';
import { useShallow } from 'zustand/react/shallow';
import { formatStageDuration } from './CardTimerBadge';

export interface CardWaitingSubtaskBadgeProps {
  taskId: string;
  waitingForSubtaskId?: string;
  onOpenDrawer?: (id: string) => void;
}

export const CardWaitingSubtaskBadge = memo(function CardWaitingSubtaskBadge({
  waitingForSubtaskId,
  onOpenDrawer,
}: CardWaitingSubtaskBadgeProps) {
  const { t } = useTranslation();
  const openDrawer = useDrawerStore((s) => s.openDrawer);

  const handleClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (waitingForSubtaskId) {
      if (onOpenDrawer) {
        onOpenDrawer(waitingForSubtaskId);
      } else {
        openDrawer(waitingForSubtaskId);
      }
    }
  };

  return (
    <button
      type="button"
      onClick={handleClick}
      className="inline-flex items-center gap-1 leading-none px-1.5 py-0.5 rounded text-[10px] font-mono text-[#d97706] dark:text-[#f59e0b] bg-[#fefce8] dark:bg-[#17171b] border border-[#fef08a] dark:border-[#2c2c33] hover:border-[#f59e0b] transition cursor-pointer"
      aria-label={waitingForSubtaskId ? `${t('status.waitingSubtask')}: ${waitingForSubtaskId}` : undefined}
    >
      <span className="h-1.5 w-1.5 rounded-full bg-[#f59e0b]" />
      <span>{t('status.waitingSubtask')}</span>
    </button>
  );
});

export interface CardSubtaskProgressBarProps {
  completedCount: number;
  totalCount: number;
}

export const CardSubtaskProgressBar = memo(function CardSubtaskProgressBar({
  completedCount,
  totalCount,
}: CardSubtaskProgressBarProps) {
  if (totalCount <= 0) return null;
  const percentage = Math.min(100, Math.round((completedCount / totalCount) * 100));

  return (
    <div className="w-full mt-1.5 mb-1 flex items-center gap-1.5">
      <div className="flex-1 h-1 bg-[#e5e7eb] dark:bg-[#212126] rounded-full overflow-hidden">
        <div
          className="h-full bg-[#0284c7] transition-all duration-300 rounded-full"
          style={{ width: `${percentage}%` }}
        />
      </div>
      <span className="text-[9px] font-mono tabular-nums text-[#8f8f8f] dark:text-[#71717a]">
        {completedCount}/{totalCount}
      </span>
    </div>
  );
});

export interface CardSubtaskBadgeProps {
  task: KanbanTask;
  subtasks: KanbanTask[];
  isDone?: boolean;
}

export const CardSubtaskBadge = memo(function CardSubtaskBadge({
  task: _task,
  subtasks,
  isDone: _isDone = false,
}: CardSubtaskBadgeProps) {
  const { language, t } = useTranslation();
  const openDrawer = useDrawerStore((s) => s.openDrawer);
  const columns = useBoardStore(useShallow((s) => s.columns));
  const updateTask = useBoardStore((s) => s.updateTask);
  const [isSubtasksOpen, setIsSubtasksOpen] = useState(false);

  if (subtasks.length === 0) {
    return null;
  }

  const handleRestoreSubtask = (subId: string) => {
    if (!subId) return;
    updateTask(subId, { status: 'idle', collapsed: false, completedAt: undefined });
  };

  return (
    <div className="mt-2.5 pt-2 border-t border-[#ebebeb] dark:border-[#212126]">
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          setIsSubtasksOpen(!isSubtasksOpen);
        }}
        className="flex items-center justify-between w-full text-[10px] font-mono font-medium text-[#4d4d4d] dark:text-[#71717a] hover:text-[#171717] dark:hover:text-[#f4f4f5] transition cursor-pointer py-1 px-1 rounded hover:bg-[#f4f4f5] dark:hover:bg-[#232328]"
        aria-label={t('card.expandSubtasks')}
      >
        <span className="flex items-center gap-1.5">
          <GitFork className="h-3 w-3 block shrink-0 text-[#0284c7]" />
          <span>{t('card.completedSubtasks', { count: subtasks.length })}</span>
        </span>
        <ChevronDown
          className={`h-3 w-3 block shrink-0 transition-transform duration-150 ${
            isSubtasksOpen ? 'rotate-180' : ''
          }`}
        />
      </button>

      {isSubtasksOpen && (
        <div className="mt-1 space-y-1">
          {subtasks.map((sub) => {
            const subId = sub?.id ?? '';
            const subSuffix =
              sub?.subtaskIndex != null
                ? `.${sub.subtaskIndex}`
                : subId.split('.').pop()
                ? `.${subId.split('.').pop()}`
                : '';
            const subCol = columns.find((c) => c.id === sub?.stageId);
            const stageTitle = subCol?.title || sub?.stageId || '';

            const subFinish = sub.completedAt || (sub.status === 'done' ? sub.updatedAt : undefined);
            const subDuration =
              sub.totalElapsed && sub.totalElapsed > 0
                ? sub.totalElapsed
                : sub.createdAt && subFinish
                ? Math.max(0, Math.floor((subFinish - sub.createdAt) / 1000))
                : 0;

            return (
              <div
                key={subId || `subtask-${subSuffix}-${stageTitle}`}
                className="w-full text-left flex items-center justify-between p-1.5 rounded bg-[#f8f9fa] dark:bg-[#111114] hover:bg-[#f1f3f5] dark:hover:bg-[#232328] border border-[#e9ecef] dark:border-[#2c2c33] transition text-[10px] font-mono group"
              >
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    if (subId) openDrawer(subId);
                  }}
                  className="flex items-center gap-1.5 truncate min-w-0 flex-1 text-left cursor-pointer"
                  aria-label={t('card.openSubtaskDialog', { id: sub.id })}
                >
                  <span className="font-semibold text-[#0284c7] shrink-0">
                    {subSuffix} {stageTitle}
                  </span>
                  <span className="text-[#666666] dark:text-[#71717a] truncate">
                    {(sub?.title ?? '').replace(/^\[.*?\]\s*/, '')}
                  </span>
                </button>
                <div className="flex items-center gap-1.5 shrink-0 ml-2">
                  {subDuration > 0 && (
                    <span className="text-[10px] font-mono text-[#8f8f8f] dark:text-[#71717a] tabular-nums">
                      {formatStageDuration(subDuration, language)}
                    </span>
                  )}
                  {sub?.verdict && sub.verdict !== 'NONE' ? (
                    <span
                      className={`inline-flex items-center px-1 py-0.5 rounded text-[9px] font-mono leading-none ${
                        sub?.verdict === 'APPROVED'
                          ? 'bg-[#f0fdf4] dark:bg-[#17171b] text-[#15803d] dark:text-[#7ee787] border border-[#bbf7d0] dark:border-[#238636]'
                          : sub?.verdict === 'APPROVED_WITH_CAVEATS'
                          ? 'bg-[#fffbeb] dark:bg-[#17171b] text-[#b45309] dark:text-[#facc15] border border-[#fde68a] dark:border-[#713f12]'
                          : 'bg-[#fef2f2] dark:bg-[#17171b] text-[#b91c1c] dark:text-[#ff7b72] border border-[#fecaca] dark:border-[#da3633]'
                      }`}
                    >
                      {sub?.verdict === 'APPROVED'
                        ? 'OK'
                        : sub?.verdict === 'APPROVED_WITH_CAVEATS'
                        ? 'CAVEATS'
                        : 'REWORK'}
                    </span>
                  ) : (
                    <span className="inline-flex items-center px-1 py-0.5 rounded text-[9px] font-mono leading-none bg-[#f4f4f5] dark:bg-[#17171b] text-[#666666] dark:text-[#71717a] border border-[#ebebeb] dark:border-[#2c2c33]">
                      {language === 'ru' ? 'Готово' : 'Done'}
                    </span>
                  )}
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      if (subId) openDrawer(subId);
                    }}
                    title={t('card.openSubtaskDialog', { id: sub.id })}
                    className="p-0.5 rounded hover:bg-[#e2e8f0] dark:hover:bg-[#2c2c33] text-[#8f8f8f] dark:text-[#71717a] hover:text-[#171717] dark:hover:text-[#f4f4f5] transition cursor-pointer"
                  >
                    <MessageSquare className="h-3 w-3 block shrink-0" />
                  </button>
                  {(sub.collapsed || _isDone) && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        handleRestoreSubtask(subId);
                      }}
                      title={language === 'ru' ? 'Вернуть на доску' : 'Restore to board'}
                      aria-label={language === 'ru' ? 'Вернуть на доску' : 'Restore to board'}
                      className="p-0.5 rounded hover:bg-[#e0f2fe] dark:hover:bg-[#0c4a6e]/40 text-[#8f8f8f] dark:text-[#71717a] hover:text-[#0284c7] dark:hover:text-[#38bdf8] transition cursor-pointer"
                    >
                      <RotateCcw className="h-3 w-3 block shrink-0" />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
});

export default CardSubtaskBadge;
