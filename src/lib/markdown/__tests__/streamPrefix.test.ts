import { describe, expect, it } from 'vitest';
import {
  splitSettledMarkdownPrefix,
  extractLatestReasoningHeading,
} from '../streamPrefix';

describe('splitSettledMarkdownPrefix', () => {
  it('keeps short texts unsplit', () => {
    expect(splitSettledMarkdownPrefix('Hello\n\nworld')).toEqual(['', 'Hello\n\nworld']);
  });

  it('splits at the last blank line outside code fences', () => {
    const p1 = 'A'.repeat(90);
    const p2 = 'B'.repeat(90);
    const tail = 'Streaming tail line';
    const input = `${p1}\n\n${p2}\n\n${tail}`;
    const [settled, active] = splitSettledMarkdownPrefix(input);
    expect(settled).toBe(`${p1}\n\n${p2}\n\n`);
    expect(active).toBe(tail);
  });

  it('never splits inside an open fenced code block', () => {
    const intro = 'Intro paragraph '.repeat(10);
    const code = '```ts\nconst a = 1;\n\nconst b = 2;\n// still streaming';
    const input = `${intro}\n\n${code}`;
    const [settled, active] = splitSettledMarkdownPrefix(input);
    expect(settled).toBe(`${intro}\n\n`);
    expect(active).toBe(code);
  });

  it('resumes splitting after a fenced code block closes', () => {
    const intro = 'Intro paragraph '.repeat(10);
    const code = '```ts\nconst a = 1;\n\nconst b = 2;\n```';
    const tail = 'After code block';
    const input = `${intro}\n\n${code}\n\n${tail}`;
    const [settled, active] = splitSettledMarkdownPrefix(input);
    expect(settled).toBe(`${intro}\n\n${code}\n\n`);
    expect(active).toBe(tail);
  });
});

describe('extractLatestReasoningHeading', () => {
  it('returns the latest bold heading from thinking trace', () => {
    const trace = '**Inspecting routes**\nLooking at router.ts...\n\n**Checking auth middleware**\nLine 42 checks JWT.';
    expect(extractLatestReasoningHeading(trace)).toBe('Checking auth middleware');
  });

  it('returns the latest ATX heading when present', () => {
    const trace = '### First step\nsome text\n## Verify DB schema\nchecking migrations';
    expect(extractLatestReasoningHeading(trace)).toBe('Verify DB schema');
  });

  it('returns null for plain prose without headings', () => {
    expect(extractLatestReasoningHeading('just thinking aloud about a function')).toBeNull();
  });
});
