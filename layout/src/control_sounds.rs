//! The sounds the engine makes by itself: a control that is pressed, a menu that opens or closes.
//!
//! Every shell and the headless runner ask here, once for each batch of events, so that no widget and no app has to: a
//! button an app built out of a `div` clicks like the engine's own. Whether it is heard is decided with every other sound
//! in [`SoundManager::process`](azul_core::sound::SoundManager::process), by the app's
//! [`WidgetSounds`](azul_core::sound::WidgetSounds) and the switches of the system.
//!
//! What only the widget knows it asks for itself, with `CallbackInfo::play_control_sound`: the step of a slider, the kind
//! of a message.

use alloc::vec::Vec;

use azul_core::{
    dom::{DomId, DomNodeId},
    events::{EventSource, EventType, SyntheticEvent},
    sound::{activation_sound, ActivationSound, SoundAskedBy, SystemSound},
    transient::{TransientAnchor, TransientDismiss, TransientDock},
};

use crate::{
    transient::{OpenTransientWindow, TransientDiff},
    window::LayoutWindow,
};

/// Whether `popup` is one that sounds: a menu, a drop-down or a popover, which the next press outside it closes. A dialog
/// has the sound of its message, and a panel that is docked is a part of the page.
fn is_a_menu(popup: &OpenTransientWindow) -> bool {
    let placement = &popup.placement;
    popup.torn.is_none()
        && placement.dock == TransientDock::Popup
        && !matches!(placement.anchor, TransientAnchor::Viewport | TransientAnchor::Dialog)
        && matches!(placement.dismiss, TransientDismiss::Outside | TransientDismiss::OutsideOnly)
}

impl LayoutWindow {
    /// The control the user pressed in `events` makes its sound. Asked BEFORE the callbacks run: they turn the page into
    /// what it is after the press.
    pub fn sound_the_press(&mut self, events: &[SyntheticEvent]) {
        let pressed = events
            .iter()
            .find(|event| event.event_type == EventType::Click && event.source == EventSource::User)
            .and_then(|click| self.sound_of_a_press(click.target));
        if let Some(sound) = pressed {
            self.sound_manager.play_asked_by(SoundAskedBy::Control, sound);
        }
    }

    /// The sound of the control `target` is or lies in; a page inside a page goes on at the node that shows it. `None`
    /// when there is none, and when the control is silent.
    fn sound_of_a_press(&self, target: DomNodeId) -> Option<SystemSound> {
        let mut at = Some((target.dom, target.node.into_crate_internal()?));
        while let Some((dom, node)) = at {
            let page = &self.layout_results.get(&dom)?.styled_dom;
            match activation_sound(page.node_data.as_container().get(node)?) {
                ActivationSound::Plays(sound) => return Some(sound),
                ActivationSound::Silent => return None,
                ActivationSound::NoControl => {}
            }
            let parent = page.node_hierarchy.as_container().get(node)?.parent_id();
            at = parent.map(|parent| (dom, parent)).or_else(|| self.virtual_view_manager.host_of_nested_dom(dom));
        }
        None
    }

    /// The menus that are open now, for [`Self::sound_the_menus`].
    pub(crate) fn open_menus(&self) -> Vec<DomId> {
        let popups = self.transient_windows.open_windows().iter();
        popups.filter(|popup| is_a_menu(popup)).map(|popup| popup.content_dom).collect()
    }

    /// The menus `diff` opened, and those of `were_open` it closed, make their sound: one each, however many there are.
    pub(crate) fn sound_the_menus(&mut self, were_open: &[DomId], diff: &TransientDiff) {
        let now_open = self.open_menus();
        if diff.opened.iter().any(|dom| now_open.contains(dom)) {
            self.sound_manager.play_asked_by(SoundAskedBy::Control, SystemSound::MenuOpen);
        } else if diff.closed.iter().any(|dom| were_open.contains(dom)) {
            self.sound_manager.play_asked_by(SoundAskedBy::Control, SystemSound::MenuClose);
        }
    }
}

#[cfg(all(test, feature = "std", feature = "widgets"))]
#[path = "control_sounds_test.rs"]
mod control_sounds_test;
