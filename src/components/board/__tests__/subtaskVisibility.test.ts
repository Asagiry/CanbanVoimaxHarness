import React from 'react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderToString } from 'react-dom/server';
import KanbanColumn from '../KanbanColumn';
import { useBoardStore } from '../../../stores/boardStore';
import { useCortexStore } from '../../../stores/cortexStore';
import { setLanguage } from '../../../stores/languageStore';
import type { KanbanTask, PipelineStage } from '../../../types';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue([]),
}));

vi.mock('@hello-pangea/dnd', () => ({
  Droppable: ({ children }: { children: any }) =>
    children(
      { innerRef: () => {}, droppableProps: {}, placeholder: null },
      { isDraggingOver: false }
    ),
  Draggable: ({ children }: { children: any }) =>
    children(
      { innerRef: () => {}, draggableProps: { style: {} }, dragHandleProps: {} },
      { isDragging: false }
    ),
}));

describe('KanbanColumn subtask visibility invariants', () => {
  const devStage: PipelineStage = {
    id: 'dev',
    title: 'Developer',
    color: '#0284c7',
    persona: 'developer',
    icon: 'Wrench',
    modelOverride: null,
  };

  const readyStage: PipelineStage = {
    id: 'ready',
    title: 'Ready',
    color: '#10b981',
    terminal: true,
    icon: 'Check',
    persona: null,
    modelOverride: null,
  };

  function createTestTask(overrides: Partial<KanbanTask>): KanbanTask {
    return {
      id: 'task-test',
      title: 'Test',
      description: 'Test description',
      priority: 'medium',
      stageId: 'dev',
      boardId: 'development',
      persona: 'cvh-dev',
      status: 'idle',
      activeStageDuration: 0,
      stageDurations: {},
      totalElapsed: 0,
      isTimerRunning: false,
      returnsCount: 0,
      createdAt: 1000,
      updatedAt: 1000,
      ...overrides,
    };
  }

  beforeEach(() => {
    setLanguage('en');
    useCortexStore.setState({ focusedStageId: null, agentPersonas: [] } as never);
    useBoardStore.setState({
      stages: [devStage, readyStage],
      columns: [devStage, readyStage],
      tasks: [],
      hoveredTaskId: null,
      activeQuestions: {},
      hookStates: {},
    });
  });

  it('renders subtask in Developer column when parent is not in doneParentIds', () => {
    const subtask = createTestTask({
      id: 'CVH-052.1',
      title: 'Hooks (Developer)',
      parentId: 'CVH-052',
      stageId: 'dev',
      status: 'running',
    });

    const html = renderToString(
      React.createElement(KanbanColumn, {
        stage: devStage,
        tasks: [subtask],
        index: 1,
        doneParentIds: new Set<string>(),
      })
    );

    expect(html).toContain('CVH-052.1');
    expect(html).toContain('Hooks (Developer)');
  });

  it('hides subtask in Developer column when parent is in doneParentIds and hides subtasks in Ready column', () => {
    const parentInReady = createTestTask({
      id: 'CVH-050',
      title: 'Parent Task',
      stageId: 'ready',
      status: 'done',
      completedAt: 2000,
    });

    const finishedSubtask = createTestTask({
      id: 'CVH-050.1',
      title: 'Subtask Hidden',
      parentId: 'CVH-050',
      stageId: 'dev',
      status: 'done',
    });

    const devHtml = renderToString(
      React.createElement(KanbanColumn, {
        stage: devStage,
        tasks: [finishedSubtask],
        index: 1,
        doneParentIds: new Set(['CVH-050']),
      })
    );
    expect(devHtml).not.toContain('CVH-050.1');

    const readyHtml = renderToString(
      React.createElement(KanbanColumn, {
        stage: readyStage,
        tasks: [parentInReady, { ...finishedSubtask, stageId: 'ready' }],
        index: 2,
        doneParentIds: new Set(['CVH-050']),
      })
    );
    expect(readyHtml).toContain('CVH-050');
    expect(readyHtml).not.toContain('CVH-050.1');
  });
});
