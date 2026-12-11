use rune::{El, Spring, SpringPair, Transition, Vec2, el};

/// Shared by a sheet and its scrim.
pub const PRESENCE: SpringPair = SpringPair::new(Spring::new(0.25, 0.0), Spring::new(0.18, 0.0));
pub const DISCLOSURE: Spring = Spring::new(0.28, 0.0);

/// A popover hanging below its trigger. The top corner matches its horizontal alignment.
pub fn popover(origin_x: f32) -> Transition {
    Transition::scale_anchor(0.96, Vec2::new(origin_x, 0.0)).springs(SpringPair::new(Spring::new(0.20, 0.0), Spring::new(0.15, 0.0)))
}

/// The slot gives up space while Rune retains the clipped, fixed-width exit visuals.
/// The fade follows the same spring, over the first and last 15% of the slot's travel.
pub fn dock(key: &str, width: f32, trailing: bool, content: Option<El>) -> El {
    let open = content.is_some();
    let slot = el().key(key).w(if open { width } else { 0.0 }).h_full().clip_soft(0.0).motion(DISCLOSURE);
    let Some(content) = content else { return slot.a11y_hidden().inert() };
    let mut presence = Transition::opacity().fade_last(0.15).springs(SpringPair::new(DISCLOSURE, DISCLOSURE));
    presence.insertion.opacity_window = (0.0, 0.15);
    let pane = el().key("pane").w(width).h_full().transition(presence).child(content);
    // The pane keeps its natural width even when the slot is too narrow to show all of it.
    let pane = if trailing { pane.pin(None, Some(0.0), Some(0.0), Some(0.0)) } else { pane.pin(Some(0.0), Some(0.0), None, Some(0.0)) };
    slot.child(pane)
}
