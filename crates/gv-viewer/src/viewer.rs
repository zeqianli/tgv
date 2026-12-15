use crate::message::{
    EditAction, InputAction, InteractionAction, NavigationAction, SessionAction, TrackAction,
};

use crate::{
    command::Command,
    jumps::{JumpList, ViewPoint},
    keyboard::{InputMode, KeyboardState},
    keys::Mode,
    layout::{AreaType, RenderEvent, TrackOrder},
    menu::{self, MenuItem},
    message::{
        Action, AlignmentOptionUpdate, Anchor, ColumnSpan, ContextMenuTarget, CursorAfter,
        Direction, FocusMove, FocusTarget, Motion, Operator, UiAction,
    },
    popup::TextPopup,
    prepare::rows,
    session::SessionFile,
    settings::Settings,
    viewport::{RowLayout, Scale, TrackView, Viewport},
};
use gv_core::{
    bed::BedEditKind,
    gene::GeneSchema,
    hgvs::{Engine, GenomicSpan, HgvsError, HgvsStatus},
    message::{AlignmentDisplayOption, FeatureSource, Movement, Zoom},
    prelude::*,
    settings::file_name,
    tracks::TrackService,
};
use gv_session::{
    BedWrite, Dataset, InspectInterval, NavigateRequest, Request, Requests, Session, SessionHandle,
    ViewRequest, ViewState, ViewerInfo, ViewerKind,
};
use itertools::Itertools;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::{Instant, SystemTime},
};
use tokio::sync::mpsc;

const NO_ACTIVE_SESSION_MESSAGE: &str = "No active session. Use :ws NAME or :ws PATH to save.";

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum Scene {
    Main,
    ContigList,
}

/// Something only the front end can do, left by the viewer after it applies actions.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// An action that changes the front end's own layout or widgets.
    Ui(UiAction),
    /// Shows a context menu at a point on the screen.
    ShowContextMenu {
        items: Vec<MenuItem>,
        anchor: Anchor,
    },
    /// Shows a text popup over the view.
    ShowPopup(TextPopup),
    /// File tracks were added, removed, or reordered. The front end rebuilds its layout from
    /// `Viewer::track_order`, and forgets pointer state that names tracks.
    TracksChanged,
    RowsChanged(FocusTarget),
    /// The scene changed, so pointer state from the old scene is stale.
    SceneChanged,
}

pub enum Wake {
    Request(Option<Request>),
    HgvsLoaded(Result<Arc<Engine>, HgvsError>),
}

/// Files to open after the next frame, and where their tracks go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOpen {
    pub paths: Vec<String>,
    /// The position in the display order. `None` adds the tracks after the others.
    pub position: Option<usize>,
}

pub struct Viewer<Z: Scale> {
    pub exit: bool,
    /// Which front end shows the viewer, as agents see it.
    pub kind: ViewerKind,
    /// When the viewer started, so agents can tell viewers apart.
    started: SystemTime,

    /// The displayed dataset. The view state holds what is drawn; agent requests use its
    /// separate query state.
    pub dataset: Dataset,
    pub settings: Settings,
    pub keyboard_state: KeyboardState,

    pub viewport: Viewport<Z>,
    /// The width of the track area, in the front end's units. Zero until the front end lays
    /// out its screen.
    pub width: f64,
    pub jumps: JumpList<Z>,
    /// What word motions, insert mode, and `:w` act on. Normal mode scrolls the focused track.
    pub focused: FocusTarget,
    /// File tracks in display order. The registry stays in ID order for lookups, so the order
    /// lives here.
    pub track_order: TrackOrder,
    /// The track that the track menu's "Paste" copies. Copying only remembers the track, so a
    /// paste takes its features as they are then.
    pub track_clipboard: Option<TrackId>,
    /// Whether to say, the first time insert mode starts, that the terminal can't tell
    /// Shift-Backspace from Backspace.
    pub warn_shift_backspace: bool,
    /// Whether the last action was a typing edit (`Space`, `Backspace`, or `Shift-Backspace`),
    /// so the next one joins its undo step.
    edit_typing: bool,
    /// Files from `:e` or a drop. They open after the next frame, which shows that
    /// they are opening.
    pub pending_open: Option<PendingOpen>,

    /// Sends requests to this viewer, for agents and tests.
    pub session: SessionHandle,
    requests: Requests,
    pub hgvs: HgvsStatus,
    hgvs_sender: mpsc::UnboundedSender<Result<Arc<Engine>, HgvsError>>,
    hgvs_loaded: mpsc::UnboundedReceiver<Result<Arc<Engine>, HgvsError>>,
    pending_hgvs_search: Option<(String, String)>,

    pub scene: Scene,

    /// What the front end still has to do, in order. See [`Viewer::take_effects`].
    effects: Vec<Effect>,
}

impl<Z: Scale> Viewer<Z> {
    pub async fn new(settings: Settings, kind: ViewerKind) -> Result<Self, crate::Error> {
        let viewer_init_started = Instant::now();

        // Gather resources before initializing the state.
        log::info!(
            "Initializing the viewer with session {:?}",
            settings.session_path
        );

        let mut dataset = Dataset::new(settings.core.clone(), settings.files.clone()).await?;
        let focus = dataset.view.default_focus(&mut dataset.repository).await?;

        let zoom = settings
            .zoom
            .map_or_else(Z::default, Z::from_bases_per_unit);
        let track_order = TrackOrder::from_registry(&dataset.tracks);
        let viewport = Viewport::new(
            focus,
            zoom,
            track_order
                .ids
                .iter()
                .map(|&id| FocusTarget::Track(id))
                .chain([FocusTarget::Reference])
                .map(|target| (target, default_track_view(&dataset.tracks, target)))
                .collect::<HashMap<_, _>>(),
        );
        log::info!(
            "Viewer state initialized: reference={} contigs={} alignment_tracks={} variant_tracks={} bed_tracks={} default_focus={:?} initial_zoom={:?} elapsed_ms={}",
            settings.core.reference,
            dataset.view.contig_header.contigs.len(),
            dataset.view.alignments.len(),
            dataset.view.variants.len(),
            dataset.view.bed_intervals.len(),
            viewport.focus,
            viewport.zoom,
            viewer_init_started.elapsed().as_millis(),
        );

        let (session, requests) = Session::channel();
        let (hgvs_sender, hgvs_loaded) = mpsc::unbounded_channel();
        let mut viewer = Self {
            exit: false,
            kind,
            started: SystemTime::now(),
            dataset,
            viewport,
            width: 0.0,
            jumps: JumpList::default(),
            // The reference has the focus at startup, so word motions move between exons.
            // Without reference rows, the first file track has it instead.
            focused: FocusTarget::Reference,
            track_order,
            track_clipboard: None,
            warn_shift_backspace: false,
            edit_typing: false,
            pending_open: None,
            session,
            requests,
            hgvs: HgvsStatus::probe(&settings.core.reference, &settings.core.cache_dir),
            hgvs_sender,
            hgvs_loaded,
            pending_hgvs_search: None,
            settings,
            keyboard_state: KeyboardState::default(),
            scene: Scene::Main,
            effects: Vec::new(),
        };
        viewer.ensure_focus_in_order();
        Ok(viewer)
    }

    /// Applies the startup actions once the front end has set the track width. The startup
    /// locus is where history begins, not a jump to return from.
    pub async fn start(&mut self) -> Result<Vec<RenderEvent>, crate::Error> {
        let render_events = self.handle(self.settings.initial_actions.clone()).await?;
        self.jumps = JumpList::default();
        self.self_correct()?;
        Ok(render_events)
    }

    /// Takes what the front end still has to do after the last calls, in order.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Keeps the viewport within the focused contig.
    pub fn self_correct(&mut self) -> Result<(), crate::Error> {
        let contig_length = self.dataset.view.contig_length(&self.viewport.focus)?;
        self.viewport.self_correct(self.width, contig_length);
        Ok(())
    }

    /// Sets the track area's width after the front end's layout changed, and loads the region
    /// that is now shown.
    pub async fn resize(&mut self, width: f64) -> Result<(), crate::Error> {
        if width == self.width {
            return Ok(());
        }
        self.width = width;
        self.self_correct()?;
        self.load_data().await
    }

    /// The region shown in the track area.
    pub fn region(&self) -> Region {
        self.viewport.region(self.width)
    }

    /// Waits for the next session request.
    pub async fn next_request(&mut self) -> Option<Request> {
        self.requests.recv().await
    }

