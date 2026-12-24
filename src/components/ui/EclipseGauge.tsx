import React from 'react';

/** The brand mark as a dial: the bead travels clockwise from the top (0%) as the value grows. Slimmer than the logo, to leave room for the figure. */
export default function EclipseGauge({ value, label, children, size = 196 }: { value: number | null; label: string; children: React.ReactNode; size?: number }) {
  const id = React.useId();
  const pct = value == null ? 0 : Math.min(100, Math.max(0, value));
  return (
    <div className="relative shrink-0" style={{ width: size, height: size }} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value == null ? undefined : Math.round(pct)} aria-valuetext={value == null ? '--' : undefined}>
      <svg viewBox="0 0 200 200" aria-hidden="true" className={`absolute inset-0 w-full h-full overflow-hidden ${value == null ? 'text-zinc-800' : pct > 85 ? 'text-amber-300' : 'text-blue-300'}`}>
        <mask id={id}><rect width="200" height="200" fill="#fff" /><circle cx="100" cy="14" r="16" fill="#000" /></mask>
        {/* 0% tick, so the position of the bead can be read */}
        <path d="M100 1v5" stroke="var(--color-zinc-600)" strokeWidth="1.5" strokeLinecap="round" />
        {/* drawn with the bead at the top, on the thinnest point of the ring; CSS rotation so it can animate */}
        <g fill="currentColor" className="transition-transform duration-700 ease-out motion-reduce:transition-none" style={{ transformOrigin: '100px 100px', transform: `rotate(${pct * 3.6}deg)` }}>
          <path fillRule="evenodd" mask={`url(#${id})`} d="M12 100a88 88 0 1 0 176 0a88 88 0 1 0-176 0ZM19 94.5a81 81 0 1 0 162 0a81 81 0 1 0-162 0Z" />
          <circle cx="100" cy="14" r="10.5" />
        </g>
      </svg>
      <div className="absolute inset-0 flex flex-col items-center justify-center text-center px-10">{children}</div>
    </div>
  );
}
