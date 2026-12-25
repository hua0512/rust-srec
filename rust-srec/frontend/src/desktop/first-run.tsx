import { useId, useState } from 'react';
import {
  QueryClientProvider,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  ArrowLeft,
  CircleCheck,
  Clapperboard,
  HardDrive,
  Link2,
  Loader2,
  LogIn,
  Server,
  TriangleAlert,
} from 'lucide-react';

import { sessionQueryOptions } from '@/api/session';
import {
  DesktopList,
  DesktopRow,
} from '@/components/config/desktop/desktop-card';
import { StatePill } from '@/components/config/desktop/icon-tile';
import { ServerForm } from '@/components/config/desktop/server-form';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { platformDetectionQueryOptions } from '@/hooks/use-platform-detection';
import { streamerNameQueryOptions } from '@/hooks/use-streamer-name-autofill';
import { errorMessage } from '@/lib/api-error';
import { formatBytes } from '@/lib/format';
import { isValidStreamerUrl, normalizeStreamerUrl } from '@/lib/url';
import { cn } from '@/lib/utils';
import { createStreamer } from '@/server/functions';
import { pickDesktopPath } from '@/utils/desktop-files';

import sunset from './art/sunset.svg';
import {
  desktopSettingsQueryOptions,
  recordingsDiskQueryOptions,
  useDesktopTools,
} from './desktop-queries';
import {
  DesktopSettingsSchema,
  finishDesktopSetup,
  missingToolPath,
  restartDesktopApp,
  setLoginStart,
  setRecordingsFolder,
  shortToolVersion,
  updateDesktopSettings,
} from './desktop-settings';
import { displayPath } from './display-path';
import {
  ArtCard,
  ArtPage,
  ENTRANCE,
  LargeButton,
  PageLead,
  PageTitle,
  TextButton,
} from './full-window';
import { isMac } from './platform';

/** An hour of 1080p at 8 Mbit/s. */
const BYTES_PER_HOUR = 3_600_000_000;

/**
 * Asks for what recording needs and for the first streamer. It is shown once,
 * in place of the pages.
 */
export function FirstRun({
  queryClient,
  onDone,
}: {
  queryClient: QueryClient;
  /** Gets the id of the streamer the user added, if any. */
  onDone: (streamerId: string | null) => void;
}) {
  const [choosingServer, setChoosingServer] = useState(false);
  return (
    <QueryClientProvider client={queryClient}>
      <ArtPage art={sunset} aside={<StreamPicture />}>
        {choosingServer ? (
          <ServerStep onBack={() => setChoosingServer(false)} />
        ) : (
          <SetupStep
            onDone={onDone}
            onChooseServer={() => setChoosingServer(true)}
          />
        )}
      </ArtPage>
    </QueryClientProvider>
  );
}

function SetupStep({
  onDone,
  onChooseServer,
}: {
  onDone: (streamerId: string | null) => void;
  onChooseServer: () => void;
}) {
  const { i18n } = useLingui();
  const skip = useMutation({
    mutationFn: finishDesktopSetup,
    onSuccess: () => onDone(null),
  });
  const add = useAddFirstStreamer(onDone);
  return (
    <>
      <PageTitle className={ENTRANCE}>
        <Trans>Never miss a stream.</Trans>
      </PageTitle>
      <PageLead className={cn(ENTRANCE, 'delay-75')}>
        <Trans>
          Rust-Srec waits for your streamers to go live and records them, even
          with the window closed.
        </Trans>
      </PageLead>
      <div className={cn(ENTRANCE, 'mt-7 delay-150')}>
        <DesktopList>
          <FolderRow />
          <FfmpegRow />
          <LoginStartRow />
        </DesktopList>
      </div>
      <div className={cn(ENTRANCE, 'delay-200')}>
        <FirstStreamer add={add} disabled={skip.isPending} />
        <div className="mt-5 flex flex-wrap gap-x-6 gap-y-3">
          <TextButton
            disabled={skip.isPending || add.isPending}
            onClick={() => skip.mutate(undefined)}
          >
            <Trans>Skip for now</Trans>
          </TextButton>
          <TextButton
            icon={Server}
            disabled={skip.isPending || add.isPending}
            onClick={onChooseServer}
          >
            <Trans>I already have a server</Trans>
          </TextButton>
        </div>
        {skip.isError && (
          <p role="alert" className="mt-3 text-sm text-destructive">
            {errorMessage(skip.error, i18n._(msg`That did not work.`))}
          </p>
        )}
      </div>
    </>
  );
}

