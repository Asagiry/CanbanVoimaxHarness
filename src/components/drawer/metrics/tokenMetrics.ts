import { DrawerActivityItem, TaskTelemetry } from '../../../stores/drawerStore';
import { LiveStreamEntry, ToolExecution } from '../../../types';
import {
  CompactedFeedTokens,
  GaugeRingGeometry,
  TextCharsCache,
  TokenBreakdown,
} from './types';

export function parseCompactedFromFeed(feed?: DrawerActivityItem[]): CompactedFeedTokens {
  if (!feed || feed.length === 0) {
    return { latestCompactedTokens: undefined, postCompactionTokens: 0 };
  }

  let compactedIdx = -1;
  let baseTokens: number | undefined;

  for (let i = feed.length - 1; i >= 0; i--) {
    const it = feed[i];
    if (it.type === 'compacted' && it.tool) {
      const tData = it.tool as unknown as { tokensAfter?: unknown };
      if (typeof tData?.tokensAfter === 'number') {
        baseTokens = tData.tokensAfter;
        compactedIdx = i;
        break;
      }
    }
  }

  if (baseTokens === undefined || compactedIdx === -1) {
    return { latestCompactedTokens: undefined, postCompactionTokens: 0 };
  }

  let postChars = 0;
  for (let i = compactedIdx + 1; i < feed.length; i++) {
    const it = feed[i];
    postChars += it.content?.length || 0;
    if (it.tool) {
      postChars +=
        (it.tool.stdout?.length || 0) +
        (it.tool.stderr?.length || 0) +
        JSON.stringify(it.tool.params || {}).length;
    }
  }

  return {
    latestCompactedTokens: baseTokens,
    postCompactionTokens: Math.round(postChars / 2.2),
  };
}

export function createTextCharsCache(): TextCharsCache {
  return {
    valid: false,
    thoughtsLen: 0,
    outputsLen: 0,
    lastThoughtLen: 0,
    lastOutputLen: 0,
    textChars: 0,
  };
}

export function computeIncrementalTextChars(
  _thoughtsArr: LiveStreamEntry[],
  outputsArr: LiveStreamEntry[],
  cache: TextCharsCache
): number {
  const oLen = outputsArr.length;
  const lastOut = oLen > 0 ? outputsArr[oLen - 1] : undefined;

  const fullTextRecalc = () => {
    let sum = 0;
    for (const out of outputsArr) sum += (out?.content ?? '').length;
    return sum;
  };

  const commitCache = (textChars: number) => {
    cache.valid = true;
    cache.thoughtsLen = 0;
    cache.outputsLen = oLen;
    cache.lastThoughtId = undefined;
    cache.lastOutputId = lastOut?.id;
    cache.lastThoughtLen = 0;
    cache.lastOutputLen = (lastOut?.content ?? '').length;
    cache.textChars = textChars;
  };

  if (!cache.valid || oLen < cache.outputsLen) {
    const textChars = fullTextRecalc();
    commitCache(textChars);
    return textChars;
  }

  const outputStable =
    cache.outputsLen === 0 || outputsArr[cache.outputsLen - 1]?.id === cache.lastOutputId;

  if (!outputStable) {
    const textChars = fullTextRecalc();
    commitCache(textChars);
    return textChars;
  }

  let delta = 0;
  let valid = true;
  if (cache.outputsLen > 0) {
    const grow = (outputsArr[cache.outputsLen - 1]?.content ?? '').length - cache.lastOutputLen;
    if (grow < 0) valid = false;
    else delta += grow;
  }

  if (valid) {
    for (let i = cache.outputsLen; i < oLen; i++) delta += (outputsArr[i]?.content ?? '').length;
    const textChars = cache.textChars + delta;
    commitCache(textChars);
    return textChars;
  }

  const textChars = fullTextRecalc();
  commitCache(textChars);
  return textChars;
}

export interface ComputeTokenBreakdownParams {
  taskId: string;
  persona?: string;
  currentEstimatedTokens?: number;
  resolvedCompactTokens?: number;
  tokenOverride?: number;
  lastTelemetryInputTokens?: number;
  telemetry?: TaskTelemetry;
  textChars: number;
  promptChars?: number;
  toolOutputChars?: number;
  thoughtChars?: number;
  thoughtsLen: number;
  outputsLen: number;
  tools: ToolExecution[];
  feedLen: number;
}

