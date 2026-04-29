//! Over-the-air updates from a configured HTTPS URL (`Settings.toml` `[ota] update-url`).

use super::label::Label;
use super::notification::Notification;
use super::progress_bar::ProgressBar;
use super::{
    Align, Bus, EntryId, Event, Hub, Id, NotificationEvent, RenderData, RenderQueue, UpdateMode,
    View, ViewId, ID_FEEDER,
};
use crate::color::WHITE;
use crate::context::Context;
use crate::device::CURRENT_DEVICE;
use crate::fl;
use crate::font::{font_from_style, Fonts, NORMAL_STYLE};
use crate::framebuffer::Framebuffer;
use crate::geom::Rectangle;
use crate::gesture::GestureEvent;
use crate::ota::{OtaClient, OtaProgress};
use crate::unit::scale_by_dpi;
use crate::view::filler::Filler;
use std::thread;
use tracing::{error, info};

/// Identifies OTA UI layers; only the main full-screen update flow remains.
#[derive(Debug, Copy, Clone, Hash, Eq, PartialEq)]
pub enum OtaViewId {
    Main,
}

/// Opens the OTA flow when online and `[ota] update-url` is set.
///
/// Returns `false` if a notification was shown instead (offline, missing URL, etc.).
#[cfg_attr(
    feature = "tracing",
    tracing::instrument(skip_all, ret(level = tracing::Level::TRACE))
)]
pub fn show_ota_view(
    view: &mut dyn View,
    hub: &Hub,
    rq: &mut RenderQueue,
    context: &mut Context,
) -> bool {
    #[cfg(feature = "tracing")]
    tracing::trace!("showing ota view");

    if !context.online {
        let notif = Notification::new(
            None,
            fl!("notification-not-online"),
            false,
            hub,
            rq,
            context,
        );
        view.children_mut().push(Box::new(notif) as Box<dyn View>);
        return false;
    }

    let url_trimmed = context
        .settings
        .ota
        .update_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if url_trimmed.is_none() {
        let notif = Notification::new(
            None,
            "Set [ota] update-url in Settings.toml (HTTPS URL to KoboRoot.tgz or .zip)."
                .to_string(),
            false,
            hub,
            rq,
            context,
        );
        view.children_mut().push(Box::new(notif) as Box<dyn View>);
        return false;
    }

    let ota_view = OtaView::new(context, hub);
    view.children_mut()
        .push(Box::new(ota_view) as Box<dyn View>);
    true
}

/// Full-screen download / deploy UI for OTA updates.
pub struct OtaView {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    view_id: ViewId,
    status_label_index: Option<usize>,
    progress_bar_index: Option<usize>,
}

impl OtaView {
    /// Builds the progress screen and starts the background download + deploy.
    pub fn new(context: &mut Context, hub: &Hub) -> OtaView {
        let id = ID_FEEDER.next();
        let view_id = ViewId::Ota(OtaViewId::Main);
        let update_url = context
            .settings
            .ota
            .update_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .expect("show_ota_view must validate update-url");

        let mut view = OtaView {
            id,
            rect: rect![0, 0, 0, 0],
            children: Vec::new(),
            view_id,
            status_label_index: None,
            progress_bar_index: None,
        };

        view.build_progress_screen("Connecting…", context);
        view.start_download(hub, update_url);
        view
    }