function FolderRow() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(desktopSettingsQueryOptions);
  const { data: disk } = useQuery(recordingsDiskQueryOptions);
  const change = useMutation({
    mutationFn: async () => {
      const path = await pickDesktopPath({
        mode: 'directory',
        defaultPath: settings?.outputDir ?? undefined,
      });
      if (path === null) return;
      await setRecordingsFolder(path);
      await Promise.all([
        queryClient.invalidateQueries(desktopSettingsQueryOptions),
        queryClient.invalidateQueries(recordingsDiskQueryOptions),
      ]);
    },
  });
  const folder = settings?.outputDir ? displayPath(settings.outputDir) : '…';
  const free = disk && formatBytes(disk.freeBytes, { decimals: 0 });
  const hours =
    disk && Math.floor(disk.freeBytes / BYTES_PER_HOUR).toLocaleString();
  return (
    <DesktopRow
      icon={HardDrive}
      tone="primary"
      title={<Trans>Save to {folder}</Trans>}
      description={
        change.isError ? (
          <span role="alert" className="text-destructive">
            {errorMessage(
              change.error,
              i18n._(msg`This folder cannot be used.`),
            )}
          </span>
        ) : disk ? (
          <Trans>
            {free} free, about {hours} hours of 1080p
          </Trans>
        ) : (
          <Trans>One folder for each streamer</Trans>
        )
      }
    >
      <Button
        variant="outline"
        size="sm"
        disabled={!settings || change.isPending}
        onClick={() => change.mutate()}
      >
        <Trans>Change</Trans>
      </Button>
    </DesktopRow>
  );
}

function FfmpegRow() {
  const { data: tools, isPending } = useDesktopTools();
  const ffmpeg = tools?.find((tool) => tool.id === 'ffmpeg');
  const version = ffmpeg && shortToolVersion(ffmpeg);
  const missingPath = ffmpeg && missingToolPath(ffmpeg);
  const works = ffmpeg?.status === 'available' || ffmpeg?.status === 'outdated';
  return (
    <DesktopRow
      icon={Clapperboard}
      tone={works || isPending ? 'green' : 'amber'}
      title={
        isPending ? (
          <Trans>Looking for FFmpeg</Trans>
        ) : ffmpeg?.status === 'error' ? (
          <Trans>FFmpeg does not work</Trans>
        ) : !works ? (
          <Trans>FFmpeg is not installed</Trans>
        ) : version ? (
          <Trans>FFmpeg {version} is installed</Trans>
        ) : (
          <Trans>FFmpeg is installed</Trans>
        )
      }
      description={
        works || isPending ? (
          <Trans>Needed for conversion and thumbnails</Trans>
        ) : missingPath ? (
          <Trans>Not found at {missingPath}</Trans>
        ) : (
          <Trans>
            Recording works without it. Conversion and thumbnails need it.
          </Trans>
        )
      }
    >
      {works ? (
        <CircleCheck
          className="size-5 shrink-0 text-emerald-600 dark:text-emerald-400"
          aria-hidden="true"
        />
      ) : isPending ? (
        <Loader2
          className="size-4.5 shrink-0 text-muted-foreground motion-safe:animate-spin"
          aria-hidden="true"
        />
      ) : (
        <TriangleAlert
          className="size-5 shrink-0 text-amber-600 dark:text-amber-400"
          aria-hidden="true"
        />
      )}
    </DesktopRow>
  );
}

function LoginStartRow() {
  const { i18n } = useLingui();
  const id = useId();
  const queryClient = useQueryClient();
  const { data: settings } = useQuery(desktopSettingsQueryOptions);
  const change = useMutation({
    mutationFn: (on: boolean) => setLoginStart(on ? 'tray' : 'nothing'),
    onSettled: () => queryClient.invalidateQueries(desktopSettingsQueryOptions),
  });
  const on = change.isPending
    ? change.variables
    : settings !== undefined && settings.loginStart !== 'nothing';
  return (
    <DesktopRow
      icon={LogIn}
      tone="blue"
      title={<Trans>Start when I sign in</Trans>}
      titleFor={id}
      descriptionId={`${id}-description`}
      description={
        change.isError ? (
          <span role="alert" className="text-destructive">
            {errorMessage(change.error, i18n._(msg`That did not work.`))}
          </span>
        ) : isMac() ? (
          <Trans>Waits quietly in the menu bar</Trans>
        ) : (
          <Trans>Waits quietly in the tray</Trans>
        )
      }
    >
      <Switch
        id={id}
        aria-describedby={`${id}-description`}
        checked={on}
        disabled={!settings || change.isPending}
        onCheckedChange={(checked) => change.mutate(checked)}
      />
    </DesktopRow>
  );
}

/** Adds a streamer by nothing but a link. */
function useAddFirstStreamer(onAdded: (id: string) => void) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (link: string) => {
      const url = normalizeStreamerUrl(link);
      if (!isValidStreamerUrl(url)) {
        throw new Error(i18n._(msg`This is not a link to a streamer.`));
      }
      // The requests below need the session that this one begins.
      await queryClient.fetchQuery(sessionQueryOptions);
      const { platform } = await queryClient.fetchQuery(
        platformDetectionQueryOptions(url),
      );
      if (!platform) {
        throw new Error(i18n._(msg`Rust-Srec cannot record from this site.`));
      }
      const name = await queryClient
        .fetchQuery(streamerNameQueryOptions(url))
        .catch(() => '');
      const streamer = await createStreamer({
        data: {
          name:
            name || new URL(url).pathname.replaceAll('/', ' ').trim() || url,
          url,
          enabled: true,
        },
      });
      await finishDesktopSetup();
      return streamer.id;
    },
    onSuccess: (id) => onAdded(id),
  });
}

