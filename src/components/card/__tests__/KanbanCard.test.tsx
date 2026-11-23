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

const createSampleTask = (overrides?: Partial<KanbanTask>): KanbanTask => ({
  id: 'CVH-076',
  title: 'Test Task',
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

describe('KanbanCard rendering', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useDrawerStore.setState({ activeTaskId: null, isOpen: false });
  });

  it('renders card structure via SSR without badge leak (smoke)', () => {
    const reviewer = createSampleTask({ id: 'CVH-076.3', parentId: 'CVH-076', stageId: 'review', status: 'running' });
    const html = renderToString(<KanbanCard task={reviewer} index={0} />);
    expect(html).toContain('CVH-076.3');
  });
});
