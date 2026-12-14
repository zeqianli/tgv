use crate::settings::invalid_reference_message;
use gv_core::hgvs::HgvsStatus;
use gv_core::prelude::*;
use gv_session::{SessionSocket, ViewerKind};
use gv_viewer::{
    keyboard::KeyboardState,
    keys::Key,
    layout::TrackOrder,
    message::FocusTarget,
    prepare::rows::{TrackRows, track_rows},
    settings::Settings,
    viewer::{Effect, Scene, Viewer, Wake},
    viewport::{PixelScale, Viewport},
};
use std::{collections::HashMap, sync::Arc, thread::JoinHandle, time::Duration};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Input for the viewer, from the window.
#[derive(Debug)]
pub enum WorkerMessage {
    /// Keys for the vim grammar and the command line.
    Keys(Vec<Key>),
    Actions(Vec<gv_viewer::message::Action>),
    /// Text pasted into the window.
    Paste(String),
    /// The track area's new width, in pixels.
    Resize(f64),
}

pub enum WorkerEvent {
    Frame(Arc<Frame>),
    Failed(String),
}

/// Everything the window draws, as of `revision` applied messages.
pub struct Frame {
    /// How many messages the worker has applied. The window drops its prediction of the
    /// viewport once a frame covers every message it sent.
    pub revision: u64,
    pub state: State,
    pub tracks: Arc<TrackRegistry>,
    pub track_order: TrackOrder,
    /// Sidebar labels by track: the file name, with `● ` before tracks with unsaved changes.
    pub track_labels: HashMap<TrackId, String>,
    pub viewport: Viewport<PixelScale>,
    pub track_rows: HashMap<FocusTarget, TrackRows>,
    pub keyboard_state: KeyboardState,
    pub focused: FocusTarget,
    pub hgvs: HgvsStatus,
    pub focus_name: String,
    pub focus_modified: bool,
    pub scene: Scene,
    /// What the window still has to do, in order, since the last frame.
    pub effects: Vec<Effect>,
    pub exit: bool,
}

impl Frame {
    fn new(viewer: &Viewer<PixelScale>, revision: u64, effects: Vec<Effect>) -> Self {
        let track_labels = viewer
            .dataset
            .tracks
            .entries
            .iter()
            .map(|entry| {
                let name = viewer.track_name(entry.id);
                let label = if viewer.dataset.is_modified(entry.id) {
                    format!("● {name}")
                } else {
                    name
                };
                (entry.id, label)
            })
            .collect();
        let region = viewer.region();
        let track_rows = track_rows(
            &viewer.dataset.view,
            &viewer.dataset.tracks,
            &viewer.viewport,
            &region,
        )
        .unwrap_or_else(|error| {
            log::warn!("Failed to count the rows of the tracks: {error}");
            viewer
                .viewport
                .tracks
                .iter()
                .map(|(&target, view)| {
                    (
                        target,
                        TrackRows {
                            layout: view.rows,
                            depth: 0,
                        },
                    )
                })
                .collect()
        });
        Self {
            revision,
            state: viewer.dataset.view.clone(),
            tracks: Arc::clone(&viewer.dataset.tracks),
            track_order: viewer.track_order.clone(),
            track_labels,
            viewport: viewer.viewport.clone(),
            track_rows,
            keyboard_state: viewer.keyboard_state.clone(),
            focused: viewer.focused,
            hgvs: viewer.hgvs.clone(),
            focus_name: viewer.focus_name(),
            focus_modified: matches!(viewer.focused, FocusTarget::Track(id) if viewer.dataset.is_modified(id)),
            scene: viewer.scene.clone(),
            effects,
            exit: viewer.exit,
        }
    }
}

/// The window's end of the worker.
pub struct WorkerHandle {
    sender: UnboundedSender<WorkerMessage>,
    /// Messages sent so far. A frame whose revision reaches it covers all of them.
    pub sent: u64,
    pub thread: JoinHandle<()>,
}

impl WorkerHandle {
    /// Starts the worker on its own thread, and returns its handle and its events.
    pub fn spawn(
        settings: Settings,
        startup_message: Option<String>,
    ) -> (Self, UnboundedReceiver<WorkerEvent>) {
        let (sender, inbox) = unbounded_channel();
        let (events, receiver) = unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("tgv-gui dataset".to_string())
            .spawn(move || {
                // A multi-threaded runtime serves the session socket while the worker loads.
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("the worker starts a Tokio runtime");
                runtime.block_on(run(settings, startup_message, inbox, events));
            })
            .expect("the worker thread starts");
        (
            Self {
                sender,
                sent: 0,
                thread,
            },
            receiver,
        )
    }

    /// Sends a message to the viewer. Messages after the worker stopped are dropped.
    pub fn send(&mut self, message: WorkerMessage) {
        if self.sender.send(message).is_ok() {
            self.sent += 1;
        }
    }
}

/// What woke the worker.
enum Input {
    Message(Option<WorkerMessage>),
    Wake(Wake),
    ClearMessages,
}

