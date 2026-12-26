import type { Face } from "@/lib/mascot.js";
import { ACT_MS, drawAct, type Act } from "./mascot-acts";
import type { Mascot } from "./mascot-api";
import { sprite } from "./mascot-sprite";

/** The room each mascot needs, in its own pixels. */
const ROOM = 38;
const FRAME_MS = 1000 / 30;
/** In pixels of the art per second, and per second again. */
const PACE = 13;
const GRAVITY = 260;
const JUMP = 62;
/** Where their feet are, from the bottom: on the Dock's glass. */
const FLOOR = 9;
const HEART = [".#.#.", "#####", "#####", ".###.", "..#.."];
const MAILBOX = [
  "......kkkkkkkkkkkk......",
  "....kkrrrrrrrrrrrrkk....",
  "...krrllllllllrrrrrrk...",
  "..krrlrrrrrrrrrrrrrrdk..",
  "..krlrrrrrrrrrrrrrrrdk..",
  ".kkkkkkkkkkkkkkkkkkkkkk.",
  ".krrrrrrrrrrrrrrrrrrrdk.",
  ".kkkkkkkkkkkkkkkkkkkkkk.",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrkkkkkkkkkkkkkkrdk..",
  "..krrknnnnnnnnnnnnkrdk..",
  "..krrkkkkkkkkkkkkkkrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrwwwwwwwwwwwwwwrdk..",
  "..krrwgwwwwwwwwwwgwrdk..",
  "..krrwwgwwwwwwwwgwwrdk..",
  "..krrwwwggwwwwggwwwrdk..",
  "..krrwwwwwggggwwwwwrdk..",
  "..krrwwwwwwwwwwwwwwrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..krrrrrrrrrrrrrrrrrdk..",
  "..kdddddddddddddddddkk..",
  ".kkkkkkkkkkkkkkkkkkkkkk.",
  ".kddddddddddddddddddddk.",
  ".kddddddddddddddddddddk.",
  ".kkkkkkkkkkkkkkkkkkkkkk.",
];
const MAILBOX_COLORS: Record<string, string> = {
  k: "#4a1218",
  r: "#e0483e",
  l: "#ff8a78",
  d: "#b32f33",
  n: "#22090c",
  w: "#fbf3e2",
  g: "#c9a06a",
};

interface Pet {
  mascot: Mascot;
  /** Its middle, and how high its feet are. */
  x: number;
  y: number;
  fall: number;
  /** Where it lives, and where it is going from there. */
  home: number;
  goal: number;
  mood: Face;
  /** Until when it stays as it is. */
  until: number;
  heart: number;
  /** What it is in the middle of, and since when. */
  act: { what: Act; since: number } | null;
}

function paint(canvas: HTMLCanvasElement, rows: string[], colors: Record<string, string>) {
  const context = canvas.getContext("2d");
  rows.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      if (!context || !colors[cell]) return;
      context.fillStyle = colors[cell];
      context.fillRect(x, y, 1, 1);
    }),
  );
}

export interface Playground {
  fill(mascots: Mascot[]): void;
  pause(paused: boolean): void;
}

