// @ts-check
/**
 * The mascots users create, for the gallery and its API: what is accepted and
 * how it is drawn. A port of `crates/muelle-config/src/mascot_design.rs`; both
 * are tested against the same drawings, so change them together. Plain
 * JavaScript, because the browser, Vercel and Node load this same file.
 */

/**
 * @typedef {{ row: number, col: number, rows: string[] }} Piece
 * @typedef {{
 *   name: string, palette: Record<string, string>, body: string[],
 *   back: Piece[], front: Piece[], eyes: { row: number, col: number },
 *   mouth: { row: number, style: "cat" | "smile" | "none" },
 *   feet: [number, number], hand: string,
 * }} Design
 * @typedef {"neutral" | "happy" | "love" | "sad" | "sleep"} Face
 */

const HALF = 12;
const MIRROR = 23;
export const COLUMNS = 26;
const MAX_NAME = 24;
const MAX_PIECES = 6;
const MAX_COLORS = 16;

/** @type {Record<string, string>} */
const SHARED = {
  k: "#2b1412",
  e: "#2b1412",
  p: "#f48c8c",
  m: "#e2463c",
  b: "#46a0eb",
  w: "#ffffff",
};

/** @type {Face[]} */
export const FACES = ["neutral", "happy", "love", "sad", "sleep"];

/** Rows and columns from the eye's centre, mirrored onto the other.
 *  @type {Record<Face, [number, number][]>} */
const EYES = {
  neutral: [
    [0, 2],
    [1, 2],
    [2, 2],
  ],
  happy: [
    [1, 0],
    [0, 1],
    [0, 2],
    [1, 3],
  ],
  love: [
    [0, 1],
    [0, 2],
    [1, 3],
    [2, 1],
    [2, 2],
  ],
  sad: [
    [1, 0],
    [2, 1],
    [2, 2],
    [1, 3],
  ],
  sleep: [
    [1, 1],
    [1, 2],
    [1, 3],
  ],
};
const OPEN = ["eeee", "emme", ".ee."];

/** @param {unknown} value @returns {value is Record<string, unknown>} */
const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
/** @param {unknown} value @returns {value is number} */
const isPlace = (value) =>
  typeof value === "number" && Number.isInteger(value) && value >= 0 && value < 64;
/** @param {unknown} value @returns {value is string[]} */
const isRows = (value) =>
  Array.isArray(value) &&
  value.length <= 25 &&
  value.every((row) => typeof row === "string" && row.length <= COLUMNS);

/** Letters, numbers and simple signs: a name cannot carry a link or markup.
 *  @param {string} name */
