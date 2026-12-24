import {
  AlertOctagon,
  AlertTriangle,
  Ban,
  Bell,
  BellOff,
  BellRing,
  CalendarClock,
  CheckCircle2,
  CheckSquare,
  CloudOff,
  Cookie,
  Cpu,
  Download,
  FileCheck,
  FileVideo,
  HardDrive,
  HeartCrack,
  HeartPulse,
  KeyRound,
  MessageSquare,
  MessageSquareOff,
  MinusCircle,
  Power,
  PowerOff,
  Radio,
  ShieldAlert,
  ShieldX,
  Timer,
  UserX,
  Workflow,
  XCircle,
  XSquare,
  ZapOff,
  type LucideIcon,
} from 'lucide-react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';

interface EventTypeMeta {
  /** Resolve with `i18n._()`. */
  label: MessageDescriptor;
  /** When the event is sent, for whoever chooses their subscriptions. */
  description: MessageDescriptor;
  icon: LucideIcon;
  /** Accent for the icon glyph. */
  color: string;
  /** Accent for the chip behind the glyph. */
  bg: string;
}

/**
 * The event types the backend reports, keyed by the `event_type` value it stores on each log row
 * and returns from `/notifications/event-types`.
 *
 * The API also carries a `label`, but it is a `&'static str` fixed at build time and always
 * English. The backend's own `rust_i18n` catalog is selected by the `RUST_SREC_LOCALE`
 * environment variable, which is a property of the server rather than of whoever is reading the
 * page, so neither source can follow the language picked in the browser.
 *
 * Keys must stay in step with `NOTIFICATION_EVENT_TYPES` in
 * `rust-srec/crates/srec-notify/src/events/catalog.rs`, which a test compares them with.
 */
