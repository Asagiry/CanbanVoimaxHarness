import { describe, it, expect, beforeEach, vi } from 'vitest';
import { renderToString } from 'react-dom/server';
import { setLanguage } from '../../../i18n';
import {
  formatDurationCompact,
  formatTtft,
  formatTps,
  formatTokensWithUnit,
  formatCompactTokens,
  pluralize,
} from '../telemetryFormatters';
import { SessionStatsPopover } from '../SessionStatsPopover';
import { TokenUsagePopover } from '../TokenUsagePopover';
import ContextGauge from '../ContextGauge';
import { computeTokenBreakdown } from '../metrics/tokenMetrics';
import { computeTokenDisplaySummary, computeTurnsAndSteps } from '../metrics/telemetryMetrics';
import { useDrawerStore } from '../../../stores/drawerStore';

// Mock Tauri invoke and event APIs
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue(128000),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

describe('telemetryFormatters', () => {
  describe('formatDurationCompact', () => {
    it('handles zero, negative, or invalid values', () => {
      expect(formatDurationCompact(0)).toBe('0s');
      expect(formatDurationCompact(-10)).toBe('0s');
      expect(formatDurationCompact(null)).toBe('0s');
      expect(formatDurationCompact(undefined)).toBe('0s');
      expect(formatDurationCompact(NaN)).toBe('0s');
    });

    it('formats sub-second and small durations without rounding to 0s', () => {
      expect(formatDurationCompact(0.05)).toBe('50ms');
      expect(formatDurationCompact(0.409)).toBe('409ms');
      expect(formatDurationCompact(0.605)).toBe('605ms');
      expect(formatDurationCompact(1)).toBe('1s');
      expect(formatDurationCompact(2.4)).toBe('2.4s');
    });

    it('formats durations under 60 seconds', () => {
      expect(formatDurationCompact(12)).toBe('12s');
      expect(formatDurationCompact(45.4)).toBe('45s');
      expect(formatDurationCompact(59)).toBe('59s');
    });

    it('formats durations between 1 minute and 1 hour', () => {
      expect(formatDurationCompact(293)).toBe('4m53s');
      expect(formatDurationCompact(1305)).toBe('21m45s');
    });

    it('formats durations over 1 hour', () => {
      expect(formatDurationCompact(3660)).toBe('1h1m');
      expect(formatDurationCompact(7325)).toBe('2h2m');
    });
  });

  describe('formatTtft', () => {
    it('handles falsy or invalid values with an em dash', () => {
      expect(formatTtft(null)).toBe('—');
      expect(formatTtft(undefined)).toBe('—');
      expect(formatTtft(0)).toBe('—');
      expect(formatTtft(-5)).toBe('—');
    });

    it('formats millisecond durations to compact seconds', () => {
      expect(formatTtft(15500)).toBe('15.5s');
      expect(formatTtft(800)).toBe('0.8s');
      expect(formatTtft(2400)).toBe('2.4s');
    });
  });

  describe('formatTps', () => {
    it('handles falsy or invalid values with an em dash', () => {
      expect(formatTps(null)).toBe('—');
      expect(formatTps(undefined)).toBe('—');
      expect(formatTps(0)).toBe('—');
    });

    it('formats high TPS as integer and low TPS with 1 decimal', () => {
      expect(formatTps(276)).toBe('276 tok/s');
      expect(formatTps(276.4)).toBe('276 tok/s');
      expect(formatTps(8.4)).toBe('8.4 tok/s');
    });
  });

  describe('formatTokensWithUnit', () => {
    it('formats zero or invalid tokens', () => {
      expect(formatTokensWithUnit(0)).toBe('0 tok');
      expect(formatTokensWithUnit(null)).toBe('0 tok');
      expect(formatTokensWithUnit(undefined)).toBe('0 tok');
    });

    it('formats thousands and millions with US comma separators', () => {
      expect(formatTokensWithUnit(7046587)).toBe('7,046,587 tok');
      expect(formatTokensWithUnit(414047)).toBe('414,047 tok');
      expect(formatTokensWithUnit(14876)).toBe('14,876 tok');
    });
  });

  describe('formatCompactTokens', () => {
    it('formats zero or invalid tokens', () => {
      expect(formatCompactTokens(0)).toBe('0 tok');
      expect(formatCompactTokens(null)).toBe('0 tok');
    });

    it('formats millions and thousands with compact suffixes', () => {
      expect(formatCompactTokens(7046587)).toBe('7M tok');
      expect(formatCompactTokens(7500000)).toBe('7.5M tok');
      expect(formatCompactTokens(414047)).toBe('414k tok');
      expect(formatCompactTokens(850)).toBe('850 tok');
    });
  });

  describe('pluralize', () => {
    it('handles English pluralization', () => {
      expect(pluralize(1, 'turn', 'turns', 'turns', 'en')).toBe('turn');
      expect(pluralize(7, 'turn', 'turns', 'turns', 'en')).toBe('turns');
      expect(pluralize(81, 'step', 'steps', 'steps', 'en')).toBe('steps');
    });

    it('handles Russian grammatical pluralization cases', () => {
      expect(pluralize(1, 'ход', 'хода', 'ходов', 'ru')).toBe('ход');
      expect(pluralize(2, 'ход', 'хода', 'ходов', 'ru')).toBe('хода');
      expect(pluralize(5, 'ход', 'хода', 'ходов', 'ru')).toBe('ходов');
      expect(pluralize(11, 'ход', 'хода', 'ходов', 'ru')).toBe('ходов');
      expect(pluralize(21, 'ход', 'хода', 'ходов', 'ru')).toBe('ход');
      expect(pluralize(81, 'шаг', 'шага', 'шагов', 'ru')).toBe('шаг');
      expect(pluralize(82, 'шаг', 'шага', 'шагов', 'ru')).toBe('шага');
      expect(pluralize(85, 'шаг', 'шага', 'шагов', 'ru')).toBe('шагов');
    });
  });
});