export function tidyName(name) {
  const plain = name
    .normalize("NFC")
    .replace(/[^\p{L}\p{M}\p{N}\p{Extended_Pictographic} '’&!-]/gu, " ");
  return [...plain.replace(/\s+/g, " ").trim()].slice(0, MAX_NAME).join("").trim();
}

/**
 * The design with only the fields it needs, or `null` if it cannot be drawn.
 * @param {unknown} value
 * @returns {Design | null}
 */
export function checkDesign(value) {
  if (
    !isRecord(value) ||
    !isRecord(value.palette) ||
    !isRecord(value.eyes) ||
    !isRecord(value.mouth)
  )
    return null;
  const { name, body, back = [], front = [], eyes, mouth, feet, hand } = value;

  /** @type {Record<string, string>} */
  const palette = {};
  for (const key of Object.keys(value.palette).sort()) {
    const color = value.palette[key];
    if (key in SHARED) continue;
    if (!/^[A-Za-z0-9]$/.test(key) || typeof color !== "string" || !/^#[0-9a-f]{6}$/i.test(color))
      return null;
    palette[key] = color.toLowerCase();
  }
  const colors = Object.keys(palette).length;
  if (typeof name !== "string" || name.length > 200 || colors < 1 || colors > MAX_COLORS)
    return null;
  /** @param {string} key */
  const known = (key) => key in SHARED || Object.hasOwn(palette, key);
  /** @param {string} row */
  const drawable = (row) => [...row].every((key) => key === "." || known(key));

  if (
    !isRows(body) ||
    body.length < 14 ||
    !body.every((row) => row.length === HALF && row[0] === "." && drawable(row))
  )
    return null;
  /** @param {unknown} pieces @returns {Piece[] | null} */
  const checkPieces = (pieces) => {
    if (!Array.isArray(pieces) || pieces.length > MAX_PIECES) return null;
    const checked = [];
    for (const piece of pieces) {
      if (!isRecord(piece) || !isPlace(piece.row) || !isPlace(piece.col) || !isRows(piece.rows))
        return null;
      const { row, col, rows } = piece;
      if (row + rows.length > body.length) return null;
      if (!rows.every((line) => col + line.length <= COLUMNS && drawable(line))) return null;
      checked.push({ row, col, rows: [...rows] });
    }
    return checked;
  };
  const behind = checkPieces(back);
  const over = checkPieces(front);
  if (!behind || !over) return null;

  if (!isPlace(eyes.row) || !isPlace(eyes.col) || eyes.col < 6 || eyes.col > 8) return null;
  if (eyes.row < 2 || eyes.row + 5 > body.length) return null;
  if (!isPlace(mouth.row) || mouth.row <= eyes.row || mouth.row + 3 > body.length) return null;
  const { style } = mouth;
  if (style !== "cat" && style !== "smile" && style !== "none") return null;
  // Mirrored, a hole in the head or the belly would split it in two. Further
  // out than the face, gills or an arm may stand apart.
  const solid = body.slice(Math.max(eyes.row - 3, 0), Math.min(mouth.row + 3, body.length - 2));
  if (!solid.every((row) => /^\.*[^.]+$/.test(row.slice(HALF / 2)))) return null;
  if (!body.some((row) => /^\.{0,3}[^.]/.test(row))) return null;
  if (!Array.isArray(feet) || feet.length !== 2 || !isPlace(feet[0]) || !isPlace(feet[1]))
    return null;
  if (
    feet[0] >= HALF ||
    feet[1] >= HALF ||
    typeof hand !== "string" ||
    hand.length !== 1 ||
    !known(hand)
  )
    return null;

  return {
    name: tidyName(name) || "Mascot",
    palette,
    body: [...body],
    back: behind,
    front: over,
    eyes: { row: eyes.row, col: eyes.col },
    mouth: { row: mouth.row, style },
    feet: [feet[0], feet[1]],
    hand,
  };
}

/**
 * The design in an AI's answer, whatever surrounds it, or what to tell the AI.
 * @param {string} text
 * @returns {{ design: Design, problem?: undefined } | { design?: undefined, problem: string }}
 */
export function readDesign(text) {
  const from = text.indexOf("{");
  const to = text.lastIndexOf("}");
  if (from < 0 || to < from) return { problem: "There is no JSON object in the answer." };
  let value;
  try {
    value = JSON.parse(text.slice(from, to + 1));
  } catch {
    return { problem: "The JSON is cut or broken. Answer with the whole object." };
  }
  if (isRecord(value) && Array.isArray(value.body)) {
    const rows = value.body;
    const wrong = rows.findIndex((row) => typeof row !== "string" || row.length !== HALF);
    if (wrong >= 0)
      return {
        problem: `Body row ${wrong} has ${String(rows[wrong]).length} characters; every row needs ${HALF}.`,
      };
    if (rows.length < 14 || rows.length > 25)
      return { problem: `The body has ${rows.length} rows; it needs 14 to 25.` };
    // As the app does: the outline's column, and eyes within reach.
    value.body = rows.map((row) => `.${row.slice(1)}`);
    if (isRecord(value.eyes) && isPlace(value.eyes.col))
      value.eyes.col = Math.min(Math.max(value.eyes.col, 6), 8);
  }
  const design = checkDesign(value);
  return design
    ? { design }
    : {
        problem:
          "The drawing breaks one of the rules. Check it again and answer with the whole JSON.",
      };
}

/** A dark cell on every free side of what is drawn. @param {string[][]} grid */
function outline(grid) {
  const drawn = grid.map((row) => row.map((cell) => cell !== "."));
  grid.forEach((row, y) =>
    row.forEach((_, x) => {
      if (
        !drawn[y][x] &&
        (drawn[y + 1]?.[x] || drawn[y][x + 1] || drawn[y - 1]?.[x] || drawn[y][x - 1])
      )
        row[x] = "k";
    }),
  );
}

/**
 * The mascot with `face`, standing or mid-step, cell by cell.
 * @param {Design} design @param {Face} face @param {boolean} step
 */
export function drawGrid(design, face, step) {
  const height = design.body.length + 2;
  const blank = () => Array.from({ length: height }, () => Array(COLUMNS).fill("."));
  /** @param {string[][]} grid @param {number} row @param {number} column @param {string} cell */
  const put = (grid, row, column, cell) => {
    if (grid[row]?.[column] !== undefined) grid[row][column] = cell;
  };
  /** @param {string[][]} grid @param {Piece} piece */
  const stamp = (grid, piece) =>
    piece.rows.forEach((row, y) =>
      [...row].forEach((cell, x) => {
        if (cell !== ".") put(grid, piece.row + 1 + y, piece.col + x, cell);
      }),
    );

  const grid = blank();
  design.body.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      if (cell === ".") return;
      put(grid, y + 1, x, cell);
      put(grid, y + 1, MIRROR - x, cell);
    }),
  );
  const behind = blank();
  design.back.forEach((piece) => stamp(behind, piece));
  // Each with its own outline, so a tail stands out from the body.
  outline(grid);
  outline(behind);
  grid.forEach((row, y) =>
    row.forEach((cell, x) => {
      if (cell === ".") row[x] = behind[y][x];
    }),
  );
  design.front.forEach((piece) => stamp(grid, piece));

  if (step) {
    const from = Math.max(Math.min(...design.feet) - 1, 0);
    for (let x = from; x <= Math.max(...design.feet) + 1; x += 1) {
      if (grid[height - 1][x] === ".") continue;
      grid[height - 2][x] = "k";
      grid[height - 1][x] = ".";
    }
  }

  const top = design.eyes.row;
  const left = design.eyes.col - 2;
  for (const [y, x] of EYES[face]) {
    put(grid, top + y, left + x, "e");
    put(grid, top + y, MIRROR - left - x, "e");
  }
  for (const x of [0, 1]) {
    put(grid, top + 3, left + x, "p");
    put(grid, top + 3, MIRROR - left - x, "p");
  }
  /** @type {[number, string[]]} */
  let mouth = [0, []];
  if (design.mouth.style !== "none") {
    if (face === "happy" || face === "love") mouth = [10, OPEN];
    else if (face === "sad") mouth = [10, [".ee.", "e..e"]];
    else if (face === "sleep") mouth = [10, [".ee.", "eppe", ".ee."]];
    else mouth = design.mouth.style === "cat" ? [9, ["e.ee.e", ".e..e."]] : [10, ["e..e", ".ee."]];
  }
  mouth[1].forEach((line, y) =>
    [...line].forEach((cell, x) => {
      if (cell !== ".") put(grid, design.mouth.row + 1 + y, mouth[0] + x, cell);
    }),
  );
  if (face === "sad") for (const y of [3, 4]) put(grid, top + y, MIRROR - left - 1, "b");
  return grid;
}

/** @param {Design} design @param {string} cell */
export const cellColor = (design, cell) => SHARED[cell] ?? design.palette[cell];
