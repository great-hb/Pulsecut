//! Hit Score Visualizer profile loading and per-hit display formatting.
//!
//! Profile fields and the rich-text/template behavior follow ChroViewer's
//! `hit-score-visualizer*.ts` implementation.

use crate::{game::Feedback, map::Kind, math::V};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{fs, path::Path};

const MAX_PROFILE_BYTES: usize = 32 * 1024;
const MAX_LIST_ITEMS: usize = 32;
const MAX_STRING_BYTES: usize = 512;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    None,
    Format,
    TextOnly,
    #[default]
    Numeric,
    ScoreOnTop,
    Directions,
}

#[derive(Clone)]
struct Judgment {
    threshold: u32,
    text: String,
    color: [f32; 4],
    fade: bool,
}

#[derive(Clone)]
struct Segment {
    threshold: f32,
    text: String,
}

#[derive(Clone)]
struct ColoredText {
    text: String,
    color: [f32; 4],
}

#[derive(Clone)]
struct BadCut {
    text: String,
    color: [f32; 4],
    kind: u8,
}

/// A loaded Hit Score Visualizer profile. The derived default is the built-in
/// numeric display, with native-style failure text supplied by `display`.
#[derive(Default)]
pub struct Profile {
    pub(crate) source: Value,
    mode: Mode,
    fixed: Option<V>,
    offset: V,
    judgments: Vec<Judgment>,
    chain_head_judgments: Vec<Judgment>,
    chain_link: Option<ColoredText>,
    before_segments: Vec<Segment>,
    accuracy_segments: Vec<Segment>,
    after_segments: Vec<Segment>,
    time_segments: Vec<Segment>,
    bad_cuts: Vec<BadCut>,
    misses: Vec<ColoredText>,
    random_misses: bool,
    random_bad_cuts: bool,
    picker: std::collections::hash_map::RandomState,
    time_precision: usize,
    time_offset: usize,
}

/// Text and placement to render for one hit feedback event.
pub struct Display {
    pub runs: Vec<Run>,
    pub fixed: Option<V>,
    pub offset: V,
}

/// One styled text run. Scale and baseline are relative to the profile's base
/// text size and baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub scale: f32,
    pub color: [f32; 4],
    pub baseline: f32,
    pub underline: bool,
}

