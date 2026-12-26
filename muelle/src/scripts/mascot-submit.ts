import { checkDesign, readDesign, tidyName, type Design } from "@/lib/mascot.js";
import { keepSent, Refusal, sentFromHere, tell } from "./mascot-api";
import type { Actor, createTheatre } from "./mascot-stage";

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
  const text = part<HTMLTextAreaElement>("answer");
  const wrong = part<HTMLElement>("wrong");
  const stage = part<HTMLCanvasElement>("submit-stage");
  const empty = part<HTMLElement>("submit-empty");
  const name = part<HTMLInputElement>("submit-name");
  const author = part<HTMLInputElement>("submit-author");
  const send = part<HTMLButtonElement>("send");
  const result = part<HTMLElement>("result");
  let design: Design | null = null;
  let actor: Actor | null = null;

  const say = (message: string) => {
    result.textContent = message;
    result.hidden = !message;
  };
  const check = () => {
    const read = text.value.trim() ? readDesign(text.value) : { problem: "" };
    design = read.design ?? null;
    wrong.textContent = read.problem
      ? `${read.problem} Tell your AI and paste the new answer.`
      : "";
    wrong.hidden = !read.problem;
    empty.hidden = design !== null;
    stage.hidden = design === null;
    send.disabled = design === null;
    say("");
    if (design) {
      name.value = design.name;
      actor = theatre.enter(stage, design);
      actor.greet();
    } else theatre.leave(stage);
  };

  copy.addEventListener("click", async () => {
    // Asked for only here: most visitors never need it.
    const { default: prompt } = await import("@/lib/mascot-prompt.md?raw");
    const whole = `${prompt.trim()}\n\nThe mascot wanted: ${wanted.value.trim() || wanted.placeholder}`;
    const label = copy.textContent;
    try {
      await navigator.clipboard.writeText(whole);
      copy.textContent = "Copied";
    } catch {
      copy.textContent = "Your browser did not allow it";
    }
    setTimeout(() => (copy.textContent = label), 2000);
  });
  text.addEventListener("input", check);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const final = design && checkDesign({ ...design, name: tidyName(name.value) || design.name });
    if (!final) return;
    send.disabled = true;
    say("Sending…");
    try {
      const sent = await tell({ action: "publish", design: final, author: author.value });
      if (sent.key) {
        const kept = keepSent([...sentFromHere(), { id: sent.id, key: sent.key, design: final }]);
        form.reset();
        check();
        say(
          kept
            ? `${final.name} is waiting for review. Follow it under “Your submissions”, in this browser.`
            : `${final.name} is waiting for review. Your browser keeps no data, so it cannot be followed from here.`,
        );
        onSent();
      } else {
        say(
          sent.status === "approved"
            ? "This drawing is already in the gallery."
            : "This drawing is already waiting for review.",
        );
        send.disabled = false;
      }
    } catch (error) {
      say(
        (error instanceof Refusal && REFUSALS[error.message]) ||
          "It was not sent. Try again in a moment.",
      );
      send.disabled = false;
    }
  });

  return (again?: Design) => {
    if (again) {
      text.value = JSON.stringify(again);
      check();
    }
    dialog.showModal();
  };
}
