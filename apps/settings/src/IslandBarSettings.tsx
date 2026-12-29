import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Card, Row, Toggle, Slider, Select, Segmented, FeatureTiles, FeatureTile } from "./controls";
import { SettingIcon } from "./visuals";
import { type Config, type IslandBarSettings as IslandSettings } from "./config";
import { type Texts } from "./i18n";

const ISLAND_PANELS = [
    "music", "ai", "todo", "notes", "wallpapers", "tools", "shelf", "screentime", "notifications", "controls",
] as const;

type Update = (patch: Partial<Config>) => void;

const THEMES = [
    "wallpaper", "glass", "mono", "black", "graphite", "light",
    "ocean", "forest", "sunset", "rose", "violet",
] as const;

const PANEL_LABEL: Record<string, keyof Texts> = {
    music: "islandBarPanelsMusic",
    ai: "islandBarPanelsAI",
    todo: "islandBarPanelsTodo",
    notes: "islandBarPanelsNotes",
    wallpapers: "islandBarPanelsWallpapers",
    tools: "islandBarPanelsTools",
    shelf: "islandBarPanelsShelf",
    screentime: "islandBarPanelsScreentime",
    notifications: "islandBarPanelsNotifications",
    controls: "islandBarPanelsControls",
};

// Exact Segoe Fluent Icons glyphs used by the island's tab bar (panels/mod.rs).
const PANEL_GLYPH: Record<(typeof ISLAND_PANELS)[number], string> = {
    music: "\uE8D6",
    ai: "\uE99A",
    todo: "\uE73A",
    notes: "\uE70B",
    wallpapers: "\uE91B",
    tools: "\uE90F",
    shelf: "\uE7B8",
    screentime: "\uE823",
    notifications: "\uEA8F",
    controls: "\uE713",
};

interface Assistant {
    id: string;
    name: string;
    shown: boolean;
    own: boolean;
    index: number | null;
    kind: string;
}

interface OwnApp {
    name: string;
    target: string;
}

interface AiState {
    assistants: Assistant[];
    found: OwnApp[];
    loading: boolean;
    hasRoom: boolean;
}

interface Player {
    id: string;
    name: string;
}

