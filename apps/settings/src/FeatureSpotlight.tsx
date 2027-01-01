import { useEffect, useState } from "react";
import type { Texts } from "./i18n";
import { SPOTLIGHT_ROTATE_MS, type FeatureAnnouncement } from "./whatsNew";

interface FeatureSpotlightProps {
  t: Texts;
  items: readonly FeatureAnnouncement[];
  onSelect: (item: FeatureAnnouncement) => void;
  onDismiss: (id: string) => void;
}

/**
 * Minimalist macOS poster-style sidebar card highlighting notable new features.
 * With several pending it changes by itself, and waits while the pointer or the
 * keyboard is on it or nobody can see it. The turn lives here, so changing the
 * card draws only the card and not the whole window.
 */
export function FeatureSpotlight(props: FeatureSpotlightProps) {
  const [index, setIndex] = useState(0);
  const [held, setHeld] = useState(false);
  const [hidden, setHidden] = useState(false);
  const count = props.items.length;

  useEffect(() => {
    if (typeof document === "undefined" || !document.addEventListener) return;
    const read = () => setHidden(document.hidden);
    document.addEventListener("visibilitychange", read);
    return () => document.removeEventListener("visibilitychange", read);
  }, []);

  useEffect(() => {
    if (count <= 1 || held || hidden) return;
    const timer = window.setTimeout(
      () => setIndex((current) => (current + 1) % count),
      SPOTLIGHT_ROTATE_MS,
    );
    return () => window.clearTimeout(timer);
  }, [count, index, held, hidden]);

  if (!count) return null;
  return (
    <SpotlightCard
      {...props}
      index={Math.min(index, count - 1)}
      onHold={setHeld}
      onDismiss={(id) => {
        // The card under the pointer goes away without a "leave".
        setHeld(false);
        props.onDismiss(id);
      }}
    />
  );
}

export function SpotlightCard({
  t,
  items,
  index,
  onSelect,
  onDismiss,
  onHold,
}: FeatureSpotlightProps & {
  index: number;
  onHold: (held: boolean) => void;
}) {
  const item = items[index];
  const title = String(t[item.titleKey]);

  return (
    <section
      className="spotlight-card"
      data-spotlight-id={item.id}
      data-multi={items.length > 1 ? "true" : undefined}
      aria-label={title}
      onMouseEnter={() => onHold(true)}
      onMouseLeave={() => onHold(false)}
      onFocus={() => onHold(true)}
      onBlur={() => onHold(false)}
    >
      {/* All stay in place, so one fades into the next with no gap. */}
      {items.map((entry) => (
        <img
          key={entry.id}
          className="spotlight-bg"
          data-active={entry.id === item.id ? "true" : undefined}
          src={entry.backdrop}
          alt=""
          aria-hidden="true"
          decoding="async"
          draggable={false}
        />
      ))}
      <div className="spotlight-scrim" aria-hidden="true" />

      <button
        type="button"
        className="spotlight-dismiss"
        aria-label={t.whatsNewDismiss}
        onClick={() => onDismiss(item.id)}
      >
        <svg
          viewBox="0 0 12 12"
          width="9"
          height="9"
          fill="none"
          aria-hidden="true"
        >
          <path
            d="M3 3l6 6M9 3 3 9"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </svg>
      </button>

      <button
        type="button"
        className="spotlight-action"
        onClick={() => onSelect(item)}
      >
        <div className="spotlight-copy" key={item.id}>
          <span className="spotlight-eyebrow">{t.whatsNewBadge}</span>
          <strong className="spotlight-title">{title}</strong>
          <span className="spotlight-sub">{String(t[item.bodyKey])}</span>
        </div>
      </button>

      {items.length > 1 ? (
        <div className="spotlight-dots" aria-hidden="true">
          {items.map((entry) => (
            <span
              key={entry.id}
              className="spotlight-dot"
              data-active={entry.id === item.id ? "true" : undefined}
            />
          ))}
        </div>
      ) : null}
    </section>
  );
}
