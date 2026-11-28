use std::collections::BTreeMap;

use craft_plugin::MaskPath;
use craft_plugin::doc::{
    CompId, CompInfo, DocEdit, DocInfo, DocMade, DocOp, DocRead, Key, LayerId, LayerInfo, LayerKind, Marker, PropInfo, PropKeys, PropPath, PropRef,
    PropSeg, Ref, Selected,
};
use serde_json::Value;

/// One property of a [`FakeDoc`] layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FakeProp {
    pub value: Option<craft_plugin::doc::DocValue>,
    pub keys: Vec<Key>,
    pub expression: Option<String>,
    pub group: Option<String>,
    pub uid: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct FakeLayer {
    info: LayerInfo,
    props: BTreeMap<PropPath, FakeProp>,
    masks: Vec<MaskPath>,
    markers: Vec<Marker>,
}

/// An in-memory document with one comp, so a plugin's commands and tasks can read and edit it in tests without the app.
/// An edit applies whole, as one undo step, or leaves the document as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct FakeDoc {
    pub comp: CompInfo,
    pub selection: Selected,
    layers: Vec<FakeLayer>,
    markers: Vec<Marker>,
    undo: Vec<String>,
    next: u64,
}

impl Default for FakeDoc {
    fn default() -> Self {
        FakeDoc::new()
    }
}

fn kind_name(kind: &LayerKind) -> &'static str {
    match kind {
        LayerKind::Null => "null",
        LayerKind::Solid { .. } => "solid",
        LayerKind::Shape => "shape",
        LayerKind::Text => "text",
        LayerKind::Adjustment => "adjustment",
        LayerKind::Camera => "camera",
        LayerKind::Light => "light",
        LayerKind::Footage { .. } => "footage",
    }
}

const EFFECTS: &str = "effects";

impl FakeDoc {
    pub fn new() -> FakeDoc {
        let comp = CompInfo {
            id: CompId(1),
            name: "Comp 1".into(),
            size: [1920, 1080],
            pixel_aspect: 1.0,
            frame_rate: 30.0,
            duration: 10.0,
            work_area: [0.0, 10.0],
        };
        FakeDoc {
            comp,
            selection: Selected { comp: Some(CompId(1)), ..Selected::default() },
            layers: Vec::new(),
            markers: Vec::new(),
            undo: Vec::new(),
            next: 1,
        }
    }

