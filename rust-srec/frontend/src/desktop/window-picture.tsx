import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

import sunset from './art/sunset.svg';

/** A small desktop: where the window is, and whether the app runs in the tray. */
export function WindowPicture({
  window: shown = 'none',
  tray = false,
  taskbar = false,
  className,
}: {
  /** `leaving` is where the window was. */
  window?: 'open' | 'leaving' | 'none';
  tray?: boolean;
  taskbar?: boolean;
  className?: string;
}) {
  const running = tray || taskbar || shown === 'open';
  return (
    <svg
      viewBox="0 0 113 82"
      preserveAspectRatio="xMidYMax slice"
      aria-hidden="true"
      className={cn(
        'block w-full bg-cover bg-[50%_100%]',
        !running && 'brightness-[0.62] saturate-25',
        className,
      )}
      style={{ backgroundImage: `url(${sunset})` }}
    >
      {shown !== 'none' && (
        <g opacity={shown === 'open' ? 1 : 0.36}>
          <rect
            x="22"
            y="13"
            width="69"
            height="46"
            rx="5"
            fill="#131217"
            stroke="#fff"
            strokeOpacity={shown === 'open' ? 0.18 : 1}
            strokeDasharray={shown === 'open' ? undefined : '3 2.5'}
          />
          <rect x="27" y="19" width="11" height="34" rx="2" fill="#26242c" />
          <rect x="43" y="19" width="18" height="12" rx="2" fill="#ff7a1a" />
          <rect x="64" y="19" width="18" height="12" rx="2" fill="#34313c" />
          <rect x="43" y="34" width="18" height="12" rx="2" fill="#34313c" />
          <rect x="64" y="34" width="18" height="12" rx="2" fill="#34313c" />
        </g>
      )}
      <rect y="71" width="113" height="11" fill="#0c0814" fillOpacity="0.84" />
      {[6, 13, 20].map((x) => (
        <rect
          key={x}
          x={x}
          y="74.5"
          width="4"
          height="4"
          rx="1"
          fill="#8d8a99"
        />
      ))}
      {taskbar && (
        <rect x="29" y="73.5" width="15" height="6" rx="2" fill="#ff7a1a" />
      )}
      {tray && (
        <circle cx="103" cy="76.5" r="5" fill="#ff7a1a" fillOpacity="0.38" />
      )}
      <rect
        x="100"
        y="73.5"
        width="6"
        height="6"
        rx="2"
        fill={tray ? '#ff7a1a' : '#8d8a99'}
      />
    </svg>
  );
}

/** One of several pictures to choose from. A native radio button does the work. */
export function PictureChoice({
  name,
  checked,
  disabled,
  onChoose,
  picture,
  children,
  autoFocus,
  className,
}: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  onChoose: () => void;
  picture: ReactNode;
  children: ReactNode;
  autoFocus?: boolean;
  className?: string;
}) {
  return (
    <label
      className={cn(
        'group block min-w-0 cursor-pointer text-muted-foreground transition-colors has-checked:text-foreground has-disabled:cursor-not-allowed has-disabled:opacity-60',
        className,
      )}
    >
      <input
        type="radio"
        name={name}
        checked={checked}
        disabled={disabled}
        onChange={onChoose}
        data-autofocus={autoFocus || undefined}
        className="sr-only"
      />
      <span className="block overflow-hidden rounded-xl ring-1 ring-border ring-offset-background transition-shadow group-hover:ring-foreground/30 group-has-checked:ring-2 group-has-checked:ring-primary group-has-checked:ring-offset-2 group-has-focus-visible:ring-4 group-has-focus-visible:ring-ring">
        {picture}
      </span>
      {children}
    </label>
  );
}
