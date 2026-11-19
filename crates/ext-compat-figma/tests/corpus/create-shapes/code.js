const frame = figma.createFrame();
frame.name = "Shapes";
frame.resize(400, 200);
frame.x = 50;
frame.y = 60;

const colors = [
  { r: 1, g: 0, b: 0 },
  { r: 0, g: 1, b: 0 },
  { r: 0, g: 0, b: 1 },
];
const boxes = [];
for (let i = 0; i < colors.length; i++) {
  const rect = figma.createRectangle();
  rect.name = `Box ${i + 1}`;
  rect.x = i * 120 + 10;
  rect.y = 20;
  rect.resize(100, 100);
  rect.cornerRadius = 8;
  rect.fills = [{ type: "SOLID", color: colors[i] }];
  frame.appendChild(rect);
  boxes.push(rect);
}

const dot = figma.createEllipse();
dot.resize(20, 20);
dot.x = 370;
dot.y = 10;
frame.appendChild(dot);

async function addLabel() {
  await figma.loadFontAsync({ family: "Inter", style: "Bold" });
  const label = figma.createText();
  label.fontName = { family: "Inter", style: "Bold" };
  label.characters = "Shapes";
  label.fontSize = 24;
  label.x = 10;
  label.y = 140;
  frame.appendChild(label);
  figma.currentPage.selection = [frame];
  figma.viewport.scrollAndZoomIntoView([frame]);
  figma.closePlugin(`Created ${boxes.length + 2} layers in ${frame.name}`);
}

addLabel();
