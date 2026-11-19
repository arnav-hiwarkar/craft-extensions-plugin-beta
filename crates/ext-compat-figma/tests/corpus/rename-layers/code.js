if (figma.command === "number") {
  const selection = figma.currentPage.selection;
  if (selection.length === 0) {
    figma.closePlugin("Select at least one layer");
  } else {
    selection.forEach((node, i) => {
      node.name = `Layer ${i + 1}`;
    });
    figma.closePlugin(`Renamed ${selection.length} layers`);
  }
} else if (figma.command === "lowercase") {
  const nodes = figma.currentPage.findAll((node) => node.name !== node.name.toLowerCase());
  for (const node of nodes) {
    node.name = node.name.toLowerCase();
  }
  figma.notify(`Lowercased ${nodes.length} layers`);
  figma.closePlugin();
}
