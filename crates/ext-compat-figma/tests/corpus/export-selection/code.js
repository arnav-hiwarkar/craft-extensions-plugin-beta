figma.showUI(__html__, { visible: false });

figma.ui.onmessage = (msg) => {
  if (msg.type === "saved") {
    figma.closePlugin(`Exported ${msg.count} files`);
  }
};

(async () => {
  const selection = figma.currentPage.selection;
  if (selection.length === 0) {
    figma.closePlugin("Select something to export");
    return;
  }
  const files = [];
  for (const node of selection) {
    const png = await node.exportAsync({ format: "PNG", constraint: { type: "SCALE", value: 2 } });
    const svg = await node.exportAsync({ format: "SVG_STRING" });
    files.push({ name: `${node.name}@2x.png`, bytes: Array.from(png) });
    files.push({ name: `${node.name}.svg`, text: svg });
  }
  figma.ui.postMessage({ type: "files", files });
})();
