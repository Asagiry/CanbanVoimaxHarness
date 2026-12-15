import React, { useState, useEffect, useRef, memo } from 'react';
import {
  ChevronDown,
  ChevronRight,
  Brain,
  Clock,
  Copy,
  Check,
  Loader2,
} from 'lucide-react';
import { DrawerActivityItem, useDrawerStore } from '../../../stores/drawerStore';
import { extractLatestReasoningHeading } from '../../../lib/markdown/streamPrefix';

export function formatDurationCompact(ms?: number | null): string | null {
  if (ms === undefined || ms === null || !Number.isFinite(ms) || ms <= 0) return null;
  if (ms < 1000) return `${Math.round(ms)}ms`;
  const secs = ms / 1000;
  if (secs < 10) return `${secs.toFixed(1)}s`;
  if (secs < 60) return `${Math.round(secs)}s`;
  const mins = Math.floor(secs / 60);
  const remSecs = Math.round(secs % 60);
  return `${mins}m ${remSecs}s`;
}

export interface ThoughtStreamCardProps {
  activity?: DrawerActivityItem;
  thought?: DrawerActivityItem;
  isTaskRunning: boolean;
  taskId: string;
  isLive?: boolean;
  durationMs?: number;
  isExpanded?: boolean;
  onToggleExpanded?: () => void;
}

/**
 * Collapsible Live Thinking Card
 * Real-time streaming rendering for active thinking and instant rendering for historical/completed thoughts.
 */
