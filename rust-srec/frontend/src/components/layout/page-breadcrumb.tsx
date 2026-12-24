import { Fragment, type ReactNode } from 'react';
import { Link, useMatches, useRouter } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';

import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import { cn } from '@/lib/utils';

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

/**
 * Where the current page sits in the app. Paths such as `/system` or a
 * streamer's own path only group other pages, so a segment links to a page only
 * if the router has a route for it.
 */
export function PageBreadcrumb() {
  const { routesByPath } = useRouter();
  const page = useMatches({ select: (matches) => matches.at(-1) });
  // The path as typed in the address and as declared by the route (`$id` for a
  // parameter) have the same segments.
  const pathSegments = page?.pathname.split('/').filter(Boolean) ?? [];
  const routeSegments = page?.fullPath.split('/').filter(Boolean) ?? [];

  const hasPage = (index: number) =>
    `/${routeSegments.slice(0, index + 1).join('/')}` in routesByPath;
  // Phones have room for the current page and the nearest page above it.
  const lastIndex = pathSegments.length - 1;
  const parentIndex = pathSegments
    .map((_, index) => index < lastIndex && hasPage(index))
    .lastIndexOf(true);

  const BREADCRUMB_NAME_MAP: Record<string, ReactNode> = {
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
    downloads: <Trans>Downloads</Trans>,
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
    recipes: <Trans>Recipes</Trans>,
    workflows: <Trans>Workflows</Trans>,
    review: <Trans>Review setups</Trans>,
    health: <Trans>Health</Trans>,
    new: <Trans>New</Trans>,
    create: <Trans>Create</Trans>,
    edit: <Trans>Edit</Trans>,
  };

  return (
    <Breadcrumb className="min-w-0">
      <BreadcrumbList className="flex-nowrap sm:flex-wrap">
        <BreadcrumbItem className="hidden sm:inline-flex">
          <BreadcrumbLink asChild>
            <Link to="/dashboard">
              <Trans>Home</Trans>
            </Link>
          </BreadcrumbLink>
        </BreadcrumbItem>
        {pathSegments.map((segment, index) => {
          const isLast = index === lastIndex;
          const href = `/${pathSegments.slice(0, index + 1).join('/')}`;
          const breadcrumbName = BREADCRUMB_NAME_MAP[segment] ?? (
            <SegmentLabel segment={segment} />
          );

          return (
            <Fragment key={href}>
              <BreadcrumbSeparator
                className={cn(
                  !(isLast && parentIndex >= 0) && 'hidden sm:block',
                )}
              />
              <BreadcrumbItem
                className={cn(
                  'min-w-0',
                  // The current page gives up space only after its parent: even a
                  // fraction of a pixel less would cut its name off.
                  !isLast && 'shrink-[9999]',
                  !isLast && index !== parentIndex && 'hidden sm:inline-flex',
                )}
              >
                {isLast ? (
                  <BreadcrumbPage className="truncate">
                    {breadcrumbName}
                  </BreadcrumbPage>
                ) : !hasPage(index) ? (
                  breadcrumbName
                ) : (
                  <BreadcrumbLink asChild className="truncate">
                    <Link to={href}>{breadcrumbName}</Link>
                  </BreadcrumbLink>
                )}
              </BreadcrumbItem>
            </Fragment>
          );
        })}
      </BreadcrumbList>
    </Breadcrumb>
  );
}
