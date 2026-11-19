figma.showUI(__html__, { width: 240, height: 160, title: "Rectangles" });

(async () => {
  const last = await figma.clientStorage.getAsync("count");
  figma.ui.postMessage({ type: "init", count: last ?? 5 });
})();

figma.ui.onmessage = async (msg) => {
  if (msg.type === "create") {
    const nodes = [];
    for (let i = 0; i < msg.count; i++) {
      const rect = figma.createRectangle();
      rect.x = i * 150;
      rect.fills = [{ type: "SOLID", color: { r: 1, g: 0.5, b: 0 } }];
      figma.currentPage.appendChild(rect);
      nodes.push(rect);
    }
    figma.currentPage.selection = nodes;
    figma.viewport.scrollAndZoomIntoView(nodes);
    await figma.clientStorage.setAsync("count", msg.count);
    figma.ui.postMessage({ type: "created", ids: nodes.map((node) => node.id) });
  } else if (msg.type === "cancel") {
    figma.closePlugin();
  }
};