impl Profile {
    /// Load a Hit Score Visualizer 3.x or legacy JSON profile.
    pub fn load(path: &Path) -> Result<Self> {
        let bytes =
            fs::read(path).with_context(|| format!("reading HSV profile {}", path.display()))?;
        Self::from_bytes(&bytes)
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_PROFILE_BYTES {
            bail!("HSV profile is larger than {} KB", MAX_PROFILE_BYTES / 1024);
        }
        let text = std::str::from_utf8(bytes)
            .context("HSV profile is not valid UTF-8")?
            .trim_start_matches('\u{feff}');
        let root: Value = serde_json::from_str(text).context("HSV profile is not valid JSON")?;
        let obj = root
            .as_object()
            .context("HSV profile format is not supported")?;
        let legacy = !obj.contains_key("majorVersion");
        if !legacy {
            let major = integer(obj.get("majorVersion"), "majorVersion")?;
            let minor = integer(obj.get("minorVersion"), "minorVersion")?;
            if major != 3 || !(0..=7).contains(&minor) {
                bail!("only Hit Score Visualizer 3.0 through 3.7 profiles are supported");
            }
        }

        let mode = read_mode(obj.get("displayMode"), if legacy { 4 } else { 3 })?;
        let judgments = read_judgments(obj.get("judgments"), "judgments", true, legacy)?;
        let chain_head_judgments = read_judgments(
            obj.get("chainHeadJudgments"),
            "chain head judgments",
            false,
            legacy,
        )?;
        let chain_link = read_colored(obj.get("chainLinkDisplay"), "chain link display")?;
        let before_segments = read_segments(
            obj.get("beforeCutAngleJudgments"),
            "before cut angle judgments",
            false,
        )?;
        let accuracy_segments =
            read_segments(obj.get("accuracyJudgments"), "accuracy judgments", false)?;
        let after_segments = read_segments(
            obj.get("afterCutAngleJudgments"),
            "after cut angle judgments",
            false,
        )?;
        let time_segments_source = if legacy {
            obj.get("timeDependencyJudgments")
        } else {
            obj.get("timeDependencyJudgments")
                .or_else(|| obj.get("timeDependenceJudgments"))
        };
        let time_segments = read_segments(time_segments_source, "time dependence judgments", true)?;
        let bad_cuts = read_bad_cuts(obj.get("badCutDisplays"))?;
        let misses = read_colored_list(obj.get("missDisplays"), "miss displays")?;

        let precision = read_optional_integer(
            obj,
            if legacy {
                &["timeDependencyDecimalPrecision"]
            } else {
                &[
                    "timeDependencyDecimalPrecision",
                    "timeDependenceDecimalPrecision",
                ]
            },
            if legacy { 0 } else { 1 },
        )?;
        let time_offset = read_optional_integer(
            obj,
            if legacy {
                &["timeDependencyDecimalOffset"]
            } else {
                &["timeDependencyDecimalOffset", "timeDependenceDecimalOffset"]
            },
            if legacy { 0 } else { 2 },
        )?;
        if precision > 99 {
            bail!("time dependence decimal precision is out of range");
        }
        if time_offset > 38 {
            bail!("time dependence decimal offset is out of range");
        }

        Ok(Self {
            mode,
            fixed: read_vector(obj.get("fixedPosition"), "fixedPosition")?,
            offset: read_vector(obj.get("targetPositionOffset"), "targetPositionOffset")?
                .unwrap_or(V::ZERO),
            judgments,
            chain_head_judgments,
            chain_link,
            before_segments,
            accuracy_segments,
            after_segments,
            time_segments,
            bad_cuts,
            misses,
            random_misses: obj
                .get("randomizeMissDisplays")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            random_bad_cuts: obj
                .get("randomizeBadCutDisplays")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            picker: Default::default(),
            time_precision: precision,
            time_offset,
            source: root,
        })
    }

    /// Choose and format the display for a successful hit or failure.
    pub fn display(&self, hit: &Feedback) -> Display {
        let (text, color) = if hit.fault != 0 {
            let Some(display) = self.failure(hit) else {
                return Display {
                    runs: Vec::new(),
                    fixed: None,
                    offset: V::ZERO,
                };
            };
            display
        } else {
            self.success(hit)
        };
        Display {
            runs: rich_text_runs(&text, color),
            fixed: self.fixed,
            offset: self.offset,
        }
    }

    fn success(&self, hit: &Feedback) -> (String, [f32; 4]) {
        if hit.kind == Kind::Link {
            let display = self.chain_link.as_ref().cloned().unwrap_or(ColoredText {
                text: "<u>%s".to_owned(),
                color: [1.0; 4],
            });
            return (format_template(&display.text, self, hit), display.color);
        }

        if hit.kind == Kind::Chain && self.chain_head_judgments.is_empty() {
            return (hit.total.to_string(), [1.0; 4]);
        }
        let judgments = if hit.kind == Kind::Chain {
            &self.chain_head_judgments
        } else {
            &self.judgments
        };
        let Some((index, judgment)) = choose_judgment(judgments, hit.total) else {
            return (hit.total.to_string(), [0.8, 0.8, 0.8, 1.0]);
        };
        let mut text = format_template(&judgment.text, self, hit);
        match self.mode {
            Mode::None => text = format!("{}\n{}", judgment.text, hit.total),
            Mode::Format => {}
            Mode::TextOnly => text = judgment.text.clone(),
            Mode::Numeric => text = hit.total.to_string(),
            Mode::ScoreOnTop => text = format!("{}\n{}", hit.total, judgment.text),
            Mode::Directions => text = format!("{}\n{}", judgment.text, direction_arrow(hit)),
        }
        let color = if judgment.fade {
            index
                .checked_sub(1)
                .and_then(|previous| judgments.get(previous))
                .map_or(judgment.color, |previous| {
                    let range = previous.threshold.saturating_sub(judgment.threshold);
                    if range == 0 {
                        judgment.color
                    } else {
                        let amount = (hit.total.saturating_sub(judgment.threshold) as f32
                            / range as f32)
                            .clamp(0.0, 1.0);
                        fade_color(judgment.color, previous.color, amount)
                    }
                })
        } else {
            judgment.color
        };
        (text, color)
    }