    pub async fn next_wake(&mut self) -> Wake {
        tokio::select! {
            request = self.requests.recv() => Wake::Request(request),
            Some(loaded) = self.hgvs_loaded.recv() => Wake::HgvsLoaded(loaded),
        }
    }

    pub async fn wake(&mut self, wake: Wake) -> Option<Vec<RenderEvent>> {
        match wake {
            Wake::Request(request) => Some(self.serve(request?).await),
            Wake::HgvsLoaded(loaded) => {
                Some(self.hgvs_loaded(loaded).await.unwrap_or_else(|error| {
                    self.dataset.view.messages = vec![error.to_string()];
                    vec![RenderEvent::Area(AreaType::Error)]
                }))
            }
        }
    }

    fn load_hgvs(&mut self) {
        if !matches!(self.hgvs, HgvsStatus::Idle) {
            return;
        }
        self.hgvs = HgvsStatus::Loading;
        let reference = self.settings.core.reference.clone();
        let cache_dir = self.settings.core.cache_dir.clone();
        let sender = self.hgvs_sender.clone();
        log::info!("Loading HGVS data for {reference}");
        std::thread::spawn(move || {
            let started = Instant::now();
            let loaded = Engine::load(&reference, &cache_dir).map(Arc::new);
            if let Ok(engine) = &loaded {
                let _ = engine.annotate("chr1", 1_000_000, "G", "A", &HashSet::new());
            }
            log::info!(
                "HGVS data loaded: ok={} elapsed_ms={}",
                loaded.is_ok(),
                started.elapsed().as_millis()
            );
            let _ = sender.send(loaded);
        });
    }

    async fn hgvs_loaded(
        &mut self,
        loaded: Result<Arc<Engine>, HgvsError>,
    ) -> Result<Vec<RenderEvent>, crate::Error> {
        self.hgvs = match loaded {
            Ok(engine) => HgvsStatus::Ready(engine),
            Err(error) => {
                log::warn!("Failed to load HGVS data: {error}");
                HgvsStatus::Failed(error)
            }
        };
        match self.pending_hgvs_search.take() {
            Some((accession, description)) => Ok(self
                .handle(vec![Action::Navigate(NavigationAction::Hgvs {
                    accession,
                    description,
                })])
                .await?),
            None => Ok(Vec::new()),
        }
    }

    async fn resolve_hgvs_search(
        &mut self,
        engine: &Engine,
        accession: String,
        description: &str,
    ) -> Result<GenomicSpan, crate::Error> {
        let is_accession = ["NC_", "NT_", "NW_", "NM_", "NR_", "XM_", "XR_", "ENST"]
            .iter()
            .any(|prefix| accession.starts_with(prefix));
        let accession = if is_accession {
            accession
        } else {
            let rows = self
                .dataset
                .repository
                .track_service_checked()?
                .query_gene_name(
                    &self.dataset.view.reference,
                    &accession,
                    &self.dataset.view.contig_header,
                )
                .await?;
            rows.column(GeneSchema::ID)?
                .str()?
                .get(0)
                .map(str::to_owned)
                .ok_or_else(|| {
                    gv_core::Error::ValueError(format!(
                        "{accession} has no RefSeq Select transcript."
                    ))
                })?
        };
        Ok(engine.locate(&accession, description)?)
    }

    /// Serves the next session request, for hosts that drive the viewer without an event loop.
    pub async fn serve_next_request(&mut self) -> Vec<RenderEvent> {
        match self.requests.recv().await {
            Some(request) => self.serve(request).await,
            None => Vec::new(),
        }
    }

    /// Serves a session request and returns the areas to redraw.
    pub async fn serve(&mut self, request: Request) -> Vec<RenderEvent> {
        match request {
            Request::Data(request) => {
                self.dataset.serve(request).await;
                Vec::new()
            }
            Request::LoadDataset(_, reply) => {
                reply.respond(Err(gv_session::Error::DatasetFixed));
                Vec::new()
            }
            Request::View(request) => self.serve_view(request).await,
            // The user decides when the viewer quits.
            Request::Shutdown => Vec::new(),
        }
    }

    /// Serves a view request by translating it into actions and applying them like input.
    async fn serve_view(&mut self, request: ViewRequest) -> Vec<RenderEvent> {
        match request {
            ViewRequest::Navigate(request, reply) => match self.navigate_actions(&request) {
                Ok(actions) => {
                    let (render_events, result) = self.apply_for_agent(actions).await;
                    reply.respond(result.and_then(|()| self.view_state()));
                    render_events
                }
                Err(error) => {
                    reply.respond(Err(error));
                    Vec::new()
                }
            },
            ViewRequest::Current(reply) => {
                reply.respond(self.view_state());
                Vec::new()
            }
            ViewRequest::Info(reply) => {
                reply.respond(self.viewer_info());
                Vec::new()
            }
        }
    }

    /// Describes the viewer for agents choosing between viewers.
    fn viewer_info(&self) -> Result<ViewerInfo, gv_session::Error> {
        Ok(ViewerInfo {
            pid: std::process::id(),
            kind: self.kind,
            reference: self.settings.core.reference.to_string(),
            files: self
                .track_order
                .ids
                .iter()
                .map(|&id| self.dataset.tracks.get(id).file_path.to_string())
                .collect(),
            locus: self
                .viewport
                .focus
                .to_locus_str(&self.dataset.view.contig_header)?,
            started: self
                .started
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
        })
    }

    /// Applies actions from an agent. A failure is shown to the user and returned to the agent.
    async fn apply_for_agent(
        &mut self,
        actions: Vec<Action>,
    ) -> (Vec<RenderEvent>, Result<(), gv_session::Error>) {
        match self.handle(actions).await {
            Ok(render_events) => (render_events, Ok(())),
            Err(error) => {
                self.dataset.view.messages = vec![format!("{error}")];
                (vec![RenderEvent::Area(AreaType::Error)], Err(error.into()))
            }
        }
    }

    /// Resolves an interval against the dataset's contigs, without a width limit.
    fn resolve_interval(&self, interval: &InspectInterval) -> Result<Region, gv_session::Error> {
        Region::try_from_contig_names_and_bounds(
            &interval.contig,
            interval.start,
            interval.end,
            &self.dataset.view.contig_header,
            None,
        )
        .map_err(|error| gv_session::Error::InvalidInput {
            field: "region",
            message: error.to_string(),
        })
    }

    /// Centers the region, fits it to the track area, and tells the user how to return.
    fn navigate_actions(
        &self,
        request: &NavigateRequest,
    ) -> Result<Vec<Action>, gv_session::Error> {
        let region = self.resolve_interval(&request.region)?;
        let contigs = &self.dataset.view.contig_header;
        let previous = self.viewport.focus.to_locus_str(contigs)?;
        let target = region.focus.to_locus_str(contigs)?;
        Ok(vec![
            Movement::ContigNamePosition(
                contigs.contigs[region.contig_index()].name.clone(),
                region.focus.position,
            )
            .into(),
            Action::from(Zoom::Fit {
                bases: region.end() - region.start() + 1,
            }),
            Action::message(format!(
                "An agent moved the view to {target}. Press u to go back to {previous}."
            )),
        ])
    }

    /// Reports the displayed interval and zoom.
    fn view_state(&self) -> Result<ViewState, gv_session::Error> {
        let region = self.region();
        Ok(ViewState {
            region: InspectInterval {
                contig: self.dataset.view.contig_name(&region.focus)?.clone(),
                start: region.start(),
                end: region.end(),
            },
            zoom: self.viewport.zoom.bases_per_unit(),
        })
    }

    /// close connections
    pub async fn close(mut self) -> Result<(), crate::Error> {
        Ok(self.dataset.repository.close().await?)
    }

    fn save_session_to_path(&mut self, path: PathBuf) -> Result<(), crate::Error> {
        SessionFile::try_from(&*self).and_then(|s| s.write_to_path(&path))?;
        self.settings.session_path = Some(path);
        Ok(())
    }

