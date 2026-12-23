use crate::{
    draw::Draw,
    game::Feedback,
    hsv::{Profile, Run},
    map::lanes::turned,
    math::V,
};

const SCORE_SIZE: f32 = 0.26;
const FAILURE_SIZE: f32 = 0.46;
const DURATION: f32 = 0.7;

pub(super) fn render(d: &mut Draw, feedback: &[Feedback], time: f32, rate: f32, hsv: &Profile) {
    if feedback.iter().all(|hit| hit.turn == 0) {
        return render_lane(d, feedback, time, rate, hsv);
    }
    // Text flies along the lane its note came from.
    for hit in feedback {
        let level = Feedback {
            pos: turned(hit.pos, -hit.turn),
            cut_offset: turned(hit.cut_offset, -hit.turn),
            ..*hit
        };
        d.world_panel(
            |v| turned(v, hit.turn),
            |d| render_lane(d, &[level], time, rate, hsv),
        );
    }
}

fn render_lane(d: &mut Draw, feedback: &[Feedback], time: f32, rate: f32, hsv: &Profile) {
    d.score_text(|d, ascent, middle| {
        for hit in feedback {
            let age = (time - hit.t) / rate;
            if !(0.0..DURATION).contains(&age) {
                continue;
            }

            let failure = hit.fault != 0;
            let display = hsv.display(hit);
            if display.runs.is_empty() {
                continue;
            }
            let profile_position = |v: V| V(v.0, v.1, -v.2);
            let fixed = if failure {
                None
            } else {
                display.fixed.map(profile_position)
            };
            let start = if hit.fault == 4 {
                V(hit.pos.0, hit.pos.1, 0.)
            } else {
                fixed.unwrap_or(hit.pos)
            };
            let target = if failure {
                V(if start.0 < 0.0 { -2.0 } else { 2.0 }, 1.3, -15.0)
            } else if fixed.is_some() {
                start
            } else {
                V(start.0, -0.24, -7.55) + profile_position(display.offset)
            };
            let amount = if failure {
                failure_movement(age / DURATION)
            } else {
                score_movement(age / DURATION)
            };
            let center = start.mix(target, amount);
            let size = if failure { FAILURE_SIZE } else { SCORE_SIZE };
            let builtin = hsv.source.is_null();
            let opacity = if failure {
                failure_fade(age / DURATION)
            } else if builtin && hit.total * 10 <= hit.kind.max() * 9 {
                score_fade(age / DURATION) * 0.3
            } else {
                score_fade(age / DURATION)
            };

            let mut lines: Vec<Vec<(&str, &Run)>> = vec![Vec::new()];
            for run in &display.runs {
                let parts: Vec<_> = run.text.split('\n').collect();
                for (index, line) in parts.iter().enumerate() {
                    if !line.is_empty() {
                        lines.last_mut().unwrap().push((line, run));
                    }
                    if index + 1 < parts.len() {
                        lines.push(Vec::new());
                    }
                }
            }

            if lines.len() == 1
                && lines[0].len() == 1
                && lines[0][0].1.baseline == 0.0
                && !lines[0][0].1.underline
            {
                let (text, run) = lines[0][0];
                let run_size = size * run.scale;
                let width = d.measure(text, run_size);
                let mut color = run.color;
                color[3] *= opacity;
                d.text(
                    V(
                        center.0 - width * 0.5,
                        center.1 + run_size * (ascent - middle),
                        center.2,
                    ),
                    run_size,
                    color,
                    text,
                    width + 0.01,
                );
            } else {
                let line_heights: Vec<_> = lines
                    .iter()
                    .map(|line| {
                        line.iter()
                            .map(|(_, run)| size * run.scale)
                            .fold(size, f32::max)
                    })
                    .collect();
                let total_height = line_heights.iter().sum::<f32>();
                let mut top = total_height * 0.5;
                for (line, line_height) in lines.iter().zip(line_heights) {
                    // ChroViewer shares the baseline across differently sized runs.
                    let baseline = top - line_height * 0.8;
                    let width = line
                        .iter()
                        .map(|(text, run)| d.measure(text, size * run.scale))
                        .sum::<f32>();
                    let mut x = center.0 - width * 0.5;
                    for (text, run) in line {
                        let run_size = size * run.scale;
                        let mut color = run.color;
                        color[3] *= opacity;
                        let text_width = d.measure(text, run_size);
                        let y = center.1 + baseline + run.baseline * size;
                        let p = V(x, y + run_size * ascent, center.2);
                        d.text(p, run_size, color, text, text_width + 0.01);
                        if run.underline {
                            let a = V(x, y - run_size * 0.12, center.2);
                            d.bar(a, a + V(text_width, 0., 0.), run_size * 0.055, color);
                        }
                        x += text_width;
                    }
                    top -= line_height;
                }
            }

            if builtin && !failure && hit.accuracy == 15 {
                let mut color = display.runs[0].color;
                color[3] *= opacity;
                let a = V(center.0 - 0.16, center.1 - 0.15, center.2 + 0.01);
                d.bar(a, a + V(0.32, 0., 0.), 0.04, color);
            }
        }
    });
}

fn hermite(from: f32, to: f32, from_slope: f32, to_slope: f32, amount: f32) -> f32 {
    let squared = amount * amount;
    let cubed = squared * amount;
    (2.0 * cubed - 3.0 * squared + 1.0) * from
        + (cubed - 2.0 * squared + amount) * from_slope
        + (-2.0 * cubed + 3.0 * squared) * to
        + (cubed - squared) * to_slope
}

fn score_movement(amount: f32) -> f32 {
    let split = 0.18576352;
    if amount <= split {
        hermite(
            0.0,
            0.62048507,
            3.3401878 * split,
            1.5404444 * split,
            amount / split,
        )
    } else {
        let length = 1.0 - split;
        hermite(
            0.62048507,
            1.0,
            1.5404444 * length,
            0.0,
            (amount - split) / length,
        )
    }
}

fn score_fade(amount: f32) -> f32 {
    if amount < 0.2 {
        let progress = amount / 0.2;
        3.0 * progress.powi(2) - 2.0 * progress.powi(3)
    } else if amount <= 0.40029904 {
        1.0
    } else {
        let progress = (amount - 0.40029904) / (1.0 - 0.40029904);
        1.0 - (3.0 * progress.powi(2) - 2.0 * progress.powi(3))
    }
}

fn failure_movement(amount: f32) -> f32 {
    let split = 0.15881044;
    if amount <= split {
        hermite(
            0.0,
            0.7196346,
            4.5314064 * split,
            1.0496378 * split,
            amount / split,
        )
    } else {
        let length = 1.0 - split;
        hermite(
            0.7196346,
            1.0,
            1.0496378 * length,
            0.0,
            (amount - split) / length,
        )
    }
}

fn failure_fade(amount: f32) -> f32 {
    let split = 0.15138501;
    if amount <= split {
        hermite(0.0, 1.0, 0.0, 0.024424182 * split, amount / split)
    } else {
        let length = 1.0 - split;
        hermite(
            1.0,
            0.0,
            0.024424182 * length,
            0.0,
            (amount - split) / length,
        )
        .max(0.0)
    }
}