export function computeTokenBreakdown({
  taskId,
  persona,
  currentEstimatedTokens,
  resolvedCompactTokens,
  tokenOverride,
  lastTelemetryInputTokens,
  telemetry,
  textChars,
  promptChars = 0,
  toolOutputChars: externalToolOutputChars = 0,
  thoughtChars = 0,
  thoughtsLen,
  outputsLen,
  tools,
  feedLen,
}: ComputeTokenBreakdownParams): TokenBreakdown {
  const telemetrySys =
    typeof telemetry?.systemTokens === 'number' &&
    Number.isFinite(telemetry.systemTokens) &&
    telemetry.systemTokens > 0
      ? telemetry.systemTokens
      : undefined;
  const telemetryTool =
    typeof telemetry?.toolTokens === 'number' &&
    Number.isFinite(telemetry.toolTokens) &&
    telemetry.toolTokens >= 0
      ? telemetry.toolTokens
      : undefined;

  const isExploratorySubagent = taskId.includes('.sub-') || taskId.includes(':sub:');
  const baseSystem = telemetrySys ?? (isExploratorySubagent ? 800 : persona ? 1800 : 1200);
  const baseTool = telemetryTool ?? (isExploratorySubagent ? 1000 : 2200);

  let toolsChars = 0;
  for (const t of tools) {
    toolsChars +=
      (t?.stdout?.length || 0) +
      (t?.stderr?.length || 0) +
      JSON.stringify(t?.params || {}).length;
  }
  const effectiveToolOutputChars = toolsChars > 0 ? toolsChars : externalToolOutputChars;
  const dialogTextChars = textChars + promptChars;

  const hasMessages =
    outputsLen > 0 || tools.length > 0 || feedLen > 0 || dialogTextChars > 0 || effectiveToolOutputChars > 0;
  const rawToolOutputTokens =
    effectiveToolOutputChars > 0 ? Math.round(effectiveToolOutputChars / 2.2) : 0;
  const rawDialogTextTokens =
    dialogTextChars > 0 ? Math.round(dialogTextChars / 2.2) : 0;
  const rawMsgTokens = Math.max(
    hasMessages ? 100 : 0,
    rawDialogTextTokens + rawToolOutputTokens
  );
  const rawThoughtTokens = thoughtChars > 0 ? Math.round(thoughtChars / 2.2) : 0;
  const isTelemetryEstimate = telemetrySys !== undefined || telemetryTool !== undefined;

  // When telemetry.inputTokens is active, it already includes sys + tool + toolOutput + msg + settledThoughts.
  // Any live streaming thought chars beyond settledThoughtChars are not yet in telemetry.inputTokens
  // and must be added to thoughtTokens and totalUsedTokens rather than subtracted from messageTokens.
  const hasTelemetryInput =
    currentEstimatedTokens === undefined && (telemetry?.inputTokens || 0) > 0;
  let settledThoughtTokens = rawThoughtTokens;
  let liveThoughtTokens = 0;
  if (hasTelemetryInput) {
    const settledChars =
      typeof telemetry?.settledThoughtChars === 'number' &&
      Number.isFinite(telemetry.settledThoughtChars)
        ? Math.min(thoughtChars, Math.max(0, telemetry.settledThoughtChars))
        : thoughtChars;
    settledThoughtTokens = settledChars > 0 ? Math.round(settledChars / 2.2) : 0;
    liveThoughtTokens = Math.max(0, rawThoughtTokens - settledThoughtTokens);
  }

  const persistedInputTokens =
    typeof lastTelemetryInputTokens === 'number' &&
    Number.isFinite(lastTelemetryInputTokens) &&
    lastTelemetryInputTokens > 0
      ? lastTelemetryInputTokens
      : undefined;

  let baseTotal: number;
  if (currentEstimatedTokens !== undefined) {
    baseTotal = currentEstimatedTokens;
  } else if ((telemetry?.inputTokens || 0) > 0) {
    baseTotal = telemetry!.inputTokens;
  } else if (persistedInputTokens !== undefined) {
    baseTotal = persistedInputTokens;
  } else if (resolvedCompactTokens !== undefined || tokenOverride !== undefined) {
    baseTotal = (tokenOverride ?? resolvedCompactTokens)!;
  } else {
    baseTotal =
      baseSystem +
      baseTool +
      Math.max(thoughtsLen > 0 || hasMessages ? 100 : 0, rawMsgTokens + rawThoughtTokens);
  }

  const useProportionalThreeWay = !hasTelemetryInput && persistedInputTokens !== undefined;

  const splitRemContent = (remAfterThought: number): { toolOut: number; msg: number } => {
    if (remAfterThought <= 0) return { toolOut: 0, msg: 0 };
    if (rawToolOutputTokens <= 0) return { toolOut: 0, msg: remAfterThought };
    if (rawDialogTextTokens > 0) {
      const toolOut = Math.round(
        remAfterThought * (rawToolOutputTokens / (rawToolOutputTokens + rawDialogTextTokens))
      );
      return { toolOut, msg: Math.max(0, remAfterThought - toolOut) };
    }
    const toolOut = Math.min(remAfterThought, rawToolOutputTokens);
    return { toolOut, msg: Math.max(0, remAfterThought - toolOut) };
  };

  const splitThreeWay = (rem: number): { thought: number; toolOut: number; msg: number } => {
    const rawSum = settledThoughtTokens + rawToolOutputTokens + rawDialogTextTokens;
    if (rem <= 0) return { thought: 0, toolOut: 0, msg: 0 };
    if (rawSum <= 0) return { thought: 0, toolOut: 0, msg: rem };
    const th = Math.round(rem * (settledThoughtTokens / rawSum));
    const to = Math.round(rem * (rawToolOutputTokens / rawSum));
    const m = Math.max(0, rem - th - to);
    return { thought: th, toolOut: to, msg: m };
  };

  let total = baseTotal + liveThoughtTokens;
  let sys = baseSystem;
  let tool = baseTool;
  let toolOut = 0;
  let thought = 0;
  let msg = 0;

  if (total <= 0) {
    sys = 0;
    tool = 0;
    toolOut = 0;
    thought = 0;
    msg = 0;
  } else if (
    typeof telemetry?.systemTokens === 'number' &&
    typeof telemetry?.toolTokens === 'number'
  ) {
    sys = telemetry.systemTokens;
    tool = telemetry.toolTokens;
    if (baseTotal < sys + tool) {
      const split = splitRemContent(baseTotal);
      toolOut = split.toolOut;
      msg = split.msg;
      thought = liveThoughtTokens;
      total = sys + tool + toolOut + msg + thought;
    } else {
      const rem = Math.max(0, baseTotal - sys - tool);
      const settledThought = Math.min(rem, settledThoughtTokens);
      const split = splitRemContent(Math.max(0, rem - settledThought));
      toolOut = split.toolOut;
      msg = split.msg;
      thought = settledThought + liveThoughtTokens;
    }
  } else {
    const fixedOverhead = baseSystem + baseTool;
    if (baseTotal <= fixedOverhead) {
      const ratio = fixedOverhead > 0 ? baseTotal / fixedOverhead : 1;
      sys = Math.round(baseSystem * ratio);
      tool = Math.max(0, baseTotal - sys);
      toolOut = 0;
      thought = liveThoughtTokens;
      msg = 0;
    } else {
      const rem = baseTotal - fixedOverhead;
      sys = baseSystem;
      tool = baseTool;
      if (useProportionalThreeWay) {
        const split = splitThreeWay(rem);
        thought = split.thought;
        toolOut = split.toolOut;
        msg = split.msg;
      } else {
        const settledThought = Math.min(rem, settledThoughtTokens);
        const split = splitRemContent(Math.max(0, rem - settledThought));
        toolOut = split.toolOut;
        msg = split.msg;
        thought = settledThought + liveThoughtTokens;
      }
    }
  }

  return {
    totalUsedTokens: total,
    systemPromptTokens: sys,
    toolDefTokens: tool,
    toolOutputTokens: toolOut,
    thoughtTokens: thought,
    messageTokens: msg,
    isEstimate: !isTelemetryEstimate && persistedInputTokens === undefined && total > 0,
  };
}

