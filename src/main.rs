#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::Arc;
use subflow::app::SubFlowApp;
use subflow::cli::{parse_launch_args, try_run_internal_helper_args};

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Fast-path internal non-GUI helpers (e.g., non-TTY interactive rebase sequence/message editor)
    // before GPU/viewport initialization so they complete in <5ms with zero window flash.
    if let Some(res) = try_run_internal_helper_args(&args) {
        return match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("SubFlow internal helper error: {err}");
                ExitCode::FAILURE
            }
        };
    }

    let intent = parse_launch_args(&args);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SubFlow — Git Submodules & Foreach")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([900.0, 580.0]);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    match eframe::run_native(
        "SubFlow",
        options,
        Box::new(move |cc| Ok(Box::new(SubFlowApp::new_with_intent(cc, intent)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("SubFlow failed to start: {err}");
            ExitCode::FAILURE
        }
    }
}