    /// Moves the view, records jumps in the history, and loads the new region.
    async fn apply_movement(&mut self, movement: Movement) -> Result<(), crate::Error> {
        let previous_focus = self.viewport.focus.clone();
        log::debug!(
            "Handling movement: movement={:?} previous_focus={:?} zoom={:?}",
            movement,
            previous_focus,
            self.viewport.zoom,
        );
        let focus = self
            .dataset
            .view
            .movement(
                self.viewport.focus.clone(),
                &mut self.dataset.repository,
                movement.clone(),
            )
            .await?;

        log::debug!(
            "Movement applied: movement={:?} previous_focus={:?} new_focus={:?}",
            movement,
            previous_focus,
            focus,
        );
        let jump = matches!(
            movement,
            Movement::Position(_)
                | Movement::ContigNamePosition(..)
                | Movement::ContigIndex(_)
                | Movement::NextContig(_)
                | Movement::PreviousContig(_)
                | Movement::Gene(_)
                | Movement::Default
        );
        if jump && focus != previous_focus {
            self.jumps.record(ViewPoint {
                focus: previous_focus,
                zoom: self.viewport.zoom,
            });
        }
        self.viewport.focus = focus;
        self.load_data().await
    }

    async fn change_reference(
        &mut self,
        reference: gv_core::reference::Reference,
    ) -> Result<(), crate::Error> {
        let mut settings = self.settings.clone();
        settings.core.reference = reference;
        settings.files.clear();
        settings.initial_actions.clear();
        settings.zoom = None;
        settings.session_path = None;

        let mut next = Self::new(settings, self.kind).await?;
        if let Err(error) = next.resize(self.width).await {
            if let Err(close_error) = next.close().await {
                log::warn!("Failed to close the rejected dataset: {close_error}");
            }
            return Err(error);
        }

        next.started = self.started;
        next.warn_shift_backspace = self.warn_shift_backspace;
        std::mem::swap(&mut next.session, &mut self.session);
        std::mem::swap(&mut next.requests, &mut self.requests);
        next.effects.extend([
            Effect::TracksChanged,
            Effect::SceneChanged,
            Effect::Ui(UiAction::CloseContextMenu),
            Effect::Ui(UiAction::ClosePopup),
        ]);
        let old = std::mem::replace(self, next);
        if let Err(error) = old.close().await {
            log::warn!("Failed to close the replaced dataset: {error}");
        }
        Ok(())
    }