export function computeGaugeGeometry(
  breakdown: Pick<
    TokenBreakdown,
    'totalUsedTokens' | 'systemPromptTokens' | 'toolDefTokens' | 'toolOutputTokens' | 'thoughtTokens' | 'messageTokens'
  >,
  effectiveLimit: number
): GaugeRingGeometry {
  const {
    totalUsedTokens,
    systemPromptTokens,
    toolDefTokens,
    toolOutputTokens = 0,
    thoughtTokens = 0,
    messageTokens,
  } = breakdown;
  const percent = Math.min(100, Math.max(0, Math.round((totalUsedTokens / effectiveLimit) * 100)));
  const systemPct = Math.max(0, (systemPromptTokens / effectiveLimit) * 100);
  const toolPct = Math.max(0, (toolDefTokens / effectiveLimit) * 100);
  const toolOutputPct = Math.max(0, (toolOutputTokens / effectiveLimit) * 100);
  const thoughtPct = Math.max(0, (thoughtTokens / effectiveLimit) * 100);
  const msgPct = Math.max(0, (messageTokens / effectiveLimit) * 100);
  const usedTokensK =
    totalUsedTokens / 1000 >= 10
      ? Math.round(totalUsedTokens / 1000)
      : (totalUsedTokens / 1000).toFixed(1);
  const maxTokensK = Math.round(effectiveLimit / 1000);

  const radius = 10;
  const circumference = 2 * Math.PI * radius;
  const strokeDashoffset = circumference - (circumference * percent) / 100;
  const miniCircumference = 2 * Math.PI * 6;
  const miniStrokeDashoffset = miniCircumference - (miniCircumference * percent) / 100;
  const strokeColor = percent < 60 ? '#10b981' : percent <= 85 ? '#f59e0b' : '#ef4444';

  return {
    percent,
    systemPct,
    toolPct,
    toolOutputPct,
    thoughtPct,
    msgPct,
    usedTokensK,
    maxTokensK,
    radius,
    circumference,
    strokeDashoffset,
    miniCircumference,
    miniStrokeDashoffset,
    strokeColor,
  };
}