    fn failure(&self, hit: &Feedback) -> Option<(String, [f32; 4])> {
        use std::hash::BuildHasher;
        if hit.timing > 0.5 || !(1..=4).contains(&hit.fault) {
            return None;
        }
        if self.source.is_null() {
            let text = if hit.fault == 4 { "MISS" } else { "X" };
            return Some((text.to_owned(), [1., 0., 0., 1.]));
        }
        // Resolve once per event even when it spans multiple frames or eyes.
        let pick = |count: usize, random: bool| {
            if random && count > 1 {
                self.picker
                    .hash_one((hit.fault, hit.event, hit.t.to_bits())) as usize
                    % count
            } else {
                hit.failure_index % count.max(1)
            }
        };
        if hit.fault == 4 {
            let display = self
                .misses
                .get(pick(self.misses.len(), self.random_misses))?;
            return Some((display.text.clone(), display.color));
        }
        let choices = self
            .bad_cuts
            .iter()
            .filter(|d| d.kind == 0 || d.kind == hit.fault);
        let index = pick(choices.clone().count(), self.random_bad_cuts);
        let display = choices.into_iter().nth(index)?;
        Some((display.text.clone(), display.color))
    }
}

fn choose_judgment(values: &[Judgment], score: u32) -> Option<(usize, &Judgment)> {
    values
        .iter()
        .enumerate()
        .find(|(_, judgment)| score >= judgment.threshold)
        .or_else(|| values.first().map(|judgment| (0, judgment)))
}

fn format_template(template: &str, profile: &Profile, hit: &Feedback) -> String {
    let time = (hit.timing.abs() as f64) * 10_f64.powi(profile.time_offset as i32);
    let time_text = format!("{:.*}", profile.time_precision, time);
    let mut output = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            output.push(ch);
            continue;
        }
        let Some(specifier) = chars.peek().copied() else {
            output.push('%');
            break;
        };
        let replacement = match specifier {
            '%' => "%".to_owned(),
            'b' => hit.before.to_string(),
            'c' => hit.accuracy.to_string(),
            'a' => hit.after.to_string(),
            't' => time_text.clone(),
            'B' => segment_text(&profile.before_segments, hit.before as f32).to_owned(),
            'C' => segment_text(&profile.accuracy_segments, hit.accuracy as f32).to_owned(),
            'A' => segment_text(&profile.after_segments, hit.after as f32).to_owned(),
            'T' => segment_text(&profile.time_segments, hit.timing.abs()).replace("%t", &time_text),
            'd' => direction_arrow(hit).to_owned(),
            's' => hit.total.to_string(),
            'p' => {
                let maximum = hit.kind.max();
                if maximum == 0 {
                    "0".to_owned()
                } else {
                    (((hit.total as f32 / maximum as f32) * 100.0).round() as u32).to_string()
                }
            }
            'n' => "\n".to_owned(),
            _ => {
                output.push('%');
                continue;
            }
        };
        chars.next();
        output.push_str(&replacement);
    }
    output
}

fn segment_text(segments: &[Segment], score: f32) -> &str {
    segments
        .iter()
        .find(|segment| score >= segment.threshold)
        .map_or("", |segment| segment.text.as_str())
}

fn direction_arrow(hit: &Feedback) -> &'static str {
    let V(x, y, _) = hit.cut_offset;
    if x.abs() + y.abs() < 1e-6 {
        return "";
    }
    let bin = (x.atan2(y) / std::f32::consts::FRAC_PI_4).round() as i32;
    ["↑", "↗", "→", "↘", "↓", "↙", "←", "↖"][bin.rem_euclid(8) as usize]
}