    fn build_progress_screen(&mut self, status: &str, context: &mut Context) {
        let dpi = CURRENT_DEVICE.dpi;
        let (width, height) = CURRENT_DEVICE.dims;

        self.children.clear();
        self.status_label_index = None;
        self.progress_bar_index = None;

        self.children.push(Box::new(Filler::new(
            rect![0, 0, width as i32, height as i32],
            WHITE,
        )));

        let font = font_from_style(&mut context.fonts, &NORMAL_STYLE, dpi);
        let label_height = font.x_heights.0 as i32 * 3;
        let bar_height = scale_by_dpi(40.0, dpi) as i32;
        let bar_width = (width as f32 * 0.6) as i32;
        let center_y = height as i32 / 2;
        let gap = scale_by_dpi(24.0, dpi) as i32;

        let label_rect = rect![
            0,
            center_y - label_height - gap / 2,
            width as i32,
            center_y - gap / 2
        ];
        self.children.push(Box::new(Label::new(
            label_rect,
            status.to_string(),
            Align::Center,
        )));
        self.status_label_index = Some(self.children.len() - 1);

        let bar_x = (width as i32 - bar_width) / 2;
        let bar_rect = rect![
            bar_x,
            center_y + gap / 2,
            bar_x + bar_width,
            center_y + gap / 2 + bar_height
        ];
        self.children.push(Box::new(ProgressBar::new(bar_rect, 0)));
        self.progress_bar_index = Some(self.children.len() - 1);

        self.rect = rect![0, 0, width as i32, height as i32];
    }

    #[cfg(test)]
    pub(crate) fn new_test_stub(context: &mut Context) -> OtaView {
        let id = ID_FEEDER.next();
        let view_id = ViewId::Ota(OtaViewId::Main);
        let mut view = OtaView {
            id,
            rect: rect![0, 0, 0, 0],
            children: Vec::new(),
            view_id,
            status_label_index: None,
            progress_bar_index: None,
        };
        view.build_progress_screen("Test", context);
        view
    }

    fn start_download(&mut self, hub: &Hub, update_url: String) {
        let hub2 = hub.clone();
        let parent_span = tracing::Span::current();
        let ota_view_id = self.view_id;

        thread::spawn(move || {
            let _span = tracing::info_span!(parent: &parent_span, "ota_download_async").entered();

            let client = match OtaClient::new() {
                Ok(c) => c,
                Err(e) => {
                    error!(error = %e, "Failed to create OTA HTTP client");
                    hub2.send(Event::Close(ota_view_id)).ok();
                    hub2.send(Event::Notification(NotificationEvent::Show(format!(
                        "Update client error: {}",
                        e
                    ))))
                    .ok();
                    return;
                }
            };

            hub2
                .send(Event::OtaDownloadProgress {
                    label: "Connecting…".to_string(),
                    percent: 0,
                })
                .ok();

            let url_for_deploy = update_url.clone();
            let download_result = client.download_update(&update_url, |progress| {
                match progress {
                    OtaProgress::Connecting => {
                        hub2.send(Event::OtaDownloadProgress {
                            label: "Connecting…".to_string(),
                            percent: 0,
                        })
                        .ok();
                    }
                    OtaProgress::Downloading {
                        downloaded,
                        total,
                    } => {
                        let percent = if total > 0 {
                            (downloaded as f32 / total as f32 * 100.0).min(99.0) as u8
                        } else {
                            0
                        };
                        hub2.send(Event::OtaDownloadProgress {
                            label: format!("Downloading… {}%", percent),
                            percent,
                        })
                        .ok();
                    }
                    OtaProgress::Complete { .. } => {}
                }
            });

            match download_result {
                Ok(path) => {
                    info!("Download finished, deploying");
                    match client.deploy_downloaded_artifact(path, &url_for_deploy) {
                        Ok(_) => {
                            hub2
                                .send(Event::OtaDownloadProgress {
                                    label: "Installing and rebooting…".to_string(),
                                    percent: 100,
                                })
                                .ok();
                            send_reboot_after_delay(hub2);
                        }
                        Err(e) => {
                            error!(error = %e, "Deployment failed");
                            hub2.send(Event::Close(ota_view_id)).ok();
                            hub2.send(Event::Notification(NotificationEvent::Show(format!(
                                "Deployment failed: {}",
                                e
                            ))))
                            .ok();
                        }
                    }
                }
                Err(e) => {
                    error!(error = %e, "Download failed");
                    hub2.send(Event::Close(ota_view_id)).ok();
                    hub2.send(Event::Notification(NotificationEvent::Show(format!(
                        "Download failed: {}",
                        e
                    ))))
                    .ok();
                }
            }
        });
    }

