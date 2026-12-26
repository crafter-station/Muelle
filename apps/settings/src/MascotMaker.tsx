import { useEffect, useRef, useState } from "react";
import {
  cancelMascot, createMascot, mascotInstructions, mascotMakers, openMascotGallery, publishedMascot, publishMascot,
  readMascot, unpublishMascot, type MadeMascot, type MascotPlace, type MascotDesign, type MascotMaker as Maker, type MascotProblem,
} from "./config";
import { Segmented } from "./controls";
import type { Texts } from "./i18n";
import { MascotPreview } from "./MascotPreview";

const NAMES: Record<Maker, string> = { claude: "Claude Code", codex: "Codex" };

/** The user describes a mascot and an AI of theirs draws it: at once with the
 *  ones on this PC, by copying and pasting with any other. Nothing changes on
 *  the Dock until they choose to use it. */
export function MascotMaker({ t, saved, link, enabled, onUse }: {
  t: Texts;
  saved: MascotDesign | null;
  /** A mascot of the gallery to show, chosen on the site. */
  link: string | null;
  enabled: boolean;
  onUse: (made: MadeMascot) => void;
}) {
  const [makers, setMakers] = useState<Maker[] | null>(null);
  const [maker, setMaker] = useState<Maker>("claude");
  const [description, setDescription] = useState("");
  const [version, setVersion] = useState(1);
  const [working, setWorking] = useState(false);
  const [problem, setProblem] = useState<MascotProblem | "">("");
  const [draft, setDraft] = useState<MadeMascot | null>(null);
  const [pasted, setPasted] = useState("");
  const [copied, setCopied] = useState<"" | "instructions" | "mascot">("");
  const [place, setPlace] = useState<MascotPlace | null>(null);
  const [sending, setSending] = useState(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    mascotMakers().then((found) => {
      if (!mounted.current) return;
      setMakers(found);
      if (found.length) setMaker(found[0]);
    }, () => { if (mounted.current) setMakers([]); });
    // Leaving the section stops what would be thrown away.
    return () => { mounted.current = false; void cancelMascot().catch(() => {}); };
  }, []);

  const wanted = description.trim();
  const show = async (made: Promise<MadeMascot>) => {
    setProblem("");
    try {
      const mascot = await made;
      if (!mounted.current) return false;
      setDraft(mascot);
      return true;
    } catch (error) {
      if (mounted.current) setProblem(typeof error === "string" ? error as MascotProblem : "failed");
      return false;
    }
  };
  useEffect(() => { if (link) void show(readMascot(link)); }, [link]);
  useEffect(() => {
    setPlace(null);
    if (!saved) return;
    let current = true;
    publishedMascot(saved).then((found) => { if (current) setPlace(found); }, () => {});
    return () => { current = false; };
  }, [saved]);
  const send = async (change: Promise<MascotPlace | void>) => {
    setProblem("");
    setSending(true);
    try {
      const next = await change;
      if (mounted.current) setPlace(next ?? null);
    } catch (error) {
      if (mounted.current) setProblem(typeof error === "string" ? error as MascotProblem : "gallery");
    }
    if (mounted.current) setSending(false);
  };
  const create = async (next: number) => {
    if (!wanted || working) return;
    setVersion(next);
    setWorking(true);
    await show(createMascot(maker, wanted, next));
    if (mounted.current) setWorking(false);
  };
  const paste = async () => { if (await show(readMascot(pasted))) setPasted(""); };
  const copy = async (what: "instructions" | "mascot") => {
    const text = what === "mascot" ? JSON.stringify(saved) : await mascotInstructions(wanted);
    await navigator.clipboard.writeText(text);
    if (mounted.current) setCopied(what);
  };
  const problems: Record<Exclude<MascotProblem, "cancelled">, string> = {
    signin: t.mascotMakeSignIn, limit: t.mascotMakeLimit, failed: t.mascotMakeFailed, drawing: t.mascotMakeDrawing,
    gallery: t.mascotGalleryFailed, missing: t.mascotGalleryMissing, refused: t.mascotGalleryRefused, busy: t.mascotGalleryBusy,
  };

  const placed = place?.status ? { pending: t.mascotReviewing, approved: t.mascotPublished, rejected: t.mascotRejected }[place.status] : "";

  return <div className="mascot-maker">
    <form className="mascot-maker" onSubmit={(event) => { event.preventDefault(); void create(1); }}>
      <input className="text-input" type="text" dir="auto" maxLength={300} aria-label={t.mascotMake} placeholder={t.mascotMakePlaceholder}
        value={description} disabled={working} onChange={(event) => { setDescription(event.target.value); setCopied(""); }} />
      {makers?.length ? <div className="mascot-maker-row">
        {makers.length > 1 && !working ? <Segmented label={t.mascotMakeWith} value={maker}
          options={makers.map((value) => ({ value, label: NAMES[value] }))} onChange={setMaker} /> : null}
        {working
          ? <button type="button" className="push" onClick={() => void cancelMascot()}>{t.importSettingsCancel}</button>
          : <button type="submit" className="push push-primary" disabled={!wanted}>{t.mascotMakeCreate}</button>}
      </div> : null}
    </form>
    <p role="status">{working ? t.mascotMakeWorking
      : makers === null ? ""
      : makers.length ? t.mascotMakeHint.replace("{app}", NAMES[maker]) : t.mascotMakeNone}</p>
    {problem && problem !== "cancelled" ? <p role="alert">{problems[problem].replace("{app}", NAMES[maker])}</p> : null}
    {draft && !working ? <div className="mascot-maker-draft">
      <MascotPreview character="custom" art={draft.art} enabled={enabled} />
      <div>
        <strong dir="auto">{draft.design.name}</strong>
        <div className="mascot-maker-row">
          <button type="button" className="push push-primary" onClick={() => { onUse(draft); setDraft(null); }}>{t.mascotMakeUse}</button>
          {makers?.length && wanted ? <button type="button" className="push" onClick={() => void create(version + 1)}>{t.mascotMakeAnother}</button> : null}
        </div>
      </div>
    </div> : null}
    <div className="mascot-maker-row">
      {saved && !place ? <button type="button" className="push" disabled={sending || working} onClick={() => void send(publishMascot(saved))}>
        {t.mascotPublish.replace("{name}", saved.name)}</button> : null}
      {placed ? <span role="status">{placed.replace("{name}", saved?.name ?? "")}</span> : null}
      {place?.status === "approved" ? <button type="button" className="push" onClick={() => void openMascotGallery(place.id)}>{t.mascotPublishedView}</button> : null}
      {place?.mine && place.status !== "rejected" ? <button type="button" className="push" disabled={sending} onClick={() => void send(unpublishMascot(place.id))}>{t.mascotPublishedRemove}</button> : null}
      {place?.status === "approved" ? null : <button type="button" className="push" onClick={() => void openMascotGallery()}>{t.mascotGallery}</button>}
    </div>
    {saved && !place ? <p>{t.mascotPublishHint}</p> : null}
    {place?.status === "rejected" && place.feedback ? <p dir="auto">{place.feedback}</p> : null}
    <details open={makers?.length === 0 || undefined}>
      <summary>{t.mascotMakeOther}</summary>
      <div>
        <p>{t.mascotMakeOtherHint}</p>
        <div className="mascot-maker-row">
          <button type="button" className="push" disabled={!wanted} onClick={() => void copy("instructions")}>
            {copied === "instructions" ? t.mascotMakeCopied : t.mascotMakeCopy}</button>
          {saved ? <button type="button" className="push" onClick={() => void copy("mascot")}>
            {copied === "mascot" ? t.mascotMakeCopied : t.mascotMakeShare}</button> : null}
        </div>
        <textarea className="text-input" rows={3} dir="ltr" spellCheck={false} aria-label={t.mascotMakePaste} placeholder={t.mascotMakePaste}
          value={pasted} onChange={(event) => setPasted(event.target.value)} />
        <button type="button" className="push" disabled={!pasted.trim() || working} onClick={() => void paste()}>{t.mascotMakeShow}</button>
      </div>
    </details>
  </div>;
}
