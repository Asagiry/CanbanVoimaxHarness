import { describe, it, expect, vi } from 'vitest';
import { resolveEffort, effortChip } from '../EffortSelector';
import { resolveSteerEffort } from '../steer/useSteerModelResolution';

vi.mock('../../../stores/languageStore', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    language: 'en',
  }),
}));

describe('EffortSelector helpers', () => {
  it('resolveEffort prefers task over persona, defaults to off', () => {
    expect(resolveEffort('high', 'low')).toBe('high');
    expect(resolveEffort(null, 'medium')).toBe('medium');
    expect(resolveEffort('off', 'low')).toBe('off');
    expect(resolveEffort(null, null)).toBe('off');
    expect(resolveEffort('bogus', null)).toBe('off');
  });

  it('effortChip maps high to Max', () => {
    expect(effortChip('high')).toBe('Max');
    expect(effortChip('medium')).toBe('Medium');
    expect(effortChip('off')).toBe('Off');
    expect(effortChip('low')).toBe('Low');
  });

  it('subagent inherits parent persona effort when subagent has no dedicated persona setting', () => {
    const inherited = resolveSteerEffort({
      activeSubagentId: 'SHOOTING-007.sub-1',
      subConfigEffort: undefined,
      subPersonaEffort: undefined,
      taskEffort: undefined,
      parentPersonaEffort: 'medium',
    });
    expect(resolveEffort(inherited.resolvedTaskEffort, inherited.personaEffort)).toBe('medium');

    // Explicit subagent override to 'off' must win over inherited 'medium'
    const overriddenOff = resolveSteerEffort({
      activeSubagentId: 'SHOOTING-007.sub-1',
      subConfigEffort: 'off',
      subPersonaEffort: undefined,
      taskEffort: undefined,
      parentPersonaEffort: 'medium',
    });
    expect(resolveEffort(overriddenOff.resolvedTaskEffort, overriddenOff.personaEffort)).toBe('off');

    // Dedicated subagent persona effort wins over parent persona effort
    const subPersonaWins = resolveSteerEffort({
      activeSubagentId: 'SHOOTING-007.sub-1',
      subConfigEffort: undefined,
      subPersonaEffort: 'high',
      taskEffort: undefined,
      parentPersonaEffort: 'low',
    });
    expect(resolveEffort(subPersonaWins.resolvedTaskEffort, subPersonaWins.personaEffort)).toBe('high');
  });
});
