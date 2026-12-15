/**
 * OpenCode Rune-inspired streaming markdown utilities:
 * 1. Settled-prefix splitting: isolates the immutable top-level markdown prefix
 *    from the actively streaming tail so React.memo skips re-parsing/re-rendering
 *    settled blocks on every SSE token.
 * 2. Live reasoning heading extraction: pulls the latest concise bold/ATX heading
 *    from a thinking trace for a calm, single-line header preview.
 */

const FENCE_RE = /^[ \t]{0,3}(`{3,}|~{3,})/;

/**
 * Splits streaming markdown into `[settledPrefix, activeTail]` at the last safe
 * top-level blank-line boundary outside any open fenced code block.
 */
export function splitSettledMarkdownPrefix(text: string): [string, string] {
  if (!text || text.length < 120) {
    return ['', text];
  }

  let openFenceChar: string | null = null;
  let openFenceLen = 0;
  let lastSafeSplit = -1;
  let pos = 0;
  const len = text.length;

  while (pos < len) {
    const nl = text.indexOf('\n', pos);
    const lineEnd = nl === -1 ? len : nl;
    const rawLine = text.slice(pos, lineEnd);
    const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;

    const fenceMatch = FENCE_RE.exec(line);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      const ch = marker[0];
      if (openFenceChar === null) {
        openFenceChar = ch;
        openFenceLen = marker.length;
      } else if (
        openFenceChar === ch &&
        marker.length >= openFenceLen &&
        line.slice(fenceMatch[0].length).trim() === ''
      ) {
        openFenceChar = null;
        openFenceLen = 0;
      }
    } else if (openFenceChar === null && line.trim() === '' && pos > 0 && nl !== -1) {
      // Blank line outside any code fence: safe top-level boundary right after it.
      lastSafeSplit = nl + 1;
    }

    if (nl === -1) break;
    pos = nl + 1;
  }

  if (lastSafeSplit <= 0 || lastSafeSplit >= len) {
    return ['', text];
  }

  return [text.slice(0, lastSafeSplit), text.slice(lastSafeSplit)];
}

const ATX_HEADING_RE = /^[ \t]*#{1,4}[ \t]+(.+?)[ \t]*#*$/;
const BOLD_HEADING_RE = /^[ \t]*\*\*([^*\n]{3,90})\*\*[ \t]*:?\s*$/;

/**
 * Extracts the most recent concise heading from a streaming thinking/reasoning block
 * (e.g. `**Checking auth middleware**` or `### Verify hooks`), returning null if none.
 */
export function extractLatestReasoningHeading(text: string): string | null {
  if (!text) return null;
  const lines = text.split('\n');
  for (let i = lines.length - 1; i >= 0; i--) {
    const line = lines[i].trim();
    if (!line) continue;
    const bold = BOLD_HEADING_RE.exec(line);
    if (bold) {
      return bold[1].trim();
    }
    const atx = ATX_HEADING_RE.exec(line);
    if (atx) {
      const cleaned = atx[1].replace(/\*\*/g, '').trim();
      if (cleaned.length >= 3 && cleaned.length <= 90) {
        return cleaned;
      }
    }
  }
  return null;
}
