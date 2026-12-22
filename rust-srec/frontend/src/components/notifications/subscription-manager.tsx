import { useEffect, useId, useRef, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import {
  getSubscriptions,
  updateSubscriptions,
  listEventTypes,
} from '@/server/functions/notifications';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';
import { ScrollArea } from '@/components/ui/scroll-area';
import { Skeleton } from '@/components/ui/skeleton';
import { Badge } from '@/components/ui/badge';
import { toast } from 'sonner';
import { NotificationChannel } from '@/api/schemas';
import { Trans } from '@lingui/react/macro';
import { msg, plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { I18n } from '@lingui/core';
import { priorityLabel } from '@/lib/priority';
import { eventTypeLabel } from '@/lib/notification-event-types';
import {
  Loader2,
  BellRing,
  Check,
  Search,
  Filter,
  Radio,
  Download,
  CheckCircle2,
  XCircle,
  FileVideo,
  FileCheck,
  Ban,
  AlertOctagon,
  Workflow,
  CheckSquare,
  XSquare,
  MessageSquare,
  MessageSquareOff,
  MinusCircle,
  ZapOff,
  HardDrive,
  Cpu,
  AlertTriangle,
} from 'lucide-react';
import { Input } from '@/components/ui/input';
import { motion } from 'motion/react';

interface SubscriptionManagerProps {
  channel: NotificationChannel | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

const getEventIcon = (eventType: string) => {
  switch (eventType) {
    // Stream
    case 'stream_online':
      return { icon: Radio, color: 'text-green-500', bg: 'bg-green-500/10' };
    case 'stream_offline':
      return { icon: Radio, color: 'text-slate-400', bg: 'bg-slate-500/10' };

    // Download
    case 'download_started':
      return { icon: Download, color: 'text-blue-500', bg: 'bg-blue-500/10' };
    case 'download_completed':
      return {
        icon: CheckCircle2,
        color: 'text-green-500',
        bg: 'bg-green-500/10',
      };
    case 'download_error':
      return { icon: XCircle, color: 'text-red-500', bg: 'bg-red-500/10' };
    case 'segment_started':
      return {
        icon: FileVideo,
        color: 'text-indigo-400',
        bg: 'bg-indigo-500/10',
      };
    case 'segment_completed':
      return {
        icon: FileCheck,
        color: 'text-indigo-500',
        bg: 'bg-indigo-500/10',
      };
    case 'download_cancelled':
      return { icon: Ban, color: 'text-orange-500', bg: 'bg-orange-500/10' };
    case 'download_rejected':
      return { icon: AlertOctagon, color: 'text-red-500', bg: 'bg-red-500/10' };
    case 'danmu_disconnected':
      return {
        icon: MessageSquareOff,
        color: 'text-amber-500',
        bg: 'bg-amber-500/10',
      };
    case 'danmu_reconnected':
      return {
        icon: MessageSquare,
        color: 'text-green-500',
        bg: 'bg-green-500/10',
      };

    // Pipeline
    case 'pipeline_started':
      return { icon: Workflow, color: 'text-blue-500', bg: 'bg-blue-500/10' };
    case 'pipeline_completed':
      return {
        icon: CheckSquare,
        color: 'text-green-500',
        bg: 'bg-green-500/10',
      };
    case 'pipeline_failed':
      return { icon: XSquare, color: 'text-red-500', bg: 'bg-red-500/10' };
    case 'pipeline_cancelled':
      return {
        icon: MinusCircle,
        color: 'text-orange-500',
        bg: 'bg-orange-500/10',
      };

    // System
    case 'fatal_error':
      return { icon: ZapOff, color: 'text-red-600', bg: 'bg-red-600/10' };
    case 'out_of_space':
      return { icon: HardDrive, color: 'text-red-600', bg: 'bg-red-600/10' };
    case 'output_path_inaccessible':
      // Distinct shade from `out_of_space` so users can tell them apart at
      // a glance: `out_of_space` is a proactive warning (still running),
      // `output_path_inaccessible` means the filesystem is actually
      // unwritable (recordings are blocked).
      return { icon: HardDrive, color: 'text-red-700', bg: 'bg-red-700/10' };
    case 'gpu_unavailable':
      // GPU-themed icon distinct from disk red so the System Health page
      // and notification center are visually distinguishable.
      return { icon: Cpu, color: 'text-purple-500', bg: 'bg-purple-500/10' };
    case 'pipeline_queue_warning':
      return {
        icon: AlertTriangle,
        color: 'text-yellow-500',
        bg: 'bg-yellow-500/10',
      };
    default:
      return { icon: BellRing, color: 'text-gray-400', bg: 'bg-gray-500/10' };
  }
};

const getEventDescription = (eventType: string, i18n: I18n) => {
  switch (eventType) {
    case 'stream_online':
      return i18n._(msg`Receive a notification when a streamer goes live.`);
    case 'stream_offline':
      return i18n._(msg`Receive a notification when a stream ends.`);
    case 'download_started':
      return i18n._(msg`Triggered when a new download recording begins.`);
    case 'download_completed':
      return i18n._(msg`Triggered when a download successfully completes.`);
    case 'download_error':
      return i18n._(msg`Triggered when a download fails with an error.`);
    case 'segment_started':
      return i18n._(msg`Triggered when a new file segment is created.`);
    case 'segment_completed':
      return i18n._(msg`Triggered when a file segment is finished.`);
    case 'download_cancelled':
      return i18n._(msg`Triggered when a download is manually cancelled.`);
    case 'download_rejected':
      return i18n._(
        msg`Triggered when a download is rejected (e.g., circuit breaker).`,
      );
    case 'danmu_disconnected':
      return i18n._(
        msg`Triggered when a recording has been without its chat connection for 5 minutes. The video keeps recording.`,
      );
    case 'danmu_reconnected':
      return i18n._(msg`Triggered when chat works again after such an outage.`);
    case 'pipeline_started':
      return i18n._(msg`Triggered when a post-processing pipeline job starts.`);
    case 'pipeline_completed':
      return i18n._(msg`Triggered when a pipeline job finishes successfully.`);
    case 'pipeline_failed':
      return i18n._(msg`Triggered when a pipeline job fails.`);
    case 'pipeline_cancelled':
      return i18n._(msg`Triggered when a pipeline job is cancelled.`);
    case 'fatal_error':
      return i18n._(msg`Critical system errors or streamer failures.`);
    case 'out_of_space':
      return i18n._(msg`Alerts when disk space is running low.`);
    case 'output_path_inaccessible':
      return i18n._(
        msg`Critical alert when the recording output filesystem becomes unwritable and recordings cannot continue.`,
      );
    case 'gpu_unavailable':
      return i18n._(
        msg`Critical alert when the GPU becomes unavailable to the container (most often the NVIDIA Container Toolkit cgroup-v2 issue), so NVENC remux/transcode jobs would fail.`,
      );
    case 'pipeline_queue_warning':
      return i18n._(msg`Warning when the processing queue gets too long.`);
    case 'pipeline_queue_critical':
      return i18n._(msg`Critical alert when the processing queue is full.`);
    case 'system_startup':
      return i18n._(msg`Triggered when the application starts up.`);
    case 'system_shutdown':
      return i18n._(msg`Triggered when the application shuts down.`);
    default:
      return '';
  }
};

export function SubscriptionManager({
  channel,
  open,
  onOpenChange,
}: SubscriptionManagerProps) {
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const labelIdPrefix = useId();
  const [selectedEvents, setSelectedEvents] = useState<string[]>([]);
  const [searchQuery, setSearchQuery] = useState('');

  // Fetch event types (available options)
  const { data: eventTypes, isLoading: isLoadingTypes } = useQuery({
    queryKey: queryKeys.notifications.eventTypes(),
    queryFn: () => listEventTypes(),
    staleTime: Infinity,
  });

  // Fetch current subscriptions for the channel
  const { data: currentSubs, isLoading: isLoadingSubs } = useQuery({
    queryKey: queryKeys.notifications.subscriptions(channel?.id),
    queryFn: () => getSubscriptions({ data: channel!.id }),
    enabled: !!channel && open,
  });

  // The dialog owns the selection from the moment the saved subscriptions
  // arrive: adopting them again would discard choices the user has not saved
  // yet, and the query refetches on its own whenever the window regains focus.
  const adoptedChannelId = useRef<string | null>(null);
  useEffect(() => {
    if (!open || !channel) {
      adoptedChannelId.current = null;
      setSelectedEvents([]);
      return;
    }
    if (adoptedChannelId.current === channel.id || !currentSubs || !eventTypes)
      return;
    adoptedChannelId.current = channel.id;
    // A stored subscription to an event the catalog no longer offers has no
    // checkbox, so it is not counted as selected and saving drops it.
    const offered = new Set(eventTypes.map((type) => type.event_type));
    setSelectedEvents(currentSubs.filter((name) => offered.has(name)));
  }, [open, channel, currentSubs, eventTypes]);

  const mutation = useMutation({
    mutationFn: (events: string[]) =>
      updateSubscriptions({ data: { id: channel!.id, events } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Subscriptions updated`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.notifications.subscriptions(channel?.id),
      });
      onOpenChange(false);
    },
    onError: (err) => {
      toast.error(err.message || i18n._(msg`Failed to update subscriptions`));
    },
  });

  const handleToggle = (eventType: string) => {
    setSelectedEvents((prev) =>
      prev.includes(eventType)
        ? prev.filter((e) => e !== eventType)
        : [...prev, eventType],
    );
  };

  // Animation variants
  const container = {
    hidden: { opacity: 0 },
    show: {
      opacity: 1,
      transition: { duration: 0.15 },
    },
  };

  const handleSelectAll = (filteredTypes: typeof eventTypes) => {
    if (!filteredTypes) return;
    const allSelected = filteredTypes.every((t) =>
      selectedEvents.includes(t.event_type),
    );

    if (allSelected) {
      // Deselect visible
      const toRemove = filteredTypes.map((t) => t.event_type);
      setSelectedEvents((prev) => prev.filter((e) => !toRemove.includes(e)));
    } else {
      // Select visible
      const toAdd = filteredTypes.map((t) => t.event_type);
      setSelectedEvents((prev) => [...new Set([...prev, ...toAdd])]);
    }
  };

  const handleSave = () => {
    if (channel) {
      mutation.mutate(selectedEvents);
    }
  };

  if (!channel) return null;

  const isLoading = isLoadingTypes || isLoadingSubs;

  // Matches against the translated label as well as the API's English one, so searching works
  // both in the language on screen and by the term someone read in the docs or logs.
  const filteredEventTypes = eventTypes?.filter((type) => {
    const needle = searchQuery.toLowerCase();
    return (
      type.event_type.toLowerCase().includes(needle) ||
      type.label.toLowerCase().includes(needle) ||
      i18n._(eventTypeLabel(type.event_type)).toLowerCase().includes(needle)
    );
  });

  const isAllSelected =
    filteredEventTypes &&
    filteredEventTypes.length > 0 &&
    filteredEventTypes.every((t) => selectedEvents.includes(t.event_type));

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-[550px] max-h-[85vh] overflow-hidden flex flex-col bg-background/95 backdrop-blur-xl border-border/50 shadow-2xl">
        <DialogHeader className="shrink-0 pb-4 border-b border-border/40 space-y-2">
          <DialogTitle className="flex items-center gap-2 text-xl">
            <BellRing className="h-5 w-5 text-primary" />
            <Trans>Manage Subscriptions</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Select the events that should trigger notifications for{' '}
              <span className="font-semibold text-foreground">
                {channel.name}
              </span>
              .
            </Trans>
          </DialogDescription>
        </DialogHeader>

        {isLoading ? (
          <div className="space-y-4 py-6 px-1">
            <div className="space-y-2">
              <Skeleton className="h-10 w-full rounded-lg" />
            </div>
            <div className="space-y-3">
              <Skeleton className="h-16 w-full rounded-xl" />
              <Skeleton className="h-16 w-full rounded-xl" />
              <Skeleton className="h-16 w-full rounded-xl" />
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-4 py-4 min-h-0 flex-1">
            {/* Search and Filters */}
            <div className="flex items-center gap-2">
              <div className="relative flex-1">
                <Search
                  aria-hidden="true"
                  className="absolute left-2.5 top-2.5 h-4 w-4 text-muted-foreground"
                />
                <Input
                  type="search"
                  placeholder={i18n._(msg`Search events...`)}
                  aria-label={i18n._(msg`Search events...`)}
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  className="pl-9 bg-muted/40 border-primary/10 transition-colors focus:bg-background h-9"
                />
              </div>
              <Button
                variant={isAllSelected ? 'secondary' : 'outline'}
                size="sm"
                onClick={() => handleSelectAll(filteredEventTypes)}
                className="h-9 whitespace-nowrap text-xs"
              >
                {isAllSelected ? (
                  <>
                    <Check className="mr-1 h-3.5 w-3.5" />
                    <Trans>Deselect All</Trans>
                  </>
                ) : (
                  <Trans>Select All</Trans>
                )}
              </Button>
            </div>

            <ScrollArea className="h-[50vh] -mr-4 pr-4">
              <motion.div
                className="space-y-2"
                variants={container}
                initial="hidden"
                animate="show"
              >
                {filteredEventTypes?.length === 0 ? (
                  <div className="flex flex-col items-center justify-center py-12 text-center text-muted-foreground">
                    <Filter className="h-8 w-8 mb-2 opacity-20" />
                    <p className="text-sm">
                      <Trans>No matching events found</Trans>
                    </p>
                  </div>
                ) : (
                  filteredEventTypes?.map((type) => {
                    const isSelected = selectedEvents.includes(type.event_type);
                    const iconConfig = getEventIcon(type.event_type);
                    const IconComponent = iconConfig.icon;
                    const labelId = `${labelIdPrefix}-${type.event_type}`;
                    return (
                      <div
                        key={type.event_type}
                        className={`
                                                    group flex flex-row items-center space-x-3 rounded-xl border p-3 transition-all duration-200 cursor-pointer
                                                    ${
                                                      isSelected
                                                        ? 'bg-primary/5 border-primary/20 shadow-[0_0_15px_-3px_rgba(0,0,0,0.1)] dark:shadow-[0_0_15px_-3px_rgba(255,255,255,0.05)]'
                                                        : 'bg-card/40 border-border/40 hover:bg-muted/40 hover:border-primary/10'
                                                    }
                                                `}
                        onClick={() => handleToggle(type.event_type)}
                      >
                        <Checkbox
                          checked={isSelected}
                          aria-labelledby={labelId}
                          onCheckedChange={() => handleToggle(type.event_type)}
                          // The whole row toggles too, so the click has to stop
                          // here or the row would immediately toggle it back.
                          onClick={(event) => event.stopPropagation()}
                          className={`transition-all duration-200 ${isSelected ? 'data-[state=checked]:bg-primary data-[state=checked]:border-primary' : ''}`}
                        />

                        <div className={`p-2 rounded-lg ${iconConfig.bg}`}>
                          <IconComponent
                            className={`h-4 w-4 ${iconConfig.color}`}
                          />
                        </div>

                        <div className="flex-1 space-y-1">
                          <div className="flex items-center justify-between">
                            <Label
                              id={labelId}
                              className={`font-medium cursor-pointer transition-colors ${isSelected ? 'text-primary' : 'text-foreground'}`}
                            >
                              {i18n._(eventTypeLabel(type.event_type))}
                            </Label>
                            <Badge
                              variant="outline"
                              className={`text-[10px] h-5 transition-colors ${isSelected ? 'bg-primary/10 border-primary/20 text-primary' : 'text-muted-foreground'}`}
                            >
                              {i18n._(priorityLabel(type.priority))}
                            </Badge>
                          </div>
                          <p className="text-xs text-muted-foreground/80 leading-relaxed font-mono">
                            {type.event_type}
                          </p>
                          <p className="text-xs text-muted-foreground/60 leading-relaxed">
                            {getEventDescription(type.event_type, i18n)}
                          </p>
                        </div>
                      </div>
                    );
                  })
                )}
              </motion.div>
            </ScrollArea>

            <div className="shrink-0 flex items-center justify-between text-xs text-muted-foreground px-1">
              <span>
                {t(
                  i18n,
                )`${plural(selectedEvents.length, { one: '# selected', other: '# selected' })}`}
              </span>
              <span>
                {t(
                  i18n,
                )`${plural(filteredEventTypes?.length || 0, { one: '# available', other: '# available' })}`}
              </span>
            </div>
          </div>
        )}

        <DialogFooter className="shrink-0 pt-4 border-t border-border/40">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            <Trans>Cancel</Trans>
          </Button>
          <Button
            onClick={handleSave}
            disabled={mutation.isPending || isLoading}
            className="bg-primary hover:bg-primary/90 shadow-lg shadow-primary/20"
          >
            {mutation.isPending && (
              <Loader2 className="mr-2 h-4 w-4 animate-spin" />
            )}
            <Trans>Save Changes</Trans>
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