/** All settings of the island used as an alternative top bar, in Muelle's style. */
export function IslandBarSettingsView({
    config,
    texts,
    update,
    focusTick,
}: {
    config: Config;
    texts: Texts;
    update: Update;
    wallpaper?: string | null;
    focusTick?: number;
}) {
    const s = config.islandBarSettings;
    const patch = (change: Partial<IslandSettings>) =>
        update({ islandBarSettings: { ...s, ...change } });
    const section = <K extends keyof IslandSettings>(name: K, change: Partial<IslandSettings[K]>) =>
        patch({ [name]: { ...(s[name] as object), ...change } } as Partial<IslandSettings>);
    const icon = (name: Parameters<typeof SettingIcon>[0]["name"]) => <SettingIcon name={name} />;

    const [ai, setAi] = useState<AiState | null>(null);
    const [aiError, setAiError] = useState("");
    const [players, setPlayers] = useState<Player[]>([]);

    // Load when the panel appears and once per refocus of Settings. Also refresh
    // music players periodically while open so newly started players show up.
    useEffect(() => {
        let live = true;
        const load = () => {
            void invoke<AiState>("island_ai_state").then((next) => {
                if (live) setAi(next ?? null);
            }).catch(() => { });
            void invoke<Player[]>("island_music_players").then((next) => {
                if (live) setPlayers(next ?? []);
            }).catch(() => { });
        };
        load();
        if (typeof window.setInterval !== "function") {
            return () => { live = false; };
        }
        const timer = window.setInterval(() => {
            void invoke<Player[]>("island_music_players").then((next) => {
                if (live) setPlayers(next ?? []);
            }).catch(() => { });
        }, 2500);
        return () => {
            live = false;
            if (typeof window.clearInterval === "function") window.clearInterval(timer);
        };
    }, [focusTick]);

    // Fusion's app scan runs on a background thread. Poll only while it is
    // still looking (bounded), never continuously while the panel sits idle.
    useEffect(() => {
        if (!ai?.loading || typeof window.setInterval !== "function") return;
        let live = true;
        let ticks = 0;
        const timer = window.setInterval(() => {
            ticks += 1;
            if (ticks > 20 && typeof window.clearInterval === "function") {
                window.clearInterval(timer);
                return;
            }
            void invoke<AiState>("island_ai_state").then((next) => {
                if (live) setAi(next ?? null);
            }).catch(() => { });
        }, 500);
        return () => {
            live = false;
            if (typeof window.clearInterval === "function") window.clearInterval(timer);
        };
    }, [ai?.loading]);

    const runAi = async (call: Promise<AiState>) => {
        try {
            const next = await call;
            setAi(next ?? null);
            setAiError("");
        } catch (error) {
            setAiError(String(error).replace(/^Error:\s*"?|"?$/g, ""));
        }
    };

    const toggle = (
        label: string,
        hint: string,
        checked: boolean,
        onChange: (v: boolean) => void,
        iconName?: Parameters<typeof SettingIcon>[0]["name"],
    ) => (
        <Row label={label} hint={hint} icon={iconName ? icon(iconName) : undefined}>
            <Toggle label={label} checked={checked} onChange={onChange} />
        </Row>
    );

    const slider = (
        label: string,
        hint: string,
        value: number,
        min: number,
        max: number,
        unit: string,
        onChange: (v: number) => void,
    ) => <Row label={label} hint={hint} stacked><Slider label={label} value={value} min={min} max={max} unit={unit} onChange={onChange} /></Row>;

    // Fusion puts a switched-on tab back in its usual place (config::with_panel).
    const panelToggle = (name: string) => {
        const next = s.panels.includes(name)
            ? s.panels.filter((p) => p !== name)
            : (() => {
                const rest = s.panels.filter((p) => p !== name);
                const before = ISLAND_PANELS.indexOf(name as typeof ISLAND_PANELS[number]);
                const at = ISLAND_PANELS.slice(0, before)
                    .reverse()
                    .map((b) => rest.indexOf(b))
                    .filter((i) => i >= 0)[0];
                rest.splice(at === undefined ? 0 : at + 1, 0, name);
                return rest;
            })();
        patch({ panels: next, panels_version: 2 });
    };

    const own = ai?.assistants.filter((a) => a.own) ?? [];
    const builtIn = ai?.assistants.filter((a) => !a.own) ?? [];

    return (
        <>
            <Card title={texts.islandBarCardGeneral}>
                <Row label={texts.islandBarFollow} hint={texts.islandBarFollowHint} icon={icon("size")}>
                    <Select
                        label={texts.islandBarFollow}
                        value={s.general.follow === "fixed" ? "follow" : s.general.follow}
                        options={[
                            { value: "follow", label: texts.islandBarFollowFollow },
                            { value: "primary", label: texts.islandBarFollowPrimary },
                            { value: "other", label: texts.islandBarFollowOther },
                        ]}
                        onChange={(v) => section("general", { follow: v })}
                    />
                </Row>
                {toggle(texts.islandBarHideInFullscreen, texts.islandBarHideInFullscreenHint, s.island.hide_in_fullscreen,
                    (v) => section("island", { hide_in_fullscreen: v }), "hide")}
                {toggle(texts.islandBarFullscreenClock, texts.islandBarFullscreenClockHint, s.island.fullscreen_clock,
                    (v) => section("island", { fullscreen_clock: v }), "indicators")}
                <Row label={texts.islandBarDodge} hint={texts.islandBarDodgeHint} icon={icon("hide")}>
                    <Segmented
                        label={texts.islandBarDodge}
                        value={s.island.dodge}
                        options={[
                            { value: "slim", label: texts.islandBarDodgeSlim },
                            { value: "off", label: texts.islandBarDodgeOff },
                        ]}
                        onChange={(v) => section("island", { dodge: v })}
                    />
                </Row>
                {toggle(texts.islandBarReserve, texts.islandBarReserveHint, s.island.reserve,
                    (v) => section("island", { reserve: v }), "hide")}
                {slider(texts.islandBarSlimH, texts.islandBarSlimHHint, Math.min(12, Math.max(2, s.island.slim_h)), 2, 12, "px",
                    (v) => section("island", { slim_h: v }))}
                <Row label={texts.islandBarIdle} hint={texts.islandBarIdleHint} icon={icon("indicators")}>
                    <Segmented
                        label={texts.islandBarIdle}
                        value={s.island.idle}
                        options={[
                            { value: "clock", label: texts.islandBarIdleClock },
                            { value: "line", label: texts.islandBarIdleLine },
                            { value: "pill", label: texts.islandBarIdlePill },
                            { value: "hidden", label: texts.islandBarIdleHidden },
                        ]}
                        onChange={(v) => section("island", { idle: v })}
                    />
                </Row>
                <Row label={texts.islandBarClockDate} hint={texts.islandBarClockDateHint} icon={icon("menu")}>
                    <Select
                        label={texts.islandBarClockDate}
                        value={s.island.clock_date}
                        options={[
                            { value: "none", label: texts.islandBarClockDateNone },
                            { value: "weekday", label: texts.islandBarClockDateWeekday },
                            { value: "day", label: texts.islandBarClockDateDay },
                            { value: "short", label: texts.islandBarClockDateShort },
                            { value: "iso", label: texts.islandBarClockDateIso },
                        ]}
                        onChange={(v) => section("island", { clock_date: v })}
                    />
                </Row>
                {toggle(texts.islandBarMusicLine, texts.islandBarMusicLineHint, s.island.music_line,
                    (v) => section("island", { music_line: v }), "music")}
                {toggle(texts.islandBarMusicTitle, texts.islandBarMusicTitleHint, s.island.music_title,
                    (v) => section("island", { music_title: v }), "music")}
            </Card>

            <Card title={texts.islandBarCardAppearance}>
                <Row label={texts.islandBarTheme} hint={texts.islandBarThemeHint} icon={icon("tint")}>
                    <Select
                        label={texts.islandBarTheme}
                        value={s.theme}
                        options={THEMES.map((v) => ({
                            value: v,
                            label: (texts[`islandBarTheme${v[0].toUpperCase()}${v.slice(1)}` as keyof Texts] ?? v) as string,
                        }))}
                        onChange={(v) => patch({ theme: v })}
                    />
                </Row>
                {toggle(texts.islandBarWindowsAccent, texts.islandBarWindowsAccentHint, s.general.windows_accent,
                    (v) => section("general", { windows_accent: v }), "tint")}
                {slider(texts.islandBarOpacity, texts.islandBarOpacityHint,
                    s.island.opacity ?? 80, 20, 100, "%", (v) => section("island", { opacity: v }))}
                {toggle(texts.islandBarSolid, texts.islandBarSolidHint, s.island.solid,
                    (v) => section("island", { solid: v }), "indicators")}
                <Row label={texts.islandBarShape} hint={texts.islandBarShapeHint} icon={icon("size")}>
                    <Segmented
                        label={texts.islandBarShape}
                        value={s.island.shape}
                        options={[
                            { value: "hanging", label: texts.islandBarShapeNotch },
                            { value: "floating", label: texts.islandBarShapeBubble },
                        ]}
                        onChange={(v) => section("island", { shape: v })}
                    />
                </Row>
                {slider(texts.islandBarCollapsedW, texts.islandBarCollapsedWHint, s.island.collapsed_w, 140, 320, "px",
                    (v) => section("island", { collapsed_w: v }))}
                {slider(texts.islandBarCollapsedH, texts.islandBarCollapsedHHint, s.island.collapsed_h, 26, 44, "px",
                    (v) => section("island", { collapsed_h: v }))}
                {slider(texts.islandBarClockSize, texts.islandBarClockSizeHint, s.island.clock_size, 100, 150, "%",
                    (v) => section("island", { clock_size: v }))}
                {slider(texts.islandBarExpandedW, texts.islandBarExpandedWHint, s.island.expanded_w, 520, 800, "px",
                    (v) => section("island", { expanded_w: v }))}
                {slider(texts.islandBarExpandedH, texts.islandBarExpandedHHint, s.island.expanded_h, 200, 400, "px",
                    (v) => section("island", { expanded_h: v }))}
                {slider(texts.islandBarRadiusCollapsed, texts.islandBarRadiusCollapsedHint, s.island.radius_collapsed, 4, 22, "px",
                    (v) => section("island", { radius_collapsed: v }))}
                {slider(texts.islandBarRadiusExpanded, texts.islandBarRadiusExpandedHint, s.island.radius_expanded, 12, 40, "px",
                    (v) => section("island", { radius_expanded: v }))}
                {slider(texts.islandBarTopOffset, texts.islandBarTopOffsetHint, s.island.top_offset, 0, 24, "px",
                    (v) => section("island", { top_offset: v }))}
            </Card>

            <Card title={texts.islandBarCardBehaviour}>
                <Row label={texts.islandBarOpenOn} hint={texts.islandBarOpenOnHint} icon={icon("click")}>
                    <Segmented
                        label={texts.islandBarOpenOn}
                        value={s.island.open_on}
                        options={[
                            { value: "hover", label: texts.islandBarOpenOnHover },
                            { value: "click", label: texts.islandBarOpenOnClick },
                        ]}
                        onChange={(v) => section("island", { open_on: v })}
                    />
                </Row>
                <Row label={texts.islandBarKey} hint={texts.islandBarKeyHint} icon={icon("click")}>
                    <Select
                        label={texts.islandBarKey}
                        value={s.island.key}
                        options={[
                            { value: "alt+`", label: texts.islandBarKeyAlt },
                            { value: "ctrl+shift+space", label: texts.islandBarKeyCtrlShiftSpace },
                            { value: "off", label: texts.islandBarKeyOff },
                        ]}
                        onChange={(v) => section("island", { key: v })}
                    />
                </Row>
                {slider(texts.islandBarHoverDelay, texts.islandBarHoverDelayHint,
                    s.island.hover_delay_ms, 0, 1000, "ms", (v) => section("island", { hover_delay_ms: v }))}
                {slider(texts.islandBarCollapseDelay, texts.islandBarCollapseDelayHint,
                    s.island.collapse_delay_ms, 100, 1500, "ms", (v) => section("island", { collapse_delay_ms: v }))}
                {slider(texts.islandBarPopupsDurationMs, texts.islandBarPopupsDurationMsHint, s.popups.duration_ms,
                    800, 5000, "ms", (v) => section("popups", { duration_ms: v }))}
            </Card>

            <Card title={texts.islandBarCardPopups}>
                {toggle(texts.islandBarPopupsVolume, texts.islandBarPopupsVolumeHint, s.popups.volume,
                    (v) => section("popups", { volume: v }), "music")}
                {toggle(texts.islandBarPopupsMic, texts.islandBarPopupsMicHint, s.popups.mic,
                    (v) => section("popups", { mic: v }), "indicators")}
                {toggle(texts.islandBarPopupsCapsLock, texts.islandBarPopupsCapsLockHint, s.popups.caps_lock,
                    (v) => section("popups", { caps_lock: v }), "menu")}
                {toggle(texts.islandBarPopupsBrightness, texts.islandBarPopupsBrightnessHint, s.popups.brightness,
                    (v) => section("popups", { brightness: v }), "tint")}
                {toggle(texts.islandBarPopupsBluetooth, texts.islandBarPopupsBluetoothHint, s.popups.bluetooth,
                    (v) => section("popups", { bluetooth: v }), "indicators")}
                {toggle(texts.islandBarPopupsBluetoothGone, texts.islandBarPopupsBluetoothGoneHint, s.popups.bluetooth_gone,
                    (v) => section("popups", { bluetooth_gone: v }), "indicators")}
                {toggle(texts.islandBarPopupsWifi, texts.islandBarPopupsWifiHint, s.popups.wifi,
                    (v) => section("popups", { wifi: v }), "indicators")}
                {toggle(texts.islandBarPopupsNotifications, texts.islandBarPopupsNotificationsHint, s.popups.notifications,
                    (v) => section("popups", { notifications: v }), "info")}
            </Card>

            <Card title={texts.islandBarCardTabs}>
                <FeatureTiles label={texts.islandBarPanels} columns={2}>
                    {ISLAND_PANELS.map((id) => (
                        <FeatureTile
                            key={id}
                            label={(texts[PANEL_LABEL[id]] ?? id) as string}
                            hint={texts.islandBarPanelsHint}
                            checked={s.panels.includes(id)}
                            preview={<span className="island-panel-icon">{PANEL_GLYPH[id]}</span>}
                            onChange={() => panelToggle(id)}
                        />
                    ))}
                </FeatureTiles>
                <Row label={texts.islandBarScreenshotsKey} hint={texts.islandBarScreenshotsKeyHint} icon={icon("click")}>
                    <Select
                        label={texts.islandBarScreenshotsKey}
                        value={s.screenshots.key}
                        options={[
                            { value: "ctrl+printscreen", label: texts.islandBarScreenshotKeyCtrlPrint },
                            { value: "ctrl+shift+s", label: texts.islandBarScreenshotKeyCtrlShiftS },
                            { value: "off", label: texts.islandBarScreenshotKeyOff },
                        ]}
                        onChange={(v) => section("screenshots", { key: v })}
                    />
                </Row>
                {toggle(texts.islandBarScreenshotsCopy, texts.islandBarScreenshotsCopyHint, s.screenshots.copy,
                    (v) => section("screenshots", { copy: v }), "clipboard")}
                {toggle(texts.islandBarWallpapersDaily, texts.islandBarWallpapersDailyHint, s.wallpapers.daily,
                    (v) => section("wallpapers", { daily: v }), "shimmer")}
            </Card>

            <Card title={texts.islandBarCardAi}>
                <Row label={texts.islandBarAssistants} hint={texts.islandBarAssistantsHint} icon={icon("ai")} stacked>
                    <div className="island-chips">
                        {builtIn.map((a) => (
                            <button key={a.id} type="button" className="push island-chip" aria-pressed={a.shown}
                                title={texts.islandBarAssistantsHint}
                                onClick={() => void runAi(invoke<AiState>("island_ai_toggle", { id: a.id, show: !a.shown }))}>
                                {a.name}
                            </button>
                        ))}
                        {own.map((a) => (
                            <span key={`${a.name}-${a.index}`} className="push island-chip island-chip-own">
                                <span className="island-chip-name">{a.name}</span>
                                {a.kind ? <span className="island-chip-kind">{a.kind}</span> : null}
                                <button type="button" className="island-chip-cross" title={texts.searchRemove}
                                    aria-label={`${texts.searchRemove} ${a.name}`}
                                    onClick={() => void runAi(invoke<AiState>("island_ai_remove", { index: a.index }))}>
                                    ×
                                </button>
                            </span>
                        ))}
                    </div>
                </Row>
                <Row label={texts.islandBarAddYourOwn} hint={texts.islandBarAddYourOwnHint} icon={icon("ai")} stacked>
                    <div className="island-chips">
                        {ai && !ai.hasRoom ? <p className="island-note">{texts.islandBarAiTabFull}</p> : null}
                        {ai && ai.hasRoom && ai.loading ? <p className="island-note">{texts.islandBarLookingForApps}</p> : null}
                        {ai && ai.hasRoom && !ai.loading && ai.found.length === 0 ? <p className="island-note">{texts.islandBarNoAiAppsFound}</p> : null}
                        {ai?.found.map((app) => (
                            <button key={app.target} type="button" className="push island-chip"
                                title={texts.islandBarClickToAdd}
                                onClick={() => void runAi(invoke<AiState>("island_ai_add", { app }))}>
                                {app.name}
                            </button>
                        ))}
                    </div>
                    <p className="island-note">{texts.islandBarPasteLinkHint}</p>
                    <div className="push-group">
                        <button type="button" className="push" disabled={!ai?.hasRoom}
                            onClick={() => void runAi(invoke<AiState>("island_ai_paste_link"))}>
                            {texts.islandBarPasteLink}
                        </button>
                        {aiError ? <span className="island-note" role="alert">{aiError}</span> : null}
                    </div>
                </Row>
            </Card>

            <Card title={texts.islandBarCardMusic}>
                {toggle(texts.islandBarMusicLyrics, texts.islandBarMusicLyricsHint, s.music.lyrics,
                    (v) => section("music", { lyrics: v }), "music")}
                {toggle(texts.islandBarMusicClosedLyrics, texts.islandBarMusicClosedLyricsHint, s.music.closed_lyrics,
                    (v) => section("music", { closed_lyrics: v }), "music")}
                {toggle(texts.islandBarMusicTint, texts.islandBarMusicTintHint, s.music.tint,
                    (v) => section("music", { tint: v }), "tint")}
                {toggle(texts.islandBarMusicClock, texts.islandBarMusicClockHint, s.music.clock,
                    (v) => section("music", { clock: v }), "menu")}
                {toggle(texts.islandBarMusicIconsOnly, texts.islandBarMusicIconsOnlyHint, s.music.icons_only,
                    (v) => section("music", { icons_only: v }), "indicators")}
                <Row label={texts.islandBarMusicPlayer} hint={texts.islandBarMusicPlayerHint} icon={icon("music")} stacked>
                    <div className="island-chips">
                        {players.map((p) => (
                            <button key={p.id || "auto"} type="button" className="push island-chip"
                                aria-pressed={s.music.player.toLowerCase() === p.id.toLowerCase()}
                                title={p.id === "" ? texts.islandBarTheOnePlaying : undefined}
                                onClick={() => section("music", { player: p.id })}>
                                {p.name}
                            </button>
                        ))}
                        {players.length <= 1 ? <p className="island-note">{texts.islandBarNoPlayersSeen}</p> : null}
                    </div>
                </Row>
            </Card>

            <Card title={texts.islandBarCardNotifications}>
                {toggle(texts.islandBarNotificationsEnabled, texts.islandBarNotificationsEnabledHint, s.notifications.enabled,
                    (v) => section("notifications", { enabled: v }), "info")}
                {toggle(texts.islandBarNotificationsWithoutBanners, texts.islandBarNotificationsWithoutBannersHint,
                    s.notifications.without_banners, (v) => section("notifications", { without_banners: v }), "info")}
                <Row label={texts.islandBarNotificationsMutedApps} hint={texts.islandBarNotificationsMutedAppsHint} icon={icon("hide")} stacked>
                    <div className="island-chips">
                        {s.notifications.muted_apps.map((app) => (
                            <button key={app} type="button" className="push island-chip"
                                title={texts.searchRemove}
                                onClick={() => section("notifications", {
                                    muted_apps: s.notifications.muted_apps.filter((m) => m !== app),
                                })}>
                                {app} ×
                            </button>
                        ))}
                        {s.notifications.muted_apps.length === 0 ? <p className="island-note">{texts.islandBarMutedNoneHint}</p> : null}
                    </div>
                </Row>
            </Card>

            <Card title={texts.islandBarCardData}>
                <Row label={texts.islandBarOpenData} hint={texts.islandBarOpenDataHint} icon={icon("folder")}>
                    <div className="push-group">
                        <button type="button" className="push" onClick={() => { void invoke("open_island_data"); }}>
                            {texts.islandBarOpenData}
                        </button>
                        <button type="button" className="push" onClick={() => { void invoke("open_island_config"); }}>
                            {texts.islandBarOpenConfig}
                        </button>
                    </div>
                </Row>
            </Card>
        </>
    );
}