async fn open_viewer(
    mut settings: Settings,
    startup_message: Option<String>,
) -> Result<Viewer<PixelScale>, gv_viewer::Error> {
    match Viewer::<PixelScale>::new(settings.clone(), ViewerKind::Gui).await {
        Ok(mut viewer) => {
            if let Some(message) = startup_message {
                viewer.dataset.view.messages = vec![message];
            }
            Ok(viewer)
        }
        Err(error)
            if matches!(
                error,
                gv_viewer::Error::Core(gv_core::Error::ReferenceOpen { .. })
            ) && !matches!(
                settings.core.reference,
                Reference::Hg38 | Reference::NoReference
            ) =>
        {
            let invalid_reference = settings.core.reference.to_string();
            log::warn!("Failed to open reference {invalid_reference}: {error}; defaulting to hg38");
            settings.core.reference = Reference::Hg38;
            match Viewer::<PixelScale>::new(settings, ViewerKind::Gui).await {
                Ok(mut viewer) => {
                    viewer.dataset.view.messages =
                        vec![invalid_reference_message(&invalid_reference)];
                    Ok(viewer)
                }
                Err(fallback_error) => {
                    log::error!(
                        "Failed to open fallback reference hg38 after {invalid_reference} failed: {fallback_error}"
                    );
                    if matches!(
                        fallback_error,
                        gv_viewer::Error::Core(gv_core::Error::ReferenceOpen { .. })
                    ) {
                        Err(error)
                    } else {
                        Err(fallback_error)
                    }
                }
            }
        }
        Err(error) => Err(error),
    }
}

async fn run(
    settings: Settings,
    startup_message: Option<String>,
    mut inbox: UnboundedReceiver<WorkerMessage>,
    events: UnboundedSender<WorkerEvent>,
) {
    let mut viewer = match open_viewer(settings, startup_message).await {
        Ok(viewer) => viewer,
        Err(error) => {
            log::error!("Failed to open the dataset: {error}");
            let _ = events.send(WorkerEvent::Failed(error.to_string()));
            return;
        }
    };
    // Agents reach the viewer through `tgv mcp`; without the socket, the viewer still works.
    let socket = SessionSocket::bind(viewer.session.clone())
        .inspect_err(|e| log::warn!("Agents can't connect to this viewer: {e}"))
        .ok();

    let mut revision = 0;
    let mut started = false;
    let mut message_deadline = (!viewer.dataset.view.messages.is_empty())
        .then(|| tokio::time::Instant::now() + Duration::from_secs(1));
    let publish = |viewer: &mut Viewer<PixelScale>, revision: u64| {
        let effects = viewer.take_effects();
        events
            .send(WorkerEvent::Frame(Arc::new(Frame::new(
                viewer, revision, effects,
            ))))
            .is_ok()
    };
    publish(&mut viewer, revision);

    while !viewer.exit {
        // The select ends before the event is handled, so handling can borrow the viewer.
        let event = tokio::select! {
            message = inbox.recv() => Input::Message(message),
            wake = viewer.next_wake() => Input::Wake(wake),
            _ = async { tokio::time::sleep_until(message_deadline.unwrap()).await }, if message_deadline.is_some() => Input::ClearMessages,
        };
        let previous_messages = viewer.dataset.view.messages.clone();
        let mut input_error = false;
        match event {
            Input::Message(None) | Input::Wake(Wake::Request(None)) => break,
            Input::Message(Some(message)) => {
                // Apply everything already queued, so a burst of input loads once.
                let mut messages = vec![message];
                while let Ok(message) = inbox.try_recv() {
                    messages.push(message);
                }
                for message in messages {
                    revision += 1;
                    if let Err(error) = apply(&mut viewer, &mut started, message).await {
                        log::warn!("Error while handling input: {error}");
                        viewer.dataset.view.messages = vec![format!("{error}")];
                        input_error = true;
                    }
                }
            }
            Input::Wake(wake) => {
                viewer.wake(wake).await;
            }
            Input::ClearMessages => {
                viewer.dataset.view.messages.clear();
            }
        }
        if let Err(error) = viewer.self_correct() {
            log::warn!("Error while correcting the view: {error}");
        }
        if viewer.pending_open.is_some() {
            // The frame shows that the files are opening while this waits.
            if !publish(&mut viewer, revision) {
                break;
            }
            if let Err(error) = viewer.open_pending().await {
                log::warn!("Error while opening files: {error}");
                viewer.dataset.view.messages = vec![format!("{error}")];
            }
        }
        if viewer.dataset.view.messages != previous_messages || input_error {
            message_deadline = (!viewer.dataset.view.messages.is_empty())
                .then(|| tokio::time::Instant::now() + Duration::from_secs(1));
        }
        if !publish(&mut viewer, revision) {
            break;
        }
    }
    drop(socket);
    if let Err(error) = viewer.close().await {
        log::warn!("Error while closing the dataset: {error}");
    }
    log::info!("The dataset worker stopped");
}

/// Applies one message from the window.
async fn apply(
    viewer: &mut Viewer<PixelScale>,
    started: &mut bool,
    message: WorkerMessage,
) -> Result<(), crate::Error> {
    match message {
        WorkerMessage::Keys(keys) => {
            for key in keys {
                let actions = viewer
                    .keyboard_state
                    .handle_key_event(key, &viewer.dataset.view)?;
                viewer.handle(actions).await?;
            }
        }
        WorkerMessage::Actions(actions) => {
            viewer.handle(actions).await?;
        }
        WorkerMessage::Paste(text) => {
            let actions = viewer.keyboard_state.handle_paste(&text);
            viewer.handle(actions).await?;
        }
        WorkerMessage::Resize(width) => {
            if *started {
                viewer.resize(width).await?;
            } else {
                // The startup locus needs the track width, so it waits for the first layout.
                viewer.width = width;
                *started = true;
                if let Err(error) = viewer.start().await {
                    log::warn!("Error while applying initial actions: {error}");
                    if viewer.dataset.view.messages.is_empty() {
                        viewer.dataset.view.messages = vec![format!("{error}")];
                    } else {
                        viewer.dataset.view.messages.push(format!("{error}"));
                    }
                    viewer.self_correct()?;
                    viewer.load_data().await?;
                }
            }
        }
    }
    Ok(())
}
