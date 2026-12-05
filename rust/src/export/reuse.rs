use super::{Analysis, DEFAULT_SHEET_FRAMES, Media, Options, media, select};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(PartialEq, Serialize)]
pub struct Recipe {
    options: Options,
    edited_cuts: Option<Vec<usize>>,
}

impl Recipe {
    pub fn new(options: &Options, analysis: Option<&Analysis>) -> Self {
        let mut options = options.clone();
        if !options.sheets {
            options.sheet_frames = DEFAULT_SHEET_FRAMES;
        }
        let mut edited_cuts = None;
        if let Some(analysis) = analysis {
            if let Some(threshold) = analysis.automatic_threshold {
                options.threshold = threshold;
            } else {
                edited_cuts = Some(analysis.cuts.clone());
            }
        }
        Self {
            options,
            edited_cuts,
        }
    }

    pub(super) fn stamp(&self, source: &Media) -> Option<Value> {
        let file = fs::metadata(&source.path).ok()?;
        let modified = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let created = file
            .created()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        Some(json!({
            "version": 1,
            "source": {
                "name": media::file_name(&source.path), "size": file.len(),
                "modified": modified, "created": created, "stream": source.stream,
                "origin": source.origin, "resolution": [source.width, source.height],
            },
            "recipe": self,
        }))
    }
}

pub fn existing_output(
    source: &Media,
    parent: &Path,
    recipe: &Recipe,
    analysis: Option<&Analysis>,
) -> Option<PathBuf> {
    let stamp = recipe.stamp(source)?;
    let name = format!("{}_时间轴", media::source_name(&source.path));
    let mut candidates: Vec<_> = fs::read_dir(parent)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let file_name = entry.file_name();
            let file_name = file_name.to_str()?;
            let number = if file_name == name {
                1
            } else {
                file_name
                    .strip_prefix(&name)?
                    .strip_prefix('_')?
                    .parse::<u64>()
                    .ok()?
            };
            Some((number, entry.path()))
        })
        .collect();
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));

    // Older exports have no request metadata. Compare their actual selected frames and
    // shots against a current analysis, and only look next to the original video.
    let legacy = std::cell::OnceCell::new();
    candidates.into_iter().find_map(|(_, path)| {
        let index = path.join("timeline.json");
        let manifest: Value = serde_json::from_slice(&fs::read(&index).ok()?).ok()?;
        let matches = match manifest
            .get("export_request")
            .filter(|request| !request.is_null())
        {
            Some(request) => request == &stamp,
            None => {
                let expected =
                    legacy.get_or_init(|| legacy_selection(source, parent, recipe, analysis));
                expected.as_ref().is_some_and(|expected| {
                    let newer = fs::metadata(&index)
                        .and_then(|file| file.modified())
                        .ok()
                        .zip(
                            fs::metadata(&source.path)
                                .and_then(|file| file.modified())
                                .ok(),
                        )
                        .is_some_and(|(index_time, source_time)| index_time >= source_time);
                    newer && expected.matches(&manifest)
                })
            }
        };
        (matches && complete(&path, &manifest, &recipe.options)).then_some(path)
    })
}

struct LegacySelection {
    selection: Value,
    source: Value,
    shots: Value,
    frames: Vec<Value>,
}

impl LegacySelection {
    fn matches(&self, manifest: &Value) -> bool {
        manifest["selection"] == self.selection
            && manifest["source"] == self.source
            && manifest["shots"] == self.shots
            && manifest["frames"].as_array().is_some_and(|frames| {
                frames.len() == self.frames.len()
                    && frames.iter().zip(&self.frames).all(|(actual, expected)| {
                        expected.as_object().is_some_and(|fields| {
                            fields
                                .iter()
                                .all(|(name, value)| actual.get(name) == Some(value))
                        })
                    })
            })
    }
}

fn legacy_selection(
    source: &Media,
    parent: &Path,
    recipe: &Recipe,
    analysis: Option<&Analysis>,
) -> Option<LegacySelection> {
    let analysis = analysis?;
    let source_parent = source.path.parent()?;
    if fs::canonicalize(source_parent).ok()? != fs::canonicalize(parent).ok()? {
        return None;
    }
    let options = &recipe.options;
    if options.sheets && options.sheet_frames != DEFAULT_SHEET_FRAMES {
        return None;
    }
    let (frames, shots) = select(source, analysis, options).ok()?;
    Some(LegacySelection {
        selection: json!({"mode": options.mode.label(), "frame_count": frames.len(), "requested_start_us": options.start,
            "requested_end_us": options.end, "sample_interval_us": options.interval(), "ocr_languages": options.ocr}),
        source: json!({"filename": media::file_name(&source.path), "container_time_origin_us": source.origin,
            "video_stream_index": source.stream, "estimated_video_end_us": analysis.end}),
        shots: serde_json::to_value(shots).ok()?,
        frames: serde_json::to_value(frames).ok()?.as_array()?.to_owned(),
    })
}

fn complete(path: &Path, manifest: &Value, options: &Options) -> bool {
    if !path.join("READ_FOR_CODEX.md").is_file()
        || (options.ocr.is_some() && !path.join("OCR.md").is_file())
    {
        return false;
    }
    let contains = |value: &Value, folder: &str| {
        value.as_str().is_some_and(|value| {
            let relative = Path::new(value);
            let mut parts = relative.components();
            parts.next() == Some(Component::Normal(folder.as_ref()))
                && matches!(parts.next(), Some(Component::Normal(_)))
                && parts.next().is_none()
                && path.join(relative).is_file()
        })
    };
    manifest["sheets"].as_array().is_some_and(|sheets| {
        if options.sheets {
            !sheets.is_empty() && sheets.iter().all(|sheet| contains(sheet, "sheets"))
        } else {
            sheets.is_empty()
        }
    }) && manifest["frames"].as_array().is_some_and(|frames| {
        !frames.is_empty()
            && frames.iter().all(|frame| {
                if options.pngs {
                    contains(&frame["image"], "frames")
                } else {
                    frame["image"].is_null()
                }
            })
    })
}
