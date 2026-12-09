import { Trans } from '@lingui/react/macro';
import { useQuery } from '@tanstack/react-query';
import { systemHealthQueryOptions } from '@/api/dashboard';

const UI_BUILD =
  typeof import.meta.env.VITE_UI_BUILD === 'string' &&
  import.meta.env.VITE_UI_BUILD.length > 0
    ? import.meta.env.VITE_UI_BUILD
    : 'dev';

export function Footer() {
  const { data: backendVersion } = useQuery({
    ...systemHealthQueryOptions,
    select: (health) => health.version,
    staleTime: 5 * 60 * 1000,
    retry: false,
    refetchOnWindowFocus: false,
  });

  const backendLabel = backendVersion ?? '-';

  return (
    <div
      data-slot="site-footer"
      className="z-20 w-full bg-transparent border-solid [border-top-width:var(--card-border-width,1px)] [border-color:var(--header-border)]"
    >
      <div className="mx-4 sm:mx-8 flex h-14 items-center">
        <p className="text-xs md:text-sm leading-loose text-muted-foreground text-left">
          <Trans>
            Powered by{' '}
            <a
              href="https://github.com/hua0512/rust-srec"
              target="_blank"
              rel="noopener noreferrer"
              className="font-medium underline underline-offset-4"
            >
              Rust-srec
            </a>
            .
          </Trans>{' '}
          <Trans>Backend: {backendLabel}</Trans>{' '}
          <span className="mx-1 opacity-60 text-[10px]">|</span>{' '}
          <Trans>UI: {UI_BUILD}</Trans>
        </p>
      </div>
    </div>
  );
}