fn fade_color(from: [f32; 4], to: [f32; 4], amount: f32) -> [f32; 4] {
    let mut color = [0.0; 4];
    for i in 0..4 {
        color[i] = from[i] + (to[i] - from[i]) * amount;
    }
    color
}

#[derive(Clone, Copy)]
struct TextStyle {
    scale: f32,
    baseline: f32,
    color: [f32; 4],
    underline: bool,
}

fn rich_text_runs(value: &str, base_color: [f32; 4]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut sizes = vec![1.0_f32];
    let mut colors = vec![base_color];
    let mut scripts = vec![(1.0_f32, 0.0_f32)];
    let mut underline_depth = 0_u32;
    let mut offset = 0;
    while let Some(open_rel) = value[offset..].find('<') {
        let open = offset + open_rel;
        append_run(
            &mut runs,
            &value[offset..open],
            current_style(&sizes, &colors, &scripts, underline_depth, base_color),
        );
        let Some(close_rel) = value[open + 1..].find('>') else {
            append_run(
                &mut runs,
                &value[open..],
                current_style(&sizes, &colors, &scripts, underline_depth, base_color),
            );
            offset = value.len();
            break;
        };
        let close = open + 1 + close_rel;
        let tag = value[open + 1..close].trim();
        if tag.eq_ignore_ascii_case("/size") {
            if sizes.len() > 1 {
                sizes.pop();
            }
        } else if tag.eq_ignore_ascii_case("/color") {
            if colors.len() > 1 {
                colors.pop();
            }
        } else if tag.eq_ignore_ascii_case("sup") || tag.eq_ignore_ascii_case("sub") {
            let (scale, baseline) = scripts.last().copied().unwrap_or((1.0, 0.0));
            scripts.push((
                scale * 0.5,
                baseline
                    + if tag.eq_ignore_ascii_case("sup") {
                        0.25
                    } else {
                        -0.25
                    },
            ));
        } else if tag.eq_ignore_ascii_case("/sup") || tag.eq_ignore_ascii_case("/sub") {
            if scripts.len() > 1 {
                scripts.pop();
            }
        } else if tag.eq_ignore_ascii_case("u") {
            underline_depth += 1;
        } else if tag.eq_ignore_ascii_case("/u") {
            underline_depth = underline_depth.saturating_sub(1);
        } else if let Some((name, raw)) = split_tag_assignment(tag) {
            if name.eq_ignore_ascii_case("size") {
                if let Some((number, percent)) = parse_size(raw) {
                    let previous = sizes.last().copied().unwrap_or(1.0);
                    sizes.push(if number == 0.0 {
                        previous
                    } else if percent {
                        previous * number / 100.0
                    } else {
                        previous * number
                    });
                }
            } else if name.eq_ignore_ascii_case("color") {
                if let Some(color) = parse_text_color(raw) {
                    colors.push(color);
                }
            }
        }
        offset = close + 1;
    }
    if offset < value.len() {
        append_run(
            &mut runs,
            &value[offset..],
            current_style(&sizes, &colors, &scripts, underline_depth, base_color),
        );
    }
    runs
}

fn current_style(
    sizes: &[f32],
    colors: &[[f32; 4]],
    scripts: &[(f32, f32)],
    underline_depth: u32,
    base_color: [f32; 4],
) -> TextStyle {
    TextStyle {
        scale: sizes.last().copied().unwrap_or(1.0) * scripts.last().map_or(1.0, |s| s.0),
        baseline: scripts.last().map_or(0.0, |s| s.1),
        color: colors.last().copied().unwrap_or(base_color),
        underline: underline_depth > 0,
    }
}

fn append_run(runs: &mut Vec<Run>, text: &str, style: TextStyle) {
    if text.is_empty() || style.scale == 0.0 {
        return;
    }
    if let Some(last) = runs.last_mut() {
        if last.scale == style.scale
            && last.color == style.color
            && last.baseline == style.baseline
            && last.underline == style.underline
        {
            last.text.push_str(text);
            return;
        }
    }
    runs.push(Run {
        text: text.to_owned(),
        scale: style.scale,
        color: style.color,
        baseline: style.baseline,
        underline: style.underline,
    });
}

