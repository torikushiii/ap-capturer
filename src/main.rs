#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{
    cell::RefCell,
    env,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use anyhow::Context as _;
use ap_capture::{CoverageStatus, Export, replay_file, save_json};
use zgx::theme::Appearance;
use zgx_desktop::{
    Application, FileDialogOptions, FileDialogs, FileFilter, TaskSpawner, WindowContext,
    WindowOptions,
};
use zgx_script::{ScriptHost, Shared, Str, Value};

const UI_SCRIPT: &str = include_str!("ui/app.luau");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let initial_file = env::args_os().nth(1).map(PathBuf::from);
    Application::new()
        .window(WindowOptions {
            title: "AP Capture".into(),
            width: 580.,
            height: 250.,
            min_size: Some((500., 235.)),
            ..Default::default()
        })
        .run(move |cx| mount(cx, initial_file.clone()))
}

#[derive(Clone)]
struct App {
    dialogs: FileDialogs,
    tasks: TaskSpawner,
    can_export: Shared,
    source_path: Shared,
    following: Shared,
    notice: Shared,
    export_feedback: Shared,
    reader: Rc<RefCell<Reader>>,
}

#[derive(Default)]
struct Reader {
    generation: u64,
    stop: Option<Arc<AtomicBool>>,
    source: Option<PathBuf>,
    snapshot: Arc<Export>,
}

enum ReaderEvent {
    Snapshot(Arc<Export>),
    Updated,
    Finished(Result<(), String>),
}

impl App {
    fn cancel_reader(&self) {
        let mut reader = self.reader.borrow_mut();
        if let Some(stop) = reader.stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        reader.generation += 1;
        drop(reader);
        self.following.set(false.into());
    }

    fn stop_listener(&self) {
        let reader = self.reader.borrow();
        if let Some(stop) = &reader.stop {
            stop.store(true, Ordering::Relaxed);
        }
        drop(reader);
        self.set_notice("Stopping listener...");
    }

    fn set_notice(&self, message: impl Into<Str>) {
        self.notice.set(Value::Str(message.into()));
    }

    fn start_listener(&self) {
        self.cancel_reader();
        let stop = Arc::new(AtomicBool::new(false));
        let generation = {
            let mut reader = self.reader.borrow_mut();
            reader.stop = Some(Arc::clone(&stop));
            reader.source = None;
            reader.generation
        };
        self.source_path.set("Live capture · UDP 32001".into());
        self.following.set(true.into());
        self.set_notice(
            "Waiting for bag data. Log in to the game now; if it is already logged in, \
             return to the title screen and log in again.",
        );
        self.export_feedback.set("".into());
        self.set_snapshot(Arc::new(Export::default()));

        let latest = Arc::new(Mutex::new(None::<Export>));
        let (sender, receiver) = async_channel::bounded(1);
        let slot = Arc::clone(&latest);
        let started = thread::Builder::new()
            .name("udp-listener".into())
            .spawn(move || {
                let publish = |export| {
                    if let Ok(mut slot) = slot.lock() {
                        *slot = Some(export);
                    }
                    let _ = sender.try_send(ReaderEvent::Updated);
                    Ok(())
                };
                let result = ap_capture::listener::run(stop, publish);
                let _ = sender.send_blocking(ReaderEvent::Finished(
                    result.map_err(|error| format!("{error:#}")),
                ));
            });
        if let Err(error) = started {
            self.cancel_reader();
            self.set_notice(format!("Could not start listener: {error}"));
            return;
        }

        let app = self.clone();
        self.tasks.spawn(async move {
            while let Ok(event) = receiver.recv().await {
                if app.reader.borrow().generation != generation {
                    break;
                }
                match event {
                    ReaderEvent::Snapshot(_) => {}
                    ReaderEvent::Updated => {
                        let Some(snapshot) = latest.lock().ok().and_then(|mut slot| slot.take())
                        else {
                            continue;
                        };
                        let snapshot = Arc::new(snapshot);
                        let stopping = app
                            .reader
                            .borrow()
                            .stop
                            .as_ref()
                            .is_some_and(|stop| stop.load(Ordering::Relaxed));
                        if !stopping {
                            app.set_notice(snapshot.summary());
                        }
                        app.set_snapshot(snapshot);
                    }
                    ReaderEvent::Finished(result) => {
                        app.cancel_reader();
                        app.set_notice(result.err().unwrap_or_else(|| "Listener stopped".into()));
                        break;
                    }
                }
            }
        });
    }

    fn start_replay(&self, path: PathBuf) {
        self.cancel_reader();
        let generation = {
            let mut reader = self.reader.borrow_mut();
            reader.source = Some(path.clone());
            reader.generation
        };
        self.source_path
            .set(Value::from(path.to_string_lossy().as_ref()));
        self.set_notice("Reading replay");
        self.export_feedback.set("".into());
        self.set_snapshot(Arc::new(Export::default()));

        let (sender, receiver) = async_channel::bounded(1);
        let started = thread::Builder::new()
            .name("frame-reader".into())
            .spawn(move || {
                let publish = |export| {
                    sender
                        .send_blocking(ReaderEvent::Snapshot(Arc::new(export)))
                        .context("reader closed")
                };
                let result = replay_file(&path).and_then(publish);
                let _ = sender.send_blocking(ReaderEvent::Finished(
                    result.map_err(|error| format!("{error:#}")),
                ));
            });
        if let Err(error) = started {
            self.cancel_reader();
            self.set_notice(format!("Could not start reader: {error}"));
            return;
        }

        let app = self.clone();
        self.tasks.spawn(async move {
            while let Ok(event) = receiver.recv().await {
                if app.reader.borrow().generation != generation {
                    break;
                }
                match event {
                    ReaderEvent::Snapshot(snapshot) => app.set_snapshot(snapshot),
                    ReaderEvent::Updated => {}
                    ReaderEvent::Finished(result) => {
                        app.cancel_reader();
                        let loaded =
                            || format!("Replay loaded. {}", app.reader.borrow().snapshot.summary());
                        app.set_notice(result.err().unwrap_or_else(loaded));
                        break;
                    }
                }
            }
        });
    }