    fn on_download_progress(&mut self, label: &str, percent: u8, rq: &mut RenderQueue) -> bool {
        if let Some(idx) = self.status_label_index {
            if let Some(child) = self.children.get_mut(idx) {
                if let Some(lbl) = child.downcast_mut::<Label>() {
                    lbl.update(label, rq);
                }
            }
        }

        if percent == 100 {
            if let Some(idx) = self.progress_bar_index.take() {
                let bar_rect = *self.children[idx].rect();
                self.children.remove(idx);
                rq.add(RenderData::expose(bar_rect, UpdateMode::Gui));
            }
        } else if let Some(idx) = self.progress_bar_index {
            if let Some(child) = self.children.get_mut(idx) {
                if let Some(bar) = child.downcast_mut::<ProgressBar>() {
                    bar.update(percent, rq);
                }
            }
        }

        true
    }

    fn handle_outside_tap(&self, tap_position: crate::geom::Point, context: &Context, hub: &Hub) {
        if !self.rect.includes(tap_position)
            && !context.kb_rect.includes(tap_position)
            && !context.kb_rect.is_empty()
        {
            hub.send(Event::Close(self.view_id)).ok();
        }
    }
}

fn send_reboot_after_delay(hub: Hub) {
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_secs(1));
        hub.send(Event::Select(EntryId::Reboot)).ok();
    });
}

impl View for OtaView {
    fn handle_event(
        &mut self,
        evt: &Event,
        hub: &Hub,
        _bus: &mut Bus,
        rq: &mut RenderQueue,
        context: &mut Context,
    ) -> bool {
        match evt {
            Event::Focus(Some(ViewId::Ota(OtaViewId::Main))) => true,
            Event::Gesture(GestureEvent::Tap(center)) => {
                self.handle_outside_tap(*center, context, hub);
                true
            }
            Event::OtaDownloadProgress { label, percent } => {
                self.on_download_progress(label, *percent, rq)
            }
            _ => false,
        }
    }

    fn render(&self, _fb: &mut dyn Framebuffer, _rect: Rectangle, _fonts: &mut Fonts) {}

    fn rect(&self) -> &Rectangle {
        &self.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.rect
    }

    fn children(&self) -> &Vec<Box<dyn View>> {
        &self.children
    }

    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> {
        &mut self.children
    }

    fn id(&self) -> Id {
        self.id
    }

    fn view_id(&self) -> Option<ViewId> {
        Some(self.view_id)
    }

    fn resize(
        &mut self,
        _rect: Rectangle,
        _hub: &Hub,
        _rq: &mut RenderQueue,
        _context: &mut Context,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::test_helpers::create_test_context;
    use std::collections::VecDeque;
    use std::sync::mpsc::channel;

    fn create_ota_view(context: &mut Context) -> OtaView {
        OtaView::new_test_stub(context)
    }

    #[test]
    fn test_ota_view_consumes_own_focus_event() {
        let mut context = create_test_context();
        let (hub, _rx) = channel();
        let mut bus: Bus = VecDeque::new();
        let mut rq = RenderQueue::new();

        let mut ota = create_ota_view(&mut context);
        let focus_evt = Event::Focus(Some(ViewId::Ota(OtaViewId::Main)));
        let handled = ota.handle_event(&focus_evt, &hub, &mut bus, &mut rq, &mut context);

        assert!(handled, "OtaView must consume focus for Ota(Main)");
        assert!(bus.is_empty(), "Focus event must not leak to parent bus");
    }

    #[test]
    fn test_ota_view_does_not_consume_foreign_focus_event() {
        let mut context = create_test_context();
        let (hub, _rx) = channel();
        let mut bus: Bus = VecDeque::new();
        let mut rq = RenderQueue::new();

        let mut ota = create_ota_view(&mut context);
        let focus_evt = Event::Focus(Some(ViewId::HomeSearchInput));
        let handled = ota.handle_event(&focus_evt, &hub, &mut bus, &mut rq, &mut context);

        assert!(!handled, "OtaView must not consume unrelated focus");
    }
}
