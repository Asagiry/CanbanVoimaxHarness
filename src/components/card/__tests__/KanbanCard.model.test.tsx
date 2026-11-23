import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderToString } from 'react-dom/server';
import KanbanCard from '../KanbanCard';
import { KanbanTask } from '../../../types';
import { useDrawerStore } from '../../../stores/drawerStore';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue([]),
}));

vi.mock('@hello-pangea/dnd', () => ({
  Draggable: ({ children }: { children: any }) =>
    children(
      { innerRef: () => {}, draggableProps: { style: {} }, dragHandleProps: {} },
      { isDragging: false }
    ),
}));

const createTask = (overrides?: Partial<KanbanTask>): KanbanTask => ({
  id: 'CVH-088',
  title: 'Model Task',
  description: 'desc',
  priority: 'medium',
  stageId: 'dev',
  boardId: 'development',
  persona: 'cvh-dev',
  status: 'running',
  activeStageDuration: 0,
  stageDurations: {},
  totalElapsed: 0,
  isTimerRunning: false,
  returnsCount: 0,
  createdAt: 1000,
  updatedAt: 1000,
  ...overrides,
});

describe('KanbanCard model display integration', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useDrawerStore.setState({ activeTaskId: null, isOpen: false });
  });

  it('renders explicit task steer model on card', () => {
    const html = renderToString(
      <KanbanCard task={createTask({ providerId: 'p1', model: 'steer-model-1' })} index={0} />
    );
    expect(html).toContain('steer-model-1');
  });
});