export const ThoughtStreamCard = memo(function ThoughtStreamCard({
  activity,
  thought,
  isTaskRunning,
  taskId,
  isLive,
  durationMs,
  isExpanded: controlledExpanded,
  onToggleExpanded,
}: ThoughtStreamCardProps) {
  const effectiveThought = thought || activity;
  const [internalExpanded, setInternalExpanded] = useState(true);
  const isExpanded = controlledExpanded !== undefined ? controlledExpanded : internalExpanded;
  const setIsExpanded = (v: boolean | ((prev: boolean) => boolean)) => {
    if (onToggleExpanded) {
      onToggleExpanded();
    } else {
      setInternalExpanded(typeof v === 'function' ? (v as (p: boolean) => boolean)(internalExpanded) : v);
    }
  };
  const [copied, setCopied] = useState(false);
  const copiedTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const userScrolledUpRef = useRef(false);
  const thinkingStart = useDrawerStore((s) => s.thinkingStartTime[taskId] ?? null);
  const blockStart = effectiveThought?.createdAt || thinkingStart;

  useEffect(() => {
    return () => {
      if (copiedTimeoutRef.current) {
        clearTimeout(copiedTimeoutRef.current);
      }
    };
  }, []);

  const fullText = effectiveThought?.content ?? '';

  // Determine if this thought is finished / historical:
  // 1. Task is not running (!isTaskRunning)
  // 2. Explicitly marked not live (isLive === false)
  // 3. Or card already has duration/finished and is not explicitly marked live
  const isFinished =
    !isTaskRunning ||
    isLive === false ||
    (isLive === undefined && effectiveThought?.durationMs !== undefined && effectiveThought.durationMs > 0);

  // Live timer tick ONLY during active streaming
  const [, setTimerTick] = useState(0);
  useEffect(() => {
    if (isFinished || blockStart == null) return;
    const interval = setInterval(() => {
      setTimerTick((t) => (t + 1) % 1000);
    }, 100);
    return () => clearInterval(interval);
  }, [isFinished, blockStart]);

  // Timer calculation: live block duration or final frozen duration
  const effectiveDurationMs = durationMs ?? effectiveThought?.durationMs;
  let timerText = '';
  if (!isFinished) {
    const startMs = effectiveThought?.createdAt || thinkingStart || Date.now();
    timerText = formatDurationCompact(Date.now() - startMs) ?? '';
  } else if (effectiveDurationMs && effectiveDurationMs > 0) {
    timerText = formatDurationCompact(effectiveDurationMs) ?? '';
  }

  const handleCopy = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (!fullText) return;
    navigator.clipboard.writeText(fullText);
    setCopied(true);
    if (copiedTimeoutRef.current) {
      clearTimeout(copiedTimeoutRef.current);
    }
    copiedTimeoutRef.current = setTimeout(() => {
      setCopied(false);
      copiedTimeoutRef.current = null;
    }, 1500);
  };

  const visibleText = fullText.trimStart().trimEnd();
  const isTyping = !isFinished;
  const liveHeading = extractLatestReasoningHeading(visibleText);

  // Auto-scroll to bottom during live streaming unless user intentionally scrolled up
  useEffect(() => {
    if (!isFinished && !userScrolledUpRef.current && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [visibleText, isFinished]);

  // When live streaming starts, reset user scroll state
  useEffect(() => {
    if (!isFinished) {
      userScrolledUpRef.current = false;
    }
  }, [isFinished]);

  const handleBodyScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const isAtBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 35;
    userScrolledUpRef.current = !isAtBottom;
  };

  const isReasoningTag = fullText.includes('<reasoning>') || fullText.includes('</reasoning>');

  if (isFinished && !visibleText) {
    return null;
  }

  return (
    <div className="animate-silk-entrance motion-reduce:animate-none">
      <div className="rounded-md border border-[#ebebeb] dark:border-[#212126] bg-[#fcfcfc] dark:bg-[#111114] overflow-hidden shadow-xs transition duration-150 animate-in fade-in duration-300 slide-in-from-top-1">
        {/* Header bar */}
        <div
          onClick={() => setIsExpanded(!isExpanded)}
          className="flex items-center justify-between px-3 py-2 bg-[#f8f8f9] dark:bg-[#17171b] hover:bg-[#f4f4f5] dark:hover:bg-[#1e1e23] cursor-pointer transition select-none"
        >
          <div className="flex items-center gap-2 leading-none min-w-0 flex-1 pr-2">
            {isExpanded ? (
              <ChevronDown className="h-3.5 w-3.5 block shrink-0 text-[#666666] dark:text-[#71717a]" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5 block shrink-0 text-[#666666] dark:text-[#71717a]" />
            )}
            <Brain className="h-3.5 w-3.5 block shrink-0 text-[#171717] dark:text-[#71717a]" />
            <span className="font-mono text-xs font-semibold text-[#171717] dark:text-[#f4f4f5] leading-none shrink-0">
              {isReasoningTag ? '<reasoning>' : '<thinking>'}
            </span>
            {liveHeading && (
              <span className="font-mono text-[11px] text-[#71717a] dark:text-[#a1a1aa] truncate leading-none">
                · {liveHeading}
              </span>
            )}
            {!isFinished && isTaskRunning && (
              <span className="flex items-center gap-1.5 leading-none">
                <span className="relative flex h-2 w-2 shrink-0">
                  <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-emerald-400 opacity-75" />
                  <span className="relative inline-flex rounded-full h-2 w-2 bg-emerald-500" />
                </span>
                <Loader2 className="h-3 w-3 block shrink-0 animate-spin text-emerald-600 dark:text-emerald-400" />
              </span>
            )}
          </div>

          <div className="flex items-center gap-2.5 leading-none text-[10px] font-mono text-[#71717a] dark:text-[#71717a]">
            {timerText && (
              <span className="flex items-center gap-1 leading-none tabular-nums">
                <Clock className="h-3 w-3 block shrink-0" />
                <span>{timerText}</span>
              </span>
            )}

            <button
              type="button"
              onClick={handleCopy}
              aria-label="Скопировать размышления"
              className="p-1 rounded text-[#8f8f8f] dark:text-[#71717a] hover:text-[#171717] dark:hover:text-[#f4f4f5] hover:bg-white dark:hover:bg-[#232328] transition cursor-pointer"
            >
              {copied ? (
                <Check className="h-3 w-3 block shrink-0 text-emerald-600" />
              ) : (
                <Copy className="h-3 w-3 block shrink-0" />
              )}
            </button>
          </div>
        </div>

        {/* Expanded body */}
        {isExpanded && (
          <div
            ref={scrollRef}
            onScroll={handleBodyScroll}
            className="px-3 pt-2.5 pb-2 border-t border-[#ebebeb] dark:border-[#212126] bg-[#ffffff] dark:bg-[#0b0b0e] font-mono text-[13px] leading-relaxed text-[#333333] dark:text-[#a1a1aa] whitespace-pre-wrap select-text max-h-96 overflow-y-auto"
          >
            {visibleText}
            {isTyping && (
              <span
                className="inline-block w-1.5 h-3.5 bg-[#171717] dark:bg-[#f4f4f5] animate-pulse ml-0.5 align-middle select-none"
              />
            )}
          </div>
        )}
      </div>
    </div>
  );
});

export default ThoughtStreamCard;