fn split_tag_assignment(tag: &str) -> Option<(&str, &str)> {
    let (name, value) = tag.split_once('=')?;
    Some((
        name.trim(),
        value.trim().trim_matches(|c| c == '"' || c == '\''),
    ))
}

fn parse_size(value: &str) -> Option<(f32, bool)> {
    let (number, percent) = value
        .strip_suffix('%')
        .map_or((value, false), |x| (x, true));
    let number: f32 = number.trim().parse().ok()?;
    number.is_finite().then_some((number, percent))
}

fn parse_text_color(value: &str) -> Option<[f32; 4]> {
    parse_hex_color(value).or_else(|| {
        let rgb = match value.to_ascii_lowercase().as_str() {
            "white" => [1.0, 1.0, 1.0],
            "black" => [0.0, 0.0, 0.0],
            "red" => [1.0, 0.0, 0.0],
            "green" => [0.0, 0.5, 0.0],
            "blue" => [0.0, 0.0, 1.0],
            "yellow" => [1.0, 1.0, 0.0],
            "cyan" | "aqua" => [0.0, 1.0, 1.0],
            "magenta" | "fuchsia" => [1.0, 0.0, 1.0],
            "gray" | "grey" => [0.5, 0.5, 0.5],
            _ => return None,
        };
        Some([rgb[0], rgb[1], rgb[2], 1.0])
    })
}

fn read_mode(value: Option<&Value>, fallback: i64) -> Result<Mode> {
    let index = match value {
        None => fallback,
        Some(value) if value.is_number() => integer(Some(value), "displayMode")?,
        Some(Value::String(name)) => {
            let name = name.replace('_', "").to_ascii_lowercase();
            [
                "none",
                "format",
                "textonly",
                "numeric",
                "scoreontop",
                "directions",
            ]
            .iter()
            .position(|candidate| *candidate == name)
            .map(|i| i as i64)
            .ok_or_else(|| anyhow::anyhow!("display mode is not supported"))?
        }
        _ => bail!("display mode is not supported"),
    };
    match index {
        0 => Ok(Mode::None),
        1 => Ok(Mode::Format),
        2 => Ok(Mode::TextOnly),
        3 => Ok(Mode::Numeric),
        4 => Ok(Mode::ScoreOnTop),
        5 => Ok(Mode::Directions),
        _ => bail!("display mode is not supported"),
    }
}

fn read_judgments(
    value: Option<&Value>,
    name: &str,
    required: bool,
    allow_first_fade: bool,
) -> Result<Vec<Judgment>> {
    let source = array_or_empty(value, name)?;
    validate_list_len(source.len(), name)?;
    if required && source.is_empty() {
        bail!("{name} is empty");
    }
    let mut values = Vec::with_capacity(source.len());
    for item in source {
        let obj = item
            .as_object()
            .with_context(|| format!("{name} entry is invalid"))?;
        let threshold = optional_integer(obj.get("threshold"), 0, name)?;
        if threshold > u16::MAX as u64 {
            bail!("{name} contains an out-of-range threshold");
        }
        let text = optional_text(obj.get("text"), name)?;
        let color = read_color(obj.get("color"))?;
        let fade = obj.get("fade").and_then(Value::as_bool).unwrap_or(false);
        values.push(Judgment {
            threshold: threshold as u32,
            text,
            color,
            fade,
        });
    }
    values.sort_by(|a, b| b.threshold.cmp(&a.threshold));
    validate_unique_thresholds(values.iter().map(|x| x.threshold as f32), name)?;
    if !allow_first_fade && values.first().is_some_and(|x| x.fade) {
        bail!("the first {name} entry cannot fade");
    }
    Ok(values)
}

