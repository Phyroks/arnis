// The plan as a map: railgen's preview drawn on a canvas. The terrain in coarse pixels (the look of the app),
// the tracks by kind over it, bridges and tunnels, stations with their names. The wheel zooms, dragging moves.

const LINE_STYLES = {
  station: { color: "#c9c9d1", width: 1, outline: 0 },
  branch: { color: "#ffb03a", width: 1.6, outline: 1 },
  main: { color: "#f2f2f3", width: 2.2, outline: 1.5 },
  fast: { color: "#e0262b", width: 3.2, outline: 2 },
};
const ORDER = ["station", "branch", "main", "fast"];

/** The terrain as an image of one pixel per sample, shaded from the north-west. */
function terrainImage(t, seaLevel) {
  const canvas = document.createElement("canvas");
  canvas.width = t.width;
  canvas.height = t.depth;
  const ctx = canvas.getContext("2d");
  const img = ctx.createImageData(t.width, t.depth);
  const at = (i, j) => t.ground[Math.min(t.depth - 1, Math.max(0, j)) * t.width + Math.min(t.width - 1, Math.max(0, i))];
  for (let j = 0; j < t.depth; j++) {
    for (let i = 0; i < t.width; i++) {
      const k = j * t.width + i;
      const h = t.ground[k] - seaLevel;
      let c;
      if (t.water[k]) {
        const deep = Math.min(1, Math.max(0, -h / 24));
        c = [40 - 18 * deep, 74 - 30 * deep, 128 - 40 * deep];
      } else if (h < 6) c = [86, 124, 64];
      else if (h < 30) c = [98, 132, 66];
      else if (h < 70) c = [116, 128, 70];
      else if (h < 130) c = [122, 104, 78];
      else if (h < 220) c = [128, 128, 134];
      else c = [226, 228, 236];
      // Hillshade: brighter on slopes facing the north-west light, darker away from it.
      const slope = (at(i - 1, j - 1) - at(i + 1, j + 1)) / (2 * t.step);
      const shade = t.water[k] ? 1 : Math.min(1.35, Math.max(0.6, 1 + slope * 1.6));
      // The whole map a little dark, so the tracks stand out.
      img.data.set([c[0] * shade * 0.72, c[1] * shade * 0.72, c[2] * shade * 0.72, 255], 4 * k);
    }
  }
  ctx.putImageData(img, 0, 0);
  return canvas;
}

class PlanMap {
  constructor(canvas, preview) {
    this.canvas = canvas;
    this.p = preview;
    this.terrain = terrainImage(preview.terrain, preview.sea_level);
    const [x0, z0, x1, z1] = preview.bounds;
    this.view = { cx: (x0 + x1) / 2, cz: (z0 + z1) / 2, scale: 0 };
    this.bind();
  }

  /** Blocks per screen pixel that fit the whole map. */
  fit() {
    const [x0, z0, x1, z1] = this.p.bounds;
    return Math.max((x1 - x0) / this.canvas.clientWidth, (z1 - z0) / this.canvas.clientHeight);
  }

  bind() {
    const c = this.canvas;
    c.addEventListener("wheel", (e) => {
      e.preventDefault();
      const rect = c.getBoundingClientRect();
      const [mx, mz] = this.toWorld(e.clientX - rect.left, e.clientY - rect.top);
      const factor = e.deltaY > 0 ? 1.25 : 0.8;
      this.view.scale = Math.min(this.fit(), Math.max(1, this.scale() * factor));
      // Zoom about the point under the pointer.
      const [nx, nz] = this.toWorld(e.clientX - rect.left, e.clientY - rect.top);
      this.view.cx += mx - nx;
      this.view.cz += mz - nz;
      this.draw();
    }, { passive: false });
    let drag = null;
    c.addEventListener("pointerdown", (e) => { drag = { x: e.clientX, y: e.clientY }; c.setPointerCapture(e.pointerId); });
    c.addEventListener("pointermove", (e) => {
      if (!drag) return;
      this.view.cx -= (e.clientX - drag.x) * this.scale();
      this.view.cz -= (e.clientY - drag.y) * this.scale();
      drag = { x: e.clientX, y: e.clientY };
      this.draw();
    });
    c.addEventListener("pointerup", () => { drag = null; });
    c.addEventListener("dblclick", () => { this.view = { ...this.view, scale: 0 }; const [x0, z0, x1, z1] = this.p.bounds; this.view.cx = (x0 + x1) / 2; this.view.cz = (z0 + z1) / 2; this.draw(); });
  }

