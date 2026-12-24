import { Trans } from '@lingui/react/macro';
import { MenuIcon } from 'lucide-react';

import { ConnectionStatusIndicator } from '@/components/connection-status-indicator';
import { CredentialAttentionIndicator } from '@/components/credential-attention-indicator';
import { InterruptedOutputsIndicator } from '@/components/interrupted-outputs-indicator';
import { LanguageSwitcher } from '@/components/language-switcher';
import { PageBreadcrumb } from '@/components/layout/page-breadcrumb';
import { ProcessingJobsIndicator } from '@/components/processing-jobs-indicator';
import { StalledOperationsIndicator } from '@/components/stalled-operations-indicator';
import { UploadStatusIndicator } from '@/components/upload-status-indicator';
import { ModeToggle } from '@/components/sidebar/mode-toggle';
import { Button } from '@/components/ui/button';
import { useSidebar } from '@/components/ui/sidebar';

export function SiteHeader() {
  const { isMobile, toggleSidebar } = useSidebar();

  return (
    <header
      data-slot="site-header"
      className="sticky top-0 z-15 w-full [background-color:var(--header-surface)] border-solid [border-bottom-width:var(--card-border-width,1px)] [border-color:var(--header-border)] [backdrop-filter:var(--header-backdrop,none)]"
    >
      <div className="px-4 sm:px-8 flex h-14 items-center gap-2">
        <div className="flex min-w-0 flex-1 items-center space-x-3 sm:space-x-4 lg:space-x-0">
          {isMobile ? (
            <Button
              className="h-8 shrink-0"
              variant="outline"
              size="icon"
              onClick={toggleSidebar}
            >
              <MenuIcon size={20} />
              <span className="sr-only">
                <Trans>Toggle navigation menu</Trans>
              </span>
            </Button>
          ) : null}
          <PageBreadcrumb />
        </div>
        <div className="flex shrink-0 items-center justify-end gap-1 sm:gap-2">
          <CredentialAttentionIndicator />
          <StalledOperationsIndicator />
          <InterruptedOutputsIndicator />
          <ProcessingJobsIndicator />
          <UploadStatusIndicator />
          <ConnectionStatusIndicator />
          <LanguageSwitcher />
          <ModeToggle />
        </div>
      </div>
    </header>
  );
}