function FirstStreamer({
  add,
  disabled,
}: {
  add: ReturnType<typeof useAddFirstStreamer>;
  disabled: boolean;
}) {
  const { i18n } = useLingui();
  const id = useId();
  const [link, setLink] = useState('');
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        add.mutate(link);
      }}
    >
      <div className="mt-5 flex h-14 items-center gap-2.5 rounded-2xl border border-input bg-card pr-1.5 pl-4 shadow-sm transition-shadow focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/40">
        <Link2
          className="size-4.5 shrink-0 text-muted-foreground"
          aria-hidden="true"
        />
        <input
          // A plain text field, because a link may be given without `https://`.
          type="text"
          inputMode="url"
          required
          value={link}
          onChange={(event) => {
            setLink(event.target.value);
            add.reset();
          }}
          readOnly={add.isPending}
          autoComplete="off"
          spellCheck={false}
          aria-label={i18n._(msg`Link to a streamer`)}
          aria-invalid={add.isError}
          aria-describedby={id}
          placeholder={i18n._(msg`Paste a streamer’s link`)}
          className="h-full min-w-0 flex-1 bg-transparent text-[0.95rem] outline-none placeholder:text-muted-foreground"
        />
        <LargeButton type="submit" disabled={disabled || add.isPending}>
          {add.isPending && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Start recording</Trans>
        </LargeButton>
      </div>
      <p id={id} role="alert" className="mt-2.5 text-sm text-destructive">
        {add.isError &&
          errorMessage(
            add.error,
            i18n._(msg`This streamer could not be added.`),
          )}
      </p>
    </form>
  );
}

function ServerStep({ onBack }: { onBack: () => void }) {
  const { data: settings } = useQuery(desktopSettingsQueryOptions);
  return (
    <>
      <PageTitle className={ENTRANCE}>
        <Trans>Use your server.</Trans>
      </PageTitle>
      <PageLead className={cn(ENTRANCE, 'mb-7')}>
        <Trans>
          This app then shows and controls the server. Nothing records on this
          computer.
        </Trans>
      </PageLead>
      <ServerForm
        autoFocus
        remoteUrl={settings?.remoteUrl ?? null}
        onSave={async (remoteUrl) => {
          if (!settings) return;
          await updateDesktopSettings({
            ...DesktopSettingsSchema.parse(settings),
            backendMode: 'remote',
            remoteUrl,
          });
          await restartDesktopApp();
        }}
      >
        <Button type="button" variant="ghost" onClick={onBack}>
          <ArrowLeft aria-hidden="true" />
          <Trans>Back</Trans>
        </Button>
      </ServerForm>
    </>
  );
}

/** What a recording looks like. It stays still and says nothing new. */
function StreamPicture() {
  const { i18n } = useLingui();
  const chat = [
    {
      text: i18n._(msg`clip it`),
      className: 'top-[8%] left-[9%] text-[#ffe45c]',
    },
    {
      text: i18n._(msg`night sky and lofi, perfect`),
      className: 'top-[4%] left-[36%] text-white',
    },
    {
      text: i18n._(msg`encore!`),
      className: 'top-[14%] left-[22%] text-[#ff8a7d]',
    },
    { text: 'POG', className: 'top-[14%] left-[64%] text-white' },
    {
      text: i18n._(msg`this view is so calm`),
      className: 'top-[21%] left-[32%] text-white',
    },
  ];
  return (
    <div
      aria-hidden="true"
      className="relative flex size-full flex-col justify-end"
    >
      {chat.map(({ text, className }) => (
        <span
          key={text}
          className={cn(
            'absolute text-xl font-bold whitespace-nowrap [text-shadow:0_0_3px_rgb(0_0_0/90%),0_1px_2px_rgb(0_0_0/80%)]',
            className,
          )}
        >
          {text}
        </span>
      ))}
      <ArtCard className="flex items-center gap-3.5 px-4.5 py-4">
        <span className="grid size-11 shrink-0 place-items-center rounded-full bg-linear-135 from-[#ff7a1a] to-[#e0316b] text-lg font-bold">
          A
        </span>
        <span className="min-w-0 flex-1">
          <span className="block font-semibold">Aurora</span>
          <span className="block truncate text-[0.82rem] text-muted-foreground">
            <Trans>Speedrun practice, any% route</Trans>
          </span>
        </span>
        <span className="text-right">
          <StatePill tone="red">
            <Trans context="a streamer right now">Recording</Trans>
          </StatePill>
          <span className="mt-1 block font-semibold tabular-nums">2:07:12</span>
        </span>
      </ArtCard>
    </div>
  );
}
