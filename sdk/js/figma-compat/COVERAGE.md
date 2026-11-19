# figma.* coverage in FigCraft

Generated from `figma.js` by `the_checked_in_coverage_table_matches_the_shim` in `crates/ext-compat-figma/tests/corpus.rs`; run it with `FIGMA_COVERAGE=write` to rewrite this file.

107 covered, 91 unsupported. An unsupported call throws `FigmaUnsupportedError` naming the call; it never returns `undefined`.

| API | Status | Kind |
|---|---|---|
| `figma.apiVersion` | covered | read-only property |
| `figma.editorType` | covered | read-only property |
| `figma.mode` | covered | read-only property |
| `figma.pluginId` | covered | read-only property |
| `figma.command` | covered | read-only property |
| `figma.mixed` | covered | read-only property |
| `figma.root` | covered | read-only property |
| `figma.currentPage` | covered | property |
| `figma.setCurrentPageAsync` | covered | method |
| `figma.loadAllPagesAsync` | covered | method |
| `figma.getNodeById` | covered | method |
| `figma.getNodeByIdAsync` | covered | method |
| `figma.createRectangle` | covered | method |
| `figma.createEllipse` | covered | method |
| `figma.createPolygon` | covered | method |
| `figma.createStar` | covered | method |
| `figma.createLine` | covered | method |
| `figma.createFrame` | covered | method |
| `figma.createComponent` | covered | method |
| `figma.createSection` | covered | method |
| `figma.createText` | covered | method |
| `figma.createPage` | covered | method |
| `figma.group` | covered | method |
| `figma.notify` | covered | method |
| `figma.closePlugin` | covered | method |
| `figma.showUI` | covered | method |
| `figma.ui` | covered | read-only property |
| `figma.viewport` | covered | read-only property |
| `figma.clientStorage` | covered | read-only property |
| `figma.util` | covered | read-only property |
| `figma.on` | covered | method |
| `figma.once` | covered | method |
| `figma.off` | covered | method |
| `figma.loadFontAsync` | covered | method |
| `figma.getLocalPaintStyles` | covered | method |
| `figma.getLocalPaintStylesAsync` | covered | method |
| `figma.getStyleById` | covered | method |
| `figma.getStyleByIdAsync` | covered | method |
| `figma.createPaintStyle` | covered | method |
| `figma.base64Encode` | covered | method |
| `figma.base64Decode` | covered | method |
| `figma.activeUsers` | unsupported | named FigmaUnsupportedError |
| `figma.base64ToImage` | unsupported | named FigmaUnsupportedError |
| `figma.codegen` | unsupported | named FigmaUnsupportedError |
| `figma.combineAsVariants` | unsupported | named FigmaUnsupportedError |
| `figma.createBooleanOperation` | unsupported | named FigmaUnsupportedError |
| `figma.createCodeBlock` | unsupported | named FigmaUnsupportedError |
| `figma.createComponentFromNode` | unsupported | named FigmaUnsupportedError |
| `figma.createConnector` | unsupported | named FigmaUnsupportedError |
| `figma.createEffectStyle` | unsupported | named FigmaUnsupportedError |
| `figma.createGridStyle` | unsupported | named FigmaUnsupportedError |
| `figma.createImage` | unsupported | named FigmaUnsupportedError |
| `figma.createImageAsync` | unsupported | named FigmaUnsupportedError |
| `figma.createLinkPreviewAsync` | unsupported | named FigmaUnsupportedError |
| `figma.createNodeFromJSXAsync` | unsupported | named FigmaUnsupportedError |
| `figma.createNodeFromSvg` | unsupported | named FigmaUnsupportedError |
| `figma.createShapeWithText` | unsupported | named FigmaUnsupportedError |
| `figma.createSlice` | unsupported | named FigmaUnsupportedError |
| `figma.createSticky` | unsupported | named FigmaUnsupportedError |
| `figma.createTable` | unsupported | named FigmaUnsupportedError |
| `figma.createTextStyle` | unsupported | named FigmaUnsupportedError |
| `figma.createVector` | unsupported | named FigmaUnsupportedError |
| `figma.createVideoAsync` | unsupported | named FigmaUnsupportedError |
| `figma.currentUser` | unsupported | named FigmaUnsupportedError |
| `figma.exclude` | unsupported | named FigmaUnsupportedError |
| `figma.fileKey` | unsupported | named FigmaUnsupportedError |
| `figma.flatten` | unsupported | named FigmaUnsupportedError |
| `figma.getFileThumbnailNode` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalEffectStyles` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalEffectStylesAsync` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalGridStyles` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalGridStylesAsync` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalTextStyles` | unsupported | named FigmaUnsupportedError |
| `figma.getLocalTextStylesAsync` | unsupported | named FigmaUnsupportedError |
| `figma.getSelectionColors` | unsupported | named FigmaUnsupportedError |
| `figma.hasMissingFont` | unsupported | named FigmaUnsupportedError |
| `figma.importComponentByKeyAsync` | unsupported | named FigmaUnsupportedError |
| `figma.importComponentSetByKeyAsync` | unsupported | named FigmaUnsupportedError |
| `figma.importStyleByKeyAsync` | unsupported | named FigmaUnsupportedError |
| `figma.intersect` | unsupported | named FigmaUnsupportedError |
| `figma.listAvailableFontsAsync` | unsupported | named FigmaUnsupportedError |
| `figma.openExternal` | unsupported | named FigmaUnsupportedError |
| `figma.parameters` | unsupported | named FigmaUnsupportedError |
| `figma.payments` | unsupported | named FigmaUnsupportedError |
| `figma.saveVersionHistoryAsync` | unsupported | named FigmaUnsupportedError |
| `figma.setFileThumbnailNodeAsync` | unsupported | named FigmaUnsupportedError |
| `figma.skipInvisibleInstanceChildren` | unsupported | named FigmaUnsupportedError |
| `figma.subtract` | unsupported | named FigmaUnsupportedError |
| `figma.teamLibrary` | unsupported | named FigmaUnsupportedError |
| `figma.textreview` | unsupported | named FigmaUnsupportedError |
| `figma.timer` | unsupported | named FigmaUnsupportedError |
| `figma.ungroup` | unsupported | named FigmaUnsupportedError |
| `figma.union` | unsupported | named FigmaUnsupportedError |
| `figma.variables` | unsupported | named FigmaUnsupportedError |
| `figma.ui.postMessage` | covered | method |
| `figma.ui.onmessage` | covered | property |
| `figma.ui.on` | covered | method |
| `figma.ui.once` | covered | method |
| `figma.ui.off` | covered | method |
| `figma.ui.show` | covered | method |
| `figma.ui.hide` | covered | method |
| `figma.ui.resize` | covered | method |
| `figma.ui.close` | covered | method |
| `figma.ui.getPosition` | unsupported | named FigmaUnsupportedError |
| `figma.ui.reposition` | unsupported | named FigmaUnsupportedError |
| `figma.viewport.center` | covered | property |
| `figma.viewport.zoom` | covered | property |
| `figma.viewport.bounds` | covered | read-only property |
| `figma.viewport.scrollAndZoomIntoView` | covered | method |
| `figma.viewport.slidesView` | unsupported | named FigmaUnsupportedError |
| `figma.clientStorage.getAsync` | covered | method |
| `figma.clientStorage.setAsync` | covered | method |
| `figma.clientStorage.deleteAsync` | covered | method |
| `figma.clientStorage.keysAsync` | covered | method |
| `figma.util.rgb` | covered | method |
| `figma.util.rgba` | covered | method |
| `figma.util.solidPaint` | covered | method |
| `node.id` | covered | read-only property |
| `node.type` | covered | read-only property |
| `node.name` | covered | property |
| `node.parent` | covered | read-only property |
| `node.removed` | covered | read-only property |
| `node.toString` | covered | method |
| `node.remove` | covered | method |
| `node.children` | covered | read-only property |
| `node.appendChild` | covered | method |
| `node.insertChild` | covered | method |
| `node.findAll` | covered | method |
| `node.findOne` | covered | method |
| `node.findChildren` | covered | method |
| `node.findChild` | covered | method |
| `node.findAllWithCriteria` | covered | method |
| `node.visible` | covered | property |
| `node.locked` | covered | property |
| `node.opacity` | covered | property |
| `node.x` | covered | property |
| `node.y` | covered | property |
| `node.rotation` | covered | property |
| `node.width` | covered | read-only property |
| `node.height` | covered | read-only property |
| `node.resize` | covered | method |
| `node.resizeWithoutConstraints` | covered | method |
| `node.absoluteBoundingBox` | covered | read-only property |
| `node.clone` | covered | method |
| `node.exportAsync` | covered | method |
| `node.fills` | covered | property |
| `node.strokes` | covered | property |
| `node.strokeWeight` | covered | property |
| `node.fillStyleId` | covered | property |
| `node.cornerRadius` | covered | property |
| `node.characters` | covered | property |
| `node.fontSize` | covered | property |
| `node.fontName` | covered | property |
| `node.createInstance` | covered | method |
| `node.mainComponent` | covered | read-only property |
| `node.selection` | covered | property |
| `node.loadAsync` | covered | method |
| `node.absoluteRenderBounds` | unsupported | named FigmaUnsupportedError |
| `node.absoluteTransform` | unsupported | named FigmaUnsupportedError |
| `node.blendMode` | unsupported | named FigmaUnsupportedError |
| `node.constraints` | unsupported | named FigmaUnsupportedError |
| `node.effectStyleId` | unsupported | named FigmaUnsupportedError |
| `node.effects` | unsupported | named FigmaUnsupportedError |
| `node.exportSettings` | unsupported | named FigmaUnsupportedError |
| `node.getPluginData` | unsupported | named FigmaUnsupportedError |
| `node.getPluginDataKeys` | unsupported | named FigmaUnsupportedError |
| `node.getRangeFontName` | unsupported | named FigmaUnsupportedError |
| `node.getRangeFontSize` | unsupported | named FigmaUnsupportedError |
| `node.getSharedPluginData` | unsupported | named FigmaUnsupportedError |
| `node.getSharedPluginDataKeys` | unsupported | named FigmaUnsupportedError |
| `node.isMask` | unsupported | named FigmaUnsupportedError |
| `node.layoutMode` | unsupported | named FigmaUnsupportedError |
| `node.reactions` | unsupported | named FigmaUnsupportedError |
| `node.relativeTransform` | unsupported | named FigmaUnsupportedError |
| `node.setPluginData` | unsupported | named FigmaUnsupportedError |
| `node.setRangeFontName` | unsupported | named FigmaUnsupportedError |
| `node.setRangeFontSize` | unsupported | named FigmaUnsupportedError |
| `node.setRangeFills` | unsupported | named FigmaUnsupportedError |
| `node.setSharedPluginData` | unsupported | named FigmaUnsupportedError |
| `node.strokeStyleId` | unsupported | named FigmaUnsupportedError |
| `node.textStyleId` | unsupported | named FigmaUnsupportedError |
| `style.id` | covered | read-only property |
| `style.type` | covered | read-only property |
| `style.name` | covered | property |
| `style.description` | covered | property |
| `style.paints` | covered | property |
| `style.remove` | covered | method |
| `figma.on("documentchange")` | unsupported | named FigmaUnsupportedError |
| `figma.on("drop")` | unsupported | named FigmaUnsupportedError |
| `figma.on("nodechange")` | unsupported | named FigmaUnsupportedError |
| `figma.on("stylechange")` | unsupported | named FigmaUnsupportedError |
| `figma.on("textreview")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timeradjust")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timerdone")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timerpause")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timerresume")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timerstart")` | unsupported | named FigmaUnsupportedError |
| `figma.on("timerstop")` | unsupported | named FigmaUnsupportedError |
