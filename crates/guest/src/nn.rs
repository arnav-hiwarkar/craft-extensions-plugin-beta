//! Neural networks the worker runs next to your module: load an ONNX model once, then run it on
//! images in place. Inference happens in the worker without a round trip to the app, in effects,
//! sessions and background jobs alike. No permission is needed.
//!
//! ```rust,no_run
//! use craft_guest::nn::{Layout, Model};
//! use craft_guest::{FilterCtx, Image};
//!
//! static MODEL: &[u8] = &[];
//!
//! fn denoise(_: &FilterCtx, img: &mut Image<'_>) -> Result<(), String> {
//!     let model = Model::load(MODEL).map_err(|e| e.to_string())?;
//!     model.run(img, &Layout::default()).map_err(|e| e.to_string())
//! }
//! ```

use crate::filter::Image;
use crate::host::{CallError, call};
use serde::Serialize;
use serde_json::{Value, json};

/// How pixels become the model's input tensor and how its output becomes pixels again.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Layout {
    /// `"nchw"` or `"nhwc"`.
    pub order: &'static str,
    /// Colour channels the model takes, 1 to 4.
    pub channels: u32,
    /// Subtracted from each channel before inference.
    pub mean: [f32; 4],
    /// Each channel is divided by this after the mean is subtracted.
    pub std: [f32; 4],
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { order: "nchw", channels: 3, mean: [0.0; 4], std: [1.0; 4] }
    }
}

/// A model loaded into the worker.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    handle: String,
    /// The model's inputs: name, element type and dimensions.
    pub inputs: Value,
    /// The model's outputs: name, element type and dimensions.
    pub outputs: Value,
}

fn region(img: &Image<'_>) -> Value {
    json!({ "ptr": img.pixels.as_ptr() as usize, "width": img.width, "height": img.height })
}

impl Model {
    /// Loads the ONNX model in `bytes`. Loading the same bytes again reuses the loaded model.
    pub fn load(bytes: &[u8]) -> Result<Model, CallError> {
        Model::request(json!({ "model": { "ptr": bytes.as_ptr() as usize, "len": bytes.len() } }), bytes)
    }

    /// Loads the model only if its SHA-256 is `sha256` (64 hex digits).
    pub fn load_checked(bytes: &[u8], sha256: &str) -> Result<Model, CallError> {
        Model::request(json!({ "model": { "ptr": bytes.as_ptr() as usize, "len": bytes.len() }, "sha256": sha256 }), bytes)
    }

    fn request(args: Value, bytes: &[u8]) -> Result<Model, CallError> {
        let reply = call("nn.load", args);
        std::hint::black_box(bytes);
        let reply = reply?;
        let handle =
            reply.get("model").and_then(Value::as_str).ok_or_else(|| CallError::Failed { code: -7, message: "nn.load returned no model".into() })?;
        Ok(Model { handle: handle.to_owned(), inputs: reply["inputs"].clone(), outputs: reply["outputs"].clone() })
    }

    /// The worker's handle for this model.
    pub fn handle(&self) -> &str {
        &self.handle
    }

    /// Runs the model on `img` and writes its first output back into `img`, which must then have
    /// the same size.
    pub fn run(&self, img: &mut Image<'_>, layout: &Layout) -> Result<(), CallError> {
        let reply = call("nn.run", json!({ "model": self.handle, "image": region(img), "layout": layout }));
        std::hint::black_box(&mut img.pixels);
        reply.map(drop)
    }

    /// Runs the model on `src` and writes its first output into `dst`.
    pub fn run_into(&self, src: &Image<'_>, dst: &mut Image<'_>, layout: &Layout) -> Result<(), CallError> {
        let reply = call("nn.run", json!({ "model": self.handle, "image": region(src), "output": region(dst), "layout": layout }));
        std::hint::black_box(&mut dst.pixels);
        reply.map(drop)
    }

    /// Frees the model in the worker.
    pub fn unload(self) -> Result<(), CallError> {
        call("nn.unload", json!({ "model": self.handle })).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockHost;
    use crate::kernel::Buffer;

    #[test]
    fn a_model_loads_runs_on_pixels_in_place_and_unloads() {
        let host = MockHost::new(|op, _| match op {
            "nn.load" => {
                Ok(json!({ "model": "ab12", "backend": "tract", "inputs": [{ "name": "x", "dtype": "f32", "dims": [1, 3, 2, 2] }], "outputs": [] }))
            }
            _ => Ok(json!({ "outputs": [] })),
        });
        let bytes = [1u8, 2, 3];
        let model = Model::load(&bytes).unwrap();
        assert_eq!(model.handle(), "ab12");
        assert_eq!(model.inputs[0]["dims"], json!([1, 3, 2, 2]));
        let mut buffer = Buffer::new(2, 2);
        model.run(&mut buffer.image(), &Layout { order: "nhwc", ..Layout::default() }).unwrap();
        model.unload().unwrap();
        let calls = host.calls();
        assert_eq!(calls[0].1["model"]["len"], 3);
        assert_eq!(calls[1].0, "nn.run");
        assert_eq!((calls[1].1["model"].clone(), calls[1].1["image"]["width"].clone()), (json!("ab12"), json!(2)));
        assert_eq!(calls[1].1["layout"], json!({ "order": "nhwc", "channels": 3, "mean": [0.0, 0.0, 0.0, 0.0], "std": [1.0, 1.0, 1.0, 1.0] }));
        assert_eq!(calls[2], ("nn.unload".to_owned(), json!({ "model": "ab12" })));
        assert_eq!(Model::load_checked(&bytes, "00").map(|m| m.handle).unwrap(), "ab12");
        assert_eq!(host.calls()[3].1["sha256"], "00");
    }
}
