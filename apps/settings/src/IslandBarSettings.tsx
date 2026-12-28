import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Card, Row, Toggle, Slider, Select, Segmented, FeatureTiles, FeatureTile } from "./controls";
import { SettingIcon } from "./visuals";
import { type Config, type IslandBarSettings as IslandSettings } from "./config";

const ISLAND_PANELS = [
    "music", "ai", "todo", "notes", "wallpapers", "tools", "shelf", "screentime", "notifications", "controls",
] as const;
import { type Texts } from "./i18n";

type Update = (patch: Partial<Config>) => void;

const THEMES = [
    "wallpaper", "glass", "mono", "black", "graphite", "light",
    "ocean", "forest", "sunset", "rose", "violet",
] as const;

const ISLAND_LANGUAGES = [
    "system", "en", "pt-BR", "zh-CN", "es", "fr", "de", "hi", "ja", "ko", "ru", "vi", "tr", "he",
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

const WALLPAPER_SOURCES = [
    "calm", "anime", "ghibli", "nature", "space", "city", "minimal", "today", "photos",
] as const;

/** All settings of the island used as an alternative top bar, in Muelle's style. */
export function IslandBarSettingsView({
    config,
    texts,
    update,
    autostart,
    changeAutostart,
}: {
    config: Config;
    texts: Texts;
    update: Update;
    wallpaper?: string | null;
    autostart: boolean;
    changeAutostart: (enabled: boolean) => void;
}) {
    const s = config.islandBarSettings;
    const patch = (change: Partial<IslandSettings>) =>
        update({ islandBarSettings: { ...s, ...change } });
    const section = <K extends keyof IslandSettings>(name: K, change: Partial<IslandSettings[K]>) =>
        patch({ [name]: { ...(s[name] as object), ...change } } as Partial<IslandSettings>);
    const icon = (name: Parameters<typeof SettingIcon>[0]["name"]) => <SettingIcon name={name} />;

    const [aiName, setAiName] = useState("");
    const [aiTarget, setAiTarget] = useState("");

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

    const panelToggle = (name: string) => {
        const next = s.panels.includes(name)
            ? s.panels.filter((p) => p !== name)
            : [...s.panels, name];
        patch({ panels: next, panels_version: 2 });
    };

    return (
        <>
            <Card title={texts.islandBarCardGeneral}>
                {toggle(texts.islandBarStartWithWindows, texts.islandBarStartWithWindowsHint, autostart, changeAutostart, "windows")}
                {toggle(texts.islandBarShowTrayIcon, texts.islandBarShowTrayIconHint, s.general.show_tray_icon,
                    (v) => section("general", { show_tray_icon: v }), "menu")}
                <Row label={texts.islandBarFollow} hint={texts.islandBarFollowHint} icon={icon("size")}>
                    <Select
                        label={texts.islandBarFollow}
                        value={s.general.follow}
                        options={[
                            { value: "follow", label: texts.islandBarFollowFollow },
                            { value: "primary", label: texts.islandBarFollowPrimary },
                            { value: "other", label: texts.islandBarFollowOther },
                            { value: "fixed", label: texts.islandBarFollowFixed },
                        ]}
                        onChange={(v) => section("general", { follow: v })}
                    />
                </Row>
                {s.general.follow === "fixed" ? (
                    <Row label={texts.islandBarFixedMonitor} hint={texts.islandBarFixedMonitorHint} icon={icon("windows")}>
                        <Select<string>
                            label={texts.islandBarFixedMonitor}
                            value={s.general.fixed_monitor ?? ""}
                            options={[
                                { value: "", label: texts.islandBarFollowNone },
                                ...Array.from(new Set([s.general.fixed_monitor, "1", "2"].filter((v): v is string => !!v))).map(
                                    (id) => ({ value: id, label: id }),
                                ),
                            ]}
                            onChange={(v) => section("general", { fixed_monitor: v === "" ? null : v })}
                        />
                    </Row>
                ) : null}
                <Row label={texts.islandBarLanguage} hint={texts.islandBarLanguageHint} icon={icon("language")}>
                    <Select
                        label={texts.islandBarLanguage}
                        value={s.general.language}
                        options={ISLAND_LANGUAGES.map((v) => ({
                            value: v,
                            label: v === "system" ? texts.languageAuto : v,
                        }))}
                        onChange={(v) => section("general", { language: v })}
                    />
                </Row>
                {toggle(texts.islandBarWindowsAccent, texts.islandBarWindowsAccentHint, s.general.windows_accent,
                    (v) => section("general", { windows_accent: v }), "tint")}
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
                {toggle(texts.islandBarSolid, texts.islandBarSolidHint, s.island.solid,
                    (v) => section("island", { solid: v }), "indicators")}
                <Row label={texts.islandBarOpacity} hint={texts.islandBarOpacityHint} icon={icon("tint")}>
                    <Toggle label={texts.islandBarThemeDefault} checked={s.island.opacity === null}
                        onChange={(useDefault) => section("island", { opacity: useDefault ? null : 80 })} />
                </Row>
                {s.island.opacity !== null ? slider(texts.islandBarOpacity, texts.islandBarOpacityHint,
                    s.island.opacity, 20, 100, "%", (v) => section("island", { opacity: v })) : null}
                {slider(texts.islandBarCollapsedW, texts.islandBarCollapsedWHint, s.island.collapsed_w, 120, 400, "px",
                    (v) => section("island", { collapsed_w: v }))}
                {slider(texts.islandBarCollapsedH, texts.islandBarCollapsedHHint, s.island.collapsed_h, 24, 60, "px",
                    (v) => section("island", { collapsed_h: v }))}
                {slider(texts.islandBarExpandedW, texts.islandBarExpandedWHint, s.island.expanded_w, 320, 900, "px",
                    (v) => section("island", { expanded_w: v }))}
                {slider(texts.islandBarExpandedH, texts.islandBarExpandedHHint, s.island.expanded_h, 180, 600, "px",
                    (v) => section("island", { expanded_h: v }))}
                {slider(texts.islandBarRadiusCollapsed, texts.islandBarRadiusCollapsedHint, s.island.radius_collapsed, 0, 40, "px",
                    (v) => section("island", { radius_collapsed: v }))}
                {slider(texts.islandBarRadiusExpanded, texts.islandBarRadiusExpandedHint, s.island.radius_expanded, 0, 60, "px",
                    (v) => section("island", { radius_expanded: v }))}
                {slider(texts.islandBarTopOffset, texts.islandBarTopOffsetHint, s.island.top_offset, 0, 40, "px",
                    (v) => section("island", { top_offset: v }))}
                {slider(texts.islandBarClockSize, texts.islandBarClockSizeHint, s.island.clock_size, 100, 150, "%",
                    (v) => section("island", { clock_size: v }))}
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
                {toggle(texts.islandBarReserve, texts.islandBarReserveHint, s.island.reserve,
                    (v) => section("island", { reserve: v }), "hide")}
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
                            { value: "off", label: texts.islandBarKeyOff },
                            { value: "alt+`", label: texts.islandBarKeyAlt },
                            { value: "ctrl+shift+space", label: texts.islandBarKeyCtrlShiftSpace },
                        ]}
                        onChange={(v) => section("island", { key: v })}
                    />
                </Row>
                {slider(texts.islandBarHoverDelay, texts.islandBarHoverDelayHint,
                    s.island.hover_delay_ms, 0, 1000, "ms", (v) => section("island", { hover_delay_ms: v }))}
                {slider(texts.islandBarCollapseDelay, texts.islandBarCollapseDelayHint,
                    s.island.collapse_delay_ms, 100, 2000, "ms", (v) => section("island", { collapse_delay_ms: v }))}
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
                {slider(texts.islandBarSlimW, texts.islandBarSlimWHint, s.island.slim_w, 40, 300, "px",
                    (v) => section("island", { slim_w: v }))}
                {slider(texts.islandBarSlimH, texts.islandBarSlimHHint, s.island.slim_h, 2, 20, "px",
                    (v) => section("island", { slim_h: v }))}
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
                {toggle(texts.islandBarPopupsNotifications, texts.islandBarPopupsNotificationsHint, s.popups.notifications,
                    (v) => section("popups", { notifications: v }), "info")}
                {toggle(texts.islandBarPopupsWifi, texts.islandBarPopupsWifiHint, s.popups.wifi,
                    (v) => section("popups", { wifi: v }), "indicators")}
                {slider(texts.islandBarPopupsDurationMs, texts.islandBarPopupsDurationMsHint, s.popups.duration_ms,
                    400, 5000, "ms", (v) => section("popups", { duration_ms: v }))}
            </Card>

            <Card title={texts.islandBarCardTabs}>
                <FeatureTiles label={texts.islandBarPanels} columns={2}>
                    {ISLAND_PANELS.map((id) => (
                        <FeatureTile
                            key={id}
                            label={(texts[PANEL_LABEL[id]] ?? id) as string}
                            hint={texts.islandBarPanelsHint}
                            checked={s.panels.includes(id)}
                            preview={<span className="mini-icon" />}
                            onChange={() => panelToggle(id)}
                        />
                    ))}
                </FeatureTiles>
                <Row label={texts.islandBarWallpapersFrom} hint={texts.islandBarWallpapersFromHint} icon={icon("folder")}>
                    <Select
                        label={texts.islandBarWallpapersFrom}
                        value={s.wallpapers.from}
                        options={WALLPAPER_SOURCES.map((v) => ({
                            value: v,
                            label: (texts[`islandBarWallpapers${v[0].toUpperCase()}${v.slice(1)}` as keyof Texts] ?? v) as string,
                        }))}
                        onChange={(v) => section("wallpapers", { from: v })}
                    />
                </Row>
                {toggle(texts.islandBarWallpapersDaily, texts.islandBarWallpapersDailyHint, s.wallpapers.daily,
                    (v) => section("wallpapers", { daily: v }), "shimmer")}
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
            </Card>

            <Card title={texts.islandBarCardAi}>
                <Row label={texts.islandBarAiOrder} hint={texts.islandBarAiOrderHint} icon={icon("ai")} stacked>
                    <input
                        className="text-input"
                        aria-label={texts.islandBarAiOrder}
                        value={s.ai.order.join(", ")}
                        onChange={(e) => section("ai", { order: e.target.value.split(",").map((x) => x.trim()).filter(Boolean) })}
                    />
                </Row>
                <Row label={texts.islandBarAiHidden} hint={texts.islandBarAiHiddenHint} icon={icon("hide")} stacked>
                    <input
                        className="text-input"
                        aria-label={texts.islandBarAiHidden}
                        value={s.ai.hidden.join(", ")}
                        onChange={(e) => section("ai", { hidden: e.target.value.split(",").map((x) => x.trim()).filter(Boolean) })}
                    />
                </Row>
                {s.ai.apps.map((app, i) => (
                    <Row key={`${app.name}-${i}`} label={app.name} hint={app.target} icon={icon("ai")}>
                        <button type="button" className="push" onClick={() =>
                            section("ai", { apps: s.ai.apps.filter((_, j) => j !== i) })}>
                            {texts.searchRemove}
                        </button>
                    </Row>
                ))}
                <Row label={texts.islandBarAiAppsAdd} hint={texts.islandBarAiAppsAddHint} icon={icon("ai")} stacked>
                    <div className="row-inline">
                        <input className="text-input" aria-label={texts.islandBarAiAppsNamePlaceholder}
                            placeholder={texts.islandBarAiAppsNamePlaceholder} value={aiName}
                            onChange={(e) => setAiName(e.target.value)} />
                        <input className="text-input" aria-label={texts.islandBarAiAppsTargetPlaceholder}
                            placeholder={texts.islandBarAiAppsTargetPlaceholder} value={aiTarget}
                            onChange={(e) => setAiTarget(e.target.value)} />
                        <button type="button" className="push" disabled={!aiName.trim() || !aiTarget.trim()}
                            onClick={() => {
                                section("ai", { apps: [...s.ai.apps, { name: aiName.trim(), target: aiTarget.trim() }] });
                                setAiName("");
                                setAiTarget("");
                            }}>
                            {texts.searchKeywordAdd}
                        </button>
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
                <Row label={texts.islandBarMusicPlayer} hint={texts.islandBarMusicPlayerHint} icon={icon("music")} stacked>
                    <input className="text-input" aria-label={texts.islandBarMusicPlayer}
                        value={s.music.player}
                        onChange={(e) => section("music", { player: e.target.value })} />
                </Row>
                {toggle(texts.islandBarMusicIconsOnly, texts.islandBarMusicIconsOnlyHint, s.music.icons_only,
                    (v) => section("music", { icons_only: v }), "indicators")}
                {toggle(texts.islandBarMusicClock, texts.islandBarMusicClockHint, s.music.clock,
                    (v) => section("music", { clock: v }), "menu")}
            </Card>

            <Card title={texts.islandBarCardNotifications}>
                {toggle(texts.islandBarNotificationsEnabled, texts.islandBarNotificationsEnabledHint, s.notifications.enabled,
                    (v) => section("notifications", { enabled: v }), "info")}
                {toggle(texts.islandBarNotificationsWithoutBanners, texts.islandBarNotificationsWithoutBannersHint,
                    s.notifications.without_banners, (v) => section("notifications", { without_banners: v }), "info")}
                <Row label={texts.islandBarNotificationsMutedApps} hint={texts.islandBarNotificationsMutedAppsHint} icon={icon("hide")} stacked>
                    <input className="text-input" aria-label={texts.islandBarNotificationsMutedApps}
                        value={s.notifications.muted_apps.join(", ")}
                        onChange={(e) => section("notifications", {
                            muted_apps: e.target.value.split(",").map((x) => x.trim()).filter(Boolean),
                        })} />
                </Row>
            </Card>

            <Card title={texts.islandBarCardData}>
                <Row label={texts.islandBarOpenData} hint={texts.islandBarOpenDataHint} icon={icon("folder")}>
                    <button type="button" className="push" onClick={() => { void invoke("open_island_data"); }}>
                        {texts.islandBarOpenData}
                    </button>
                </Row>
            </Card>
        </>
    );
}