    /// Applies actions and returns the areas that need redrawing. Actions that only the front
    /// end can apply become effects; see [`Viewer::take_effects`].
    pub async fn handle(&mut self, actions: Vec<Action>) -> Result<Vec<RenderEvent>, crate::Error> {
        let mut render_events = Vec::new();
        // Messages from this batch replace the displayed ones. Batches without messages, such
        // as repeated motion within a cell, keep the current messages on screen.
        let mut messages = Vec::new();

        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            if !matches!(
                action,
                Action::Edit(EditAction::EditColumns { typing: true, .. })
            ) {
                self.edit_typing = false;
            }
            match action {
                Action::Session(SessionAction::ChangeReference { reference, force }) => {
                    if !force && !self.modified_tracks().is_empty() {
                        messages.push(format!(
                            "Tracks have unsaved changes. Save them first, or use :{} to discard them.",
                            Command::ForceChangeReference.spec().name
                        ));
                        continue;
                    }
                    match self.change_reference(reference).await {
                        Ok(()) => return Ok(vec![RenderEvent::All]),
                        Err(error) => messages.push(error.to_string()),
                    }
                }
                Action::Input(InputAction::PrefillCommand(command)) => {
                    self.keyboard_state.clear();
                    self.keyboard_state.mode = InputMode::Command(self.keyboard_state.shown_mode());
                    self.keyboard_state.command_cursor = command.len();
                    self.keyboard_state.command = command;
                    render_events.push(RenderEvent::All);
                }
                Action::Navigate(NavigationAction::Hgvs {
                    accession,
                    description,
                }) => {
                    let HgvsStatus::Ready(engine) = &self.hgvs else {
                        self.load_hgvs();
                        match &self.hgvs {
                            HgvsStatus::Loading => {
                                self.pending_hgvs_search = Some((accession, description));
                                messages.push(
                                    "Loading HGVS data. The search runs when it is ready."
                                        .to_string(),
                                );
                            }
                            status => messages.push(status.help().join(" ")),
                        }
                        continue;
                    };
                    let engine = Arc::clone(engine);
                    match self
                        .resolve_hgvs_search(&engine, accession, &description)
                        .await
                    {
                        Ok(span) => {
                            self.dataset.view.messages.clear();
                            render_events.push(RenderEvent::Area(AreaType::Error));
                            if span.end > span.start {
                                actions.push_front(
                                    Zoom::Fit {
                                        bases: span.end - span.start + 1,
                                    }
                                    .into(),
                                );
                            }
                            actions.push_front(
                                Movement::ContigNamePosition(
                                    span.contig,
                                    span.start + (span.end - span.start) / 2,
                                )
                                .into(),
                            );
                        }
                        Err(error) => messages.push(error.to_string()),
                    }
                }
                Action::Navigate(NavigationAction::Move(movement)) => {
                    self.apply_movement(movement).await?;
                    render_events.push(RenderEvent::AllTracks);
                    render_events.push(RenderEvent::Sidebar);
                }

                Action::Navigate(NavigationAction::JumpBack)
                | Action::Navigate(NavigationAction::JumpForward) => {
                    let current = ViewPoint {
                        focus: self.viewport.focus.clone(),
                        zoom: self.viewport.zoom,
                    };
                    let (target, edge) = if action == Action::Navigate(NavigationAction::JumpBack) {
                        (
                            self.jumps.back(current),
                            "No earlier position to go back to.",
                        )
                    } else {
                        (
                            self.jumps.forward(current),
                            "No later position to go forward to.",
                        )
                    };
                    match target {
                        Some(target) => {
                            self.viewport.focus = target.focus;
                            self.viewport.zoom = target.zoom;
                            self.self_correct()?;
                            self.load_data().await?;
                            render_events.push(RenderEvent::AllTracks);
                            render_events.push(RenderEvent::Sidebar);
                        }
                        None => messages.push(edge.to_string()),
                    }
                }

                Action::Session(SessionAction::Quit) => {
                    log::info!("Quit requested");
                    match self.unsaved_changes_message() {
                        Some(message) => messages.push(message),
                        None => self.exit = true,
                    }
                }

                Action::Session(SessionAction::ForceQuit) => {
                    log::info!("Quit without writing requested");
                    self.exit = true;
                }

                Action::Session(SessionAction::WriteTrack(path)) => {
                    let (Ok(message) | Err(message)) = self.write_track(path.as_deref());
                    messages.push(message);
                    render_events.push(RenderEvent::All);
                }

                Action::Session(SessionAction::WriteAll) => {
                    let (Ok(message) | Err(message)) = self.write_all();
                    messages.push(message);
                    render_events.push(RenderEvent::All);
                }

                Action::Session(
                    ref message @ (SessionAction::WriteAndQuit(_) | SessionAction::WriteAllAndQuit),
                ) => {
                    let written = match message {
                        SessionAction::WriteAndQuit(path) => self.write_track(path.as_deref()),
                        _ => self.write_all(),
                    };
                    render_events.push(RenderEvent::All);
                    match written {
                        Ok(written) => match self.unsaved_changes_message() {
                            Some(unsaved) => messages.extend([written, unsaved]),
                            None => self.exit = true,
                        },
                        Err(error) => messages.push(error.to_string()),
                    }
                }

                Action::Track(TrackAction::NewBedTrack) => {
                    let position = match self.focused {
                        FocusTarget::Track(focused) => {
                            self.track_order
                                .position(focused)
                                .expect("file tracks are in the display order")
                                + 1
                        }
                        FocusTarget::Reference => self.track_order.ids.len(),
                    };
                    messages.push(self.new_track_at(position).await?);
                    render_events.push(RenderEvent::All);
                }

                Action::Track(TrackAction::NewTrackBeside { track, below }) => {
                    let position = self
                        .track_order
                        .position(track)
                        .expect("file tracks are in the display order")
                        + usize::from(below);
                    messages.push(self.new_track_at(position).await?);
                    render_events.push(RenderEvent::All);
                }

                Action::Session(SessionAction::SaveSession(path)) => {
                    let explicit_path = path.is_some();
                    let Some(path) = path
                        .as_deref()
                        .map(SessionFile::resolve_path)
                        .or_else(|| self.settings.session_path.clone())
                    else {
                        messages.push(NO_ACTIVE_SESSION_MESSAGE.to_string());
                        continue;
                    };
                    log::info!(
                        "Saving session: path={} explicit={}",
                        path.display(),
                        explicit_path,
                    );
                    match self.save_session_to_path(path.clone()) {
                        Ok(()) => {
                            log::info!("Session saved: path={}", path.display());
                            messages.push(format!("Session saved to {}.", path.display()));
                            messages.extend(self.session_notes());
                        }
                        Err(e) => {
                            log::warn!("Failed to save session: path={} error={e}", path.display());
                            messages.push(format!("Failed to save session: {e}"));
                        }
                    }
                }

                Action::Session(SessionAction::SaveAndQuit(path)) => {
                    if let Some(unsaved) = self.unsaved_changes_message() {
                        messages.push(unsaved);
                        continue;
                    }
                    let explicit_path = path.is_some();
                    let Some(path) = path
                        .as_deref()
                        .map(SessionFile::resolve_path)
                        .or_else(|| self.settings.session_path.clone())
                    else {
                        messages.push(NO_ACTIVE_SESSION_MESSAGE.to_string());
                        continue;
                    };
                    log::info!(
                        "Saving session before quit: path={} explicit={}",
                        path.display(),
                        explicit_path,
                    );
                    match self.save_session_to_path(path) {
                        Ok(()) => {
                            log::info!("Session saved before quit");
                            self.exit = true;
                        }
                        Err(e) => {
                            log::warn!("Failed to save session before quit: {e}");
                            messages.push(format!("Failed to save session: {e}"));
                        }
                    }
                }

                Action::Navigate(NavigationAction::Scroll(scroll)) => {
                    render_events.extend(self.scroll_track(self.focused, scroll)?);
                }

                Action::Navigate(NavigationAction::ScrollTrack { target, scroll }) => {
                    render_events.extend(self.scroll_track(target, scroll)?);
                }

                Action::Navigate(NavigationAction::Zoom(zoom)) => {
                    let contig_length = self.dataset.view.contig_length(&self.viewport.focus)?;
                    let previous_zoom = self.viewport.zoom;
                    log::debug!(
                        "Handling zoom: zoom={:?} previous_zoom={:?} focus={:?}",
                        zoom,
                        previous_zoom,
                        self.viewport.focus,
                    );
                    self.viewport
                        .zoom(zoom.clone(), self.width, contig_length)?;
                    if matches!(
                        self.keyboard_state.mode,
                        InputMode::Editing(Mode::Insert(_))
                    ) {
                        self.viewport.zoom = self.viewport.zoom.for_insert_mode();
                        self.self_correct()?;
                    }
                    log::debug!(
                        "Zoom applied: zoom={:?} previous_zoom={:?} new_zoom={:?} focus={:?}",
                        zoom,
                        previous_zoom,
                        self.viewport.zoom,
                        self.viewport.focus,
                    );
                    self.load_data().await?;
                    render_events.push(RenderEvent::AllTracks);
                    render_events.push(RenderEvent::Sidebar);
                }

                Action::Track(TrackAction::SetAlignmentOption(options)) => {
                    log::debug!(
                        "Setting alignment options: alignment_count={} options={:?}",
                        self.dataset.view.alignments.len(),
                        options,
                    );
                    // TODO: introduce focus. Only apply option to the alignment in focus
                    for index in 0..self.dataset.view.alignments.len() {
                        self.dataset.view.set_alignment_options(
                            index,
                            &self.viewport.focus,
                            options.clone(),
                        )?;
                    }

                    render_events.push(RenderEvent::AllTracks);
                    render_events.push(RenderEvent::Sidebar);
                }

                Action::Track(TrackAction::OpenFiles(paths)) => {
                    messages.push(opening_message(&paths));
                    self.pending_open = Some(PendingOpen {
                        paths,
                        position: None,
                    });
                }

                Action::Track(TrackAction::OpenFilesAt { paths, position }) => {
                    messages.push(opening_message(&paths));
                    self.pending_open = Some(PendingOpen {
                        paths,
                        position: Some(position),
                    });
                }

                Action::Track(TrackAction::MoveTrack { track, position }) => {
                    if self.move_track(track, position) {
                        render_events.push(RenderEvent::All);
                    }
                }

                Action::Track(TrackAction::RemoveTrack { track, force }) => {
                    messages.push(self.remove_track(track, force).await?);
                    render_events.push(RenderEvent::All);
                }

                Action::Track(TrackAction::CopyTrack(id)) => {
                    self.track_clipboard = Some(id);
                    messages.push(format!("Copied {}.", self.track_name(id)));
                }

                Action::Track(TrackAction::PasteTrackBelow(target)) => {
                    let Some(source) = self.track_clipboard else {
                        continue;
                    };
                    let id = self.dataset.duplicate_bed(source).await?;
                    let position = self
                        .track_order
                        .position(target)
                        .expect("file tracks are in the display order")
                        + 1;
                    self.track_order.insert(position, id);
                    log::info!("Pasted track: source={source} id={id} position={position}");
                    self.apply_track_change().await?;
                    render_events.extend(self.focus(FocusTarget::Track(id)));
                    messages.push(format!(
                        "Pasted {} as {}.",
                        self.track_name(source),
                        self.track_name(id)
                    ));
                    render_events.push(RenderEvent::All);
                }

                Action::Message(message) => {
                    log::trace!("Adding transient status message: bytes={}", message.len());
                    messages.push(message);
                }

                Action::Navigate(NavigationAction::SelectContig(index)) => {
                    if self.scene == Scene::ContigList
                        && index < self.dataset.view.contig_header.contigs.len()
                        && index != self.keyboard_state.contig_list_cursor
                    {
                        self.keyboard_state.contig_list_cursor = index;
                        render_events.push(RenderEvent::All);
                    }
                }
                Action::Input(InputAction::OpenContigList) => {
                    let mode = self.keyboard_state.shown_mode();
                    actions.push_front(
                        InputAction::SwitchInputMode(InputMode::ContigList(mode)).into(),
                    );
                    actions.push_front(InputAction::SwitchScene(Scene::ContigList).into());
                }
                Action::Input(InputAction::SwitchScene(scene)) => {
                    let previous_scene = self.scene.clone();
                    log::debug!("Switching scene: from={:?} to={:?}", previous_scene, scene);
                    self.scene = scene;
                    self.effects.push(Effect::SceneChanged);
                    render_events.push(RenderEvent::All)
                }
                Action::Input(InputAction::CommandChanged) => {
                    render_events.push(RenderEvent::Area(AreaType::Console));
                }
                Action::Input(InputAction::SwitchInputMode(mode)) => {
                    let previous_mode = self.keyboard_state.mode;
                    if matches!(mode, InputMode::ContigList(_)) {
                        self.keyboard_state.contig_list_cursor = self.viewport.focus.contig_index;
                    }
                    self.keyboard_state.mode = mode;
                    log::debug!(
                        "Switching input mode: from={:?} to={:?}",
                        previous_mode,
                        self.keyboard_state.mode,
                    );
                    // The mode shows in the sidebar fill, the console, and the insert cursor.
                    render_events.push(RenderEvent::All);
                }
                Action::Input(InputAction::Focus(target)) => {
                    render_events.extend(self.focus(target))
                }
                Action::Input(InputAction::MoveFocus(movement)) => {
                    let order = self.focus_order();
                    let last = order.len() - 1;
                    let current = order
                        .iter()
                        .position(|&target| target == self.focused)
                        .expect("the focus is in the focus order");
                    let target = match movement {
                        FocusMove::Next(n) => current.saturating_add(n).min(last),
                        FocusMove::Previous(n) => current.saturating_sub(n),
                        FocusMove::NextWrap => (current + 1) % order.len(),
                        FocusMove::PreviousWrap => (current + last) % order.len(),
                        FocusMove::First => 0,
                        FocusMove::Last => last,
                    };
                    render_events.extend(self.focus(order[target]));
                }
                Action::Edit(EditAction::EnterInsertMode { append }) => {
                    let FocusTarget::Track(id) = self.focused else {
                        messages.push("Insert mode is only available for BED tracks.".to_string());
                        continue;
                    };
                    if !matches!(
                        self.dataset.tracks.get(id).repository_index,
                        RepositoryFileIndex::Bed(_)
                    ) {
                        messages.push("Insert mode is only available for BED tracks.".to_string());
                        continue;
                    }
                    // Read-only BED files refuse here, with a message naming the file.
                    if let Err(error) = self.dataset.begin_edit_step(id) {
                        messages.push(error.to_string());
                        continue;
                    }
                    // Every column of insert mode is whole bases.
                    let insert_zoom = self.viewport.zoom.for_insert_mode();
                    if insert_zoom != self.viewport.zoom {
                        self.viewport.zoom = insert_zoom;
                        self.self_correct()?;
                        self.load_data().await?;
                    }
                    if append {
                        self.apply_movement(Movement::Right(self.viewport.zoom.column_bases()))
                            .await?;
                    }
                    self.keyboard_state.mode = InputMode::Editing(Mode::Insert(id));
                    if self.warn_shift_backspace {
                        self.warn_shift_backspace = false;
                        messages.push(
                            "This terminal sends Shift-Backspace as Backspace. Paint leftward with h and Space."
                                .to_string(),
                        );
                    }
                    render_events.push(RenderEvent::All);
                }
                Action::Edit(EditAction::Motion(motion)) => {
                    let movement = self.resolve_motion(motion);
                    match self.apply_movement(movement).await {
                        Ok(()) => {
                            render_events.push(RenderEvent::AllTracks);
                            render_events.push(RenderEvent::Sidebar);
                        }
                        Err(crate::Error::Core(error @ gv_core::Error::NoMoreFeatures { .. })) => {
                            messages.push(error.to_string())
                        }
                        Err(error) => return Err(error),
                    }
                }
                Action::Edit(EditAction::EditColumns {
                    track,
                    edit,
                    span,
                    cursor,
                    typing,
                }) => {
                    if !(typing && self.edit_typing) {
                        self.dataset.begin_edit_step(track)?;
                    }
                    self.edit_typing = typing;
                    render_events.extend(self.edit_columns(track, edit, span, cursor).await?);
                }
                Action::Edit(EditAction::Operate {
                    track,
                    operator: Operator::Erase,
                    motion,
                }) => {
                    self.dataset.begin_edit_step(track)?;
                    match motion {
                        Motion::Columns { direction, count } => {
                            let span = match direction {
                                Direction::Left => ColumnSpan::Left(count),
                                Direction::Right => ColumnSpan::Right(count),
                            };
                            render_events.extend(
                                self.edit_columns(
                                    track,
                                    BedEditKind::Remove,
                                    span,
                                    CursorAfter::SpanStart,
                                )
                                .await?,
                            );
                        }
                        Motion::Word { .. } => match self.erase_to_word(track, motion).await? {
                            Ok(events) => render_events.extend(events),
                            Err(message) => messages.push(message),
                        },
                    }
                }
                Action::Edit(EditAction::Undo(id)) | Action::Edit(EditAction::Redo(id)) => {
                    let (result, edge) = if matches!(action, Action::Edit(EditAction::Undo(_))) {
                        (self.dataset.undo(id), "Already at oldest change")
                    } else {
                        (self.dataset.redo(id), "Already at newest change")
                    };
                    match result {
                        Ok(true) => {
                            self.load_data().await?;
                            render_events.push(RenderEvent::All);
                        }
                        Ok(false) => messages.push(edge.to_string()),
                        Err(error) => messages.push(error.to_string()),
                    }
                }
                Action::Track(TrackAction::UpdateAlignmentOptions { track, update }) => {
                    let index = self.dataset.tracks.alignment_index(track)?;
                    let mut options = self.dataset.view.alignment_options[index].clone();
                    match update {
                        AlignmentOptionUpdate::Sort(sort) => {
                            options.retain(|option| {
                                !matches!(option, AlignmentDisplayOption::Sort(_))
                            });
                            options.push(AlignmentDisplayOption::Sort(sort));
                        }
                        AlignmentOptionUpdate::Filter(filter) => {
                            options.retain(|option| {
                                !matches!(option, AlignmentDisplayOption::Filter(_))
                            });
                            options.push(AlignmentDisplayOption::Filter(filter));
                        }
                        AlignmentOptionUpdate::TogglePaired => {
                            if options.contains(&AlignmentDisplayOption::ViewAsPairs) {
                                options.retain(|option| {
                                    *option != AlignmentDisplayOption::ViewAsPairs
                                });
                            } else {
                                options.push(AlignmentDisplayOption::ViewAsPairs);
                            }
                        }
                        AlignmentOptionUpdate::Reset => options.clear(),
                    }
                    // Options apply in order. Filtering re-stacks the reads, so it goes before
                    // sorting.
                    options.sort_by_key(|option| match option {
                        AlignmentDisplayOption::Filter(_) => 0,
                        AlignmentDisplayOption::Sort(_) => 1,
                        AlignmentDisplayOption::ViewAsPairs => 2,
                    });
                    log::debug!("Updating alignment options: track={track} options={options:?}");
                    self.dataset.view.set_alignment_options(
                        index,
                        &self.viewport.focus,
                        options,
                    )?;
                    render_events.push(RenderEvent::AllTracks);
                    render_events.push(RenderEvent::Sidebar);
                }
                Action::Track(TrackAction::SetRowLayout { target, rows }) => {
                    if self.is_alignment(target) {
                        messages.push(
                            "Alignment tracks always show their reads on separate rows."
                                .to_string(),
                        );
                    } else {
                        log::debug!("Setting row layout: target={target:?} rows={rows:?}");
                        self.viewport.set_rows(target, rows);
                        if rows == RowLayout::Expanded {
                            self.restack_variants()?;
                        }
                        self.effects.push(Effect::RowsChanged(target));
                        render_events.push(RenderEvent::All);
                    }
                }
                Action::Interaction(InteractionAction::OpenContextMenu { target, anchor }) => {
                    let items = self.menu_items(target)?;
                    if !items.is_empty() {
                        self.effects.push(Effect::ShowContextMenu { items, anchor });
                        render_events.push(RenderEvent::All);
                    }
                }
                Action::Interaction(InteractionAction::OpenFeatureDetails {
                    track,
                    contig_index,
                    left,
                    right,
                    y,
                }) => {
                    let popup = match self.dataset.tracks.get(track).repository_index {
                        RepositoryFileIndex::Variant(index) => TextPopup::variant_details(
                            &self.dataset.view,
                            &self.hgvs,
                            index,
                            contig_index,
                            left,
                            right,
                            (self.viewport.tracks[&FocusTarget::Track(track)].rows
                                == RowLayout::Expanded)
                                .then_some(y),
                        )?,
                        RepositoryFileIndex::Bed(index) => TextPopup::bed_details(
                            &self.dataset.view,
                            index,
                            contig_index,
                            left,
                            right,
                            y,
                        )?,
                        _ => {
                            return Err(gv_core::Error::StateError(format!(
                                "Track {track} has no feature details."
                            ))
                            .into());
                        }
                    };
                    if !popup.rows.is_empty() {
                        self.effects.push(Effect::ShowPopup(popup));
                        render_events.push(RenderEvent::All);
                    }
                }
                Action::Interaction(InteractionAction::OpenReadDetails { track, read_id }) => {
                    let index = self.dataset.tracks.alignment_index(track)?;
                    let popup = TextPopup::read_details(
                        self.dataset.repository.alignment_repositories[index]
                            .source
                            .header(),
                        &self.dataset.view.alignments[index].records[read_id],
                    )?;
                    self.effects.push(Effect::ShowPopup(popup));
                    render_events.push(RenderEvent::All);
                }
                Action::Input(InputAction::ClearAllKeyRegisters) => {
                    log::debug!("Clearing all key registers");
                    self.keyboard_state.clear();
                    render_events.push(RenderEvent::Area(AreaType::Console))
                }
                Action::Ui(action) => self.effects.push(Effect::Ui(action)),
            }
        }

