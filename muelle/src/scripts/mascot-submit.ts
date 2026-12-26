import { checkDesign, readDesign, tidyName, type Design } from "@/lib/mascot.js";
import { keepSent, Refusal, sentFromHere, tell } from "./mascot-api";
import { copyFrom, rest, tellOn } from "./mascot-feedback";
import type { createTheatre } from "./mascot-stage";

const REFUSALS: Record<string, string> = {
  refused: "This same drawing was already turned down. Change it and send it again.",
  busy: "That is enough for today. Try again tomorrow.",
  drawing: "The drawing breaks one of the rules. Ask your AI to check it again.",
};

/** The form that sends a mascot made with any AI, without installing anything. */
export function initSubmit(theatre: ReturnType<typeof createTheatre>, onSent: () => void) {
  const dialog = document.querySelector<HTMLDialogElement>("[data-submit-dialog]");
  if (!dialog) return null;
  const part = <T extends Element>(name: string) => dialog.querySelector<T>(`[data-${name}]`) as T;
  const form = part<HTMLFormElement>("submit-form");
  const wanted = part<HTMLInputElement>("wanted");
  const copy = part<HTMLButtonElement>("copy-prompt");
  const next = part<HTMLElement>("next");
  const byHand = part<HTMLTextAreaElement>("by-hand");
  const text = part<HTMLTextAreaElement>("answer");
  const wrong = part<HTMLElement>("wrong");
  const problem = part<HTMLElement>("problem");
  const fix = part<HTMLButtonElement>("copy-fix");
  const right = part<HTMLElement>("right");
  const stage = part<HTMLCanvasElement>("submit-stage");
  const empty = part<HTMLElement>("submit-empty");
  const name = part<HTMLInputElement>("submit-name");
  const author = part<HTMLInputElement>("submit-author");
  const send = part<HTMLButtonElement>("send");
  const result = part<HTMLElement>("result");
  const done = part<HTMLElement>("done");
  const doneStage = part<HTMLCanvasElement>("done-stage");
  let design: Design | null = null;
  let prompt = "";

  /** Got before it is needed: a browser only lets a fresh press copy. */
  const getPrompt = async () => {
    prompt ||= (await import("@/lib/mascot-prompt.md?raw")).default.trim();
    return prompt;
  };
  const passed = (step: string, yes: boolean) =>
    part<HTMLElement>(`step-${step}`).toggleAttribute("data-passed", yes);
  const say = (message: string) => {
    result.textContent = message;
    result.hidden = !message;
  };
  const check = () => {
    const read = text.value.trim() ? readDesign(text.value) : null;
    design = read?.design ?? null;
    problem.textContent = read?.problem ?? "";
    wrong.hidden = !read?.problem;
    text.setAttribute("aria-invalid", String(Boolean(read?.problem)));
    rest(fix);
    right.hidden = design === null;
    right.textContent = read?.mended
      ? "Drawing ready. Your AI miscounted a few pixels and we put them right."
      : "Drawing ready.";
    empty.hidden = design !== null;
    stage.hidden = design === null;
    send.disabled = design === null;
    passed("paste", design !== null);
    say("");
    if (design) {
      name.value = design.name;
      theatre.enter(stage, design).greet();
    } else theatre.leave(stage);
    named();
  };
  const named = () => passed("name", design !== null && name.value.trim() !== "");
  const start = () => {
    form.reset();
    form.hidden = false;
    done.hidden = true;
    theatre.leave(doneStage);
    next.hidden = true;
    byHand.hidden = true;
    passed("describe", false);
    rest(copy);
    check();
  };

  copy.addEventListener("click", async () => {
    let whole = "";
    try {
      whole = `${await getPrompt()}\n\nThe mascot wanted: ${wanted.value.trim() || wanted.placeholder}`;
    } catch {
      tellOn(copy, "wrong", "Try again", 2500);
      return;
    }
    const copied = await copyFrom(copy, whole);
    next.hidden = false;
    part<HTMLElement>("next-text").textContent = copied
      ? "Prompt copied. Paste it in your AI chat and send it:"
      : "Your browser did not let us copy it. Copy the text below into your AI chat:";
    next.toggleAttribute("data-by-hand-only", !copied);
    byHand.hidden = copied;
    if (!copied) {
      byHand.value = whole;
      byHand.focus();
      byHand.select();
    }
    passed("describe", true);
  });
  wanted.addEventListener("input", () => {
    // What was copied is no longer what is written.
    next.hidden = true;
    byHand.hidden = true;
    passed("describe", false);
    rest(copy);
  });
  wanted.addEventListener("keydown", (event) => {
    if (event.key !== "Enter") return;
    event.preventDefault();
    copy.click();
  });
  fix.addEventListener("click", async () => {
    const message = `Your drawing has a mistake: ${problem.textContent} Fix it and answer with the whole JSON object again, nothing else.`;
    if (await copyFrom(fix, message)) return;
    problem.textContent = message;
  });
  text.addEventListener("input", check);
  name.addEventListener("input", named);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const final = design && checkDesign({ ...design, name: tidyName(name.value) || design.name });
    if (!final || send.disabled) return;
    send.disabled = true;
    tellOn(send, "busy", "Sending…");
    say("");
    try {
      const sent = await tell({ action: "publish", design: final, author: author.value });
      if (sent.key) {
        const kept = keepSent([...sentFromHere(), { id: sent.id, key: sent.key, design: final }]);
        part<HTMLElement>("done-title").textContent = `${final.name} is waiting for review`;
        part<HTMLElement>("done-text").textContent = kept
          ? "We look at every mascot before it appears. Follow yours under “Your submissions”, in this browser."
          : "We look at every mascot before it appears. Your browser keeps no data, so it cannot be followed from here.";
        form.hidden = true;
        done.hidden = false;
        theatre.leave(stage);
        theatre.enter(doneStage, final).greet();
        part<HTMLElement>("done-title").focus();
        onSent();
      } else {
        say(
          sent.status === "approved"
            ? "This drawing is already in the gallery."
            : "This drawing is already waiting for review.",
        );
      }
    } catch (error) {
      say(
        (error instanceof Refusal && REFUSALS[error.message]) ||
          "It was not sent. Your drawing is still here: try again in a moment.",
      );
    }
    rest(send);
    send.disabled = design === null;
  });
  part<HTMLButtonElement>("another").addEventListener("click", () => {
    start();
    wanted.focus();
  });

  return (again?: Design) => {
    if (again || !done.hidden) start();
    if (again) {
      text.value = JSON.stringify(again);
      check();
    }
    dialog.showModal();
    // Without it the copy button tries once more.
    void getPrompt().catch(() => {});
  };
}
