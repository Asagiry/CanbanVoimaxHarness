import { describe, it, expect } from 'vitest';
import { isRuntimeRule } from '../RuntimeRuleIcon';

describe('isRuntimeRule helper', () => {
  it('identifies runtime rule filenames correctly (positive cases)', () => {
    expect(isRuntimeRule('runtime.md')).toBe(true);
    expect(isRuntimeRule('runtime')).toBe(true);
    expect(isRuntimeRule('RUNTIME.MD')).toBe(true);
    expect(isRuntimeRule('Runtime.md')).toBe(true);
    expect(isRuntimeRule('Runtime')).toBe(true);
    expect(isRuntimeRule('  runtime.md  ')).toBe(true);
    expect(isRuntimeRule('  runtime  ')).toBe(true);
  });

  it('rejects non-runtime rule filenames (negative cases)', () => {
    expect(isRuntimeRule('architecture.md')).toBe(false);
    expect(isRuntimeRule('backend_map.md')).toBe(false);
    expect(isRuntimeRule('frontend_map.md')).toBe(false);
    expect(isRuntimeRule('runtime.txt')).toBe(false);
    expect(isRuntimeRule('run')).toBe(false);
    expect(isRuntimeRule('')).toBe(false);
    expect(isRuntimeRule('   ')).toBe(false);
    expect(isRuntimeRule(null)).toBe(false);
    expect(isRuntimeRule(undefined)).toBe(false);
  });
});
