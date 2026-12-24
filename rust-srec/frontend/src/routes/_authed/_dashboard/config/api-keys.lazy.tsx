import { createLazyFileRoute } from '@tanstack/react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { motion } from 'motion/react';
import { useMemo, useState } from 'react';
import { toast } from 'sonner';
import { formatDate, NUMERIC_DATE_TIME } from '@/lib/datetime';
import { queryKeys } from '@/api/query-keys';
import { useCopyToClipboard } from '@/hooks/use-copy-to-clipboard';
import { useHydrated } from '@/hooks/use-hydrated';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  Bot,
  Check,
  Copy,
  KeyRound,
  Plus,
  ShieldAlert,
  Trash2,
} from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  SettingsCard,
  SettingsCountBadge,
} from '@/components/config/settings-card';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { ListPanelEmpty } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import {
  CONFIG_INPUT,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import { containerVariants, itemVariants } from '@/lib/animation';
import { getBaseUrl } from '@/utils/env';
import { joinUrlPath } from '@/lib/url';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { Skeleton } from '@/components/ui/skeleton';
import {
  type ApiKey,
  type ApiKeyAccessLevel,
  createApiKey,
  listApiKeys,
  revokeApiKey,
} from '@/server/functions/apiKeys';
import { truncateChars } from '@/lib/char-count';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/api-keys')(
  {
    component: ApiKeysPage,
  },
);

const EXPIRY_OPTIONS = [
  { value: 'never', days: null },
  { value: '7', days: 7 },
  { value: '30', days: 30 },
  { value: '90', days: 90 },
  { value: '365', days: 365 },
] as const;

type McpMode = 'full' | 'lazy';

const MCP_TOOL_GROUPS = [
  { id: 'sessions', label: msg`Recordings` },
  { id: 'streamers', label: msg`Streamers` },
  { id: 'config', label: msg`Configuration` },
  { id: 'pipeline', label: msg`Post-processing` },
  { id: 'notifications', label: msg`Notifications` },
  { id: 'system', label: msg`System` },
] as const;

type McpToolGroupId = (typeof MCP_TOOL_GROUPS)[number]['id'];

function keyStatus(key: ApiKey): 'active' | 'revoked' | 'expired' {
  if (key.revoked_at) return 'revoked';
  if (key.expires_at && key.expires_at < Date.now()) return 'expired';
  return 'active';
}

function formatMs(ms: number | null | undefined, locale: string) {
  if (!ms) return null;
  return formatDate(locale, ms, NUMERIC_DATE_TIME);
}

