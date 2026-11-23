import { useRef, useState, useEffect } from 'react';
import type { DrawerActivityItem } from '../../stores/drawerStore';

export const OLD_ACTIVITY_COLLAPSE_THRESHOLD = 10;

export function isOldActivity(idx: number, total: number): boolean {
  return idx < total - OLD_ACTIVITY_COLLAPSE_THRESHOLD;
}

export function isToolActivity(
  activity?: Pick<DrawerActivityItem, 'type' | 'isFinal' | 'tool'> | DrawerActivityItem['type'] | null
): boolean {
  if (typeof activity === 'string') {
    return activity === 'tool';
  }
  return activity?.type === 'tool';
}

export function isAutoCollapsible(
  activity?: Pick<DrawerActivityItem, 'type' | 'isFinal' | 'tool'> | DrawerActivityItem['type'] | null,
  _isFinalOverride?: boolean
): boolean {
  return isToolActivity(activity);
}

export function resolveIsCollapsed(args: {
  id: string;
  idx?: number;
  total?: number;
  activity?: Pick<DrawerActivityItem, 'type' | 'isFinal' | 'tool'> | DrawerActivityItem['type'] | null;
  isFinal?: boolean;
  collapsedOutputs: Set<string>;
  expandedOverrides: Set<string>;
}): boolean {
  const { id, activity, collapsedOutputs, expandedOverrides } = args;
  if (expandedOverrides.has(id)) return false;
  if (collapsedOutputs.has(id)) return true;

  // By default: all tools are collapsed
  if (isToolActivity(activity)) {
    return true;
  }

  // Thinking, agent explanation, and answers remain expanded by default
  return false;
}

export function applyToggle(
  currentlyCollapsed: boolean,
  id: string,
  collapsedOutputs: Set<string>,
  expandedOverrides: Set<string>
): { collapsedOutputs: Set<string>; expandedOverrides: Set<string> } {
  if (currentlyCollapsed) {
    const nextCollapsed = new Set(collapsedOutputs);
    nextCollapsed.delete(id);
    return { collapsedOutputs: nextCollapsed, expandedOverrides: new Set(expandedOverrides).add(id) };
  }
  const nextExpanded = new Set(expandedOverrides);
  nextExpanded.delete(id);
  return { collapsedOutputs: new Set(collapsedOutputs).add(id), expandedOverrides: nextExpanded };
}

export function activityCollapseKey(activity: DrawerActivityItem | undefined, idx: number): string {
  const base = activity?.id ?? `activity-${idx}`;
  const toolId = activity?.tool?.id;
  return toolId && toolId !== base ? `${base}::${toolId}` : base;
}

export function useActivityScroll(displayActivities: DrawerActivityItem[], taskId?: string) {
  const [collapsedOutputs, setCollapsedOutputs] = useState<Set<string>>(() => new Set());
  const [expandedOverrides, setExpandedOverrides] = useState<Set<string>>(() => new Set());
  const collapsedRef = useRef(collapsedOutputs);
  const expandedRef = useRef(expandedOverrides);
  collapsedRef.current = collapsedOutputs;
  expandedRef.current = expandedOverrides;
  const [showNewButton, setShowNewButton] = useState(false);
  const isFirstBatchRef = useRef(true);
  const nearBottomRef = useRef(true);
  const lastScrollTopRef = useRef(0);
  const scrollRef = useRef<HTMLDivElement>(null);

  const toggleOutput = (id: string) => {
    setCollapsedOutputs((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const isCollapsed = (
    id: string,
    idx: number,
    total: number,
    activity?: Pick<DrawerActivityItem, 'type' | 'isFinal' | 'tool'> | DrawerActivityItem['type'] | null,
    isFinal?: boolean
  ): boolean =>
    resolveIsCollapsed({ id, idx, total, activity, isFinal, collapsedOutputs, expandedOverrides });

  const toggleCollapsed = (
    id: string,
    idx: number,
    total: number,
    activity?: Pick<DrawerActivityItem, 'type' | 'isFinal' | 'tool'> | DrawerActivityItem['type'] | null,
    isFinal?: boolean
  ) => {
    const currentlyCollapsed = resolveIsCollapsed({
      id, idx, total, activity, isFinal,
      collapsedOutputs: collapsedRef.current,
      expandedOverrides: expandedRef.current,
    });
    const next = applyToggle(currentlyCollapsed, id, collapsedRef.current, expandedRef.current);
    collapsedRef.current = next.collapsedOutputs;
    expandedRef.current = next.expandedOverrides;
    setCollapsedOutputs(next.collapsedOutputs);
    setExpandedOverrides(next.expandedOverrides);
  };

  const scrollToBottom = () => {
    const el = scrollRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
      lastScrollTopRef.current = el.scrollTop;
    }
    nearBottomRef.current = true;
    setShowNewButton(false);
  };

  const handleFeedScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const scrolledUp = el.scrollTop < lastScrollTopRef.current;
    lastScrollTopRef.current = el.scrollTop;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 120;
    nearBottomRef.current = scrolledUp ? false : nearBottom;
    if (nearBottom) {
      setShowNewButton(false);
    }
  };

  // Reset scroll and collapsed state on task switch
  useEffect(() => {
    setCollapsedOutputs(new Set());
    setExpandedOverrides(new Set());
    setShowNewButton(false);
    isFirstBatchRef.current = true;
    nearBottomRef.current = true;
    lastScrollTopRef.current = 0;
  }, [taskId]);

  // Smart auto-scroll: down only if user is already near bottom or initial batch
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || displayActivities.length === 0) return;
    if (isFirstBatchRef.current) {
      isFirstBatchRef.current = false;
      el.scrollTop = el.scrollHeight;
      lastScrollTopRef.current = el.scrollTop;
      nearBottomRef.current = true;
      setShowNewButton(false);
      return;
    }
    if (nearBottomRef.current) {
      el.scrollTop = el.scrollHeight;
      lastScrollTopRef.current = el.scrollTop;
      setShowNewButton(false);
    } else {
      setShowNewButton(true);
    }
  }, [displayActivities]);

  // Auto-scroll down during thinking/token streaming (with user scroll-up protection)
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const contentEl = el.firstElementChild as HTMLElement;
    if (!contentEl) return;
    const ro = new ResizeObserver(() => {
      if (nearBottomRef.current) {
        el.scrollTop = el.scrollHeight;
        lastScrollTopRef.current = el.scrollTop;
      }
    });
    ro.observe(contentEl);
    return () => ro.disconnect();
  }, []);

  return {
    scrollRef,
    collapsedOutputs,
    expandedOverrides,
    showNewButton,
    toggleOutput,
    isCollapsed,
    toggleCollapsed,
    scrollToBottom,
    handleFeedScroll,
  };
}