export function initPlayground(
  root: HTMLElement,
  /** Dropped by the mailbox, or whoever is about when it is pressed. */
  onPost: (mascot: Mascot) => void,
): Playground {
  const place = root.querySelector<HTMLElement>("[data-playground]") as HTMLElement;
  const find = <T extends HTMLElement>(name: string) =>
    place.querySelector<T>(`[data-${name}]`) as T;
  const canvas = find<HTMLCanvasElement>("play-stage");
  const context = canvas.getContext("2d");
  const name = find("play-name");
  const box = find<HTMLButtonElement>("mailbox");
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  let everyone: Mascot[] = [];
  let pets: Pet[] = [];
  let scale = 4;
  let held: { pet: Pet; fromX: number; fromY: number; moved: boolean; at: number } | null = null;
  let hovered: Pet | null = null;
  let paused = false;
  let seen = false;
  let frame = 0;
  let last = 0;

  const hour = new Date().getHours();
  const time = hour >= 7 && hour < 16 ? "morning" : hour >= 16 && hour < 20 ? "evening" : "night";
  find("sky").style.backgroundImage = `url(${place.dataset[time]})`;
  const mailbox = box.querySelector("canvas");
  if (mailbox) paint(mailbox, MAILBOX, MAILBOX_COLORS);

  /** The mailbox keeps the right end for itself. */
  const width = () => canvas.width - 34;
  const poseOf = (pet: Pet, step = false) => sprite(pet.mascot.design, pet.mood, step);

  /** Gives each its stretch of the Dock, in the order they stand. */
  const settle = () => {
    pets.sort((a, b) => a.x - b.x);
    const room = width() / Math.max(1, pets.length);
    pets.forEach((pet, index) => {
      pet.home = Math.round(room * (index + 0.5));
      pet.goal = pet.home;
    });
  };

  const draw = (now: number) => {
    if (!context) return;
    context.clearRect(0, 0, canvas.width, canvas.height);
    const floor = canvas.height - FLOOR;
    // Who is in the air passes in front.
    for (const pet of [...pets].sort((a, b) => a.y - b.y)) {
      const walking = pet.y === 0 && Math.abs(pet.goal - pet.x) > 1;
      const pose = poseOf(pet, (walking || held?.pet === pet) && Math.floor(now / 160) % 2 === 0);
      const left = Math.round(pet.x - pose.width / 2);
      const near = Math.max(4, 17 - Math.round(pet.y / 5));
      context.fillStyle = "rgb(8 10 14 / 0.34)";
      context.fillRect(Math.round(pet.x) - near / 2, floor, near, 1);
      context.fillRect(Math.round(pet.x) - near / 2 + 1, floor + 1, near - 2, 1);
      if (pet.act) {
        const { what, since } = pet.act;
        drawAct(context, pet.mascot.design, what, (now - since) / ACT_MS[what], left, floor);
        continue;
      }
      context.drawImage(pose, left, Math.round(floor - pet.y - pose.height));
      if (now < pet.heart) {
        const gone = 1 - (pet.heart - now) / 1400;
        context.globalAlpha = Math.min(1, (1 - gone) * 2);
        context.fillStyle = "#ff5b57";
        HEART.forEach((row, y) =>
          [...row].forEach((cell, x) => {
            if (cell === "#")
              context.fillRect(
                left + 21 + x,
                Math.round(floor - pet.y - pose.height - gone * 10 + y),
                1,
                1,
              );
          }),
        );
        context.globalAlpha = 1;
      }
    }
    const shown = held?.pet ?? hovered;
    name.hidden = !shown;
    if (shown) {
      name.textContent = shown.mascot.design.name;
      const top = floor - shown.y - poseOf(shown).height - 4;
      name.style.translate = `calc(${Math.round(shown.x * scale)}px - 50%) calc(${Math.round(top * scale)}px - 100%)`;
    }
  };

  const live = (pet: Pet, now: number, passed: number) => {
    if (held?.pet === pet) return;
    if (pet.y > 0 || pet.fall > 0) {
      pet.y += pet.fall * passed;
      pet.fall -= GRAVITY * passed;
      if (pet.y > 0) return;
      // A hard landing bounces once.
      pet.fall = pet.fall < -95 ? -pet.fall * 0.32 : 0;
      pet.y = 0;
      return;
    }
    const left = pet.goal - pet.x;
    if (Math.abs(left) > 1) {
      if (pet.mood === "sleep") pet.mood = "neutral";
      pet.x += Math.sign(left) * Math.min(Math.abs(left), PACE * passed);
      return;
    }
    if (now < pet.until) return;
    const chance = Math.random();
    pet.act = null;
    pet.mood = "neutral";
    pet.until = now + 1200 + Math.random() * 3200;
    if (chance < 0.45) {
      const spare = Math.max(0, width() / pets.length / 2 - 12);
      pet.goal = pet.home + Math.round((Math.random() * 2 - 1) * spare);
    } else if (chance < 0.6) {
      pet.mood = "happy";
      pet.fall = JUMP * 0.7;
    } else if (chance < 0.68) {
      pet.mood = "sleep";
      pet.until = now + 6000;
    } else if (chance < 0.84) {
      const what = chance < 0.76 ? "weights" : "style";
      pet.act = { what, since: now };
      pet.until = now + ACT_MS[what];
    }
  };

  const tick = (now: number) => {
    frame = requestAnimationFrame(tick);
    const passed = now - last;
    if (passed < FRAME_MS - 4) return;
    last = now;
    pets.forEach((pet) => live(pet, now, Math.min(passed, 60) / 1000));
    draw(now);
  };
  /** Runs only while it can be seen, or while someone has one in hand. */
  const wind = () => {
    const wanted =
      pets.length > 0 && seen && !document.hidden && (held !== null || (!paused && !still.matches));
    if (wanted && !frame) {
      last = performance.now();
      frame = requestAnimationFrame(tick);
    } else if (!wanted && frame) {
      cancelAnimationFrame(frame);
      frame = 0;
      // Nobody is left in the air.
      pets.forEach((pet) => {
        pet.y = pet.fall = 0;
        pet.act = null;
        pet.x = pet.goal;
      });
      draw(performance.now());
    }
  };

  const gather = () => {
    const most = Math.max(1, Math.floor(width() / ROOM));
    const kept = pets.slice(0, most);
    for (const mascot of everyone) {
      if (kept.length >= most) break;
      if (kept.some((pet) => pet.mascot.id === mascot.id)) continue;
      kept.push({
        mascot,
        x: width() * Math.random(),
        // They drop in one after the other.
        y: still.matches ? 0 : 60 + kept.length * 22,
        fall: 0,
        home: 0,
        goal: 0,
        mood: "happy",
        until: 0,
        heart: 0,
        act: null,
      });
    }
    pets = kept;
    settle();
    if (still.matches) pets.forEach((pet) => (pet.x = pet.home));
  };

  const measure = () => {
    scale = canvas.clientWidth < 640 ? 3 : 4;
    const [across, up] = [canvas.clientWidth, canvas.clientHeight].map((side) =>
      Math.max(1, Math.round(side / scale)),
    );
    if (across === canvas.width && up === canvas.height) return;
    const before = canvas.width;
    canvas.width = across;
    canvas.height = up;
    pets.forEach((pet) => (pet.x *= across / before));
    if (everyone.length) gather();
    draw(performance.now());
    wind();
  };
  new ResizeObserver(measure).observe(canvas);
  new IntersectionObserver(([entry]) => {
    seen = entry.isIntersecting;
    wind();
  }).observe(canvas);
  document.addEventListener("visibilitychange", wind);
  still.addEventListener("change", wind);

  const spot = (event: PointerEvent) => {
    const area = canvas.getBoundingClientRect();
    return {
      x: (event.clientX - area.left) / scale,
      y: (area.bottom - event.clientY) / scale - FLOOR,
    };
  };
  const petAt = (event: PointerEvent) => {
    const { x, y } = spot(event);
    return (
      pets.findLast(
        (pet) => Math.abs(pet.x - x) < 13 && y > pet.y - 3 && y < pet.y + poseOf(pet).height + 2,
      ) ?? null
    );
  };
  const greet = (pet: Pet, now: number) => {
    pet.act = null;
    pet.mood = "love";
    pet.heart = now + 1400;
    pet.until = now + 1500;
    pet.goal = pet.x;
    if (!still.matches && !paused) pet.fall = JUMP;
  };

  canvas.addEventListener("pointerdown", (event) => {
    const pet = petAt(event);
    if (!pet || event.button !== 0) return;
    // A finger may be about to scroll the page: see `touch-action`.
    canvas.setPointerCapture(event.pointerId);
    held = { pet, fromX: event.clientX, fromY: event.clientY, moved: false, at: pet.x };
    pet.act = null;
    pet.mood = "happy";
    canvas.dataset.holding = "";
    wind();
  });
  canvas.addEventListener("pointermove", (event) => {
    if (!held) {
      const over = petAt(event);
      if (over === hovered) return;
      hovered = over;
      canvas.toggleAttribute("data-over", over !== null);
      if (over && over.y === 0 && !over.act && over.mood !== "love") {
        over.mood = "happy";
        over.goal = over.x;
        over.until = performance.now() + 1600;
      }
      if (!frame) draw(performance.now());
      return;
    }
    if (Math.hypot(event.clientX - held.fromX, event.clientY - held.fromY) > 6) held.moved = true;
    if (!held.moved) return;
    const { pet } = held;
    const { x, y } = spot(event);
    pet.x = Math.min(canvas.width - 10, Math.max(12, x));
    pet.y = Math.max(0, Math.min(canvas.height - FLOOR - 16, y - poseOf(pet).height / 2));
    pet.fall = 0;
    box.toggleAttribute("data-open", pet.x > width() - 6);
  });
  const release = (event: PointerEvent) => {
    if (!held) return;
    const { pet, moved, at } = held;
    held = null;
    delete canvas.dataset.holding;
    const posted = event.type === "pointerup" && moved && pet.x > width() - 6;
    box.removeAttribute("data-open");
    pet.goal = pet.x;
    if (!moved) greet(pet, performance.now());
    if (posted) pet.x = at;
    if (moved) settle();
    if (posted) onPost(pet.mascot);
    wind();
    if (!frame) draw(performance.now());
  };
  canvas.addEventListener("pointerup", release);
  canvas.addEventListener("pointercancel", release);
  canvas.addEventListener("pointerleave", () => {
    hovered = null;
    canvas.removeAttribute("data-over");
    if (!frame) draw(performance.now());
  });
  box.addEventListener("click", () => {
    const one = pets[Math.floor(Math.random() * pets.length)];
    if (one) onPost(one.mascot);
  });

  measure();
  return {
    fill(mascots) {
      if (everyone.length || !mascots.length) return;
      // Not always the same ones: the Dock is smaller than the gallery.
      everyone = [...mascots].sort(() => Math.random() - 0.5);
      gather();
      draw(performance.now());
      wind();
    },
    pause(next) {
      paused = next;
      wind();
    },
  };
}