function ApiKeysPage() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const {
    data: keys,
    isLoading,
    error,
    refetch,
  } = useQuery({
    queryKey: queryKeys.apiKeys,
    queryFn: () => listApiKeys(),
  });

  const [createOpen, setCreateOpen] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<ApiKey | null>(null);

  const revokeMutation = useMutation({
    mutationFn: (id: string) => revokeApiKey({ data: id }),
    onSuccess: () => {
      toast.success(i18n._(msg`API key revoked`));
      void queryClient.invalidateQueries({ queryKey: queryKeys.apiKeys });
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to revoke API key`));
    },
  });

  const createButton = (
    <Button onClick={() => setCreateOpen(true)} className="gap-2 shrink-0">
      <Plus className="h-4 w-4" />
      <Trans>Create API key</Trans>
    </Button>
  );

  return (
    <motion.div
      className="flex flex-col gap-6"
      variants={containerVariants}
      initial="hidden"
      animate="visible"
    >
      <motion.div variants={itemVariants}>
        <SettingsCard
          title={<Trans>API Keys</Trans>}
          description={
            <Trans>
              Long-lived credentials for programmatic access to the REST API and
              the built-in MCP server. Read-only keys can inspect recordings and
              non-sensitive status; configuration and operational records
              require full access.
            </Trans>
          }
          icon={KeyRound}
          tone="hero"
          badge={keys && <SettingsCountBadge>{keys.length}</SettingsCountBadge>}
          action={(error || Boolean(keys?.length)) && createButton}
        >
          {error && !keys ? (
            <QueryError
              title={<Trans>Failed to load API keys</Trans>}
              error={error}
              onRetry={() => void refetch()}
            />
          ) : isLoading ? (
            <div className="divide-y divide-border/50 overflow-hidden rounded-xl border border-border/50">
              {[0, 1, 2].map((index) => (
                <div key={index} className="flex items-center gap-4 px-4 py-3">
                  <Skeleton className="h-4 w-32" />
                  <Skeleton className="h-5 w-24 rounded" />
                  <Skeleton className="h-5 w-20 rounded-full" />
                  <Skeleton className="ml-auto h-4 w-24" />
                </div>
              ))}
            </div>
          ) : !keys || keys.length === 0 ? (
            <ListPanelEmpty
              icon={KeyRound}
              title={<Trans>No API keys yet</Trans>}
              help={
                <Trans>
                  Create one to let scripts or AI assistants access this server.
                </Trans>
              }
              action={createButton}
            />
          ) : (
            <div className="rounded-xl border border-border/50 overflow-x-auto">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>
                      <Trans>Name</Trans>
                    </TableHead>
                    <TableHead>
                      <Trans>Key</Trans>
                    </TableHead>
                    <TableHead>
                      <Trans>Access</Trans>
                    </TableHead>
                    <TableHead>
                      <Trans>Status</Trans>
                    </TableHead>
                    <TableHead>
                      <Trans>Last used</Trans>
                    </TableHead>
                    <TableHead>
                      <Trans>Expires</Trans>
                    </TableHead>
                    <TableHead className="w-[60px]" />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {keys.map((key) => {
                    const status = keyStatus(key);
                    return (
                      <TableRow key={key.id}>
                        <TableCell className="font-medium">
                          {key.name}
                        </TableCell>
                        <TableCell>
                          <code className="rounded bg-muted px-1.5 py-0.5 text-xs">
                            {key.key_prefix}…
                          </code>
                        </TableCell>
                        <TableCell>
                          {key.access_level === 'full' ? (
                            <Badge variant="default">
                              <Trans>Full access</Trans>
                            </Badge>
                          ) : (
                            <Badge variant="secondary">
                              <Trans>Read-only</Trans>
                            </Badge>
                          )}
                        </TableCell>
                        <TableCell>
                          {status === 'active' && (
                            <Badge
                              variant="outline"
                              className="border-emerald-500/40 text-emerald-600 dark:text-emerald-400"
                            >
                              <Trans>Active</Trans>
                            </Badge>
                          )}
                          {status === 'revoked' && (
                            <Badge variant="outline" className="opacity-60">
                              <Trans>Revoked</Trans>
                            </Badge>
                          )}
                          {status === 'expired' && (
                            <Badge
                              variant="outline"
                              className="border-amber-500/40 text-amber-600 dark:text-amber-400"
                            >
                              <Trans>Expired</Trans>
                            </Badge>
                          )}
                        </TableCell>
                        <TableCell className="text-sm text-muted-foreground">
                          {formatMs(key.last_used_at, i18n.locale) ?? (
                            <span className="opacity-60">
                              <Trans>Never</Trans>
                            </span>
                          )}
                        </TableCell>
                        <TableCell className="text-sm text-muted-foreground">
                          {formatMs(key.expires_at, i18n.locale) ?? (
                            <span className="opacity-60">
                              <Trans>Never</Trans>
                            </span>
                          )}
                        </TableCell>
                        <TableCell>
                          {status === 'active' && (
                            <Button
                              variant="ghost"
                              size="icon"
                              className="h-8 w-8 text-destructive hover:text-destructive"
                              onClick={() => setRevokeTarget(key)}
                              aria-label={i18n._(msg`Revoke API key`)}
                            >
                              <Trash2 className="h-4 w-4" />
                            </Button>
                          )}
                        </TableCell>
                      </TableRow>
                    );
                  })}
                </TableBody>
              </Table>
            </div>
          )}
        </SettingsCard>
      </motion.div>

      <motion.div variants={itemVariants}>
        <McpQuickStart />
      </motion.div>

      <CreateApiKeyDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        onCreated={() =>
          void queryClient.invalidateQueries({ queryKey: queryKeys.apiKeys })
        }
      />

      <ConfirmDialog
        open={revokeTarget !== null}
        onOpenChange={(open) => !open && setRevokeTarget(null)}
        title={<Trans>Revoke API key?</Trans>}
        description={
          <Trans>
            "{revokeTarget?.name}" will stop working immediately. This cannot be
            undone.
          </Trans>
        }
        confirmLabel={<Trans>Revoke</Trans>}
        onConfirm={() => {
          if (revokeTarget) revokeMutation.mutate(revokeTarget.id);
        }}
      />
    </motion.div>
  );
}

function CreateApiKeyDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: () => void;
}) {
  const { i18n } = useLingui();
  const [name, setName] = useState('');
  const [accessLevel, setAccessLevel] =
    useState<ApiKeyAccessLevel>('read_only');
  const [expiry, setExpiry] = useState<string>('never');
  const [createdKey, setCreatedKey] = useState<string | null>(null);
  const { copy, copied } = useCopyToClipboard();

  const createMutation = useMutation({
    mutationFn: () => {
      const option = EXPIRY_OPTIONS.find((o) => o.value === expiry);
      const expires_at = option?.days
        ? Date.now() + option.days * 24 * 60 * 60 * 1000
        : null;
      return createApiKey({
        data: { name: name.trim(), access_level: accessLevel, expires_at },
      });
    },
    onSuccess: (response) => {
      setCreatedKey(response.api_key);
      onCreated();
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to create API key`));
    },
  });

  const close = () => {
    onOpenChange(false);
    // Delay the reset so the raw key does not flash away mid-animation.
    setTimeout(() => {
      setName('');
      setAccessLevel('read_only');
      setExpiry('never');
      setCreatedKey(null);
    }, 200);
  };

  const copyKey = async () => {
    if (!createdKey) return;
    await copy(createdKey, i18n._(msg`API key copied to clipboard`));
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => (next ? onOpenChange(true) : close())}
    >
      <DialogContent className="sm:max-w-md border-border/50 bg-background/95 backdrop-blur-xl shadow-2xl">
        {createdKey ? (
          <>
            <DialogHeader>
              <DialogTitle>
                <Trans>API key created</Trans>
              </DialogTitle>
              <DialogDescription className="flex items-start gap-2 pt-2 text-amber-600 dark:text-amber-400">
                <ShieldAlert className="h-4 w-4 mt-0.5 shrink-0" />
                <Trans>
                  Copy this key now. For security reasons it is shown only once
                  and cannot be recovered later.
                </Trans>
              </DialogDescription>
            </DialogHeader>
            <div className="flex items-center gap-2">
              <code className="flex-1 rounded-xl border border-border/50 bg-background/50 px-3.5 py-2.5 text-xs font-mono break-all select-all shadow-sm">
                {createdKey}
              </code>
              <Button
                variant="outline"
                size="icon"
                className="h-10 w-10 rounded-xl shrink-0"
                onClick={copyKey}
                aria-label={i18n._(msg`Copy API key`)}
              >
                {copied ? (
                  <Check className="h-4 w-4 text-emerald-500" />
                ) : (
                  <Copy className="h-4 w-4" />
                )}
              </Button>
            </div>
            <DialogFooter>
              <Button onClick={close}>
                <Trans>Done</Trans>
              </Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>
                <Trans>Create API key</Trans>
              </DialogTitle>
              <DialogDescription>
                <Trans>
                  The key inherits your account's permissions, limited by the
                  access level you pick here.
                </Trans>
              </DialogDescription>
            </DialogHeader>
            <div className="space-y-4">
              <div className="space-y-2">
                <ConfigFieldLabel plain>
                  <Trans>Name</Trans>
                </ConfigFieldLabel>
                <Input
                  id="api-key-name"
                  aria-label={i18n._(msg`Name`)}
                  className={CONFIG_INPUT}
                  value={name}
                  placeholder={i18n._(msg`e.g. Claude assistant`)}
                  onChange={(e) => setName(truncateChars(e.target.value, 100))}
                />
              </div>
              <div className="space-y-2">
                <ConfigFieldLabel plain>
                  <Trans>Access level</Trans>
                </ConfigFieldLabel>
                <Select
                  value={accessLevel}
                  onValueChange={(v) => setAccessLevel(v as ApiKeyAccessLevel)}
                >
                  <SelectTrigger
                    aria-label={i18n._(msg`Access level`)}
                    className={CONFIG_SELECT_TRIGGER}
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent className={CONFIG_SELECT_CONTENT}>
                    <SelectItem value="read_only">
                      <Trans>
                        Read-only — recordings and non-sensitive status
                      </Trans>
                    </SelectItem>
                    <SelectItem value="full">
                      <Trans>Full access — all data and configuration</Trans>
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>
              <div className="space-y-2">
                <ConfigFieldLabel plain>
                  <Trans>Expires</Trans>
                </ConfigFieldLabel>
                <Select value={expiry} onValueChange={setExpiry}>
                  <SelectTrigger
                    aria-label={i18n._(msg`Expires`)}
                    className={CONFIG_SELECT_TRIGGER}
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent className={CONFIG_SELECT_CONTENT}>
                    <SelectItem value="never">
                      <Trans>Never</Trans>
                    </SelectItem>
                    <SelectItem value="7">
                      <Trans>7 days</Trans>
                    </SelectItem>
                    <SelectItem value="30">
                      <Trans>30 days</Trans>
                    </SelectItem>
                    <SelectItem value="90">
                      <Trans>90 days</Trans>
                    </SelectItem>
                    <SelectItem value="365">
                      <Trans>1 year</Trans>
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>
            <DialogFooter>
              <Button variant="outline" onClick={close}>
                <Trans>Cancel</Trans>
              </Button>
              <Button
                onClick={() => createMutation.mutate()}
                disabled={name.trim().length === 0 || createMutation.isPending}
              >
                {createMutation.isPending ? (
                  <Trans>Creating…</Trans>
                ) : (
                  <Trans>Create</Trans>
                )}
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

function McpQuickStart() {
  const { i18n } = useLingui();
  const { copy, copied } = useCopyToClipboard();
  const [mode, setMode] = useState<McpMode>('full');
  const [selectedGroups, setSelectedGroups] = useState<McpToolGroupId[]>([]);

  const toggleGroup = (group: McpToolGroupId) => {
    setSelectedGroups((current) => {
      const next = current.includes(group)
        ? current.filter((item) => item !== group)
        : [...current, group];
      return next.length === MCP_TOOL_GROUPS.length ? [] : next;
    });
  };

  // Only the browser knows the address it reached the app on, so the server
  // and the hydrating render show an empty URL and the address follows.
  const hydrated = useHydrated();
  const mcpUrl = useMemo(() => {
    if (!hydrated) return '';
    const base = new URL(
      joinUrlPath(getBaseUrl(), '/mcp'),
      window.location.origin,
    ).toString();
    const params: string[] = [];
    if (mode === 'lazy') {
      params.push('mode=lazy');
    }
    if (selectedGroups.length > 0) {
      const ordered = MCP_TOOL_GROUPS.map((g) => g.id).filter((id) =>
        selectedGroups.includes(id),
      );
      params.push(`groups=${ordered.join(',')}`);
    }
    return params.length > 0 ? `${base}?${params.join('&')}` : base;
  }, [hydrated, mode, selectedGroups]);

  const configSnippet = useMemo(
    () =>
      JSON.stringify(
        {
          mcpServers: {
            'rust-srec': {
              url: mcpUrl,
              headers: {
                Authorization: 'Bearer srec_YOUR_API_KEY',
              },
            },
          },
        },
        null,
        2,
      ),
    [mcpUrl],
  );

  const copySnippet = () =>
    copy(configSnippet, i18n._(msg`Configuration copied to clipboard`));

  return (
    <SettingsCard
      title={<Trans>Connect an AI assistant (MCP)</Trans>}
      description={
        <Trans>
          This server exposes a built-in MCP endpoint (streamable HTTP). Add it
          to Claude, Cursor, or any MCP client with an API key to let the
          assistant inspect recordings, analyze chat, and manage configuration.
        </Trans>
      }
      icon={Bot}
    >
      <div className="space-y-4">
        <div className="grid gap-4 sm:grid-cols-[minmax(0,16rem)_1fr]">
          <div className="space-y-1.5">
            <ConfigFieldLabel plain>
              <Trans>Tool loading</Trans>
            </ConfigFieldLabel>
            <Select value={mode} onValueChange={(v) => setMode(v as McpMode)}>
              <SelectTrigger
                aria-label={i18n._(msg`Tool loading`)}
                className={CONFIG_SELECT_TRIGGER}
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                <SelectItem value="full">
                  <Trans>Standard (all permitted tools)</Trans>
                </SelectItem>
                <SelectItem value="lazy">
                  <Trans>Lazy (on-demand search & call)</Trans>
                </SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-1.5">
            <ConfigFieldLabel plain>
              <Trans>Tool groups</Trans>
            </ConfigFieldLabel>
            <div
              className="flex flex-wrap gap-1.5 pt-0.5"
              role="group"
              aria-label={i18n._(msg`Tool groups`)}
            >
              <Button
                type="button"
                size="sm"
                variant={selectedGroups.length === 0 ? 'default' : 'outline'}
                className="h-7 px-2.5 text-xs"
                aria-pressed={selectedGroups.length === 0}
                onClick={() => setSelectedGroups([])}
              >
                <Trans>All</Trans>
              </Button>
              {MCP_TOOL_GROUPS.map((group) => {
                const active = selectedGroups.includes(group.id);
                return (
                  <Button
                    key={group.id}
                    type="button"
                    size="sm"
                    variant={active ? 'default' : 'outline'}
                    className="h-7 px-2.5 text-xs"
                    aria-pressed={active}
                    onClick={() => toggleGroup(group.id)}
                  >
                    {i18n._(group.label)}
                  </Button>
                );
              })}
            </div>
          </div>
        </div>
        <div className="flex items-center gap-2 text-sm">
          <span className="text-muted-foreground shrink-0 font-medium">
            <Trans>Endpoint</Trans>
          </span>
          <code className="rounded bg-muted px-2 py-1 text-xs break-all font-mono">
            {mcpUrl}
          </code>
        </div>
        <div className="relative">
          <pre className="rounded-lg border border-border/50 bg-muted/40 p-4 text-xs overflow-x-auto font-mono">
            {configSnippet}
          </pre>
          <Button
            variant="outline"
            size="icon"
            className="absolute right-2.5 top-2.5 h-8 w-8 bg-background/80 backdrop-blur-sm shadow-xs"
            onClick={copySnippet}
            aria-label={i18n._(msg`Copy MCP configuration`)}
          >
            {copied ? (
              <Check className="h-4 w-4 text-emerald-500" />
            ) : (
              <Copy className="h-4 w-4" />
            )}
          </Button>
        </div>
        <p className="text-xs text-muted-foreground leading-relaxed">
          <Trans>
            Read-only keys only see non-sensitive query tools (recordings, chat,
            post-processing totals, notification events, and system health).
            Configuration and mutating tools require a full-access key. Use lazy
            loading to expose only tool_search and tool_call for clients that do
            not defer tool schemas automatically.
          </Trans>
        </p>
      </div>
    </SettingsCard>
  );
}
