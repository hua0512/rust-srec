import React from 'react';
import { Link, useLocation } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { MenuIcon } from 'lucide-react';

import { ConnectionStatusIndicator } from '@/components/connection-status-indicator';
import { CredentialAttentionIndicator } from '@/components/credential-attention-indicator';
import { InterruptedOutputsIndicator } from '@/components/interrupted-outputs-indicator';
import { LanguageSwitcher } from '@/components/language-switcher';
import { ProcessingJobsIndicator } from '@/components/processing-jobs-indicator';
import { StalledOperationsIndicator } from '@/components/stalled-operations-indicator';
import { UploadStatusIndicator } from '@/components/upload-status-indicator';
import { ModeToggle } from '@/components/sidebar/mode-toggle';
import { Button } from '@/components/ui/button';
import { useSidebarConfig } from '@/contexts/sidebar-context';
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import { SidebarTrigger, useSidebar } from '@/components/ui/sidebar';

const UUID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * A path segment with no page name, such as a record ID. UUIDs are shortened
 * to the `#` and first 8 characters the rest of the interface shows, with the
 * full ID on hover; other segments are shown as they are.
 */
function SegmentLabel({ segment }: { segment: string }) {
  if (UUID_PATTERN.test(segment)) {
    return (
      <span className="font-mono" title={segment}>
        #{segment.slice(0, 8)}
      </span>
    );
  }
  return <>{segment}</>;
}

export function SiteHeader() {
  const { config } = useSidebarConfig();
  const { isMobile, toggleSidebar } = useSidebar();
  const location = useLocation();
  const pathSegments = location.pathname.split('/').filter(Boolean);

  const BREADCRUMB_NAME_MAP: Record<string, React.ReactNode> = {
    dashboard: <Trans>Dashboard</Trans>,
    sessions: <Trans>Sessions</Trans>,
    settings: <Trans>Settings</Trans>,
    streamers: <Trans>Streamers</Trans>,
    config: <Trans>Settings</Trans>,
    logs: <Trans>Logs</Trans>,
    'change-password': <Trans>Change Password</Trans>,
    logout: <Trans>Sign out</Trans>,
    users: <Trans>Users</Trans>,
    pipeline: <Trans>Pipeline</Trans>,
    notifications: <Trans>Notifications</Trans>,
    events: <Trans>Events</Trans>,
    player: <Trans>Player</Trans>,
    system: <Trans>System</Trans>,
    backup: <Trans>Backup</Trans>,
    engines: <Trans>Engines</Trans>,
    license: <Trans>License</Trans>,
    proxies: <Trans>Proxies</Trans>,
    'api-keys': <Trans>API Keys</Trans>,
    logging: <Trans>Logging</Trans>,
    language: <Trans>Language</Trans>,
    desktop: <Trans>Desktop</Trans>,
    platforms: <Trans>Platforms</Trans>,
    templates: <Trans>Templates</Trans>,
    theme: <Trans>Appearance & Language</Trans>,
    global: <Trans>Global</Trans>,
    executions: <Trans>Executions</Trans>,
    jobs: <Trans>Jobs</Trans>,
    outputs: <Trans>Outputs</Trans>,
    presets: <Trans>Action presets</Trans>,
    workflows: <Trans>Workflows</Trans>,
    review: <Trans>Review setups</Trans>,
    health: <Trans>Health</Trans>,
    new: <Trans>New</Trans>,
    create: <Trans>Create</Trans>,
    edit: <Trans>Edit</Trans>,
  };

  return (
    <header className="sticky top-0 z-15 w-full bg-background/95 shadow backdrop-blur supports-[backdrop-filter]:bg-background/60 dark:shadow-secondary">
      <div className="px-4 sm:px-8 flex h-14 items-center">
        <div className="flex items-center space-x-4 lg:space-x-0">
          {config.collapsible !== 'none' ? (
            isMobile ? (
              <Button
                className="h-8"
                variant="outline"
                size="icon"
                onClick={toggleSidebar}
              >
                <MenuIcon size={20} />
                <span className="sr-only">
                  <Trans>Toggle navigation menu</Trans>
                </span>
              </Button>
            ) : config.collapsible === 'offcanvas' ? (
              <SidebarTrigger variant="outline" className="-ml-1 size-8" />
            ) : null
          ) : null}
          <Breadcrumb className="hidden sm:block">
            <BreadcrumbList>
              <BreadcrumbItem>
                <BreadcrumbLink asChild>
                  <Link to="/dashboard">
                    <Trans>Home</Trans>
                  </Link>
                </BreadcrumbLink>
              </BreadcrumbItem>
              {pathSegments.map((segment, index) => {
                const isLast = index === pathSegments.length - 1;
                const href = `/${pathSegments.slice(0, index + 1).join('/')}`;
                const breadcrumbName = BREADCRUMB_NAME_MAP[segment] ?? (
                  <SegmentLabel segment={segment} />
                );

                return (
                  <React.Fragment key={href}>
                    <BreadcrumbSeparator />
                    <BreadcrumbItem>
                      {isLast ? (
                        <BreadcrumbPage>{breadcrumbName}</BreadcrumbPage>
                      ) : (
                        <BreadcrumbLink asChild>
                          <Link to={href}>{breadcrumbName}</Link>
                        </BreadcrumbLink>
                      )}
                    </BreadcrumbItem>
                  </React.Fragment>
                );
              })}
            </BreadcrumbList>
          </Breadcrumb>
        </div>
        <div className="flex flex-1 items-center justify-end space-x-4">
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
