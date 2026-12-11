//! The terminal app: the shared viewer, and the terminal's layout, mouse, menus, and drawing.
//!
//! The `Viewer` applies actions to the dataset and the viewport. `App` turns terminal events
//! into actions, applies the effects the viewer leaves for the terminal, and draws.

use crossterm::event::{self, Event, EventStream, KeyEventKind};
use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, enable_raw_mode},
};
use futures::StreamExt;
use ratatui::{Terminal, buffer::Buffer, layout::Rect, prelude::Backend};

use crate::{
    keys::key_from_event,
    layout::{AreaType, MainLayout, ResolvedMainLayout},
    menu::ContextMenu,
    mouse::MouseState,
    rendering::{TextPopupLayout, TrackFocus},
    settings::Settings,
};
use gv_session::ViewerKind;
use gv_viewer::{
    layout::RenderEvent,
    message::{FocusTarget, SessionAction, UiAction, UpdateLayoutAction},
    popup::{PopupScroll, TextPopup},
    prelude::*,
    prepare::rows,
    viewer::Wake,
};
use std::{sync::Arc, time::Duration};

const POPUP_WHEEL_LINES: isize = 3;

pub struct App {
    /// The dataset, the viewport, the focus, and the modes, shared with the GUI.
    pub viewer: Viewer<ColumnScale>,

    pub layout: MainLayout,
    pub resolved_layout: ResolvedMainLayout,
    pub mouse_state: MouseState,
    /// The open right-click menu. While it is open, it takes all mouse input.
    pub context_menu: Option<ContextMenu>,
    /// The open text popup. While it is open, it blocks all other input.
    pub popup: Option<TextPopup>,

    render_buffer: Buffer,
}

impl App {
    pub async fn new(settings: Settings) -> Result<Self, crate::Error> {
        let viewer = Viewer::new(settings, ViewerKind::Tui).await?;
        let layout = MainLayout::new(
            &viewer.settings,
            Arc::clone(&viewer.dataset.tracks),
            &viewer.track_order,
        );
        Ok(Self {
            viewer,
            layout,
            resolved_layout: ResolvedMainLayout::default(),
            mouse_state: MouseState::default(),
            context_menu: None,
            popup: None,
            render_buffer: Buffer::empty(Rect::default()),
        })
    }
}

