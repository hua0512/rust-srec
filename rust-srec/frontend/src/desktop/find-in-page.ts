/** More would only slow the page down. */
export const MATCH_LIMIT = 1_000;

const HIGHLIGHTS = { all: 'find-match', current: 'find-current' };
/** Stands where one line or box ends, so that no match goes across. */
const BREAK = '\uFFFC';

/** Elements marked with it are left out, like the find bar itself. */
export const FIND_IGNORE = 'data-find-ignore';

/**
 * Text that no range can mark, and `sr-only`, which is on the page only for
 * screen readers.
 */
const LEFT_OUT = `[${FIND_IGNORE}], .sr-only, textarea, select`;

/** The text below `root` that is shown, with the node each part comes from. */
function visibleText(root: Element) {
  const nodes: Text[] = [];
  const starts: number[] = [];
  let text = '';
  const visit = (parent: Element) => {
    for (const node of parent.childNodes) {
      if (node instanceof Text) {
        nodes.push(node);
        starts.push(text.length);
        text += node.data;
      } else if (node instanceof HTMLElement) {
        if (node.matches(LEFT_OUT)) continue;
        const { display, visibility, opacity } = getComputedStyle(node);
        if (
          display === 'none' ||
          visibility === 'hidden' ||
          // Shown only while the pointer is over it.
          opacity === '0'
        ) {
          continue;
        }
        const inline = display === 'inline' || display === 'contents';
        if (!inline) text += BREAK;
        visit(node);
        if (!inline || node instanceof HTMLBRElement) text += BREAK;
      }
    }
  };
  visit(root);
  return { nodes, starts, text };
}

/** The places where `query` is shown below `root`, in reading order. */
export function findText(root: Element, query: string): Range[] {
  const wanted = query.trim();
  if (wanted === '') return [];
  const pattern = wanted
    .replace(/[\\^$.*+?()[\]{}|]/g, '\\$&')
    .replace(/\s+/g, '\\s+');
  const { nodes, starts, text } = visibleText(root);
  const ranges: Range[] = [];
  let index = 0;
  /** Later offsets are asked for later, so it only goes forward. */
  const place = (offset: number): [Text, number] => {
    while (index + 1 < nodes.length && starts[index + 1] <= offset) index++;
    return [nodes[index], offset - starts[index]];
  };
  for (const match of text.matchAll(new RegExp(pattern, 'giu'))) {
    const range = document.createRange();
    range.setStart(...place(match.index));
    // The end belongs to the node of the last character.
    const [node, offset] = place(match.index + match[0].length - 1);
    range.setEnd(node, offset + 1);
    ranges.push(range);
    if (ranges.length === MATCH_LIMIT) break;
  }
  return ranges;
}

/**
 * Which match to go to: the one `previous` was at, or the next one after it.
 * Without a previous one, the first below the top of the window.
 */
export function currentMatch(ranges: Range[], previous: Range | null): number {
  const index = ranges.findIndex((range) =>
    previous
      ? range.compareBoundaryPoints(Range.START_TO_START, previous) >= 0
      : range.getBoundingClientRect().bottom > 0,
  );
  return Math.max(0, index);
}

export function showMatches(ranges: Range[], current: Range | undefined): void {
  if (ranges.length === 0) {
    clearMatches();
    return;
  }
  CSS.highlights.set(HIGHLIGHTS.all, new Highlight(...ranges));
  const highlight = new Highlight(...(current ? [current] : []));
  highlight.priority = 1;
  CSS.highlights.set(HIGHLIGHTS.current, highlight);
}

export function clearMatches(): void {
  for (const name of Object.values(HIGHLIGHTS)) CSS.highlights.delete(name);
}

export function scrollToMatch(range: Range): void {
  range.startContainer.parentElement?.scrollIntoView({
    block: 'center',
    inline: 'nearest',
  });
  // One element can be longer than the window, such as a log.
  const { top, bottom } = range.getBoundingClientRect();
  if (top < 0 || bottom > window.innerHeight) {
    window.scrollBy({ top: top - window.innerHeight / 2 });
  }
}