    fn fresh(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    pub fn add_layer(&mut self, name: &str, kind: LayerKind) -> LayerId {
        let id = LayerId(self.fresh());
        let info = LayerInfo {
            id,
            name: name.into(),
            index: self.layers.len() as u32 + 1,
            kind: kind_name(&kind).into(),
            span: [0.0, self.comp.duration],
            parent: None,
            selected: false,
            three_d: false,
        };
        self.layers.push(FakeLayer { info, props: BTreeMap::new(), masks: Vec::new(), markers: Vec::new() });
        id
    }

    /// Adds effect `effect` to `layer` and returns its instance number and its path.
    pub fn add_effect(&mut self, layer: LayerId, effect: &str) -> Result<(u64, PropPath), String> {
        let uid = self.fresh();
        let path = PropPath(vec![PropSeg::Id(EFFECTS.into()), PropSeg::Uid(uid)]);
        let found = self.layer_mut(layer)?;
        found.props.insert(path.clone(), FakeProp { group: Some(effect.into()), uid, ..FakeProp::default() });
        Ok((uid, path))
    }

    pub fn layers(&self) -> Vec<LayerInfo> {
        self.layers.iter().map(|layer| layer.info.clone()).collect()
    }

    pub fn prop(&self, layer: LayerId, path: &PropPath) -> Option<&FakeProp> {
        self.layers.iter().find(|found| found.info.id == layer)?.props.get(path)
    }

    pub fn set_prop(&mut self, layer: LayerId, path: PropPath, prop: FakeProp) -> Result<(), String> {
        self.layer_mut(layer)?.props.insert(path, prop);
        Ok(())
    }

    pub fn masks(&self, layer: LayerId) -> Vec<MaskPath> {
        self.layers.iter().find(|found| found.info.id == layer).map(|found| found.masks.clone()).unwrap_or_default()
    }

    /// The labels of the edits applied so far, one per undo step.
    pub fn undo_steps(&self) -> &[String] {
        &self.undo
    }

    fn layer(&self, id: LayerId) -> Result<&FakeLayer, String> {
        self.layers.iter().find(|found| found.info.id == id).ok_or(format!("no layer {}", id.0))
    }

    fn layer_mut(&mut self, id: LayerId) -> Result<&mut FakeLayer, String> {
        self.layers.iter_mut().find(|found| found.info.id == id).ok_or(format!("no layer {}", id.0))
    }

    fn comp(&self, comp: Option<CompId>) -> Result<(), String> {
        match comp {
            Some(asked) if asked != self.comp.id => Err(format!("no comp {}", asked.0)),
            _ => Ok(()),
        }
    }

    fn resolve(&self, prop: &PropRef, made: &[DocMade]) -> Result<(LayerId, PropPath), String> {
        let (layer, under) = match prop.layer {
            Ref::Id(id) => (id, PropPath::default()),
            Ref::Made { made: step } => match made.get(step as usize) {
                Some(DocMade::Layer(id)) => (*id, PropPath::default()),
                Some(DocMade::Effect { layer, path }) => (*layer, path.clone()),
                _ => return Err(format!("step {step} made no layer or effect")),
            },
        };
        self.layer(layer)?;
        Ok((layer, under.join(&prop.path)))
    }

    fn layer_of(&self, layer: &Ref<LayerId>, made: &[DocMade]) -> Result<LayerId, String> {
        let id = match *layer {
            Ref::Id(id) => id,
            Ref::Made { made: step } => match made.get(step as usize) {
                Some(DocMade::Layer(id)) => *id,
                _ => return Err(format!("step {step} made no layer")),
            },
        };
        self.layer(id).map(|_| id)
    }

    fn prop_mut(&mut self, prop: &PropRef, made: &[DocMade]) -> Result<&mut FakeProp, String> {
        let (layer, path) = self.resolve(prop, made)?;
        Ok(self.layer_mut(layer)?.props.entry(path).or_default())
    }

    pub fn read(&self, reads: &[DocRead]) -> Result<Vec<DocInfo>, String> {
        reads.iter().map(|read| self.answer(read)).collect()
    }

    fn answer(&self, read: &DocRead) -> Result<DocInfo, String> {
        Ok(match read {
            DocRead::Project => DocInfo::Project { path: None, comps: vec![self.comp.clone()] },
            DocRead::Comp { comp } => {
                self.comp(*comp)?;
                DocInfo::Comp(self.comp.clone())
            }
            DocRead::Layers { comp } => {
                self.comp(*comp)?;
                let selected = |id| self.selection.layers.contains(&id);
                DocInfo::Layers(self.layers.iter().map(|layer| LayerInfo { selected: selected(layer.info.id), ..layer.info.clone() }).collect())
            }
            DocRead::Props { layer, under, depth, .. } => {
                let under = under.clone().unwrap_or_default();
                let within = |path: &PropPath| path.0.starts_with(&under.0) && (*depth == 0 || path.0.len() <= under.0.len() + *depth as usize);
                let props = self.layer(*layer)?.props.iter().filter(|(path, _)| within(path));
                DocInfo::Props(
                    props
                        .map(|(path, prop)| PropInfo {
                            path: path.clone(),
                            uid: prop.uid,
                            name: prop.group.clone().unwrap_or_else(|| path.0.last().map(|seg| format!("{seg:?}")).unwrap_or_default()),
                            value: prop.value.clone(),
                            animated: !prop.keys.is_empty(),
                            expression: prop.expression.clone(),
                            group: prop.group.is_some(),
                        })
                        .collect(),
                )
            }
            DocRead::Keys { props } => DocInfo::Keys(
                props
                    .iter()
                    .map(|asked| {
                        let (layer, path) = self.resolve(asked, &[])?;
                        let keys = self.layer(layer)?.props.get(&path).map(|prop| prop.keys.clone()).unwrap_or_default();
                        let selected = self.selection.keys.iter().filter(|key| key.prop == *asked).map(|key| key.index).collect();
                        Ok(PropKeys { prop: asked.clone(), keys, selected })
                    })
                    .collect::<Result<_, String>>()?,
            ),
            DocRead::Selection => DocInfo::Selection(self.selection.clone()),
            DocRead::Markers { comp, layer } => {
                self.comp(*comp)?;
                DocInfo::Markers(match layer {
                    Some(layer) => self.layer(*layer)?.markers.clone(),
                    None => self.markers.clone(),
                })
            }
            DocRead::Effect { instance } => DocInfo::Effect(self.layers.iter().find_map(|layer| {
                let path = layer.props.iter().find(|(_, prop)| prop.group.is_some() && prop.uid == *instance)?.0;
                Some(PropRef { layer: Ref::Id(layer.info.id), path: path.clone() })
            })),
        })
    }

    /// Applies `edit` as one undo step, or changes nothing when a step fails; `command` answers `DocOp::Command` steps.
    pub fn edit(&mut self, edit: &DocEdit, mut command: impl FnMut(&str, &Value) -> Result<Value, String>) -> Result<Vec<DocMade>, String> {
        edit.check()?;
        let mut next = self.clone();
        let mut made = Vec::with_capacity(edit.ops.len());
        for (at, op) in edit.ops.iter().enumerate() {
            let result = next.apply(op, &made, &mut command).map_err(|why| format!("step {at}: {why}"))?;
            made.push(result);
        }
        next.undo.push(edit.label.clone());
        *self = next;
        Ok(made)
    }

    fn apply(&mut self, op: &DocOp, made: &[DocMade], command: &mut impl FnMut(&str, &Value) -> Result<Value, String>) -> Result<DocMade, String> {
        match op {
            DocOp::NewLayer { comp, kind, name } => {
                self.comp(*comp)?;
                return Ok(DocMade::Layer(self.add_layer(name, kind.clone())));
            }
            DocOp::ApplyEffect { layer, effect } => {
                let layer = self.layer_of(layer, made)?;
                let (_, path) = self.add_effect(layer, effect)?;
                return Ok(DocMade::Effect { layer, path });
            }
            DocOp::SetValue { prop, value } => self.prop_mut(prop, made)?.value = Some(value.clone()),
            DocOp::SetKeys { prop, keys, replace } => {
                if let Some(bad) = keys.iter().find(|key| !key.time.is_finite()) {
                    return Err(format!("a key time must be finite, not {}", bad.time));
                }
                let found = self.prop_mut(prop, made)?;
                if *replace {
                    found.keys.clear();
                }
                found.keys.retain(|old| !keys.iter().any(|key| key.time == old.time));
                found.keys.extend(keys.iter().cloned());
                found.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
            }
            DocOp::RemoveKeys { prop, times } => {
                let found = self.prop_mut(prop, made)?;
                if let Some(missing) = times.iter().find(|time| !found.keys.iter().any(|key| key.time == **time)) {
                    return Err(format!("no key at {missing}"));
                }
                found.keys.retain(|key| !times.contains(&key.time));
            }
            DocOp::SetExpression { prop, text } => self.prop_mut(prop, made)?.expression = text.clone(),
            DocOp::SetMarker { comp, layer, marker } => {
                self.comp(*comp)?;
                let markers = match layer {
                    Some(layer) => {
                        let layer = self.layer_of(layer, made)?;
                        &mut self.layer_mut(layer)?.markers
                    }
                    None => &mut self.markers,
                };
                markers.push(marker.clone());
            }
            DocOp::SetMask { layer, index, mask } => {
                let layer = self.layer_of(layer, made)?;
                let masks = &mut self.layer_mut(layer)?.masks;
                match index {
                    None => masks.push(mask.clone()),
                    Some(index) => *masks.get_mut(*index as usize).ok_or(format!("no mask {index}"))? = mask.clone(),
                }
            }
            DocOp::Rename { layer, name } => {
                let layer = self.layer_of(layer, made)?;
                self.layer_mut(layer)?.info.name = name.clone();
            }
            DocOp::Remove { layer } => {
                let layer = self.layer_of(layer, made)?;
                self.layers.retain(|found| found.info.id != layer);
                for (index, found) in self.layers.iter_mut().enumerate() {
                    found.info.index = index as u32 + 1;
                    if found.info.parent == Some(layer) {
                        found.info.parent = None;
                    }
                }
            }
            DocOp::Parent { layer, parent } => {
                let layer = self.layer_of(layer, made)?;
                let parent = parent.as_ref().map(|parent| self.layer_of(parent, made)).transpose()?;
                let mut above = parent;
                while let Some(at) = above {
                    if at == layer {
                        return Err("a layer cannot be its own parent".into());
                    }
                    above = self.layer(at)?.info.parent;
                }
                self.layer_mut(layer)?.info.parent = parent;
            }
            DocOp::Command { id, params } => return command(id, params).map(DocMade::Command),
        }
        Ok(DocMade::Nothing)
    }
}

#[cfg(test)]
mod tests {
    use craft_plugin::doc::{DocEdit, DocOp, DocValue, Key, LayerId, LayerKind, PropPath, PropRef, Ref};