impl App {
    /// Main loop
    pub async fn run<B: Backend>(&mut self, terminal: &mut Terminal<B>) -> Result<(), crate::Error>
    where
        B::Error: Send + Sync + 'static,
    {
        log::info!("Starting the app event loop");
        let mut resolve_result = Ok(());
        terminal
            .draw(|frame| resolve_result = self.resolve_layout(frame.area()))
            .map_err(|error| crate::Error::DrawTerminal(Box::new(error)))?;
        resolve_result?;

        self.start().await?;

        let mut render_events: Vec<RenderEvent> = vec![RenderEvent::All];
        let mut terminal_events = EventStream::new();

        while !self.viewer.exit {
            let mut render_result = Ok(());

            if !render_events.is_empty() {
                terminal
                    .draw(|frame| {
                        let buffer = frame.buffer_mut();
                        render_result = self.render(buffer, &render_events);
                    })
                    .map_err(|error| crate::Error::DrawTerminal(Box::new(error)))?;
                render_result?;
            }
            render_events.clear();

            if self.viewer.pending_open.is_some() {
                // The frame just drawn shows that the files are opening while this waits.
                render_events = self.open_pending().await.unwrap_or_else(|e| {
                    log::warn!("Error while opening files: {e}");
                    self.viewer.dataset.view.messages = vec![format!("{e}")];
                    vec![RenderEvent::All]
                });
                continue;
            }

            if self.viewer.settings.test_mode {
                break;
            }

            // Wait for one terminal event or session request. After a terminal event, drain
            // everything already queued, so bursts of key repeats, wheel scrolls, and mouse
            // motion produce one frame instead of one per event.
            let mut events = tokio::select! {
                event = terminal_events.next() => match event {
                    Some(event) => vec![event],
                    None => break,
                },
                wake = self.viewer.next_wake() => {
                    render_events.extend(self.wake(wake).await);
                    continue;
                }
            };
            // A zero timeout polls the stream once with this task's waker. Polling it with a
            // no-op waker, as `now_or_never` does, leaves the stream unable to wake the loop.
            while let Ok(Some(event)) =
                tokio::time::timeout(Duration::ZERO, terminal_events.next()).await
            {
                events.push(event);
            }

            for (index, event) in events.iter().enumerate() {
                // Only the last of consecutive motion events determines the hover feedback.
                // Drags are kept because each one moves the view relative to the previous.
                if matches!(event, Ok(Event::Mouse(event)) if event.kind == event::MouseEventKind::Moved)
                    && events.get(index + 1).is_some_and(|next| {
                        matches!(next, Ok(Event::Mouse(next)) if next.kind == event::MouseEventKind::Moved)
                    })
                {
                    continue;
                }

                let events = match event {
                    Ok(Event::Key(key_event))
                        if key_event.kind == KeyEventKind::Press
                            && key_event.code == event::KeyCode::Char('z')
                            && key_event.modifiers.contains(event::KeyModifiers::CONTROL) =>
                    {
                        self.mouse_state.last_hover = None;
                        self.suspend(terminal).map(|()| vec![RenderEvent::All])
                    }

                    Ok(Event::Key(key_event))
                        if key_event.kind == KeyEventKind::Press
                            && key_event.code == event::KeyCode::Char('c')
                            && key_event.modifiers.contains(event::KeyModifiers::CONTROL) =>
                    {
                        self.handle(vec![Action::Session(SessionAction::Quit)])
                            .await
                    }

                    Ok(Event::Key(key_event))
                        if key_event.kind == KeyEventKind::Press
                            && self.popup.is_some()
                            && key_event.code != event::KeyCode::Esc =>
                    {
                        Ok(key_from_event(*key_event)
                            .and_then(PopupScroll::from_key)
                            .map_or_else(Vec::new, |scroll| self.scroll_popup(scroll)))
                    }

                    Ok(Event::Key(key_event)) if key_event.kind == KeyEventKind::Press => {
                        self.mouse_state.last_hover = None;
                        if self.popup.is_some() {
                            self.handle(vec![UiAction::ClosePopup.into()]).await
                        } else if self.context_menu.is_some() {
                            // The menu is mouse-only. Escape closes it, and other keys wait.
                            let actions = if key_event.code == event::KeyCode::Esc {
                                vec![UiAction::CloseContextMenu.into()]
                            } else {
                                Vec::new()
                            };
                            self.handle(actions).await
                        } else if key_event.code == event::KeyCode::Esc
                            && self.mouse_state.cancel_reorder()
                        {
                            Ok(vec![RenderEvent::All])
                        } else {
                            let actions = match key_from_event(*key_event) {
                                Some(key) => self
                                    .viewer
                                    .keyboard_state
                                    .handle_key_event(key, &self.viewer.dataset.view)?,
                                None => Vec::new(),
                            };
                            self.handle(actions).await
                        }
                    }

                    Ok(Event::Mouse(mouse_event))
                        if self.viewer.scene == Scene::Main && self.popup.is_some() =>
                    {
                        Ok(match mouse_event.kind {
                            event::MouseEventKind::ScrollDown => {
                                self.scroll_popup(PopupScroll::Lines(POPUP_WHEEL_LINES))
                            }
                            event::MouseEventKind::ScrollUp => {
                                self.scroll_popup(PopupScroll::Lines(-POPUP_WHEEL_LINES))
                            }
                            _ => Vec::new(),
                        })
                    }

                    Ok(Event::Mouse(mouse_event)) if self.viewer.scene == Scene::Main => {
                        let reorder_before = self.mouse_state.reorder();
                        let actions = match &mut self.context_menu {
                            Some(menu) => menu.handle_mouse_event(*mouse_event),
                            None => self.mouse_state.handle_mouse_event(
                                &self.viewer.dataset.view,
                                &self.viewer.hgvs,
                                &self.resolved_layout,
                                &self.viewer.track_order,
                                &self.viewer.viewport,
                                *mouse_event,
                            )?,
                        };

                        let mut events = self.handle(actions).await?;
                        if self.mouse_state.reorder() != reorder_before {
                            events.push(RenderEvent::All);
                        }
                        Ok(events)
                    }

                    Ok(Event::Paste(text))
                        if self.popup.is_none() && self.context_menu.is_none() =>
                    {
                        let actions = self.viewer.keyboard_state.handle_paste(text);
                        self.handle(actions).await
                    }

                    Ok(Event::Resize(width, height)) => {
                        log::debug!("Terminal resized to {width}x{height}");
                        self.mouse_state.last_hover = None;
                        self.resolve_layout(Rect::new(0, 0, *width, *height))?;
                        self.viewer.self_correct()?;
                        self.viewer.load_data().await?;
                        Ok(vec![RenderEvent::All])
                    }

                    _ => Ok(Vec::new()),
                }
                .unwrap_or_else(|e| {
                    log::warn!("Error while handling event: {e}");
                    self.viewer.dataset.view.messages = vec![format!("{e}")];
                    vec![RenderEvent::Area(AreaType::Error)]
                });
                for event in events {
                    if !render_events.contains(&event) {
                        render_events.push(event);
                    }
                }

                self.viewer.self_correct()?;
            }
        }
        log::info!("The app event loop exited");
        Ok(())
    }

