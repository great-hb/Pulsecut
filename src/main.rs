#![cfg_attr(not(test), windows_subsystem = "windows")]
mod app;
mod audio;
mod bc7;
mod bsor;
mod camera;
mod controllers;
mod counters;
mod covers;
mod draw;
mod game;
mod hsv;
mod http;
mod hub;
mod library;
mod map;
mod math;
mod online;
mod ost;
mod process;
mod ratings;
mod replay;
mod saber;
mod saber_material;
mod saber_settings;
mod scene;
mod unity;
mod xr;
use crate::{
    app::{App, Control},
    draw::Window,
    math::Pose,
};
use anyhow::{bail, ensure, Result};
use std::{
    cell::RefCell,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    #[cfg(not(test))]
    if std::env::args_os().len() > 1 {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(pid: u32) -> i32;
            fn GetStdHandle(id: i32) -> isize;
        }
        unsafe {
            if matches!(GetStdHandle(-11), 0 | -1) {
                AttachConsole(u32::MAX);
            }
        }
    }
    run()
}

fn run() -> Result<()> {
    let mut root = library::default_levels();
    let mut saber: Option<PathBuf> = None;
    let mut profile: Option<PathBuf> = None;
    let (mut mode, mut check, mut scan, mut xr_check) = (None, false, false, false);
    let mut snapshot = None;
    let mut preview = None;
    let mut samples = None;
    let mut bench = false;
    let mut motion = None;
    let mut verify_files = None;
    let mut watch = None;
    let mut page = None;
    let mut report = None;
    let mut traces = None;
    let mut trace_report = None;
    let mut scores = None;
    let mut score_report = None;
    let mut settings = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| anyhow::anyhow!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--import-easyoffset" => return controllers::import(std::path::Path::new(&value()?)),
            "--controllers" => settings = true,
            "--replay" => watch = Some(replay::Movie::load(std::path::Path::new(&value()?))?),
            "--boards" => {
                page = Some(match value()?.as_str() {
                    "local" => 0,
                    "bl" => 1,
                    "ss" => 2,
                    "acc" | "accsaber" => hub::ACC,
                    "hb" | "hitbloq" => hub::HB,
                    "replays" => hub::REPLAYS,
                    _ => bail!("Expected local, bl, ss, acc, hb, or replays"),
                })
            }
            "--motion-report" => report = Some(PathBuf::from(value()?)),
            "--stress-samples" => {
                let seed = value()?.parse::<u32>()?;
                ensure!(seed > 0, "Expected a nonzero stress seed");
                let test = value()?;
                let path = PathBuf::from(value()?);
                return match test.as_str() {
                    "collision" => game::collision_checks::generate(&path, seed),
                    "height" => game::movement::heights(&path, seed),
                    "saber" => game::movement::generate(&path, seed),
                    _ => bail!("Expected collision, height or saber"),
                };
            }
            "--mod-test-samples" => {
                return game::mod_checks::generate(std::path::Path::new(&value()?))
            }
            "--collision-test-samples" => {
                return game::collision_checks::generate(std::path::Path::new(&value()?), 0)
            }
            "--score-test-samples" => {
                return game::score_checks::generate(std::path::Path::new(&value()?))
            }
            "--height-test-samples" => {
                return game::movement::heights(std::path::Path::new(&value()?), 0)
            }
            "--saber-test-samples" => {
                return game::movement::generate(std::path::Path::new(&value()?), 0)
            }
            "--movement-samples" => {
                return game::trace::movement_samples(
                    std::path::Path::new(&value()?),
                    std::path::Path::new(&value()?),
                );
            }
            "--verify-traces" => traces = Some(PathBuf::from(value()?)),
            "--trace-report" => trace_report = Some(PathBuf::from(value()?)),
            "--verify-motion" => motion = Some(PathBuf::from(value()?)),
            "--verify-replays" => verify_files = Some(PathBuf::from(value()?)),
            "--verify-scores" => scores = Some(PathBuf::from(value()?)),
            "--score-report" => score_report = Some(PathBuf::from(value()?)),
            "--vr" => mode = Some(true),
            "--desktop" => mode = Some(false),
            "--levels" => root = value()?.into(),
            "--saber" => saber = Some(value()?.into()),
            "--hsv" => profile = Some(value()?.into()),
            "--xr-check" => xr_check = true,
            "--benchmark" => bench = true,
            "--msaa" => {
                let n = value()?.parse::<u8>()?;
                ensure!(matches!(n, 0 | 2 | 4 | 8), "MSAA must be 0, 2, 4 or 8");
                samples = Some(n);
            }
            "--check" => check = true,
            "--scan" => scan = true,
            "--snapshot" => snapshot = Some(PathBuf::from(value()?)),
            "--preview" => preview = Some(value()?.parse::<f32>()?),
            "--help" | "-h" => {
                println!("Pulsecut starts in VR. Use --desktop for desktop play.");
                println!("pulsecut --height-test-samples NEW_BINARY_FILE");
                println!("pulsecut --stress-samples SEED collision|height|saber NEW_BINARY_FILE");
                println!("pulsecut --saber-test-samples NEW_BINARY_FILE");
                println!("pulsecut --score-test-samples NEW_FILE");
                println!("pulsecut --mod-test-samples NEW_FILE");
                println!("pulsecut --collision-test-samples NEW_FILE");
                println!("pulsecut --verify-scores FILE_OR_DIR [--score-report NEW_FILE]");
                println!("pulsecut --movement-samples TRACE NEW_BINARY_FILE");
                println!("pulsecut --import-easyoffset FILE | --controllers [--vr]");
                println!(
                    "pulsecut --verify-traces FILE_OR_DIR [--levels DIR] [--trace-report NEW_FILE]"
                );
                println!("pulsecut [--vr] [--msaa 0|2|4|8] [--levels DIR] [--saber FILE] [--hsv FILE] [--replay FILE | --boards local|bl|ss|acc|hb|replays] [--check | --scan | --xr-check | --benchmark | --verify-replays FILE_OR_DIR | --verify-scores FILE_OR_DIR | --verify-motion FILE_OR_DIR [--motion-report FILE] | --snapshot FILE [--preview SECONDS]]");
                return Ok(());
            }
            _ => bail!("unknown argument {arg}"),
        }
    }
    if let Some(path) = scores {
        ensure!(
            traces.is_none()
                && trace_report.is_none()
                && report.is_none()
                && motion.is_none()
                && verify_files.is_none(),
            "Choose one verification mode"
        );
        return game::verify::run(&path, score_report.as_deref());
    }
    ensure!(
        score_report.is_none(),
        "--score-report requires --verify-scores"
    );
    if let Some(path) = traces {
        ensure!(
            report.is_none() && motion.is_none() && verify_files.is_none(),
            "Choose one verification mode"
        );
        return game::trace::run(&path, &root, trace_report.as_deref());
    }
    ensure!(
        trace_report.is_none(),
        "--trace-report requires --verify-traces"
    );
    if let Some(path) = motion {
        return game::verify::motion(&path, &root, report.as_deref());
    }
    ensure!(report.is_none(), "--motion-report requires --verify-motion");
    if let Some(path) = verify_files {
        return replay::verify_files(&path, &root);
    }
    ensure!(
        usize::from(watch.is_some()) + usize::from(page.is_some()) + usize::from(settings) <= 1,
        "Choose a replay, controller settings or a leaderboard"
    );
    let requested_movie = watch.is_some();
    let requested_board = page.is_some();
    let needs_chart = !matches!(page, Some(hub::REPLAYS));
    if check || scan {
        if let Some(profile) = &profile {
            hsv::Profile::load(profile)?;
            println!("Loaded HSV {}", profile.display());
        }
        return library::check(&root, saber.as_deref(), scan);
    }
    let vr = mode.unwrap_or(!bench && snapshot.is_none() && !xr_check);
    if vr && std::env::args_os().len() == 1 {
        std::env::set_current_dir(std::env::current_exe()?.parent().unwrap())?;
    }
    ensure!(
        !(vr && (bench || snapshot.is_some())),
        "Snapshots and benchmarks use the desktop camera"
    );
    let mut w = Window::new(vr || snapshot.is_some() || bench || xr_check)?;
    if xr_check {
        let xr = xr::Xr::new()?;
        println!(
            "OpenXR stereo session initialized | {} | {} | {} | floor {}",
            xr.device.headset,
            xr.device.runtime,
            xr.device.platform(),
            xr.floor_source()
        );
        return Ok(());
    }
    let mut headset = if vr {
        Some(xr::Xr::new().map_err(|err| {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::fs::write(
                    exe.with_file_name("Pulsecut-XR.log"),
                    format!("OpenXR startup failed. {err:#}\n"),
                );
            }
            err
        })?)
    } else {
        None
    };
    let mut app = App::new(root, saber, profile, vr)?;
    if let Some(samples) = samples {
        app.draw.samples = samples;
    }
    app.interactive = snapshot.is_none() && !bench;
    if settings {
        app.open_controllers();
    }
    let mut last = ([false; 2], false, 0, 0);
    let mut showing = false;
    let mut repeat = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(180);
    while app.running && w.poll() {
        if app.ready() || !needs_chart {
            if let Some(m) = watch.take() {
                app.queue_movie(m)?;
            }
            if let Some(tab) = page.take() {
                app.show_hub(tab, 0);
            }
        }
        if let Some(xr) = &mut headset {
            app.prepare_frame();
            // Freeze the transform for input and both eyes at the same display time.
            xr.set_view(app.view_transform(), std::mem::take(&mut app.restore_floor));
            let cell = RefCell::new(&mut app);
            let running = xr.frame(
                |runtime, hands, head, b| {
                    let axis = |v: f32| if v.abs() > 0.65 { v.signum() as i32 } else { 0 };
                    // The library uses continuous vertical input. Secondary menus
                    // still use discrete steps for tabs and pages.
                    let (x, y) = if b.x.abs() > b.y.abs() {
                        (axis(b.x), 0)
                    } else {
                        (0, axis(b.y))
                    };
                    let step = (x, y) != (last.2, last.3) || Instant::now() >= repeat;
                    if step {
                        let delay = if (x, y) != (last.2, last.3) { 350 } else { 125 };
                        repeat = Instant::now() + Duration::from_millis(delay);
                    }
                    let ctl = Control {
                        touch: runtime.touch_hands(),
                        grips: b.grips,
                        grip_tracked: b.grip_tracked,
                        head_tracked: b.head_tracked,
                        stick_hand: b.stick_hand,
                        stick: [b.x, b.y],
                        held: b.select,
                        select: std::array::from_fn(|i| b.select[i] && !last.0[i]),
                        back: b.back && !last.1,
                        dx: if step { x } else { 0 },
                        dy: if step { y } else { 0 },
                        scroll: if b.y.abs() >= b.x.abs() { b.y } else { 0. },
                    };
                    last = (b.select, b.back, x, y);
                    let mut game = cell.borrow_mut();
                    game.sync_device(&runtime.device);
                    game.update_frame(&w, hands, head, ctl, Some(runtime));
                    // Gameplay already drained contact pulses. Send menu feedback too.
                    game.feedback.dispatch(runtime);
                },
                |eye, fov, width, height, destination| {
                    cell.borrow()
                        .draw
                        .render_to(eye, fov, width, height, destination);
                },
            )?;
            if !running {
                break;
            }
            let show = app.spectating();
            if show {
                app.desktop(&w);
                w.swap();
            }
            if show != showing {
                w.show_spectator(show);
                showing = show;
            }
        } else {
            app.update(&w, [None; 2], Pose::default(), Control::default());
            if bench {
                ensure!(
                    Instant::now() < deadline,
                    "waiting for chart. {}",
                    app.status()
                );
                if !app.ready() {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                app.benchmark(&w, preview);
                break;
            }
            if let Some(path) = &snapshot {
                ensure!(
                    Instant::now() < deadline,
                    "waiting for chart. {}",
                    app.status()
                );
                if requested_movie && app.hub_ready() && !app.watching() && app.ready() {
                    bail!("Replay could not start. {}", app.board_status())
                }
                if (needs_chart && !app.ready())
                    || preview.is_none() && app.loading_covers()
                    || requested_board && !app.hub_ready()
                    || requested_movie && !app.watching()
                {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                if requested_movie {
                    app.movie_snapshot(preview.unwrap_or(0.))?
                } else if let Some(t) = preview {
                    app.preview(t)
                }
                app.desktop(&w);
                w.snapshot(path)?;
                println!("Saved {}", path.display());
                break;
            }
            app.desktop(&w);
            w.swap();
        }
    }
    Ok(())
}
