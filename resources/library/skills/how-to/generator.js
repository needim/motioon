// The how-to skill's mechanical part: a numbered card for each step, the number in the same
// corner of every scene, and the recap card listing the steps at the end. The footage of each
// step goes under its card; the generator only lays out the words, in the brand's type and
// colors, so it is run again when the steps change.
//
// params: steps (the steps, in order; required), intro (the intro's line: what the viewer
// will be able to do; none if left out), intro_seconds (default 2.5), seconds (each step's
// length, default 3), recap (the recap card's length, default 3.5), start (where the video's
// part starts, default 0), id (the layers' id prefix, default "howto").
const steps = (params.steps || []).map(String).filter(s => s.trim());
if (!steps.length) throw new Error("params.steps: give the steps, in order (e.g. [\"Open Settings\", \"Turn on sync\"])");
const id = params.id || "howto";
if (!/^[a-zA-Z0-9_-]{1,40}$/.test(id)) throw new Error("params.id must be letters, digits, dashes or underscores");
const each = Number(params.seconds ?? 3), recapFor = Number(params.recap ?? 3.5), from = Number(params.start ?? 0);
if (!(each >= 1 && each <= 20) || !(recapFor >= 1 && recapFor <= 20) || !(from >= 0)) throw new Error("params.seconds and params.recap must be 1–20 seconds, params.start not negative");
const intro = String(params.intro ?? "").trim(), introFor = Number(params.intro_seconds ?? 2.5);
if (intro && !(introFor >= 1 && introFor <= 10)) throw new Error("params.intro_seconds must be 1–10 seconds");
const f = project.formats[0];
const unit = Math.min(f.width, f.height);
const s = v => v.toFixed(3).replace(/\.?0+$/, "") + "s";
const brand = (role, fallback) => (project.brand.fonts || []).some(b => b.id === role) ? {brand: role} : fallback;
const color = (role, fallback) => (project.brand.colors || []).some(c => c.id === role) ? {var: "brand." + role} : fallback;
const ink = color("text", "#ffffff"), accent = color("primary", "#58a6ff");
const paint = c => [{type: "solid", color: c}];
const fadeIn = at => ({keyframes: [{t: s(at), v: 0, ease: "easeOutCubic"}, {t: s(at + 0.3), v: 1}]});
const layers = [];
const first = from + (intro ? introFor : 0);
if (intro) {
  layers.push({
    id: `${id}-intro`, name: "Intro", kind: "text", text: intro, align: "center",
    start: s(from), duration: s(introFor), size: unit * 0.08, fills: paint(ink), font: brand("heading", undefined),
    max_width: f.width * 0.8, layout: {h: "center", v: "center", area: "safe"}, opacity: fadeIn(0),
  });
}
steps.forEach((step, i) => {
  const start = first + i * each;
  layers.push({
    id: `${id}-number-${i + 1}`, name: `Step ${i + 1} number`, kind: "text", text: String(i + 1),
    start: s(start), duration: s(each), size: unit * 0.12, fills: paint(accent), font: brand("heading", undefined),
    // Pinned by its top left corner to the safe area's (layout positions the anchor).
    layout: {h: "left", v: "top", area: "safe"}, transform: {anchor: [0, 0]}, opacity: fadeIn(0),
  });
  layers.push({
    id: `${id}-step-${i + 1}`, name: `Step ${i + 1}`, kind: "text", text: step, align: "center",
    start: s(start), duration: s(each), size: unit * 0.06, fills: paint(ink), font: brand("body", undefined),
    max_width: f.width * 0.8, layout: {h: "center", v: "bottom", area: "safe"}, transform: {anchor: [0.5, 1]}, opacity: fadeIn(0.1),
  });
});
const recapAt = first + steps.length * each;
layers.push({
  id: `${id}-recap`, name: "Recap", kind: "text", align: "left",
  text: steps.map((step, i) => `${i + 1}. ${step}`).join("\n"),
  start: s(recapAt), duration: s(recapFor), size: unit * 0.05, fills: paint(ink), font: brand("body", undefined),
  max_width: f.width * 0.8, layout: {h: "center", v: "center", area: "safe"}, opacity: fadeIn(0),
});
// The video is at least as long as the cards: the main composition grows to their end.
const main = project.compositions.find(c => c.id === project.main);
const end = recapAt + recapFor;
const out = [...layers];
if (main && main.duration < end) out.push({op: "set_comp_value", comp: main.id, path: "duration", value: s(end)});
return out;