fn read_segments(
    value: Option<&Value>,
    name: &str,
    float_thresholds: bool,
) -> Result<Vec<Segment>> {
    let source = array_or_empty(value, name)?;
    validate_list_len(source.len(), name)?;
    let mut values = Vec::with_capacity(source.len());
    for item in source {
        let obj = item
            .as_object()
            .with_context(|| format!("{name} entry is invalid"))?;
        let threshold = match obj.get("threshold") {
            None => 0.0,
            Some(value) => value
                .as_f64()
                .context("segment threshold must be numeric")? as f32,
        };
        if !threshold.is_finite()
            || (!float_thresholds
                && (threshold < 0.0 || threshold > u16::MAX as f32 || threshold.fract() != 0.0))
        {
            bail!("{name} contains an out-of-range threshold");
        }
        values.push(Segment {
            threshold,
            text: optional_text(obj.get("text"), name)?,
        });
    }
    values.sort_by(|a, b| b.threshold.total_cmp(&a.threshold));
    validate_unique_thresholds(values.iter().map(|x| x.threshold), name)?;
    Ok(values)
}

fn read_colored(value: Option<&Value>, name: &str) -> Result<Option<ColoredText>> {
    let Some(value) = value else { return Ok(None) };
    let obj = value
        .as_object()
        .with_context(|| format!("{name} entry is invalid"))?;
    Ok(Some(ColoredText {
        text: optional_text(obj.get("text"), name)?,
        color: read_color(obj.get("color"))?,
    }))
}

fn read_colored_list(value: Option<&Value>, name: &str) -> Result<Vec<ColoredText>> {
    let source = array_or_empty(value, name)?;
    validate_list_len(source.len(), name)?;
    source
        .iter()
        .map(|item| {
            let obj = item
                .as_object()
                .with_context(|| format!("{name} entry is invalid"))?;
            Ok(ColoredText {
                text: optional_text(obj.get("text"), name)?,
                color: read_color(obj.get("color"))?,
            })
        })
        .collect()
}

fn read_bad_cuts(value: Option<&Value>) -> Result<Vec<BadCut>> {
    let source = array_or_empty(value, "bad cut displays")?;
    validate_list_len(source.len(), "bad cut displays")?;
    source
        .iter()
        .map(|item| {
            let obj = item
                .as_object()
                .context("bad cut display entry is invalid")?;
            let kind = match obj.get("type") {
                None => 0,
                Some(Value::Number(_)) => {
                    let number = optional_integer(obj.get("type"), 0, "bad cut display type")?;
                    u8::try_from(number).unwrap_or(u8::MAX)
                }
                Some(Value::String(name)) => {
                    let name = name.replace('_', "").to_ascii_lowercase();
                    ["all", "wrongdirection", "wrongcolor", "bomb"]
                        .iter()
                        .position(|candidate| *candidate == name)
                        .context("bad cut display type is not supported")? as u8
                }
                _ => bail!("bad cut display type is not supported"),
            };
            if kind > 3 {
                bail!("bad cut display type is not supported");
            }
            Ok(BadCut {
                text: optional_text(obj.get("text"), "bad cut displays")?,
                color: read_color(obj.get("color"))?,
                kind,
            })
        })
        .collect()
}

fn read_vector(value: Option<&Value>, name: &str) -> Result<Option<V>> {
    let Some(value) = value else { return Ok(None) };
    let components = if let Some(array) = value.as_array() {
        if array.len() < 3 {
            bail!("{name} must have three components");
        }
        [
            number_or_zero(array.first()),
            number_or_zero(array.get(1)),
            number_or_zero(array.get(2)),
        ]
    } else if let Some(obj) = value.as_object() {
        [
            number_or_zero(obj.get("x").or_else(|| obj.get("X"))),
            number_or_zero(obj.get("y").or_else(|| obj.get("Y"))),
            number_or_zero(obj.get("z").or_else(|| obj.get("Z"))),
        ]
    } else {
        bail!("{name} must be a vector");
    };
    Ok(Some(V(components[0], components[1], components[2])))
}

