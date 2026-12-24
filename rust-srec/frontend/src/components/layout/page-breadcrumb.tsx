import { Fragment, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Link, useMatches, useRouter } from '@tanstack/react-router';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

import { streamerQueryOptions } from '@/api/streamers';
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import {
  APP_SECTIONS,
  getSectionId,
  isSettingsPath,
  isWithinPath,
  type SectionTab,
} from '@/lib/app-sections';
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

/** A streamer's name, or the ID while their page has not loaded it. */
function StreamerLabel({ id }: { id: string }) {
  const { data } = useQuery({ ...streamerQueryOptions(id), enabled: false });
  return data ? <>{data.name}</> : <SegmentLabel segment={id} />;
}

interface Crumb {
  label: ReactNode;
  /** Absent when the crumb only groups pages and has none itself. */
  href?: string;
}

/**
 * Where the current page sits in the app: its menu entry, its tab or settings
 * page, then the path below that. Addresses do not follow the menu, so the
 * first crumbs come from the sections and only the rest from the path. A path
 * segment links to a page only if the router has a route for it.
 */
export function PageBreadcrumb() {
  const { i18n } = useLingui();
  const { routesByPath } = useRouter();
  const page = useMatches({ select: (matches) => matches.at(-1) });
  const pathname = page?.pathname.replace(/\/+$/, '') ?? '';
  // The path as typed in the address and as declared by the route (`$id` for a
  // parameter) have the same segments.
  const pathSegments = pathname.split('/').filter(Boolean);
  const routeSegments = page?.fullPath.split('/').filter(Boolean) ?? [];

  const SEGMENT_NAMES: Record<string, ReactNode> = {
    streamers: <Trans>Streamers</Trans>,
    notifications: <Trans>Notifications</Trans>,
    player: <Trans>Watch a stream</Trans>,
    downloads: <Trans>Download a link</Trans>,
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
    review: <Trans>Review setups</Trans>,
    health: <Trans>System Health</Trans>,
    new: <Trans>New</Trans>,
    create: <Trans>Create</Trans>,
  };

  const crumbs: Crumb[] = [];
  // How many path segments the crumbs so far stand for.
  let covered = 0;

  const sectionId = getSectionId(pathname);
  if (sectionId) {
    const { title, tabs } = APP_SECTIONS[sectionId];
    const sectionCrumb = { label: i18n._(title), href: tabs[0].to };
    // A pipeline run opens from the jobs list, although its address does not
    // say so.
    const tabPath = isWithinPath(pathname, '/pipeline/executions')
      ? '/pipeline/jobs'
      : pathname;
    const tab = tabs.find((t: SectionTab) => isWithinPath(tabPath, t.to));
    crumbs.push(sectionCrumb);
    // The first tab can share the section's name.
    if (tab && i18n._(tab.label) !== sectionCrumb.label) {
      crumbs.push({ label: i18n._(tab.label), href: tab.to });
    }
    covered = tab ? tab.to.split('/').length - 1 : 1;
  } else if (isSettingsPath(pathname)) {
    crumbs.push({ label: <Trans>Settings</Trans>, href: '/config' });
    // `/notifications` names a settings page; the others only group them.
    covered = isWithinPath(pathname, '/notifications') ? 0 : 1;
  } else if (pathname === '/dashboard') {
    covered = 1;
  }

  for (let index = covered; index < pathSegments.length; index++) {
    const segment = pathSegments[index];
    const routePath = `/${routeSegments.slice(0, index + 1).join('/')}`;
    crumbs.push({
      label:
        routePath === '/streamers/$id' ? (
          <StreamerLabel id={segment} />
        ) : (
          (SEGMENT_NAMES[segment] ?? <SegmentLabel segment={segment} />)
        ),
      href:
        routePath in routesByPath
          ? `/${pathSegments.slice(0, index + 1).join('/')}`
          : undefined,
    });
  }

  // Phones have room for the current page and the nearest page above it.
  const lastIndex = crumbs.length - 1;
  const parentIndex = crumbs
    .slice(0, -1)
    .map((crumb) => crumb.href !== undefined)
    .lastIndexOf(true);

  return (
    <Breadcrumb className="min-w-0">
      <BreadcrumbList className="flex-nowrap sm:flex-wrap">
        {crumbs.length === 0 ? (
          <BreadcrumbItem className="min-w-0">
            <BreadcrumbPage className="truncate">
              <Trans>Home</Trans>
            </BreadcrumbPage>
          </BreadcrumbItem>
        ) : (
          <BreadcrumbItem className="hidden sm:inline-flex">
            <BreadcrumbLink asChild>
              <Link to="/dashboard">
                <Trans>Home</Trans>
              </Link>
            </BreadcrumbLink>
          </BreadcrumbItem>
        )}
        {crumbs.map(({ label, href }, index) => {
          const isLast = index === lastIndex;

          return (
            <Fragment key={index}>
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
                  <BreadcrumbPage className="truncate">{label}</BreadcrumbPage>
                ) : href === undefined ? (
                  label
                ) : (
                  <BreadcrumbLink asChild className="truncate">
                    {/* Not the current page, although its address begins the same. */}
                    <Link to={href} activeOptions={{ exact: true }}>
                      {label}
                    </Link>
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
