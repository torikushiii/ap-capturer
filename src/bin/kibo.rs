use std::{
    env, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, bail, ensure};
use ap_capture::{Export, follow_file, replay_file, save_json, write_json};

const USAGE: &str = "Usage: kibo <replay|live> <frames.jsonl> [-o <kibo.json>]\n       kibo listen -o <kibo.json>   (Administrator; Ctrl+C to stop)";

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next();
    if mode.as_ref().and_then(|arg| arg.to_str()) == Some("listen") {
        return listen(args);
    }
    let live = match mode.as_ref().and_then(|arg| arg.to_str()) {
        Some("replay") => false,
        Some("live") => true,
        Some("--help" | "-h") | None => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => bail!("{USAGE}"),
    };
    let source = PathBuf::from(args.next().context(USAGE)?);
    let output = match args.next() {
        Some(flag) if flag == "-o" || flag == "--output" => {
            Some(PathBuf::from(args.next().context(USAGE)?))
        }
        None => None,
        _ => bail!("{USAGE}"),
    };
    ensure!(args.next().is_none(), "{USAGE}");

    let mut stdout = io::stdout().lock();
    let mut publish = |export: &Export| match &output {
        Some(path) => save_json(export, path, Some(&source)),
        None => write_json(&mut stdout, export, !live),
    };

    if live {
        let stop = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::clone(&stop);
        ctrlc::set_handler(move || interrupt.store(true, Ordering::Relaxed))?;
        follow_file(&source, &stop, |export| publish(&export))
    } else {
        publish(&replay_file(&source)?)
    }
}

fn listen(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let output = match args.next() {
        Some(flag) if flag == "-o" || flag == "--output" => {
            PathBuf::from(args.next().context(USAGE)?)
        }
        _ => bail!("{USAGE}"),
    };
    ensure!(args.next().is_none(), "{USAGE}");
    let stop = Arc::new(AtomicBool::new(false));
    let interrupt = Arc::clone(&stop);
    ctrlc::set_handler(move || interrupt.store(true, Ordering::Relaxed))?;
    eprintln!(
        "listening on UDP {}; log in to the game now",
        ap_capture::listener::game_port()
    );
    ap_capture::listener::run(stop, |export| {
        eprintln!("{}", export.summary());
        if let Err(error) = save_json(&export, &output, None) {
            eprintln!("could not save {}: {error:#}", output.display());
        }
        Ok(())
    })
}