    fn set_snapshot(&self, snapshot: Arc<Export>) {
        let can_export =
            snapshot.promilia.coverage.pet_individuals.status == CoverageStatus::Observed;
        self.reader.borrow_mut().snapshot = snapshot;
        self.can_export.set(can_export.into());
    }

    fn choose_export(&self) {
        let app = self.clone();
        self.tasks.spawn(async move {
            let options = FileDialogOptions::new("Export Kibo bag")
                .file_name("kibo.json")
                .filter(FileFilter::new("JSON", ["json"]));
            let destination = match app.dialogs.save_file(options).await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(error) => {
                    app.export_feedback
                        .set(Value::Str(error.to_string().into()));
                    return;
                }
            };
            let (source, snapshot, generation) = {
                let reader = app.reader.borrow();
                (
                    reader.source.clone(),
                    Arc::clone(&reader.snapshot),
                    reader.generation,
                )
            };
            let (sender, receiver) = async_channel::bounded(1);
            let started = thread::Builder::new()
                .name("kibo-export".into())
                .spawn(move || {
                    let notice = match save_json(&snapshot, &destination, source.as_deref()) {
                        Ok(()) => format!("Exported to {}", destination.display()),
                        Err(error) => format!("Export failed: {error:#}"),
                    };
                    let _ = sender.send_blocking(notice);
                });
            if let Err(error) = started {
                app.export_feedback.set(Value::Str(
                    format!("Could not start export: {error}").into(),
                ));
            } else if let Ok(notice) = receiver.recv().await
                && app.reader.borrow().generation == generation
            {
                app.export_feedback.set(Value::Str(notice.into()));
            }
        });
    }
}

fn mount(cx: &mut WindowContext, initial_file: Option<PathBuf>) {
    cx.window.set_theme(Some(Appearance::Dark));
    let host = ScriptHost::inline(&cx.ui.runtime, "src/ui/app.luau", UI_SCRIPT).error_banner(true);
    let app = App {
        dialogs: cx.dialogs.clone(),
        tasks: cx.tasks.clone(),
        can_export: host.shared("can_export", false),
        source_path: host.shared("source_path", ""),
        following: host.shared("following", false),
        notice: host.shared(
            "notice",
            "Start the listener before logging in to the game.",
        ),
        export_feedback: host.shared("export_feedback", ""),
        reader: Rc::default(),
    };

    host.action("start_listener", {
        let app = app.clone();
        move |_| app.start_listener()
    });
    host.action("stop_live", {
        let app = app.clone();
        move |_| app.stop_listener()
    });
    host.action("export_json", {
        let app = app.clone();
        move |_| app.choose_export()
    });
    register_bag_json(&host, Rc::clone(&app.reader));

    let loaded = host.reload().is_ok();
    cx.render(host.view());
    let closed = app.clone();
    cx.on_closed(move || closed.cancel_reader());
    if loaded && let Some(path) = initial_file {
        app.start_replay(path);
    }
}

fn register_bag_json(host: &ScriptHost, reader: Rc<RefCell<Reader>>) {
    host.function("bag_json", move |_| {
        match serde_json::to_string_pretty(reader.borrow().snapshot.as_ref()) {
            Ok(json) => Value::Str(json.into()),
            Err(_) => Value::Nil,
        }
    });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use zgx_script::testing::TestApp;

    use super::*;

    #[test]
    fn copy_json_copies_the_exported_bag() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frames-6517.jsonl");
        let snapshot = Arc::new(replay_file(&path)?);
        let expected = serde_json::to_value(&*snapshot)?;
        let reader = Rc::new(RefCell::new(Reader {
            snapshot,
            ..Reader::default()
        }));
        let mut app = TestApp::with_desktop(|runtime| {
            zgx::theme::Themes::of(runtime)
                .set(zgx::theme::LIGHT)
                .expect("built-in light theme");
            let host = ScriptHost::inline(runtime, "src/ui/app.luau", UI_SCRIPT);
            host.shared("can_export", true);
            register_bag_json(&host, reader);
            host
        });

        let theme = app.ui.theme();
        assert_eq!(theme.current().as_ref(), "ap-capture-charcoal");
        for (token, gray) in [
            (zgx::theme::tok::SURFACE_SUNKEN, 0x10),
            (zgx::theme::tok::SURFACE_BASE, 0x19),
            (zgx::theme::tok::ACCENT, 0xe4),
        ] {
            assert_eq!(
                theme.get(token),
                zgx::theme::TokenValue::Color(zgx::scene::Color(gray, gray, gray, 255))
            );
        }
        for id in ["start-listener", "copy-json", "export-json"] {
            assert_eq!(app.bounds(id).height, 28.0, "{id}");
        }
        app.click("copy-json");
        let clipboard = app.desktop.as_ref().expect("test desktop").clipboard();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&clipboard)?,
            expected
        );
        Ok(())
    }
}