const EVENT_TYPES = {
  stream_online: {
    label: msg`Stream online`,
    description: msg`Receive a notification when a streamer goes live.`,
    icon: Radio,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  stream_offline: {
    label: msg`Stream offline`,
    description: msg`Receive a notification when a stream ends.`,
    icon: Radio,
    color: 'text-slate-400',
    bg: 'bg-slate-500/10',
  },

  download_started: {
    label: msg`Recording started`,
    description: msg`Triggered when a new download recording begins.`,
    icon: Download,
    color: 'text-blue-500',
    bg: 'bg-blue-500/10',
  },
  download_completed: {
    label: msg`Recording finished`,
    description: msg`Triggered when a download successfully completes.`,
    icon: CheckCircle2,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  download_error: {
    label: msg`Recording error`,
    description: msg`Triggered when a download fails with an error.`,
    icon: XCircle,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },
  download_cancelled: {
    label: msg`Recording cancelled`,
    description: msg`Triggered when a download is manually cancelled.`,
    icon: Ban,
    color: 'text-orange-500',
    bg: 'bg-orange-500/10',
  },
  download_rejected: {
    label: msg`Recording rejected`,
    description: msg`Triggered when a download is rejected (e.g., circuit breaker).`,
    icon: AlertOctagon,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },
  segment_started: {
    label: msg`Segment started`,
    description: msg`Triggered when a new file segment is created.`,
    icon: FileVideo,
    color: 'text-indigo-400',
    bg: 'bg-indigo-500/10',
  },
  segment_completed: {
    label: msg`Segment finished`,
    description: msg`Triggered when a file segment is finished.`,
    icon: FileCheck,
    color: 'text-indigo-500',
    bg: 'bg-indigo-500/10',
  },
  danmu_disconnected: {
    label: msg`Chat disconnected`,
    description: msg`Triggered when a recording has been without its chat connection for 5 minutes. The video keeps recording.`,
    icon: MessageSquareOff,
    color: 'text-amber-500',
    bg: 'bg-amber-500/10',
  },
  danmu_reconnected: {
    label: msg`Chat reconnected`,
    description: msg`Triggered when chat works again after such an outage.`,
    icon: MessageSquare,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },

  pipeline_started: {
    label: msg`Post-processing started`,
    description: msg`Triggered when a post-processing job starts.`,
    icon: Workflow,
    color: 'text-blue-500',
    bg: 'bg-blue-500/10',
  },
  pipeline_completed: {
    label: msg`Post-processing finished`,
    description: msg`Triggered when a post-processing job finishes successfully.`,
    icon: CheckSquare,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  pipeline_failed: {
    label: msg`Post-processing failed`,
    description: msg`Triggered when a post-processing job fails.`,
    icon: XSquare,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },
  pipeline_cancelled: {
    label: msg`Post-processing cancelled`,
    description: msg`Triggered when a post-processing job is cancelled.`,
    icon: MinusCircle,
    color: 'text-orange-500',
    bg: 'bg-orange-500/10',
  },
  pipeline_queue_warning: {
    label: msg`Post-processing queue backing up`,
    description: msg`Warning when the processing queue gets too long.`,
    icon: AlertTriangle,
    color: 'text-yellow-500',
    bg: 'bg-yellow-500/10',
  },
  pipeline_queue_critical: {
    label: msg`Post-processing queue critical`,
    description: msg`Critical alert when the processing queue is full.`,
    icon: AlertOctagon,
    color: 'text-red-600',
    bg: 'bg-red-600/10',
  },

  streamer_checks_failing: {
    label: msg`Streamer checks failing`,
    description: msg`Triggered once when a streamer's checks or recordings keep failing and retries slow down.`,
    icon: HeartCrack,
    color: 'text-orange-500',
    bg: 'bg-orange-500/10',
  },
  streamer_checks_restored: {
    label: msg`Streamer checks restored`,
    description: msg`Triggered when checks or recording work again after such a run of failures.`,
    icon: HeartPulse,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  platform_throttled: {
    label: msg`Platform rate limited`,
    description: msg`Triggered when a platform limits requests and its checks pause for a while.`,
    icon: Timer,
    color: 'text-amber-500',
    bg: 'bg-amber-500/10',
  },
  bigo_notifications_failing: {
    label: msg`Bigo live notifications failing`,
    description: msg`Triggered when Bigo live notifications stop working and its streamers are polled instead.`,
    icon: BellOff,
    color: 'text-amber-500',
    bg: 'bg-amber-500/10',
  },
  bigo_notifications_restored: {
    label: msg`Bigo live notifications restored`,
    description: msg`Triggered when Bigo live notifications work again.`,
    icon: BellRing,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },

  credential_refreshed: {
    label: msg`Credential refreshed`,
    description: msg`Triggered when a platform account's sign-in is renewed automatically.`,
    icon: KeyRound,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  credential_refresh_failed: {
    label: msg`Credential refresh failed`,
    description: msg`Triggered when a platform account's sign-in cannot be renewed.`,
    icon: ShieldAlert,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },
  credential_invalid: {
    label: msg`Credential invalid`,
    description: msg`Critical alert when a platform rejects an account's sign-in and a new login is needed.`,
    icon: ShieldX,
    color: 'text-red-600',
    bg: 'bg-red-600/10',
  },
  credential_unavailable: {
    label: msg`Credentials unavailable`,
    description: msg`Triggered when no usable account is left for a platform.`,
    icon: UserX,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },
  credential_expiring: {
    label: msg`Credential expiring soon`,
    description: msg`Triggered some days before a platform account's sign-in expires.`,
    icon: CalendarClock,
    color: 'text-amber-500',
    bg: 'bg-amber-500/10',
  },
  credential_session_save_failed: {
    label: msg`Session cookies not saved`,
    description: msg`Triggered when a new sign-in could not be saved, so the next check has to sign in again.`,
    icon: Cookie,
    color: 'text-orange-500',
    bg: 'bg-orange-500/10',
  },
  baidupcs_relogin_failed: {
    label: msg`Baidu Netdisk re-login failed`,
    description: msg`Triggered when the automatic Baidu Netdisk login is rejected. Uploads fail until you log in again.`,
    icon: CloudOff,
    color: 'text-red-500',
    bg: 'bg-red-500/10',
  },

  fatal_error: {
    label: msg`Fatal error`,
    description: msg`Critical system errors or streamer failures.`,
    icon: ZapOff,
    color: 'text-red-600',
    bg: 'bg-red-600/10',
  },
  out_of_space: {
    label: msg`Out of disk space`,
    description: msg`Alerts when disk space is running low.`,
    icon: HardDrive,
    color: 'text-red-600',
    bg: 'bg-red-600/10',
  },
  // A distinct shade from `out_of_space`, which warns while recording still
  // works: here the filesystem cannot be written and recordings are blocked.
  output_path_inaccessible: {
    label: msg`Output folder unavailable`,
    description: msg`Critical alert when the recording output filesystem becomes unwritable and recordings cannot continue.`,
    icon: HardDrive,
    color: 'text-red-700',
    bg: 'bg-red-700/10',
  },
  gpu_unavailable: {
    label: msg`GPU unavailable`,
    description: msg`Critical alert when the GPU becomes unavailable to the container (most often the NVIDIA Container Toolkit cgroup-v2 issue), so NVENC remux/transcode jobs would fail.`,
    icon: Cpu,
    color: 'text-purple-500',
    bg: 'bg-purple-500/10',
  },
  system_startup: {
    label: msg`System started`,
    description: msg`Triggered when the application starts up.`,
    icon: Power,
    color: 'text-green-500',
    bg: 'bg-green-500/10',
  },
  system_shutdown: {
    label: msg`System shutting down`,
    description: msg`Triggered when the application shuts down.`,
    icon: PowerOff,
    color: 'text-slate-400',
    bg: 'bg-slate-500/10',
  },
} satisfies Record<string, EventTypeMeta>;

/**
 * An event type this build does not know, from a newer backend or an old log row, still renders
 * as something readable: its raw value with the underscores removed.
 */
export function eventTypeMeta(
  eventType: string,
): Omit<EventTypeMeta, 'description'> &
  Partial<Pick<EventTypeMeta, 'description'>> {
  if (Object.hasOwn(EVENT_TYPES, eventType)) {
    return EVENT_TYPES[eventType as keyof typeof EVENT_TYPES];
  }
  return {
    // A descriptor so callers have one type to pass to `i18n._`. An id with no
    // catalog entry resolves to itself.
    label: { id: eventType.replace(/_/g, ' ') },
    icon: Bell,
    color: 'text-gray-400',
    bg: 'bg-gray-500/10',
  };
}

/** Resolve with `i18n._()`. */
export function eventTypeLabel(eventType: string): MessageDescriptor {
  return eventTypeMeta(eventType).label;
}