describe('SessionStatsPopover Component', () => {
  beforeEach(() => {
    setLanguage('en');
  });

  it('renders session statistics header and all 4 metrics correctly', () => {
    const html = renderToString(
      <SessionStatsPopover
        llmTimeSec={1305}
        toolTimeSec={293}
        ttftMs={15500}
        tpsValue={276}
      />
    );

    expect(html).toContain('Session statistics');
    expect(html).toContain('LLM time');
    expect(html).toContain('21m45s');
    expect(html).toContain('Tool time');
    expect(html).toContain('4m53s');
    expect(html).toContain('Avg time to first token (TTFT)');
    expect(html).toContain('15.5s');
    expect(html).toContain('Tokens per second (TPS)');
    expect(html).toContain('276 tok/s');
  });
});

describe('TokenUsagePopover Component', () => {
  beforeEach(() => {
    setLanguage('en');
  });

  it('renders token usage header, total count, and all 4 breakdown rows', () => {
    const html = renderToString(
      <TokenUsagePopover
        cacheHitRate={94}
        uncachedInput={414047}
        cachedInput={6617664}
        outputTokens={14876}
        totalTokens={7046587}
      />
    );

    expect(html).toContain('Token usage');
    expect(html).toContain('7,046,587 tok');
    expect(html).toContain('Cache hit');
    expect(html).toContain('94%');
    expect(html).toContain('Uncached input');
    expect(html).toContain('414,047 tok');
    expect(html).toContain('Cached input');
    expect(html).toContain('6,617,664 tok');
    expect(html).toContain('Output');
    expect(html).toContain('14,876 tok');
    expect(html).not.toContain('Cumulative');
  });

  it('renders cumulative totals where uncached + cached + output = total', () => {
    const totalInput = 7031711;
    const totalCached = 6617664;
    const totalOutput = 14876;
    const html = renderToString(
      <TokenUsagePopover
        cacheHitRate={(totalCached / totalInput) * 100}
        uncachedInput={totalInput - totalCached}
        cachedInput={totalCached}
        outputTokens={totalOutput}
        totalTokens={totalInput + totalOutput}
        turnCount={42}
      />
    );
    expect(html).toContain('7,046,587 tok');
    expect(html).toContain('414,047 tok');
    expect(html).toContain('6,617,664 tok');
    expect(html).toContain('14,876 tok');
    expect(html).toContain('94%');
  });
});