        if !messages.is_empty() {
            self.dataset.view.messages = messages;
            render_events.push(RenderEvent::Area(AreaType::Error));
        }

        Ok(render_events)
    }

    /// The items of the context menu for a clicked target.
    pub fn menu_items(&self, target: ContextMenuTarget) -> Result<Vec<MenuItem>, crate::Error> {
        Ok(match target {
            ContextMenuTarget::Alignment { track, position } => {
                let index = self.dataset.tracks.alignment_index(track)?;
                let mut items = menu::alignment_items(
                    track,
                    position,
                    &self.dataset.view.alignments[index],
                    &self.dataset.view.alignment_options[index],
                )?;
                items.extend(self.track_menu_items(track));
                items
            }
            ContextMenuTarget::Sidebar { target } => {
                let beside = match target {
                    Some(FocusTarget::Track(id)) => Some(id),
                    _ => None,
                };
                menu::sidebar_items(
                    target
                        .map(|target| self.section_menu_items(target))
                        .unwrap_or_default(),
                    beside,
                )
            }
            ContextMenuTarget::Track { track } => {
                self.section_menu_items(FocusTarget::Track(track))
            }
            ContextMenuTarget::Reference => self.section_menu_items(FocusTarget::Reference),
        })
    }

    fn section_menu_items(&self, target: FocusTarget) -> Vec<MenuItem> {
        let shows_rows = match target {
            FocusTarget::Reference => self.settings.core.reference.needs_track(),
            FocusTarget::Track(_) => !self.is_alignment(target),
        };
        let mut items = Vec::new();
        if shows_rows {
            items.push(menu::row_layout_item(
                target,
                self.viewport.tracks[&target].rows,
            ));
        }
        match target {
            FocusTarget::Reference => items.push(MenuItem::entry(
                "Change reference",
                Some(Action::Input(InputAction::PrefillCommand(format!(
                    "{} ",
                    Command::ChangeReference.spec().name
                )))),
            )),
            FocusTarget::Track(id) => items.extend(self.track_menu_items(id)),
        }
        items
    }

    fn is_alignment(&self, target: FocusTarget) -> bool {
        matches!(target, FocusTarget::Track(id)
            if matches!(self.dataset.tracks.get(id).repository_index, RepositoryFileIndex::Alignment(_)))
    }

    /// The focus targets in display order: the file tracks, then the reference, which is drawn
    /// at the bottom. Without sequence or gene rows, the reference has nothing to draw its focus
    /// on, so it is left out unless there are no file tracks.
    fn focus_order(&self) -> Vec<FocusTarget> {
        let reference = &self.settings.core.reference;
        let reference_shown = reference.needs_sequence() || reference.needs_track();
        let tracks = self
            .track_order
            .ids
            .iter()
            .map(|&id| FocusTarget::Track(id));
        if reference_shown || self.track_order.ids.is_empty() {
            tracks.chain([FocusTarget::Reference]).collect()
        } else {
            tracks.collect()
        }
    }

    /// Moves the focus to the first target when the focused one is no longer in the focus
    /// order, as after removing tracks.
    fn ensure_focus_in_order(&mut self) {
        let order = self.focus_order();
        if !order.contains(&self.focused) {
            self.focused = order[0];
        }
    }

    /// Moves the focus and returns the areas to redraw. Insert mode stays on its track, so
    /// focusing anything else leaves it.
    fn focus(&mut self, target: FocusTarget) -> Vec<RenderEvent> {
        if self.focused == target {
            return Vec::new();
        }
        self.focused = target;
        if let Mode::Insert(track) = self.keyboard_state.shown_mode()
            && target != FocusTarget::Track(track)
        {
            self.keyboard_state.leave_insert_mode(track);
        }
        vec![RenderEvent::All]
    }

    /// Turns a motion into a movement. Word motions move between the focused track's features:
    /// exons and genes for the reference and alignments, features for BED tracks, and variants
    /// for variant tracks.
    fn resolve_motion(&self, motion: Motion) -> Movement {
        match motion {
            Motion::Columns {
                direction: Direction::Left,
                count,
            } => Movement::Left(count.saturating_mul(self.viewport.zoom.column_bases())),
            Motion::Columns {
                direction: Direction::Right,
                count,
            } => Movement::Right(count.saturating_mul(self.viewport.zoom.column_bases())),
            Motion::Word { motion, big, count } => {
                let reference = if big {
                    FeatureSource::Genes
                } else {
                    FeatureSource::Exons
                };
                let source = match self.focused {
                    FocusTarget::Reference => reference,
                    FocusTarget::Track(id) => match self.dataset.tracks.get(id).repository_index {
                        RepositoryFileIndex::Alignment(_) | RepositoryFileIndex::Wig(_) => {
                            reference
                        }
                        // Uppercase motions do the same as lowercase ones on BED and variant
                        // tracks, for now.
                        RepositoryFileIndex::Bed(index) => FeatureSource::Bed(index),
                        RepositoryFileIndex::Variant(index) => FeatureSource::Variants(index),
                    },
                };
                Movement::Feature {
                    source,
                    motion,
                    count,
                }
            }
        }
    }

    /// Adds or removes the bases of whole columns next to the cursor, then moves the cursor.
    /// A column is the bases that `Scale::column_bases` gives.
    async fn edit_columns(
        &mut self,
        track: TrackId,
        edit: BedEditKind,
        span: ColumnSpan,
        cursor: CursorAfter,
    ) -> Result<Vec<RenderEvent>, crate::Error> {
        if self.width <= 0.0 {
            return Ok(Vec::new());
        }
        let focus = self.viewport.focus.clone();
        // The cursor is at the center of the track area, so its column is always shown.
        let (column_start, column_end) = self
            .viewport
            .zoom
            .column_at(self.region().start(), focus.position);
        let column = self.viewport.zoom.column_bases();
        let (start, end) = match span {
            ColumnSpan::Right(n) => (
                column_start,
                column_end.saturating_add(n.saturating_sub(1).saturating_mul(column)),
            ),
            ColumnSpan::Left(n) => (
                column_start.saturating_sub(n.saturating_mul(column)).max(1),
                column_start - 1,
            ),
        };
        let mut render_events = self.edit_bed_range(track, edit, start, end).await?;
        let movement = match (span, cursor) {
            (ColumnSpan::Right(n), CursorAfter::PastSpan) => {
                Some(Movement::Right(n.saturating_mul(column)))
            }
            (ColumnSpan::Left(n), CursorAfter::SpanStart) => {
                Some(Movement::Left(n.saturating_mul(column)))
            }
            (ColumnSpan::Right(_), CursorAfter::SpanStart)
            | (ColumnSpan::Left(_), CursorAfter::PastSpan) => None,
        };
        if let Some(movement) = movement {
            self.apply_movement(movement).await?;
            render_events.push(RenderEvent::AllTracks);
            render_events.push(RenderEvent::Sidebar);
        }
        Ok(render_events)
    }

    /// Erases from the cursor to a word motion's target, as vim's `d` does: an exclusive motion
    /// leaves out the target, and an inclusive one takes it. The cursor moves to the start of
    /// the range. Returns the message to show when nothing is erased.
    async fn erase_to_word(
        &mut self,
        track: TrackId,
        motion: Motion,
    ) -> Result<Result<Vec<RenderEvent>, String>, crate::Error> {
        let focus = self.viewport.focus.clone();
        let movement = self.resolve_motion(motion);
        let target = match self
            .dataset
            .view
            .movement(focus.clone(), &mut self.dataset.repository, movement)
            .await
        {
            Ok(target) => target,
            Err(error @ gv_core::Error::NoMoreFeatures { .. }) => {
                return Ok(Err(error.to_string()));
            }
            Err(error) => return Err(error.into()),
        };
        if target.contig_index != focus.contig_index {
            return Ok(Err(
                "The motion leaves the contig, so nothing is erased.".to_string()
            ));
        }
        let (cursor, target) = (focus.position, target.position);
        let inclusive = motion.inclusive();
        let (start, end) = match target.cmp(&cursor) {
            std::cmp::Ordering::Equal => return Ok(Ok(Vec::new())),
            std::cmp::Ordering::Greater if inclusive => (cursor, target),
            std::cmp::Ordering::Greater => (cursor, target - 1),
            std::cmp::Ordering::Less if inclusive => (target, cursor),
            std::cmp::Ordering::Less => (target, cursor - 1),
        };
        let mut render_events = self
            .edit_bed_range(track, BedEditKind::Remove, start, end)
            .await?;
        if start != cursor {
            // Moving the cursor within an edit isn't a jump to return to.
            self.viewport.focus = focus.move_to(start);
            self.load_data().await?;
            render_events.push(RenderEvent::AllTracks);
            render_events.push(RenderEvent::Sidebar);
        }
        Ok(Ok(render_events))
    }

    /// Adds or removes bases on the focused contig, 1-based and inclusive, and returns the
    /// areas to redraw.
    async fn edit_bed_range(
        &mut self,
        track: TrackId,
        edit: BedEditKind,
        start: u64,
        end: u64,
    ) -> Result<Vec<RenderEvent>, crate::Error> {
        let focus = self.viewport.focus.clone();
        let end = match self.dataset.view.contig_length(&focus)? {
            Some(length) => end.min(length),
            None => end,
        };
        if start > end {
            return Ok(Vec::new());
        }
        let was_modified = self.dataset.is_modified(track);
        if !self
            .dataset
            .edit_bed(track, edit, focus.contig_index, start, end)?
        {
            return Ok(Vec::new());
        }
        self.load_data().await?;
        Ok(if self.dataset.is_modified(track) != was_modified {
            // The sidebar marker can change the label's height.
            vec![RenderEvent::All]
        } else {
            vec![
                RenderEvent::Area(AreaType::Bed(track)),
                RenderEvent::Area(AreaType::Console),
            ]
        })
    }

    fn move_track(&mut self, track: TrackId, position: usize) -> bool {
        let Some((from, to)) = self.track_order.move_track(track, position) else {
            return false;
        };
        log::info!("Moved track: id={track} from={from} to={to}");
        self.effects.push(Effect::TracksChanged);
        true
    }

    /// Creates an untitled BED track at a position in the display order, focuses it, and
    /// returns the message to show.
    async fn new_track_at(&mut self, position: usize) -> Result<String, crate::Error> {
        let id = self.dataset.new_bed_track().await?;
        self.track_order.insert(position, id);
        log::info!("Created track: id={id} position={position}");
        self.apply_track_change().await?;
        self.focus(FocusTarget::Track(id));
        Ok(format!(
            "Created {}. Press i to paint features.",
            self.track_name(id)
        ))
    }

    /// The track menu's items: copying, pasting below, and removing a track.
    fn track_menu_items(&self, id: TrackId) -> Vec<MenuItem> {
        let index = self.dataset.tracks.get(id).repository_index;
        let copyable = matches!(index, RepositoryFileIndex::Bed(bed)
            if !self.dataset.repository.bed_repositories[bed].is_indexed());
        menu::track_items(
            id,
            &self.track_name(id),
            copyable,
            self.dataset.is_modified(id),
            self.track_clipboard
                .map(|copied| self.track_name(copied))
                .as_deref(),
        )
    }

    /// The name a track shows, such as `peaks.bed` or `untitled-1`.
    pub fn track_name(&self, id: TrackId) -> String {
        file_name(&self.dataset.tracks.get(id).file_path.to_string()).to_owned()
    }

    /// The name of what has the focus: the reference or a file track.
    pub fn focus_name(&self) -> String {
        match self.focused {
            FocusTarget::Reference => self.dataset.view.reference.to_string(),
            FocusTarget::Track(id) => self.track_name(id),
        }
    }

    /// The tracks with unsaved changes, in display order.
    pub fn modified_tracks(&self) -> Vec<TrackId> {
        self.track_order
            .ids
            .iter()
            .copied()
            .filter(|&id| self.dataset.is_modified(id))
            .collect()
    }

    /// Why quitting has to wait, if any track has unsaved changes.
    fn unsaved_changes_message(&self) -> Option<String> {
        let names = self
            .modified_tracks()
            .into_iter()
            .map(|id| self.track_name(id))
            .collect_vec();
        match names.as_slice() {
            [] => None,
            [name] => Some(format!(
                "{name} has unsaved changes. Use :w, or :q! to quit without writing."
            )),
            names => Some(format!(
                "{} have unsaved changes. Use :wa, or :q! to quit without writing.",
                join_names(names)
            )),
        }
    }

    /// Writes the focused BED track to its file, or to `path`. Returns the message to show,
    /// as an error when nothing was written.
    fn write_track(&mut self, path: Option<&str>) -> Result<String, String> {
        let not_bed = ":w writes BED tracks. Use :ws to save the session.".to_string();
        let FocusTarget::Track(id) = self.focused else {
            return Err(not_bed);
        };
        if !matches!(
            self.dataset.tracks.get(id).repository_index,
            RepositoryFileIndex::Bed(_)
        ) {
            return Err(not_bed);
        }
        let written = self
            .dataset
            .write_bed(id, path)
            .map_err(|error| error.to_string())?;
        let name = self.track_name(id);
        log::info!("Wrote track: id={id} name={name} result={written:?}");
        Ok(match written {
            BedWrite::Saved { features } => {
                format!("{name}: {} written.", feature_count(features))
            }
            BedWrite::Copy { path, .. } if self.dataset.is_modified(id) => {
                format!("Wrote a copy to {path}. {name} still has unsaved changes.")
            }
            BedWrite::Copy { path, .. } => format!("Wrote a copy to {path}."),
        })
    }

    /// Writes every modified BED track that has a file. Returns the message to show, as an
    /// error when a track is still modified afterwards.
    fn write_all(&mut self) -> Result<String, String> {
        let modified = self.modified_tracks();
        if modified.is_empty() {
            return Ok("No tracks have unsaved changes.".to_string());
        }
        let mut written = Vec::new();
        let mut untitled = Vec::new();
        let mut errors = Vec::new();
        for id in modified {
            let name = self.track_name(id);
            if self.dataset.tracks.get(id).file_path.path().is_none() {
                untitled.push(name);
                continue;
            }
            match self.dataset.write_bed(id, None) {
                Ok(_) => written.push(name),
                Err(error) => errors.push(error.to_string()),
            }
        }
        let mut parts = Vec::new();
        if !written.is_empty() {
            parts.push(format!("Wrote {}.", join_names(&written)));
        }
        match untitled.as_slice() {
            [] => {}
            [name] => parts.push(format!("{name} has no file name. Use :w <path>.")),
            names => parts.push(format!(
                "{} have no file names. Use :w <path> on each.",
                join_names(names)
            )),
        }
        let failed = !untitled.is_empty() || !errors.is_empty();
        parts.extend(errors);
        let message = parts.join(" ");
        if failed { Err(message) } else { Ok(message) }
    }

    /// Notes about edited tracks for a saved session: untitled tracks are left out, and
    /// modified tracks are saved by path without their edits.
    fn session_notes(&self) -> Vec<String> {
        let (untitled, modified): (Vec<_>, Vec<_>) = self
            .modified_tracks()
            .into_iter()
            .partition(|&id| self.dataset.tracks.get(id).file_path.path().is_none());
        let names = |ids: Vec<TrackId>| ids.into_iter().map(|id| self.track_name(id)).collect_vec();
        let mut notes = Vec::new();
        match names(untitled).as_slice() {
            [] => {}
            [name] => notes.push(format!("{name} is left out because it has no file.")),
            names => notes.push(format!(
                "{} are left out because they have no files.",
                join_names(names)
            )),
        }
        let modified = names(modified);
        if !modified.is_empty() {
            notes.push(format!(
                "The session points to {} on disk, without the unsaved changes.",
                join_names(&modified)
            ));
        }
        notes
    }

    fn scroll_track(
        &mut self,
        target: FocusTarget,
        scroll: gv_core::message::Scroll,
    ) -> Result<Vec<RenderEvent>, crate::Error> {
        let depth = rows::depth(
            &self.dataset.view,
            &self.dataset.tracks,
            &self.region(),
            target,
        )?;
        let previous_top = self.viewport.top(target);
        self.viewport.scroll(target, scroll.clone(), depth);
        let top = self.viewport.top(target);
        log::debug!(
            "Scroll applied: target={target:?} scroll={scroll:?} top_before={previous_top} top_after={top}",
        );
        if top == previous_top {
            return Ok(Vec::new());
        }
        let area = match target {
            FocusTarget::Reference => AreaType::GeneTrack,
            FocusTarget::Track(id) => match self.dataset.tracks.get(id).repository_index {
                RepositoryFileIndex::Alignment(_) => AreaType::Alignment(id),
                RepositoryFileIndex::Variant(_) => AreaType::Variant(id),
                RepositoryFileIndex::Bed(_) => AreaType::Bed(id),
                RepositoryFileIndex::Wig(_) => return Ok(Vec::new()),
            },
        };
        Ok(vec![RenderEvent::Area(area), RenderEvent::Sidebar])
    }

    /// Removes a track and returns the message to show. Without `force`, a track with unsaved
    /// changes stays. The focus moves to the next track in display order, or else the previous
    /// one, or else the reference.
    async fn remove_track(&mut self, id: TrackId, force: bool) -> Result<String, crate::Error> {
        let name = self.track_name(id);
        if !force && self.dataset.is_modified(id) {
            return Ok(format!(
                "{name} has unsaved changes. Write it with :w first."
            ));
        }
        if self.focused == FocusTarget::Track(id) {
            self.focused = self
                .track_order
                .neighbor(id)
                .map_or(FocusTarget::Reference, FocusTarget::Track);
        }
        if self.track_clipboard == Some(id) {
            self.track_clipboard = None;
        }
        self.keyboard_state.leave_insert_mode(id);
        self.dataset.remove_track(id)?;
        log::info!("Removed track: id={id} file={name}");
        self.apply_track_change().await?;
        Ok(format!("Removed {name}."))
    }

    /// Opens the files in `pending_open` and returns the areas to redraw. An error opening them
    /// becomes the status message, and the tracks stay as they were.
    pub async fn open_pending(&mut self) -> Result<Vec<RenderEvent>, crate::Error> {
        let Some(PendingOpen { paths, position }) = self.pending_open.take() else {
            return Ok(Vec::new());
        };
        let ids = match self.dataset.add_files(&paths).await {
            Ok(ids) => ids,
            Err(error) => {
                log::warn!("Failed to open files: paths={paths:?} error={error}");
                self.dataset.view.messages = vec![format!("{error}")];
                return Ok(vec![RenderEvent::Area(AreaType::Error)]);
            }
        };
        log::info!("Opened tracks: ids={ids:?} paths={paths:?} position={position:?}");
        if let Some(position) = position {
            self.track_order.splice_at(position, ids.iter().copied());
        }
        self.apply_track_change().await?;
        self.dataset.view.messages = vec![match paths.as_slice() {
            [path] => format!("Opened {}.", file_name(path)),
            paths => format!("Opened {} files.", paths.len()),
        }];
        Ok(vec![RenderEvent::All])
    }

    /// Updates the display order after tracks were added or removed, and loads the visible
    /// region. Tracks that remain keep their order, and new ones go after the others.
    async fn apply_track_change(&mut self) -> Result<(), crate::Error> {
        self.track_order.sync(&self.dataset.tracks);
        let targets = self
            .track_order
            .ids
            .iter()
            .map(|&id| FocusTarget::Track(id))
            .chain([FocusTarget::Reference])
            .collect::<Vec<_>>();
        self.viewport
            .tracks
            .retain(|target, _| targets.contains(target));
        for target in targets {
            self.viewport
                .tracks
                .entry(target)
                .or_insert_with(|| default_track_view(&self.dataset.tracks, target));
        }
        self.effects.push(Effect::TracksChanged);
        self.ensure_focus_in_order();
        self.self_correct()?;
        self.load_data().await
    }

    /// Loads what the viewport shows, unless it is already loaded.
    pub async fn load_data(&mut self) -> Result<(), crate::Error> {
        if self.width <= 0.0 {
            return Ok(());
        }
        // TODO: return whether data were loaded?
        // It's important to load sequence first!
        // Alignment IO requires calculating mismatches with the reference sequence.
        //
        let region = self.region();
        let zoom = self.viewport.zoom;
        log::debug!(
            "Evaluating data loads: display_region={:?} zoom={:?} focus={:?}",
            region,
            zoom,
            self.viewport.focus,
        );

        let show_alignments = zoom.shows_alignments();
        if !show_alignments {
            log::trace!("Skipping alignment data loads because zoom={zoom:?} is too far out");
        }
        let files: Vec<RepositoryFileIndex> = self
            .dataset
            .tracks
            .entries
            .iter()
            .map(|entry| entry.repository_index)
            .filter(|index| show_alignments || !matches!(index, RepositoryFileIndex::Alignment(_)))
            .collect();
        self.dataset
            .view
            .ensure_loaded(
                &region,
                &LoadRequest {
                    sequence: zoom.shows_sequence(),
                    genes: true,
                    // Cytobands load once for every contig, whatever the zoom.
                    cytobands: true,
                    files: &files,
                    bases_per_column: (zoom.bases_per_unit().floor() as u64).max(1),
                    cache: CachePolicy::VIEWER,
                },
                &mut self.dataset.repository,
            )
            .await?;
        self.restack_variants()?;

        log::debug!(
            "Finished evaluating data loads: display_region={:?}",
            region
        );
        if !self.dataset.view.variants.is_empty() {
            self.load_hgvs();
        }
        Ok(())
    }

    fn restack_variants(&mut self) -> Result<(), crate::Error> {
        let gap = self.viewport.zoom.stacking_gap();
        let region = self.region();
        for entry in &self.dataset.tracks.entries {
            let RepositoryFileIndex::Variant(index) = entry.repository_index else {
                continue;
            };
            let target = FocusTarget::Track(entry.id);
            if self.viewport.tracks[&target].rows != RowLayout::Expanded {
                continue;
            }
            self.dataset.view.variants[index].restack(gap)?;
            if self.viewport.tracks[&target].top > 0 {
                let depth = self.dataset.view.variants[index].depth_in_region(
                    region.contig_index(),
                    region.start(),
                    region.end(),
                )?;
                let view = self
                    .viewport
                    .tracks
                    .get_mut(&target)
                    .expect("track viewport exists");
                view.top = view.top.min(depth.saturating_sub(1));
            }
        }
        Ok(())
    }
}

