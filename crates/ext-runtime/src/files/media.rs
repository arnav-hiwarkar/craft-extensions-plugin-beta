use crate::host::{Code, OpError};
use craft_media::FileReader;
use craft_media::isobmff::{self, TrackKind};
use serde_json::{Map, Value, json};
use std::fs::File;

pub(super) enum Decoded {
    Info(Value),
    Sample(Map<String, Value>, Vec<u8>),
}

pub(super) fn decode(file: File, args: &Value) -> Result<Decoded, OpError> {
    let source = FileReader::from_handle(file).map_err(|e| OpError::invalid(format!("media.decode: {e}")))?;
    let movie =
        isobmff::open(&source).map_err(|e| OpError::new(Code::Unsupported, format!("media.decode: the file is not a readable MP4 or MOV: {e}")))?;
    let (Some(track), Some(sample)) = (args.get("track"), args.get("sample")) else {
        let tracks: Vec<Value> = movie
            .tracks
            .iter()
            .map(|track| {
                json!({
                    "id": track.id,
                    "kind": kind(track.kind),
                    "codec": track.codec_params().codec.name(),
                    "width": track.width,
                    "height": track.height,
                    "timescale": track.timescale,
                    "duration": track.duration,
                    "samples": track.samples.len(),
                })
            })
            .collect();
        return Ok(Decoded::Info(
            json!({ "brand": movie.major_brand.to_string(), "timescale": movie.timescale, "duration": movie.duration, "tracks": tracks }),
        ));
    };
    let index = |value: &Value, what: &str| {
        value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| OpError::invalid(format!("media.decode: {what} must be an index")))
    };
    let (track, sample) = (index(track, "track")?, index(sample, "sample")?);
    let entry = movie
        .tracks
        .get(track)
        .and_then(|t| t.samples.get(sample))
        .ok_or_else(|| OpError::new(Code::NotFound, format!("media.decode: there is no sample {sample} in track {track}")))?;
    let fields = json!({ "track": track, "sample": sample, "pts": entry.pts, "dts": entry.dts, "duration": entry.duration, "sync": entry.is_sync });
    let bytes = movie.read_sample(&source, track, sample).map_err(|e| OpError::invalid(format!("media.decode: {e}")))?;
    let Value::Object(fields) = fields else { return Err(OpError::new(Code::Internal, "media.decode: sample fields")) };
    Ok(Decoded::Sample(fields, bytes))
}

fn kind(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "video",
        TrackKind::Audio => "audio",
        TrackKind::Timecode => "timecode",
        TrackKind::Subtitle => "subtitle",
        TrackKind::Other => "other",
    }
}