describe('ContextGauge Component UI Invariants', () => {
  beforeEach(() => {
    setLanguage('en');
  });

  it('renders all 3 pills and has no native browser title tooltips on status bar items', () => {
    const html = renderToString(
      <ContextGauge
        taskId="task-test-123"
        turns={7}
        contextWindow={128000}
        currentEstimatedTokens={60000}
      />
    );

    // Verify pills are rendered
    expect(html).toContain('7 turns');
    expect(html).toContain('Cache hit');
    expect(html).toMatch(/47(<!-- -->)?%/);

    // Verify UI invariant § 3.5: No native title attributes on the status bar container or pills
    // (Excluding internal ContextPopover progress segments if any)
    const statusBarMatches = html.match(/class="[^"]*select-none[^"]*"[^>]*title=/);
    expect(statusBarMatches).toBeNull();
  });

  it('keeps context fill based on inputTokens while streaming output ticks live in Token usage', () => {
    const breakdown = computeTokenBreakdown({
      taskId: 'CVH-073',
      telemetry: {
        inputTokens: 70000,
        outputTokens: 0,
        cacheReadTokens: 65000,
        cacheCreationTokens: 0,
        cacheHitRate: 93,
        durationMs: 0,
        tps: 0,
        systemTokens: 3234,
        toolTokens: 3005,
      },
      textChars: 50000,
      thoughtsLen: 0,
      outputsLen: 1,
      tools: [],
      feedLen: 5,
    });
    expect(breakdown.totalUsedTokens).toBe(70000);

    const summary = computeTokenDisplaySummary({
      telemetrySummary: {
        totalInputTokens: 1067814,
        totalCachedTokens: 995584,
        totalOutputTokens: 126128,
        totalTokens: 1193942,
        cacheHitRate: 93.2,
        turnCount: 28,
      },
      totalUsedTokens: breakdown.totalUsedTokens,
      streamedTurnTokens: 450,
      cumulativeOutputTokens: 126128,
      safeCacheHitRate: 93,
    });
    expect(summary.outputTokens).toBe(126578);
    expect(summary.totalTokens).toBe(1194392);
    expect(summary.uncachedInput).toBe(72230);
    expect(summary.cachedInput).toBe(995584);

    // setTaskTelemetrySummary clears streamedTurnTokens after turn completes (generationEndTime set)
    useDrawerStore.setState({
      streamedTurnTokens: { 'CVH-073': 450 },
      generationEndTime: { 'CVH-073': Date.now() },
    });
    useDrawerStore.getState().setTaskTelemetrySummary('CVH-073', {
      totalInputTokens: 1067814,
      totalCachedTokens: 995584,
      totalOutputTokens: 126600,
      totalTokens: 1194414,
      cacheHitRate: 93.2,
      turnCount: 29,
    });
    expect(useDrawerStore.getState().streamedTurnTokens['CVH-073']).toBe(0);
  });

  it('adds live streaming thoughts to thoughtTokens and totalUsedTokens without shrinking messageTokens', () => {
    // Settled state at turn start: 2200 thought chars (1000 tokens) already in inputTokens (70000)
    const baseTelemetry = {
      inputTokens: 70000,
      outputTokens: 0,
      cacheReadTokens: 65000,
      cacheCreationTokens: 0,
      cacheHitRate: 93,
      systemTokens: 3000,
      toolTokens: 2000,
      settledThoughtChars: 2200,
    };

    const atStart = computeTokenBreakdown({
      taskId: 'CVH-LIVE-THOUGHT',
      telemetry: baseTelemetry,
      textChars: 10000,
      thoughtChars: 2200,
      thoughtsLen: 1,
      outputsLen: 1,
      tools: [],
      feedLen: 2,
    });
    expect(atStart.thoughtTokens).toBe(1000);
    expect(atStart.messageTokens).toBe(64000);
    expect(atStart.totalUsedTokens).toBe(70000);

    // Model streams +4400 more thought chars (+2000 tokens) in the current turn
    const whileStreaming = computeTokenBreakdown({
      taskId: 'CVH-LIVE-THOUGHT',
      telemetry: baseTelemetry,
      textChars: 10000,
      thoughtChars: 6600,
      thoughtsLen: 2,
      outputsLen: 1,
      tools: [],
      feedLen: 3,
    });
    expect(whileStreaming.messageTokens).toBe(64000);
    expect(whileStreaming.thoughtTokens).toBe(3000);
    expect(whileStreaming.totalUsedTokens).toBe(72000);
  });

  it('snapshots settledThoughtChars on updateTelemetry and excludes thoughts from messageTokens when telemetry is undefined', () => {
    useDrawerStore.setState({
      streamEntries: {
        'CVH-SNAP': {
          thoughts: [{ id: 't1', timestamp: '12:00:00', type: 'thought', content: 'a'.repeat(2200) }],
          outputs: [],
        },
      },
    });
    useDrawerStore.getState().updateTelemetry('CVH-SNAP', {
      inputTokens: 10000,
      systemTokens: 1000,
      toolTokens: 2000,
    });
    expect(useDrawerStore.getState().taskTelemetry['CVH-SNAP'].settledThoughtChars).toBe(2200);

    // Partial update without inputTokens preserves settledThoughtChars
    useDrawerStore.getState().updateTelemetry('CVH-SNAP', { tps: 50 });
    expect(useDrawerStore.getState().taskTelemetry['CVH-SNAP'].settledThoughtChars).toBe(2200);

    // Reopened project (telemetry undefined, persisted tokenOverride) keeps thoughts out of messageTokens
    const reopened = computeTokenBreakdown({
      taskId: 'CVH-REOPENED',
      telemetry: undefined,
      tokenOverride: 10000,
      textChars: 0,
      thoughtChars: 2200,
      thoughtsLen: 0,
      outputsLen: 0,
      tools: [],
      feedLen: 2,
    });
    expect(reopened.thoughtTokens).toBe(1000);
    expect(reopened.systemPromptTokens + reopened.toolDefTokens + reopened.thoughtTokens + reopened.messageTokens).toBe(10000);
    expect(reopened.messageTokens).toBe(10000 - reopened.systemPromptTokens - reopened.toolDefTokens - 1000);
  });

  it('correctly calculates turns and steps avoiding double-counting parallel tool calls', () => {
    // 25 turns: each turn generates 1 thought, and 24 turns execute 2 tools in parallel (batch of 2), 1 turn executes 1 tool
    const tools = Array.from({ length: 49 }, (_, i) => ({
      id: `tool-${i}`,
      toolName: 'read_file',
      timestamp: '2026-11-11T12:00:00Z',
      durationMs: 100,
      status: 'success' as const,
      params: {},
      batch: i < 48 ? { index: (i % 2) + 1, total: 2 } : { index: 1, total: 1 },
    }));

    const thoughts = Array.from({ length: 25 }, (_, i) => ({
      id: `thought-${i}`,
      timestamp: '2026-11-11T12:00:00Z',
      type: 'thought' as const,
      content: 'Thinking...',
    }));

    const res = computeTurnsAndSteps({
      taskId: 'CVH-074',
      tools,
      thoughts,
      outputs: [],
    });

    expect(res.stepsCount).toBe(49);
    expect(res.effectiveTurns).toBe(25);

    // When turnCount from DB telemetry summary is provided, it is also respected
    const resWithSummary = computeTurnsAndSteps({
      taskId: 'CVH-074',
      turnCount: 25,
      tools,
      thoughts,
      outputs: [],
    });
    expect(resWithSummary.effectiveTurns).toBe(25);
  });

  it('separates toolOutputTokens from messageTokens and preserves exact total sum', () => {
    const breakdown = computeTokenBreakdown({
      taskId: 'SHOOTING-007.sub-1',
      telemetry: {
        inputTokens: 121206,
        outputTokens: 500,
        cacheReadTokens: 100000,
        cacheCreationTokens: 0,
        cacheHitRate: 82,
        systemTokens: 280,
        toolTokens: 1480,
        settledThoughtChars: 33935,
      },
      textChars: 4400,
      promptChars: 2200,
      thoughtChars: 33935,
      thoughtsLen: 5,
      outputsLen: 2,
      tools: [
        {
          id: 't-read-1',
          toolName: 'read_file',
          timestamp: '2026-12-15T11:00:00Z',
          durationMs: 20,
          status: 'success',
          params: { path: 'src/game/engine.ts' },
          stdout: 'x'.repeat(198000),
        },
      ],
      feedLen: 10,
    });

    expect(breakdown.systemPromptTokens).toBe(280);
    expect(breakdown.toolDefTokens).toBe(1480);
    expect(breakdown.thoughtTokens).toBe(Math.round(33935 / 2.2));
    expect(breakdown.toolOutputTokens).toBeGreaterThan(95000);
    expect(breakdown.messageTokens).toBeLessThan(6000);
    expect(
      breakdown.systemPromptTokens +
        breakdown.toolDefTokens +
        breakdown.toolOutputTokens +
        breakdown.thoughtTokens +
        breakdown.messageTokens
    ).toBe(breakdown.totalUsedTokens);
    expect(breakdown.totalUsedTokens).toBe(121206);
  });
});