/// Says which files are opening, such as "Opening a.bam, b.bed…".
fn opening_message(paths: &[String]) -> String {
    let names = paths
        .iter()
        .map(|path| file_name(path))
        .collect::<Vec<_>>()
        .join(", ");
    format!("Opening {names}…")
}

/// Joins names with commas and "and", using the Oxford comma.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// "1 feature" or "42 features".
fn feature_count(features: usize) -> String {
    match features {
        1 => "1 feature".to_string(),
        features => format!("{features} features"),
    }
}
fn default_track_view(tracks: &TrackRegistry, target: FocusTarget) -> TrackView {
    match target {
        FocusTarget::Track(id)
            if matches!(
                tracks.get(id).repository_index,
                RepositoryFileIndex::Alignment(_)
            ) =>
        {
            TrackView::new(RowLayout::Expanded)
        }
        _ => TrackView::new(RowLayout::Collapsed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::ColumnScale;
    use gv_core::reference::Reference;
    use gv_core::settings::BackendType;
    use rstest::rstest;

    async fn viewer_with_three_tracks() -> Viewer<ColumnScale> {
        let bed = format!(
            "{}/../tgv/tests/data/simple.bed",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut settings = Settings::default();
        settings.core.reference = Reference::NoReference;
        settings.core.backend = BackendType::Local;
        settings.files = vec![FilePath::BedPath(bed)];
        let mut viewer = Viewer::<ColumnScale>::new(settings, ViewerKind::Tui)
            .await
            .unwrap();
        viewer.width = 80.0;
        viewer
            .handle(vec![
                Action::Track(TrackAction::NewBedTrack),
                Action::Track(TrackAction::NewBedTrack),
            ])
            .await
            .unwrap();
        viewer.take_effects();
        assert_eq!(viewer.track_order.ids, vec![0, 1, 2]);
        viewer
    }

    #[rstest]
    #[case::first_to_middle(0, 1, vec![1, 0, 2], true)]
    #[case::first_to_end(0, 2, vec![1, 2, 0], true)]
    #[case::first_clamped_past_end(0, 9, vec![1, 2, 0], true)]
    #[case::last_to_top(2, 0, vec![2, 0, 1], true)]
    #[case::last_to_middle(2, 1, vec![0, 2, 1], true)]
    #[case::middle_to_top(1, 0, vec![1, 0, 2], true)]
    #[case::middle_to_end(1, 2, vec![0, 2, 1], true)]
    #[case::same_position(1, 1, vec![0, 1, 2], false)]
    #[case::unknown_track(99, 0, vec![0, 1, 2], false)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn move_track_reorders_tracks(
        #[case] track: TrackId,
        #[case] position: usize,
        #[case] expected_order: Vec<TrackId>,
        #[case] changed: bool,
    ) {
        let mut viewer = viewer_with_three_tracks().await;
        viewer.focused = FocusTarget::Track(1);
        let events = viewer
            .handle(vec![Action::Track(TrackAction::MoveTrack {
                track,
                position,
            })])
            .await
            .unwrap();
        assert_eq!(viewer.track_order.ids, expected_order);
        assert_eq!(viewer.focused, FocusTarget::Track(1));
        assert_eq!(
            viewer.focus_order(),
            expected_order
                .iter()
                .map(|&id| FocusTarget::Track(id))
                .collect::<Vec<_>>()
        );
        if changed {
            assert_eq!(events, vec![RenderEvent::All]);
            assert_eq!(viewer.take_effects(), vec![Effect::TracksChanged]);
        } else {
            assert!(events.is_empty());
            assert!(viewer.take_effects().is_empty());
        }
        viewer.close().await.unwrap();
    }
}
