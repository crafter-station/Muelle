import type { CSSProperties } from "react";
import { DESKTOP_DATE, type Config } from "./config";
import type { Texts } from "./i18n";
import { Card } from "./controls";

export type PresetId = "classic" | "minimal" | "workspace";

export const PRESET_IDS: readonly PresetId[] = [
  "classic",
  "minimal",
  "workspace",
] as const;

/**
 * Returns the preference changes for `id`, preserving pinned apps, folders,
 * groups, language, weather, custom mascots, and desktop-date styling.
 */
export function presetPatch(id: PresetId, current: Config): Partial<Config> {
  const withDesktopDate = (enabled: boolean) => ({
    ...DESKTOP_DATE,
    ...current.desktopDate,
    enabled,
  });
  switch (id) {
    case "classic":
      return {
        appearance: "liquidGlass",
        menuBarAppearance: null,
        dockPosition: "bottom",
        autoHide: false,
        smartHide: true,
        magnification: true,
        genie: true,
        menuBar: true,
        menuBarAutoHide: false,
        menuBarSmartHide: false,
        menuBarIsland: true,
        menuBarIslandStyle: "notch",
        menuBarMusic: true,
        menuBarShelf: false,
        menuBarSystemMonitor: false,
        aiUsage: false,
        menuBarIslandAiNotices: false,
        desktopDate: withDesktopDate(false),
        mascot: true,
        mascotRoams: false,
      };
    case "minimal":
      return {
        appearance: "clear",
        menuBarAppearance: null,
        dockPosition: "bottom",
        autoHide: true,
        smartHide: false,
        magnification: true,
        genie: true,
        menuBar: true,
        menuBarAutoHide: false,
        menuBarSmartHide: true,
        menuBarIsland: false,
        menuBarMusic: false,
        menuBarShelf: false,
        menuBarSystemMonitor: false,
        aiUsage: false,
        menuBarIslandAiNotices: false,
        desktopDate: withDesktopDate(true),
        mascot: false,
        mascotRoams: false,
      };
    case "workspace":
      return {
        appearance: "frosted",
        menuBarAppearance: null,
        dockPosition: "bottom",
        autoHide: false,
        smartHide: true,
        magnification: true,
        genie: true,
        menuBar: true,
        menuBarAutoHide: false,
        menuBarSmartHide: false,
        menuBarIsland: true,
        menuBarIslandStyle: "notch",
        menuBarMusic: true,
        menuBarShelf: true,
        menuBarSystemMonitor: true,
        aiUsage: true,
        menuBarIslandAiNotices: true,
        desktopDate: withDesktopDate(false),
        mascot: true,
        mascotRoams: false,
      };
  }
}

/** Which preset matches `config` right now, or `null` when customized. */
export function activePreset(config: Config): PresetId | null {
  for (const id of PRESET_IDS) {
    const patch = presetPatch(id, config);
    const matches = (Object.keys(patch) as (keyof Config)[]).every((key) => {
      if (key === "desktopDate") {
        return Boolean(config.desktopDate?.enabled) === Boolean(patch.desktopDate?.enabled);
      }
      return (config[key] ?? null) === (patch[key] ?? null);
    });
    if (matches) return id;
  }
  return null;
}

function PresetPreview({
  id,
  wallpaper,
}: {
  id: PresetId;
  wallpaper: string | null;
}) {
  const style: CSSProperties | undefined = wallpaper
    ? { backgroundImage: `url("${wallpaper}")` }
    : undefined;
  return (
    <span
      className={`preset-preview preset-preview-${id}`}
      style={style}
      aria-hidden="true"
    >
      <span className="preset-bar">
        <span className="preset-bar-left">
          <i className="preset-dot" />
          <i className="preset-line" />
          {id === "workspace" ? <i className="preset-metrics" /> : null}
        </span>
        {id !== "minimal" ? (
          <span className="preset-island">
            <i className="preset-island-art" />
            {id === "workspace" ? (
              <>
                <i className="preset-island-ring" />
                <i className="preset-island-ring preset-island-ring-alt" />
              </>
            ) : (
              <i className="preset-island-wave" />
            )}
          </span>
        ) : null}
        <span className="preset-bar-right">
          {id === "workspace" ? <i className="preset-shelf" /> : null}
          <i className="preset-dot" />
          <i className="preset-line-short" />
        </span>
      </span>

      {id === "minimal" ? (
        <span className="preset-desktop-clock">
          <b />
          <i />
        </span>
      ) : null}

      <span
        className={
          id === "minimal" ? "preset-dock preset-dock-hidden" : "preset-dock"
        }
      >
        <i />
        <i />
        <i />
        <i />
        <i />
      </span>
    </span>
  );
}

export function PresetsCard({
  t,
  config,
  wallpaper,
  onApply,
}: {
  t: Texts;
  config: Config;
  wallpaper: string | null;
  onApply: (patch: Partial<Config>) => void;
}) {
  const current = activePreset(config);
  const items: readonly { id: PresetId; label: string; hint: string }[] = [
    { id: "classic", label: t.presetClassic, hint: t.presetClassicHint },
    { id: "minimal", label: t.presetMinimal, hint: t.presetMinimalHint },
    { id: "workspace", label: t.presetWorkspace, hint: t.presetWorkspaceHint },
  ];

  return (
    <Card title={t.presetsTitle}>
      <div className="preset-grid" role="group" aria-label={t.presetsTitle}>
        {items.map((item) => {
          const selected = current === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className="preset-card"
              aria-pressed={selected}
              onClick={() => onApply(presetPatch(item.id, config))}
            >
              <PresetPreview id={item.id} wallpaper={wallpaper} />
              <span className="preset-copy">
                <span className="preset-name">{item.label}</span>
                <span className="preset-hint">{item.hint}</span>
              </span>
            </button>
          );
        })}
      </div>
      <p className="card-note row-hint">{t.presetsHint}</p>
    </Card>
  );
}