fn read_color(value: Option<&Value>) -> Result<[f32; 4]> {
    let Some(value) = value else {
        return Ok([1.0; 4]);
    };
    let channels = if let Some(array) = value.as_array() {
        if array.len() < 4 {
            bail!("color must have at least four channels");
        }
        [
            number_or_one(array.first()),
            number_or_one(array.get(1)),
            number_or_one(array.get(2)),
            number_or_one(array.get(3)),
        ]
    } else if let Some(obj) = value.as_object() {
        [
            number_or_one(obj.get("r").or_else(|| obj.get("R"))),
            number_or_one(obj.get("g").or_else(|| obj.get("G"))),
            number_or_one(obj.get("b").or_else(|| obj.get("B"))),
            number_or_one(obj.get("a").or_else(|| obj.get("A"))),
        ]
    } else {
        bail!("color must be an array or object");
    };
    Ok(channels.map(|c| c.clamp(0.0, 1.0)))
}

fn parse_hex_color(value: &str) -> Option<[f32; 4]> {
    let hex = value.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let expanded;
    let hex = match hex.len() {
        3 => {
            expanded = hex.chars().flat_map(|c| [c, c]).collect::<String>();
            expanded.as_str()
        }
        4 => {
            expanded = hex.chars().flat_map(|c| [c, c]).collect::<String>();
            expanded.as_str()
        }
        _ => hex,
    };
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let mut result = [1.0_f32; 4];
    for i in 0..(hex.len() / 2) {
        result[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()? as f32 / 255.0;
    }
    Some(result)
}

fn array_or_empty<'a>(value: Option<&'a Value>, name: &str) -> Result<&'a [Value]> {
    match value {
        None | Some(Value::Null) => Ok(&[]),
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .with_context(|| format!("{name} must be a list")),
    }
}

fn validate_list_len(len: usize, name: &str) -> Result<()> {
    if len > MAX_LIST_ITEMS {
        bail!("{name} contains more than {MAX_LIST_ITEMS} entries");
    }
    Ok(())
}

fn validate_unique_thresholds(values: impl Iterator<Item = f32>, name: &str) -> Result<()> {
    let mut seen = Vec::new();
    for value in values {
        if seen.iter().any(|previous: &f32| *previous == value) {
            bail!("{name} contains duplicate thresholds");
        }
        seen.push(value);
    }
    Ok(())
}

fn optional_text(value: Option<&Value>, name: &str) -> Result<String> {
    let text = value.and_then(Value::as_str).unwrap_or("");
    if text.len() > MAX_STRING_BYTES {
        bail!("{name} contains text longer than {MAX_STRING_BYTES} bytes");
    }
    Ok(text.to_owned())
}

fn integer(value: Option<&Value>, name: &str) -> Result<i64> {
    value
        .and_then(Value::as_i64)
        .with_context(|| format!("{name} must be an integer"))
}

fn read_optional_integer(
    obj: &serde_json::Map<String, Value>,
    names: &[&str],
    fallback: usize,
) -> Result<usize> {
    for name in names {
        if let Some(value) = obj.get(*name) {
            let number = integer(Some(value), name)?;
            if number < 0 {
                bail!("{name} is out of range");
            }
            return Ok(number as usize);
        }
    }
    Ok(fallback)
}

fn optional_integer(value: Option<&Value>, fallback: u64, name: &str) -> Result<u64> {
    match value {
        None => Ok(fallback),
        Some(value) => value
            .as_u64()
            .with_context(|| format!("{name} must be a non-negative integer")),
    }
}

fn number_or_zero(value: Option<&Value>) -> f32 {
    value
        .and_then(Value::as_f64)
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}