    fn suspend<B: Backend>(&self, terminal: &mut Terminal<B>) -> Result<(), crate::Error>
    where
        B::Error: Send + Sync + 'static,
    {
        execute!(
            std::io::stdout(),
            PopKeyboardEnhancementFlags,
            DisableMouseCapture,
            DisableBracketedPaste
        )?;
        ratatui::restore();
        terminal
            .show_cursor()
            .map_err(|error| crate::Error::DrawTerminal(Box::new(error)))?;

        if let Err(e) = std::process::Command::new("kill")
            .args(["-TSTP", &std::process::id().to_string()])
            .status()
        {
            log::warn!("Couldn't suspend tgv: {e}");
        }

        enable_raw_mode()?;
        execute!(
            std::io::stdout(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        terminal
            .clear()
            .map_err(|error| crate::Error::DrawTerminal(Box::new(error)))?;
        Ok(())
    }

    /// Applies the startup actions after the first layout.
    pub async fn start(&mut self) -> Result<Vec<RenderEvent>, crate::Error> {
        let mut render_events = self.viewer.start().await?;
        render_events.extend(self.apply_effects().await?);
        Ok(render_events)
    }

    /// Resolves the layout for a terminal size, and gives the viewer the new track width.
    pub fn resolve_layout(&mut self, terminal_area: Rect) -> Result<(), crate::Error> {
        let region = self
            .viewer
            .viewport
            .region(f64::from(self.layout.main_width(terminal_area)));
        let rows = rows::track_rows(
            &self.viewer.dataset.view,
            &self.viewer.dataset.tracks,
            &self.viewer.viewport,
            &region,
        )?;
        self.resolved_layout =
            self.layout
                .resolve(terminal_area, &self.viewer.dataset.repository, &rows);
        self.viewer.width = f64::from(self.resolved_layout.main_area.width);
        Ok(())
    }

    /// Serves the next session request, for hosts that drive the app without `run`.
    pub async fn serve_next_request(&mut self) -> Vec<RenderEvent> {
        match self.viewer.next_request().await {
            Some(request) => self.serve(request).await,
            None => Vec::new(),
        }
    }

    fn scroll_popup(&mut self, scroll: PopupScroll) -> Vec<RenderEvent> {
        let Some(popup) = &mut self.popup else {
            return Vec::new();
        };
        let layout = TextPopupLayout::new(self.resolved_layout.terminal_area, popup);
        if popup.scroll_by(scroll, layout.visible, layout.lines.len()) {
            vec![RenderEvent::All]
        } else {
            Vec::new()
        }
    }

    async fn wake(&mut self, wake: Wake) -> Vec<RenderEvent> {
        let Some(mut render_events) = self.viewer.wake(wake).await else {
            return Vec::new();
        };
        match self.apply_effects().await {
            Ok(events) => render_events.extend(events),
            Err(error) => {
                self.viewer.dataset.view.messages = vec![format!("{error}")];
                render_events.push(RenderEvent::Area(AreaType::Error));
            }
        }
        render_events
    }

    /// Serves a session request and returns the areas to redraw.
    async fn serve(&mut self, request: gv_session::Request) -> Vec<RenderEvent> {
        let mut render_events = self.viewer.serve(request).await;
        match self.apply_effects().await {
            Ok(events) => render_events.extend(events),
            Err(error) => {
                self.viewer.dataset.view.messages = vec![format!("{error}")];
                render_events.push(RenderEvent::Area(AreaType::Error));
            }
        }
        render_events
    }

    /// close connections
    pub async fn close(self) -> Result<(), crate::Error> {
        Ok(self.viewer.close().await?)
    }

    /// Applies actions after initialization and returns the areas that need redrawing.
    pub async fn handle(&mut self, actions: Vec<Action>) -> Result<Vec<RenderEvent>, crate::Error> {
        let mut render_events = self.viewer.handle(actions).await?;
        render_events.extend(self.apply_effects().await?);
        Ok(render_events)
    }

    /// Opens the files that `:e` requested, and returns the areas to redraw.
    pub async fn open_pending(&mut self) -> Result<Vec<RenderEvent>, crate::Error> {
        let mut render_events = self.viewer.open_pending().await?;
        render_events.extend(self.apply_effects().await?);
        Ok(render_events)
    }

    /// Applies what the viewer left for the terminal: layout changes, menus, and popups.
    async fn apply_effects(&mut self) -> Result<Vec<RenderEvent>, crate::Error> {
        let mut render_events = Vec::new();
        for effect in self.viewer.take_effects() {
            match effect {
                Effect::Ui(UiAction::UpdateLayout(update)) => {
                    match update {
                        UpdateLayoutAction::ToggleSidebar => self.layout.toggle_sidebar(),
                        UpdateLayoutAction::SetSidebarWidth(column) => self
                            .layout
                            .resize_sidebar_to(column, self.resolved_layout.terminal_area),
                        UpdateLayoutAction::ResizeTrack { target, delta } => self
                            .layout
                            .resize_track(target, delta, &self.resolved_layout),
                    }
                    self.resolve_layout(self.resolved_layout.terminal_area)?;
                    self.viewer
                        .resize(f64::from(self.resolved_layout.main_area.width))
                        .await?;
                    render_events.push(RenderEvent::All)
                }
                Effect::Ui(UiAction::ContextMenuChanged) => render_events.push(RenderEvent::All),
                Effect::Ui(UiAction::CloseContextMenu) => {
                    if self.context_menu.take().is_some() {
                        // The cell under the cursor may show something new after the menu closes.
                        self.mouse_state.last_hover = None;
                        render_events.push(RenderEvent::All);
                    }
                }
                Effect::Ui(UiAction::ClosePopup) => {
                    if self.popup.take().is_some() {
                        self.mouse_state = MouseState::default();
                        render_events.push(RenderEvent::All);
                    }
                }
                Effect::ShowContextMenu { items, anchor } => {
                    self.context_menu = Some(ContextMenu::new(
                        items,
                        anchor.x as u16,
                        anchor.y as u16,
                        self.resolved_layout.terminal_area,
                    ));
                }
                Effect::ShowPopup(popup) => self.popup = Some(popup),
                Effect::TracksChanged => {
                    // Divider state names tracks, which may no longer be adjacent or present.
                    self.mouse_state = MouseState::default();
                    self.layout.set_tracks(
                        &self.viewer.settings,
                        Arc::clone(&self.viewer.dataset.tracks),
                        &self.viewer.track_order,
                    );
                    self.resolve_layout(self.resolved_layout.terminal_area)?;
                }
                Effect::RowsChanged(target) => {
                    self.layout.reset_track_height(target);
                    render_events.push(RenderEvent::All);
                }
                Effect::SceneChanged => self.mouse_state = MouseState::default(),
            }
        }
        Ok(render_events)
    }

    pub fn render(
        &mut self,
        buf: &mut Buffer,
        render_events: &Vec<RenderEvent>,
    ) -> Result<(), crate::Error> {
        use crate::rendering::{render_contig_list, render_main};
        let full_render = vec![RenderEvent::All];
        let previous_areas = std::mem::take(&mut self.resolved_layout.areas);
        self.resolve_layout(buf.area)?;
        let render_events = if self.render_buffer.area != buf.area {
            self.render_buffer.resize(buf.area);
            &full_render
        } else if previous_areas != self.resolved_layout.areas {
            &full_render
        } else {
            render_events
        };
        let focus = TrackFocus {
            target: self.viewer.focused,
            name: self.viewer.focus_name(),
            modified: matches!(self.viewer.focused, FocusTarget::Track(id) if self.viewer.dataset.is_modified(id)),
        };
        if render_events.contains(&RenderEvent::All) || self.viewer.scene != Scene::Main {
            self.render_buffer.reset();
        }
        match &self.viewer.scene {
            Scene::Main => render_main(
                &mut self.render_buffer,
                &mut self.viewer.dataset.view,
                &self.viewer.keyboard_state,
                &self.resolved_layout,
                &self.viewer.viewport,
                &self.mouse_state,
                &focus,
                self.context_menu.as_ref(),
                self.popup.as_ref(),
                &self.viewer.settings.palette,
                render_events,
            ),
            Scene::ContigList => render_contig_list(
                &self.resolved_layout.terminal_area,
                &mut self.render_buffer,
                &self.viewer.dataset.view,
                &self.viewer.keyboard_state,
                &self.viewer.settings.palette,
            ),
        }?;
        // Ratatui expects a complete frame even when only some areas change.
        buf.clone_from(&self.render_buffer);
        Ok(())
    }
}
