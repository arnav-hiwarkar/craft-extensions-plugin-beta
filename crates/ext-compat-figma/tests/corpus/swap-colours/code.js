const RED = { r: 1, g: 0, b: 0 };
const BLUE = { r: 0, g: 0.4, b: 1 };
const same = (a, b) => Math.abs(a.r - b.r) < 0.01 && Math.abs(a.g - b.g) < 0.01 && Math.abs(a.b - b.b) < 0.01;

if (figma.command === "swap") {
  let swapped = 0;
  for (const node of figma.currentPage.findAll((n) => "fills" in n)) {
    if (node.fills === figma.mixed) continue;
    const fills = JSON.parse(JSON.stringify(node.fills));
    let changed = false;
    for (const paint of fills) {
      if (paint.type === "SOLID" && same(paint.color, RED)) {
        paint.color = BLUE;
        changed = true;
      }
    }
    if (changed) {
      node.fills = fills;
      swapped++;
    }
  }
  figma.closePlugin(`Swapped ${swapped} layers`);
} else if (figma.command === "make-style") {
  const [source] = figma.currentPage.selection;
  const style = figma.createPaintStyle();
  style.name = `Brand/${source.name}`;
  style.paints = source.fills;
  const others = figma.currentPage.findAll((n) => n !== source && n.type === "RECTANGLE");
  for (const other of others) {
    other.fillStyleId = style.id;
  }
  figma.closePlugin(`${style.name} applied to ${others.length} layers`);
}