fn number_or_one(value: Option<&Value>) -> f32 {
    value
        .and_then(Value::as_f64)
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .unwrap_or(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Feedback;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn feedback(fault: u8) -> Feedback {
        Feedback {
            note_index: 0,
            t: 0.0,
            pos: V::ZERO,
            kind: Kind::Tap,
            before: 70,
            after: 30,
            accuracy: 15,
            total: 115,
            fault,
            hand: 0,
            multiplier: 1,
            ratings: [1.; 2],
            timing: -0.0123,
            event: 0,
            failure_index: 0,
            cut_offset: V::ZERO,
            turn: 0,
        }
    }

    fn load_json(text: &str) -> Profile {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let path: PathBuf =
            std::env::temp_dir().join(format!("hsv-profile-{}-{id}.json", std::process::id()));
        fs::write(&path, text).unwrap();
        let result = Profile::load(&path);
        let _ = fs::remove_file(&path);
        result.unwrap()
    }

    #[test]
    fn profiles_only_show_matching_failure_entries() {
        let profile = load_json(r#"{"judgments":[{"threshold":0,"text":"%s"}]}"#);
        for fault in 1..=4 {
            assert!(profile.display(&feedback(fault)).runs.is_empty());
        }
        let profile = load_json(
            r#"{"judgments":[{"threshold":0,"text":"%s"}],
          "randomizeBadCutDisplays":false,"missDisplays":[],
          "badCutDisplays":[{"type":"wrongcolor","text":"A"},{"type":"wrongcolor","text":"B"}]}"#,
        );
        for fault in [1, 3, 4] {
            assert!(profile.display(&feedback(fault)).runs.is_empty());
        }
        let mut hit = feedback(2);
        hit.event = 7;
        assert_eq!(profile.display(&hit).runs[0].text, "A");
        hit.failure_index = 1;
        assert_eq!(profile.display(&hit).runs[0].text, "B");
        hit.timing = 0.51;
        assert!(profile.display(&hit).runs.is_empty());
    }

    #[test]
    fn default_is_numeric_and_has_native_failure_display() {
        let profile = Profile::default();
        let hit = profile.display(&feedback(0));
        assert_eq!(
            hit.runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "115"
        );
        let miss = profile.display(&feedback(4));
        assert_eq!(miss.runs[0].text, "MISS");
        assert_eq!(miss.runs[0].color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn reads_modern_profile_and_formats_template_rich_text_and_placement() {
        let profile = load_json(
            r#"{
          "majorVersion":3,"minorVersion":3,"displayMode":"format",
          "fixedPosition":[1,2,3],"targetPositionOffset":{"X":0.1,"Y":0.2,"Z":0.3},
          "judgments":[{"threshold":115,"text":"<size=150%>ACC</size> %B%n%s %t <u>x</u>","color":[0.75,0.9,1,1]}],
          "beforeCutAngleJudgments":[{"threshold":70,"text":"great"}],
          "timeDependenceDecimalPrecision":1,"timeDependenceDecimalOffset":2
        }"#,
        );
        let display = profile.display(&feedback(0));
        assert_eq!(display.fixed, Some(V(1.0, 2.0, 3.0)));
        assert_eq!(display.offset, V(0.1, 0.2, 0.3));
        assert_eq!(
            display
                .runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>(),
            "ACC great\n115 1.2 x"
        );
        assert_eq!(display.runs[0].scale, 1.5);
        assert!(display.runs.last().unwrap().underline);
    }

    #[test]
    fn supports_failure_profiles_and_defaulted_chain_display() {
        let profile = load_json(
            r#"{
          "majorVersion":3,"minorVersion":5,"displayMode":3,
          "judgments":[{"threshold":0,"text":"%s","color":{"R":1,"G":0.5,"B":0,"A":1}}],
          "badCutDisplays":[{"type":"wrongdirection","text":"BAD","color":[1,0,0,1]}],
          "missDisplays":[{"text":"LOST","color":[0,0,1,1]}]
        }"#,
        );
        assert_eq!(profile.display(&feedback(1)).runs[0].text, "BAD");
        assert_eq!(profile.display(&feedback(4)).runs[0].text, "LOST");
    }

    #[test]
    fn rejects_unsupported_versions_and_oversized_text() {
        let path = std::env::temp_dir().join(format!("hsv-invalid-{}.json", std::process::id()));
        fs::write(
            &path,
            r#"{"majorVersion":3,"minorVersion":8,"judgments":[{}]}"#,
        )
        .unwrap();
        assert!(Profile::load(&path).is_err());
        fs::write(
            &path,
            format!(r#"{{"judgments":[{{"text":"{}"}}]}}"#, "x".repeat(513)),
        )
        .unwrap();
        assert!(Profile::load(&path).is_err());
        let _ = fs::remove_file(path);
    }
}