    use super::FakeDoc;

    #[test]
    fn a_failed_step_leaves_the_fake_document_unchanged() {
        let mut doc = FakeDoc::new();
        let solid = doc.add_layer("Solid", LayerKind::Null);
        let before = doc.clone();
        let opacity = PropRef { layer: Ref::Id(solid), path: PropPath::from("transform/opacity") };
        let edit = DocEdit {
            label: "Half".into(),
            ops: vec![
                DocOp::NewLayer { comp: None, kind: LayerKind::Null, name: "Control".into() },
                DocOp::SetKeys {
                    prop: opacity.clone(),
                    keys: vec![Key { time: 1.0, value: DocValue::Number(50.0), ..Key::default() }],
                    replace: true,
                },
                DocOp::Rename { layer: Ref::Id(LayerId(99)), name: "Gone".into() },
            ],
        };
        assert!(doc.edit(&edit, |_, _| Ok(serde_json::Value::Null)).is_err());
        assert_eq!(doc, before);
        let mut fixed = edit.clone();
        fixed.ops.pop();
        doc.edit(&fixed, |_, _| Ok(serde_json::Value::Null)).unwrap();
        assert!(doc.layers().len() > before.layers().len());
        assert_eq!(doc.prop(solid, &opacity.path).map(|prop| prop.keys.len()), Some(1));
        assert_eq!(doc.undo_steps(), ["Half"]);
    }
}
