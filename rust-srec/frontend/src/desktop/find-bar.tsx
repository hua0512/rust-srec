import { useCallback, useEffect, useRef, useState } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { ChevronDown, ChevronUp, Search, X } from 'lucide-react';

import { Button } from '@/components/ui/button';

import {
  clearMatches,
  currentMatch,
  FIND_IGNORE,
  findText,
  MATCH_LIMIT,
  scrollToMatch,
  showMatches,
} from './find-in-page';
import { isMac } from './platform';

/** Pages with running numbers change all the time. */
const PAGE_CHANGE_DELAY_MS = 500;

/** An open dialog keeps the focus, so the find bar could not be typed in. */
function dialogOpen(): boolean {
  return (
    document.querySelector(
      'dialog:modal, [role=dialog][data-state=open], [role=alertdialog][data-state=open]',
    ) !== null
  );
}

/** Finds text on the page, as Ctrl+F does in a browser. */
export function FindBar() {
  const [open, setOpen] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  /** Where the user was before typing in the find bar. */
  const returnRef = useRef<Element | null>(null);
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const modifier = isMac()
        ? event.metaKey && !event.ctrlKey
        : event.ctrlKey && !event.metaKey;
      if (
        !modifier ||
        event.altKey ||
        event.shiftKey ||
        event.key.toLowerCase() !== 'f' ||
        event.defaultPrevented ||
        dialogOpen()
      ) {
        return;
      }
      event.preventDefault();
      const focused = document.activeElement;
      if (!focused?.closest(`[${FIND_IGNORE}]`)) returnRef.current = focused;
      setOpen(true);
      inputRef.current?.select();
      inputRef.current?.focus();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);
  const close = () => {
    setOpen(false);
    const previous = returnRef.current;
    if (previous instanceof HTMLElement && previous.isConnected)
      previous.focus({ preventScroll: true });
  };
  return open && <OpenFindBar inputRef={inputRef} onClose={close} />;
}

function OpenFindBar({
  inputRef,
  onClose,
}: {
  inputRef: React.RefObject<HTMLInputElement | null>;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const barRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState('');
  const [{ ranges, index }, setFound] = useState<{
    ranges: Range[];
    index: number;
  }>({ ranges: [], index: 0 });
  const current = ranges[index];
  const currentRef = useRef(current);
  useEffect(() => {
    currentRef.current = current;
  }, [current]);

  const search = useCallback(() => {
    const ranges = findText(document.body, query);
    const index = currentMatch(ranges, currentRef.current ?? null);
    setFound({ ranges, index });
    return ranges[index];
  }, [query]);

  // Goes to a match for a new query, but stays put when only the page changes.
  useEffect(() => {
    const found = search();
    if (found) scrollToMatch(found);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const observer = new MutationObserver((changes) => {
      if (
        timer === undefined &&
        changes.some(({ target }) => !barRef.current?.contains(target))
      ) {
        timer = setTimeout(() => {
          timer = undefined;
          search();
        }, PAGE_CHANGE_DELAY_MS);
      }
    });
    observer.observe(document.body, {
      childList: true,
      characterData: true,
      subtree: true,
    });
    return () => {
      observer.disconnect();
      clearTimeout(timer);
    };
  }, [search]);

  useEffect(() => showMatches(ranges, current), [ranges, current]);
  useEffect(() => clearMatches, []);

  const go = (step: 1 | -1) => {
    if (ranges.length === 0) return;
    const next = (index + step + ranges.length) % ranges.length;
    setFound({ ranges, index: next });
    scrollToMatch(ranges[next]);
  };

  const position = index + 1;
  const count =
    ranges.length === MATCH_LIMIT
      ? `${MATCH_LIMIT.toLocaleString(i18n.locale)}+`
      : ranges.length;
  return (
    <div
      ref={barRef}
      {...{ [FIND_IGNORE]: '' }}
      role="search"
      className="fixed top-3 right-4 z-[140] flex w-[25rem] max-w-[calc(100vw-2rem)] items-center gap-1 rounded-xl border border-border bg-popover p-1.5 pl-3 text-popover-foreground shadow-xl motion-safe:animate-in motion-safe:duration-150 motion-safe:fade-in-0 motion-safe:slide-in-from-top-2"
      onKeyDown={(event) => {
        // Escape also gives up a Chinese or Japanese word being typed.
        if (event.key !== 'Escape' || event.nativeEvent.isComposing) return;
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }}
    >
      <Search
        className="size-4 shrink-0 text-muted-foreground"
        aria-hidden="true"
      />
      <input
        ref={inputRef}
        autoFocus
        type="text"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          // Enter also ends the input of a Chinese or Japanese word.
          if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
          event.preventDefault();
          go(event.shiftKey ? -1 : 1);
        }}
        autoComplete="off"
        spellCheck={false}
        aria-label={i18n._(msg`Find on this page`)}
        placeholder={i18n._(msg`Find on this page`)}
        className="h-8 min-w-0 flex-1 bg-transparent px-1 text-sm outline-none placeholder:text-muted-foreground"
      />
      <span
        role="status"
        className="shrink-0 px-1 text-xs text-muted-foreground tabular-nums"
      >
        {query.trim() !== '' &&
          (ranges.length === 0 ? (
            <Trans>Not found</Trans>
          ) : (
            <Trans>
              {position} of {count}
            </Trans>
          ))}
      </span>
      <Button
        variant="ghost"
        size="icon"
        className="size-8"
        disabled={ranges.length === 0}
        aria-label={i18n._(msg`Previous match`)}
        onClick={() => go(-1)}
      >
        <ChevronUp aria-hidden="true" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="size-8"
        disabled={ranges.length === 0}
        aria-label={i18n._(msg`Next match`)}
        onClick={() => go(1)}
      >
        <ChevronDown aria-hidden="true" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="size-8"
        aria-label={i18n._(msg`Close`)}
        onClick={onClose}
      >
        <X aria-hidden="true" />
      </Button>
    </div>
  );
}