  scale() {
    return this.view.scale || this.fit();
  }

  toScreen(x, z) {
    const s = this.scale();
    return [(x - this.view.cx) / s + this.canvas.clientWidth / 2, (z - this.view.cz) / s + this.canvas.clientHeight / 2];
  }

  toWorld(px, pz) {
    const s = this.scale();
    return [(px - this.canvas.clientWidth / 2) * s + this.view.cx, (pz - this.canvas.clientHeight / 2) * s + this.view.cz];
  }

  draw() {
    const c = this.canvas;
    const ratio = window.devicePixelRatio || 1;
    if (c.width !== Math.round(c.clientWidth * ratio) || c.height !== Math.round(c.clientHeight * ratio)) {
      c.width = Math.round(c.clientWidth * ratio);
      c.height = Math.round(c.clientHeight * ratio);
    }
    const ctx = c.getContext("2d");
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.fillStyle = "#0c0c0e";
    ctx.fillRect(0, 0, c.clientWidth, c.clientHeight);

    // Terrain: each sample a hard-edged pixel block.
    const t = this.p.terrain;
    const [tx, tz] = this.toScreen(t.min_x - t.step / 2, t.min_z - t.step / 2);
    const size = t.step / this.scale();
    ctx.imageSmoothingEnabled = false;
    ctx.drawImage(this.terrain, tx, tz, t.width * size, t.depth * size);

    // Tracks: the minor kinds first, each with a dark outline beneath.
    const byKind = Object.fromEntries(ORDER.map((k) => [k, this.p.lines.filter((l) => l.kind === k)]));
    ctx.lineCap = "square";
    ctx.lineJoin = "miter";
    for (const kind of ORDER) {
      const style = LINE_STYLES[kind];
      for (const pass of style.outline ? ["outline", "line"] : ["line"]) {
        ctx.strokeStyle = pass === "outline" ? "#000" : style.color;
        ctx.lineWidth = style.width + (pass === "outline" ? 2 * style.outline : 0);
        ctx.beginPath();
        for (const line of byKind[kind]) {
          line.pts.forEach(([x, z], i) => {
            const [sx, sz] = this.toScreen(x, z);
            if (i === 0) ctx.moveTo(sx, sz); else ctx.lineTo(sx, sz);
          });
        }
        ctx.stroke();
      }
    }

    // Bridges as pale blue bars, tunnels as dark dashes, over their line.
    for (const s of this.p.structures) {
      const [ax, az] = this.toScreen(...s.from);
      const [bx, bz] = this.toScreen(...s.to);
      ctx.setLineDash(s.kind === "tunnel" ? [4, 3] : []);
      ctx.strokeStyle = s.kind === "tunnel" ? "#1a1a1e" : "#9fd3ff";
      ctx.lineWidth = s.kind === "tunnel" ? 3 : 2.5;
      ctx.beginPath();
      ctx.moveTo(ax, az);
      ctx.lineTo(bx, bz);
      ctx.stroke();
    }
    ctx.setLineDash([]);

    // Stations: a red block each; their names where they find room.
    const taken = [];
    ctx.font = "10px Silkscreen, monospace";
    ctx.textBaseline = "middle";
    for (const st of this.p.stations) {
      const [sx, sz] = this.toScreen(st.x, st.z);
      ctx.fillStyle = "#000";
      ctx.fillRect(Math.round(sx) - 5, Math.round(sz) - 5, 10, 10);
      ctx.fillStyle = "#e0262b";
      ctx.fillRect(Math.round(sx) - 3, Math.round(sz) - 3, 6, 6);
    }
    for (const st of this.p.stations) {
      const [sx, sz] = this.toScreen(st.x, st.z);
      const label = st.name.toUpperCase();
      const w = ctx.measureText(label).width + 8;
      const box = [sx + 8, sz - 8, w, 16];
      if (box[0] + w > c.clientWidth || taken.some((b) => box[0] < b[0] + b[2] && b[0] < box[0] + box[2] && box[1] < b[1] + b[3] && b[1] < box[1] + box[3])) continue;
      taken.push(box);
      ctx.fillStyle = "rgba(12, 12, 14, .82)";
      ctx.fillRect(...box);
      ctx.fillStyle = "#f2f2f3";
      ctx.fillText(label, box[0] + 4, sz);
    }
  }
}

window.PlanMap = PlanMap;
