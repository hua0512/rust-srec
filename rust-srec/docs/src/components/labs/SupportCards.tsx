import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import {
  ArrowRight,
  Check,
  Coffee,
  Copy,
  ExternalLink,
  Heart,
  Maximize2,
  MessageCircle,
  Sparkles,
  Star,
  Wrench,
  X,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { preloadRoute } from '../../lib/preload';

function withBaseUrl(path: string): string {
  const base = import.meta.env.BASE_URL || '/';
  return base === '/'
    ? `/${path.replace(/^\//, '')}`
    : `${base.replace(/\/$/, '')}/${path.replace(/^\//, '')}`;
}

const CARD_ICONS = {
  star: Star,
  sponsors: Heart,
  contribute: Wrench,
  premium: Sparkles,
} as const;

export function SupportCards() {
  const { t, localize } = useI18n();
  const sp = t.labs.support;
  const [copiedQq, setCopiedQq] = useState(false);
  const [zoomedQr, setZoomedQr] = useState<{
    src: string;
    title: string;
    note?: string;
  } | null>(null);

  useEffect(() => {
    if (!zoomedQr) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setZoomedQr(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [zoomedQr]);

  const handleCopyQq = () => {
    void navigator.clipboard?.writeText(sp.qqGroupNumber);
    setCopiedQq(true);
    window.setTimeout(() => setCopiedQq(false), 1800);
  };

  const wxSrc = withBaseUrl('/images/donate_wx_qr.jpg');
  const alipaySrc = withBaseUrl('/images/donate_alipay_qr.png');
  const qqSrc = withBaseUrl('/images/qq_group_zh.jpg');

  return (
    <div className="not-prose my-6 space-y-6">
      <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
        {sp.cards.map((card) => {
          const Icon = CARD_ICONS[card.id] ?? Star;
          const dest = card.external ? card.href : localize(card.href);

          const inner = (
            <div className="flex h-full flex-col justify-between gap-3">
              <div>
                <div className="flex items-center gap-2">
                  <span className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--border)] bg-[var(--chrome)] text-[var(--brand)]">
                    <Icon className="h-4 w-4" aria-hidden="true" />
                  </span>
                  <h3 className="text-[15px] font-semibold text-[var(--fg)] group-hover:text-[var(--brand)]">
                    {card.title}
                  </h3>
                </div>
                <p className="mt-2 text-[13.5px] leading-relaxed text-[var(--muted)]">
                  {card.desc}
                </p>
              </div>
              <div className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-[var(--brand)]">
                <span>{card.cta}</span>
                {card.external ? (
                  <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                ) : (
                  <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                )}
              </div>
            </div>
          );

          const cls =
            'group block rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.04)] transition-all hover:border-[var(--brand-line)] hover:shadow-xs active:scale-[0.99]';

          return card.external ? (
            <a
              key={card.id}
              href={dest}
              target="_blank"
              rel="noopener noreferrer"
              className={cls}
            >
              {inner}
            </a>
          ) : (
            <Link
              key={card.id}
              to={dest}
              onMouseEnter={() => void preloadRoute(dest)}
              onFocus={() => void preloadRoute(dest)}
              className={cls}
            >
              {inner}
            </Link>
          );
        })}
      </div>

      {sp.buyMeACoffee ? (
        <a
          href={sp.buyMeACoffee.href}
          target="_blank"
          rel="noopener noreferrer"
          className="group flex flex-col gap-4 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.04)] transition-all hover:border-[var(--warn)]/45 hover:shadow-xs active:scale-[0.99] sm:flex-row sm:items-center sm:justify-between"
        >
          <div className="flex items-start gap-3.5">
            <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--warn)]/25 bg-[var(--warn-soft)] text-[var(--warn)]">
              <Coffee className="h-5 w-5" aria-hidden="true" />
            </span>
            <div className="min-w-0">
              <h3 className="text-[15.5px] font-semibold text-[var(--fg)] transition-colors group-hover:text-[var(--warn)]">
                {sp.buyMeACoffee.title}
              </h3>
              <p className="mt-1 text-[13.5px] leading-relaxed text-[var(--muted)]">
                {sp.buyMeACoffee.desc}
              </p>
            </div>
          </div>
          <span className="inline-flex shrink-0 items-center justify-center gap-2 rounded-xl bg-[#ffdd00] px-4 py-2.5 text-[13.5px] font-semibold text-[#18181b] shadow-[0_1px_2px_rgba(24,24,27,0.08)] transition-all group-hover:brightness-95 sm:self-center">
            <span>{sp.buyMeACoffee.cta}</span>
            <ExternalLink className="h-3.5 w-3.5 opacity-75" aria-hidden="true" />
          </span>
        </a>
      ) : null}

      {sp.showDomesticSupport ? (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          {/* WeChat QR */}
          <div className="flex flex-col items-center rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-center shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
            <button
              type="button"
              onClick={() =>
                setZoomedQr({ src: wxSrc, title: sp.wechatTitle, note: sp.wechatNote })
              }
              aria-label={`${sp.wechatTitle} — ${t.labs.showcase.zoomLabel}`}
              className="group relative cursor-zoom-in overflow-hidden rounded-xl border border-[var(--border)] bg-white p-1.5 shadow-2xs transition-all duration-150 hover:border-[var(--brand-line)] hover:shadow-sm active:scale-[0.98]"
            >
              <img
                src={wxSrc}
                alt={sp.wechatTitle}
                width={192}
                height={192}
                loading="lazy"
                className="block h-44 w-44 rounded-lg object-contain sm:h-48 sm:w-48"
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-2 bottom-2 inline-flex h-6 w-6 items-center justify-center rounded-md border border-black/10 bg-white/90 text-zinc-700 opacity-0 shadow-xs transition-opacity group-hover:opacity-100"
              >
                <Maximize2 className="h-3 w-3" />
              </span>
            </button>
            <div className="mt-3.5 inline-flex items-center gap-2 text-[14px] font-semibold text-[var(--fg)]">
              <span className="h-2 w-2 shrink-0 rounded-full bg-[#07c160]" aria-hidden="true" />
              <span>{sp.wechatTitle}</span>
            </div>
            {sp.wechatNote ? (
              <p className="mt-1 text-[12px] text-[var(--muted)]">{sp.wechatNote}</p>
            ) : null}
          </div>

          {/* Alipay QR */}
          <div className="flex flex-col items-center rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-center shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
            <button
              type="button"
              onClick={() =>
                setZoomedQr({ src: alipaySrc, title: sp.alipayTitle, note: sp.alipayNote })
              }
              aria-label={`${sp.alipayTitle} — ${t.labs.showcase.zoomLabel}`}
              className="group relative cursor-zoom-in overflow-hidden rounded-xl border border-[var(--border)] bg-white p-1.5 shadow-2xs transition-all duration-150 hover:border-[var(--brand-line)] hover:shadow-sm active:scale-[0.98]"
            >
              <img
                src={alipaySrc}
                alt={sp.alipayTitle}
                width={192}
                height={192}
                loading="lazy"
                className="block h-44 w-44 rounded-lg object-contain sm:h-48 sm:w-48"
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-2 bottom-2 inline-flex h-6 w-6 items-center justify-center rounded-md border border-black/10 bg-white/90 text-zinc-700 opacity-0 shadow-xs transition-opacity group-hover:opacity-100"
              >
                <Maximize2 className="h-3 w-3" />
              </span>
            </button>
            <div className="mt-3.5 inline-flex items-center gap-2 text-[14px] font-semibold text-[var(--fg)]">
              <span className="h-2 w-2 shrink-0 rounded-full bg-[#1677ff]" aria-hidden="true" />
              <span>{sp.alipayTitle}</span>
            </div>
            {sp.alipayNote ? (
              <p className="mt-1 text-[12px] text-[var(--muted)]">{sp.alipayNote}</p>
            ) : null}
          </div>

          {/* QQ Group */}
          <div className="flex flex-col items-center justify-between rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-center shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
            <button
              type="button"
              onClick={() =>
                setZoomedQr({ src: qqSrc, title: sp.qqTitle, note: sp.qqGroupNumber })
              }
              aria-label={`${sp.qqTitle} — ${t.labs.showcase.zoomLabel}`}
              className="group relative cursor-zoom-in overflow-hidden rounded-xl border border-[var(--border)] bg-white p-1.5 shadow-2xs transition-all duration-150 hover:border-[var(--brand-line)] hover:shadow-sm active:scale-[0.98]"
            >
              <img
                src={qqSrc}
                alt={sp.qqTitle}
                width={192}
                height={192}
                loading="lazy"
                className="block h-44 w-44 rounded-lg object-contain sm:h-48 sm:w-48"
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-2 bottom-2 inline-flex h-6 w-6 items-center justify-center rounded-md border border-black/10 bg-white/90 text-zinc-700 opacity-0 shadow-xs transition-opacity group-hover:opacity-100"
              >
                <Maximize2 className="h-3 w-3" />
              </span>
            </button>
            <div className="mt-3.5 w-full">
              <div className="inline-flex items-center gap-1.5 text-[14px] font-semibold text-[var(--fg)]">
                <MessageCircle className="h-3.5 w-3.5 text-[var(--brand)]" aria-hidden="true" />
                <span>{sp.qqTitle}</span>
              </div>
              <div className="mt-2 flex items-center justify-center gap-2">
                <code className="rounded-md border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5 font-mono text-[12.5px] text-[var(--fg)]">
                  {sp.qqGroupNumber}
                </code>
                <button
                  type="button"
                  onClick={handleCopyQq}
                  className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--fg)] transition-all hover:border-[var(--brand-line)] hover:text-[var(--brand)] active:scale-[0.97]"
                >
                  {copiedQq ? (
                    <>
                      <Check className="h-3 w-3 text-[var(--ok)]" aria-hidden="true" />
                      <span>{sp.qqCopiedLabel}</span>
                    </>
                  ) : (
                    <>
                      <Copy className="h-3 w-3" aria-hidden="true" />
                      <span>{sp.qqCopyLabel}</span>
                    </>
                  )}
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      {/* QR Lightbox Modal */}
      {zoomedQr ? (
        <div
          className="rs-backdrop-in fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-xs"
          onClick={() => setZoomedQr(null)}
          role="dialog"
          aria-modal="true"
        >
          <div
            className="rs-modal-in relative w-full max-w-sm rounded-2xl border border-[var(--border)] bg-[var(--surface)] p-5 text-center shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-[15px] font-semibold text-[var(--fg)]">
                {zoomedQr.title}
              </span>
              <button
                type="button"
                onClick={() => setZoomedQr(null)}
                aria-label={t.labs.showcase.closeLabel}
                className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md border border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] transition-all hover:text-[var(--brand)] active:scale-[0.96]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <img
              src={zoomedQr.src}
              alt={zoomedQr.title}
              className="mx-auto mt-3 h-72 w-72 rounded-xl border border-[var(--border)] bg-white p-2 object-contain shadow-xs"
            />
            {zoomedQr.note ? (
              <p className="mt-3 text-[12.5px] text-[var(--muted)]">{zoomedQr.note}</p>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}
