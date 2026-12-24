import { SaxesParser, type SaxesTagPlain } from 'saxes';

export type DanmuKind = 'chat' | 'gift' | 'superchat';

export interface DanmuPrice {
  yuan: number;
  /** Converted from a currency that has no fixed rate to the yuan. */
  estimated: boolean;
}

export interface DanmuComment {
  kind: DanmuKind;
  time: number;
  mode: number;
  /** `0xRRGGBB`, or `null` when the element carries no colour. */
  color: number | null;
  timestampMs: number | null;
  userHash: string;
  rowId: string;
  username?: string;
  content: string;
  /** What the sender paid. Missing when that is nothing or unknown. */
  price?: DanmuPrice;
}

interface ActiveComment {
  elementName: 'd' | 'gift' | 'guard' | 'sc';
  comment: DanmuComment;
  captureText: boolean;
}

function parseNumber(value: string | null | undefined): number | null {
  if (value == null || value.trim() === '') return null;

  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

export function normalizeDanmuTimestamp(
  value: string | null | undefined,
): number | null {
  const timestamp = parseNumber(value);
  if (timestamp === null) return null;

  return Math.abs(timestamp) < 100_000_000_000 ? timestamp * 1000 : timestamp;
}

function parseLegacyIdentity(value: string): {
  rowId: string;
  username?: string;
} {
  const match = value.match(/^(.*?)\s+user=(.*)$/);
  if (!match) return { rowId: value };

  return { rowId: match[1], username: match[2] };
}

function parseStandardComment(
  attributes: Record<string, string>,
): DanmuComment | null {
  const parts = attributes.p?.split(',');
  if (!parts || parts.length < 8) return null;

  const time = parseNumber(parts[0]);
  const mode = parseNumber(parts[1]);
  if (time === null || mode === null) return null;

  const legacyIdentity = parseLegacyIdentity(parts[7]);
  return {
    kind: 'chat',
    time,
    mode,
    color: parseNumber(parts[3]),
    timestampMs: normalizeDanmuTimestamp(parts[4]),
    userHash: parts[6],
    rowId: legacyIdentity.rowId,
    username: attributes.user || legacyIdentity.username,
    content: '',
  };
}

/** Currencies that the backend converts at an estimated rate. */
const ESTIMATED_COINS = new Set([
  'tiktok_coin',
  'bigo_diamond',
  'twitch_bit',
  'soop_balloon',
]);

function toPrice(yuan: number, coin?: string): DanmuPrice | undefined {
  if (!(yuan > 0)) return undefined;
  return { yuan, estimated: coin !== undefined && ESTIMATED_COINS.has(coin) };
}

/** A `<gift>`, or a `<guard>`, which names its count differently. */
function parseGift(
  attributes: Record<string, string>,
  countAttribute: 'giftcount' | 'count',
  index: number,
): DanmuComment | null {
  const time = parseNumber(attributes.ts);
  if (time === null) return null;

  const giftName = attributes.giftname || 'Gift';
  const giftCount = attributes[countAttribute];
  // `price` is for one gift, in thousandths of a yuan.
  const milliYuan =
    (parseNumber(attributes.price) ?? 0) * (parseNumber(giftCount) ?? 1);
  return {
    kind: 'gift',
    time,
    mode: 1,
    color: null,
    timestampMs: normalizeDanmuTimestamp(attributes.timestamp),
    userHash: attributes.uid || '',
    rowId: `gift-${index}`,
    username: attributes.user || undefined,
    content: giftCount ? `${giftName} x${giftCount}` : giftName,
    price: toPrice(milliYuan / 1000, attributes.coin),
  };
}

function parseSuperChat(
  attributes: Record<string, string>,
  index: number,
): DanmuComment | null {
  const time = parseNumber(attributes.ts);
  if (time === null) return null;

  return {
    kind: 'superchat',
    time,
    mode: 5,
    color: null,
    timestampMs: normalizeDanmuTimestamp(attributes.timestamp),
    userHash: attributes.uid || '',
    rowId: `sc-${index}`,
    username: attributes.user || undefined,
    content: '',
    // In yuan, unlike the `price` of a gift.
    price: toPrice(parseNumber(attributes.price) ?? 0),
  };
}

export class DanmuStreamParser {
  private readonly parser = new SaxesParser({ xmlns: false, position: false });
  private readonly comments: DanmuComment[] = [];
  private activeComment: ActiveComment | null = null;
  private elementIndex = 0;
  private isChronological = true;
  private parseError: Error | null = null;

  constructor() {
    this.parser.on('opentag', (tag) => this.handleOpenTag(tag));
    this.parser.on('text', (text) => this.appendText(text));
    this.parser.on('cdata', (text) => this.appendText(text));
    this.parser.on('closetag', (tag) => this.handleCloseTag(tag));
    this.parser.on('error', (error) => {
      this.parseError ??= error;
    });
  }

  write(chunk: string): void {
    this.parser.write(chunk);
  }

  finish(): DanmuComment[] {
    this.parser.close();
    if (this.parseError) throw new Error('Invalid danmu XML');

    if (!this.isChronological) {
      this.comments.sort((a, b) => a.time - b.time);
    }
    return this.comments;
  }

  private handleOpenTag(tag: SaxesTagPlain): void {
    let comment: DanmuComment | null = null;
    let captureText = false;

    if (tag.name === 'd') {
      comment = parseStandardComment(tag.attributes);
      captureText = true;
    } else if (tag.name === 'gift') {
      comment = parseGift(tag.attributes, 'giftcount', this.elementIndex);
    } else if (tag.name === 'guard') {
      comment = parseGift(tag.attributes, 'count', this.elementIndex);
    } else if (tag.name === 'sc') {
      comment = parseSuperChat(tag.attributes, this.elementIndex);
      captureText = true;
    } else {
      return;
    }

    this.elementIndex += 1;
    if (comment) {
      this.activeComment = {
        elementName: tag.name,
        comment,
        captureText,
      };
    }
  }

  private appendText(text: string): void {
    if (this.activeComment?.captureText) {
      this.activeComment.comment.content += text;
    }
  }

  private handleCloseTag(tag: SaxesTagPlain): void {
    if (tag.name !== this.activeComment?.elementName) return;

    const comment = this.activeComment.comment;
    const previous = this.comments.at(-1);
    if (previous && previous.time > comment.time) {
      this.isChronological = false;
    }
    this.comments.push(comment);
    this.activeComment = null;
  }
}
